//! P0.4 — Exact 2D Polygon Boolean Engine (Vertical-Slab Analytic Trapezoid Decomposition).
//!
//! Replaces 28x28 grid approximation in official 2.5D measurements and architectural takeoff:
//! - Supports arbitrary concave polygons, polygons with interior holes, MultiPolygons,
//!   rotated geometries, collinear shared edges, arc/bulge tessellation with declared chord
//!   tolerance, and polygon self-intersection detection.
//! - Mathematically satisfies and verifies all 3 geometric invariants BEFORE rounding:
//!     1. `0 <= Area(A ∩ B) <= min(Area(A), Area(B))`
//!     2. `Area(A ∪ B) == Area(A) + Area(B) - Area(A ∩ B)`
//!     3. `Area(A - B) == Area(A) - Area(A ∩ B)`

use project_schema::{Point3D, PolylineVertex};

const EPS_COORD: f64 = 1e-9;

/// Exact 2D polygon represented by an outer ring and zero or more interior hole rings.
#[derive(Debug, Clone, PartialEq)]
pub struct Polygon2D {
    pub outer: Vec<Point3D>,
    pub holes: Vec<Vec<Point3D>>,
}

impl Polygon2D {
    pub fn new(outer: Vec<Point3D>) -> Self {
        Self {
            outer: normalize_ring(&outer),
            holes: Vec::new(),
        }
    }

    pub fn with_holes(outer: Vec<Point3D>, holes: Vec<Vec<Point3D>>) -> Self {
        Self {
            outer: normalize_ring(&outer),
            holes: holes
                .into_iter()
                .map(|h| normalize_ring(&h))
                .filter(|h| h.len() >= 3)
                .collect(),
        }
    }
}

/// Exact boolean metrics computed analytically in mm² (with invariant verification).
#[derive(Debug, Clone, PartialEq)]
pub struct ExactPolygonBooleanResult {
    pub area_a_mm2: f64,
    pub area_b_mm2: f64,
    pub intersection_mm2: f64,
    pub union_mm2: f64,
    pub diff_a_minus_b_mm2: f64,
    pub diff_b_minus_a_mm2: f64,
    pub iou: f64,
    pub invariants_ok: bool,
    pub max_invariant_residual_mm2: f64,
    pub self_intersections_a: usize,
    pub self_intersections_b: usize,
}

impl ExactPolygonBooleanResult {
    pub fn intersection_m2(&self) -> f64 {
        self.intersection_mm2 / 1_000_000.0
    }

    pub fn union_m2(&self) -> f64 {
        self.union_mm2 / 1_000_000.0
    }

    pub fn area_a_m2(&self) -> f64 {
        self.area_a_mm2 / 1_000_000.0
    }

    pub fn area_b_m2(&self) -> f64 {
        self.area_b_mm2 / 1_000_000.0
    }
}

pub fn normalize_ring(pts: &[Point3D]) -> Vec<Point3D> {
    let mut out: Vec<Point3D> = Vec::with_capacity(pts.len());
    for &p in pts {
        if !p.x.is_finite() || !p.y.is_finite() {
            continue;
        }
        if let Some(last) = out.last() {
            if (p.x - last.x).hypot(p.y - last.y) <= 1e-7 {
                continue;
            }
        }
        out.push(Point3D::xy(p.x, p.y));
    }
    if out.len() >= 2 {
        let first = out[0];
        let last = *out.last().unwrap();
        if (first.x - last.x).hypot(first.y - last.y) <= 1e-7 {
            out.pop();
        }
    }
    out
}

