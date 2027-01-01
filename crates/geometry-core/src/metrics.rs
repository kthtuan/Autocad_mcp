use crate::DEFAULT_EPSILON;
use crate::transform::ocs_basis;
use project_schema::{BoundingBox3D, EntityGeometry, Point3D, PolylineVertex};
use std::f64::consts::{PI, TAU};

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

/// Positive CCW sweep angle in `(0, TAU]` for an AutoCAD arc.
pub fn arc_sweep_angle(start_angle_rad: f64, end_angle_rad: f64) -> f64 {
    let mut delta = (end_angle_rad - start_angle_rad).rem_euclid(TAU);
    if delta <= DEFAULT_EPSILON {
        delta = TAU;
    }
    delta
}

/// Arc length.
pub fn arc_length(radius: f64, start_angle_rad: f64, end_angle_rad: f64) -> f64 {
    radius * arc_sweep_angle(start_angle_rad, end_angle_rad)
}

/// Start and end points of an XY arc in WCS.
pub fn arc_endpoints(
    center: Point3D,
    radius: f64,
    start_angle_rad: f64,
    end_angle_rad: f64,
) -> (Point3D, Point3D) {
    let s = Point3D::new(
        center.x + radius * start_angle_rad.cos(),
        center.y + radius * start_angle_rad.sin(),
        center.z,
    );
    let e = Point3D::new(
        center.x + radius * end_angle_rad.cos(),
        center.y + radius * end_angle_rad.sin(),
        center.z,
    );
    (s, e)
}

/// Tessellate an XY arc into `segments` polyline points.
pub fn tessellate_arc(
    center: Point3D,
    radius: f64,
    start_angle_rad: f64,
    end_angle_rad: f64,
    segments: usize,
) -> Vec<Point3D> {
    let segs = segments.max(4);
    let sweep = arc_sweep_angle(start_angle_rad, end_angle_rad);
    (0..=segs)
        .map(|i| {
            let a = start_angle_rad + sweep * (i as f64 / segs as f64);
            Point3D::new(center.x + radius * a.cos(), center.y + radius * a.sin(), center.z)
        })
        .collect()
}

