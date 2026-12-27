//! Pure deterministic 2D CAD geometric operations:
//! intersections (line-line, line-circle, circle-circle), offset, trim, extend, join, split.

use crate::metrics::{distance_2d, segment_intersection_2d};
use crate::DEFAULT_EPSILON;
use project_schema::{EntityGeometry, LineSpec, Point3D, PolylineSpec, PolylineVertex};

/// Intersections between a 2D line segment `(a, b)` and circle `(center, radius)`.
pub fn line_circle_intersections_2d(
    a: Point3D,
    b: Point3D,
    center: Point3D,
    radius: f64,
    eps: f64,
) -> Vec<Point3D> {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let fx = a.x - center.x;
    let fy = a.y - center.y;
    let qa = dx * dx + dy * dy;
    if qa <= eps * eps {
        return vec![];
    }
    let qb = 2.0 * (fx * dx + fy * dy);
    let qc = fx * fx + fy * fy - radius * radius;
    let disc = qb * qb - 4.0 * qa * qc;
    if disc < -eps {
        return vec![];
    }
    let sqrt_d = disc.max(0.0).sqrt();
    let mut hits = Vec::new();
    for sign in [-1.0, 1.0] {
        let t = (-qb + sign * sqrt_d) / (2.0 * qa);
        if (-eps..=1.0 + eps).contains(&t) {
            let pt = Point3D::new(a.x + t * dx, a.y + t * dy, a.z);
            if !hits.iter().any(|h| distance_2d(*h, pt) <= eps * 10.0) {
                hits.push(pt);
            }
        }
    }
    hits
}

/// Intersections between two 2D circles.
pub fn circle_circle_intersections_2d(
    c1: Point3D,
    r1: f64,
    c2: Point3D,
    r2: f64,
    eps: f64,
) -> Vec<Point3D> {
    let d = distance_2d(c1, c2);
    if d <= eps || d > r1 + r2 + eps || d < (r1 - r2).abs() - eps {
        return vec![];
    }
    let a = (r1 * r1 - r2 * r2 + d * d) / (2.0 * d);
    let h_sq = (r1 * r1 - a * a).max(0.0);
    let h = h_sq.sqrt();
    let xm = c1.x + a * (c2.x - c1.x) / d;
    let ym = c1.y + a * (c2.y - c1.y) / d;
    let rx = -(c2.y - c1.y) * (h / d);
    let ry = (c2.x - c1.x) * (h / d);

    let p1 = Point3D::new(xm + rx, ym + ry, c1.z);
    if h <= eps {
        vec![p1]
    } else {
        let p2 = Point3D::new(xm - rx, ym - ry, c1.z);
        vec![p1, p2]
    }
}

/// Extract 2D line segments approximating an entity's straight edges.
fn geometry_segments(geom: &EntityGeometry) -> Vec<(Point3D, Point3D)> {
    match geom {
        EntityGeometry::Line { start, end } => vec![(*start, *end)],
        EntityGeometry::Polyline {
            vertices,
            closed,
            elevation,
        } => {
            let mut segs = Vec::new();
            for w in vertices.windows(2) {
                segs.push((
                    Point3D::new(w[0].x, w[0].y, *elevation),
                    Point3D::new(w[1].x, w[1].y, *elevation),
                ));
            }
            if *closed && vertices.len() >= 2 {
                let last = vertices.last().unwrap();
                let first = vertices.first().unwrap();
                segs.push((
                    Point3D::new(last.x, last.y, *elevation),
                    Point3D::new(first.x, first.y, *elevation),
                ));
            }
            segs
        }
        _ => vec![],
    }
}

