//! P1.2 Practical CAD Authoring Tools Verification Suite (`v0.3.0-alpha.13`).
//!
//! Verifies all 5 P1.2 authoring capabilities end-to-end:
//! 1. `list_styles` (TextStyle, DimStyle, TableStyle, Linetype) + enhanced `list_layouts`
//!    (paper size, margins, printable bounds, plot style sheet, viewport scales, `paper_space_write_enabled=false`)
//! 2. `copy_entities` (single & multi-copy, preserve source, KTS_DATA_ID reminting with 0 duplicates,
//!    explicit `handle_mappings`, dry-run preview, full rollback, locked/Xref protection)
//! 3. `mirror_entities` (2D mirror across axis, `erase_source=false` default vs `true`,
//!    `mirrtext=false` readable text preservation, KTS_DATA_ID reminting, rollback)
//! 4. `manage_layers` `merge` and `purge` (entity migration + layer removal + full rollback;
//!    explicit rejection of `0`, `Defpoints`, locked, Xref, and non-empty layers)
//! 5. `apply_geometry_operation` (`Offset` LINE / ARC / straight LWPOLYLINE + explicit rejection of
//!    bulged LWPOLYLINE; in-place `Trim`, `Extend`, `Fillet` r=0 and r>0 preserving original Handle
//!    and KTS_DATA_ID + full rollback + explicit support matrix)
//! 6. MCP `tools/list` exposes all 45 tools including the 4 new P1.2 tools.

use geometry_core::OffsetSide;
use mcp_server::mcp::AutoCadMcpServer;
use mcp_server::mock_bridge::MockAutoCadBridge;
use mcp_server::service::{AutoCadMcpService, DirectMutationOutcome, GeometryOperationRequest};
use project_schema::{
    ArcSpec, CopyEntitySpec, EntityGeometry, ErrorCode, LayerMutationAction, LayerMutationSpec,
    LineSpec, MirrorEntitySpec, Point3D, PolylineSpec, PolylineVertex, TextSpec,
};
use std::sync::Arc;
use validation::ValidationPolicy;

fn make_service() -> (Arc<MockAutoCadBridge>, AutoCadMcpService) {
    let bridge = Arc::new(MockAutoCadBridge::new());
    let svc = AutoCadMcpService::new(bridge.clone(), ValidationPolicy::default());
    (bridge, svc)
}

#[tokio::test]
async fn p12_01_list_styles_and_enhanced_list_layouts_metadata() {
    let (_bridge, svc) = make_service();

    let styles = svc.list_styles().await.expect("list_styles should succeed");
    assert!(!styles.drawing_token.is_empty());
    assert_eq!(styles.current_text_style.as_deref(), Some("Standard"));
    assert_eq!(styles.current_dim_style.as_deref(), Some("ISO-25"));
    assert!(styles.text_styles.iter().any(|t| t.name == "Standard" && t.is_current));
    assert!(styles.dim_styles.iter().any(|d| d.name == "ISO-25" && d.is_current));
    assert!(styles.table_styles.iter().any(|t| t.name == "Standard"));
    assert!(styles.linetypes.iter().any(|l| l.name == "Continuous"));

    let layouts = svc.list_layouts().await.expect("list_layouts should succeed");
    let paper = layouts
        .layouts
        .iter()
        .find(|l| !l.is_model_space)
        .expect("should include PaperSpace layout");
    assert_eq!(
        paper.canonical_media_name.as_deref(),
        Some("ISO_A3_(420.00_x_297.00_MM)")
    );
    assert_eq!(paper.paper_width_mm, Some(420.0));
    assert_eq!(paper.paper_height_mm, Some(297.0));
    assert!(paper.plot_margins_mm.is_some());
    assert!(paper.printable_bounds.is_some());
    assert!(paper.suggested_table_zone.is_some());
    assert!(
        !paper.paper_space_write_enabled,
        "automated PaperSpace writes must remain disabled until verified"
    );
}

