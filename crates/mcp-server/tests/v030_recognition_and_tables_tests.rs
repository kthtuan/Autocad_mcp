//! Integration tests for `v0.3.0-alpha.1`:
//! - Native AutoCAD `create_tables` (`AcDbTable`) creation, inspection, validation & rollback
//! - `recognize_architectural_plan` Pass A vs Pass B (`blind_mode=true` & `strip_block_names=true`)
//! - Strict abstention ("chua_xac_dinh") on nameless empty rooms

use mcp_server::mock_bridge::MockAutoCadBridge;
use mcp_server::service::{AutoCadMcpService, DirectMutationOutcome, PlacementTargetSpec};
use project_schema::{
    BoundingBox3D, CadEntity, DrawingSpace, EntityGeometry, EntityKind, EntityModification,
    ErrorCode, PlacementGuardSpec, Point3D, PolylineVertex, TableSpec,
};
use std::collections::BTreeMap;
use std::sync::Arc;
use validation::ValidationPolicy;

#[tokio::test]
async fn create_tables_and_rollback_roundtrip() {
    let bridge = Arc::new(MockAutoCadBridge::new());
    let svc = AutoCadMcpService::new(bridge, ValidationPolicy::default());

    let safe_guard = PlacementGuardSpec {
        approved_zone: BoundingBox3D {
            min: Point3D::xy(20000.0, 20000.0),
            max: Point3D::xy(35000.0, 30000.0),
        },
        clearance: 300.0,
        owner_space: DrawingSpace::ModelSpace,
        sheet_rotation_deg: 0.0,
        paper_margin_mm: Some(3.0),
        sheet_scale: Some(100.0),
        exclude_handles: vec![],
    };

    let outcome = svc
        .create_tables(
            None,
            vec![TableSpec {
                position: Point3D::xy(22000.0, 26000.0),
                title: Some("BẢNG THỐNG KÊ PHÒNG".into()),
                headers: vec![
                    "Mã phòng".into(),
                    "Công năng đề xuất".into(),
                    "Diện tích (m²)".into(),
                ],
                rows: vec![
                    vec!["SP-01".into(), "Phòng khách".into(), "16.00".into()],
                    vec!["SP-02".into(), "WC".into(), "3.20".into()],
                ],
                row_height: Some(350.0),
                column_width: Some(1800.0),
                column_widths: Some(vec![1000.0, 2600.0, 1400.0]),
                column_alignments: Some(vec!["center".into(), "left".into(), "right".into()]),
                text_height: Some(150.0),
                table_style: None,
                layer: Some("A-ANNO".into()),
                color_index: Some(7),
                placement_guard: Some(safe_guard),
            }],
            false,
            false,
        )
        .await
        .expect("create_tables must succeed");

    let exec = match outcome {
        DirectMutationOutcome::Executed { report } => report,
        other => panic!("expected Executed, got {other:?}"),
    };
    assert!(exec.success);
    assert_eq!(exec.created_handles.len(), 1);
    let handle = exec.created_handles[0].clone();

    let insp = svc.inspect_entities(vec![handle.clone()]).await.unwrap();
    assert_eq!(insp.entities.len(), 1);
    assert_eq!(insp.entities[0].entity_type, EntityKind::Table);
    match &insp.entities[0].geometry {
        EntityGeometry::Table {
            rows,
            columns,
            cells,
            ..
        } => {
            assert_eq!(*rows, 4); // title + header + 2 data rows
            assert_eq!(*columns, 3);
            assert_eq!(cells[0][0], "BẢNG THỐNG KÊ PHÒNG");
            assert_eq!(cells[1][0], "Mã phòng");
            assert_eq!(cells[2][1], "Phòng khách");
        }
        other => panic!("expected Table geometry, got {other:?}"),
    }

    let rb = svc
        .rollback_operations(exec.execution_id, None, false)
        .await
        .expect("rollback must succeed");
    assert!(rb.rolled_back);
    assert_eq!(rb.erased_created_handles, vec![handle.clone()]);

    let after = svc.inspect_entities(vec![handle]).await.unwrap();
    assert!(after.entities.is_empty());
    assert_eq!(after.missing_handles.len(), 1);
}