/// Compute 2D pairwise intersections between two CAD entity geometries.
pub fn entity_intersections_2d(
    a: &EntityGeometry,
    b: &EntityGeometry,
    eps: f64,
) -> Vec<Point3D> {
    let mut hits = Vec::new();
    let mut push_unique = |pt: Point3D| {
        if !hits.iter().any(|h| distance_2d(*h, pt) <= eps * 10.0) {
            hits.push(pt);
        }
    };

    match (a, b) {
        (
            EntityGeometry::Circle { center: c1, radius: r1, .. },
            EntityGeometry::Circle { center: c2, radius: r2, .. },
        ) => {
            for pt in circle_circle_intersections_2d(*c1, *r1, *c2, *r2, eps) {
                push_unique(pt);
            }
        }
        (EntityGeometry::Circle { center, radius, .. }, other)
        | (other, EntityGeometry::Circle { center, radius, .. }) => {
            for (s, e) in geometry_segments(other) {
                for pt in line_circle_intersections_2d(s, e, *center, *radius, eps) {
                    push_unique(pt);
                }
            }
        }
        _ => {
            let sa = geometry_segments(a);
            let sb = geometry_segments(b);
            for (a1, a2) in &sa {
                for (b1, b2) in &sb {
                    if let Some(pt) = segment_intersection_2d(*a1, *a2, *b1, *b2, eps) {
                        push_unique(pt);
                    }
                }
            }
        }
    }
    hits
}

/// Offset a 2D line segment to the left (`distance > 0`) or right (`distance < 0`).
pub fn offset_line_2d(start: Point3D, end: Point3D, distance: f64) -> Option<(Point3D, Point3D)> {
    let dx = end.x - start.x;
    let dy = end.y - start.y;
    let len = (dx * dx + dy * dy).sqrt();
    if len <= DEFAULT_EPSILON {
        return None;
    }
    // Left unit normal: (-dy/len, dx/len)
    let nx = -dy / len;
    let ny = dx / len;
    Some((
        Point3D::new(start.x + nx * distance, start.y + ny * distance, start.z),
        Point3D::new(end.x + nx * distance, end.y + ny * distance, end.z),
    ))
}

/// Explicit offset direction independent of CW/CCW polyline vertex winding order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OffsetSide {
    Inward,
    Outward,
    Left,
    Right,
}

/// Offset a straight-segment 2D polyline using explicit `side` (`Inward`/`Outward` uses signed polygon area).
pub fn offset_polyline_2d_with_side(
    vertices: &[PolylineVertex],
    closed: bool,
    distance: f64,
    side: Option<OffsetSide>,
) -> Option<Vec<PolylineVertex>> {
    let mag = distance.abs();
    let signed_dist = match side {
        None => distance,
        Some(OffsetSide::Left) => mag,
        Some(OffsetSide::Right) => -mag,
        Some(OffsetSide::Inward) => {
            let signed_area = crate::metrics::polyline_signed_area(vertices, closed).unwrap_or(1.0);
            // Positive area = CCW -> left normal (+mag) points inward; negative = CW -> right normal (-mag) points inward
            if signed_area >= 0.0 { mag } else { -mag }
        }
        Some(OffsetSide::Outward) => {
            let signed_area = crate::metrics::polyline_signed_area(vertices, closed).unwrap_or(1.0);
            if signed_area >= 0.0 { -mag } else { mag }
        }
    };
    offset_polyline_2d(vertices, closed, signed_dist)
}

