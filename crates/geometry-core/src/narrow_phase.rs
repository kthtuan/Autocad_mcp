//! Narrow-phase 2D XY geometry verification paired with `spatial-index`
//! broad-phase AABB filtering.
//!
//! Explicitly distinguishes three verification accuracy tiers:
//! - `Exact`: Analytical 2D geometric checks (`Line`, `Polyline` incl. bulge arcs, `Circle`,
//!   `Arc`, `Leader`, filled `Solid`).
//! - `Approximate`: High-resolution curve tessellation or anchor-based checks (`Ellipse`,
//!   `Spline`, `Text`/`MText`, `MLeader`).
//! - `Unsupported`: Opaque or composite CAD entities (`BlockReference`, `Table`, `Hatch`,
//!   `Dimension`, `Generic`) where narrow-phase returns `None` instead of guessing.

use crate::metrics::{
    bulge_arc_2d, distance_2d, tessellate_arc_ocs, tessellate_circle_ocs, tessellate_ellipse,
};
use project_schema::{BoundingBox3D, EntityGeometry, Point3D};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::f64::consts::{FRAC_PI_2, PI};

/// Accuracy tier of a narrow-phase 2D geometric verification check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GeometryVerificationAccuracy {
    /// Analytical 2D geometry intersection / Euclidean distance (zero discretization error).
    Exact,
    /// Tessellated curve (`Ellipse`, `Spline`) or anchor-point approximation (`Text`, `MLeader`).
    Approximate,
    /// Opaque/composite entity (`BlockReference`, `Hatch`, `Table`, `Dimension`, `Generic`);
    /// narrow-phase returns `None` rather than fabricating a distance or intersection.
    Unsupported,
}

/// Result of a narrow-phase 2D window intersection check with explicit accuracy tier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WindowIntersectionCheck {
    pub intersects: Option<bool>,
    pub accuracy: GeometryVerificationAccuracy,
}

