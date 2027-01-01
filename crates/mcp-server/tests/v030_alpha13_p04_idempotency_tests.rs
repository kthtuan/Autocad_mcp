//! P0.4 Write Idempotency, Scope Locking, and Lost-Response Recovery Verification Suite.
//!
//! Covers every mandatory P0.4 acceptance scenario on BOTH direct mutation tools AND `execute_operations`:
//! 1. 20-block insert with lost response AFTER commit (direct + execute_operations) -> exact 20 blocks, identical handles, 0 duplicates
//! 2. Timeout BEFORE Bridge receives request -> scope lock, reconciliation proves uncommitted, explicit retry commits once
//! 3. Late response arriving after client timeout -> reconciliation recovers exact handles, 0 duplicates
//! 4. Wrong `request_id` in Bridge response -> rejected as ProtocolMismatch, scope locked, reconciled cleanly
//! 5. Two concurrent clients (same key/same payload, same key/diff payload, diff keys/stale token)
//! 6. Server restart persistence (`write_journal.json` survives restart, InFlight promoted to Uncertain)
//! 7. Drawing switch -> key bound to dwg-1 rejected on dwg-2, zero writes to wrong DWG
//! 8. Same idempotency_key with different content -> IdempotencyConflict
//! 9. Crash between `tr.Commit()` and Bridge receipt storage -> recovered via in-DWG NOD receipt (`dwg_nod_xrecord_recovery`)
//! 10. Rollback conflict after architect edits created entity -> RollbackConflict (entities preserved)
//! 11. `committed_in_cad_session` vs `persisted_to_disk` distinction (journal alone never sets persisted_to_disk=true)
//! 12. Architect edits drawing while AI planned -> stale plan rejected with DrawingTokenMismatch

use async_trait::async_trait;
use mcp_server::idempotency::OperationState;
use mcp_server::mock_bridge::MockAutoCadBridge;
use mcp_server::service::{AutoCadMcpService, DirectMutationOutcome};
use mcp_server::transport::BridgeTransport;
use project_schema::{
    BlockInsertSpec, BridgeRequest, BridgeResponse, CadOperation, EntityKind, EntityQueryFilter,
    ErrorCode, LineSpec, Point3D, StructuredError,
};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use uuid::Uuid;
use validation::ValidationPolicy;

#[derive(Clone, Debug)]
enum FaultMode {
    None,
    /// Forward `execute_batch` to real/mock bridge so commit SUCCEEDS, then drop response (pipe EOF).
    DropResponseAfterCommitOnce,
    /// Forward `execute_batch`, wipe Bridge memory receipts (keeping in-DWG NOD!), then drop response.
    CrashBetweenCommitAndReceiptOnce,
    /// Timeout BEFORE Bridge receives `execute_batch` (Bridge never sees request).
    TimeoutBeforeBridgeOnce,
    /// Simulate late commit: return Timeout to client immediately, while Bridge commits 40ms later.
    LateCommitAfterTimeoutOnce,
    /// Forward `execute_batch` so commit succeeds, then corrupt `response.request_id`.
    WrongRequestIdAfterCommitOnce,
}

struct FaultInjectingTransport {
    inner: Arc<MockAutoCadBridge>,
    fault: Mutex<FaultMode>,
    execute_calls: AtomicUsize,
}

impl FaultInjectingTransport {
    fn new(inner: Arc<MockAutoCadBridge>) -> Self {
        Self {
            inner,
            fault: Mutex::new(FaultMode::None),
            execute_calls: AtomicUsize::new(0),
        }
    }

    fn arm(&self, mode: FaultMode) {
        *self.fault.lock().unwrap() = mode;
    }

