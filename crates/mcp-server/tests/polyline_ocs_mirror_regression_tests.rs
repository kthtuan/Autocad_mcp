//! Regression tests for Polyline OCS / 2D vertical-plane mirroring, pre-existing -Z/tilted
//! OCS polylines, geometry operations (offset/trim/extend/vertex-edit), and post-execution
//! spatial position verification.

use geometry_core::{
    check_entity_window_intersection_2d, check_point_to_entity_distance_2d, compute_bounds,
    GeometryVerificationAccuracy, OffsetSide,
};
use mcp_server::mock_bridge::MockAutoCadBridge;
use mcp_server::service::{
    AutoCadMcpService, DirectMutationOutcome, GeometryOperationRequest, SpatialAccuracyMode,
};
use planner::{verify_execution_state, verify_mirrored_entity_positions};
use project_schema::{
    ArcSpec, BoundingBox3D, CadEntity, CadOperation, CircleSpec, DrawingSpace, EntityGeometry,
    EntityKind, EntityModification, ErrorCode, ExecuteBatchResult, HandleLineageMapping, LineSpec,
    MirrorEntitySpec, Point3D, PolylineSpec, PolylineVertex, VertexMoveSpec,
};
use std::collections::{BTreeMap, HashMap};
use std::f64::consts::PI;
use std::sync::Arc;
use validation::ValidationPolicy;

fn make_service() -> (Arc<MockAutoCadBridge>, AutoCadMcpService) {
    let bridge = Arc::new(MockAutoCadBridge::new());
    let svc = AutoCadMcpService::new(bridge.clone(), ValidationPolicy::default());
    (bridge, svc)
}

fn pv(x: f64, y: f64) -> PolylineVertex {
    PolylineVertex {
        x,
        y,
        bulge: 0.0,
        start_width: None,
        end_width: None,
    }
}

fn pvb(x: f64, y: f64, bulge: f64) -> PolylineVertex {
    PolylineVertex {
        x,
        y,
        bulge,
        start_width: None,
        end_width: None,
    }
}

fn make_polyline_entity(
    handle: &str,
    vertices: Vec<PolylineVertex>,
    closed: bool,
    elevation: f64,
    normal: Point3D,
    override_bounds: Option<BoundingBox3D>,
) -> CadEntity {
    let geometry = EntityGeometry::Polyline {
        vertices,
        closed,
        elevation,
        normal,
    };
    let bounds = override_bounds.or_else(|| compute_bounds(&geometry));
    CadEntity {
        handle: handle.to_string(),
        persistent_id: Some(format!("dwg:test:{handle}")),
        kts_object_id: None,
        entity_type: EntityKind::Polyline,
        layer: "0".to_string(),
        color_index: None,
        linetype: Some("ByLayer".to_string()),
        lineweight: Some(-1),
        space: DrawingSpace::ModelSpace,
        is_from_xref: false,
        is_on_locked_layer: false,
        bounds,
        geometry,
        source_entity_handle: None,
        parent_block_handle: None,
        parent_block_name: None,
        block_instance_path: vec![],
        block_name_path: vec![],
        block_depth: None,
        metadata: BTreeMap::new(),
    }
}

fn mirror_pt(p: Point3D, a: Point3D, b: Point3D) -> Point3D {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let inv = 1.0 / (dx * dx + dy * dy).sqrt();
    let ux = dx * inv;
    let uy = dy * inv;
    let proj = (p.x - a.x) * ux + (p.y - a.y) * uy;
    let fx = a.x + proj * ux;
    let fy = a.y + proj * uy;
    Point3D::new(2.0 * fx - p.x, 2.0 * fy - p.y, p.z)
}

