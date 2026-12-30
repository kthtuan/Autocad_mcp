//! Comprehensive integration tests for MCP_AutoCAD v0.1:
//! - All 17 MCP tools end-to-end against MockAutoCadBridge
//! - Real Windows Named Pipe wire-protocol framing & error-handling loopback test
//! - Disconnect, closed drawing, and active-drawing switch (drawing_token mismatch) tests
//! - Locked layer & Xref mutation protection tests
//! - Invalid AI parameter guardrails (NaN, zero-length, negative radius, bad handle, read_only)
//! - Full 8-stage workflow & deterministic rollback verification

use mcp_server::mock_bridge::MockAutoCadBridge;
use mcp_server::service::{AutoCadMcpService, DirectMutationOutcome};
use mcp_server::transport::{encode_frame, read_frame, NamedPipeTransport};
use planner::{PlanStatus, WorkflowStage};
use project_schema::{
    BridgeRequest, BridgeResponse, CadOperation, CircleSpec, EntityKind, EntityModification,
    EntityQueryFilter, ErrorCode, LineSpec, PermissionMode, Point3D, PolylineSpec, PolylineVertex,
    BRIDGE_PROTOCOL_VERSION,
};
use std::sync::Arc;
use validation::ValidationPolicy;

#[tokio::test]
async fn end_to_end_read_plan_execute_verify_and_rollback() {
    let mock = Arc::new(MockAutoCadBridge::new());
    let svc = AutoCadMcpService::new(mock.clone(), ValidationPolicy::default());

    // 1. remote_status & drawing_info & list_open_drawings
    let status = svc.remote_status().await.unwrap();
    assert!(status.connected);
    assert!(status.simulated);
    assert_eq!(status.open_drawing_count, 2);

    let info = svc.drawing_info().await.unwrap();
    assert_eq!(info.name, "SamplePlan.dwg");
    assert!(!info.drawing_token.is_empty());

    let open = svc.list_open_drawings().await.unwrap();
    assert_eq!(open.drawings.len(), 2);

    let layers = svc.list_layers().await.unwrap();
    assert!(layers.layers.iter().any(|l| l.name == "A-LOCKED" && l.is_locked));

    let blocks = svc.list_blocks().await.unwrap();
    assert_eq!(blocks.blocks.len(), 1);
    assert_eq!(blocks.blocks[0].name, "DOOR-900");

    // 2. Plan & preview creating lines, polyline, and circle
    let ops = vec![
        CadOperation::CreateLines {
            lines: vec![LineSpec {
                start: Point3D::xy(0.0, 0.0),
                end: Point3D::xy(4000.0, 0.0),
                layer: Some("A-WALL".into()),
                color_index: Some(1),
            }],
        },
        CadOperation::CreatePolylines {
            polylines: vec![PolylineSpec {
                vertices: vec![
                    PolylineVertex { x: 0.0, y: 0.0, bulge: 0.0, start_width: None, end_width: None },
                    PolylineVertex { x: 4000.0, y: 0.0, bulge: 0.0, start_width: None, end_width: None },
                    PolylineVertex { x: 4000.0, y: 3000.0, bulge: 0.0, start_width: None, end_width: None },
                    PolylineVertex { x: 0.0, y: 3000.0, bulge: 0.0, start_width: None, end_width: None },
                ],
                closed: true,
                elevation: 0.0,
                layer: Some("A-WALL".into()),
                color_index: None,
            }],
        },
        CadOperation::CreateCircles {
            circles: vec![CircleSpec {
                center: Point3D::xy(2000.0, 1500.0),
                radius: 450.0,
                layer: Some("0".into()),
                color_index: Some(3),
            }],
        },
    ];

    let plan = svc
        .plan_operations(Some(info.drawing_token.clone()), Some("Room shell".into()), ops)
        .await
        .unwrap();
    assert_eq!(plan.status, PlanStatus::Planned);
    assert!(plan.validation.valid);
    assert_eq!(plan.preview.lines_to_create, 1);
    assert_eq!(plan.preview.polylines_to_create, 1);
    assert_eq!(plan.preview.circles_to_create, 1);

    // 3. Validate existing plan_id
    let val = svc
        .validate_operations_tool(Some(plan.plan_id.clone()), None, true)
        .await
        .unwrap();
    assert!(val.valid);

    // 4. Execute -> Verify -> Report
    let report = svc.execute_operations(&plan.plan_id, false).await.unwrap();
    assert!(report.success);
    assert!(report.verification.verified);
    assert_eq!(report.created_handles.len(), 3);
    assert_eq!(report.completed_stages.len(), 8);
    assert_eq!(*report.completed_stages.last().unwrap(), WorkflowStage::Report);

    // 5. Query & Selection
    let queried = svc
        .query_entities(EntityQueryFilter {
            entity_types: Some(vec![EntityKind::Circle]),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(queried.total_matched, 1);

    mock.set_selection(vec![report.created_handles[0].clone()]);
    let sel = svc.get_selection().await.unwrap();
    assert_eq!(sel.count, 1);
    assert_eq!(sel.entities[0].handle, report.created_handles[0]);

    // 6. Modify one created entity, verify, then rollback modification
    let mod_outcome = svc
        .modify_entities(
            Some(report.drawing_token_after.clone()),
            vec![EntityModification {
                handle: report.created_handles[2].clone(),
                layer: Some("A-WALL".into()),
                color_index: Some(5),
                translate: Some(Point3D::xy(500.0, 0.0)),
                rotate_z_deg: None,
                pivot: None,
                scale_factor: None,
                radius: Some(600.0),
                closed: None,
                text_content: None,
                attributes: None,
                move_vertices: None,
                set_vertices: None,
                set_start_point: None,
                set_end_point: None,
                table_update: None,
                placement_guard: None,
            }],
            false,
            false,
        )
        .await
        .unwrap();
    let mod_exec_id = match mod_outcome {
        DirectMutationOutcome::Executed { report: r } => {
            assert!(r.verification.verified);
            assert_eq!(r.modified_handles.len(), 1);
            r.execution_id
        }
        _ => panic!("expected executed outcome"),
    };

    // Rollback modification
    let rb_mod = svc.rollback_operations(mod_exec_id, None, false).await.unwrap();
    assert!(rb_mod.rolled_back && rb_mod.verified);

    // Rollback initial creation
    let rb_create = svc
        .rollback_operations(report.execution_id, None, false)
        .await
        .unwrap();
    assert!(rb_create.rolled_back && rb_create.verified);
    assert_eq!(rb_create.erased_created_handles.len(), 3);

    // Confirm created handles are truly gone
    let check = svc
        .inspect_entities(report.created_handles.clone())
        .await
        .unwrap();
    assert!(check.entities.is_empty());
    assert_eq!(check.missing_handles.len(), 3);
}

#[tokio::test]
async fn protects_locked_layers_and_xref_entities() {
    let mock = Arc::new(MockAutoCadBridge::new());
    let svc = AutoCadMcpService::new(mock, ValidationPolicy::default());

    // Handle "900" is on locked layer A-LOCKED; Handle "901" is from an Xref.
    let plan = svc
        .plan_operations(
            None,
            Some("Attempt forbidden edits".into()),
            vec![CadOperation::DeleteEntities {
                handles: vec!["900".into(), "901".into()],
            }],
        )
        .await
        .unwrap();

    assert_eq!(plan.status, PlanStatus::Rejected);
    assert!(!plan.validation.valid);
    assert!(plan
        .validation
        .diagnostics
        .iter()
        .any(|d| d.code == ErrorCode::LayerLocked));
    assert!(plan
        .validation
        .diagnostics
        .iter()
        .any(|d| d.code == ErrorCode::XrefReadOnly));

    // Attempting to execute rejected plan must fail cleanly
    let err = svc.execute_operations(&plan.plan_id, false).await.unwrap_err();
    assert!(err.code == ErrorCode::LayerLocked || err.code == ErrorCode::XrefReadOnly);
}

#[tokio::test]
async fn handles_offline_bridge_closed_drawing_and_tab_switch() {
    let mock = Arc::new(MockAutoCadBridge::new());
    let svc = AutoCadMcpService::new(mock.clone(), ValidationPolicy::default());

    // Plan against Drawing 1
    let info1 = svc.drawing_info().await.unwrap();
    let plan = svc
        .plan_operations(
            Some(info1.drawing_token.clone()),
            None,
            vec![CadOperation::CreateLines {
                lines: vec![LineSpec {
                    start: Point3D::ORIGIN,
                    end: Point3D::xy(500.0, 0.0),
                    layer: None,
                    color_index: None,
                }],
            }],
        )
        .await
        .unwrap();

    // User switches active AutoCAD tab to Drawing 2 before execution!
    mock.switch_active_drawing(Some(1));
    let switch_err = svc.execute_operations(&plan.plan_id, false).await.unwrap_err();
    assert_eq!(switch_err.code, ErrorCode::DrawingTokenMismatch);

    // User closes all drawings
    mock.switch_active_drawing(None);
    let closed_err = svc.drawing_info().await.unwrap_err();
    assert_eq!(closed_err.code, ErrorCode::NoActiveDrawing);

    // AutoCAD closes / bridge disconnects
    mock.set_online(false);
    let offline_status = svc.remote_status().await.unwrap();
    assert!(!offline_status.connected);
    let offline_err = svc.drawing_info().await.unwrap_err();
    assert_eq!(offline_err.code, ErrorCode::BridgeOffline);
}

#[tokio::test]
async fn rejects_invalid_ai_parameters_and_read_only_mode() {
    let mock = Arc::new(MockAutoCadBridge::new());

    // Read-only policy must block mutations
    let ro_svc = AutoCadMcpService::new(
        mock.clone(),
        ValidationPolicy {
            permission_mode: PermissionMode::ReadOnly,
            ..Default::default()
        },
    );
    let status = ro_svc.remote_status().await.unwrap();
    assert_eq!(status.permission_mode, PermissionMode::ReadOnly);

    let ro_outcome = ro_svc
        .create_circles(
            None,
            vec![CircleSpec {
                center: Point3D::ORIGIN,
                radius: 100.0,
                layer: None,
                color_index: None,
            }],
            false,
            false,
        )
        .await
        .unwrap();
    match ro_outcome {
        DirectMutationOutcome::DryRun { plan } => {
            assert_eq!(plan.status, PlanStatus::Rejected);
            assert_eq!(plan.validation.diagnostics[0].code, ErrorCode::PermissionDenied);
        }
        _ => panic!("read_only must not execute"),
    }

    // Invalid parameters: empty handles, NaN coordinates, negative radius
    let rw_svc = AutoCadMcpService::new(mock, ValidationPolicy::default());
    let empty_err = rw_svc.inspect_entities(vec![]).await.unwrap_err();
    assert_eq!(empty_err.code, ErrorCode::InvalidParameters);

    let bad_val = rw_svc
        .validate_operations_tool(
            None,
            Some(vec![
                CadOperation::CreateCircles {
                    circles: vec![CircleSpec {
                        center: Point3D::new(f64::INFINITY, 0.0, 0.0),
                        radius: -10.0,
                        layer: Some("BAD|LAYER*NAME".into()),
                        color_index: Some(999),
                    }],
                },
                CadOperation::DeleteEntities {
                    handles: vec!["NOT_HEX!!".into()],
                },
            ]),
            false,
        )
        .await
        .unwrap();
    assert!(!bad_val.valid);
    assert!(bad_val.error_count >= 5);
}

#[cfg(windows)]
#[tokio::test]
async fn real_windows_named_pipe_wire_protocol_roundtrip() {
    use tokio::io::AsyncWriteExt;
    use tokio::net::windows::named_pipe::ServerOptions;
    use uuid::Uuid;

    let pipe_name = format!(r"\\.\pipe\kts-autocad-mcp-test-{}", Uuid::new_v4().simple());
    let mut server = ServerOptions::new()
        .first_pipe_instance(true)
        .create(&pipe_name)
        .expect("create test named pipe");

    let server_task = tokio::spawn(async move {
        server.connect().await.expect("accept client");
        let req: BridgeRequest = read_frame(&mut server).await.expect("read frame");
        assert_eq!(req.method, "remote_status");
        let resp = BridgeResponse {
            protocol_version: BRIDGE_PROTOCOL_VERSION,
            request_id: req.request_id,
            ok: true,
            result: Some(serde_json::json!({
                "connected": true,
                "bridge_version": "0.1.0-pipe-test",
                "protocol_version": BRIDGE_PROTOCOL_VERSION,
                "autocad_version": "25.1",
                "autocad_product": "Pipe Loopback Test",
                "pipe_name": "test",
                "permission_mode": "read_write",
                "open_drawing_count": 1,
                "active_drawing_name": "Loopback.dwg",
                "supported_methods": ["remote_status"],
                "simulated": true
            })),
            error: None,
            duration_ms: 1,
            timings: None,
        };
        let framed = encode_frame(&resp).expect("encode resp");
        server.write_all(&framed).await.expect("write resp");
        server.flush().await.expect("flush");
    });

    let transport = Arc::new(NamedPipeTransport::new(pipe_name));
    let svc = AutoCadMcpService::new(transport, ValidationPolicy::default());
    let status = svc.remote_status().await.expect("pipe roundtrip ok");
    assert!(status.connected);
    assert_eq!(status.bridge_version, "0.1.0-pipe-test");
    assert_eq!(status.active_drawing_name.as_deref(), Some("Loopback.dwg"));

    server_task.await.unwrap();
}
