#!/usr/bin/env python3
"""Canonical MCP `recognize_architectural_plan` -> Feasibility Scenario Adapter (alpha.13.1-r6).

Strictly preserves the REAL MCP schema without lossy defaults:
  - Reads `opening_kind`, `opening_role`, `bounds`, `closure_line`, `door_assembly`, `door_metrics`,
    `provenance.handle`, `provenance.block_instance_path`, `source_evidence`, and `stable_target_id`.
  - NEVER defaults missing/unknown openings to `swing_door`, `room_entrance`, `angle=0°`, or `is_exterior=False`.
  - Preserves BOTH original raw MCP fields (`raw_*`) AND normalized fields.
  - Separates `verified_cad_wall_entity` (from real `walls[]` with CAD handles) from `derived_from_room_boundary`.
  - Audits EVERY opening in scope (`opening_audit_ledger[]`) by geometry + wall barriers, NEVER blindly pulling
    an opening into a room solely by `adjacent_space_ids` (catches e.g. OP-13 outside SP-06 across WALL-10).
  - Audits room boundary integrity (grid raster stair-stepping, balcony/adjacent-zone leak, unrecognized wall gaps).
  - ZERO hardcoded project names, coordinates, or handles!
"""
from __future__ import annotations

import math
from typing import Any, Dict, List, Optional, Sequence, Tuple

Pt = Tuple[float, float]


def _dist(a: Pt, b: Pt) -> float:
    return math.hypot(b[0] - a[0], b[1] - a[1])


def _dist_pt_seg(p: Pt, a: Pt, b: Pt) -> float:
    vx, vy = b[0] - a[0], b[1] - a[1]
    l2 = vx * vx + vy * vy
    if l2 < 1e-12:
        return _dist(p, a)
    t = max(0.0, min(1.0, ((p[0] - a[0]) * vx + (p[1] - a[1]) * vy) / l2))
    return _dist(p, (a[0] + t * vx, a[1] + t * vy))


def _segs_intersect(a: Pt, b: Pt, c: Pt, d: Pt) -> bool:
    def _ccw(p1: Pt, p2: Pt, p3: Pt) -> float:
        return (p2[0] - p1[0]) * (p3[1] - p1[1]) - (p2[1] - p1[1]) * (p3[0] - p1[0])

    d1, d2 = _ccw(a, b, c), _ccw(a, b, d)
    d3, d4 = _ccw(c, d, a), _ccw(c, d, b)
    if ((d1 > 1e-6 and d2 < -1e-6) or (d1 < -1e-6 and d2 > 1e-6)) and (
        (d3 > 1e-6 and d4 < -1e-6) or (d3 < -1e-6 and d4 > 1e-6)
    ):
        return True
    return False


def _point_in_poly(p: Pt, poly: Sequence[Pt]) -> bool:
    x, y = p
    inside = False
    n = len(poly)
    for i in range(n):
        x1, y1 = poly[i]
        x2, y2 = poly[(i + 1) % n]
        if _dist_pt_seg(p, (x1, y1), (x2, y2)) <= 1.0:
            return True
        if (y1 > y) != (y2 > y):
            xint = x1 + (y - y1) * (x2 - x1) / (y2 - y1)
            if x < xint:
                inside = not inside
    return inside


def _signed_poly_area(poly: Sequence[Pt]) -> float:
    n = len(poly)
    if n < 3:
        return 0.0
    s = 0.0
    for i in range(n):
        x1, y1 = poly[i]
        x2, y2 = poly[(i + 1) % n]
        s += x1 * y2 - x2 * y1
    return s * 0.5


def _poly_area(poly: Sequence[Pt]) -> float:
    return abs(_signed_poly_area(poly))


def _ensure_ccw(poly: Sequence[Pt]) -> List[Pt]:
    out = list(poly)
    if _signed_poly_area(out) < 0.0:
        out.reverse()
    return out


def _clip_poly_by_convex_ccw(subject: Sequence[Pt], clip_ccw: Sequence[Pt]) -> List[Pt]:
    if len(subject) < 3 or len(clip_ccw) < 3:
        return []
    out = list(subject)
    m = len(clip_ccw)
    for i in range(m):
        c0 = clip_ccw[i]
        c1 = clip_ccw[(i + 1) % m]
        ex = c1[0] - c0[0]
        ey = c1[1] - c0[1]
        if math.hypot(ex, ey) < 1e-9:
            continue
        inp = out
        out = []
        if not inp:
            break
        k = len(inp)
        for j in range(k):
            s = inp[j]
            e = inp[(j + 1) % k]
            ds = ex * (s[1] - c0[1]) - ey * (s[0] - c0[0])
            de = ex * (e[1] - c0[1]) - ey * (e[0] - c0[0])
            s_in = ds >= -1e-6
            e_in = de >= -1e-6
            if s_in:
                out.append(s)
            if s_in != e_in and abs(ds - de) > 1e-12:
                t = max(0.0, min(1.0, ds / (ds - de)))
                out.append((s[0] + t * (e[0] - s[0]), s[1] + t * (e[1] - s[1])))
    return out


