//! Geometry-driven Architectural Feasibility, Pre-Write Guard & Continuous Circulation Engine.
//!
//! 1-to-1 Rust port of the Python reference (`scripts/architectural_feasibility.py`).
//! Zero hardcoded coordinates, handles, room names, or project conventions.
//! 100% invariant under 2D translation, arbitrary rotation, and X/Y mirror.

use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

type Pt = (f64, f64);

pub const VALID_USER_INTENTS: &[&str] = &[
    "read_audit_only",
    "fix_cad_error",
    "add_secondary_function_same_room",
    "split_enclosed_rooms",
    "full_redesign",
];

fn r1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}
fn r2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}
fn r4(v: f64) -> f64 {
    (v * 10000.0).round() / 10000.0
}

fn parse_pt(v: &Value) -> Option<Pt> {
    if let Some(obj) = v.as_object() {
        return Some((obj.get("x")?.as_f64()?, obj.get("y")?.as_f64()?));
    }
    if let Some(arr) = v.as_array() {
        if arr.len() >= 2 {
            return Some((arr[0].as_f64()?, arr[1].as_f64()?));
        }
    }
    None
}

fn parse_poly(v: Option<&Value>) -> Vec<Pt> {
    v.and_then(|x| x.as_array())
        .map(|arr| arr.iter().filter_map(parse_pt).collect())
        .unwrap_or_default()
}

fn parse_seg(v: Option<&Value>) -> Option<(Pt, Pt)> {
    let arr = v?.as_array()?;
    if arr.len() < 2 {
        return None;
    }
    Some((parse_pt(&arr[0])?, parse_pt(&arr[1])?))
}

fn sub(a: Pt, b: Pt) -> Pt {
    (a.0 - b.0, a.1 - b.1)
}
fn add(a: Pt, b: Pt) -> Pt {
    (a.0 + b.0, a.1 + b.1)
}
fn scale(a: Pt, s: f64) -> Pt {
    (a.0 * s, a.1 * s)
}
fn dot(a: Pt, b: Pt) -> f64 {
    a.0 * b.0 + a.1 * b.1
}
fn cross(a: Pt, b: Pt) -> f64 {
    a.0 * b.1 - a.1 * b.0
}
fn norm(a: Pt) -> f64 {
    a.0.hypot(a.1)
}
fn unit(a: Pt) -> Pt {
    let n = norm(a);
    if n < 1e-12 {
        (1.0, 0.0)
    } else {
        (a.0 / n, a.1 / n)
    }
}
fn perp(u: Pt) -> Pt {
    (-u.1, u.0)
}

fn dist_pt_seg(p: Pt, a: Pt, b: Pt) -> f64 {
    let ab = sub(b, a);
    let l2 = dot(ab, ab);
    if l2 < 1e-12 {
        return norm(sub(p, a));
    }
    let t = (dot(sub(p, a), ab) / l2).clamp(0.0, 1.0);
    norm(sub(p, add(a, scale(ab, t))))
}

fn segs_intersect(a1: Pt, a2: Pt, b1: Pt, b2: Pt, eps: f64) -> bool {
    let d1 = sub(a2, a1);
    let d2 = sub(b2, b1);
    let denom = cross(d1, d2);
    if denom.abs() < 1e-10 {
        return dist_pt_seg(b1, a1, a2) <= eps
            || dist_pt_seg(b2, a1, a2) <= eps
            || dist_pt_seg(a1, b1, b2) <= eps
            || dist_pt_seg(a2, b1, b2) <= eps;
    }
    let t = cross(sub(b1, a1), d2) / denom;
    let u = cross(sub(b1, a1), d1) / denom;
    (-eps..=1.0 + eps).contains(&t) && (-eps..=1.0 + eps).contains(&u)
}

fn dist_seg_seg(a1: Pt, a2: Pt, b1: Pt, b2: Pt) -> f64 {
    if segs_intersect(a1, a2, b1, b2, 1e-6) {
        return 0.0;
    }
    dist_pt_seg(a1, b1, b2)
        .min(dist_pt_seg(a2, b1, b2))
        .min(dist_pt_seg(b1, a1, a2))
        .min(dist_pt_seg(b2, a1, a2))
}

fn point_in_poly(p: Pt, poly: &[Pt]) -> bool {
    let n = poly.len();
    if n < 3 {
        return false;
    }
    let (px, py) = p;
    for i in 0..n {
        if dist_pt_seg(p, poly[i], poly[(i + 1) % n]) <= 1e-3 {
            return true;
        }
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let (xi, yi) = poly[i];
        let (xj, yj) = poly[j];
        if (yi > py) != (yj > py) {
            let denom = if (yj - yi).abs() > 1e-12 { yj - yi } else { 1e-12 };
            if px < (xj - xi) * (py - yi) / denom + xi {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

fn poly_area(poly: &[Pt]) -> f64 {
    let n = poly.len();
    if n < 3 {
        return 0.0;
    }
    let mut s = 0.0;
    for i in 0..n {
        let (x1, y1) = poly[i];
        let (x2, y2) = poly[(i + 1) % n];
        s += x1 * y2 - x2 * y1;
    }
    s.abs() * 0.5
}

fn poly_edges(poly: &[Pt]) -> Vec<(Pt, Pt)> {
    let n = poly.len();
    (0..n).map(|i| (poly[i], poly[(i + 1) % n])).collect()
}

fn poly_centroid(poly: &[Pt]) -> Pt {
    if poly.is_empty() {
        return (0.0, 0.0);
    }
    let sx: f64 = poly.iter().map(|p| p.0).sum();
    let sy: f64 = poly.iter().map(|p| p.1).sum();
    (sx / poly.len() as f64, sy / poly.len() as f64)
}

fn clip_convex_poly(subject: &[Pt], clip: &[Pt]) -> Vec<Pt> {
    if subject.len() < 3 || clip.len() < 3 {
        return vec![];
    }
    let signed: f64 = (0..clip.len())
        .map(|i| {
            let a = clip[i];
            let b = clip[(i + 1) % clip.len()];
            a.0 * b.1 - b.0 * a.1
        })
        .sum();
    let clip_ccw: Vec<Pt> = if signed >= 0.0 {
        clip.to_vec()
    } else {
        clip.iter().rev().copied().collect()
    };

    let mut out = subject.to_vec();
    for i in 0..clip_ccw.len() {
        let cp1 = clip_ccw[i];
        let cp2 = clip_ccw[(i + 1) % clip_ccw.len()];
        if out.is_empty() {
            break;
        }
        let inp = out;
        out = Vec::new();
        let edge = sub(cp2, cp1);
        let inside = |pt: Pt| cross(edge, sub(pt, cp1)) >= -1e-9;
        let intersect = |s: Pt, e: Pt| -> Pt {
            let dc = sub(cp1, cp2);
            let dp = sub(s, e);
            let n1 = cross(cp1, cp2);
            let n2 = cross(s, e);
            let den = cross(dc, dp);
            if den.abs() < 1e-12 {
                e
            } else {
                ((n1 * dp.0 - n2 * dc.0) / den, (n1 * dp.1 - n2 * dc.1) / den)
            }
        };
        let mut s_pt = *inp.last().unwrap();
        for &e_pt in &inp {
            if inside(e_pt) {
                if !inside(s_pt) {
                    out.push(intersect(s_pt, e_pt));
                }
                out.push(e_pt);
            } else if inside(s_pt) {
                out.push(intersect(s_pt, e_pt));
            }
            s_pt = e_pt;
        }
    }
    out
}

fn poly_overlap_area(poly_a: &[Pt], poly_b: &[Pt]) -> f64 {
    let clipped = clip_convex_poly(poly_a, poly_b);
    if clipped.len() >= 3 {
        return poly_area(&clipped);
    }
    let mut hit = poly_a.iter().any(|&p| point_in_poly(p, poly_b))
        || poly_b.iter().any(|&p| point_in_poly(p, poly_a));
    if !hit {
        let ea = poly_edges(poly_a);
        let eb = poly_edges(poly_b);
        'outer: for &(a0, a1) in &ea {
            for &(b0, b1) in &eb {
                if segs_intersect(a0, a1, b0, b1, 1e-6) {
                    hit = true;
                    break 'outer;
                }
            }
        }
    }
    if hit { 1.0 } else { 0.0 }
}

fn seg_intersects_poly(a: Pt, b: Pt, poly: &[Pt]) -> bool {
    if point_in_poly(a, poly) || point_in_poly(b, poly) {
        return true;
    }
    for (e1, e2) in poly_edges(poly) {
        if segs_intersect(a, b, e1, e2, 1e-6) {
            return true;
        }
    }
    false
}

fn build_strip_poly(p0: Pt, p1: Pt, thickness_mm: f64) -> Vec<Pt> {
    let u = unit(sub(p1, p0));
    let n = perp(u);
    let ht = thickness_mm * 0.5;
    vec![
        add(p0, scale(n, -ht)),
        add(p1, scale(n, -ht)),
        add(p1, scale(n, ht)),
        add(p0, scale(n, ht)),
    ]
}

fn poly_to_json(poly: &[Pt]) -> Value {
    Value::Array(poly.iter().map(|p| json!([p.0, p.1])).collect())
}

fn split_wall_and_door(wall_axis: (Pt, Pt), door_seg: Option<(Pt, Pt)>, thickness_mm: f64) -> Value {
    let (p0, p1) = wall_axis;
    let l = norm(sub(p1, p0));
    let u = unit(sub(p1, p0));
    let Some((d0, d1)) = door_seg else {
        let w_poly = build_strip_poly(p0, p1, thickness_mm);
        let a = r4(poly_area(&w_poly) / 1e6);
        return json!({
            "wall_segments": [{
                "id": "WALL_SEG_1",
                "axis": [[p0.0, p0.1], [p1.0, p1.1]],
                "length_mm": r2(l),
                "polygon": poly_to_json(&w_poly),
                "area_m2": a,
            }],
            "door_threshold": Value::Null,
            "full_strip_polygon": poly_to_json(&w_poly),
        });
    };

    let mut t0 = dot(sub(d0, p0), u).clamp(0.0, l);
    let mut t1 = dot(sub(d1, p0), u).clamp(0.0, l);
    if t1 < t0 {
        std::mem::swap(&mut t0, &mut t1);
    }
    let dp0 = add(p0, scale(u, t0));
    let dp1 = add(p0, scale(u, t1));

    let mut segs: Vec<Value> = Vec::new();
    if t0 > 1.0 {
        let pa = build_strip_poly(p0, dp0, thickness_mm);
        segs.push(json!({
            "id": "WALL_SEG_A",
            "axis": [[p0.0, p0.1], [dp0.0, dp0.1]],
            "length_mm": r2(t0),
            "polygon": poly_to_json(&pa),
            "area_m2": r4(poly_area(&pa) / 1e6),
        }));
    }
    if l - t1 > 1.0 {
        let pb = build_strip_poly(dp1, p1, thickness_mm);
        segs.push(json!({
            "id": "WALL_SEG_B",
            "axis": [[dp1.0, dp1.1], [p1.0, p1.1]],
            "length_mm": r2(l - t1),
            "polygon": poly_to_json(&pb),
            "area_m2": r4(poly_area(&pb) / 1e6),
        }));
    }
    let th_poly = build_strip_poly(dp0, dp1, thickness_mm);
    let full_poly = build_strip_poly(p0, p1, thickness_mm);
    json!({
        "wall_segments": segs,
        "door_threshold": {
            "axis": [[dp0.0, dp0.1], [dp1.0, dp1.1]],
            "width_mm": r2(t1 - t0),
            "polygon": poly_to_json(&th_poly),
            "area_m2": r4(poly_area(&th_poly) / 1e6),
        },
        "full_strip_polygon": poly_to_json(&full_poly),
    })
}

fn check_wall_ends(
    wall_axis: (Pt, Pt),
    thickness_mm: f64,
    host_solid_walls: &[Value],
    host_openings: &[Value],
    end_tol_mm: f64,
) -> Value {
    let (p0, p1) = wall_axis;
    let u = unit(sub(p1, p0));
    let n = perp(u);
    let ht = thickness_mm * 0.5;
    let mut results: Vec<Value> = Vec::new();
    let mut issues: Vec<Value> = Vec::new();

    for (label, end_pt) in [("end_start", p0), ("end_end", p1)] {
        let samples: Vec<Pt> = (0..5)
            .map(|i| add(end_pt, scale(n, -ht + (2.0 * ht * i as f64 / 4.0))))
            .collect();
        let end_seg = (samples[0], samples[4]);

        let mut hit_openings: Vec<Value> = Vec::new();
        for op in host_openings {
            let Some((oa, ob)) = parse_seg(op.get("segment")) else {
                continue;
            };
            let d_main = dist_seg_seg(end_seg.0, end_seg.1, oa, ob);
            let mut d_vis = d_main;
            if let Some(vs_arr) = op.get("visible_segments").and_then(|v| v.as_array()) {
                for vs in vs_arr {
                    if let Some((v0, v1)) = parse_seg(Some(vs)) {
                        d_vis = d_vis.min(dist_seg_seg(end_seg.0, end_seg.1, v0, v1));
                    }
                }
            }
            let dm = d_main.min(d_vis);
            if dm <= end_tol_mm {
                hit_openings.push(json!({
                    "opening_id": op.get("id").or_else(|| op.get("handle")).cloned().unwrap_or(Value::Null),
                    "kind": op.get("kind").and_then(|v| v.as_str()).unwrap_or("opening").to_lowercase(),
                    "distance_mm": r2(dm),
                }));
            }
        }

        let mut verified_solid_hits = 0usize;
        let mut derived_only_hits = 0usize;
        let mut matched_wall_ids: BTreeSet<String> = BTreeSet::new();
        let mut derived_wall_ids: BTreeSet<String> = BTreeSet::new();

        for &sp in &samples {
            let mut hit_ver = false;
            let mut hit_der = false;
            for sw in host_solid_walls {
                let Some((sa, sb)) = parse_seg(sw.get("segment")) else {
                    continue;
                };
                if dist_pt_seg(sp, sa, sb) <= end_tol_mm {
                    let is_derived = sw
                        .get("wall_provenance")
                        .and_then(|v| v.as_str())
                        .is_some_and(|s| s.eq_ignore_ascii_case("derived_from_room_boundary"))
                        || sw.get("structural_support_verified").and_then(|v| v.as_bool())
                            == Some(false);
                    if !is_derived {
                        hit_ver = true;
                        let wid = sw
                            .get("id")
                            .or_else(|| sw.get("handle"))
                            .and_then(|v| v.as_str())
                            .unwrap_or("WALL")
                            .to_string();
                        matched_wall_ids.insert(wid);
                        break;
                    } else {
                        hit_der = true;
                        let wid = sw
                            .get("id")
                            .and_then(|v| v.as_str())
                            .unwrap_or("DERIVED_WALL")
                            .to_string();
                        derived_wall_ids.insert(wid);
                    }
                }
            }
            if hit_ver {
                verified_solid_hits += 1;
            } else if hit_der {
                derived_only_hits += 1;
            }
        }

        let fully_supported = verified_solid_hits == samples.len() && hit_openings.is_empty();
        let only_derived_support = verified_solid_hits + derived_only_hits == samples.len()
            && derived_only_hits > 0
            && hit_openings.is_empty();

        let matched_vec: Vec<String> = matched_wall_ids.into_iter().collect();
        let derived_vec: Vec<String> = derived_wall_ids.into_iter().collect();

        let end_status = if !hit_openings.is_empty() {
            let is_glaz = hit_openings.iter().any(|h| {
                let k = h.get("kind").and_then(|v| v.as_str()).unwrap_or("");
                k.contains("slid") || k.contains("glaz")
            });
            if is_glaz {
                issues.push(json!({
                    "code": "WALL_END_TERMINATES_ON_SLIDING_GLAZING",
                    "severity": "blocking",
                    "location": label,
                    "point": [r1(end_pt.0), r1(end_pt.1)],
                    "details": format!(
                        "Partition {label} at [{:.1}, {:.1}] terminates on sliding door/glazing without proven solid masonry pier or structural post.",
                        r1(end_pt.0), r1(end_pt.1)
                    ),
                }));
                "WALL_END_TERMINATES_ON_SLIDING_GLAZING"
            } else {
                issues.push(json!({
                    "code": "WALL_END_TERMINATES_ON_HOST_OPENING",
                    "severity": "blocking",
                    "location": label,
                    "point": [r1(end_pt.0), r1(end_pt.1)],
                    "details": format!("Partition {label} intersects host opening."),
                }));
                "WALL_END_TERMINATES_ON_HOST_OPENING"
            }
        } else if only_derived_support {
            issues.push(json!({
                "code": "WALL_END_SUPPORT_UNVERIFIED_DERIVED_BOUNDARY_ONLY",
                "severity": "blocking",
                "location": label,
                "point": [r1(end_pt.0), r1(end_pt.1)],
                "derived_boundary_ids": derived_vec,
                "details": format!(
                    "Partition {label} at [{:.1}, {:.1}] lands only on edges derived from room_polygon ({derived_vec:?}) without verified CAD wall handles; structural support unverified.",
                    r1(end_pt.0), r1(end_pt.1)
                ),
            }));
            "WALL_END_SUPPORT_UNVERIFIED_DERIVED_BOUNDARY_ONLY"
        } else if !fully_supported {
            issues.push(json!({
                "code": "WALL_END_MISSING_SOLID_SUPPORT",
                "severity": "blocking",
                "location": label,
                "point": [r1(end_pt.0), r1(end_pt.1)],
                "details": format!(
                    "Partition {label} has only {verified_solid_hits}/{} face samples supported by verified solid walls/columns.",
                    samples.len()
                ),
            }));
            "WALL_END_MISSING_SOLID_SUPPORT"
        } else {
            "SOLID_SUPPORT_VERIFIED"
        };

        results.push(json!({
            "end": label,
            "point": [r1(end_pt.0), r1(end_pt.1)],
            "status": end_status,
            "fully_supported": fully_supported,
            "solid_wall_ids": matched_vec,
            "derived_boundary_wall_ids": derived_vec,
            "intersected_openings": hit_openings,
        }));
    }

    json!({
        "pass": issues.is_empty(),
        "ends": results,
        "issues": issues,
    })
}

fn check_furniture_visible_geometry(wall_segments: &[Value], furniture: &[Value]) -> Value {
    let mut clashes: Vec<Value> = Vec::new();
    let mut unverified_bbox_only: Vec<Value> = Vec::new();

    for fx in furniture {
        let fid = fx
            .get("id")
            .or_else(|| fx.get("handle"))
            .and_then(|v| v.as_str())
            .unwrap_or("FURN")
            .to_string();
        let fkind = fx
            .get("kind")
            .and_then(|v| v.as_str())
            .unwrap_or("furniture")
            .to_string();
        let vis_polys: Vec<Vec<Pt>> = fx
            .get("visible_polygons")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .map(|p| parse_poly(Some(p)))
                    .filter(|p| p.len() >= 3)
                    .collect()
            })
            .unwrap_or_default();
        let vis_segs: Vec<(Pt, Pt)> = fx
            .get("visible_segments")
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(|s| parse_seg(Some(s))).collect())
            .unwrap_or_default();

        if vis_polys.is_empty() && vis_segs.is_empty() {
            unverified_bbox_only.push(json!({
                "furniture_id": fid,
                "kind": fkind,
                "reason": "NO_EXPANDED_VISIBLE_GEOMETRY",
            }));
            continue;
        }

        for ws in wall_segments {
            let w_poly = parse_poly(ws.get("polygon"));
            let ov_area: f64 = vis_polys
                .iter()
                .map(|fp| poly_overlap_area(&w_poly, fp))
                .sum();
            let seg_hits = vis_segs
                .iter()
                .filter(|&&(s1, s2)| seg_intersects_poly(s1, s2, &w_poly))
                .count();
            if ov_area > 50.0 || seg_hits > 0 {
                let wsid = ws.get("id").and_then(|v| v.as_str()).unwrap_or("WALL_SEG");
                clashes.push(json!({
                    "code": "WALL_INTERSECTS_FURNITURE_VISIBLE_GEOMETRY",
                    "severity": "blocking",
                    "wall_segment_id": wsid,
                    "furniture_id": fid,
                    "furniture_kind": fkind,
                    "visible_polygon_overlap_mm2": r1(ov_area),
                    "visible_segment_hits": seg_hits,
                    "visible_geometry_verified": true,
                    "details": format!(
                        "Masonry segment {wsid} physically intersects visible geometry of {fid} ({fkind}): overlap={:.1} mm², segments={seg_hits}.",
                        r1(ov_area)
                    ),
                }));
            }
        }
    }

    json!({
        "pass": clashes.is_empty() && unverified_bbox_only.is_empty(),
        "clashes": clashes,
        "unverified_bbox_only": unverified_bbox_only,
    })
}