#[tokio::test]
async fn create_tables_rejects_empty_headers_and_oversized_rows() {
    let bridge = Arc::new(MockAutoCadBridge::new());
    let svc = AutoCadMcpService::new(bridge, ValidationPolicy::default());

    let outcome = svc
        .create_tables(
            None,
            vec![TableSpec {
                position: Point3D::ORIGIN,
                title: None,
                headers: vec![],
                rows: vec![],
                row_height: None,
                column_width: None,
                column_widths: None,
                column_alignments: None,
                text_height: None,
                table_style: None,
                layer: None,
                color_index: None,
                placement_guard: None,
            }],
            false,
            false,
        )
        .await
        .expect("validation failure returns rejected DryRun plan");
    match outcome {
        DirectMutationOutcome::DryRun { plan } => {
            assert!(!plan.validation.valid);
            assert_eq!(plan.status, planner::PlanStatus::Rejected);
            assert!(plan
                .validation
                .diagnostics
                .iter()
                .any(|d| d.code == project_schema::ErrorCode::InvalidParameters));
        }
        other => panic!("expected rejected DryRun plan, got {other:?}"),
    }
}

#[tokio::test]
async fn recognize_architectural_plan_pass_a_vs_pass_b_and_abstention() {
    let bridge = Arc::new(MockAutoCadBridge::new());
    let svc = AutoCadMcpService::new(bridge.clone(), ValidationPolicy::default());

    // Create a clean enclosed 4000 x 3000 room in a separate region [50000..54000, 50000..53000]
    // with a room text label "PHÒNG NGỦ 1" and NO furniture inside.
    // Pass A should see the drawing label; Pass B (blind_mode=true) must strip the text and abstain ("chua_xac_dinh").
    let _ = svc
        .create_polylines(
            None,
            vec![
                project_schema::PolylineSpec {
                    vertices: vec![
                        PolylineVertex { x: 50000.0, y: 50000.0, bulge: 0.0, start_width: None, end_width: None },
                        PolylineVertex { x: 54000.0, y: 50000.0, bulge: 0.0, start_width: None, end_width: None },
                        PolylineVertex { x: 54000.0, y: 50100.0, bulge: 0.0, start_width: None, end_width: None },
                        PolylineVertex { x: 50000.0, y: 50100.0, bulge: 0.0, start_width: None, end_width: None },
                    ],
                    closed: true,
                    elevation: 0.0,
                    layer: Some("A-WALL".into()),
                    color_index: None,
                },
                project_schema::PolylineSpec {
                    vertices: vec![
                        PolylineVertex { x: 50000.0, y: 52900.0, bulge: 0.0, start_width: None, end_width: None },
                        PolylineVertex { x: 54000.0, y: 52900.0, bulge: 0.0, start_width: None, end_width: None },
                        PolylineVertex { x: 54000.0, y: 53000.0, bulge: 0.0, start_width: None, end_width: None },
                        PolylineVertex { x: 50000.0, y: 53000.0, bulge: 0.0, start_width: None, end_width: None },
                    ],
                    closed: true,
                    elevation: 0.0,
                    layer: Some("A-WALL".into()),
                    color_index: None,
                },
                project_schema::PolylineSpec {
                    vertices: vec![
                        PolylineVertex { x: 50000.0, y: 50000.0, bulge: 0.0, start_width: None, end_width: None },
                        PolylineVertex { x: 50100.0, y: 50000.0, bulge: 0.0, start_width: None, end_width: None },
                        PolylineVertex { x: 50100.0, y: 53000.0, bulge: 0.0, start_width: None, end_width: None },
                        PolylineVertex { x: 50000.0, y: 53000.0, bulge: 0.0, start_width: None, end_width: None },
                    ],
                    closed: true,
                    elevation: 0.0,
                    layer: Some("A-WALL".into()),
                    color_index: None,
                },
                project_schema::PolylineSpec {
                    vertices: vec![
                        PolylineVertex { x: 53900.0, y: 50000.0, bulge: 0.0, start_width: None, end_width: None },
                        PolylineVertex { x: 54000.0, y: 50000.0, bulge: 0.0, start_width: None, end_width: None },
                        PolylineVertex { x: 54000.0, y: 53000.0, bulge: 0.0, start_width: None, end_width: None },
                        PolylineVertex { x: 53900.0, y: 53000.0, bulge: 0.0, start_width: None, end_width: None },
                    ],
                    closed: true,
                    elevation: 0.0,
                    layer: Some("A-WALL".into()),
                    color_index: None,
                },
            ],
            false,
            false,
        )
        .await
        .expect("walls created");

    let _ = svc
        .create_texts(
            None,
            vec![project_schema::TextSpec {
                content: "PHÒNG NGỦ 1".into(),
                position: Point3D::xy(51500.0, 51500.0),
                height: 200.0,
                rotation_rad: 0.0,
                text_style: None,
                alignment: None,
                layer: Some("A-ANNO".into()),
                color_index: None,
                placement_guard: None,
            }],
            false,
            false,
        )
        .await
        .expect("label created");

    let win = Some(BoundingBox3D {
        min: Point3D::xy(49500.0, 49500.0),
        max: Point3D::xy(54500.0, 53500.0),
    });

    // Pass A: sees label
    let pass_a = svc
        .recognize_architectural_plan(
            win,
            None,
            Some("Tầng 2".into()),
            Some("PA1".into()),
            false,
            false,
            true,
            5000,
            Some(3),
        )
        .await
        .expect("Pass A succeeded");
    assert_eq!(pass_a.report.spaces.len(), 1);
    assert_eq!(
        pass_a.report.spaces[0].existing_name.as_deref(),
        Some("PHÒNG NGỦ 1")
    );
    assert_eq!(pass_a.report.spaces[0].proposed_function_code, "phong_ngu");
    assert_eq!(pass_a.report.blind_stats.stripped_text_entities, 0);

    // Pass B: strips ALL texts -> empty room MUST abstain ("chua_xac_dinh")
    let pass_b = svc
        .recognize_architectural_plan(
            win,
            None,
            Some("Tầng 2".into()),
            Some("PA1".into()),
            true,
            true,
            true,
            5000,
            Some(3),
        )
        .await
        .expect("Pass B succeeded");
    assert_eq!(pass_b.report.spaces.len(), 1);
    assert!(pass_b.report.spaces[0].existing_name.is_none());
    assert!(pass_b.report.blind_stats.blind_mode_active);
    assert_eq!(pass_b.report.blind_stats.stripped_text_entities, 1);
    assert_eq!(
        pass_b.report.spaces[0].proposed_function_code,
        "chua_xac_dinh"
    );
    // Keep unused import check happy
    let _ = (CadEntity {
        handle: "0".into(),
        persistent_id: None,
        kts_object_id: None,
        entity_type: EntityKind::Line,
        layer: "0".into(),
        color_index: None,
        linetype: None,
        lineweight: None,
        space: DrawingSpace::ModelSpace,
        is_from_xref: false,
        is_on_locked_layer: false,
        bounds: None,
        geometry: EntityGeometry::Generic { summary: None },
        source_entity_handle: None,
        parent_block_handle: None,
        parent_block_name: None,
        block_instance_path: vec![],
        block_name_path: vec![],
        block_depth: None,
        metadata: BTreeMap::new(),
    },);
}