#[tokio::test]
async fn reg_01_straight_polyline_mirror_x3500_inward_offset_and_exact_only_query() {
    let (_bridge, svc) = make_service();

    // Exact bug repro: closed rectangle (2000,0)-(3000,600)
    let created = svc
        .create_polylines(
            None,
            vec![PolylineSpec {
                vertices: vec![
                    pv(2000.0, 0.0),
                    pv(3000.0, 0.0),
                    pv(3000.0, 600.0),
                    pv(2000.0, 600.0),
                ],
                closed: true,
                elevation: 0.0,
                layer: Some("0".into()),
                color_index: None,
            }],
            false,
            false,
        )
        .await
        .expect("create rectangle polyline");
    let src_h = match created {
        DirectMutationOutcome::Executed { report } => report.created_handles[0].clone(),
        _ => panic!("expected executed"),
    };

    // Mirror across x = 3500
    let mir = svc
        .mirror_entities(
            None,
            vec![MirrorEntitySpec {
                handle: src_h.clone(),
                axis_point1: Point3D::xy(3500.0, 0.0),
                axis_point2: Point3D::xy(3500.0, 1000.0),
                erase_source: false,
                mirrtext: false,
                target_layer: None,
            }],
            false,
            false,
            Some("reg01-mirror".into()),
        )
        .await
        .expect("mirror rectangle");
    let mir_h = match mir {
        DirectMutationOutcome::Executed { report } => {
            assert!(report.verification.verified);
            report.created_handles[0].clone()
        }
        _ => panic!("expected executed"),
    };

    let insp = svc.inspect_entities(vec![mir_h.clone()]).await.unwrap();
    let ent = &insp.entities[0];
    let bb = ent.bounds.expect("bounds");
    assert!((bb.min.x - 4000.0).abs() < 1e-3 && (bb.max.x - 5000.0).abs() < 1e-3);
    assert!((bb.min.y - 0.0).abs() < 1e-3 && (bb.max.y - 600.0).abs() < 1e-3);
    match &ent.geometry {
        EntityGeometry::Polyline {
            vertices, normal, ..
        } => {
            assert!(
                normal.x.abs() < 1e-6 && normal.y.abs() < 1e-6 && (normal.z - 1.0).abs() < 1e-6,
                "mirrored polyline must keep +Z normal, got {:?}",
                normal
            );
            for v in vertices {
                assert!(
                    v.x >= 3999.9 && v.x <= 5000.1,
                    "mirrored vertex must be in WCS 4000..5000, got ({}, {})",
                    v.x,
                    v.y
                );
            }
        }
        _ => panic!("expected polyline"),
    }

    // Inward offset 100 mm -> MUST land in 4100..4900, 100..500 (never -4900..-4100!)
    let off = svc
        .apply_geometry_operation(
            None,
            GeometryOperationRequest::Offset {
                handle: mir_h.clone(),
                distance: 100.0,
                side: Some(OffsetSide::Inward),
            },
            false,
            false,
            Some("reg01-offset".into()),
        )
        .await
        .expect("inward offset 100");
    let off_h = match off {
        DirectMutationOutcome::Executed { report } => {
            assert!(report.verification.verified);
            report.created_handles[0].clone()
        }
        _ => panic!("expected executed"),
    };
    let off_insp = svc.inspect_entities(vec![off_h.clone()]).await.unwrap();
    let off_bb = off_insp.entities[0].bounds.expect("offset bounds");
    assert!((off_bb.min.x - 4100.0).abs() < 1e-3 && (off_bb.max.x - 4900.0).abs() < 1e-3);
    assert!((off_bb.min.y - 100.0).abs() < 1e-3 && (off_bb.max.y - 500.0).abs() < 1e-3);

    // spatial_query exact_only overlapping edges of BOTH mirrored (4000..5000) and offset (4100..4900) polylines
    let sq = svc
        .spatial_query(
            None,
            Some(BoundingBox3D {
                min: Point3D::xy(3950.0, -50.0),
                max: Point3D::xy(4200.0, 200.0),
            }),
            None,
            0,
            true,
            Some(SpatialAccuracyMode::ExactOnly),
            false,
            1000,
        )
        .await
        .expect("spatial_query exact_only");
    let hit_handles: Vec<&str> = sq.window_matches.iter().map(|m| m.handle.as_str()).collect();
    assert!(
        hit_handles.contains(&mir_h.as_str()),
        "exact_only query missed mirrored polyline {mir_h}: {:?}",
        hit_handles
    );
    assert!(
        hit_handles.contains(&off_h.as_str()),
        "exact_only query missed offset polyline {off_h}: {:?}",
        hit_handles
    );

    // Negative X window (-5100..-3900) MUST have zero matches
    let sq_neg = svc
        .spatial_query(
            None,
            Some(BoundingBox3D {
                min: Point3D::xy(-5100.0, -100.0),
                max: Point3D::xy(-3900.0, 700.0),
            }),
            None,
            0,
            true,
            Some(SpatialAccuracyMode::ExactOnly),
            false,
            1000,
        )
        .await
        .unwrap();
    assert!(
        sq_neg.window_matches.is_empty(),
        "no geometry should exist in mirrored negative-X ghost region: {:?}",
        sq_neg.window_matches
    );
}

