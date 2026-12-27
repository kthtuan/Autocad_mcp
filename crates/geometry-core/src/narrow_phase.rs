//! Narrow-phase exact 2D XY geometry verification to pair with `spatial-index`
//! broad-phase AABB filtering.
//!
//! Distinguishes bounding-box intersection (which produces false positives on
//! diagonal lines, circles, arcs, and L-shaped polylines) from exact geometric
//! intersection and exact point-to-geometry Euclidean distance.

use crate::metrics::{distance_2d, tessellate_arc};
use project_schema::{BoundingBox3D, EntityGeometry, Point3D};

/// Exact 2D point-to-line-segment Euclidean distance.
pub fn point_to_segment_distance_2d(p: Point3D, a: Point3D, b: Point3D) -> f64 {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let len2 = dx * dx + dy * dy;
    if len2 <= 1e-12 {
        return distance_2d(p, a);
    }
    let t = (((p.x - a.x) * dx + (p.y - a.y) * dy) / len2).clamp(0.0, 1.0);
    let proj = Point3D::xy(a.x + t * dx, a.y + t * dy);
    distance_2d(p, proj)
}

/// Exact 2D segment-vs-AABB intersection test (Liang-Barsky clipping).
pub fn segment_intersects_box_2d(a: Point3D, b: Point3D, win: &BoundingBox3D) -> bool {
    let min_x = win.min.x.min(win.max.x);
    let max_x = win.min.x.max(win.max.x);
    let min_y = win.min.y.min(win.max.y);
    let max_y = win.min.y.max(win.max.y);

    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let mut t0 = 0.0_f64;
    let mut t1 = 1.0_f64;

    let checks = [
        (-dx, a.x - min_x),
        (dx, max_x - a.x),
        (-dy, a.y - min_y),
        (dy, max_y - a.y),
    ];

    for (p, q) in checks {
        if p.abs() <= 1e-12 {
            if q < -1e-9 {
                return false;
            }
        } else {
            let r = q / p;
            if p < 0.0 {
                if r > t1 {
                    return false;
                }
                if r > t0 {
                    t0 = r;
                }
            } else {
                if r < t0 {
                    return false;
                }
                if r < t1 {
                    t1 = r;
                }
            }
        }
    }
    t0 <= t1 + 1e-9
}

/// Exact 2D circle boundary (rim) vs AABB intersection test.
/// Returns true if the circle perimeter touches or passes through the box, OR if the box
/// lies strictly on/crosses the circle boundary.
pub fn circle_intersects_box_2d(center: Point3D, radius: f64, win: &BoundingBox3D) -> bool {
    let min_x = win.min.x.min(win.max.x);
    let max_x = win.min.x.max(win.max.x);
    let min_y = win.min.y.min(win.max.y);
    let max_y = win.min.y.max(win.max.y);

    // Closest point on box to center -> minimum distance from center to box
    let cx = center.x.clamp(min_x, max_x);
    let cy = center.y.clamp(min_y, max_y);
    let min_d = ((cx - center.x).powi(2) + (cy - center.y).powi(2)).sqrt();
    if min_d > radius + 1e-9 {
        return false; // Box is completely outside the circle disk
    }

    // Farthest corner of box from center -> if all 4 corners are strictly inside radius,
    // the circle perimeter surrounds the box without intersecting it.
    let corners = [
        (min_x, min_y),
        (max_x, min_y),
        (max_x, max_y),
        (min_x, max_y),
    ];
    let max_d = corners
        .iter()
        .map(|(x, y)| ((x - center.x).powi(2) + (y - center.y).powi(2)).sqrt())
        .fold(0.0_f64, f64::max);

    max_d >= radius - 1e-9
}