/// Offset a straight-segment 2D polyline using miter intersection joins (clamped at acute corners).
pub fn offset_polyline_2d(
    vertices: &[PolylineVertex],
    closed: bool,
    distance: f64,
) -> Option<Vec<PolylineVertex>> {
    if vertices.len() < 2 {
        return None;
    }
    let seg_count = if closed {
        vertices.len()
    } else {
        vertices.len() - 1
    };
    let mut offset_segs = Vec::with_capacity(seg_count);
    for i in 0..seg_count {
        let a = &vertices[i];
        let b = &vertices[(i + 1) % vertices.len()];
        let (os, oe) = offset_line_2d(Point3D::xy(a.x, a.y), Point3D::xy(b.x, b.y), distance)?;
        offset_segs.push((os, oe));
    }

    let line_intersect_infinite = |a1: Point3D, a2: Point3D, b1: Point3D, b2: Point3D| -> Option<Point3D> {
        let rx = a2.x - a1.x;
        let ry = a2.y - a1.y;
        let sx = b2.x - b1.x;
        let sy = b2.y - b1.y;
        let denom = rx * sy - ry * sx;
        if denom.abs() <= 1e-9 {
            return None;
        }
        let t = ((b1.x - a1.x) * sy - (b1.y - a1.y) * sx) / denom;
        Some(Point3D::xy(a1.x + t * rx, a1.y + t * ry))
    };

    let mut out = Vec::with_capacity(vertices.len());
    if closed {
        for i in 0..seg_count {
            let prev = offset_segs[(i + seg_count - 1) % seg_count];
            let curr = offset_segs[i];
            let p = line_intersect_infinite(prev.0, prev.1, curr.0, curr.1).unwrap_or(curr.0);
            out.push(PolylineVertex {
                x: p.x,
                y: p.y,
                bulge: vertices[i].bulge,
                start_width: vertices[i].start_width,
                end_width: vertices[i].end_width,
            });
        }
    } else {
        out.push(PolylineVertex {
            x: offset_segs[0].0.x,
            y: offset_segs[0].0.y,
            bulge: vertices[0].bulge,
            start_width: vertices[0].start_width,
            end_width: vertices[0].end_width,
        });
        for i in 1..seg_count {
            let prev = offset_segs[i - 1];
            let curr = offset_segs[i];
            let p = line_intersect_infinite(prev.0, prev.1, curr.0, curr.1).unwrap_or(curr.0);
            out.push(PolylineVertex {
                x: p.x,
                y: p.y,
                bulge: vertices[i].bulge,
                start_width: vertices[i].start_width,
                end_width: vertices[i].end_width,
            });
        }
        let last = offset_segs.last().unwrap().1;
        let v_last = vertices.last().unwrap();
        out.push(PolylineVertex {
            x: last.x,
            y: last.y,
            bulge: v_last.bulge,
            start_width: v_last.start_width,
            end_width: v_last.end_width,
        });
    }
    Some(out)
}

/// Split a 2D line segment `(start, end)` at point `split_pt` (projected onto segment).
/// Returns `Some(((start, mid), (mid, end)))` if `split_pt` lies strictly inside the segment within `tolerance`.
pub fn split_line_at_point(
    start: Point3D,
    end: Point3D,
    split_pt: Point3D,
    tolerance: f64,
) -> Option<((Point3D, Point3D), (Point3D, Point3D))> {
    let dx = end.x - start.x;
    let dy = end.y - start.y;
    let len2 = dx * dx + dy * dy;
    if len2 <= DEFAULT_EPSILON {
        return None;
    }
    let t = ((split_pt.x - start.x) * dx + (split_pt.y - start.y) * dy) / len2;
    if t <= 1e-4 || t >= 1.0 - 1e-4 {
        return None;
    }
    let proj = Point3D::new(
        start.x + t * dx,
        start.y + t * dy,
        start.z + t * (end.z - start.z),
    );
    if distance_2d(proj, split_pt) > tolerance {
        return None;
    }
    Some(((start, proj), (proj, end)))
}

/// Trim a target line segment against one or more cutting edges, keeping the sub-segment
/// closest to `keep_point` (or removing the portion on the other side of the cut).
pub fn trim_line_2d(
    start: Point3D,
    end: Point3D,
    cutting_edges: &[(Point3D, Point3D)],
    keep_point: Point3D,
) -> Option<(Point3D, Point3D)> {
    let dx = end.x - start.x;
    let dy = end.y - start.y;
    let len2 = dx * dx + dy * dy;
    if len2 <= DEFAULT_EPSILON {
        return None;
    }

    let mut cut_params: Vec<f64> = vec![0.0, 1.0];
    for (c1, c2) in cutting_edges {
        if let Some(hit) = segment_intersection_2d(start, end, *c1, *c2, DEFAULT_EPSILON) {
            let t = ((hit.x - start.x) * dx + (hit.y - start.y) * dy) / len2;
            if t > 1e-5 && t < 1.0 - 1e-5 {
                cut_params.push(t);
            }
        }
    }
    if cut_params.len() == 2 {
        return None; // No intersection with cutting edges
    }
    cut_params.sort_by(|a, b| a.total_cmp(b));
    cut_params.dedup_by(|a, b| (*a - *b).abs() < 1e-6);

    let keep_t = (((keep_point.x - start.x) * dx + (keep_point.y - start.y) * dy) / len2).clamp(0.0, 1.0);
    for w in cut_params.windows(2) {
        if keep_t >= w[0] - 1e-6 && keep_t <= w[1] + 1e-6 {
            let p0 = Point3D::new(start.x + w[0] * dx, start.y + w[0] * dy, start.z);
            let p1 = Point3D::new(start.x + w[1] * dx, start.y + w[1] * dy, end.z);
            return Some((p0, p1));
        }
    }
    None
}

