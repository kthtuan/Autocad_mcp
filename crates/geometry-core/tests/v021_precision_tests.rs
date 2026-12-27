//! v0.2.1 Precision, Rotation, OCS/UCS, Unit Conversion (mm/m), and Narrow-Phase Tests.

use geometry_core::{
    entity_intersects_window_2d_exact, ocs_to_wcs, point_to_entity_distance_2d_exact,
    rotate_point_z, ucs_to_wcs, wcs_to_ocs, wcs_to_ucs,
};
use project_schema::{
    BoundingBox3D, CadEntity, CadUnit, CoordinateSystem, CoordinateSystemKind, DrawingSpace,
    EntityGeometry, EntityKind, KtsCadObject, Point3D,
};
use spatial_index::SpatialIndex;
use std::collections::BTreeMap;

#[test]
fn rotation_around_non_origin_pivot_preserves_distance_and_angles() {
    let pivot = Point3D::new(1250.0, 750.0, 0.0);
    let p = Point3D::new(2250.0, 750.0, 0.0); // 1000 mm along +X from pivot

    let p45 = rotate_point_z(p, pivot, 45.0);
    let expected = 1000.0 / 2.0_f64.sqrt();
    assert!((p45.x - (pivot.x + expected)).abs() < 1e-6);
    assert!((p45.y - (pivot.y + expected)).abs() < 1e-6);

    let p90 = rotate_point_z(p, pivot, 90.0);
    assert!((p90.x - pivot.x).abs() < 1e-6);
    assert!((p90.y - (pivot.y + 1000.0)).abs() < 1e-6);

    // Full 360-degree roundtrip via 45 + 135 + 180
    let p360 = rotate_point_z(rotate_point_z(p45, pivot, 135.0), pivot, 180.0);
    assert!((p360.x - p.x).abs() < 1e-6);
    assert!((p360.y - p.y).abs() < 1e-6);
}

#[test]
fn ocs_and_ucs_large_vn2000_coordinates_stay_accurate() {
    // VN2000-scale coordinates (~580 km Easting, ~1,195 km Northing in mm)
    let origin = Point3D::new(580_000_000.0, 1_195_000_000.0, 15_000.0);
    let angle = 30.0_f64.to_radians();
    let (s, c) = angle.sin_cos();
    let ucs = CoordinateSystem {
        kind: CoordinateSystemKind::Ucs,
        origin,
        x_axis: Point3D::new(c, s, 0.0),
        y_axis: Point3D::new(-s, c, 0.0),
        z_axis: Point3D::new(0.0, 0.0, 1.0),
    };

    let local = Point3D::new(4000.0, 3000.0, 250.0);
    let world = ucs_to_wcs(local, &ucs);
    let back = wcs_to_ucs(world, &ucs);
    assert!((back.x - local.x).abs() < 1e-5, "x drift: {}", (back.x - local.x).abs());
    assert!((back.y - local.y).abs() < 1e-5, "y drift: {}", (back.y - local.y).abs());
    assert!((back.z - local.z).abs() < 1e-5);

    // Tilted OCS normal along +Y (vertical plane)
    let ocs_pt = Point3D::new(1200.0, 2800.0, 50.0);
    let w_ocs = ocs_to_wcs(ocs_pt, Point3D::new(0.0, 1.0, 0.0));
    let b_ocs = wcs_to_ocs(w_ocs, Point3D::new(0.0, 1.0, 0.0));
    assert!((b_ocs.x - ocs_pt.x).abs() < 1e-9);
    assert!((b_ocs.y - ocs_pt.y).abs() < 1e-9);
    assert!((b_ocs.z - ocs_pt.z).abs() < 1e-9);
}

#[test]
fn unit_conversion_mm_vs_meters_in_kts_schema() {
    let line_m = CadEntity {
        handle: "A1".into(),
        persistent_id: None,
        kts_object_id: None,
        entity_type: EntityKind::Line,
        layer: "A-WALL".into(),
        color_index: None,
        linetype: None,
        lineweight: None,
        space: DrawingSpace::ModelSpace,
        is_from_xref: false,
        is_on_locked_layer: false,
        bounds: Some(BoundingBox3D {
            min: Point3D::xy(0.0, 0.0),
            max: Point3D::xy(4.5, 0.0),
        }),
        geometry: EntityGeometry::Line {
            start: Point3D::xy(0.0, 0.0),
            end: Point3D::xy(4.5, 0.0),
        },
        source_entity_handle: None,
        parent_block_handle: None,
        parent_block_name: None,
        block_instance_path: vec![],
        block_name_path: vec![],
        block_depth: None,
        metadata: BTreeMap::new(),
    };

    let obj_m = KtsCadObject::from_cad_entity(&line_m, "dwg1", CadUnit::Meters, 1);
    assert!((obj_m.dimensions.length_mm.unwrap() - 4500.0).abs() < 1e-6);
    assert!((obj_m.bounds_mm.unwrap().max.x - 4500.0).abs() < 1e-6);

    let obj_mm = KtsCadObject::from_cad_entity(&line_m, "dwg1", CadUnit::Millimeters, 1);
    assert!((obj_mm.dimensions.length_mm.unwrap() - 4.5).abs() < 1e-6);
}

#[test]
fn broad_phase_vs_narrow_phase_distinction_on_diagonal_rtree() {
    let diag_geom = EntityGeometry::Line {
        start: Point3D::xy(0.0, 0.0),
        end: Point3D::xy(1000.0, 1000.0),
    };
    let ent = CadEntity {
        handle: "D1".into(),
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
        bounds: Some(BoundingBox3D {
            min: Point3D::xy(0.0, 0.0),
            max: Point3D::xy(1000.0, 1000.0),
        }),
        geometry: diag_geom.clone(),
        source_entity_handle: None,
        parent_block_handle: None,
        parent_block_name: None,
        block_instance_path: vec![],
        block_name_path: vec![],
        block_depth: None,
        metadata: BTreeMap::new(),
    };
    let rtree = SpatialIndex::bulk_load(&[ent]);
    // Window at top-left [0..100] x [900..1000]: hits broad-phase AABB, misses narrow-phase exact!
    let win = BoundingBox3D {
        min: Point3D::xy(0.0, 900.0),
        max: Point3D::xy(100.0, 1000.0),
    };
    let broad = rtree.query_window(win.min.x, win.min.y, win.max.x, win.max.y);
    assert_eq!(broad.len(), 1);
    assert_eq!(entity_intersects_window_2d_exact(&diag_geom, &win), Some(false));

    // Broad-phase bbox distance from (0, 1000) is 0.0, whereas narrow-phase exact distance is 707.10678
    let near = rtree.query_nearest(0.0, 1000.0, 1);
    assert!(near[0].bbox_distance < 1e-9);
    let exact = point_to_entity_distance_2d_exact(Point3D::xy(0.0, 1000.0), &diag_geom).unwrap();
    assert!((exact - 707.1067811865).abs() < 1e-6);
}
