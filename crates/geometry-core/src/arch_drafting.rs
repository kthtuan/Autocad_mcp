//! Deterministic architectural drafting geometry engine (`v0.4.0`):
//! - `build_wall_chain`: converts centerline/edge wall chains into closed BIM `LWPOLYLINE`
//!   wall solids with analytical miter/bevel corners (open chain -> 1 closed polygon;
//!   closed loop -> outer & inner closed rings).
//! - `split_wall_for_opening`: splits a rectangular wall `LWPOLYLINE` (at any angle)
//!   into hosted left/right pier polygons and computes exact jamb-hosted door, sliding door,
//!   window, or cased-opening geometry + tag coordinates.

use project_schema::{
    ArcSpec, BlockInsertSpec, LineSpec, Point3D, PolylineSpec, PolylineVertex, TextAlignment,
    TextSpec,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WallAlignment {
    Center,
    Left,
    Right,
}

impl Default for WallAlignment {
    fn default() -> Self {
        Self::Center
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct WallChainGeometry {
    pub wall_polylines: Vec<PolylineSpec>,
    pub resolved_layer: String,
    pub total_centerline_length_mm: f64,
    pub estimated_wall_area_m2: f64,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OpeningOffsetMode {
    Center,
    Start,
}

impl Default for OpeningOffsetMode {
    fn default() -> Self {
        Self::Center
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DraftOpeningKind {
    Door,
    SlidingDoor,
    Window,
    CasedOpening,
}

impl Default for DraftOpeningKind {
    fn default() -> Self {
        Self::Door
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OpeningSwingSide {
    Left,
    Right,
}

impl Default for OpeningSwingSide {
    fn default() -> Self {
        Self::Left
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OpeningHingeEnd {
    Start,
    End,
}

impl Default for OpeningHingeEnd {
    fn default() -> Self {
        Self::Start
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct WallOpeningSplitPlan {
    pub wall_length_mm: f64,
    pub wall_thickness_mm: f64,
    pub wall_angle_rad: f64,
    pub gap_start_mm: f64,
    pub gap_end_mm: f64,
    pub jamb_start_center: Point3D,
    pub jamb_end_center: Point3D,
    pub pier_polylines: Vec<PolylineSpec>,
    pub opening_polylines: Vec<PolylineSpec>,
    pub opening_lines: Vec<LineSpec>,
    pub opening_arcs: Vec<ArcSpec>,
    pub opening_block: Option<BlockInsertSpec>,
    pub mark_text: Option<TextSpec>,
    pub warnings: Vec<String>,
}

fn pt(x: f64, y: f64, z: f64) -> Point3D {
    Point3D { x, y, z }
}

fn pv(x: f64, y: f64) -> PolylineVertex {
    PolylineVertex {
        x,
        y,
        bulge: 0.0,
        start_width: None,
        end_width: None,
    }
}

fn dist2d(a: &Point3D, b: &Point3D) -> f64 {
    (b.x - a.x).hypot(b.y - a.y)
}

fn dist2d_xy(a: (f64, f64), b: (f64, f64)) -> f64 {
    (b.0 - a.0).hypot(b.1 - a.1)
}

fn unit2d(dx: f64, dy: f64) -> Option<(f64, f64)> {
    let l = dx.hypot(dy);
    if !l.is_finite() || l < 1e-6 {
        None
    } else {
        Some((dx / l, dy / l))
    }
}

fn intersect_lines_2d(
    p1: (f64, f64),
    d1: (f64, f64),
    p2: (f64, f64),
    d2: (f64, f64),
) -> Option<(f64, f64)> {
    let det = d1.0 * d2.1 - d1.1 * d2.0;
    if det.abs() < 1e-9 {
        return None;
    }
    let rx = p2.0 - p1.0;
    let ry = p2.1 - p1.1;
    let t = (rx * d2.1 - ry * d2.0) / det;
    Some((p1.0 + t * d1.0, p1.1 + t * d1.1))
}

fn signed_area_verts(pts: &[PolylineVertex]) -> f64 {
    if pts.len() < 3 {
        return 0.0;
    }
    let mut sum = 0.0;
    for i in 0..pts.len() {
        let a = &pts[i];
        let b = &pts[(i + 1) % pts.len()];
        sum += a.x * b.y - b.x * a.y;
    }
    0.5 * sum
}

fn offset_chain_side(
    pts: &[Point3D],
    offset: f64,
    closed: bool,
    miter_limit: f64,
    warnings: &mut Vec<String>,
) -> Vec<(f64, f64)> {
    let n = pts.len();
    let seg_count = if closed { n } else { n - 1 };
    let mut seg_dirs = Vec::with_capacity(seg_count);
    let mut seg_norms = Vec::with_capacity(seg_count);
    for i in 0..seg_count {
        let a = &pts[i];
        let b = &pts[(i + 1) % n];
        let (ux, uy) = unit2d(b.x - a.x, b.y - a.y).unwrap();
        seg_dirs.push((ux, uy));
        seg_norms.push((-uy, ux));
    }

    let mut out = Vec::with_capacity(n + 4);
    let max_miter_dist = offset.abs() * miter_limit.max(1.2);

    for i in 0..n {
        if !closed && i == 0 {
            let (nx, ny) = seg_norms[0];
            out.push((pts[0].x + nx * offset, pts[0].y + ny * offset));
            continue;
        }
        if !closed && i == n - 1 {
            let (nx, ny) = seg_norms[seg_count - 1];
            out.push((pts[n - 1].x + nx * offset, pts[n - 1].y + ny * offset));
            continue;
        }

        let prev_seg = if i == 0 { seg_count - 1 } else { i - 1 };
        let next_seg = i % seg_count;

        let d1 = seg_dirs[prev_seg];
        let n1 = seg_norms[prev_seg];
        let d2 = seg_dirs[next_seg];
        let n2 = seg_norms[next_seg];

        let p1 = (pts[i].x + n1.0 * offset, pts[i].y + n1.1 * offset);
        let p2 = (pts[i].x + n2.0 * offset, pts[i].y + n2.1 * offset);

        if let Some(ix) = intersect_lines_2d(p1, d1, p2, d2) {
            let d_corner = (ix.0 - pts[i].x).hypot(ix.1 - pts[i].y);
            if d_corner <= max_miter_dist || offset.abs() < 1e-6 {
                out.push(ix);
            } else {
                warnings.push(format!(
                    "Vertex {} has an acute wall corner; applied bevel clamp (miter_limit={:.1}).",
                    i, miter_limit
                ));
                out.push(p1);
                out.push(p2);
            }
        } else {
            out.push(p1);
        }
    }
    out
}

/// Convert an open or closed architectural wall centerline/edge chain into closed BIM `LWPOLYLINE` solids.
pub fn build_wall_chain(
    points: &[Point3D],
    thickness_mm: f64,
    alignment: WallAlignment,
    closed: bool,
    layer: Option<String>,
    miter_limit: f64,
) -> Result<WallChainGeometry, String> {
    if !thickness_mm.is_finite() || thickness_mm < 50.0 || thickness_mm > 2000.0 {
        return Err(format!(
            "thickness_mm must be finite and within 50..=2000 mm (got {thickness_mm})."
        ));
    }
    let min_pts = if closed { 3 } else { 2 };
    if points.len() < min_pts {
        return Err(format!(
            "Wall chain requires at least {min_pts} points (got {}).",
            points.len()
        ));
    }
    for (idx, p) in points.iter().enumerate() {
        if !p.x.is_finite() || !p.y.is_finite() || !p.z.is_finite() {
            return Err(format!("Wall point[{idx}] contains non-finite coordinates."));
        }
    }

    let mut clean: Vec<Point3D> = Vec::with_capacity(points.len());
    for p in points {
        if clean.last().map(|last| dist2d(last, p) < 1e-3).unwrap_or(false) {
            continue;
        }
        clean.push(p.clone());
    }
    if closed && clean.len() >= 2 && dist2d(&clean[0], clean.last().unwrap()) < 1e-3 {
        clean.pop();
    }
    if clean.len() < min_pts {
        return Err("Wall chain has too few distinct vertices after removing coincident points.".into());
    }

    let seg_count = if closed { clean.len() } else { clean.len() - 1 };
    let mut total_len = 0.0;
    for i in 0..seg_count {
        let l = dist2d(&clean[i], &clean[(i + 1) % clean.len()]);
        if l < 1.0 {
            return Err(format!("Wall segment {i} is shorter than 1 mm ({l:.3} mm)."));
        }
        total_len += l;
    }

    let (left_off, right_off) = match alignment {
        WallAlignment::Center => (thickness_mm * 0.5, -thickness_mm * 0.5),
        WallAlignment::Left => (thickness_mm, 0.0),
        WallAlignment::Right => (0.0, -thickness_mm),
    };

    let resolved_layer = layer.unwrap_or_else(|| {
        if thickness_mm >= 180.0 {
            "A-WALL".to_string()
        } else {
            "A-WALL-PRTN".to_string()
        }
    });

    let z0 = clean[0].z;
    let mut warnings = Vec::new();
    let left_pts = offset_chain_side(&clean, left_off, closed, miter_limit, &mut warnings);
    let right_pts = offset_chain_side(&clean, right_off, closed, miter_limit, &mut warnings);

    let (wall_polylines, wall_area_mm2) = if !closed {
        let mut verts = Vec::with_capacity(left_pts.len() + right_pts.len());
        for (x, y) in &left_pts {
            verts.push(pv(*x, *y));
        }
        for (x, y) in right_pts.iter().rev() {
            verts.push(pv(*x, *y));
        }
        let area = signed_area_verts(&verts).abs();
        (
            vec![PolylineSpec {
                vertices: verts,
                closed: true,
                elevation: z0,
                layer: Some(resolved_layer.clone()),
                color_index: None,
            }],
            area,
        )
    } else {
        let ring_a: Vec<PolylineVertex> = left_pts.iter().map(|(x, y)| pv(*x, *y)).collect();
        let ring_b: Vec<PolylineVertex> = right_pts.iter().map(|(x, y)| pv(*x, *y)).collect();
        let area_a = signed_area_verts(&ring_a).abs();
        let area_b = signed_area_verts(&ring_b).abs();
        let (outer, inner, area) = if area_a >= area_b {
            (ring_a, ring_b, (area_a - area_b).abs())
        } else {
            (ring_b, ring_a, (area_b - area_a).abs())
        };
        (
            vec![
                PolylineSpec {
                    vertices: outer,
                    closed: true,
                    elevation: z0,
                    layer: Some(resolved_layer.clone()),
                    color_index: None,
                },
                PolylineSpec {
                    vertices: inner,
                    closed: true,
                    elevation: z0,
                    layer: Some(resolved_layer.clone()),
                    color_index: None,
                },
            ],
            area,
        )
    };

    Ok(WallChainGeometry {
        wall_polylines,
        resolved_layer,
        total_centerline_length_mm: (total_len * 100.0).round() / 100.0,
        estimated_wall_area_m2: ((wall_area_mm2 / 1_000_000.0) * 10_000.0).round() / 10_000.0,
        warnings,
    })
}

/// Extract canonical rectangular wall frame: `(origin_center_start, u_axis, v_normal, length, thickness)`.
fn parse_rectangular_wall(
    vertices: &[PolylineVertex],
    elevation: f64,
) -> Result<(Point3D, (f64, f64), (f64, f64), f64, f64), String> {
    if vertices.iter().any(|v| v.bulge.abs() > 1e-4) {
        return Err("place_opening_in_wall currently supports straight rectangular walls only (curved bulged wall detected).".into());
    }
    let mut pts: Vec<(f64, f64)> = Vec::with_capacity(vertices.len());
    for v in vertices {
        let p = (v.x, v.y);
        if pts.last().map(|l| dist2d_xy(*l, p) < 1e-3).unwrap_or(false) {
            continue;
        }
        pts.push(p);
    }
    if pts.len() >= 2 && dist2d_xy(pts[0], *pts.last().unwrap()) < 1e-3 {
        pts.pop();
    }
    if pts.len() != 4 {
        return Err(format!(
            "Target wall polyline must be a 4-vertex rectangular wall segment (got {} vertices). Pass a straight rectangular wall handle.",
            pts.len()
        ));
    }

    let e0 = dist2d_xy(pts[0], pts[1]);
    let e1 = dist2d_xy(pts[1], pts[2]);
    let e2 = dist2d_xy(pts[2], pts[3]);
    let e3 = dist2d_xy(pts[3], pts[0]);

    if (e0 - e2).abs() > 2.0 || (e1 - e3).abs() > 2.0 {
        return Err(format!(
            "Target polyline is not rectangular (opposite edges differ: {e0:.1} vs {e2:.1}, {e1:.1} vs {e3:.1} mm)."
        ));
    }

    let d0 = unit2d(pts[1].0 - pts[0].0, pts[1].1 - pts[0].1)
        .ok_or_else(|| "Degenerate wall edge.".to_string())?;
    let d1 = unit2d(pts[2].0 - pts[1].0, pts[2].1 - pts[1].1)
        .ok_or_else(|| "Degenerate wall edge.".to_string())?;
    let dot = d0.0 * d1.0 + d0.1 * d1.1;
    if dot.abs() > 0.02 {
        return Err(format!(
            "Target wall corners are not orthogonal (cos_angle={dot:.4})."
        ));
    }

    let (start_a, start_b, u, length, thickness) = if e0 >= e1 {
        (pts[0], pts[3], d0, (e0 + e2) * 0.5, (e1 + e3) * 0.5)
    } else {
        (pts[1], pts[0], d1, (e1 + e3) * 0.5, (e0 + e2) * 0.5)
    };

    if thickness < 40.0 || thickness > 1500.0 {
        return Err(format!(
            "Wall thickness {thickness:.1} mm is outside realistic architectural bounds (40..=1500 mm)."
        ));
    }

    let origin = pt(
        (start_a.0 + start_b.0) * 0.5,
        (start_a.1 + start_b.1) * 0.5,
        elevation,
    );
    let v = (-u.1, u.0);
    Ok((origin, u, v, length, thickness))
}

fn rect_poly(
    origin: &Point3D,
    u: (f64, f64),
    v: (f64, f64),
    s0: f64,
    s1: f64,
    t0: f64,
    t1: f64,
    layer: &str,
) -> PolylineSpec {
    let mk = |s: f64, t: f64| {
        pv(
            origin.x + u.0 * s + v.0 * t,
            origin.y + u.1 * s + v.1 * t,
        )
    };
    PolylineSpec {
        vertices: vec![mk(s0, t0), mk(s1, t0), mk(s1, t1), mk(s0, t1)],
        closed: true,
        elevation: origin.z,
        layer: Some(layer.to_string()),
        color_index: None,
    }
}

/// Split an existing straight rectangular wall `LWPOLYLINE` to host a door, sliding door, window, or cased opening.
#[allow(clippy::too_many_arguments)]
pub fn split_wall_for_opening(
    wall_vertices: &[PolylineVertex],
    wall_elevation: f64,
    wall_layer: &str,
    offset_along_wall_mm: f64,
    offset_mode: OpeningOffsetMode,
    opening_width_mm: f64,
    opening_kind: DraftOpeningKind,
    swing_side: OpeningSwingSide,
    hinge_end: OpeningHingeEnd,
    block_name: Option<String>,
    block_nominal_width_mm: Option<f64>,
    mark: Option<String>,
    min_pier_mm: f64,
) -> Result<WallOpeningSplitPlan, String> {
    if !opening_width_mm.is_finite() || opening_width_mm < 300.0 || opening_width_mm > 6000.0 {
        return Err(format!(
            "opening_width_mm must be within 300..=6000 mm (got {opening_width_mm})."
        ));
    }
    if !offset_along_wall_mm.is_finite() {
        return Err("offset_along_wall_mm must be finite.".into());
    }

    let (origin, u, v, wall_len, wall_thk) =
        parse_rectangular_wall(wall_vertices, wall_elevation)?;
    let (gap_start, gap_end) = match offset_mode {
        OpeningOffsetMode::Center => (
            offset_along_wall_mm - opening_width_mm * 0.5,
            offset_along_wall_mm + opening_width_mm * 0.5,
        ),
        OpeningOffsetMode::Start => (
            offset_along_wall_mm,
            offset_along_wall_mm + opening_width_mm,
        ),
    };

    if gap_start < -1.0 || gap_end > wall_len + 1.0 {
        return Err(format!(
            "Opening [{gap_start:.1}..{gap_end:.1} mm] exceeds host wall length {wall_len:.1} mm."
        ));
    }
    let gap_start = gap_start.clamp(0.0, wall_len);
    let gap_end = gap_end.clamp(0.0, wall_len);

    let mut warnings = Vec::new();
    let half_t = wall_thk * 0.5;
    let mut pier_polylines = Vec::new();

    if gap_start >= 10.0 {
        if gap_start < min_pier_mm {
            warnings.push(format!(
                "Left wall pier is narrow ({gap_start:.1} mm < min_pier_mm {min_pier_mm:.1} mm)."
            ));
        }
        pier_polylines.push(rect_poly(
            &origin, u, v, 0.0, gap_start, -half_t, half_t, wall_layer,
        ));
    }
    let right_rem = wall_len - gap_end;
    if right_rem >= 10.0 {
        if right_rem < min_pier_mm {
            warnings.push(format!(
                "Right wall pier is narrow ({right_rem:.1} mm < min_pier_mm {min_pier_mm:.1} mm)."
            ));
        }
        pier_polylines.push(rect_poly(
            &origin, u, v, gap_end, wall_len, -half_t, half_t, wall_layer,
        ));
    }

    let mk = |s: f64, t: f64| {
        pt(
            origin.x + u.0 * s + v.0 * t,
            origin.y + u.1 * s + v.1 * t,
            origin.z,
        )
    };
    let jamb_start_center = mk(gap_start, 0.0);
    let jamb_end_center = mk(gap_end, 0.0);
    let wall_angle_rad = u.1.atan2(u.0);

    let mut opening_polylines = Vec::new();
    let mut opening_lines = Vec::new();
    let mut opening_arcs = Vec::new();
    let mut opening_block = None;

    if let Some(bname) = block_name {
        let sx = block_nominal_width_mm
            .filter(|w| *w > 1.0)
            .map(|w| opening_width_mm / w)
            .unwrap_or(1.0);
        let sy = match swing_side {
            OpeningSwingSide::Left => sx,
            OpeningSwingSide::Right => -sx,
        };
        let layer_name = match opening_kind {
            DraftOpeningKind::Window | DraftOpeningKind::SlidingDoor => "A-GLAZ",
            _ => "A-DOOR",
        };
        let insert_pt = match hinge_end {
            OpeningHingeEnd::Start => jamb_start_center.clone(),
            OpeningHingeEnd::End => jamb_end_center.clone(),
        };
        let rot = match hinge_end {
            OpeningHingeEnd::Start => wall_angle_rad,
            OpeningHingeEnd::End => wall_angle_rad + std::f64::consts::PI,
        };
        opening_block = Some(BlockInsertSpec {
            block_name: bname,
            insertion: insert_pt,
            scale: Some(Point3D { x: sx, y: sy, z: 1.0 }),
            rotation_rad: rot,
            attributes: BTreeMap::new(),
            layer: Some(layer_name.to_string()),
            color_index: None,
            placement_guard: None,
        });
    } else {
        let frame_w = 45.0_f64.min(opening_width_mm * 0.1);
        match opening_kind {
            DraftOpeningKind::Door => {
                opening_polylines.push(rect_poly(
                    &origin,
                    u,
                    v,
                    gap_start,
                    gap_start + frame_w,
                    -half_t,
                    half_t,
                    "A-DOOR",
                ));
                opening_polylines.push(rect_poly(
                    &origin,
                    u,
                    v,
                    gap_end - frame_w,
                    gap_end,
                    -half_t,
                    half_t,
                    "A-DOOR",
                ));

                let clear_w = (opening_width_mm - 2.0 * frame_w).max(200.0);
                let leaf_thk = 40.0;
                let side_sign = match swing_side {
                    OpeningSwingSide::Left => 1.0,
                    OpeningSwingSide::Right => -1.0,
                };
                let (hinge_s, closed_dir) = match hinge_end {
                    OpeningHingeEnd::Start => (gap_start + frame_w, 1.0),
                    OpeningHingeEnd::End => (gap_end - frame_w, -1.0),
                };
                let hinge_t = side_sign * half_t;
                let hinge_pt = mk(hinge_s, hinge_t);

                let (ls0, ls1) = if closed_dir > 0.0 {
                    (hinge_s, hinge_s + leaf_thk)
                } else {
                    (hinge_s - leaf_thk, hinge_s)
                };
                let (lt0, lt1) = if side_sign > 0.0 {
                    (hinge_t, hinge_t + clear_w)
                } else {
                    (hinge_t - clear_w, hinge_t)
                };
                opening_polylines.push(rect_poly(&origin, u, v, ls0, ls1, lt0, lt1, "A-DOOR"));

                let closed_ang = (closed_dir * u.1).atan2(closed_dir * u.0);
                let open_ang = (side_sign * v.1).atan2(side_sign * v.0);
                let norm_ang = |a: f64| {
                    let two_pi = std::f64::consts::TAU;
                    ((a % two_pi) + two_pi) % two_pi
                };
                let a_closed = norm_ang(closed_ang);
                let a_open = norm_ang(open_ang);
                let ccw_delta = norm_ang(a_open - a_closed);
                let (start_angle_rad, end_angle_rad) = if ccw_delta <= std::f64::consts::PI {
                    (a_closed, a_open)
                } else {
                    (a_open, a_closed)
                };
                opening_arcs.push(ArcSpec {
                    center: hinge_pt,
                    radius: clear_w,
                    start_angle_rad,
                    end_angle_rad,
                    normal: None,
                    layer: Some("A-DOOR-SWNG".to_string()),
                    color_index: None,
                });
            }
            DraftOpeningKind::SlidingDoor => {
                opening_polylines.push(rect_poly(
                    &origin,
                    u,
                    v,
                    gap_start,
                    gap_start + frame_w,
                    -half_t,
                    half_t,
                    "A-GLAZ",
                ));
                opening_polylines.push(rect_poly(
                    &origin,
                    u,
                    v,
                    gap_end - frame_w,
                    gap_end,
                    -half_t,
                    half_t,
                    "A-GLAZ",
                ));
                let mid = (gap_start + gap_end) * 0.5;
                let overlap = 35.0;
                opening_polylines.push(rect_poly(
                    &origin,
                    u,
                    v,
                    gap_start + frame_w,
                    mid + overlap,
                    2.0,
                    38.0,
                    "A-GLAZ",
                ));
                opening_polylines.push(rect_poly(
                    &origin,
                    u,
                    v,
                    mid - overlap,
                    gap_end - frame_w,
                    -38.0,
                    -2.0,
                    "A-GLAZ",
                ));
                opening_lines.push(LineSpec {
                    start: mk(gap_start, -half_t),
                    end: mk(gap_end, -half_t),
                    layer: Some("A-GLAZ-SILL".to_string()),
                    color_index: None,
                });
                opening_lines.push(LineSpec {
                    start: mk(gap_start, half_t),
                    end: mk(gap_end, half_t),
                    layer: Some("A-GLAZ-SILL".to_string()),
                    color_index: None,
                });
            }
            DraftOpeningKind::Window => {
                opening_lines.push(LineSpec {
                    start: mk(gap_start, -half_t),
                    end: mk(gap_end, -half_t),
                    layer: Some("A-GLAZ-SILL".to_string()),
                    color_index: None,
                });
                opening_lines.push(LineSpec {
                    start: mk(gap_start, half_t),
                    end: mk(gap_end, half_t),
                    layer: Some("A-GLAZ-SILL".to_string()),
                    color_index: None,
                });
                opening_polylines.push(rect_poly(
                    &origin,
                    u,
                    v,
                    gap_start,
                    gap_start + frame_w,
                    -half_t * 0.65,
                    half_t * 0.65,
                    "A-GLAZ",
                ));
                opening_polylines.push(rect_poly(
                    &origin,
                    u,
                    v,
                    gap_end - frame_w,
                    gap_end,
                    -half_t * 0.65,
                    half_t * 0.65,
                    "A-GLAZ",
                ));
                opening_lines.push(LineSpec {
                    start: mk(gap_start + frame_w, -15.0),
                    end: mk(gap_end - frame_w, -15.0),
                    layer: Some("A-GLAZ".to_string()),
                    color_index: None,
                });
                opening_lines.push(LineSpec {
                    start: mk(gap_start + frame_w, 15.0),
                    end: mk(gap_end - frame_w, 15.0),
                    layer: Some("A-GLAZ".to_string()),
                    color_index: None,
                });
            }
            DraftOpeningKind::CasedOpening => {
                opening_lines.push(LineSpec {
                    start: mk(gap_start, -half_t),
                    end: mk(gap_end, -half_t),
                    layer: Some("A-DETL-THIN".to_string()),
                    color_index: None,
                });
                opening_lines.push(LineSpec {
                    start: mk(gap_start, half_t),
                    end: mk(gap_end, half_t),
                    layer: Some("A-DETL-THIN".to_string()),
                    color_index: None,
                });
            }
        }
    }

    let mark_text = mark.and_then(|m| {
        let trimmed = m.trim().to_string();
        if trimmed.is_empty() {
            None
        } else {
            let side_sign = match swing_side {
                OpeningSwingSide::Left => 1.0,
                OpeningSwingSide::Right => -1.0,
            };
            let tag_offset = match opening_kind {
                DraftOpeningKind::Door => side_sign * (half_t + opening_width_mm * 0.45),
                _ => side_sign * (half_t + 260.0),
            };
            let tag_layer = match opening_kind {
                DraftOpeningKind::Window | DraftOpeningKind::SlidingDoor => "A-GLAZ-IDEN",
                _ => "A-DOOR-IDEN",
            };
            Some(TextSpec {
                content: trimmed,
                position: mk((gap_start + gap_end) * 0.5, tag_offset),
                height: 180.0,
                rotation_rad: 0.0,
                text_style: Some("ARIAL".to_string()),
                alignment: Some(TextAlignment::MiddleCenter),
                layer: Some(tag_layer.to_string()),
                color_index: None,
                placement_guard: None,
            })
        }
    });

    Ok(WallOpeningSplitPlan {
        wall_length_mm: (wall_len * 100.0).round() / 100.0,
        wall_thickness_mm: (wall_thk * 100.0).round() / 100.0,
        wall_angle_rad,
        gap_start_mm: (gap_start * 100.0).round() / 100.0,
        gap_end_mm: (gap_end * 100.0).round() / 100.0,
        jamb_start_center,
        jamb_end_center,
        pier_polylines,
        opening_polylines,
        opening_lines,
        opening_arcs,
        opening_block,
        mark_text,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_l_wall_chain_computes_exact_miter_and_area() {
        let pts = vec![
            pt(0.0, 0.0, 0.0),
            pt(4000.0, 0.0, 0.0),
            pt(4000.0, 3000.0, 0.0),
        ];
        let res = build_wall_chain(&pts, 200.0, WallAlignment::Center, false, None, 3.0).unwrap();
        assert_eq!(res.resolved_layer, "A-WALL");
        assert_eq!(res.wall_polylines.len(), 1);
        assert!(res.wall_polylines[0].closed);
        assert_eq!(res.wall_polylines[0].vertices.len(), 6);
        assert!((res.total_centerline_length_mm - 7000.0).abs() < 1e-3);
        assert!((res.estimated_wall_area_m2 - 1.4).abs() < 1e-3);
    }

    #[test]
    fn closed_room_wall_chain_creates_outer_and_inner_rings() {
        let pts = vec![
            pt(0.0, 0.0, 0.0),
            pt(5000.0, 0.0, 0.0),
            pt(5000.0, 4000.0, 0.0),
            pt(0.0, 4000.0, 0.0),
        ];
        let res = build_wall_chain(&pts, 110.0, WallAlignment::Center, true, None, 3.0).unwrap();
        assert_eq!(res.resolved_layer, "A-WALL-PRTN");
        assert_eq!(res.wall_polylines.len(), 2);
        assert!((res.estimated_wall_area_m2 - 1.98).abs() < 1e-3);
    }

    #[test]
    fn split_rotated_wall_creates_two_piers_and_90_deg_door_arc() {
        let ang = 30.0_f64.to_radians();
        let (ux, uy) = (ang.cos(), ang.sin());
        let (vx, vy) = (-uy, ux);
        let mk = |s: f64, t: f64| pv(s * ux + t * vx, s * uy + t * vy);
        let verts = vec![
            mk(0.0, -100.0),
            mk(4000.0, -100.0),
            mk(4000.0, 100.0),
            mk(0.0, 100.0),
        ];
        let plan = split_wall_for_opening(
            &verts,
            0.0,
            "A-WALL",
            2000.0,
            OpeningOffsetMode::Center,
            900.0,
            DraftOpeningKind::Door,
            OpeningSwingSide::Left,
            OpeningHingeEnd::Start,
            None,
            None,
            Some("D1".into()),
            100.0,
        )
        .unwrap();
        assert_eq!(plan.pier_polylines.len(), 2);
        assert!((plan.gap_start_mm - 1550.0).abs() < 1e-3);
        assert!((plan.gap_end_mm - 2450.0).abs() < 1e-3);
        assert_eq!(plan.opening_arcs.len(), 1);
        assert_eq!(plan.opening_polylines.len(), 3);
        assert_eq!(plan.mark_text.as_ref().unwrap().content, "D1");
        assert_eq!(
            plan.mark_text.as_ref().unwrap().layer.as_deref(),
            Some("A-DOOR-IDEN")
        );
    }

    #[test]
    fn split_wall_rejects_overflowing_opening() {
        let verts = vec![
            pv(0.0, 0.0),
            pv(1500.0, 0.0),
            pv(1500.0, 200.0),
            pv(0.0, 200.0),
        ];
        let err = split_wall_for_opening(
            &verts,
            0.0,
            "A-WALL",
            1200.0,
            OpeningOffsetMode::Center,
            900.0,
            DraftOpeningKind::Door,
            OpeningSwingSide::Left,
            OpeningHingeEnd::Start,
            None,
            None,
            None,
            100.0,
        )
        .unwrap_err();
        assert!(err.contains("exceeds host wall length"));
    }
}