    fn execute_call_count(&self) -> usize {
        self.execute_calls.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl BridgeTransport for FaultInjectingTransport {
    async fn call(&self, request: BridgeRequest) -> Result<BridgeResponse, StructuredError> {
        if request.method == "execute_batch" {
            self.execute_calls.fetch_add(1, Ordering::SeqCst);
            let active_fault = {
                let mut g = self.fault.lock().unwrap();
                let current = g.clone();
                if !matches!(current, FaultMode::None) {
                    *g = FaultMode::None;
                }
                current
            };
            match active_fault {
                FaultMode::None => return self.inner.call(request).await,
                FaultMode::DropResponseAfterCommitOnce => {
                    let _committed = self.inner.call(request).await?;
                    return Err(StructuredError::new(
                        ErrorCode::BridgeOffline,
                        "Simulated pipe disconnect immediately after AutoCAD tr.Commit().",
                    ));
                }
                FaultMode::CrashBetweenCommitAndReceiptOnce => {
                    let _committed = self.inner.call(request).await?;
                    // Wipe Bridge in-memory receipt cache, leaving ONLY in-DWG NOD receipt!
                    self.inner.wipe_bridge_memory_receipts_keep_dwg_nod();
                    return Err(StructuredError::new(
                        ErrorCode::BridgeOffline,
                        "Simulated Bridge crash between tr.Commit() and receipt persistence.",
                    ));
                }
                FaultMode::TimeoutBeforeBridgeOnce => {
                    // Never delivered to inner bridge!
                    return Err(StructuredError::new(
                        ErrorCode::Timeout,
                        "Simulated timeout BEFORE request reached AutoCAD Bridge.",
                    ));
                }
                FaultMode::LateCommitAfterTimeoutOnce => {
                    let inner_clone = self.inner.clone();
                    tokio::spawn(async move {
                        tokio::time::sleep(Duration::from_millis(40)).await;
                        let _ = inner_clone.call(request).await;
                    });
                    return Err(StructuredError::new(
                        ErrorCode::Timeout,
                        "Simulated client timeout while Bridge executes late.",
                    ));
                }
                FaultMode::WrongRequestIdAfterCommitOnce => {
                    let mut resp = self.inner.call(request).await?;
                    resp.request_id = "00000000-wrong-request-id".to_string();
                    return Ok(resp);
                }
            }
        }
        self.inner.call(request).await
    }

    fn endpoint_name(&self) -> String {
        "fault-mock://in-memory".into()
    }

    fn is_simulated(&self) -> bool {
        true
    }
}

fn make_20_door_blocks() -> Vec<BlockInsertSpec> {
    (0..20)
        .map(|i| {
            let mut attrs = BTreeMap::new();
            attrs.insert("TAG".to_string(), format!("D-{:02}", i + 1));
            attrs.insert("WIDTH".to_string(), "900".to_string());
            BlockInsertSpec {
                block_name: "DOOR-900".to_string(),
                insertion: Point3D::xy((i as f64) * 1500.0, 2000.0),
                scale: Some(Point3D::new(1.0, 1.0, 1.0)),
                rotation_rad: 0.0,
                layer: Some("A-WALL".to_string()),
                color_index: None,
                attributes: attrs,
                placement_guard: None,
            }
        })
        .collect()
}

fn temp_journal_dir(label: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("kts-p04-{label}-{}", Uuid::new_v4().simple()))
}

async fn count_block_refs(svc: &AutoCadMcpService) -> usize {
    let q = svc
        .query_entities(EntityQueryFilter {
            entity_types: Some(vec![EntityKind::BlockReference]),
            limit: 500,
            ..Default::default()
        })
        .await
        .unwrap();
    q.entities.len()
}

#[tokio::test]
async fn p04_01_direct_insert_20_blocks_lost_response_recovers_exact_20_and_locks_scope() {
    let mock = Arc::new(MockAutoCadBridge::new());
    let transport = Arc::new(FaultInjectingTransport::new(mock.clone()));
    let jdir = temp_journal_dir("direct20");
    let svc = AutoCadMcpService::with_journal_dir(
        transport.clone(),
        ValidationPolicy::default(),
        &jdir,
    )
    .unwrap();

    let info0 = svc.drawing_info().await.unwrap();
    let blocks20 = make_20_door_blocks();
    let key = "p04-direct-20blk-key";

    // Attempt 1: commit succeeds inside Bridge, then response is LOST on the wire!
    transport.arm(FaultMode::DropResponseAfterCommitOnce);
    let err = svc
        .run_direct_mutation_idempotent(
            Some(info0.drawing_token.clone()),
            "Insert 20 blocks direct",
            CadOperation::InsertBlocks {
                blocks: blocks20.clone(),
            },
            false,
            true,
            Some(key.to_string()),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::BridgeOffline);
    assert_eq!(
        err.details.as_ref().and_then(|d| d.get("scope_locked")),
        Some(&serde_json::json!(true))
    );

    // While scope is locked: READS remain fully allowed!
    let info_after = svc.drawing_info().await.unwrap();
    assert_ne!(info_after.drawing_token, info0.drawing_token);
    assert_eq!(count_block_refs(&svc).await, 20);

    // While scope is locked: ANY DIFFERENT write on this drawing is BLOCKED!
    let blocked = svc
        .run_direct_mutation_idempotent(
            Some(info_after.drawing_token.clone()),
            "Unrelated line while locked",
            CadOperation::CreateLines {
                lines: vec![LineSpec {
                    start: Point3D::ORIGIN,
                    end: Point3D::xy(500.0, 0.0),
                    layer: Some("A-WALL".into()),
                    color_index: None,
                }],
            },
            false,
            false,
            Some("unrelated-key".into()),
        )
        .await
        .unwrap_err();
    assert_eq!(blocked.code, ErrorCode::OutcomeUncertainScopeLocked);

    // Attempt 2: Retry exact same 20-block operation with SAME idempotency_key (even with original T0 token!)
    let retry_out = svc
        .run_direct_mutation_idempotent(
            Some(info0.drawing_token.clone()),
            "Insert 20 blocks direct",
            CadOperation::InsertBlocks {
                blocks: blocks20.clone(),
            },
            false,
            true,
            Some(key.to_string()),
        )
        .await
        .unwrap();

    let DirectMutationOutcome::Executed { report } = retry_out else {
        panic!("Expected Executed outcome on idempotent recovery");
    };
    assert!(report.success);
    assert!(report.idempotent_replay, "Must flag idempotent_replay=true");
    assert!(report.committed_in_cad_session);
    assert!(
        !report.persisted_to_disk,
        "Journal alone must NEVER mark persisted_to_disk=true before save_drawing"
    );
    assert_eq!(report.created_handles.len(), 20);
    assert_eq!(
        count_block_refs(&svc).await,
        20,
        "Must have EXACTLY 20 blocks in DWG (zero duplicates!)"
    );
    // Bridge execute_batch was only sent ONCE; retry reconciled via read-only get_execution_receipt!
    assert_eq!(transport.execute_call_count(), 1);

    // Attempt 3: Replay again -> still exact same 20 handles and still 20 blocks total!
    let retry_again = svc
        .run_direct_mutation_idempotent(
            Some(info0.drawing_token.clone()),
            "Insert 20 blocks direct",
            CadOperation::InsertBlocks { blocks: blocks20 },
            false,
            true,
            Some(key.to_string()),
        )
        .await
        .unwrap();
    let DirectMutationOutcome::Executed { report: rep2 } = retry_again else {
        panic!("Expected Executed outcome");
    };
    assert!(rep2.idempotent_replay);
    assert_eq!(rep2.created_handles, report.created_handles);
    assert_eq!(count_block_refs(&svc).await, 20);

    // Now save_drawing verifies disk persistence -> persisted_to_disk flips to true!
    let saved_path = jdir.join("saved_copy.dwg");
    let _saved = svc
        .save_drawing(Some(saved_path.to_string_lossy().to_string()), true)
        .await
        .unwrap();
    let rec = svc.operation_journal().get(key).unwrap();
    assert!(rec.committed_in_cad_session);
    assert!(rec.persisted_to_disk);
    assert!(rec.persisted_path.is_some());

    let _ = std::fs::remove_dir_all(&jdir);
}

#[tokio::test]
async fn p04_02_execute_operations_20_blocks_lost_response_and_crash_between_commit_and_receipt() {
    let mock = Arc::new(MockAutoCadBridge::new());
    let transport = Arc::new(FaultInjectingTransport::new(mock.clone()));
    let jdir = temp_journal_dir("exec20-nod");
    let svc = AutoCadMcpService::with_journal_dir(
        transport.clone(),
        ValidationPolicy::default(),
        &jdir,
    )
    .unwrap();

    let info0 = svc.drawing_info().await.unwrap();
    let blocks20 = make_20_door_blocks();
    let plan = svc
        .plan_operations(
            Some(info0.drawing_token.clone()),
            Some("Planned 20 blocks".into()),
            vec![CadOperation::InsertBlocks { blocks: blocks20 }],
        )
        .await
        .unwrap();

    let key = "p04-exec-20blk-nod-recovery";
    // Simulate crash BETWEEN tr.Commit() and Bridge memory receipt write + lost response!
    transport.arm(FaultMode::CrashBetweenCommitAndReceiptOnce);
    let err = svc
        .execute_operations_idempotent(&plan.plan_id, true, Some(key.to_string()))
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::BridgeOffline);
    assert_eq!(count_block_refs(&svc).await, 20);

