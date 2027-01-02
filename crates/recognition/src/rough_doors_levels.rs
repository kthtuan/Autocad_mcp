//! L01 Rough Linework & Virtual Closure, L02 Door Tag & Schedule Reconciliation,
//! L03 Room Label Contradiction Audit, L04 Floor Level & Datum Extraction,
//! and Idempotent Preview-First Drawing Completion Planner.

use crate::elements::ExtractedElements;
use crate::model::*;
use crate::spaces::extract_and_infer_spaces;
use geometry_core::{distance_2d, normalize_cad_text};
use project_schema::{BoundingBox3D, CadEntity, EntityGeometry, EntityKind, Point3D};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// Decode short VNI-Windows door/glazing prefixes (`Ñ4` -> `Đ4`, `Ñn` -> `Đn`, `Ñv` -> `Đv`)
/// that may bypass multi-vowel VNI heuristics when only 2–3 characters long.
pub fn normalize_vn_door_or_cad_token(raw: &str) -> String {
    let mut s = normalize_cad_text(raw).plain_text.trim().to_string();
    if s.starts_with('Ñ') && s.chars().nth(1).is_some_and(|c| {
        c.is_ascii_digit() || matches!(c, 'n' | 'N' | 'v' | 'V' | 'c' | 'C' | 'l' | 'L' | '-')
    }) {
        s = format!("Đ{}", &s['Ñ'.len_utf8()..]);
    } else if s.starts_with('ñ') && s.chars().nth(1).is_some_and(|c| {
        c.is_ascii_digit() || matches!(c, 'n' | 'N' | 'v' | 'V' | 'c' | 'C' | 'l' | 'L' | '-')
    }) {
        s = format!("đ{}", &s['ñ'.len_utf8()..]);
    }
    s
}

/// Classify a short trimmed CAD token as a door/window/glazing project mark (preserving `D` vs `Đ`).
/// Returns `Some((canonical_mark, tag_family))` when valid, `None` when it is a room name, number, grid axis, or note.
/// Allows explicit alphanumeric door/window marks (`WS1`, `W4`, `VK2`, `D5`, `Đ4`) even when placed on `KICHTHUOC`/`DIM`,
/// while strictly rejecting pure dimension numbers, grid axes, and titleblock layers!
pub fn parse_door_or_glazing_mark(raw: &str, layer: &str) -> Option<(String, String)> {
    let lu = layer.to_uppercase();
    if lu.contains("TRUC")
        || lu.contains("AXIS")
        || lu.contains("GRID")
        || lu.contains("COT")
        || lu.contains("KHUNG")
    {
        return None;
    }
    let clean = normalize_vn_door_or_cad_token(raw);
    let tok = clean.trim();
    if tok.is_empty() || tok.chars().count() > 8 || tok.contains(' ') || tok.contains('/') {
        return None;
    }
    // Reject pure numeric dimension strings immediately
    if tok.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | '+' | '-')) {
        return None;
    }
    // Never classify room/space prefixes (`SP-01`, `P-01`, `WC01`, `WC02`, `KT-01`) as door marks
    let up = tok.to_uppercase();
    if up.starts_with("SP-")
        || up.starts_with("P-")
        || up.starts_with("P.")
        || up.starts_with("WC")
        || up.starts_with("KT")
        || up.starts_with("KC")
        || up.starts_with("ME")
        || up.starts_with("TL")
    {
        return None;
    }

    // Standard Vietnamese door/window subtype tokens without digits (`Đn`, `Đv`, `Đc`, `Dw`, `WvH`)
    if matches!(
        tok,
        "Đn" | "ĐN"
            | "đn"
            | "Đv"
            | "ĐV"
            | "đv"
            | "Đc"
            | "ĐC"
            | "Đw"
            | "ĐW"
            | "Dw"
            | "DW"
            | "dw"
            | "Dn"
            | "DN"
            | "Dv"
            | "DV"
            | "Dc"
            | "DC"
    ) {
        let first = if tok.starts_with(['Đ', 'đ']) { "Đ" } else { "D" };
        let rest: String = tok.chars().skip(1).collect();
        return Some((format!("{first}{rest}"), "door".into()));
    }
    if matches!(tok, "WvH" | "WVH" | "Wvh" | "wvh") {
        return Some(("WvH".into(), "window".into()));
    }

    // Multi-letter prefixes: `CĐ`, `CD`, `CS`, `CL`, `VK`, `WS`, `WD`, `SL`, `SD`, `DR`, `GL` + optional `-` + 1..3 digits + optional letter
    for (pfx, fam) in [
        ("CĐ", "door"),
        ("cđ", "door"),
        ("CD", "door"),
        ("CL", "door"),
        ("SL", "door"),
        ("SD", "door"),
        ("DR", "door"),
        ("CS", "window"),
        ("WS", "window"),
        ("WD", "window"),
        ("VK", "glazing_partition"),
        ("GL", "glazing_partition"),
    ] {
        if let Some(rest) = tok.strip_prefix(pfx) {
            let rest = rest.strip_prefix('-').unwrap_or(rest);
            if !rest.is_empty()
                && rest.len() <= 4
                && rest.chars().next().is_some_and(|c| c.is_ascii_digit())
                && rest.chars().all(|c| c.is_ascii_alphanumeric())
            {
                let disp_pfx = if pfx.eq_ignore_ascii_case("cđ") && pfx.starts_with(['c', 'C']) && pfx.len() > 2 {
                    "CĐ"
                } else {
                    &pfx.to_uppercase()
                };
                let sep = if tok[pfx.len()..].starts_with('-') { "-" } else { "" };
                return Some((format!("{disp_pfx}{sep}{}", rest.to_uppercase()), fam.into()));
            }
        }
    }

    // Single-letter Vietnamese/ASCII prefixes: `Đ`, `D`, `W`, `S`, `V` + optional `-` + 1..2 digits (+ optional `a`/`b`)
    for (ch, canon_ch, fam) in [
        ('Đ', "Đ", "door"),
        ('đ', "Đ", "door"),
        ('D', "D", "door"),
        ('W', "W", "window"),
        ('w', "W", "window"),
        ('S', "S", "window"),
        ('V', "V", "glazing_partition"),
    ] {
        if let Some(rest) = tok.strip_prefix(ch) {
            let rest = rest.strip_prefix('-').unwrap_or(rest);
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            let tail: String = rest.chars().skip(digits.len()).collect();
            if !digits.is_empty()
                && digits.len() <= 2
                && tail.len() <= 1
                && tail.chars().all(|c| c.is_ascii_alphabetic())
            {
                let sep = if tok[ch.len_utf8()..].starts_with('-') {
                    "-"
                } else {
                    ""
                };
                return Some((format!("{canon_ch}{sep}{digits}{tail}"), fam.into()));
            }
        }
    }

    None
}

/// Parse an architectural floor level line/fragment (e.g. `"±0.000"`, `"+3.700"`, `"NT ±0.000"`, `"KC +2.950"`).
/// Returns `Some((raw_matched, elevation_m, surface_kind))`.
pub fn parse_floor_level_line(raw_line: &str) -> Option<(String, f64, String)> {
    let norm = normalize_cad_text(raw_line)
        .plain_text
        .replace("+/-", "±")
        .replace("+-", "±")
        .replace("-+", "±");
    let line = norm.trim();
    if line.is_empty() || line.contains("1/") || line.contains("1:") {
        return None;
    }
    let up = line.to_uppercase();

    // Determine optional surface prefix (`NT`/`HT`/`FFL` -> finished_floor, `KC`/`SSL` -> structural_slab)
    let surface_kind = if up.contains("FFL")
        || up.starts_with("NT ")
        || up.starts_with("NT:")
        || up.starts_with("NT=")
        || up.starts_with("NT+")
        || up.starts_with("NT-")
        || up.starts_with("NT±")
        || up.contains("HOÀN THIỆN")
    {
        "finished_floor"
    } else if up.contains("SSL")
        || up.starts_with("KC ")
        || up.starts_with("KC:")
        || up.starts_with("KC+")
        || up.starts_with("KC-")
        || up.starts_with("KC±")
        || up.contains("KẾT CẤU")
    {
        "structural_slab"
    } else {
        "unspecified_surface"
    };

    // Locate explicit `±`, `+`, or `-` followed by `D.DDD` or `D.DD` (in meters, |elev| <= 99.0 m)
    let chars: Vec<char> = line.chars().collect();
    for i in 0..chars.len() {
        let sign_ch = chars[i];
        if !matches!(sign_ch, '±' | '+' | '-') {
            continue;
        }
        // Make sure `+`/`-` is not inside an alphanumeric code like `SP-01` or `CĐ-01`
        if i > 0 && chars[i - 1].is_alphanumeric() && !up[..line.char_indices().nth(i).unwrap().0].ends_with("NT") && !up[..line.char_indices().nth(i).unwrap().0].ends_with("KC") && !up[..line.char_indices().nth(i).unwrap().0].ends_with("COS") {
            continue;
        }
        let mut j = i + 1;
        while j < chars.len() && chars[j] == ' ' {
            j += 1;
        }
        let start_num = j;
        while j < chars.len() && chars[j].is_ascii_digit() {
            j += 1;
        }
        let int_len = j - start_num;
        if int_len == 0 || int_len > 2 || j >= chars.len() || !matches!(chars[j], '.' | ',') {
            continue;
        }
        j += 1; // skip '.' or ','
        let start_frac = j;
        while j < chars.len() && chars[j].is_ascii_digit() {
            j += 1;
        }
        let frac_len = j - start_frac;
        if !(2..=3).contains(&frac_len) {
            continue;
        }
        if j < chars.len() && (chars[j].is_ascii_digit() || chars[j] == '.' || chars[j] == ',') {
            continue;
        }
        let num_str: String = chars[start_num..j]
            .iter()
            .map(|&c| if c == ',' { '.' } else { c })
            .collect();
        if let Ok(abs_val) = num_str.parse::<f64>() {
            if abs_val <= 99.0 {
                let signed = if sign_ch == '-' && abs_val > 0.0 {
                    -abs_val
                } else {
                    abs_val
                };
                return Some((line.to_string(), signed, surface_kind.into()));
            }
        }
    }
    None
}

/// Clean a room label string so standalone door tags (`Đ4`, `Ñ4`, `VK8`) and floor-level lines (`NT ±0.000`, `+3.700`)
/// do not pollute `RecognizedSpace.existing_name`. Returns `None` if the entire label was a door tag or level note!
pub fn clean_room_label_excluding_tags_and_levels(raw: &str, layer: &str) -> Option<String> {
    let norm = normalize_vn_door_or_cad_token(raw);
    let mut kept_lines: Vec<String> = Vec::new();
    for part in norm.lines() {
        let t = part.trim();
        if t.is_empty() {
            continue;
        }
        if parse_door_or_glazing_mark(t, layer).is_some() {
            continue;
        }
        if parse_floor_level_line(t).is_some() && t.chars().count() <= 18 {
            continue;
        }
        kept_lines.push(t.to_string());
    }
    if kept_lines.is_empty() {
        None
    } else {
        Some(kept_lines.join(" "))
    }
}

#[derive(Clone, Debug)]
struct RawSeg {
    handle: String,
    layer: String,
    is_from_xref: bool,
    a: Point3D,
    b: Point3D,
    len: f64,
    ux: f64,
    uy: f64,
}

fn collect_linework_segments(entities: &[CadEntity], scope: Option<BoundingBox3D>) -> Vec<RawSeg> {
    let mut out = Vec::new();
    for e in entities {
        let lu = e.layer.to_uppercase();
        if lu.starts_with("KTS_REVIEW")
            || lu.starts_with("KTS_COMPLETED")
            || lu.contains("DIM")
            || lu.contains("KICH")
            || lu.contains("TRUC")
            || lu.contains("GRID")
            || lu.contains("TEXT")
            || lu.contains("GHICHU")
            || lu.contains("HATCH")
            || lu.contains("KHUNG")
            || lu.contains("DEFPOINTS")
        {
            continue;
        }
        if let Some(win) = scope {
            if let Some(bb) = e.bounds {
                if !bb.intersects_2d(&win) {
                    continue;
                }
            }
        }
        let push_seg = |out: &mut Vec<RawSeg>, p1: Point3D, p2: Point3D| {
            let dx = p2.x - p1.x;
            let dy = p2.y - p1.y;
            let len = (dx * dx + dy * dy).sqrt();
            if len >= 20.0 {
                // Canonicalize direction into upper-right half-plane [0, pi)
                let (a, b, ux, uy) = if dy > 1e-6 || (dy.abs() <= 1e-6 && dx >= 0.0) {
                    (p1, p2, dx / len, dy / len)
                } else {
                    (p2, p1, -dx / len, -dy / len)
                };
                out.push(RawSeg {
                    handle: e.handle.clone(),
                    layer: e.layer.clone(),
                    is_from_xref: e.is_from_xref,
                    a,
                    b,
                    len,
                    ux,
                    uy,
                });
            }
        };
        match &e.geometry {
            EntityGeometry::Line { start, end } => push_seg(&mut out, *start, *end),
            EntityGeometry::Polyline {
                vertices,
                closed,
                elevation,
                ..
            } if vertices.len() >= 2 => {
                let cnt = if *closed {
                    vertices.len()
                } else {
                    vertices.len() - 1
                };
                for i in 0..cnt {
                    if vertices[i].bulge.abs() <= 1e-4 {
                        let p1 = Point3D::new(vertices[i].x, vertices[i].y, *elevation);
                        let p2 = Point3D::new(
                            vertices[(i + 1) % vertices.len()].x,
                            vertices[(i + 1) % vertices.len()].y,
                            *elevation,
                        );
                        push_seg(&mut out, p1, p2);
                    }
                }
            }
            _ => {}
        }
    }
    out
}

fn bbox_center(b: &BoundingBox3D) -> Point3D {
    Point3D::xy(0.5 * (b.min.x + b.max.x), 0.5 * (b.min.y + b.max.y))
}

fn shoelace_area_and_perim(poly: &[Point3D]) -> (f64, f64) {
    if poly.len() < 3 {
        return (0.0, 0.0);
    }
    let mut s = 0.0;
    let mut perim = 0.0;
    for i in 0..poly.len() {
        let a = poly[i];
        let b = poly[(i + 1) % poly.len()];
        s += a.x * b.y - b.x * a.y;
        perim += distance_2d(a, b);
    }
    (0.5 * s.abs() / 1_000_000.0, perim / 1_000.0)
}

fn simplify_orthogonal_vertices(pts: &[Point3D]) -> Vec<Point3D> {
    if pts.len() < 3 {
        return pts.to_vec();
    }
    let mut dedup: Vec<Point3D> = Vec::with_capacity(pts.len());
    for &p in pts {
        if dedup.last().is_none_or(|prev| distance_2d(*prev, p) > 0.5) {
            dedup.push(p);
        }
    }
    if dedup.len() >= 2 && distance_2d(dedup[0], *dedup.last().unwrap()) <= 0.5 {
        dedup.pop();
    }
    let mut changed = true;
    while changed && dedup.len() >= 4 {
        changed = false;
        let n = dedup.len();
        let mut next = Vec::with_capacity(n);
        for i in 0..n {
            let prev = dedup[(i + n - 1) % n];
            let cur = dedup[i];
            let nxt = dedup[(i + 1) % n];
            let v1x = cur.x - prev.x;
            let v1y = cur.y - prev.y;
            let v2x = nxt.x - cur.x;
            let v2y = nxt.y - cur.y;
            let l1 = (v1x * v1x + v1y * v1y).sqrt();
            let l2 = (v2x * v2x + v2y * v2y).sqrt();
            if l1 <= 0.5 || l2 <= 0.5 {
                changed = true;
                continue;
            }
            let cross = (v1x * v2y - v1y * v2x).abs() / (l1 * l2);
            let dot = (v1x * v2x + v1y * v2y) / (l1 * l2);
            // Collinear continuation OR zero-area spike backtrack
            if cross <= 0.005 && (dot > 0.99 || dot < -0.99) {
                changed = true;
                continue;
            }
            next.push(cur);
        }
        dedup = next;
    }
    dedup
}