def _audit_wall_alignment(
    rpts: Sequence[Pt],
    verified_walls: Sequence[Dict[str, Any]],
    raw_columns: Sequence[Dict[str, Any]],
    accepted_openings: Sequence[Dict[str, Any]],
    alignment_tolerance_mm: float = 25.0,
) -> Dict[str, Any]:
    if len(rpts) < 3:
        return {
            "alignment_tolerance_mm": alignment_tolerance_mm,
            "verified_reference_walls_count": 0,
            "verified_reference_columns_count": 0,
            "verified_reference_openings_count": 0,
            "total_perimeter_mm": 0.0,
            "aligned_perimeter_mm": 0.0,
            "aligned_perimeter_ratio": 0.0,
            "max_edge_deviation_mm": None,
            "unaligned_edges_count": 0,
            "unaligned_edge_details": [],
            "wall_inner_face_intrusion_edges_count": 0,
            "max_wall_intrusion_mm": 0.0,
            "wall_overlap_area_m2": 0.0,
            "intrusion_details": [],
            "alignment_status": "insufficient_verified_references",
        }

    rx0 = min(p[0] for p in rpts)
    ry0 = min(p[1] for p in rpts)
    rx1 = max(p[0] for p in rpts)
    ry1 = max(p[1] for p in rpts)
    rcenter = (0.5 * (rx0 + rx1), 0.5 * (ry0 + ry1))

    ref_face_segments: List[Tuple[Pt, Pt]] = []
    intruded_walls: List[Tuple[Pt, Pt, Pt, float, float, float]] = []
    intrusion_details: List[Dict[str, Any]] = []
    max_wall_intrusion_mm = 0.0
    wall_overlap_area_mm2 = 0.0
    ver_wall_cnt = 0

    for vw in verified_walls:
        if vw.get("structural_support_verified") is not True:
            continue
        seg = vw.get("segment")
        seg_pts: Optional[Tuple[Pt, Pt]] = None
        if isinstance(seg, (list, tuple)) and len(seg) >= 2 and len(seg[0]) >= 2 and len(seg[1]) >= 2:
            seg_pts = ((float(seg[0][0]), float(seg[0][1])), (float(seg[1][0]), float(seg[1][1])))
        bb = vw.get("bounds_xy")
        bb_arr = (float(bb[0]), float(bb[1]), float(bb[2]), float(bb[3])) if isinstance(bb, (list, tuple)) and len(bb) >= 4 else None
        raw_thk = vw.get("thickness_mm")
        thk = float(raw_thk) if raw_thk is not None and float(raw_thk) > 1.0 else 200.0

        fp_raw = _extract_poly_pts(vw.get("footprint_polygon"))
        if len(fp_raw) >= 3:
            wpoly_pts = _ensure_ccw([(p[0], p[1]) for p in fp_raw])
        elif seg_pts is not None and _dist(seg_pts[0], seg_pts[1]) > 1.0:
            a, b = seg_pts
            l = _dist(a, b)
            ux, uy = (b[0] - a[0]) / l, (b[1] - a[1]) / l
            nx, ny = -uy, ux
            ht = thk * 0.5
            wpoly_pts = _ensure_ccw([
                (a[0] - nx * ht, a[1] - ny * ht),
                (b[0] - nx * ht, b[1] - ny * ht),
                (b[0] + nx * ht, b[1] + ny * ht),
                (a[0] + nx * ht, a[1] + ny * ht),
            ])
        elif bb_arr is not None:
            x0, y0, x1, y1 = bb_arr
            wpoly_pts = _ensure_ccw([(x0, y0), (x1, y0), (x1, y1), (x0, y1)])
        else:
            continue

        ver_wall_cnt += 1
        for i in range(len(wpoly_pts)):
            ref_face_segments.append((wpoly_pts[i], wpoly_pts[(i + 1) % len(wpoly_pts)]))

        if seg_pts is not None:
            wa, wb = seg_pts
        elif bb_arr is not None:
            x0, y0, x1, y1 = bb_arr
            if (x1 - x0) >= (y1 - y0):
                wa, wb = (x0, 0.5 * (y0 + y1)), (x1, 0.5 * (y0 + y1))
            else:
                wa, wb = (0.5 * (x0 + x1), y0), (0.5 * (x0 + x1), y1)
        else:
            continue
        wlen = _dist(wa, wb)
        if wlen < 1.0:
            continue
        wu = ((wb[0] - wa[0]) / wlen, (wb[1] - wa[1]) / wlen)
        wn = (-wu[1], wu[0])
        ht = thk * 0.5

        clipped = _clip_poly_by_convex_ccw(rpts, wpoly_pts)
        ov_mm2 = _poly_area(clipped)
        if ov_mm2 > 500.0 and len(clipped) >= 3:
            s_vals = [(cp[0] - wa[0]) * wu[0] + (cp[1] - wa[1]) * wu[1] for cp in clipped]
            d_vals = [(cp[0] - wa[0]) * wn[0] + (cp[1] - wa[1]) * wn[1] for cp in clipped]
            span_s = max(s_vals) - min(s_vals)
            span_d = max(d_vals) - min(d_vals)
            if span_d > alignment_tolerance_mm and span_s > alignment_tolerance_mm:
                wall_overlap_area_mm2 += ov_mm2
                if span_d > max_wall_intrusion_mm:
                    max_wall_intrusion_mm = span_d
                wmid = (0.5 * (wa[0] + wb[0]), 0.5 * (wa[1] + wb[1]))
                probe_pos = (wmid[0] + wn[0] * (ht + 150.0), wmid[1] + wn[1] * (ht + 150.0))
                probe_neg = (wmid[0] - wn[0] * (ht + 150.0), wmid[1] - wn[1] * (ht + 150.0))
                in_pos = _point_in_poly(probe_pos, rpts)
                in_neg = _point_in_poly(probe_neg, rpts)
                if in_pos and not in_neg:
                    side_sign = 1.0
                elif in_neg and not in_pos:
                    side_sign = -1.0
                elif (rcenter[0] - wmid[0]) * wn[0] + (rcenter[1] - wmid[1]) * wn[1] >= 0.0:
                    side_sign = 1.0
                else:
                    side_sign = -1.0
                intruded_walls.append((wa, wu, wn, wlen, ht, side_sign))
                intrusion_details.append({
                    "wall_id": vw.get("id"),
                    "source_handles": vw.get("source_handles") or [],
                    "max_intrusion_mm": round(span_d, 1),
                    "overlap_area_m2": round(ov_mm2 / 1e6, 4),
                })

    ver_col_cnt = 0
    for col in (raw_columns or []):
        chnds, _, _ = _extract_provenance_handles(col)
        if not chnds:
            continue
        cpoly_raw = _extract_poly_pts(col.get("footprint_polygon"))
        if len(cpoly_raw) >= 3:
            cpoly_pts = [(p[0], p[1]) for p in cpoly_raw]
        else:
            cbb = _extract_bounds_xy(col)
            if not cbb:
                continue
            cpoly_pts = [(cbb[0], cbb[1]), (cbb[2], cbb[1]), (cbb[2], cbb[3]), (cbb[0], cbb[3])]
        cx0 = min(p[0] for p in cpoly_pts)
        cy0 = min(p[1] for p in cpoly_pts)
        cx1 = max(p[0] for p in cpoly_pts)
        cy1 = max(p[1] for p in cpoly_pts)
        if cx1 < rx0 - 450.0 or cx0 > rx1 + 450.0 or cy1 < ry0 - 450.0 or cy0 > ry1 + 450.0:
            continue
        ver_col_cnt += 1
        for i in range(len(cpoly_pts)):
            ref_face_segments.append((cpoly_pts[i], cpoly_pts[(i + 1) % len(cpoly_pts)]))

    ver_op_cnt = 0
    for op in accepted_openings:
        if not (op.get("source_handles") or []):
            continue
        seg = op.get("segment")
        if not (isinstance(seg, (list, tuple)) and len(seg) >= 2 and len(seg[0]) >= 2 and len(seg[1]) >= 2):
            continue
        oa = (float(seg[0][0]), float(seg[0][1]))
        ob = (float(seg[1][0]), float(seg[1][1]))
        olen = _dist(oa, ob)
        if olen < 1.0:
            continue
        ver_op_cnt += 1
        ref_face_segments.append((oa, ob))
        fd = op.get("frame_depth_mm")
        d_mm: Optional[float] = None
        if fd is not None and 40.0 <= float(fd) <= 250.0:
            d_mm = float(fd)
        elif isinstance(op.get("bounds_xy"), (list, tuple)) and len(op["bounds_xy"]) >= 4:
            bx0, by0, bx1, by1 = [float(x) for x in op["bounds_xy"][:4]]
            dx, dy = abs(bx1 - bx0), abs(by1 - by0)
            short_s, long_s = min(dx, dy), max(dx, dy)
            if long_s >= short_s * 1.4 and 40.0 <= short_s <= 250.0:
                d_mm = short_s
        if d_mm is not None:
            ou = ((ob[0] - oa[0]) / olen, (ob[1] - oa[1]) / olen)
            on = (-ou[1], ou[0])
            omid = (0.5 * (oa[0] + ob[0]), 0.5 * (oa[1] + ob[1]))
            if (rcenter[0] - omid[0]) * on[0] + (rcenter[1] - omid[1]) * on[1] < 0.0:
                on = (-on[0], -on[1])
            hd = d_mm * 0.5
            ref_face_segments.append((
                (oa[0] + on[0] * hd, oa[1] + on[1] * hd),
                (ob[0] + on[0] * hd, ob[1] + on[1] * hd),
            ))

    total_perim = 0.0
    aligned_perim = 0.0
    global_max_dev = 0.0
    unaligned_edges_cnt = 0
    unaligned_edge_details: List[Dict[str, Any]] = []
    intrusion_edges_cnt = 0

    for i in range(len(rpts)):
        e0 = rpts[i]
        e1 = rpts[(i + 1) % len(rpts)]
        elen = _dist(e0, e1)
        if elen < 1.0:
            continue
        total_perim += elen
        k = max(1, int(math.ceil(elen / 100.0)))
        sw = elen / float(k)
        edge_aligned = 0.0
        edge_max_dev = 0.0
        edge_protrudes = False

        for s in range(k):
            t = (s + 0.5) / float(k)
            m = (e0[0] + t * (e1[0] - e0[0]), e0[1] + t * (e1[1] - e0[1]))
            d_face = (
                min(_dist_pt_seg(m, sa, sb) for sa, sb in ref_face_segments)
                if ref_face_segments
                else float("inf")
            )
            pt_protrudes = False
            for wa, wu, wn, wlen, ht, side_sign in intruded_walls:
                dx = m[0] - wa[0]
                dy = m[1] - wa[1]
                s_proj = dx * wu[0] + dy * wu[1]
                if -alignment_tolerance_mm <= s_proj <= wlen + alignment_tolerance_mm:
                    d_proj = dx * wn[0] + dy * wn[1]
                    intr = side_sign * ht - side_sign * d_proj
                    if alignment_tolerance_mm < intr <= 2.0 * ht + alignment_tolerance_mm:
                        pt_protrudes = True
                        break
            if pt_protrudes:
                edge_protrudes = True
            if not pt_protrudes and d_face <= alignment_tolerance_mm:
                edge_aligned += sw
            if d_face > edge_max_dev:
                edge_max_dev = d_face

        if edge_protrudes:
            intrusion_edges_cnt += 1
        aligned_perim += edge_aligned
        if edge_max_dev > global_max_dev:
            global_max_dev = edge_max_dev
        if (
            not ref_face_segments
            or (edge_aligned / elen) < 0.75
            or edge_max_dev > alignment_tolerance_mm
            or edge_protrudes
        ):
            unaligned_edges_cnt += 1
            unaligned_edge_details.append({
                "edge_index": i,
                "length_mm": round(elen, 1),
                "max_deviation_mm": round(edge_max_dev, 1) if edge_max_dev < 1e8 else None,
                "unaligned_length_mm": round(max(0.0, elen - edge_aligned), 1),
                "protrudes_past_wall_inner_face": edge_protrudes,
            })

    aligned_ratio = round(aligned_perim / total_perim, 4) if total_perim > 1e-6 else 0.0
    wall_ov_m2 = round(wall_overlap_area_mm2 / 1e6, 4)
    has_intrusion = bool(intrusion_details) or intrusion_edges_cnt > 0 or wall_ov_m2 > 0.02
    if ver_wall_cnt == 0:
        alignment_status = "insufficient_verified_references"
    elif has_intrusion:
        alignment_status = "protrudes_past_wall_inner_face"
    elif aligned_ratio >= 0.92 and global_max_dev <= alignment_tolerance_mm:
        alignment_status = "aligned_to_verified_references"
    else:
        alignment_status = "deviates_from_verified_references"

    return {
        "alignment_tolerance_mm": alignment_tolerance_mm,
        "verified_reference_walls_count": ver_wall_cnt,
        "verified_reference_columns_count": ver_col_cnt,
        "verified_reference_openings_count": ver_op_cnt,
        "total_perimeter_mm": round(total_perim, 1),
        "aligned_perimeter_mm": round(aligned_perim, 1),
        "aligned_perimeter_ratio": aligned_ratio,
        "max_edge_deviation_mm": round(global_max_dev, 1) if (ref_face_segments and global_max_dev < 1e8) else None,
        "unaligned_edges_count": unaligned_edges_cnt,
        "unaligned_edge_details": unaligned_edge_details,
        "wall_inner_face_intrusion_edges_count": max(intrusion_edges_cnt, len(intrusion_details)),
        "max_wall_intrusion_mm": round(max_wall_intrusion_mm, 1),
        "wall_overlap_area_m2": wall_ov_m2,
        "intrusion_details": intrusion_details,
        "alignment_status": alignment_status,
    }


