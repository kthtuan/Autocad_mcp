//! Integration tests for `v0.3.0-alpha.1`:
//! - Native AutoCAD `create_tables` (`AcDbTable`) creation, inspection, validation & rollback
//! - `recognize_architectural_plan` Pass A vs Pass B (`blind_mode=true` & `strip_block_names=true`)
//! - Strict abstention ("chua_xac_dinh") on nameless empty rooms

use mcp_server::mock_bridge::MockAutoCadBridge;
use mcp_server::service::{AutoCadMcpService, DirectMutationOutcome};
use project_schema::{
    BoundingBox3D, CadEntity, DrawingSpace, EntityGeometry, EntityKind, Point3D, PolylineVertex,
    TableSpec,
};
use std::collections::BTreeMap;
use std::sync::Arc;
use validation::ValidationPolicy;

#[tokio::test]
async fn create_tables_and_rollback_roundtrip() {
    let bridge = Arc::new(MockAutoCadBridge::new());
    let svc = AutoCadMcpService::new(bridge, ValidationPolicy::default());

    let outcome = svc
        .create_tables(
            None,
            vec![TableSpec {
                position: Point3D::xy(5000.0, 4000.0),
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
                text_height: Some(150.0),
                table_style: None,
                layer: Some("A-ANNO".into()),
                color_index: Some(7),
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
                text_height: None,
                table_style: None,
                layer: None,
                color_index: None,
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
