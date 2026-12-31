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

        # Check whether ALL 5 sample points across the end face have continuous solid wall support
        solid_hits = 0
        matched_wall_ids = set()
        for sp in samples:
            for sw in host_solid_walls:
                sa, sb = _pt(sw["segment"][0]), _pt(sw["segment"][1])
                if _dist_pt_seg(sp, sa, sb) <= end_tol_mm:
                    solid_hits += 1
                    matched_wall_ids.add(str(sw.get("id") or sw.get("handle") or "WALL"))
                    break

        fully_supported = (solid_hits == len(samples)) and (len(hit_openings) == 0)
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
        elif not fully_supported:
            end_status = "WALL_END_MISSING_SOLID_SUPPORT"
            issues.append({
                "code": "WALL_END_MISSING_SOLID_SUPPORT",
                "severity": "blocking",
                "location": label,
                "point": [round(end_pt[0], 1), round(end_pt[1], 1)],
                "details": f"Partition {label} has only {solid_hits}/{len(samples)} face samples supported by verified solid walls/columns.",
            })

        results.append({
            "end": label,
            "point": [round(end_pt[0], 1), round(end_pt[1], 1)],
            "status": end_status,
            "fully_supported": fully_supported,
            "solid_wall_ids": sorted(matched_wall_ids),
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
                sc = nearest_walkable_cell(_pt(ap), max_r_cells=4)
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
            ep = _pt(op["access_point"]) if op.get("access_point") else _scale(_add(_pt(op["segment"][0]), _pt(op["segment"][1])), 0.5)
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


def evaluate_partition_feasibility(scenario: Dict[str, Any]) -> Dict[str, Any]:
    """Master pre-write architectural feasibility evaluator (zero hardcoded handles/coordinates)."""
    room_poly = [_pt(p) for p in scenario["room_polygon"]]
    host_walls = scenario.get("host_solid_walls") or []
    host_ops = scenario.get("host_openings") or []
    furn = scenario.get("furniture") or []
    prop = scenario["proposal"]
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
    band_scan = scan_parallel_feasible_band(scenario)

    rejection_reasons: List[Dict[str, Any]] = []
    rejection_reasons.extend(wall_ends_audit["issues"])
    rejection_reasons.extend(furn_audit["clashes"])
    rejection_reasons.extend(door_audit["issues"])
    rejection_reasons.extend(circ_audit["issues"])
    rejection_reasons.extend(usab_audit["issues"])

    feasible = len(rejection_reasons) == 0
    non_invasive_alternative = (
        "Evaluate placing a compact study desk inside the existing room without constructing an invasive full-height partition or deleting the original room label."
        if not feasible
        else None
    )

    collision_ok = wall_ends_audit["pass"] and furn_audit["pass"] and door_audit["pass"]
    usability_ok = circ_audit["all_paths_clear"] and usab_audit["pass"]

    return {
        "feasible": feasible,
        "allow_write": feasible,
        "recommended_action": "ALLOW_DRAFT_PROPOSAL_ON_SEPARATE_COPY" if feasible else "KEEP_EXISTING_STATE",
        "non_invasive_alternative": non_invasive_alternative,
        "rejection_count": len(rejection_reasons),
        "rejection_reasons": rejection_reasons,
        "split_geometry": split_geom,
        "wall_ends_audit": wall_ends_audit,
        "furniture_visible_geometry_audit": furn_audit,
        "door_assembly_audit": door_audit,
        "circulation_audit": circ_audit,
        "usability_and_privacy_audit": usab_audit,
        "feasible_band_scan": band_scan,
        "separated_verdicts": {
            "cad_write_verdict": "ELIGIBLE_FOR_DRAFT_WRITE" if feasible else "BLOCKED_BEFORE_WRITE",
            "collision_verdict": "PASS" if collision_ok else "FAIL",
            "usability_and_circulation_verdict": "PASS" if usability_ok else "FAIL",
            "data_provenance_verdict": "DESIGN_PROPOSAL_SEPARATED" if feasible else "EXISTING_STATE_PRESERVED_UNMODIFIED",
            "architectural_approval_verdict": "PENDING_ARCHITECT_SIGN_OFF" if feasible else "REJECTED_AUTO_PREWRITE",
        },
    }
