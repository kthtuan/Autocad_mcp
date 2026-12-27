use project_schema::{CoordinateSystem, Point3D};

/// Transform a point from a given UCS into WCS.
pub fn ucs_to_wcs(pt: Point3D, ucs: &CoordinateSystem) -> Point3D {
    Point3D::new(
        ucs.origin.x + pt.x * ucs.x_axis.x + pt.y * ucs.y_axis.x + pt.z * ucs.z_axis.x,
        ucs.origin.y + pt.x * ucs.x_axis.y + pt.y * ucs.y_axis.y + pt.z * ucs.z_axis.y,
        ucs.origin.z + pt.x * ucs.x_axis.z + pt.y * ucs.y_axis.z + pt.z * ucs.z_axis.z,
    )
}

/// Transform a point from WCS into an orthonormal UCS.
pub fn wcs_to_ucs(pt: Point3D, ucs: &CoordinateSystem) -> Point3D {
    let dx = pt.x - ucs.origin.x;
    let dy = pt.y - ucs.origin.y;
    let dz = pt.z - ucs.origin.z;
    Point3D::new(
        dx * ucs.x_axis.x + dy * ucs.x_axis.y + dz * ucs.x_axis.z,
        dx * ucs.y_axis.x + dy * ucs.y_axis.y + dz * ucs.y_axis.z,
        dx * ucs.z_axis.x + dy * ucs.z_axis.y + dz * ucs.z_axis.z,
    )
}

/// Rotate a 3D point around the Z axis by `angle_deg` around `pivot`.
pub fn rotate_point_z(pt: Point3D, pivot: Point3D, angle_deg: f64) -> Point3D {
    let rad = angle_deg.to_radians();
    let (sin_a, cos_a) = rad.sin_cos();
    let dx = pt.x - pivot.x;
    let dy = pt.y - pivot.y;
    Point3D::new(
        pivot.x + dx * cos_a - dy * sin_a,
        pivot.y + dx * sin_a + dy * cos_a,
        pt.z,
    )
}

/// Uniformly scale a 3D point relative to `pivot`.
pub fn scale_point(pt: Point3D, pivot: Point3D, factor: f64) -> Point3D {
    Point3D::new(
        pivot.x + (pt.x - pivot.x) * factor,
        pivot.y + (pt.y - pivot.y) * factor,
        pivot.z + (pt.z - pivot.z) * factor,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use project_schema::CoordinateSystemKind;

    #[test]
    fn ucs_roundtrip_rotated_90_deg() {
        let ucs = CoordinateSystem {
            kind: CoordinateSystemKind::Ucs,
            origin: Point3D::new(100.0, 200.0, 0.0),
            x_axis: Point3D::new(0.0, 1.0, 0.0),
            y_axis: Point3D::new(-1.0, 0.0, 0.0),
            z_axis: Point3D::new(0.0, 0.0, 1.0),
        };
        let local = Point3D::new(10.0, 20.0, 5.0);
        let world = ucs_to_wcs(local, &ucs);
        assert!((world.x - 80.0).abs() < 1e-9);
        assert!((world.y - 210.0).abs() < 1e-9);
        assert!((world.z - 5.0).abs() < 1e-9);

        let back = wcs_to_ucs(world, &ucs);
        assert!((back.x - local.x).abs() < 1e-9);
        assert!((back.y - local.y).abs() < 1e-9);
        assert!((back.z - local.z).abs() < 1e-9);
    }
}