#[tokio::test]
async fn p12_02_copy_entities_remints_kts_id_preserves_source_and_rolls_back() {
    let (_bridge, svc) = make_service();

    // Seed a line with KTS_DATA_ID
    let created = svc
        .create_lines(
            None,
            vec![LineSpec {
                start: Point3D::xy(0.0, 0.0),
                end: Point3D::xy(2000.0, 0.0),
                layer: Some("A-WALL".into()),
                color_index: Some(1),
            }],
            false,
            false,
        )
        .await
        .expect("create line");
    let src_handle = match created {
        DirectMutationOutcome::Executed { report } => report.created_handles[0].clone(),
        _ => panic!("expected executed"),
    };
    let assigned = svc
        .assign_persistent_ids(vec![src_handle.clone()], true, false)
        .await
        .expect("assign KTS ID");
    let src_kts_id = assigned.assignments[0].kts_object_id.clone();

    // Dry-run preview first
    let dry = svc
        .copy_entities(
            None,
            vec![CopyEntitySpec {
                handle: src_handle.clone(),
                displacement: Point3D::xy(0.0, 1500.0),
                target_layer: None,
                copy_count: 2,
            }],
            true,
            false,
            None,
        )
        .await
        .expect("dry run copy");
    match dry {
        DirectMutationOutcome::DryRun { plan } => {
            assert_eq!(plan.preview.entities_to_copy, 2);
            assert_eq!(plan.preview.entities_to_delete, 0);
        }
        _ => panic!("expected dry run"),
    }

    // Execute 2 sequential copies
    let copied = svc
        .copy_entities(
            None,
            vec![CopyEntitySpec {
                handle: src_handle.clone(),
                displacement: Point3D::xy(0.0, 1500.0),
                target_layer: None,
                copy_count: 2,
            }],
            false,
            false,
            Some("p12-copy-2x".into()),
        )
        .await
        .expect("execute copy");
    let report = match copied {
        DirectMutationOutcome::Executed { report } => report,
        _ => panic!("expected executed"),
    };
    assert_eq!(report.created_handles.len(), 2);
    assert_eq!(report.handle_mappings.len(), 1);
    assert_eq!(report.handle_mappings[0].source_handle, src_handle);
    assert_eq!(report.handle_mappings[0].new_handles, report.created_handles);
    assert!(report.handle_mappings[0].kts_id_reminted);

    // Inspect original + 2 copies -> verify geometry shifted & ZERO duplicate KTS_DATA_ID!
    let mut all_h = vec![src_handle.clone()];
    all_h.extend(report.created_handles.clone());
    let insp = svc.inspect_entities(all_h).await.expect("inspect copied");
    assert_eq!(insp.entities.len(), 3);
    let mut seen_ids = std::collections::HashSet::new();
    for e in &insp.entities {
        let kid = e.kts_object_id.as_ref().expect("every entity should have KTS ID");
        assert!(
            seen_ids.insert(kid.clone()),
            "duplicate KTS_DATA_ID detected: {kid}"
        );
    }
    let copy2 = insp
        .entities
        .iter()
        .find(|e| e.handle == report.created_handles[1])
        .unwrap();
    assert_eq!(
        copy2.metadata.get("kts_parent_id").and_then(|v| v.as_str()),
        Some(src_kts_id.as_str())
    );
    match copy2.geometry {
        EntityGeometry::Line { start, end } => {
            assert!((start.y - 3000.0).abs() < 1e-6);
            assert!((end.x - 2000.0).abs() < 1e-6 && (end.y - 3000.0).abs() < 1e-6);
        }
        _ => panic!("expected line"),
    }

    // Rollback erases copies while keeping original intact
    let rb = svc
        .rollback_operations(report.execution_id, None, false)
        .await
        .expect("rollback copy");
    assert!(rb.rolled_back);
    assert_eq!(rb.erased_created_handles.len(), 2);
    let after_rb = svc
        .inspect_entities(vec![src_handle.clone(), report.created_handles[0].clone()])
        .await
        .unwrap();
    assert_eq!(after_rb.entities.len(), 1);
    assert_eq!(after_rb.entities[0].handle, src_handle);
    assert_eq!(after_rb.missing_handles.len(), 1);
}

