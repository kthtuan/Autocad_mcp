//! Canonical MCP `recognize_architectural_plan` -> Audit & Feasibility Scenario Adapter.
//!
//! 1-to-1 Rust port of the Python reference (`scripts/mcp_plan_adapter.py`):
//! - Preserves exact MCP schema fields (`opening_kind`, `opening_role`, `bounds`, `closure_line`,
//!   `door_assembly`, `door_metrics`, `provenance.handle`, `provenance.block_instance_path`,
//!   `source_evidence`, and `stable_target_id`).
//! - NEVER defaults missing/unknown openings to `swing_door`, `room_entrance`, `angle=0°`,
//!   or `is_exterior=false`.
//! - Separates `verified_cad_wall_entity` (from real `walls[]` with CAD handles) from
//!   `derived_from_room_boundary`.
//! - Audits EVERY opening in scope (`opening_audit_ledger[]`) by geometry + wall barriers,
//!   never blindly pulling an opening into a room solely by `adjacent_space_ids`.
//! - Audits room boundary integrity (grid raster stair-stepping, balcony/wet-room leak,
//!   and unrecognized perimeter wall gaps).
//! - Zero hardcoded project names, coordinates, or handles.

use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

type Pt = (f64, f64);

fn r1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

fn r2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn r3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

fn r4(v: f64) -> f64 {
    (v * 10000.0).round() / 10000.0
}

fn signed_poly_area(poly: &[Pt]) -> f64 {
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
    s * 0.5
}

fn poly_area(poly: &[Pt]) -> f64 {
    signed_poly_area(poly).abs()
}

fn ensure_ccw(poly: &[Pt]) -> Vec<Pt> {
    let mut out = poly.to_vec();
    if signed_poly_area(&out) < 0.0 {
        out.reverse();
    }
    out
}

fn clip_poly_by_convex_ccw(subject: &[Pt], clip_ccw: &[Pt]) -> Vec<Pt> {
    if subject.len() < 3 || clip_ccw.len() < 3 {
        return vec![];
    }
    let mut out = subject.to_vec();
    let m = clip_ccw.len();
    for i in 0..m {
        let c0 = clip_ccw[i];
        let c1 = clip_ccw[(i + 1) % m];
        let ex = c1.0 - c0.0;
        let ey = c1.1 - c0.1;
        if ex.hypot(ey) < 1e-9 {
            continue;
        }
        let inp = out;
        out = Vec::new();
        if inp.is_empty() {
            break;
        }
        let inside = |p: Pt| ex * (p.1 - c0.1) - ey * (p.0 - c0.0) >= -1e-6;
        let k = inp.len();
        for j in 0..k {
            let s = inp[j];
            let e = inp[(j + 1) % k];
            let ds = ex * (s.1 - c0.1) - ey * (s.0 - c0.0);
            let de = ex * (e.1 - c0.1) - ey * (e.0 - c0.0);
            let s_in = inside(s);
            let e_in = inside(e);
            if s_in {
                out.push(s);
            }
            if s_in != e_in && (ds - de).abs() > 1e-12 {
                let t = (ds / (ds - de)).clamp(0.0, 1.0);
                out.push((s.0 + t * (e.0 - s.0), s.1 + t * (e.1 - s.1)));
            }
        }
    }
    out
}