fn check_door_assembly(
    door_threshold: Option<&Value>,
    door_spec: Option<&Value>,
    wall_thickness_mm: f64,
    door_swing_target_point: Option<Pt>,
    furniture: &[Value],
) -> Value {
    let Some(dt) = door_threshold.filter(|v| !v.is_null()) else {
        return json!({ "pass": true, "issues": [], "verified": true });
    };
    let mut issues: Vec<Value> = Vec::new();
    let actual_open_w = dt.get("width_mm").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let ds = door_spec.and_then(|v| v.as_object());

    let scaled_only = ds
        .and_then(|m| m.get("scaled_from_arc_radius_only"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let jw_opt = ds.and_then(|m| m.get("jamb_width_mm")).and_then(|v| v.as_f64());
    let fd_opt = ds.and_then(|m| m.get("frame_depth_mm")).and_then(|v| v.as_f64());
    let cw_opt = ds.and_then(|m| m.get("clear_width_mm")).and_then(|v| v.as_f64());

    if scaled_only || jw_opt.is_none() || fd_opt.is_none() || cw_opt.is_none() {
        issues.push(json!({
            "code": "DOOR_FRAME_GEOMETRY_UNVERIFIED",
            "severity": "blocking",
            "details": "Door block lacks verified jamb widths, frame depth, and clear opening width (do NOT scale a block solely from swing arc radius to fit rough masonry opening).",
        }));
    } else {
        let rw = ds
            .and_then(|m| m.get("rough_opening_width_mm"))
            .and_then(|v| v.as_f64())
            .unwrap_or(actual_open_w);
        let jw = jw_opt.unwrap();
        let cw = cw_opt.unwrap();
        let fd = fd_opt.unwrap();
        if (rw - actual_open_w).abs() > 15.0 {
            issues.push(json!({
                "code": "DOOR_OPENING_WIDTH_MISMATCH",
                "severity": "blocking",
                "details": format!("Spec rough_opening={rw} mm != drawn opening={actual_open_w} mm."),
            }));
        }
        if ((cw + 2.0 * jw) - rw).abs() > 25.0 {
            issues.push(json!({
                "code": "DOOR_JAMB_CLEAR_WIDTH_INCONSISTENT",
                "severity": "blocking",
                "details": format!("clear_width({cw}) + 2*jamb({jw}) != rough_opening({rw})."),
            }));
        }
        if fd < wall_thickness_mm - 30.0 {
            issues.push(json!({
                "code": "DOOR_FRAME_DEPTH_INSUFFICIENT",
                "severity": "blocking",
                "details": format!("frame_depth({fd} mm) < host partition thickness({wall_thickness_mm} mm)."),
            }));
        }
    }

    let (d0, d1) = parse_seg(dt.get("axis")).unwrap_or(((0.0, 0.0), (1.0, 0.0)));
    let u = unit(sub(d1, d0));
    let mut n = perp(u);
    let mid = scale(add(d0, d1), 0.5);
    if let Some(sw_pt) = door_swing_target_point {
        if dot(sub(sw_pt, mid), n) < 0.0 {
            n = (-n.0, -n.1);
        }
    }
    let swing_r = ds
        .and_then(|m| m.get("swing_radius_mm").and_then(|v| v.as_f64()))
        .or_else(|| ds.and_then(|m| m.get("leaf_width_mm").and_then(|v| v.as_f64())))
        .unwrap_or(actual_open_w);
    let ht = wall_thickness_mm * 0.5;
    let hinge = add(d0, scale(n, ht));
    let latch = add(d1, scale(n, ht));
    let swing_poly = vec![
        hinge,
        latch,
        add(latch, scale(n, swing_r)),
        add(hinge, scale(n, swing_r)),
    ];
    for fx in furniture {
        if let Some(arr) = fx.get("visible_polygons").and_then(|v| v.as_array()) {
            for fp in arr {
                let fp_pts = parse_poly(Some(fp));
                if fp_pts.len() >= 3 {
                    let ov = poly_overlap_area(&swing_poly, &fp_pts);
                    if ov > 500.0 {
                        issues.push(json!({
                            "code": "DOOR_SWING_OBSTRUCTED",
                            "severity": "blocking",
                            "furniture_id": fx.get("id").cloned().unwrap_or(Value::Null),
                            "details": format!(
                                "New door swing envelope overlaps {} ({}) by {:.1} mm².",
                                fx.get("id").and_then(|v| v.as_str()).unwrap_or("FURN"),
                                fx.get("kind").and_then(|v| v.as_str()).unwrap_or("furniture"),
                                r1(ov)
                            ),
                        }));
                    }
                }
            }
        }
    }

    json!({
        "pass": issues.is_empty(),
        "issues": issues,
        "swing_polygon": poly_to_json(&swing_poly),
    })
}

fn check_continuous_circulation(
    room_poly: &[Pt],
    wall_segments: &[Value],
    door_threshold: Option<&Value>,
    host_openings: &[Value],
    furniture: &[Value],
    proposed_desk_poly: Option<&[Pt]>,
    grid_step_mm: f64,
    min_corridor_width_mm: f64,
) -> Value {
    let edges = poly_edges(room_poly);
    let best_e = edges
        .iter()
        .copied()
        .max_by(|a, b| norm(sub(a.1, a.0)).total_cmp(&norm(sub(b.1, b.0))))
        .unwrap_or(((0.0, 0.0), (1.0, 0.0)));
    let origin = best_e.0;
    let ex = unit(sub(best_e.1, best_e.0));
    let mut ey = perp(ex);
    if room_poly.iter().map(|&p| dot(sub(p, origin), ey)).sum::<f64>() < 0.0 {
        ey = (-ey.0, -ey.1);
    }

    let to_local = |p: Pt| -> Pt {
        let d = sub(p, origin);
        (dot(d, ex), dot(d, ey))
    };
    let to_world = |lp: Pt| -> Pt { add(origin, add(scale(ex, lp.0), scale(ey, lp.1))) };

    let loc_room: Vec<Pt> = room_poly.iter().map(|&p| to_local(p)).collect();
    let min_x = loc_room.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
    let max_x = loc_room.iter().map(|p| p.0).fold(f64::NEG_INFINITY, f64::max);
    let min_y = loc_room.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
    let max_y = loc_room.iter().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max);

    let nx = (((max_x - min_x) / grid_step_mm).ceil() as usize).max(4);
    let ny = (((max_y - min_y) / grid_step_mm).ceil() as usize).max(4);

    let loc_walls: Vec<Vec<Pt>> = wall_segments
        .iter()
        .map(|ws| parse_poly(ws.get("polygon")).into_iter().map(to_local).collect())
        .collect();
    let mut loc_furn: Vec<Vec<Pt>> = Vec::new();
    for fx in furniture {
        if let Some(arr) = fx.get("visible_polygons").and_then(|v| v.as_array()) {
            for fp in arr {
                let pts = parse_poly(Some(fp));
                if pts.len() >= 3 {
                    loc_furn.push(pts.into_iter().map(to_local).collect());
                }
            }
        }
    }
    if let Some(dp) = proposed_desk_poly {
        if dp.len() >= 3 {
            loc_furn.push(dp.iter().map(|&p| to_local(p)).collect());
        }
    }
    let loc_thresh: Option<Vec<Pt>> = door_threshold
        .filter(|v| !v.is_null())
        .map(|dt| parse_poly(dt.get("polygon")).into_iter().map(to_local).collect());

    let cell_center = |ix: usize, iy: usize| -> Pt {
        (
            min_x + (ix as f64 + 0.5) * grid_step_mm,
            min_y + (iy as f64 + 0.5) * grid_step_mm,
        )
    };
    let local_to_cell = |lp: Pt| -> (usize, usize) {
        let ix = (((lp.0 - min_x) / grid_step_mm).floor() as isize).clamp(0, (nx - 1) as isize)
            as usize;
        let iy = (((lp.1 - min_y) / grid_step_mm).floor() as isize).clamp(0, (ny - 1) as isize)
            as usize;
        (ix, iy)
    };

    let mut free = vec![vec![false; ny]; nx];
    let mut in_thresh = vec![vec![false; ny]; nx];
    for ix in 0..nx {
        for iy in 0..ny {
            let c = cell_center(ix, iy);
            if !point_in_poly(c, &loc_room) {
                continue;
            }
            let blocked = loc_walls.iter().any(|wp| point_in_poly(c, wp))
                || loc_furn.iter().any(|fp| point_in_poly(c, fp));
            if !blocked {
                free[ix][iy] = true;
                if let Some(ref lt) = loc_thresh {
                    if point_in_poly(c, lt) {
                        in_thresh[ix][iy] = true;
                    }
                }
            }
        }
    }

    let mut dist_mm = vec![vec![1e9_f64; ny]; nx];
    let mut q: VecDeque<(usize, usize)> = VecDeque::new();
    for ix in 0..nx {
        for iy in 0..ny {
            if !free[ix][iy] {
                dist_mm[ix][iy] = 0.0;
                q.push_back((ix, iy));
            } else if ix == 0 || iy == 0 || ix == nx - 1 || iy == ny - 1 {
                dist_mm[ix][iy] = grid_step_mm * 0.5;
                q.push_back((ix, iy));
            }
        }
    }

    let nbrs8: [(isize, isize, f64); 8] = [
        (-1, 0, 1.0),
        (1, 0, 1.0),
        (0, -1, 1.0),
        (0, 1, 1.0),
        (-1, -1, 1.4142),
        (1, -1, 1.4142),
        (-1, 1, 1.4142),
        (1, 1, 1.4142),
    ];
    while let Some((cx, cy)) = q.pop_front() {
        let cd = dist_mm[cx][cy];
        for (dx, dy, mult) in nbrs8 {
            let nx2 = cx as isize + dx;
            let ny2 = cy as isize + dy;
            if nx2 >= 0 && ny2 >= 0 && (nx2 as usize) < nx && (ny2 as usize) < ny {
                let (ux2, uy2) = (nx2 as usize, ny2 as usize);
                let nd = cd + mult * grid_step_mm;
                if nd < dist_mm[ux2][uy2] {
                    dist_mm[ux2][uy2] = nd;
                    q.push_back((ux2, uy2));
                }
            }
        }
    }

    let half_w = min_corridor_width_mm * 0.5;
    let loc_thresh_edges = loc_thresh.as_ref().map(|lt| poly_edges(lt));
    let mut walkable = vec![vec![false; ny]; nx];
    for ix in 0..nx {
        for iy in 0..ny {
            if !free[ix][iy] {
                continue;
            }
            let mut near_th = in_thresh[ix][iy];
            if !near_th {
                if let Some(ref lte) = loc_thresh_edges {
                    let c = cell_center(ix, iy);
                    if lte.iter().any(|&(e0, e1)| dist_pt_seg(c, e0, e1) <= 150.0) {
                        near_th = true;
                    }
                }
            }
            let req_clr = if near_th {
                half_w.min(250.0)
            } else {
                half_w - 25.0
            };
            if dist_mm[ix][iy] >= req_clr {
                walkable[ix][iy] = true;
            }
        }
    }

    let nearest_walkable_cell = |world_pt: Pt, max_r_cells: isize| -> Option<(usize, usize)> {
        let (sx, sy) = local_to_cell(to_local(world_pt));
        let mut best: Option<(usize, usize)> = None;
        let mut best_d = 1e9_f64;
        let ix_lo = (sx as isize - max_r_cells).max(0) as usize;
        let ix_hi = (sx as isize + max_r_cells + 1).min(nx as isize) as usize;
        let iy_lo = (sy as isize - max_r_cells).max(0) as usize;
        let iy_hi = (sy as isize + max_r_cells + 1).min(ny as isize) as usize;
        for ix in ix_lo..ix_hi {
            for iy in iy_lo..iy_hi {
                if walkable[ix][iy] {
                    let d = ((ix as f64) - (sx as f64)).hypot((iy as f64) - (sy as f64));
                    if d < best_d {
                        best_d = d;
                        best = Some((ix, iy));
                    }
                }
            }
        }
        best
    };

    let mut starts: Vec<(String, (usize, usize))> = Vec::new();
    for op in host_openings {
        if op
            .get("role")
            .and_then(|v| v.as_str())
            .is_some_and(|r| r.eq_ignore_ascii_case("room_entrance"))
        {
            let ep = op
                .get("access_point")
                .and_then(parse_pt)
                .or_else(|| parse_seg(op.get("segment")).map(|(a, b)| scale(add(a, b), 0.5)))
                .or_else(|| {
                    op.get("bounds_xy").and_then(|v| v.as_array()).and_then(|b| {
                        if b.len() >= 4 {
                            Some((
                                0.5 * (b[0].as_f64()? + b[2].as_f64()?),
                                0.5 * (b[1].as_f64()? + b[3].as_f64()?),
                            ))
                        } else {
                            None
                        }
                    })
                });
            if let Some(ept) = ep {
                if let Some(sc) = nearest_walkable_cell(ept, 6) {
                    starts.push((
                        op.get("id")
                            .and_then(|v| v.as_str())
                            .unwrap_or("ENTRANCE")
                            .to_string(),
                        sc,
                    ));
                }
            }
        }
    }

    let mut targets: Vec<(String, Pt)> = Vec::new();
    for fx in furniture {
        if let Some(ap) = fx.get("access_point").and_then(parse_pt) {
            let fid = fx.get("id").and_then(|v| v.as_str()).unwrap_or("FX");
            let fk = fx.get("kind").and_then(|v| v.as_str()).unwrap_or("furn");
            targets.push((format!("{fid}_{fk}"), ap));
        }
    }
    for op in host_openings {
        if op
            .get("role")
            .and_then(|v| v.as_str())
            .is_some_and(|r| r.eq_ignore_ascii_case("balcony_access"))
        {
            if let Some(ap) = op.get("access_point").and_then(parse_pt) {
                let oid = op.get("id").and_then(|v| v.as_str()).unwrap_or("OP");
                targets.push((format!("{oid}_balcony"), ap));
            }
        }
    }

    let mut door_approach_pair: Option<(Pt, Pt)> = None;
    if let Some(dt) = door_threshold.filter(|v| !v.is_null()) {
        if let Some((td0, td1)) = parse_seg(dt.get("axis")) {
            let du = unit(sub(td1, td0));
            let dn = perp(du);
            let dmid = scale(add(td0, td1), 0.5);
            let th_w = dt
                .get("width_mm")
                .and_then(|v| v.as_f64())
                .unwrap_or_else(|| norm(sub(td1, td0)))
                .max(1.0);
            let th_t = poly_area(&parse_poly(dt.get("polygon"))) / th_w;
            let off = th_t * 0.5 + 350.0;
            let ap_pos = add(dmid, scale(dn, off));
            let ap_neg = add(dmid, scale(dn, -off));
            door_approach_pair = Some((ap_pos, ap_neg));
            targets.push(("PARTITION_DOOR_APPROACH_SIDE_A".into(), ap_pos));
            targets.push(("PARTITION_DOOR_APPROACH_SIDE_B".into(), ap_neg));
        }
    }

    let mut parent_map: BTreeMap<(usize, usize), Option<(usize, usize)>> = BTreeMap::new();
    let mut bfs_q: VecDeque<(usize, usize)> = VecDeque::new();
    for &(_, sc) in &starts {
        if !parent_map.contains_key(&sc) {
            parent_map.insert(sc, None);
            bfs_q.push_back(sc);
        }
    }
    while let Some((cx, cy)) = bfs_q.pop_front() {
        for &(dx, dy, _) in &nbrs8[..4] {
            let nx2 = cx as isize + dx;
            let ny2 = cy as isize + dy;
            if nx2 >= 0 && ny2 >= 0 && (nx2 as usize) < nx && (ny2 as usize) < ny {
                let nc = (nx2 as usize, ny2 as usize);
                if walkable[nc.0][nc.1] && !parent_map.contains_key(&nc) {
                    parent_map.insert(nc, Some((cx, cy)));
                    bfs_q.push_back(nc);
                }
            }
        }
    }

    let mut path_results: Vec<Value> = Vec::new();
    let mut blocked_targets: Vec<Value> = Vec::new();
    for (tname, tpt) in &targets {
        let tc = nearest_walkable_cell(*tpt, 3);
        let reachable = tc.is_some_and(|c| parent_map.contains_key(&c));
        let mut poly_path: Vec<[f64; 2]> = Vec::new();
        let mut min_path_clr: Option<f64> = None;
        if reachable {
            let mut cur = tc;
            let mut clrs: Vec<f64> = Vec::new();
            while let Some(c) = cur {
                clrs.push(dist_mm[c.0][c.1] * 2.0);
                let wp = to_world(cell_center(c.0, c.1));
                poly_path.push([r1(wp.0), r1(wp.1)]);
                cur = parent_map.get(&c).copied().flatten();
            }
            poly_path.reverse();
            min_path_clr = clrs.into_iter().reduce(f64::min).map(r1);
        } else {
            blocked_targets.push(json!({
                "target": tname,
                "point": [r1(tpt.0), r1(tpt.1)],
                "reason": "NO_CONTINUOUS_WALKABLE_CORRIDOR",
            }));
        }
        let step_s = (poly_path.len() / 25).max(1);
        let sampled: Vec<[f64; 2]> = poly_path.into_iter().step_by(step_s).collect();
        path_results.push(json!({
            "target": tname,
            "reachable": reachable,
            "min_corridor_width_mm": min_path_clr,
            "path_points_sample": sampled,
        }));
    }

    if let Some((ap_pos, ap_neg)) = door_approach_pair {
        let ca = nearest_walkable_cell(ap_pos, 2);
        let cb = nearest_walkable_cell(ap_neg, 2);
        let door_passage_ok = if let (Some(a), Some(b)) = (ca, cb) {
            let mut vis: BTreeSet<(usize, usize)> = BTreeSet::new();
            vis.insert(a);
            let mut dq = VecDeque::new();
            dq.push_back(a);
            while let Some((cx, cy)) = dq.pop_front() {
                if vis.contains(&b) {
                    break;
                }
                for &(dx, dy, _) in &nbrs8[..4] {
                    let nx2 = cx as isize + dx;
                    let ny2 = cy as isize + dy;
                    if nx2 >= 0 && ny2 >= 0 && (nx2 as usize) < nx && (ny2 as usize) < ny {
                        let nc = (nx2 as usize, ny2 as usize);
                        if walkable[nc.0][nc.1] && vis.insert(nc) {
                            dq.push_back(nc);
                        }
                    }
                }
            }
            vis.contains(&b)
        } else {
            false
        };
        if !door_passage_ok
            && !blocked_targets.iter().any(|b| {
                b.get("target")
                    .and_then(|v| v.as_str())
                    .is_some_and(|t| t.starts_with("PARTITION_DOOR_APPROACH"))
            })
        {
            blocked_targets.push(json!({
                "target": "PARTITION_DOOR_THROUGH_PASSAGE",
                "point": [r1(ap_neg.0), r1(ap_neg.1)],
                "reason": "DOORWAY_APPROACH_OR_THROUGH_PASSAGE_BLOCKED",
            }));
        }
    }

    let mut issues: Vec<Value> = Vec::new();
    if starts.is_empty() {
        issues.push(json!({
            "code": "CIRCULATION_NO_WALKABLE_ENTRANCE",
            "severity": "blocking",
            "details": "No walkable clearance found at room entrance.",
        }));
    }
    if !blocked_targets.is_empty() {
        let names: Vec<String> = blocked_targets
            .iter()
            .filter_map(|b| b.get("target").and_then(|v| v.as_str()).map(|s| s.to_string()))
            .collect();
        issues.push(json!({
            "code": "CIRCULATION_PATH_BLOCKED",
            "severity": "blocking",
            "blocked_targets": blocked_targets,
            "details": format!(
                "Continuous walkable corridor (>={min_corridor_width_mm} mm) blocked for targets: {names:?}."
            ),
        }));
    }

    json!({
        "all_paths_clear": issues.is_empty(),
        "min_required_corridor_width_mm": min_corridor_width_mm,
        "grid_step_mm": grid_step_mm,
        "paths": path_results,
        "blocked_targets": blocked_targets,
        "issues": issues,
    })
}

fn furniture_center(fx: &Value) -> Option<Pt> {
    if let Some(c) = fx.get("center").and_then(parse_pt) {
        return Some(c);
    }
    let vp0 = fx
        .get("visible_polygons")
        .and_then(|v| v.as_array())
        .and_then(|a| a.first());
    let pts = parse_poly(vp0);
    if !pts.is_empty() {
        Some(poly_centroid(&pts))
    } else {
        None
    }
}

fn check_privacy_and_sightline(
    wall_axis: (Pt, Pt),
    host_openings: &[Value],
    furniture: &[Value],
    pass_through_privacy_confirmed: bool,
) -> Value {
    let (p0, p1) = wall_axis;
    let u = unit(sub(p1, p0));
    let n = perp(u);
    let side_of = |pt: Pt| dot(sub(pt, p0), n);

    let mut issues: Vec<Value> = Vec::new();
    let beds: Vec<&Value> = furniture
        .iter()
        .filter(|fx| {
            fx.get("kind")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_lowercase()
                .contains("bed")
        })
        .collect();
    let tvs: Vec<&Value> = furniture
        .iter()
        .filter(|fx| {
            fx.get("kind")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_lowercase()
                .contains("tv")
        })
        .collect();

    if let Some(bed0) = beds.first() {
        if let Some(bed_pt) = furniture_center(bed0) {
            let bed_side = side_of(bed_pt);
            let entrances: Vec<&Value> = host_openings
                .iter()
                .filter(|op| {
                    op.get("role")
                        .and_then(|v| v.as_str())
                        .is_some_and(|r| r.eq_ignore_ascii_case("room_entrance"))
                })
                .collect();
            let mut bed_side_entrances = 0usize;
            for op in &entrances {
                let ep = op
                    .get("access_point")
                    .and_then(parse_pt)
                    .or_else(|| parse_seg(op.get("segment")).map(|(a, b)| scale(add(a, b), 0.5)))
                    .or_else(|| {
                        op.get("bounds_xy").and_then(|v| v.as_array()).and_then(|b| {
                            if b.len() >= 4 {
                                Some((
                                    0.5 * (b[0].as_f64()? + b[2].as_f64()?),
                                    0.5 * (b[1].as_f64()? + b[3].as_f64()?),
                                ))
                            } else {
                                None
                            }
                        })
                    });
                if let Some(ept) = ep {
                    if side_of(ept) * bed_side > 0.0 {
                        bed_side_entrances += 1;
                    }
                }
            }
            if !entrances.is_empty() && bed_side_entrances == 0 && !pass_through_privacy_confirmed {
                issues.push(json!({
                    "code": "FORCED_PASS_THROUGH_PRIVACY_VIOLATION",
                    "severity": "blocking",
                    "details": "Bedroom sub-space has no independent corridor entrance; reaching the bedroom forces walking through the enclosed proposed room without confirmed privacy acceptance.",
                }));
            }
        }
    }

    if let (Some(bed0), Some(tv0)) = (beds.first(), tvs.first()) {
        if let (Some(bp), Some(tp)) = (furniture_center(bed0), furniture_center(tv0)) {
            if segs_intersect(bp, tp, p0, p1, 1e-6) {
                issues.push(json!({
                    "code": "TV_BED_SIGHTLINE_SEVERED",
                    "severity": "blocking",
                    "details": format!(
                        "Opaque partition severs direct sightline between bed ({}) and TV unit ({}).",
                        bed0.get("id").and_then(|v| v.as_str()).unwrap_or("BED"),
                        tv0.get("id").and_then(|v| v.as_str()).unwrap_or("TV")
                    ),
                }));
            }
        }
    }

    json!({
        "pass": issues.is_empty(),
        "issues": issues,
    })
}

pub fn scan_parallel_feasible_band(scenario: &Value, step_mm: f64) -> Value {
    let room_poly = parse_poly(scenario.get("room_polygon"));
    let Some(prop) = scenario.get("proposal") else {
        return json!({
            "candidates_tested": 0,
            "feasible_offsets_mm": [],
            "feasible_candidate_count": 0,
            "band_exists": false,
        });
    };
    let Some((p0, p1)) = parse_seg(prop.get("wall_axis_segment")) else {
        return json!({
            "candidates_tested": 0,
            "feasible_offsets_mm": [],
            "feasible_candidate_count": 0,
            "band_exists": false,
        });
    };
    let u = unit(sub(p1, p0));
    let n = perp(u);
    let t = prop
        .get("wall_thickness_mm")
        .and_then(|v| v.as_f64())
        .unwrap_or(200.0);

    let n_min = room_poly
        .iter()
        .map(|&p| dot(sub(p, p0), n))
        .fold(f64::INFINITY, f64::min)
        + t * 0.5
        + 400.0;
    let n_max = room_poly
        .iter()
        .map(|&p| dot(sub(p, p0), n))
        .fold(f64::NEG_INFINITY, f64::max)
        - t * 0.5
        - 400.0;

    let empty = Vec::new();
    let host_walls = scenario
        .get("host_solid_walls")
        .and_then(|v| v.as_array())
        .unwrap_or(&empty);
    let host_ops = scenario
        .get("host_openings")
        .and_then(|v| v.as_array())
        .unwrap_or(&empty);
    let furn = scenario
        .get("furniture")
        .and_then(|v| v.as_array())
        .unwrap_or(&empty);

    let mut tested = 0usize;
    let mut feasible_offsets: Vec<f64> = Vec::new();
    let mut cur = n_min;
    while cur <= n_max {
        tested += 1;
        let cp0 = add(p0, scale(n, cur));
        let cp1 = add(p1, scale(n, cur));
        let we = check_wall_ends((cp0, cp1), t, host_walls, host_ops, 30.0);
        if we.get("pass").and_then(|v| v.as_bool()) == Some(true) {
            let strip = split_wall_and_door((cp0, cp1), None, t);
            let wsegs = strip
                .get("wall_segments")
                .and_then(|v| v.as_array())
                .unwrap_or(&empty);
            let fa = check_furniture_visible_geometry(wsegs, furn);
            if fa.get("pass").and_then(|v| v.as_bool()) == Some(true) {
                feasible_offsets.push(r1(cur));
            }
        }
        cur += step_mm.max(10.0);
    }

    json!({
        "candidates_tested": tested,
        "feasible_offsets_mm": feasible_offsets,
        "feasible_candidate_count": feasible_offsets.len(),
        "band_exists": !feasible_offsets.is_empty(),
    })
}

fn clip_poly_halfplane(poly: &[Pt], origin: Pt, normal: Pt) -> Vec<Pt> {
    if poly.len() < 3 {
        return vec![];
    }
    let mut out = Vec::new();
    let n_pts = poly.len();
    for i in 0..n_pts {
        let s = poly[i];
        let e = poly[(i + 1) % n_pts];
        let ds = dot(sub(s, origin), normal);
        let de = dot(sub(e, origin), normal);
        let s_in = ds >= -1e-6;
        let e_in = de >= -1e-6;
        if s_in {
            out.push(s);
        }
        if s_in != e_in && (ds - de).abs() > 1e-12 {
            let t = ds / (ds - de);
            out.push((s.0 + t * (e.0 - s.0), s.1 + t * (e.1 - s.1)));
        }
    }
    out
}

fn clip_segment_to_halfplane(oa: Pt, ob: Pt, origin: Pt, normal: Pt) -> Option<(Pt, Pt)> {
    let da = dot(sub(oa, origin), normal);
    let db = dot(sub(ob, origin), normal);
    if da < -1e-6 && db < -1e-6 {
        return None;
    }
    if da >= -1e-6 && db >= -1e-6 {
        return Some((oa, ob));
    }
    let t = if (da - db).abs() > 1e-12 {
        (da / (da - db)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let inter = (oa.0 + t * (ob.0 - oa.0), oa.1 + t * (ob.1 - oa.1));
    if da >= -1e-6 {
        Some((oa, inter))
    } else {
        Some((inter, ob))
    }
}

fn is_polygon_concave(poly: &[Pt]) -> bool {
    let n = poly.len();
    if n < 4 {
        return false;
    }
    let mut has_pos = false;
    let mut has_neg = false;
    for i in 0..n {
        let a = poly[i];
        let b = poly[(i + 1) % n];
        let c = poly[(i + 2) % n];
        let cr = cross(sub(b, a), sub(c, b));
        if cr > 1e-3 {
            has_pos = true;
        } else if cr < -1e-3 {
            has_neg = true;
        }
    }
    has_pos && has_neg
}

fn scanline_min_chord_mm(poly: &[Pt], axis_dir: Pt, perp_dir: Pt, step_mm: f64) -> Option<f64> {
    if poly.len() < 3 {
        return None;
    }
    let lpts: Vec<(f64, f64)> = poly
        .iter()
        .map(|&p| (dot(p, axis_dir), dot(p, perp_dir)))
        .collect();
    let s_min = lpts.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
    let s_max = lpts.iter().map(|p| p.0).fold(f64::NEG_INFINITY, f64::max);
    let span_s = s_max - s_min;
    if span_s < 10.0 {
        return Some(0.0);
    }
    let n_pts = lpts.len();
    let inset = (25.0_f64).min(span_s * 0.1);
    let k = (((span_s - 2.0 * inset) / step_mm.max(10.0)).round() as usize).max(3);
    let mut min_chord: Option<f64> = None;
    for i in 0..=k {
        let sv = s_min + inset + (span_s - 2.0 * inset) * (i as f64 / k as f64);
        let mut ts: Vec<f64> = Vec::new();
        for idx in 0..n_pts {
            let (x1, y1) = lpts[idx];
            let (x2, y2) = lpts[(idx + 1) % n_pts];
            if (x1 <= sv && sv < x2) || (x2 <= sv && sv < x1) {
                let frac = (sv - x1) / (x2 - x1);
                ts.push(y1 + frac * (y2 - y1));
            }
        }
        ts.sort_by(|a, b| a.total_cmp(b));
        let mut j = 0;
        while j + 1 < ts.len() {
            let chord = ts[j + 1] - ts[j];
            if chord > 1.0 && min_chord.is_none_or(|m| chord < m) {
                min_chord = Some(chord);
            }
            j += 2;
        }
    }
    min_chord.map(r1)
}

#[derive(Clone)]
struct SubspaceMeta {
    role: &'static str,
    function: String,
    polygon: Vec<Pt>,
    hp_origin: Pt,
    hp_normal: Pt,
    area_m2: f64,
    bbox_min_span_mm: f64,
    bbox_max_span_mm: f64,
    is_concave: bool,
    true_interior_pinch_width_mm: f64,
    min_span_mm: f64,
    max_span_mm: f64,
}

impl SubspaceMeta {
    fn to_public_json(&self) -> Value {
        json!({
            "role": self.role,
            "function": self.function,
            "area_m2": self.area_m2,
            "bbox_min_span_mm": self.bbox_min_span_mm,
            "bbox_max_span_mm": self.bbox_max_span_mm,
            "is_concave": self.is_concave,
            "true_interior_pinch_width_mm": self.true_interior_pinch_width_mm,
            "min_span_mm": self.min_span_mm,
            "max_span_mm": self.max_span_mm,
        })
    }
}

fn subspace_spans(
    role: &'static str,
    function: String,
    poly: Vec<Pt>,
    hp_origin: Pt,
    hp_normal: Pt,
    u: Pt,
    n: Pt,
) -> SubspaceMeta {
    if poly.len() < 3 {
        return SubspaceMeta {
            role,
            function,
            polygon: poly,
            hp_origin,
            hp_normal,
            area_m2: 0.0,
            bbox_min_span_mm: 0.0,
            bbox_max_span_mm: 0.0,
            is_concave: false,
            true_interior_pinch_width_mm: 0.0,
            min_span_mm: 0.0,
            max_span_mm: 0.0,
        };
    }
    let area_m2 = r4(poly_area(&poly) / 1e6);
    let u_min = poly.iter().map(|&p| dot(p, u)).fold(f64::INFINITY, f64::min);
    let u_max = poly.iter().map(|&p| dot(p, u)).fold(f64::NEG_INFINITY, f64::max);
    let n_min = poly.iter().map(|&p| dot(p, n)).fold(f64::INFINITY, f64::min);
    let n_max = poly.iter().map(|&p| dot(p, n)).fold(f64::NEG_INFINITY, f64::max);
    let du = r1(u_max - u_min);
    let dn = r1(n_max - n_min);
    let bbox_min = du.min(dn);
    let bbox_max = du.max(dn);
    let concave = is_polygon_concave(&poly);
    let ch_u = scanline_min_chord_mm(&poly, u, n, 50.0);
    let ch_n = scanline_min_chord_mm(&poly, n, u, 50.0);
    let pinch = match (ch_u, ch_n) {
        (Some(a), Some(b)) => r1(a.min(b)),
        (Some(a), None) => r1(a),
        (None, Some(b)) => r1(b),
        (None, None) => bbox_min,
    };
    let eff_min = if concave { bbox_min.min(pinch) } else { bbox_min };
    SubspaceMeta {
        role,
        function,
        polygon: poly,
        hp_origin,
        hp_normal,
        area_m2,
        bbox_min_span_mm: bbox_min,
        bbox_max_span_mm: bbox_max,
        is_concave: concave,
        true_interior_pinch_width_mm: pinch,
        min_span_mm: eff_min,
        max_span_mm: bbox_max,
    }
}

#[derive(Clone)]
struct EnvCaps {
    daylight: &'static str,
    ventilation: &'static str,
    view: &'static str,
    scope: &'static str,
}

fn classify_opening_environmental_capabilities(op: &Value) -> EnvCaps {
    let k = op
        .get("kind")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_lowercase();
    let r = op
        .get("role")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_lowercase();

    let is_interior = op.get("is_exterior").and_then(|v| v.as_bool()) == Some(false)
        || k.contains("interior")
        || k.contains("internal")
        || r.contains("interior")
        || matches!(
            r.as_str(),
            "room_entrance" | "internal_partition" | "corridor_door"
        );
    if is_interior {
        return EnvCaps {
            daylight: "absent",
            ventilation: "absent",
            view: "absent",
            scope: "interior_only",
        };
    }

    let is_fixed = op.get("operable").and_then(|v| v.as_bool()) == Some(false)
        || k.contains("fixed")
        || k.contains("curtain_wall")
        || k.contains("vach_kinh_co_dinh");
    let is_glazed_kind = [
        "window",
        "glaz",
        "slid",
        "balcony",
        "courtyard",
        "skylight",
        "daylight",
        "terrace",
        "loggia",
        "curtain",
    ]
    .iter()
    .any(|tok| k.contains(tok) || r.contains(tok));

    let tri = |explicit_val: Option<bool>, default_val: &'static str| -> &'static str {
        match explicit_val {
            Some(true) => "present",
            Some(false) => "absent",
            None => default_val,
        }
    };

    let dl = tri(
        op.get("provides_daylight").and_then(|v| v.as_bool()),
        if is_glazed_kind { "present" } else { "unknown" },
    );
    let vw = tri(
        op.get("provides_view").and_then(|v| v.as_bool()),
        if is_glazed_kind { "present" } else { "unknown" },
    );
    let vent = if is_fixed {
        "absent"
    } else if op.get("provides_ventilation").and_then(|v| v.as_bool()) == Some(true)
        || op.get("operable").and_then(|v| v.as_bool()) == Some(true)
    {
        "present"
    } else if op.get("provides_ventilation").and_then(|v| v.as_bool()) == Some(false) {
        "absent"
    } else {
        "unknown"
    };

    let scope = if dl == "present" || vent == "present" || vw == "present" {
        "exterior_or_semi_exterior"
    } else {
        "unverified"
    };
    EnvCaps {
        daylight: dl,
        ventilation: vent,
        view: vw,
        scope,
    }
}

fn analytic_segment_length_in_halfplane(
    oa: Pt,
    ob: Pt,
    hp_origin: Pt,
    hp_normal: Pt,
    sub_poly: &[Pt],
) -> f64 {
    let Some((ca, cb)) = clip_segment_to_halfplane(oa, ob, hp_origin, hp_normal) else {
        return 0.0;
    };
    let mid = scale(add(ca, cb), 0.5);
    let edges = poly_edges(sub_poly);
    if !(point_in_poly(mid, sub_poly) || edges.iter().any(|&(e0, e1)| dist_pt_seg(mid, e0, e1) <= 25.0))
    {
        return 0.0;
    }
    r2(norm(sub(cb, ca)))
}

fn quarter_circle_poly(hinge: Pt, u_leaf_closed: Pt, n_swing: Pt, r: f64, steps: usize) -> Vec<Pt> {
    let mut pts = Vec::with_capacity(steps + 2);
    pts.push(hinge);
    for i in 0..=steps {
        let ang = std::f64::consts::FRAC_PI_2 * (i as f64 / steps as f64);
        pts.push(add(
            hinge,
            add(scale(u_leaf_closed, r * ang.cos()), scale(n_swing, r * ang.sin())),
        ));
    }
    pts
}

fn check_functional_area(
    room_poly: &[Pt],
    wall_axis: (Pt, Pt),
    thickness_mm: f64,
    split_geom: &Value,
    prop: &Value,
    furniture: &[Value],
    existing_fn: &str,
    secondary_fn: &str,
    boundary_verified: Option<bool>,
) -> (Value, SubspaceMeta, SubspaceMeta) {
    let (p0, p1) = wall_axis;
    let u = unit(sub(p1, p0));
    let n = perp(u);
    let ht = thickness_mm * 0.5;

    let parent_area_m2 = r4(poly_area(room_poly) / 1e6);
    let occupied_solid_wall_m2 = r4(split_geom
        .get("wall_segments")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|ws| ws.get("area_m2").and_then(|v| v.as_f64()))
                .sum()
        })
        .unwrap_or(0.0));
    let walkable_threshold_m2 = r4(split_geom
        .get("door_threshold")
        .and_then(|dt| dt.get("area_m2"))
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0));
    let wall_strip_gross_m2 = r4(occupied_solid_wall_m2 + walkable_threshold_m2);

    let ds = prop.get("door_spec").and_then(|v| v.as_object());
    let mut swing_clipped_m2 = 0.0;
    if let Some(dt) = split_geom.get("door_threshold").filter(|v| !v.is_null()) {
        if let Some((d0, d1)) = parse_seg(dt.get("axis")) {
            let du = unit(sub(d1, d0));
            let mut dn = perp(du);
            let dmid = scale(add(d0, d1), 0.5);
            if let Some(sw_tgt) = prop.get("door_swing_target_point").and_then(parse_pt) {
                if dot(sub(sw_tgt, dmid), dn) < 0.0 {
                    dn = (-dn.0, -dn.1);
                }
            }
            let swing_r = ds
                .and_then(|m| m.get("swing_radius_mm").and_then(|v| v.as_f64()))
                .or_else(|| ds.and_then(|m| m.get("leaf_width_mm").and_then(|v| v.as_f64())))
                .or_else(|| dt.get("width_mm").and_then(|v| v.as_f64()))
                .unwrap_or(800.0);
            let hinge = add(d0, scale(dn, ht));
            let sector_poly = quarter_circle_poly(hinge, du, dn, swing_r, 20);
            let sw_side_clip = clip_poly_halfplane(&sector_poly, add(p0, scale(dn, ht)), dn);
            let sw_room_clip = if !is_polygon_concave(room_poly) {
                clip_convex_poly(&sw_side_clip, room_poly)
            } else {
                sw_side_clip
            };
            swing_clipped_m2 = r4(poly_area(&sw_room_clip) / 1e6);
        }
    }

    let combined_union_m2 = r4(occupied_solid_wall_m2 + walkable_threshold_m2 + swing_clipped_m2);
    let solid_wall_ratio_pct = r2(100.0 * occupied_solid_wall_m2 / parent_area_m2.max(0.01));
    let combined_ratio_pct = r2(100.0 * combined_union_m2 / parent_area_m2.max(0.01));

    let orig_pos = add(p0, scale(n, ht));
    let norm_pos = n;
    let orig_neg = add(p0, scale(n, -ht));
    let norm_neg = (-n.0, -n.1);
    let poly_pos = clip_poly_halfplane(room_poly, orig_pos, norm_pos);
    let poly_neg = clip_poly_halfplane(room_poly, orig_neg, norm_neg);

    let area_pos = poly_area(&poly_pos);
    let area_neg = poly_area(&poly_neg);
    let mut pos_is_primary = area_pos >= area_neg;
    if let Some(bed0) = furniture.iter().find(|fx| {
        fx.get("kind")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_lowercase()
            .contains("bed")
    }) {
        if let Some(bp) = furniture_center(bed0) {
            pos_is_primary = dot(sub(bp, p0), n) >= 0.0;
        }
    }

    let (primary, secondary) = if pos_is_primary {
        (
            subspace_spans("primary", existing_fn.into(), poly_pos, orig_pos, norm_pos, u, n),
            subspace_spans("secondary", secondary_fn.into(), poly_neg, orig_neg, norm_neg, u, n),
        )
    } else {
        (
            subspace_spans("primary", existing_fn.into(), poly_neg, orig_neg, norm_neg, u, n),
            subspace_spans("secondary", secondary_fn.into(), poly_pos, orig_pos, norm_pos, u, n),
        )
    };

    let max_combined_pct = prop
        .get("max_functional_loss_ratio_pct")
        .and_then(|v| v.as_f64())
        .unwrap_or(12.0);
    let mut issues: Vec<Value> = Vec::new();
    let (boundary_verification_status, pinch_status) = match boundary_verified {
        Some(true) => ("verified", "measured_on_verified_room_boundary"),
        Some(false) => (
            "unverified_explicit_false",
            "measured_on_unverified_or_merged_polygon_not_architect_confirmed",
        ),
        None => (
            "unverified_not_provided",
            "boundary_verification_not_provided_unverified",
        ),
    };
    match boundary_verified {
        Some(true) => {}
        Some(false) => {
            issues.push(json!({
                "code": "ROOM_BOUNDARY_UNVERIFIED_OR_MERGED",
                "severity": "blocking",
                "boundary_verified": false,
                "boundary_verification_status": boundary_verification_status,
                "pinch_measurement_status": pinch_status,
                "details": "Room boundary polygon is unverified, grid-rasterized, or merged with an adjacent zone (e.g. balcony/WC); separate and verify actual wall boundaries before using area or interior pinch widths to authorize CAD edits.",
            }));
        }
        None => {
            issues.push(json!({
                "code": "ROOM_BOUNDARY_VERIFICATION_NOT_PROVIDED",
                "severity": "blocking",
                "boundary_verified": Value::Null,
                "boundary_verification_status": boundary_verification_status,
                "pinch_measurement_status": pinch_status,
                "details": "boundary_verified flag was omitted/null in both scenario and scan_completeness; missing boundary verification MUST NOT silently default to verified. Explicitly audit and verify room boundaries before authorizing CAD edits.",
            }));
        }
    }

    for sub in [&primary, &secondary] {
        let (min_a, min_s) = match sub.function.to_lowercase().as_str() {
            "bedroom" => (8.5, 2400.0),
            "workspace" | "study" | "office" => (5.0, 1600.0),
            "living" => (10.0, 2600.0),
            _ => (4.5, 1500.0),
        };
        if sub.is_concave
            && sub.true_interior_pinch_width_mm < min_s
            && sub.bbox_min_span_mm >= min_s
        {
            issues.push(json!({
                "code": "CONCAVE_SUBSPACE_PINCH_BELOW_MINIMUM",
                "severity": "blocking",
                "subspace_role": sub.role,
                "function": sub.function,
                "bbox_min_span_mm": sub.bbox_min_span_mm,
                "true_interior_pinch_width_mm": sub.true_interior_pinch_width_mm,
                "required_min_span_mm": min_s,
                "pinch_measurement_status": pinch_status,
                "details": format!(
                    "Concave/L-shaped {} subspace ({}) has outer bbox span {} mm but pinches internally to {} mm (< {} mm minimum; status={}).",
                    sub.role, sub.function, sub.bbox_min_span_mm, sub.true_interior_pinch_width_mm, min_s, pinch_status
                ),
            }));
        }
        if sub.area_m2 < min_a || sub.min_span_mm < min_s {
            issues.push(json!({
                "code": "SUBSPACE_BELOW_MIN_FUNCTIONAL_DIMENSIONS",
                "severity": "blocking",
                "subspace_role": sub.role,
                "function": sub.function,
                "measured_area_m2": sub.area_m2,
                "required_min_area_m2": min_a,
                "measured_min_span_mm": sub.min_span_mm,
                "required_min_span_mm": min_s,
                "details": format!(
                    "Proposed {} subspace ({}) measures {} m² (effective min span {} mm), below minimum usable threshold ({} m², {} mm).",
                    sub.role, sub.function, sub.area_m2, sub.min_span_mm, min_a, min_s
                ),
            }));
        }
    }

    if combined_ratio_pct > max_combined_pct {
        issues.push(json!({
            "code": "EXCESSIVE_FUNCTIONAL_AREA_LOSS",
            "severity": "blocking",
            "occupied_solid_wall_area_m2": occupied_solid_wall_m2,
            "walkable_door_threshold_area_m2": walkable_threshold_m2,
            "furniture_restricted_swing_area_m2": swing_clipped_m2,
            "combined_wall_and_restriction_union_m2": combined_union_m2,
            "combined_restriction_ratio_pct": combined_ratio_pct,
            "max_allowed_loss_ratio_pct": max_combined_pct,
            "details": format!(
                "Solid wall ({occupied_solid_wall_m2} m²) + threshold ({walkable_threshold_m2} m², walkable) + furniture-restricted door swing ({swing_clipped_m2} m², walkable) union = {combined_union_m2} m² ({combined_ratio_pct}% of {parent_area_m2} m²), exceeding {max_combined_pct}% limit."
            ),
        }));
    }

    let val = json!({
        "pass": issues.is_empty(),
        "boundary_verified": boundary_verified,
        "boundary_verification_status": boundary_verification_status,
        "pinch_measurement_status": pinch_status,
        "area_semantics_note": "occupied_solid_wall_area_m2 is truly unusable solid masonry floor; walkable_door_threshold_area_m2 and furniture_restricted_swing_area_m2 remain walkable circulation (restricted only for fixed furniture), reported separately from solid floor loss.",
        "parent_net_area_m2": parent_area_m2,
        "occupied_solid_wall_area_m2": occupied_solid_wall_m2,
        "occupied_solid_wall_ratio_pct": solid_wall_ratio_pct,
        "walkable_door_threshold_area_m2": walkable_threshold_m2,
        "furniture_restricted_swing_area_m2": swing_clipped_m2,
        "combined_wall_and_restriction_union_m2": combined_union_m2,
        "combined_restriction_ratio_pct": combined_ratio_pct,
        "wall_masonry_area_m2": occupied_solid_wall_m2,
        "door_threshold_area_m2": walkable_threshold_m2,
        "wall_footprint_loss_m2": wall_strip_gross_m2,
        "door_swing_and_buffer_loss_m2": swing_clipped_m2,
        "total_functional_loss_m2": combined_union_m2,
        "functional_loss_ratio_pct": combined_ratio_pct,
        "primary_subspace": primary.to_public_json(),
        "secondary_subspace": secondary.to_public_json(),
        "issues": issues,
    });
    (val, primary, secondary)
}