def _extract_poly_pts(raw_poly: Any) -> List[List[float]]:
    out: List[List[float]] = []
    for p in (raw_poly or []):
        if isinstance(p, dict) and "x" in p and "y" in p:
            out.append([float(p["x"]), float(p["y"])])
        elif isinstance(p, (list, tuple)) and len(p) >= 2:
            out.append([float(p[0]), float(p[1])])
    if len(out) >= 2 and math.hypot(out[0][0] - out[-1][0], out[0][1] - out[-1][1]) < 1.0:
        out = out[:-1]
    return out


def _extract_bounds_xy(obj: Dict[str, Any]) -> Optional[Tuple[float, float, float, float]]:
    bb = obj.get("bounds") or obj.get("bbox")
    if isinstance(bb, dict) and isinstance(bb.get("min"), dict) and isinstance(bb.get("max"), dict):
        return (
            float(bb["min"]["x"]),
            float(bb["min"]["y"]),
            float(bb["max"]["x"]),
            float(bb["max"]["y"]),
        )
    return None


def _extract_provenance_handles(obj: Dict[str, Any]) -> Tuple[List[str], List[str], List[Dict[str, Any]]]:
    """Collect ALL provenance handles, block_instance_paths, and structured evidence without dropping anything."""
    handles: List[str] = []
    seen = set()

    def _add_h(h: Any) -> None:
        if h is not None:
            s = str(h).strip()
            if s and s not in seen:
                seen.add(s)
                handles.append(s)

    prov = obj.get("provenance")
    block_paths: List[str] = []
    if isinstance(prov, dict):
        _add_h(prov.get("handle"))
        _add_h(prov.get("source_entity_handle"))
        bp = prov.get("block_instance_path")
        if isinstance(bp, list):
            block_paths = [str(x) for x in bp if str(x).strip()]
        elif isinstance(bp, str) and bp.strip():
            block_paths = [bp.strip()]

    stid = obj.get("stable_target_id")
    if isinstance(stid, dict):
        _add_h(stid.get("handle"))
        if not block_paths and stid.get("block_instance_path"):
            bp2 = stid["block_instance_path"]
            block_paths = [str(x) for x in bp2] if isinstance(bp2, list) else [str(bp2)]

    for h in (obj.get("source_handles") or []):
        _add_h(h)
    for ref in (obj.get("source_refs") or []):
        if isinstance(ref, dict):
            _add_h(ref.get("handle"))
            _add_h(ref.get("source_entity_handle"))

    # Note: mark_source_handle is tracked separately as mark provenance, NOT conflated with geometry handle,
    # unless geometry handle is absent (recorded explicitly in source_evidence).
    ev_list: List[Dict[str, Any]] = []
    if isinstance(obj.get("source_evidence"), list):
        for item in obj["source_evidence"]:
            if isinstance(item, dict):
                ev_list.append(item)
                _add_h(item.get("handle"))
    if isinstance(prov, dict) and prov.get("handle"):
        ev_list.append({
            "role": "primary_geometry",
            "handle": str(prov["handle"]),
            "layer": prov.get("layer"),
            "block_name": prov.get("block_name") or obj.get("block_name"),
            "is_from_xref": bool(prov.get("is_from_xref", False)),
            "block_instance_path": block_paths,
        })
    if obj.get("mark_source_handle"):
        ev_list.append({
            "role": "opening_mark",
            "handle": str(obj["mark_source_handle"]),
            "project_mark": obj.get("project_mark"),
            "mark_status": obj.get("mark_status"),
        })

    return handles, block_paths, ev_list


def _wall_axis_from_raw(raw_wall: Dict[str, Any]) -> Optional[Tuple[List[float], List[float]]]:
    fp = _extract_poly_pts(raw_wall.get("footprint_polygon"))
    bb = _extract_bounds_xy(raw_wall)
    if bb is None and fp:
        xs = [p[0] for p in fp]
        ys = [p[1] for p in fp]
        bb = (min(xs), min(ys), max(xs), max(ys))
    if bb is None:
        return None
    x0, y0, x1, y1 = bb
    dx, dy = x1 - x0, y1 - y0
    if max(dx, dy) < 10.0:
        return None
    if dx >= dy:
        ym = round(0.5 * (y0 + y1), 2)
        return ([round(x0, 2), ym], [round(x1, 2), ym])
    xm = round(0.5 * (x0 + x1), 2)
    return ([xm, round(y0, 2)], [xm, round(y1, 2)])