/// Approximate spline arc length from fit points (preferred) or control polygon.
pub fn spline_approximate_length(
    control_points: &[Point3D],
    fit_points: &[Point3D],
    closed: bool,
) -> f64 {
    let pts = if fit_points.len() >= 2 {
        fit_points
    } else {
        control_points
    };
    if pts.len() < 2 {
        return 0.0;
    }
    let mut sum = 0.0;
    for pair in pts.windows(2) {
        sum += distance_3d(pair[0], pair[1]);
    }
    if closed {
        sum += distance_3d(*pts.last().unwrap(), *pts.first().unwrap());
    }
    sum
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

/// Compute primary length/perimeter of a geometry primitive if applicable.
pub fn entity_length(geometry: &EntityGeometry) -> Option<f64> {
    match geometry {
        EntityGeometry::Line { start, end } => Some(distance_3d(*start, *end)),
        EntityGeometry::Polyline { vertices, closed, .. } => Some(polyline_length(vertices, *closed)),
        EntityGeometry::Circle { radius, .. } => Some(circle_circumference(*radius)),
        EntityGeometry::Arc {
            radius,
            start_angle_rad,
            end_angle_rad,
            ..
        } => Some(arc_length(*radius, *start_angle_rad, *end_angle_rad)),
        EntityGeometry::Spline {
            control_points,
            fit_points,
            closed,
            ..
        } => Some(spline_approximate_length(control_points, fit_points, *closed)),
        EntityGeometry::Ellipse {
            major_axis,
            radius_ratio,
            ..
        } => {
            let a = (major_axis.x * major_axis.x + major_axis.y * major_axis.y).sqrt();
            let b = a * radius_ratio.abs();
            // Ramanujan ellipse perimeter approximation
            let h = ((a - b).powi(2)) / ((a + b).powi(2).max(1e-12));
            Some(PI * (a + b) * (1.0 + (3.0 * h) / (10.0 + (4.0 - 3.0 * h).sqrt())))
        }
        EntityGeometry::Leader { vertices, .. } if vertices.len() >= 2 => {
            Some(vertices.windows(2).map(|w| distance_3d(w[0], w[1])).sum())
        }
        EntityGeometry::Dimension { measurement, .. } => *measurement,
        _ => None,
    }
}

/// Compute enclosed area of a geometry primitive if applicable.
pub fn entity_area(geometry: &EntityGeometry) -> Option<f64> {
    match geometry {
        EntityGeometry::Polyline { vertices, closed, .. } => polyline_area(vertices, *closed),
        EntityGeometry::Circle { radius, .. } => Some(circle_area(*radius)),
        EntityGeometry::Ellipse {
            major_axis,
            radius_ratio,
            ..
        } => {
            let a = (major_axis.x * major_axis.x + major_axis.y * major_axis.y).sqrt();
            Some(PI * a * (a * radius_ratio.abs()))
        }
        EntityGeometry::Hatch { area, .. } => *area,
        _ => None,
    }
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
        return None;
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

/// Compute 2D CCW circular arc parameters `(center, radius, start_angle_rad, end_angle_rad)`
/// for a polyline segment `(a -> b)` with non-zero `bulge = tan(sweep / 4)`.
/// Returns `None` if `|bulge| <= 1e-9` or chord is degenerate.
pub fn bulge_arc_2d(a: Point3D, b: Point3D, bulge: f64) -> Option<(Point3D, f64, f64, f64)> {
    if bulge.abs() <= 1e-9 {
        return None;
    }
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let chord = (dx * dx + dy * dy).sqrt();
    if chord <= 1e-12 {
        return None;
    }
    let theta = 4.0 * bulge.atan();
    let half = 0.5 * theta;
    let sin_half = half.sin().abs();
    if sin_half <= 1e-12 {
        return None;
    }
    let radius = chord / (2.0 * sin_half);
    let h = chord * (1.0 - bulge * bulge) / (4.0 * bulge);
    let mx = 0.5 * (a.x + b.x);
    let my = 0.5 * (a.y + b.y);
    let nx = -dy / chord;
    let ny = dx / chord;
    let center = Point3D::new(mx + h * nx, my + h * ny, a.z);
    let ang_a = (a.y - center.y).atan2(a.x - center.x);
    let ang_b = (b.y - center.y).atan2(b.x - center.x);
    if bulge > 0.0 {
        Some((center, radius, ang_a, ang_b))
    } else {
        Some((center, radius, ang_b, ang_a))
    }
}

/// Tessellate a 3D circular arc defined in OCS (`normal`) into WCS points using AutoCAD's Arbitrary Axis Algorithm.
pub fn tessellate_arc_ocs(
    center: Point3D,
    radius: f64,
    start_angle_rad: f64,
    end_angle_rad: f64,
    normal: Point3D,
    steps: usize,
) -> Vec<Point3D> {
    let basis = ocs_basis(normal);
    let mut sweep = end_angle_rad - start_angle_rad;
    let tau = 2.0 * PI;
    if sweep <= 1e-12 {
        sweep = sweep.rem_euclid(tau);
        if sweep <= 1e-12 {
            sweep = tau;
        }
    }
    let n = steps.max(16);
    let mut pts = Vec::with_capacity(n + 1);
    for i in 0..=n {
        let ang = start_angle_rad + sweep * (i as f64 / n as f64);
        let (s, c) = ang.sin_cos();
        pts.push(Point3D::new(
            center.x + radius * (c * basis.x_axis.x + s * basis.y_axis.x),
            center.y + radius * (c * basis.x_axis.y + s * basis.y_axis.y),
            center.z + radius * (c * basis.x_axis.z + s * basis.y_axis.z),
        ));
    }
    pts
}

/// Tessellate a full 3D circle defined in OCS (`normal`) into WCS points using AutoCAD's Arbitrary Axis Algorithm.
pub fn tessellate_circle_ocs(
    center: Point3D,
    radius: f64,
    normal: Point3D,
    steps: usize,
) -> Vec<Point3D> {
    tessellate_arc_ocs(center, radius, 0.0, 2.0 * PI, normal, steps)
}

/// Tessellate an AutoCAD 3D ellipse or elliptical arc into `steps + 1` points in WCS (honoring tilted 3D normals).
pub fn tessellate_ellipse(
    center: Point3D,
    major_axis: Point3D,
    radius_ratio: f64,
    start_angle_rad: f64,
    end_angle_rad: f64,
    normal: Point3D,
    steps: usize,
) -> Vec<Point3D> {
    let maj_len = (major_axis.x * major_axis.x
        + major_axis.y * major_axis.y
        + major_axis.z * major_axis.z)
        .sqrt();
    let n_len = (normal.x * normal.x + normal.y * normal.y + normal.z * normal.z).sqrt();
    let (min_x, min_y, min_z) = if maj_len > 1e-12 && n_len > 1e-12 {
        let nx = normal.x / n_len;
        let ny = normal.y / n_len;
        let nz = normal.z / n_len;
        // Minor axis direction = normal x major_axis (normalized), scaled by maj_len * |radius_ratio|
        let cx = ny * major_axis.z - nz * major_axis.y;
        let cy = nz * major_axis.x - nx * major_axis.z;
        let cz = nx * major_axis.y - ny * major_axis.x;
        let c_len = (cx * cx + cy * cy + cz * cz).sqrt();
        let b = maj_len * radius_ratio.abs();
        if c_len > 1e-12 {
            (cx / c_len * b, cy / c_len * b, cz / c_len * b)
        } else {
            let sign = if nz < 0.0 { -1.0 } else { 1.0 };
            (
                -major_axis.y * radius_ratio.abs() * sign,
                major_axis.x * radius_ratio.abs() * sign,
                0.0,
            )
        }
    } else {
        (0.0, 0.0, 0.0)
    };
    let tau = 2.0 * PI;
    let raw_diff = end_angle_rad - start_angle_rad;
    let sweep = if raw_diff.abs() < 1e-9 || (raw_diff.abs() - tau).abs() < 1e-6 {
        tau
    } else {
        let mut s = raw_diff.rem_euclid(tau);
        if s < 1e-6 {
            s = tau;
        }
        s
    };
    let n = steps.max(16);
    let mut pts = Vec::with_capacity(n + 1);
    for i in 0..=n {
        let t = start_angle_rad + sweep * (i as f64 / n as f64);
        let (st, ct) = t.sin_cos();
        pts.push(Point3D::new(
            center.x + major_axis.x * ct + min_x * st,
            center.y + major_axis.y * ct + min_y * st,
            center.z + major_axis.z * ct + min_z * st,
        ));
    }
    pts
}

/// Exact analytical 3D bounding box for any parametric conic arc
/// `P(t) = center + u * cos(t) + v * sin(t)` over `t in [start_angle_rad, start_angle_rad + sweep]`.
///
/// Works identically for WCS/OCS circles, circular arcs (planar or tilted in 3D),
/// full ellipses, elliptical arcs, and affine-transformed conics with zero sampling error.
pub fn analytical_conic_arc_bounds(
    center: Point3D,
    u: Point3D,
    v: Point3D,
    start_angle_rad: f64,
    sweep_rad: f64,
) -> Option<BoundingBox3D> {
    if !center.is_finite()
        || !u.is_finite()
        || !v.is_finite()
        || !start_angle_rad.is_finite()
        || !sweep_rad.is_finite()
    {
        return None;
    }
    if sweep_rad >= TAU - 1e-9 {
        let hx = u.x.hypot(v.x);
        let hy = u.y.hypot(v.y);
        let hz = u.z.hypot(v.z);
        return Some(BoundingBox3D {
            min: Point3D::new(center.x - hx, center.y - hy, center.z - hz),
            max: Point3D::new(center.x + hx, center.y + hy, center.z + hz),
        });
    }

    let eval = |t: f64| {
        let (st, ct) = t.sin_cos();
        Point3D::new(
            center.x + u.x * ct + v.x * st,
            center.y + u.y * ct + v.y * st,
            center.z + u.z * ct + v.z * st,
        )
    };

    let mut pts = Vec::with_capacity(8);
    pts.push(eval(start_angle_rad));
    pts.push(eval(start_angle_rad + sweep_rad));

    let s0 = start_angle_rad.rem_euclid(TAU);
    for (ui, vi) in [(u.x, v.x), (u.y, v.y), (u.z, v.z)] {
        if ui * ui + vi * vi <= 1e-24 {
            continue;
        }
        let t_crit = vi.atan2(ui);
        for cand in [t_crit, t_crit + PI] {
            let rel = (cand.rem_euclid(TAU) - s0).rem_euclid(TAU);
            if rel <= sweep_rad + 1e-9 {
                pts.push(eval(cand));
            }
        }
    }

    BoundingBox3D::from_points(&pts)
}

/// Compute exact analytical 3D bounding box for CAD geometry primitives
/// (using exact critical-angle extrema for circles, arcs, bulge polylines, and ellipses).
pub fn compute_bounds(geometry: &EntityGeometry) -> Option<BoundingBox3D> {
    match geometry {
        EntityGeometry::Line { start, end } => BoundingBox3D::from_points(&[*start, *end]),
        EntityGeometry::Polyline {
            vertices,
            closed,
            elevation,
            normal,
        } => {
            let mut pts: Vec<Point3D> = vertices
                .iter()
                .map(|v| Point3D::new(v.x, v.y, *elevation))
                .collect();
            let is_planar_xy = matches!(
                crate::narrow_phase::classify_ocs_normal(*normal),
                crate::narrow_phase::OcsNormalKind::PlusZ | crate::narrow_phase::OcsNormalKind::MinusZ
            );
            let seg_count = if *closed && vertices.len() >= 2 {
                vertices.len()
            } else {
                vertices.len().saturating_sub(1)
            };
            if is_planar_xy {
                for i in 0..seg_count {
                    let va = &vertices[i];
                    if va.bulge.abs() > 1e-9 {
                        let vb = &vertices[(i + 1) % vertices.len()];
                        let pa = Point3D::new(va.x, va.y, *elevation);
                        let pb = Point3D::new(vb.x, vb.y, *elevation);
                        if let Some((ctr, r, sa, ea)) = bulge_arc_2d(pa, pb, va.bulge) {
                            let sweep = arc_sweep_angle(sa, ea);
                            if let Some(bb) = analytical_conic_arc_bounds(
                                ctr,
                                Point3D::new(r, 0.0, 0.0),
                                Point3D::new(0.0, r, 0.0),
                                sa,
                                sweep,
                            ) {
                                pts.push(bb.min);
                                pts.push(bb.max);
                            }
                        }
                    }
                }
            }
            BoundingBox3D::from_points(&pts)
        }
        EntityGeometry::Circle {
            center,
            radius,
            normal,
        } => {
            let basis = ocs_basis(*normal);
            let u = Point3D::new(
                basis.x_axis.x * *radius,
                basis.x_axis.y * *radius,
                basis.x_axis.z * *radius,
            );
            let v = Point3D::new(
                basis.y_axis.x * *radius,
                basis.y_axis.y * *radius,
                basis.y_axis.z * *radius,
            );
            analytical_conic_arc_bounds(*center, u, v, 0.0, TAU)
        }
        EntityGeometry::Arc {
            center,
            radius,
            start_angle_rad,
            end_angle_rad,
            normal,
        } => {
            let basis = ocs_basis(*normal);
            let u = Point3D::new(
                basis.x_axis.x * *radius,
                basis.x_axis.y * *radius,
                basis.x_axis.z * *radius,
            );
            let v = Point3D::new(
                basis.y_axis.x * *radius,
                basis.y_axis.y * *radius,
                basis.y_axis.z * *radius,
            );
            let sweep = arc_sweep_angle(*start_angle_rad, *end_angle_rad);
            analytical_conic_arc_bounds(*center, u, v, *start_angle_rad, sweep)
        }
        EntityGeometry::Spline {
            control_points,
            fit_points,
            ..
        } => {
            let pts = if !fit_points.is_empty() {
                fit_points
            } else {
                control_points
            };
            BoundingBox3D::from_points(pts)
        }
        EntityGeometry::Text { position, .. } | EntityGeometry::Table { position, .. } => {
            Some(BoundingBox3D {
                min: *position,
                max: *position,
            })
        }
        EntityGeometry::Ellipse {
            center,
            major_axis,
            radius_ratio,
            start_angle_rad,
            end_angle_rad,
            normal,
        } => {
            let maj_len = (major_axis.x * major_axis.x
                + major_axis.y * major_axis.y
                + major_axis.z * major_axis.z)
                .sqrt();
            let n_len = (normal.x * normal.x + normal.y * normal.y + normal.z * normal.z).sqrt();
            let minor = if maj_len > 1e-12 && n_len > 1e-12 {
                let nx = normal.x / n_len;
                let ny = normal.y / n_len;
                let nz = normal.z / n_len;
                let cx = ny * major_axis.z - nz * major_axis.y;
                let cy = nz * major_axis.x - nx * major_axis.z;
                let cz = nx * major_axis.y - ny * major_axis.x;
                let c_len = (cx * cx + cy * cy + cz * cz).sqrt();
                let b = maj_len * radius_ratio.abs();
                if c_len > 1e-12 {
                    Point3D::new(cx / c_len * b, cy / c_len * b, cz / c_len * b)
                } else {
                    let sign = if nz < 0.0 { -1.0 } else { 1.0 };
                    Point3D::new(
                        -major_axis.y * radius_ratio.abs() * sign,
                        major_axis.x * radius_ratio.abs() * sign,
                        0.0,
                    )
                }
            } else {
                Point3D::ORIGIN
            };
            let raw_diff = end_angle_rad - start_angle_rad;
            let sweep = if raw_diff.abs() < 1e-9 || (raw_diff.abs() - TAU).abs() < 1e-6 {
                TAU
            } else {
                let s = raw_diff.rem_euclid(TAU);
                if s < 1e-6 { TAU } else { s }
            };
            analytical_conic_arc_bounds(*center, *major_axis, minor, *start_angle_rad, sweep)
        }
        EntityGeometry::Leader { vertices, .. } | EntityGeometry::Solid { vertices } => {
            BoundingBox3D::from_points(vertices)
        }
        EntityGeometry::MLeader {
            text_position,
            leader_lines,
            ..
        } => {
            let mut pts: Vec<Point3D> = leader_lines.iter().flatten().copied().collect();
            if let Some(tp) = text_position {
                pts.push(*tp);
            }
            BoundingBox3D::from_points(&pts)
        }
        EntityGeometry::BlockReference { insertion, .. } => Some(BoundingBox3D {
            min: *insertion,
            max: *insertion,
        }),
        EntityGeometry::Hatch { .. }
        | EntityGeometry::Dimension { .. }
        | EntityGeometry::Generic { .. } => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rectangle_polyline_area_and_perimeter() {
        let verts = vec![
            PolylineVertex { x: 0.0, y: 0.0, bulge: 0.0, start_width: None, end_width: None },
            PolylineVertex { x: 4000.0, y: 0.0, bulge: 0.0, start_width: None, end_width: None },
            PolylineVertex { x: 4000.0, y: 3000.0, bulge: 0.0, start_width: None, end_width: None },
            PolylineVertex { x: 0.0, y: 3000.0, bulge: 0.0, start_width: None, end_width: None },
        ];
        assert!((polyline_length(&verts, true) - 14000.0).abs() < 1e-6);
        assert!((polyline_area(&verts, true).unwrap() - 12_000_000.0).abs() < 1e-3);
    }

    #[test]
    fn arc_length_quarter_circle() {
        let len = arc_length(100.0, 0.0, PI / 2.0);
        assert!((len - 50.0 * PI).abs() < 1e-9);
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

    #[test]
    fn analytical_arc_bounds_hit_exact_cardinal_peak_10_to_150_deg() {
        // Regression test from PR #4 review: Arc r=1000 mm, 10..150 deg MUST reach Y=1000.0 exactly
        // (9-point sampling previously missed Y=1000 by ~8.6 mm!).
        let arc = EntityGeometry::Arc {
            center: Point3D::ORIGIN,
            radius: 1000.0,
            start_angle_rad: 10.0_f64.to_radians(),
            end_angle_rad: 150.0_f64.to_radians(),
            normal: Point3D::new(0.0, 0.0, 1.0),
        };
        let bb = compute_bounds(&arc).expect("arc bounds");
        assert!(
            (bb.max.y - 1000.0).abs() < 1e-9,
            "expected exact peak Y=1000.0, got {}",
            bb.max.y
        );
        assert!((bb.max.x - 1000.0 * 10.0_f64.to_radians().cos()).abs() < 1e-9);
        assert!((bb.min.x - 1000.0 * 150.0_f64.to_radians().cos()).abs() < 1e-9);
        assert!((bb.min.y - 1000.0 * 10.0_f64.to_radians().sin()).abs() < 1e-9);
    }
}