fn audit_wall_alignment(
    rpts: &[Pt],
    verified_walls: &[Value],
    raw_columns: &[Value],
    accepted_openings: &[Value],
    alignment_tolerance_mm: f64,
) -> Value {
    if rpts.len() < 3 {
        return json!({
            "alignment_tolerance_mm": alignment_tolerance_mm,
            "verified_reference_walls_count": 0,
            "verified_reference_columns_count": 0,
            "verified_reference_openings_count": 0,
            "total_perimeter_mm": 0.0,
            "aligned_perimeter_mm": 0.0,
            "aligned_perimeter_ratio": 0.0,
            "max_edge_deviation_mm": Value::Null,
            "unaligned_edges_count": 0,
            "unaligned_edge_details": [],
            "wall_inner_face_intrusion_edges_count": 0,
            "max_wall_intrusion_mm": 0.0,
            "wall_overlap_area_m2": 0.0,
            "intrusion_details": [],
            "alignment_status": "insufficient_verified_references",
        });
    }

    let rx0 = rpts.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
    let ry0 = rpts.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
    let rx1 = rpts.iter().map(|p| p.0).fold(f64::NEG_INFINITY, f64::max);
    let ry1 = rpts.iter().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max);
    let rcenter = (0.5 * (rx0 + rx1), 0.5 * (ry0 + ry1));

    struct IntrudedWall {
        a: Pt,
        u: Pt,
        n: Pt,
        len: f64,
        ht: f64,
        side_sign: f64,
    }

    let mut ref_face_segments: Vec<(Pt, Pt)> = Vec::new();
    let mut intruded_walls: Vec<IntrudedWall> = Vec::new();
    let mut intrusion_details: Vec<Value> = Vec::new();
    let mut max_wall_intrusion_mm = 0.0_f64;
    let mut wall_overlap_area_mm2 = 0.0_f64;
    let mut ver_wall_cnt = 0usize;

    for vw in verified_walls {
        if vw.get("structural_support_verified").and_then(|v| v.as_bool()) != Some(true) {
            continue;
        }
        let seg_pts: Option<(Pt, Pt)> = vw
            .get("segment")
            .and_then(|v| v.as_array())
            .and_then(|arr| {
                if arr.len() < 2 {
                    return None;
                }
                let p0 = arr[0].as_array()?;
                let p1 = arr[1].as_array()?;
                if p0.len() < 2 || p1.len() < 2 {
                    return None;
                }
                Some((
                    (p0[0].as_f64()?, p0[1].as_f64()?),
                    (p1[0].as_f64()?, p1[1].as_f64()?),
                ))
            });
        let bb_arr: Option<[f64; 4]> = vw
            .get("bounds_xy")
            .and_then(|v| v.as_array())
            .and_then(|b| {
                if b.len() < 4 {
                    return None;
                }
                Some([b[0].as_f64()?, b[1].as_f64()?, b[2].as_f64()?, b[3].as_f64()?])
            });
        let thk = vw
            .get("thickness_mm")
            .and_then(|v| v.as_f64())
            .filter(|&x| x > 1.0)
            .unwrap_or(200.0);

        let fp_raw = extract_poly_pts(vw.get("footprint_polygon"));
        let wpoly_pts: Vec<Pt> = if fp_raw.len() >= 3 {
            ensure_ccw(&fp_raw.iter().map(|p| (p[0], p[1])).collect::<Vec<_>>())
        } else if let Some((a, b)) = seg_pts {
            let l = dist(a, b);
            if l > 1.0 {
                let ux = (b.0 - a.0) / l;
                let uy = (b.1 - a.1) / l;
                let nx = -uy;
                let ny = ux;
                let ht = thk * 0.5;
                ensure_ccw(&[
                    (a.0 - nx * ht, a.1 - ny * ht),
                    (b.0 - nx * ht, b.1 - ny * ht),
                    (b.0 + nx * ht, b.1 + ny * ht),
                    (a.0 + nx * ht, a.1 + ny * ht),
                ])
            } else if let Some([x0, y0, x1, y1]) = bb_arr {
                ensure_ccw(&[(x0, y0), (x1, y0), (x1, y1), (x0, y1)])
            } else {
                continue;
            }
        } else if let Some([x0, y0, x1, y1]) = bb_arr {
            ensure_ccw(&[(x0, y0), (x1, y0), (x1, y1), (x0, y1)])
        } else {
            continue;
        };

        ver_wall_cnt += 1;
        for i in 0..wpoly_pts.len() {
            ref_face_segments.push((wpoly_pts[i], wpoly_pts[(i + 1) % wpoly_pts.len()]));
        }

        let (wa, wb) = if let Some((a, b)) = seg_pts {
            (a, b)
        } else if let Some([x0, y0, x1, y1]) = bb_arr {
            if (x1 - x0) >= (y1 - y0) {
                ((x0, 0.5 * (y0 + y1)), (x1, 0.5 * (y0 + y1)))
            } else {
                ((0.5 * (x0 + x1), y0), (0.5 * (x0 + x1), y1))
            }
        } else {
            continue;
        };
        let wlen = dist(wa, wb);
        if wlen < 1.0 {
            continue;
        }
        let wu = ((wb.0 - wa.0) / wlen, (wb.1 - wa.1) / wlen);
        let wn = (-wu.1, wu.0);
        let ht = thk * 0.5;

        let clipped = clip_poly_by_convex_ccw(rpts, &wpoly_pts);
        let ov_mm2 = poly_area(&clipped);
        if ov_mm2 > 500.0 && clipped.len() >= 3 {
            let mut s_min = f64::INFINITY;
            let mut s_max = f64::NEG_INFINITY;
            let mut d_min = f64::INFINITY;
            let mut d_max = f64::NEG_INFINITY;
            for &cp in &clipped {
                let dx = cp.0 - wa.0;
                let dy = cp.1 - wa.1;
                let sv = dx * wu.0 + dy * wu.1;
                let dv = dx * wn.0 + dy * wn.1;
                s_min = s_min.min(sv);
                s_max = s_max.max(sv);
                d_min = d_min.min(dv);
                d_max = d_max.max(dv);
            }
            let span_s = s_max - s_min;
            let span_d = d_max - d_min;
            if span_d > alignment_tolerance_mm && span_s > alignment_tolerance_mm {
                wall_overlap_area_mm2 += ov_mm2;
                if span_d > max_wall_intrusion_mm {
                    max_wall_intrusion_mm = span_d;
                }
                let wmid = (0.5 * (wa.0 + wb.0), 0.5 * (wa.1 + wb.1));
                let probe_pos = (wmid.0 + wn.0 * (ht + 150.0), wmid.1 + wn.1 * (ht + 150.0));
                let probe_neg = (wmid.0 - wn.0 * (ht + 150.0), wmid.1 - wn.1 * (ht + 150.0));
                let in_pos = point_in_poly(probe_pos, rpts);
                let in_neg = point_in_poly(probe_neg, rpts);
                let side_sign = if in_pos && !in_neg {
                    1.0
                } else if in_neg && !in_pos {
                    -1.0
                } else if (rcenter.0 - wmid.0) * wn.0 + (rcenter.1 - wmid.1) * wn.1 >= 0.0 {
                    1.0
                } else {
                    -1.0
                };
                intruded_walls.push(IntrudedWall {
                    a: wa,
                    u: wu,
                    n: wn,
                    len: wlen,
                    ht,
                    side_sign,
                });
                intrusion_details.push(json!({
                    "wall_id": vw.get("id").cloned().unwrap_or(Value::Null),
                    "source_handles": vw.get("source_handles").cloned().unwrap_or(json!([])),
                    "max_intrusion_mm": r1(span_d),
                    "overlap_area_m2": r4(ov_mm2 / 1e6),
                }));
            }
        }
    }

    let mut ver_col_cnt = 0usize;
    for col in raw_columns {
        let (chnds, _, _) = extract_provenance_handles(col);
        if chnds.is_empty() {
            continue;
        }
        let cpoly_raw = extract_poly_pts(col.get("footprint_polygon"));
        let cpoly_pts: Vec<Pt> = if cpoly_raw.len() >= 3 {
            cpoly_raw.iter().map(|p| (p[0], p[1])).collect()
        } else if let Some([cx0, cy0, cx1, cy1]) = extract_bounds_xy(col) {
            vec![(cx0, cy0), (cx1, cy0), (cx1, cy1), (cx0, cy1)]
        } else {
            continue;
        };
        let cx0 = cpoly_pts.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
        let cy0 = cpoly_pts.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
        let cx1 = cpoly_pts.iter().map(|p| p.0).fold(f64::NEG_INFINITY, f64::max);
        let cy1 = cpoly_pts.iter().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max);
        if cx1 < rx0 - 450.0 || cx0 > rx1 + 450.0 || cy1 < ry0 - 450.0 || cy0 > ry1 + 450.0 {
            continue;
        }
        ver_col_cnt += 1;
        for i in 0..cpoly_pts.len() {
            ref_face_segments.push((cpoly_pts[i], cpoly_pts[(i + 1) % cpoly_pts.len()]));
        }
    }

    let mut ver_op_cnt = 0usize;
    for op in accepted_openings {
        let has_h = op
            .get("source_handles")
            .and_then(|v| v.as_array())
            .is_some_and(|a| !a.is_empty());
        if !has_h {
            continue;
        }
        let Some(seg) = op.get("segment").and_then(|v| v.as_array()) else {
            continue;
        };
        if seg.len() < 2 {
            continue;
        }
        let (Some(sa), Some(sb)) = (seg[0].as_array(), seg[1].as_array()) else {
            continue;
        };
        if sa.len() < 2 || sb.len() < 2 {
            continue;
        }
        let (Some(oax), Some(oay), Some(obx), Some(oby)) =
            (sa[0].as_f64(), sa[1].as_f64(), sb[0].as_f64(), sb[1].as_f64())
        else {
            continue;
        };
        let oa = (oax, oay);
        let ob = (obx, oby);
        let olen = dist(oa, ob);
        if olen < 1.0 {
            continue;
        }
        ver_op_cnt += 1;
        ref_face_segments.push((oa, ob));
        let depth_opt = op
            .get("frame_depth_mm")
            .and_then(|v| v.as_f64())
            .filter(|&d| (40.0..=250.0).contains(&d))
            .or_else(|| {
                op.get("bounds_xy")
                    .and_then(|v| v.as_array())
                    .and_then(|b| {
                        if b.len() < 4 {
                            return None;
                        }
                        let dx = (b[2].as_f64()? - b[0].as_f64()?).abs();
                        let dy = (b[3].as_f64()? - b[1].as_f64()?).abs();
                        let short_s = dx.min(dy);
                        let long_s = dx.max(dy);
                        if long_s >= short_s * 1.4 && (40.0..=250.0).contains(&short_s) {
                            Some(short_s)
                        } else {
                            None
                        }
                    })
            });
        if let Some(d_mm) = depth_opt {
            let ou = ((ob.0 - oa.0) / olen, (ob.1 - oa.1) / olen);
            let mut on = (-ou.1, ou.0);
            let omid = (0.5 * (oa.0 + ob.0), 0.5 * (oa.1 + ob.1));
            if (rcenter.0 - omid.0) * on.0 + (rcenter.1 - omid.1) * on.1 < 0.0 {
                on = (-on.0, -on.1);
            }
            let hd = d_mm * 0.5;
            ref_face_segments.push((
                (oa.0 + on.0 * hd, oa.1 + on.1 * hd),
                (ob.0 + on.0 * hd, ob.1 + on.1 * hd),
            ));
        }
    }

    let mut total_perim = 0.0_f64;
    let mut aligned_perim = 0.0_f64;
    let mut global_max_dev = 0.0_f64;
    let mut unaligned_edges_cnt = 0usize;
    let mut unaligned_edge_details: Vec<Value> = Vec::new();
    let mut intrusion_edges_cnt = 0usize;

    for i in 0..rpts.len() {
        let e0 = rpts[i];
        let e1 = rpts[(i + 1) % rpts.len()];
        let elen = dist(e0, e1);
        if elen < 1.0 {
            continue;
        }
        total_perim += elen;
        let k = ((elen / 100.0).ceil() as usize).max(1);
        let sw = elen / (k as f64);
        let mut edge_aligned = 0.0_f64;
        let mut edge_max_dev = 0.0_f64;
        let mut edge_protrudes = false;

        for s in 0..k {
            let t = (s as f64 + 0.5) / (k as f64);
            let m = (e0.0 + t * (e1.0 - e0.0), e0.1 + t * (e1.1 - e0.1));
            let d_face = if ref_face_segments.is_empty() {
                f64::INFINITY
            } else {
                ref_face_segments
                    .iter()
                    .map(|&(sa, sb)| dist_pt_seg(m, sa, sb))
                    .fold(f64::INFINITY, f64::min)
            };
            let mut pt_protrudes = false;
            for iw in &intruded_walls {
                let dx = m.0 - iw.a.0;
                let dy = m.1 - iw.a.1;
                let s_proj = dx * iw.u.0 + dy * iw.u.1;
                if s_proj >= -alignment_tolerance_mm && s_proj <= iw.len + alignment_tolerance_mm {
                    let d_proj = dx * iw.n.0 + dy * iw.n.1;
                    let intr = iw.side_sign * iw.ht - iw.side_sign * d_proj;
                    if intr > alignment_tolerance_mm && intr <= 2.0 * iw.ht + alignment_tolerance_mm {
                        pt_protrudes = true;
                        break;
                    }
                }
            }
            if pt_protrudes {
                edge_protrudes = true;
            }
            if !pt_protrudes && d_face <= alignment_tolerance_mm {
                edge_aligned += sw;
            }
            if d_face > edge_max_dev {
                edge_max_dev = d_face;
            }
        }
        if edge_protrudes {
            intrusion_edges_cnt += 1;
        }
        aligned_perim += edge_aligned;
        if edge_max_dev > global_max_dev {
            global_max_dev = edge_max_dev;
        }
        if ref_face_segments.is_empty()
            || (edge_aligned / elen) < 0.75
            || edge_max_dev > alignment_tolerance_mm
            || edge_protrudes
        {
            unaligned_edges_cnt += 1;
            unaligned_edge_details.push(json!({
                "edge_index": i,
                "length_mm": r1(elen),
                "max_deviation_mm": if edge_max_dev < 1e8 { json!(r1(edge_max_dev)) } else { Value::Null },
                "unaligned_length_mm": r1((elen - edge_aligned).max(0.0)),
                "protrudes_past_wall_inner_face": edge_protrudes,
            }));
        }
    }

    let aligned_ratio = if total_perim > 1e-6 {
        r4(aligned_perim / total_perim)
    } else {
        0.0
    };
    let wall_ov_m2 = r4(wall_overlap_area_mm2 / 1e6);
    let has_intrusion = !intrusion_details.is_empty() || intrusion_edges_cnt > 0 || wall_ov_m2 > 0.02;
    let alignment_status = if ver_wall_cnt == 0 {
        "insufficient_verified_references"
    } else if has_intrusion {
        "protrudes_past_wall_inner_face"
    } else if aligned_ratio >= 0.92 && global_max_dev <= alignment_tolerance_mm {
        "aligned_to_verified_references"
    } else {
        "deviates_from_verified_references"
    };

    json!({
        "alignment_tolerance_mm": alignment_tolerance_mm,
        "verified_reference_walls_count": ver_wall_cnt,
        "verified_reference_columns_count": ver_col_cnt,
        "verified_reference_openings_count": ver_op_cnt,
        "total_perimeter_mm": r1(total_perim),
        "aligned_perimeter_mm": r1(aligned_perim),
        "aligned_perimeter_ratio": aligned_ratio,
        "max_edge_deviation_mm": if !ref_face_segments.is_empty() && global_max_dev < 1e8 { json!(r1(global_max_dev)) } else { Value::Null },
        "unaligned_edges_count": unaligned_edges_cnt,
        "unaligned_edge_details": unaligned_edge_details,
        "wall_inner_face_intrusion_edges_count": intrusion_edges_cnt.max(intrusion_details.len()),
        "max_wall_intrusion_mm": r1(max_wall_intrusion_mm),
        "wall_overlap_area_m2": wall_ov_m2,
        "intrusion_details": intrusion_details,
        "alignment_status": alignment_status,
    })
}

fn dist(a: Pt, b: Pt) -> f64 {
    (b.0 - a.0).hypot(b.1 - a.1)
}

fn dist_pt_seg(p: Pt, a: Pt, b: Pt) -> f64 {
    let vx = b.0 - a.0;
    let vy = b.1 - a.1;
    let l2 = vx * vx + vy * vy;
    if l2 < 1e-12 {
        return dist(p, a);
    }
    let t = (((p.0 - a.0) * vx + (p.1 - a.1) * vy) / l2).clamp(0.0, 1.0);
    dist(p, (a.0 + t * vx, a.1 + t * vy))
}

fn segs_intersect(a: Pt, b: Pt, c: Pt, d: Pt) -> bool {
    let ccw = |p1: Pt, p2: Pt, p3: Pt| (p2.0 - p1.0) * (p3.1 - p1.1) - (p2.1 - p1.1) * (p3.0 - p1.0);
    let d1 = ccw(a, b, c);
    let d2 = ccw(a, b, d);
    let d3 = ccw(c, d, a);
    let d4 = ccw(c, d, b);
    ((d1 > 1e-6 && d2 < -1e-6) || (d1 < -1e-6 && d2 > 1e-6))
        && ((d3 > 1e-6 && d4 < -1e-6) || (d3 < -1e-6 && d4 > 1e-6))
}

fn point_in_poly(p: Pt, poly: &[Pt]) -> bool {
    let (x, y) = p;
    let mut inside = false;
    let n = poly.len();
    for i in 0..n {
        let (x1, y1) = poly[i];
        let (x2, y2) = poly[(i + 1) % n];
        if dist_pt_seg(p, (x1, y1), (x2, y2)) <= 1.0 {
            return true;
        }
        if (y1 > y) != (y2 > y) {
            let xint = x1 + (y - y1) * (x2 - x1) / (y2 - y1);
            if x < xint {
                inside = !inside;
            }
        }
    }
    inside
}