/// Extend a target line segment forward (`extend_end=true`) or backward (`extend_end=false`)
/// to the nearest intersecting boundary edge.
pub fn extend_line_2d(
    start: Point3D,
    end: Point3D,
    boundary_edges: &[(Point3D, Point3D)],
    extend_end: bool,
) -> Option<(Point3D, Point3D)> {
    let (origin, dir_x, dir_y) = if extend_end {
        (end, end.x - start.x, end.y - start.y)
    } else {
        (start, start.x - end.x, start.y - end.y)
    };
    let len = (dir_x * dir_x + dir_y * dir_y).sqrt();
    if len <= DEFAULT_EPSILON {
        return None;
    }
    let rx = dir_x / len;
    let ry = dir_y / len;

    let mut best_dist = f64::INFINITY;
    let mut best_pt: Option<Point3D> = None;

    for (b1, b2) in boundary_edges {
        let sx = b2.x - b1.x;
        let sy = b2.y - b1.y;
        let denom = rx * sy - ry * sx;
        if denom.abs() <= 1e-9 {
            continue;
        }
        let qpx = b1.x - origin.x;
        let qpy = b1.y - origin.y;
        let t = (qpx * sy - qpy * sx) / denom;
        let u = (qpx * ry - qpy * rx) / denom;
        if t > DEFAULT_EPSILON && (-DEFAULT_EPSILON..=1.0 + DEFAULT_EPSILON).contains(&u) && t < best_dist {
            best_dist = t;
            best_pt = Some(Point3D::new(origin.x + t * rx, origin.y + t * ry, origin.z));
        }
    }

    best_pt.map(|hit| {
        if extend_end {
            (start, hit)
        } else {
            (hit, end)
        }
    })
}

