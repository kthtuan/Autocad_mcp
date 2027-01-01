//! Alpha.13.1 Group C Reproduction & Verification Suite (TDD: written BEFORE fixing idempotency.rs).
//!
//! Reproduces Group C findings from Review_MCP_AutoCAD_alpha13_2026-12-31.md:
//!   C1. Unwritable or corrupted persistent journal MUST fail-closed for writes (NEVER silently fall
//!       back to volatile in-memory mode!), while keeping read-only tools operational for reconciliation.
//!   C2. Two independent `AutoCadMcpService` server instances (simulating two separate processes)
//!       sharing the SAME on-disk journal directory + shared bridge MUST serialize/deduplicate writes
//!       using cross-process disk lock + reload so zero duplicate entities occur.
//!   C3. Atomic replacement on Windows (`MoveFileExW`) never deletes the live journal before commit.

use std::sync::Arc;

use mcp_server::idempotency::WriteJournal;
use mcp_server::mock_bridge::MockAutoCadBridge;
use mcp_server::service::{AutoCadMcpService, DirectMutationOutcome};
use project_schema::{CadOperation, EntityKind, EntityQueryFilter, ErrorCode, LineSpec, Point3D};
use validation::ValidationPolicy;

fn make_temp_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "kts-alpha13-1-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[tokio::test]
async fn c1_corrupted_journal_blocks_writes_but_keeps_reads_alive() {
    let jdir = make_temp_dir("corrupt");
    std::fs::write(jdir.join("write_journal.json"), b"{ CORRUPT JSON !!!").unwrap();

    let mock = Arc::new(MockAutoCadBridge::new());
    // Loading from a corrupted journal directory MUST produce a fail-closed write-blocked journal,
    // NEVER silently falling back to volatile in-memory writes!
    let journal = WriteJournal::from_dir_fail_closed(&jdir);
    assert!(
        journal.is_write_blocked(),
        "Corrupted journal MUST set write_blocked=true instead of falling back to in-memory!"
    );

    let svc = AutoCadMcpService::with_journal(mock.clone(), ValidationPolicy::default(), journal);

    // Reads MUST remain operational so operator/AI can inspect & reconcile!
    let info = svc
        .drawing_info()
        .await
        .expect("Read-only drawing_info must keep working when journal is degraded");
    assert!(!info.drawing_token.is_empty());

    // Writes MUST fail closed!
    let err = svc
        .run_direct_mutation_idempotent(
            Some(info.drawing_token.clone()),
            "Should be blocked on corrupted journal",
            CadOperation::CreateLines {
                lines: vec![LineSpec {
                    start: Point3D::ORIGIN,
                    end: Point3D::xy(1000.0, 0.0),
                    layer: Some("0".into()),
                    color_index: None,
                }],
            },
            false,
            false,
            Some("blocked-corrupt-key".into()),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::InternalError);
    assert!(
        err.message.to_lowercase().contains("journal")
            || err.message.to_lowercase().contains("recovery"),
        "Error message must explain blocked journal recovery: {}",
        err.message
    );

    let _ = std::fs::remove_dir_all(&jdir);
}