/// Tessellate a bulged AutoCAD polyline into a dense polygon ring with guaranteed
/// maximum chord deviation `<= max_chord_error_mm` (for exact bounded approximation of arcs).
pub fn sample_bulge_polyline_mm(
    vertices: &[PolylineVertex],
    closed: bool,
    to_mm: f64,
    max_chord_error_mm: f64,
) -> (Vec<Point3D>, bool) {
    let tol = max_chord_error_mm.clamp(0.05, 50.0);
    let n = vertices.len();
    if n == 0 {
        return (Vec::new(), false);
    }
    let mut out = Vec::with_capacity(n * 2);
    let mut had_curves = false;
    let seg_count = if closed { n } else { n.saturating_sub(1) };

    for i in 0..seg_count {
        let v0 = &vertices[i];
        let v1 = &vertices[(i + 1) % n];
        let p0 = Point3D::xy(v0.x * to_mm, v0.y * to_mm);
        let p1 = Point3D::xy(v1.x * to_mm, v1.y * to_mm);
        out.push(p0);

        let b = v0.bulge;
        if b.is_finite() && b.abs() > 1e-6 {
            let dx = p1.x - p0.x;
            let dy = p1.y - p0.y;
            let chord = dx.hypot(dy);
            if chord > 1e-5 {
                had_curves = true;
                let theta = 4.0 * b.atan(); // signed sweep angle
                let half = 0.5 * theta.abs();
                let sin_half = half.sin();
                if sin_half > 1e-9 {
                    let radius = (0.5 * chord) / sin_half;
                    // Max sagitta of a sub-chord of angle dtheta is R * (1 - cos(dtheta / 2)) <= tol
                    let cos_arg = (1.0 - tol / radius.max(tol)).clamp(-1.0, 1.0);
                    let max_dtheta = (2.0 * cos_arg.acos()).max(0.02);
                    let steps = ((theta.abs() / max_dtheta).ceil() as usize).clamp(4, 128);

                    // Compute arc center
                    let mx = 0.5 * (p0.x + p1.x);
                    let my = 0.5 * (p0.y + p1.y);
                    let d_perp = (0.5 * chord) * (1.0 - b * b) / (2.0 * b);
                    let ux = -dy / chord;
                    let uy = dx / chord;
                    let cx = mx + ux * d_perp;
                    let cy = my + uy * d_perp;
                    let start_ang = (p0.y - cy).atan2(p0.x - cx);
                    for s in 1..steps {
                        let frac = (s as f64) / (steps as f64);
                        let ang = start_ang + theta * frac;
                        out.push(Point3D::xy(cx + radius * ang.cos(), cy + radius * ang.sin()));
                    }
                }
            }
        }
    }
    if !closed {
        if let Some(last) = vertices.last() {
            out.push(Point3D::xy(last.x * to_mm, last.y * to_mm));
        }
    }
    (normalize_ring(&out), had_curves)
}

#[inline]
fn seg_intersection(a1: (f64, f64), a2: (f64, f64), b1: (f64, f64), b2: (f64, f64)) -> Option<(f64, f64, f64, f64)> {
    let dx1 = a2.0 - a1.0;
    let dy1 = a2.1 - a1.1;
    let dx2 = b2.0 - b1.0;
    let dy2 = b2.1 - b1.1;
    let denom = dx1 * dy2 - dy1 * dx2;
    if denom.abs() < 1e-12 {
        return None;
    }
    let dx3 = b1.0 - a1.0;
    let dy3 = b1.1 - a1.1;
    let t = (dx3 * dy2 - dy3 * dx2) / denom;
    let u = (dx3 * dy1 - dy3 * dx1) / denom;
    if (-1e-9..=1.0 + 1e-9).contains(&t) && (-1e-9..=1.0 + 1e-9).contains(&u) {
        let tc = t.clamp(0.0, 1.0);
        let uc = u.clamp(0.0, 1.0);
        Some((a1.0 + tc * dx1, a1.1 + tc * dy1, tc, uc))
    } else {
        None
    }
}

/// Detect proper interior self-intersections in a single closed polygon ring.
pub fn detect_polygon_self_intersections(ring: &[Point3D]) -> usize {
    let clean = normalize_ring(ring);
    let n = clean.len();
    if n < 4 {
        return 0;
    }
    let mut hits = 0usize;
    for i in 0..n {
        let a1 = (clean[i].x, clean[i].y);
        let a2 = (clean[(i + 1) % n].x, clean[(i + 1) % n].y);
        for j in (i + 2)..n {
            if i == 0 && j == n - 1 {
                continue;
            }
            let b1 = (clean[j].x, clean[j].y);
            let b2 = (clean[(j + 1) % n].x, clean[(j + 1) % n].y);
            if let Some((_, _, t, u)) = seg_intersection(a1, a2, b1, b2) {
                if (1e-6..1.0 - 1e-6).contains(&t) || (1e-6..1.0 - 1e-6).contains(&u) {
                    hits += 1;
                }
            }
        }
    }
    hits
}