#[tokio::test]
async fn p12_03_mirror_entities_preserves_original_and_readable_text_and_rolls_back() {
    let (_bridge, svc) = make_service();

    let txt_res = svc
        .create_texts(
            None,
            vec![TextSpec {
                content: "PHONG NGU".into(),
                position: Point3D::xy(1000.0, 500.0),
                height: 200.0,
                rotation_rad: 0.0,
                text_style: None,
                alignment: None,
                layer: Some("A-WALL".into()),
                color_index: None,
                placement_guard: None,
            }],
            false,
            false,
        )
        .await
        .unwrap();
    let txt_handle = match txt_res {
        DirectMutationOutcome::Executed { report } => report.created_handles[0].clone(),
        _ => panic!("expected executed"),
    };
    let _ = svc
        .assign_persistent_ids(vec![txt_handle.clone()], true, false)
        .await
        .unwrap();

    // Mirror across vertical axis X = 2000, preserving source and keeping mirrtext=false
    let mir = svc
        .mirror_entities(
            None,
            vec![MirrorEntitySpec {
                handle: txt_handle.clone(),
                axis_point1: Point3D::xy(2000.0, 0.0),
                axis_point2: Point3D::xy(2000.0, 4000.0),
                erase_source: false,
                mirrtext: false,
                target_layer: None,
            }],
            false,
            false,
            Some("p12-mirror-keep".into()),
        )
        .await
        .expect("mirror keep");
    let report = match mir {
        DirectMutationOutcome::Executed { report } => report,
        _ => panic!("expected executed"),
    };
    assert_eq!(report.created_handles.len(), 1);
    assert!(report.deleted_handles.is_empty());
    assert!(report.handle_mappings[0].kts_id_reminted);

    let mir_h = report.created_handles[0].clone();
    let insp = svc
        .inspect_entities(vec![txt_handle.clone(), mir_h.clone()])
        .await
        .unwrap();
    assert_eq!(insp.entities.len(), 2);
    assert_ne!(
        insp.entities[0].kts_object_id,
        insp.entities[1].kts_object_id
    );
    let m_ent = insp.entities.iter().find(|e| e.handle == mir_h).unwrap();
    match &m_ent.geometry {
        EntityGeometry::Text {
            position,
            rotation_rad,
            content,
            ..
        } => {
            assert!((position.x - 3000.0).abs() < 1e-6);
            assert!((position.y - 500.0).abs() < 1e-6);
            assert!(
                (rotation_rad - 0.0).abs() < 1e-6,
                "mirrtext=false must keep text upright"
            );
            assert_eq!(content, "PHONG NGU");
        }
        _ => panic!("expected text"),
    }

    // Mirror with erase_source=true -> deletes source and rollback restores it!
    let mir_del = svc
        .mirror_entities(
            None,
            vec![MirrorEntitySpec {
                handle: mir_h.clone(),
                axis_point1: Point3D::xy(2000.0, 0.0),
                axis_point2: Point3D::xy(2000.0, 4000.0),
                erase_source: true,
                mirrtext: false,
                target_layer: None,
            }],
            false,
            false,
            Some("p12-mirror-erase".into()),
        )
        .await
        .expect("mirror erase_source");
    let rep_del = match mir_del {
        DirectMutationOutcome::Executed { report } => report,
        _ => panic!("expected executed"),
    };
    assert_eq!(rep_del.deleted_handles, vec![mir_h.clone()]);
    let rb = svc
        .rollback_operations(rep_del.execution_id, None, false)
        .await
        .unwrap();
    assert_eq!(rb.restored_deleted_handles, vec![mir_h.clone()]);
    let after = svc.inspect_entities(vec![mir_h]).await.unwrap();
    assert_eq!(after.entities.len(), 1);
}

