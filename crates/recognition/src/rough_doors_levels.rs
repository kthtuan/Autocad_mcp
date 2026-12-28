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
pub fn parse_door_or_glazing_mark(raw: &str, layer: &str) -> Option<(String, String)> {
    let lu = layer.to_uppercase();
    if lu.contains("TRUC")
        || lu.contains("AXIS")
        || lu.contains("GRID")
        || lu.contains("KICH")
        || lu.contains("DIM")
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

    // Multi-letter prefixes: `CĐ`, `CD`, `CS`, `CL`, `VK`, `WS` + optional `-` + 1..3 digits + optional letter
    for (pfx, fam) in [
        ("CĐ", "door"),
        ("cđ", "door"),
        ("CD", "door"),
        ("CL", "door"),
        ("CS", "window"),
        ("WS", "window"),
        ("VK", "glazing_partition"),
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

/// Snap 25 mm rasterized orthogonal room polygon edges back onto exact parallel CAD wall-face coordinates
/// when within `<= 26.0 mm`, eliminating raster staircase perimeter inflation and area quantization loss!
pub fn snap_space_polygons_to_exact_wall_faces(
    spaces: &mut [RecognizedSpace],
    wall_segments: &[(Point3D, Point3D)],
) {
    // Collect axis-aligned wall-face lines: vertical `(x, y_min, y_max)` and horizontal `(y, x_min, x_max)`
    let mut v_walls: Vec<(f64, f64, f64)> = Vec::new();
    let mut h_walls: Vec<(f64, f64, f64)> = Vec::new();
    for &(a, b) in wall_segments {
        let dx = (b.x - a.x).abs();
        let dy = (b.y - a.y).abs();
        if dx <= 0.5 && dy >= 75.0 {
            v_walls.push((0.5 * (a.x + b.x), a.y.min(b.y), a.y.max(b.y)));
        } else if dy <= 0.5 && dx >= 75.0 {
            h_walls.push((0.5 * (a.y + b.y), a.x.min(b.x), a.x.max(b.x)));
        }
    }
    if v_walls.is_empty() && h_walls.is_empty() {
        return;
    }

    for sp in spaces.iter_mut() {
        if sp.boundary_polygon.len() < 4 {
            continue;
        }
        // Only snap purely orthogonal outer polygons (every edge axis-aligned)
        let n = sp.boundary_polygon.len();
        let is_ortho = (0..n).all(|i| {
            let p1 = sp.boundary_polygon[i];
            let p2 = sp.boundary_polygon[(i + 1) % n];
            (p1.x - p2.x).abs() <= 0.5 || (p1.y - p2.y).abs() <= 0.5
        });
        if !is_ortho {
            continue;
        }

        let mut poly = sp.boundary_polygon.clone();
        // Snap each axis-aligned edge to the nearest covering CAD wall face within 26 mm
        for i in 0..n {
            let j = (i + 1) % n;
            let p1 = poly[i];
            let p2 = poly[j];
            if (p1.x - p2.x).abs() <= 0.5 {
                let x0 = 0.5 * (p1.x + p2.x);
                let ymin = p1.y.min(p2.y);
                let ymax = p1.y.max(p2.y);
                let span = (ymax - ymin).max(1.0);
                // Sum coverage of collinear v_walls at each candidate x within 26 mm
                let going_up = p2.y > p1.y;
                let mut best_x: Option<(f64, f64)> = None;
                for &(wx, _wy1, _wy2) in &v_walls {
                    let dist = (wx - x0).abs();
                    if dist <= 55.0 {
                        let cov: f64 = v_walls
                            .iter()
                            .filter(|&&(wx2, _, _)| (wx2 - wx).abs() <= 0.5)
                            .map(|&(_, a, b)| (b.min(ymax) - a.max(ymin)).max(0.0))
                            .sum();
                        // Tie-break equidistant parallel wall faces toward the CCW interior side!
                        let eff_dist = dist + if (going_up && wx > x0) || (!going_up && wx < x0) { 2.0 } else { 0.0 };
                        if cov >= 0.45 * span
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
                    if dist <= 55.0 {
                        let cov: f64 = h_walls
                            .iter()
                            .filter(|&&(hy2, _, _)| (hy2 - hy).abs() <= 0.5)
                            .map(|&(_, a, b)| (b.min(xmax) - a.max(xmin)).max(0.0))
                            .sum();
                        let eff_dist = dist + if (going_right && hy < y0) || (!going_right && hy > y0) { 2.0 } else { 0.0 };
                        if cov >= 0.45 * span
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

        let simplified = simplify_orthogonal_vertices(&poly);
        if simplified.len() >= 4 {
            let (outer_area, new_perim) = shoelace_area_and_perim(&simplified);
            let holes_area: f64 = sp
                .boundary_holes
                .iter()
                .map(|h| shoelace_area_and_perim(h).0)
                .sum();
            let new_area = (outer_area - holes_area).max(0.0);
            let old_area = sp.polygon_area_m2.max(sp.area_m2);
            if old_area > 0.1 && (new_area - old_area).abs() / old_area <= 0.08 {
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

/// L01: Detect wall micro-gaps (`0.05..35 mm`), paired-break rough openings (`450..4500 mm` with/without jamb caps),
/// unclassified isolated single strokes (`>= 300 mm`), and conditional virtual closure scenarios.
pub fn analyze_rough_plan_features(
    top_entities: &[CadEntity],
    extracted: &mut ExtractedElements,
    spaces: &mut [RecognizedSpace],
    opts: &RecognitionOptions,
) -> (
    Vec<WallMicroGap>,
    Vec<UnclassifiedStroke>,
    Vec<VirtualClosureScenario>,
) {
    let segs = collect_linework_segments(top_entities, opts.scope_window);
    let mut micro_gaps: Vec<WallMicroGap> = Vec::new();
    let mut virtual_face_closures: Vec<(Point3D, Point3D)> = Vec::new();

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
    let mut face_breaks: Vec<CollinearBreak> = Vec::new();
    for i in 0..segs.len() {
        for j in (i + 1)..segs.len() {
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
            // Ensure no other collinear segment bridges across the middle of this gap
            let mid = Point3D::xy(0.5 * (gp1.x + gp2.x), 0.5 * (gp1.y + gp2.y));
            let bridged = segs.iter().any(|sc| {
                if sc.handle == sa.handle || sc.handle == sb.handle {
                    return false;
                }
                if (sa.ux * sc.uy - sa.uy * sc.ux).abs() > 0.02 {
                    return false;
                }
                let p_d = ((sc.a.x - sa.a.x) * (-sa.uy) + (sc.a.y - sa.a.y) * sa.ux).abs();
                if p_d > 3.0 {
                    return false;
                }
                let tm = (mid.x - sc.a.x) * sc.ux + (mid.y - sc.a.y) * sc.uy;
                tm >= 10.0 && tm <= sc.len - 10.0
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
            // Skip if an existing door/window opening already covers this break
            if extracted
                .openings
                .iter()
                .any(|o| distance_2d(o.center, ctr) <= 350.0)
            {
                used_break[i] = true;
                used_break[j] = true;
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
            let wall_layer_hint = ba.layer.to_uppercase().contains("TUONG")
                || ba.layer.to_uppercase().contains("WALL")
                || ba.layer.to_uppercase().contains("VACH");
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
                opening_kind: OpeningKind::UnclassifiedOpening,
                center: ctr,
                bounds: obb,
                width_mm,
                depth_mm,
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

    (micro_gaps, unclassified_strokes, virtual_scenarios)
}

fn point_to_bbox_dist_2d(p: Point3D, b: &BoundingBox3D) -> f64 {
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

fn point_in_polygon_2d(p: Point3D, poly: &[Point3D]) -> bool {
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

    // Collect existing text/MText/Line markers to enforce strict 1-to-1 idempotency on re-runs
    // even after `Scene::suggest` shifts labels away from their initial anchors to avoid collisions!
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
                    target_layer: "KTS_REVIEW_VIRTUAL_CLOSURE".into(),
                    text_or_summary: format!(
                        "LINE khép ảo ({:.1},{:.1})->({:.1},{:.1})",
                        p1.x, p1.y, p2.x, p2.y
                    ),
                    position: mid,
                    estimated_bounds: bb,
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
                target_layer: "KTS_REVIEW_CHECK_MARKERS".into(),
                text_or_summary: tag,
                position: pos,
                estimated_bounds: est_bb,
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
                target_layer: "KTS_REVIEW_CHECK_MARKERS".into(),
                text_or_summary: tag,
                position: pos,
                estimated_bounds: est_bb,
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
            actions.push(ProposedCompletionAction {
                action_id: format!("ACT-{:02}", actions.len() + 1),
                kind: "room_label".into(),
                target_id: sp.space_id.clone(),
                target_layer: "KTS_COMPLETED_ROOM_LABELS".into(),
                text_or_summary: approved_lbl.clone(),
                position: ctr,
                estimated_bounds: est_bb,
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
                target_layer: "KTS_COMPLETED_DOOR_TAGS".into(),
                text_or_summary: approved_mark.clone(),
                position: pos,
                estimated_bounds: est_bb,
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
            actions.push(ProposedCompletionAction {
                action_id: format!("ACT-{:02}", actions.len() + 1),
                kind: "floor_level_note".into(),
                target_id: sp.space_id.clone(),
                target_layer: "KTS_COMPLETED_LEVELS".into(),
                text_or_summary: approved_lvl.clone(),
                position: pos,
                estimated_bounds: est_bb,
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
}