fn check_environmental_and_design_intent(
    wall_axis: (Pt, Pt),
    host_openings: &[Value],
    env_features: &[Value],
    furniture: &[Value],
    pm: &SubspaceMeta,
    sm: &SubspaceMeta,
    scan_completeness: Option<&Value>,
) -> Value {
    let (p0, p1) = wall_axis;
    let sc_obj = scan_completeness.and_then(|v| v.as_object());

    struct ClOp {
        id: String,
        oa: Pt,
        ob: Pt,
        full_len_mm: f64,
        caps: EnvCaps,
    }
    let mut classified_ops: Vec<ClOp> = Vec::new();
    for op in host_openings {
        let Some((oa, ob)) = parse_seg(op.get("segment")) else {
            continue;
        };
        classified_ops.push(ClOp {
            id: op.get("id").and_then(|v| v.as_str()).unwrap_or("OP").to_string(),
            oa,
            ob,
            full_len_mm: r2(norm(sub(ob, oa))),
            caps: classify_opening_environmental_capabilities(op),
        });
    }

    let mut void_assessments: Vec<Value> = Vec::new();
    let mut void_verified_lower = false;
    let mut balcony_or_courtyard: Vec<String> = Vec::new();
    for ef in env_features {
        let ek = ef
            .get("kind")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_lowercase();
        let eid = ef
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or(&ek)
            .to_string();
        if ["balcony", "courtyard", "void", "atrium", "garden", "skylight", "loggia"]
            .iter()
            .any(|t| ek.contains(t))
        {
            balcony_or_courtyard.push(eid.clone());
        }
        if ek.contains("void") || ek.contains("atrium") || ek.contains("skylight") {
            let v_status = if ef.get("void_capped").and_then(|v| v.as_bool()) == Some(true)
                || ef
                    .get("serves_lower_floors_ventilation")
                    .and_then(|v| v.as_bool())
                    == Some(false)
            {
                "absent_capped"
            } else if ef
                .get("serves_lower_floors_ventilation")
                .and_then(|v| v.as_bool())
                == Some(true)
            {
                let prov = ef
                    .get("provenance")
                    .or_else(|| ef.get("evidence_source"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("user_or_test_supplied");
                let st = if matches!(
                    prov,
                    "auto_detected_from_cad" | "section_verified" | "architect_confirmed"
                ) {
                    "verified"
                } else {
                    "supplied_unverified_by_section"
                };
                void_verified_lower = true;
                st
            } else {
                "unknown_requires_section_verification"
            };
            void_assessments.push(json!({
                "feature_id": eid,
                "kind": ek,
                "lower_floor_ventilation_status": v_status,
                "provenance": ef.get("provenance").or_else(|| ef.get("evidence_source")).and_then(|v| v.as_str()).unwrap_or("unspecified"),
            }));
        }
    }

    let parent_dl_mm = r2(classified_ops
        .iter()
        .filter(|i| i.caps.daylight == "present")
        .map(|i| i.full_len_mm)
        .sum());
    let parent_vent_mm = r2(classified_ops
        .iter()
        .filter(|i| i.caps.ventilation == "present")
        .map(|i| i.full_len_mm)
        .sum());
    let parent_view_mm = r2(classified_ops
        .iter()
        .filter(|i| i.caps.view == "present")
        .map(|i| i.full_len_mm)
        .sum());
    let has_any_non_interior_op = classified_ops
        .iter()
        .any(|i| i.caps.scope != "interior_only");

    let openings_scan_status = sc_obj
        .and_then(|m| m.get("openings_scan_status"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            if has_any_non_interior_op {
                "complete_verified".into()
            } else {
                "unverified_no_exterior_openings_detected".into()
            }
        });
    let dossier_checked = sc_obj.and_then(|m| m.get("dossier_checked")).and_then(|v| v.as_bool());
    let unrecognized_gaps = sc_obj
        .and_then(|m| m.get("unrecognized_wall_gaps_count"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let no_ext_verified = sc_obj
        .and_then(|m| m.get("no_exterior_opening_verified"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let data_trunc = sc_obj
        .and_then(|m| m.get("data_truncated"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let scan_complete_clean =
        openings_scan_status == "complete_verified" && unrecognized_gaps == 0 && !data_trunc;
    let missing_state_token = if openings_scan_status == "not_checked"
        || (dossier_checked == Some(false) && !has_any_non_interior_op && !no_ext_verified)
    {
        "not_checked"
    } else {
        "unknown"
    };

    let agg_subspace_env = |meta: &SubspaceMeta| -> Value {
        let mut dl_mm = 0.0;
        let mut vent_mm = 0.0;
        let mut view_mm = 0.0;
        let mut dl_unk = false;
        let mut vent_unk = false;
        let mut view_unk = false;
        let mut explicit_fixed_vent_absent = false;
        let mut per_op: Vec<Value> = Vec::new();

        for item in &classified_ops {
            if item.caps.scope == "interior_only" {
                continue;
            }
            let seg_mm = analytic_segment_length_in_halfplane(
                item.oa,
                item.ob,
                meta.hp_origin,
                meta.hp_normal,
                &meta.polygon,
            );
            if seg_mm < 1.0 {
                continue;
            }
            match item.caps.daylight {
                "present" => dl_mm += seg_mm,
                "unknown" => dl_unk = true,
                _ => {}
            }
            match item.caps.ventilation {
                "present" => vent_mm += seg_mm,
                "unknown" => vent_unk = true,
                "absent" => explicit_fixed_vent_absent = true,
                _ => {}
            }
            match item.caps.view {
                "present" => view_mm += seg_mm,
                "unknown" => view_unk = true,
                _ => {}
            }
            per_op.push(json!({
                "opening_id": item.id,
                "clipped_projection_mm": r2(seg_mm),
                "daylight": item.caps.daylight,
                "ventilation": item.caps.ventilation,
                "view": item.caps.view,
                "scope": item.caps.scope,
            }));
        }

        let dl_st = if dl_mm >= 100.0 {
            "present"
        } else if dl_unk {
            "unknown"
        } else if no_ext_verified || (parent_dl_mm >= 100.0 && scan_complete_clean) {
            "absent"
        } else {
            missing_state_token
        };

        let vent_st = if vent_mm >= 100.0 {
            "present"
        } else if explicit_fixed_vent_absent && !vent_unk && unrecognized_gaps == 0 {
            "absent"
        } else if vent_unk {
            "unknown"
        } else if no_ext_verified || (parent_vent_mm >= 100.0 && scan_complete_clean) {
            "absent"
        } else {
            missing_state_token
        };

        let view_st = if view_mm >= 100.0 {
            "present"
        } else if view_unk {
            "unknown"
        } else if no_ext_verified || (parent_view_mm >= 100.0 && scan_complete_clean) {
            "absent"
        } else {
            missing_state_token
        };

        json!({
            "daylight_status": dl_st,
            "ventilation_status": vent_st,
            "view_status": view_st,
            "daylight_projection_mm": r2(dl_mm),
            "ventilation_projection_mm": r2(vent_mm),
            "view_projection_mm": r2(view_mm),
            "openings": per_op,
        })
    };

    let prim_env = agg_subspace_env(pm);
    let sec_env = agg_subspace_env(sm);

    let mut hard_issues: Vec<Value> = Vec::new();
    let mut unverified_notes: Vec<Value> = Vec::new();

    if unrecognized_gaps > 0 {
        unverified_notes.push(json!({
            "code": "UNRECOGNIZED_PERIMETER_WALL_GAPS_DETECTED",
            "unrecognized_wall_gaps_count": unrecognized_gaps,
            "details": format!(
                "Detected {unrecognized_gaps} unrecognized perimeter wall gap(s) without MCP openings; environmental scan is incomplete — missing windows cannot be treated as absent."
            ),
        }));
    }

    for (role_lbl, env_s) in [("primary", &prim_env), ("secondary", &sec_env)] {
        let dl_st = env_s.get("daylight_status").and_then(|v| v.as_str()).unwrap_or("unknown");
        let vent_st = env_s.get("ventilation_status").and_then(|v| v.as_str()).unwrap_or("unknown");
        if dl_st == "absent" {
            hard_issues.push(json!({
                "code": "SUBSPACE_LACKS_NATURAL_LIGHT_OR_VENTILATION",
                "sub_code": "SUBSPACE_LACKS_NATURAL_DAYLIGHT",
                "severity": "blocking",
                "subspace_role": role_lbl,
                "daylight_projection_mm": env_s.get("daylight_projection_mm").cloned().unwrap_or(json!(0.0)),
                "details": format!(
                    "Verified lack of natural daylight in {role_lbl} subspace (0 mm exterior daylight; parent={parent_dl_mm} mm, no_exterior_opening_verified={no_ext_verified})."
                ),
            }));
        } else if matches!(dl_st, "unknown" | "not_checked") {
            unverified_notes.push(json!({
                "code": "SUBSPACE_DAYLIGHT_UNVERIFIED_UNKNOWN",
                "subspace_role": role_lbl,
                "status": dl_st,
                "details": format!(
                    "Daylight in {role_lbl} subspace is '{dl_st}' (openings_scan_status={openings_scan_status}, dossier_checked={dossier_checked:?}); cannot treat as absent or pass."
                ),
            }));
        }

        if vent_st == "absent" {
            hard_issues.push(json!({
                "code": "SUBSPACE_LACKS_NATURAL_VENTILATION",
                "severity": "blocking",
                "subspace_role": role_lbl,
                "ventilation_projection_mm": env_s.get("ventilation_projection_mm").cloned().unwrap_or(json!(0.0)),
                "daylight_status": dl_st,
                "details": format!(
                    "Verified lack of operable natural ventilation in {role_lbl} subspace (daylight={dl_st}, ventilation=absent — e.g. fixed glazing only or verified windowless enclosure)."
                ),
            }));
        } else if matches!(vent_st, "unknown" | "not_checked") {
            unverified_notes.push(json!({
                "code": "SUBSPACE_VENTILATION_UNVERIFIED_UNKNOWN",
                "subspace_role": role_lbl,
                "status": vent_st,
                "details": format!(
                    "Natural ventilation in {role_lbl} subspace is '{vent_st}' (unknown/not_checked != present and != absent); verify from elevation/window schedule."
                ),
            }));
        }
    }

    let mut bisected_set: BTreeSet<String> = BTreeSet::new();
    let mut view_rays_blocked = 0usize;
    let mut view_rays_total = 0usize;
    let ext_view_ops: Vec<&ClOp> = classified_ops
        .iter()
        .filter(|i| {
            i.caps.scope != "interior_only"
                && (i.caps.daylight == "present" || i.caps.view == "present")
        })
        .collect();

    for item in &ext_view_ops {
        let op_u = unit(sub(item.ob, item.oa));
        if item.full_len_mm > 200.0 {
            for ep in [p0, p1] {
                if dist_pt_seg(ep, item.oa, item.ob) <= 40.0 {
                    let proj = dot(sub(ep, item.oa), op_u);
                    if proj > 80.0 && proj < item.full_len_mm - 80.0 {
                        bisected_set.insert(item.id.clone());
                    }
                }
            }
            if segs_intersect(p0, p1, item.oa, item.ob, 1e-6) {
                bisected_set.insert(item.id.clone());
            }
        }
    }

    if let Some(prim_fx) = furniture.iter().find(|fx| {
        let k = fx.get("kind").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
        k.contains("bed") || k.contains("sofa")
    }) {
        if let Some(fp) = furniture_center(prim_fx) {
            for item in &ext_view_ops {
                let in_prim = analytic_segment_length_in_halfplane(
                    item.oa,
                    item.ob,
                    pm.hp_origin,
                    pm.hp_normal,
                    &pm.polygon,
                );
                if in_prim < 100.0 && !bisected_set.contains(&item.id) {
                    continue;
                }
                for frac in [0.25, 0.5, 0.75] {
                    let target = add(item.oa, scale(sub(item.ob, item.oa), frac));
                    view_rays_total += 1;
                    if segs_intersect(fp, target, p0, p1, 1e-6) {
                        view_rays_blocked += 1;
                    }
                }
            }
        }
    }

    let bisected_openings: Vec<String> = bisected_set.into_iter().collect();
    if !bisected_openings.is_empty() || (view_rays_total > 0 && view_rays_blocked > 0) {
        hard_issues.push(json!({
            "code": "DESIGN_INTENT_VIEW_AND_DAYLIGHT_DEGRADED",
            "severity": "blocking",
            "bisected_openings": bisected_openings,
            "view_rays_blocked": view_rays_blocked,
            "view_rays_total": view_rays_total,
            "adjacent_environmental_features": balcony_or_courtyard,
            "void_assessments": void_assessments,
            "details": format!(
                "Opaque partition degrades existing architectural design intent: bisects glazing/view opening(s) {bisected_openings:?} and blocks {view_rays_blocked}/{view_rays_total} view rays."
            ),
        }));
    }

    let mut issues = hard_issues.clone();
    if !unverified_notes.is_empty() {
        let codes: Vec<String> = unverified_notes
            .iter()
            .filter_map(|n| n.get("code").and_then(|v| v.as_str()).map(|s| s.to_string()))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        issues.push(json!({
            "code": "ENVIRONMENTAL_DATA_UNVERIFIED_CANNOT_AUTHORIZE_WRITE",
            "severity": "blocking",
            "unverified_codes": codes,
            "openings_scan_status": openings_scan_status,
            "dossier_checked": dossier_checked,
            "details": "Required daylight/ventilation verification is incomplete ('unknown' or 'not_checked'); cannot report environmental PASS or authorize CAD write until exterior openings and operability are verified.",
        }));
    }

    let env_verif_status = if !hard_issues.is_empty() {
        "failed"
    } else if !unverified_notes.is_empty() {
        "unverified_insufficient_data"
    } else {
        "verified_pass"
    };

    json!({
        "pass": env_verif_status == "verified_pass",
        "environmental_verification_status": env_verif_status,
        "scan_completeness": {
            "openings_scan_status": openings_scan_status,
            "dossier_checked": dossier_checked,
            "unrecognized_wall_gaps_count": unrecognized_gaps,
            "no_exterior_opening_verified": no_ext_verified,
            "exterior_classification_verified": sc_obj.and_then(|m| m.get("exterior_classification_verified")).cloned().unwrap_or(Value::Null),
        },
        "measurement_meaning": "2d_plan_projection_only_not_operable_vent_area",
        "analytic_tolerance_mm": 0.01,
        "parent_daylight_opening_mm": parent_dl_mm,
        "parent_ventilation_opening_mm": parent_vent_mm,
        "parent_view_opening_mm": parent_view_mm,
        "primary_subspace_daylight_mm": prim_env.get("daylight_projection_mm").cloned().unwrap_or(json!(0.0)),
        "secondary_subspace_daylight_mm": sec_env.get("daylight_projection_mm").cloned().unwrap_or(json!(0.0)),
        "primary_subspace_env": prim_env,
        "secondary_subspace_env": sec_env,
        "bisected_openings": bisected_openings,
        "view_rays_blocked": view_rays_blocked,
        "view_rays_total": view_rays_total,
        "adjacent_environmental_features": balcony_or_courtyard,
        "void_assessments": void_assessments,
        "void_serves_lower_floors_detected": void_verified_lower,
        "unverified_environmental_claims": unverified_notes,
        "issues": issues,
    })
}

/// Capabilities 5 & 6 (Furniture Planning & Minimal Intervention):
/// 100% rotation/translation/mirror-invariant non-invasive furniture placement scanner.
pub fn evaluate_non_invasive_furniture_zones(
    scenario: &Value,
    target_size_mm: (f64, f64),
    chair_clearance_mm: f64,
    step_mm: f64,
    enforce_chair_glazing_clearance: bool,
) -> Value {
    let (w_desk, d_desk) = target_size_mm;
    let c_clr = chair_clearance_mm;

    let raw_intent = scenario.get("user_intent").cloned().unwrap_or(Value::Null);
    let user_intent = raw_intent
        .as_str()
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty());

    let intent_valid = user_intent
        .as_deref()
        .is_some_and(|i| VALID_USER_INTENTS.contains(&i));
    if !intent_valid {
        return json!({
            "evaluated_target_size_mm": [w_desk, d_desk],
            "evaluated_chair_clearance_mm": c_clr,
            "enforce_chair_glazing_clearance": enforce_chair_glazing_clearance,
            "user_intent": raw_intent,
            "design_proposal_allowed": false,
            "blocked_by_user_intent": true,
            "rejection_reason_code": "USER_INTENT_MISSING_OR_UNKNOWN",
            "feasible_non_invasive_exists": false,
            "candidates_tested": 0,
            "valid_candidate_count": 0,
            "rejected_total_count": 0,
            "rejected_by_reason_counts": {},
            "best_candidate": Value::Null,
            "top_candidates": [],
            "rejected_or_penalized_door_zone_candidates": [],
            "rejected_chair_glazing_overlap_candidates": [],
            "rejected_unclassified_polyline_candidates": [],
            "light_rearrangement_observations": [],
            "occupied_solid_wall_area_m2": 0.0,
            "wall_area_loss_m2": 0.0,
        });
    }
    let ui_str = user_intent.as_deref().unwrap();
    if matches!(ui_str, "read_audit_only" | "fix_cad_error") {
        return json!({
            "evaluated_target_size_mm": [w_desk, d_desk],
            "evaluated_chair_clearance_mm": c_clr,
            "enforce_chair_glazing_clearance": enforce_chair_glazing_clearance,
            "user_intent": ui_str,
            "design_proposal_allowed": false,
            "blocked_by_user_intent": true,
            "rejection_reason_code": "USER_INTENT_FORBIDS_DESIGN_CHANGE",
            "feasible_non_invasive_exists": false,
            "candidates_tested": 0,
            "valid_candidate_count": 0,
            "rejected_total_count": 0,
            "rejected_by_reason_counts": {},
            "best_candidate": Value::Null,
            "top_candidates": [],
            "rejected_or_penalized_door_zone_candidates": [],
            "rejected_chair_glazing_overlap_candidates": [],
            "rejected_unclassified_polyline_candidates": [],
            "light_rearrangement_observations": [],
            "occupied_solid_wall_area_m2": 0.0,
            "wall_area_loss_m2": 0.0,
        });
    }

    let room_poly = parse_poly(scenario.get("room_polygon"));
    let empty = Vec::new();
    let host_walls = scenario
        .get("host_solid_walls")
        .and_then(|v| v.as_array())
        .unwrap_or(&empty);
    let host_ops = scenario
        .get("host_openings")
        .and_then(|v| v.as_array())
        .unwrap_or(&empty);
    let furn = scenario
        .get("furniture")
        .and_then(|v| v.as_array())
        .unwrap_or(&empty);

    let mut room_diag = 0.0_f64;
    for i in 0..room_poly.len() {
        for j in (i + 1)..room_poly.len() {
            room_diag = room_diag.max(norm(sub(room_poly[i], room_poly[j])));
        }
    }
    if room_diag < 1.0 {
        room_diag = 5000.0;
    }

    let mut entrance_swings: Vec<(String, Vec<Pt>, Pt)> = Vec::new();
    let mut glazing_ops: Vec<(String, Pt, Pt, Pt)> = Vec::new();
    let mut operable_strips: Vec<(String, Vec<(Pt, Pt)>)> = Vec::new();

    for op in host_ops {
        let op_id = op
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("OP")
            .to_string();
        let op_k = op
            .get("kind")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_lowercase();
        let is_ent = op
            .get("role")
            .and_then(|v| v.as_str())
            .is_some_and(|r| r.eq_ignore_ascii_case("room_entrance"));
        let Some((oa, ob)) = parse_seg(op.get("segment")) else {
            if is_ent {
                let swp = parse_poly(op.get("swing_polygon"));
                if swp.len() >= 3 {
                    let c = poly_centroid(&swp);
                    entrance_swings.push((op_id, swp, c));
                }
            }
            continue;
        };
        let ou = unit(sub(ob, oa));
        let omid = scale(add(oa, ob), 0.5);
        if is_ent {
            let swp = {
                let sp = parse_poly(op.get("swing_polygon"));
                if sp.len() >= 3 {
                    sp
                } else {
                    let mut on = perp(ou);
                    if !point_in_poly(add(omid, scale(on, 100.0)), &room_poly) {
                        on = (-on.0, -on.1);
                    }
                    let ow = norm(sub(ob, oa));
                    vec![oa, ob, add(ob, scale(on, ow)), add(oa, scale(on, ow))]
                }
            };
            entrance_swings.push((op_id.clone(), swp, omid));
        }
        let caps = classify_opening_environmental_capabilities(op);
        let is_operable_strip = caps.ventilation != "absent"
            || (op_k.contains("slid") && op.get("operable").and_then(|v| v.as_bool()) != Some(false));
        let op_segs: Vec<(Pt, Pt)> = if let Some(arr) = op.get("operable_segments").and_then(|v| v.as_array()) {
            arr.iter().filter_map(|s| parse_seg(Some(s))).collect()
        } else if is_operable_strip && (caps.scope != "interior_only" || op_k.contains("slid")) {
            vec![(oa, ob)]
        } else {
            vec![]
        };
        if !op_segs.is_empty() {
            operable_strips.push((op_id.clone(), op_segs));
        }
        if caps.scope != "interior_only"
            && (caps.daylight == "present" || caps.view == "present" || caps.ventilation == "present")
        {
            glazing_ops.push((op_id, oa, ob, ou));
        }
    }

    let mut furn_polys: Vec<(String, Vec<Pt>, bool)> = Vec::new();
    let mut furn_segs: Vec<(String, Pt, Pt, bool)> = Vec::new();
    let mut front_clearances: Vec<(String, Vec<Pt>)> = Vec::new();
    let mut media_units: Vec<(String, Vec<Pt>, Pt)> = Vec::new();
    let mut bed_center: Option<Pt> = None;
    let mut tv_center: Option<Pt> = None;

    for fx in furn {
        let fid = fx
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("FX")
            .to_string();
        let fk = fx
            .get("kind")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_lowercase();
        let is_uncl_pl = matches!(
            fk.as_str(),
            "unclassified_furniture_polyline" | "wall_ledge_or_console_unclassified"
        );
        let mut first_vp: Vec<Pt> = Vec::new();
        if let Some(arr) = fx.get("visible_polygons").and_then(|v| v.as_array()) {
            for fp in arr {
                let pts = parse_poly(Some(fp));
                if pts.len() >= 3 {
                    if first_vp.is_empty() {
                        first_vp = pts.clone();
                    }
                    furn_polys.push((fid.clone(), pts, is_uncl_pl));
                }
            }
        }
        if let Some(arr) = fx.get("visible_segments").and_then(|v| v.as_array()) {
            for vs in arr {
                if let Some((sa, sb)) = parse_seg(Some(vs)) {
                    furn_segs.push((fid.clone(), sa, sb, is_uncl_pl));
                }
            }
        }
        let fcp = parse_poly(fx.get("front_clearance_polygon"));
        if fcp.len() >= 3 {
            front_clearances.push((fid.clone(), fcp));
        }
        if let Some(fc) = furniture_center(fx) {
            if fk.contains("bed") && bed_center.is_none() {
                bed_center = Some(fc);
            }
            if ["tv", "console", "media", "shelf"].iter().any(|t| fk.contains(t)) {
                if tv_center.is_none() && fk.contains("tv") {
                    tv_center = Some(fc);
                }
                media_units.push((fid, first_vp, fc));
            }
        }
    }

    let mut valid_candidates: Vec<Value> = Vec::new();
    let mut rejected_door_zone: Vec<Value> = Vec::new();
    let mut rejected_glazing_chair: Vec<Value> = Vec::new();
    let mut rejected_unclassified_poly: Vec<Value> = Vec::new();
    let mut reason_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut total_tested = 0usize;

    for sw in host_walls {
        let Some((wa, wb)) = parse_seg(sw.get("segment")) else {
            continue;
        };
        let l = norm(sub(wb, wa));
        if l + 1e-3 < w_desk {
            continue;
        }
        let u = unit(sub(wb, wa));
        let mut n_in = perp(u);
        let wmid = scale(add(wa, wb), 0.5);
        if !point_in_poly(add(wmid, scale(n_in, 50.0)), &room_poly) {
            n_in = (-n_in.0, -n_in.1);
        }

        let slack = (l - w_desk).max(0.0);
        let ts: Vec<f64> = if slack <= 1.0 {
            vec![0.0]
        } else {
            let k = ((slack / step_mm.max(10.0)).round() as usize).max(1);
            (0..=k).map(|i| slack * i as f64 / k as f64).collect()
        };

        for t in ts {
            total_tested += 1;
            let p0 = add(wa, scale(u, t));
            let p1 = add(p0, scale(u, w_desk));
            let p2 = add(p1, scale(n_in, d_desk));
            let p3 = add(p0, scale(n_in, d_desk));
            let desk_poly = vec![p0, p1, p2, p3];
            let desk_center = poly_centroid(&desk_poly);

            let c0 = p3;
            let c1 = p2;
            let c2 = add(c1, scale(n_in, c_clr));
            let c3 = add(c0, scale(n_in, c_clr));
            let chair_poly = vec![c0, c1, c2, c3];

            if !desk_poly
                .iter()
                .chain(chair_poly.iter())
                .all(|&p| point_in_poly(p, &room_poly))
            {
                *reason_counts.entry("OUTSIDE_ROOM_POLYGON".into()).or_insert(0) += 1;
                continue;
            }

            let mut hit_furn = false;
            for (fid, fp, is_uncl) in &furn_polys {
                let ov_d = poly_overlap_area(&desk_poly, fp);
                let ov_c = poly_overlap_area(&chair_poly, fp);
                if ov_d > 100.0 || ov_c > 500.0 {
                    hit_furn = true;
                    let r_code = if *is_uncl {
                        "UNCLASSIFIED_FURNITURE_POLYLINE_OBSTRUCTION"
                    } else {
                        "FURNITURE_COLLISION"
                    };
                    *reason_counts.entry(r_code.into()).or_insert(0) += 1;
                    if *is_uncl {
                        rejected_unclassified_poly.push(json!({
                            "wall_id": sw.get("id").cloned().unwrap_or(Value::Null),
                            "furniture_id": fid,
                            "desk_center": [r1(desk_center.0), r1(desk_center.1)],
                            "desk_overlap_mm2": r1(ov_d),
                            "chair_overlap_mm2": r1(ov_c),
                            "reason": r_code,
                        }));
                    }
                    break;
                }
            }
            if !hit_furn {
                for (fid, sa, sb, is_uncl) in &furn_segs {
                    if *is_uncl && seg_intersects_poly(*sa, *sb, &desk_poly) {
                        hit_furn = true;
                        *reason_counts
                            .entry("UNCLASSIFIED_FURNITURE_POLYLINE_OBSTRUCTION".into())
                            .or_insert(0) += 1;
                        rejected_unclassified_poly.push(json!({
                            "wall_id": sw.get("id").cloned().unwrap_or(Value::Null),
                            "furniture_id": fid,
                            "desk_center": [r1(desk_center.0), r1(desk_center.1)],
                            "reason": "UNCLASSIFIED_FURNITURE_POLYLINE_OBSTRUCTION",
                        }));
                        break;
                    }
                }
            }
            if hit_furn {
                continue;
            }

            if front_clearances
                .iter()
                .any(|(_, fcp)| poly_overlap_area(&desk_poly, fcp) > 100.0)
            {
                *reason_counts
                    .entry("WARDROBE_FRONT_CLEARANCE_OBSTRUCTED".into())
                    .or_insert(0) += 1;
                continue;
            }

            let mut door_conflict = false;
            for (eid, swp, _) in &entrance_swings {
                let ov_d = poly_overlap_area(&desk_poly, swp);
                let ov_c = poly_overlap_area(&chair_poly, swp);
                if ov_d > 100.0 || ov_c > 100.0 {
                    door_conflict = true;
                    *reason_counts
                        .entry("DOOR_SWING_OR_ENTRY_ZONE_CONFLICT".into())
                        .or_insert(0) += 1;
                    rejected_door_zone.push(json!({
                        "wall_id": sw.get("id").cloned().unwrap_or(Value::Null),
                        "desk_center": [r1(desk_center.0), r1(desk_center.1)],
                        "reason": "DOOR_SWING_OR_ENTRY_ZONE_CONFLICT",
                        "entrance_id": eid,
                        "overlap_mm2": r1(ov_d + ov_c),
                    }));
                    break;
                }
            }
            if door_conflict {
                continue;
            }

            let mut blocks_glazing_desk = false;
            let mut chair_glazing_ov_max = 0.0_f64;
            let mut chair_glazing_hit_id: Option<String> = None;
            'op_loop: for (gid, op_segs) in &operable_strips {
                for &(soa, sob) in op_segs {
                    let olen = norm(sub(sob, soa));
                    if olen < 100.0 {
                        continue;
                    }
                    let sou = unit(sub(sob, soa));
                    let mut on = perp(sou);
                    let omid = scale(add(soa, sob), 0.5);
                    if !point_in_poly(add(omid, scale(on, 50.0)), &room_poly) {
                        on = (-on.0, -on.1);
                    }
                    let g0 = add(soa, scale(sou, 20.0));
                    let g1 = add(sob, scale(sou, -20.0));
                    let g_strip = vec![g0, g1, add(g1, scale(on, 250.0)), add(g0, scale(on, 250.0))];
                    if poly_overlap_area(&desk_poly, &g_strip) > 100.0 {
                        blocks_glazing_desk = true;
                        break 'op_loop;
                    }
                    let ch_ov = poly_overlap_area(&chair_poly, &g_strip);
                    if ch_ov > chair_glazing_ov_max {
                        chair_glazing_ov_max = ch_ov;
                        chair_glazing_hit_id = Some(gid.clone());
                    }
                }
            }
            if blocks_glazing_desk {
                *reason_counts
                    .entry("DESK_BLOCKS_OPERABLE_GLAZING_STRIP".into())
                    .or_insert(0) += 1;
                continue;
            }
            if enforce_chair_glazing_clearance && chair_glazing_ov_max > 100.0 {
                *reason_counts
                    .entry("CHAIR_ZONE_OVERLAPS_OPERABLE_GLAZING_STRIP".into())
                    .or_insert(0) += 1;
                rejected_glazing_chair.push(json!({
                    "wall_id": sw.get("id").cloned().unwrap_or(Value::Null),
                    "opening_id": chair_glazing_hit_id,
                    "desk_center": [r1(desk_center.0), r1(desk_center.1)],
                    "chair_glazing_overlap_mm2": r1(chair_glazing_ov_max),
                    "chair_glazing_overlap_m2": r4(chair_glazing_ov_max / 1e6),
                    "conflict_kind": "operating_zone_overlap_while_seated_not_static_physical_clash",
                    "reason": "CHAIR_ZONE_OVERLAPS_OPERABLE_GLAZING_STRIP",
                }));
                continue;
            }

            if let (Some(bc), Some(tc)) = (bed_center, tv_center) {
                if seg_intersects_poly(bc, tc, &desk_poly) {
                    *reason_counts
                        .entry("CUTS_TV_BED_SIGHTLINE".into())
                        .or_insert(0) += 1;
                    continue;
                }
            }

            let (best_dl_dist, score_daylight) = if !glazing_ops.is_empty() {
                let mut best_d = 1e9_f64;
                let mut best_side_bonus = 0.0_f64;
                for &(_, oa, ob, ou) in &glazing_ops {
                    let d_dl = dist_pt_seg(desk_center, oa, ob);
                    if d_dl < best_d {
                        best_d = d_dl;
                        let du_abs = dot(u, ou).abs();
                        let ortho = if du_abs < 0.35 {
                            1.0 - (du_abs / 0.35).min(1.0)
                        } else {
                            0.0
                        };
                        best_side_bonus = 10.0 * ortho * (1.0 - d_dl / 2500.0).max(0.0);
                    }
                }
                (
                    Some(best_d),
                    40.0 * (1.0 - best_d / room_diag.max(1.0)).max(0.0) + best_side_bonus,
                )
            } else {
                (None, 20.0)
            };

            let (min_entry_dist, score_quiet) = if !entrance_swings.is_empty() {
                let md = entrance_swings
                    .iter()
                    .map(|(_, _, emid)| norm(sub(desk_center, *emid)))
                    .fold(f64::INFINITY, f64::min);
                (Some(md), 30.0 * (md / (room_diag * 0.75).max(1.0)).min(1.0))
            } else {
                (None, 15.0)
            };

            let mut score_continuity = 0.0_f64;
            for (_, mp, mc) in &media_units {
                if dist_pt_seg(*mc, wa, wb) <= 450.0 {
                    let q_pts: &[Pt] = if mp.is_empty() { std::slice::from_ref(mc) } else { mp };
                    let mut gap = 2000.0_f64;
                    for &p in &desk_poly {
                        for &q in q_pts {
                            gap = gap.min(norm(sub(p, q)));
                        }
                    }
                    score_continuity = score_continuity.max(15.0 * (1.0 - gap / 1500.0).max(0.0));
                }
            }

            let score_ergo = if !furn_polys.is_empty() {
                let ce_list = poly_edges(&chair_poly);
                let mut min_fx_d = 500.0_f64;
                for &(c0, c1) in &ce_list {
                    for (_, fp, _) in &furn_polys {
                        for (f0, f1) in poly_edges(fp) {
                            min_fx_d = min_fx_d.min(dist_seg_seg(c0, c1, f0, f1));
                        }
                    }
                }
                5.0 * (min_fx_d / 400.0).min(1.0)
            } else {
                5.0
            };

            let total_score = r2(score_daylight + score_quiet + score_continuity + score_ergo);
            valid_candidates.push(json!({
                "wall_id": sw.get("id").cloned().unwrap_or(Value::Null),
                "desk_size_mm": [w_desk, d_desk],
                "chair_clearance_mm": c_clr,
                "desk_polygon": desk_poly.iter().map(|p| json!([r1(p.0), r1(p.1)])).collect::<Vec<_>>(),
                "chair_clearance_polygon": chair_poly.iter().map(|p| json!([r1(p.0), r1(p.1)])).collect::<Vec<_>>(),
                "desk_center": [r1(desk_center.0), r1(desk_center.1)],
                "chair_glazing_overlap_mm2": r1(chair_glazing_ov_max),
                "occupied_solid_wall_area_m2": 0.0,
                "wall_area_loss_m2": 0.0,
                "intervention_level": 1,
                "daylight_distance_mm": best_dl_dist.map(r1),
                "entrance_distance_mm": min_entry_dist.map(r1),
                "ranking_score_note": "Relative geometric heuristic ranking score only; NOT a probability of architectural approval.",
                "score_breakdown": {
                    "daylight_and_view": r2(score_daylight),
                    "quiet_zone": r2(score_quiet),
                    "furniture_continuity": r2(score_continuity),
                    "ergonomic_clearance": r2(score_ergo),
                },
                "total_score": total_score,
            }));
        }
    }

    valid_candidates.sort_by(|a, b| {
        let g = |v: &Value, k: &str| v.get(k).and_then(|x| x.as_f64()).unwrap_or(0.0);
        let gb = |v: &Value, k: &str| {
            v.get("score_breakdown")
                .and_then(|s| s.get(k))
                .and_then(|x| x.as_f64())
                .unwrap_or(0.0)
        };
        g(b, "total_score")
            .total_cmp(&g(a, "total_score"))
            .then_with(|| gb(b, "daylight_and_view").total_cmp(&gb(a, "daylight_and_view")))
            .then_with(|| gb(b, "quiet_zone").total_cmp(&gb(a, "quiet_zone")))
            .then_with(|| gb(b, "furniture_continuity").total_cmp(&gb(a, "furniture_continuity")))
    });

    // Level-2 lateral shift evaluation ONLY when bed vs nightstand components & opposite-side clearances are verified!
    let mut rearrangement_notes: Vec<Value> = Vec::new();
    for fx in furn {
        let is_movable_bed = fx.get("movable").and_then(|v| v.as_bool()) == Some(true)
            && fx
                .get("kind")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_lowercase()
                .contains("bed");
        if is_movable_bed && !glazing_ops.is_empty() {
            let comps = fx.get("components").and_then(|v| v.as_array());
            let Some(comps) = comps.filter(|a| !a.is_empty()) else {
                rearrangement_notes.push(json!({
                    "furniture_id": fx.get("id").cloned().unwrap_or(Value::Null),
                    "shift_feasibility": "unverified_merged_block_bbox_requires_component_decomposition",
                    "shift_recommended": false,
                    "observation": format!(
                        "{} lacks decomposed bed-frame vs nightstand components; do NOT propose moving furniture from a merged block bounding box without checking nightstands, wardrobe swing, and both sides of the bed.",
                        fx.get("id").and_then(|v| v.as_str()).unwrap_or("BED")
                    ),
                }));
                continue;
            };
            let bed_frames: Vec<&Value> = comps
                .iter()
                .filter(|c| {
                    c.get("role")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_lowercase()
                        .contains("bed")
                })
                .collect();
            let nightstands: Vec<&Value> = comps
                .iter()
                .filter(|c| {
                    let r = c.get("role").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
                    r.contains("nightstand") || r.contains("tab")
                })
                .collect();
            let Some(bf0) = bed_frames.first() else {
                continue;
            };
            let bf_poly = parse_poly(bf0.get("polygon"));
            let mut bed_frame_glaz_mm = f64::INFINITY;
            for (e0, e1) in poly_edges(&bf_poly) {
                for &(_, oa, ob, _) in &glazing_ops {
                    bed_frame_glaz_mm = bed_frame_glaz_mm.min(dist_seg_seg(e0, e1, oa, ob));
                }
            }
            let all_comp_polys: Vec<Vec<Pt>> = comps
                .iter()
                .map(|c| parse_poly(c.get("polygon")))
                .filter(|p| p.len() >= 3)
                .collect();
            let opp_margin_mm: Option<f64> = if !front_clearances.is_empty() && !all_comp_polys.is_empty() {
                let mut mn = f64::INFINITY;
                for cp in &all_comp_polys {
                    for (e0, e1) in poly_edges(cp) {
                        for (_, fcp) in &front_clearances {
                            for (f0, f1) in poly_edges(fcp) {
                                mn = mn.min(dist_seg_seg(e0, e1, f0, f1));
                            }
                        }
                    }
                }
                Some(mn)
            } else {
                None
            };
            let ns_glaz_gaps: Vec<Value> = nightstands
                .iter()
                .filter_map(|ns| {
                    let np = parse_poly(ns.get("polygon"));
                    if np.len() < 3 {
                        return None;
                    }
                    let mut g = f64::INFINITY;
                    for (e0, e1) in poly_edges(&np) {
                        for &(_, oa, ob, _) in &glazing_ops {
                            g = g.min(dist_seg_seg(e0, e1, oa, ob));
                        }
                    }
                    Some(json!({
                        "component_id": ns.get("id").cloned().unwrap_or(Value::Null),
                        "glazing_gap_mm": r1(g),
                    }))
                })
                .collect();
            let can_shift =
                bed_frame_glaz_mm < 600.0 && opp_margin_mm.is_none_or(|m| m >= 150.0);
            rearrangement_notes.push(json!({
                "furniture_id": fx.get("id").cloned().unwrap_or(Value::Null),
                "bed_frame_glazing_gap_mm": r1(bed_frame_glaz_mm),
                "nightstand_glazing_gaps": ns_glaz_gaps,
                "opposite_wardrobe_clearance_margin_mm": opp_margin_mm.map(r1),
                "shift_feasibility": if can_shift { "feasible_after_component_check" } else { "blocked_or_insufficient_opposite_clearance" },
                "shift_recommended": can_shift,
                "observation": format!(
                    "Decomposed {}: main bed frame is {:.1} mm from glazing; margin to opposite wardrobe clearance zone is {} mm.",
                    fx.get("id").and_then(|v| v.as_str()).unwrap_or("BED"),
                    r1(bed_frame_glaz_mm),
                    opp_margin_mm.map(|m| format!("{:.1}", r1(m))).unwrap_or_else(|| "unknown".into())
                ),
            }));
        }
    }

    let rejected_total: usize = reason_counts.values().sum();
    let best_cand = valid_candidates.first().cloned().unwrap_or(Value::Null);
    let top_cands: Vec<Value> = valid_candidates.iter().take(3).cloned().collect();
    let rej_door: Vec<Value> = rejected_door_zone.into_iter().take(10).collect();
    let rej_glaz: Vec<Value> = rejected_glazing_chair.into_iter().take(10).collect();
    let rej_uncl: Vec<Value> = rejected_unclassified_poly.into_iter().take(10).collect();

    let mut rc_map = Map::new();
    for (k, v) in reason_counts {
        rc_map.insert(k, json!(v));
    }

    json!({
        "evaluated_target_size_mm": [w_desk, d_desk],
        "evaluated_chair_clearance_mm": c_clr,
        "enforce_chair_glazing_clearance": enforce_chair_glazing_clearance,
        "feasible_non_invasive_exists": !valid_candidates.is_empty(),
        "candidates_tested": total_tested,
        "valid_candidate_count": valid_candidates.len(),
        "rejected_total_count": rejected_total,
        "rejected_by_reason_counts": Value::Object(rc_map),
        "best_candidate": best_cand,
        "top_candidates": top_cands,
        "rejected_or_penalized_door_zone_candidates": rej_door,
        "rejected_chair_glazing_overlap_candidates": rej_glaz,
        "rejected_unclassified_polyline_candidates": rej_uncl,
        "light_rearrangement_observations": rearrangement_notes,
        "occupied_solid_wall_area_m2": 0.0,
        "wall_area_loss_m2": 0.0,
    })
}

/// Master MCP-layer fail-closed pre-write geometric & architectural feasibility verifier.
pub fn evaluate_partition_feasibility(
    scenario: &Value,
    target_desk_size_mm: (f64, f64),
    chair_clearance_mm: f64,
    enforce_chair_glazing_clearance: bool,
) -> Result<Value, String> {
    let room_poly = parse_poly(scenario.get("room_polygon"));
    if room_poly.len() < 3 {
        return Err("scenario.room_polygon must have at least 3 [x, y] vertices".into());
    }
    let empty = Vec::new();
    let host_walls = scenario
        .get("host_solid_walls")
        .and_then(|v| v.as_array())
        .unwrap_or(&empty);
    let host_ops = scenario
        .get("host_openings")
        .and_then(|v| v.as_array())
        .unwrap_or(&empty);
    let env_feats = scenario
        .get("environmental_features")
        .and_then(|v| v.as_array())
        .unwrap_or(&empty);
    let furn = scenario
        .get("furniture")
        .and_then(|v| v.as_array())
        .unwrap_or(&empty);
    let prop = scenario
        .get("proposal")
        .ok_or_else(|| "scenario.proposal is required for partition feasibility evaluation".to_string())?;
    let wall_axis = parse_seg(prop.get("wall_axis_segment"))
        .ok_or_else(|| "proposal.wall_axis_segment must be [[x1,y1],[x2,y2]]".to_string())?;

    let raw_intent = scenario.get("user_intent").cloned().unwrap_or(Value::Null);
    let user_intent = raw_intent
        .as_str()
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty());
    let existing_fn = scenario
        .get("existing_room_function")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unspecified".into());
    let secondary_fn = prop
        .get("secondary_space_function")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unspecified".into());

    // Capability 1 (User Intent): Fail-closed gate FIRST!
    let mut intent_issues: Vec<Value> = Vec::new();
    let mut min_int_issues: Vec<Value> = Vec::new();
    let mut design_proposal_allowed = false;
    let mut room_split_authorized = false;
    let mut recommended_level: i32;

    let intent_valid = user_intent
        .as_deref()
        .is_some_and(|i| VALID_USER_INTENTS.contains(&i));
    if !intent_valid {
        intent_issues.push(json!({
            "code": "USER_INTENT_MISSING_OR_UNKNOWN",
            "severity": "blocking",
            "supplied_user_intent": raw_intent,
            "details": format!(
                "User intent is missing or unrecognized ({raw_intent}). Clarify explicit intent {:?} before proposing or planning any modification.",
                VALID_USER_INTENTS
            ),
        }));
        recommended_level = 0;
    } else {
        match user_intent.as_deref().unwrap() {
            "read_audit_only" | "fix_cad_error" => {
                let ui = user_intent.as_deref().unwrap();
                intent_issues.push(json!({
                    "code": "USER_INTENT_FORBIDS_DESIGN_CHANGE",
                    "severity": "blocking",
                    "user_intent": ui,
                    "details": format!(
                        "User intent '{ui}' permits inspection or scoped CAD defect repair only; generating design proposals, furniture alternatives, or partitions is forbidden."
                    ),
                }));
                recommended_level = 0;
            }
            "add_secondary_function_same_room" => {
                design_proposal_allowed = true;
                room_split_authorized = false;
                intent_issues.push(json!({
                    "code": "USER_INTENT_DOES_NOT_AUTHORIZE_ROOM_SPLIT",
                    "severity": "blocking",
                    "user_intent": "add_secondary_function_same_room",
                    "details": "User intent 'add_secondary_function_same_room' does NOT authorize erecting an enclosed partition wall (even if no non-invasive desk spot fits; ask the user before proposing room splitting).",
                }));
                recommended_level = 1;
            }
            _ => {
                design_proposal_allowed = true;
                room_split_authorized = true;
                recommended_level = 4;
            }
        }
    }

    let thickness = prop
        .get("wall_thickness_mm")
        .and_then(|v| v.as_f64())
        .unwrap_or(200.0);
    let door_seg = parse_seg(prop.get("door_opening_segment"));
    let swing_pt = prop.get("door_swing_target_point").and_then(parse_pt);
    let desk_poly_vec = parse_poly(prop.get("proposed_workspace_desk_polygon"));
    let desk_poly = if desk_poly_vec.len() >= 3 {
        Some(desk_poly_vec.as_slice())
    } else {
        None
    };

    let split_geom = split_wall_and_door(wall_axis, door_seg, thickness);
    let wsegs = split_geom
        .get("wall_segments")
        .and_then(|v| v.as_array())
        .unwrap_or(&empty);
    let door_th = split_geom.get("door_threshold");

    let wall_ends_audit = check_wall_ends(wall_axis, thickness, host_walls, host_ops, 30.0);
    let furn_audit = check_furniture_visible_geometry(wsegs, furn);
    let door_audit = check_door_assembly(door_th, prop.get("door_spec"), thickness, swing_pt, furn);
    let circ_audit = check_continuous_circulation(
        &room_poly,
        wsegs,
        door_th,
        host_ops,
        furn,
        desk_poly,
        50.0,
        600.0,
    );
    let usab_audit = check_privacy_and_sightline(
        wall_axis,
        host_ops,
        furn,
        prop.get("pass_through_privacy_confirmed")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
    );

    let scan_comp = scenario
        .get("scan_completeness")
        .or_else(|| scenario.get("environmental_evidence_state"));
    // Fail-closed: NEVER silently default missing/null boundary_verified to true!
    let bnd_verified: Option<bool> = scenario
        .get("boundary_verified")
        .and_then(|v| v.as_bool())
        .or_else(|| {
            scan_comp
                .and_then(|sc| sc.get("boundary_verified"))
                .and_then(|v| v.as_bool())
        });

    let (func_audit_pub, prim_meta, sec_meta) = check_functional_area(
        &room_poly,
        wall_axis,
        thickness,
        &split_geom,
        prop,
        furn,
        &existing_fn,
        &secondary_fn,
        bnd_verified,
    );
    let env_audit = check_environmental_and_design_intent(
        wall_axis,
        host_ops,
        env_feats,
        furn,
        &prim_meta,
        &sec_meta,
        scan_comp,
    );
    let band_scan = scan_parallel_feasible_band(scenario, 50.0);

    let mut non_inv_plan: Option<Value> = None;
    if design_proposal_allowed {
        let nip = evaluate_non_invasive_furniture_zones(
            scenario,
            target_desk_size_mm,
            chair_clearance_mm,
            50.0,
            enforce_chair_glazing_clearance,
        );
        if user_intent.as_deref() == Some("add_secondary_function_same_room") {
            if nip.get("feasible_non_invasive_exists").and_then(|v| v.as_bool()) == Some(true) {
                recommended_level = 1;
                min_int_issues.push(json!({
                    "code": "MINIMAL_INTERVENTION_PREFERS_NON_INVASIVE_LAYOUT",
                    "severity": "blocking",
                    "recommended_intervention_level": 1,
                    "evaluated_desk_size_mm": [target_desk_size_mm.0, target_desk_size_mm.1],
                    "avoided_solid_wall_area_m2": func_audit_pub.get("occupied_solid_wall_area_m2").cloned().unwrap_or(json!(0.0)),
                    "avoided_combined_restriction_union_m2": func_audit_pub.get("combined_wall_and_restriction_union_m2").cloned().unwrap_or(json!(0.0)),
                    "best_non_invasive_desk_center": nip.get("best_candidate").and_then(|b| b.get("desk_center")).cloned().unwrap_or(Value::Null),
                    "details": format!(
                        "User intent 'add_secondary_function_same_room' can be satisfied via Level-1 non-invasive furniture placement ([{}, {}] mm, 0 m² solid wall); erecting an enclosed partition is unnecessary.",
                        target_desk_size_mm.0, target_desk_size_mm.1
                    ),
                }));
            } else {
                let any_shift = nip
                    .get("light_rearrangement_observations")
                    .and_then(|v| v.as_array())
                    .is_some_and(|arr| {
                        arr.iter()
                            .any(|o| o.get("shift_recommended").and_then(|v| v.as_bool()) == Some(true))
                    });
                recommended_level = if any_shift { 2 } else { 0 };
            }
        }
        non_inv_plan = Some(nip);
    }

    let user_intent_audit = json!({
        "pass": intent_issues.is_empty(),
        "user_intent": user_intent,
        "design_proposal_allowed": design_proposal_allowed,
        "design_mutation_requested": room_split_authorized,
        "clarification_required": !intent_valid,
        "issues": intent_issues,
    });
    let minimal_intervention_audit = json!({
        "pass": min_int_issues.is_empty(),
        "intervention_ladder": [
            "Level 0: Keep existing drawing unchanged (read/audit only or clarification needed)",
            "Level 1: Add compact furniture with zero relocation and 0 m² solid wall",
            "Level 2: Light rearrangement of movable furniture verified against component & opposite clearances",
            "Level 3: Reversible open shelving / light visual screen preserving daylight & view",
            "Level 4: Enclosed partition wall (only if explicitly requested and all 6 gates pass)",
        ],
        "recommended_level": recommended_level,
        "non_invasive_furniture_evaluation": non_inv_plan,
        "issues": min_int_issues,
    });

    let mut geometric_issues: Vec<Value> = Vec::new();
    for (src, key) in [
        (&wall_ends_audit, "issues"),
        (&furn_audit, "clashes"),
        (&door_audit, "issues"),
        (&circ_audit, "issues"),
        (&usab_audit, "issues"),
        (&func_audit_pub, "issues"),
        (&env_audit, "issues"),
    ] {
        if let Some(arr) = src.get(key).and_then(|v| v.as_array()) {
            geometric_issues.extend(arr.iter().cloned());
        }
    }

    let mut rejection_reasons: Vec<Value> = Vec::new();
    rejection_reasons.extend(intent_issues.iter().cloned());
    rejection_reasons.extend(min_int_issues.iter().cloned());
    rejection_reasons.extend(geometric_issues.iter().cloned());

    let geometric_feasible = geometric_issues.is_empty();
    let feasible = rejection_reasons.is_empty();
    let cad_write_allowed = feasible && room_split_authorized;

    let non_invasive_alternative: Value = if !design_proposal_allowed {
        Value::Null
    } else if !feasible {
        let best_ni = minimal_intervention_audit
            .get("non_invasive_furniture_evaluation")
            .and_then(|n| n.get("best_candidate"))
            .filter(|v| !v.is_null());
        if let Some(b) = best_ni {
            json!(format!(
                "Minimal-intervention Level 1 candidate ([{}, {}] mm, 0 m² solid wall, heuristic_rank_score={}): wall '{}' (center={}, daylight_dist={} mm, entry_dist={} mm); confirm with architect before modifying DWG.",
                target_desk_size_mm.0,
                target_desk_size_mm.1,
                b.get("total_score").unwrap_or(&json!(0)),
                b.get("wall_id").and_then(|v| v.as_str()).unwrap_or("WALL"),
                b.get("desk_center").unwrap_or(&Value::Null),
                b.get("daylight_distance_mm").unwrap_or(&Value::Null),
                b.get("entrance_distance_mm").unwrap_or(&Value::Null),
            ))
        } else {
            json!("No conflict-free Level-1 non-invasive placement found for the tested furniture size; keep existing room unchanged and request architect clarification before proposing any wall or furniture relocation.")
        }
    } else {
        Value::Null
    };

    let collision_ok = wall_ends_audit.get("pass").and_then(|v| v.as_bool()) == Some(true)
        && furn_audit.get("pass").and_then(|v| v.as_bool()) == Some(true)
        && door_audit.get("pass").and_then(|v| v.as_bool()) == Some(true);
    let usability_ok = circ_audit.get("all_paths_clear").and_then(|v| v.as_bool()) == Some(true)
        && usab_audit.get("pass").and_then(|v| v.as_bool()) == Some(true)
        && func_audit_pub.get("pass").and_then(|v| v.as_bool()) == Some(true)
        && env_audit.get("pass").and_then(|v| v.as_bool()) == Some(true)
        && user_intent_audit.get("pass").and_then(|v| v.as_bool()) == Some(true)
        && minimal_intervention_audit.get("pass").and_then(|v| v.as_bool()) == Some(true);

    Ok(json!({
        "feasible": feasible,
        "allow_write": cad_write_allowed,
        "permissions": {
            "geometric_feasibility": if geometric_feasible { "PASS" } else { "FAIL" },
            "design_proposal_allowed": design_proposal_allowed,
            "cad_write_allowed": cad_write_allowed,
        },
        "recommended_action": if cad_write_allowed { "ALLOW_DRAFT_PROPOSAL_ON_SEPARATE_COPY" } else { "KEEP_EXISTING_STATE" },
        "non_invasive_alternative": non_invasive_alternative,
        "rejection_count": rejection_reasons.len(),
        "rejection_reasons": rejection_reasons,
        "responsibility_boundary": {
            "layer": "mcp_geometry_measurement_and_verification",
            "mcp_owns": [
                "cad_data_extraction",
                "visible_block_geometry_expansion",
                "geometry_measurement",
                "collision_and_clearance_verification",
                "quantitative_environmental_and_area_metrics",
                "transactional_cad_execution_and_rollback",
            ],
            "skill_owns": [
                "user_intent_classification",
                "architectural_reasoning_and_option_selection",
                "design_intent_preservation",
                "minimal_intervention_strategy_selection",
                "architect_confirmation_gating",
            ],
        },
        "user_intent_audit": user_intent_audit,
        "functional_area_audit": func_audit_pub,
        "environmental_and_design_intent_audit": env_audit,
        "minimal_intervention_audit": minimal_intervention_audit,
        "split_geometry": split_geom,
        "wall_ends_audit": wall_ends_audit,
        "furniture_visible_geometry_audit": furn_audit,
        "door_assembly_audit": door_audit,
        "circulation_audit": circ_audit,
        "usability_and_privacy_audit": usab_audit,
        "feasible_band_scan": band_scan,
        "separated_verdicts": {
            "cad_write_verdict": if cad_write_allowed { "ELIGIBLE_FOR_DRAFT_WRITE" } else { "BLOCKED_BEFORE_WRITE" },
            "collision_verdict": if collision_ok { "PASS" } else { "FAIL" },
            "usability_and_circulation_verdict": if usability_ok { "PASS" } else { "FAIL" },
            "data_provenance_verdict": if cad_write_allowed { "DESIGN_PROPOSAL_SEPARATED" } else { "EXISTING_STATE_PRESERVED_UNMODIFIED" },
            "architectural_approval_verdict": if cad_write_allowed { "PENDING_ARCHITECT_SIGN_OFF" } else { "REJECTED_AUTO_PREWRITE" },
        },
    }))
}
