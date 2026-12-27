//! Integration tests for all 7 new v0.2.0 geometry & spatial analysis tools.

use mcp_server::mock_bridge::MockAutoCadBridge;
use mcp_server::service::{AutoCadMcpService, DirectMutationOutcome, GeometryOperationRequest};
use project_schema::{ArcSpec, BoundingBox3D, LineSpec, Point3D, SplineSpec};
use std::f64::consts::PI;
use std::sync::Arc;
use validation::ValidationPolicy;

#[tokio::test]
async fn v020_arcs_splines_measure_spatial_quality_ops_and_kts_ids() {
    let mock = Arc::new(MockAutoCadBridge::new());
    let svc = AutoCadMcpService::new(mock, ValidationPolicy::default());

    // 1. Create crossing lines + gap lines
    let l_res = svc
        .create_lines(
            None,
            vec![
                LineSpec {
                    start: Point3D::xy(0.0, 0.0),
                    end: Point3D::xy(1000.0, 0.0),
                    layer: Some("V02".into()),
                    color_index: None,
                },
                LineSpec {
                    start: Point3D::xy(500.0, -500.0),
                    end: Point3D::xy(500.0, 500.0),
                    layer: Some("V02".into()),
                    color_index: None,
                },
                LineSpec {
                    start: Point3D::xy(1015.0, 0.0),
                    end: Point3D::xy(2000.0, 0.0),
                    layer: Some("V02".into()),
                    color_index: None,
                },
            ],
            false,
            false,
        )
        .await
        .unwrap();
    let handles = match l_res {
        DirectMutationOutcome::Executed { report } => report.created_handles,
        _ => panic!("expected executed"),
    };

    // 2. Create Arc and Spline
    let arc_res = svc
        .create_arcs(
            None,
            vec![ArcSpec {
                center: Point3D::xy(0.0, 0.0),
                radius: 200.0,
                start_angle_rad: 0.0,
                end_angle_rad: PI / 2.0,
                normal: None,
                layer: Some("V02".into()),
                color_index: None,
            }],
            false,
            false,
        )
        .await
        .unwrap();
    let arc_h = match arc_res {
        DirectMutationOutcome::Executed { report } => report.created_handles[0].clone(),
        _ => panic!("expected arc executed"),
    };

    let spl_res = svc
        .create_splines(
            None,
            vec![SplineSpec {
                fit_points: vec![
                    Point3D::xy(0.0, 0.0),
                    Point3D::xy(200.0, 150.0),
                    Point3D::xy(400.0, 0.0),
                ],
                degree: 3,
                closed: false,
                layer: Some("V02".into()),
                color_index: None,
            }],
            false,
            false,
        )
        .await
        .unwrap();
    let spl_h = match spl_res {
        DirectMutationOutcome::Executed { report } => report.created_handles[0].clone(),
        _ => panic!("expected spline executed"),
    };

    // 3. Measure geometry & pairwise intersection
    let m = svc
        .measure_geometry(
            vec![handles[0].clone(), handles[1].clone(), arc_h.clone(), spl_h.clone()],
            Some(Point3D::xy(0.0, 0.0)),
            Some(Point3D::xy(300.0, 400.0)),
            true,
        )
        .await
        .unwrap();
    assert!((m.point_distance_2d.unwrap() - 500.0).abs() < 1e-6);
    assert_eq!(m.measurements.len(), 4);
    assert_eq!(m.intersections.len(), 1);
    assert!((m.intersections[0].points[0].x - 500.0).abs() < 1e-6);

    // 4. Analyze geometry quality (must detect 15 mm open gap between handles[0] and handles[2])
    let qa = svc
        .analyze_geometry_quality(Some(vec!["V02".into()]), None, 0.01, 50.0, true, false, 1000)
        .await
        .unwrap();
    assert_eq!(qa.report.open_gaps.len(), 1);
    assert!((qa.report.open_gaps[0].gap_distance - 15.0).abs() < 1e-3);

    // 5. Spatial R-tree query (window + nearest)
    let sq = svc
        .spatial_query(
            Some(vec!["V02".into()]),
            Some(BoundingBox3D {
                min: Point3D::xy(400.0, -100.0),
                max: Point3D::xy(600.0, 100.0),
            }),
            Some(Point3D::xy(1500.0, 0.0)),
            2,
            true,
            None,
            false,
            1000,
        )
        .await
        .unwrap();
    assert_eq!(sq.index_dimensions, "2d_xy");
    assert!(sq.indexed_entity_count >= 5);
    assert!(!sq.window_matches.is_empty());
    assert_eq!(sq.nearest_matches[0].handle, handles[2]);
    assert!(sq.nearest_matches[0].exact_distance.unwrap() < 1e-6);

    // 6. Compute geometry operations (offset, trim, split)
    let off = svc
        .compute_geometry_operation(GeometryOperationRequest::Offset {
            handle: handles[0].clone(),
            distance: 150.0,
            side: None,
        })
        .await
        .unwrap();
    assert!(off.succeeded);
    assert!((off.resulting_lines[0].start.y - 150.0).abs() < 1e-6);

    let trim = svc
        .compute_geometry_operation(GeometryOperationRequest::Trim {
            target_handle: handles[0].clone(),
            cutting_handles: vec![handles[1].clone()],
            keep_point: Point3D::xy(100.0, 0.0),
        })
        .await
        .unwrap();
    assert!(trim.succeeded);
    assert!((trim.resulting_lines[0].end.x - 500.0).abs() < 1e-6);

    // 7. Assign persistent KTS_DATA_ID (idempotent on second call)
    let id1 = svc
        .assign_persistent_ids(vec![handles[0].clone(), arc_h.clone()], true, false)
        .await
        .unwrap();
    assert_eq!(id1.assignments.len(), 2);
    assert!(id1.assignments[0].newly_assigned);

    let id2 = svc
        .assign_persistent_ids(vec![handles[0].clone()], true, false)
        .await
        .unwrap();
    assert!(!id2.assignments[0].newly_assigned);
    assert_eq!(
        id2.assignments[0].kts_object_id,
        id1.assignments[0].kts_object_id
    );
}