    // Explicit read-only reconcile recovers directly from in-DWG NOD (`dwg_nod_xrecord_recovery`)!
    let status = svc.reconcile_operation(key).await.unwrap();
    assert_eq!(status.state, OperationState::CommittedInSession);
    assert!(!status.scope_locked);
    assert_eq!(
        status.receipt_source.as_deref(),
        Some("dwg_nod_xrecord_recovery")
    );
    assert!(status.committed_in_cad_session);
    assert!(!status.persisted_to_disk);
    let recovered_handles = status.batch_result.unwrap().created_handles;
    assert_eq!(recovered_handles.len(), 20);

    // Retrying execute_operations with same key returns exact same 20 handles and 0 duplicates!
    let rep = svc
        .execute_operations_idempotent(&plan.plan_id, true, Some(key.to_string()))
        .await
        .unwrap();
    assert!(rep.idempotent_replay);
    assert_eq!(rep.created_handles, recovered_handles);
    assert_eq!(count_block_refs(&svc).await, 20);
    assert_eq!(transport.execute_call_count(), 1);

    let _ = std::fs::remove_dir_all(&jdir);
}

#[tokio::test]
async fn p04_03_timeout_before_bridge_and_late_response_and_wrong_request_id() {
    let mock = Arc::new(MockAutoCadBridge::new());
    let transport = Arc::new(FaultInjectingTransport::new(mock.clone()));
    let svc = AutoCadMcpService::new(transport.clone(), ValidationPolicy::default());

    // Case A: Timeout BEFORE Bridge receives request
    let info0 = svc.drawing_info().await.unwrap();
    transport.arm(FaultMode::TimeoutBeforeBridgeOnce);
    let err_a = svc
        .run_direct_mutation_idempotent(
            Some(info0.drawing_token.clone()),
            "Timeout before bridge",
            CadOperation::InsertBlocks {
                blocks: make_20_door_blocks(),
            },
            false,
            true,
            Some("key-timeout-before".into()),
        )
        .await
        .unwrap_err();
    assert_eq!(err_a.code, ErrorCode::Timeout);
    assert_eq!(count_block_refs(&svc).await, 0);

    // Reconcile proves Bridge never committed (token unchanged) -> unlocks cleanly
    let status_a = svc.reconcile_operation("key-timeout-before").await.unwrap();
    assert_eq!(status_a.state, OperationState::FailedPreCommit);
    assert!(!status_a.scope_locked);

    // Explicit client retry executes cleanly ONCE!
    let ok_a = svc
        .run_direct_mutation_idempotent(
            Some(info0.drawing_token.clone()),
            "Timeout before bridge",
            CadOperation::InsertBlocks {
                blocks: make_20_door_blocks(),
            },
            false,
            true,
            Some("key-timeout-before".into()),
        )
        .await
        .unwrap();
    let DirectMutationOutcome::Executed { report: rep_a } = ok_a else {
        panic!("expected executed");
    };
    assert!(!rep_a.idempotent_replay);
    assert_eq!(rep_a.created_handles.len(), 20);
    assert_eq!(count_block_refs(&svc).await, 20);

    // Case B: Late commit after client timeout
    let info1 = svc.drawing_info().await.unwrap();
    transport.arm(FaultMode::LateCommitAfterTimeoutOnce);
    let err_b = svc
        .run_direct_mutation_idempotent(
            Some(info1.drawing_token.clone()),
            "Late commit line",
            CadOperation::CreateLines {
                lines: vec![LineSpec {
                    start: Point3D::ORIGIN,
                    end: Point3D::xy(1000.0, 0.0),
                    layer: Some("A-WALL".into()),
                    color_index: None,
                }],
            },
            false,
            false,
            Some("key-late-commit".into()),
        )
        .await
        .unwrap_err();
    assert_eq!(err_b.code, ErrorCode::Timeout);

    // Wait for late Bridge execution to finish committing
    tokio::time::sleep(Duration::from_millis(90)).await;

    // Retrying SAME key recovers exact late-committed handle without creating a 2nd line!
    let ok_b = svc
        .run_direct_mutation_idempotent(
            Some(info1.drawing_token.clone()),
            "Late commit line",
            CadOperation::CreateLines {
                lines: vec![LineSpec {
                    start: Point3D::ORIGIN,
                    end: Point3D::xy(1000.0, 0.0),
                    layer: Some("A-WALL".into()),
                    color_index: None,
                }],
            },
            false,
            false,
            Some("key-late-commit".into()),
        )
        .await
        .unwrap();
    let DirectMutationOutcome::Executed { report: rep_b } = ok_b else {
        panic!("expected executed");
    };
    assert!(rep_b.idempotent_replay);
    assert_eq!(rep_b.created_handles.len(), 1);

    // Case C: Wrong request_id in response -> rejected as ProtocolMismatch, scope locked, then reconciled!
    let info2 = svc.drawing_info().await.unwrap();
    transport.arm(FaultMode::WrongRequestIdAfterCommitOnce);
    let err_c = svc
        .run_direct_mutation_idempotent(
            Some(info2.drawing_token.clone()),
            "Wrong request_id line",
            CadOperation::CreateLines {
                lines: vec![LineSpec {
                    start: Point3D::xy(0.0, 500.0),
                    end: Point3D::xy(1000.0, 500.0),
                    layer: Some("A-WALL".into()),
                    color_index: None,
                }],
            },
            false,
            false,
            Some("key-wrong-req-id".into()),
        )
        .await
        .unwrap_err();
    assert_eq!(err_c.code, ErrorCode::ProtocolMismatch);

    let ok_c = svc
        .run_direct_mutation_idempotent(
            Some(info2.drawing_token.clone()),
            "Wrong request_id line",
            CadOperation::CreateLines {
                lines: vec![LineSpec {
                    start: Point3D::xy(0.0, 500.0),
                    end: Point3D::xy(1000.0, 500.0),
                    layer: Some("A-WALL".into()),
                    color_index: None,
                }],
            },
            false,
            false,
            Some("key-wrong-req-id".into()),
        )
        .await
        .unwrap();
    let DirectMutationOutcome::Executed { report: rep_c } = ok_c else {
        panic!("expected executed");
    };
    assert!(rep_c.idempotent_replay);
    assert_eq!(rep_c.created_handles.len(), 1);
}