def _extract_opening_segment(
    raw_op: Dict[str, Any],
    *,
    verified_walls: Optional[Sequence[Dict[str, Any]]] = None,
) -> Tuple[Optional[List[List[float]]], str, str, Optional[float]]:
    """Extract opening segment strictly from measured geometry without fabricating 0-deg orientation.

    Returns: (segment_or_none, geometry_source, orientation_status, orientation_angle_deg_or_none)
    """
    # 1. Exact measured closure_line (supports arbitrary rotation & mirror!)
    cl = raw_op.get("closure_line")
    if isinstance(cl, list) and len(cl) >= 2:
        pts = _extract_poly_pts(cl)
        if len(pts) >= 2 and _dist((pts[0][0], pts[0][1]), (pts[1][0], pts[1][1])) >= 50.0:
            ang = round(math.degrees(math.atan2(pts[1][1] - pts[0][1], pts[1][0] - pts[0][0])) % 180.0, 2)
            return ([pts[0], pts[1]], "mcp_closure_line", "measured_exact", ang)

    # 2. Explicit start / end points
    if isinstance(raw_op.get("start"), dict) and isinstance(raw_op.get("end"), dict):
        s, e = raw_op["start"], raw_op["end"]
        p0, p1 = [float(s["x"]), float(s["y"])], [float(e["x"]), float(e["y"])]
        if _dist((p0[0], p0[1]), (p1[0], p1[1])) >= 50.0:
            ang = round(math.degrees(math.atan2(p1[1] - p0[1], p1[0] - p0[0])) % 180.0, 2)
            return ([p0, p1], "mcp_start_end", "measured_exact", ang)

    # 3. Explicit center + width_mm + EXPLICIT angle_deg or rotation_rad (NEVER defaulting angle to 0!)
    has_explicit_angle = raw_op.get("angle_deg") is not None or raw_op.get("rotation_rad") is not None
    if isinstance(raw_op.get("center"), dict) and raw_op.get("width_mm") is not None and has_explicit_angle:
        cx, cy = float(raw_op["center"]["x"]), float(raw_op["center"]["y"])
        w = float(raw_op["width_mm"])
        rad = (
            math.radians(float(raw_op["angle_deg"]))
            if raw_op.get("angle_deg") is not None
            else float(raw_op["rotation_rad"])
        )
        dx, dy = 0.5 * w * math.cos(rad), 0.5 * w * math.sin(rad)
        p0, p1 = [round(cx - dx, 2), round(cy - dy, 2)], [round(cx + dx, 2), round(cy + dy, 2)]
        return ([p0, p1], "mcp_center_explicit_angle", "measured_from_explicit_angle", round(math.degrees(rad) % 180.0, 2))

    # 4. Measured elongated bounds (e.g. sliding doors / windows where span >= 2.0x depth and matches width_mm)
    bb = _extract_bounds_xy(raw_op)
    w_decl = float(raw_op.get("width_mm") or (raw_op.get("door_metrics") or {}).get("opening_width_mm") or 0.0)
    if bb is not None:
        x0, y0, x1, y1 = bb
        dx, dy = x1 - x0, y1 - y0
        long_span, short_span = max(dx, dy), min(dx, dy)
        if long_span >= 200.0 and short_span > 0.0 and (long_span / max(short_span, 1.0) >= 2.0):
            if w_decl <= 0.0 or abs(long_span - w_decl) <= max(200.0, 0.25 * w_decl):
                if dx >= dy:
                    ym = round(0.5 * (y0 + y1), 2)
                    return ([[round(x0, 2), ym], [round(x1, 2), ym]], "mcp_bounds_elongated_axis", "inferred_from_elongated_bounds", 0.0)
                xm = round(0.5 * (x0 + x1), 2)
                return ([[xm, round(y0, 2)], [xm, round(y1, 2)]], "mcp_bounds_elongated_axis", "inferred_from_elongated_bounds", 90.0)

        # 5. Square swing-door bounds: align ONLY to an unambiguous touching verified CAD wall pier!
        if verified_walls and w_decl >= 400.0:
            cx, cy = 0.5 * (x0 + x1), 0.5 * (y0 + y1)
            horiz_hits = 0
            vert_hits = 0
            best_h_y: Optional[float] = None
            best_v_x: Optional[float] = None
            for vw in verified_walls:
                wbb = vw.get("_bounds_xy")
                if not wbb:
                    continue
                wx0, wy0, wx1, wy1 = wbb
                # Expand opening bbox by 150 mm to check touching wall piers
                if not (wx1 >= x0 - 150.0 and wx0 <= x1 + 150.0 and wy1 >= y0 - 150.0 and wy0 <= y1 + 150.0):
                    continue
                # Only infer orientation from straight single-axis wall piers (reject L-shaped/multi-branch wall bboxes!)
                wdx, wdy = wx1 - wx0, wy1 - wy0
                w_thk = float(vw.get("thickness_mm") or 200.0)
                if min(wdx, wdy) > max(380.0, 1.6 * w_thk):
                    continue
                if wdx >= wdy * 1.4:
                    horiz_hits += 1
                    best_h_y = 0.5 * (wy0 + wy1)
                elif wdy >= wdx * 1.4:
                    vert_hits += 1
                    best_v_x = 0.5 * (wx0 + wx1)
            if horiz_hits > 0 and vert_hits == 0 and best_h_y is not None:
                p0, p1 = [round(cx - 0.5 * w_decl, 2), round(best_h_y, 2)], [round(cx + 0.5 * w_decl, 2), round(best_h_y, 2)]
                return ([p0, p1], "aligned_to_adjacent_verified_wall", "inferred_from_adjacent_wall", 0.0)
            if vert_hits > 0 and horiz_hits == 0 and best_v_x is not None:
                p0, p1 = [round(best_v_x, 2), round(cy - 0.5 * w_decl, 2)], [round(best_v_x, 2), round(cy + 0.5 * w_decl, 2)]
                return ([p0, p1], "aligned_to_adjacent_verified_wall", "inferred_from_adjacent_wall", 90.0)

    # 6. Missing / ambiguous orientation -> NEVER default to 0 degrees!
    return (None, "missing_or_ambiguous_orientation", "unverified_missing_orientation", None)


def adapt_mcp_opening(
    raw_op: Dict[str, Any],
    *,
    spaces_by_id: Optional[Dict[str, Dict[str, Any]]] = None,
    verified_walls: Optional[Sequence[Dict[str, Any]]] = None,
    plan_outer_bbox: Optional[Tuple[float, float, float, float]] = None,
) -> Dict[str, Any]:
    """Adapt ONE raw MCP opening record preserving schema fidelity, handles, and unverified states."""
    oid = str(raw_op.get("opening_id") or raw_op.get("id") or "OP_UNKNOWN")
    raw_kind = raw_op.get("opening_kind")
    if raw_kind is None:
        raw_kind = raw_op.get("opening_type")
    if raw_kind is None:
        raw_kind = raw_op.get("kind")
    raw_kind_str = str(raw_kind).strip().lower() if raw_kind is not None and str(raw_kind).strip() else None

    raw_role = raw_op.get("opening_role")
    if raw_role is None:
        raw_role = raw_op.get("role")
    raw_role_str = str(raw_role).strip().lower() if raw_role is not None and str(raw_role).strip() else None

    da = raw_op.get("door_assembly") if isinstance(raw_op.get("door_assembly"), dict) else {}
    dm = raw_op.get("door_metrics") if isinstance(raw_op.get("door_metrics"), dict) else {}
    op_type = str(da.get("operation_type") or "").strip().lower() or None

    handles, block_paths, source_evidence = _extract_provenance_handles(raw_op)
    block_name = raw_op.get("block_name") or (raw_op.get("provenance") or {}).get("block_name")
    adj_ids = list(raw_op.get("adjacent_space_ids") or raw_op.get("linked_space_ids") or [])

    # Canonical kind WITHOUT defaulting missing/unknown to swing_door!
    if raw_kind_str in ("sliding_or_folding_door", "sliding_door", "glass_sliding_door", "pocket_door") or op_type == "sliding":
        norm_kind = "sliding_door"
        norm_op_type = op_type or "sliding"
    elif raw_kind_str in ("single_swing_door", "double_swing_door", "swing_door") or op_type == "swing":
        norm_kind = "swing_door"
        norm_op_type = op_type or "swing"
    elif raw_kind_str in ("window", "casement_window", "sliding_window", "awning_window", "louver_window") or raw_role_str == "window":
        norm_kind = "window"
        norm_op_type = op_type or "unknown"
    elif raw_kind_str in ("fixed_glass", "fixed_window", "fixed_glass_window", "glazing_partition", "curtain_wall") or op_type == "fixed":
        norm_kind = "fixed_glazing"
        norm_op_type = "fixed" if (op_type == "fixed" or raw_kind_str in ("fixed_glass", "fixed_window", "fixed_glass_window")) else (op_type or "unknown")
    elif raw_kind_str is None:
        norm_kind = "unverified_opening"
        norm_op_type = "unknown"
    else:
        norm_kind = raw_kind_str
        norm_op_type = op_type or "unknown"

    seg, geom_src, orient_status, orient_deg = _extract_opening_segment(raw_op, verified_walls=verified_walls)
    bb = _extract_bounds_xy(raw_op)
    width_mm = raw_op.get("width_mm")
    if width_mm is None:
        width_mm = dm.get("opening_width_mm") or dm.get("rough_opening_width_mm")
    if width_mm is None and seg is not None:
        width_mm = round(_dist((seg[0][0], seg[0][1]), (seg[1][0], seg[1][1])), 2)

    # Interior vs exterior classification STRICTLY from evidence (NEVER defaulting to is_exterior=False!)
    is_exterior: Optional[bool] = raw_op.get("is_exterior") if isinstance(raw_op.get("is_exterior"), bool) else None
    norm_role = raw_role_str or "unverified"
    exterior_basis = "explicit_input" if is_exterior is not None else "unverified"

    if is_exterior is None:
        if spaces_by_id and len(adj_ids) >= 2:
            adj_cats = [str((spaces_by_id.get(sid) or {}).get("space_boundary_kind") or "").lower() for sid in adj_ids]
            adj_fns = [str((spaces_by_id.get(sid) or {}).get("proposed_function_code") or (spaces_by_id.get(sid) or {}).get("proposed_function") or "").lower() for sid in adj_ids]
            has_ext_space = any(c == "exterior_space" or any(t in f for t in ("ban_cong", "ban công", "balcony", "san_truoc", "san_sau", "courtyard", "terrace")) for c, f in zip(adj_cats, adj_fns))
            if has_ext_space:
                is_exterior = True
                exterior_basis = "adjacent_to_recognized_exterior_space"
            elif all(c in ("physical_room", "continuous_circulation", "") and sid in spaces_by_id for c, sid in zip(adj_cats, adj_ids)):
                # Two recognized interior rooms separated by a door -> interior door
                if norm_kind in ("swing_door", "sliding_door"):
                    is_exterior = False
                    exterior_basis = "connects_two_recognized_interior_spaces"
                    if any(any(t in f for t in ("sanh", "sảnh", "hanh_lang", "corridor", "hall", "thang")) for f in adj_fns):
                        norm_role = "room_entrance"
                    else:
                        norm_role = "interior_connecting_door"
        elif norm_kind in ("sliding_door", "window", "fixed_glazing") and len(adj_ids) == 1 and plan_outer_bbox is not None and bb is not None:
            cx, cy = 0.5 * (bb[0] + bb[2]), 0.5 * (bb[1] + bb[3])
            px0, py0, px1, py1 = plan_outer_bbox
            near_outer = (
                abs(cx - px0) <= 500.0 or abs(cx - px1) <= 500.0
                or abs(cy - py0) <= 500.0 or abs(cy - py1) <= 500.0
            )
            if near_outer:
                is_exterior = True
                exterior_basis = "single_adjacent_room_on_plan_outer_perimeter"
                if norm_kind == "sliding_door":
                    norm_role = "balcony_or_exterior_slider"
                elif norm_kind == "window":
                    norm_role = "exterior_window"

    # Environmental capabilities STRICTLY separated & NEVER guessed!
    provides_daylight: Optional[bool] = None
    provides_ventilation: Optional[bool] = None
    provides_view: Optional[bool] = None
    operable: Optional[bool] = None

    if is_exterior is False:
        provides_daylight = False
        provides_ventilation = False
        provides_view = False
        if norm_op_type in ("swing", "sliding", "casement", "awning_tilt"):
            operable = True
        elif norm_op_type == "fixed":
            operable = False
    elif is_exterior is True:
        if norm_kind in ("window", "fixed_glazing", "sliding_door"):
            provides_daylight = True
            provides_view = True
        if norm_op_type == "fixed" or raw_kind_str in ("fixed_glass", "fixed_window", "fixed_glass_window"):
            operable = False
            provides_ventilation = False
        elif norm_op_type in ("sliding", "swing", "casement", "awning_tilt", "louver"):
            operable = True
            provides_ventilation = True
        else:
            # e.g. window with operation_type="unknown" -> operability & ventilation honestly UNKNOWN!
            operable = None
            provides_ventilation = None
    else:
        # Exterior vs interior NOT verified -> daylight/ventilation/view MUST remain None (unknown)!
        if norm_op_type == "fixed":
            operable = False
            provides_ventilation = False
        elif norm_op_type in ("sliding", "swing", "casement", "awning_tilt"):
            operable = True

    swing_poly = None
    if norm_kind == "swing_door" and bb is not None:
        swing_poly = [
            [round(bb[0], 2), round(bb[1], 2)],
            [round(bb[2], 2), round(bb[1], 2)],
            [round(bb[2], 2), round(bb[3], 2)],
            [round(bb[0], 2), round(bb[3], 2)],
        ]

    return {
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
        "width_mm": round(float(width_mm), 2) if width_mm is not None else None,
        "clear_width_mm": dm.get("clear_width_mm"),
        "frame_depth_mm": dm.get("frame_depth_mm") or raw_op.get("depth_mm"),
        "segment": seg,
        "swing_polygon": swing_poly,
        "bounds_xy": [round(x, 2) for x in bb] if bb is not None else None,
        "geometry_source": geom_src,
        "orientation_status": orient_status,
        "orientation_angle_deg": orient_deg,
        "block_name": block_name,
        "project_mark": raw_op.get("project_mark"),
        "mark_status": raw_op.get("mark_status"),
        "source_handles": handles,
        "block_instance_path": block_paths,
        "source_evidence": source_evidence,
        "adjacent_space_ids": adj_ids,
        # Verbatim raw MCP fields preserved for full auditability
        "raw_opening_kind": raw_op.get("opening_kind"),
        "raw_opening_role": raw_op.get("opening_role"),
        "raw_closure_line": raw_op.get("closure_line"),
        "raw_bounds": raw_op.get("bounds"),
        "raw_provenance": raw_op.get("provenance"),
        "raw_door_assembly": raw_op.get("door_assembly"),
    }


