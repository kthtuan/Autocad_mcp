use crate::DEFAULT_EPSILON;
use project_schema::{BoundingBox3D, EntityGeometry, Point3D, PolylineVertex};
use std::f64::consts::PI;

/// 3D Euclidean distance between two points.
pub fn distance_3d(a: Point3D, b: Point3D) -> f64 {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let dz = b.z - a.z;
    (dx * dx + dy * dy + dz * dz).sqrt()
}

/// 2D XY Euclidean distance between two points.
pub fn distance_2d(a: Point3D, b: Point3D) -> f64 {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    (dx * dx + dy * dy).sqrt()
}

/// Length of a polyline segment from `a` to `b`, accounting for AutoCAD `bulge = tan(theta/4)`.
pub fn polyline_segment_length(a: &PolylineVertex, b: &PolylineVertex) -> f64 {
    let chord = ((b.x - a.x).powi(2) + (b.y - a.y).powi(2)).sqrt();
    if chord <= DEFAULT_EPSILON || a.bulge.abs() <= DEFAULT_EPSILON {
        return chord;
    }
    let theta = 4.0 * a.bulge.abs().atan();
    let half_sin = (theta / 2.0).sin();
    if half_sin.abs() <= DEFAULT_EPSILON {
        return chord;
    }
    let radius = chord / (2.0 * half_sin);
    radius * theta
}

/// Total perimeter / length of a polyline.
pub fn polyline_length(vertices: &[PolylineVertex], closed: bool) -> f64 {
    if vertices.len() < 2 {
        return 0.0;
    }
    let mut total = 0.0;
    for pair in vertices.windows(2) {
        total += polyline_segment_length(&pair[0], &pair[1]);
    }
    if closed && vertices.len() >= 2 {
        total += polyline_segment_length(
            vertices.last().expect("len >= 2"),
            vertices.first().expect("len >= 2"),
        );
    }
    total
}

/// Signed area of a closed polyline (positive = CCW, negative = CW), including arc bulge sectors.
pub fn polyline_signed_area(vertices: &[PolylineVertex], closed: bool) -> Option<f64> {
    if !closed || vertices.len() < 3 {
        return None;
    }
    let mut area2 = 0.0;
    let mut bulge_area = 0.0;
    let n = vertices.len();
    for i in 0..n {
        let a = &vertices[i];
        let b = &vertices[(i + 1) % n];
        area2 += a.x * b.y - b.x * a.y;

        if a.bulge.abs() > DEFAULT_EPSILON {
            let chord = ((b.x - a.x).powi(2) + (b.y - a.y).powi(2)).sqrt();
            if chord > DEFAULT_EPSILON {
                let theta = 4.0 * a.bulge.abs().atan();
                let half_sin = (theta / 2.0).sin();
                if half_sin.abs() > DEFAULT_EPSILON {
                    let radius = chord / (2.0 * half_sin);
                    let sector = 0.5 * radius * radius * (theta - theta.sin());
                    if a.bulge > 0.0 {
                        bulge_area += sector;
                    } else {
                        bulge_area -= sector;
                    }
                }
            }
        }
    }
    Some(0.5 * area2 + bulge_area)
}

/// Unsigned area of a closed polyline.
pub fn polyline_area(vertices: &[PolylineVertex], closed: bool) -> Option<f64> {
    polyline_signed_area(vertices, closed).map(f64::abs)
}

/// Circle circumference.
pub fn circle_circumference(radius: f64) -> f64 {
    2.0 * PI * radius
}

/// Circle area.
pub fn circle_area(radius: f64) -> f64 {
    PI * radius * radius
}

/// 2D line-segment intersection between `(a1, a2)` and `(b1, b2)`.
/// Returns `Some(Point3D)` (at `z = a1.z`) if the closed segments intersect at a single point.
pub fn segment_intersection_2d(
    a1: Point3D,
    a2: Point3D,
    b1: Point3D,
    b2: Point3D,
    eps: f64,
) -> Option<Point3D> {
    let r_x = a2.x - a1.x;
    let r_y = a2.y - a1.y;
    let s_x = b2.x - b1.x;
    let s_y = b2.y - b1.y;
    let denom = r_x * s_y - r_y * s_x;
    if denom.abs() <= eps {
        return None; // Parallel or collinear
    }
    let qp_x = b1.x - a1.x;
    let qp_y = b1.y - a1.y;
    let t = (qp_x * s_y - qp_y * s_x) / denom;
    let u = (qp_x * r_y - qp_y * r_x) / denom;
    if (-eps..=1.0 + eps).contains(&t) && (-eps..=1.0 + eps).contains(&u) {
        Some(Point3D::new(a1.x + t * r_x, a1.y + t * r_y, a1.z))
    } else {
        None
    }
}

/// Compute tight (or conservative for arcs/bulges) 3D bounding box for a CAD geometry primitive.
pub fn compute_bounds(geometry: &EntityGeometry) -> Option<BoundingBox3D> {
    match geometry {
        EntityGeometry::Line { start, end } => BoundingBox3D::from_points(&[*start, *end]),
        EntityGeometry::Polyline {
            vertices,
            elevation,
            ..
        } => {
            let pts: Vec<Point3D> = vertices
                .iter()
                .map(|v| Point3D::new(v.x, v.y, *elevation))
                .collect();
            BoundingBox3D::from_points(&pts)
        }
        EntityGeometry::Circle { center, radius, .. }
        | EntityGeometry::Arc { center, radius, .. } => Some(BoundingBox3D {
            min: Point3D::new(center.x - radius, center.y - radius, center.z),
            max: Point3D::new(center.x + radius, center.y + radius, center.z),
        }),
        EntityGeometry::BlockReference { insertion, .. } => Some(BoundingBox3D {
            min: *insertion,
            max: *insertion,
        }),
        EntityGeometry::Generic { .. } => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rectangle_polyline_area_and_perimeter() {
        let verts = vec![
            PolylineVertex {
                x: 0.0,
                y: 0.0,
                bulge: 0.0,
                start_width: None,
                end_width: None,
            },
            PolylineVertex {
                x: 4000.0,
                y: 0.0,
                bulge: 0.0,
                start_width: None,
                end_width: None,
            },
            PolylineVertex {
                x: 4000.0,
                y: 3000.0,
                bulge: 0.0,
                start_width: None,
                end_width: None,
            },
            PolylineVertex {
                x: 0.0,
                y: 3000.0,
                bulge: 0.0,
                start_width: None,
                end_width: None,
            },
        ];
        assert!((polyline_length(&verts, true) - 14000.0).abs() < 1e-6);
        assert!((polyline_area(&verts, true).unwrap() - 12_000_000.0).abs() < 1e-3);
    }

    #[test]
    fn segment_intersection_finds_cross() {
        let hit = segment_intersection_2d(
            Point3D::xy(0.0, 0.0),
            Point3D::xy(10.0, 10.0),
            Point3D::xy(0.0, 10.0),
            Point3D::xy(10.0, 0.0),
            DEFAULT_EPSILON,
        )
        .unwrap();
        assert!((hit.x - 5.0).abs() < 1e-6);
        assert!((hit.y - 5.0).abs() < 1e-6);
    }

    #[test]
    fn circle_metrics_match_pi() {
        assert!((circle_area(10.0) - 100.0 * PI).abs() < 1e-9);
        assert!((circle_circumference(10.0) - 20.0 * PI).abs() < 1e-9);
    }
}