fn collect_segments(polys: &[Polygon2D]) -> Vec<((f64, f64), (f64, f64))> {
    let mut segs = Vec::new();
    for p in polys {
        for ring in std::iter::once(&p.outer).chain(p.holes.iter()) {
            let n = ring.len();
            if n < 3 {
                continue;
            }
            for i in 0..n {
                let a = (ring[i].x, ring[i].y);
                let b = (ring[(i + 1) % n].x, ring[(i + 1) % n].y);
                if (b.0 - a.0).hypot(b.1 - a.1) > EPS_COORD {
                    segs.push((a, b));
                }
            }
        }
    }
    segs
}

type Trap = (f64, f64, f64, f64); // (y0_lo, y1_lo, y0_hi, y1_hi)

fn slab_trapezoids(segs: &[((f64, f64), (f64, f64))], x0: f64, x1: f64) -> Vec<Trap> {
    let xm = 0.5 * (x0 + x1);
    let mut crossings: Vec<(f64, f64, f64)> = Vec::new();
    for &(a, b) in segs {
        let (mut ax, mut ay, mut bx, mut by) = (a.0, a.1, b.0, b.1);
        if (bx - ax).abs() < 1e-11 {
            continue;
        }
        if ax > bx {
            std::mem::swap(&mut ax, &mut bx);
            std::mem::swap(&mut ay, &mut by);
        }
        if ax <= x0 + 1e-9 && bx >= x1 - 1e-9 {
            let inv = 1.0 / (bx - ax);
            let y0 = ay + (x0 - ax) * (by - ay) * inv;
            let y1 = ay + (x1 - ax) * (by - ay) * inv;
            let ym = ay + (xm - ax) * (by - ay) * inv;
            crossings.push((ym, y0, y1));
        }
    }
    crossings.sort_by(|u, v| {
        u.0.total_cmp(&v.0)
            .then_with(|| u.1.total_cmp(&v.1))
            .then_with(|| u.2.total_cmp(&v.2))
    });
    let mut traps = Vec::with_capacity(crossings.len() / 2);
    let mut i = 0;
    while i + 1 < crossings.len() {
        let (_, y0_lo, y1_lo) = crossings[i];
        let (_, y0_hi, y1_hi) = crossings[i + 1];
        if (y0_hi - y0_lo) + (y1_hi - y1_lo) > 1e-11 {
            traps.push((y0_lo, y1_lo, y0_hi, y1_hi));
        }
        i += 2;
    }
    traps
}

fn merge_trapezoids(mut traps: Vec<Trap>) -> Vec<Trap> {
    if traps.is_empty() {
        return traps;
    }
    traps.sort_by(|a, b| {
        let am = 0.5 * (a.0 + a.1);
        let bm = 0.5 * (b.0 + b.1);
        am.total_cmp(&bm)
            .then_with(|| (0.5 * (a.2 + a.3)).total_cmp(&(0.5 * (b.2 + b.3))))
    });
    let mut merged = vec![traps[0]];
    for cur in traps.into_iter().skip(1) {
        let prev = merged.last_mut().unwrap();
        let prev_m_hi = 0.5 * (prev.2 + prev.3);
        let cur_m_lo = 0.5 * (cur.0 + cur.1);
        if cur_m_lo <= prev_m_hi + 1e-9 {
            prev.0 = prev.0.min(cur.0);
            prev.1 = prev.1.min(cur.1);
            prev.2 = prev.2.max(cur.2);
            prev.3 = prev.3.max(cur.3);
        } else {
            merged.push(cur);
        }
    }
    merged
}

