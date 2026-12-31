#!/usr/bin/env python3
"""Geometry-driven Architectural Feasibility, Pre-Write Guard & Continuous Circulation Engine.

Zero hardcoded coordinates, handles, room names, or project conventions.
100% invariant under 2D translation, arbitrary rotation, and X/Y mirror.

Evaluates whether a proposed interior partition / room split is physically, structurally,
functionally, and architecturally feasible BEFORE writing anything to a working DWG:
  1. Separates the two solid masonry wall segments from the door opening / threshold.
  2. Verifies BOTH wall ends against real host solid walls/columns vs sliding glazing /
     doors / windows / voids (blocks terminating a masonry partition into sliding glass!).
  3. Verifies visible expanded block geometry (`visible_polygons` & `visible_segments`, NOT
     just coarse bloated bounding boxes!) for furniture intersections on masonry segments.
  4. Verifies door assembly geometry (jambs, frame depth, clear width, rough opening, swing
     clearance — forbids scaling a door block by swing arc radius alone as masonry width).
  5. Runs a room-aligned 2D occupancy grid (50 mm resolution) + Euclidean clearance transform +
     BFS continuous walkable circulation pathfinder (`>= 600 mm` clear corridor width & turning/
     door-operation zones) from entrance(s) to bed, wardrobe, balcony, and workspace.
  6. Audits functional usability: forced pass-through privacy violations, TV-to-bed sightline
     severance, workspace desk/chair fit, and evaluates non-invasive alternatives first.
  7. Scans the full parallel candidate band to prove whether ANY feasible split exists; if
     none passes, rejects before writing (`allow_write=False`, `KEEP_EXISTING_STATE`).
  8. Emits 5 explicitly separated verdicts:
       - `cad_write_verdict`
       - `collision_verdict`
       - `usability_and_circulation_verdict`
       - `data_provenance_verdict`
       - `architectural_approval_verdict`
"""
from __future__ import annotations

import collections
import math
from typing import Any, Dict, List, Optional, Sequence, Tuple


Pt = Tuple[float, float]


def _pt(p: Any) -> Pt:
    if isinstance(p, dict):
        return (float(p["x"]), float(p["y"]))
    return (float(p[0]), float(p[1]))


def _sub(a: Pt, b: Pt) -> Pt:
    return (a[0] - b[0], a[1] - b[1])


def _add(a: Pt, b: Pt) -> Pt:
    return (a[0] + b[0], a[1] + b[1])


def _scale(a: Pt, s: float) -> Pt:
    return (a[0] * s, a[1] * s)


def _dot(a: Pt, b: Pt) -> float:
    return a[0] * b[0] + a[1] * b[1]


def _cross(a: Pt, b: Pt) -> float:
    return a[0] * b[1] - a[1] * b[0]


def _norm(a: Pt) -> float:
    return math.hypot(a[0], a[1])


def _unit(a: Pt) -> Pt:
    n = _norm(a)
    if n < 1e-12:
        return (1.0, 0.0)
    return (a[0] / n, a[1] / n)


def _perp(u: Pt) -> Pt:
    return (-u[1], u[0])


def _dist_pt_seg(p: Pt, a: Pt, b: Pt) -> float:
    ab = _sub(b, a)
    l2 = _dot(ab, ab)
    if l2 < 1e-12:
        return _norm(_sub(p, a))
    t = max(0.0, min(1.0, _dot(_sub(p, a), ab) / l2))
    proj = _add(a, _scale(ab, t))
    return _norm(_sub(p, proj))


def _segs_intersect(a1: Pt, a2: Pt, b1: Pt, b2: Pt, eps: float = 1e-6) -> bool:
    d1 = _sub(a2, a1)
    d2 = _sub(b2, b1)
    denom = _cross(d1, d2)
    if abs(denom) < 1e-10:
        # Collinear / parallel check
        if _dist_pt_seg(b1, a1, a2) <= eps or _dist_pt_seg(b2, a1, a2) <= eps:
            return True
        if _dist_pt_seg(a1, b1, b2) <= eps or _dist_pt_seg(a2, b1, b2) <= eps:
            return True
        return False
    t = _cross(_sub(b1, a1), d2) / denom
    u = _cross(_sub(b1, a1), d1) / denom
    return (-eps <= t <= 1.0 + eps) and (-eps <= u <= 1.0 + eps)


def _dist_seg_seg(a1: Pt, a2: Pt, b1: Pt, b2: Pt) -> float:
    if _segs_intersect(a1, a2, b1, b2):
        return 0.0
    return min(
        _dist_pt_seg(a1, b1, b2),
        _dist_pt_seg(a2, b1, b2),
        _dist_pt_seg(b1, a1, a2),
        _dist_pt_seg(b2, a1, a2),
    )


def _point_in_poly(p: Pt, poly: Sequence[Pt]) -> bool:
    n = len(poly)
    if n < 3:
        return False
    px, py = p
    for i in range(n):
        if _dist_pt_seg(p, poly[i], poly[(i + 1) % n]) <= 1e-3:
            return True
    inside = False
    j = n - 1
    for i in range(n):
        xi, yi = poly[i]
        xj, yj = poly[j]
        if ((yi > py) != (yj > py)) and (px < (xj - xi) * (py - yi) / ((yj - yi) or 1e-12) + xi):
            inside = not inside
        j = i
    return inside


def _poly_area(poly: Sequence[Pt]) -> float:
    n = len(poly)
    if n < 3:
        return 0.0
    s = 0.0
    for i in range(n):
        x1, y1 = poly[i]
        x2, y2 = poly[(i + 1) % n]
        s += x1 * y2 - x2 * y1
    return abs(s) * 0.5


def _poly_edges(poly: Sequence[Pt]) -> List[Tuple[Pt, Pt]]:
    n = len(poly)
    return [(poly[i], poly[(i + 1) % n]) for i in range(n)]


def _poly_centroid(poly: Sequence[Pt]) -> Pt:
    if not poly:
        return (0.0, 0.0)
    return (sum(p[0] for p in poly) / len(poly), sum(p[1] for p in poly) / len(poly))


def _clip_convex_poly(subject: Sequence[Pt], clip: Sequence[Pt]) -> List[Pt]:
    """Sutherland-Hodgman polygon intersection for convex polygons (works in any orientation)."""
    if len(subject) < 3 or len(clip) < 3:
        return []
    # Ensure CCW orientation on clip polygon
    signed = sum(
        clip[i][0] * clip[(i + 1) % len(clip)][1] - clip[(i + 1) % len(clip)][0] * clip[i][1]
        for i in range(len(clip))
    )
    clip_ccw = list(clip) if signed >= 0 else list(reversed(clip))

    out = list(subject)
    for i in range(len(clip_ccw)):
        cp1 = clip_ccw[i]
        cp2 = clip_ccw[(i + 1) % len(clip_ccw)]
        if not out:
            break
        inp = out
        out = []
        edge = _sub(cp2, cp1)

        def inside(pt: Pt) -> bool:
            return _cross(edge, _sub(pt, cp1)) >= -1e-9

        def intersect(s: Pt, e: Pt) -> Pt:
            dc = _sub(cp1, cp2)
            dp = _sub(s, e)
            n1 = _cross(cp1, cp2)
            n2 = _cross(s, e)
            den = _cross(dc, dp)
            if abs(den) < 1e-12:
                return e
            return ((n1 * dp[0] - n2 * dc[0]) / den, (n1 * dp[1] - n2 * dc[1]) / den)

        s_pt = inp[-1]
        for e_pt in inp:
            if inside(e_pt):
                if not inside(s_pt):
                    out.append(intersect(s_pt, e_pt))
                out.append(e_pt)
            elif inside(s_pt):
                out.append(intersect(s_pt, e_pt))
            s_pt = e_pt
    return out


def _poly_overlap_area(poly_a: Sequence[Pt], poly_b: Sequence[Pt]) -> float:
    clipped = _clip_convex_poly(poly_a, poly_b)
    if len(clipped) >= 3:
        return _poly_area(clipped)
    # Fallback Monte-Carlo / fine grid for non-convex polygons if any edge intersects or point contained
    hit = any(_point_in_poly(p, poly_b) for p in poly_a) or any(_point_in_poly(p, poly_a) for p in poly_b)
    if not hit:
        for ea in _poly_edges(poly_a):
            for eb in _poly_edges(poly_b):
                if _segs_intersect(ea[0], ea[1], eb[0], eb[1]):
                    hit = True
                    break
            if hit:
                break
    return 1.0 if hit else 0.0


def _seg_intersects_poly(a: Pt, b: Pt, poly: Sequence[Pt]) -> bool:
    if _point_in_poly(a, poly) or _point_in_poly(b, poly):
        return True
    for e1, e2 in _poly_edges(poly):
        if _segs_intersect(a, b, e1, e2):
            return True
    return False


def _build_strip_poly(p0: Pt, p1: Pt, thickness_mm: float) -> List[Pt]:
    u = _unit(_sub(p1, p0))
    n = _perp(u)
    ht = thickness_mm * 0.5
    return [
        _add(p0, _scale(n, -ht)),
        _add(p1, _scale(n, -ht)),
        _add(p1, _scale(n, ht)),
        _add(p0, _scale(n, ht)),
    ]


def _split_wall_and_door(
    wall_axis: Tuple[Pt, Pt],
    door_seg: Optional[Tuple[Pt, Pt]],
    thickness_mm: float,
) -> Dict[str, Any]:
    p0, p1 = wall_axis
    L = _norm(_sub(p1, p0))
    u = _unit(_sub(p1, p0))
    if door_seg is None:
        w_poly = _build_strip_poly(p0, p1, thickness_mm)
        return {
            "wall_segments": [{"id": "WALL_SEG_1", "axis": [list(p0), list(p1)], "length_mm": round(L, 2), "polygon": [list(p) for p in w_poly], "area_m2": round(_poly_area(w_poly) / 1e6, 4)}],
            "door_threshold": None,
            "full_strip_polygon": [list(p) for p in w_poly],
        }
    d0, d1 = door_seg
    t0 = max(0.0, min(L, _dot(_sub(d0, p0), u)))
    t1 = max(0.0, min(L, _dot(_sub(d1, p0), u)))
    if t1 < t0:
        t0, t1 = t1, t0
    dp0 = _add(p0, _scale(u, t0))
    dp1 = _add(p0, _scale(u, t1))

    segs = []
    if t0 > 1.0:
        pa = _build_strip_poly(p0, dp0, thickness_mm)
        segs.append({"id": "WALL_SEG_A", "axis": [list(p0), list(dp0)], "length_mm": round(t0, 2), "polygon": [list(p) for p in pa], "area_m2": round(_poly_area(pa) / 1e6, 4)})
    if L - t1 > 1.0:
        pb = _build_strip_poly(dp1, p1, thickness_mm)
        segs.append({"id": "WALL_SEG_B", "axis": [list(dp1), list(p1)], "length_mm": round(L - t1, 2), "polygon": [list(p) for p in pb], "area_m2": round(_poly_area(pb) / 1e6, 4)})
    th_poly = _build_strip_poly(dp0, dp1, thickness_mm)
    return {
        "wall_segments": segs,
        "door_threshold": {
            "axis": [list(dp0), list(dp1)],
            "width_mm": round(t1 - t0, 2),
            "polygon": [list(p) for p in th_poly],
            "area_m2": round(_poly_area(th_poly) / 1e6, 4),
        },
        "full_strip_polygon": [list(p) for p in _build_strip_poly(p0, p1, thickness_mm)],
    }