/// Join connected 2D line segments (whose endpoints touch within `tolerance`) into `PolylineSpec` chains.
pub fn join_connected_lines_to_polylines(
    lines: &[LineSpec],
    tolerance: f64,
) -> Vec<PolylineSpec> {
    let mut remaining: Vec<(Point3D, Point3D, Option<String>, Option<i32>)> = lines
        .iter()
        .map(|l| (l.start, l.end, l.layer.clone(), l.color_index))
        .collect();
    let mut polylines = Vec::new();

    while let Some((s, e, layer, color)) = remaining.pop() {
        let mut chain = vec![s, e];
        let mut grew = true;
        while grew {
            grew = false;
            let head = *chain.first().unwrap();
            let tail = *chain.last().unwrap();
            if let Some(idx) = remaining.iter().position(|(a, b, _, _)| {
                distance_2d(tail, *a) <= tolerance
                    || distance_2d(tail, *b) <= tolerance
                    || distance_2d(head, *a) <= tolerance
                    || distance_2d(head, *b) <= tolerance
            }) {
                let (a, b, _, _) = remaining.remove(idx);
                if distance_2d(tail, a) <= tolerance {
                    chain.push(b);
                } else if distance_2d(tail, b) <= tolerance {
                    chain.push(a);
                } else if distance_2d(head, b) <= tolerance {
                    chain.insert(0, a);
                } else {
                    chain.insert(0, b);
                }
                grew = true;
            }
        }

        let closed = chain.len() >= 4
            && distance_2d(*chain.first().unwrap(), *chain.last().unwrap()) <= tolerance;
        if closed {
            chain.pop();
        }
        let elevation = chain.first().map(|p| p.z).unwrap_or(0.0);
        let vertices = chain
            .into_iter()
            .map(|p| PolylineVertex {
                x: p.x,
                y: p.y,
                bulge: 0.0,
                start_width: None,
                end_width: None,
            })
            .collect();

        polylines.push(PolylineSpec {
            vertices,
            closed,
            elevation,
            layer,
            color_index: color,
        });
    }

    polylines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offset_line_and_closed_rectangle_polyline() {
        let (os, oe) = offset_line_2d(Point3D::xy(0.0, 0.0), Point3D::xy(1000.0, 0.0), 200.0).unwrap();
        assert!((os.y - 200.0).abs() < 1e-6 && (oe.y - 200.0).abs() < 1e-6);

        let rect = vec![
            PolylineVertex { x: 0.0, y: 0.0, bulge: 0.0, start_width: None, end_width: None },
            PolylineVertex { x: 1000.0, y: 0.0, bulge: 0.0, start_width: None, end_width: None },
            PolylineVertex { x: 1000.0, y: 1000.0, bulge: 0.0, start_width: None, end_width: None },
            PolylineVertex { x: 0.0, y: 1000.0, bulge: 0.0, start_width: None, end_width: None },
        ];
        // Positive offset on CCW rectangle shifts inward by 100 -> [100..900]
        let inner = offset_polyline_2d(&rect, true, 100.0).unwrap();
        assert!((inner[0].x - 100.0).abs() < 1e-6 && (inner[0].y - 100.0).abs() < 1e-6);
        assert!((inner[2].x - 900.0).abs() < 1e-6 && (inner[2].y - 900.0).abs() < 1e-6);
    }

    #[test]
    fn trim_extend_split_and_join_work() {
        // Trim horizontal line at x=500, keeping left half
        let trimmed = trim_line_2d(
            Point3D::xy(0.0, 0.0),
            Point3D::xy(1000.0, 0.0),
            &[(Point3D::xy(500.0, -200.0), Point3D::xy(500.0, 200.0))],
            Point3D::xy(100.0, 0.0),
        )
        .unwrap();
        assert!((trimmed.0.x - 0.0).abs() < 1e-6 && (trimmed.1.x - 500.0).abs() < 1e-6);

        // Extend short line from x=400 to boundary at x=1000
        let extended = extend_line_2d(
            Point3D::xy(0.0, 0.0),
            Point3D::xy(400.0, 0.0),
            &[(Point3D::xy(1000.0, -500.0), Point3D::xy(1000.0, 500.0))],
            true,
        )
        .unwrap();
        assert!((extended.1.x - 1000.0).abs() < 1e-6);

        // Split line at midpoint
        let (left, right) = split_line_at_point(
            Point3D::xy(0.0, 0.0),
            Point3D::xy(1000.0, 0.0),
            Point3D::xy(300.0, 0.0),
            1.0,
        )
        .unwrap();
        assert!((left.1.x - 300.0).abs() < 1e-6 && (right.0.x - 300.0).abs() < 1e-6);

        // Join 4 lines into 1 closed polyline
        let lines = vec![
            LineSpec { start: Point3D::xy(0.0, 0.0), end: Point3D::xy(100.0, 0.0), layer: None, color_index: None },
            LineSpec { start: Point3D::xy(100.0, 0.0), end: Point3D::xy(100.0, 100.0), layer: None, color_index: None },
            LineSpec { start: Point3D::xy(100.0, 100.0), end: Point3D::xy(0.0, 100.0), layer: None, color_index: None },
            LineSpec { start: Point3D::xy(0.0, 100.0), end: Point3D::xy(0.0, 0.0), layer: None, color_index: None },
        ];
        let joined = join_connected_lines_to_polylines(&lines, 1e-3);
        assert_eq!(joined.len(), 1);
        assert!(joined[0].closed);
        assert_eq!(joined[0].vertices.len(), 4);
    }

    #[test]
    fn line_and_circle_intersections() {
        let hits = line_circle_intersections_2d(
            Point3D::xy(-100.0, 0.0),
            Point3D::xy(100.0, 0.0),
            Point3D::xy(0.0, 0.0),
            50.0,
            DEFAULT_EPSILON,
        );
        assert_eq!(hits.len(), 2);
    }
}