fn extract_poly_pts(raw_poly: Option<&Value>) -> Vec<[f64; 2]> {
    let mut out: Vec<[f64; 2]> = Vec::new();
    if let Some(arr) = raw_poly.and_then(|v| v.as_array()) {
        for p in arr {
            if let Some(obj) = p.as_object() {
                if let (Some(x), Some(y)) = (
                    obj.get("x").and_then(|v| v.as_f64()),
                    obj.get("y").and_then(|v| v.as_f64()),
                ) {
                    out.push([x, y]);
                }
            } else if let Some(a) = p.as_array() {
                if a.len() >= 2 {
                    if let (Some(x), Some(y)) = (a[0].as_f64(), a[1].as_f64()) {
                        out.push([x, y]);
                    }
                }
            }
        }
    }
    if out.len() >= 2 {
        let first = out[0];
        let last = *out.last().unwrap();
        if (first[0] - last[0]).hypot(first[1] - last[1]) < 1.0 {
            out.pop();
        }
    }
    out
}

fn extract_bounds_xy(obj: &Value) -> Option<[f64; 4]> {
    let bb = obj.get("bounds").or_else(|| obj.get("bbox"))?;
    let mn = bb.get("min")?.as_object()?;
    let mx = bb.get("max")?.as_object()?;
    Some([
        mn.get("x")?.as_f64()?,
        mn.get("y")?.as_f64()?,
        mx.get("x")?.as_f64()?,
        mx.get("y")?.as_f64()?,
    ])
}

fn val_to_nonempty_str(v: Option<&Value>) -> Option<String> {
    let v = v?;
    match v {
        Value::Null => None,
        Value::String(s) => {
            let t = s.trim();
            if t.is_empty() { None } else { Some(t.to_string()) }
        }
        other => {
            let s = other.to_string();
            let t = s.trim();
            if t.is_empty() { None } else { Some(t.to_string()) }
        }
    }
}

fn extract_provenance_handles(obj: &Value) -> (Vec<String>, Vec<String>, Vec<Value>) {
    let mut handles: Vec<String> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut add_h = |v: Option<&Value>| {
        if let Some(s) = val_to_nonempty_str(v) {
            if seen.insert(s.clone()) {
                handles.push(s);
            }
        }
    };

    let prov = obj.get("provenance");
    let mut block_paths: Vec<String> = Vec::new();
    if let Some(p) = prov.and_then(|v| v.as_object()) {
        add_h(p.get("handle"));
        add_h(p.get("source_entity_handle"));
        if let Some(bp) = p.get("block_instance_path") {
            if let Some(arr) = bp.as_array() {
                for x in arr {
                    if let Some(s) = val_to_nonempty_str(Some(x)) {
                        block_paths.push(s);
                    }
                }
            } else if let Some(s) = val_to_nonempty_str(Some(bp)) {
                block_paths.push(s);
            }
        }
    }

    if let Some(stid) = obj.get("stable_target_id").and_then(|v| v.as_object()) {
        add_h(stid.get("handle"));
        if block_paths.is_empty() {
            if let Some(bp2) = stid.get("block_instance_path") {
                if let Some(arr) = bp2.as_array() {
                    for x in arr {
                        if let Some(s) = val_to_nonempty_str(Some(x)) {
                            block_paths.push(s);
                        }
                    }
                } else if let Some(s) = val_to_nonempty_str(Some(bp2)) {
                    block_paths.push(s);
                }
            }
        }
    }

    if let Some(arr) = obj.get("source_handles").and_then(|v| v.as_array()) {
        for h in arr {
            add_h(Some(h));
        }
    }
    if let Some(arr) = obj.get("source_refs").and_then(|v| v.as_array()) {
        for r in arr {
            if let Some(ro) = r.as_object() {
                add_h(ro.get("handle"));
                add_h(ro.get("source_entity_handle"));
            }
        }
    }

    let mut ev_list: Vec<Value> = Vec::new();
    if let Some(arr) = obj.get("source_evidence").and_then(|v| v.as_array()) {
        for item in arr {
            if item.is_object() {
                ev_list.push(item.clone());
                add_h(item.get("handle"));
            }
        }
    }
    if let Some(p) = prov.and_then(|v| v.as_object()) {
        if let Some(h) = val_to_nonempty_str(p.get("handle")) {
            let bn = p
                .get("block_name")
                .filter(|v| !v.is_null())
                .or_else(|| obj.get("block_name"))
                .cloned()
                .unwrap_or(Value::Null);
            ev_list.push(json!({
                "role": "primary_geometry",
                "handle": h,
                "layer": p.get("layer").cloned().unwrap_or(Value::Null),
                "block_name": bn,
                "is_from_xref": p.get("is_from_xref").and_then(|v| v.as_bool()).unwrap_or(false),
                "block_instance_path": block_paths,
            }));
        }
    }
    if let Some(mh) = val_to_nonempty_str(obj.get("mark_source_handle")) {
        ev_list.push(json!({
            "role": "opening_mark",
            "handle": mh,
            "project_mark": obj.get("project_mark").cloned().unwrap_or(Value::Null),
            "mark_status": obj.get("mark_status").cloned().unwrap_or(Value::Null),
        }));
    }

    (handles, block_paths, ev_list)
}

fn wall_axis_from_raw(raw_wall: &Value) -> Option<[[f64; 2]; 2]> {
    let fp = extract_poly_pts(raw_wall.get("footprint_polygon"));
    let mut bb = extract_bounds_xy(raw_wall);
    if bb.is_none() && !fp.is_empty() {
        let mut x0 = f64::INFINITY;
        let mut y0 = f64::INFINITY;
        let mut x1 = f64::NEG_INFINITY;
        let mut y1 = f64::NEG_INFINITY;
        for p in &fp {
            x0 = x0.min(p[0]);
            y0 = y0.min(p[1]);
            x1 = x1.max(p[0]);
            y1 = y1.max(p[1]);
        }
        bb = Some([x0, y0, x1, y1]);
    }
    let [x0, y0, x1, y1] = bb?;
    let dx = x1 - x0;
    let dy = y1 - y0;
    if dx.max(dy) < 10.0 {
        return None;
    }
    if dx >= dy {
        let ym = r2(0.5 * (y0 + y1));
        Some([[r2(x0), ym], [r2(x1), ym]])
    } else {
        let xm = r2(0.5 * (x0 + x1));
        Some([[xm, r2(y0)], [xm, r2(y1)]])
    }
}

fn extract_opening_segment(
    raw_op: &Value,
    verified_walls: &[Value],
) -> (Option<[[f64; 2]; 2]>, &'static str, &'static str, Option<f64>) {
    // 1. Exact measured closure_line (supports arbitrary rotation & mirror!)
    if let Some(cl) = raw_op.get("closure_line").filter(|v| v.is_array()) {
        let pts = extract_poly_pts(Some(cl));
        if pts.len() >= 2 && dist((pts[0][0], pts[0][1]), (pts[1][0], pts[1][1])) >= 50.0 {
            let ang = r2(
                (pts[1][1] - pts[0][1])
                    .atan2(pts[1][0] - pts[0][0])
                    .to_degrees()
                    .rem_euclid(180.0),
            );
            return (Some([pts[0], pts[1]]), "mcp_closure_line", "measured_exact", Some(ang));
        }
    }

    // 2. Explicit start / end points
    if let (Some(s), Some(e)) = (
        raw_op.get("start").and_then(|v| v.as_object()),
        raw_op.get("end").and_then(|v| v.as_object()),
    ) {
        if let (Some(sx), Some(sy), Some(ex), Some(ey)) = (
            s.get("x").and_then(|v| v.as_f64()),
            s.get("y").and_then(|v| v.as_f64()),
            e.get("x").and_then(|v| v.as_f64()),
            e.get("y").and_then(|v| v.as_f64()),
        ) {
            if dist((sx, sy), (ex, ey)) >= 50.0 {
                let ang = r2((ey - sy).atan2(ex - sx).to_degrees().rem_euclid(180.0));
                return (Some([[sx, sy], [ex, ey]]), "mcp_start_end", "measured_exact", Some(ang));
            }
        }
    }

    // 3. Explicit center + width_mm + EXPLICIT angle_deg or rotation_rad (NEVER defaulting angle to 0!)
    let explicit_angle_deg = raw_op.get("angle_deg").and_then(|v| v.as_f64());
    let explicit_rot_rad = raw_op.get("rotation_rad").and_then(|v| v.as_f64());
    if let (Some(c), Some(w)) = (
        raw_op.get("center").and_then(|v| v.as_object()),
        raw_op.get("width_mm").and_then(|v| v.as_f64()),
    ) {
        if explicit_angle_deg.is_some() || explicit_rot_rad.is_some() {
            if let (Some(cx), Some(cy)) = (
                c.get("x").and_then(|v| v.as_f64()),
                c.get("y").and_then(|v| v.as_f64()),
            ) {
                let rad = explicit_angle_deg
                    .map(|d| d.to_radians())
                    .unwrap_or_else(|| explicit_rot_rad.unwrap());
                let dx = 0.5 * w * rad.cos();
                let dy = 0.5 * w * rad.sin();
                let p0 = [r2(cx - dx), r2(cy - dy)];
                let p1 = [r2(cx + dx), r2(cy + dy)];
                let ang = r2(rad.to_degrees().rem_euclid(180.0));
                return (
                    Some([p0, p1]),
                    "mcp_center_explicit_angle",
                    "measured_from_explicit_angle",
                    Some(ang),
                );
            }
        }
    }

    // 4. Measured elongated bounds (e.g. sliding doors / windows where span >= 2.0x depth and matches width_mm)
    let bb = extract_bounds_xy(raw_op);
    let w_decl = raw_op
        .get("width_mm")
        .and_then(|v| v.as_f64())
        .or_else(|| {
            raw_op
                .get("door_metrics")
                .and_then(|m| m.get("opening_width_mm"))
                .and_then(|v| v.as_f64())
        })
        .unwrap_or(0.0);

    if let Some([x0, y0, x1, y1]) = bb {
        let dx = x1 - x0;
        let dy = y1 - y0;
        let long_span = dx.max(dy);
        let short_span = dx.min(dy);
        if long_span >= 200.0 && short_span > 0.0 && (long_span / short_span.max(1.0) >= 2.0) {
            if w_decl <= 0.0 || (long_span - w_decl).abs() <= (200.0_f64).max(0.25 * w_decl) {
                if dx >= dy {
                    let ym = r2(0.5 * (y0 + y1));
                    return (
                        Some([[r2(x0), ym], [r2(x1), ym]]),
                        "mcp_bounds_elongated_axis",
                        "inferred_from_elongated_bounds",
                        Some(0.0),
                    );
                } else {
                    let xm = r2(0.5 * (x0 + x1));
                    return (
                        Some([[xm, r2(y0)], [xm, r2(y1)]]),
                        "mcp_bounds_elongated_axis",
                        "inferred_from_elongated_bounds",
                        Some(90.0),
                    );
                }
            }
        }

        // 5. Square swing-door bounds: align ONLY to an unambiguous touching verified CAD wall pier!
        if !verified_walls.is_empty() && w_decl >= 400.0 {
            let cx = 0.5 * (x0 + x1);
            let cy = 0.5 * (y0 + y1);
            let mut horiz_hits = 0usize;
            let mut vert_hits = 0usize;
            let mut best_h_y: Option<f64> = None;
            let mut best_v_x: Option<f64> = None;
            for vw in verified_walls {
                let Some(wbb) = vw.get("bounds_xy").and_then(|v| v.as_array()) else {
                    continue;
                };
                if wbb.len() < 4 {
                    continue;
                }
                let (Some(wx0), Some(wy0), Some(wx1), Some(wy1)) = (
                    wbb[0].as_f64(),
                    wbb[1].as_f64(),
                    wbb[2].as_f64(),
                    wbb[3].as_f64(),
                ) else {
                    continue;
                };
                if !(wx1 >= x0 - 150.0 && wx0 <= x1 + 150.0 && wy1 >= y0 - 150.0 && wy0 <= y1 + 150.0)
                {
                    continue;
                }
                let wdx = wx1 - wx0;
                let wdy = wy1 - wy0;
                let w_thk = vw
                    .get("thickness_mm")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(200.0);
                if wdx.min(wdy) > (380.0_f64).max(1.6 * w_thk) {
                    continue;
                }
                if wdx >= wdy * 1.4 {
                    horiz_hits += 1;
                    best_h_y = Some(0.5 * (wy0 + wy1));
                } else if wdy >= wdx * 1.4 {
                    vert_hits += 1;
                    best_v_x = Some(0.5 * (wx0 + wx1));
                }
            }
            if horiz_hits > 0 && vert_hits == 0 {
                if let Some(hy) = best_h_y {
                    return (
                        Some([
                            [r2(cx - 0.5 * w_decl), r2(hy)],
                            [r2(cx + 0.5 * w_decl), r2(hy)],
                        ]),
                        "aligned_to_adjacent_verified_wall",
                        "inferred_from_adjacent_wall",
                        Some(0.0),
                    );
                }
            }
            if vert_hits > 0 && horiz_hits == 0 {
                if let Some(vx) = best_v_x {
                    return (
                        Some([
                            [r2(vx), r2(cy - 0.5 * w_decl)],
                            [r2(vx), r2(cy + 0.5 * w_decl)],
                        ]),
                        "aligned_to_adjacent_verified_wall",
                        "inferred_from_adjacent_wall",
                        Some(90.0),
                    );
                }
            }
        }
    }

    // 6. Missing / ambiguous orientation -> NEVER default to 0 degrees!
    (
        None,
        "missing_or_ambiguous_orientation",
        "unverified_missing_orientation",
        None,
    )
}

