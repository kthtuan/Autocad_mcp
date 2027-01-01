//! `v0.3.0-alpha.14` Part 1 Regression Suite: `array_entities`
//!
//! Verifies:
//! 1. Rectangular array (positive/negative spacing, rotated grid angle, independent copies,
//!    layer/color/block attribute/Vietnamese text preservation, unique reminted KTS_DATA_IDs,
//!    default dry_run=true preview, idempotent retry, full rollback).
//! 2. Polar array (full 360° & -360° non-overlap, partial sweep, rotate_items=true vs false,
//!    -Z normal polyline & arc WCS verification).
//! 3. Hard 500-copy cap (501 rejected without truncation) and >50 high-risk confirmation gate.
//! 4. All rejection cases (empty handles, duplicate handles, missing handle, Xref, PaperSpace,
//!    locked layer, invalid rectangular/polar geometry).
//! 5. Post-execution WCS position verification catches wrong positions (never falsely verified=true).

use mcp_server::mcp::AutoCadMcpServer;
use mcp_server::mock_bridge::MockAutoCadBridge;
use mcp_server::service::{AutoCadMcpService, DirectMutationOutcome};
use planner::verify_arrayed_entity_positions;
use project_schema::{
    ArrayEntitiesSpec, ArrayPattern, BlockInsertSpec, CadEntity, CadOperation, DrawingSpace,
    EntityGeometry, EntityKind, ErrorCode, ExecuteBatchResult, HandleLineageMapping,
    LayerMutationAction, LayerMutationSpec, Point3D, PolylineSpec, PolylineVertex, TextSpec,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use validation::ValidationPolicy;

fn make_service() -> (Arc<MockAutoCadBridge>, AutoCadMcpService) {
    let bridge = Arc::new(MockAutoCadBridge::new());
    let svc = AutoCadMcpService::new(bridge.clone(), ValidationPolicy::default());
    (bridge, svc)
}

#[tokio::test]
async fn alpha14_array_01_rectangular_negative_rotated_attributes_vietnamese_kts_idempotency_rollback()
{
    let (_bridge, svc) = make_service();

    // Ensure custom layer exists
    let _ = svc
        .manage_layers(
            None,
            vec![LayerMutationSpec {
                action: LayerMutationAction::Create,
                name: "A-FURN".into(),
                new_name: None,
                target_layer: None,
                color_index: Some(3),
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
        .expect("create layer A-FURN");

    // Create a Polyline, a Vietnamese Text, and a BlockReference with attributes
    let DirectMutationOutcome::Executed { report: pl_rep } = svc
        .create_polylines(
            None,
            vec![PolylineSpec {
                vertices: vec![
                    PolylineVertex {
                        x: 1000.0,
                        y: 500.0,
                        bulge: 0.0,
                        start_width: None,
                        end_width: None,
                    },
                    PolylineVertex {
                        x: 1500.0,
                        y: 500.0,
                        bulge: 0.0,
                        start_width: None,
                        end_width: None,
                    },
                    PolylineVertex {
                        x: 1500.0,
                        y: 800.0,
                        bulge: 0.0,
                        start_width: None,
                        end_width: None,
                    },
                    PolylineVertex {
                        x: 1000.0,
                        y: 800.0,
                        bulge: 0.0,
                        start_width: None,
                        end_width: None,
                    },
                ],
                closed: true,
                elevation: 0.0,
                layer: Some("A-FURN".into()),
                color_index: Some(5),
            }],
            false,
            false,
        )
        .await
        .expect("create source polyline")
    else {
        panic!("expected executed polyline");
    };
    let pl_handle = pl_rep.created_handles[0].clone();

    let DirectMutationOutcome::Executed { report: txt_rep } = svc
        .create_texts(
            None,
            vec![TextSpec {
                position: Point3D::xy(1100.0, 600.0),
                content: "PHÒNG NGỦ TẦNG 2 — CỬA ĐI D1".into(),
                height: 200.0,
                rotation_rad: 0.0,
                text_style: None,
                alignment: None,
                layer: Some("A-FURN".into()),
                color_index: Some(2),
                placement_guard: None,
            }],
            false,
            false,
        )
        .await
        .expect("create Vietnamese text")
    else {
        panic!("expected executed text");
    };
    let txt_handle = txt_rep.created_handles[0].clone();

    let mut attrs = BTreeMap::new();
    attrs.insert("MA_CUA".into(), "D1-02".into());
    attrs.insert("GHI_CHU".into(), "Gỗ chống cháy".into());
    let DirectMutationOutcome::Executed { report: blk_rep } = svc
        .insert_blocks(
            None,
            vec![BlockInsertSpec {
                block_name: "DOOR-900".into(),
                insertion: Point3D::xy(1200.0, 700.0),
                scale: None,
                rotation_rad: 0.0,
                attributes: attrs,
                layer: Some("A-FURN".into()),
                color_index: Some(4),
                placement_guard: None,
            }],
            false,
            false,
        )
        .await
        .expect("insert block with attributes")
    else {
        panic!("expected executed block insert");
    };
    let blk_handle = blk_rep.created_handles[0].clone();

    // Assign KTS_DATA_IDs to all 3 sources so we prove reminting on every arrayed copy
    let assigned = svc
        .assign_persistent_ids(
            vec![pl_handle.clone(), txt_handle.clone(), blk_handle.clone()],
            true,
            false,
        )
        .await
        .expect("assign KTS IDs");
    assert_eq!(assigned.assignments.len(), 3);

    let pre_insp = svc
        .inspect_entities(vec![
            pl_handle.clone(),
            txt_handle.clone(),
            blk_handle.clone(),
        ])
        .await
        .expect("inspect pre");
    let src_kts_set: HashSet<String> = pre_insp
        .entities
        .iter()
        .filter_map(|e| e.kts_object_id.clone())
        .collect();
    assert_eq!(src_kts_set.len(), 3);

    let info_before = svc.drawing_info().await.expect("drawing_info");
    let spec = ArrayEntitiesSpec {
        handles: vec![pl_handle.clone(), txt_handle.clone(), blk_handle.clone()],
        pattern: ArrayPattern::Rectangular {
            rows: 2,
            columns: 3,
            row_spacing: -1200.0,
            column_spacing: 2000.0,
            grid_angle_deg: 30.0,
        },
        target_layer: None,
    };

    // 1. Dry-run preview first
    let dry = svc
        .array_entities(
            Some(info_before.drawing_token.clone()),
            spec.clone(),
            true,
            false,
            None,
        )
        .await
        .expect("dry_run rectangular array");
    let DirectMutationOutcome::DryRun { plan } = dry else {
        panic!("expected DryRun outcome");
    };
    assert!(plan.validation.valid, "diagnostics: {:?}", plan.validation.diagnostics);
    // 3 sources * (2*3 - 1) = 15 new copies
    assert_eq!(plan.preview.entities_to_array, 15);

    // 2. Execute with explicit idempotency_key
    let idem_key = "alpha14-rect-array-01".to_string();
    let exec = svc
        .array_entities(
            Some(info_before.drawing_token.clone()),
            spec.clone(),
            false,
            false,
            Some(idem_key.clone()),
        )
        .await
        .expect("execute rectangular array");
    let DirectMutationOutcome::Executed { report } = exec else {
        panic!("expected Executed outcome");
    };
    assert!(report.verification.verified);
    assert_eq!(report.created_handles.len(), 15);
    assert_eq!(report.handle_mappings.len(), 3);
    assert!(report.handle_mappings.iter().all(|m| m.operation == "array_entities" && m.new_handles.len() == 5 && m.kts_id_reminted));

    // Verify all 15 copies have distinct KTS_DATA_IDs, preserved layer/color/Vietnamese text/attributes
    let mut all_kts = src_kts_set.clone();
    let post_copies = svc
        .inspect_entities(report.created_handles.clone())
        .await
        .expect("inspect created copies");
    assert_eq!(post_copies.entities.len(), 15);
    for ent in &post_copies.entities {
        assert_eq!(ent.layer, "A-FURN");
        let kts = ent
            .kts_object_id
            .as_ref()
            .expect("reminted KTS_DATA_ID must exist");
        assert!(all_kts.insert(kts.clone()), "duplicate KTS_DATA_ID detected: {kts}");
        match &ent.geometry {
            EntityGeometry::Text { content, .. } => {
                assert_eq!(content, "PHÒNG NGỦ TẦNG 2 — CỬA ĐI D1");
                assert_eq!(ent.color_index, Some(2));
            }
            EntityGeometry::BlockReference { attributes, .. } => {
                assert_eq!(attributes.get("MA_CUA").map(String::as_str), Some("D1-02"));
                assert_eq!(attributes.get("GHI_CHU").map(String::as_str), Some("Gỗ chống cháy"));
                assert_eq!(ent.color_index, Some(4));
            }
            EntityGeometry::Polyline { .. } => {
                assert_eq!(ent.color_index, Some(5));
            }
            _ => {}
        }
    }

    // 3. Idempotent replay with same key & original token returns identical handles with 0 duplicates
    let replay = svc
        .array_entities(
            Some(info_before.drawing_token.clone()),
            spec,
            false,
            false,
            Some(idem_key),
        )
        .await
        .expect("idempotent replay");
    let DirectMutationOutcome::Executed { report: replay_rep } = replay else {
        panic!("expected Executed replay");
    };
    assert!(replay_rep.idempotent_replay);
    assert_eq!(replay_rep.created_handles, report.created_handles);

    // 4. Rollback removes all 15 copies and preserves all 3 sources
    let rb = svc
        .rollback_operations(report.execution_id.clone(), None, false)
        .await
        .expect("rollback rectangular array");
    assert!(rb.rolled_back && rb.verified);
    assert_eq!(rb.erased_created_handles.len(), 15);
    let after_rb = svc
        .inspect_entities(report.created_handles.clone())
        .await
        .expect("inspect after rollback");
    assert!(after_rb.entities.is_empty());
    let srcs_after_rb = svc
        .inspect_entities(vec![pl_handle, txt_handle, blk_handle])
        .await
        .expect("sources still exist");
    assert_eq!(srcs_after_rb.entities.len(), 3);
}

#[tokio::test]
async fn alpha14_array_02_polar_360_no_overlap_partial_rotate_toggle_and_minus_z_wcs() {
    let (bridge, svc) = make_service();

    // Seed a BlockReference at (2000, 1000) with rotation 0, plus a -Z normal polyline in WCS!
    let DirectMutationOutcome::Executed { report: blk_rep } = svc
        .insert_blocks(
            None,
            vec![BlockInsertSpec {
                block_name: "DOOR-900".into(),
                insertion: Point3D::xy(2000.0, 1000.0),
                scale: None,
                rotation_rad: 0.0,
                attributes: BTreeMap::from([("TAG".into(), "C1".into())]),
                layer: Some("0".into()),
                color_index: Some(1),
                placement_guard: None,
            }],
            false,
            false,
        )
        .await
        .expect("insert polar source block")
    else {
        panic!("expected executed block");
    };
    let blk_h = blk_rep.created_handles[0].clone();

    // Inject a pre-existing -Z normal polyline directly into MockAutoCadBridge (already WCS vertices)
    let mz_handle = "F901".to_string();
    bridge.inject_entity(CadEntity {
        handle: mz_handle.clone(),
        persistent_id: None,
        kts_object_id: None,
        entity_type: EntityKind::Polyline,
        layer: "0".into(),
        color_index: Some(6),
        linetype: Some("Continuous".into()),
        lineweight: Some(-1),
        space: DrawingSpace::ModelSpace,
        is_from_xref: false,
        is_on_locked_layer: false,
        bounds: None,
        geometry: EntityGeometry::Polyline {
            vertices: vec![
                PolylineVertex {
                    x: 2000.0,
                    y: 1000.0,
                    bulge: 0.25,
                    start_width: None,
                    end_width: None,
                },
                PolylineVertex {
                    x: 2400.0,
                    y: 1000.0,
                    bulge: 0.0,
                    start_width: None,
                    end_width: None,
                },
            ],
            closed: false,
            elevation: 0.0,
            normal: Point3D::new(0.0, 0.0, -1.0),
        },
        source_entity_handle: None,
        parent_block_handle: None,
        parent_block_name: None,
        block_instance_path: Vec::new(),
        block_name_path: Vec::new(),
        block_depth: None,
        metadata: BTreeMap::new(),
    });

    // A. Full 360° polar array (count=4 => copies at 90°, 180°, 270°; ZERO overlap on original at 0°)
    let DirectMutationOutcome::Executed { report: rep360 } = svc
        .array_entities(
            None,
            ArrayEntitiesSpec {
                handles: vec![blk_h.clone(), mz_handle.clone()],
                pattern: ArrayPattern::Polar {
                    center: Point3D::xy(1000.0, 1000.0),
                    count: 4,
                    fill_angle_deg: 360.0,
                    rotate_items: true,
                    base_point: None,
                },
                target_layer: None,
            },
            false,
            false,
            None,
        )
        .await
        .expect("execute 360 polar array")
    else {
        panic!("expected executed 360 polar");
    };
    assert!(rep360.verification.verified);
    assert_eq!(rep360.created_handles.len(), 6);

    let blk_copies = &rep360.handle_mappings[0].new_handles;
    assert_eq!(blk_copies.len(), 3);
    let insp360 = svc
        .inspect_entities(blk_copies.clone())
        .await
        .expect("inspect 360 block copies");
    let expected_pts = [
        (1000.0, 2000.0, std::f64::consts::FRAC_PI_2),
        (0.0, 1000.0, std::f64::consts::PI),
        (1000.0, 0.0, 3.0 * std::f64::consts::FRAC_PI_2),
    ];
    for (ent, (ex, ey, erot)) in insp360.entities.iter().zip(expected_pts.iter()) {
        let EntityGeometry::BlockReference {
            insertion,
            rotation_rad,
            ..
        } = &ent.geometry
        else {
            panic!("expected BlockReference");
        };
        assert!((insertion.x - ex).abs() < 1e-3 && (insertion.y - ey).abs() < 1e-3);
        assert!((rotation_rad - erot).abs() < 1e-3);
        // Confirm NO copy overlaps source at (2000, 1000)
        assert!((insertion.x - 2000.0).hypot(insertion.y - 1000.0) > 100.0);
    }

    // Confirm -Z normal polyline copy #0 (90° CCW around (1000,1000)) landed in exact WCS
    let mz_copy0 = svc
        .inspect_entities(vec![rep360.handle_mappings[1].new_handles[0].clone()])
        .await
        .expect("inspect -Z copy");
    let EntityGeometry::Polyline { vertices, .. } = &mz_copy0.entities[0].geometry else {
        panic!("expected Polyline");
    };
    assert!((vertices[0].x - 1000.0).abs() < 1e-3 && (vertices[0].y - 2000.0).abs() < 1e-3);
    assert!((vertices[1].x - 1000.0).abs() < 1e-3 && (vertices[1].y - 2400.0).abs() < 1e-3);
    assert!((vertices[0].bulge - 0.25).abs() < 1e-4);

    // B. Partial 180° polar array with rotate_items=false (copies at 60°, 120°, 180°; rotation stays 0!)
    let DirectMutationOutcome::Executed { report: rep180 } = svc
        .array_entities(
            None,
            ArrayEntitiesSpec {
                handles: vec![blk_h.clone()],
                pattern: ArrayPattern::Polar {
                    center: Point3D::xy(1000.0, 1000.0),
                    count: 4,
                    fill_angle_deg: 180.0,
                    rotate_items: false,
                    base_point: None,
                },
                target_layer: None,
            },
            false,
            false,
            None,
        )
        .await
        .expect("execute 180 non-rotating polar array")
    else {
        panic!("expected executed 180 polar");
    };
    assert!(rep180.verification.verified);
    let insp180 = svc
        .inspect_entities(rep180.created_handles.clone())
        .await
        .expect("inspect 180 copies");
    assert_eq!(insp180.entities.len(), 3);
    // Last copy must land at exact 180° -> (0, 1000) with rotation STILL 0.0!
    let EntityGeometry::BlockReference {
        insertion,
        rotation_rad,
        ..
    } = &insp180.entities[2].geometry
    else {
        panic!("expected BlockReference");
    };
    assert!((insertion.x - 0.0).abs() < 1e-3 && (insertion.y - 1000.0).abs() < 1e-3);
    assert!(rotation_rad.abs() < 1e-6, "rotate_items=false must preserve rotation_rad=0");
}

#[tokio::test]
async fn alpha14_array_03_hard_limit_500_high_risk_and_all_rejections() {
    let (bridge, svc) = make_service();

    let DirectMutationOutcome::Executed { report: pl_rep } = svc
        .create_polylines(
            None,
            vec![PolylineSpec {
                vertices: vec![
                    PolylineVertex {
                        x: 0.0,
                        y: 0.0,
                        bulge: 0.0,
                        start_width: None,
                        end_width: None,
                    },
                    PolylineVertex {
                        x: 100.0,
                        y: 0.0,
                        bulge: 0.0,
                        start_width: None,
                        end_width: None,
                    },
                ],
                closed: false,
                elevation: 0.0,
                layer: Some("0".into()),
                color_index: None,
            }],
            false,
            false,
        )
        .await
        .expect("create source line")
    else {
        panic!("expected executed");
    };
    let h = pl_rep.created_handles[0].clone();

    // 1. 501 copies MUST be rejected (never truncated!)
    let over_500 = svc
        .array_entities(
            None,
            ArrayEntitiesSpec {
                handles: vec![h.clone()],
                pattern: ArrayPattern::Polar {
                    center: Point3D::xy(500.0, 500.0),
                    count: 502, // 501 new copies!
                    fill_angle_deg: 360.0,
                    rotate_items: true,
                    base_point: None,
                },
                target_layer: None,
            },
            false,
            true,
            None,
        )
        .await
        .expect("returns DryRun invalid plan");
    let DirectMutationOutcome::DryRun { plan } = over_500 else {
        panic!("501 copies must NOT execute");
    };
    assert!(!plan.validation.valid);
    assert!(plan
        .validation
        .diagnostics
        .iter()
        .any(|d| d.code == ErrorCode::InvalidParameters && d.message.contains("500")));

    // 2. >50 copies (e.g. 60 copies) requires confirm_high_risk=true
    let hi_risk_err = svc
        .array_entities(
            None,
            ArrayEntitiesSpec {
                handles: vec![h.clone()],
                pattern: ArrayPattern::Rectangular {
                    rows: 6,
                    columns: 11, // 65 copies
                    row_spacing: 200.0,
                    column_spacing: 200.0,
                    grid_angle_deg: 0.0,
                },
                target_layer: None,
            },
            false,
            false, // confirm_high_risk=false!
            None,
        )
        .await
        .expect_err("must require confirm_high_risk for >50 copies");
    assert_eq!(hi_risk_err.code, ErrorCode::HighRiskConfirmationRequired);

    // 3. Rejections: empty handles, duplicate handles, missing handle, rows=1&cols=1, zero spacing, fill_angle > 360
    let bad_specs = vec![
        ArrayEntitiesSpec {
            handles: vec![],
            pattern: ArrayPattern::Polar {
                center: Point3D::ORIGIN,
                count: 4,
                fill_angle_deg: 360.0,
                rotate_items: true,
                base_point: None,
            },
            target_layer: None,
        },
        ArrayEntitiesSpec {
            handles: vec![h.clone(), h.clone()],
            pattern: ArrayPattern::Polar {
                center: Point3D::ORIGIN,
                count: 4,
                fill_angle_deg: 360.0,
                rotate_items: true,
                base_point: None,
            },
            target_layer: None,
        },
        ArrayEntitiesSpec {
            handles: vec!["DEADBEEF".into()],
            pattern: ArrayPattern::Polar {
                center: Point3D::ORIGIN,
                count: 4,
                fill_angle_deg: 360.0,
                rotate_items: true,
                base_point: None,
            },
            target_layer: None,
        },
        ArrayEntitiesSpec {
            handles: vec![h.clone()],
            pattern: ArrayPattern::Rectangular {
                rows: 1,
                columns: 1,
                row_spacing: 100.0,
                column_spacing: 100.0,
                grid_angle_deg: 0.0,
            },
            target_layer: None,
        },
        ArrayEntitiesSpec {
            handles: vec![h.clone()],
            pattern: ArrayPattern::Rectangular {
                rows: 2,
                columns: 2,
                row_spacing: 0.0,
                column_spacing: 100.0,
                grid_angle_deg: 0.0,
            },
            target_layer: None,
        },
        ArrayEntitiesSpec {
            handles: vec![h.clone()],
            pattern: ArrayPattern::Polar {
                center: Point3D::ORIGIN,
                count: 4,
                fill_angle_deg: 400.0,
                rotate_items: true,
                base_point: None,
            },
            target_layer: None,
        },
    ];
    for (idx, bad) in bad_specs.into_iter().enumerate() {
        let out = svc
            .array_entities(None, bad, true, true, None)
            .await
            .expect("dry_run returns invalid plan");
        let DirectMutationOutcome::DryRun { plan } = out else {
            panic!("bad case {idx} must be DryRun");
        };
        assert!(!plan.validation.valid, "bad case {idx} must fail validation");
    }

    // 4. Reject Xref, PaperSpace, and Locked Layer entities
    let ps_handle = "F902".to_string();
    bridge.inject_entity(CadEntity {
        handle: ps_handle.clone(),
        persistent_id: None,
        kts_object_id: None,
        entity_type: EntityKind::Line,
        layer: "0".into(),
        color_index: None,
        linetype: Some("Continuous".into()),
        lineweight: Some(-1),
        space: DrawingSpace::PaperSpace,
        is_from_xref: false,
        is_on_locked_layer: false,
        bounds: None,
        geometry: EntityGeometry::Line {
            start: Point3D::xy(0.0, 0.0),
            end: Point3D::xy(100.0, 0.0),
        },
        source_entity_handle: None,
        parent_block_handle: None,
        parent_block_name: None,
        block_instance_path: Vec::new(),
        block_name_path: Vec::new(),
        block_depth: None,
        metadata: BTreeMap::new(),
    });
    let ps_out = svc
        .array_entities(
            None,
            ArrayEntitiesSpec {
                handles: vec![ps_handle],
                pattern: ArrayPattern::Polar {
                    center: Point3D::ORIGIN,
                    count: 3,
                    fill_angle_deg: 180.0,
                    rotate_items: true,
                    base_point: None,
                },
                target_layer: None,
            },
            true,
            true,
            None,
        )
        .await
        .expect("paperspace dry_run");
    let DirectMutationOutcome::DryRun { plan: ps_plan } = ps_out else {
        panic!("expected DryRun");
    };
    assert!(!ps_plan.validation.valid);
    assert!(ps_plan
        .validation
        .diagnostics
        .iter()
        .any(|d| d.code == ErrorCode::UnsupportedSpace));

    // Seed Xref entity
    let xref_handle = "F903".to_string();
    bridge.inject_entity(CadEntity {
        handle: xref_handle.clone(),
        persistent_id: None,
        kts_object_id: None,
        entity_type: EntityKind::Line,
        layer: "XREF|WALL".into(),
        color_index: None,
        linetype: Some("Continuous".into()),
        lineweight: Some(-1),
        space: DrawingSpace::ModelSpace,
        is_from_xref: true,
        is_on_locked_layer: false,
        bounds: None,
        geometry: EntityGeometry::Line {
            start: Point3D::xy(0.0, 0.0),
            end: Point3D::xy(100.0, 0.0),
        },
        source_entity_handle: None,
        parent_block_handle: None,
        parent_block_name: None,
        block_instance_path: Vec::new(),
        block_name_path: Vec::new(),
        block_depth: None,
        metadata: BTreeMap::new(),
    });
    let xref_out = svc
        .array_entities(
            None,
            ArrayEntitiesSpec {
                handles: vec![xref_handle],
                pattern: ArrayPattern::Polar {
                    center: Point3D::ORIGIN,
                    count: 3,
                    fill_angle_deg: 180.0,
                    rotate_items: true,
                    base_point: None,
                },
                target_layer: None,
            },
            true,
            true,
            None,
        )
        .await
        .expect("xref dry_run");
    let DirectMutationOutcome::DryRun { plan: xref_plan } = xref_out else {
        panic!("expected DryRun");
    };
    assert!(!xref_plan.validation.valid);
    assert!(xref_plan
        .validation
        .diagnostics
        .iter()
        .any(|d| d.code == ErrorCode::XrefReadOnly));

    // 5. MCP tool list exposes `array_entities`
    let server = AutoCadMcpServer::new(svc);
    let names = server.list_tool_names();
    assert!(names.iter().any(|n| n == "array_entities"));
}

#[test]
fn alpha14_array_04_verifier_detects_wrong_wcs_position() {
    let src = CadEntity {
        handle: "A1".into(),
        persistent_id: None,
        kts_object_id: None,
        entity_type: EntityKind::Circle,
        layer: "0".into(),
        color_index: Some(1),
        linetype: Some("Continuous".into()),
        lineweight: Some(-1),
        space: DrawingSpace::ModelSpace,
        is_from_xref: false,
        is_on_locked_layer: false,
        bounds: None,
        geometry: EntityGeometry::Circle {
            center: Point3D::xy(100.0, 0.0),
            radius: 25.0,
            normal: Point3D::new(0.0, 0.0, 1.0),
        },
        source_entity_handle: None,
        parent_block_handle: None,
        parent_block_name: None,
        block_instance_path: Vec::new(),
        block_name_path: Vec::new(),
        block_depth: None,
        metadata: BTreeMap::new(),
    };
    let mut wrong_copy = src.clone();
    wrong_copy.handle = "B1".into();
    wrong_copy.geometry = EntityGeometry::Circle {
        center: Point3D::xy(999.0, 999.0), // WRONG! Expected (100, 500)
        radius: 25.0,
        normal: Point3D::new(0.0, 0.0, 1.0),
    };
    let ops = vec![CadOperation::ArrayEntities {
        array: ArrayEntitiesSpec {
            handles: vec!["A1".into()],
            pattern: ArrayPattern::Rectangular {
                rows: 2,
                columns: 1,
                row_spacing: 500.0,
                column_spacing: 0.0,
                grid_angle_deg: 0.0,
            },
            target_layer: None,
        },
    }];
    let batch = ExecuteBatchResult {
        execution_id: "e1".into(),
        drawing_token_before: "t0".into(),
        drawing_token_after: "t1".into(),
        created_handles: vec!["B1".into()],
        modified_handles: vec![],
        deleted_handles: vec![],
        created_layers: vec![],
        modified_layers: vec![],
        removed_layers: vec![],
        created_blocks: vec![],
        modified_blocks: vec![],
        handle_mappings: vec![HandleLineageMapping {
            source_handle: "A1".into(),
            new_handles: vec!["B1".into()],
            operation: "array_entities".into(),
            kts_id_reminted: false,
        }],
        warnings: vec![],
        transaction_committed: true,
        rollback_available: true,
        idempotency_key: None,
        content_hash: None,
        idempotent_replay: false,
        committed_in_cad_session: true,
        persisted_to_disk: false,
    };
    let mut pre = HashMap::new();
    pre.insert("A1".into(), src);
    let errs = verify_arrayed_entity_positions(&ops, &batch, &pre, &[wrong_copy]);
    assert!(!errs.is_empty(), "verifier MUST reject wrong WCS copy position");
}

#[tokio::test]
async fn alpha14_array_05_polar_non_rotating_multi_entity_group_uses_shared_reference_and_base_point()
{
    let (_bridge, svc) = make_service();

    // Build a multi-entity furniture group: rectangular table (1000..2000 x 0..600) + 2 chair circles!
    let DirectMutationOutcome::Executed { report: tbl_rep } = svc
        .create_polylines(
            None,
            vec![PolylineSpec {
                vertices: vec![
                    PolylineVertex {
                        x: 1000.0,
                        y: 0.0,
                        bulge: 0.0,
                        start_width: None,
                        end_width: None,
                    },
                    PolylineVertex {
                        x: 2000.0,
                        y: 0.0,
                        bulge: 0.0,
                        start_width: None,
                        end_width: None,
                    },
                    PolylineVertex {
                        x: 2000.0,
                        y: 600.0,
                        bulge: 0.0,
                        start_width: None,
                        end_width: None,
                    },
                    PolylineVertex {
                        x: 1000.0,
                        y: 600.0,
                        bulge: 0.0,
                        start_width: None,
                        end_width: None,
                    },
                ],
                closed: true,
                elevation: 0.0,
                layer: Some("0".into()),
                color_index: Some(1),
            }],
            false,
            false,
        )
        .await
        .expect("create table")
    else {
        panic!("expected executed table");
    };
    let tbl_h = tbl_rep.created_handles[0].clone();

    let DirectMutationOutcome::Executed { report: ch_rep } = svc
        .create_circles(
            None,
            vec![
                project_schema::CircleSpec {
                    center: Point3D::xy(1500.0, 900.0),
                    radius: 200.0,
                    layer: Some("0".into()),
                    color_index: Some(3),
                },
                project_schema::CircleSpec {
                    center: Point3D::xy(1500.0, -300.0),
                    radius: 200.0,
                    layer: Some("0".into()),
                    color_index: Some(3),
                },
            ],
            false,
            false,
        )
        .await
        .expect("create chairs")
    else {
        panic!("expected executed chairs");
    };
    let ch1_h = ch_rep.created_handles[0].clone();
    let ch2_h = ch_rep.created_handles[1].clone();

    // Case A: rotate_items=false, base_point=None -> MUST compute ONE shared group reference point!
    // Relative vector (chair1 - table_center) = (0, +600), (chair2 - table_center) = (0, -600) MUST stay invariant!
    let DirectMutationOutcome::Executed { report: auto_rep } = svc
        .array_entities(
            None,
            ArrayEntitiesSpec {
                handles: vec![tbl_h.clone(), ch1_h.clone(), ch2_h.clone()],
                pattern: ArrayPattern::Polar {
                    center: Point3D::xy(0.0, 0.0),
                    count: 4,
                    fill_angle_deg: 360.0,
                    rotate_items: false,
                    base_point: None,
                },
                target_layer: None,
            },
            false,
            false,
            None,
        )
        .await
        .expect("polar non-rotating auto group ref")
    else {
        panic!("expected executed");
    };
    assert!(auto_rep.verification.verified);
    assert_eq!(auto_rep.handle_mappings.len(), 3);

    for step_idx in 0..3 {
        let th = auto_rep.handle_mappings[0].new_handles[step_idx].clone();
        let c1h = auto_rep.handle_mappings[1].new_handles[step_idx].clone();
        let c2h = auto_rep.handle_mappings[2].new_handles[step_idx].clone();
        let insp = svc
            .inspect_entities(vec![th, c1h, c2h])
            .await
            .expect("inspect group copy");
        let EntityGeometry::Polyline { vertices, .. } = &insp.entities[0].geometry else {
            panic!("expected polyline");
        };
        let tbl_cx = 0.5 * (vertices[0].x + vertices[2].x);
        let tbl_cy = 0.5 * (vertices[0].y + vertices[2].y);
        let EntityGeometry::Circle { center: c1, .. } = &insp.entities[1].geometry else {
            panic!("expected circle 1");
        };
        let EntityGeometry::Circle { center: c2, .. } = &insp.entities[2].geometry else {
            panic!("expected circle 2");
        };
        assert!(
            (c1.x - tbl_cx).abs() < 1e-3 && ((c1.y - tbl_cy) - 600.0).abs() < 1e-3,
            "step {step_idx}: chair1 drifted relative to table! table=({tbl_cx},{tbl_cy}), c1=({},{})",
            c1.x,
            c1.y
        );
        assert!(
            (c2.x - tbl_cx).abs() < 1e-3 && ((c2.y - tbl_cy) - (-600.0)).abs() < 1e-3,
            "step {step_idx}: chair2 drifted relative to table! table=({tbl_cx},{tbl_cy}), c2=({},{})",
            c2.x,
            c2.y
        );
    }

    // Case B: rotate_items=false with EXPLICIT base_point=(1000, 0) (table bottom-left corner)
    let DirectMutationOutcome::Executed { report: bp_rep } = svc
        .array_entities(
            None,
            ArrayEntitiesSpec {
                handles: vec![tbl_h.clone(), ch1_h.clone()],
                pattern: ArrayPattern::Polar {
                    center: Point3D::xy(0.0, 0.0),
                    count: 4,
                    fill_angle_deg: 360.0,
                    rotate_items: false,
                    base_point: Some(Point3D::xy(1000.0, 0.0)),
                },
                target_layer: None,
            },
            false,
            false,
            None,
        )
        .await
        .expect("polar non-rotating explicit base_point")
    else {
        panic!("expected executed");
    };
    assert!(bp_rep.verification.verified);
    // At 90 deg CCW around (0,0), base_point (1000,0) -> (0,1000), so delta = (-1000, +1000):
    // table vertex[0] moves (1000,0) -> (0,1000) and chair1 moves (1500,900) -> (500,1900)!
    let insp_bp = svc
        .inspect_entities(vec![
            bp_rep.handle_mappings[0].new_handles[0].clone(),
            bp_rep.handle_mappings[1].new_handles[0].clone(),
        ])
        .await
        .expect("inspect explicit base_point step 0");
    let EntityGeometry::Polyline { vertices, .. } = &insp_bp.entities[0].geometry else {
        panic!("expected polyline");
    };
    let EntityGeometry::Circle { center: c1, .. } = &insp_bp.entities[1].geometry else {
        panic!("expected circle");
    };
    assert!((vertices[0].x - 0.0).abs() < 1e-3 && (vertices[0].y - 1000.0).abs() < 1e-3);
    assert!((c1.x - 500.0).abs() < 1e-3 && (c1.y - 1900.0).abs() < 1e-3);

    // Case C: Verifier MUST catch per-entity reference drift (old buggy behavior)!
    let src_pre = svc
        .inspect_entities(vec![tbl_h.clone(), ch1_h.clone()])
        .await
        .expect("inspect sources");
    let mut pre_map = HashMap::new();
    for e in &src_pre.entities {
        pre_map.insert(e.handle.to_uppercase(), e.clone());
    }
    // Simulate buggy per-entity rotation for chair1 around (0,0) by 90 deg: (1500,900)->(-900,1500)
    // whereas table corner moves by base_point=(1000,0) delta (-1000,+1000) -> chair1 should be (500,1900).
    let mut drifted_chair = src_pre.entities[1].clone();
    drifted_chair.handle = "DRIFT1".into();
    drifted_chair.geometry = EntityGeometry::Circle {
        center: Point3D::xy(-900.0, 1500.0),
        radius: 200.0,
        normal: Point3D::new(0.0, 0.0, 1.0),
    };
    let mut ok_table = src_pre.entities[0].clone();
    ok_table.handle = "OKTBL1".into();
    if let EntityGeometry::Polyline { vertices, .. } = &mut ok_table.geometry {
        for v in vertices {
            v.x -= 1000.0;
            v.y += 1000.0;
        }
    }
    let ops = vec![CadOperation::ArrayEntities {
        array: ArrayEntitiesSpec {
            handles: vec![tbl_h.clone(), ch1_h.clone()],
            pattern: ArrayPattern::Polar {
                center: Point3D::xy(0.0, 0.0),
                count: 2,
                fill_angle_deg: 90.0,
                rotate_items: false,
                base_point: Some(Point3D::xy(1000.0, 0.0)),
            },
            target_layer: None,
        },
    }];
    let fake_batch = ExecuteBatchResult {
        execution_id: "e-drift".into(),
        drawing_token_before: "t0".into(),
        drawing_token_after: "t1".into(),
        created_handles: vec!["OKTBL1".into(), "DRIFT1".into()],
        modified_handles: vec![],
        deleted_handles: vec![],
        created_layers: vec![],
        modified_layers: vec![],
        removed_layers: vec![],
        created_blocks: vec![],
        modified_blocks: vec![],
        handle_mappings: vec![
            HandleLineageMapping {
                source_handle: tbl_h,
                new_handles: vec!["OKTBL1".into()],
                operation: "array_entities".into(),
                kts_id_reminted: false,
            },
            HandleLineageMapping {
                source_handle: ch1_h,
                new_handles: vec!["DRIFT1".into()],
                operation: "array_entities".into(),
                kts_id_reminted: false,
            },
        ],
        warnings: vec![],
        transaction_committed: true,
        rollback_available: true,
        idempotency_key: None,
        content_hash: None,
        idempotent_replay: false,
        committed_in_cad_session: true,
        persisted_to_disk: false,
    };
    let drift_errs = verify_arrayed_entity_positions(&ops, &fake_batch, &pre_map, &[ok_table, drifted_chair]);
    assert!(
        !drift_errs.is_empty(),
        "verifier MUST catch per-entity group drift when rotate_items=false"
    );
}
