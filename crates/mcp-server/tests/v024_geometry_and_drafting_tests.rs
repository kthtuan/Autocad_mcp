//! v0.2.4 regression and integration tests:
//! 1. Analytical Arc peak bounds (`r=1000, 10..150 deg`, tiny window around Y=1000)
//! 2. Explicit truncation / incomplete-read disclosure across spatial_query, analyze_geometry_quality, and detect_drawing_clusters
//! 3. All P0/P1/P2 architectural drafting tools: create_texts, create_mtexts, polyline move_vertices/set_vertices
//!    preserving Handle + KTS_DATA_ID + rollback, create_hatches, create_dimensions, insert_blocks, manage_layers, capture_view.

use geometry_core::GeometryVerificationAccuracy;
use mcp_server::mock_bridge::MockAutoCadBridge;
use mcp_server::service::{AutoCadMcpService, DirectMutationOutcome, SpatialAccuracyMode};
use project_schema::{
    ArcSpec, BlockInsertSpec, BoundingBox3D, DimensionKind, DimensionSpec, EntityGeometry,
    EntityModification, HatchSpec, LayerMutationAction, LayerMutationSpec, LineSpec,
    MTextAttachment, MTextSpec, Point3D, PolylineSpec, PolylineVertex, TextAlignment, TextSpec,
    VertexMoveSpec,
};
use std::collections::BTreeMap;
use std::sync::Arc;
use validation::ValidationPolicy;

#[tokio::test]
async fn arc_10_to_150_deg_peak_y1000_exact_spatial_query_regression() {
    let bridge = Arc::new(MockAutoCadBridge::new());
    let svc = AutoCadMcpService::new(bridge, ValidationPolicy::default());

    let outcome = svc
        .create_arcs(
            None,
            vec![ArcSpec {
                center: Point3D::ORIGIN,
                radius: 1000.0,
                start_angle_rad: 10.0_f64.to_radians(),
                end_angle_rad: 150.0_f64.to_radians(),
                normal: None,
                layer: Some("A-WALL".into()),
                color_index: None,
            }],
            false,
            false,
        )
        .await
        .unwrap();
    let arc_handle = match outcome {
        DirectMutationOutcome::Executed { report } => report.created_handles[0].clone(),
        _ => panic!("expected executed"),
    };

    // Tiny window around cardinal peak Y = 1000 (9-point sampling previously missed this by 8.6 mm!)
    let peak_window = BoundingBox3D {
        min: Point3D::xy(-5.0, 995.0),
        max: Point3D::xy(5.0, 1005.0),
    };
    let res = svc
        .spatial_query(
            None,
            Some(peak_window),
            None,
            5,
            false,
            Some(SpatialAccuracyMode::ExactOnly),
            false,
            5000,
        )
        .await
        .unwrap();

    assert!(!res.data_truncated);
    assert!(res.warnings.is_empty());
    let hit = res
        .window_matches
        .iter()
        .find(|m| m.handle == arc_handle)
        .expect("R-tree + exact narrow-phase MUST hit Arc peak at Y=1000");
    assert_eq!(hit.verification_accuracy, GeometryVerificationAccuracy::Exact);
    assert_eq!(hit.exact_geometry_intersects, Some(true));
    assert!((hit.bounds.max.y - 1000.0).abs() < 1e-9);
}

#[tokio::test]
async fn truncation_and_incomplete_read_disclosure_on_capped_queries() {
    let bridge = Arc::new(MockAutoCadBridge::new());
    let svc = AutoCadMcpService::new(bridge, ValidationPolicy::default());

    let lines: Vec<LineSpec> = (0..12)
        .map(|i| LineSpec {
            start: Point3D::xy((i * 500) as f64, 0.0),
            end: Point3D::xy((i * 500) as f64, 1000.0),
            layer: Some("A-WALL".into()),
            color_index: None,
        })
        .collect();
    svc.create_lines(None, lines, false, false).await.unwrap();

    // Full read: not truncated
    let full_sq = svc
        .spatial_query(None, None, None, 5, false, None, false, 5000)
        .await
        .unwrap();
    assert!(!full_sq.data_truncated);
    assert!(full_sq.total_available_entities >= 14);
    assert!(full_sq.warnings.is_empty());

    // Capped read (max_entities=5 < total_available): MUST disclose truncation!
    let capped_sq = svc
        .spatial_query(None, None, None, 5, false, None, false, 5)
        .await
        .unwrap();
    assert!(capped_sq.data_truncated);
    assert_eq!(capped_sq.indexed_entity_count, 5);
    assert!(capped_sq.total_available_entities >= 14);
    assert!(!capped_sq.warnings.is_empty());

    let capped_qa = svc
        .analyze_geometry_quality(None, None, 0.01, 50.0, true, false, 5)
        .await
        .unwrap();
    assert!(capped_qa.data_truncated);
    assert_eq!(capped_qa.analyzed_entity_count, 5);
    assert!(capped_qa.total_available_entities >= 14);
    assert!(!capped_qa.warnings.is_empty());

    let capped_cl = svc.detect_drawing_clusters(3000.0, 2, 5).await.unwrap();
    assert!(capped_cl.data_truncated);
    assert!(capped_cl.total_available_entities >= 14);
    assert!(!capped_cl.warnings.is_empty());
}