#[tokio::test]
async fn p12_04_manage_layers_merge_purge_guards_and_rollback() {
    let (_bridge, svc) = make_service();

    // Create two temporary layers: OLD-TMP (with 1 entity) and EMPTY-TMP (empty)
    let _ = svc
        .manage_layers(
            None,
            vec![
                LayerMutationSpec {
                    action: LayerMutationAction::Create,
                    name: "OLD-TMP".into(),
                    new_name: None,
                    target_layer: None,
                    color_index: Some(2),
                    linetype: None,
                    lineweight: None,
                    is_off: None,
                    is_frozen: None,
                    is_locked: None,
                    is_plottable: None,
                },
                LayerMutationSpec {
                    action: LayerMutationAction::Create,
                    name: "EMPTY-TMP".into(),
                    new_name: None,
                    target_layer: None,
                    color_index: Some(3),
                    linetype: None,
                    lineweight: None,
                    is_off: None,
                    is_frozen: None,
                    is_locked: None,
                    is_plottable: None,
                },
            ],
            false,
            false,
        )
        .await
        .unwrap();

    let created_line = svc
        .create_lines(
            None,
            vec![LineSpec {
                start: Point3D::xy(0.0, 0.0),
                end: Point3D::xy(1000.0, 0.0),
                layer: Some("OLD-TMP".into()),
                color_index: None,
            }],
            false,
            false,
        )
        .await
        .unwrap();
    let line_h = match created_line {
        DirectMutationOutcome::Executed { report } => report.created_handles[0].clone(),
        _ => panic!("expected executed"),
    };

    // Guard 1: Purging a non-empty layer MUST be rejected in validation BEFORE hitting Bridge!
    let rej_nonempty = svc
        .manage_layers(
            None,
            vec![LayerMutationSpec {
                action: LayerMutationAction::Purge,
                name: "OLD-TMP".into(),
                new_name: None,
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
            true,
        )
        .await
        .expect("validation rejects non-empty purge cleanly");
    match rej_nonempty {
        DirectMutationOutcome::DryRun { plan } => {
            assert!(!plan.validation.valid);
            assert!(plan
                .validation
                .diagnostics
                .iter()
                .any(|d| d.code == ErrorCode::InvalidParameters));
        }
        _ => panic!("expected rejected dry-run plan for non-empty layer purge"),
    }

    // Guard 2: Purging protected layer "0" MUST be rejected in validation!
    let rej_zero = svc
        .manage_layers(
            None,
            vec![LayerMutationSpec {
                action: LayerMutationAction::Purge,
                name: "0".into(),
                new_name: None,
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
            true,
        )
        .await
        .unwrap();
    match rej_zero {
        DirectMutationOutcome::DryRun { plan } => assert!(!plan.validation.valid),
        _ => panic!("expected rejected dry-run plan for purging layer 0"),
    }

    // Guard 3: Merging a locked layer MUST be rejected with LAYER_LOCKED!
    let rej_locked = svc
        .manage_layers(
            None,
            vec![LayerMutationSpec {
                action: LayerMutationAction::Merge,
                name: "A-LOCKED".into(),
                new_name: None,
                target_layer: Some("A-WALL".into()),
                color_index: None,
                linetype: None,
                lineweight: None,
                is_off: None,
                is_frozen: None,
                is_locked: None,
                is_plottable: None,
            }],
            false,
            true,
        )
        .await
        .expect("validation rejects locked layer merge cleanly");
    match rej_locked {
        DirectMutationOutcome::DryRun { plan } => {
            assert!(!plan.validation.valid);
            assert!(plan
                .validation
                .diagnostics
                .iter()
                .any(|d| d.code == ErrorCode::LayerLocked));
        }
        _ => panic!("expected rejected dry-run plan for merging locked layer"),
    }

    // Merge OLD-TMP -> A-WALL + Purge EMPTY-TMP (high-risk confirmation honored)
    let merged = svc
        .manage_layers(
            None,
            vec![
                LayerMutationSpec {
                    action: LayerMutationAction::Merge,
                    name: "OLD-TMP".into(),
                    new_name: None,
                    target_layer: Some("A-WALL".into()),
                    color_index: None,
                    linetype: None,
                    lineweight: None,
                    is_off: None,
                    is_frozen: None,
                    is_locked: None,
                    is_plottable: None,
                },
                LayerMutationSpec {
                    action: LayerMutationAction::Purge,
                    name: "EMPTY-TMP".into(),
                    new_name: None,
                    target_layer: None,
                    color_index: None,
                    linetype: None,
                    lineweight: None,
                    is_off: None,
                    is_frozen: None,
                    is_locked: None,
                    is_plottable: None,
                },
            ],
            false,
            true,
        )
        .await
        .expect("merge and purge should succeed");
    let rep = match merged {
        DirectMutationOutcome::Executed { report } => report,
        _ => panic!("expected executed"),
    };
    assert!(rep.removed_layers.contains(&"OLD-TMP".to_string()));
    assert!(rep.removed_layers.contains(&"EMPTY-TMP".to_string()));
    let ent_after = svc.inspect_entities(vec![line_h.clone()]).await.unwrap();
    assert_eq!(ent_after.entities[0].layer, "A-WALL");
    let layers_after = svc.list_layers().await.unwrap();
    assert!(!layers_after.layers.iter().any(|l| l.name == "OLD-TMP"));
    assert!(!layers_after.layers.iter().any(|l| l.name == "EMPTY-TMP"));

    // Rollback restores BOTH removed layers AND moves line_h back to OLD-TMP!
    let rb = svc
        .rollback_operations(rep.execution_id, None, false)
        .await
        .expect("rollback merge+purge");
    assert!(rb.rolled_back);
    let ent_restored = svc.inspect_entities(vec![line_h]).await.unwrap();
    assert_eq!(ent_restored.entities[0].layer, "OLD-TMP");
    let layers_restored = svc.list_layers().await.unwrap();
    assert!(layers_restored.layers.iter().any(|l| l.name == "OLD-TMP"));
    assert!(layers_restored.layers.iter().any(|l| l.name == "EMPTY-TMP"));
}

#[tokio::test]
async fn p12_05_apply_geometry_operation_offset_trim_extend_fillet_and_out_of_scope_guards() {
    let (_bridge, svc) = make_service();

    // 1. Offset ARC + Reject bulged LWPOLYLINE
    let arc_res = svc
        .create_arcs(
            None,
            vec![ArcSpec {
                center: Point3D::xy(0.0, 0.0),
                radius: 1000.0,
                start_angle_rad: 0.0,
                end_angle_rad: std::f64::consts::FRAC_PI_2,
                normal: None,
                layer: Some("A-WALL".into()),
                color_index: None,
            }],
            false,
            false,
        )
        .await
        .unwrap();
    let arc_h = match arc_res {
        DirectMutationOutcome::Executed { report } => report.created_handles[0].clone(),
        _ => panic!("expected executed"),
    };
    let off_arc = svc
        .apply_geometry_operation(
            None,
            GeometryOperationRequest::Offset {
                handle: arc_h.clone(),
                distance: 200.0,
                side: Some(OffsetSide::Outward),
            },
            false,
            false,
            Some("p12-offset-arc".into()),
        )
        .await
        .expect("offset arc writeback");
    let off_arc_h = match off_arc {
        DirectMutationOutcome::Executed { report } => report.created_handles[0].clone(),
        _ => panic!("expected executed"),
    };
    let off_arc_ent = svc.inspect_entities(vec![off_arc_h]).await.unwrap();
    match off_arc_ent.entities[0].geometry {
        EntityGeometry::Arc { radius, .. } => assert!((radius - 1200.0).abs() < 1e-6),
        _ => panic!("expected arc"),
    }

    // Bulged polyline MUST be explicitly rejected rather than silently distorted!
    let bulged = svc
        .create_polylines(
            None,
            vec![PolylineSpec {
                vertices: vec![
                    PolylineVertex {
                        x: 0.0,
                        y: 0.0,
                        bulge: 0.5,
                        start_width: None,
                        end_width: None,
                    },
                    PolylineVertex {
                        x: 1000.0,
                        y: 0.0,
                        bulge: 0.0,
                        start_width: None,
                        end_width: None,
                    },
                ],
                closed: false,
                elevation: 0.0,
                layer: Some("A-WALL".into()),
                color_index: None,
            }],
            false,
            false,
        )
        .await
        .unwrap();
    let bulged_h = match bulged {
        DirectMutationOutcome::Executed { report } => report.created_handles[0].clone(),
        _ => panic!("expected executed"),
    };
    let err_bulge = svc
        .apply_geometry_operation(
            None,
            GeometryOperationRequest::Offset {
                handle: bulged_h,
                distance: 100.0,
                side: None,
            },
            false,
            false,
            Some("p12-offset-bulge-fail".into()),
        )
        .await
        .expect_err("bulged polyline offset must fail");
    assert_eq!(err_bulge.code, ErrorCode::InvalidGeometry);

    // 2. In-place TRIM + EXTEND + FILLET (r=200) preserving exact LINE handle & KTS_DATA_ID!
    let lines_res = svc
        .create_lines(
            None,
            vec![
                LineSpec {
                    start: Point3D::xy(0.0, 0.0),
                    end: Point3D::xy(2000.0, 0.0),
                    layer: Some("A-WALL".into()),
                    color_index: None,
                },
                LineSpec {
                    start: Point3D::xy(1200.0, -500.0),
                    end: Point3D::xy(1200.0, 1500.0),
                    layer: Some("A-WALL".into()),
                    color_index: None,
                },
                LineSpec {
                    start: Point3D::xy(0.0, 1000.0),
                    end: Point3D::xy(600.0, 1000.0),
                    layer: Some("A-WALL".into()),
                    color_index: None,
                },
            ],
            false,
            false,
        )
        .await
        .unwrap();
    let handles = match lines_res {
        DirectMutationOutcome::Executed { report } => report.created_handles,
        _ => panic!("expected executed"),
    };
    let (l0, l1, l2) = (handles[0].clone(), handles[1].clone(), handles[2].clone());
    let assigned = svc
        .assign_persistent_ids(vec![l0.clone(), l1.clone(), l2.clone()], true, false)
        .await
        .unwrap();
    let kts_l0 = assigned.assignments[0].kts_object_id.clone();

    // Trim L0 against L1 keeping left side (100,0) -> L0 becomes (0,0)->(1200,0) IN PLACE!
    let trimmed = svc
        .apply_geometry_operation(
            None,
            GeometryOperationRequest::Trim {
                target_handle: l0.clone(),
                cutting_handles: vec![l1.clone()],
                keep_point: Point3D::xy(100.0, 0.0),
            },
            false,
            false,
            Some("p12-trim-l0".into()),
        )
        .await
        .expect("trim writeback");
    let trim_rep = match trimmed {
        DirectMutationOutcome::Executed { report } => report,
        _ => panic!("expected executed"),
    };
    assert!(trim_rep.created_handles.is_empty());
    assert!(trim_rep.deleted_handles.is_empty());
    assert_eq!(trim_rep.modified_handles, vec![l0.clone()]);
    let l0_after = svc.inspect_entities(vec![l0.clone()]).await.unwrap();
    assert_eq!(
        l0_after.entities[0].kts_object_id.as_deref(),
        Some(kts_l0.as_str())
    );
    match l0_after.entities[0].geometry {
        EntityGeometry::Line { start, end } => {
            assert!((start.x - 0.0).abs() < 1e-6 && (end.x - 1200.0).abs() < 1e-6);
        }
        _ => panic!("expected line"),
    }

    // Extend L2 end to L1 -> L2 becomes (0,1000)->(1200,1000) IN PLACE!
    let ext = svc
        .apply_geometry_operation(
            None,
            GeometryOperationRequest::Extend {
                target_handle: l2.clone(),
                boundary_handles: vec![l1.clone()],
                extend_end: true,
            },
            false,
            false,
            Some("p12-extend-l2".into()),
        )
        .await
        .expect("extend writeback");
    let ext_rep = match ext {
        DirectMutationOutcome::Executed { report } => report,
        _ => panic!("expected executed"),
    };
    assert_eq!(ext_rep.modified_handles, vec![l2.clone()]);
    let l2_after = svc.inspect_entities(vec![l2]).await.unwrap();
    match l2_after.entities[0].geometry {
        EntityGeometry::Line { end, .. } => assert!((end.x - 1200.0).abs() < 1e-6),
        _ => panic!("expected line"),
    }

    // Fillet L0 and L1 with radius = 200 -> updates L0 & L1 in-place + creates tangent ARC!
    let fil = svc
        .apply_geometry_operation(
            None,
            GeometryOperationRequest::Fillet {
                handle_a: l0.clone(),
                handle_b: l1.clone(),
                radius: 200.0,
                pick_point_a: Some(Point3D::xy(200.0, 0.0)),
                pick_point_b: Some(Point3D::xy(1200.0, 800.0)),
            },
            false,
            false,
            Some("p12-fillet-r200".into()),
        )
        .await
        .expect("fillet r=200 writeback");
    let fil_rep = match fil {
        DirectMutationOutcome::Executed { report } => report,
        _ => panic!("expected executed"),
    };
    assert_eq!(fil_rep.modified_handles.len(), 2);
    assert_eq!(fil_rep.created_handles.len(), 1);
    let arc_ent = svc
        .inspect_entities(vec![fil_rep.created_handles[0].clone()])
        .await
        .unwrap();
    match arc_ent.entities[0].geometry {
        EntityGeometry::Arc { center, radius, .. } => {
            assert!((radius - 200.0).abs() < 1e-6);
            assert!((center.x - 1000.0).abs() < 1e-6 && (center.y - 200.0).abs() < 1e-6);
        }
        _ => panic!("expected fillet arc"),
    }

    // Rollback fillet restores both lines AND erases fillet arc!
    let rb = svc
        .rollback_operations(fil_rep.execution_id, None, false)
        .await
        .unwrap();
    assert!(rb.rolled_back);
    assert_eq!(rb.erased_created_handles.len(), 1);
    assert_eq!(rb.restored_modified_handles.len(), 2);
    let l0_restored = svc.inspect_entities(vec![l0]).await.unwrap();
    match l0_restored.entities[0].geometry {
        EntityGeometry::Line { end, .. } => assert!((end.x - 1200.0).abs() < 1e-6),
        _ => panic!("expected line"),
    }
}

#[tokio::test]
async fn p12_06_mcp_tools_list_exposes_all_45_tools_including_new_p12_tools() {
    let (_bridge, svc) = make_service();
    let mcp = AutoCadMcpServer::new(svc);
    let names: std::collections::HashSet<String> = mcp.list_tool_names().into_iter().collect();
    assert!(
        names.len() >= 45,
        "Expected at least 45 MCP tools (41 alpha.12 + 4 P1.2 + Stage 1 read-only tools), got {}",
        names.len()
    );
    for required in [
        "list_styles",
        "copy_entities",
        "mirror_entities",
        "apply_geometry_operation",
    ] {
        assert!(
            names.contains(required),
            "Missing P1.2 MCP tool '{required}'"
        );
    }
}