/// Adapt ONE raw MCP opening record preserving schema fidelity, handles, and unverified states.
pub fn adapt_mcp_opening(
    raw_op: &Value,
    spaces_by_id: &BTreeMap<String, &Value>,
    verified_walls: &[Value],
    plan_outer_bbox: Option<[f64; 4]>,
) -> Value {
    let oid = val_to_nonempty_str(raw_op.get("opening_id"))
        .or_else(|| val_to_nonempty_str(raw_op.get("id")))
        .unwrap_or_else(|| "OP_UNKNOWN".into());

    let raw_kind_str = val_to_nonempty_str(
        raw_op
            .get("opening_kind")
            .filter(|v| !v.is_null())
            .or_else(|| raw_op.get("opening_type").filter(|v| !v.is_null()))
            .or_else(|| raw_op.get("kind").filter(|v| !v.is_null())),
    )
    .map(|s| s.to_lowercase());

    let raw_role_str = val_to_nonempty_str(
        raw_op
            .get("opening_role")
            .filter(|v| !v.is_null())
            .or_else(|| raw_op.get("role").filter(|v| !v.is_null())),
    )
    .map(|s| s.to_lowercase());

    let da = raw_op.get("door_assembly").and_then(|v| v.as_object());
    let dm = raw_op.get("door_metrics").and_then(|v| v.as_object());
    let op_type = da
        .and_then(|m| val_to_nonempty_str(m.get("operation_type")))
        .map(|s| s.to_lowercase());

    let (handles, block_paths, source_evidence) = extract_provenance_handles(raw_op);
    let block_name = raw_op
        .get("block_name")
        .filter(|v| !v.is_null())
        .or_else(|| {
            raw_op
                .get("provenance")
                .and_then(|p| p.get("block_name"))
                .filter(|v| !v.is_null())
        })
        .cloned()
        .unwrap_or(Value::Null);

    let adj_ids: Vec<String> = raw_op
        .get("adjacent_space_ids")
        .or_else(|| raw_op.get("linked_space_ids"))
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| val_to_nonempty_str(Some(x)))
                .collect()
        })
        .unwrap_or_default();

    // Canonical kind WITHOUT defaulting missing/unknown to swing_door!
    let (norm_kind, norm_op_type): (String, String) = match (raw_kind_str.as_deref(), op_type.as_deref()) {
        (
            Some("sliding_or_folding_door" | "sliding_door" | "glass_sliding_door" | "pocket_door"),
            _,
        )
        | (_, Some("sliding")) => (
            "sliding_door".into(),
            op_type.clone().unwrap_or_else(|| "sliding".into()),
        ),
        (Some("single_swing_door" | "double_swing_door" | "swing_door"), _)
        | (_, Some("swing")) => (
            "swing_door".into(),
            op_type.clone().unwrap_or_else(|| "swing".into()),
        ),
        (
            Some("window" | "casement_window" | "sliding_window" | "awning_window" | "louver_window"),
            _,
        ) => (
            "window".into(),
            op_type.clone().unwrap_or_else(|| "unknown".into()),
        ),
        _ if raw_role_str.as_deref() == Some("window") => (
            "window".into(),
            op_type.clone().unwrap_or_else(|| "unknown".into()),
        ),
        (
            Some("fixed_glass" | "fixed_window" | "fixed_glass_window" | "glazing_partition" | "curtain_wall"),
            _,
        )
        | (_, Some("fixed")) => {
            let ot = if op_type.as_deref() == Some("fixed")
                || matches!(
                    raw_kind_str.as_deref(),
                    Some("fixed_glass" | "fixed_window" | "fixed_glass_window")
                ) {
                "fixed".into()
            } else {
                op_type.clone().unwrap_or_else(|| "unknown".into())
            };
            ("fixed_glazing".into(), ot)
        }
        (None, _) => ("unverified_opening".into(), "unknown".into()),
        (Some(other), _) => (
            other.to_string(),
            op_type.clone().unwrap_or_else(|| "unknown".into()),
        ),
    };

    let (seg, geom_src, orient_status, orient_deg) =
        extract_opening_segment(raw_op, verified_walls);
    let bb = extract_bounds_xy(raw_op);
    let mut width_mm = raw_op.get("width_mm").and_then(|v| v.as_f64());
    if width_mm.is_none() {
        width_mm = dm
            .and_then(|m| m.get("opening_width_mm").and_then(|v| v.as_f64()))
            .or_else(|| {
                dm.and_then(|m| m.get("rough_opening_width_mm").and_then(|v| v.as_f64()))
            });
    }
    if width_mm.is_none() {
        if let Some([p0, p1]) = seg {
            width_mm = Some(r2(dist((p0[0], p0[1]), (p1[0], p1[1]))));
        }
    }

    // Interior vs exterior classification STRICTLY from evidence (NEVER defaulting to is_exterior=false!)
    let mut is_exterior: Option<bool> = raw_op.get("is_exterior").and_then(|v| v.as_bool());
    let mut norm_role = raw_role_str.clone().unwrap_or_else(|| "unverified".into());
    let mut exterior_basis = if is_exterior.is_some() {
        "explicit_input"
    } else {
        "unverified"
    };

    if is_exterior.is_none() {
        if !spaces_by_id.is_empty() && adj_ids.len() >= 2 {
            let adj_cats: Vec<String> = adj_ids
                .iter()
                .map(|sid| {
                    spaces_by_id
                        .get(sid)
                        .and_then(|s| s.get("space_boundary_kind"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_lowercase()
                })
                .collect();
            let adj_fns: Vec<String> = adj_ids
                .iter()
                .map(|sid| {
                    spaces_by_id
                        .get(sid)
                        .and_then(|s| {
                            s.get("proposed_function_code")
                                .filter(|v| !v.is_null())
                                .or_else(|| s.get("proposed_function"))
                        })
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_lowercase()
                })
                .collect();
            let has_ext_space = adj_cats.iter().zip(adj_fns.iter()).any(|(c, f)| {
                c == "exterior_space"
                    || [
                        "ban_cong",
                        "ban công",
                        "balcony",
                        "san_truoc",
                        "san_sau",
                        "courtyard",
                        "terrace",
                    ]
                    .iter()
                    .any(|t| f.contains(t))
            });
            if has_ext_space {
                is_exterior = Some(true);
                exterior_basis = "adjacent_to_recognized_exterior_space";
            } else if adj_cats.iter().zip(adj_ids.iter()).all(|(c, sid)| {
                matches!(c.as_str(), "physical_room" | "continuous_circulation" | "")
                    && spaces_by_id.contains_key(sid)
            }) {
                if matches!(norm_kind.as_str(), "swing_door" | "sliding_door") {
                    is_exterior = Some(false);
                    exterior_basis = "connects_two_recognized_interior_spaces";
                    if adj_fns.iter().any(|f| {
                        ["sanh", "sảnh", "hanh_lang", "corridor", "hall", "thang"]
                            .iter()
                            .any(|t| f.contains(t))
                    }) {
                        norm_role = "room_entrance".into();
                    } else {
                        norm_role = "interior_connecting_door".into();
                    }
                }
            }
        } else if matches!(norm_kind.as_str(), "sliding_door" | "window" | "fixed_glazing")
            && adj_ids.len() == 1
        {
            if let (Some([px0, py0, px1, py1]), Some([bx0, by0, bx1, by1])) = (plan_outer_bbox, bb)
            {
                let cx = 0.5 * (bx0 + bx1);
                let cy = 0.5 * (by0 + by1);
                let near_outer = (cx - px0).abs() <= 500.0
                    || (cx - px1).abs() <= 500.0
                    || (cy - py0).abs() <= 500.0
                    || (cy - py1).abs() <= 500.0;
                if near_outer {
                    is_exterior = Some(true);
                    exterior_basis = "single_adjacent_room_on_plan_outer_perimeter";
                    if norm_kind == "sliding_door" {
                        norm_role = "balcony_or_exterior_slider".into();
                    } else if norm_kind == "window" {
                        norm_role = "exterior_window".into();
                    }
                }
            }
        }
    }

    // Environmental capabilities STRICTLY separated & NEVER guessed!
    let mut provides_daylight: Option<bool> = None;
    let mut provides_ventilation: Option<bool> = None;
    let mut provides_view: Option<bool> = None;
    let mut operable: Option<bool> = None;

    if is_exterior == Some(false) {
        provides_daylight = Some(false);
        provides_ventilation = Some(false);
        provides_view = Some(false);
        if matches!(
            norm_op_type.as_str(),
            "swing" | "sliding" | "casement" | "awning_tilt"
        ) {
            operable = Some(true);
        } else if norm_op_type == "fixed" {
            operable = Some(false);
        }
    } else if is_exterior == Some(true) {
        if matches!(norm_kind.as_str(), "window" | "fixed_glazing" | "sliding_door") {
            provides_daylight = Some(true);
            provides_view = Some(true);
        }
        if norm_op_type == "fixed"
            || matches!(
                raw_kind_str.as_deref(),
                Some("fixed_glass" | "fixed_window" | "fixed_glass_window")
            )
        {
            operable = Some(false);
            provides_ventilation = Some(false);
        } else if matches!(
            norm_op_type.as_str(),
            "sliding" | "swing" | "casement" | "awning_tilt" | "louver"
        ) {
            operable = Some(true);
            provides_ventilation = Some(true);
        } else {
            operable = None;
            provides_ventilation = None;
        }
    } else if norm_op_type == "fixed" {
        operable = Some(false);
        provides_ventilation = Some(false);
    } else if matches!(
        norm_op_type.as_str(),
        "sliding" | "swing" | "casement" | "awning_tilt"
    ) {
        operable = Some(true);
    }

    let swing_poly: Value = if norm_kind == "swing_door" {
        if let Some([x0, y0, x1, y1]) = bb {
            json!([
                [r2(x0), r2(y0)],
                [r2(x1), r2(y0)],
                [r2(x1), r2(y1)],
                [r2(x0), r2(y1)],
            ])
        } else {
            Value::Null
        }
    } else {
        Value::Null
    };

    let frame_depth = dm
        .and_then(|m| m.get("frame_depth_mm"))
        .filter(|v| !v.is_null() && v.as_f64().is_none_or(|x| x != 0.0))
        .or_else(|| raw_op.get("depth_mm"))
        .cloned()
        .unwrap_or(Value::Null);

    json!({
        "id": oid,
        "kind": norm_kind,
        "role": norm_role,
        "operation_type": norm_op_type,
        "is_exterior": is_exterior,
        "exterior_classification_basis": exterior_basis,
        "operable": operable,
        "provides_daylight": provides_daylight,
        "provides_ventilation": provides_ventilation,
        "provides_view": provides_view,
        "width_mm": width_mm.map(r2),
        "clear_width_mm": dm.and_then(|m| m.get("clear_width_mm")).cloned().unwrap_or(Value::Null),
        "frame_depth_mm": frame_depth,
        "segment": seg.map(|s| json!([[s[0][0], s[0][1]], [s[1][0], s[1][1]]])).unwrap_or(Value::Null),
        "swing_polygon": swing_poly,
        "bounds_xy": bb.map(|b| json!([r2(b[0]), r2(b[1]), r2(b[2]), r2(b[3])])).unwrap_or(Value::Null),
        "geometry_source": geom_src,
        "orientation_status": orient_status,
        "orientation_angle_deg": orient_deg,
        "block_name": block_name,
        "project_mark": raw_op.get("project_mark").cloned().unwrap_or(Value::Null),
        "mark_status": raw_op.get("mark_status").cloned().unwrap_or(Value::Null),
        "source_handles": handles,
        "block_instance_path": block_paths,
        "source_evidence": source_evidence,
        "adjacent_space_ids": adj_ids,
        "raw_opening_kind": raw_op.get("opening_kind").cloned().unwrap_or(Value::Null),
        "raw_opening_role": raw_op.get("opening_role").cloned().unwrap_or(Value::Null),
        "raw_closure_line": raw_op.get("closure_line").cloned().unwrap_or(Value::Null),
        "raw_bounds": raw_op.get("bounds").cloned().unwrap_or(Value::Null),
        "raw_provenance": raw_op.get("provenance").cloned().unwrap_or(Value::Null),
        "raw_door_assembly": raw_op.get("door_assembly").cloned().unwrap_or(Value::Null),
    })
}

/// Extract verified CAD wall entities bordering `room_poly` SEPARATELY from derived boundary edges.
pub fn adapt_mcp_walls_for_room(
    raw_walls: &[Value],
    room_poly: &[[f64; 2]],
    accepted_openings: &[Value],
    proximity_mm: f64,
) -> (Vec<Value>, Vec<Value>) {
    if room_poly.is_empty() {
        return (vec![], vec![]);
    }
    let rpts: Vec<Pt> = room_poly.iter().map(|p| (p[0], p[1])).collect();
    let rx0 = rpts.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
    let ry0 = rpts.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
    let rx1 = rpts.iter().map(|p| p.0).fold(f64::NEG_INFINITY, f64::max);
    let ry1 = rpts.iter().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max);
    let redges: Vec<(Pt, Pt)> = (0..rpts.len())
        .map(|i| (rpts[i], rpts[(i + 1) % rpts.len()]))
        .collect();

    let mut verified_walls: Vec<Value> = Vec::new();
    for rw in raw_walls {
        let Some([wx0, wy0, wx1, wy1]) = extract_bounds_xy(rw) else {
            continue;
        };
        if wx1 < rx0 - proximity_mm
            || wx0 > rx1 + proximity_mm
            || wy1 < ry0 - proximity_mm
            || wy0 > ry1 + proximity_mm
        {
            continue;
        }
        let Some(axis) = wall_axis_from_raw(rw) else {
            continue;
        };
        let a0 = (axis[0][0], axis[0][1]);
        let a1 = (axis[1][0], axis[1][1]);
        let am = (0.5 * (a0.0 + a1.0), 0.5 * (a0.1 + a1.1));
        let min_d = [a0, am, a1]
            .iter()
            .map(|&pt| {
                redges
                    .iter()
                    .map(|&(e0, e1)| dist_pt_seg(pt, e0, e1))
                    .fold(f64::INFINITY, f64::min)
            })
            .fold(f64::INFINITY, f64::min);
        if min_d > proximity_mm {
            continue;
        }
        let (handles, bp, _ev) = extract_provenance_handles(rw);
        let has_handle = !handles.is_empty();
        let wid = val_to_nonempty_str(rw.get("wall_id"))
            .unwrap_or_else(|| format!("CAD_WALL_{}", verified_walls.len() + 1));
        let thk = r1(rw
            .get("thickness_mm")
            .and_then(|v| v.as_f64())
            .filter(|&x| x != 0.0)
            .unwrap_or(200.0));
        let len_mm = r1(rw
            .get("length_mm")
            .and_then(|v| v.as_f64())
            .filter(|&x| x != 0.0)
            .unwrap_or_else(|| dist(a0, a1)));
        let fp = extract_poly_pts(rw.get("footprint_polygon"));

        verified_walls.push(json!({
            "id": wid,
            "segment": [[axis[0][0], axis[0][1]], [axis[1][0], axis[1][1]]],
            "thickness_mm": thk,
            "length_mm": len_mm,
            "wall_provenance": if has_handle { "verified_cad_wall_entity" } else { "unverified_wall_missing_handle" },
            "structural_support_verified": has_handle,
            "source_handles": handles,
            "block_instance_path": bp,
            "layer": rw.get("provenance").and_then(|p| p.get("layer")).cloned().unwrap_or(Value::Null),
            "measurement_kind": rw.get("measurement_kind").cloned().unwrap_or(Value::Null),
            "bounds_xy": [r2(wx0), r2(wy0), r2(wx1), r2(wy1)],
            "footprint_polygon": fp,
        }));
    }

    // Derived boundary runs strictly tagged as `derived_from_room_boundary` (NEVER structural_support_verified!)
    let mut derived_walls: Vec<Value> = Vec::new();
    let n = rpts.len();
    for i in 0..n {
        let a = rpts[i];
        let b = rpts[(i + 1) % n];
        let l = dist(a, b);
        if l < 50.0 {
            continue;
        }
        let ux = (b.0 - a.0) / l;
        let uy = (b.1 - a.1) / l;
        let mut cuts: Vec<(f64, f64)> = Vec::new();
        for op in accepted_openings {
            let Some(seg) = op.get("segment").and_then(|v| v.as_array()) else {
                continue;
            };
            if seg.len() < 2 {
                continue;
            }
            let (Some(sa), Some(sb)) = (seg[0].as_array(), seg[1].as_array()) else {
                continue;
            };
            if sa.len() < 2 || sb.len() < 2 {
                continue;
            }
            let (Some(oax), Some(oay), Some(obx), Some(oby)) =
                (sa[0].as_f64(), sa[1].as_f64(), sb[0].as_f64(), sb[1].as_f64())
            else {
                continue;
            };
            let om = (0.5 * (oax + obx), 0.5 * (oay + oby));
            let d_perp = ((om.0 - a.0) * (-uy) + (om.1 - a.1) * ux).abs();
            if d_perp > 300.0 {
                continue;
            }
            let ta = (oax - a.0) * ux + (oay - a.1) * uy;
            let tb = (obx - a.0) * ux + (oby - a.1) * uy;
            let t0 = ta.min(tb).max(0.0);
            let t1 = ta.max(tb).min(l);
            if t1 - t0 >= 250.0 {
                cuts.push((t0, t1));
            }
        }
        cuts.sort_by(|x, y| x.0.total_cmp(&y.0));
        let mut merged: Vec<(f64, f64)> = Vec::new();
        for (c0, c1) in cuts {
            if let Some(last) = merged.last_mut() {
                if c0 <= last.1 + 20.0 {
                    last.1 = last.1.max(c1);
                    continue;
                }
            }
            merged.push((c0, c1));
        }
        let mut cur = 0.0_f64;
        let mut seg_idx = 0usize;
        for (c0, c1) in merged {
            if c0 - cur >= 80.0 {
                derived_walls.push(json!({
                    "id": format!("DERIVED_BND_{i}_{seg_idx}"),
                    "segment": [
                        [r2(a.0 + cur * ux), r2(a.1 + cur * uy)],
                        [r2(a.0 + c0 * ux), r2(a.1 + c0 * uy)],
                    ],
                    "thickness_mm": Value::Null,
                    "wall_provenance": "derived_from_room_boundary",
                    "structural_support_verified": false,
                    "source_handles": [],
                }));
                seg_idx += 1;
            }
            cur = cur.max(c1);
        }
        if l - cur >= 80.0 {
            derived_walls.push(json!({
                "id": format!("DERIVED_BND_{i}_{seg_idx}"),
                "segment": [
                    [r2(a.0 + cur * ux), r2(a.1 + cur * uy)],
                    [r2(a.0 + l * ux), r2(a.1 + l * uy)],
                ],
                "thickness_mm": Value::Null,
                "wall_provenance": "derived_from_room_boundary",
                "structural_support_verified": false,
                "source_handles": [],
            }));
        }
    }

    (verified_walls, derived_walls)
}