/// Narrow-phase exact 2D XY intersection check between a CAD geometry primitive and a 2D window.
/// Returns `Some(true/false)` when exact verification is implemented, or `None` for opaque entities
/// (e.g., Hatch/Dimension/Generic) that fall back to AABB broad-phase.
pub fn entity_intersects_window_2d_exact(
    geometry: &EntityGeometry,
    win: &BoundingBox3D,
) -> Option<bool> {
    let min_x = win.min.x.min(win.max.x);
    let max_x = win.min.x.max(win.max.x);
    let min_y = win.min.y.min(win.max.y);
    let max_y = win.min.y.max(win.max.y);
    let pt_in_box = |p: Point3D| p.x >= min_x - 1e-9 && p.x <= max_x + 1e-9 && p.y >= min_y - 1e-9 && p.y <= max_y + 1e-9;

    match geometry {
        EntityGeometry::Line { start, end } => Some(segment_intersects_box_2d(*start, *end, win)),
        EntityGeometry::Polyline {
            vertices,
            closed,
            elevation,
        } => {
            if vertices.is_empty() {
                return Some(false);
            }
            if vertices.len() == 1 {
                return Some(pt_in_box(Point3D::new(vertices[0].x, vertices[0].y, *elevation)));
            }
            for w in vertices.windows(2) {
                if segment_intersects_box_2d(
                    Point3D::new(w[0].x, w[0].y, *elevation),
                    Point3D::new(w[1].x, w[1].y, *elevation),
                    win,
                ) {
                    return Some(true);
                }
            }
            if *closed {
                let last = vertices.last().unwrap();
                let first = vertices.first().unwrap();
                if segment_intersects_box_2d(
                    Point3D::new(last.x, last.y, *elevation),
                    Point3D::new(first.x, first.y, *elevation),
                    win,
                ) {
                    return Some(true);
                }
            }
            Some(false)
        }
        EntityGeometry::Circle { center, radius, .. } => {
            Some(circle_intersects_box_2d(*center, *radius, win))
        }
        EntityGeometry::Arc {
            center,
            radius,
            start_angle_rad,
            end_angle_rad,
            ..
        } => {
            let pts = tessellate_arc(*center, *radius, *start_angle_rad, *end_angle_rad, 64);
            Some(pts.windows(2).any(|w| segment_intersects_box_2d(w[0], w[1], win)))
        }
        EntityGeometry::Spline {
            control_points,
            fit_points,
            closed,
            ..
        } => {
            let pts = if fit_points.len() >= 2 {
                fit_points
            } else {
                control_points
            };
            if pts.len() < 2 {
                return Some(pts.first().is_some_and(|p| pt_in_box(*p)));
            }
            let hit = pts.windows(2).any(|w| segment_intersects_box_2d(w[0], w[1], win))
                || (*closed && segment_intersects_box_2d(*pts.last().unwrap(), pts[0], win));
            Some(hit)
        }
        EntityGeometry::Text { position, .. } | EntityGeometry::Table { position, .. } => {
            Some(pt_in_box(*position))
        }
        EntityGeometry::Ellipse {
            center, major_axis, ..
        } => {
            let r = (major_axis.x * major_axis.x + major_axis.y * major_axis.y).sqrt();
            Some(circle_intersects_box_2d(*center, r, win))
        }
        EntityGeometry::Leader { vertices, .. } => {
            if vertices.len() < 2 {
                return Some(vertices.first().is_some_and(|p| pt_in_box(*p)));
            }
            Some(vertices.windows(2).any(|w| segment_intersects_box_2d(w[0], w[1], win)))
        }
        EntityGeometry::MLeader {
            text_position,
            leader_lines,
            ..
        } => {
            let hit_line = leader_lines
                .iter()
                .any(|seg| seg.windows(2).any(|w| segment_intersects_box_2d(w[0], w[1], win)));
            let hit_txt = text_position.is_some_and(pt_in_box);
            Some(hit_line || hit_txt)
        }
        EntityGeometry::Solid { vertices } => {
            if vertices.len() < 2 {
                return Some(vertices.first().is_some_and(|p| pt_in_box(*p)));
            }
            let hit = vertices.windows(2).any(|w| segment_intersects_box_2d(w[0], w[1], win))
                || segment_intersects_box_2d(*vertices.last().unwrap(), vertices[0], win);
            Some(hit)
        }
        // BlockReference geometry lives inside its nested BlockTableRecord: if insertion point is
        // inside, it definitely intersects; otherwise return None (never false-negative exclude!)
        EntityGeometry::BlockReference { insertion, .. } => {
            if pt_in_box(*insertion) {
                Some(true)
            } else {
                None
            }
        }
        EntityGeometry::Hatch { .. }
        | EntityGeometry::Dimension { .. }
        | EntityGeometry::Generic { .. } => None,
    }
}