fn rdp_simplify_ring(pts: &[Point3D], eps_mm: f64) -> Vec<Point3D> {
    if pts.len() <= 4 {
        return pts.to_vec();
    }
    fn perp_dist(p: Point3D, a: Point3D, b: Point3D) -> f64 {
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        let l = dx.hypot(dy);
        if l < 1e-6 {
            return distance_2d(p, a);
        }
        ((p.x - a.x) * dy - (p.y - a.y) * dx).abs() / l
    }
    fn rdp_open(slice: &[Point3D], eps: f64, out: &mut Vec<Point3D>) {
        if slice.len() <= 2 {
            out.push(slice[0]);
            return;
        }
        let first = slice[0];
        let last = *slice.last().unwrap();
        let mut max_d = 0.0_f64;
        let mut max_i = 0usize;
        for (i, &p) in slice.iter().enumerate().skip(1).take(slice.len() - 2) {
            let d = perp_dist(p, first, last);
            if d > max_d {
                max_d = d;
                max_i = i;
            }
        }
        if max_d > eps {
            rdp_open(&slice[..=max_i], eps, out);
            rdp_open(&slice[max_i..], eps, out);
        } else {
            out.push(first);
        }
    }
    // Find farthest point pair to split closed ring cleanly
    let mut best_i = 0usize;
    let mut best_j = pts.len() / 2;
    let mut best_d = -1.0_f64;
    for i in 0..pts.len() {
        let j = (i + pts.len() / 2) % pts.len();
        let d = distance_2d(pts[i], pts[j]);
        if d > best_d {
            best_d = d;
            best_i = i;
            best_j = j;
        }
    }
    let mut chain1 = Vec::new();
    let mut idx = best_i;
    loop {
        chain1.push(pts[idx]);
        if idx == best_j {
            break;
        }
        idx = (idx + 1) % pts.len();
    }
    let mut chain2 = Vec::new();
    idx = best_j;
    loop {
        chain2.push(pts[idx]);
        if idx == best_i {
            break;
        }
        idx = (idx + 1) % pts.len();
    }
    let mut out = Vec::new();
    rdp_open(&chain1, eps_mm, &mut out);
    rdp_open(&chain2, eps_mm, &mut out);
    if out.len() >= 3 {
        out
    } else {
        pts.to_vec()
    }
}