/// Full 3-stage auditable adapter from raw `recognize_architectural_plan` output for one target space.
pub fn audit_and_adapt_space_from_mcp_plan(
    raw_plan: &Value,
    space_id: &str,
    boundary_proximity_mm: f64,
    dossier_checked: bool,
) -> Result<Value, String> {
    let empty_vec: Vec<Value> = Vec::new();
    let spaces = raw_plan
        .get("spaces")
        .and_then(|v| v.as_array())
        .unwrap_or(&empty_vec);
    let mut spaces_by_id: BTreeMap<String, &Value> = BTreeMap::new();
    for s in spaces {
        if let Some(sid) = val_to_nonempty_str(s.get("space_id")) {
            spaces_by_id.insert(sid, s);
        }
    }
    let target = *spaces_by_id
        .get(space_id)
        .ok_or_else(|| format!("Space '{space_id}' not found in MCP plan"))?;

    let room_poly = extract_poly_pts(target.get("boundary_polygon").or_else(|| target.get("polygon")));
    if room_poly.len() < 3 {
        return Err(format!(
            "Space '{space_id}' lacks a valid boundary_polygon (>= 3 points)"
        ));
    }
    let rpts: Vec<Pt> = room_poly.iter().map(|p| (p[0], p[1])).collect();
    let rx0 = rpts.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
    let ry0 = rpts.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
    let rx1 = rpts.iter().map(|p| p.0).fold(f64::NEG_INFINITY, f64::max);
    let ry1 = rpts.iter().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max);
    let rcenter = (0.5 * (rx0 + rx1), 0.5 * (ry0 + ry1));
    let redges: Vec<(Pt, Pt)> = (0..rpts.len())
        .map(|i| (rpts[i], rpts[(i + 1) % rpts.len()]))
        .collect();

    let mut all_x0 = f64::INFINITY;
    let mut all_y0 = f64::INFINITY;
    let mut all_x1 = f64::NEG_INFINITY;
    let mut all_y1 = f64::NEG_INFINITY;
    let mut has_any_pt = false;
    for s in spaces {
        for p in extract_poly_pts(s.get("boundary_polygon").or_else(|| s.get("polygon"))) {
            all_x0 = all_x0.min(p[0]);
            all_y0 = all_y0.min(p[1]);
            all_x1 = all_x1.max(p[0]);
            all_y1 = all_y1.max(p[1]);
            has_any_pt = true;
        }
    }
    let plan_outer_bbox = if has_any_pt {
        [all_x0, all_y0, all_x1, all_y1]
    } else {
        [rx0, ry0, rx1, ry1]
    };

    let raw_walls = raw_plan
        .get("walls")
        .and_then(|v| v.as_array())
        .unwrap_or(&empty_vec);
    let (verified_walls_pre, _) = adapt_mcp_walls_for_room(raw_walls, &room_poly, &[], 450.0);

    let raw_openings = raw_plan
        .get("openings")
        .and_then(|v| v.as_array())
        .unwrap_or(&empty_vec);
    let mut accepted_openings: Vec<Value> = Vec::new();
    let mut opening_audit_ledger: Vec<Value> = Vec::new();

    for rop in raw_openings {
        let adapted = adapt_mcp_opening(
            rop,
            &spaces_by_id,
            &verified_walls_pre,
            Some(plan_outer_bbox),
        );
        let adj_ids: Vec<String> = adapted
            .get("adjacent_space_ids")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default();
        let linked_by_id = adj_ids.iter().any(|s| s == space_id);

        let bb: Option<[f64; 4]> = adapted.get("bounds_xy").and_then(|v| v.as_array()).and_then(|a| {
            if a.len() >= 4 {
                Some([a[0].as_f64()?, a[1].as_f64()?, a[2].as_f64()?, a[3].as_f64()?])
            } else {
                None
            }
        });
        let seg: Option<(Pt, Pt)> = adapted.get("segment").and_then(|v| v.as_array()).and_then(|a| {
            if a.len() >= 2 {
                let p0 = a[0].as_array()?;
                let p1 = a[1].as_array()?;
                Some(((p0[0].as_f64()?, p0[1].as_f64()?), (p1[0].as_f64()?, p1[1].as_f64()?)))
            } else {
                None
            }
        });

        let (om, dist_mid, dist_min_ep, overlaps_bbox, overlap_ratio) = if let Some((oa, ob)) = seg {
            let om = (0.5 * (oa.0 + ob.0), 0.5 * (oa.1 + ob.1));
            let d_mid = redges
                .iter()
                .map(|&(e0, e1)| dist_pt_seg(om, e0, e1))
                .fold(f64::INFINITY, f64::min);
            let d_min = [oa, om, ob]
                .iter()
                .map(|&pt| {
                    redges
                        .iter()
                        .map(|&(e0, e1)| dist_pt_seg(pt, e0, e1))
                        .fold(f64::INFINITY, f64::min)
                })
                .fold(f64::INFINITY, f64::min);
            let in_bx = oa.0.min(ob.0) <= rx1 + 120.0 && oa.0.max(ob.0) >= rx0 - 120.0;
            let in_by = oa.1.min(ob.1) <= ry1 + 120.0 && oa.1.max(ob.1) >= ry0 - 120.0;
            let ov_bb = in_bx && in_by;
            let dx_op = (ob.0 - oa.0).abs();
            let dy_op = (ob.1 - oa.1).abs();
            let ov_rat = if dx_op >= dy_op && dx_op > 1.0 {
                let ov_len = (oa.0.max(ob.0).min(rx1 + 100.0) - oa.0.min(ob.0).max(rx0 - 100.0))
                    .max(0.0);
                ov_len / dx_op
            } else if dy_op > 1.0 {
                let ov_len = (oa.1.max(ob.1).min(ry1 + 100.0) - oa.1.min(ob.1).max(ry0 - 100.0))
                    .max(0.0);
                ov_len / dy_op
            } else {
                0.0
            };
            (Some(om), d_mid, d_min, ov_bb, ov_rat)
        } else if let Some([bx0, by0, bx1, by1]) = bb {
            let om = (0.5 * (bx0 + bx1), 0.5 * (by0 + by1));
            let b_pts = [
                (bx0, by0),
                (bx1, by0),
                (bx1, by1),
                (bx0, by1),
                (0.5 * (bx0 + bx1), by0),
                (0.5 * (bx0 + bx1), by1),
                (bx0, 0.5 * (by0 + by1)),
                (bx1, 0.5 * (by0 + by1)),
                om,
            ];
            let d_mid = redges
                .iter()
                .map(|&(e0, e1)| dist_pt_seg(om, e0, e1))
                .fold(f64::INFINITY, f64::min);
            let d_min = b_pts
                .iter()
                .map(|&pt| {
                    redges
                        .iter()
                        .map(|&(e0, e1)| dist_pt_seg(pt, e0, e1))
                        .fold(f64::INFINITY, f64::min)
                })
                .fold(f64::INFINITY, f64::min);
            let ov_bb =
                bx1 >= rx0 - 120.0 && bx0 <= rx1 + 120.0 && by1 >= ry0 - 120.0 && by0 <= ry1 + 120.0;
            let ov_x = (bx1.min(rx1 + 100.0) - bx0.max(rx0 - 100.0)).max(0.0);
            let ov_y = (by1.min(ry1 + 100.0) - by0.max(ry0 - 100.0)).max(0.0);
            let ov_rat = if ov_bb {
                (ov_x / (bx1 - bx0).max(1.0)).max(ov_y / (by1 - by0).max(1.0))
            } else {
                0.0
            };
            (Some(om), d_mid, d_min, ov_bb, ov_rat)
        } else {
            (None, 1e9, 1e9, false, 0.0)
        };

        let mut wall_barrier_handles: BTreeSet<String> = BTreeSet::new();
        if let Some(om_pt) = om {
            if dist_min_ep > 120.0 {
                for vw in &verified_walls_pre {
                    if let Some(ws) = vw.get("segment").and_then(|v| v.as_array()) {
                        if ws.len() >= 2 {
                            let (Some(wa), Some(wb)) = (ws[0].as_array(), ws[1].as_array()) else {
                                continue;
                            };
                            let (Some(wax), Some(way), Some(wbx), Some(wby)) =
                                (wa[0].as_f64(), wa[1].as_f64(), wb[0].as_f64(), wb[1].as_f64())
                            else {
                                continue;
                            };
                            if segs_intersect(rcenter, om_pt, (wax, way), (wbx, wby)) {
                                if let Some(hs) = vw.get("source_handles").and_then(|v| v.as_array())
                                {
                                    for h in hs {
                                        if let Some(hs_str) = h.as_str() {
                                            wall_barrier_handles.insert(hs_str.to_string());
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        let geom_source = adapted
            .get("geometry_source")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let eff_dist = if seg.is_some()
            && matches!(
                geom_source,
                "mcp_closure_line"
                    | "mcp_start_end"
                    | "mcp_center_explicit_angle"
                    | "mcp_bounds_elongated_axis"
            ) {
            dist_mid
        } else {
            dist_min_ep
        };

        let geom_on_boundary = eff_dist <= boundary_proximity_mm
            && overlaps_bbox
            && overlap_ratio >= 0.45
            && (wall_barrier_handles.is_empty() || eff_dist <= 180.0);

        let sep_handles_vec: Vec<String> = wall_barrier_handles.into_iter().collect();
        let (decision, reason) = if geom_on_boundary {
            accepted_openings.push(adapted.clone());
            (
                "accepted_on_boundary",
                format!(
                    "Verified on {space_id} boundary (dist_mid={dist_mid:.1} mm, overlap_ratio={overlap_ratio:.2}, linked_by_id={linked_by_id}, geom_source={geom_source})."
                ),
            )
        } else if linked_by_id {
            (
                "rejected_linked_id_but_geometrically_outside",
                format!(
                    "MCP adjacent_space_ids lists {space_id}, BUT geometry lies outside {space_id} boundary (dist_mid={dist_mid:.1} mm, overlap_ratio={overlap_ratio:.2}, separating_wall_handles={sep_handles_vec:?}); refused pulling into room by ID alone."
                ),
            )
        } else {
            (
                "excluded_other_room",
                format!(
                    "Outside {space_id} scope (dist_mid={dist_mid:.1} mm, linked_spaces={adj_ids:?})."
                ),
            )
        };

        opening_audit_ledger.push(json!({
            "opening_id": adapted.get("id").cloned().unwrap_or(Value::Null),
            "source_handles": adapted.get("source_handles").cloned().unwrap_or(json!([])),
            "raw_opening_kind": adapted.get("raw_opening_kind").cloned().unwrap_or(Value::Null),
            "raw_opening_role": adapted.get("raw_opening_role").cloned().unwrap_or(Value::Null),
            "adapted_kind": adapted.get("kind").cloned().unwrap_or(Value::Null),
            "adapted_role": adapted.get("role").cloned().unwrap_or(Value::Null),
            "operation_type": adapted.get("operation_type").cloned().unwrap_or(Value::Null),
            "is_exterior": adapted.get("is_exterior").cloned().unwrap_or(Value::Null),
            "block_name": adapted.get("block_name").cloned().unwrap_or(Value::Null),
            "project_mark": adapted.get("project_mark").cloned().unwrap_or(Value::Null),
            "width_mm": adapted.get("width_mm").cloned().unwrap_or(Value::Null),
            "geometry_source": geom_source,
            "orientation_status": adapted.get("orientation_status").cloned().unwrap_or(Value::Null),
            "linked_to_target_by_id": linked_by_id,
            "dist_mid_to_boundary_mm": if dist_mid < 1e8 { json!(r1(dist_mid)) } else { Value::Null },
            "dist_min_endpoint_mm": if dist_min_ep < 1e8 { json!(r1(dist_min_ep)) } else { Value::Null },
            "boundary_overlap_ratio": r3(overlap_ratio),
            "separating_wall_handles": sep_handles_vec,
            "decision": decision,
            "reason": reason,
        }));
    }

    let (verified_walls, derived_walls) =
        adapt_mcp_walls_for_room(raw_walls, &room_poly, &accepted_openings, 450.0);

    // Boundary integrity & completeness audit (strict separation of appears_enclosed, leak heuristics,
    // measurement_kind / grid_cell_mm, verified CAD wall/column/opening alignment, and final verification status)
    let short_step_edges = redges
        .iter()
        .filter(|&&(a, b)| {
            let d = dist(a, b);
            (40.0..=160.0).contains(&d)
        })
        .count();
    let meas_kind_str = val_to_nonempty_str(target.get("measurement_kind"))
        .unwrap_or_else(|| "unknown".into());
    let meas_kind_low = meas_kind_str.to_lowercase();
    let bnd_kind_str = val_to_nonempty_str(target.get("boundary_kind"))
        .unwrap_or_else(|| "unknown".into());
    let bnd_kind_low = bnd_kind_str.to_lowercase();
    let units_str = val_to_nonempty_str(raw_plan.get("units")).unwrap_or_else(|| "unknown".into());
    let grid_cell_mm_opt = target
        .get("grid_cell_mm")
        .and_then(|v| v.as_f64())
        .or_else(|| raw_plan.get("grid_cell_mm").and_then(|v| v.as_f64()));

    let appears_enclosed = rpts.len() >= 3
        && !matches!(
            bnd_kind_low.as_str(),
            "open_plan_bay_subdivision" | "semi_open_boundary"
        );
    let is_grid_estimate = meas_kind_low == "grid_estimate";
    // Any polygon emitted from flood-fill grid_estimate IS a grid raster polygon regardless of short-edge count!
    let is_grid_raster = is_grid_estimate;

    let raw_columns = raw_plan
        .get("columns")
        .and_then(|v| v.as_array())
        .unwrap_or(&empty_vec);
    let wall_alignment = audit_wall_alignment(
        &rpts,
        &verified_walls,
        raw_columns,
        &accepted_openings,
        25.0,
    );

    let ex_name_low = target
        .get("existing_name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_lowercase();
    let is_bedroom_name =
        ex_name_low.contains("ngủ") || ex_name_low.contains("ngu") || ex_name_low.contains("bed");
    let balcony_label_in_bedroom = is_bedroom_name
        && ["ban công", "ban cong", "balcony", "logia"]
            .iter()
            .any(|t| ex_name_low.contains(t));

    let mut engulfed_balcony_sliders: Vec<Value> = Vec::new();
    for op in &accepted_openings {
        if op.get("kind").and_then(|v| v.as_str()) == Some("sliding_door") {
            if let Some(arr) = op.get("bounds_xy").and_then(|v| v.as_array()) {
                if arr.len() >= 4 {
                    let (Some(bx0), Some(by0), Some(bx1), Some(by1)) =
                        (arr[0].as_f64(), arr[1].as_f64(), arr[2].as_f64(), arr[3].as_f64())
                    else {
                        continue;
                    };
                    let dx_o = bx1 - bx0;
                    let dy_o = by1 - by0;
                    if dx_o >= dy_o {
                        let ym = 0.5 * (by0 + by1);
                        if (120.0 < (ym - ry0) && (ym - ry0) < 1200.0)
                            || (120.0 < (ry1 - ym) && (ry1 - ym) < 1200.0)
                        {
                            engulfed_balcony_sliders.push(json!({
                                "opening_id": op.get("id").cloned().unwrap_or(Value::Null),
                                "source_handles": op.get("source_handles").cloned().unwrap_or(json!([])),
                                "slider_bounds_xy": op.get("bounds_xy").cloned().unwrap_or(Value::Null),
                                "room_y_range": [r1(ry0), r1(ry1)],
                            }));
                        }
                    } else {
                        let xm = 0.5 * (bx0 + bx1);
                        if (120.0 < (xm - rx0) && (xm - rx0) < 1200.0)
                            || (120.0 < (rx1 - xm) && (rx1 - xm) < 1200.0)
                        {
                            engulfed_balcony_sliders.push(json!({
                                "opening_id": op.get("id").cloned().unwrap_or(Value::Null),
                                "source_handles": op.get("source_handles").cloned().unwrap_or(json!([])),
                                "slider_bounds_xy": op.get("bounds_xy").cloned().unwrap_or(Value::Null),
                                "room_x_range": [r1(rx0), r1(rx1)],
                            }));
                        }
                    }
                }
            }
        }
    }

    let rec_fixtures = raw_plan
        .get("fixtures")
        .and_then(|v| v.as_array())
        .unwrap_or(&empty_vec);
    let mut swallowed_wet_fixtures: Vec<Value> = Vec::new();
    let mut adapted_fixtures: Vec<Value> = Vec::new();
    for fx in rec_fixtures {
        let Some([fx0, fy0, fx1, fy1]) = extract_bounds_xy(fx) else {
            continue;
        };
        let fc = (0.5 * (fx0 + fx1), 0.5 * (fy0 + fy1));
        if !point_in_poly(fc, &rpts) {
            continue;
        }
        let fkind = val_to_nonempty_str(
            fx.get("fixture_kind")
                .or_else(|| fx.get("category"))
                .or_else(|| fx.get("kind")),
        )
        .unwrap_or_else(|| "unclassified_fixture".into())
        .to_lowercase();
        let (fhnds, fbp, _fev) = extract_provenance_handles(fx);
        let fid = val_to_nonempty_str(fx.get("fixture_id"))
            .or_else(|| val_to_nonempty_str(fx.get("id")))
            .unwrap_or_else(|| format!("FX_{}", adapted_fixtures.len() + 1));
        let movable = matches!(fkind.as_str(), "bed" | "chair" | "table" | "desk" | "sofa");
        let item = json!({
            "id": fid,
            "kind": fkind,
            "movable": movable,
            "visible_polygons": [[[r2(fx0), r2(fy0)], [r2(fx1), r2(fy0)], [r2(fx1), r2(fy1)], [r2(fx0), r2(fy1)]]],
            "visible_segments": [],
            "center": [r1(fc.0), r1(fc.1)],
            "source_handles": fhnds,
            "block_instance_path": fbp,
            "provenance": "auto_detected_from_cad",
        });
        if is_bedroom_name
            && ["lavabo", "toilet", "wc", "shower"]
                .iter()
                .any(|t| fkind.contains(t))
        {
            swallowed_wet_fixtures.push(json!({
                "fixture_id": item.get("id").cloned().unwrap_or(Value::Null),
                "kind": fkind,
                "source_handles": item.get("source_handles").cloned().unwrap_or(json!([])),
                "center": item.get("center").cloned().unwrap_or(Value::Null),
            }));
        }
        adapted_fixtures.push(item);
    }

    // Detect gaps >= 400 mm between collinear verified CAD walls along the room perimeter without accepted MCP opening!
    let mut unrecognized_wall_gaps: Vec<Value> = Vec::new();
    for axis_mode in ["vertical", "horizontal"] {
        let mut segs: Vec<(f64, f64, f64, String)> = Vec::new();
        for vw in &verified_walls {
            let Some(arr) = vw.get("bounds_xy").and_then(|v| v.as_array()) else {
                continue;
            };
            if arr.len() < 4 {
                continue;
            }
            let (Some(x0), Some(y0), Some(x1), Some(y1)) =
                (arr[0].as_f64(), arr[1].as_f64(), arr[2].as_f64(), arr[3].as_f64())
            else {
                continue;
            };
            let dx_w = x1 - x0;
            let dy_w = y1 - y0;
            let wid = vw
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or("WALL")
                .to_string();
            if axis_mode == "vertical" && dy_w >= dx_w * 1.3 && dy_w >= 250.0 {
                segs.push((0.5 * (x0 + x1), y0, y1, wid));
            } else if axis_mode == "horizontal" && dx_w >= dy_w * 1.3 && dx_w >= 250.0 {
                segs.push((0.5 * (y0 + y1), x0, x1, wid));
            }
        }
        segs.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
        let mut groups: Vec<Vec<(f64, f64, f64, String)>> = Vec::new();
        for s in segs {
            if let Some(last) = groups.last_mut() {
                if (s.0 - last[0].0).abs() <= 220.0 {
                    last.push(s);
                    continue;
                }
            }
            groups.push(vec![s]);
        }
        for mut grp in groups {
            grp.sort_by(|a, b| a.1.total_cmp(&b.1));
            for idx in 0..grp.len().saturating_sub(1) {
                let g0 = grp[idx].2;
                let g1 = grp[idx + 1].1;
                let gap_w = g1 - g0;
                if (400.0..=4000.0).contains(&gap_w) {
                    let coord = 0.5 * (grp[idx].0 + grp[idx + 1].0);
                    let gmid = if axis_mode == "vertical" {
                        (coord, 0.5 * (g0 + g1))
                    } else {
                        (0.5 * (g0 + g1), coord)
                    };
                    let covered = accepted_openings.iter().any(|op| {
                        op.get("bounds_xy")
                            .and_then(|v| v.as_array())
                            .is_some_and(|b| {
                                b.len() >= 4
                                    && b[0].as_f64().is_some_and(|x0| gmid.0 >= x0 - 250.0)
                                    && b[2].as_f64().is_some_and(|x1| gmid.0 <= x1 + 250.0)
                                    && b[1].as_f64().is_some_and(|y0| gmid.1 >= y0 - 250.0)
                                    && b[3].as_f64().is_some_and(|y1| gmid.1 <= y1 + 250.0)
                            })
                    });
                    if !covered {
                        let min_d_edge = redges
                            .iter()
                            .map(|&(e0, e1)| dist_pt_seg(gmid, e0, e1))
                            .fold(f64::INFINITY, f64::min);
                        if min_d_edge <= 300.0 {
                            unrecognized_wall_gaps.push(json!({
                                "axis": axis_mode,
                                "between_walls": [grp[idx].3, grp[idx + 1].3],
                                "gap_width_mm": r1(gap_w),
                                "gap_midpoint": [r1(gmid.0), r1(gmid.1)],
                                "reason": "Perimeter gap between verified CAD walls has no corresponding MCP recognized opening (possible missed window/door — cannot conclude environmental absent!).",
                            }));
                        }
                    }
                }
            }
        }
    }

    let no_leak_heuristics_triggered = !balcony_label_in_bedroom
        && engulfed_balcony_sliders.is_empty()
        && swallowed_wet_fixtures.is_empty();
    let align_status = wall_alignment
        .get("alignment_status")
        .and_then(|v| v.as_str())
        .unwrap_or("insufficient_verified_references");
    let unaligned_edges_cnt = wall_alignment
        .get("unaligned_edges_count")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let intrusion_edges_cnt = wall_alignment
        .get("wall_inner_face_intrusion_edges_count")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let wall_ov_m2 = wall_alignment
        .get("wall_overlap_area_m2")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);
    let ver_ref_walls_cnt = wall_alignment
        .get("verified_reference_walls_count")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let aligned_ratio = wall_alignment
        .get("aligned_perimeter_ratio")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);
    let max_edge_dev = wall_alignment
        .get("max_edge_deviation_mm")
        .and_then(|v| v.as_f64());

    let mut boundary_issues: Vec<&str> = Vec::new();
    if !appears_enclosed {
        boundary_issues.push("BOUNDARY_OPEN_OR_SEMI_OPEN_NOT_WALL_ENCLOSED");
    }
    if balcony_label_in_bedroom || !engulfed_balcony_sliders.is_empty() {
        boundary_issues.push("BOUNDARY_MERGED_OR_LEAKED_ACROSS_BALCONY_OPENING");
    }
    if !swallowed_wet_fixtures.is_empty() {
        boundary_issues.push("BOUNDARY_LEAKED_INTO_ADJACENT_WET_ROOM_FIXTURE");
    }
    if is_grid_estimate {
        boundary_issues.push("BOUNDARY_MEASUREMENT_IS_GRID_ESTIMATE_NOT_DIRECT_VECTOR");
        if short_step_edges >= 1 {
            boundary_issues.push("GRID_RASTER_STAIRSTEP_POLYGON_UNVERIFIED");
        }
    } else if meas_kind_low != "direct_measurement" {
        boundary_issues.push("BOUNDARY_MEASUREMENT_KIND_NOT_DIRECT_VERIFIED");
    }
    if intrusion_edges_cnt > 0 || wall_ov_m2 > 0.02 || align_status == "protrudes_past_wall_inner_face" {
        boundary_issues.push("BOUNDARY_PROTRUDES_PAST_VERIFIED_WALL_INNER_FACE");
    }
    if ver_ref_walls_cnt == 0 {
        boundary_issues.push("BOUNDARY_MISSING_VERIFIED_WALL_REFERENCES");
    } else if aligned_ratio < 0.92 || max_edge_dev.is_none_or(|d| d > 25.0) {
        boundary_issues.push("BOUNDARY_DEVIATES_FROM_VERIFIED_WALL_FACES");
    }
    if !is_grid_estimate && short_step_edges >= 3 && unaligned_edges_cnt > 0 {
        boundary_issues.push("BOUNDARY_HAS_UNEXPLAINED_SHORT_STEP_EDGES");
    }

    let boundary_verification_status = if !no_leak_heuristics_triggered {
        "failed_leak_or_merge"
    } else if intrusion_edges_cnt > 0 || wall_ov_m2 > 0.02 || align_status == "protrudes_past_wall_inner_face" {
        "failed_protrudes_past_wall_inner_face"
    } else if !appears_enclosed {
        "unverified_open_boundary"
    } else if is_grid_estimate {
        "unverified_grid_estimate"
    } else if ver_ref_walls_cnt == 0 || meas_kind_low != "direct_measurement" {
        "unverified_missing_evidence"
    } else if aligned_ratio < 0.92 || max_edge_dev.is_none_or(|d| d > 25.0) || (!is_grid_estimate && short_step_edges >= 3 && unaligned_edges_cnt > 0) {
        "unverified_alignment_deviation"
    } else {
        "verified"
    };

    let boundary_verified = boundary_verification_status == "verified";
    let data_truncated = raw_plan
        .get("data_truncated")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let openings_scan_complete = unrecognized_wall_gaps.is_empty() && !data_truncated;
    let exterior_verified = accepted_openings
        .iter()
        .all(|op| op.get("is_exterior").is_some_and(|v| v.is_boolean()))
        && openings_scan_complete;

    let accepted_cnt = opening_audit_ledger
        .iter()
        .filter(|x| x.get("decision").and_then(|v| v.as_str()) == Some("accepted_on_boundary"))
        .count();
    let rejected_id_cnt = opening_audit_ledger
        .iter()
        .filter(|x| {
            x.get("decision").and_then(|v| v.as_str())
                == Some("rejected_linked_id_but_geometrically_outside")
        })
        .count();
    let excluded_cnt = opening_audit_ledger
        .iter()
        .filter(|x| x.get("decision").and_then(|v| v.as_str()) == Some("excluded_other_room"))
        .count();

    let mut clean_verified_walls: Vec<Value> = Vec::with_capacity(verified_walls.len());
    for vw in verified_walls {
        if let Value::Object(mut m) = vw {
            m.retain(|k, _| !k.starts_with('_'));
            clean_verified_walls.push(Value::Object(m));
        }
    }

    let mut out = Map::new();
    out.insert("target_space_id".into(), json!(space_id));
    out.insert(
        "target_existing_name".into(),
        target.get("existing_name").cloned().unwrap_or(Value::Null),
    );
    out.insert(
        "target_proposed_function".into(),
        target
            .get("proposed_function")
            .cloned()
            .unwrap_or(Value::Null),
    );
    out.insert(
        "target_area_m2_raw".into(),
        target.get("area_m2").cloned().unwrap_or(Value::Null),
    );
    out.insert("target_units".into(), json!(units_str));
    out.insert("target_boundary_kind".into(), json!(bnd_kind_str));
    out.insert("target_measurement_kind".into(), json!(meas_kind_str));
    out.insert("target_grid_cell_mm".into(), json!(grid_cell_mm_opt));
    out.insert("room_polygon_raw".into(), json!(room_poly));
    out.insert("verified_cad_walls".into(), Value::Array(clean_verified_walls));
    out.insert("derived_boundary_walls".into(), Value::Array(derived_walls));
    out.insert("accepted_openings".into(), Value::Array(accepted_openings));
    out.insert("adapted_fixtures".into(), Value::Array(adapted_fixtures));
    out.insert("opening_audit_ledger".into(), Value::Array(opening_audit_ledger));
    out.insert(
        "opening_audit_summary".into(),
        json!({
            "total_plan_openings": raw_openings.len(),
            "accepted_on_boundary_count": accepted_cnt,
            "rejected_linked_id_outside_count": rejected_id_cnt,
            "excluded_other_room_count": excluded_cnt,
        }),
    );
    out.insert(
        "boundary_integrity_audit".into(),
        json!({
            "boundary_verified": boundary_verified,
            "boundary_verification_status": boundary_verification_status,
            "appears_enclosed": appears_enclosed,
            "no_leak_heuristics_triggered": no_leak_heuristics_triggered,
            "measurement_kind": meas_kind_str,
            "boundary_kind": bnd_kind_str,
            "units": units_str,
            "grid_cell_mm": grid_cell_mm_opt,
            "is_grid_estimate": is_grid_estimate,
            "is_grid_raster_polygon": is_grid_raster,
            "vertex_count": rpts.len(),
            "short_raster_step_edges": short_step_edges,
            "wall_alignment_audit": wall_alignment,
            "balcony_label_in_bedroom": balcony_label_in_bedroom,
            "engulfed_balcony_sliders": engulfed_balcony_sliders,
            "swallowed_wet_fixtures": swallowed_wet_fixtures,
            "unrecognized_wall_gaps": unrecognized_wall_gaps,
            "issues": boundary_issues,
        }),
    );
    out.insert(
        "scan_completeness".into(),
        json!({
            "data_truncated": data_truncated,
            "openings_scan_status": if openings_scan_complete { "complete_verified" } else { "incomplete_or_unverified" },
            "unrecognized_wall_gaps_count": unrecognized_wall_gaps.len(),
            "exterior_classification_verified": exterior_verified,
            "dossier_checked": dossier_checked,
            "boundary_verified": boundary_verified,
            "boundary_verification_status": boundary_verification_status,
            "no_exterior_opening_verified": false,
        }),
    );

    Ok(Value::Object(out))
}