def adapt_mcp_walls_for_room(
    raw_walls: Sequence[Dict[str, Any]],
    room_poly: Sequence[Sequence[float]],
    accepted_openings: Sequence[Dict[str, Any]],
    *,
    proximity_mm: float = 350.0,
) -> Tuple[List[Dict[str, Any]], List[Dict[str, Any]]]:
    """Extract verified CAD wall entities bordering `room_poly` SEPARATELY from derived boundary edges.

    Returns: (verified_cad_walls, derived_boundary_walls)
    """
    rpts = [(float(p[0]), float(p[1])) for p in room_poly]
    rx0 = min(p[0] for p in rpts)
    ry0 = min(p[1] for p in rpts)
    rx1 = max(p[0] for p in rpts)
    ry1 = max(p[1] for p in rpts)
    redges = [(rpts[i], rpts[(i + 1) % len(rpts)]) for i in range(len(rpts))]

    verified_walls: List[Dict[str, Any]] = []
    for rw in (raw_walls or []):
        bb = _extract_bounds_xy(rw)
        if bb is None:
            continue
        wx0, wy0, wx1, wy1 = bb
        if wx1 < rx0 - proximity_mm or wx0 > rx1 + proximity_mm or wy1 < ry0 - proximity_mm or wy0 > ry1 + proximity_mm:
            continue
        axis = _wall_axis_from_raw(rw)
        if axis is None:
            continue
        a0, a1 = (axis[0][0], axis[0][1]), (axis[1][0], axis[1][1])
        am = (0.5 * (a0[0] + a1[0]), 0.5 * (a0[1] + a1[1]))
        # Must border the room polygon (endpoint or midpoint within proximity of a room edge)
        min_d = min(
            min(_dist_pt_seg(pt, e[0], e[1]) for e in redges)
            for pt in (a0, am, a1)
        )
        if min_d > proximity_mm:
            continue
        handles, bp, ev = _extract_provenance_handles(rw)
        has_handle = len(handles) > 0
        verified_walls.append({
            "id": str(rw.get("wall_id") or f"CAD_WALL_{len(verified_walls)+1}"),
            "segment": [[axis[0][0], axis[0][1]], [axis[1][0], axis[1][1]]],
            "thickness_mm": round(float(rw.get("thickness_mm") or 200.0), 1),
            "length_mm": round(float(rw.get("length_mm") or _dist(a0, a1)), 1),
            "wall_provenance": "verified_cad_wall_entity" if has_handle else "unverified_wall_missing_handle",
            "structural_support_verified": has_handle,
            "source_handles": handles,
            "block_instance_path": bp,
            "layer": (rw.get("provenance") or {}).get("layer"),
            "measurement_kind": rw.get("measurement_kind"),
            "bounds_xy": [round(x, 2) for x in bb],
            "_bounds_xy": bb,
            "footprint_polygon": _extract_poly_pts(rw.get("footprint_polygon")),
        })

    # Derived boundary runs strictly tagged as `derived_from_room_boundary` (NEVER structural_support_verified!)
    derived_walls: List[Dict[str, Any]] = []
    n = len(rpts)
    for i in range(n):
        a, b = rpts[i], rpts[(i + 1) % n]
        L = _dist(a, b)
        if L < 50.0:
            continue
        ux, uy = (b[0] - a[0]) / L, (b[1] - a[1]) / L
        cuts: List[Tuple[float, float]] = []
        for op in accepted_openings:
            seg = op.get("segment")
            if not seg:
                continue
            oa, ob = (seg[0][0], seg[0][1]), (seg[1][0], seg[1][1])
            om = (0.5 * (oa[0] + ob[0]), 0.5 * (oa[1] + ob[1]))
            d_perp = abs((om[0] - a[0]) * (-uy) + (om[1] - a[1]) * ux)
            if d_perp > 300.0:
                continue
            ta = (oa[0] - a[0]) * ux + (oa[1] - a[1]) * uy
            tb = (ob[0] - a[0]) * ux + (ob[1] - a[1]) * uy
            t0, t1 = max(0.0, min(ta, tb)), min(L, max(ta, tb))
            if t1 - t0 >= 250.0:
                cuts.append((t0, t1))
        cuts.sort()
        merged: List[Tuple[float, float]] = []
        for c0, c1 in cuts:
            if merged and c0 <= merged[-1][1] + 20.0:
                merged[-1] = (merged[-1][0], max(merged[-1][1], c1))
            else:
                merged.append((c0, c1))
        cur = 0.0
        seg_idx = 0
        for c0, c1 in merged:
            if c0 - cur >= 80.0:
                derived_walls.append({
                    "id": f"DERIVED_BND_{i}_{seg_idx}",
                    "segment": [[round(a[0] + cur * ux, 2), round(a[1] + cur * uy, 2)], [round(a[0] + c0 * ux, 2), round(a[1] + c0 * uy, 2)]],
                    "thickness_mm": None,
                    "wall_provenance": "derived_from_room_boundary",
                    "structural_support_verified": False,
                    "source_handles": [],
                })
                seg_idx += 1
            cur = max(cur, c1)
        if L - cur >= 80.0:
            derived_walls.append({
                "id": f"DERIVED_BND_{i}_{seg_idx}",
                "segment": [[round(a[0] + cur * ux, 2), round(a[1] + cur * uy, 2)], [round(a[0] + L * ux, 2), round(a[1] + L * uy, 2)]],
                "thickness_mm": None,
                "wall_provenance": "derived_from_room_boundary",
                "structural_support_verified": False,
                "source_handles": [],
            })

    return verified_walls, derived_walls