/// Result of a narrow-phase 2D point-to-entity distance check with explicit accuracy tier.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PointDistanceCheck {
    pub distance: Option<f64>,
    pub accuracy: GeometryVerificationAccuracy,
}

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
/// Returns true if the circle perimeter touches or passes through the box.
pub fn circle_intersects_box_2d(center: Point3D, radius: f64, win: &BoundingBox3D) -> bool {
    let min_x = win.min.x.min(win.max.x);
    let max_x = win.min.x.max(win.max.x);
    let min_y = win.min.y.min(win.max.y);
    let max_y = win.min.y.max(win.max.y);

    let cx = center.x.clamp(min_x, max_x);
    let cy = center.y.clamp(min_y, max_y);
    let min_d = ((cx - center.x).powi(2) + (cy - center.y).powi(2)).sqrt();
    if min_d > radius + 1e-9 {
        return false;
    }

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

#[inline]
fn angle_in_ccw_arc(angle: f64, start: f64, sweep: f64) -> bool {
    let tau = 2.0 * PI;
    if sweep >= tau - 1e-9 {
        return true;
    }
    let s = start.rem_euclid(tau);
    let d = (angle.rem_euclid(tau) - s).rem_euclid(tau);
    d <= sweep + 1e-9 || (tau - d) <= 1e-9
}

#[inline]
fn ccw_arc_sweep(start_angle_rad: f64, end_angle_rad: f64) -> f64 {
    let tau = 2.0 * PI;
    let raw = end_angle_rad - start_angle_rad;
    if raw.abs() >= tau - 1e-9 {
        tau
    } else {
        let s = raw.rem_euclid(tau);
        if s <= 1e-12 { tau } else { s }
    }
}

/// Analytical exact 2D circular arc vs AABB intersection test.
pub fn arc_intersects_box_2d(
    center: Point3D,
    radius: f64,
    start_angle_rad: f64,
    end_angle_rad: f64,
    win: &BoundingBox3D,
) -> bool {
    if !circle_intersects_box_2d(center, radius, win) {
        return false;
    }
    let sweep = ccw_arc_sweep(start_angle_rad, end_angle_rad);
    if sweep >= 2.0 * PI - 1e-9 {
        return true;
    }

    let min_x = win.min.x.min(win.max.x);
    let max_x = win.min.x.max(win.max.x);
    let min_y = win.min.y.min(win.max.y);
    let max_y = win.min.y.max(win.max.y);
    let pt_in_box = |x: f64, y: f64| {
        x >= min_x - 1e-9 && x <= max_x + 1e-9 && y >= min_y - 1e-9 && y <= max_y + 1e-9
    };

    // 1. Arc endpoints inside box
    let sx = center.x + radius * start_angle_rad.cos();
    let sy = center.y + radius * start_angle_rad.sin();
    if pt_in_box(sx, sy) {
        return true;
    }
    let ex = center.x + radius * end_angle_rad.cos();
    let ey = center.y + radius * end_angle_rad.sin();
    if pt_in_box(ex, ey) {
        return true;
    }

    // 2. Cardinal extrema on arc inside box (covers arc entirely spanning inside box if needed)
    for ang in [0.0, FRAC_PI_2, PI, 3.0 * FRAC_PI_2] {
        if angle_in_ccw_arc(ang, start_angle_rad, sweep) {
            let px = center.x + radius * ang.cos();
            let py = center.y + radius * ang.sin();
            if pt_in_box(px, py) {
                return true;
            }
        }
    }

    // 3. Exact intersections with all 4 AABB edges
    let r2 = radius * radius;
    for xv in [min_x, max_x] {
        let dx = xv - center.x;
        let rem = r2 - dx * dx;
        if rem >= -1e-7 {
            let dy = rem.max(0.0).sqrt();
            for y in [center.y - dy, center.y + dy] {
                if y >= min_y - 1e-9
                    && y <= max_y + 1e-9
                    && angle_in_ccw_arc((y - center.y).atan2(dx), start_angle_rad, sweep)
                {
                    return true;
                }
            }
        }
    }
    for yv in [min_y, max_y] {
        let dy = yv - center.y;
        let rem = r2 - dy * dy;
        if rem >= -1e-7 {
            let dx = rem.max(0.0).sqrt();
            for x in [center.x - dx, center.x + dx] {
                if x >= min_x - 1e-9
                    && x <= max_x + 1e-9
                    && angle_in_ccw_arc(dy.atan2(x - center.x), start_angle_rad, sweep)
                {
                    return true;
                }
            }
        }
    }

    false
}

/// Analytical exact 2D Euclidean distance from point `p` to a circular arc.
pub fn point_to_arc_distance_2d(
    p: Point3D,
    center: Point3D,
    radius: f64,
    start_angle_rad: f64,
    end_angle_rad: f64,
) -> f64 {
    let sweep = ccw_arc_sweep(start_angle_rad, end_angle_rad);
    let d_center = distance_2d(p, center);
    if d_center <= 1e-12 || sweep >= 2.0 * PI - 1e-9 {
        return (d_center - radius).abs();
    }
    let ang = (p.y - center.y).atan2(p.x - center.x);
    if angle_in_ccw_arc(ang, start_angle_rad, sweep) {
        (d_center - radius).abs()
    } else {
        let s = Point3D::xy(
            center.x + radius * start_angle_rad.cos(),
            center.y + radius * start_angle_rad.sin(),
        );
        let e = Point3D::xy(
            center.x + radius * end_angle_rad.cos(),
            center.y + radius * end_angle_rad.sin(),
        );
        distance_2d(p, s).min(distance_2d(p, e))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OcsNormalKind {
    PlusZ,
    MinusZ,
    Tilted,
    Invalid,
}

pub fn classify_ocs_normal(normal: Point3D) -> OcsNormalKind {
    if !normal.x.is_finite() || !normal.y.is_finite() || !normal.z.is_finite() {
        return OcsNormalKind::Invalid;
    }
    let len = (normal.x * normal.x + normal.y * normal.y + normal.z * normal.z).sqrt();
    if len <= 1e-12 {
        return OcsNormalKind::Invalid;
    }
    let nz = normal.z / len;
    if nz >= 1.0 - 1e-6 {
        OcsNormalKind::PlusZ
    } else if nz <= -1.0 + 1e-6 {
        OcsNormalKind::MinusZ
    } else {
        OcsNormalKind::Tilted
    }
}

/// Convert AutoCAD `AcDbSolid` bowtie vertex order `(0, 1, 2, 3)` into perimeter polygon order.
fn solid_perimeter_vertices(vertices: &[Point3D]) -> Vec<Point3D> {
    match vertices.len() {
        0..=2 => vertices.to_vec(),
        3 => vec![vertices[0], vertices[1], vertices[2]],
        _ => {
            if distance_2d(vertices[2], vertices[3]) <= 1e-9 {
                vec![vertices[0], vertices[1], vertices[2]]
            } else {
                vec![vertices[0], vertices[1], vertices[3], vertices[2]]
            }
        }
    }
}

fn point_in_polygon_2d(p: Point3D, poly: &[Point3D]) -> bool {
    if poly.len() < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let pi = poly[i];
        let pj = poly[j];
        let cond = (pi.y > p.y) != (pj.y > p.y);
        if cond {
            let x_int = (pj.x - pi.x) * (p.y - pi.y) / (pj.y - pi.y) + pi.x;
            if p.x < x_int {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

/// Narrow-phase 2D XY window intersection check returning BOTH the intersection result
/// and an explicit `GeometryVerificationAccuracy` (`Exact`, `Approximate`, or `Unsupported`).
pub fn check_entity_window_intersection_2d(
    geometry: &EntityGeometry,
    win: &BoundingBox3D,
) -> WindowIntersectionCheck {
    let min_x = win.min.x.min(win.max.x);
    let max_x = win.min.x.max(win.max.x);
    let min_y = win.min.y.min(win.max.y);
    let max_y = win.min.y.max(win.max.y);
    let pt_in_box = |p: Point3D| {
        p.x >= min_x - 1e-9 && p.x <= max_x + 1e-9 && p.y >= min_y - 1e-9 && p.y <= max_y + 1e-9
    };

    match geometry {
        EntityGeometry::Line { start, end } => WindowIntersectionCheck {
            intersects: Some(segment_intersects_box_2d(*start, *end, win)),
            accuracy: GeometryVerificationAccuracy::Exact,
        },
        EntityGeometry::Polyline {
            vertices,
            closed,
            elevation,
            normal,
        } => {
            let ocs_kind = classify_ocs_normal(*normal);
            if ocs_kind == OcsNormalKind::Invalid {
                return WindowIntersectionCheck {
                    intersects: None,
                    accuracy: GeometryVerificationAccuracy::Unsupported,
                };
            }
            if ocs_kind == OcsNormalKind::Tilted
                && vertices.iter().any(|v| v.bulge.abs() > 1e-9)
            {
                // A tilted 3D bulged polyline projects to elliptical arcs in XY; 2D circular bulge math is invalid.
                return WindowIntersectionCheck {
                    intersects: None,
                    accuracy: GeometryVerificationAccuracy::Unsupported,
                };
            }
            let accuracy = match ocs_kind {
                OcsNormalKind::PlusZ | OcsNormalKind::MinusZ => GeometryVerificationAccuracy::Exact,
                OcsNormalKind::Tilted => GeometryVerificationAccuracy::Approximate,
                OcsNormalKind::Invalid => GeometryVerificationAccuracy::Unsupported,
            };
            if vertices.is_empty() {
                return WindowIntersectionCheck {
                    intersects: Some(false),
                    accuracy,
                };
            }
            if vertices.len() == 1 {
                return WindowIntersectionCheck {
                    intersects: Some(pt_in_box(Point3D::new(
                        vertices[0].x,
                        vertices[0].y,
                        *elevation,
                    ))),
                    accuracy,
                };
            }
            let seg_count = if *closed {
                vertices.len()
            } else {
                vertices.len() - 1
            };
            for i in 0..seg_count {
                let va = &vertices[i];
                let vb = &vertices[(i + 1) % vertices.len()];
                let pa = Point3D::new(va.x, va.y, *elevation);
                let pb = Point3D::new(vb.x, vb.y, *elevation);
                let hit = if va.bulge.abs() > 1e-9 {
                    if let Some((ctr, r, sa, ea)) = bulge_arc_2d(pa, pb, va.bulge) {
                        arc_intersects_box_2d(ctr, r, sa, ea, win)
                    } else {
                        segment_intersects_box_2d(pa, pb, win)
                    }
                } else {
                    segment_intersects_box_2d(pa, pb, win)
                };
                if hit {
                    return WindowIntersectionCheck {
                        intersects: Some(true),
                        accuracy,
                    };
                }
            }
            WindowIntersectionCheck {
                intersects: Some(false),
                accuracy,
            }
        }
        EntityGeometry::Circle {
            center,
            radius,
            normal,
        } => match classify_ocs_normal(*normal) {
            OcsNormalKind::PlusZ | OcsNormalKind::MinusZ => WindowIntersectionCheck {
                intersects: Some(circle_intersects_box_2d(*center, *radius, win)),
                accuracy: GeometryVerificationAccuracy::Exact,
            },
            OcsNormalKind::Tilted => {
                // Tilted 3D Circle projects to a 2D ellipse (or line segment) in XY:
                // NEVER report Exact; tessellate the true OCS->WCS projection as Approximate.
                let pts = tessellate_circle_ocs(*center, *radius, *normal, 128);
                let hit = pts
                    .windows(2)
                    .any(|w| segment_intersects_box_2d(w[0], w[1], win));
                WindowIntersectionCheck {
                    intersects: Some(hit),
                    accuracy: GeometryVerificationAccuracy::Approximate,
                }
            }
            OcsNormalKind::Invalid => WindowIntersectionCheck {
                intersects: None,
                accuracy: GeometryVerificationAccuracy::Unsupported,
            },
        },
        EntityGeometry::Arc {
            center,
            radius,
            start_angle_rad,
            end_angle_rad,
            normal,
        } => match classify_ocs_normal(*normal) {
            OcsNormalKind::PlusZ => WindowIntersectionCheck {
                intersects: Some(arc_intersects_box_2d(
                    *center,
                    *radius,
                    *start_angle_rad,
                    *end_angle_rad,
                    win,
                )),
                accuracy: GeometryVerificationAccuracy::Exact,
            },
            OcsNormalKind::MinusZ => {
                // AutoCAD Arbitrary Axis for normal=(0,0,-1) has Ax=(-1,0,0), Ay=(0,1,0),
                // reflecting OCS angles t -> PI - t so CCW WCS arc is [PI - end, PI - start].
                WindowIntersectionCheck {
                    intersects: Some(arc_intersects_box_2d(
                        *center,
                        *radius,
                        PI - *end_angle_rad,
                        PI - *start_angle_rad,
                        win,
                    )),
                    accuracy: GeometryVerificationAccuracy::Exact,
                }
            }
            OcsNormalKind::Tilted => {
                let pts = tessellate_arc_ocs(
                    *center,
                    *radius,
                    *start_angle_rad,
                    *end_angle_rad,
                    *normal,
                    128,
                );
                let hit = pts
                    .windows(2)
                    .any(|w| segment_intersects_box_2d(w[0], w[1], win));
                WindowIntersectionCheck {
                    intersects: Some(hit),
                    accuracy: GeometryVerificationAccuracy::Approximate,
                }
            }
            OcsNormalKind::Invalid => WindowIntersectionCheck {
                intersects: None,
                accuracy: GeometryVerificationAccuracy::Unsupported,
            },
        },
        EntityGeometry::Leader { vertices, .. } => {
            let hit = if vertices.len() < 2 {
                vertices.first().is_some_and(|p| pt_in_box(*p))
            } else {
                vertices
                    .windows(2)
                    .any(|w| segment_intersects_box_2d(w[0], w[1], win))
            };
            WindowIntersectionCheck {
                intersects: Some(hit),
                accuracy: GeometryVerificationAccuracy::Exact,
            }
        }
        EntityGeometry::Solid { vertices } => {
            let poly = solid_perimeter_vertices(vertices);
            let hit = if poly.is_empty() {
                false
            } else if poly.len() == 1 {
                pt_in_box(poly[0])
            } else if poly.len() == 2 {
                segment_intersects_box_2d(poly[0], poly[1], win)
            } else {
                let edge_hit = poly
                    .windows(2)
                    .any(|w| segment_intersects_box_2d(w[0], w[1], win))
                    || segment_intersects_box_2d(*poly.last().unwrap(), poly[0], win);
                let box_center_inside = point_in_polygon_2d(
                    Point3D::xy(0.5 * (min_x + max_x), 0.5 * (min_y + max_y)),
                    &poly,
                );
                let poly_vertex_inside = poly.iter().any(|&v| pt_in_box(v));
                edge_hit || box_center_inside || poly_vertex_inside
            };
            WindowIntersectionCheck {
                intersects: Some(hit),
                accuracy: GeometryVerificationAccuracy::Exact,
            }
        }
        EntityGeometry::Ellipse {
            center,
            major_axis,
            radius_ratio,
            start_angle_rad,
            end_angle_rad,
            normal,
        } => {
            if classify_ocs_normal(*normal) == OcsNormalKind::Invalid
                || !major_axis.is_finite()
                || (major_axis.x * major_axis.x
                    + major_axis.y * major_axis.y
                    + major_axis.z * major_axis.z)
                    <= 1e-12
            {
                return WindowIntersectionCheck {
                    intersects: None,
                    accuracy: GeometryVerificationAccuracy::Unsupported,
                };
            }
            let pts = tessellate_ellipse(
                *center,
                *major_axis,
                *radius_ratio,
                *start_angle_rad,
                *end_angle_rad,
                *normal,
                128,
            );
            let hit = pts
                .windows(2)
                .any(|w| segment_intersects_box_2d(w[0], w[1], win));
            WindowIntersectionCheck {
                intersects: Some(hit),
                accuracy: GeometryVerificationAccuracy::Approximate,
            }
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
            let hit = if pts.len() < 2 {
                pts.first().is_some_and(|p| pt_in_box(*p))
            } else {
                pts.windows(2)
                    .any(|w| segment_intersects_box_2d(w[0], w[1], win))
                    || (*closed && segment_intersects_box_2d(*pts.last().unwrap(), pts[0], win))
            };
            WindowIntersectionCheck {
                intersects: Some(hit),
                accuracy: GeometryVerificationAccuracy::Approximate,
            }
        }
        EntityGeometry::Text { position, .. } => WindowIntersectionCheck {
            intersects: Some(pt_in_box(*position)),
            accuracy: GeometryVerificationAccuracy::Approximate,
        },
        EntityGeometry::MLeader {
            text_position,
            leader_lines,
            ..
        } => {
            let hit_line = leader_lines
                .iter()
                .any(|seg| seg.windows(2).any(|w| segment_intersects_box_2d(w[0], w[1], win)));
            let hit_txt = text_position.is_some_and(pt_in_box);
            WindowIntersectionCheck {
                intersects: Some(hit_line || hit_txt),
                accuracy: GeometryVerificationAccuracy::Approximate,
            }
        }
        // Opaque / composite entities: never fabricate narrow-phase claims;
        // use expand_blocks=true for BlockReference.
        EntityGeometry::BlockReference { .. }
        | EntityGeometry::Table { .. }
        | EntityGeometry::Hatch { .. }
        | EntityGeometry::Dimension { .. }
        | EntityGeometry::Generic { .. } => WindowIntersectionCheck {
            intersects: None,
            accuracy: GeometryVerificationAccuracy::Unsupported,
        },
    }
}

/// Narrow-phase 2D XY Euclidean distance from point `p` to a CAD geometry primitive
/// with explicit `GeometryVerificationAccuracy` (`Exact`, `Approximate`, or `Unsupported`).
pub fn check_point_to_entity_distance_2d(
    p: Point3D,
    geometry: &EntityGeometry,
) -> PointDistanceCheck {
    match geometry {
        EntityGeometry::Line { start, end } => PointDistanceCheck {
            distance: Some(point_to_segment_distance_2d(p, *start, *end)),
            accuracy: GeometryVerificationAccuracy::Exact,
        },
        EntityGeometry::Polyline {
            vertices,
            closed,
            elevation,
            normal,
        } => {
            let ocs_kind = classify_ocs_normal(*normal);
            if ocs_kind == OcsNormalKind::Invalid {
                return PointDistanceCheck {
                    distance: None,
                    accuracy: GeometryVerificationAccuracy::Unsupported,
                };
            }
            if ocs_kind == OcsNormalKind::Tilted
                && vertices.iter().any(|v| v.bulge.abs() > 1e-9)
            {
                return PointDistanceCheck {
                    distance: None,
                    accuracy: GeometryVerificationAccuracy::Unsupported,
                };
            }
            let accuracy = match ocs_kind {
                OcsNormalKind::PlusZ | OcsNormalKind::MinusZ => GeometryVerificationAccuracy::Exact,
                OcsNormalKind::Tilted => GeometryVerificationAccuracy::Approximate,
                OcsNormalKind::Invalid => GeometryVerificationAccuracy::Unsupported,
            };
            if vertices.is_empty() {
                return PointDistanceCheck {
                    distance: None,
                    accuracy: GeometryVerificationAccuracy::Unsupported,
                };
            }
            if vertices.len() == 1 {
                return PointDistanceCheck {
                    distance: Some(distance_2d(
                        p,
                        Point3D::new(vertices[0].x, vertices[0].y, *elevation),
                    )),
                    accuracy,
                };
            }
            let seg_count = if *closed {
                vertices.len()
            } else {
                vertices.len() - 1
            };
            let mut best = f64::INFINITY;
            for i in 0..seg_count {
                let va = &vertices[i];
                let vb = &vertices[(i + 1) % vertices.len()];
                let pa = Point3D::new(va.x, va.y, *elevation);
                let pb = Point3D::new(vb.x, vb.y, *elevation);
                let d = if va.bulge.abs() > 1e-9 {
                    if let Some((ctr, r, sa, ea)) = bulge_arc_2d(pa, pb, va.bulge) {
                        point_to_arc_distance_2d(p, ctr, r, sa, ea)
                    } else {
                        point_to_segment_distance_2d(p, pa, pb)
                    }
                } else {
                    point_to_segment_distance_2d(p, pa, pb)
                };
                best = best.min(d);
            }
            PointDistanceCheck {
                distance: Some(best),
                accuracy,
            }
        }
        EntityGeometry::Circle {
            center,
            radius,
            normal,
        } => match classify_ocs_normal(*normal) {
            OcsNormalKind::PlusZ | OcsNormalKind::MinusZ => PointDistanceCheck {
                distance: Some((distance_2d(p, *center) - radius).abs()),
                accuracy: GeometryVerificationAccuracy::Exact,
            },
            OcsNormalKind::Tilted => {
                let pts = tessellate_circle_ocs(*center, *radius, *normal, 192);
                let mut best = f64::INFINITY;
                for w in pts.windows(2) {
                    best = best.min(point_to_segment_distance_2d(p, w[0], w[1]));
                }
                PointDistanceCheck {
                    distance: if best.is_finite() { Some(best) } else { None },
                    accuracy: GeometryVerificationAccuracy::Approximate,
                }
            }
            OcsNormalKind::Invalid => PointDistanceCheck {
                distance: None,
                accuracy: GeometryVerificationAccuracy::Unsupported,
            },
        },
        EntityGeometry::Arc {
            center,
            radius,
            start_angle_rad,
            end_angle_rad,
            normal,
        } => match classify_ocs_normal(*normal) {
            OcsNormalKind::PlusZ => PointDistanceCheck {
                distance: Some(point_to_arc_distance_2d(
                    p,
                    *center,
                    *radius,
                    *start_angle_rad,
                    *end_angle_rad,
                )),
                accuracy: GeometryVerificationAccuracy::Exact,
            },
            OcsNormalKind::MinusZ => PointDistanceCheck {
                distance: Some(point_to_arc_distance_2d(
                    p,
                    *center,
                    *radius,
                    PI - *end_angle_rad,
                    PI - *start_angle_rad,
                )),
                accuracy: GeometryVerificationAccuracy::Exact,
            },
            OcsNormalKind::Tilted => {
                let pts = tessellate_arc_ocs(
                    *center,
                    *radius,
                    *start_angle_rad,
                    *end_angle_rad,
                    *normal,
                    192,
                );
                let mut best = f64::INFINITY;
                for w in pts.windows(2) {
                    best = best.min(point_to_segment_distance_2d(p, w[0], w[1]));
                }
                PointDistanceCheck {
                    distance: if best.is_finite() { Some(best) } else { None },
                    accuracy: GeometryVerificationAccuracy::Approximate,
                }
            }
            OcsNormalKind::Invalid => PointDistanceCheck {
                distance: None,
                accuracy: GeometryVerificationAccuracy::Unsupported,
            },
        },
        EntityGeometry::Leader { vertices, .. } => {
            if vertices.is_empty() {
                return PointDistanceCheck {
                    distance: None,
                    accuracy: GeometryVerificationAccuracy::Unsupported,
                };
            }
            if vertices.len() == 1 {
                return PointDistanceCheck {
                    distance: Some(distance_2d(p, vertices[0])),
                    accuracy: GeometryVerificationAccuracy::Exact,
                };
            }
            let mut best = f64::INFINITY;
            for w in vertices.windows(2) {
                best = best.min(point_to_segment_distance_2d(p, w[0], w[1]));
            }
            PointDistanceCheck {
                distance: Some(best),
                accuracy: GeometryVerificationAccuracy::Exact,
            }
        }
        EntityGeometry::Solid { vertices } => {
            let poly = solid_perimeter_vertices(vertices);
            if poly.is_empty() {
                return PointDistanceCheck {
                    distance: None,
                    accuracy: GeometryVerificationAccuracy::Unsupported,
                };
            }
            if poly.len() == 1 {
                return PointDistanceCheck {
                    distance: Some(distance_2d(p, poly[0])),
                    accuracy: GeometryVerificationAccuracy::Exact,
                };
            }
            if poly.len() >= 3 && point_in_polygon_2d(p, &poly) {
                return PointDistanceCheck {
                    distance: Some(0.0),
                    accuracy: GeometryVerificationAccuracy::Exact,
                };
            }
            let mut best = f64::INFINITY;
            for w in poly.windows(2) {
                best = best.min(point_to_segment_distance_2d(p, w[0], w[1]));
            }
            if poly.len() >= 3 {
                best = best.min(point_to_segment_distance_2d(p, *poly.last().unwrap(), poly[0]));
            }
            PointDistanceCheck {
                distance: Some(best),
                accuracy: GeometryVerificationAccuracy::Exact,
            }
        }
        EntityGeometry::Ellipse {
            center,
            major_axis,
            radius_ratio,
            start_angle_rad,
            end_angle_rad,
            normal,
        } => {
            if classify_ocs_normal(*normal) == OcsNormalKind::Invalid
                || !major_axis.is_finite()
                || (major_axis.x * major_axis.x
                    + major_axis.y * major_axis.y
                    + major_axis.z * major_axis.z)
                    <= 1e-12
            {
                return PointDistanceCheck {
                    distance: None,
                    accuracy: GeometryVerificationAccuracy::Unsupported,
                };
            }
            let pts = tessellate_ellipse(
                *center,
                *major_axis,
                *radius_ratio,
                *start_angle_rad,
                *end_angle_rad,
                *normal,
                192,
            );
            let mut best = f64::INFINITY;
            for w in pts.windows(2) {
                best = best.min(point_to_segment_distance_2d(p, w[0], w[1]));
            }
            PointDistanceCheck {
                distance: if best.is_finite() { Some(best) } else { None },
                accuracy: GeometryVerificationAccuracy::Approximate,
            }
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
            if pts.is_empty() {
                return PointDistanceCheck {
                    distance: None,
                    accuracy: GeometryVerificationAccuracy::Unsupported,
                };
            }
            if pts.len() == 1 {
                return PointDistanceCheck {
                    distance: Some(distance_2d(p, pts[0])),
                    accuracy: GeometryVerificationAccuracy::Approximate,
                };
            }
            let mut best = f64::INFINITY;
            for w in pts.windows(2) {
                best = best.min(point_to_segment_distance_2d(p, w[0], w[1]));
            }
            if *closed {
                best = best.min(point_to_segment_distance_2d(p, *pts.last().unwrap(), pts[0]));
            }
            PointDistanceCheck {
                distance: Some(best),
                accuracy: GeometryVerificationAccuracy::Approximate,
            }
        }
        EntityGeometry::Text { position, .. } => PointDistanceCheck {
            distance: Some(distance_2d(p, *position)),
            accuracy: GeometryVerificationAccuracy::Approximate,
        },
        EntityGeometry::MLeader {
            text_position,
            leader_lines,
            ..
        } => {
            let mut best = text_position
                .map(|tp| distance_2d(p, tp))
                .unwrap_or(f64::INFINITY);
            for seg in leader_lines {
                for w in seg.windows(2) {
                    best = best.min(point_to_segment_distance_2d(p, w[0], w[1]));
                }
            }
            if best.is_finite() {
                PointDistanceCheck {
                    distance: Some(best),
                    accuracy: GeometryVerificationAccuracy::Approximate,
                }
            } else {
                PointDistanceCheck {
                    distance: None,
                    accuracy: GeometryVerificationAccuracy::Unsupported,
                }
            }
        }
        EntityGeometry::BlockReference { .. }
        | EntityGeometry::Table { .. }
        | EntityGeometry::Hatch { .. }
        | EntityGeometry::Dimension { .. }
        | EntityGeometry::Generic { .. } => PointDistanceCheck {
            distance: None,
            accuracy: GeometryVerificationAccuracy::Unsupported,
        },
    }
}

/// Backwards-compatible wrapper returning `Option<bool>` (`None` for `Unsupported`).
pub fn entity_intersects_window_2d_exact(
    geometry: &EntityGeometry,
    win: &BoundingBox3D,
) -> Option<bool> {
    check_entity_window_intersection_2d(geometry, win).intersects
}

/// Backwards-compatible wrapper returning `Option<f64>` (`None` for `Unsupported`).
pub fn point_to_entity_distance_2d_exact(p: Point3D, geometry: &EntityGeometry) -> Option<f64> {
    check_point_to_entity_distance_2d(p, geometry).distance
}

#[cfg(test)]
mod tests {
    use super::*;
    use project_schema::PolylineVertex;

    #[test]
    fn diagonal_line_rejects_aabb_false_positive() {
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
        let chk_miss = check_entity_window_intersection_2d(&diag, &top_left);
        assert_eq!(chk_miss.intersects, Some(false));
        assert_eq!(chk_miss.accuracy, GeometryVerificationAccuracy::Exact);

        let chk_hit = check_entity_window_intersection_2d(&diag, &center_box);
        assert_eq!(chk_hit.intersects, Some(true));
        assert_eq!(chk_hit.accuracy, GeometryVerificationAccuracy::Exact);

        let exact_d = check_point_to_entity_distance_2d(Point3D::xy(0.0, 1000.0), &diag);
        assert_eq!(exact_d.accuracy, GeometryVerificationAccuracy::Exact);
        assert!((exact_d.distance.unwrap() - 707.1067811865).abs() < 1e-6);
    }

    #[test]
    fn circle_perimeter_vs_interior_and_corner_boxes() {
        let circ = EntityGeometry::Circle {
            center: Point3D::xy(0.0, 0.0),
            radius: 100.0,
            normal: Point3D::new(0.0, 0.0, 1.0),
        };
        let corner_outside = BoundingBox3D {
            min: Point3D::xy(80.0, 80.0),
            max: Point3D::xy(100.0, 100.0),
        };
        let inside_strictly = BoundingBox3D {
            min: Point3D::xy(-10.0, -10.0),
            max: Point3D::xy(10.0, 10.0),
        };
        let rim_crossing = BoundingBox3D {
            min: Point3D::xy(90.0, -10.0),
            max: Point3D::xy(110.0, 10.0),
        };
        assert_eq!(entity_intersects_window_2d_exact(&circ, &corner_outside), Some(false));
        assert_eq!(entity_intersects_window_2d_exact(&circ, &inside_strictly), Some(false));
        assert_eq!(entity_intersects_window_2d_exact(&circ, &rim_crossing), Some(true));
    }

    #[test]
    fn ellipse_narrow_phase_respects_ratio_rotation_and_arc_angles() {
        // Horizontal flattened ellipse: major radius = 1000 along X, minor radius = 200 along Y
        let full_ell = EntityGeometry::Ellipse {
            center: Point3D::xy(0.0, 0.0),
            major_axis: Point3D::xy(1000.0, 0.0),
            radius_ratio: 0.2,
            start_angle_rad: 0.0,
            end_angle_rad: 2.0 * PI,
            normal: Point3D::new(0.0, 0.0, 1.0),
        };
        // Window at y=[450..550] is INSIDE circle(r=1000) but FAR OUTSIDE ellipse(minor=200)!
        let above_minor = BoundingBox3D {
            min: Point3D::xy(-50.0, 450.0),
            max: Point3D::xy(50.0, 550.0),
        };
        let chk_out = check_entity_window_intersection_2d(&full_ell, &above_minor);
        assert_eq!(chk_out.intersects, Some(false));
        assert_eq!(chk_out.accuracy, GeometryVerificationAccuracy::Approximate);

        // Window crossing top of ellipse y=[190..210] MUST hit
        let top_rim = BoundingBox3D {
            min: Point3D::xy(-50.0, 190.0),
            max: Point3D::xy(50.0, 210.0),
        };
        let chk_in = check_entity_window_intersection_2d(&full_ell, &top_rim);
        assert_eq!(chk_in.intersects, Some(true));
        assert_eq!(chk_in.accuracy, GeometryVerificationAccuracy::Approximate);

        // Distance from (0, 500) to top of ellipse (0, 200) MUST be ~300.0 (NOT 500.0!)
        let d_top = check_point_to_entity_distance_2d(Point3D::xy(0.0, 500.0), &full_ell);
        assert_eq!(d_top.accuracy, GeometryVerificationAccuracy::Approximate);
        assert!((d_top.distance.unwrap() - 300.0).abs() < 0.2);

        // Partial elliptical arc (first quadrant [0..PI/2]): misses third quadrant (-1000..0, -200..0)
        let q1_ell = EntityGeometry::Ellipse {
            center: Point3D::xy(0.0, 0.0),
            major_axis: Point3D::xy(1000.0, 0.0),
            radius_ratio: 0.2,
            start_angle_rad: 0.0,
            end_angle_rad: FRAC_PI_2,
            normal: Point3D::new(0.0, 0.0, 1.0),
        };
        let q3_box = BoundingBox3D {
            min: Point3D::xy(-1010.0, -210.0),
            max: Point3D::xy(-900.0, -10.0),
        };
        assert_eq!(
            check_entity_window_intersection_2d(&q1_ell, &q3_box).intersects,
            Some(false)
        );
    }

    #[test]
    fn analytical_arc_bulge_polyline_solid_and_unsupported_accuracy_tiers() {
        // Exact analytical Arc in Q1: (0..PI/2), r=100
        let arc = EntityGeometry::Arc {
            center: Point3D::xy(0.0, 0.0),
            radius: 100.0,
            start_angle_rad: 0.0,
            end_angle_rad: FRAC_PI_2,
            normal: Point3D::new(0.0, 0.0, 1.0),
        };
        let q3 = BoundingBox3D {
            min: Point3D::xy(-110.0, -110.0),
            max: Point3D::xy(-50.0, -50.0),
        };
        let q1_hit = BoundingBox3D {
            min: Point3D::xy(65.0, 65.0),
            max: Point3D::xy(75.0, 75.0),
        };
        assert_eq!(
            check_entity_window_intersection_2d(&arc, &q3),
            WindowIntersectionCheck {
                intersects: Some(false),
                accuracy: GeometryVerificationAccuracy::Exact
            }
        );
        assert_eq!(
            check_entity_window_intersection_2d(&arc, &q1_hit),
            WindowIntersectionCheck {
                intersects: Some(true),
                accuracy: GeometryVerificationAccuracy::Exact
            }
        );
        // Distance from (0, -100) to Q1 arc is distance to (100, 0) = sqrt(20000) = 141.421356
        let d_arc = check_point_to_entity_distance_2d(Point3D::xy(0.0, -100.0), &arc);
        assert_eq!(d_arc.accuracy, GeometryVerificationAccuracy::Exact);
        assert!((d_arc.distance.unwrap() - 141.421356237).abs() < 1e-6);

        // Bulged Polyline: chord (0,0)->(100,0) with bulge=-1.0 curves UP through (50, +50)
        let bulged = EntityGeometry::Polyline {
            vertices: vec![
                PolylineVertex { x: 0.0, y: 0.0, bulge: -1.0, start_width: None, end_width: None },
                PolylineVertex { x: 100.0, y: 0.0, bulge: 0.0, start_width: None, end_width: None },
            ],
            closed: false,
            elevation: 0.0,
            normal: Point3D::new(0.0, 0.0, 1.0),
        };
        let top_peak = BoundingBox3D {
            min: Point3D::xy(45.0, 45.0),
            max: Point3D::xy(55.0, 55.0),
        };
        assert_eq!(
            check_entity_window_intersection_2d(&bulged, &top_peak),
            WindowIntersectionCheck {
                intersects: Some(true),
                accuracy: GeometryVerificationAccuracy::Exact
            }
        );

        // Filled AcDbSolid bowtie order (0,0),(100,0),(0,100),(100,100): interior point has distance 0.0!
        let solid = EntityGeometry::Solid {
            vertices: vec![
                Point3D::xy(0.0, 0.0),
                Point3D::xy(100.0, 0.0),
                Point3D::xy(0.0, 100.0),
                Point3D::xy(100.0, 100.0),
            ],
        };
        let inner_box = BoundingBox3D {
            min: Point3D::xy(40.0, 40.0),
            max: Point3D::xy(60.0, 60.0),
        };
        assert_eq!(
            check_entity_window_intersection_2d(&solid, &inner_box),
            WindowIntersectionCheck {
                intersects: Some(true),
                accuracy: GeometryVerificationAccuracy::Exact
            }
        );
        let d_sol = check_point_to_entity_distance_2d(Point3D::xy(50.0, 50.0), &solid);
        assert_eq!(d_sol.accuracy, GeometryVerificationAccuracy::Exact);
        assert!((d_sol.distance.unwrap()).abs() < 1e-9);

        // BlockReference and Hatch MUST be classified Unsupported (never guessed!)
        let blk = EntityGeometry::BlockReference {
            block_name: "CORE".into(),
            insertion: Point3D::xy(0.0, 0.0),
            scale: Point3D::new(1.0, 1.0, 1.0),
            rotation_rad: 0.0,
            attributes: std::collections::BTreeMap::new(),
        };
        let b_win = check_entity_window_intersection_2d(&blk, &inner_box);
        assert_eq!(b_win.intersects, None);
        assert_eq!(b_win.accuracy, GeometryVerificationAccuracy::Unsupported);
        let b_dist = check_point_to_entity_distance_2d(Point3D::xy(0.0, 0.0), &blk);
        assert_eq!(b_dist.distance, None);
        assert_eq!(b_dist.accuracy, GeometryVerificationAccuracy::Unsupported);
    }

    #[test]
    fn tilted_and_flipped_ocs_circle_and_arc_never_falsely_claim_exact() {
        // Circle tilted with normal=(0, 0.6, 0.8):
        // OCS basis: Ax=(1,0,0), Ay=(0,0.8,-0.6) -> XY projection is ellipse (rx=100, ry=80)!
        let tilted_circle = EntityGeometry::Circle {
            center: Point3D::xy(0.0, 0.0),
            radius: 100.0,
            normal: Point3D::new(0.0, 0.6, 0.8),
        };
        // Box at y=[85..95] lies inside flat circle(r=100) but OUTSIDE projected ellipse(ry=80)!
        let outside_proj = BoundingBox3D {
            min: Point3D::xy(-5.0, 85.0),
            max: Point3D::xy(5.0, 95.0),
        };
        let chk_out = check_entity_window_intersection_2d(&tilted_circle, &outside_proj);
        assert_eq!(chk_out.intersects, Some(false));
        assert_eq!(chk_out.accuracy, GeometryVerificationAccuracy::Approximate);

        // Distance from (0, 100) to projected top (0, 80) MUST be ~20.0 (NOT 0.0!) and Approximate!
        let d_top = check_point_to_entity_distance_2d(Point3D::xy(0.0, 100.0), &tilted_circle);
        assert_eq!(d_top.accuracy, GeometryVerificationAccuracy::Approximate);
        assert!((d_top.distance.unwrap() - 20.0).abs() < 0.2);

        // Tilted Arc (normal=(0, 0.6, 0.8)) MUST be Approximate, never Exact
        let tilted_arc = EntityGeometry::Arc {
            center: Point3D::xy(0.0, 0.0),
            radius: 100.0,
            start_angle_rad: 0.0,
            end_angle_rad: FRAC_PI_2,
            normal: Point3D::new(0.0, 0.6, 0.8),
        };
        assert_eq!(
            check_entity_window_intersection_2d(&tilted_arc, &outside_proj).accuracy,
            GeometryVerificationAccuracy::Approximate
        );
        assert_eq!(
            check_point_to_entity_distance_2d(Point3D::xy(0.0, 100.0), &tilted_arc).accuracy,
            GeometryVerificationAccuracy::Approximate
        );

        // Flipped -Z Arc (normal=(0,0,-1), OCS 0..PI/2): Arbitrary Axis reflects to WCS Q2 [-100..0, 0..100]
        let flipped_arc = EntityGeometry::Arc {
            center: Point3D::xy(0.0, 0.0),
            radius: 100.0,
            start_angle_rad: 0.0,
            end_angle_rad: FRAC_PI_2,
            normal: Point3D::new(0.0, 0.0, -1.0),
        };
        let q1_box = BoundingBox3D {
            min: Point3D::xy(65.0, 65.0),
            max: Point3D::xy(75.0, 75.0),
        };
        let q2_box = BoundingBox3D {
            min: Point3D::xy(-75.0, 65.0),
            max: Point3D::xy(-65.0, 75.0),
        };
        assert_eq!(
            check_entity_window_intersection_2d(&flipped_arc, &q1_box),
            WindowIntersectionCheck {
                intersects: Some(false),
                accuracy: GeometryVerificationAccuracy::Exact
            }
        );
        assert_eq!(
            check_entity_window_intersection_2d(&flipped_arc, &q2_box),
            WindowIntersectionCheck {
                intersects: Some(true),
                accuracy: GeometryVerificationAccuracy::Exact
            }
        );

        // Invalid/zero normal MUST return Unsupported
        let bad_circle = EntityGeometry::Circle {
            center: Point3D::xy(0.0, 0.0),
            radius: 100.0,
            normal: Point3D::new(0.0, 0.0, 0.0),
        };
        assert_eq!(
            check_entity_window_intersection_2d(&bad_circle, &q1_box),
            WindowIntersectionCheck {
                intersects: None,
                accuracy: GeometryVerificationAccuracy::Unsupported
            }
        );
    }
}