/// Collapse short orthogonal raster stair-step jogs (<= `max_jog_mm`, e.g. 1-cell window/door transitions)
/// on an axis-aligned closed polygon while preserving exact orthogonal geometry and bounded area drift.
fn collapse_orthogonal_raster_jogs(poly: &[Point3D], max_jog_mm: f64) -> Vec<Point3D> {
    let mut cur = simplify_orthogonal_vertices(poly);
    let (orig_area, _) = shoelace_area_and_perim(&cur);
    if cur.len() < 6 || orig_area <= 0.1 {
        return cur;
    }
    for _pass in 0..8 {
        let mut changed = false;
        let n = cur.len();
        if n < 6 {
            break;
        }
        // Look for a 3-edge orthogonal notch/protrusion (U-jog) or Z-step where the short transverse step <= max_jog_mm:
        // Pattern: e0 (long) -> e1 (short step <= max_jog) -> e2 (short tab <= 3*max_jog) -> e3 (return step <= max_jog) -> e4 (collinear with e0)
        // OR single short corner step: e0 (long) -> e1 (short <= max_jog) -> e2 (long parallel to e0) -> shift short step!
        for i in 0..n {
            let p0 = cur[i];
            let p1 = cur[(i + 1) % n];
            let p2 = cur[(i + 2) % n];
            let p3 = cur[(i + 3) % n];
            let p4 = cur[(i + 4) % n];
            let e1_h = (p1.y - p2.y).abs() <= 0.5;
            let e1_v = (p1.x - p2.x).abs() <= 0.5;
            let e2_h = (p2.y - p3.y).abs() <= 0.5;
            let e2_v = (p2.x - p3.x).abs() <= 0.5;
            let e3_h = (p3.y - p4.y).abs() <= 0.5;
            let e3_v = (p3.x - p4.x).abs() <= 0.5;

            // Case A: U-notch / U-tooth (e1 & e3 parallel opposite <= max_jog_mm, e2 perpendicular <= 800 mm)
            if ((e1_h && e2_v && e3_h) || (e1_v && e2_h && e3_v))
                && distance_2d(p1, p2) <= max_jog_mm
                && distance_2d(p3, p4) <= max_jog_mm
                && distance_2d(p2, p3) <= 850.0
            {
                let mut cand = cur.clone();
                if e1_h {
                    // p1->p2 horizontal jog, p2->p3 vertical tab, p3->p4 horizontal return: snap p2.x, p3.x to p1.x (or p4.x if closer to p0)
                    let target_x = if (p0.x - p1.x).abs() <= 0.5 { p1.x } else { p4.x };
                    cand[(i + 2) % n].x = target_x;
                    cand[(i + 3) % n].x = target_x;
                } else {
                    let target_y = if (p0.y - p1.y).abs() <= 0.5 { p1.y } else { p4.y };
                    cand[(i + 2) % n].y = target_y;
                    cand[(i + 3) % n].y = target_y;
                }
                let simp = simplify_orthogonal_vertices(&cand);
                if simp.len() >= 4 && simp.len() < cur.len() {
                    let (a_new, _) = shoelace_area_and_perim(&simp);
                    if (a_new - orig_area).abs() / orig_area <= 0.025 {
                        cur = simp;
                        changed = true;
                        break;
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }
    cur
}

/// Snap rasterized orthogonal room polygon edges back onto exact parallel CAD wall-face and opening
/// closure coordinates, collapse 1-cell raster quantization jogs, and apply bounded Douglas-Peucker
/// simplification on truly oblique/curved rooms (L07/L08).
pub fn snap_space_polygons_to_exact_wall_faces(
    spaces: &mut [RecognizedSpace],
    wall_segments: &[(Point3D, Point3D)],
) {
    snap_space_polygons_to_exact_wall_faces_with_openings(spaces, wall_segments, &[]);
}

pub fn snap_space_polygons_to_exact_wall_faces_with_openings(
    spaces: &mut [RecognizedSpace],
    wall_segments: &[(Point3D, Point3D)],
    openings: &[crate::model::RecognizedOpening],
) {
    // Collect axis-aligned wall-face & opening-closure lines: vertical `(x, y_min, y_max)` and horizontal `(y, x_min, x_max)`
    let mut v_walls: Vec<(f64, f64, f64)> = Vec::new();
    let mut h_walls: Vec<(f64, f64, f64)> = Vec::new();
    let mut has_oblique_or_curved_walls = false;
    for &(a, b) in wall_segments {
        let dx = (b.x - a.x).abs();
        let dy = (b.y - a.y).abs();
        if dx <= 0.5 && dy >= 75.0 {
            v_walls.push((0.5 * (a.x + b.x), a.y.min(b.y), a.y.max(b.y)));
        } else if dy <= 0.5 && dx >= 75.0 {
            h_walls.push((0.5 * (a.y + b.y), a.x.min(b.x), a.x.max(b.x)));
        } else if dx.hypot(dy) >= 40.0 {
            has_oblique_or_curved_walls = true;
        }
    }
    for op in openings {
        if let Some((a, b)) = op.closure_line {
            let dx = (b.x - a.x).abs();
            let dy = (b.y - a.y).abs();
            if dx <= 15.0 && dy >= 200.0 {
                v_walls.push((0.5 * (a.x + b.x), a.y.min(b.y), a.y.max(b.y)));
            } else if dy <= 15.0 && dx >= 200.0 {
                h_walls.push((0.5 * (a.y + b.y), a.x.min(b.x), a.x.max(b.x)));
            }
        }
    }

    for sp in spaces.iter_mut() {
        if sp.boundary_polygon.len() < 4 {
            continue;
        }
        // Check per-space orthogonality FIRST so an oblique wall in another part of the floor plan
        // NEVER disables exact orthogonal wall-face snapping on rectangular rooms!
        let n_init = sp.boundary_polygon.len();
        let is_ortho = (0..n_init).all(|i| {
            let p1 = sp.boundary_polygon[i];
            let p2 = sp.boundary_polygon[(i + 1) % n_init];
            (p1.x - p2.x).abs() <= 0.5 || (p1.y - p2.y).abs() <= 0.5
        });

        // For oblique/curved polygons (L07/L08) whose rasterized ring has >= 12 vertices and non-ortho stairs,
        // apply bounded RDP simplification (`42 mm`) when the polygon is NOT strictly orthogonal or has staircase runs.
        if !is_ortho && has_oblique_or_curved_walls && sp.boundary_polygon.len() >= 12 {
            let simp = rdp_simplify_ring(&sp.boundary_polygon, 42.0);
            if simp.len() >= 3 && simp.len() < sp.boundary_polygon.len() {
                let (outer_a, new_perim) = shoelace_area_and_perim(&simp);
                let holes_a: f64 = sp.boundary_holes.iter().map(|h| shoelace_area_and_perim(h).0).sum();
                let new_area = (outer_a - holes_a).max(0.0);
                let old_area = sp.polygon_area_m2.max(sp.area_m2);
                if old_area > 0.1 && (new_area - old_area).abs() / old_area <= 0.05 {
                    sp.boundary_polygon = simp;
                    sp.polygon_area_m2 = (new_area * 10_000.0).round() / 10_000.0;
                    sp.area_m2 = (new_area * 100.0).round() / 100.0;
                    sp.perimeter_m = (new_perim * 100.0).round() / 100.0;
                    if let Some(bb) = BoundingBox3D::from_points(&sp.boundary_polygon) {
                        sp.bounds = bb;
                    }
                    continue;
                }
            }
        }
        if !is_ortho {
            continue;
        }
        // Detect rasterized staircase on oblique/curved plans (all edges ortho, >= 16 vertices, many short <= 130 mm steps)
        if has_oblique_or_curved_walls && sp.boundary_polygon.len() >= 16 {
            let short_steps = (0..n_init)
                .filter(|&i| {
                    distance_2d(sp.boundary_polygon[i], sp.boundary_polygon[(i + 1) % n_init]) <= 90.0
                })
                .count();
            if short_steps * 2 >= n_init {
                let simp = rdp_simplify_ring(&sp.boundary_polygon, 42.0);
                if simp.len() >= 3 && simp.len() < sp.boundary_polygon.len() {
                    let (outer_a, new_perim) = shoelace_area_and_perim(&simp);
                    let holes_a: f64 = sp.boundary_holes.iter().map(|h| shoelace_area_and_perim(h).0).sum();
                    let new_area = (outer_a - holes_a).max(0.0);
                    let old_area = sp.polygon_area_m2.max(sp.area_m2);
                    if old_area > 0.1 && (new_area - old_area).abs() / old_area <= 0.05 {
                        sp.boundary_polygon = simp;
                        sp.polygon_area_m2 = (new_area * 10_000.0).round() / 10_000.0;
                        sp.area_m2 = (new_area * 100.0).round() / 100.0;
                        sp.perimeter_m = (new_perim * 100.0).round() / 100.0;
                        if let Some(bb) = BoundingBox3D::from_points(&sp.boundary_polygon) {
                            sp.bounds = bb;
                        }
                        continue;
                    }
                }
            }
        }
        if v_walls.is_empty() && h_walls.is_empty() {
            continue;
        }

        // Infer adaptive snap tolerance from the polygon's smallest orthogonal raster step (25 mm -> 55 mm; 105 mm -> 130 mm)
        let min_step_mm = (0..n_init)
            .map(|i| distance_2d(sp.boundary_polygon[i], sp.boundary_polygon[(i + 1) % n_init]))
            .filter(|&d| d >= 20.0)
            .fold(f64::INFINITY, f64::min);
        let snap_tol_mm = if min_step_mm.is_finite() && min_step_mm <= 160.0 {
            (min_step_mm * 1.20).clamp(55.0, 145.0)
        } else {
            65.0
        };

        // Pre-clean 1-cell orthogonal raster U-jogs before wall-face snapping
        let mut poly = collapse_orthogonal_raster_jogs(&sp.boundary_polygon, snap_tol_mm);
        let n = poly.len();

        // Snap each axis-aligned edge to the nearest covering CAD wall face or opening closure within `snap_tol_mm`
        for i in 0..n {
            let j = (i + 1) % n;
            let p1 = poly[i];
            let p2 = poly[j];
            if (p1.x - p2.x).abs() <= 0.5 {
                let x0 = 0.5 * (p1.x + p2.x);
                let ymin = p1.y.min(p2.y);
                let ymax = p1.y.max(p2.y);
                let span = (ymax - ymin).max(1.0);
                let going_up = p2.y > p1.y;
                let mut best_x: Option<(f64, f64)> = None;
                for &(wx, _wy1, _wy2) in &v_walls {
                    let dist = (wx - x0).abs();
                    if dist <= snap_tol_mm {
                        let cov: f64 = v_walls
                            .iter()
                            .filter(|&&(wx2, _, _)| (wx2 - wx).abs() <= 1.0)
                            .map(|&(_, a, b)| (b.min(ymax) - a.max(ymin)).max(0.0))
                            .sum();
                        // Tie-break equidistant parallel wall faces toward the CCW interior side!
                        let eff_dist = dist + if (going_up && wx > x0) || (!going_up && wx < x0) { 2.0 } else { 0.0 };
                        if cov >= 0.40 * span
                            && best_x.is_none_or(|(_, bd)| eff_dist < bd)
                        {
                            best_x = Some((wx, eff_dist));
                        }
                    }
                }
                if let Some((wx, _)) = best_x {
                    poly[i].x = wx;
                    poly[j].x = wx;
                }
            } else if (p1.y - p2.y).abs() <= 0.5 {
                let y0 = 0.5 * (p1.y + p2.y);
                let xmin = p1.x.min(p2.x);
                let xmax = p1.x.max(p2.x);
                let span = (xmax - xmin).max(1.0);
                let going_right = p2.x > p1.x;
                let mut best_y: Option<(f64, f64)> = None;
                for &(hy, _hx1, _hx2) in &h_walls {
                    let dist = (hy - y0).abs();
                    if dist <= snap_tol_mm {
                        let cov: f64 = h_walls
                            .iter()
                            .filter(|&&(hy2, _, _)| (hy2 - hy).abs() <= 1.0)
                            .map(|&(_, a, b)| (b.min(xmax) - a.max(xmin)).max(0.0))
                            .sum();
                        let eff_dist = dist + if (going_right && hy < y0) || (!going_right && hy > y0) { 2.0 } else { 0.0 };
                        if cov >= 0.40 * span
                            && best_y.is_none_or(|(_, bd)| eff_dist < bd)
                        {
                            best_y = Some((hy, eff_dist));
                        }
                    }
                }
                if let Some((hy, _)) = best_y {
                    poly[i].y = hy;
                    poly[j].y = hy;
                }
            }
        }

        let simplified = collapse_orthogonal_raster_jogs(&poly, snap_tol_mm);
        if simplified.len() >= 4 {
            let (outer_area, new_perim) = shoelace_area_and_perim(&simplified);
            let holes_area: f64 = sp
                .boundary_holes
                .iter()
                .map(|h| shoelace_area_and_perim(h).0)
                .sum();
            let new_area = (outer_area - holes_area).max(0.0);
            let old_area = sp.polygon_area_m2.max(sp.area_m2);
            if old_area > 0.1 && (new_area - old_area).abs() / old_area <= 0.10 {
                sp.boundary_polygon = simplified;
                sp.polygon_area_m2 = (new_area * 10_000.0).round() / 10_000.0;
                sp.area_m2 = (new_area * 100.0).round() / 100.0;
                sp.perimeter_m = (new_perim * 100.0).round() / 100.0;
                if let Some(bb) = BoundingBox3D::from_points(&sp.boundary_polygon) {
                    sp.bounds = bb;
                }
            }
        }
    }
}

/// L01/P0: Detect wall micro-gaps (`0.05..35 mm`), paired-break rough openings (`450..4500 mm` with/without jamb caps),
/// rejected false gaps (`rejected_false_gaps[]`), unclassified isolated single strokes (`>= 300 mm`),
/// and conditional virtual closure scenarios.
pub fn analyze_rough_plan_features(
    top_entities: &[CadEntity],
    extracted: &mut ExtractedElements,
    spaces: &mut [RecognizedSpace],
    opts: &RecognitionOptions,
) -> (
    Vec<WallMicroGap>,
    Vec<UnclassifiedStroke>,
    Vec<VirtualClosureScenario>,
    Vec<RejectedFalseGap>,
) {
    let segs = collect_linework_segments(top_entities, opts.scope_window);
    let mut micro_gaps: Vec<WallMicroGap> = Vec::new();
    let mut virtual_face_closures: Vec<(Point3D, Point3D)> = Vec::new();
    let mut rejected_false_gaps: Vec<RejectedFalseGap> = Vec::new();

    // 1. Detect collinear wall-face micro-gaps (0.05 < gap <= 35.0 mm)
    let mut seen_gaps: HashSet<(String, String)> = HashSet::new();
    for i in 0..segs.len() {
        for j in (i + 1)..segs.len() {
            let sa = &segs[i];
            let sb = &segs[j];
            if sa.handle == sb.handle {
                continue;
            }
            let cross = (sa.ux * sb.uy - sa.uy * sb.ux).abs();
            if cross > 0.015 {
                continue;
            }
            // Perpendicular distance between lines
            let perp = ((sb.a.x - sa.a.x) * (-sa.uy) + (sb.a.y - sa.a.y) * sa.ux).abs();
            if perp > 2.0 {
                continue;
            }
            for &(pa, pb) in &[(sa.a, sb.a), (sa.a, sb.b), (sa.b, sb.a), (sa.b, sb.b)] {
                let d = distance_2d(pa, pb);
                if d > 0.05 && d <= 35.0 {
                    // Ensure neither endpoint is already joined to another segment at that exact spot
                    let joined_a = segs
                        .iter()
                        .any(|s| s.handle != sa.handle && (distance_2d(s.a, pa) <= 0.05 || distance_2d(s.b, pa) <= 0.05));
                    let joined_b = segs
                        .iter()
                        .any(|s| s.handle != sb.handle && (distance_2d(s.a, pb) <= 0.05 || distance_2d(s.b, pb) <= 0.05));
                    if joined_a || joined_b {
                        continue;
                    }
                    let key = if sa.handle < sb.handle {
                        (sa.handle.clone(), sb.handle.clone())
                    } else {
                        (sb.handle.clone(), sa.handle.clone())
                    };
                    if !seen_gaps.insert(key) {
                        continue;
                    }
                    let mid = Point3D::xy(0.5 * (pa.x + pb.x), 0.5 * (pa.y + pb.y));
                    // Check if a parallel opposite wall face (70..360 mm away) spans continuously across `mid`
                    let opp = segs.iter().find(|sc| {
                        let c2 = (sa.ux * sc.uy - sa.uy * sc.ux).abs();
                        if c2 > 0.02 {
                            return false;
                        }
                        let p_dist = ((sc.a.x - sa.a.x) * (-sa.uy) + (sc.a.y - sa.a.y) * sa.ux).abs();
                        if !(70.0..=360.0).contains(&p_dist) {
                            return false;
                        }
                        let t_mid = (mid.x - sc.a.x) * sc.ux + (mid.y - sc.a.y) * sc.uy;
                        t_mid >= 20.0 && t_mid <= sc.len - 20.0
                    });
                    micro_gaps.push(WallMicroGap {
                        gap_id: format!("MGAP-{:02}", micro_gaps.len() + 1),
                        handle_a: sa.handle.clone(),
                        handle_b: sb.handle.clone(),
                        point_a: pa,
                        point_b: pb,
                        gap_mm: (d * 1000.0).round() / 1000.0,
                        opposite_continuous_handle: opp.map(|o| o.handle.clone()),
                        conflict: opp.is_some(),
                        competing_interpretations: vec![
                            "Lỗi hở bắt điểm / cắt dư CAD trên một mặt tường (chỉ khép trên bản sao ảo để kiểm tra)".into(),
                            "Khe cấu tạo hoặc dấu mốc mở ô tường đang vẽ dở — tuyệt đối không tự động nối (snap)".into(),
                        ],
                    });
                }
            }
        }
    }

    // 2. Detect paired wall-face rough openings (collinear break 450..3600 mm on both faces + optional jamb caps)
    #[derive(Clone, Debug)]
    struct CollinearBreak {
        h1: String,
        h2: String,
        layer: String,
        is_from_xref: bool,
        p1: Point3D,
        p2: Point3D,
        ux: f64,
        uy: f64,
        width_mm: f64,
    }
    // Pre-identify generic periodic collinear louver/slat chains (>= 4 short collinear segments
    // of length <= 350 mm arranged sequentially along the same line) so slatted screens NEVER
    // spawn combinatorial fake wall openings.
    let mut periodic_slat_indices: HashSet<usize> = HashSet::new();
    {
        let mut checked_slat = vec![false; segs.len()];
        for i in 0..segs.len() {
            if checked_slat[i] || segs[i].len > 350.0 {
                continue;
            }
            let s0 = &segs[i];
            let mut chain: Vec<(f64, usize)> = vec![(0.5 * s0.len, i)];
            for j in (i + 1)..segs.len() {
                let sj = &segs[j];
                if sj.len > 350.0 || (s0.ux * sj.uy - s0.uy * sj.ux).abs() > 0.02 {
                    continue;
                }
                let perp = ((sj.a.x - s0.a.x) * (-s0.uy) + (sj.a.y - s0.a.y) * s0.ux).abs();
                if perp <= 8.0 {
                    let mid_j = Point3D::xy(0.5 * (sj.a.x + sj.b.x), 0.5 * (sj.a.y + sj.b.y));
                    let t_j = (mid_j.x - s0.a.x) * s0.ux + (mid_j.y - s0.a.y) * s0.uy;
                    chain.push((t_j, j));
                }
            }
            if chain.len() >= 4 {
                chain.sort_by(|a, b| a.0.total_cmp(&b.0));
                let mut run_start = 0usize;
                for k in 0..chain.len() {
                    let is_adj = k + 1 < chain.len() && (chain[k + 1].0 - chain[k].0) <= 450.0;
                    if !is_adj {
                        if k - run_start + 1 >= 4 {
                            for &(_, idx) in &chain[run_start..=k] {
                                periodic_slat_indices.insert(idx);
                                checked_slat[idx] = true;
                            }
                        }
                        run_start = k + 1;
                    }
                }
            }
        }
    }

    let mut face_breaks: Vec<CollinearBreak> = Vec::new();
    for i in 0..segs.len() {
        if periodic_slat_indices.contains(&i) {
            continue;
        }
        for j in (i + 1)..segs.len() {
            if periodic_slat_indices.contains(&j) {
                continue;
            }
            let sa = &segs[i];
            let sb = &segs[j];
            if sa.handle == sb.handle || (sa.ux * sb.uy - sa.uy * sb.ux).abs() > 0.015 {
                continue;
            }
            let perp = ((sb.a.x - sa.a.x) * (-sa.uy) + (sb.a.y - sa.a.y) * sa.ux).abs();
            if perp > 3.0 {
                continue;
            }
            // Project onto sa axis
            let ta1 = 0.0_f64;
            let ta2 = sa.len;
            let tb1 = (sb.a.x - sa.a.x) * sa.ux + (sb.a.y - sa.a.y) * sa.uy;
            let tb2 = (sb.b.x - sa.a.x) * sa.ux + (sb.b.y - sa.a.y) * sa.uy;
            let (b_min, b_max, pb_min, pb_max) = if tb1 <= tb2 {
                (tb1, tb2, sb.a, sb.b)
            } else {
                (tb2, tb1, sb.b, sb.a)
            };
            let (gap_w, gp1, gp2) = if b_min > ta2 {
                (b_min - ta2, sa.b, pb_min)
            } else if ta1 > b_max {
                (ta1 - b_max, pb_max, sa.a)
            } else {
                continue;
            };
            if !(450.0..=3600.0).contains(&gap_w) {
                continue;
            }
            // Strict adjacency check (alpha.13.1): reject ANY pair if ANY other collinear segment
            // intrudes ANYWHERE inside the open gap interval (15 mm .. gap_w - 15 mm), NOT only at
            // the exact midpoint! Eliminates combinatorial multi-span false gaps across slatted/segmented walls.
            let g_ux = (gp2.x - gp1.x) / gap_w;
            let g_uy = (gp2.y - gp1.y) / gap_w;
            let bridged = segs.iter().any(|sc| {
                if sc.handle == sa.handle || sc.handle == sb.handle {
                    return false;
                }
                if (sa.ux * sc.uy - sa.uy * sc.ux).abs() > 0.02 {
                    return false;
                }
                let p_d = ((sc.a.x - gp1.x) * (-g_uy) + (sc.a.y - gp1.y) * g_ux).abs();
                if p_d > 5.0 {
                    return false;
                }
                let tc1 = (sc.a.x - gp1.x) * g_ux + (sc.a.y - gp1.y) * g_uy;
                let tc2 = (sc.b.x - gp1.x) * g_ux + (sc.b.y - gp1.y) * g_uy;
                let c_min = tc1.min(tc2);
                let c_max = tc1.max(tc2);
                c_min.max(15.0) < c_max.min(gap_w - 15.0)
            });
            if !bridged {
                face_breaks.push(CollinearBreak {
                    h1: sa.handle.clone(),
                    h2: sb.handle.clone(),
                    layer: sa.layer.clone(),
                    is_from_xref: sa.is_from_xref,
                    p1: gp1,
                    p2: gp2,
                    ux: sa.ux,
                    uy: sa.uy,
                    width_mm: gap_w,
                });
            }
        }
    }

    let mut used_break = vec![false; face_breaks.len()];
    let mut next_open_idx = extracted.openings.len() + 1;
    for i in 0..face_breaks.len() {
        if used_break[i] {
            continue;
        }
        let ba = &face_breaks[i];
        for j in (i + 1)..face_breaks.len() {
            if used_break[j] {
                continue;
            }
            let bb = &face_breaks[j];
            if (ba.ux * bb.uy - ba.uy * bb.ux).abs() > 0.02 {
                continue;
            }
            let wall_th = ((bb.p1.x - ba.p1.x) * (-ba.uy) + (bb.p1.y - ba.p1.y) * ba.ux).abs();
            if !(70.0..=360.0).contains(&wall_th) {
                continue;
            }
            if (ba.width_mm - bb.width_mm).abs() > 80.0 {
                continue;
            }
            // Check longitudinal alignment of the two breaks
            let t_b1 = (bb.p1.x - ba.p1.x) * ba.ux + (bb.p1.y - ba.p1.y) * ba.uy;
            let t_b2 = (bb.p2.x - ba.p1.x) * ba.ux + (bb.p2.y - ba.p1.y) * ba.uy;
            let ov = (t_b1.max(t_b2).min(ba.width_mm) - t_b1.min(t_b2).max(0.0)).max(0.0);
            if ov < 0.80 * ba.width_mm.min(bb.width_mm) {
                continue;
            }

            let ctr = Point3D::xy(
                0.25 * (ba.p1.x + ba.p2.x + bb.p1.x + bb.p2.x),
                0.25 * (ba.p1.y + ba.p2.y + bb.p1.y + bb.p2.y),
            );
            let obb_cand = BoundingBox3D::from_points(&[ba.p1, ba.p2, bb.p1, bb.p2]).unwrap_or(
                BoundingBox3D {
                    min: ctr,
                    max: ctr,
                },
            );
            // P0.3 False-gap rejection: if an existing physical Door/Window/GlazingPartition overlaps or sits
            // within 450 mm of this break span, record transparently in `rejected_false_gaps[]` instead of duplicating!
            let overlapping_op = extracted.openings.iter().find(|o| {
                !o.is_rough_candidate
                    && (distance_2d(o.center, ctr) <= 480.0
                        || point_to_bbox_dist_2d(ctr, &o.bounds) <= 420.0
                        || (o.bounds.min.x <= obb_cand.max.x + 250.0
                            && o.bounds.max.x >= obb_cand.min.x - 250.0
                            && o.bounds.min.y <= obb_cand.max.y + 250.0
                            && o.bounds.max.y >= obb_cand.min.y - 250.0))
            });
            if let Some(op) = overlapping_op {
                used_break[i] = true;
                used_break[j] = true;
                rejected_false_gaps.push(RejectedFalseGap {
                    gap_id: format!("FGAP-{:02}", rejected_false_gaps.len() + 1),
                    handles: vec![ba.h1.clone(), ba.h2.clone(), bb.h1.clone(), bb.h2.clone()],
                    center: ctr,
                    width_mm: (0.5 * (ba.width_mm + bb.width_mm) * 10.0).round() / 10.0,
                    reason: format!(
                        "Loại bỏ khoảng hở giả: trùng phạm vi cấu kiện cửa/vách kính hiện hữu {} (handle {})",
                        op.opening_id, op.provenance.handle
                    ),
                });
                break;
            }
            // Also reject if any interior solid wall segment spans across the middle third of the break!
            let crossed_by_solid = segs.iter().any(|sc| {
                if sc.handle == ba.h1 || sc.handle == ba.h2 || sc.handle == bb.h1 || sc.handle == bb.h2 {
                    return false;
                }
                if sc.len < wall_th * 1.4 {
                    return false;
                }
                let smid = Point3D::xy(0.5 * (sc.a.x + sc.b.x), 0.5 * (sc.a.y + sc.b.y));
                let perp_d = ((smid.x - ctr.x) * (-ba.uy) + (smid.y - ctr.y) * ba.ux).abs();
                let along_d = ((smid.x - ctr.x) * ba.ux + (smid.y - ctr.y) * ba.uy).abs();
                perp_d <= wall_th * 0.75 && along_d <= 0.35 * ba.width_mm
            });
            if crossed_by_solid {
                used_break[i] = true;
                used_break[j] = true;
                rejected_false_gaps.push(RejectedFalseGap {
                    gap_id: format!("FGAP-{:02}", rejected_false_gaps.len() + 1),
                    handles: vec![ba.h1.clone(), ba.h2.clone(), bb.h1.clone(), bb.h2.clone()],
                    center: ctr,
                    width_mm: (0.5 * (ba.width_mm + bb.width_mm) * 10.0).round() / 10.0,
                    reason: "Loại bỏ khoảng hở giả: có đoạn tường đặc nằm chắn giữa khoảng đứt".into(),
                });
                break;
            }

            // Alpha.13.1 Generic Louver / Stair-Tread Array Exclusion:
            // Reject if >= 2 interior perpendicular louver slats or stair treads cross across this gap
            // (strictly inside the break interval, excluding the 2 end jambs), OR if the break falls
            // inside an already-recognized staircase flight bounds!
            let in_staircase_bounds = extracted.fixtures.iter().any(|f| {
                f.category == crate::model::FixtureCategory::Staircase
                    && ctr.x >= f.bounds.min.x - 150.0
                    && ctr.x <= f.bounds.max.x + 150.0
                    && ctr.y >= f.bounds.min.y - 150.0
                    && ctr.y <= f.bounds.max.y + 150.0
            });
            let inner_cross_bars = segs
                .iter()
                .filter(|sc| {
                    if sc.handle == ba.h1 || sc.handle == ba.h2 || sc.handle == bb.h1 || sc.handle == bb.h2 {
                        return false;
                    }
                    let dot = (sc.ux * ba.ux + sc.uy * ba.uy).abs();
                    if dot > 0.12 {
                        return false;
                    }
                    let smid = Point3D::xy(0.5 * (sc.a.x + sc.b.x), 0.5 * (sc.a.y + sc.b.y));
                    let perp_d = ((smid.x - ctr.x) * (-ba.uy) + (smid.y - ctr.y) * ba.ux).abs();
                    let along_d = ((smid.x - ctr.x) * ba.ux + (smid.y - ctr.y) * ba.uy).abs();
                    perp_d <= wall_th * 1.1 + sc.len * 0.5
                        && along_d <= 0.5 * ba.width_mm - 45.0
                })
                .count();
            if in_staircase_bounds || inner_cross_bars >= 2 {
                used_break[i] = true;
                used_break[j] = true;
                rejected_false_gaps.push(RejectedFalseGap {
                    gap_id: format!("FGAP-{:02}", rejected_false_gaps.len() + 1),
                    handles: vec![ba.h1.clone(), ba.h2.clone(), bb.h1.clone(), bb.h2.clone()],
                    center: ctr,
                    width_mm: (0.5 * (ba.width_mm + bb.width_mm) * 10.0).round() / 10.0,
                    reason: if in_staircase_bounds {
                        "Loại bỏ khoảng hở giả: nằm trong phạm vi bậc cầu thang".into()
                    } else {
                        format!(
                            "Loại bỏ khoảng hở giả: có {inner_cross_bars} thanh nan lam / bậc thang cắt ngang bên trong khoảng đứt"
                        )
                    },
                });
                break;
            }

            // Check for perpendicular jamb caps closing the ends of the paired break
            let jamb_handles: Vec<String> = segs
                .iter()
                .filter(|sj| {
                    let dot = (sj.ux * ba.ux + sj.uy * ba.uy).abs();
                    if dot > 0.08 || (sj.len - wall_th).abs() > 25.0 {
                        return false;
                    }
                    let smid = Point3D::xy(0.5 * (sj.a.x + sj.b.x), 0.5 * (sj.a.y + sj.b.y));
                    let d_end1 = distance_2d(
                        smid,
                        Point3D::xy(0.5 * (ba.p1.x + bb.p1.x), 0.5 * (ba.p1.y + bb.p1.y)),
                    );
                    let d_end2 = distance_2d(
                        smid,
                        Point3D::xy(0.5 * (ba.p2.x + bb.p2.x), 0.5 * (ba.p2.y + bb.p2.y)),
                    );
                    d_end1 <= 35.0 || d_end2 <= 35.0
                })
                .map(|sj| sj.handle.clone())
                .collect();

            // Require jamb caps (or dedicated wall layer) so random exterior room gaps don't hallucinate openings!
            let ba_lu = ba.layer.to_uppercase();
            let bb_lu = bb.layer.to_uppercase();
            let is_non_cut_visible_or_pergola = |lu: &str| {
                lu.contains("NTHAY")
                    || lu.contains("NETTHAY")
                    || lu.contains("NET THAY")
                    || lu.contains("CHITIET")
                    || lu.contains("PERGOLA")
                    || lu.contains("LAM")
                    || lu.contains("LOUVER")
                    || lu.contains("CAY")
                    || lu.contains("TREE")
                    || lu.contains("LAND")
            };
            if is_non_cut_visible_or_pergola(&ba_lu) || is_non_cut_visible_or_pergola(&bb_lu) {
                used_break[i] = true;
                used_break[j] = true;
                rejected_false_gaps.push(RejectedFalseGap {
                    gap_id: format!("FGAP-{:02}", rejected_false_gaps.len() + 1),
                    handles: vec![ba.h1.clone(), ba.h2.clone(), bb.h1.clone(), bb.h2.clone()],
                    center: ctr,
                    width_mm: (0.5 * (ba.width_mm + bb.width_mm) * 10.0).round() / 10.0,
                    reason: format!(
                        "Loại bỏ khoảng mở giả tại pergola / nét thấy / chi tiết trên layer '{}' (không phải tường xây cắt)",
                        ba.layer
                    ),
                });
                break;
            }

            // P0.5 #2: Reject false openings inside/bordering planter/greenery hatches (`HATCH-TREE`)
            // or greenery fixtures (`GreeneryOrCourt`) not adjoining any enclosed interior room!
            let in_greenery_planter = extracted.greenery_bounds.iter().any(|gb| {
                ctr.x >= gb.min.x - 550.0
                    && ctr.x <= gb.max.x + 550.0
                    && ctr.y >= gb.min.y - 550.0
                    && ctr.y <= gb.max.y + 550.0
            }) || extracted.fixtures.iter().any(|f| {
                f.category == crate::model::FixtureCategory::GreeneryOrCourt
                    && ctr.x >= f.bounds.min.x - 650.0
                    && ctr.x <= f.bounds.max.x + 650.0
                    && ctr.y >= f.bounds.min.y - 650.0
                    && ctr.y <= f.bounds.max.y + 650.0
            });
            if in_greenery_planter {
                let probe_n = Point3D::xy(ctr.x - ba.uy * (wall_th + 220.0), ctr.y + ba.ux * (wall_th + 220.0));
                let probe_s = Point3D::xy(ctr.x + ba.uy * (wall_th + 220.0), ctr.y - ba.ux * (wall_th + 220.0));
                let touches_interior_room = spaces.iter().any(|sp| {
                    sp.space_category == SpaceCategory::Room
                        && (point_in_polygon_2d(probe_n, &sp.boundary_polygon)
                            || point_in_polygon_2d(probe_s, &sp.boundary_polygon))
                });
                if !touches_interior_room {
                    used_break[i] = true;
                    used_break[j] = true;
                    rejected_false_gaps.push(RejectedFalseGap {
                        gap_id: format!("FGAP-{:02}", rejected_false_gaps.len() + 1),
                        handles: vec![ba.h1.clone(), ba.h2.clone(), bb.h1.clone(), bb.h2.clone()],
                        center: ctr,
                        width_mm: (0.5 * (ba.width_mm + bb.width_mm) * 10.0).round() / 10.0,
                        reason: "Loại bỏ khoảng mở giả tại bồn cây / tiểu cảnh (HATCH-TREE) không tiếp giáp phòng kín".into(),
                    });
                    break;
                }
            }

            let wall_layer_hint = ba_lu.contains("TUONG")
                || ba_lu.contains("WALL")
                || ba_lu.contains("VACH");
            if jamb_handles.len() < 2 && !wall_layer_hint {
                continue;
            }

            used_break[i] = true;
            used_break[j] = true;

            let mut ev_codes = vec!["paired_break".to_string()];
            if !jamb_handles.is_empty() {
                ev_codes.push("jambs".to_string());
            }
            let obb = BoundingBox3D::from_points(&[ba.p1, ba.p2, bb.p1, bb.p2]).unwrap_or(
                BoundingBox3D {
                    min: ctr,
                    max: ctr,
                },
            );
            let width_mm = (0.5 * (ba.width_mm + bb.width_mm) * 10.0).round() / 10.0;
            let depth_mm = (wall_th * 10.0).round() / 10.0;
            let c1 = Point3D::xy(0.5 * (ba.p1.x + bb.p1.x), 0.5 * (ba.p1.y + bb.p1.y));
            let c2 = Point3D::xy(0.5 * (ba.p2.x + bb.p2.x), 0.5 * (ba.p2.y + bb.p2.y));

            virtual_face_closures.push((ba.p1, ba.p2));
            virtual_face_closures.push((bb.p1, bb.p2));

            let mut ev_list = vec![format!(
                "Khoảng đứt đôi đồng trục rộng {:.1} mm dọc theo vách dày {:.1} mm (handles {}, {} / {}, {})",
                width_mm, depth_mm, ba.h1, ba.h2, bb.h1, bb.h2
            )];
            if !jamb_handles.is_empty() {
                ev_list.push(format!(
                    "Có {} nét bịt đầu tường (jambs: {})",
                    jamb_handles.len(),
                    jamb_handles.join(", ")
                ));
            }

            extracted.openings.push(RecognizedOpening {
                opening_id: format!("OP-{next_open_idx:02}"),
                stable_target_id: None,
                opening_kind: OpeningKind::UnclassifiedOpening,
                opening_role: "rough_opening_candidate".into(),
                center: ctr,
                bounds: obb,
                width_mm,
                depth_mm: 0.0,
                door_metrics: DoorMetrics {
                    opening_width_mm: Some((width_mm * 10.0).round() / 10.0),
                    rough_opening_width_mm: Some((width_mm * 10.0).round() / 10.0),
                    clear_width_mm: None,
                    leaf_width_mm: None,
                    frame_width_mm: None,
                    frame_depth_mm: None,
                    host_wall_thickness_mm: if (60.0..=360.0).contains(&depth_mm) {
                        Some((depth_mm * 10.0).round() / 10.0)
                    } else {
                        None
                    },
                    block_bbox_width_mm: (width_mm * 10.0).round() / 10.0,
                    block_bbox_depth_mm: (depth_mm * 10.0).round() / 10.0,
                    swing_envelope_mm: None,
                    metric_basis: "rough_paired_wall_break: opening_width from masonry break, frame_depth=unknown (host_wall_thickness recorded separately)".into(),
                },
                door_assembly: None,
                measurement_kind: MeasurementKind::DirectMeasurement,
                closure_line: Some((c1, c2)),
                adjacent_space_ids: vec![],
                block_name: None,
                attributes: BTreeMap::new(),
                project_mark: None,
                mark_source_handle: None,
                mark_status: "unknown_width_only".into(),
                evidence_codes: ev_codes,
                is_rough_candidate: true,
                evidence: ev_list,
                provenance: ProvenanceRef {
                    handle: jamb_handles
                        .first()
                        .cloned()
                        .unwrap_or_else(|| ba.h1.clone()),
                    source_entity_handle: None,
                    block_name: None,
                    block_instance_path: vec![],
                    layer: ba.layer.clone(),
                    is_from_xref: ba.is_from_xref,
                },
                confidence: 0.62,
                uncertainties: vec![
                    "Thiếu cánh cửa, cung mở ARC và ký hiệu cửa: chưa biết là ô chờ cửa đi hay lối thông không cửa; chưa đủ căn cứ gán mã cửa (như D1) hoặc chiều cao."
                        .into(),
                ],
            });
            next_open_idx += 1;
            break;
        }
    }

    // 3. Detect unclassified isolated single strokes (both endpoints free, not paired into any wall/column/opening/fixture)
    let mut wall_handles: HashSet<String> = HashSet::new();
    for w in &extracted.walls {
        wall_handles.insert(w.provenance.handle.clone());
        for sr in &w.source_segment_refs {
            wall_handles.insert(sr.handle.clone());
        }
    }
    for c in &extracted.columns {
        wall_handles.insert(c.provenance.handle.clone());
    }
    for o in &extracted.openings {
        wall_handles.insert(o.provenance.handle.clone());
    }
    for f in &extracted.fixtures {
        wall_handles.insert(f.provenance.handle.clone());
    }

    let mut unclassified_strokes: Vec<UnclassifiedStroke> = Vec::new();
    for e in top_entities {
        if !matches!(e.entity_type, EntityKind::Line) || wall_handles.contains(&e.handle) {
            continue;
        }
        let lu = e.layer.to_uppercase();
        if lu.starts_with("KTS_REVIEW")
            || lu.starts_with("KTS_COMPLETED")
            || lu.contains("DIM")
            || lu.contains("KICH")
            || lu.contains("TRUC")
            || lu.contains("GRID")
            || lu.contains("TEXT")
            || lu.contains("GHICHU")
            || lu.contains("HATCH")
            || lu.contains("KHUNG")
        {
            continue;
        }
        if let Some(win) = opts.scope_window {
            if e.bounds.is_some_and(|b| !b.intersects_2d(&win)) {
                continue;
            }
        }
        let EntityGeometry::Line { start, end } = &e.geometry else {
            continue;
        };
        let len = distance_2d(*start, *end);
        if len < 300.0 {
            continue;
        }
        let connected_start = segs
            .iter()
            .any(|s| s.handle != e.handle && (distance_2d(s.a, *start) <= 15.0 || distance_2d(s.b, *start) <= 15.0));
        let connected_end = segs
            .iter()
            .any(|s| s.handle != e.handle && (distance_2d(s.a, *end) <= 15.0 || distance_2d(s.b, *end) <= 15.0));
        if connected_start || connected_end {
            continue;
        }
        // Check if it has a close parallel partner (70..360 mm) forming a double-line wall
        let dx = (end.x - start.x) / len;
        let dy = (end.y - start.y) / len;
        let has_parallel_partner = segs.iter().any(|s| {
            if s.handle == e.handle || (dx * s.uy - dy * s.ux).abs() > 0.03 {
                return false;
            }
            let pd = ((s.a.x - start.x) * (-dy) + (s.a.y - start.y) * dx).abs();
            (70.0..=360.0).contains(&pd) && s.len >= 0.5 * len
        });
        if has_parallel_partner {
            continue;
        }

        // Measure clearances to nearby wall segments
        let mut clearances: Vec<f64> = segs
            .iter()
            .filter(|s| s.handle != e.handle)
            .filter_map(|s| {
                // Perpendicular or endpoint distance
                let is_par = (dx * s.uy - dy * s.ux).abs() <= 0.03;
                if is_par {
                    let pd = ((s.a.x - start.x) * (-dy) + (s.a.y - start.y) * dx).abs();
                    if pd <= 2500.0 {
                        return Some((pd * 10.0).round() / 10.0);
                    }
                }
                let dmin = distance_2d(*start, s.a)
                    .min(distance_2d(*start, s.b))
                    .min(distance_2d(*end, s.a))
                    .min(distance_2d(*end, s.b));
                if dmin <= 2000.0 {
                    Some((dmin * 10.0).round() / 10.0)
                } else {
                    None
                }
            })
            .collect();
        clearances.sort_by(|a, b| a.total_cmp(b));
        clearances.dedup_by(|a, b| (*a - *b).abs() < 1.0);
        clearances.truncate(4);

        unclassified_strokes.push(UnclassifiedStroke {
            stroke_id: format!("STRK-{:02}", unclassified_strokes.len() + 1),
            handle: e.handle.clone(),
            layer: e.layer.clone(),
            start: *start,
            end: *end,
            length_mm: (len * 10.0).round() / 10.0,
            nearest_wall_clearances_mm: clearances,
            status: "unknown".into(),
            competing_interpretations: vec![
                "Mép đồ nội thất / tủ / bàn hoặc đường gióng phụ (không chia phòng)".into(),
                "Nét phác đơn tim/mặt vách ngăn hoặc khoang tủ âm đang vẽ dở (thiếu bề dày & góc nối)"
                    .into(),
            ],
        });
    }

    // Remove fake 1D raster-grid holes produced by zero-thickness unclassified single strokes
    // (a 1D LINE has 0.0000 m² area, not a 25mm-thick raster slot!), then re-snap exact wall faces!
    if !unclassified_strokes.is_empty() {
        for sp in spaces.iter_mut() {
            if !sp.boundary_holes.is_empty() {
                let before_len = sp.boundary_holes.len();
                sp.boundary_holes.retain(|hole| {
                    let Some(hbb) = BoundingBox3D::from_points(hole) else {
                        return true;
                    };
                    let hw = hbb.max.x - hbb.min.x;
                    let hh = hbb.max.y - hbb.min.y;
                    let thin_dim = hw.min(hh);
                    if thin_dim > 60.0 {
                        return true;
                    }
                    let hctr = bbox_center(&hbb);
                    !unclassified_strokes.iter().any(|st| {
                        let sctr = Point3D::xy(
                            0.5 * (st.start.x + st.end.x),
                            0.5 * (st.start.y + st.end.y),
                        );
                        distance_2d(hctr, sctr) <= 60.0
                    })
                });
                if sp.boundary_holes.len() != before_len {
                    let (outer_a, perim) = shoelace_area_and_perim(&sp.boundary_polygon);
                    let holes_a: f64 = sp
                        .boundary_holes
                        .iter()
                        .map(|h| shoelace_area_and_perim(h).0)
                        .sum();
                    let net = (outer_a - holes_a).max(0.0);
                    sp.polygon_area_m2 = (net * 10_000.0).round() / 10_000.0;
                    sp.area_m2 = (net * 100.0).round() / 100.0;
                    sp.perimeter_m = (perim * 100.0).round() / 100.0;
                }
            }
        }
        let raw_pairs: Vec<(Point3D, Point3D)> = segs.iter().map(|s| (s.a, s.b)).collect();
        snap_space_polygons_to_exact_wall_faces(spaces, &raw_pairs);
    } else {
        let raw_pairs: Vec<(Point3D, Point3D)> = segs.iter().map(|s| (s.a, s.b)).collect();
        snap_space_polygons_to_exact_wall_faces(spaces, &raw_pairs);
    }

    // 4. Compute mutually exclusive virtual closure scenarios when rough paired-break openings exist!
    let mut virtual_scenarios: Vec<VirtualClosureScenario> = Vec::new();
    if !virtual_face_closures.is_empty() {
        // Remove isolated unclassified single strokes from virtual room-enclosure barriers so
        // floating single strokes inside a room don't slice virtual room areas unexpectedly.
        let isolated_set: HashSet<(i64, i64, i64, i64)> = unclassified_strokes
            .iter()
            .flat_map(|st| {
                let k1 = (
                    st.start.x.round() as i64,
                    st.start.y.round() as i64,
                    st.end.x.round() as i64,
                    st.end.y.round() as i64,
                );
                let k2 = (k1.2, k1.3, k1.0, k1.1);
                [k1, k2]
            })
            .collect();

        // Scenario 1: Virtual closure along BOTH wall faces of each rough paired break
        let mut closed_elems = extracted.clone();
        closed_elems.wall_segments.retain(|&(a, b)| {
            !isolated_set.contains(&(
                a.x.round() as i64,
                a.y.round() as i64,
                b.x.round() as i64,
                b.y.round() as i64,
            ))
        });
        for &seg in &virtual_face_closures {
            closed_elems.wall_segments.push(seg);
        }
        let mut closed_opts = opts.clone();
        closed_opts.subdivide_open_plan_by_columns = false;
        let mut closed_spaces = extract_and_infer_spaces(&mut closed_elems, &closed_opts);
        let mut closed_raw_pairs: Vec<(Point3D, Point3D)> = segs.iter().map(|s| (s.a, s.b)).collect();
        closed_raw_pairs.extend_from_slice(&virtual_face_closures);
        snap_space_polygons_to_exact_wall_faces(&mut closed_spaces, &closed_raw_pairs);

        if !closed_spaces.is_empty() {
            let zones1: Vec<VirtualScenarioZone> = closed_spaces
                .iter()
                .enumerate()
                .map(|(idx, s)| VirtualScenarioZone {
                    zone_id: format!("VZONE-{}", idx + 1),
                    area_m2: s.area_m2,
                    perimeter_m: s.perimeter_m,
                    boundary_polygon: s.boundary_polygon.clone(),
                })
                .collect();
            let tot1 = (zones1.iter().map(|z| z.area_m2).sum::<f64>() * 100.0).round() / 100.0;
            virtual_scenarios.push(VirtualClosureScenario {
                scenario_id: "virtual_face_closure".into(),
                description: "Khép ảo theo hai mặt vách tại ô mở chưa xác nhận (giả định lắp cửa ngăn thành các phòng riêng, không tính phần ngưỡng cửa; nét đơn lẻ không chia phòng)".into(),
                virtual_closures_applied: virtual_face_closures.clone(),
                zones: zones1,
                total_conditional_area_m2: tot1,
                approved_for_boq: false,
                mutually_exclusive: true,
            });
        }

        // Scenario 2: Open portal / continuous space through threshold
        if !spaces.is_empty() {
            let zones2: Vec<VirtualScenarioZone> = spaces
                .iter()
                .enumerate()
                .map(|(idx, s)| VirtualScenarioZone {
                    zone_id: format!("CONTINUOUS-{}", idx + 1),
                    area_m2: s.area_m2,
                    perimeter_m: s.perimeter_m,
                    boundary_polygon: s.boundary_polygon.clone(),
                })
                .collect();
            let tot2 = (zones2.iter().map(|z| z.area_m2).sum::<f64>() * 100.0).round() / 100.0;
            virtual_scenarios.push(VirtualClosureScenario {
                scenario_id: "open_portal_continuous".into(),
                description: "Giữ thông nhau qua lối mở không cửa (tính cả phần ngưỡng giữa hai mặt vách) — loại trừ lẫn nhau với kịch bản khép ảo, KHÔNG cộng hai kịch bản".into(),
                virtual_closures_applied: vec![],
                zones: zones2,
                total_conditional_area_m2: tot2,
                approved_for_boq: false,
                mutually_exclusive: true,
            });
        }
    }

    (
        micro_gaps,
        unclassified_strokes,
        virtual_scenarios,
        rejected_false_gaps,
    )
}

pub fn point_to_bbox_dist_2d(p: Point3D, b: &BoundingBox3D) -> f64 {
    let dx = if p.x < b.min.x {
        b.min.x - p.x
    } else if p.x > b.max.x {
        p.x - b.max.x
    } else {
        0.0
    };
    let dy = if p.y < b.min.y {
        b.min.y - p.y
    } else if p.y > b.max.y {
        p.y - b.max.y
    } else {
        0.0
    };
    (dx * dx + dy * dy).sqrt()
}

pub fn point_in_polygon_2d(p: Point3D, poly: &[Point3D]) -> bool {
    if poly.len() < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let pi = poly[i];
        let pj = poly[j];
        let intersects = ((pi.y > p.y) != (pj.y > p.y))
            && (p.x < (pj.x - pi.x) * (p.y - pi.y) / (pj.y - pi.y + 1e-12) + pi.x);
        if intersects {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// True ONLY when all 4 corners and center of `bb` lie strictly inside `sp.boundary_polygon`
/// and outside every interior hole in `sp.boundary_holes` (P0.4 room-scope containment check!).
pub fn rect_inside_space_polygon(bb: BoundingBox3D, sp: &RecognizedSpace) -> bool {
    if sp.boundary_polygon.len() < 3 {
        return false;
    }
    let pts = [
        Point3D::xy(bb.min.x, bb.min.y),
        Point3D::xy(bb.max.x, bb.min.y),
        Point3D::xy(bb.max.x, bb.max.y),
        Point3D::xy(bb.min.x, bb.max.y),
        bbox_center(&bb),
    ];
    for p in pts {
        if !point_in_polygon_2d(p, &sp.boundary_polygon) {
            return false;
        }
        if sp.boundary_holes.iter().any(|h| point_in_polygon_2d(p, h)) {
            return false;
        }
    }
    true
}

/// Compute a reliable point strictly inside `sp.boundary_polygon` (outside holes) to serve as
/// the arrowhead target of an `MLeader` when the room is too small/crowded to fit a `DBText` inside.
pub fn interior_point_of_space(sp: &RecognizedSpace) -> Point3D {
    let ctr = bbox_center(&sp.bounds);
    if point_in_polygon_2d(ctr, &sp.boundary_polygon)
        && !sp.boundary_holes.iter().any(|h| point_in_polygon_2d(ctr, h))
    {
        return ctr;
    }
    // Sample a 7x7 interior grid across `sp.bounds` and pick the interior point closest to centroid
    let mut best: Option<(Point3D, f64)> = None;
    for ix in 1..=7 {
        for iy in 1..=7 {
            let fx = ix as f64 / 8.0;
            let fy = iy as f64 / 8.0;
            let p = Point3D::xy(
                sp.bounds.min.x + (sp.bounds.max.x - sp.bounds.min.x) * fx,
                sp.bounds.min.y + (sp.bounds.max.y - sp.bounds.min.y) * fy,
            );
            if point_in_polygon_2d(p, &sp.boundary_polygon)
                && !sp.boundary_holes.iter().any(|h| point_in_polygon_2d(p, h))
            {
                let d = distance_2d(p, ctr);
                if best.is_none_or(|(_, bd)| d < bd) {
                    best = Some((p, d));
                }
            }
        }
    }
    best.map(|x| x.0).unwrap_or(ctr)
}

/// Return multiple interior anchor points strictly inside `sp.boundary_polygon` (outside holes)
/// — centroid plus near-top/bottom/left/right interior candidates — so `MLeader` path planning can
/// exit cleanly across the shortest unobstructed side of a compact room without slashing across DIM/TEXT!
pub fn candidate_interior_points_of_space(sp: &RecognizedSpace) -> Vec<Point3D> {
    let mut out = Vec::new();
    let ctr = interior_point_of_space(sp);
    out.push(ctr);
    let w = sp.bounds.max.x - sp.bounds.min.x;
    let h = sp.bounds.max.y - sp.bounds.min.y;
    for (fx, fy) in [
        (0.5, 0.80),
        (0.5, 0.20),
        (0.20, 0.5),
        (0.80, 0.5),
        (0.25, 0.75),
        (0.75, 0.75),
        (0.25, 0.25),
        (0.75, 0.25),
    ] {
        let p = Point3D::xy(sp.bounds.min.x + w * fx, sp.bounds.min.y + h * fy);
        if point_in_polygon_2d(p, &sp.boundary_polygon)
            && !sp.boundary_holes.iter().any(|h| point_in_polygon_2d(p, h))
            && out.iter().all(|q| distance_2d(*q, p) > 120.0)
        {
            out.push(p);
        }
    }
    out
}

fn classify_label_semantic_family(text: &str) -> &'static str {
    let norm = normalize_vn_door_or_cad_token(text).to_uppercase();
    let padded = format!(" {} ", norm.replace([',', '.', '-', '/', '(', ')'], " "));
    let has_any = |needles: &[&str]| needles.iter().any(|n| padded.contains(n));

    if has_any(&[
        " WC", "WC ", "VỆ SINH", "VE SINH", "TOILET", "PHÒNG TẮM", "PHONG TAM", " BATH ", "LAVABO",
    ]) || norm.starts_with("WC")
    {
        return "wc_bath";
    }
    if has_any(&[
        "THÔNG TẦNG",
        "THONG TANG",
        "GIẾNG TRỜI",
        "GIENG TROI",
        "KHOẢNG TRỐNG",
        "KHOANG TRONG",
        "Ô THÔNG",
        "MÁI KÍNH",
        "MAI KINH",
        "Ô LẤY SÁNG",
        "HỐ THANG",
    ]) {
        return "void_skylight_glass";
    }
    if has_any(&[
        "BAN CÔNG",
        "BAN CONG",
        "LÔ GIA",
        "LOGIA",
        "SÂN THƯỢNG",
        "SAN THUONG",
        "SÂN PHƠI",
        "SAN PHOI",
        "SÂN VƯỜN",
        "VƯỜN KHÔ",
        "VUON KHO",
    ]) {
        return "balcony_exterior";
    }
    if has_any(&[
        "PHÒNG NGỦ",
        "PHONG NGU",
        "P NGỦ",
        "P NGU",
        " NGỦ ",
        " NGU ",
        "BEDROOM",
        "MASTER",
    ]) {
        return "bedroom";
    }
    if has_any(&["BẾP", " BEP ", "KITCHEN"]) {
        return "kitchen";
    }
    if has_any(&["PHÒNG THỜ", "PHONG THO", "P THỜ", "P THO", " THỜ "]) {
        return "worship";
    }
    if has_any(&["CẦU THANG", "CAU THANG", "Ô THANG", "O THANG", "SẢNH THANG", "SANH THANG"]) {
        return "stair_circulation";
    }
    if has_any(&["PHÒNG KHÁCH", "PHONG KHACH", "P KHÁCH", "P KHACH", "SINH HOẠT", "LIVING"]) {
        return "living_dining";
    }
    if has_any(&["KHO ", " KHO", "GIẶT", "ỦI ĐỒ", "GARA", "GARAGE"]) {
        return "storage_utility";
    }
    "other"
}

fn space_category_slug(cat: SpaceCategory) -> &'static str {
    match cat {
        SpaceCategory::Room => "room",
        SpaceCategory::FunctionalZone => "functional_zone",
        SpaceCategory::BalconyTerrace => "balcony_terrace",
        SpaceCategory::StairVoid => "stair_void",
        SpaceCategory::Void => "void",
        SpaceCategory::SkylightVoid => "skylight_void",
        SpaceCategory::OpenVoid => "open_void",
        SpaceCategory::GlassRoof => "glass_roof",
        SpaceCategory::BuiltInFixture => "built_in_fixture",
        SpaceCategory::MergedNeedsReview => "merged_needs_review",
    }
}

/// P0.1 Semantic Compatibility Guard for `room_label`:
/// Verifies consistency between approved label text, target space category, detected function,
/// existing DWG text, contained physical fixtures, and target polygon validity.
/// Blocks errors such as labeling a void/glass-roof (`SP-01` `thong_tang` / `khoang_trong`) as `"WC PHÒNG NGỦ"`.
pub fn check_space_label_semantic_compatibility(
    sp: &RecognizedSpace,
    fixtures: &[RecognizedFixture],
    label_text: &str,
) -> SemanticCompatibilityReport {
    let label_fam = classify_label_semantic_family(label_text);
    let cat_slug = space_category_slug(sp.space_category).to_string();
    let contained: Vec<&RecognizedFixture> = fixtures
        .iter()
        .filter(|f| sp.contained_fixture_ids.contains(&f.fixture_id))
        .collect();
    let fx_names: Vec<String> = contained
        .iter()
        .map(|f| format!("{:?}", f.category))
        .collect();

    let has_sanitary = contained.iter().any(|f| {
        matches!(
            f.category,
            FixtureCategory::Toilet
                | FixtureCategory::Lavabo
                | FixtureCategory::SanitarySet
                | FixtureCategory::ShowerOrBathtub
        )
    });
    let has_bed = contained
        .iter()
        .any(|f| matches!(f.category, FixtureCategory::Bed));
    let has_kitchen = contained.iter().any(|f| {
        matches!(
            f.category,
            FixtureCategory::Cooktop
                | FixtureCategory::KitchenSink
                | FixtureCategory::KitchenCounter
        )
    });
    let has_stair = contained
        .iter()
        .any(|f| matches!(f.category, FixtureCategory::Staircase | FixtureCategory::Elevator));

    let make_res = |compatible: bool, severity: &str, reason: String| SemanticCompatibilityReport {
        target_id: sp.space_id.clone(),
        target_kind: "room_label".into(),
        approved_text: label_text.to_string(),
        detected_category: cat_slug.clone(),
        detected_function_code: sp.proposed_function_code.clone(),
        existing_name: sp.existing_name.clone(),
        contained_fixtures: fx_names.clone(),
        compatible,
        severity: severity.into(),
        reason,
    };

    // 1. Polygon validity check
    if sp.boundary_polygon.len() < 3 || sp.area_m2 < 0.3 {
        return make_res(
            false,
            "error",
            format!(
                "{} có polygon không hợp lệ ({} đỉnh, {:.2} m²) — từ chối ghi nhãn '{}'.",
                sp.space_id,
                sp.boundary_polygon.len(),
                sp.area_m2,
                label_text
            ),
        );
    }

    // 2. Merged conflict space MUST NOT receive a single room label until split!
    if sp.space_category == SpaceCategory::MergedNeedsReview
        || sp.proposed_function_code == "vung_gop_can_kiem_tra"
    {
        return make_res(
            false,
            "error",
            format!(
                "{} đang ở trạng thái vùng gộp/xung đột ({}) — phải tách ranh trước khi gắn nhãn đơn '{}'.",
                sp.space_id,
                sp.conflict_evidences.join(" vs "),
                label_text
            ),
        );
    }

    // 3. Non-habitable voids, skylights, glass roofs & stair voids CANNOT receive habitable/wet room labels!
    let is_void_or_roof = matches!(
        sp.space_category,
        SpaceCategory::Void
            | SpaceCategory::SkylightVoid
            | SpaceCategory::OpenVoid
            | SpaceCategory::GlassRoof
            | SpaceCategory::StairVoid
    ) || matches!(
        sp.proposed_function_code.as_str(),
        "thong_tang" | "gieng_troi" | "khoang_trong" | "mai_kinh" | "o_thang"
    );
    if is_void_or_roof
        && matches!(
            label_fam,
            "wc_bath" | "bedroom" | "living_dining" | "kitchen" | "worship"
        )
    {
        return make_res(
            false,
            "error",
            format!(
                "KHÔNG TƯƠNG THÍCH NGỮ NGHĨA: {} được nhận diện là '{}' (category={}, existing={:?}, fixtures={:?}) — KHÔNG được gắn nhãn phòng ở/WC '{}'.",
                sp.space_id,
                sp.proposed_function_code,
                cat_slug,
                sp.existing_name,
                fx_names,
                label_text
            ),
        );
    }

    // 4. Balconies / terraces cannot be labeled WC, Bedroom, Kitchen, or Worship
    if (sp.space_category == SpaceCategory::BalconyTerrace
        || sp.proposed_function_code == "ban_cong")
        && matches!(label_fam, "wc_bath" | "bedroom" | "kitchen" | "worship")
    {
        return make_res(
            false,
            "error",
            format!(
                "KHÔNG TƯƠNG THÍCH NGỮ NGHĨA: {} là ban công/lô gia (category={}) — không tương thích với nhãn '{}'.",
                sp.space_id, cat_slug, label_text
            ),
        );
    }

    // 5. Cross-check against existing DWG text if present
    if let Some(ex) = sp.existing_name.as_deref() {
        let ex_fam = classify_label_semantic_family(ex);
        if ex_fam != "other" && label_fam != "other" && ex_fam != label_fam {
            return make_res(
                false,
                "error",
                format!(
                    "KHÔNG TƯƠNG THÍCH NGỮ NGHĨA: {} đã có nhãn DWG '{}' (nhóm {}) mâu thuẫn với nhãn yêu cầu '{}' (nhóm {}).",
                    sp.space_id, ex, ex_fam, label_text, label_fam
                ),
            );
        }
    }

    // 6. Cross-check against physical fixtures & strong detected function
    let func = sp.proposed_function_code.as_str();
    match label_fam {
        "wc_bath" => {
            if has_bed || has_kitchen || has_stair || matches!(func, "phong_ngu" | "phong_khach" | "bep" | "bep_an" | "o_thang") {
                return make_res(
                    false,
                    "error",
                    format!(
                        "KHÔNG TƯƠNG THÍCH VẬT DỤNG: {} có công năng '{}' và vật dụng {:?} (không phải WC) — từ chối nhãn '{}'.",
                        sp.space_id, func, fx_names, label_text
                    ),
                );
            }
            if !has_sanitary && func != "wc" && func != "phong_tam" && sp.area_m2 > 12.0 {
                return make_res(
                    false,
                    "error",
                    format!(
                        "KHÔNG TƯƠNG THÍCH: {} rộng {:.2} m² và có 0 thiết bị vệ sinh — không phù hợp gắn nhãn WC '{}'.",
                        sp.space_id, sp.area_m2, label_text
                    ),
                );
            }
        }
        "bedroom" => {
            if has_sanitary || has_stair || matches!(func, "wc" | "phong_tam" | "o_thang" | "bep") {
                return make_res(
                    false,
                    "error",
                    format!(
                        "KHÔNG TƯƠNG THÍCH VẬT DỤNG: {} có công năng '{}' và vật dụng {:?} — từ chối nhãn phòng ngủ '{}'.",
                        sp.space_id, func, fx_names, label_text
                    ),
                );
            }
        }
        "kitchen" => {
            if has_sanitary || has_bed || matches!(func, "wc" | "phong_tam" | "phong_ngu") {
                return make_res(
                    false,
                    "error",
                    format!(
                        "KHÔNG TƯƠNG THÍCH VẬT DỤNG: {} có công năng '{}' và vật dụng {:?} — từ chối nhãn bếp '{}'.",
                        sp.space_id, func, fx_names, label_text
                    ),
                );
            }
        }
        "void_skylight_glass" => {
            if has_sanitary || has_bed || has_kitchen || matches!(func, "wc" | "phong_ngu" | "bep" | "phong_khach") {
                return make_res(
                    false,
                    "error",
                    format!(
                        "KHÔNG TƯƠNG THÍCH: {} là phòng chức năng '{}' có nội thất {:?} — không phải thông tầng/khoảng trống '{}'.",
                        sp.space_id, func, fx_names, label_text
                    ),
                );
            }
        }
        _ => {}
    }

    make_res(
        true,
        "ok",
        format!(
            "Tương thích ngữ nghĩa: {} (category={}, func={}, area={:.2} m², fixtures={:?}) khớp nhãn '{}'.",
            sp.space_id, cat_slug, sp.proposed_function_code, sp.area_m2, fx_names, label_text
        ),
    )
}

/// P0.1 Semantic Compatibility Guard for `door_mark`:
/// Verifies that the approved mark is a valid door/window/glazing code compatible with the target opening role.
pub fn check_door_mark_semantic_compatibility(
    op: &RecognizedOpening,
    mark_text: &str,
) -> SemanticCompatibilityReport {
    let parsed = parse_door_or_glazing_mark(mark_text, "0");
    let make_res = |compatible: bool, severity: &str, reason: String| SemanticCompatibilityReport {
        target_id: op.opening_id.clone(),
        target_kind: "door_mark".into(),
        approved_text: mark_text.to_string(),
        detected_category: op.opening_role.clone(),
        detected_function_code: format!("{:?}", op.opening_kind),
        existing_name: op.project_mark.clone(),
        contained_fixtures: vec![],
        compatible,
        severity: severity.into(),
        reason,
    };
    let Some((canon, fam)) = parsed else {
        return make_res(
            false,
            "error",
            format!(
                "KHÔNG TƯƠNG THÍCH MÃ CỬA: '{}' không phải mã cửa/vách kính hợp lệ cho {}.",
                mark_text, op.opening_id
            ),
        );
    };
    if fam == "glazing_partition" && matches!(op.opening_kind, OpeningKind::SingleSwingDoor | OpeningKind::DoubleSwingDoor) {
        return make_res(
            false,
            "error",
            format!(
                "KHÔNG TƯƠNG THÍCH LOẠI CỬA: {} là cửa đi mở quay ({:?}) — không gắn mã vách kính '{}'.",
                op.opening_id, op.opening_kind, canon
            ),
        );
    }
    if fam == "window" && matches!(op.opening_kind, OpeningKind::SingleSwingDoor | OpeningKind::DoubleSwingDoor) {
        return make_res(
            false,
            "error",
            format!(
                "KHÔNG TƯƠNG THÍCH LOẠI CỬA: {} là cửa đi mở quay ({:?}) — không gắn mã cửa sổ '{}'.",
                op.opening_id, op.opening_kind, canon
            ),
        );
    }
    make_res(
        true,
        "ok",
        format!(
            "Tương thích mã cửa: {} ({:?}, role={}) khớp mã '{}' (nhóm {}).",
            op.opening_id, op.opening_kind, op.opening_role, canon, fam
        ),
    )
}

/// P0.1 Semantic Compatibility Guard for `floor_level_note`:
/// Verifies that the approved text is a valid architectural floor elevation note AND target is not an open void/skylight.
pub fn check_floor_level_semantic_compatibility(
    sp: &RecognizedSpace,
    level_text: &str,
) -> SemanticCompatibilityReport {
    let cat_slug = space_category_slug(sp.space_category).to_string();
    let make_res = |compatible: bool, severity: &str, reason: String| SemanticCompatibilityReport {
        target_id: sp.space_id.clone(),
        target_kind: "floor_level_note".into(),
        approved_text: level_text.to_string(),
        detected_category: cat_slug.clone(),
        detected_function_code: sp.proposed_function_code.clone(),
        existing_name: sp.existing_name.clone(),
        contained_fixtures: vec![],
        compatible,
        severity: severity.into(),
        reason,
    };
    if parse_floor_level_line(level_text).is_none() {
        return make_res(
            false,
            "error",
            format!(
                "KHÔNG TƯƠNG THÍCH CỐT SÀN: '{}' không đúng định dạng cao độ kiến trúc (±0.000 / NT +3.700 / KC +2.950).",
                level_text
            ),
        );
    }
    if matches!(
        sp.space_category,
        SpaceCategory::Void | SpaceCategory::SkylightVoid | SpaceCategory::OpenVoid
    ) || matches!(sp.proposed_function_code.as_str(), "thong_tang" | "gieng_troi" | "khoang_trong")
    {
        return make_res(
            false,
            "error",
            format!(
                "KHÔNG TƯƠNG THÍCH CỐT SÀN: {} là khoảng trống/thông tầng ({}) không có sàn — từ chối ghi cốt sàn '{}'.",
                sp.space_id, sp.proposed_function_code, level_text
            ),
        );
    }
    make_res(
        true,
        "ok",
        format!(
            "Tương thích cốt sàn: {} (category={}) hợp lệ với ghi chú '{}'.",
            sp.space_id, cat_slug, level_text
        ),
    )
}

/// L02: Extract door/window/glazing marks (`D` vs `Đ`, `VK`, `WS`, `CĐ`, `CS`, `CL`, `S`),
/// pair them to openings within scope, and reconcile against repeated widths & any schedule `AcDbTable`.
pub fn extract_and_reconcile_door_tags(
    top_entities: &[CadEntity],
    expanded_entities: &[CadEntity],
    openings: &mut [RecognizedOpening],
    opts: &RecognitionOptions,
) -> (Vec<RecognizedDoorTag>, DoorScheduleReconciliation) {
    let mut raw_tags: Vec<(String, String, Point3D, String, String)> = Vec::new();

    if !opts.blind_mode {
        // 1. Check attributes directly attached to recognized opening BlockReferences
        for op in openings.iter() {
            for val in op.attributes.values() {
                if let Some((mark, fam)) = parse_door_or_glazing_mark(val, &op.provenance.layer) {
                    raw_tags.push((
                        mark,
                        fam,
                        op.center,
                        op.provenance.handle.clone(),
                        op.provenance.layer.clone(),
                    ));
                }
            }
        }

        // 2. Scan top-level & expanded Text, MText, Leader, MLeader, and tag-callout BlockReference attributes
        for src in [top_entities, expanded_entities] {
            for e in src {
                if let Some(win) = opts.scope_window {
                    if let Some(bb) = e.bounds {
                        if !bb.intersects_2d(&win) {
                            continue;
                        }
                    }
                }
                match &e.geometry {
                    EntityGeometry::Text {
                        content,
                        plain_text,
                        position,
                        ..
                    } => {
                        let txt = plain_text.as_deref().unwrap_or(content.as_str());
                        let pos = e.bounds.as_ref().map(bbox_center).unwrap_or(*position);
                        if let Some((mark, fam)) = parse_door_or_glazing_mark(txt, &e.layer) {
                            raw_tags.push((mark, fam, pos, e.handle.clone(), e.layer.clone()));
                        }
                    }
                    EntityGeometry::Leader {
                        annotation_text: Some(txt),
                        plain_text,
                        vertices,
                    } => {
                        let s = plain_text.as_deref().unwrap_or(txt.as_str());
                        if let Some(&tip) = vertices.first() {
                            if let Some((mark, fam)) = parse_door_or_glazing_mark(s, &e.layer) {
                                raw_tags.push((mark, fam, tip, e.handle.clone(), e.layer.clone()));
                            }
                        }
                    }
                    EntityGeometry::MLeader {
                        text,
                        plain_text,
                        text_position,
                        leader_lines,
                    } => {
                        let s = plain_text.as_deref().unwrap_or(text.as_str());
                        let tip = leader_lines
                            .first()
                            .and_then(|l| l.first().copied())
                            .or(*text_position)
                            .or_else(|| e.bounds.as_ref().map(bbox_center));
                        if let Some(pt) = tip {
                            if let Some((mark, fam)) = parse_door_or_glazing_mark(s, &e.layer) {
                                raw_tags.push((mark, fam, pt, e.handle.clone(), e.layer.clone()));
                            }
                        }
                    }
                    EntityGeometry::BlockReference {
                        insertion,
                        attributes,
                        ..
                    } => {
                        let pos = e.bounds.as_ref().map(bbox_center).unwrap_or(*insertion);
                        for val in attributes.values() {
                            if let Some((mark, fam)) = parse_door_or_glazing_mark(val, &e.layer) {
                                raw_tags.push((mark, fam, pos, e.handle.clone(), e.layer.clone()));
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    // Deduplicate identical marks at nearly the same location (`<= 90 mm` between top & expanded reads)
    let mut dedup_tags: Vec<RecognizedDoorTag> = Vec::new();
    for (mark, fam, pos, handle, layer) in raw_tags {
        if dedup_tags
            .iter()
            .any(|t| t.raw_mark == mark && distance_2d(t.position, pos) <= 90.0)
        {
            continue;
        }
        dedup_tags.push(RecognizedDoorTag {
            tag_id: format!("DTAG-{:02}", dedup_tags.len() + 1),
            raw_mark: mark,
            tag_family: fam,
            position: pos,
            source_handle: handle,
            layer,
            matched_opening_id: None,
            distance_to_opening_mm: None,
            status: "orphan".into(),
        });
    }

    // Match each extracted tag to its nearest compatible opening within 1900 mm
    let mut marks_per_opening: HashMap<usize, Vec<usize>> = HashMap::new();
    for (ti, tag) in dedup_tags.iter_mut().enumerate() {
        let mut best: Option<(usize, f64)> = None;
        for (oi, op) in openings.iter().enumerate() {
            if op.is_rough_candidate {
                continue;
            }
            let d = point_to_bbox_dist_2d(tag.position, &op.bounds);
            let max_reach = (op.width_mm * 0.85).clamp(1100.0, 2100.0);
            if d > max_reach {
                continue;
            }
            let fam_penalty = match (tag.tag_family.as_str(), op.opening_kind) {
                ("window", OpeningKind::Window) => 0.0,
                ("glazing_partition", OpeningKind::GlazingPartition) => 0.0,
                ("door", OpeningKind::SingleSwingDoor | OpeningKind::DoubleSwingDoor | OpeningKind::SlidingOrFoldingDoor) => 0.0,
                _ => 220.0,
            };
            let score = d + fam_penalty;
            if best.is_none_or(|(_, bs)| score < bs) {
                best = Some((oi, score));
            }
        }
        if let Some((oi, _)) = best {
            let d = (point_to_bbox_dist_2d(tag.position, &openings[oi].bounds) * 10.0).round() / 10.0;
            tag.matched_opening_id = Some(openings[oi].opening_id.clone());
            tag.distance_to_opening_mm = Some(d);
            tag.status = "matched".into();
            marks_per_opening.entry(oi).or_default().push(ti);
        }
    }

    // Detect per-opening conflicting tags (2+ distinct marks assigned to the same opening)
    let mut conflicting_marks_set: BTreeSet<String> = BTreeSet::new();
    for (oi, op) in openings.iter_mut().enumerate() {
        if op.is_rough_candidate {
            if op.mark_status.is_empty() {
                op.mark_status = "unknown_width_only".into();
            }
            continue;
        }
        if let Some(t_indices) = marks_per_opening.get(&oi) {
            let distinct: BTreeSet<String> = t_indices
                .iter()
                .map(|&ti| dedup_tags[ti].raw_mark.clone())
                .collect();
            if distinct.len() == 1 {
                let first_ti = t_indices[0];
                op.project_mark = Some(dedup_tags[first_ti].raw_mark.clone());
                op.mark_source_handle = Some(dedup_tags[first_ti].source_handle.clone());
                op.mark_status = "matched".into();
                if !op.evidence_codes.contains(&"direct_mark".to_string()) {
                    op.evidence_codes.push("direct_mark".into());
                }
            } else {
                // Pick nearest for reference, flag conflict!
                let nearest_ti = *t_indices
                    .iter()
                    .min_by(|&&a, &&b| {
                        dedup_tags[a]
                            .distance_to_opening_mm
                            .unwrap_or(9999.0)
                            .total_cmp(&dedup_tags[b].distance_to_opening_mm.unwrap_or(9999.0))
                    })
                    .unwrap();
                let joined = distinct.into_iter().collect::<Vec<_>>().join(" vs ");
                conflicting_marks_set.insert(format!("{}: {}", op.opening_id, joined));
                for &ti in t_indices {
                    dedup_tags[ti].status = "duplicate_conflict".into();
                }
                op.project_mark = Some(dedup_tags[nearest_ti].raw_mark.clone());
                op.mark_source_handle = Some(dedup_tags[nearest_ti].source_handle.clone());
                op.mark_status = "conflict".into();
            }
        } else {
            op.mark_status = "missing".into();
        }
    }

    // Detect cross-instance width conflicts (same project_mark assigned to openings differing by > 120 mm)
    let mut widths_by_mark: BTreeMap<String, Vec<(String, f64)>> = BTreeMap::new();
    for op in openings.iter() {
        if let Some(m) = &op.project_mark {
            widths_by_mark
                .entry(m.clone())
                .or_default()
                .push((op.opening_id.clone(), op.width_mm));
        }
    }
    for (mark, list) in &widths_by_mark {
        if list.len() >= 2 {
            let min_w = list.iter().map(|x| x.1).fold(f64::INFINITY, f64::min);
            let max_w = list.iter().map(|x| x.1).fold(0.0_f64, f64::max);
            if max_w - min_w > 120.0 {
                conflicting_marks_set.insert(format!(
                    "{mark}: bề rộng không đồng nhất ({min_w:.0} mm vs {max_w:.0} mm)"
                ));
                for op in openings.iter_mut() {
                    if op.project_mark.as_deref() == Some(mark.as_str()) {
                        op.mark_status = "conflict".into();
                    }
                }
            }
        }
    }

    // Check any existing AcDbTable door schedules in the drawing (when !blind_mode)
    let mut schedule_table_handles = Vec::new();
    let mut schedule_marks: BTreeSet<String> = BTreeSet::new();
    if !opts.blind_mode {
        for e in top_entities {
            if let EntityGeometry::Table { cells, .. } = &e.geometry {
                let flat = cells
                    .iter()
                    .take(3)
                    .flatten()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .to_uppercase();
                if flat.contains("CỬA") || flat.contains("CUA") || flat.contains("DOOR") {
                    schedule_table_handles.push(e.handle.clone());
                    for row in cells.iter().skip(1) {
                        for cell in row.iter().take(2) {
                            if let Some((m, _)) = parse_door_or_glazing_mark(cell, "0") {
                                schedule_marks.insert(m);
                            }
                        }
                    }
                }
            }
        }
    }

    let plan_marks: BTreeSet<String> = openings
        .iter()
        .filter_map(|o| o.project_mark.clone())
        .collect();
    let schedule_matched_marks: Vec<String> =
        plan_marks.intersection(&schedule_marks).cloned().collect();
    let schedule_missing_on_plan: Vec<String> =
        schedule_marks.difference(&plan_marks).cloned().collect();
    let plan_unlisted_in_schedule: Vec<String> = if !schedule_marks.is_empty() {
        plan_marks.difference(&schedule_marks).cloned().collect()
    } else {
        vec![]
    };

    if !schedule_matched_marks.is_empty() {
        for op in openings.iter_mut() {
            if op
                .project_mark
                .as_ref()
                .is_some_and(|m| schedule_matched_marks.contains(m))
                && !op.evidence_codes.contains(&"schedule_match".to_string())
            {
                op.evidence_codes.push("schedule_match".into());
            }
        }
    }

    let recon = DoorScheduleReconciliation {
        total_openings: openings.len(),
        rough_candidate_openings: openings.iter().filter(|o| o.is_rough_candidate).count(),
        tagged_openings: openings
            .iter()
            .filter(|o| o.project_mark.is_some())
            .count(),
        missing_mark_opening_ids: openings
            .iter()
            .filter(|o| !o.is_rough_candidate && o.project_mark.is_none())
            .map(|o| o.opening_id.clone())
            .collect(),
        orphan_tag_ids: dedup_tags
            .iter()
            .filter(|t| t.status == "orphan")
            .map(|t| format!("{} ({})", t.tag_id, t.raw_mark))
            .collect(),
        conflicting_marks: conflicting_marks_set.into_iter().collect(),
        schedule_table_found: !schedule_table_handles.is_empty(),
        schedule_table_handles,
        schedule_matched_marks,
        schedule_missing_on_plan,
        plan_unlisted_in_schedule,
    };

    (dedup_tags, recon)
}

/// L03: Build explicit room label & function contradiction audit summary.
pub fn build_room_label_audit(spaces: &[RecognizedSpace]) -> RoomLabelAuditSummary {
    let mut summary = RoomLabelAuditSummary {
        total_spaces: spaces.len(),
        ..Default::default()
    };
    for sp in spaces {
        if sp.space_category == SpaceCategory::MergedNeedsReview
            || !sp.conflict_evidences.is_empty()
        {
            summary.merged_or_conflicting_ids.push(sp.space_id.clone());
        } else if sp.proposed_function_code == "chua_xac_dinh" {
            summary.undetermined_space_ids.push(sp.space_id.clone());
        } else if sp.existing_name.is_some() {
            summary.labeled_and_consistent_ids.push(sp.space_id.clone());
        } else {
            summary.inferred_without_label_ids.push(sp.space_id.clone());
        }
    }
    summary
}

/// L04: Extract explicit floor level annotations (`±0.000`, `+3.700`, `NT ±0.000`, `KC +2.950`),
/// link them to spaces, flag conflicts, and strictly guarantee `entity_z_used_as_floor_level == false`.
pub fn extract_and_audit_floor_levels(
    top_entities: &[CadEntity],
    expanded_entities: &[CadEntity],
    spaces: &mut [RecognizedSpace],
    opts: &RecognitionOptions,
) -> (Vec<RecognizedFloorLevel>, FloorLevelAuditSummary) {
    let mut raw_levels: Vec<(String, f64, String, Point3D, String, String)> = Vec::new();

    if !opts.blind_mode {
        for src in [top_entities, expanded_entities] {
            for e in src {
                if let Some(win) = opts.scope_window {
                    if let Some(bb) = e.bounds {
                        if !bb.intersects_2d(&win) {
                            continue;
                        }
                    }
                }
                let mut check_txt = |txt: &str, pos: Point3D| {
                    for line in txt.lines() {
                        if let Some((matched_raw, elev_m, surf)) = parse_floor_level_line(line) {
                            raw_levels.push((
                                matched_raw,
                                elev_m,
                                surf,
                                pos,
                                e.handle.clone(),
                                e.layer.clone(),
                            ));
                        }
                    }
                };
                match &e.geometry {
                    EntityGeometry::Text {
                        content,
                        plain_text,
                        position,
                        ..
                    } => {
                        let s = plain_text.as_deref().unwrap_or(content.as_str());
                        let pos = e.bounds.as_ref().map(bbox_center).unwrap_or(*position);
                        check_txt(s, pos);
                    }
                    EntityGeometry::Leader {
                        annotation_text: Some(txt),
                        plain_text,
                        vertices,
                    } => {
                        let s = plain_text.as_deref().unwrap_or(txt.as_str());
                        if let Some(&tip) = vertices.first() {
                            check_txt(s, tip);
                        }
                    }
                    EntityGeometry::MLeader {
                        text,
                        plain_text,
                        text_position,
                        leader_lines,
                    } => {
                        let s = plain_text.as_deref().unwrap_or(text.as_str());
                        if let Some(pt) = leader_lines
                            .first()
                            .and_then(|l| l.first().copied())
                            .or(*text_position)
                            .or_else(|| e.bounds.as_ref().map(bbox_center))
                        {
                            check_txt(s, pt);
                        }
                    }
                    EntityGeometry::BlockReference {
                        insertion,
                        attributes,
                        ..
                    } => {
                        let pos = e.bounds.as_ref().map(bbox_center).unwrap_or(*insertion);
                        for val in attributes.values() {
                            check_txt(val, pos);
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    // Deduplicate overlapping reads (`<= 120 mm` with same elevation)
    let mut levels: Vec<RecognizedFloorLevel> = Vec::new();
    for (raw_text, elev_m, surf, pos, handle, layer) in raw_levels {
        if levels.iter().any(|l| {
            (l.elevation_m - elev_m).abs() < 1e-3 && distance_2d(l.position, pos) <= 120.0
        }) {
            continue;
        }
        // Match to containing space polygon (or nearest space within 300 mm for arrow tips near thresholds)
        let mut matched_idx: Option<usize> = spaces
            .iter()
            .position(|sp| point_in_polygon_2d(pos, &sp.boundary_polygon));
        if matched_idx.is_none() {
            matched_idx = spaces
                .iter()
                .enumerate()
                .filter_map(|(idx, sp)| {
                    let d = point_to_bbox_dist_2d(pos, &sp.bounds);
                    if d <= 250.0 {
                        Some((idx, d))
                    } else {
                        None
                    }
                })
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|x| x.0);
        }

        levels.push(RecognizedFloorLevel {
            level_id: format!("LVL-{:02}", levels.len() + 1),
            raw_text,
            elevation_m: (elev_m * 1000.0).round() / 1000.0,
            surface_kind: surf,
            position: pos,
            source_handle: handle,
            layer,
            matched_space_id: matched_idx.map(|i| spaces[i].space_id.clone()),
            conflict: false,
        });
    }

    // Link levels onto spaces & detect per-space conflicting elevations (same surface kind differing by > 2 mm)
    let mut by_space: HashMap<String, Vec<usize>> = HashMap::new();
    for (li, lv) in levels.iter().enumerate() {
        if let Some(sid) = &lv.matched_space_id {
            by_space.entry(sid.clone()).or_default().push(li);
        }
    }

    let mut audit = FloorLevelAuditSummary {
        entity_z_used_as_floor_level: false,
        level_annotations_found: levels.len(),
        ..Default::default()
    };

    for sp in spaces.iter_mut() {
        if let Some(l_indices) = by_space.get(&sp.space_id) {
            // Check if multiple distinct elevations exist for the same surface category inside one room
            let distinct_elevs: BTreeSet<i64> = l_indices
                .iter()
                .map(|&li| (levels[li].elevation_m * 1000.0).round() as i64)
                .collect();
            if distinct_elevs.len() == 1 {
                let first = &levels[l_indices[0]];
                sp.floor_level_m = Some(first.elevation_m);
                sp.floor_level_raw = Some(first.raw_text.clone());
                sp.floor_level_surface = Some(first.surface_kind.clone());
                sp.floor_level_status = "verified_note".into();
                audit.spaces_with_verified_level.push(sp.space_id.clone());
            } else {
                for &li in l_indices {
                    levels[li].conflict = true;
                }
                let joined = l_indices
                    .iter()
                    .map(|&li| levels[li].raw_text.clone())
                    .collect::<Vec<_>>()
                    .join(" vs ");
                sp.floor_level_raw = Some(joined);
                sp.floor_level_status = "conflict".into();
                audit
                    .spaces_with_conflicting_levels
                    .push(sp.space_id.clone());
            }
        } else {
            sp.floor_level_m = None;
            sp.floor_level_raw = None;
            sp.floor_level_surface = None;
            sp.floor_level_status = "unknown_missing_datum".into();
            audit.spaces_missing_level.push(sp.space_id.clone());
        }
    }

    (levels, audit)
}

/// Preview-first, idempotent completion planner producing collision-checked proposals
/// for review overlays (`KTS_REVIEW_*`) or approved architectural annotations.
pub fn build_idempotent_completion_proposals(
    report: &RecognitionReport,
    existing_entities: &[CadEntity],
    include_review_overlay: bool,
    approved_room_labels: &BTreeMap<String, String>,
    approved_door_marks: &BTreeMap<String, String>,
    approved_floor_levels: &BTreeMap<String, String>,
    text_height_mm: f64,
) -> (Vec<ProposedCompletionAction>, Vec<String>) {
    let mut actions: Vec<ProposedCompletionAction> = Vec::new();
    let mut skipped_existing: Vec<String> = Vec::new();
    let th = text_height_mm.max(90.0);

    // Conservative post-layout DBText bounding box around baseline-left anchor `pos`,
    // accounting for Vietnamese below-baseline descenders (`g, p, q, y, (, ), ệ, ộ`)
    // and stacked uppercase diacritics (`Ấ, Ề, Ổ, Ữ`) plus wide TTF/SHX glyph factors.
    let estimate_dbtext_bounds = |pos: Point3D, text: &str| -> BoundingBox3D {
        let chars = (text.chars().count().max(2)) as f64;
        let w = chars * th * 1.15 + th * 1.20;
        BoundingBox3D {
            min: Point3D::xy(pos.x - th * 0.25, pos.y - th * 0.50),
            max: Point3D::xy(pos.x + w, pos.y + th * 1.65),
        }
    };

    // Collect existing text/MText/MLeader/Line markers to enforce strict 1-to-1 idempotency on re-runs
    // even after `Scene::suggest` shifts labels away from their initial anchors or converts to MLeader!
    let mut existing_texts: Vec<(String, Point3D, String)> = Vec::new();
    let mut existing_review_lines: Vec<(Point3D, Point3D)> = Vec::new();
    for e in existing_entities {
        match &e.geometry {
            EntityGeometry::Text {
                content,
                plain_text,
                position,
                ..
            } => {
                let s = normalize_vn_door_or_cad_token(
                    plain_text.as_deref().unwrap_or(content.as_str()),
                )
                .trim()
                .to_uppercase();
                let pos = e.bounds.as_ref().map(bbox_center).unwrap_or(*position);
                existing_texts.push((s, pos, e.layer.to_uppercase()));
            }
            EntityGeometry::MLeader {
                text,
                plain_text,
                text_position,
                ..
            } => {
                let s = normalize_vn_door_or_cad_token(
                    plain_text.as_deref().unwrap_or(text.as_str()),
                )
                .trim()
                .to_uppercase();
                let pos = text_position
                    .or_else(|| e.bounds.as_ref().map(bbox_center))
                    .unwrap_or(Point3D::xy(0.0, 0.0));
                existing_texts.push((s, pos, e.layer.to_uppercase()));
            }
            EntityGeometry::Line { start, end }
                if e.layer.to_uppercase().starts_with("KTS_REVIEW") =>
            {
                existing_review_lines.push((*start, *end));
            }
            _ => {}
        }
    }

    let mut claimed_text_indices: HashSet<usize> = HashSet::new();
    fn claim_existing_review_marker(
        existing_texts: &[(String, Point3D, String)],
        claimed: &mut HashSet<usize>,
        marker_id: &str,
    ) -> bool {
        let mu = marker_id.trim().to_uppercase();
        if let Some((idx, _)) = existing_texts.iter().enumerate().find(|(i, (txt, _, lyr))| {
            !claimed.contains(i)
                && (lyr.starts_with("KTS_REVIEW") || txt.starts_with("CHK "))
                && txt.contains(&mu)
        }) {
            claimed.insert(idx);
            true
        } else {
            false
        }
    }
    fn claim_existing_completed_label(
        existing_texts: &[(String, Point3D, String)],
        claimed: &mut HashSet<usize>,
        needle: &str,
        pt: Point3D,
        max_radius: f64,
        expected_layer_prefix: &str,
    ) -> bool {
        let nu = normalize_vn_door_or_cad_token(needle).trim().to_uppercase();
        let best = existing_texts
            .iter()
            .enumerate()
            .filter(|(i, (txt, pos, lyr))| {
                if claimed.contains(i) {
                    return false;
                }
                let d = distance_2d(*pos, pt);
                if lyr.starts_with(expected_layer_prefix) || lyr.starts_with("KTS_COMPLETED") {
                    // `existing_entities` is already scoped strictly to `approved_zone`; match 1-to-1 nearest
                    // across the full zone so shifted margin callouts on wide floor plans never duplicate!
                    txt == &nu || txt.contains(&nu)
                } else {
                    txt.contains(&nu) && d <= max_radius
                }
            })
            .min_by(|(_, (_, p1, _)), (_, (_, p2, _))| {
                distance_2d(*p1, pt).total_cmp(&distance_2d(*p2, pt))
            })
            .map(|(i, _)| i);
        if let Some(idx) = best {
            claimed.insert(idx);
            true
        } else {
            false
        }
    }

    if include_review_overlay {
        // 1. Virtual closure overlay lines on `KTS_REVIEW_VIRTUAL_CLOSURE`
        for sc in &report.virtual_closure_scenarios {
            for (idx, &(p1, p2)) in sc.virtual_closures_applied.iter().enumerate() {
                let already = existing_review_lines.iter().any(|&(a, b)| {
                    (distance_2d(a, p1) <= 5.0 && distance_2d(b, p2) <= 5.0)
                        || (distance_2d(a, p2) <= 5.0 && distance_2d(b, p1) <= 5.0)
                });
                let tid = format!("{}:VC-{}", sc.scenario_id, idx + 1);
                if already {
                    skipped_existing.push(format!("{tid} (already present on KTS_REVIEW layer)"));
                    continue;
                }
                let mid = Point3D::xy(0.5 * (p1.x + p2.x), 0.5 * (p1.y + p2.y));
                let bb = BoundingBox3D::from_points(&[p1, p2]).unwrap_or(BoundingBox3D {
                    min: mid,
                    max: mid,
                });
                actions.push(ProposedCompletionAction {
                    action_id: format!("ACT-{:02}", actions.len() + 1),
                    kind: "virtual_closure_overlay".into(),
                    target_id: tid,
                    stable_target_id: None,
                    target_layer: "KTS_REVIEW_VIRTUAL_CLOSURE".into(),
                    text_or_summary: format!(
                        "LINE khép ảo ({:.1},{:.1})->({:.1},{:.1})",
                        p1.x, p1.y, p2.x, p2.y
                    ),
                    position: mid,
                    estimated_bounds: bb,
                    placement_mode: "overlay_line".into(),
                    inside_target_room: None,
                    arrow_point: None,
                    waypoints: vec![],
                    leader_path_audit: None,
                    placement_status: "planned".into(),
                    is_review_only_overlay: true,
                    requires_architect_approval: false,
                    source_handles: vec![],
                });
            }
        }

        // 2. Micro-gap & unclassified-stroke review callouts on `KTS_REVIEW_CHECK_MARKERS`
        for mg in &report.micro_gaps {
            let tag = format!("CHK {}: khe {:.3}mm", mg.gap_id, mg.gap_mm);
            let pos = Point3D::xy(
                0.5 * (mg.point_a.x + mg.point_b.x),
                0.5 * (mg.point_a.y + mg.point_b.y) + th * 2.2,
            );
            if claim_existing_review_marker(
                &existing_texts,
                &mut claimed_text_indices,
                &mg.gap_id,
            ) {
                skipped_existing.push(format!("{} (marker already exists)", mg.gap_id));
                continue;
            }
            let est_bb = estimate_dbtext_bounds(pos, &tag);
            actions.push(ProposedCompletionAction {
                action_id: format!("ACT-{:02}", actions.len() + 1),
                kind: "review_marker".into(),
                target_id: mg.gap_id.clone(),
                stable_target_id: None,
                target_layer: "KTS_REVIEW_CHECK_MARKERS".into(),
                text_or_summary: tag,
                position: pos,
                estimated_bounds: est_bb,
                placement_mode: "local_proximity".into(),
                inside_target_room: None,
                arrow_point: None,
                waypoints: vec![],
                leader_path_audit: None,
                placement_status: "planned".into(),
                is_review_only_overlay: true,
                requires_architect_approval: false,
                source_handles: vec![mg.handle_a.clone(), mg.handle_b.clone()],
            });
        }

        for st in &report.unclassified_strokes {
            let tag = format!("CHK {}: nét đơn {:.0}mm (chưa rõ)", st.stroke_id, st.length_mm);
            let pos = Point3D::xy(
                0.5 * (st.start.x + st.end.x) - th * 3.0,
                0.5 * (st.start.y + st.end.y) + th * 1.6,
            );
            if claim_existing_review_marker(
                &existing_texts,
                &mut claimed_text_indices,
                &st.stroke_id,
            ) {
                skipped_existing.push(format!("{} (marker already exists)", st.stroke_id));
                continue;
            }
            let est_bb = estimate_dbtext_bounds(pos, &tag);
            actions.push(ProposedCompletionAction {
                action_id: format!("ACT-{:02}", actions.len() + 1),
                kind: "review_marker".into(),
                target_id: st.stroke_id.clone(),
                stable_target_id: None,
                target_layer: "KTS_REVIEW_CHECK_MARKERS".into(),
                text_or_summary: tag,
                position: pos,
                estimated_bounds: est_bb,
                placement_mode: "local_proximity".into(),
                inside_target_room: None,
                arrow_point: None,
                waypoints: vec![],
                leader_path_audit: None,
                placement_status: "planned".into(),
                is_review_only_overlay: true,
                requires_architect_approval: false,
                source_handles: vec![st.handle.clone()],
            });
        }
    }

    // 3. Approved Room Labels (ONLY for spaces explicitly approved by architect or confirmed non-ambiguous)
    for sp in &report.spaces {
        if let Some(approved_lbl) = approved_room_labels.get(&sp.space_id) {
            let ctr = bbox_center(&sp.bounds);
            let claimed = claim_existing_completed_label(
                &existing_texts,
                &mut claimed_text_indices,
                approved_lbl,
                ctr,
                th * 15.0,
                "KTS_COMPLETED_ROOM",
            );
            if sp.existing_name.is_some() || claimed {
                skipped_existing.push(format!(
                    "{}: room label '{}' already present",
                    sp.space_id, approved_lbl
                ));
                continue;
            }
            let est_bb = estimate_dbtext_bounds(ctr, approved_lbl);
            let arrow_pt = interior_point_of_space(sp);
            actions.push(ProposedCompletionAction {
                action_id: format!("ACT-{:02}", actions.len() + 1),
                kind: "room_label".into(),
                target_id: sp.space_id.clone(),
                stable_target_id: sp.stable_target_id.clone(),
                target_layer: "KTS_COMPLETED_ROOM_LABELS".into(),
                text_or_summary: approved_lbl.clone(),
                position: ctr,
                estimated_bounds: est_bb,
                placement_mode: "inside_room_polygon".into(),
                inside_target_room: Some(rect_inside_space_polygon(est_bb, sp)),
                arrow_point: Some(arrow_pt),
                waypoints: vec![],
                leader_path_audit: None,
                placement_status: "needs_confirmation".into(),
                is_review_only_overlay: false,
                requires_architect_approval: true,
                source_handles: sp.source_handles.clone(),
            });
        }
    }

    // 4. Approved Door Marks (NEVER auto-assigns unapproved marks!)
    for op in &report.openings {
        if let Some(approved_mark) = approved_door_marks.get(&op.opening_id) {
            let claimed = claim_existing_completed_label(
                &existing_texts,
                &mut claimed_text_indices,
                approved_mark,
                op.center,
                th * 15.0,
                "KTS_COMPLETED_DOOR",
            );
            if op.project_mark.is_some() || claimed {
                skipped_existing.push(format!(
                    "{}: door mark '{}' already present",
                    op.opening_id, approved_mark
                ));
                continue;
            }
            let pos = Point3D::xy(op.center.x + th * 1.2, op.center.y + th * 1.2);
            let est_bb = estimate_dbtext_bounds(pos, approved_mark);
            actions.push(ProposedCompletionAction {
                action_id: format!("ACT-{:02}", actions.len() + 1),
                kind: "door_mark".into(),
                target_id: op.opening_id.clone(),
                stable_target_id: op.stable_target_id.clone(),
                target_layer: "KTS_COMPLETED_DOOR_TAGS".into(),
                text_or_summary: approved_mark.clone(),
                position: pos,
                estimated_bounds: est_bb,
                placement_mode: "local_proximity".into(),
                inside_target_room: None,
                arrow_point: Some(op.center),
                waypoints: vec![],
                leader_path_audit: None,
                placement_status: "needs_confirmation".into(),
                is_review_only_overlay: false,
                requires_architect_approval: true,
                source_handles: vec![op.provenance.handle.clone()],
            });
        }
    }

    // 5. Approved Floor Levels (NEVER invented from Entity.Z!)
    for sp in &report.spaces {
        if let Some(approved_lvl) = approved_floor_levels.get(&sp.space_id) {
            let c = bbox_center(&sp.bounds);
            let claimed = claim_existing_completed_label(
                &existing_texts,
                &mut claimed_text_indices,
                approved_lvl,
                c,
                th * 15.0,
                "KTS_COMPLETED_LEVEL",
            );
            if sp.floor_level_m.is_some() || claimed {
                skipped_existing.push(format!(
                    "{}: floor level '{}' already present",
                    sp.space_id, approved_lvl
                ));
                continue;
            }
            let pos = Point3D::xy(c.x, c.y - th * 1.8);
            let est_bb = estimate_dbtext_bounds(pos, approved_lvl);
            let arrow_pt = interior_point_of_space(sp);
            actions.push(ProposedCompletionAction {
                action_id: format!("ACT-{:02}", actions.len() + 1),
                kind: "floor_level_note".into(),
                target_id: sp.space_id.clone(),
                stable_target_id: sp.stable_target_id.clone(),
                target_layer: "KTS_COMPLETED_LEVELS".into(),
                text_or_summary: approved_lvl.clone(),
                position: pos,
                estimated_bounds: est_bb,
                placement_mode: "inside_room_polygon".into(),
                inside_target_room: Some(rect_inside_space_polygon(est_bb, sp)),
                arrow_point: Some(arrow_pt),
                waypoints: vec![],
                leader_path_audit: None,
                placement_status: "needs_confirmation".into(),
                is_review_only_overlay: false,
                requires_architect_approval: true,
                source_handles: sp.source_handles.clone(),
            });
        }
    }

    (actions, skipped_existing)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recognize_plan;
    use project_schema::{CadUnit, DrawingSpace};

    fn mk_line(handle: &str, x1: f64, y1: f64, x2: f64, y2: f64) -> CadEntity {
        let g = EntityGeometry::Line {
            start: Point3D::xy(x1, y1),
            end: Point3D::xy(x2, y2),
        };
        CadEntity {
            handle: handle.into(),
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
            bounds: geometry_core::compute_bounds(&g),
            geometry: g,
            source_entity_handle: None,
            parent_block_handle: None,
            parent_block_name: None,
            block_instance_path: vec![],
            block_name_path: vec![],
            block_depth: None,
            metadata: BTreeMap::new(),
        }
    }

    #[test]
    fn l01_rough_plan_detects_micro_gap_paired_opening_isolated_stroke_and_exact_virtual_areas() {
        let ents = vec![
            mk_line("2F", 0.0, 0.0, 6200.0, 0.0),
            mk_line("30", 0.0, 0.0, 0.0, 4200.0),
            mk_line("31", 6200.0, 0.0, 6200.0, 4200.0),
            mk_line("32", 0.0, 4200.0, 1800.0, 4200.0),
            mk_line("33", 1805.001, 4200.0, 6200.0, 4200.0),
            mk_line("34", 100.0, 100.0, 100.0, 4100.0),
            mk_line("35", 6100.0, 100.0, 6100.0, 4100.0),
            mk_line("36", 100.0, 100.0, 3100.0, 100.0),
            mk_line("37", 3200.0, 100.0, 6100.0, 100.0),
            mk_line("38", 100.0, 4100.0, 3100.0, 4100.0),
            mk_line("39", 3200.0, 4100.0, 6100.0, 4100.0),
            mk_line("3A", 3100.0, 100.0, 3100.0, 1500.0),
            mk_line("3B", 3200.0, 100.0, 3200.0, 1500.0),
            mk_line("3C", 3100.0, 1500.0, 3200.0, 1500.0),
            mk_line("3D", 3100.0, 2400.0, 3100.0, 4100.0),
            mk_line("3E", 3200.0, 2400.0, 3200.0, 4100.0),
            mk_line("3F", 3100.0, 2400.0, 3200.0, 2400.0),
            mk_line("40", 4200.0, 3400.0, 5500.0, 3400.0),
        ];
        let opts = RecognitionOptions {
            units: CadUnit::Millimeters,
            subdivide_open_plan_by_columns: false,
            ..Default::default()
        };
        let rep = recognize_plan(&ents, &ents, &opts, false, vec![]);

        // 1. 5.001 mm micro-gap detected with opposite continuous face 38
        assert_eq!(rep.micro_gaps.len(), 1);
        assert!((rep.micro_gaps[0].gap_mm - 5.001).abs() < 1e-3);
        assert_eq!(
            rep.micro_gaps[0].opposite_continuous_handle.as_deref(),
            Some("38")
        );

        // 2. 900 mm paired-break opening candidate detected WITHOUT inventing D1
        assert_eq!(rep.openings.len(), 1);
        assert!(rep.openings[0].is_rough_candidate);
        assert!((rep.openings[0].width_mm - 900.0).abs() < 1e-3);
        assert_eq!(rep.openings[0].project_mark, None);
        assert_eq!(rep.openings[0].mark_status, "unknown_width_only");

        // 3. 1300 mm isolated stroke detected as unknown
        assert_eq!(rep.unclassified_strokes.len(), 1);
        assert_eq!(rep.unclassified_strokes[0].handle, "40");
        assert!((rep.unclassified_strokes[0].length_mm - 1300.0).abs() < 1e-3);

        // 4. Continuous portal area snapped to exact 23.69 m² & virtual face closure gives exact 12.00 + 11.60 m²!
        assert_eq!(rep.spaces.len(), 1);
        assert!((rep.spaces[0].area_m2 - 23.69).abs() < 1e-2);
        assert_eq!(rep.spaces[0].proposed_function_code, "chua_xac_dinh");
        assert_eq!(rep.spaces[0].floor_level_m, None);
        assert_eq!(rep.spaces[0].floor_level_status, "unknown_missing_datum");

        assert_eq!(rep.virtual_closure_scenarios.len(), 2);
        let s_closed = &rep.virtual_closure_scenarios[0];
        let mut areas: Vec<f64> = s_closed.zones.iter().map(|z| z.area_m2).collect();
        areas.sort_by(|a, b| a.total_cmp(b));
        assert_eq!(areas, vec![11.60, 12.00]);
        assert!(!s_closed.approved_for_boq);
    }

    #[test]
    fn l02_preserves_d_vs_d_stroke_and_l04_distinguishes_ffl_ssl_and_rejects_entity_z() {
        assert_eq!(
            parse_door_or_glazing_mark("Ñ4", "GHI CHU"),
            Some(("Đ4".into(), "door".into()))
        );
        assert_eq!(
            parse_door_or_glazing_mark("D4", "GHI CHU"),
            Some(("D4".into(), "door".into()))
        );
        assert_ne!(
            parse_door_or_glazing_mark("Đ4", "0"),
            parse_door_or_glazing_mark("D4", "0")
        );
        assert_eq!(
            parse_door_or_glazing_mark("VK8", "0"),
            Some(("VK8".into(), "glazing_partition".into()))
        );
        assert_eq!(
            parse_door_or_glazing_mark("W4", "FP"),
            Some(("W4".into(), "window".into()))
        );
        assert_eq!(
            parse_door_or_glazing_mark("Dw", "FP"),
            Some(("Dw".into(), "door".into()))
        );
        assert_eq!(
            parse_door_or_glazing_mark("WvH", "FP"),
            Some(("WvH".into(), "window".into()))
        );
        assert_eq!(parse_door_or_glazing_mark("WC", "FP"), None);
        assert_eq!(parse_door_or_glazing_mark("01", "0"), None);
        assert_eq!(parse_door_or_glazing_mark("D1", "TRUC"), None);

        assert_eq!(
            parse_floor_level_line("NT ±0.000"),
            Some(("NT ±0.000".into(), 0.0, "finished_floor".into()))
        );
        assert_eq!(
            parse_floor_level_line("KC +2.950"),
            Some(("KC +2.950".into(), 2.95, "structural_slab".into()))
        );
        assert_eq!(
            parse_floor_level_line("+3.700"),
            Some(("+3.700".into(), 3.7, "unspecified_surface".into()))
        );
        assert_eq!(parse_floor_level_line("15500"), None);
        assert_eq!(parse_floor_level_line("TL 1/100"), None);
    }

    #[test]
    fn idempotent_completion_ignores_kts_review_overlay_in_recognition_and_skips_shifted_labels() {
        let mut ents = vec![
            mk_line("2F", 0.0, 0.0, 6200.0, 0.0),
            mk_line("30", 0.0, 0.0, 0.0, 4200.0),
            mk_line("31", 6200.0, 0.0, 6200.0, 4200.0),
            mk_line("32", 0.0, 4200.0, 1800.0, 4200.0),
            mk_line("33", 1805.001, 4200.0, 6200.0, 4200.0),
            mk_line("34", 100.0, 100.0, 100.0, 4100.0),
            mk_line("35", 6100.0, 100.0, 6100.0, 4100.0),
            mk_line("36", 100.0, 100.0, 3100.0, 100.0),
            mk_line("37", 3200.0, 100.0, 6100.0, 100.0),
            mk_line("38", 100.0, 4100.0, 3100.0, 4100.0),
            mk_line("39", 3200.0, 4100.0, 6100.0, 4100.0),
            mk_line("3A", 3100.0, 100.0, 3100.0, 1500.0),
            mk_line("3B", 3200.0, 100.0, 3200.0, 1500.0),
            mk_line("3C", 3100.0, 1500.0, 3200.0, 1500.0),
            mk_line("3D", 3100.0, 2400.0, 3100.0, 4100.0),
            mk_line("3E", 3200.0, 2400.0, 3200.0, 4100.0),
            mk_line("3F", 3100.0, 2400.0, 3200.0, 2400.0),
            mk_line("40", 4200.0, 3400.0, 5500.0, 3400.0),
        ];
        let opts = RecognitionOptions {
            units: CadUnit::Millimeters,
            subdivide_open_plan_by_columns: false,
            ..Default::default()
        };
        let rep1 = recognize_plan(&ents, &ents, &opts, false, vec![]);
        let (act1, _) = build_idempotent_completion_proposals(
            &rep1,
            &ents,
            true,
            &BTreeMap::new(),
            &BTreeMap::new(),
            &BTreeMap::new(),
            110.0,
        );
        assert_eq!(act1.len(), 4); // 2 virtual closure lines + MGAP-01 + STRK-01

        // Simulate writing virtual closure lines + shifted text markers (shifted 1800 mm away by Scene::suggest)
        let mut vc1 = mk_line("A1", 3100.0, 1500.0, 3100.0, 2400.0);
        vc1.layer = "KTS_REVIEW_VIRTUAL_CLOSURE".into();
        let mut vc2 = mk_line("A2", 3200.0, 1500.0, 3200.0, 2400.0);
        vc2.layer = "KTS_REVIEW_VIRTUAL_CLOSURE".into();
        let mk_txt = |h: &str, lyr: &str, x: f64, y: f64, txt: &str| -> CadEntity {
            let g = EntityGeometry::Text {
                content: txt.into(),
                plain_text: Some(txt.into()),
                position: Point3D::xy(x, y),
                height: 110.0,
                rotation_rad: 0.0,
                detected_encoding: None,
            };
            CadEntity {
                handle: h.into(),
                persistent_id: None,
                kts_object_id: None,
                entity_type: EntityKind::Text,
                layer: lyr.into(),
                color_index: None,
                linetype: None,
                lineweight: None,
                space: DrawingSpace::ModelSpace,
                is_from_xref: false,
                is_on_locked_layer: false,
                bounds: Some(BoundingBox3D {
                    min: Point3D::xy(x, y - 55.0),
                    max: Point3D::xy(x + 2200.0, y + 180.0),
                }),
                geometry: g,
                source_entity_handle: None,
                parent_block_handle: None,
                parent_block_name: None,
                block_instance_path: vec![],
                block_name_path: vec![],
                block_depth: None,
                metadata: BTreeMap::new(),
            }
        };
        ents.push(vc1);
        ents.push(vc2);
        ents.push(mk_txt(
            "A3",
            "KTS_REVIEW_CHECK_MARKERS",
            -450.0,
            4650.0,
            "CHK MGAP-01: khe 5.001mm",
        ));
        ents.push(mk_txt(
            "A4",
            "KTS_REVIEW_CHECK_MARKERS",
            3600.0,
            4650.0,
            "CHK STRK-01: nét đơn 1300mm (chưa rõ)",
        ));

        // Re-running recognize_plan MUST still report the 900 mm rough opening & 23.69 m² space (ignoring KTS_REVIEW*),
        // AND build_idempotent_completion_proposals MUST return 0 new actions!
        let rep2 = recognize_plan(&ents, &ents, &opts, false, vec![]);
        assert_eq!(rep2.openings.len(), 1);
        assert!((rep2.spaces[0].area_m2 - 23.69).abs() < 1e-2);

        let (act2, skipped2) = build_idempotent_completion_proposals(
            &rep2,
            &ents,
            true,
            &BTreeMap::new(),
            &BTreeMap::new(),
            &BTreeMap::new(),
            110.0,
        );
        assert!(act2.is_empty(), "expected 0 duplicate actions, got {act2:?}");
        assert_eq!(skipped2.len(), 4);
    }

    #[test]
    fn alpha13_1_louver_slat_screen_emits_zero_false_rough_openings_while_real_gap_preserved() {
        use crate::recognize_plan;
        use project_schema::DrawingSpace;

        let mk_line = |h: &str, lyr: &str, x1: f64, y1: f64, x2: f64, y2: f64| CadEntity {
            handle: h.into(),
            persistent_id: None,
            kts_object_id: None,
            entity_type: EntityKind::Line,
            layer: lyr.into(),
            color_index: None,
            linetype: None,
            lineweight: None,
            space: DrawingSpace::ModelSpace,
            is_from_xref: false,
            is_on_locked_layer: false,
            bounds: Some(BoundingBox3D {
                min: Point3D::xy(x1.min(x2), y1.min(y2)),
                max: Point3D::xy(x1.max(x2), y1.max(y2)),
            }),
            geometry: EntityGeometry::Line {
                start: Point3D::xy(x1, y1),
                end: Point3D::xy(x2, y2),
            },
            source_entity_handle: None,
            parent_block_handle: None,
            parent_block_name: None,
            block_instance_path: vec![],
            block_name_path: vec![],
            block_depth: None,
            metadata: BTreeMap::new(),
        };

        // 1) A 10-slat periodic double-face louver screen along X=[0, 100], Y=0..3000 (pitch 300 mm, slat 75 mm)
        //    Previously generated ~25 combinatorial false rough openings across non-adjacent slats!
        let mut ents: Vec<CadEntity> = Vec::new();
        for k in 0..10 {
            let y0 = (k as f64) * 300.0;
            let y1 = y0 + 75.0;
            ents.push(mk_line(&format!("SL_L{k}"), "A-WALL", 0.0, y0, 0.0, y1));
            ents.push(mk_line(&format!("SL_R{k}"), "A-WALL", 100.0, y0, 100.0, y1));
            ents.push(mk_line(&format!("SL_B{k}"), "A-WALL", 0.0, y0, 100.0, y0));
            ents.push(mk_line(&format!("SL_T{k}"), "A-WALL", 0.0, y1, 100.0, y1));
        }

        // 2) One genuine double-wall 910 mm rough door opening at X=5000..5100, Y=0..1500 & Y=2410..4000
        ents.push(mk_line("W_L1", "A-WALL", 5000.0, 0.0, 5000.0, 1500.0));
        ents.push(mk_line("W_R1", "A-WALL", 5100.0, 0.0, 5100.0, 1500.0));
        ents.push(mk_line("W_L2", "A-WALL", 5000.0, 2410.0, 5000.0, 4000.0));
        ents.push(mk_line("W_R2", "A-WALL", 5100.0, 2410.0, 5100.0, 4000.0));
        ents.push(mk_line("J_1", "A-WALL", 5000.0, 1500.0, 5100.0, 1500.0));
        ents.push(mk_line("J_2", "A-WALL", 5000.0, 2410.0, 5100.0, 2410.0));

        let opts = RecognitionOptions::default();
        let rep = recognize_plan(&ents, &ents, &opts, false, vec![]);
        let rough_ops: Vec<_> = rep
            .openings
            .iter()
            .filter(|o| o.is_rough_candidate)
            .collect();
        assert_eq!(
            rough_ops.len(),
            1,
            "Periodic 10-slat louver screen must yield 0 false gaps, preserving ONLY the real 910 mm gap; got: {rough_ops:?}"
        );
        assert!(
            (rough_ops[0].width_mm - 910.0).abs() < 2.0,
            "Expected real 910 mm opening, got {}",
            rough_ops[0].width_mm
        );
        assert!(
            (rough_ops[0].center.x - 5050.0).abs() < 20.0,
            "Expected opening on the real wall at X=5050, got {}",
            rough_ops[0].center.x
        );
    }

    #[test]
    fn v04_parse_door_mark_supports_sliding_and_glazing_bim_prefixes() {
        assert_eq!(parse_door_or_glazing_mark("SL1", "A-GLAZ"), Some(("SL1".into(), "door".into())));
        assert_eq!(parse_door_or_glazing_mark("SL-02", "A-DOOR"), Some(("SL-02".into(), "door".into())));
        assert_eq!(parse_door_or_glazing_mark("SD1", "A-DOOR"), Some(("SD1".into(), "door".into())));
        assert_eq!(parse_door_or_glazing_mark("GL1", "A-GLAZ"), Some(("GL1".into(), "glazing_partition".into())));
        assert_eq!(parse_door_or_glazing_mark("SP-01", "A-AREA-IDEN"), None);
    }
}