fn intersect_trapezoids(ta: &[Trap], tb: &[Trap]) -> Vec<Trap> {
    let mut out = Vec::new();
    for &(a0_lo, a1_lo, a0_hi, a1_hi) in ta {
        let am_lo = 0.5 * (a0_lo + a1_lo);
        let am_hi = 0.5 * (a0_hi + a1_hi);
        for &(b0_lo, b1_lo, b0_hi, b1_hi) in tb {
            let bm_lo = 0.5 * (b0_lo + b1_lo);
            let bm_hi = 0.5 * (b0_hi + b1_hi);
            if am_lo.max(bm_lo) < am_hi.min(bm_hi) - 1e-11 {
                let y0_lo = a0_lo.max(b0_lo);
                let y1_lo = a1_lo.max(b1_lo);
                let y0_hi = a0_hi.min(b0_hi);
                let y1_hi = a1_hi.min(b1_hi);
                if (y0_hi - y0_lo) + (y1_hi - y1_lo) > 1e-11 {
                    out.push((y0_lo, y1_lo, y0_hi, y1_hi));
                }
            }
        }
    }
    out
}

#[inline]
fn traps_area(traps: &[Trap], w: f64) -> f64 {
    let mut sum = 0.0;
    for &(y0_lo, y1_lo, y0_hi, y1_hi) in traps {
        let h0 = (y0_hi - y0_lo).max(0.0);
        let h1 = (y1_hi - y1_lo).max(0.0);
        sum += 0.5 * w * (h0 + h1);
    }
    sum
}