#[tokio::test]
async fn c1b_unwritable_journal_path_blocks_writes_but_keeps_reads_alive() {
    // Point journal_dir at an existing REGULAR FILE so create_dir_all / journal creation fails!
    let tmp = make_temp_dir("unwritable");
    let blocker_file = tmp.join("not_a_directory");
    std::fs::write(&blocker_file, b"file-blocking-dir").unwrap();

    let mock = Arc::new(MockAutoCadBridge::new());
    let journal = WriteJournal::from_dir_fail_closed(&blocker_file);
    assert!(journal.is_write_blocked());

    let svc = AutoCadMcpService::with_journal(mock.clone(), ValidationPolicy::default(), journal);
    let info = svc.drawing_info().await.expect("Reads must still work");

    let err = svc
        .run_direct_mutation_idempotent(
            Some(info.drawing_token.clone()),
            "Blocked write on unwritable journal",
            CadOperation::CreateLines {
                lines: vec![LineSpec {
                    start: Point3D::ORIGIN,
                    end: Point3D::xy(500.0, 0.0),
                    layer: Some("0".into()),
                    color_index: None,
                }],
            },
            false,
            false,
            Some("blocked-unwritable-key".into()),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::InternalError);

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn c2_two_separate_server_instances_sharing_disk_journal_prevent_duplicates() {
    let jdir = make_temp_dir("two_servers");
    let mock = Arc::new(MockAutoCadBridge::new());

    // Two COMPLETELY SEPARATE service instances with their own WriteJournal handles pointing at the SAME jdir!
    let j1 = WriteJournal::from_dir(&jdir).unwrap();
    let j2 = WriteJournal::from_dir(&jdir).unwrap();
    let svc1 = Arc::new(AutoCadMcpService::with_journal(
        mock.clone(),
        ValidationPolicy::default(),
        j1,
    ));
    let svc2 = Arc::new(AutoCadMcpService::with_journal(
        mock.clone(),
        ValidationPolicy::default(),
        j2,
    ));

    let initial_lines = svc1
        .query_entities(EntityQueryFilter {
            entity_types: Some(vec![EntityKind::Line]),
            ..Default::default()
        })
        .await
        .unwrap()
        .entities
        .len();

    let info = svc1.drawing_info().await.unwrap();
    let op = CadOperation::CreateLines {
        lines: vec![LineSpec {
            start: Point3D::ORIGIN,
            end: Point3D::xy(2000.0, 0.0),
            layer: Some("0".into()),
            color_index: None,
        }],
    };

    // Server 1 commits key-shared-1
    let r1 = svc1
        .run_direct_mutation_idempotent(
            Some(info.drawing_token.clone()),
            "Two-server test",
            op.clone(),
            false,
            false,
            Some("two-server-shared-key".into()),
        )
        .await
        .unwrap();
    let DirectMutationOutcome::Executed { report: rep1 } = r1 else {
        panic!("expected executed on svc1");
    };
    assert!(!rep1.idempotent_replay);
    assert_eq!(rep1.created_handles.len(), 1);

    // Server 2 (separate in-memory map, SAME disk journal) retries SAME key -> MUST reload disk journal & replay!
    let r2 = svc2
        .run_direct_mutation_idempotent(
            Some(info.drawing_token.clone()),
            "Two-server test",
            op.clone(),
            false,
            false,
            Some("two-server-shared-key".into()),
        )
        .await
        .unwrap();
    let DirectMutationOutcome::Executed { report: rep2 } = r2 else {
        panic!("expected replay on svc2");
    };
    assert!(
        rep2.idempotent_replay,
        "Second independent server instance MUST reload shared disk journal and replay instead of duplicating!"
    );
    assert_eq!(rep1.created_handles, rep2.created_handles);

    // Verify exactly 1 new line added in drawing (zero duplicates across two servers!)
    let q = svc1
        .query_entities(EntityQueryFilter {
            entity_types: Some(vec![EntityKind::Line]),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(
        q.entities.len(),
        initial_lines + 1,
        "Expected exactly 1 new line, no duplicates across 2 server instances"
    );

    let _ = std::fs::remove_dir_all(&jdir);
}

#[tokio::test]
async fn c3_two_servers_concurrent_race_same_key_and_crashed_inflight_lock() {
    let jdir = make_temp_dir("two_servers_race");
    let mock = Arc::new(MockAutoCadBridge::new());
    let j1 = WriteJournal::from_dir(&jdir).unwrap();
    let j2 = WriteJournal::from_dir(&jdir).unwrap();
    let svc1 = Arc::new(AutoCadMcpService::with_journal(
        mock.clone(),
        ValidationPolicy::default(),
        j1,
    ));
    let svc2 = Arc::new(AutoCadMcpService::with_journal(
        mock.clone(),
        ValidationPolicy::default(),
        j2,
    ));

    let initial_lines = svc1
        .query_entities(EntityQueryFilter {
            entity_types: Some(vec![EntityKind::Line]),
            ..Default::default()
        })
        .await
        .unwrap()
        .entities
        .len();

    let info = svc1.drawing_info().await.unwrap();
    let op = CadOperation::CreateLines {
        lines: vec![LineSpec {
            start: Point3D::ORIGIN,
            end: Point3D::xy(1500.0, 500.0),
            layer: Some("0".into()),
            color_index: None,
        }],
    };

    // Race two independent server instances concurrently on the SAME idempotency_key!
    let (res1, res2) = tokio::join!(
        svc1.run_direct_mutation_idempotent(
            Some(info.drawing_token.clone()),
            "Concurrent race A",
            op.clone(),
            false,
            false,
            Some("race-shared-key".into()),
        ),
        svc2.run_direct_mutation_idempotent(
            Some(info.drawing_token.clone()),
            "Concurrent race B",
            op.clone(),
            false,
            false,
            Some("race-shared-key".into()),
        )
    );
    let DirectMutationOutcome::Executed { report: r1 } = res1.unwrap() else {
        panic!("expected executed on svc1");
    };
    let DirectMutationOutcome::Executed { report: r2 } = res2.unwrap() else {
        panic!("expected executed/replayed on svc2");
    };
    assert_ne!(
        r1.idempotent_replay, r2.idempotent_replay,
        "Exactly one racing server must execute and the other must replay via cross-process lock!"
    );
    assert_eq!(r1.created_handles, r2.created_handles);

    let after_lines = svc1
        .query_entities(EntityQueryFilter {
            entity_types: Some(vec![EntityKind::Line]),
            ..Default::default()
        })
        .await
        .unwrap()
        .entities
        .len();
    assert_eq!(after_lines, initial_lines + 1);

    // Simulate Server 1 abruptly dying mid-flight (leaving InFlight record on disk while OS releases lock):
    let mut crashed_rec = svc1.operation_journal().get("race-shared-key").unwrap();
    crashed_rec.idempotency_key = "crashed-inflight-key".into();
    crashed_rec.execution_id = "exec-crashed-1".into();
    crashed_rec.state = mcp_server::idempotency::OperationState::InFlight;
    crashed_rec.committed_in_cad_session = false;
    crashed_rec.batch_result = None;
    svc1.operation_journal().upsert(crashed_rec).unwrap();

    // Server 2 attempts a DIFFERENT write on the same drawing -> MUST reload disk, promote InFlight
    // to UncertainPendingReconciliation, and BLOCK the new write!
    let fresh_tok = svc2.drawing_info().await.unwrap().drawing_token;
    let blocked = svc2
        .run_direct_mutation_idempotent(
            Some(fresh_tok),
            "Blocked by crashed peer InFlight",
            CadOperation::CreateLines {
                lines: vec![LineSpec {
                    start: Point3D::ORIGIN,
                    end: Point3D::xy(300.0, 0.0),
                    layer: Some("0".into()),
                    color_index: None,
                }],
            },
            false,
            false,
            Some("new-key-after-peer-crash".into()),
        )
        .await
        .unwrap_err();
    assert_eq!(blocked.code, ErrorCode::OutcomeUncertainScopeLocked);

    let _ = std::fs::remove_dir_all(&jdir);
}