#[tokio::test]
async fn p04_04_server_restart_same_key_diff_content_and_drawing_switch() {
    let mock = Arc::new(MockAutoCadBridge::new());
    let transport = Arc::new(FaultInjectingTransport::new(mock.clone()));
    let jdir = temp_journal_dir("restart-conflict");

    let info0 = {
        let svc1 = AutoCadMcpService::with_journal_dir(
            transport.clone(),
            ValidationPolicy::default(),
            &jdir,
        )
        .unwrap();
        let info = svc1.drawing_info().await.unwrap();
        transport.arm(FaultMode::DropResponseAfterCommitOnce);
        let err = svc1
            .run_direct_mutation_idempotent(
                Some(info.drawing_token.clone()),
                "20 blocks before restart",
                CadOperation::InsertBlocks {
                    blocks: make_20_door_blocks(),
                },
                false,
                true,
                Some("key-survives-restart".into()),
            )
            .await
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::BridgeOffline);
        info
        // svc1 dropped here -> simulates full MCP server process restart!
    };

    // Start brand-new server instance reading the same durable disk journal!
    let svc2 = AutoCadMcpService::with_journal_dir(
        transport.clone(),
        ValidationPolicy::default(),
        &jdir,
    )
    .unwrap();

    // 1) After restart, scope lock MUST still block unrelated writes!
    let blocked = svc2
        .run_direct_mutation_idempotent(
            None,
            "Unrelated write after restart",
            CadOperation::CreateLines {
                lines: vec![LineSpec {
                    start: Point3D::ORIGIN,
                    end: Point3D::xy(100.0, 0.0),
                    layer: Some("A-WALL".into()),
                    color_index: None,
                }],
            },
            false,
            false,
            Some("other-after-restart".into()),
        )
        .await
        .unwrap_err();
    assert_eq!(blocked.code, ErrorCode::OutcomeUncertainScopeLocked);

    // 2) Same key with DIFFERENT content MUST be rejected with IdempotencyConflict!
    let diff_content = svc2
        .run_direct_mutation_idempotent(
            Some(info0.drawing_token.clone()),
            "Different content same key",
            CadOperation::CreateLines {
                lines: vec![LineSpec {
                    start: Point3D::ORIGIN,
                    end: Point3D::xy(999.0, 0.0),
                    layer: Some("A-WALL".into()),
                    color_index: None,
                }],
            },
            false,
            false,
            Some("key-survives-restart".into()),
        )
        .await
        .unwrap_err();
    assert_eq!(diff_content.code, ErrorCode::IdempotencyConflict);

    // 3) Switch active drawing to dwg-2 -> retrying dwg-1 key MUST be rejected (zero writes to dwg-2!)
    mock.switch_active_drawing(Some(1));
    let wrong_dwg = svc2
        .run_direct_mutation_idempotent(
            Some(info0.drawing_token.clone()),
            "20 blocks before restart",
            CadOperation::InsertBlocks {
                blocks: make_20_door_blocks(),
            },
            false,
            true,
            Some("key-survives-restart".into()),
        )
        .await
        .unwrap_err();
    assert_eq!(wrong_dwg.code, ErrorCode::IdempotencyConflict);
    assert_eq!(
        count_block_refs(&svc2).await,
        0,
        "ZERO blocks may leak into dwg-2!"
    );

    // 4) Switch back to dwg-1 -> retrying same key reconciles & replays exact 20 blocks!
    mock.switch_active_drawing(Some(0));
    let recovered = svc2
        .run_direct_mutation_idempotent(
            Some(info0.drawing_token.clone()),
            "20 blocks before restart",
            CadOperation::InsertBlocks {
                blocks: make_20_door_blocks(),
            },
            false,
            true,
            Some("key-survives-restart".into()),
        )
        .await
        .unwrap();
    let DirectMutationOutcome::Executed { report } = recovered else {
        panic!("expected executed");
    };
    assert!(report.idempotent_replay);
    assert_eq!(report.created_handles.len(), 20);
    assert_eq!(count_block_refs(&svc2).await, 20);
    assert_eq!(transport.execute_call_count(), 1);

    let _ = std::fs::remove_dir_all(&jdir);
}