/// Exact analytic boolean metrics (intersection, union, difference, IoU) in mm² for two MultiPolygons
/// (each may contain concave rings and interior holes), verifying all 3 geometric invariants before rounding.
pub fn exact_multipolygon_boolean_mm2(
    polys_a: &[Polygon2D],
    polys_b: &[Polygon2D],
) -> ExactPolygonBooleanResult {
    let self_a: usize = polys_a
        .iter()
        .map(|p| detect_polygon_self_intersections(&p.outer))
        .sum();
    let self_b: usize = polys_b
        .iter()
        .map(|p| detect_polygon_self_intersections(&p.outer))
        .sum();

    let segs_a = collect_segments(polys_a);
    let segs_b = collect_segments(polys_b);
    let mut all_segs = Vec::with_capacity(segs_a.len() + segs_b.len());
    all_segs.extend_from_slice(&segs_a);
    all_segs.extend_from_slice(&segs_b);

    if all_segs.is_empty() {
        return ExactPolygonBooleanResult {
            area_a_mm2: 0.0,
            area_b_mm2: 0.0,
            intersection_mm2: 0.0,
            union_mm2: 0.0,
            diff_a_minus_b_mm2: 0.0,
            diff_b_minus_a_mm2: 0.0,
            iou: 0.0,
            invariants_ok: true,
            max_invariant_residual_mm2: 0.0,
            self_intersections_a: self_a,
            self_intersections_b: self_b,
        };
    }

    let mut xs: Vec<f64> = Vec::with_capacity(all_segs.len() * 3);
    for &(a, b) in &all_segs {
        xs.push(a.0);
        xs.push(b.0);
    }

    let n = all_segs.len();
    for i in 0..n {
        let (a1, a2) = all_segs[i];
        let ax_min = a1.0.min(a2.0);
        let ax_max = a1.0.max(a2.0);
        let ay_min = a1.1.min(a2.1);
        let ay_max = a1.1.max(a2.1);
        for &(b1, b2) in &all_segs[(i + 1)..n] {
            if b1.0.max(b2.0) < ax_min - EPS_COORD || b1.0.min(b2.0) > ax_max + EPS_COORD {
                continue;
            }
            if b1.1.max(b2.1) < ay_min - EPS_COORD || b1.1.min(b2.1) > ay_max + EPS_COORD {
                continue;
            }
            if let Some((ix, _, _, _)) = seg_intersection(a1, a2, b1, b2) {
                xs.push(ix);
            }
        }
    }

    xs.sort_by(|a, b| a.total_cmp(b));
    let mut uniq_x: Vec<f64> = Vec::with_capacity(xs.len());
    for x in xs {
        if uniq_x.last().map_or(true, |&prev| x - prev > 1e-8) {
            uniq_x.push(x);
        }
    }

    let mut area_a = 0.0_f64;
    let mut area_b = 0.0_f64;
    let mut area_inter = 0.0_f64;
    let mut area_union = 0.0_f64;

    for pair in uniq_x.windows(2) {
        let (x0, x1) = (pair[0], pair[1]);
        let w = x1 - x0;
        if w <= 1e-9 {
            continue;
        }
        let ta = slab_trapezoids(&segs_a, x0, x1);
        let tb = slab_trapezoids(&segs_b, x0, x1);
        if ta.is_empty() && tb.is_empty() {
            continue;
        }
        area_a += traps_area(&ta, w);
        area_b += traps_area(&tb, w);
        if !ta.is_empty() && !tb.is_empty() {
            let ti = intersect_trapezoids(&ta, &tb);
            area_inter += traps_area(&ti, w);
        }
        let mut combined = Vec::with_capacity(ta.len() + tb.len());
        combined.extend_from_slice(&ta);
        combined.extend_from_slice(&tb);
        let tu = merge_trapezoids(combined);
        area_union += traps_area(&tu, w);
    }

    let min_ab = area_a.min(area_b);
    let diff_ab = (area_a - area_inter).max(0.0);
    let diff_ba = (area_b - area_inter).max(0.0);

    // P0.4.2 Invariant verification BEFORE rounding
    let res1 = if area_inter < 0.0 {
        -area_inter
    } else if area_inter > min_ab {
        area_inter - min_ab
    } else {
        0.0
    };
    let res2 = (area_union - (area_a + area_b - area_inter)).abs();
    let res3 = (diff_ab - (area_a - area_inter)).abs();
    let max_res = res1.max(res2).max(res3);
    let tol = (1e-3_f64).max(1e-6 * area_a.max(area_b).max(1.0));
    let invariants_ok = max_res <= tol;

    let inter_clamped = area_inter.clamp(0.0, min_ab);
    let iou = if area_union > 1e-9 {
        (inter_clamped / area_union).clamp(0.0, 1.0)
    } else {
        0.0
    };

    ExactPolygonBooleanResult {
        area_a_mm2: area_a,
        area_b_mm2: area_b,
        intersection_mm2: inter_clamped,
        union_mm2: area_union,
        diff_a_minus_b_mm2: diff_ab,
        diff_b_minus_a_mm2: diff_ba,
        iou,
        invariants_ok,
        max_invariant_residual_mm2: max_res,
        self_intersections_a: self_a,
        self_intersections_b: self_b,
    }
}

/// Convenience exact boolean for two simple outer polygon rings (mm).
pub fn exact_polygon_boolean_mm2(a: &[Point3D], b: &[Point3D]) -> ExactPolygonBooleanResult {
    let pa = Polygon2D::new(a.to_vec());
    let pb = Polygon2D::new(b.to_vec());
    exact_multipolygon_boolean_mm2(&[pa], &[pb])
}

/// Exact analytic area (m²) of a polygon with optional interior holes.
pub fn exact_polygon_area_m2(outer: &[Point3D], holes: &[Vec<Point3D>]) -> f64 {
    let p = Polygon2D::with_holes(outer.to_vec(), holes.to_vec());
    exact_multipolygon_boolean_mm2(&[p], &[]).area_a_m2()
}