#[tokio::test]
async fn p0_p1_p2_drafting_tools_vertex_edit_preservation_and_rollback() {
    let bridge = Arc::new(MockAutoCadBridge::new());
    let svc = AutoCadMcpService::new(bridge, ValidationPolicy::default());

    // 1. manage_layers (P2): create a new architectural annotation layer + reject Xref layer
    let xref_err = svc
        .manage_layers(
            None,
            vec![LayerMutationSpec {
                action: LayerMutationAction::Create,
                name: "XREF|BAD".into(),
                new_name: None,
                target_layer: None,
                color_index: Some(1),
                linetype: None,
                lineweight: None,
                is_off: None,
                is_frozen: None,
                is_locked: None,
                is_plottable: None,
            }],
            false,
            false,
        )
        .await
        .unwrap();
    match xref_err {
        DirectMutationOutcome::DryRun { plan } => assert!(!plan.validation.valid),
        _ => panic!("expected rejected dry-run plan for Xref layer"),
    }

    let layer_exec = match svc
        .manage_layers(
            None,
            vec![LayerMutationSpec {
                action: LayerMutationAction::Create,
                name: "A-ANNO-TEST".into(),
                new_name: None,
                target_layer: None,
                color_index: Some(3),
                linetype: Some("Continuous".into()),
                lineweight: Some(25),
                is_off: Some(false),
                is_frozen: Some(false),
                is_locked: Some(false),
                is_plottable: Some(true),
            }],
            false,
            false,
        )
        .await
        .unwrap()
    {
        DirectMutationOutcome::Executed { report } => report,
        _ => panic!("expected executed layer create"),
    };
    assert_eq!(layer_exec.created_layers, vec!["A-ANNO-TEST".to_string()]);

    // 2. Polyline creation + KTS_DATA_ID assignment + in-place move_vertices (P0) preserving Handle & KTS_DATA_ID!
    let pl_handle = match svc
        .create_polylines(
            None,
            vec![PolylineSpec {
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
            false,
            false,
        )
        .await
        .unwrap()
    {
        DirectMutationOutcome::Executed { report } => report.created_handles[0].clone(),
        _ => panic!("expected executed polyline"),
    };

    let kts_res = svc
        .assign_persistent_ids(vec![pl_handle.clone()], true, false)
        .await
        .unwrap();
    let orig_kts_id = kts_res.assignments[0].kts_object_id.clone();

    let vedit_exec = match svc
        .modify_entities(
            None,
            vec![EntityModification {
                handle: pl_handle.clone(),
                layer: None,
                color_index: None,
                translate: None,
                rotate_z_deg: None,
                pivot: None,
                scale_factor: None,
                radius: None,
                closed: None,
                text_content: None,
                attributes: None,
                move_vertices: Some(vec![
                    VertexMoveSpec { index: 1, x: 5000.0, y: 0.0, bulge: None },
                    VertexMoveSpec { index: 2, x: 5000.0, y: 3000.0, bulge: None },
                ]),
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
        .unwrap()
    {
        DirectMutationOutcome::Executed { report } => report,
        _ => panic!("expected executed vertex edit"),
    };
    let after_edit = svc.inspect_entities(vec![pl_handle.clone()]).await.unwrap();
    assert_eq!(after_edit.entities[0].handle, pl_handle);
    assert_eq!(after_edit.entities[0].kts_object_id.as_deref(), Some(orig_kts_id.as_str()));
    match &after_edit.entities[0].geometry {
        EntityGeometry::Polyline { vertices, .. } => {
            assert!((vertices[1].x - 5000.0).abs() < 1e-6);
            assert!((vertices[2].x - 5000.0).abs() < 1e-6);
        }
        _ => panic!("expected polyline"),
    }

    // Rollback vertex edit -> restores original x=4000!
    let rb_vedit = svc
        .rollback_operations(vedit_exec.execution_id, None, false)
        .await
        .unwrap();
    assert!(rb_vedit.rolled_back && rb_vedit.verified);
    let after_rb = svc.inspect_entities(vec![pl_handle.clone()]).await.unwrap();
    match &after_rb.entities[0].geometry {
        EntityGeometry::Polyline { vertices, .. } => {
            assert!((vertices[1].x - 4000.0).abs() < 1e-6);
        }
        _ => panic!("expected polyline"),
    }

    // 3. create_texts & create_mtexts (P0)
    let txt_exec = match svc
        .create_texts(
            None,
            vec![TextSpec {
                content: "PHONG KHO 12.0 m2".into(),
                position: Point3D::xy(2000.0, 1500.0),
                height: 250.0,
                rotation_rad: 0.0,
                text_style: Some("Standard".into()),
                alignment: Some(TextAlignment::MiddleCenter),
                layer: Some("A-ANNO-TEST".into()),
                color_index: None,
                placement_guard: None,
            }],
            false,
            false,
        )
        .await
        .unwrap()
    {
        DirectMutationOutcome::Executed { report } => report,
        _ => panic!("expected executed text"),
    };
    assert_eq!(txt_exec.created_handles.len(), 1);

    let mtxt_exec = match svc
        .create_mtexts(
            None,
            vec![MTextSpec {
                content: "GHI CHU\\PKich thuoc thong thuy".into(),
                position: Point3D::xy(2000.0, 1000.0),
                height: 200.0,
                width: Some(1800.0),
                rotation_rad: 0.0,
                text_style: None,
                attachment: Some(MTextAttachment::TopCenter),
                layer: Some("A-ANNO-TEST".into()),
                color_index: None,
                placement_guard: None,
            }],
            false,
            false,
        )
        .await
        .unwrap()
    {
        DirectMutationOutcome::Executed { report } => report,
        _ => panic!("expected executed mtext"),
    };
    assert_eq!(mtxt_exec.created_handles.len(), 1);

    // 4. create_hatches (P0)
    let hatch_exec = match svc
        .create_hatches(
            None,
            vec![HatchSpec {
                pattern_name: "ANSI31".into(),
                scale: 50.0,
                angle_rad: 0.0,
                outer_boundary_handles: vec![pl_handle.clone()],
                island_boundary_handles: vec![],
                associative: true,
                layer: Some("A-WALL".into()),
                color_index: Some(8),
            }],
            false,
            false,
        )
        .await
        .unwrap()
    {
        DirectMutationOutcome::Executed { report } => report,
        _ => panic!("expected executed hatch"),
    };
    assert_eq!(hatch_exec.created_handles.len(), 1);

    // 5. create_dimensions (P1) — linear & aligned derived from geometry
    let dim_exec = match svc
        .create_dimensions(
            None,
            vec![
                DimensionSpec {
                    dim_kind: DimensionKind::Linear,
                    point1: Point3D::xy(0.0, 0.0),
                    point2: Point3D::xy(4000.0, 0.0),
                    dim_line_point: Point3D::xy(2000.0, -600.0),
                    rotation_rad: 0.0,
                    dim_style: None,
                    text_override: None,
                    layer: Some("A-ANNO-TEST".into()),
                    color_index: None,
                    placement_guard: None,
                },
                DimensionSpec {
                    dim_kind: DimensionKind::Aligned,
                    point1: Point3D::xy(0.0, 0.0),
                    point2: Point3D::xy(4000.0, 3000.0),
                    dim_line_point: Point3D::xy(2000.0, 2000.0),
                    rotation_rad: 0.0,
                    dim_style: None,
                    text_override: None,
                    layer: Some("A-ANNO-TEST".into()),
                    color_index: None,
                    placement_guard: None,
                },
            ],
            false,
            false,
        )
        .await
        .unwrap()
    {
        DirectMutationOutcome::Executed { report } => report,
        _ => panic!("expected executed dimensions"),
    };
    let dim_insp = svc
        .inspect_entities(dim_exec.created_handles.clone())
        .await
        .unwrap();
    match &dim_insp.entities[0].geometry {
        EntityGeometry::Dimension { measurement, .. } => {
            assert!((measurement.unwrap() - 4000.0).abs() < 1e-6);
        }
        _ => panic!("expected linear dimension"),
    }
    match &dim_insp.entities[1].geometry {
        EntityGeometry::Dimension { measurement, .. } => {
            assert!((measurement.unwrap() - 5000.0).abs() < 1e-6);
        }
        _ => panic!("expected aligned dimension"),
    }

    // 6. insert_blocks (P1) with attributes
    let mut attrs = BTreeMap::new();
    attrs.insert("TAG".into(), "D01".into());
    attrs.insert("WIDTH".into(), "900".into());
    let blk_exec = match svc
        .insert_blocks(
            None,
            vec![BlockInsertSpec {
                block_name: "DOOR-900".into(),
                insertion: Point3D::xy(1500.0, 0.0),
                scale: Some(Point3D::new(1.0, 1.0, 1.0)),
                rotation_rad: 0.0,
                attributes: attrs,
                layer: Some("A-WALL".into()),
                color_index: None,
                placement_guard: None,
            }],
            false,
            false,
        )
        .await
        .unwrap()
    {
        DirectMutationOutcome::Executed { report } => report,
        _ => panic!("expected executed block insert"),
    };
    let blk_insp = svc
        .inspect_entities(blk_exec.created_handles.clone())
        .await
        .unwrap();
    match &blk_insp.entities[0].geometry {
        EntityGeometry::BlockReference {
            block_name,
            attributes,
            ..
        } => {
            assert_eq!(block_name, "DOOR-900");
            assert_eq!(attributes.get("TAG").map(String::as_str), Some("D01"));
            assert_eq!(attributes.get("WIDTH").map(String::as_str), Some("900"));
        }
        _ => panic!("expected block reference"),
    }

    // 7. capture_view (P2)
    let cap = svc
        .capture_view(
            "test_capture.png".into(),
            Some(BoundingBox3D {
                min: Point3D::xy(-500.0, -1000.0),
                max: Point3D::xy(4500.0, 3500.0),
            }),
            None,
            1600,
            1200,
        )
        .await
        .unwrap();
    assert_eq!(cap.width_px, 1600);
    assert!(cap.size_bytes > 0);
    assert!(svc
        .capture_view("bad_ext.jpg".into(), None, None, 1600, 1200)
        .await
        .is_err());

    // 8. Rollback all drafting tools cleanly (including created layer!)
    for eid in [
        blk_exec.execution_id,
        dim_exec.execution_id,
        hatch_exec.execution_id,
        mtxt_exec.execution_id,
        txt_exec.execution_id,
        layer_exec.execution_id,
    ] {
        let rb = svc.rollback_operations(eid, None, false).await.unwrap();
        assert!(rb.rolled_back && rb.verified);
    }
    let layers_after = svc.list_layers().await.unwrap();
    assert!(!layers_after
        .layers
        .iter()
        .any(|l| l.name.eq_ignore_ascii_case("A-ANNO-TEST")));
}

#[tokio::test]
async fn manage_layers_rename_and_block_attribute_edit_with_rollback() {
    let bridge = Arc::new(MockAutoCadBridge::new());
    let svc = AutoCadMcpService::new(bridge, ValidationPolicy::default());

    // 1. Create a source layer + a block with attributes on that layer
    let _ = svc
        .manage_layers(
            None,
            vec![LayerMutationSpec {
                action: LayerMutationAction::Create,
                name: "NLM- GHICHU".into(),
                new_name: None,
                target_layer: None,
                color_index: Some(40),
                linetype: None,
                lineweight: None,
                is_off: None,
                is_frozen: None,
                is_locked: None,
                is_plottable: None,
            }],
            false,
            false,
        )
        .await
        .unwrap();

    let mut init_attrs = std::collections::BTreeMap::new();
    init_attrs.insert("%%P0.000".into(), "%%P0.000".into());
    init_attrs.insert("WATER".into(), "NGỦ 3".into());
    let blk_handle = match svc
        .insert_blocks(
            None,
            vec![BlockInsertSpec {
                block_name: "DOOR-900".into(),
                insertion: Point3D::xy(1000.0, 2000.0),
                scale: None,
                rotation_rad: 0.0,
                attributes: init_attrs,
                layer: Some("NLM- GHICHU".into()),
                color_index: None,
                placement_guard: None,
            }],
            false,
            false,
        )
        .await
        .unwrap()
    {
        DirectMutationOutcome::Executed { report } => report.created_handles[0].clone(),
        _ => panic!("expected executed block insert"),
    };

    // 2. Reject renaming reserved layer '0'
    match svc
        .manage_layers(
            None,
            vec![LayerMutationSpec {
                action: LayerMutationAction::Rename,
                name: "0".into(),
                new_name: Some("A-ZERO".into()),
                target_layer: None,
                color_index: None,
                linetype: None,
                lineweight: None,
                is_off: None,
                is_frozen: None,
                is_locked: None,
                is_plottable: None,
            }],
            false,
            false,
        )
        .await
        .unwrap()
    {
        DirectMutationOutcome::DryRun { plan } => assert!(!plan.validation.valid),
        _ => panic!("expected rejected rename of layer 0"),
    }

    // 3. Rename layer 'NLM- GHICHU' -> 'A-ANNO-NOTE' and verify entity layer updated + rollback
    let rename_exec = match svc
        .manage_layers(
            None,
            vec![LayerMutationSpec {
                action: LayerMutationAction::Rename,
                name: "NLM- GHICHU".into(),
                new_name: Some("A-ANNO-NOTE".into()),
                target_layer: None,
                color_index: Some(7),
                linetype: None,
                lineweight: None,
                is_off: None,
                is_frozen: None,
                is_locked: None,
                is_plottable: None,
            }],
            false,
            false,
        )
        .await
        .unwrap()
    {
        DirectMutationOutcome::Executed { report } => report,
        _ => panic!("expected executed layer rename"),
    };
    let layers_mid = svc.list_layers().await.unwrap();
    assert!(layers_mid.layers.iter().any(|l| l.name == "A-ANNO-NOTE" && l.color_index == 7));
    assert!(!layers_mid.layers.iter().any(|l| l.name == "NLM- GHICHU"));
    let blk_mid = svc.inspect_entities(vec![blk_handle.clone()]).await.unwrap();
    assert_eq!(blk_mid.entities[0].layer, "A-ANNO-NOTE");

    // 4. Edit block attributes in-place preserving handle, then rollback both attribute edit and layer rename
    let mut new_attrs = std::collections::BTreeMap::new();
    new_attrs.insert("%%P0.000".into(), "+3.900".into());
    new_attrs.insert("WATER".into(), "NGỦ 1".into());
    let attr_exec = match svc
        .modify_entities(
            None,
            vec![EntityModification {
                handle: blk_handle.clone(),
                layer: None,
                color_index: None,
                translate: None,
                rotate_z_deg: None,
                pivot: None,
                scale_factor: None,
                radius: None,
                closed: None,
                text_content: None,
                attributes: Some(new_attrs),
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
        .unwrap()
    {
        DirectMutationOutcome::Executed { report } => report,
        _ => panic!("expected executed attribute edit"),
    };
    let blk_edited = svc.inspect_entities(vec![blk_handle.clone()]).await.unwrap();
    match &blk_edited.entities[0].geometry {
        EntityGeometry::BlockReference { attributes, .. } => {
            assert_eq!(attributes.get("%%P0.000").map(String::as_str), Some("+3.900"));
            assert_eq!(attributes.get("WATER").map(String::as_str), Some("NGỦ 1"));
        }
        _ => panic!("expected block_reference"),
    }

    // Rollback attribute edit -> restored to original values
    let rb_attr = svc.rollback_operations(attr_exec.execution_id, None, false).await.unwrap();
    assert!(rb_attr.rolled_back && rb_attr.verified);
    let blk_restored = svc.inspect_entities(vec![blk_handle.clone()]).await.unwrap();
    match &blk_restored.entities[0].geometry {
        EntityGeometry::BlockReference { attributes, .. } => {
            assert_eq!(attributes.get("%%P0.000").map(String::as_str), Some("%%P0.000"));
            assert_eq!(attributes.get("WATER").map(String::as_str), Some("NGỦ 3"));
        }
        _ => panic!("expected block_reference"),
    }

    // Rollback layer rename -> restored to 'NLM- GHICHU' and entity layer restored
    let rb_rename = svc.rollback_operations(rename_exec.execution_id, None, false).await.unwrap();
    assert!(rb_rename.rolled_back && rb_rename.verified);
    let layers_end = svc.list_layers().await.unwrap();
    assert!(layers_end.layers.iter().any(|l| l.name == "NLM- GHICHU" && l.color_index == 40));
    assert!(!layers_end.layers.iter().any(|l| l.name == "A-ANNO-NOTE"));
    let blk_end = svc.inspect_entities(vec![blk_handle]).await.unwrap();
    assert_eq!(blk_end.entities[0].layer, "NLM- GHICHU");

    // 5. Verify remote_status reports new fine-grained capabilities and clean version parity on matching mock
    let st = svc.remote_status().await.unwrap();
    assert!(st.connected);
    assert!(!st.version_mismatch);
    assert!(st.capabilities.iter().any(|c| c == "manage_layers.rename"));
    assert!(st.capabilities.iter().any(|c| c == "modify_entities.attributes"));
    assert!(st.capabilities.iter().any(|c| c == "text_style_font_metadata"));
}