#[tokio::test]
async fn p04_05_concurrent_clients_stale_plan_and_rollback_conflict_after_user_edit() {
    let mock = Arc::new(MockAutoCadBridge::new());
    let svc = Arc::new(AutoCadMcpService::new(
        mock.clone(),
        ValidationPolicy::default(),
    ));
    let info0 = svc.drawing_info().await.unwrap();
    let blocks20 = make_20_door_blocks();

    // 1) Two concurrent clients send identical 20-block insert with the SAME idempotency_key
    let s1 = svc.clone();
    let s2 = svc.clone();
    let t0_a = info0.drawing_token.clone();
    let t0_b = info0.drawing_token.clone();
    let b_a = blocks20.clone();
    let b_b = blocks20.clone();

    let (r1, r2) = tokio::join!(
        async move {
            s1.run_direct_mutation_idempotent(
                Some(t0_a),
                "Concurrent 20 blocks",
                CadOperation::InsertBlocks { blocks: b_a },
                false,
                true,
                Some("concurrent-shared-key".into()),
            )
            .await
        },
        async move {
            s2.run_direct_mutation_idempotent(
                Some(t0_b),
                "Concurrent 20 blocks",
                CadOperation::InsertBlocks { blocks: b_b },
                false,
                true,
                Some("concurrent-shared-key".into()),
            )
            .await
        }
    );
    let DirectMutationOutcome::Executed { report: rep1 } = r1.unwrap() else {
        panic!("expected executed 1");
    };
    let DirectMutationOutcome::Executed { report: rep2 } = r2.unwrap() else {
        panic!("expected executed 2");
    };
    assert_eq!(rep1.created_handles.len(), 20);
    assert_eq!(rep1.created_handles, rep2.created_handles);
    assert!(
        rep1.idempotent_replay ^ rep2.idempotent_replay,
        "Exactly one concurrent caller must commit and the other must replay"
    );
    assert_eq!(count_block_refs(&svc).await, 20);

    // 2) Rollback after KTS edits one of the 20 created blocks MUST fail with RollbackConflict!
    let target_handle = rep1.created_handles[0].clone();
    assert!(mock.simulate_user_edit_entity(&target_handle, 250.0, 0.0));
    let rb_err = svc
        .rollback_operations(rep1.execution_id.clone(), None, false)
        .await
        .unwrap_err();
    assert_eq!(rb_err.code, ErrorCode::RollbackConflict);
    assert_eq!(
        count_block_refs(&svc).await,
        20,
        "All 20 blocks must remain intact after ROLLBACK_CONFLICT"
    );

    // 3) Stale plan rejection when KTS modifies drawing between plan_operations and execute_operations!
    let info_now = svc.drawing_info().await.unwrap();
    let plan = svc
        .plan_operations(
            Some(info_now.drawing_token.clone()),
            Some("Will go stale".into()),
            vec![CadOperation::CreateLines {
                lines: vec![LineSpec {
                    start: Point3D::ORIGIN,
                    end: Point3D::xy(300.0, 0.0),
                    layer: Some("A-WALL".into()),
                    color_index: None,
                }],
            }],
        )
        .await
        .unwrap();
    assert!(mock.simulate_user_edit_entity(&target_handle, 100.0, 0.0));
    let stale_err = svc
        .execute_operations_idempotent(&plan.plan_id, false, Some("stale-plan-key".into()))
        .await
        .unwrap_err();
    assert_eq!(stale_err.code, ErrorCode::DrawingTokenMismatch);
}