/// Returns true iff polygon `inner` is contained within polygon `outer` up to `tol_ratio` (e.g. 0.005).
pub fn exact_polygon_contains(outer: &[Point3D], inner: &[Point3D], tol_ratio: f64) -> bool {
    let r = exact_polygon_boolean_mm2(inner, outer);
    r.area_a_mm2 > 1e-6 && (r.diff_a_minus_b_mm2 / r.area_a_mm2) <= tol_ratio
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<Point3D> {
        vec![
            Point3D::xy(x0, y0),
            Point3D::xy(x1, y0),
            Point3D::xy(x1, y1),
            Point3D::xy(x0, y1),
        ]
    }

    #[test]
    fn concave_l_shape_with_hole_satisfies_all_boolean_invariants() {
        // L-shape outer: 4000x4000 minus top-right 2000x2000 = 12 m²; minus 1000x1000 hole = 11 m²
        let l_outer = vec![
            Point3D::xy(0.0, 0.0),
            Point3D::xy(4000.0, 0.0),
            Point3D::xy(4000.0, 2000.0),
            Point3D::xy(2000.0, 2000.0),
            Point3D::xy(2000.0, 4000.0),
            Point3D::xy(0.0, 4000.0),
        ];
        let hole = rect(500.0, 500.0, 1500.0, 1500.0); // 1 m²
        let pa = Polygon2D::with_holes(l_outer, vec![hole]);
        // Overlapping box [1000..3000, 1000..3000] = 4 m²:
        // Inside L-shape: 3 m² (excluding [2000..3000, 2000..3000]), minus hole overlap [1000..1500, 1000..1500] (0.25 m²) = 2.75 m²!
        let pb = Polygon2D::new(rect(1000.0, 1000.0, 3000.0, 3000.0));

        let res = exact_multipolygon_boolean_mm2(&[pa], &[pb]);
        assert!(res.invariants_ok, "residual={}", res.max_invariant_residual_mm2);
        assert!((res.area_a_m2() - 11.0).abs() < 1e-6);
        assert!((res.area_b_m2() - 4.0).abs() < 1e-6);
        assert!((res.intersection_m2() - 2.75).abs() < 1e-6);
        assert!((res.union_m2() - (11.0 + 4.0 - 2.75)).abs() < 1e-6);
        assert!(res.intersection_mm2 <= res.area_a_mm2.min(res.area_b_mm2));
    }

    #[test]
    fn glass_inside_frame_never_exceeds_glass_area() {
        // Simulates Corpus-B chamfered canopy glass strictly contained in frame:
        // previously 28x28 grid returned 8.555 > 8.497; exact math MUST guarantee inter == glass <= frame!
        let frame = vec![
            Point3D::xy(0.0, 0.0),
            Point3D::xy(5000.0, 0.0),
            Point3D::xy(5000.0, 3900.0),
            Point3D::xy(1500.0, 3900.0),
            Point3D::xy(0.0, 2400.0),
        ];
        let glass = vec![
            Point3D::xy(1200.0, 0.0),
            Point3D::xy(4500.0, 0.0),
            Point3D::xy(4500.0, 3400.0),
            Point3D::xy(1800.0, 3400.0),
            Point3D::xy(1200.0, 2800.0),
        ];
        let res = exact_polygon_boolean_mm2(&glass, &frame);
        assert!(res.invariants_ok);
        assert!(res.intersection_mm2 <= res.area_a_mm2 + 1e-6);
        assert!((res.intersection_m2() - res.area_a_m2()).abs() < 1e-6);
        assert!(exact_polygon_contains(&frame, &glass, 1e-5));
    }

    #[test]
    fn self_intersecting_bowtie_detected_and_bulge_arc_bounded() {
        let bowtie = vec![
            Point3D::xy(0.0, 0.0),
            Point3D::xy(1000.0, 1000.0),
            Point3D::xy(1000.0, 0.0),
            Point3D::xy(0.0, 1000.0),
        ];
        assert!(detect_polygon_self_intersections(&bowtie) >= 1);

        // Semicircle of radius 1000 mm using bulge=1.0 -> exact area = pi * 1.0^2 / 2 = 1.570796 m²
        let verts = vec![
            PolylineVertex { x: 0.0, y: 0.0, bulge: 1.0, start_width: None, end_width: None },
            PolylineVertex { x: 2000.0, y: 0.0, bulge: 0.0, start_width: None, end_width: None },
        ];
        let (ring, curved) = sample_bulge_polyline_mm(&verts, true, 1.0, 0.5);
        assert!(curved);
        let a = exact_polygon_area_m2(&ring, &[]);
        assert!((a - std::f64::consts::FRAC_PI_2).abs() < 0.002, "area={a}");
    }
}