#[tokio::test]
async fn reg_02_bulged_polyline_mirror_vertical_and_oblique_axes() {
    let (_bridge, svc) = make_service();

    // Open semicircular arc polyline from (2000,0) -> (3000,0) with bulge = +1.0 (bows south to y=-500)
    // followed by straight edge to (3000,600)
    let created = svc
        .create_polylines(
            None,
            vec![PolylineSpec {
                vertices: vec![pvb(2000.0, 0.0, 1.0), pv(3000.0, 0.0), pv(3000.0, 600.0)],
                closed: false,
                elevation: 0.0,
                layer: Some("0".into()),
                color_index: None,
            }],
            false,
            false,
        )
        .await
        .unwrap();
    let src_h = match created {
        DirectMutationOutcome::Executed { report } => report.created_handles[0].clone(),
        _ => panic!("expected executed"),
    };

    // 1. Vertical axis x = 3500
    let mir_v = svc
        .mirror_entities(
            None,
            vec![MirrorEntitySpec {
                handle: src_h.clone(),
                axis_point1: Point3D::xy(3500.0, 0.0),
                axis_point2: Point3D::xy(3500.0, 1000.0),
                erase_source: false,
                mirrtext: false,
                target_layer: None,
            }],
            false,
            false,
            Some("reg02-bulge-vert".into()),
        )
        .await
        .expect("mirror bulged vertical");
    let mir_vh = match mir_v {
        DirectMutationOutcome::Executed { report } => {
            assert!(report.verification.verified);
            report.created_handles[0].clone()
        }
        _ => panic!("expected executed"),
    };
    let v_ent = &svc.inspect_entities(vec![mir_vh.clone()]).await.unwrap().entities[0];
    match &v_ent.geometry {
        EntityGeometry::Polyline {
            vertices, normal, ..
        } => {
            assert!((normal.z - 1.0).abs() < 1e-6);
            assert!((vertices[0].x - 5000.0).abs() < 1e-3 && vertices[0].y.abs() < 1e-3);
            assert!(
                (vertices[0].bulge - (-1.0)).abs() < 1e-6,
                "bulge must negate on mirror"
            );
            assert!((vertices[1].x - 4000.0).abs() < 1e-3 && vertices[1].y.abs() < 1e-3);
        }
        _ => panic!("expected polyline"),
    }
    // Exact_only query at mirrored arc apex (4500, -500) MUST hit
    let sq_apex = svc
        .spatial_query(
            None,
            Some(BoundingBox3D {
                min: Point3D::xy(4480.0, -520.0),
                max: Point3D::xy(4520.0, -480.0),
            }),
            None,
            0,
            true,
            Some(SpatialAccuracyMode::ExactOnly),
            false,
            1000,
        )
        .await
        .unwrap();
    assert!(
        sq_apex.window_matches.iter().any(|m| m.handle == mir_vh),
        "exact_only query missed mirrored bulge apex (4500,-500)"
    );

    // 2. Oblique axis (100,200) -> (1100,900) (~35 deg)
    let ax1 = Point3D::xy(100.0, 200.0);
    let ax2 = Point3D::xy(1100.0, 900.0);
    let mir_ob = svc
        .mirror_entities(
            None,
            vec![MirrorEntitySpec {
                handle: src_h.clone(),
                axis_point1: ax1,
                axis_point2: ax2,
                erase_source: false,
                mirrtext: false,
                target_layer: None,
            }],
            false,
            false,
            Some("reg02-bulge-oblique".into()),
        )
        .await
        .expect("mirror bulged oblique");
    let mir_oh = match mir_ob {
        DirectMutationOutcome::Executed { report } => {
            assert!(report.verification.verified);
            report.created_handles[0].clone()
        }
        _ => panic!("expected executed"),
    };
    let o_ent = &svc.inspect_entities(vec![mir_oh.clone()]).await.unwrap().entities[0];
    let exp_apex = mirror_pt(Point3D::xy(2500.0, -500.0), ax1, ax2);
    match &o_ent.geometry {
        EntityGeometry::Polyline {
            vertices, normal, ..
        } => {
            assert!((normal.z - 1.0).abs() < 1e-6);
            assert!((vertices[0].bulge - (-1.0)).abs() < 1e-6);
            let exp0 = mirror_pt(Point3D::xy(2000.0, 0.0), ax1, ax2);
            let exp1 = mirror_pt(Point3D::xy(3000.0, 0.0), ax1, ax2);
            assert!((vertices[0].x - exp0.x).hypot(vertices[0].y - exp0.y) < 1e-3);
            assert!((vertices[1].x - exp1.x).hypot(vertices[1].y - exp1.y) < 1e-3);
        }
        _ => panic!("expected polyline"),
    }
    let sq_ob = svc
        .spatial_query(
            None,
            Some(BoundingBox3D {
                min: Point3D::xy(exp_apex.x - 15.0, exp_apex.y - 15.0),
                max: Point3D::xy(exp_apex.x + 15.0, exp_apex.y + 15.0),
            }),
            None,
            0,
            true,
            Some(SpatialAccuracyMode::ExactOnly),
            false,
            1000,
        )
        .await
        .unwrap();
    assert!(
        sq_ob.window_matches.iter().any(|m| m.handle == mir_oh),
        "exact_only query missed oblique-mirrored bulge apex ({:.1},{:.1})",
        exp_apex.x,
        exp_apex.y
    );
}