/// Narrow-phase exact 2D XY Euclidean distance from point `p` to a CAD geometry primitive.
pub fn point_to_entity_distance_2d_exact(p: Point3D, geometry: &EntityGeometry) -> Option<f64> {
    match geometry {
        EntityGeometry::Line { start, end } => Some(point_to_segment_distance_2d(p, *start, *end)),
        EntityGeometry::Polyline {
            vertices,
            closed,
            elevation,
        } => {
            if vertices.is_empty() {
                return None;
            }
            if vertices.len() == 1 {
                return Some(distance_2d(p, Point3D::new(vertices[0].x, vertices[0].y, *elevation)));
            }
            let mut best = f64::INFINITY;
            for w in vertices.windows(2) {
                let d = point_to_segment_distance_2d(
                    p,
                    Point3D::new(w[0].x, w[0].y, *elevation),
                    Point3D::new(w[1].x, w[1].y, *elevation),
                );
                best = best.min(d);
            }
            if *closed {
                let last = vertices.last().unwrap();
                let first = vertices.first().unwrap();
                let d = point_to_segment_distance_2d(
                    p,
                    Point3D::new(last.x, last.y, *elevation),
                    Point3D::new(first.x, first.y, *elevation),
                );
                best = best.min(d);
            }
            Some(best)
        }
        EntityGeometry::Circle { center, radius, .. } => {
            Some((distance_2d(p, *center) - radius).abs())
        }
        EntityGeometry::Arc {
            center,
            radius,
            start_angle_rad,
            end_angle_rad,
            ..
        } => {
            let pts = tessellate_arc(*center, *radius, *start_angle_rad, *end_angle_rad, 64);
            let mut best = f64::INFINITY;
            for w in pts.windows(2) {
                best = best.min(point_to_segment_distance_2d(p, w[0], w[1]));
            }
            Some(best)
        }
        EntityGeometry::Spline {
            control_points,
            fit_points,
            closed,
            ..
        } => {
            let pts = if fit_points.len() >= 2 {
                fit_points
            } else {
                control_points
            };
            if pts.len() < 2 {
                return pts.first().map(|pt| distance_2d(p, *pt));
            }
            let mut best = f64::INFINITY;
            for w in pts.windows(2) {
                best = best.min(point_to_segment_distance_2d(p, w[0], w[1]));
            }
            if *closed {
                best = best.min(point_to_segment_distance_2d(p, *pts.last().unwrap(), pts[0]));
            }
            Some(best)
        }
        EntityGeometry::Text { position, .. } | EntityGeometry::Table { position, .. } => {
            Some(distance_2d(p, *position))
        }
        EntityGeometry::Ellipse {
            center, major_axis, ..
        } => {
            let r = (major_axis.x * major_axis.x + major_axis.y * major_axis.y).sqrt();
            Some((distance_2d(p, *center) - r).abs())
        }
        EntityGeometry::Leader { vertices, .. } => {
            if vertices.is_empty() {
                return None;
            }
            if vertices.len() == 1 {
                return Some(distance_2d(p, vertices[0]));
            }
            let mut best = f64::INFINITY;
            for w in vertices.windows(2) {
                best = best.min(point_to_segment_distance_2d(p, w[0], w[1]));
            }
            Some(best)
        }
        EntityGeometry::MLeader {
            text_position,
            leader_lines,
            ..
        } => {
            let mut best = text_position.map(|tp| distance_2d(p, tp)).unwrap_or(f64::INFINITY);
            for seg in leader_lines {
                for w in seg.windows(2) {
                    best = best.min(point_to_segment_distance_2d(p, w[0], w[1]));
                }
            }
            if best.is_finite() { Some(best) } else { None }
        }
        EntityGeometry::Solid { vertices } => {
            if vertices.len() < 2 {
                return vertices.first().map(|pt| distance_2d(p, *pt));
            }
            let mut best = f64::INFINITY;
            for w in vertices.windows(2) {
                best = best.min(point_to_segment_distance_2d(p, w[0], w[1]));
            }
            best = best.min(point_to_segment_distance_2d(p, *vertices.last().unwrap(), vertices[0]));
            Some(best)
        }
        EntityGeometry::BlockReference { insertion, .. } => Some(distance_2d(p, *insertion)),
        EntityGeometry::Hatch { .. }
        | EntityGeometry::Dimension { .. }
        | EntityGeometry::Generic { .. } => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagonal_line_rejects_aabb_false_positive() {
        // Diagonal line (0,0) -> (1000,1000): AABB covers [0..1000] x [0..1000],
        // so broad-phase hits top-left window [0..100] x [900..1000],
        // but narrow-phase MUST return false!
        let diag = EntityGeometry::Line {
            start: Point3D::xy(0.0, 0.0),
            end: Point3D::xy(1000.0, 1000.0),
        };
        let top_left = BoundingBox3D {
            min: Point3D::xy(0.0, 900.0),
            max: Point3D::xy(100.0, 1000.0),
        };
        let center_box = BoundingBox3D {
            min: Point3D::xy(450.0, 450.0),
            max: Point3D::xy(550.0, 550.0),
        };
        assert_eq!(entity_intersects_window_2d_exact(&diag, &top_left), Some(false));
        assert_eq!(entity_intersects_window_2d_exact(&diag, &center_box), Some(true));

        // Exact distance from (0, 1000) to diagonal is 1000 / sqrt(2) = 707.10678...
        let exact_d = point_to_entity_distance_2d_exact(Point3D::xy(0.0, 1000.0), &diag).unwrap();
        assert!((exact_d - 707.1067811865).abs() < 1e-6);
    }

    #[test]
    fn circle_perimeter_vs_interior_and_corner_boxes() {
        let circ = EntityGeometry::Circle {
            center: Point3D::xy(0.0, 0.0),
            radius: 100.0,
            normal: Point3D::new(0.0, 0.0, 1.0),
        };
        // Corner of circle's AABB [80..100] x [80..100] is outside circle (dist to (80,80) = 113.13 > 100)
        let corner_outside = BoundingBox3D {
            min: Point3D::xy(80.0, 80.0),
            max: Point3D::xy(100.0, 100.0),
        };
        assert_eq!(entity_intersects_window_2d_exact(&circ, &corner_outside), Some(false));

        // Box crossing rim at x=100
        let rim_box = BoundingBox3D {
            min: Point3D::xy(90.0, -10.0),
            max: Point3D::xy(110.0, 10.0),
        };
        assert_eq!(entity_intersects_window_2d_exact(&circ, &rim_box), Some(true));
    }
}