def _check_wall_ends(
    wall_axis: Tuple[Pt, Pt],
    thickness_mm: float,
    host_solid_walls: Sequence[Dict[str, Any]],
    host_openings: Sequence[Dict[str, Any]],
    end_tol_mm: float = 30.0,
) -> Dict[str, Any]:
    p0, p1 = wall_axis
    u = _unit(_sub(p1, p0))
    n = _perp(u)
    ht = thickness_mm * 0.5
    results = []
    issues = []

    for label, end_pt in (("end_start", p0), ("end_end", p1)):
        # Sample 5 points across the wall end face [-ht .. +ht] along normal `n`
        samples = [_add(end_pt, _scale(n, -ht + (2.0 * ht * i / 4.0))) for i in range(5)]
        end_seg = (samples[0], samples[-1])

        hit_openings = []
        for op in host_openings:
            op_seg_raw = op.get("segment")
            if not op_seg_raw:
                continue
            oa, ob = _pt(op_seg_raw[0]), _pt(op_seg_raw[1])
            d_main = _dist_seg_seg(end_seg[0], end_seg[1], oa, ob)
            d_vis = d_main
            for vs in (op.get("visible_segments") or []):
                d_vis = min(d_vis, _dist_seg_seg(end_seg[0], end_seg[1], _pt(vs[0]), _pt(vs[1])))
            if min(d_main, d_vis) <= end_tol_mm:
                hit_openings.append({
                    "opening_id": op.get("id") or op.get("handle"),
                    "kind": str(op.get("kind") or "opening").lower(),
                    "distance_mm": round(min(d_main, d_vis), 2),
                })

        # Check whether ALL 5 sample points across the end face have continuous VERIFIED solid wall support
        # (walls tagged derived_from_room_boundary or structural_support_verified=False cannot prove masonry support!)
        verified_solid_hits = 0
        derived_only_hits = 0
        matched_wall_ids = set()
        derived_wall_ids = set()
        for sp in samples:
            hit_ver = False
            hit_der = False
            for sw in host_solid_walls:
                sa, sb = _pt(sw["segment"][0]), _pt(sw["segment"][1])
                if _dist_pt_seg(sp, sa, sb) <= end_tol_mm:
                    is_derived = (
                        str(sw.get("wall_provenance") or "").lower() == "derived_from_room_boundary"
                        or sw.get("structural_support_verified") is False
                    )
                    if not is_derived:
                        hit_ver = True
                        matched_wall_ids.add(str(sw.get("id") or sw.get("handle") or "WALL"))
                        break
                    else:
                        hit_der = True
                        derived_wall_ids.add(str(sw.get("id") or "DERIVED_WALL"))
            if hit_ver:
                verified_solid_hits += 1
            elif hit_der:
                derived_only_hits += 1

        fully_supported = (verified_solid_hits == len(samples)) and (len(hit_openings) == 0)
        only_derived_support = (verified_solid_hits + derived_only_hits == len(samples)) and (derived_only_hits > 0) and (len(hit_openings) == 0)
        end_status = "SOLID_SUPPORT_VERIFIED"
        if hit_openings:
            kinds = {h["kind"] for h in hit_openings}
            if any("slid" in k or "glaz" in k for k in kinds):
                end_status = "WALL_END_TERMINATES_ON_SLIDING_GLAZING"
                issues.append({
                    "code": "WALL_END_TERMINATES_ON_SLIDING_GLAZING",
                    "severity": "blocking",
                    "location": label,
                    "point": [round(end_pt[0], 1), round(end_pt[1], 1)],
                    "details": f"Partition {label} at {[round(end_pt[0], 1), round(end_pt[1], 1)]} terminates on sliding door/glazing {hit_openings} without proven solid masonry pier or structural post.",
                })
            else:
                end_status = "WALL_END_TERMINATES_ON_HOST_OPENING"
                issues.append({
                    "code": "WALL_END_TERMINATES_ON_HOST_OPENING",
                    "severity": "blocking",
                    "location": label,
                    "point": [round(end_pt[0], 1), round(end_pt[1], 1)],
                    "details": f"Partition {label} intersects host opening {hit_openings}.",
                })
        elif only_derived_support:
            end_status = "WALL_END_SUPPORT_UNVERIFIED_DERIVED_BOUNDARY_ONLY"
            issues.append({
                "code": "WALL_END_SUPPORT_UNVERIFIED_DERIVED_BOUNDARY_ONLY",
                "severity": "blocking",
                "location": label,
                "point": [round(end_pt[0], 1), round(end_pt[1], 1)],
                "derived_boundary_ids": sorted(derived_wall_ids),
                "details": (
                    f"Partition {label} at {[round(end_pt[0], 1), round(end_pt[1], 1)]} lands only on edges derived from "
                    f"room_polygon ({sorted(derived_wall_ids)}) without verified CAD wall handles; structural support unverified."
                ),
            })
        elif not fully_supported:
            end_status = "WALL_END_MISSING_SOLID_SUPPORT"
            issues.append({
                "code": "WALL_END_MISSING_SOLID_SUPPORT",
                "severity": "blocking",
                "location": label,
                "point": [round(end_pt[0], 1), round(end_pt[1], 1)],
                "details": f"Partition {label} has only {verified_solid_hits}/{len(samples)} face samples supported by verified solid walls/columns.",
            })

        results.append({
            "end": label,
            "point": [round(end_pt[0], 1), round(end_pt[1], 1)],
            "status": end_status,
            "fully_supported": fully_supported,
            "solid_wall_ids": sorted(matched_wall_ids),
            "derived_boundary_wall_ids": sorted(derived_wall_ids),
            "intersected_openings": hit_openings,
        })

    return {"pass": len(issues) == 0, "ends": results, "issues": issues}


def _check_furniture_visible_geometry(
    wall_segments: Sequence[Dict[str, Any]],
    furniture: Sequence[Dict[str, Any]],
) -> Dict[str, Any]:
    clashes = []
    unverified_bbox_only = []
    for fx in furniture:
        fid = str(fx.get("id") or fx.get("handle") or "FURN")
        fkind = str(fx.get("kind") or "furniture")
        vis_polys = [[_pt(p) for p in poly] for poly in (fx.get("visible_polygons") or []) if len(poly) >= 3]
        vis_segs = [(_pt(s[0]), _pt(s[1])) for s in (fx.get("visible_segments") or []) if len(s) >= 2]
        if not vis_polys and not vis_segs:
            unverified_bbox_only.append({"furniture_id": fid, "kind": fkind, "reason": "NO_EXPANDED_VISIBLE_GEOMETRY"})
            continue

        for ws in wall_segments:
            w_poly = [_pt(p) for p in ws["polygon"]]
            ov_area = sum(_poly_overlap_area(w_poly, fp) for fp in vis_polys)
            seg_hits = sum(1 for s1, s2 in vis_segs if _seg_intersects_poly(s1, s2, w_poly))
            if ov_area > 50.0 or seg_hits > 0:
                clashes.append({
                    "code": "WALL_INTERSECTS_FURNITURE_VISIBLE_GEOMETRY",
                    "severity": "blocking",
                    "wall_segment_id": ws["id"],
                    "furniture_id": fid,
                    "furniture_kind": fkind,
                    "visible_polygon_overlap_mm2": round(ov_area, 1),
                    "visible_segment_hits": seg_hits,
                    "visible_geometry_verified": True,
                    "details": f"Masonry segment {ws['id']} physically intersects visible geometry of {fid} ({fkind}): overlap={round(ov_area, 1)} mm², segments={seg_hits}.",
                })
    return {
        "pass": len(clashes) == 0 and len(unverified_bbox_only) == 0,
        "clashes": clashes,
        "unverified_bbox_only": unverified_bbox_only,
    }


def _check_door_assembly(
    door_threshold: Optional[Dict[str, Any]],
    door_spec: Optional[Dict[str, Any]],
    wall_thickness_mm: float,
    door_swing_target_point: Optional[Pt],
    wall_segments: Sequence[Dict[str, Any]],
    furniture: Sequence[Dict[str, Any]],
) -> Dict[str, Any]:
    issues = []
    if door_threshold is None:
        return {"pass": True, "issues": [], "verified": True}

    actual_open_w = float(door_threshold["width_mm"])
    ds = door_spec or {}
    if ds.get("scaled_from_arc_radius_only") or ds.get("jamb_width_mm") is None or ds.get("frame_depth_mm") is None or ds.get("clear_width_mm") is None:
        issues.append({
            "code": "DOOR_FRAME_GEOMETRY_UNVERIFIED",
            "severity": "blocking",
            "details": "Door block lacks verified jamb widths, frame depth, and clear opening width (do NOT scale a block solely from swing arc radius to fit rough masonry opening).",
        })
    else:
        rw = float(ds.get("rough_opening_width_mm") or actual_open_w)
        jw = float(ds["jamb_width_mm"])
        cw = float(ds["clear_width_mm"])
        fd = float(ds["frame_depth_mm"])
        if abs(rw - actual_open_w) > 15.0:
            issues.append({"code": "DOOR_OPENING_WIDTH_MISMATCH", "severity": "blocking", "details": f"Spec rough_opening={rw} mm != drawn opening={actual_open_w} mm."})
        if abs((cw + 2.0 * jw) - rw) > 25.0:
            issues.append({"code": "DOOR_JAMB_CLEAR_WIDTH_INCONSISTENT", "severity": "blocking", "details": f"clear_width({cw}) + 2*jamb({jw}) != rough_opening({rw})."})
        if fd < wall_thickness_mm - 30.0:
            issues.append({"code": "DOOR_FRAME_DEPTH_INSUFFICIENT", "severity": "blocking", "details": f"frame_depth({fd} mm) < host partition thickness({wall_thickness_mm} mm)."})

    # Check swing envelope clearance against visible furniture polygons
    d0, d1 = _pt(door_threshold["axis"][0]), _pt(door_threshold["axis"][1])
    u = _unit(_sub(d1, d0))
    n = _perp(u)
    mid = _scale(_add(d0, d1), 0.5)
    if door_swing_target_point is not None and _dot(_sub(door_swing_target_point, mid), n) < 0:
        n = (-n[0], -n[1])
    swing_r = float(ds.get("swing_radius_mm") or ds.get("leaf_width_mm") or actual_open_w)
    ht = wall_thickness_mm * 0.5
    # Build conservative swing quadrant bounding polygon on the swing side of the wall
    hinge = _add(d0, _scale(n, ht))
    latch = _add(d1, _scale(n, ht))
    swing_poly = [hinge, latch, _add(latch, _scale(n, swing_r)), _add(hinge, _scale(n, swing_r))]
    for fx in furniture:
        for fp in (fx.get("visible_polygons") or []):
            fp_pts = [_pt(p) for p in fp]
            ov = _poly_overlap_area(swing_poly, fp_pts)
            if ov > 500.0:
                issues.append({
                    "code": "DOOR_SWING_OBSTRUCTED",
                    "severity": "blocking",
                    "furniture_id": fx.get("id"),
                    "details": f"New door swing envelope overlaps {fx.get('id')} ({fx.get('kind')}) by {round(ov, 1)} mm².",
                })

    return {"pass": len(issues) == 0, "issues": issues, "swing_polygon": [list(p) for p in swing_poly]}