#[tokio::test]
async fn reg_03_preexisting_minus_z_normal_polyline_straight_and_bulged() {
    let (bridge, svc) = make_service();

    // Seed pre-existing -Z normal straight closed polyline (already normalized to WCS by bridge read)
    let mz_straight = make_polyline_entity(
        "A001",
        vec![
            pv(2000.0, 0.0),
            pv(3000.0, 0.0),
            pv(3000.0, 600.0),
            pv(2000.0, 600.0),
        ],
        true,
        0.0,
        Point3D::new(0.0, 0.0, -1.0),
        None,
    );
    // Seed pre-existing -Z normal bulged polyline (bulge normalized to WCS)
    let mz_bulge = make_polyline_entity(
        "A002",
        vec![pvb(6000.0, 0.0, -1.0), pv(7000.0, 0.0)],
        false,
        0.0,
        Point3D::new(0.0, 0.0, -1.0),
        None,
    );
    bridge.inject_entity(mz_straight);
    bridge.inject_entity(mz_bulge);

    // 1. spatial_query exact_only finds BOTH pre-existing -Z polylines
    let sq1 = svc
        .spatial_query(
            None,
            Some(BoundingBox3D {
                min: Point3D::xy(1950.0, -50.0),
                max: Point3D::xy(2100.0, 100.0),
            }),
            None,
            0,
            true,
            Some(SpatialAccuracyMode::ExactOnly),
            false,
            1000,
        )
        .await
        .unwrap();
    assert!(sq1.window_matches.iter().any(|m| m.handle == "A001"));

    let sq2 = svc
        .spatial_query(
            None,
            Some(BoundingBox3D {
                min: Point3D::xy(6480.0, 480.0),
                max: Point3D::xy(6520.0, 520.0),
            }),
            None,
            0,
            true,
            Some(SpatialAccuracyMode::ExactOnly),
            false,
            1000,
        )
        .await
        .unwrap();
    assert!(sq2.window_matches.iter().any(|m| m.handle == "A002"));

    // 2. Offset inward 100 on -Z straight polyline produces exact 2100..2900, 100..500
    let off = svc
        .apply_geometry_operation(
            None,
            GeometryOperationRequest::Offset {
                handle: "A001".into(),
                distance: 100.0,
                side: Some(OffsetSide::Inward),
            },
            false,
            false,
            Some("reg03-mz-offset".into()),
        )
        .await
        .expect("offset -Z straight polyline");
    let off_h = match off {
        DirectMutationOutcome::Executed { report } => {
            assert!(report.verification.verified);
            report.created_handles[0].clone()
        }
        _ => panic!("expected executed"),
    };
    let off_bb = svc.inspect_entities(vec![off_h]).await.unwrap().entities[0]
        .bounds
        .unwrap();
    assert!((off_bb.min.x - 2100.0).abs() < 1e-3 && (off_bb.max.x - 2900.0).abs() < 1e-3);
    assert!((off_bb.min.y - 100.0).abs() < 1e-3 && (off_bb.max.y - 500.0).abs() < 1e-3);

    // 3. Mirror -Z bulged polyline across x = 7500 -> output has canonical +Z normal & negated bulge (+1.0)
    let mir = svc
        .mirror_entities(
            None,
            vec![MirrorEntitySpec {
                handle: "A002".into(),
                axis_point1: Point3D::xy(7500.0, 0.0),
                axis_point2: Point3D::xy(7500.0, 1000.0),
                erase_source: false,
                mirrtext: false,
                target_layer: None,
            }],
            false,
            false,
            Some("reg03-mz-mirror".into()),
        )
        .await
        .expect("mirror -Z bulged polyline");
    let mir_h = match mir {
        DirectMutationOutcome::Executed { report } => {
            assert!(report.verification.verified);
            report.created_handles[0].clone()
        }
        _ => panic!("expected executed"),
    };
    let mir_ent = &svc.inspect_entities(vec![mir_h]).await.unwrap().entities[0];
    match &mir_ent.geometry {
        EntityGeometry::Polyline {
            vertices, normal, ..
        } => {
            assert!(
                (normal.z - 1.0).abs() < 1e-6,
                "mirrored -Z polyline must normalize to +Z"
            );
            assert!((vertices[0].x - 9000.0).abs() < 1e-3);
            assert!((vertices[1].x - 8000.0).abs() < 1e-3);
            assert!((vertices[0].bulge - 1.0).abs() < 1e-6);
        }
        _ => panic!("expected polyline"),
    }

    // 4. Trim a line against -Z straight polyline A001 (line y=300 from x=1500 to x=2500 trimmed at x=2000)
    let ln_res = svc
        .create_lines(
            None,
            vec![LineSpec {
                start: Point3D::xy(1500.0, 300.0),
                end: Point3D::xy(2500.0, 300.0),
                layer: Some("0".into()),
                color_index: None,
            }],
            false,
            false,
        )
        .await
        .unwrap();
    let ln_h = match ln_res {
        DirectMutationOutcome::Executed { report } => report.created_handles[0].clone(),
        _ => panic!("expected executed"),
    };
    let trim_res = svc
        .apply_geometry_operation(
            None,
            GeometryOperationRequest::Trim {
                target_handle: ln_h.clone(),
                cutting_handles: vec!["A001".into()],
                keep_point: Point3D::xy(1700.0, 300.0),
            },
            false,
            false,
            Some("reg03-trim-against-mz".into()),
        )
        .await
        .expect("trim line against -Z polyline");
    assert!(matches!(trim_res, DirectMutationOutcome::Executed { .. }));
    let trimmed_ln = &svc.inspect_entities(vec![ln_h]).await.unwrap().entities[0];
    match trimmed_ln.geometry {
        EntityGeometry::Line { start, end } => {
            assert!((start.x - 1500.0).abs() < 1e-3 && (end.x - 2000.0).abs() < 1e-3);
        }
        _ => panic!("expected line"),
    }

    // 5. move_vertices on pre-existing -Z polyline moves the exact WCS vertex
    let mv = svc
        .modify_entities(
            None,
            vec![EntityModification {
                handle: "A001".into(),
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
                move_vertices: Some(vec![VertexMoveSpec {
                    index: 2,
                    x: 3200.0,
                    y: 700.0,
                    bulge: None,
                }]),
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
        .expect("move_vertices on -Z polyline");
    assert!(matches!(mv, DirectMutationOutcome::Executed { .. }));
}

#[tokio::test]
async fn reg_04_tilted_ocs_polyline_is_never_exact_and_rejected_for_2d_edits() {
    let (bridge, svc) = make_service();
    let tilted_n = Point3D::new(0.0, -0.7071067811865475, 0.7071067811865475);

    let tilted_straight = make_polyline_entity(
        "B001",
        vec![pv(1000.0, 1000.0), pv(2000.0, 1000.0), pv(2000.0, 1500.0)],
        false,
        0.0,
        tilted_n,
        None,
    );
    let tilted_bulge = make_polyline_entity(
        "B002",
        vec![pvb(3000.0, 1000.0, 0.5), pv(4000.0, 1000.0)],
        false,
        0.0,
        tilted_n,
        None,
    );

    // Narrow-phase accuracy checks
    let win1 = BoundingBox3D {
        min: Point3D::xy(900.0, 900.0),
        max: Point3D::xy(2100.0, 1600.0),
    };
    let chk1 = check_entity_window_intersection_2d(&tilted_straight.geometry, &win1);
    assert_eq!(chk1.accuracy, GeometryVerificationAccuracy::Approximate);
    let d1 = check_point_to_entity_distance_2d(Point3D::xy(1500.0, 1000.0), &tilted_straight.geometry);
    assert_eq!(d1.accuracy, GeometryVerificationAccuracy::Approximate);

    let win2 = BoundingBox3D {
        min: Point3D::xy(2900.0, 900.0),
        max: Point3D::xy(4100.0, 1600.0),
    };
    let chk2 = check_entity_window_intersection_2d(&tilted_bulge.geometry, &win2);
    assert_eq!(chk2.accuracy, GeometryVerificationAccuracy::Unsupported);
    assert_eq!(chk2.intersects, None);

    bridge.inject_entity(tilted_straight);
    bridge.inject_entity(tilted_bulge);

    // spatial_query exact_only MUST NOT return either tilted polyline
    let sq = svc
        .spatial_query(
            None,
            Some(BoundingBox3D {
                min: Point3D::xy(900.0, 900.0),
                max: Point3D::xy(4100.0, 1600.0),
            }),
            None,
            0,
            true,
            Some(SpatialAccuracyMode::ExactOnly),
            false,
            1000,
        )
        .await
        .unwrap();
    assert!(!sq
        .window_matches
        .iter()
        .any(|m| m.handle == "B001" || m.handle == "B002"));

    // Offset MUST reject tilted polyline with InvalidGeometry
    let off_err = svc
        .compute_geometry_operation(GeometryOperationRequest::Offset {
            handle: "B001".into(),
            distance: 100.0,
            side: None,
        })
        .await
        .unwrap_err();
    assert_eq!(off_err.code, ErrorCode::InvalidGeometry);

    // set_vertices / move_vertices MUST be rejected on tilted polyline
    let mod_out = svc
        .modify_entities(
            None,
            vec![EntityModification {
                handle: "B001".into(),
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
                move_vertices: Some(vec![VertexMoveSpec {
                    index: 0,
                    x: 1100.0,
                    y: 1100.0,
                    bulge: None,
                }]),
                set_vertices: None,
                set_start_point: None,
                set_end_point: None,
                table_update: None,
                placement_guard: None,
            }],
            false,
            false,
        )
        .await;
    match mod_out {
        Ok(DirectMutationOutcome::DryRun { plan }) => {
            assert!(!plan.validation.valid);
            assert_eq!(
                plan.validation.first_error().unwrap().code,
                ErrorCode::InvalidGeometry
            );
        }
        Err(e) => assert_eq!(e.code, ErrorCode::InvalidGeometry),
        Ok(DirectMutationOutcome::Executed { .. }) => {
            panic!("tilted polyline vertex edit must NEVER execute");
        }
    }
}

#[tokio::test]
async fn reg_05_other_entities_through_mirror_preserve_normal_and_verify() {
    let (_bridge, svc) = make_service();

    let arc_res = svc
        .create_arcs(
            None,
            vec![ArcSpec {
                center: Point3D::xy(2000.0, 0.0),
                radius: 500.0,
                start_angle_rad: 0.0,
                end_angle_rad: PI * 0.5,
                normal: Some(Point3D::new(0.0, 0.0, 1.0)),
                layer: Some("0".into()),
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

    let cir_res = svc
        .create_circles(
            None,
            vec![CircleSpec {
                center: Point3D::xy(2200.0, 400.0),
                radius: 150.0,
                layer: Some("0".into()),
                color_index: None,
            }],
            false,
            false,
        )
        .await
        .unwrap();
    let cir_h = match cir_res {
        DirectMutationOutcome::Executed { report } => report.created_handles[0].clone(),
        _ => panic!("expected executed"),
    };

    // Mirror both across oblique axis (0,0)-(1000,1000) (y = x)
    let mir = svc
        .mirror_entities(
            None,
            vec![
                MirrorEntitySpec {
                    handle: arc_h,
                    axis_point1: Point3D::xy(0.0, 0.0),
                    axis_point2: Point3D::xy(1000.0, 1000.0),
                    erase_source: false,
                    mirrtext: false,
                    target_layer: None,
                },
                MirrorEntitySpec {
                    handle: cir_h,
                    axis_point1: Point3D::xy(0.0, 0.0),
                    axis_point2: Point3D::xy(1000.0, 1000.0),
                    erase_source: false,
                    mirrtext: false,
                    target_layer: None,
                },
            ],
            false,
            false,
            Some("reg05-other-mirror".into()),
        )
        .await
        .expect("mirror arc + circle across y=x");
    let created = match mir {
        DirectMutationOutcome::Executed { report } => {
            assert!(report.verification.verified);
            report.created_handles
        }
        _ => panic!("expected executed"),
    };
    let insp = svc.inspect_entities(created).await.unwrap();
    assert_eq!(insp.entities.len(), 2);
    match &insp.entities[0].geometry {
        EntityGeometry::Arc {
            center,
            radius,
            normal,
            ..
        } => {
            assert!((center.x - 0.0).abs() < 1e-3 && (center.y - 2000.0).abs() < 1e-3);
            assert!((radius - 500.0).abs() < 1e-3);
            assert!((normal.z - 1.0).abs() < 1e-6);
        }
        _ => panic!("expected arc"),
    }
    match &insp.entities[1].geometry {
        EntityGeometry::Circle {
            center,
            radius,
            normal,
        } => {
            assert!((center.x - 400.0).abs() < 1e-3 && (center.y - 2200.0).abs() < 1e-3);
            assert!((radius - 150.0).abs() < 1e-3);
            assert!((normal.z - 1.0).abs() < 1e-6);
        }
        _ => panic!("expected circle"),
    }
}

#[tokio::test]
async fn reg_06_verification_catches_ocs_wcs_split_misplaced_offset_and_bad_mirror() {
    // A. Historical bug shape: reported bounds = 4000..5000, vertices = -5000..-4000 -> MUST FAIL verify!
    let corrupted_mirror = make_polyline_entity(
        "BAD1",
        vec![
            pv(-5000.0, 0.0),
            pv(-4000.0, 0.0),
            pv(-4000.0, 600.0),
            pv(-5000.0, 600.0),
        ],
        true,
        0.0,
        Point3D::new(0.0, 0.0, -1.0),
        Some(BoundingBox3D {
            min: Point3D::xy(4000.0, 0.0),
            max: Point3D::xy(5000.0, 600.0),
        }),
    );
    let batch = ExecuteBatchResult {
        execution_id: "exec-bad".into(),
        transaction_committed: true,
        rollback_available: true,
        drawing_token_before: "t0".into(),
        drawing_token_after: "t1".into(),
        created_handles: vec!["BAD1".into()],
        modified_handles: vec![],
        deleted_handles: vec![],
        created_layers: vec![],
        modified_layers: vec![],
        removed_layers: vec![],
        created_blocks: vec![],
        modified_blocks: vec![],
        handle_mappings: vec![HandleLineageMapping {
            source_handle: "SRC1".into(),
            new_handles: vec!["BAD1".into()],
            operation: "mirror_entities".into(),
            kts_id_reminted: false,
        }],
        warnings: vec![],
        idempotency_key: None,
        content_hash: None,
        idempotent_replay: false,
        committed_in_cad_session: true,
        persisted_to_disk: false,
    };
    let ver = verify_execution_state(&batch, std::slice::from_ref(&corrupted_mirror), &[]);
    assert!(
        !ver.verified,
        "verify_execution_state MUST fail when bounds 4000..5000 disagrees with vertices -5000..-4000"
    );
    assert!(
        ver.discrepancies
            .iter()
            .any(|d| d.contains("Geometry/bounds position mismatch")),
        "unexpected discrepancies: {:?}",
        ver.discrepancies
    );

    // B. verify_mirrored_entity_positions MUST fail when mirrored polyline keeps -Z normal or wrong vertices/bulge
    let src_poly = make_polyline_entity(
        "SRC1",
        vec![
            pvb(2000.0, 0.0, 0.5),
            pv(3000.0, 0.0),
            pv(3000.0, 600.0),
            pv(2000.0, 600.0),
        ],
        true,
        0.0,
        Point3D::new(0.0, 0.0, 1.0),
        None,
    );
    let mut pre = HashMap::new();
    pre.insert("SRC1".to_string(), src_poly);
    let ops = vec![CadOperation::MirrorEntities {
        mirrors: vec![MirrorEntitySpec {
            handle: "SRC1".into(),
            axis_point1: Point3D::xy(3500.0, 0.0),
            axis_point2: Point3D::xy(3500.0, 1000.0),
            erase_source: false,
            mirrtext: false,
            target_layer: None,
        }],
    }];
    let mir_errs = verify_mirrored_entity_positions(
        &ops,
        &batch,
        &pre,
        std::slice::from_ref(&corrupted_mirror),
    );
    assert!(
        mir_errs.iter().any(|e| e.contains("+Z normal")),
        "must detect -Z normal: {:?}",
        mir_errs
    );
    assert!(
        mir_errs.iter().any(|e| e.contains("vertex[0]")),
        "must detect wrong WCS vertex: {:?}",
        mir_errs
    );

    // C. Historical offset bug: source bounds = 4000..5000, offset 100 inward result at -4900..-4100 -> MUST FAIL!
    let src_at_4000 = make_polyline_entity(
        "MIR1",
        vec![
            pv(4000.0, 0.0),
            pv(5000.0, 0.0),
            pv(5000.0, 600.0),
            pv(4000.0, 600.0),
        ],
        true,
        0.0,
        Point3D::new(0.0, 0.0, 1.0),
        None,
    );
    let misplaced_offset = make_polyline_entity(
        "OFF1",
        vec![
            pv(-4900.0, 100.0),
            pv(-4100.0, 100.0),
            pv(-4100.0, 500.0),
            pv(-4900.0, 500.0),
        ],
        true,
        0.0,
        Point3D::new(0.0, 0.0, 1.0),
        None,
    );
    let mut src_map = HashMap::new();
    src_map.insert("MIR1".to_string(), src_at_4000);
    let req = GeometryOperationRequest::Offset {
        handle: "MIR1".into(),
        distance: 100.0,
        side: Some(OffsetSide::Inward),
    };
    let dummy_computed = mcp_server::service::GeometryOperationResult {
        drawing_token: "t0".into(),
        operation: "offset_polyline".into(),
        succeeded: true,
        summary: "test".into(),
        resulting_lines: vec![],
        resulting_polylines: vec![PolylineSpec {
            vertices: vec![
                pv(-4900.0, 100.0),
                pv(-4100.0, 100.0),
                pv(-4100.0, 500.0),
                pv(-4900.0, 500.0),
            ],
            closed: true,
            elevation: 0.0,
            layer: Some("0".into()),
            color_index: None,
        }],
        resulting_arcs: vec![],
        resulting_modifications: vec![],
        planned_operations: vec![],
        support_matrix: None,
    };
    let pos_errs = AutoCadMcpService::verify_geometry_operation_result(
        &req,
        &src_map,
        &dummy_computed,
        &[misplaced_offset],
    );
    assert!(
        !pos_errs.is_empty(),
        "verify_geometry_operation_result MUST reject offset landing at -4900..-4100 for source 4000..5000"
    );
    assert!(
        pos_errs
            .iter()
            .any(|e| e.contains("away from source") || e.contains("outside closed source")),
        "unexpected offset errors: {:?}",
        pos_errs
    );

    // D. compute_geometry_operation itself refuses to offset a corrupted bounds-vs-vertices entity
    let (bridge, svc) = make_service();
    bridge.inject_entity(corrupted_mirror);
    let err = svc
        .compute_geometry_operation(GeometryOperationRequest::Offset {
            handle: "BAD1".into(),
            distance: 100.0,
            side: Some(OffsetSide::Inward),
        })
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidGeometry);
}