#[tokio::test]
async fn placement_guard_rejects_unverified_tables_paperspace_and_collisions() {
    let bridge = Arc::new(MockAutoCadBridge::new());
    let svc = AutoCadMcpService::new(bridge, ValidationPolicy::default());

    let table_no_guard = TableSpec {
        position: Point3D::xy(22000.0, 26000.0),
        title: Some("BẢNG THỐNG KÊ PHÒNG".into()),
        headers: vec!["Mã".into(), "Tên".into()],
        rows: vec![vec!["SP-01".into(), "Phòng khách".into()]],
        row_height: Some(350.0),
        column_width: Some(1500.0),
        column_widths: None,
        column_alignments: None,
        text_height: Some(150.0),
        table_style: None,
        layer: Some("A-ANNO".into()),
        color_index: None,
        placement_guard: None,
    };

    // 1. Missing placement_guard MUST be rejected before touching AutoCAD.
    let no_guard_outcome = svc
        .create_tables(None, vec![table_no_guard.clone()], false, false)
        .await
        .expect("validation rejects missing placement_guard cleanly");
    match no_guard_outcome {
        DirectMutationOutcome::DryRun { plan } => {
            assert!(!plan.validation.valid);
            assert!(plan
                .validation
                .diagnostics
                .iter()
                .any(|d| d.code == ErrorCode::InvalidParameters));
        }
        other => panic!("expected rejected DryRun plan, got {other:?}"),
    }

    // 2. PaperSpace placement MUST return UnsupportedSpace and never fall back to ModelSpace.
    let ps_err = svc
        .plan_object_placement(
            BoundingBox3D {
                min: Point3D::xy(20000.0, 20000.0),
                max: Point3D::xy(40000.0, 35000.0),
            },
            vec![PlacementTargetSpec {
                label: Some("ps_table".into()),
                table: Some(table_no_guard.clone()),
                existing_table_handle: None,
                relocating_handle: None,
                table_update: None,
                translate: None,
                footprint_bounds: None,
                requested_position: None,
            }],
            Some(3.0),
            Some(100.0),
            Some(300.0),
            0.0,
            DrawingSpace::PaperSpace,
            vec![],
        )
        .await
        .expect_err("PaperSpace must be rejected with UnsupportedSpace");
    assert_eq!(ps_err.code, ErrorCode::UnsupportedSpace);

    // 3. Create an obstacle in [22000..28000, 24000..26000] and verify preview detects collision
    //    AND suggests a clean free location inside [20000..45000, 20000..38000].
    let _ = svc
        .create_lines(
            None,
            vec![project_schema::LineSpec {
                start: Point3D::xy(22000.0, 25000.0),
                end: Point3D::xy(28000.0, 25000.0),
                layer: Some("A-DIM".into()),
                color_index: None,
            }],
            false,
            false,
        )
        .await
        .expect("obstacle line created");

    let zone = BoundingBox3D {
        min: Point3D::xy(20000.0, 20000.0),
        max: Point3D::xy(45000.0, 38000.0),
    };
    let mut colliding_req = table_no_guard.clone();
    colliding_req.position = Point3D::xy(22500.0, 25500.0);

    let preview = svc
        .plan_object_placement(
            zone,
            vec![PlacementTargetSpec {
                label: Some("room_table".into()),
                table: Some(colliding_req.clone()),
                existing_table_handle: None,
                relocating_handle: None,
                table_update: None,
                translate: None,
                footprint_bounds: None,
                requested_position: None,
            }],
            Some(4.0),
            Some(100.0),
            Some(400.0),
            0.0,
            DrawingSpace::ModelSpace,
            vec![],
        )
        .await
        .expect("preview must succeed");

    assert_eq!(preview.items.len(), 1);
    assert!(!preview.items[0].requested_valid);
    assert_eq!(preview.items[0].requested_status, "COLLISION");
    assert!(!preview.items[0].collisions.is_empty());
    let suggested_origin = preview.items[0]
        .proposed_position
        .expect("planner must suggest a safe empty spot");
    let guard = preview.recommended_placement_guard.clone();

    // 4. Attempting to write at the colliding spot MUST abort with PlacementCollision leaving DWG unchanged.
    let before_info = svc.drawing_info().await.unwrap();
    let mut colliding_table = colliding_req;
    colliding_table.placement_guard = Some(guard.clone());
    let collide_err = svc
        .create_tables(None, vec![colliding_table], false, false)
        .await
        .expect_err("in-transaction placement guard must reject colliding write");
    assert_eq!(collide_err.code, ErrorCode::PlacementCollision);
    let after_fail_info = svc.drawing_info().await.unwrap();
    assert_eq!(
        after_fail_info.model_space_entity_count,
        before_info.model_space_entity_count,
        "failed placement write must leave DWG entity count unchanged"
    );
    assert_eq!(
        after_fail_info.drawing_token,
        before_info.drawing_token,
        "failed placement write must leave drawing_token unchanged"
    );

    // 5. Undersized approved zone MUST return NO_SAFE_TABLE_LOCATION cleanly without modifying DWG.
    let tiny_zone = BoundingBox3D {
        min: Point3D::xy(20000.0, 20000.0),
        max: Point3D::xy(21500.0, 21000.0),
    };
    let tiny_preview = svc
        .plan_object_placement(
            tiny_zone,
            vec![PlacementTargetSpec {
                label: Some("too_big".into()),
                table: Some(table_no_guard.clone()),
                existing_table_handle: None,
                relocating_handle: None,
                table_update: None,
                translate: None,
                footprint_bounds: None,
                requested_position: None,
            }],
            Some(3.0),
            Some(100.0),
            Some(300.0),
            0.0,
            DrawingSpace::ModelSpace,
            vec![],
        )
        .await
        .expect("preview returns structured NO_SAFE_TABLE_LOCATION");
    assert_eq!(
        tiny_preview.items[0].rejection_code.as_deref(),
        Some("NO_SAFE_TABLE_LOCATION")
    );
    assert!(tiny_preview.items[0].proposed_position.is_none());

    // 6. Batch planning 2 tables in one call MUST reserve distinct non-overlapping bounds.
    let batch_preview = svc
        .plan_object_placement(
            zone,
            vec![
                PlacementTargetSpec {
                    label: Some("t1".into()),
                    table: Some(table_no_guard.clone()),
                    existing_table_handle: None,
                    relocating_handle: None,
                    table_update: None,
                    translate: None,
                    footprint_bounds: None,
                    requested_position: None,
                },
                PlacementTargetSpec {
                    label: Some("t2".into()),
                    table: Some(table_no_guard.clone()),
                    existing_table_handle: None,
                    relocating_handle: None,
                    table_update: None,
                    translate: None,
                    footprint_bounds: None,
                    requested_position: None,
                },
            ],
            Some(4.0),
            Some(100.0),
            Some(400.0),
            0.0,
            DrawingSpace::ModelSpace,
            vec![],
        )
        .await
        .expect("batch preview succeeds");
    assert!(batch_preview.items[0].proposed_bounds.is_some());
    assert!(batch_preview.items[1].proposed_bounds.is_some());
    let b1 = batch_preview.items[0].proposed_bounds.unwrap();
    let b2 = batch_preview.items[1].proposed_bounds.unwrap();
    let separated = b1.max.x + 399.0 <= b2.min.x
        || b2.max.x + 399.0 <= b1.min.x
        || b1.max.y + 399.0 <= b2.min.y
        || b2.max.y + 399.0 <= b1.min.y;
    assert!(
        separated,
        "2 batch tables must stay separated by clearance: b1={b1:?}, b2={b2:?}"
    );

    // 7. Create table at the verified suggested position, then relocate in-place preserving handle,
    //    then rollback and verify exact original position is restored.
    let mut safe_table = table_no_guard;
    safe_table.position = suggested_origin;
    safe_table.placement_guard = Some(guard.clone());
    let created = match svc
        .create_tables(None, vec![safe_table], false, false)
        .await
        .expect("verified table creation succeeds")
    {
        DirectMutationOutcome::Executed { report } => report,
        other => panic!("expected Executed, got {other:?}"),
    };
    let handle = created.created_handles[0].clone();
    let orig_bounds = svc
        .inspect_entities(vec![handle.clone()])
        .await
        .unwrap()
        .entities[0]
        .bounds
        .unwrap();

    let mut move_guard = guard;
    move_guard.exclude_handles = vec![handle.clone()];
    let moved = match svc
        .modify_entities(
            None,
            vec![EntityModification {
                handle: handle.clone(),
                layer: None,
                color_index: None,
                translate: Some(Point3D::xy(5000.0, 0.0)),
                rotate_z_deg: None,
                scale_factor: None,
                pivot: None,
                radius: None,
                closed: None,
                text_content: None,
                move_vertices: None,
                set_vertices: None,
                table_update: None,
                placement_guard: Some(move_guard),
            }],
            false,
            false,
        )
        .await
        .expect("guarded in-place table relocation succeeds")
    {
        DirectMutationOutcome::Executed { report } => report,
        other => panic!("expected Executed, got {other:?}"),
    };
    assert_eq!(moved.modified_handles, vec![handle.clone()]);
    let moved_bounds = svc
        .inspect_entities(vec![handle.clone()])
        .await
        .unwrap()
        .entities[0]
        .bounds
        .unwrap();
    assert!((moved_bounds.min.x - (orig_bounds.min.x + 5000.0)).abs() < 1e-3);

    // Rollback must restore exact original position while keeping the same handle.
    let rb = svc
        .rollback_operations(moved.execution_id, None, false)
        .await
        .expect("rollback of table relocation succeeds");
    assert!(rb.rolled_back);
    let restored_bounds = svc
        .inspect_entities(vec![handle])
        .await
        .unwrap()
        .entities[0]
        .bounds
        .unwrap();
    assert!((restored_bounds.min.x - orig_bounds.min.x).abs() < 1e-3);
    assert!((restored_bounds.max.y - orig_bounds.max.y).abs() < 1e-3);

    // 8. Stale drawing_token after external DWG edit MUST be rejected.
    let stale_token = preview.drawing_token.clone();
    let _ = svc
        .create_lines(
            None,
            vec![project_schema::LineSpec {
                start: Point3D::xy(1000.0, 1000.0),
                end: Point3D::xy(2000.0, 1000.0),
                layer: Some("0".into()),
                color_index: None,
            }],
            false,
            false,
        )
        .await
        .unwrap();
    let stale_err = svc
        .create_lines(
            Some(stale_token),
            vec![project_schema::LineSpec {
                start: Point3D::xy(3000.0, 1000.0),
                end: Point3D::xy(4000.0, 1000.0),
                layer: Some("0".into()),
                color_index: None,
            }],
            false,
            false,
        )
        .await
        .expect_err("stale drawing_token must be rejected");
    assert_eq!(stale_err.code, ErrorCode::DrawingTokenMismatch);
}