def audit_and_adapt_space_from_mcp_plan(
    raw_plan: Dict[str, Any],
    space_id: str,
    *,
    boundary_proximity_mm: float = 350.0,
    dossier_checked: bool = False,
) -> Dict[str, Any]:
    """Full 3-stage auditable adapter from raw `recognize_architectural_plan` output for one target space:
      1. Extracts verified CAD walls vs derived boundary edges.
      2. Audits ALL openings in the plan (accepted on boundary vs rejected ID-only/geometrically outside vs other rooms).
      3. Detects boundary quality issues (grid-raster stair-stepping, balcony/WC merge leak, unrecognized wall gaps).
      4. Builds an honest `scan_completeness` & `environmental_evidence_state` contract (never silently turning missing data into `absent`!).
    """
    spaces = raw_plan.get("spaces") or []
    spaces_by_id = {str(s.get("space_id")): s for s in spaces}
    target = spaces_by_id.get(space_id)
    if target is None:
        raise KeyError(f"Space {space_id!r} not found in MCP plan")

    room_poly = _extract_poly_pts(target.get("boundary_polygon") or target.get("polygon"))
    rpts = [(p[0], p[1]) for p in room_poly]
    rx0 = min(p[0] for p in rpts)
    ry0 = min(p[1] for p in rpts)
    rx1 = max(p[0] for p in rpts)
    ry1 = max(p[1] for p in rpts)
    rcenter = (0.5 * (rx0 + rx1), 0.5 * (ry0 + ry1))
    redges = [(rpts[i], rpts[(i + 1) % len(rpts)]) for i in range(len(rpts))]

    # Outer bounding box of all recognized spaces (used only as an explicitly disclosed exterior heuristic)
    all_pts = [p for s in spaces for p in _extract_poly_pts(s.get("boundary_polygon") or s.get("polygon"))]
    plan_outer_bbox = (
        (min(p[0] for p in all_pts), min(p[1] for p in all_pts), max(p[0] for p in all_pts), max(p[1] for p in all_pts))
        if all_pts
        else (rx0, ry0, rx1, ry1)
    )

    # First collect verified CAD walls bordering target room (needed for wall-aligned door orientation & barrier tests)
    verified_walls_pre, _ = adapt_mcp_walls_for_room(raw_plan.get("walls") or [], room_poly, [], proximity_mm=450.0)

    # Audit EVERY opening in raw_plan["openings"]
    accepted_openings: List[Dict[str, Any]] = []
    opening_audit_ledger: List[Dict[str, Any]] = []
    raw_openings = raw_plan.get("openings") or []

    for rop in raw_openings:
        adapted = adapt_mcp_opening(
            rop,
            spaces_by_id=spaces_by_id,
            verified_walls=verified_walls_pre,
            plan_outer_bbox=plan_outer_bbox,
        )
        linked_by_id = space_id in adapted["adjacent_space_ids"]
        bb = adapted["bounds_xy"]
        seg = adapted["segment"]

        # Geometric distance from opening to room_poly edges AND wall-barrier check
        if seg is not None:
            oa, ob = (seg[0][0], seg[0][1]), (seg[1][0], seg[1][1])
            om = (0.5 * (oa[0] + ob[0]), 0.5 * (oa[1] + ob[1]))
            dist_mid = min(_dist_pt_seg(om, e[0], e[1]) for e in redges)
            dist_min_ep = min(min(_dist_pt_seg(pt, e[0], e[1]) for e in redges) for pt in (oa, om, ob))
            # Check how much of opening spans along/within room bbox vs sticking outside
            in_bbox_x = (min(oa[0], ob[0]) <= rx1 + 120.0) and (max(oa[0], ob[0]) >= rx0 - 120.0)
            in_bbox_y = (min(oa[1], ob[1]) <= ry1 + 120.0) and (max(oa[1], ob[1]) >= ry0 - 120.0)
            overlaps_bbox = in_bbox_x and in_bbox_y
            # Also check overlap length with room bbox on the opening's major axis
            dx_op, dy_op = abs(ob[0] - oa[0]), abs(ob[1] - oa[1])
            if dx_op >= dy_op and dx_op > 1.0:
                ov_len = max(0.0, min(max(oa[0], ob[0]), rx1 + 100.0) - max(min(oa[0], ob[0]), rx0 - 100.0))
                overlap_ratio = ov_len / dx_op
            elif dy_op > 1.0:
                ov_len = max(0.0, min(max(oa[1], ob[1]), ry1 + 100.0) - max(min(oa[1], ob[1]), ry0 - 100.0))
                overlap_ratio = ov_len / dy_op
            else:
                overlap_ratio = 0.0
        elif bb is not None:
            # For swing-door blocks whose `bounds` include the 90-deg swing leaf (e.g. 800x780 mm),
            # the threshold sits along one edge of `bounds` while the bbox center is offset by ~half leaf width!
            bx0, by0, bx1, by1 = bb
            om = (0.5 * (bx0 + bx1), 0.5 * (by0 + by1))
            b_pts = [
                (bx0, by0), (bx1, by0), (bx1, by1), (bx0, by1),
                (0.5 * (bx0 + bx1), by0), (0.5 * (bx0 + bx1), by1),
                (bx0, 0.5 * (by0 + by1)), (bx1, 0.5 * (by0 + by1)),
                om,
            ]
            dist_mid = min(_dist_pt_seg(om, e[0], e[1]) for e in redges)
            dist_min_ep = min(min(_dist_pt_seg(pt, e[0], e[1]) for e in redges) for pt in b_pts)
            overlaps_bbox = (bx1 >= rx0 - 120.0 and bx0 <= rx1 + 120.0 and by1 >= ry0 - 120.0 and by0 <= ry1 + 120.0)
            ov_x = max(0.0, min(bx1, rx1 + 100.0) - max(bx0, rx0 - 100.0))
            ov_y = max(0.0, min(by1, ry1 + 100.0) - max(by0, ry0 - 100.0))
            overlap_ratio = max(ov_x / max(bx1 - bx0, 1.0), ov_y / max(by1 - by0, 1.0)) if overlaps_bbox else 0.0
        else:
            om = None
            dist_mid = 1e9
            dist_min_ep = 1e9
            overlaps_bbox = False
            overlap_ratio = 0.0

        # Check if a solid verified CAD wall separates the room centroid from this opening midpoint
        wall_barrier_handles: List[str] = []
        if om is not None and dist_min_ep > 120.0:
            for vw in verified_walls_pre:
                wa, wb = (vw["segment"][0][0], vw["segment"][0][1]), (vw["segment"][1][0], vw["segment"][1][1])
                if _segs_intersect(rcenter, om, wa, wb):
                    wall_barrier_handles.extend(vw["source_handles"])

        # Decision rule: NEVER pull an opening solely by space_id! Must geometrically sit on/touch boundary AND overlap room!
        eff_dist = dist_mid if (seg is not None and adapted["geometry_source"] in ("mcp_closure_line", "mcp_start_end", "mcp_center_explicit_angle", "mcp_bounds_elongated_axis")) else dist_min_ep
        geom_on_boundary = (eff_dist <= boundary_proximity_mm) and overlaps_bbox and (overlap_ratio >= 0.45) and (len(wall_barrier_handles) == 0 or eff_dist <= 180.0)

        if geom_on_boundary:
            decision = "accepted_on_boundary"
            reason = (
                f"Verified on {space_id} boundary (dist_mid={dist_mid:.1f} mm, overlap_ratio={overlap_ratio:.2f}, "
                f"linked_by_id={linked_by_id}, geom_source={adapted['geometry_source']})."
            )
            accepted_openings.append(adapted)
        elif linked_by_id:
            decision = "rejected_linked_id_but_geometrically_outside"
            reason = (
                f"MCP adjacent_space_ids lists {space_id}, BUT geometry lies outside {space_id} boundary "
                f"(dist_mid={dist_mid:.1f} mm, overlap_ratio={overlap_ratio:.2f}, separating_wall_handles={sorted(set(wall_barrier_handles))}); "
                "refused pulling into room by ID alone."
            )
        else:
            decision = "excluded_other_room"
            reason = f"Outside {space_id} scope (dist_mid={dist_mid:.1f} mm, linked_spaces={adapted['adjacent_space_ids']})."

        opening_audit_ledger.append({
            "opening_id": adapted["id"],
            "source_handles": adapted["source_handles"],
            "raw_opening_kind": adapted["raw_opening_kind"],
            "raw_opening_role": adapted["raw_opening_role"],
            "adapted_kind": adapted["kind"],
            "adapted_role": adapted["role"],
            "operation_type": adapted["operation_type"],
            "is_exterior": adapted["is_exterior"],
            "block_name": adapted["block_name"],
            "project_mark": adapted["project_mark"],
            "width_mm": adapted["width_mm"],
            "geometry_source": adapted["geometry_source"],
            "orientation_status": adapted["orientation_status"],
            "linked_to_target_by_id": linked_by_id,
            "dist_mid_to_boundary_mm": round(dist_mid, 1) if dist_mid < 1e8 else None,
            "dist_min_endpoint_mm": round(dist_min_ep, 1) if dist_min_ep < 1e8 else None,
            "boundary_overlap_ratio": round(overlap_ratio, 3),
            "separating_wall_handles": sorted(set(wall_barrier_handles)),
            "decision": decision,
            "reason": reason,
        })

    # Recompute walls cleanly with accepted openings
    verified_walls, derived_walls = adapt_mcp_walls_for_room(raw_plan.get("walls") or [], room_poly, accepted_openings, proximity_mm=450.0)

    # Boundary integrity & completeness audit (strict separation of appears_enclosed, leak heuristics,
    # measurement_kind / grid_cell_mm, verified CAD wall/column/opening alignment, and final verification status)
    short_step_edges = sum(1 for a, b in redges if 40.0 <= _dist(a, b) <= 160.0)
    meas_kind_str = str(target.get("measurement_kind") or "").strip() or "unknown"
    meas_kind_low = meas_kind_str.lower()
    bnd_kind_str = str(target.get("boundary_kind") or "").strip() or "unknown"
    bnd_kind_low = bnd_kind_str.lower()
    units_str = str(raw_plan.get("units") or "").strip() or "unknown"
    raw_gc = target.get("grid_cell_mm") if target.get("grid_cell_mm") is not None else raw_plan.get("grid_cell_mm")
    grid_cell_mm_opt: Optional[float] = float(raw_gc) if raw_gc is not None else None

    appears_enclosed = len(rpts) >= 3 and bnd_kind_low not in ("open_plan_bay_subdivision", "semi_open_boundary")
    is_grid_estimate = meas_kind_low == "grid_estimate"
    is_grid_raster = is_grid_estimate

    wall_alignment = _audit_wall_alignment(
        rpts,
        verified_walls,
        raw_plan.get("columns") or [],
        accepted_openings,
        alignment_tolerance_mm=25.0,
    )

    ex_name_low = str(target.get("existing_name") or "").lower()
    balcony_label_in_bedroom = ("ngủ" in ex_name_low or "ngu" in ex_name_low or "bed" in ex_name_low) and any(
        tok in ex_name_low for tok in ("ban công", "ban cong", "balcony", "logia")
    )

    # Check if any accepted sliding balcony door lies inset inside room_poly rather than sealing its outer face
    engulfed_balcony_sliders: List[Dict[str, Any]] = []
    for op in accepted_openings:
        if op["kind"] == "sliding_door" and op["bounds_xy"]:
            bx0, by0, bx1, by1 = op["bounds_xy"]
            # Check if room polygon protrudes beyond the slider by > 120 mm on the exterior/opposite side
            protrude_s = by0 - ry0
            protrude_n = ry1 - by1
            protrude_w = bx0 - rx0
            protrude_e = rx1 - bx1
            dx_o, dy_o = bx1 - bx0, by1 - by0
            if dx_o >= dy_o:
                # Horizontal slider: check if room extends > 120 mm past slider toward exterior
                if 120.0 < (0.5 * (by0 + by1) - ry0) < 1200.0 or 120.0 < (ry1 - 0.5 * (by0 + by1)) < 1200.0:
                    engulfed_balcony_sliders.append({
                        "opening_id": op["id"],
                        "source_handles": op["source_handles"],
                        "slider_bounds_xy": op["bounds_xy"],
                        "room_y_range": [round(ry0, 1), round(ry1, 1)],
                    })
            else:
                if 120.0 < (0.5 * (bx0 + bx1) - rx0) < 1200.0 or 120.0 < (rx1 - 0.5 * (bx0 + bx1)) < 1200.0:
                    engulfed_balcony_sliders.append({
                        "opening_id": op["id"],
                        "source_handles": op["source_handles"],
                        "slider_bounds_xy": op["bounds_xy"],
                        "room_x_range": [round(rx0, 1), round(rx1, 1)],
                    })

    # Detect wet fixtures (lavabo/wc) swallowed inside a bedroom polygon (indicator of WC-door boundary leak)
    rec_fixtures = raw_plan.get("fixtures") or []
    swallowed_wet_fixtures: List[Dict[str, Any]] = []
    adapted_fixtures: List[Dict[str, Any]] = []
    for fx in rec_fixtures:
        fbb = _extract_bounds_xy(fx)
        if not fbb:
            continue
        fc = (0.5 * (fbb[0] + fbb[2]), 0.5 * (fbb[1] + fbb[3]))
        if not _point_in_poly(fc, rpts):
            continue
        fkind = str(fx.get("fixture_kind") or fx.get("category") or fx.get("kind") or "unclassified_fixture").lower()
        fhnds, fbp, fev = _extract_provenance_handles(fx)
        item = {
            "id": str(fx.get("fixture_id") or fx.get("id") or f"FX_{len(adapted_fixtures)+1}"),
            "kind": fkind,
            "movable": fkind in ("bed", "chair", "table", "desk", "sofa"),
            "visible_polygons": [[[round(fbb[0], 2), round(fbb[1], 2)], [round(fbb[2], 2), round(fbb[1], 2)], [round(fbb[2], 2), round(fbb[3], 2)], [round(fbb[0], 2), round(fbb[3], 2)]]],
            "visible_segments": [],
            "center": [round(fc[0], 1), round(fc[1], 1)],
            "source_handles": fhnds,
            "block_instance_path": fbp,
            "provenance": "auto_detected_from_cad",
        }
        adapted_fixtures.append(item)
        if ("ngủ" in ex_name_low or "ngu" in ex_name_low or "bed" in ex_name_low) and any(t in fkind for t in ("lavabo", "toilet", "wc", "shower")):
            swallowed_wet_fixtures.append({"fixture_id": item["id"], "kind": fkind, "source_handles": fhnds, "center": item["center"]})

    # Detect gaps >= 400 mm between collinear verified CAD walls along the room perimeter that have NO accepted MCP opening!
    unrecognized_wall_gaps: List[Dict[str, Any]] = []
    # Group vertical & horizontal collinear verified walls along perimeter
    for axis_mode in ("vertical", "horizontal"):
        segs: List[Tuple[float, float, float, str]] = []  # (coord, t0, t1, wid)
        for vw in verified_walls:
            bb = vw["_bounds_xy"]
            dx_w, dy_w = bb[2] - bb[0], bb[3] - bb[1]
            if axis_mode == "vertical" and dy_w >= dx_w * 1.3 and dy_w >= 250.0:
                segs.append((0.5 * (bb[0] + bb[2]), bb[1], bb[3], vw["id"]))
            elif axis_mode == "horizontal" and dx_w >= dy_w * 1.3 and dx_w >= 250.0:
                segs.append((0.5 * (bb[1] + bb[3]), bb[0], bb[2], vw["id"]))
        # Cluster by coord within 220 mm
        segs.sort(key=lambda x: (x[0], x[1]))
        groups: List[List[Tuple[float, float, float, str]]] = []
        for s in segs:
            if groups and abs(s[0] - groups[-1][0][0]) <= 220.0:
                groups[-1].append(s)
            else:
                groups.append([s])
        for grp in groups:
            grp.sort(key=lambda x: x[1])
            for idx in range(len(grp) - 1):
                g0, g1 = grp[idx][2], grp[idx + 1][1]
                gap_w = g1 - g0
                if 400.0 <= gap_w <= 4000.0:
                    coord = 0.5 * (grp[idx][0] + grp[idx + 1][0])
                    gmid = (coord, 0.5 * (g0 + g1)) if axis_mode == "vertical" else (0.5 * (g0 + g1), coord)
                    # Check if any accepted opening covers this gap midpoint
                    covered = any(
                        (op["bounds_xy"] is not None and op["bounds_xy"][0] - 250.0 <= gmid[0] <= op["bounds_xy"][2] + 250.0 and op["bounds_xy"][1] - 250.0 <= gmid[1] <= op["bounds_xy"][3] + 250.0)
                        for op in accepted_openings
                    )
                    if not covered and _dist_pt_seg(gmid, rpts[0], rpts[0]) >= 0.0:
                        min_d_edge = min(_dist_pt_seg(gmid, e[0], e[1]) for e in redges)
                        if min_d_edge <= 300.0:
                            unrecognized_wall_gaps.append({
                                "axis": axis_mode,
                                "between_walls": [grp[idx][3], grp[idx + 1][3]],
                                "gap_width_mm": round(gap_w, 1),
                                "gap_midpoint": [round(gmid[0], 1), round(gmid[1], 1)],
                                "reason": "Perimeter gap between verified CAD walls has no corresponding MCP recognized opening (possible missed window/door — cannot conclude environmental absent!).",
                            })

    no_leak_heuristics_triggered = (
        (not balcony_label_in_bedroom)
        and (not engulfed_balcony_sliders)
        and (not swallowed_wet_fixtures)
    )
    align_status = wall_alignment["alignment_status"]
    unaligned_edges_cnt = int(wall_alignment["unaligned_edges_count"])
    intrusion_edges_cnt = int(wall_alignment["wall_inner_face_intrusion_edges_count"])
    wall_ov_m2 = float(wall_alignment["wall_overlap_area_m2"])
    ver_ref_walls_cnt = int(wall_alignment["verified_reference_walls_count"])
    aligned_ratio = float(wall_alignment["aligned_perimeter_ratio"])
    max_edge_dev = wall_alignment["max_edge_deviation_mm"]

    boundary_issues: List[str] = []
    if not appears_enclosed:
        boundary_issues.append("BOUNDARY_OPEN_OR_SEMI_OPEN_NOT_WALL_ENCLOSED")
    if balcony_label_in_bedroom or engulfed_balcony_sliders:
        boundary_issues.append("BOUNDARY_MERGED_OR_LEAKED_ACROSS_BALCONY_OPENING")
    if swallowed_wet_fixtures:
        boundary_issues.append("BOUNDARY_LEAKED_INTO_ADJACENT_WET_ROOM_FIXTURE")
    if is_grid_estimate:
        boundary_issues.append("BOUNDARY_MEASUREMENT_IS_GRID_ESTIMATE_NOT_DIRECT_VECTOR")
        if short_step_edges >= 1:
            boundary_issues.append("GRID_RASTER_STAIRSTEP_POLYGON_UNVERIFIED")
    elif meas_kind_low != "direct_measurement":
        boundary_issues.append("BOUNDARY_MEASUREMENT_KIND_NOT_DIRECT_VERIFIED")
    if intrusion_edges_cnt > 0 or wall_ov_m2 > 0.02 or align_status == "protrudes_past_wall_inner_face":
        boundary_issues.append("BOUNDARY_PROTRUDES_PAST_VERIFIED_WALL_INNER_FACE")
    if ver_ref_walls_cnt == 0:
        boundary_issues.append("BOUNDARY_MISSING_VERIFIED_WALL_REFERENCES")
    elif aligned_ratio < 0.92 or max_edge_dev is None or float(max_edge_dev) > 25.0:
        boundary_issues.append("BOUNDARY_DEVIATES_FROM_VERIFIED_WALL_FACES")
    if (not is_grid_estimate) and short_step_edges >= 3 and unaligned_edges_cnt > 0:
        boundary_issues.append("BOUNDARY_HAS_UNEXPLAINED_SHORT_STEP_EDGES")

    if not no_leak_heuristics_triggered:
        boundary_verification_status = "failed_leak_or_merge"
    elif intrusion_edges_cnt > 0 or wall_ov_m2 > 0.02 or align_status == "protrudes_past_wall_inner_face":
        boundary_verification_status = "failed_protrudes_past_wall_inner_face"
    elif not appears_enclosed:
        boundary_verification_status = "unverified_open_boundary"
    elif is_grid_estimate:
        boundary_verification_status = "unverified_grid_estimate"
    elif ver_ref_walls_cnt == 0 or meas_kind_low != "direct_measurement":
        boundary_verification_status = "unverified_missing_evidence"
    elif aligned_ratio < 0.92 or max_edge_dev is None or float(max_edge_dev) > 25.0 or ((not is_grid_estimate) and short_step_edges >= 3 and unaligned_edges_cnt > 0):
        boundary_verification_status = "unverified_alignment_deviation"
    else:
        boundary_verification_status = "verified"

    boundary_verified = boundary_verification_status == "verified"
    openings_scan_complete = (len(unrecognized_wall_gaps) == 0) and (not bool(raw_plan.get("data_truncated")))
    exterior_verified = all(op["is_exterior"] is not None for op in accepted_openings) and openings_scan_complete

    # Clean internal helper keys from verified_walls before returning
    clean_verified_walls = [{k: v for k, v in vw.items() if not k.startswith("_")} for vw in verified_walls]

    return {
        "target_space_id": space_id,
        "target_existing_name": target.get("existing_name"),
        "target_proposed_function": target.get("proposed_function"),
        "target_area_m2_raw": target.get("area_m2"),
        "target_units": units_str,
        "target_boundary_kind": bnd_kind_str,
        "target_measurement_kind": meas_kind_str,
        "target_grid_cell_mm": grid_cell_mm_opt,
        "room_polygon_raw": room_poly,
        "verified_cad_walls": clean_verified_walls,
        "derived_boundary_walls": derived_walls,
        "accepted_openings": accepted_openings,
        "adapted_fixtures": adapted_fixtures,
        "opening_audit_ledger": opening_audit_ledger,
        "opening_audit_summary": {
            "total_plan_openings": len(raw_openings),
            "accepted_on_boundary_count": sum(1 for x in opening_audit_ledger if x["decision"] == "accepted_on_boundary"),
            "rejected_linked_id_outside_count": sum(1 for x in opening_audit_ledger if x["decision"] == "rejected_linked_id_but_geometrically_outside"),
            "excluded_other_room_count": sum(1 for x in opening_audit_ledger if x["decision"] == "excluded_other_room"),
        },
        "boundary_integrity_audit": {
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
            "vertex_count": len(rpts),
            "short_raster_step_edges": short_step_edges,
            "wall_alignment_audit": wall_alignment,
            "balcony_label_in_bedroom": balcony_label_in_bedroom,
            "engulfed_balcony_sliders": engulfed_balcony_sliders,
            "swallowed_wet_fixtures": swallowed_wet_fixtures,
            "unrecognized_wall_gaps": unrecognized_wall_gaps,
            "issues": boundary_issues,
        },
        "scan_completeness": {
            "data_truncated": bool(raw_plan.get("data_truncated", False)),
            "openings_scan_status": "complete_verified" if openings_scan_complete else "incomplete_or_unverified",
            "unrecognized_wall_gaps_count": len(unrecognized_wall_gaps),
            "exterior_classification_verified": exterior_verified,
            "dossier_checked": dossier_checked,
            "boundary_verified": boundary_verified,
            "boundary_verification_status": boundary_verification_status,
            "no_exterior_opening_verified": False,  # NEVER assumed True without explicit architect/perimeter proof!
        },
    }