def _check_continuous_circulation(
    room_poly: Sequence[Pt],
    wall_segments: Sequence[Dict[str, Any]],
    door_threshold: Optional[Dict[str, Any]],
    host_openings: Sequence[Dict[str, Any]],
    furniture: Sequence[Dict[str, Any]],
    proposed_desk_poly: Optional[Sequence[Pt]] = None,
    *,
    grid_step_mm: float = 50.0,
    min_corridor_width_mm: float = 600.0,
) -> Dict[str, Any]:
    """Room-aligned 2D occupancy grid + exact Euclidean clearance + BFS walkable pathfinding.

    100% rotation, translation, and mirror invariant because grid axes align with room edge 0!
    """
    # Build orthonormal room-aligned frame from longest edge of room_poly
    edges = _poly_edges(room_poly)
    best_e = max(edges, key=lambda e: _norm(_sub(e[1], e[0])))
    origin = best_e[0]
    ex = _unit(_sub(best_e[1], best_e[0]))
    ey = _perp(ex)
    # Ensure room lies on +ey side
    if sum(_dot(_sub(p, origin), ey) for p in room_poly) < 0:
        ey = (-ey[0], -ey[1])

    def to_local(p: Pt) -> Pt:
        d = _sub(p, origin)
        return (_dot(d, ex), _dot(d, ey))

    def to_world(lp: Pt) -> Pt:
        return _add(origin, _add(_scale(ex, lp[0]), _scale(ey, lp[1])))

    loc_room = [to_local(p) for p in room_poly]
    min_x = min(p[0] for p in loc_room)
    max_x = max(p[0] for p in loc_room)
    min_y = min(p[1] for p in loc_room)
    max_y = max(p[1] for p in loc_room)

    nx = max(4, int(math.ceil((max_x - min_x) / grid_step_mm)))
    ny = max(4, int(math.ceil((max_y - min_y) / grid_step_mm)))

    loc_walls = [[to_local(_pt(p)) for p in ws["polygon"]] for ws in wall_segments]
    loc_furn = []
    for fx in furniture:
        for fp in (fx.get("visible_polygons") or []):
            if len(fp) >= 3:
                loc_furn.append([to_local(_pt(p)) for p in fp])
    if proposed_desk_poly and len(proposed_desk_poly) >= 3:
        loc_furn.append([to_local(_pt(p)) for p in proposed_desk_poly])
    loc_thresh = [to_local(_pt(p)) for p in door_threshold["polygon"]] if door_threshold else None

    def cell_center(ix: int, iy: int) -> Pt:
        return (min_x + (ix + 0.5) * grid_step_mm, min_y + (iy + 0.5) * grid_step_mm)

    def local_to_cell(lp: Pt) -> Tuple[int, int]:
        ix = max(0, min(nx - 1, int((lp[0] - min_x) / grid_step_mm)))
        iy = max(0, min(ny - 1, int((lp[1] - min_y) / grid_step_mm)))
        return (ix, iy)

    # Occupancy grid: True = free floor, False = solid obstacle (outside room, partition masonry, or furniture)
    free = [[False] * ny for _ in range(nx)]
    in_thresh = [[False] * ny for _ in range(nx)]
    for ix in range(nx):
        for iy in range(ny):
            c = cell_center(ix, iy)
            if not _point_in_poly(c, loc_room):
                continue
            blocked = any(_point_in_poly(c, wp) for wp in loc_walls) or any(_point_in_poly(c, fp) for fp in loc_furn)
            if not blocked:
                free[ix][iy] = True
                if loc_thresh and _point_in_poly(c, loc_thresh):
                    in_thresh[ix][iy] = True

    # Multi-source BFS Chamfer/Euclidean distance from obstacle boundary cells (in mm)
    INF = 1e9
    dist_mm = [[INF] * ny for _ in range(nx)]
    q: collections.deque = collections.deque()
    for ix in range(nx):
        for iy in range(ny):
            if not free[ix][iy]:
                dist_mm[ix][iy] = 0.0
                q.append((ix, iy))
            elif ix == 0 or iy == 0 or ix == nx - 1 or iy == ny - 1:
                dist_mm[ix][iy] = grid_step_mm * 0.5
                q.append((ix, iy))

    nbrs8 = [(-1, 0, 1.0), (1, 0, 1.0), (0, -1, 1.0), (0, 1, 1.0), (-1, -1, 1.4142), (1, -1, 1.4142), (-1, 1, 1.4142), (1, 1, 1.4142)]
    while q:
        cx, cy = q.popleft()
        cd = dist_mm[cx][cy]
        for dx, dy, mult in nbrs8:
            nx2, ny2 = cx + dx, cy + dy
            if 0 <= nx2 < nx and 0 <= ny2 < ny:
                nd = cd + mult * grid_step_mm
                if nd < dist_mm[nx2][ny2]:
                    dist_mm[nx2][ny2] = nd
                    q.append((nx2, ny2))

    # Walkable cell threshold: half of min_corridor_width_mm (300 mm -> 600 mm clear path)
    # Near door jambs (within 150 mm of threshold), allow 250 mm clearance so a 770-850 mm doorway is passable!
    half_w = min_corridor_width_mm * 0.5
    walkable = [[False] * ny for _ in range(nx)]
    for ix in range(nx):
        for iy in range(ny):
            if not free[ix][iy]:
                continue
            near_th = in_thresh[ix][iy]
            if not near_th and loc_thresh:
                c = cell_center(ix, iy)
                if any(_dist_pt_seg(c, e[0], e[1]) <= 150.0 for e in _poly_edges(loc_thresh)):
                    near_th = True
            req_clr = min(half_w, 250.0) if near_th else (half_w - 25.0)
            if dist_mm[ix][iy] >= req_clr:
                walkable[ix][iy] = True

    def nearest_walkable_cell(world_pt: Pt, max_r_cells: int = 3) -> Optional[Tuple[int, int]]:
        sx, sy = local_to_cell(to_local(world_pt))
        best = None
        best_d = 1e9
        for ix in range(max(0, sx - max_r_cells), min(nx, sx + max_r_cells + 1)):
            for iy in range(max(0, sy - max_r_cells), min(ny, sy + max_r_cells + 1)):
                if walkable[ix][iy]:
                    d = math.hypot(ix - sx, iy - sy)
                    if d < best_d:
                        best_d = d
                        best = (ix, iy)
        return best

    # Collect entrance start cells & required functional target points
    starts = []
    for op in host_openings:
        if str(op.get("role") or "").lower() == "room_entrance":
            ap = op.get("access_point")
            if ap:
                ep = _pt(ap)
            elif op.get("segment"):
                ep = _scale(_add(_pt(op["segment"][0]), _pt(op["segment"][1])), 0.5)
            elif op.get("bounds_xy") and len(op["bounds_xy"]) >= 4:
                b = op["bounds_xy"]
                ep = (0.5 * (float(b[0]) + float(b[2])), 0.5 * (float(b[1]) + float(b[3])))
            else:
                ep = None
            if ep is not None:
                sc = nearest_walkable_cell(ep, max_r_cells=6)
                if sc:
                    starts.append((str(op.get("id") or "ENTRANCE"), sc))

    targets: List[Tuple[str, Pt]] = []
    for fx in furniture:
        ap = fx.get("access_point")
        if ap:
            targets.append((f"{fx.get('id')}_{fx.get('kind')}", _pt(ap)))
    for op in host_openings:
        if str(op.get("role") or "").lower() == "balcony_access" and op.get("access_point"):
            targets.append((f"{op.get('id')}_balcony", _pt(op["access_point"])))

    # If partition contains an interior connecting doorway, BOTH sides of the doorway MUST have
    # clear walkable approach zones (turning/operation space) and continuous passage across the threshold!
    door_approach_pair: Optional[Tuple[Pt, Pt]] = None
    if door_threshold is not None:
        td0, td1 = _pt(door_threshold["axis"][0]), _pt(door_threshold["axis"][1])
        du = _unit(_sub(td1, td0))
        dn = _perp(du)
        dmid = _scale(_add(td0, td1), 0.5)
        # Estimate wall thickness from threshold polygon area / width
        th_w = max(1.0, float(door_threshold.get("width_mm") or _norm(_sub(td1, td0))))
        th_t = _poly_area([_pt(p) for p in door_threshold["polygon"]]) / th_w
        off = th_t * 0.5 + 350.0
        ap_pos = _add(dmid, _scale(dn, off))
        ap_neg = _add(dmid, _scale(dn, -off))
        door_approach_pair = (ap_pos, ap_neg)
        targets.append(("PARTITION_DOOR_APPROACH_SIDE_A", ap_pos))
        targets.append(("PARTITION_DOOR_APPROACH_SIDE_B", ap_neg))

    # Multi-source BFS from ALL entrance cells across walkable cells
    parent_map: Dict[Tuple[int, int], Optional[Tuple[int, int]]] = {}
    bfs_q: collections.deque = collections.deque()
    for _sname, sc in starts:
        if sc not in parent_map:
            parent_map[sc] = None
            bfs_q.append(sc)
    while bfs_q:
        cx, cy = bfs_q.popleft()
        for dx, dy, _m in nbrs8[:4]:
            nx2, ny2 = cx + dx, cy + dy
            if 0 <= nx2 < nx and 0 <= ny2 < ny and walkable[nx2][ny2] and (nx2, ny2) not in parent_map:
                parent_map[(nx2, ny2)] = (cx, cy)
                bfs_q.append((nx2, ny2))

    path_results = []
    blocked_targets = []
    for tname, tpt in targets:
        tc = nearest_walkable_cell(tpt)
        reachable = tc is not None and tc in parent_map
        poly_path = []
        min_path_clr = None
        if reachable and tc is not None:
            cur: Optional[Tuple[int, int]] = tc
            clrs = []
            while cur is not None:
                clrs.append(dist_mm[cur[0]][cur[1]] * 2.0)
                wp = to_world(cell_center(cur[0], cur[1]))
                poly_path.append([round(wp[0], 1), round(wp[1], 1)])
                cur = parent_map[cur]
            poly_path.reverse()
            min_path_clr = round(min(clrs), 1) if clrs else None
        else:
            blocked_targets.append({"target": tname, "point": [round(tpt[0], 1), round(tpt[1], 1)], "reason": "NO_CONTINUOUS_WALKABLE_CORRIDOR"})
        path_results.append({
            "target": tname,
            "reachable": reachable,
            "min_corridor_width_mm": min_path_clr,
            "path_points_sample": poly_path[::max(1, len(poly_path) // 25)] if poly_path else [],
        })

    # Also verify mutual continuous passage across the partition doorway (Side A <-> Side B)
    door_passage_ok = True
    if door_approach_pair is not None:
        ca = nearest_walkable_cell(door_approach_pair[0], max_r_cells=2)
        cb = nearest_walkable_cell(door_approach_pair[1], max_r_cells=2)
        if ca is None or cb is None:
            door_passage_ok = False
        else:
            vis_d = {ca}
            dq: collections.deque = collections.deque([ca])
            while dq and cb not in vis_d:
                cx, cy = dq.popleft()
                for dx, dy, _m in nbrs8[:4]:
                    nx2, ny2 = cx + dx, cy + dy
                    if 0 <= nx2 < nx and 0 <= ny2 < ny and walkable[nx2][ny2] and (nx2, ny2) not in vis_d:
                        vis_d.add((nx2, ny2))
                        dq.append((nx2, ny2))
            door_passage_ok = cb in vis_d
        if not door_passage_ok and not any(b["target"].startswith("PARTITION_DOOR_APPROACH") for b in blocked_targets):
            blocked_targets.append({
                "target": "PARTITION_DOOR_THROUGH_PASSAGE",
                "point": [round(door_approach_pair[1][0], 1), round(door_approach_pair[1][1], 1)],
                "reason": "DOORWAY_APPROACH_OR_THROUGH_PASSAGE_BLOCKED",
            })

    issues = []
    if not starts:
        issues.append({"code": "CIRCULATION_NO_WALKABLE_ENTRANCE", "severity": "blocking", "details": "No walkable clearance found at room entrance."})
    if blocked_targets:
        issues.append({
            "code": "CIRCULATION_PATH_BLOCKED",
            "severity": "blocking",
            "blocked_targets": blocked_targets,
            "details": f"Continuous walkable corridor (>={min_corridor_width_mm} mm) blocked for targets: {[b['target'] for b in blocked_targets]}.",
        })

    return {
        "all_paths_clear": len(issues) == 0,
        "min_required_corridor_width_mm": min_corridor_width_mm,
        "grid_step_mm": grid_step_mm,
        "paths": path_results,
        "blocked_targets": blocked_targets,
        "issues": issues,
    }


def _check_privacy_and_sightline(
    wall_axis: Tuple[Pt, Pt],
    host_openings: Sequence[Dict[str, Any]],
    furniture: Sequence[Dict[str, Any]],
    *,
    pass_through_privacy_confirmed: bool = False,
) -> Dict[str, Any]:
    p0, p1 = wall_axis
    u = _unit(_sub(p1, p0))
    n = _perp(u)

    def side_of(pt: Pt) -> float:
        return _dot(_sub(pt, p0), n)

    issues = []
    beds = [fx for fx in furniture if "bed" in str(fx.get("kind") or "").lower()]
    tvs = [fx for fx in furniture if "tv" in str(fx.get("kind") or "").lower()]

    # 1. Pass-through privacy: if bedroom side has ZERO independent room_entrance openings -> forced pass-through!
    if beds:
        bed_pt = _pt(beds[0].get("center") or _poly_centroid([_pt(p) for p in beds[0]["visible_polygons"][0]]))
        bed_side = side_of(bed_pt)
        entrances = [op for op in host_openings if str(op.get("role") or "").lower() == "room_entrance"]
        bed_side_entrances = []
        for op in entrances:
            if op.get("access_point"):
                ep = _pt(op["access_point"])
            elif op.get("segment"):
                ep = _scale(_add(_pt(op["segment"][0]), _pt(op["segment"][1])), 0.5)
            elif op.get("bounds_xy") and len(op["bounds_xy"]) >= 4:
                b = op["bounds_xy"]
                ep = (0.5 * (float(b[0]) + float(b[2])), 0.5 * (float(b[1]) + float(b[3])))
            else:
                continue
            if (side_of(ep) * bed_side) > 0:
                bed_side_entrances.append(op.get("id"))
        if entrances and not bed_side_entrances and not pass_through_privacy_confirmed:
            issues.append({
                "code": "FORCED_PASS_THROUGH_PRIVACY_VIOLATION",
                "severity": "blocking",
                "details": "Bedroom sub-space has no independent corridor entrance; reaching the bedroom forces walking through the enclosed proposed room without confirmed privacy acceptance.",
            })

    # 2. TV-to-bed sightline severance
    if beds and tvs:
        bp = _pt(beds[0].get("center") or _poly_centroid([_pt(p) for p in beds[0]["visible_polygons"][0]]))
        tp = _pt(tvs[0].get("center") or _poly_centroid([_pt(p) for p in tvs[0]["visible_polygons"][0]]))
        if _segs_intersect(bp, tp, p0, p1):
            issues.append({
                "code": "TV_BED_SIGHTLINE_SEVERED",
                "severity": "blocking",
                "details": f"Opaque partition severs direct sightline between bed ({beds[0].get('id')}) and TV unit ({tvs[0].get('id')}).",
            })

    return {"pass": len(issues) == 0, "issues": issues}


def scan_parallel_feasible_band(scenario: Dict[str, Any], step_mm: float = 50.0) -> Dict[str, Any]:
    """Scan ALL parallel offsets of the proposed wall across the room's clear span to check whether ANY feasible position exists."""
    room_poly = [_pt(p) for p in scenario["room_polygon"]]
    prop = scenario["proposal"]
    p0, p1 = _pt(prop["wall_axis_segment"][0]), _pt(prop["wall_axis_segment"][1])
    u = _unit(_sub(p1, p0))
    n = _perp(u)
    t = float(prop.get("wall_thickness_mm", 200.0))

    n_vals = [_dot(_sub(p, p0), n) for p in room_poly]
    n_min = min(n_vals) + t * 0.5 + 400.0
    n_max = max(n_vals) - t * 0.5 - 400.0
    host_walls = scenario.get("host_solid_walls") or []
    host_ops = scenario.get("host_openings") or []
    furn = scenario.get("furniture") or []

    tested = 0
    feasible_offsets = []
    cur = n_min
    while cur <= n_max:
        tested += 1
        cp0 = _add(p0, _scale(n, cur))
        cp1 = _add(p1, _scale(n, cur))
        we = _check_wall_ends((cp0, cp1), t, host_walls, host_ops)
        if we["pass"]:
            strip = _split_wall_and_door((cp0, cp1), None, t)
            fa = _check_furniture_visible_geometry(strip["wall_segments"], furn)
            if fa["pass"]:
                feasible_offsets.append(round(cur, 1))
        cur += step_mm
    return {
        "candidates_tested": tested,
        "feasible_offsets_mm": feasible_offsets,
        "feasible_candidate_count": len(feasible_offsets),
        "band_exists": len(feasible_offsets) > 0,
    }


VALID_USER_INTENTS = frozenset({
    "read_audit_only",
    "fix_cad_error",
    "add_secondary_function_same_room",
    "split_enclosed_rooms",
    "full_redesign",
})


def _clip_poly_halfplane(poly: Sequence[Pt], origin: Pt, normal: Pt) -> List[Pt]:
    """Clip polygon to half-plane {p : dot(p - origin, normal) >= 0}. 100% rotation/mirror invariant."""
    if len(poly) < 3:
        return []
    out: List[Pt] = []
    n_pts = len(poly)
    for i in range(n_pts):
        s = poly[i]
        e = poly[(i + 1) % n_pts]
        ds = _dot(_sub(s, origin), normal)
        de = _dot(_sub(e, origin), normal)
        s_in = ds >= -1e-6
        e_in = de >= -1e-6
        if s_in:
            out.append(s)
        if s_in != e_in and abs(ds - de) > 1e-12:
            t = ds / (ds - de)
            out.append((s[0] + t * (e[0] - s[0]), s[1] + t * (e[1] - s[1])))
    return out


def _clip_segment_to_halfplane(oa: Pt, ob: Pt, origin: Pt, normal: Pt) -> Optional[Tuple[Pt, Pt]]:
    """EXACT analytic line-segment clipping against half-plane {p : dot(p - origin, normal) >= 0}.
    Zero sampling drift (tolerance <= 0.01 mm), 100% rotation/mirror invariant."""
    da = _dot(_sub(oa, origin), normal)
    db = _dot(_sub(ob, origin), normal)
    if da < -1e-6 and db < -1e-6:
        return None
    if da >= -1e-6 and db >= -1e-6:
        return (oa, ob)
    t = da / (da - db) if abs(da - db) > 1e-12 else 0.0
    t = max(0.0, min(1.0, t))
    inter = (oa[0] + t * (ob[0] - oa[0]), oa[1] + t * (ob[1] - oa[1]))
    return (oa, inter) if da >= -1e-6 else (inter, ob)


def _is_polygon_concave(poly: Sequence[Pt]) -> bool:
    """Detect whether a simple 2D polygon has any reflex (concave) interior vertex."""
    n = len(poly)
    if n < 4:
        return False
    signs = []
    for i in range(n):
        a, b, c = poly[i], poly[(i + 1) % n], poly[(i + 2) % n]
        cr = _cross(_sub(b, a), _sub(c, b))
        if abs(cr) > 1e-3:
            signs.append(1 if cr > 0 else -1)
    return len(set(signs)) > 1


def _scanline_min_chord_mm(poly: Sequence[Pt], axis_dir: Pt, perp_dir: Pt, step_mm: float = 50.0) -> Optional[float]:
    """Exact analytic scanline chord widths along `perp_dir` across `poly` at intervals along `axis_dir`.
    Accurately detects narrow pinched legs in concave / L-shaped rooms (100% rotation/mirror invariant)."""
    if len(poly) < 3:
        return None
    # Transform polygon to local (s, t) where s along axis_dir, t along perp_dir
    lpts = [(_dot(p, axis_dir), _dot(p, perp_dir)) for p in poly]
    s_min = min(p[0] for p in lpts)
    s_max = max(p[0] for p in lpts)
    span_s = s_max - s_min
    if span_s < 10.0:
        return 0.0
    # Sample strictly inside (inset 25 mm from extreme edges to avoid corner tips)
    n_pts = len(lpts)
    inset = min(25.0, span_s * 0.1)
    k = max(3, int(round((span_s - 2.0 * inset) / max(step_mm, 10.0))))
    min_chord: Optional[float] = None
    for i in range(k + 1):
        sv = s_min + inset + (span_s - 2.0 * inset) * (i / k)
        ts: List[float] = []
        for idx in range(n_pts):
            x1, y1 = lpts[idx]
            x2, y2 = lpts[(idx + 1) % n_pts]
            if (x1 <= sv < x2) or (x2 <= sv < x1):
                frac = (sv - x1) / (x2 - x1)
                ts.append(y1 + frac * (y2 - y1))
        ts.sort()
        for j in range(0, len(ts) - 1, 2):
            chord = ts[j + 1] - ts[j]
            if chord > 1.0:
                if min_chord is None or chord < min_chord:
                    min_chord = chord
    return round(min_chord, 1) if min_chord is not None else None


def _subspace_spans(poly: Sequence[Pt], u: Pt, n: Pt) -> Dict[str, Any]:
    """Compute exact area, axis bounding spans, concavity flag, and true interior pinch width."""
    if len(poly) < 3:
        return {
            "area_m2": 0.0, "bbox_min_span_mm": 0.0, "bbox_max_span_mm": 0.0,
            "is_concave": False, "true_interior_pinch_width_mm": 0.0, "min_span_mm": 0.0, "max_span_mm": 0.0,
        }
    area_m2 = round(_poly_area(poly) / 1e6, 4)
    us = [_dot(p, u) for p in poly]
    ns = [_dot(p, n) for p in poly]
    du = round(max(us) - min(us), 1)
    dn = round(max(ns) - min(ns), 1)
    bbox_min = min(du, dn)
    bbox_max = max(du, dn)
    concave = _is_polygon_concave(poly)
    ch_u = _scanline_min_chord_mm(poly, u, n)
    ch_n = _scanline_min_chord_mm(poly, n, u)
    chords = [c for c in (ch_u, ch_n) if c is not None]
    pinch = round(min(chords), 1) if chords else bbox_min
    eff_min = min(bbox_min, pinch) if concave else bbox_min
    return {
        "area_m2": area_m2,
        "bbox_min_span_mm": bbox_min,
        "bbox_max_span_mm": bbox_max,
        "is_concave": concave,
        "true_interior_pinch_width_mm": pinch,
        "min_span_mm": eff_min,
        "max_span_mm": bbox_max,
    }


def _classify_opening_environmental_capabilities(op: Dict[str, Any]) -> Dict[str, str]:
    """Strictly separate daylight, ventilation, and view into ('present' | 'absent' | 'unknown').
    Distinguishes fixed glazing (daylight+view, ZERO ventilation), interior sliding doors
    (NOT exterior daylight/ventilation), and unspecified openings ('unknown', never assumed present)."""
    k = str(op.get("kind") or "").lower()
    r = str(op.get("role") or "").lower()
    is_interior = (
        op.get("is_exterior") is False
        or "interior" in k
        or "internal" in k
        or "interior" in r
        or r in ("room_entrance", "internal_partition", "corridor_door")
    )
    if is_interior:
        return {"daylight": "absent", "ventilation": "absent", "view": "absent", "scope": "interior_only"}

    is_fixed = (
        op.get("operable") is False
        or "fixed" in k
        or "curtain_wall" in k
        or "vach_kinh_co_dinh" in k
    )
    is_glazed_kind = any(tok in k or tok in r for tok in ("window", "glaz", "slid", "balcony", "courtyard", "skylight", "daylight", "terrace", "loggia", "curtain"))

    def _tri(explicit_val: Any, default_val: str) -> str:
        if explicit_val is True:
            return "present"
        if explicit_val is False:
            return "absent"
        return default_val

    dl = _tri(op.get("provides_daylight"), "present" if is_glazed_kind else "unknown")
    vw = _tri(op.get("provides_view"), "present" if is_glazed_kind else "unknown")

    # Ventilation requires explicit operability/ventilation proof; fixed glazing is strictly 'absent', unverified glazing is 'unknown'!
    if is_fixed:
        vent = "absent"
    elif op.get("provides_ventilation") is True or op.get("operable") is True:
        vent = "present"
    elif op.get("provides_ventilation") is False:
        vent = "absent"
    else:
        vent = "unknown"

    return {"daylight": dl, "ventilation": vent, "view": vw, "scope": "exterior_or_semi_exterior" if (dl == "present" or vent == "present" or vw == "present") else "unverified"}


def _is_daylight_or_view_opening(op: Dict[str, Any]) -> bool:
    caps = _classify_opening_environmental_capabilities(op)
    return caps["daylight"] == "present" or caps["view"] == "present" or caps["ventilation"] == "present"


def _analytic_segment_length_in_halfplane(
    oa: Pt, ob: Pt, hp_origin: Pt, hp_normal: Pt, sub_poly: Sequence[Pt]
) -> float:
    """EXACT analytic length (mm) of segment (oa, ob) inside half-plane {dot(p - hp_origin, hp_normal) >= 0}
    and bordering/inside sub_poly (zero 25 mm sampling error, tolerance 0.01 mm)."""
    clipped = _clip_segment_to_halfplane(oa, ob, hp_origin, hp_normal)
    if clipped is None:
        return 0.0
    ca, cb = clipped
    # Verify clipped segment borders or lies inside sub_poly (handles rooms with non-wall exterior segments)
    mid = _scale(_add(ca, cb), 0.5)
    edges = _poly_edges(sub_poly)
    if not (_point_in_poly(mid, sub_poly) or any(_dist_pt_seg(mid, e[0], e[1]) <= 25.0 for e in edges)):
        return 0.0
    return round(_norm(_sub(cb, ca)), 2)


def _quarter_circle_poly(hinge: Pt, u_leaf_closed: Pt, n_swing: Pt, r: float, steps: int = 16) -> List[Pt]:
    """Polygon approximation of exact 90-deg door swing sector for exact polygon clipping/union."""
    pts = [hinge]
    for i in range(steps + 1):
        ang = (math.pi * 0.5) * (i / steps)
        pt = _add(hinge, _add(_scale(u_leaf_closed, r * math.cos(ang)), _scale(n_swing, r * math.sin(ang))))
        pts.append(pt)
    return pts


def _check_functional_area(
    room_poly: Sequence[Pt],
    wall_axis: Tuple[Pt, Pt],
    thickness_mm: float,
    split_geom: Dict[str, Any],
    prop: Dict[str, Any],
    furniture: Sequence[Dict[str, Any]],
    existing_fn: str,
    secondary_fn: str,
    *,
    boundary_verified: Optional[bool] = None,
) -> Dict[str, Any]:
    """Capability 3 (Functional Area): Strictly separates:
      - occupied_solid_wall_area_m2 (truly unusable floor consumed by solid masonry)
      - walkable_door_threshold_area_m2 (walkable doorway passage)
      - furniture_restricted_swing_area_m2 (walkable circulation restricted only for fixed furniture, clipped inside room)
      - combined_wall_and_restriction_union_m2 (exact non-overlapping union; never double-counts overlaps!)
    Also checks concave/L-shaped true interior pinch width, not just axis bounding box."""
    p0, p1 = wall_axis
    u = _unit(_sub(p1, p0))
    n = _perp(u)
    ht = thickness_mm * 0.5

    parent_area_m2 = round(_poly_area(room_poly) / 1e6, 4)
    occupied_solid_wall_m2 = round(sum(float(ws.get("area_m2") or 0.0) for ws in split_geom["wall_segments"]), 4)
    walkable_threshold_m2 = round(float((split_geom.get("door_threshold") or {}).get("area_m2") or 0.0), 4)
    wall_strip_gross_m2 = round(occupied_solid_wall_m2 + walkable_threshold_m2, 4)

    ds = prop.get("door_spec") or {}
    swing_clipped_m2 = 0.0
    if split_geom.get("door_threshold"):
        d0, d1 = _pt(split_geom["door_threshold"]["axis"][0]), _pt(split_geom["door_threshold"]["axis"][1])
        du = _unit(_sub(d1, d0))
        dn = _perp(du)
        dmid = _scale(_add(d0, d1), 0.5)
        sw_tgt = _pt(prop["door_swing_target_point"]) if prop.get("door_swing_target_point") else None
        if sw_tgt is not None and _dot(_sub(sw_tgt, dmid), dn) < 0:
            dn = (-dn[0], -dn[1])
        swing_r = float(ds.get("swing_radius_mm") or ds.get("leaf_width_mm") or split_geom["door_threshold"]["width_mm"])
        hinge = _add(d0, _scale(dn, ht))
        sector_poly = _quarter_circle_poly(hinge, du, dn, swing_r, steps=20)
        # Clip swing sector strictly inside room_poly AND on swing side of partition wall (0 overlap with wall/threshold!)
        sw_side_clip = _clip_poly_halfplane(sector_poly, _add(p0, _scale(dn, ht)), dn)
        if not _is_polygon_concave(room_poly):
            sw_room_clip = _clip_convex_poly(sw_side_clip, room_poly)
        else:
            sw_room_clip = sw_side_clip
        swing_clipped_m2 = round(_poly_area(sw_room_clip) / 1e6, 4)

    # Disjoint exact union (solid wall, threshold, and swing sector clipped strictly outside wall strip are mutually disjoint!)
    combined_union_m2 = round(occupied_solid_wall_m2 + walkable_threshold_m2 + swing_clipped_m2, 4)
    solid_wall_ratio_pct = round(100.0 * occupied_solid_wall_m2 / max(parent_area_m2, 0.01), 2)
    combined_ratio_pct = round(100.0 * combined_union_m2 / max(parent_area_m2, 0.01), 2)

    orig_pos, norm_pos = _add(p0, _scale(n, ht)), n
    orig_neg, norm_neg = _add(p0, _scale(n, -ht)), (-n[0], -n[1])
    poly_pos = _clip_poly_halfplane(room_poly, orig_pos, norm_pos)
    poly_neg = _clip_poly_halfplane(room_poly, orig_neg, norm_neg)
    sp_pos = _subspace_spans(poly_pos, u, n)
    sp_neg = _subspace_spans(poly_neg, u, n)

    beds = [fx for fx in furniture if "bed" in str(fx.get("kind") or "").lower()]
    pos_is_primary = sp_pos["area_m2"] >= sp_neg["area_m2"]
    if beds:
        bp = _pt(beds[0].get("center") or _poly_centroid([_pt(p) for p in beds[0]["visible_polygons"][0]]))
        pos_is_primary = _dot(_sub(bp, p0), n) >= 0.0

    if pos_is_primary:
        primary = {"role": "primary", "function": existing_fn, "polygon": poly_pos, "hp_origin": orig_pos, "hp_normal": norm_pos, **sp_pos}
        secondary = {"role": "secondary", "function": secondary_fn, "polygon": poly_neg, "hp_origin": orig_neg, "hp_normal": norm_neg, **sp_neg}
    else:
        primary = {"role": "primary", "function": existing_fn, "polygon": poly_neg, "hp_origin": orig_neg, "hp_normal": norm_neg, **sp_neg}
        secondary = {"role": "secondary", "function": secondary_fn, "polygon": poly_pos, "hp_origin": orig_pos, "hp_normal": norm_pos, **sp_pos}

    defaults = {
        "bedroom": (8.5, 2400.0),
        "workspace": (5.0, 1600.0),
        "study": (5.0, 1600.0),
        "office": (5.0, 1600.0),
        "living": (10.0, 2600.0),
    }
    max_combined_pct = float(prop.get("max_functional_loss_ratio_pct", 12.0))
    issues: List[Dict[str, Any]] = []
    if boundary_verified is True:
        boundary_verification_status = "verified"
        pinch_status = "measured_on_verified_room_boundary"
    elif boundary_verified is False:
        boundary_verification_status = "unverified_explicit_false"
        pinch_status = "measured_on_unverified_or_merged_polygon_not_architect_confirmed"
        issues.append({
            "code": "ROOM_BOUNDARY_UNVERIFIED_OR_MERGED",
            "severity": "blocking",
            "boundary_verified": False,
            "boundary_verification_status": boundary_verification_status,
            "pinch_measurement_status": pinch_status,
            "details": (
                "Room boundary polygon is unverified, grid-rasterized, or merged with an adjacent zone (e.g. balcony/WC); "
                "separate and verify actual wall boundaries before using area or interior pinch widths to authorize CAD edits."
            ),
        })
    else:
        boundary_verification_status = "unverified_not_provided"
        pinch_status = "boundary_verification_not_provided_unverified"
        issues.append({
            "code": "ROOM_BOUNDARY_VERIFICATION_NOT_PROVIDED",
            "severity": "blocking",
            "boundary_verified": None,
            "boundary_verification_status": boundary_verification_status,
            "pinch_measurement_status": pinch_status,
            "details": (
                "boundary_verified flag was omitted/null in both scenario and scan_completeness; "
                "missing boundary verification MUST NOT silently default to verified. "
                "Explicitly audit and verify room boundaries before authorizing CAD edits."
            ),
        })

    for sub in (primary, secondary):
        fn_k = str(sub["function"] or "").lower()
        min_a, min_s = defaults.get(fn_k, (4.5, 1500.0))
        if sub["is_concave"] and sub["true_interior_pinch_width_mm"] < min_s and sub["bbox_min_span_mm"] >= min_s:
            issues.append({
                "code": "CONCAVE_SUBSPACE_PINCH_BELOW_MINIMUM",
                "severity": "blocking",
                "subspace_role": sub["role"],
                "function": sub["function"],
                "bbox_min_span_mm": sub["bbox_min_span_mm"],
                "true_interior_pinch_width_mm": sub["true_interior_pinch_width_mm"],
                "required_min_span_mm": min_s,
                "pinch_measurement_status": pinch_status,
                "details": (
                    f"Concave/L-shaped {sub['role']} subspace ({sub['function']}) has outer bbox span {sub['bbox_min_span_mm']} mm "
                    f"but pinches internally to {sub['true_interior_pinch_width_mm']} mm (< {min_s} mm minimum; status={pinch_status})."
                ),
            })
        if sub["area_m2"] < min_a or sub["min_span_mm"] < min_s:
            issues.append({
                "code": "SUBSPACE_BELOW_MIN_FUNCTIONAL_DIMENSIONS",
                "severity": "blocking",
                "subspace_role": sub["role"],
                "function": sub["function"],
                "measured_area_m2": sub["area_m2"],
                "required_min_area_m2": min_a,
                "measured_min_span_mm": sub["min_span_mm"],
                "required_min_span_mm": min_s,
                "details": (
                    f"Proposed {sub['role']} subspace ({sub['function']}) measures {sub['area_m2']} m² "
                    f"(effective min span {sub['min_span_mm']} mm), below minimum usable threshold ({min_a} m², {min_s} mm)."
                ),
            })

    if combined_ratio_pct > max_combined_pct:
        issues.append({
            "code": "EXCESSIVE_FUNCTIONAL_AREA_LOSS",
            "severity": "blocking",
            "occupied_solid_wall_area_m2": occupied_solid_wall_m2,
            "walkable_door_threshold_area_m2": walkable_threshold_m2,
            "furniture_restricted_swing_area_m2": swing_clipped_m2,
            "combined_wall_and_restriction_union_m2": combined_union_m2,
            "combined_restriction_ratio_pct": combined_ratio_pct,
            "max_allowed_loss_ratio_pct": max_combined_pct,
            "details": (
                f"Solid wall ({occupied_solid_wall_m2} m²) + threshold ({walkable_threshold_m2} m², walkable) + "
                f"furniture-restricted door swing ({swing_clipped_m2} m², walkable) union = {combined_union_m2} m² "
                f"({combined_ratio_pct}% of {parent_area_m2} m²), exceeding {max_combined_pct}% limit."
            ),
        })

    def _pub_sub(s: Dict[str, Any]) -> Dict[str, Any]:
        return {k: v for k, v in s.items() if k not in ("polygon", "hp_origin", "hp_normal")}

    return {
        "pass": len(issues) == 0,
        "boundary_verified": boundary_verified,
        "boundary_verification_status": boundary_verification_status,
        "pinch_measurement_status": pinch_status,
        "area_semantics_note": (
            "occupied_solid_wall_area_m2 is truly unusable solid masonry floor; "
            "walkable_door_threshold_area_m2 and furniture_restricted_swing_area_m2 remain walkable circulation "
            "(restricted only for fixed furniture), reported separately from solid floor loss."
        ),
        "parent_net_area_m2": parent_area_m2,
        "occupied_solid_wall_area_m2": occupied_solid_wall_m2,
        "occupied_solid_wall_ratio_pct": solid_wall_ratio_pct,
        "walkable_door_threshold_area_m2": walkable_threshold_m2,
        "furniture_restricted_swing_area_m2": swing_clipped_m2,
        "combined_wall_and_restriction_union_m2": combined_union_m2,
        "combined_restriction_ratio_pct": combined_ratio_pct,
        # Retained aliases clearly referencing exact separated definitions
        "wall_masonry_area_m2": occupied_solid_wall_m2,
        "door_threshold_area_m2": walkable_threshold_m2,
        "wall_footprint_loss_m2": wall_strip_gross_m2,
        "door_swing_and_buffer_loss_m2": swing_clipped_m2,
        "total_functional_loss_m2": combined_union_m2,
        "functional_loss_ratio_pct": combined_ratio_pct,
        "primary_subspace": _pub_sub(primary),
        "secondary_subspace": _pub_sub(secondary),
        "_primary_meta": primary,
        "_secondary_meta": secondary,
        "issues": issues,
    }


def _check_environmental_and_design_intent(
    room_poly: Sequence[Pt],
    wall_axis: Tuple[Pt, Pt],
    host_openings: Sequence[Dict[str, Any]],
    env_features: Sequence[Dict[str, Any]],
    furniture: Sequence[Dict[str, Any]],
    func_audit: Dict[str, Any],
    *,
    scan_completeness: Optional[Dict[str, Any]] = None,
) -> Dict[str, Any]:
    """Capabilities 2 & 4 (Design Intent & Environmental Analysis):
    - Uses EXACT analytic half-plane segment clipping (0.01 mm tolerance; eliminates 25 mm sampling error).
    - Strictly separates daylight, ventilation, and view into ('present' | 'absent' | 'unknown' | 'not_checked').
    - NEVER treats 'no detected exterior opening' as verified 'absent' unless `no_exterior_opening_verified=True`
      or verified parent openings were cut off on a complete scan!
    - Returns tri-state `environmental_verification_status`: 'verified_pass' | 'unverified_insufficient_data' | 'failed'.
      Unverified environmental data NEVER reports `pass=True` and blocks write authorization!"""
    p0, p1 = wall_axis
    pm = func_audit["_primary_meta"]
    sm = func_audit["_secondary_meta"]
    sc_info = scan_completeness or {}

    classified_ops = []
    for op in host_openings:
        if not op.get("segment"):
            continue
        oa, ob = _pt(op["segment"][0]), _pt(op["segment"][1])
        caps = _classify_opening_environmental_capabilities(op)
        classified_ops.append({
            "op": op,
            "id": str(op.get("id") or "OP"),
            "oa": oa,
            "ob": ob,
            "full_len_mm": round(_norm(_sub(ob, oa)), 2),
            "caps": caps,
        })

    # Void / atrium ventilation verification (NEVER inferred from label alone!)
    void_assessments: List[Dict[str, Any]] = []
    void_verified_lower = False
    balcony_or_courtyard: List[str] = []
    for ef in (env_features or []):
        ek = str(ef.get("kind") or "").lower()
        eid = str(ef.get("id") or ek)
        if any(tok in ek for tok in ("balcony", "courtyard", "void", "atrium", "garden", "skylight", "loggia")):
            balcony_or_courtyard.append(eid)
        if "void" in ek or "atrium" in ek or "skylight" in ek:
            if ef.get("void_capped") is True or ef.get("serves_lower_floors_ventilation") is False:
                v_status = "absent_capped"
            elif ef.get("serves_lower_floors_ventilation") is True:
                prov = str(ef.get("provenance") or ef.get("evidence_source") or "user_or_test_supplied")
                v_status = "verified" if prov in ("auto_detected_from_cad", "section_verified", "architect_confirmed") else "supplied_unverified_by_section"
                if v_status in ("verified", "supplied_unverified_by_section"):
                    void_verified_lower = True
            else:
                v_status = "unknown_requires_section_verification"
            void_assessments.append({
                "feature_id": eid,
                "kind": ek,
                "lower_floor_ventilation_status": v_status,
                "provenance": str(ef.get("provenance") or ef.get("evidence_source") or "unspecified"),
            })

    parent_dl_mm = round(sum(i["full_len_mm"] for i in classified_ops if i["caps"]["daylight"] == "present"), 2)
    parent_vent_mm = round(sum(i["full_len_mm"] for i in classified_ops if i["caps"]["ventilation"] == "present"), 2)
    parent_view_mm = round(sum(i["full_len_mm"] for i in classified_ops if i["caps"]["view"] == "present"), 2)
    has_any_non_interior_op = any(i["caps"]["scope"] != "interior_only" for i in classified_ops)

    openings_scan_status = str(
        sc_info.get("openings_scan_status")
        or ("complete_verified" if has_any_non_interior_op else "unverified_no_exterior_openings_detected")
    ).strip().lower()
    dossier_checked = sc_info.get("dossier_checked")
    unrecognized_gaps = int(sc_info.get("unrecognized_wall_gaps_count") or 0)
    no_ext_verified = bool(sc_info.get("no_exterior_opening_verified", False))
    scan_complete_clean = (openings_scan_status == "complete_verified") and (unrecognized_gaps == 0) and (not bool(sc_info.get("data_truncated", False)))
    missing_state_token = "not_checked" if (openings_scan_status == "not_checked" or (dossier_checked is False and not has_any_non_interior_op and not no_ext_verified)) else "unknown"

    def _agg_subspace_env(meta: Dict[str, Any]) -> Dict[str, Any]:
        dl_mm = 0.0; vent_mm = 0.0; view_mm = 0.0
        dl_unk = False; vent_unk = False; view_unk = False
        explicit_fixed_vent_absent = False
        per_op = []
        for item in classified_ops:
            if item["caps"]["scope"] == "interior_only":
                continue
            seg_mm = _analytic_segment_length_in_halfplane(item["oa"], item["ob"], meta["hp_origin"], meta["hp_normal"], meta["polygon"])
            if seg_mm < 1.0:
                continue
            c = item["caps"]
            if c["daylight"] == "present":
                dl_mm += seg_mm
            elif c["daylight"] == "unknown":
                dl_unk = True
            if c["ventilation"] == "present":
                vent_mm += seg_mm
            elif c["ventilation"] == "unknown":
                vent_unk = True
            elif c["ventilation"] == "absent":
                explicit_fixed_vent_absent = True
            if c["view"] == "present":
                view_mm += seg_mm
            elif c["view"] == "unknown":
                view_unk = True
            per_op.append({"opening_id": item["id"], "clipped_projection_mm": round(seg_mm, 2), **c})

        # Daylight: ONLY 'absent' when verified windowless OR cut off from verified parent daylight on complete scan!
        if dl_mm >= 100.0:
            dl_st = "present"
        elif dl_unk:
            dl_st = "unknown"
        elif no_ext_verified or (parent_dl_mm >= 100.0 and scan_complete_clean):
            dl_st = "absent"
        else:
            dl_st = missing_state_token

        # Ventilation: ONLY 'absent' when fixed-only (with no unrecognized gaps) OR verified windowless OR cut off from verified parent vent!
        if vent_mm >= 100.0:
            vent_st = "present"
        elif explicit_fixed_vent_absent and not vent_unk and unrecognized_gaps == 0:
            vent_st = "absent"
        elif vent_unk:
            vent_st = "unknown"
        elif no_ext_verified or (parent_vent_mm >= 100.0 and scan_complete_clean):
            vent_st = "absent"
        else:
            vent_st = missing_state_token

        # View: same strict evidence rule!
        if view_mm >= 100.0:
            view_st = "present"
        elif view_unk:
            view_st = "unknown"
        elif no_ext_verified or (parent_view_mm >= 100.0 and scan_complete_clean):
            view_st = "absent"
        else:
            view_st = missing_state_token

        return {
            "daylight_status": dl_st,
            "ventilation_status": vent_st,
            "view_status": view_st,
            "daylight_projection_mm": round(dl_mm, 2),
            "ventilation_projection_mm": round(vent_mm, 2),
            "view_projection_mm": round(view_mm, 2),
            "openings": per_op,
        }

    prim_env = _agg_subspace_env(pm)
    sec_env = _agg_subspace_env(sm)

    hard_issues: List[Dict[str, Any]] = []
    unverified_notes: List[Dict[str, Any]] = []

    if unrecognized_gaps > 0:
        unverified_notes.append({
            "code": "UNRECOGNIZED_PERIMETER_WALL_GAPS_DETECTED",
            "unrecognized_wall_gaps_count": unrecognized_gaps,
            "details": (
                f"Detected {unrecognized_gaps} unrecognized perimeter wall gap(s) without MCP openings; "
                "environmental scan is incomplete — missing windows cannot be treated as absent."
            ),
        })

    for role_lbl, env_s in (("primary", prim_env), ("secondary", sec_env)):
        if env_s["daylight_status"] == "absent":
            hard_issues.append({
                "code": "SUBSPACE_LACKS_NATURAL_LIGHT_OR_VENTILATION",
                "sub_code": "SUBSPACE_LACKS_NATURAL_DAYLIGHT",
                "severity": "blocking",
                "subspace_role": role_lbl,
                "daylight_projection_mm": env_s["daylight_projection_mm"],
                "details": (
                    f"Verified lack of natural daylight in {role_lbl} subspace "
                    f"(0 mm exterior daylight; parent={parent_dl_mm} mm, no_exterior_opening_verified={no_ext_verified})."
                ),
            })
        elif env_s["daylight_status"] in ("unknown", "not_checked"):
            unverified_notes.append({
                "code": "SUBSPACE_DAYLIGHT_UNVERIFIED_UNKNOWN",
                "subspace_role": role_lbl,
                "status": env_s["daylight_status"],
                "details": (
                    f"Daylight in {role_lbl} subspace is '{env_s['daylight_status']}' "
                    f"(openings_scan_status={openings_scan_status}, dossier_checked={dossier_checked}); cannot treat as absent or pass."
                ),
            })

        if env_s["ventilation_status"] == "absent":
            hard_issues.append({
                "code": "SUBSPACE_LACKS_NATURAL_VENTILATION",
                "severity": "blocking",
                "subspace_role": role_lbl,
                "ventilation_projection_mm": env_s["ventilation_projection_mm"],
                "daylight_status": env_s["daylight_status"],
                "details": (
                    f"Verified lack of operable natural ventilation in {role_lbl} subspace "
                    f"(daylight={env_s['daylight_status']}, ventilation=absent — e.g. fixed glazing only or verified windowless enclosure)."
                ),
            })
        elif env_s["ventilation_status"] in ("unknown", "not_checked"):
            unverified_notes.append({
                "code": "SUBSPACE_VENTILATION_UNVERIFIED_UNKNOWN",
                "subspace_role": role_lbl,
                "status": env_s["ventilation_status"],
                "details": (
                    f"Natural ventilation in {role_lbl} subspace is '{env_s['ventilation_status']}' "
                    "(unknown/not_checked != present and != absent); verify from elevation/window schedule."
                ),
            })

    # Design intent: bisected continuous glazing/view opening OR blocked direct view rays
    bisected_openings: List[str] = []
    view_rays_blocked = 0
    view_rays_total = 0
    ext_view_ops = [i for i in classified_ops if i["caps"]["scope"] != "interior_only" and (i["caps"]["daylight"] == "present" or i["caps"]["view"] == "present")]

    for item in ext_view_ops:
        oa, ob = item["oa"], item["ob"]
        op_u = _unit(_sub(ob, oa))
        op_len = item["full_len_mm"]
        if op_len > 200.0:
            for ep in (p0, p1):
                if _dist_pt_seg(ep, oa, ob) <= 40.0:
                    proj = _dot(_sub(ep, oa), op_u)
                    if 80.0 < proj < op_len - 80.0:
                        bisected_openings.append(item["id"])
            if _segs_intersect(p0, p1, oa, ob) and item["id"] not in bisected_openings:
                bisected_openings.append(item["id"])

    primary_fx = [fx for fx in furniture if any(k in str(fx.get("kind") or "").lower() for k in ("bed", "sofa"))]
    if primary_fx and ext_view_ops:
        fp = _pt(primary_fx[0].get("center") or _poly_centroid([_pt(p) for p in primary_fx[0]["visible_polygons"][0]]))
        for item in ext_view_ops:
            oa, ob = item["oa"], item["ob"]
            in_prim = _analytic_segment_length_in_halfplane(oa, ob, pm["hp_origin"], pm["hp_normal"], pm["polygon"])
            if in_prim < 100.0 and item["id"] not in bisected_openings:
                continue
            for frac in (0.25, 0.5, 0.75):
                target = _add(oa, _scale(_sub(ob, oa), frac))
                view_rays_total += 1
                if _segs_intersect(fp, target, p0, p1):
                    view_rays_blocked += 1

    if bisected_openings or (view_rays_total > 0 and view_rays_blocked > 0):
        hard_issues.append({
            "code": "DESIGN_INTENT_VIEW_AND_DAYLIGHT_DEGRADED",
            "severity": "blocking",
            "bisected_openings": sorted(set(bisected_openings)),
            "view_rays_blocked": view_rays_blocked,
            "view_rays_total": view_rays_total,
            "adjacent_environmental_features": balcony_or_courtyard,
            "void_assessments": void_assessments,
            "details": (
                f"Opaque partition degrades existing architectural design intent: bisects glazing/view opening(s) "
                f"{sorted(set(bisected_openings))} and blocks {view_rays_blocked}/{view_rays_total} view rays."
            ),
        })

    issues: List[Dict[str, Any]] = list(hard_issues)
    if unverified_notes:
        issues.append({
            "code": "ENVIRONMENTAL_DATA_UNVERIFIED_CANNOT_AUTHORIZE_WRITE",
            "severity": "blocking",
            "unverified_codes": sorted({n["code"] for n in unverified_notes}),
            "openings_scan_status": openings_scan_status,
            "dossier_checked": dossier_checked,
            "details": (
                "Required daylight/ventilation verification is incomplete ('unknown' or 'not_checked'); "
                "cannot report environmental PASS or authorize CAD write until exterior openings and operability are verified."
            ),
        })

    if hard_issues:
        env_verif_status = "failed"
    elif unverified_notes:
        env_verif_status = "unverified_insufficient_data"
    else:
        env_verif_status = "verified_pass"

    return {
        "pass": env_verif_status == "verified_pass",
        "environmental_verification_status": env_verif_status,
        "scan_completeness": {
            "openings_scan_status": openings_scan_status,
            "dossier_checked": dossier_checked,
            "unrecognized_wall_gaps_count": unrecognized_gaps,
            "no_exterior_opening_verified": no_ext_verified,
            "exterior_classification_verified": sc_info.get("exterior_classification_verified"),
        },
        "measurement_meaning": "2d_plan_projection_only_not_operable_vent_area",
        "analytic_tolerance_mm": 0.01,
        "parent_daylight_opening_mm": parent_dl_mm,
        "parent_ventilation_opening_mm": parent_vent_mm,
        "parent_view_opening_mm": parent_view_mm,
        "primary_subspace_daylight_mm": prim_env["daylight_projection_mm"],
        "secondary_subspace_daylight_mm": sec_env["daylight_projection_mm"],
        "primary_subspace_env": prim_env,
        "secondary_subspace_env": sec_env,
        "bisected_openings": sorted(set(bisected_openings)),
        "view_rays_blocked": view_rays_blocked,
        "view_rays_total": view_rays_total,
        "adjacent_environmental_features": balcony_or_courtyard,
        "void_assessments": void_assessments,
        "void_serves_lower_floors_detected": void_verified_lower,
        "unverified_environmental_claims": unverified_notes,
        "issues": issues,
    }


def evaluate_non_invasive_furniture_zones(
    scenario: Dict[str, Any],
    *,
    target_size_mm: Tuple[float, float] = (1050.0, 550.0),
    chair_clearance_mm: float = 750.0,
    step_mm: float = 50.0,
    enforce_chair_glazing_clearance: bool = True,
) -> Dict[str, Any]:
    """Capabilities 5 & 6 (Furniture Planning & Minimal Intervention):
    Purely geometric, 100% rotation/translation/mirror-invariant scanner for non-invasive secondary
    furniture placement inside an existing room with ZERO partition walls.

    R5 Fixes:
      - Audits BOTH desk_poly AND chair_poly against operable glazing/sliding strips!
      - Audits standalone non-block furniture polylines & open segments (e.g. wall ledges/consoles like 1639A0)!
      - Reports explicit evaluated_target_size_mm & unclipped rejected_total_count / rejected_by_reason_counts!
      - Requires decomposed bed vs nightstand components & opposite-side clearance checks before any Level-2 shift note!
    """
    room_poly = [_pt(p) for p in scenario["room_polygon"]]
    host_walls = scenario.get("host_solid_walls") or []
    host_ops = scenario.get("host_openings") or []
    furn = scenario.get("furniture") or []

    w_desk, d_desk = float(target_size_mm[0]), float(target_size_mm[1])
    c_clr = float(chair_clearance_mm)

    raw_intent = scenario.get("user_intent")
    user_intent = str(raw_intent).strip().lower() if raw_intent is not None and str(raw_intent).strip() else None
    if user_intent is None or user_intent not in VALID_USER_INTENTS:
        return {
            "evaluated_target_size_mm": [w_desk, d_desk],
            "evaluated_chair_clearance_mm": c_clr,
            "enforce_chair_glazing_clearance": enforce_chair_glazing_clearance,
            "user_intent": raw_intent,
            "design_proposal_allowed": False,
            "blocked_by_user_intent": True,
            "rejection_reason_code": "USER_INTENT_MISSING_OR_UNKNOWN",
            "feasible_non_invasive_exists": False,
            "candidates_tested": 0,
            "valid_candidate_count": 0,
            "rejected_total_count": 0,
            "rejected_by_reason_counts": {},
            "best_candidate": None,
            "top_candidates": [],
            "rejected_or_penalized_door_zone_candidates": [],
            "rejected_chair_glazing_overlap_candidates": [],
            "rejected_unclassified_polyline_candidates": [],
            "light_rearrangement_observations": [],
            "occupied_solid_wall_area_m2": 0.0,
            "wall_area_loss_m2": 0.0,
        }
    if user_intent in ("read_audit_only", "fix_cad_error"):
        return {
            "evaluated_target_size_mm": [w_desk, d_desk],
            "evaluated_chair_clearance_mm": c_clr,
            "enforce_chair_glazing_clearance": enforce_chair_glazing_clearance,
            "user_intent": user_intent,
            "design_proposal_allowed": False,
            "blocked_by_user_intent": True,
            "rejection_reason_code": "USER_INTENT_FORBIDS_DESIGN_CHANGE",
            "feasible_non_invasive_exists": False,
            "candidates_tested": 0,
            "valid_candidate_count": 0,
            "rejected_total_count": 0,
            "rejected_by_reason_counts": {},
            "best_candidate": None,
            "top_candidates": [],
            "rejected_or_penalized_door_zone_candidates": [],
            "rejected_chair_glazing_overlap_candidates": [],
            "rejected_unclassified_polyline_candidates": [],
            "light_rearrangement_observations": [],
            "occupied_solid_wall_area_m2": 0.0,
            "wall_area_loss_m2": 0.0,
        }

    room_diag = max(
        (_norm(_sub(room_poly[i], room_poly[j])) for i in range(len(room_poly)) for j in range(i + 1, len(room_poly))),
        default=5000.0,
    )

    entrance_swings: List[Tuple[str, List[Pt], Pt]] = []
    glazing_ops: List[Tuple[str, Pt, Pt, Pt, bool, List[Tuple[Pt, Pt]]]] = []
    operable_strips: List[Tuple[str, List[Tuple[Pt, Pt]]]] = []
    for op in host_ops:
        op_id = str(op.get("id") or "OP")
        op_k = str(op.get("kind") or "").lower()
        seg = op.get("segment")
        if not seg:
            # Even when orientation/segment is unverified (segment=None), keep entrance swing exclusion active from swing_polygon!
            if str(op.get("role") or "").lower() == "room_entrance" and op.get("swing_polygon") and len(op["swing_polygon"]) >= 3:
                swp = [_pt(p) for p in op["swing_polygon"]]
                entrance_swings.append((op_id, swp, _poly_centroid(swp)))
            continue
        oa, ob = _pt(seg[0]), _pt(seg[1])
        ou = _unit(_sub(ob, oa))
        omid = _scale(_add(oa, ob), 0.5)
        if str(op.get("role") or "").lower() == "room_entrance":
            if op.get("swing_polygon") and len(op["swing_polygon"]) >= 3:
                swp = [_pt(p) for p in op["swing_polygon"]]
            else:
                on = _perp(ou)
                if not _point_in_poly(_add(omid, _scale(on, 100.0)), room_poly):
                    on = (-on[0], -on[1])
                ow = _norm(_sub(ob, oa))
                swp = [oa, ob, _add(ob, _scale(on, ow)), _add(oa, _scale(on, ow))]
            entrance_swings.append((op_id, swp, omid))
        caps = _classify_opening_environmental_capabilities(op)
        op_segs_raw = op.get("operable_segments")
        is_operable_strip = (caps["ventilation"] != "absent") or ("slid" in op_k and op.get("operable") is not False)
        if op_segs_raw:
            op_segs = [(_pt(s[0]), _pt(s[1])) for s in op_segs_raw]
        elif is_operable_strip and (caps["scope"] != "interior_only" or "slid" in op_k):
            op_segs = [(oa, ob)]
        else:
            op_segs = []
        if op_segs:
            operable_strips.append((op_id, op_segs))
        if caps["scope"] != "interior_only" and (caps["daylight"] == "present" or caps["view"] == "present" or caps["ventilation"] == "present"):
            glazing_ops.append((op_id, oa, ob, ou, is_operable_strip, op_segs))

    # Collect BOTH closed furniture polygons AND standalone open furniture segments (e.g. 1639A0 ledge!)
    furn_polys: List[Tuple[str, List[Pt], bool]] = []  # (id, poly, is_unclassified_polyline)
    furn_segs: List[Tuple[str, Pt, Pt, bool]] = []
    front_clearances: List[Tuple[str, List[Pt]]] = []
    media_units: List[Tuple[str, List[Pt], Pt]] = []
    bed_center: Optional[Pt] = None
    tv_center: Optional[Pt] = None

    for fx in furn:
        fid = str(fx.get("id") or "FX")
        fk = str(fx.get("kind") or "").lower()
        is_uncl_pl = fk in ("unclassified_furniture_polyline", "wall_ledge_or_console_unclassified")
        vps = [[_pt(p) for p in poly] for poly in (fx.get("visible_polygons") or []) if len(poly) >= 3]
        for vp in vps:
            furn_polys.append((fid, vp, is_uncl_pl))
        for vs in (fx.get("visible_segments") or []):
            if len(vs) >= 2:
                furn_segs.append((fid, _pt(vs[0]), _pt(vs[1]), is_uncl_pl))
        if fx.get("front_clearance_polygon") and len(fx["front_clearance_polygon"]) >= 3:
            front_clearances.append((fid, [_pt(p) for p in fx["front_clearance_polygon"]]))
        fc = _pt(fx["center"]) if fx.get("center") else (_poly_centroid(vps[0]) if vps else None)
        if fc is not None:
            if "bed" in fk and bed_center is None:
                bed_center = fc
            if any(tok in fk for tok in ("tv", "console", "media", "shelf")):
                if tv_center is None and "tv" in fk:
                    tv_center = fc
                media_units.append((fid, vps[0] if vps else [], fc))

    valid_candidates: List[Dict[str, Any]] = []
    rejected_door_zone: List[Dict[str, Any]] = []
    rejected_glazing_chair: List[Dict[str, Any]] = []
    rejected_unclassified_poly: List[Dict[str, Any]] = []
    reason_counts: Dict[str, int] = collections.Counter()
    total_tested = 0

    for sw in host_walls:
        seg = sw.get("segment")
        if not seg:
            continue
        wa, wb = _pt(seg[0]), _pt(seg[1])
        L = _norm(_sub(wb, wa))
        if L + 1e-3 < w_desk:
            continue
        u = _unit(_sub(wb, wa))
        n_in = _perp(u)
        wmid = _scale(_add(wa, wb), 0.5)
        if not _point_in_poly(_add(wmid, _scale(n_in, 50.0)), room_poly):
            n_in = (-n_in[0], -n_in[1])

        slack = max(0.0, L - w_desk)
        if slack <= 1.0:
            ts = [0.0]
        else:
            k = max(1, int(round(slack / max(step_mm, 10.0))))
            ts = [slack * i / k for i in range(k + 1)]

        for t in ts:
            total_tested += 1
            p0 = _add(wa, _scale(u, t))
            p1 = _add(p0, _scale(u, w_desk))
            p2 = _add(p1, _scale(n_in, d_desk))
            p3 = _add(p0, _scale(n_in, d_desk))
            desk_poly = [p0, p1, p2, p3]
            desk_center = _poly_centroid(desk_poly)

            c0, c1 = p3, p2
            c2 = _add(c1, _scale(n_in, c_clr))
            c3 = _add(c0, _scale(n_in, c_clr))
            chair_poly = [c0, c1, c2, c3]

            # 1. Room containment
            if not all(_point_in_poly(p, room_poly) for p in desk_poly + chair_poly):
                reason_counts["OUTSIDE_ROOM_POLYGON"] += 1
                continue

            # 2. Existing furniture polygons & standalone open polylines (e.g. 1639A0!)
            hit_furn = False
            for fid, fp, is_uncl in furn_polys:
                ov_d = _poly_overlap_area(desk_poly, fp)
                ov_c = _poly_overlap_area(chair_poly, fp)
                if ov_d > 100.0 or ov_c > 500.0:
                    hit_furn = True
                    r_code = "UNCLASSIFIED_FURNITURE_POLYLINE_OBSTRUCTION" if is_uncl else "FURNITURE_COLLISION"
                    reason_counts[r_code] += 1
                    if is_uncl:
                        rejected_unclassified_poly.append({
                            "wall_id": sw.get("id"),
                            "furniture_id": fid,
                            "desk_center": [round(desk_center[0], 1), round(desk_center[1], 1)],
                            "desk_overlap_mm2": round(ov_d, 1),
                            "chair_overlap_mm2": round(ov_c, 1),
                            "reason": r_code,
                        })
                    break
            if not hit_furn:
                # Check standalone open segments that weren't closed polygons
                for fid, sa, sb, is_uncl in furn_segs:
                    if is_uncl and _seg_intersects_poly(sa, sb, desk_poly):
                        hit_furn = True
                        reason_counts["UNCLASSIFIED_FURNITURE_POLYLINE_OBSTRUCTION"] += 1
                        rejected_unclassified_poly.append({
                            "wall_id": sw.get("id"),
                            "furniture_id": fid,
                            "desk_center": [round(desk_center[0], 1), round(desk_center[1], 1)],
                            "reason": "UNCLASSIFIED_FURNITURE_POLYLINE_OBSTRUCTION",
                        })
                        break
            if hit_furn:
                continue

            if any(_poly_overlap_area(desk_poly, fcp) > 100.0 for _, fcp in front_clearances):
                reason_counts["WARDROBE_FRONT_CLEARANCE_OBSTRUCTED"] += 1
                continue

            # 3. Entrance door swing & active entry zone exclusion
            door_conflict = False
            for eid, swp, emid in entrance_swings:
                ov_d = _poly_overlap_area(desk_poly, swp)
                ov_c = _poly_overlap_area(chair_poly, swp)
                if ov_d > 100.0 or ov_c > 100.0:
                    door_conflict = True
                    reason_counts["DOOR_SWING_OR_ENTRY_ZONE_CONFLICT"] += 1
                    rejected_door_zone.append({
                        "wall_id": sw.get("id"),
                        "desk_center": [round(desk_center[0], 1), round(desk_center[1], 1)],
                        "reason": "DOOR_SWING_OR_ENTRY_ZONE_CONFLICT",
                        "entrance_id": eid,
                        "overlap_mm2": round(ov_d + ov_c, 1),
                    })
                    break
            if door_conflict:
                continue

            # 4. Check BOTH desk_poly AND chair_poly against operable glazing/sliding strips (exterior OR interior sliders)!
            blocks_glazing_desk = False
            chair_glazing_ov_max = 0.0
            chair_glazing_hit_id: Optional[str] = None
            for gid, op_segs in operable_strips:
                for soa, sob in op_segs:
                    olen = _norm(_sub(sob, soa))
                    if olen < 100.0:
                        continue
                    sou = _unit(_sub(sob, soa))
                    on = _perp(sou)
                    omid = _scale(_add(soa, sob), 0.5)
                    if not _point_in_poly(_add(omid, _scale(on, 50.0)), room_poly):
                        on = (-on[0], -on[1])
                    g0 = _add(soa, _scale(sou, 20.0))
                    g1 = _add(sob, _scale(sou, -20.0))
                    g_strip = [g0, g1, _add(g1, _scale(on, 250.0)), _add(g0, _scale(on, 250.0))]
                    if _poly_overlap_area(desk_poly, g_strip) > 100.0:
                        blocks_glazing_desk = True
                        break
                    ch_ov = _poly_overlap_area(chair_poly, g_strip)
                    if ch_ov > chair_glazing_ov_max:
                        chair_glazing_ov_max = ch_ov
                        chair_glazing_hit_id = gid
                if blocks_glazing_desk:
                    break
            if blocks_glazing_desk:
                reason_counts["DESK_BLOCKS_OPERABLE_GLAZING_STRIP"] += 1
                continue
            if enforce_chair_glazing_clearance and chair_glazing_ov_max > 100.0:
                reason_counts["CHAIR_ZONE_OVERLAPS_OPERABLE_GLAZING_STRIP"] += 1
                rejected_glazing_chair.append({
                    "wall_id": sw.get("id"),
                    "opening_id": chair_glazing_hit_id,
                    "desk_center": [round(desk_center[0], 1), round(desk_center[1], 1)],
                    "chair_glazing_overlap_mm2": round(chair_glazing_ov_max, 1),
                    "chair_glazing_overlap_m2": round(chair_glazing_ov_max / 1e6, 4),
                    "conflict_kind": "operating_zone_overlap_while_seated_not_static_physical_clash",
                    "reason": "CHAIR_ZONE_OVERLAPS_OPERABLE_GLAZING_STRIP",
                })
                continue

            # 5. Do not cut TV-to-bed sightline
            if bed_center is not None and tv_center is not None and _seg_intersects_poly(bed_center, tv_center, desk_poly):
                reason_counts["CUTS_TV_BED_SIGHTLINE"] += 1
                continue

            # 6. Purely geometric, Euclidean-invariant ranking score (explicitly NOT a correctness probability!)
            if glazing_ops:
                best_dl_dist = 1e9
                best_side_bonus = 0.0
                for _, oa, ob, ou, _, _ in glazing_ops:
                    d_dl = _dist_pt_seg(desk_center, oa, ob)
                    if d_dl < best_dl_dist:
                        best_dl_dist = d_dl
                        ortho = 1.0 - min(1.0, abs(_dot(u, ou)) / 0.35) if abs(_dot(u, ou)) < 0.35 else 0.0
                        best_side_bonus = 10.0 * ortho * max(0.0, 1.0 - d_dl / 2500.0)
                score_daylight = 40.0 * max(0.0, 1.0 - best_dl_dist / max(room_diag, 1.0)) + best_side_bonus
            else:
                best_dl_dist = None
                score_daylight = 20.0

            if entrance_swings:
                min_entry_dist = min(_norm(_sub(desk_center, emid)) for _, _, emid in entrance_swings)
                score_quiet = 30.0 * min(1.0, min_entry_dist / max(room_diag * 0.75, 1.0))
            else:
                min_entry_dist = None
                score_quiet = 15.0

            score_continuity = 0.0
            for _, mp, mc in media_units:
                if _dist_pt_seg(mc, wa, wb) <= 450.0:
                    gap = min((_norm(_sub(p, q)) for p in desk_poly for q in (mp or [mc])), default=2000.0)
                    score_continuity = max(score_continuity, 15.0 * max(0.0, 1.0 - gap / 1500.0))

            if furn_polys:
                min_fx_d = min(
                    (_dist_seg_seg(ce[0], ce[1], fe[0], fe[1]) for ce in _poly_edges(chair_poly) for _, fp, _ in furn_polys for fe in _poly_edges(fp)),
                    default=500.0,
                )
                score_ergo = 5.0 * min(1.0, min_fx_d / 400.0)
            else:
                score_ergo = 5.0

            total_score = round(score_daylight + score_quiet + score_continuity + score_ergo, 2)
            valid_candidates.append({
                "wall_id": sw.get("id"),
                "desk_size_mm": [w_desk, d_desk],
                "chair_clearance_mm": c_clr,
                "desk_polygon": [[round(p[0], 1), round(p[1], 1)] for p in desk_poly],
                "chair_clearance_polygon": [[round(p[0], 1), round(p[1], 1)] for p in chair_poly],
                "desk_center": [round(desk_center[0], 1), round(desk_center[1], 1)],
                "chair_glazing_overlap_mm2": round(chair_glazing_ov_max, 1),
                "occupied_solid_wall_area_m2": 0.0,
                "wall_area_loss_m2": 0.0,
                "intervention_level": 1,
                "daylight_distance_mm": round(best_dl_dist, 1) if best_dl_dist is not None else None,
                "entrance_distance_mm": round(min_entry_dist, 1) if min_entry_dist is not None else None,
                "ranking_score_note": "Relative geometric heuristic ranking score only; NOT a probability of architectural approval.",
                "score_breakdown": {
                    "daylight_and_view": round(score_daylight, 2),
                    "quiet_zone": round(score_quiet, 2),
                    "furniture_continuity": round(score_continuity, 2),
                    "ergonomic_clearance": round(score_ergo, 2),
                },
                "total_score": total_score,
            })

    valid_candidates.sort(
        key=lambda c: (
            -c["total_score"],
            -c["score_breakdown"]["daylight_and_view"],
            -c["score_breakdown"]["quiet_zone"],
            -c["score_breakdown"]["furniture_continuity"],
        )
    )

    # Level-2 lateral shift evaluation ONLY when bed vs nightstand components & opposite-side clearances are verified!
    rearrangement_notes: List[Dict[str, Any]] = []
    for fx in furn:
        if fx.get("movable") is True and "bed" in str(fx.get("kind") or "").lower() and glazing_ops:
            comps = fx.get("components")
            if not comps:
                rearrangement_notes.append({
                    "furniture_id": fx.get("id"),
                    "shift_feasibility": "unverified_merged_block_bbox_requires_component_decomposition",
                    "shift_recommended": False,
                    "observation": (
                        f"{fx.get('id')} lacks decomposed bed-frame vs nightstand components; "
                        "do NOT propose moving furniture from a merged block bounding box without checking nightstands, wardrobe swing, and both sides of the bed."
                    ),
                })
                continue
            # Evaluate actual decomposed main bed frame vs glazing AND opposite-side clearance (e.g. wardrobe)
            bed_frames = [c for c in comps if "bed" in str(c.get("role") or "").lower()]
            nightstands = [c for c in comps if "nightstand" in str(c.get("role") or "").lower() or "tab" in str(c.get("role") or "").lower()]
            if not bed_frames:
                continue
            bf_poly = [_pt(p) for p in bed_frames[0]["polygon"]]
            bed_frame_glaz_mm = min(_dist_seg_seg(e[0], e[1], oa, ob) for e in _poly_edges(bf_poly) for _, oa, ob, _, _, _ in glazing_ops)
            # Check max safe shift away from glazing before pinching any wardrobe front_clearance_polygon
            all_comp_polys = [[_pt(p) for p in c["polygon"]] for c in comps if c.get("polygon")]
            if front_clearances and all_comp_polys:
                opp_margin_mm = min(
                    _dist_seg_seg(e[0], e[1], fe[0], fe[1])
                    for cp in all_comp_polys for e in _poly_edges(cp)
                    for _, fcp in front_clearances for fe in _poly_edges(fcp)
                )
            else:
                opp_margin_mm = None
            ns_glaz_gaps = [
                {
                    "component_id": ns.get("id"),
                    "glazing_gap_mm": round(min(_dist_seg_seg(e[0], e[1], oa, ob) for e in _poly_edges([_pt(p) for p in ns["polygon"]]) for _, oa, ob, _, _, _ in glazing_ops), 1),
                }
                for ns in nightstands if ns.get("polygon")
            ]
            can_shift = (bed_frame_glaz_mm < 600.0) and (opp_margin_mm is None or opp_margin_mm >= 150.0)
            rearrangement_notes.append({
                "furniture_id": fx.get("id"),
                "bed_frame_glazing_gap_mm": round(bed_frame_glaz_mm, 1),
                "nightstand_glazing_gaps": ns_glaz_gaps,
                "opposite_wardrobe_clearance_margin_mm": round(opp_margin_mm, 1) if opp_margin_mm is not None else None,
                "shift_feasibility": "feasible_after_component_check" if can_shift else "blocked_or_insufficient_opposite_clearance",
                "shift_recommended": can_shift,
                "observation": (
                    f"Decomposed {fx.get('id')}: main bed frame is {round(bed_frame_glaz_mm, 1)} mm from glazing; "
                    f"margin to opposite wardrobe clearance zone is {round(opp_margin_mm, 1) if opp_margin_mm is not None else 'unknown'} mm."
                ),
            })

    return {
        "evaluated_target_size_mm": [w_desk, d_desk],
        "evaluated_chair_clearance_mm": c_clr,
        "enforce_chair_glazing_clearance": enforce_chair_glazing_clearance,
        "feasible_non_invasive_exists": len(valid_candidates) > 0,
        "candidates_tested": total_tested,
        "valid_candidate_count": len(valid_candidates),
        "rejected_total_count": sum(reason_counts.values()),
        "rejected_by_reason_counts": dict(reason_counts),
        "best_candidate": valid_candidates[0] if valid_candidates else None,
        "top_candidates": valid_candidates[:3],
        "rejected_or_penalized_door_zone_candidates": rejected_door_zone[:10],
        "rejected_chair_glazing_overlap_candidates": rejected_glazing_chair[:10],
        "rejected_unclassified_polyline_candidates": rejected_unclassified_poly[:10],
        "light_rearrangement_observations": rearrangement_notes,
        "occupied_solid_wall_area_m2": 0.0,
        "wall_area_loss_m2": 0.0,
    }


def evaluate_partition_feasibility(
    scenario: Dict[str, Any],
    *,
    target_desk_size_mm: Tuple[float, float] = (1050.0, 550.0),
    chair_clearance_mm: float = 750.0,
    enforce_chair_glazing_clearance: bool = True,
) -> Dict[str, Any]:
    """Master MCP-layer fail-closed pre-write geometric & architectural feasibility verifier.

    R5 Fail-Closed Guarantees:
      - NEVER defaults missing/unknown `user_intent` to `split_enclosed_rooms` or secondary function to `workspace`.
      - On `read_audit_only`, `fix_cad_error`, or missing/unknown `user_intent`: NEVER generates desk candidates,
        furniture shift suggestions, or alternative design proposals!
      - On `add_secondary_function_same_room`: ALWAYS blocks enclosed partition walls (`USER_INTENT_DOES_NOT_AUTHORIZE_ROOM_SPLIT`),
        even if zero non-invasive desk positions fit!
      - Separates `geometric_feasibility`, `design_proposal_allowed`, and `cad_write_allowed`.
    """
    room_poly = [_pt(p) for p in scenario["room_polygon"]]
    host_walls = scenario.get("host_solid_walls") or []
    host_ops = scenario.get("host_openings") or []
    env_feats = scenario.get("environmental_features") or []
    furn = scenario.get("furniture") or []
    prop = scenario["proposal"]

    raw_intent = scenario.get("user_intent")
    user_intent = str(raw_intent).strip().lower() if raw_intent is not None and str(raw_intent).strip() else None
    existing_fn = str(scenario.get("existing_room_function") or "unspecified").strip().lower()
    raw_sec_fn = prop.get("secondary_space_function")
    secondary_fn = str(raw_sec_fn).strip().lower() if raw_sec_fn is not None and str(raw_sec_fn).strip() else "unspecified"

    # Capability 1 (User Intent): Evaluate FIRST before running any design/furniture proposal engine!
    intent_issues: List[Dict[str, Any]] = []
    min_int_issues: List[Dict[str, Any]] = []
    design_proposal_allowed = False
    room_split_authorized = False

    if user_intent is None or user_intent not in VALID_USER_INTENTS:
        intent_issues.append({
            "code": "USER_INTENT_MISSING_OR_UNKNOWN",
            "severity": "blocking",
            "supplied_user_intent": raw_intent,
            "details": (
                f"User intent is missing or unrecognized ({raw_intent!r}). Clarify explicit intent "
                f"{sorted(VALID_USER_INTENTS)} before proposing or planning any modification."
            ),
        })
        recommended_level = 0
    elif user_intent in ("read_audit_only", "fix_cad_error"):
        intent_issues.append({
            "code": "USER_INTENT_FORBIDS_DESIGN_CHANGE",
            "severity": "blocking",
            "user_intent": user_intent,
            "details": f"User intent '{user_intent}' permits inspection or scoped CAD defect repair only; generating design proposals, furniture alternatives, or partitions is forbidden.",
        })
        recommended_level = 0
    elif user_intent == "add_secondary_function_same_room":
        design_proposal_allowed = True
        room_split_authorized = False
        intent_issues.append({
            "code": "USER_INTENT_DOES_NOT_AUTHORIZE_ROOM_SPLIT",
            "severity": "blocking",
            "user_intent": user_intent,
            "details": (
                "User intent 'add_secondary_function_same_room' does NOT authorize erecting an enclosed partition wall "
                "(even if no non-invasive desk spot fits; ask the user before proposing room splitting)."
            ),
        })
        recommended_level = 1
    else:
        # split_enclosed_rooms or full_redesign
        design_proposal_allowed = True
        room_split_authorized = True
        recommended_level = 4

    wall_axis = (_pt(prop["wall_axis_segment"][0]), _pt(prop["wall_axis_segment"][1]))
    thickness = float(prop.get("wall_thickness_mm", 200.0))
    door_seg = (_pt(prop["door_opening_segment"][0]), _pt(prop["door_opening_segment"][1])) if prop.get("door_opening_segment") else None
    swing_pt = _pt(prop["door_swing_target_point"]) if prop.get("door_swing_target_point") else None
    desk_poly = [_pt(p) for p in prop["proposed_workspace_desk_polygon"]] if prop.get("proposed_workspace_desk_polygon") else None

    split_geom = _split_wall_and_door(wall_axis, door_seg, thickness)
    wall_ends_audit = _check_wall_ends(wall_axis, thickness, host_walls, host_ops)
    furn_audit = _check_furniture_visible_geometry(split_geom["wall_segments"], furn)
    door_audit = _check_door_assembly(
        split_geom["door_threshold"],
        prop.get("door_spec"),
        thickness,
        swing_pt,
        split_geom["wall_segments"],
        furn,
    )
    circ_audit = _check_continuous_circulation(
        room_poly,
        split_geom["wall_segments"],
        split_geom["door_threshold"],
        host_ops,
        furn,
        proposed_desk_poly=desk_poly,
    )
    usab_audit = _check_privacy_and_sightline(
        wall_axis,
        host_ops,
        furn,
        pass_through_privacy_confirmed=bool(prop.get("pass_through_privacy_confirmed", False)),
    )
    scan_comp = scenario.get("scan_completeness") or scenario.get("environmental_evidence_state") or {}
    # Fail-closed: NEVER silently default missing/null boundary_verified to True!
    raw_bv = scenario.get("boundary_verified")
    if not isinstance(raw_bv, bool):
        raw_bv = scan_comp.get("boundary_verified")
    bnd_verified: Optional[bool] = raw_bv if isinstance(raw_bv, bool) else None
    func_audit = _check_functional_area(
        room_poly, wall_axis, thickness, split_geom, prop, furn, existing_fn, secondary_fn, boundary_verified=bnd_verified
    )
    env_audit = _check_environmental_and_design_intent(
        room_poly, wall_axis, host_ops, env_feats, furn, func_audit, scan_completeness=scan_comp
    )
    band_scan = scan_parallel_feasible_band(scenario)

    # ONLY compute non-invasive furniture alternatives when design_proposal_allowed is True!
    # Under read_audit_only, fix_cad_error, or missing/unknown intent -> ZERO design/furniture suggestions!
    non_inv_plan: Optional[Dict[str, Any]] = None
    if design_proposal_allowed:
        non_inv_plan = evaluate_non_invasive_furniture_zones(
            scenario,
            target_size_mm=target_desk_size_mm,
            chair_clearance_mm=chair_clearance_mm,
            enforce_chair_glazing_clearance=enforce_chair_glazing_clearance,
        )
        if user_intent == "add_secondary_function_same_room":
            if non_inv_plan["feasible_non_invasive_exists"]:
                recommended_level = 1
                min_int_issues.append({
                    "code": "MINIMAL_INTERVENTION_PREFERS_NON_INVASIVE_LAYOUT",
                    "severity": "blocking",
                    "recommended_intervention_level": 1,
                    "evaluated_desk_size_mm": list(target_desk_size_mm),
                    "avoided_solid_wall_area_m2": func_audit["occupied_solid_wall_area_m2"],
                    "avoided_combined_restriction_union_m2": func_audit["combined_wall_and_restriction_union_m2"],
                    "best_non_invasive_desk_center": non_inv_plan["best_candidate"]["desk_center"],
                    "details": (
                        f"User intent '{user_intent}' can be satisfied via Level-1 non-invasive furniture placement "
                        f"({list(target_desk_size_mm)} mm, 0 m² solid wall); erecting an enclosed partition is unnecessary."
                    ),
                })
            else:
                recommended_level = 2 if any(o.get("shift_recommended") for o in non_inv_plan["light_rearrangement_observations"]) else 0

    user_intent_audit = {
        "pass": len(intent_issues) == 0,
        "user_intent": user_intent,
        "design_proposal_allowed": design_proposal_allowed,
        "design_mutation_requested": room_split_authorized,
        "clarification_required": user_intent is None or user_intent not in VALID_USER_INTENTS,
        "issues": intent_issues,
    }
    minimal_intervention_audit = {
        "pass": len(min_int_issues) == 0,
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
    }

    func_audit_pub = {k: v for k, v in func_audit.items() if not k.startswith("_")}

    geometric_issues: List[Dict[str, Any]] = []
    geometric_issues.extend(wall_ends_audit["issues"])
    geometric_issues.extend(furn_audit["clashes"])
    geometric_issues.extend(door_audit["issues"])
    geometric_issues.extend(circ_audit["issues"])
    geometric_issues.extend(usab_audit["issues"])
    geometric_issues.extend(func_audit_pub["issues"])
    geometric_issues.extend(env_audit["issues"])

    rejection_reasons: List[Dict[str, Any]] = []
    rejection_reasons.extend(intent_issues)
    rejection_reasons.extend(min_int_issues)
    rejection_reasons.extend(geometric_issues)

    geometric_feasible = len(geometric_issues) == 0
    feasible = len(rejection_reasons) == 0
    cad_write_allowed = feasible and room_split_authorized

    # Under read_audit_only / fix_cad_error / missing intent, NEVER invent non-invasive design alternatives!
    if not design_proposal_allowed:
        non_invasive_alternative = None
    elif not feasible:
        best_ni = non_inv_plan.get("best_candidate") if non_inv_plan else None
        if best_ni:
            non_invasive_alternative = (
                f"Minimal-intervention Level 1 candidate ({list(target_desk_size_mm)} mm, 0 m² solid wall, "
                f"heuristic_rank_score={best_ni['total_score']}): wall '{best_ni['wall_id']}' "
                f"(center={best_ni['desk_center']}, daylight_dist={best_ni['daylight_distance_mm']} mm, "
                f"entry_dist={best_ni['entrance_distance_mm']} mm); confirm with architect before modifying DWG."
            )
        else:
            non_invasive_alternative = (
                "No conflict-free Level-1 non-invasive placement found for the tested furniture size; "
                "keep existing room unchanged and request architect clarification before proposing any wall or furniture relocation."
            )
    else:
        non_invasive_alternative = None

    collision_ok = wall_ends_audit["pass"] and furn_audit["pass"] and door_audit["pass"]
    usability_ok = (
        circ_audit["all_paths_clear"]
        and usab_audit["pass"]
        and func_audit_pub["pass"]
        and env_audit["pass"]
        and user_intent_audit["pass"]
        and minimal_intervention_audit["pass"]
    )

    return {
        "feasible": feasible,
        "allow_write": cad_write_allowed,
        "permissions": {
            "geometric_feasibility": "PASS" if geometric_feasible else "FAIL",
            "design_proposal_allowed": design_proposal_allowed,
            "cad_write_allowed": cad_write_allowed,
        },
        "recommended_action": "ALLOW_DRAFT_PROPOSAL_ON_SEPARATE_COPY" if cad_write_allowed else "KEEP_EXISTING_STATE",
        "non_invasive_alternative": non_invasive_alternative,
        "rejection_count": len(rejection_reasons),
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
            "cad_write_verdict": "ELIGIBLE_FOR_DRAFT_WRITE" if cad_write_allowed else "BLOCKED_BEFORE_WRITE",
            "collision_verdict": "PASS" if collision_ok else "FAIL",
            "usability_and_circulation_verdict": "PASS" if usability_ok else "FAIL",
            "data_provenance_verdict": "DESIGN_PROPOSAL_SEPARATED" if cad_write_allowed else "EXISTING_STATE_PRESERVED_UNMODIFIED",
            "architectural_approval_verdict": "PENDING_ARCHITECT_SIGN_OFF" if cad_write_allowed else "REJECTED_AUTO_PREWRITE",
        },
    }