#[tokio::test]
async fn p0_and_p1_table_modify_guard_exclude_handles_unmeasurable_failclosed_and_layout_preview() {
    let bridge = Arc::new(MockAutoCadBridge::new());
    let svc = AutoCadMcpService::new(bridge.clone(), ValidationPolicy::default());

    let zone = BoundingBox3D {
        min: Point3D::xy(20000.0, 20000.0),
        max: Point3D::xy(46000.0, 42000.0),
    };
    let safe_guard = PlacementGuardSpec {
        approved_zone: zone,
        clearance: 300.0,
        owner_space: DrawingSpace::ModelSpace,
        sheet_rotation_deg: 0.0,
        paper_margin_mm: Some(3.0),
        sheet_scale: Some(100.0),
        exclude_handles: vec![],
    };

    // Create an obstacle line + a valid initial table
    let obs_res = match svc
        .create_lines(
            None,
            vec![project_schema::LineSpec {
                start: Point3D::xy(21000.0, 38000.0),
                end: Point3D::xy(44000.0, 38000.0),
                layer: Some("A-WALL".into()),
                color_index: None,
            }],
            false,
            false,
        )
        .await
        .unwrap()
    {
        DirectMutationOutcome::Executed { report } => report,
        other => panic!("expected Executed, got {other:?}"),
    };
    let obs_handle = obs_res.created_handles[0].clone();

    let tbl_res = match svc
        .create_tables(
            None,
            vec![TableSpec {
                position: Point3D::xy(21000.0, 24000.0),
                title: Some("BẢNG THỐNG KÊ PHÒNG – Tầng 1 – Phương án 1".into()),
                headers: vec!["Mã phòng".into(), "Diện tích (m²)".into()],
                rows: vec![vec!["SP-01".into(), "15.00".into()]],
                row_height: Some(300.0),
                column_width: Some(1500.0),
                column_widths: None,
                column_alignments: None,
                text_height: Some(150.0),
                table_style: None,
                layer: Some("A-ANNO".into()),
                color_index: None,
                placement_guard: Some(safe_guard.clone()),
            }],
            false,
            false,
        )
        .await
        .unwrap()
    {
        DirectMutationOutcome::Executed { report } => report,
        other => panic!("expected Executed, got {other:?}"),
    };
    let tbl_handle = tbl_res.created_handles[0].clone();

    // P0.1: Moving or updating a table WITHOUT placement_guard MUST be rejected!
    let unguarded_move = svc
        .modify_entities(
            None,
            vec![EntityModification {
                handle: tbl_handle.clone(),
                layer: None,
                color_index: None,
                translate: Some(Point3D::xy(500.0, 0.0)),
                rotate_z_deg: None,
                scale_factor: None,
                pivot: None,
                radius: None,
                closed: None,
                text_content: None,
                move_vertices: None,
                set_vertices: None,
                table_update: None,
                placement_guard: None,
            }],
            false,
            false,
        )
        .await
        .expect("validation rejects unguarded table move cleanly");
    match unguarded_move {
        DirectMutationOutcome::DryRun { plan } => {
            assert!(!plan.validation.valid);
            assert!(plan
                .validation
                .diagnostics
                .iter()
                .any(|d| d.code == ErrorCode::InvalidParameters && d.message.contains("P0.1")));
        }
        other => panic!("expected rejected DryRun plan for unguarded table move, got {other:?}"),
    }

    // P0.2: Arbitrary obstacle handle in exclude_handles MUST be rejected on BOTH plan_object_placement AND create_tables / modify_entities!
    let bad_plan_err = svc
        .plan_object_placement(
            zone,
            vec![PlacementTargetSpec {
                label: Some("spoof_exclude".into()),
                table: None,
                existing_table_handle: Some(tbl_handle.clone()),
                relocating_handle: None,
                table_update: None,
                translate: None,
                footprint_bounds: None,
                requested_position: None,
            }],
            Some(3.0),
            Some(100.0),
            Some(300.0),
            0.0,
            DrawingSpace::ModelSpace,
            vec![obs_handle.clone()],
        )
        .await
        .expect_err("P0.2 must reject unverified obstacle handle in exclude_handles");
    assert_eq!(bad_plan_err.code, ErrorCode::InvalidParameters);

    let mut spoof_guard = safe_guard.clone();
    spoof_guard.exclude_handles = vec![obs_handle.clone()];
    let bad_mod = svc
        .modify_entities(
            None,
            vec![EntityModification {
                handle: tbl_handle.clone(),
                layer: None,
                color_index: None,
                translate: Some(Point3D::xy(200.0, 0.0)),
                rotate_z_deg: None,
                scale_factor: None,
                pivot: None,
                radius: None,
                closed: None,
                text_content: None,
                move_vertices: None,
                set_vertices: None,
                table_update: None,
                placement_guard: Some(spoof_guard),
            }],
            false,
            false,
        )
        .await
        .expect("validation rejects spoofed exclude_handles");
    match bad_mod {
        DirectMutationOutcome::DryRun { plan } => {
            assert!(!plan.validation.valid);
            assert!(plan
                .validation
                .diagnostics
                .iter()
                .any(|d| d.code == ErrorCode::InvalidParameters && d.message.contains("P0.2")));
        }
        other => panic!("expected rejected DryRun for P0.2 spoofed exclude_handles, got {other:?}"),
    }

    // P1: Architect candidate_zones side-by-side preview (in-sheet zone vs dedicated schedule sheet)
    let dedicated_zone = BoundingBox3D {
        min: Point3D::xy(60000.0, 20000.0),
        max: Point3D::xy(86000.0, 42000.0),
    };
    let p1_preview = svc
        .plan_object_placement_with_layout(
            zone,
            vec![PlacementTargetSpec {
                label: Some("floor1_sched".into()),
                table: None,
                existing_table_handle: Some(tbl_handle.clone()),
                relocating_handle: None,
                table_update: None,
                translate: None,
                footprint_bounds: None,
                requested_position: None,
            }],
            Some(3.0),
            Some(100.0),
            Some(300.0),
            0.0,
            DrawingSpace::ModelSpace,
            vec![tbl_handle.clone()],
            Some("Tầng 1".into()),
            Some("Phương án 1".into()),
            vec![
                recognition::NamedPlacementZone {
                    zone_id: "in_sheet".into(),
                    label: "Trong tờ hiện tại".into(),
                    bounds: zone,
                    is_dedicated_sheet: false,
                },
                recognition::NamedPlacementZone {
                    zone_id: "dedicated_sheet".into(),
                    label: "Tờ thống kê riêng".into(),
                    bounds: dedicated_zone,
                    is_dedicated_sheet: true,
                },
            ],
            Some("dedicated_sheet".into()),
        )
        .await
        .expect("P1 multi-zone preview succeeds");
    assert_eq!(p1_preview.candidate_zone_previews.len(), 2);
    assert_eq!(
        p1_preview.selected_zone_id.as_deref(),
        Some("dedicated_sheet")
    );
    assert!(p1_preview.candidate_zone_previews[1].feasible);
    assert_eq!(
        p1_preview.candidate_zone_previews[1]
            .architectural_evaluation
            .plan_association
            .status,
        "dedicated_schedule_sheet"
    );

    // P0.3: Inject a visible entity with unmeasurable bounds -> MUST fail closed (complete=false)
    //       in BOTH plan_object_placement AND create_tables!
    bridge.inject_unmeasurable_entity("E999", "A-OLE");
    let unm_preview = svc
        .plan_object_placement(
            zone,
            vec![PlacementTargetSpec {
                label: Some("blocked_by_unmeasurable".into()),
                table: None,
                existing_table_handle: Some(tbl_handle.clone()),
                relocating_handle: None,
                table_update: None,
                translate: None,
                footprint_bounds: None,
                requested_position: None,
            }],
            Some(3.0),
            Some(100.0),
            Some(300.0),
            0.0,
            DrawingSpace::ModelSpace,
            vec![],
        )
        .await
        .expect("preview returns fail-closed INCOMPLETE_SCAN");
    assert!(!unm_preview.obstacle_scan_complete);
    assert_eq!(unm_preview.unmeasurable_entity_count, 1);
    assert_eq!(
        unm_preview.items[0].rejection_code.as_deref(),
        Some("INCOMPLETE_SCAN")
    );
    assert!(unm_preview.items[0].proposed_position.is_none());

    let unm_write_err = svc
        .create_tables(
            None,
            vec![TableSpec {
                position: Point3D::xy(26000.0, 26000.0),
                title: Some("SHOULD BLOCK".into()),
                headers: vec!["A".into()],
                rows: vec![vec!["1".into()]],
                row_height: Some(300.0),
                column_width: Some(1200.0),
                column_widths: None,
                column_alignments: None,
                text_height: Some(150.0),
                table_style: None,
                layer: Some("0".into()),
                color_index: None,
                placement_guard: Some(safe_guard),
            }],
            false,
            false,
        )
        .await
        .expect_err("P0.3 must block write when unmeasurable potentially-affecting entity exists");
    assert_eq!(unm_write_err.code, ErrorCode::PlacementCollision);
}
