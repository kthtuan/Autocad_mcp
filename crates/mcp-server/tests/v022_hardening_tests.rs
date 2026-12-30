//! Integration tests for v0.2.2 Real-DWG Hardening tools and behaviors.

use geometry_core::ops::OffsetSide;
use geometry_core::GeometryVerificationAccuracy;
use mcp_server::mock_bridge::MockAutoCadBridge;
use mcp_server::service::{
    AutoCadMcpService, DirectMutationOutcome, GeometryOperationRequest, SpatialAccuracyMode,
};
use project_schema::{
    ArcSpec, BoundingBox3D, EntityModification, LineSpec, Point3D, PolylineSpec, PolylineVertex,
    SplineSpec,
};
use std::sync::Arc;
use validation::ValidationPolicy;

fn pv(x: f64, y: f64) -> PolylineVertex {
    PolylineVertex {
        x,
        y,
        bulge: 0.0,
        start_width: None,
        end_width: None,
    }
}

#[tokio::test]
async fn v022_layouts_blocks_clusters_offset_side_modify_closed_and_save() {
    let mock = Arc::new(MockAutoCadBridge::new());
    let svc = AutoCadMcpService::new(mock, ValidationPolicy::default());

    // 1. list_layouts
    let layouts = svc.list_layouts().await.unwrap();
    assert!(!layouts.layouts.is_empty());
    assert!(layouts.layouts.iter().any(|l| l.is_model_space));

    // 2. Create a closed rectangle polyline (9300 x 11990) and an open polyline
    let poly_res = svc
        .create_polylines(
            None,
            vec![
                PolylineSpec {
                    vertices: vec![
                        pv(0.0, 0.0),
                        pv(9300.0, 0.0),
                        pv(9300.0, 11990.0),
                        pv(0.0, 11990.0),
                    ],
                    closed: true,
                    elevation: 0.0,
                    layer: Some("GFA".into()),
                    color_index: None,
                },
                PolylineSpec {
                    vertices: vec![
                        pv(20000.0, 0.0),
                        pv(21000.0, 0.0),
                        pv(21000.0, 1000.0),
                        pv(20000.0, 1000.0),
                    ],
                    closed: false,
                    elevation: 0.0,
                    layer: Some("GFA".into()),
                    color_index: None,
                },
            ],
            false,
            false,
        )
        .await
        .unwrap();
    let handles = match poly_res {
        DirectMutationOutcome::Executed { report } => report.created_handles,
        _ => panic!("expected executed"),
    };

    // 3. offset side=inward vs outward deterministically in 1 call each
    let off_in = svc
        .compute_geometry_operation(GeometryOperationRequest::Offset {
            handle: handles[0].clone(),
            distance: 220.0,
            side: Some(OffsetSide::Inward),
        })
        .await
        .unwrap();
    assert!(off_in.succeeded);
    let in_xs: Vec<f64> = off_in.resulting_polylines[0]
        .vertices
        .iter()
        .map(|v| v.x)
        .collect();
    let span_in = in_xs.iter().cloned().fold(f64::NEG_INFINITY, f64::max)
        - in_xs.iter().cloned().fold(f64::INFINITY, f64::min);
    assert!((span_in - 8860.0).abs() < 1e-3);

    let off_out = svc
        .compute_geometry_operation(GeometryOperationRequest::Offset {
            handle: handles[0].clone(),
            distance: 220.0,
            side: Some(OffsetSide::Outward),
        })
        .await
        .unwrap();
    let out_xs: Vec<f64> = off_out.resulting_polylines[0]
        .vertices
        .iter()
        .map(|v| v.x)
        .collect();
    let span_out = out_xs.iter().cloned().fold(f64::NEG_INFINITY, f64::max)
        - out_xs.iter().cloned().fold(f64::INFINITY, f64::min);
    assert!((span_out - 9740.0).abs() < 1e-3);

    // 4. modify_entities(closed=true) + rollback
    let mod_res = svc
        .modify_entities(
            None,
            vec![EntityModification {
                handle: handles[1].clone(),
                layer: None,
                color_index: None,
                translate: None,
                rotate_z_deg: None,
                pivot: None,
                scale_factor: None,
                radius: None,
                closed: Some(true),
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
    let exec_id = match mod_res {
        DirectMutationOutcome::Executed { report } => report.execution_id,
        _ => panic!("expected executed"),
    };
    let rb = svc.rollback_operations(exec_id, None, false).await.unwrap();
    assert!(rb.rolled_back);

    // 5. detect_drawing_clusters separates the two spaced polylines
    let cl = svc.detect_drawing_clusters(3000.0, 1, 5000).await.unwrap();
    assert!(cl.report.clusters.len() >= 2);

    // 6. save_drawing returns structured copy result
    let save_res = svc
        .save_drawing(Some("sandbox_copy.dwg".into()), false)
        .await
        .unwrap();
    assert!(save_res.saved_as_copy);

    // 7. inspect_block_definition fails cleanly with HANDLE_NOT_FOUND for unknown block
    let blk_err = svc
        .inspect_block_definition(Some("NON_EXISTENT_BLK".into()), None, 3, 100)
        .await;
    assert!(blk_err.is_err());

    // Keep unused import check happy
    let _ = Point3D::xy(0.0, 0.0);
}

#[tokio::test]
async fn v022_branch_and_bound_exact_nearest_beats_4x_aabb_trap() {
    let mock = Arc::new(MockAutoCadBridge::new());
    let svc = AutoCadMcpService::new(mock, ValidationPolicy::default());

    // Create 25 overlapping huge diagonal lines (0,0)->(1000,1000):
    // Their AABBs all cover (0, 1000) with bbox_distance = 0.0, but exact_distance = 707.11 mm!
    let mut lines: Vec<LineSpec> = (0..25)
        .map(|i| LineSpec {
            start: Point3D::xy(i as f64 * 0.1, 0.0),
            end: Point3D::xy(1000.0, 1000.0 - i as f64 * 0.1),
            layer: Some("TRAP".into()),
            color_index: None,
        })
        .collect();
    // Add 1 true nearest small line at (0, 988) -> (10, 988):
    // bbox_distance = 12.0 mm, exact_distance = 12.0 mm (would be missed by a fixed 4x cap!)
    lines.push(LineSpec {
        start: Point3D::xy(0.0, 988.0),
        end: Point3D::xy(10.0, 988.0),
        layer: Some("TRAP".into()),
        color_index: None,
    });

    let res = svc
        .create_lines(None, lines, false, false)
        .await
        .unwrap();
    let created = match res {
        DirectMutationOutcome::Executed { report } => report.created_handles,
        _ => panic!("expected executed"),
    };
    let true_nearest_handle = created.last().unwrap().clone();

    let sq = svc
        .spatial_query(
            Some(vec!["TRAP".into()]),
            Some(BoundingBox3D {
                min: Point3D::xy(0.0, 980.0),
                max: Point3D::xy(20.0, 1000.0),
            }),
            Some(Point3D::xy(0.0, 1000.0)),
            1,
            true,
            None,
            false,
            1000,
        )
        .await
        .unwrap();

    // Window [0..20] x [980..1000]: broad-phase hits all 26, narrow-phase exact_geometry_only=true keeps ONLY the 1 true line!
    assert_eq!(sq.broad_phase_window_count, 26);
    assert_eq!(sq.exact_window_match_count, 1);
    assert_eq!(sq.window_matches.len(), 1);
    assert_eq!(sq.window_matches[0].handle, true_nearest_handle);
    assert_eq!(
        sq.window_matches[0].verification_accuracy,
        GeometryVerificationAccuracy::Exact
    );

    // Branch-and-bound K-nearest MUST return the 12.0 mm line despite 25 zero-bbox-distance traps ahead of it!
    assert_eq!(sq.nearest_matches.len(), 1);
    assert_eq!(sq.nearest_matches[0].handle, true_nearest_handle);
    assert!((sq.nearest_matches[0].exact_distance.unwrap() - 12.0).abs() < 1e-6);
    assert_eq!(
        sq.nearest_matches[0].verification_accuracy,
        GeometryVerificationAccuracy::Exact
    );
}

#[tokio::test]
async fn v023_exact_only_rejects_approximate_tilted_arc_and_spline_and_reports_provenance() {
    let mock = Arc::new(MockAutoCadBridge::new());
    let svc = AutoCadMcpService::new(mock, ValidationPolicy::default());

    // 1. Verify embedded build provenance is populated in remote_status
    let st = svc.remote_status().await.unwrap();
    assert_eq!(st.server_version.as_deref(), Some(env!("CARGO_PKG_VERSION")));
    assert!(st
        .server_git_commit
        .as_deref()
        .is_some_and(|s| !s.is_empty()));
    assert!(st
        .server_git_tree_state
        .as_deref()
        .is_some_and(|s| !s.is_empty()));

    // 2. Create 1 Exact Line + 1 Tilted Arc (Approximate) + 1 Spline (Approximate) all crossing [0..200, 0..200]
    let l_res = svc
        .create_lines(
            None,
            vec![LineSpec {
                start: Point3D::xy(0.0, 50.0),
                end: Point3D::xy(200.0, 50.0),
                layer: Some("ACC".into()),
                color_index: None,
            }],
            false,
            false,
        )
        .await
        .unwrap();
    let line_h = match l_res {
        DirectMutationOutcome::Executed { report } => report.created_handles[0].clone(),
        _ => panic!("expected executed"),
    };

    let a_res = svc
        .create_arcs(
            None,
            vec![ArcSpec {
                center: Point3D::xy(150.0, 150.0),
                radius: 100.0,
                start_angle_rad: 0.0,
                end_angle_rad: std::f64::consts::FRAC_PI_2,
                normal: Some(Point3D::new(0.0, 0.6, 0.8)), // Tilted OCS -> Ax=(-1,0,0), Ay=(0,-0.8,0.6) -> spans [50..150, 70..150] (Approximate!)
                layer: Some("ACC".into()),
                color_index: None,
            }],
            false,
            false,
        )
        .await
        .unwrap();
    let tilted_arc_h = match a_res {
        DirectMutationOutcome::Executed { report } => report.created_handles[0].clone(),
        _ => panic!("expected executed"),
    };

    let s_res = svc
        .create_splines(
            None,
            vec![SplineSpec {
                fit_points: vec![
                    Point3D::xy(10.0, 10.0),
                    Point3D::xy(80.0, 60.0),
                    Point3D::xy(150.0, 20.0),
                ],
                degree: 3,
                closed: false,
                layer: Some("ACC".into()),
                color_index: None,
            }],
            false,
            false,
        )
        .await
        .unwrap();
    let spline_h = match s_res {
        DirectMutationOutcome::Executed { report } => report.created_handles[0].clone(),
        _ => panic!("expected executed"),
    };

    let win = BoundingBox3D {
        min: Point3D::xy(0.0, 0.0),
        max: Point3D::xy(200.0, 200.0),
    };
    let pt = Point3D::xy(70.0, 55.0);

    // Mode 1: required_accuracy = ExactOnly -> MUST return ONLY the Exact line, NEVER the tilted Arc or Spline!
    let sq_exact = svc
        .spatial_query(
            Some(vec!["ACC".into()]),
            Some(win),
            Some(pt),
            5,
            false,
            Some(SpatialAccuracyMode::ExactOnly),
            false,
            1000,
        )
        .await
        .unwrap();
    assert_eq!(sq_exact.applied_accuracy_mode, SpatialAccuracyMode::ExactOnly);
    assert_eq!(sq_exact.exact_window_match_count, 1);
    assert_eq!(sq_exact.approximate_window_match_count, 2);
    assert_eq!(sq_exact.window_matches.len(), 1);
    assert_eq!(sq_exact.window_matches[0].handle, line_h);
    assert_eq!(sq_exact.nearest_matches.len(), 1);
    assert_eq!(sq_exact.nearest_matches[0].handle, line_h);

    // Legacy exact_geometry_only=true (with required_accuracy=None) MUST behave identically to ExactOnly!
    let sq_legacy = svc
        .spatial_query(
            Some(vec!["ACC".into()]),
            Some(win),
            Some(pt),
            5,
            true,
            None,
            false,
            1000,
        )
        .await
        .unwrap();
    assert_eq!(sq_legacy.applied_accuracy_mode, SpatialAccuracyMode::ExactOnly);
    assert_eq!(sq_legacy.window_matches.len(), 1);
    assert_eq!(sq_legacy.nearest_matches.len(), 1);

    // Mode 2: required_accuracy = Verified -> returns Exact + Approximate (all 3 handles, annotated accurately!)
    let sq_verified = svc
        .spatial_query(
            Some(vec!["ACC".into()]),
            Some(win),
            Some(pt),
            5,
            false,
            Some(SpatialAccuracyMode::Verified),
            false,
            1000,
        )
        .await
        .unwrap();
    assert_eq!(sq_verified.applied_accuracy_mode, SpatialAccuracyMode::Verified);
    assert_eq!(sq_verified.window_matches.len(), 3);
    assert!(sq_verified
        .window_matches
        .iter()
        .any(|m| m.handle == tilted_arc_h && m.verification_accuracy == GeometryVerificationAccuracy::Approximate));
    assert!(sq_verified
        .window_matches
        .iter()
        .any(|m| m.handle == spline_h && m.verification_accuracy == GeometryVerificationAccuracy::Approximate));
}
