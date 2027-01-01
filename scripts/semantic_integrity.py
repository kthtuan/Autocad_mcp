#!/usr/bin/env python3
"""
MCP_AutoCAD v0.3.0-alpha.12 — P0.1–P0.6 Architectural Semantic Integrity Module
==============================================================================
Shared deterministic engine used by `sync_resolved_model.py`, `export_takeoff_excel.py`,
and `evaluate_architectural_predictions.py`:

  - P0.1: `rebuild_spatial_relationships` — Recomputes room–wall–door–fixture topology
          directly from updated space polygons (respecting `boundary_holes`!).
  - P0.2: `standardize_door_assembly_spec` — Canonical `DoorAssemblySpec` (assembly_kind,
          leaf_count, operation_type, has_fixed_glazing, operable/fixed/overall dimensions,
          sill height, fire rating, and automatic internal contradiction detection).
  - P0.3: `normalize_provenance_refs` & `audit_provenance_preservation` — Lossless preservation
          of `source_evidence[]` across Prediction -> Resolved JSON -> CAD Table -> Excel -> Overlay -> SketchUp.
  - P0.4: `infer_building_typology` & `audit_building_fixture_plausibility` — Typology-aware
          and function-aware fixture plausibility verification (routes anomalies to `Can_XacNhan`
          without silently overwriting room functions).
  - P0.6: `classify_space_boundary_kind` — Strict separation of `physical_room`, `functional_zone`,
          `continuous_circulation`, `exterior_space`, `vertical_void_shaft`, `technical_shaft`,
          and `planter_box`.
"""

from __future__ import annotations

import copy
import math
import re
import unicodedata
from typing import Any, Dict, List, Optional, Sequence, Tuple


# =============================================================================
# SHARED GEOMETRY & TEXT HELPERS
# =============================================================================

def _strip_accents_upper(s: Any) -> str:
    if s is None:
        return ""
    txt = str(s).strip()
    txt = txt.replace("Đ", "D").replace("đ", "d").replace("Ñ", "D").replace("ñ", "d")
    nfkd = unicodedata.normalize("NFKD", txt)
    out = "".join(ch for ch in nfkd if not unicodedata.combining(ch))
    return re.sub(r"\s+", " ", out).upper().strip()


def _pt_xy(p: Any) -> Optional[Tuple[float, float]]:
    if isinstance(p, dict) and "x" in p and "y" in p:
        try:
            return (float(p["x"]), float(p["y"]))
        except Exception:
            return None
    if isinstance(p, (list, tuple)) and len(p) >= 2:
        try:
            return (float(p[0]), float(p[1]))
        except Exception:
            return None
    return None


def _norm_ring_xy(ring: Sequence[Any]) -> List[Tuple[float, float]]:
    pts: List[Tuple[float, float]] = []
    for p in (ring or []):
        xy = _pt_xy(p)
        if xy is not None:
            if not pts or math.hypot(xy[0] - pts[-1][0], xy[1] - pts[-1][1]) > 1e-6:
                pts.append(xy)
    if len(pts) >= 2 and math.hypot(pts[0][0] - pts[-1][0], pts[0][1] - pts[-1][1]) <= 1e-6:
        pts.pop()
    return pts


def point_in_ring_2d(pt: Tuple[float, float], ring: Sequence[Tuple[float, float]]) -> bool:
    """Exact even-odd ray-casting test; points on an edge count as inside."""
    n = len(ring)
    if n < 3:
        return False
    px, py = pt
    # On-edge check (within 1 mm)
    for i in range(n):
        ax, ay = ring[i]
        bx, by = ring[(i + 1) % n]
        if point_to_segment_dist_2d(pt, (ax, ay), (bx, by)) <= 1.0:
            return True
    inside = False
    j = n - 1
    for i in range(n):
        xi, yi = ring[i]
        xj, yj = ring[j]
        if ((yi > py) != (yj > py)) and (px < (xj - xi) * (py - yi) / ((yj - yi) or 1e-12) + xi):
            inside = not inside
        j = i
    return inside


def point_in_poly_with_holes_2d(
    pt: Tuple[float, float],
    outer: Sequence[Tuple[float, float]],
    holes: Sequence[Sequence[Tuple[float, float]]] = (),
) -> bool:
    """Returns True iff `pt` is inside `outer` AND strictly outside every hole."""
    if not point_in_ring_2d(pt, outer):
        return False
    for h in holes:
        if len(h) >= 3 and point_in_ring_2d(pt, h):
            # Inside a hole -> NOT inside usable space (unless on outer boundary? holes are interior!)
            # Check strict interior of hole (distance > 1 mm from hole edge)
            if point_to_ring_dist_2d(pt, h) > 1.0:
                return False
            # Even on hole interior, exclude
            return False
    return True


def point_to_segment_dist_2d(
    pt: Tuple[float, float],
    a: Tuple[float, float],
    b: Tuple[float, float],
) -> float:
    px, py = pt
    ax, ay = a
    bx, by = b
    dx = bx - ax
    dy = by - ay
    l2 = dx * dx + dy * dy
    if l2 <= 1e-12:
        return math.hypot(px - ax, py - ay)
    t = max(0.0, min(1.0, ((px - ax) * dx + (py - ay) * dy) / l2))
    return math.hypot(px - (ax + t * dx), py - (ay + t * dy))


def point_to_ring_dist_2d(pt: Tuple[float, float], ring: Sequence[Tuple[float, float]]) -> float:
    n = len(ring)
    if n < 2:
        return float("inf")
    best = float("inf")
    for i in range(n):
        d = point_to_segment_dist_2d(pt, ring[i], ring[(i + 1) % n])
        if d < best:
            best = d
    return best


def _rings_min_dist_2d(r1: Sequence[Tuple[float, float]], r2: Sequence[Tuple[float, float]]) -> float:
    if len(r1) < 2 or len(r2) < 2:
        return float("inf")
    # Fast AABB pre-filter
    x1_min = min(p[0] for p in r1); x1_max = max(p[0] for p in r1)
    y1_min = min(p[1] for p in r1); y1_max = max(p[1] for p in r1)
    x2_min = min(p[0] for p in r2); x2_max = max(p[0] for p in r2)
    y2_min = min(p[1] for p in r2); y2_max = max(p[1] for p in r2)
    dx = max(0.0, max(x1_min - x2_max, x2_min - x1_max))
    dy = max(0.0, max(y1_min - y2_max, y2_min - y1_max))
    if math.hypot(dx, dy) > 800.0:
        return math.hypot(dx, dy)
    best = float("inf")
    for p in r1:
        d = point_to_ring_dist_2d(p, r2)
        if d < best:
            best = d
    for p in r2:
        d = point_to_ring_dist_2d(p, r1)
        if d < best:
            best = d
    return best


def _extract_item_center_xy(item: Dict[str, Any]) -> Optional[Tuple[float, float]]:
    for k in ("center", "centroid", "position", "location"):
        if item.get(k) is not None:
            xy = _pt_xy(item[k])
            if xy is not None:
                return xy
    fp = _norm_ring_xy(item.get("footprint_polygon") or item.get("boundary_polygon") or [])
    if fp:
        return (sum(p[0] for p in fp) / len(fp), sum(p[1] for p in fp) / len(fp))
    bb = item.get("bounds") or item.get("bbox")
    if isinstance(bb, dict):
        mn = bb.get("min")
        mx = bb.get("max")
        if isinstance(mn, dict) and isinstance(mx, dict) and "x" in mn and "x" in mx:
            return (0.5 * (float(mn["x"]) + float(mx["x"])), 0.5 * (float(mn["y"]) + float(mx["y"])))
        if all(k in bb for k in ("min_x", "min_y", "max_x", "max_y")):
            return (0.5 * (float(bb["min_x"]) + float(bb["max_x"])), 0.5 * (float(bb["min_y"]) + float(bb["max_y"])))
    return None


def _extract_wall_sample_points(wall: Dict[str, Any]) -> List[Tuple[float, float]]:
    pts: List[Tuple[float, float]] = []
    fp = _norm_ring_xy(wall.get("footprint_polygon") or [])
    if len(fp) >= 3:
        cx = sum(p[0] for p in fp) / len(fp)
        cy = sum(p[1] for p in fp) / len(fp)
        pts.append((cx, cy))
        # Midpoints of longest 2 edges capture both faces of a wall strip cleanly
        edges = sorted(
            [(math.hypot(fp[(i + 1) % len(fp)][0] - fp[i][0], fp[(i + 1) % len(fp)][1] - fp[i][1]), fp[i], fp[(i + 1) % len(fp)]) for i in range(len(fp))],
            reverse=True,
        )
        for _l, a, b in edges[:2]:
            pts.append((0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1])))
            pts.append((0.25 * a[0] + 0.75 * b[0], 0.25 * a[1] + 0.75 * b[1]))
            pts.append((0.75 * a[0] + 0.25 * b[0], 0.75 * a[1] + 0.25 * b[1]))
        return pts
    c = _extract_item_center_xy(wall)
    if c is not None:
        pts.append(c)
    return pts


# =============================================================================
# P0.6 — PHYSICAL ROOM vs FUNCTIONAL ZONE vs CONTINUOUS CIRCULATION
# =============================================================================

CANONICAL_SPACE_BOUNDARY_KINDS = (
    "physical_room",
    "functional_zone",
    "continuous_circulation",
    "exterior_space",
    "vertical_void_shaft",
    "technical_shaft",
    "planter_box",
)


def classify_space_boundary_kind(space: Dict[str, Any]) -> str:
    """
    P0.6 Strict architectural space classification separating:
      - `physical_room`: wall-enclosed architectural room (office, bedroom, WC, staircase enclosure, vestibule)
      - `functional_zone`: unpartitioned zone inside a larger space (RELAX, waiting lounge, open kitchen/living)
      - `continuous_circulation`: multi-label / branching open hallway or lobby without a physical dividing wall
      - `exterior_space`: balcony, terrace, loggia, exterior court
      - `vertical_void_shaft`: atrium, lightwell (`THÔNG TẦNG`), skylight void, elevator hoistway
      - `technical_shaft`: MEP riser (`Gen CTN`, `Gen PCCC`, `Gen điện`, shaft)
      - `planter_box`: built-in landscaping/planter (`BỒN HOA`)
    """
    explicit = str(space.get("space_boundary_kind") or "").strip().lower()
    if explicit in CANONICAL_SPACE_BOUNDARY_KINDS:
        return explicit

    sc = str(space.get("space_category") or "").strip().lower()
    bk = str(space.get("boundary_kind") or "").strip().lower()
    fn = _strip_accents_upper(
        space.get("function_code")
        or space.get("proposed_function_code")
        or space.get("proposed_function")
        or ""
    )
    nm = _strip_accents_upper(
        space.get("official_name")
        or space.get("existing_name")
        or space.get("name")
        or ""
    )
    blob = f"{sc} {fn} {nm}"

    if sc == "planter_box" or "BON HOA" in blob or "PLANTER" in blob:
        return "planter_box"
    if sc in ("technical_shaft", "mep_shaft") or any(k in blob for k in ("GEN CTN", "GEN PCCC", "GEN DIEN", "HOP PCCC", "TECHNICAL_SHAFT", "MEP_SHAFT")):
        return "technical_shaft"
    if sc in ("void", "skylight_void", "open_void", "stair_void") or fn in ("VOID", "THONG_TANG", "THONG TANG", "GIENG_TROI", "ELEVATOR", "ELEVATOR_SHAFT") or any(k in nm for k in ("THONG TANG", "GIENG TROI", "HO THANG MAY", "ELEVATOR SHAFT")):
        return "vertical_void_shaft"
    if sc in ("balcony_terrace", "exterior_space") or bk == "semi_open_boundary" or fn in ("BALCONY", "TERRACE", "LOGGIA", "BAN_CONG", "SAN_THUONG") or any(k in nm for k in ("BAN CONG", "TERRACE", "SAN THUONG", "LOGIA", "LOGGIA")):
        return "exterior_space"
    if bk == "continuous_circulation" or sc == "continuous_circulation" or space.get("continuous_group_id"):
        return "continuous_circulation"
    if any(k in blob for k in ("SANH TANG", "HANH LANG", "CORRIDOR", "HALLWAY", "LOBBY")) and (
        bk in ("open_plan_bay_subdivision", "continuous_circulation") or "NOI KHACH DOI" in nm
    ):
        return "continuous_circulation"
    if sc == "functional_zone" or bk == "open_plan_bay_subdivision" or any(k in nm for k in ("RELAX", "NOI KHACH DOI", "KHU VUC", "LOUNGE")):
        return "functional_zone"
    return "physical_room"


# =============================================================================
# P0.1 — REBUILD ROOM–WALL–DOOR–FIXTURE TOPOLOGY AFTER POLYGON UPDATES
# =============================================================================

def rebuild_spatial_relationships(
    report: Dict[str, Any],
    *,
    opening_tol_mm: float = 450.0,
    wall_tol_mm: float = 380.0,
    space_adj_tol_mm: float = 420.0,
) -> Dict[str, Any]:
    """
    P0.1: Deterministically rebuild ALL room <-> wall <-> opening <-> fixture topological
    relationships directly from the current `spaces[].boundary_polygon` (minus `boundary_holes`).
    Clears any stale links from prior pre-edit polygons and reports orphan openings or
    out-of-space fixtures cleanly without mutating polygons!
    """
    spaces = list(report.get("spaces") or [])
    openings = list(report.get("openings") or [])
    fixtures = list(report.get("fixtures") or [])
    walls = list(report.get("walls") or [])

    # Precompute normalized rings & holes per space
    sp_geom: List[Tuple[str, List[Tuple[float, float]], List[List[Tuple[float, float]]]]] = []
    sp_by_id: Dict[str, Dict[str, Any]] = {}
    stale_links_cleared = 0

    for sp in spaces:
        sid = str(sp.get("space_id") or sp.get("id") or "").strip()
        if not sid:
            continue
        sp_by_id[sid] = sp
        # Ensure P0.6 classification is always populated
        sp["space_boundary_kind"] = classify_space_boundary_kind(sp)
        outer = _norm_ring_xy(sp.get("boundary_polygon") or [])
        holes = [
            _norm_ring_xy(h)
            for h in (list(sp.get("boundary_holes") or []) + list(sp.get("excluded_notches") or []))
        ]
        holes = [h for h in holes if len(h) >= 3]
        sp_geom.append((sid, outer, holes))

        # Track previous link counts for audit before rebuilding from scratch
        prev_fix = set(sp.get("contained_fixture_ids") or [])
        prev_op = set(sp.get("adjacent_opening_ids") or [])
        prev_wl = set(sp.get("adjacent_wall_ids") or [])
        prev_adj = set(sp.get("adjacent_space_ids") or [])
        sp["_prev_topo"] = (prev_fix, prev_op, prev_wl, prev_adj)
        sp["contained_fixture_ids"] = []
        sp["adjacent_opening_ids"] = []
        sp["adjacent_wall_ids"] = []
        sp["adjacent_space_ids"] = []

    # 1. Relink fixtures -> containing space (strictly respecting holes!)
    fixtures_relinked = 0
    out_of_space_fixture_ids: List[str] = []
    for fx in fixtures:
        fid = str(fx.get("fixture_id") or fx.get("id") or "").strip()
        old_sid = fx.get("space_id")
        pt = _extract_item_center_xy(fx)
        matched_sid = None
        if pt is not None:
            # Prefer physical/functional/exterior spaces over voids if a point sits on a shared edge
            candidates: List[Tuple[int, str]] = []
            for sid, outer, holes in sp_geom:
                if len(outer) >= 3 and point_in_poly_with_holes_2d(pt, outer, holes):
                    kind = sp_by_id[sid].get("space_boundary_kind", "physical_room")
                    prio = 0 if kind in ("physical_room", "functional_zone", "continuous_circulation", "exterior_space") else 1
                    candidates.append((prio, sid))
            if candidates:
                candidates.sort()
                matched_sid = candidates[0][1]
        if matched_sid != old_sid:
            fixtures_relinked += 1
            if old_sid is not None:
                stale_links_cleared += 1
        fx["space_id"] = matched_sid
        if matched_sid is not None and matched_sid in sp_by_id:
            if fid and fid not in sp_by_id[matched_sid]["contained_fixture_ids"]:
                sp_by_id[matched_sid]["contained_fixture_ids"].append(fid)
        else:
            if fid:
                out_of_space_fixture_ids.append(fid)

    # 2. Relink openings <-> adjacent spaces (centroid + optional closure_line endpoints)
    openings_relinked = 0
    orphan_opening_ids: List[str] = []
    space_adj_pairs: set = set()
    for op in openings:
        oid = str(op.get("opening_id") or op.get("id") or "").strip()
        old_adj = list(op.get("adjacent_space_ids") or [])
        sample_pts: List[Tuple[float, float]] = []
        c = _extract_item_center_xy(op)
        if c is not None:
            sample_pts.append(c)
        cl = op.get("closure_line")
        if isinstance(cl, (list, tuple)) and len(cl) == 2:
            p1, p2 = _pt_xy(cl[0]), _pt_xy(cl[1])
            if p1 and p2:
                sample_pts.append((0.5 * (p1[0] + p2[0]), 0.5 * (p1[1] + p2[1])))
                sample_pts.append(p1)
                sample_pts.append(p2)

        touched: List[Tuple[float, str]] = []
        for sid, outer, holes in sp_geom:
            if len(outer) < 3 or not sample_pts:
                continue
            min_d = float("inf")
            inside_any = False
            for pt in sample_pts:
                if point_in_poly_with_holes_2d(pt, outer, holes):
                    inside_any = True
                    min_d = 0.0
                    break
                d = point_to_ring_dist_2d(pt, outer)
                if d < min_d:
                    min_d = d
            if inside_any or min_d <= opening_tol_mm:
                touched.append((min_d, sid))

        touched.sort(key=lambda t: (t[0], t[1]))
        # Keep up to 2 closest spaces for standard wall openings (or all with d <= 150 mm)
        new_adj: List[str] = []
        for d, sid in touched:
            if sid not in new_adj and (len(new_adj) < 2 or d <= 150.0):
                new_adj.append(sid)

        if set(new_adj) != set(old_adj):
            openings_relinked += 1
            stale_links_cleared += len(set(old_adj) - set(new_adj))
        op["adjacent_space_ids"] = new_adj
        if new_adj and not op.get("host_space_id"):
            op["host_space_id"] = new_adj[0]
        elif op.get("host_space_id") and op["host_space_id"] not in new_adj:
            op["host_space_id"] = new_adj[0] if new_adj else None

        if not new_adj:
            if oid:
                orphan_opening_ids.append(oid)
        else:
            for sid in new_adj:
                if oid and oid not in sp_by_id[sid]["adjacent_opening_ids"]:
                    sp_by_id[sid]["adjacent_opening_ids"].append(oid)
            if len(new_adj) >= 2:
                for i in range(len(new_adj)):
                    for j in range(i + 1, len(new_adj)):
                        a, b = sorted((new_adj[i], new_adj[j]))
                        space_adj_pairs.add((a, b))

    # 3. Relink walls <-> adjacent spaces
    walls_relinked = 0
    for wl in walls:
        wid = str(wl.get("wall_id") or wl.get("id") or "").strip()
        old_adj = list(wl.get("adjacent_space_ids") or [])
        wpts = _extract_wall_sample_points(wl)
        new_adj: List[str] = []
        for sid, outer, _holes in sp_geom:
            if len(outer) < 3 or not wpts:
                continue
            d_min = min(point_to_ring_dist_2d(pt, outer) for pt in wpts)
            if d_min <= wall_tol_mm:
                new_adj.append(sid)
        if set(new_adj) != set(old_adj):
            walls_relinked += 1
            stale_links_cleared += len(set(old_adj) - set(new_adj))
        wl["adjacent_space_ids"] = new_adj
        for sid in new_adj:
            if wid and wid not in sp_by_id[sid]["adjacent_wall_ids"]:
                sp_by_id[sid]["adjacent_wall_ids"].append(wid)

    # 4. Space-to-space adjacency (shared openings OR shared boundary within space_adj_tol_mm)
    for i in range(len(sp_geom)):
        sid_a, outer_a, _ = sp_geom[i]
        for j in range(i + 1, len(sp_geom)):
            sid_b, outer_b, _ = sp_geom[j]
            pair = tuple(sorted((sid_a, sid_b)))
            if pair in space_adj_pairs:
                continue
            if _rings_min_dist_2d(outer_a, outer_b) <= space_adj_tol_mm:
                space_adj_pairs.add(pair)
    for a, b in sorted(space_adj_pairs):
        if b not in sp_by_id[a]["adjacent_space_ids"]:
            sp_by_id[a]["adjacent_space_ids"].append(b)
        if a not in sp_by_id[b]["adjacent_space_ids"]:
            sp_by_id[b]["adjacent_space_ids"].append(a)

    # Clean temporary audit keys
    for sp in spaces:
        sp.pop("_prev_topo", None)

    issues: List[str] = []
    if orphan_opening_ids:
        issues.append(f"ORPHAN_OPENINGS_NOT_TOUCHING_ANY_SPACE: {orphan_opening_ids}")
    if out_of_space_fixture_ids:
        issues.append(f"FIXTURES_OUTSIDE_ALL_SPACES_OR_IN_HOLE: {out_of_space_fixture_ids}")

    audit = {
        "rebuilt": True,
        "spaces_indexed": len(sp_geom),
        "fixtures_checked": len(fixtures),
        "fixtures_relinked": fixtures_relinked,
        "openings_checked": len(openings),
        "openings_relinked": openings_relinked,
        "walls_checked": len(walls),
        "walls_relinked": walls_relinked,
        "space_adjacency_edges": len(space_adj_pairs),
        "stale_links_cleared": stale_links_cleared,
        "orphan_opening_ids": orphan_opening_ids,
        "out_of_space_fixture_ids": out_of_space_fixture_ids,
        "topology_issues": issues,
        "topology_integrity_ok": len(issues) == 0,
    }
    report["rebuilt_topology_audit"] = audit
    return audit


# =============================================================================
# P0.2 — STANDARDIZED DOOR/WINDOW ASSEMBLY SPEC
# =============================================================================

_VI_NUM_WORDS = {
    "MOT": 1, "HAI": 2, "BA": 3, "BON": 4, "NAM": 5, "SAU": 6,
}


def parse_door_assembly_spec_from_text(raw_texts: Sequence[str]) -> Dict[str, Any]:
    """
    Generic Vietnamese + English door/window construction spec parser (ZERO project hardcoding).
    Extracts leaf_count, operation_type, has_fixed_glazing, fire_rated, overall/operable/fixed WxH,
    and automatically flags internal textual contradictions (e.g. 'VÁCH KÍNH CỐ ĐỊNH' vs 'CỬA SỔ 1 CÁNH LẬT').
    """
    joined = " | ".join(str(t).strip() for t in (raw_texts or []) if str(t).strip())
    up = _strip_accents_upper(joined)
    spec: Dict[str, Any] = {
        "assembly_kind": None,
        "leaf_count": None,
        "operation_type": None,
        "has_fixed_glazing": None,
        "fixed_glazing_width_mm": None,
        "fixed_glazing_height_mm": None,
        "overall_width_mm": None,
        "overall_height_mm": None,
        "operable_leaf_width_mm": None,
        "sill_height_mm": None,
        "fire_rated": None,
        "spec_consistency_issues": [],
    }
    if not up:
        return spec

    # Fire rating
    if any(k in up for k in ("CHONG CHAY", "FIRE DOOR", "FIRE RATED", "FIRE-RATED", "PCCC")):
        spec["fire_rated"] = True

    # Leaf count ("2 CANH", "4 CANH", "MOT CANH", "2-LEAF", "DOUBLE")
    m_leaf = re.search(r"\b([1-6])\s*CANH\b", up)
    if m_leaf:
        spec["leaf_count"] = int(m_leaf.group(1))
    else:
        for w, num in _VI_NUM_WORDS.items():
            if re.search(rf"\b{w}\s+CANH\b", up):
                spec["leaf_count"] = num
                break
        if spec["leaf_count"] is None:
            if "DOUBLE" in up or "2-LEAF" in up:
                spec["leaf_count"] = 2
            elif "SINGLE" in up or "1-LEAF" in up:
                spec["leaf_count"] = 1

    # Detect operable vs fixed clues (and detect contradictions!)
    has_fixed_mention = any(k in up for k in ("VACH KINH CO DINH", "VK CO DINH", "KINH CO DINH", "FIXED GLAZING", "SIDELIGHT", "TRANSOM", "O FIX"))
    has_fixed_standalone = ("VACH KINH CO DINH" in up) and ("+" not in up) and ("CUA DI" not in up)
    has_awning = any(k in up for k in ("CANH LAT", "MO HAT", "MO LAT", "AWNING", "TILT", "HOPPER"))
    has_sliding = any(k in up for k in ("CUA LUA", "MO LUA", "MO TRUOT", "SLIDING", "SLIDER"))
    has_folding = any(k in up for k in ("XEP TRUOT", "FOLDING", "BI-FOLD"))
    has_swing = any(k in up for k in ("CANH MO", "MO QUAY", "BAN LE KEP", "BAN LE SAN", "SWING", "HINGED", "CASEMENT"))
    has_curtain = any(k in up for k in ("VACH MAT DUNG", "CURTAIN WALL", "KHUNG NHOM KINH MAT DUNG"))

    # Contradiction detection: e.g. header says 'VÁCH KÍNH CỐ ĐỊNH' without '+', while detail line says 'CỬA SỔ 1 CÁNH LẬT'!
    if has_fixed_standalone and (has_awning or has_sliding or has_swing or has_folding):
        spec["spec_consistency_issues"].append(
            "OPERATION_CONFLICT_FIXED_VS_OPERABLE: text specifies both standalone fixed glazing ('VACH KINH CO DINH') and operable leaf"
        )

    if has_fixed_mention:
        spec["has_fixed_glazing"] = True

    if has_folding:
        spec["operation_type"] = "folding"
    elif has_sliding:
        spec["operation_type"] = "sliding"
    elif has_awning:
        spec["operation_type"] = "awning_tilt"
    elif has_swing:
        spec["operation_type"] = "swing"
    elif has_fixed_mention or has_curtain:
        spec["operation_type"] = "fixed"
        if spec["leaf_count"] is None:
            spec["leaf_count"] = 0

    # Extract WxH dimension pairs per clause
    # e.g. "CUA DI 2 CANH MO + VACH KINH CO DINH (3650x2600)" & "CUA DI 2 CANH MO : (1800 X 2150)" & "VK CO DINH : (1800 X 450)"
    for seg in re.split(r"[|\n;]+", up):
        seg = seg.strip()
        m_wxh = re.search(r"(\d{3,5}(?:\.\d+)?)\s*[X×]\s*(\d{3,5}(?:\.\d+)?)", seg)
        if not m_wxh:
            continue
        w_val, h_val = float(m_wxh.group(1)), float(m_wxh.group(2))
        if "+" in seg or "TONG" in seg:
            spec["overall_width_mm"] = w_val
            spec["overall_height_mm"] = h_val
        elif any(k in seg for k in ("VK CO DINH", "VACH KINH CO DINH", "O FIX", "SIDELIGHT", "TRANSOM")):
            if spec["fixed_glazing_width_mm"] is None:
                spec["fixed_glazing_width_mm"] = w_val
                spec["fixed_glazing_height_mm"] = h_val
        elif any(k in seg for k in ("CUA DI", "CUA SO", "CUA LUA", "CANH")):
            if spec["overall_width_mm"] is None:
                spec["overall_width_mm"] = w_val
                spec["overall_height_mm"] = h_val
            else:
                spec["operable_leaf_width_mm"] = w_val

    # Extract sill height ("CACH NEN 1000", "BAU CUA 900", "SILL 900")
    m_sill = re.search(r"(?:CACH NEN|BAU CUA|SILL(?:\s+HEIGHT)?)\s*[:=]?\s*(\d{2,4}(?:\.\d+)?)", up)
    if m_sill:
        spec["sill_height_mm"] = float(m_sill.group(1))

    # Derive assembly_kind cleanly
    is_win = "CUA SO" in up or "WINDOW" in up
    is_door = "CUA DI" in up or "CUA LUA" in up or "CHONG CHAY" in up or "DOOR" in up
    if has_curtain:
        spec["assembly_kind"] = "curtain_wall"
    elif is_door:
        if spec["has_fixed_glazing"]:
            # Check transom vs sidelight if both widths & heights known
            ow, oh = spec["overall_width_mm"], spec["overall_height_mm"]
            fw, fh = spec["fixed_glazing_width_mm"], spec["fixed_glazing_height_mm"]
            if ow and fw and abs(ow - fw) <= 80.0 and oh and fh and fh < oh * 0.5:
                spec["assembly_kind"] = "door_with_transom"
            else:
                spec["assembly_kind"] = "door_with_sidelight"
        elif spec["operation_type"] == "sliding":
            spec["assembly_kind"] = "sliding_door"
        elif spec["operation_type"] == "folding":
            spec["assembly_kind"] = "folding_door"
        elif (spec["leaf_count"] or 0) >= 4:
            spec["assembly_kind"] = "multi_leaf_door"
        elif spec["leaf_count"] == 2:
            spec["assembly_kind"] = "double_door"
        else:
            spec["assembly_kind"] = "single_door"
    elif is_win:
        spec["assembly_kind"] = "window_with_fixed_glazing" if spec["has_fixed_glazing"] else "window"
    elif has_fixed_mention:
        spec["assembly_kind"] = "fixed_glazing_partition"

    return spec


def standardize_door_assembly_spec(
    opening: Dict[str, Any],
    *,
    extra_spec_texts: Optional[Sequence[str]] = None,
) -> Dict[str, Any]:
    """
    P0.2: Standardize every opening into a complete `door_assembly` block combining:
      1. Explicitly supplied `opening["door_assembly"]` fields (if present),
      2. Generic text parsing from evidence claims / attributes / `extra_spec_texts`,
      3. Geometric fallback from `opening_kind` / `opening_role` / `door_metrics` / `width_mm` / `height_mm`.
    Detects internal dimensional or operation contradictions without fabricating unknown values!
    """
    existing = dict(opening.get("door_assembly") or {})
    texts: List[str] = list(extra_spec_texts or [])
    for ev in (list(opening.get("source_evidence") or []) + list(opening.get("evidence") or [])):
        if isinstance(ev, dict):
            for k in ("claim", "raw_text", "text", "excerpt"):
                if ev.get(k):
                    texts.append(str(ev[k]))
        elif isinstance(ev, str):
            texts.append(ev)
    for k in ("label", "description", "material_note", "spec_text"):
        if opening.get(k):
            texts.append(str(opening[k]))
    parsed = parse_door_assembly_spec_from_text(texts)

    dm = opening.get("door_metrics") or {}
    okind = str(opening.get("opening_kind") or opening.get("opening_type") or opening.get("opening_role") or "").strip().lower()
    orole = str(opening.get("opening_role") or opening.get("opening_type") or "").strip().lower()

    # Infer minimal geometric defaults ONLY when unambiguous
    geom_op_type = None
    geom_leaves = None
    geom_asm = None
    geom_fixed = None
    if "double_swing" in okind:
        geom_op_type, geom_leaves, geom_asm = "swing", 2, "double_door"
    elif "single_swing" in okind:
        geom_op_type, geom_leaves, geom_asm = "swing", 1, "single_door"
    elif "folding" in okind:
        geom_op_type, geom_asm = "folding", "folding_door"
    elif "sliding" in okind:
        geom_op_type, geom_asm = "sliding", "sliding_door"
    elif "curtain" in okind or "curtain" in orole:
        geom_op_type, geom_asm, geom_fixed = "fixed", "curtain_wall", True
    elif "glazing" in okind or "partition" in okind or "glazing" in orole:
        geom_op_type, geom_leaves, geom_asm, geom_fixed = "fixed", 0, "fixed_glazing_partition", True
    elif "window" in okind or "window" in orole:
        geom_asm = "window"

    def _pick(key: str, *fallbacks: Any) -> Any:
        if existing.get(key) is not None:
            return existing[key]
        if parsed.get(key) is not None:
            return parsed[key]
        for fb in fallbacks:
            if fb is not None:
                return fb
        return None

    overall_w = _pick(
        "overall_width_mm",
        dm.get("opening_width_mm"),
        opening.get("rough_opening_width_mm"),
        opening.get("width_mm") if (opening.get("width_mm") or 0) > 0 else None,
    )
    overall_h = _pick("overall_height_mm", opening.get("height_mm"))
    operable_w = _pick("operable_leaf_width_mm", dm.get("leaf_width_mm"))
    clear_w = _pick("clear_width_mm", dm.get("clear_width_mm"))
    frame_d = _pick("frame_depth_mm", dm.get("frame_depth_mm"))
    sill_h = _pick("sill_height_mm", opening.get("relative_sill_height_mm"), opening.get("sill_height_mm"))
    fixed_w = _pick("fixed_glazing_width_mm")
    fixed_h = _pick("fixed_glazing_height_mm")
    has_fixed = _pick("has_fixed_glazing", geom_fixed)
    if has_fixed is None and (fixed_w is not None or fixed_h is not None):
        has_fixed = True
    if fixed_w is None and (has_fixed is True or has_fixed is None) and overall_w is not None and operable_w is not None and (float(overall_w) - float(operable_w)) >= 250.0:
        has_fixed = True
        fixed_w = round(float(overall_w) - float(operable_w), 1)

    leaf_count = _pick("leaf_count", geom_leaves)
    op_type = _pick("operation_type", geom_op_type, "unknown")
    asm_kind = _pick("assembly_kind", geom_asm, "unknown")
    fire_rated = _pick("fire_rated")

    issues = list(dict.fromkeys(list(existing.get("spec_consistency_issues") or []) + list(parsed.get("spec_consistency_issues") or [])))

    # Consistency check 1: overall_width vs operable + fixed when all 3 are explicitly supplied
    if overall_w is not None and operable_w is not None and fixed_w is not None and abs(float(overall_w) - float(fixed_w)) > 80.0:
        # Sidelight case (not pure transom where fixed_w == overall_w)
        sum_w = float(operable_w) + float(fixed_w)
        if abs(sum_w - float(overall_w)) > 100.0:
            issues.append(
                f"WIDTH_SUM_MISMATCH: overall={float(overall_w):.0f}mm vs operable({float(operable_w):.0f})+fixed({float(fixed_w):.0f})={sum_w:.0f}mm"
            )
    # Consistency check 2: parsed text height vs declared opening height_mm (e.g. ĐW1 2200 vs 2250.4)
    if parsed.get("overall_height_mm") is not None and opening.get("height_mm") is not None:
        if abs(float(parsed["overall_height_mm"]) - float(opening["height_mm"])) > 15.0:
            issues.append(
                f"HEIGHT_TEXT_VS_MEASURED_MISMATCH: spec={float(parsed['overall_height_mm']):.1f}mm vs opening={float(opening['height_mm']):.1f}mm"
            )
    # Consistency check 3: fixed operation with leaf_count > 0
    if op_type == "fixed" and leaf_count is not None and int(leaf_count) > 0:
        issues.append(f"FIXED_OPERATION_WITH_NONZERO_LEAVES: operation_type=fixed but leaf_count={leaf_count}")

    assembly = {
        "assembly_kind": asm_kind,
        "leaf_count": int(leaf_count) if leaf_count is not None else None,
        "operation_type": op_type,
        "has_fixed_glazing": bool(has_fixed) if has_fixed is not None else None,
        "fixed_glazing_width_mm": round(float(fixed_w), 1) if fixed_w is not None else None,
        "fixed_glazing_height_mm": round(float(fixed_h), 1) if fixed_h is not None else None,
        "overall_width_mm": round(float(overall_w), 1) if overall_w is not None else None,
        "overall_height_mm": round(float(overall_h), 1) if overall_h is not None else None,
        "operable_leaf_width_mm": round(float(operable_w), 1) if operable_w is not None else None,
        "clear_width_mm": round(float(clear_w), 1) if clear_w is not None else None,
        "frame_depth_mm": round(float(frame_d), 1) if frame_d is not None else None,
        "sill_height_mm": round(float(sill_h), 1) if sill_h is not None else None,
        "fire_rated": bool(fire_rated) if fire_rated is not None else None,
        "spec_consistency_issues": issues,
    }
    opening["door_assembly"] = assembly
    return assembly


# =============================================================================
# P0.3 — LOSSLESS PROVENANCE & EVIDENCE PRESERVATION ACROSS 5 STAGES
# =============================================================================

def _canonical_prov_ref_tuple(
    ref: Any,
    *,
    default_drawing: str = "",
    default_revision: str = "",
    default_sheet: str = "",
) -> Optional[Tuple[str, str, str, str, str]]:
    """
    Canonical 5-tuple provenance key:
      (drawing_id, revision, sheet_id, instance_path, handle)
    Normalized uppercase/trimmed so exact reference sets can be compared across all 5 pipeline stages.
    """
    if isinstance(ref, dict):
        dwg = str(ref.get("drawing_id") or ref.get("drawing") or default_drawing or "").strip().upper()
        rev = str(ref.get("revision") or default_revision or "").strip().upper()
        sh = str(ref.get("sheet_id") or ref.get("sheet") or default_sheet or "").strip().upper()
        ipath_raw = ref.get("instance_path") or ref.get("block_instance_path") or ""
        if isinstance(ipath_raw, list):
            ipath = "/".join(str(x).strip().upper() for x in ipath_raw if str(x).strip())
        else:
            ipath = str(ipath_raw).strip().upper()
        h = str(ref.get("handle") or ref.get("source_handle") or "").strip().upper()
        if not h and not sh:
            return None
        return (dwg, rev, sh, ipath, h)
    if isinstance(ref, str):
        tok = ref.strip()
        if not tok:
            return None
        if ":" in tok and " " not in tok.split(":", 1)[0]:
            sh, h = tok.split(":", 1)
            return (default_drawing.upper(), default_revision.upper(), sh.strip().upper(), "", h.strip().upper())
        return (default_drawing.upper(), default_revision.upper(), default_sheet.upper(), "", tok.upper())
    return None


def format_provenance_token(ref: Dict[str, Any]) -> str:
    """Lossless compact provenance token preserving sheet_id, instance_path, and handle."""
    sh = str(ref.get("sheet_id") or "").strip().upper()
    ipath = str(ref.get("instance_path") or "").strip().upper()
    h = str(ref.get("handle") or "").strip().upper()
    core = f"{ipath}/{h}" if (ipath and h and ipath not in h) else h
    if sh and core:
        return f"{sh}:{core}"
    return core or sh


def normalize_provenance_refs(
    item: Dict[str, Any],
    *,
    default_sheet: str = "",
    default_drawing: str = "",
    default_revision: str = "",
) -> List[Dict[str, Any]]:
    """
    Collect and deduplicate ALL evidence references on an entity (`source_evidence`,
    `evidence`, `provenance`, `source_handles`) into a canonical structured list:
      `[{"drawing_id": ..., "revision": ..., "sheet_id": ..., "instance_path": ..., "handle": ..., "claim": ..., "verification_status": ...}]`
    and store it back on `item["source_evidence"]` + LOSSLESS `item["provenance_summary"]`
    (NO `[:8]` truncation!) so zero provenance is ever lost across JSON / CAD Table / Excel / Overlay / SketchUp!
    """
    refs: List[Dict[str, Any]] = []
    seen: set = set()
    v_st = str(item.get("verification_status") or item.get("mark_status") or "observed")

    def _add(
        sheet_id: str,
        handle: str,
        claim: str = "",
        status: str = "",
        drawing_id: str = "",
        revision: str = "",
        instance_path: str = "",
    ) -> None:
        dwg = str(drawing_id or default_drawing or "").strip()
        rev = str(revision or default_revision or "").strip()
        sh = str(sheet_id or default_sheet or "").strip().upper()
        h = str(handle or "").strip().upper()
        ip = str(instance_path or "").strip().upper()
        if not h and not sh:
            return
        key = (dwg.upper(), rev.upper(), sh, ip, h)
        if key in seen:
            return
        seen.add(key)
        entry: Dict[str, Any] = {"sheet_id": sh, "handle": h}
        if dwg:
            entry["drawing_id"] = dwg
        if rev:
            entry["revision"] = rev
        if ip:
            entry["instance_path"] = ip
        if claim:
            entry["claim"] = str(claim).strip()[:160]
        if status or v_st:
            entry["verification_status"] = status or v_st
        refs.append(entry)

    # 1. Explicit structured `source_evidence` & `evidence`
    for src_key in ("source_evidence", "evidence"):
        raw = item.get(src_key)
        if isinstance(raw, list):
            for e in raw:
                if isinstance(e, dict):
                    sh = e.get("sheet_id") or e.get("sheet") or e.get("layer") or default_sheet
                    h = e.get("handle") or e.get("source_handle") or ""
                    cl = e.get("claim") or e.get("raw_text") or e.get("text") or ""
                    st = e.get("verification_status") or ""
                    dwg = e.get("drawing_id") or e.get("drawing") or default_drawing
                    rev = e.get("revision") or default_revision
                    ip_raw = e.get("instance_path") or e.get("block_instance_path") or ""
                    ip = "/".join(str(x).strip() for x in ip_raw if str(x).strip()) if isinstance(ip_raw, list) else str(ip_raw)
                    if h or sh:
                        _add(sh, h, cl, st, dwg, rev, ip)
                elif isinstance(e, str) and ":" in e:
                    p0, p1 = e.split(":", 1)
                    if len(p0) <= 24 and len(p1) <= 32 and " " not in p0:
                        _add(p0, p1)

    # 2. Provenance block & source_handles fallback (never drops handle traceability!)
    prov = item.get("provenance") if isinstance(item.get("provenance"), dict) else {}
    prov_ip_raw = prov.get("block_instance_path") or prov.get("instance_path") or ""
    prov_ip = "/".join(str(x).strip() for x in prov_ip_raw if str(x).strip()) if isinstance(prov_ip_raw, list) else str(prov_ip_raw)
    if prov.get("handle"):
        _add(
            prov.get("sheet_id") or prov.get("layer") or default_sheet,
            prov["handle"],
            drawing_id=prov.get("drawing_id") or default_drawing,
            revision=prov.get("revision") or default_revision,
            instance_path=prov_ip,
        )
    if item.get("source_handle"):
        _add(default_sheet, item["source_handle"], instance_path=prov_ip)
    for sh_h in (item.get("source_handles") or []):
        if isinstance(sh_h, str) and sh_h.strip():
            _add(default_sheet, sh_h)

    if refs:
        item["source_evidence"] = refs
        # LOSSLESS: emit EVERY reference without any [:8] slicing!
        item["provenance_summary"] = "; ".join(format_provenance_token(r) for r in refs)
    else:
        item.setdefault("source_evidence", [])
        item["provenance_summary"] = ""
    return refs


def audit_provenance_preservation(
    prediction_payload: Dict[str, Any],
    resolved_report: Dict[str, Any],
    *,
    overlay_data: Optional[Dict[str, Any]] = None,
    excel_provenance_by_sheet: Optional[Dict[str, Dict[str, str]]] = None,
    cad_tables: Optional[Sequence[Dict[str, Any]]] = None,
) -> Dict[str, Any]:
    """
    P0.1 / P0.3 Strict Lossless End-to-End Provenance Preservation Audit:
    Verifies exact per-entity reference set equality across ALL 5 stages:
      1) Resolved JSON
      2) CAD Table (`row_provenance` / rows)
      3) Excel (`Phong`, `Cua`, `CauKien_25D`)
      4) Overlay Data
      5) SketchUp Intermediate
    NEVER masks partial handle drops as loss=0! Reports itemized missing references per stage.
    """
    def _ref_tuples(item: Dict[str, Any]) -> List[Tuple[str, str, str, str, str]]:
        seen = set()
        out = []
        for src_key in ("source_evidence", "evidence", "provenance_refs"):
            raw = item.get(src_key)
            if isinstance(raw, list):
                for e in raw:
                    tup = _canonical_prov_ref_tuple(e)
                    if tup and tup[4] and tup not in seen:
                        seen.add(tup)
                        out.append(tup)
        return out

    def _pair_key(tup: Tuple[str, str, str, str, str]) -> Tuple[str, str]:
        return (tup[2], tup[4])  # (sheet_id, handle)

    def _fmt_tup(tup: Tuple[str, str, str, str, str]) -> str:
        dwg, rev, sh, ip, h = tup
        tok = f"{sh}:{ip}/{h}" if (sh and ip and ip not in h) else (f"{sh}:{h}" if sh else h)
        if dwg or rev:
            return f"{dwg}@{rev}|{tok}"
        return tok

    def _ref_present_in_set(ref_tup: Tuple[str, str, str, str, str], target_tups: List[Tuple[str, str, str, str, str]]) -> bool:
        sh, ip, h = ref_tup[2], ref_tup[3], ref_tup[4]
        for td, tr, tsh, tip, th in target_tups:
            if th != h:
                continue
            if sh and tsh and tsh != sh:
                continue
            if ip and tip and tip != ip:
                continue
            return True
        return False

    def _ref_present_in_text(ref_tup: Tuple[str, str, str, str, str], blob_upper: str) -> bool:
        sh, ip, h = ref_tup[2], ref_tup[3], ref_tup[4]
        if sh:
            cand_full = f"{sh}:{ip}/{h}" if (ip and ip not in h) else f"{sh}:{h}"
            if cand_full in blob_upper or f"{sh}:{h}" in blob_upper:
                return True
        return bool(re.search(rf"(?<![A-Z0-9]){re.escape(h)}(?![A-Z0-9])", blob_upper))

    issues: List[str] = []
    missing_references: List[Dict[str, Any]] = []
    checked_entities = 0
    preserved_entities = 0
    upstream_refs_total = 0
    resolved_refs_preserved = 0
    cad_table_refs_preserved = 0
    sketchup_refs_preserved = 0
    overlay_refs_preserved = 0
    excel_refs_preserved = 0

    cad_checked = cad_tables is not None and len(list(cad_tables)) > 0
    cad_by_cat: Dict[str, Dict[str, List[Tuple[str, str, str, str, str]]]] = {
        "spaces": {},
        "openings": {},
        "layered_elements": {},
    }
    cad_row_text_by_cat: Dict[str, Dict[str, str]] = {"spaces": {}, "openings": {}, "layered_elements": {}}
    if cad_checked:
        for tbl in cad_tables or []:
            ttl = str(tbl.get("title") or "").upper()
            cat = "spaces" if "PHÒNG" in ttl or "PHONG" in ttl else (
                "openings" if "CỬA" in ttl or "CUA" in ttl else (
                    "layered_elements" if "2.5D" in ttl else ""
                )
            )
            if not cat:
                continue
            for rp in (tbl.get("row_provenance") or []):
                eid_rp = str(rp.get("entity_id") or "").strip()
                if eid_rp:
                    cad_by_cat[cat][eid_rp] = _ref_tuples(rp)
            for row in (tbl.get("rows") or []):
                if not isinstance(row, list) or not row:
                    continue
                row_txt = " | ".join(str(c) for c in row).upper()
                eid_r = str(row[0]).strip()
                if cat == "openings" and len(row) >= 6:
                    # Extract OP-xx from Persistent ID column or handle
                    m_op = re.search(r"\b(OP-\d+)\b", row_txt)
                    if m_op:
                        eid_r = m_op.group(1)
                if eid_r:
                    cad_row_text_by_cat[cat][eid_r] = row_txt

    su_by_id = {
        str(o.get("display_id") or ""): o
        for o in ((resolved_report.get("sketchup_intermediate") or {}).get("objects") or [])
        if o.get("display_id")
    }
    ov_by_cat = {
        "spaces": {str(x.get("display_id") or x.get("space_id") or ""): x for x in ((overlay_data or {}).get("spaces") or [])},
        "openings": {str(x.get("display_id") or x.get("opening_id") or ""): x for x in ((overlay_data or {}).get("openings") or [])},
        "layered_elements": {str(x.get("display_id") or x.get("element_id") or ""): x for x in ((overlay_data or {}).get("layered_elements") or [])},
    }

    buckets = [
        ("spaces", "space_id", "Phong"),
        ("openings", "opening_id", "Cua"),
        ("layered_elements", "element_id", "CauKien_25D"),
    ]
    for list_key, id_key, xl_sheet in buckets:
        p_items = list(prediction_payload.get(list_key) or [])
        if list_key == "openings" and not p_items:
            p_items = list(prediction_payload.get("openings_and_doors") or [])
        r_by_id = {str(x.get(id_key) or x.get("display_id") or ""): x for x in (resolved_report.get(list_key) or [])}
        xl_map = (excel_provenance_by_sheet or {}).get(xl_sheet, {})

        for pi, pit in enumerate(p_items):
            eid = str(pit.get(id_key) or pit.get("id") or f"{list_key[:2].upper()}-{pi + 1:02d}")
            p_refs = _ref_tuples(pit)
            if not p_refs:
                continue
            checked_entities += 1
            # Deduplicate by (sheet_id, handle) for clear upstream count parity
            dedup_refs: List[Tuple[str, str, str, str, str]] = []
            seen_pk = set()
            for rt in p_refs:
                pk = _pair_key(rt)
                if pk not in seen_pk:
                    seen_pk.add(pk)
                    dedup_refs.append(rt)
            upstream_refs_total += len(dedup_refs)
            ent_ok = True

            # Stage 1: Resolved JSON
            rit = r_by_id.get(eid)
            if rit is None:
                ent_ok = False
                issues.append(f"PROVENANCE_ENTITY_MISSING_IN_RESOLVED ({list_key}:{eid})")
                for rt in dedup_refs:
                    missing_references.append({"stage": "resolved_json", "category": list_key, "entity_id": eid, "ref": _fmt_tup(rt)})
                continue
            r_refs = _ref_tuples(rit)
            miss_r = [rt for rt in dedup_refs if not _ref_present_in_set(rt, r_refs)]
            resolved_refs_preserved += len(dedup_refs) - len(miss_r)
            if miss_r:
                ent_ok = False
                issues.append(f"PROVENANCE_DROPPED_IN_RESOLVED ({list_key}:{eid}): lost={[ _fmt_tup(x) for x in miss_r[:4] ]}")
                for rt in miss_r:
                    missing_references.append({"stage": "resolved_json", "category": list_key, "entity_id": eid, "ref": _fmt_tup(rt)})

            # Stage 2: CAD Table (when supplied)
            if cad_checked:
                c_refs = cad_by_cat[list_key].get(eid)
                if c_refs is not None:
                    miss_c = [rt for rt in dedup_refs if not _ref_present_in_set(rt, c_refs)]
                    cad_table_refs_preserved += len(dedup_refs) - len(miss_c)
                    if miss_c:
                        ent_ok = False
                        issues.append(f"PROVENANCE_DROPPED_IN_CAD_TABLE ({list_key}:{eid}): lost={[ _fmt_tup(x) for x in miss_c[:4] ]}")
                        for rt in miss_c:
                            missing_references.append({"stage": "cad_table", "category": list_key, "entity_id": eid, "ref": _fmt_tup(rt)})
                else:
                    c_txt = cad_row_text_by_cat[list_key].get(eid, "")
                    miss_c = [rt for rt in dedup_refs if not _ref_present_in_text(rt, c_txt)]
                    cad_table_refs_preserved += len(dedup_refs) - len(miss_c)
                    if miss_c:
                        ent_ok = False
                        issues.append(f"PROVENANCE_DROPPED_IN_CAD_TABLE ({list_key}:{eid}): lost={[ _fmt_tup(x) for x in miss_c[:4] ]}")
                        for rt in miss_c:
                            missing_references.append({"stage": "cad_table", "category": list_key, "entity_id": eid, "ref": _fmt_tup(rt)})

            # Stage 3: SketchUp intermediate
            su_obj = su_by_id.get(eid)
            if su_obj is not None:
                su_refs = _ref_tuples(su_obj)
                if su_obj.get("provenance_handle"):
                    su_refs.append(("", "", "", "", str(su_obj["provenance_handle"]).strip().upper()))
                miss_su = [rt for rt in dedup_refs if not _ref_present_in_set(rt, su_refs)]
                sketchup_refs_preserved += len(dedup_refs) - len(miss_su)
                if miss_su:
                    ent_ok = False
                    issues.append(f"PROVENANCE_DROPPED_IN_SKETCHUP ({list_key}:{eid}): lost={[ _fmt_tup(x) for x in miss_su[:4] ]}")
                    for rt in miss_su:
                        missing_references.append({"stage": "sketchup", "category": list_key, "entity_id": eid, "ref": _fmt_tup(rt)})
            elif su_by_id:
                ent_ok = False
                issues.append(f"PROVENANCE_ENTITY_MISSING_IN_SKETCHUP ({list_key}:{eid})")
                for rt in dedup_refs:
                    missing_references.append({"stage": "sketchup", "category": list_key, "entity_id": eid, "ref": _fmt_tup(rt)})

            # Stage 4: Overlay data (when supplied)
            if overlay_data is not None:
                ov_obj = ov_by_cat[list_key].get(eid)
                if ov_obj is not None:
                    ov_refs = _ref_tuples(ov_obj)
                    miss_ov = [rt for rt in dedup_refs if not _ref_present_in_set(rt, ov_refs)]
                    overlay_refs_preserved += len(dedup_refs) - len(miss_ov)
                    if miss_ov:
                        ent_ok = False
                        issues.append(f"PROVENANCE_DROPPED_IN_OVERLAY ({list_key}:{eid}): lost={[ _fmt_tup(x) for x in miss_ov[:4] ]}")
                        for rt in miss_ov:
                            missing_references.append({"stage": "overlay", "category": list_key, "entity_id": eid, "ref": _fmt_tup(rt)})
                else:
                    ent_ok = False
                    issues.append(f"PROVENANCE_ENTITY_MISSING_IN_OVERLAY ({list_key}:{eid})")
                    for rt in dedup_refs:
                        missing_references.append({"stage": "overlay", "category": list_key, "entity_id": eid, "ref": _fmt_tup(rt)})

            # Stage 5: Excel sheet provenance column (STRICT: EVERY handle must appear — NO silent truncation!)
            if excel_provenance_by_sheet is not None and xl_map:
                xl_txt = str(xl_map.get(eid) or "").upper()
                if not xl_txt:
                    ent_ok = False
                    issues.append(f"PROVENANCE_BLANK_IN_EXCEL ({xl_sheet}:{eid})")
                    for rt in dedup_refs:
                        missing_references.append({"stage": f"excel:{xl_sheet}", "category": list_key, "entity_id": eid, "ref": _fmt_tup(rt)})
                else:
                    miss_xl = [rt for rt in dedup_refs if not _ref_present_in_text(rt, xl_txt)]
                    excel_refs_preserved += len(dedup_refs) - len(miss_xl)
                    if miss_xl:
                        ent_ok = False
                        issues.append(
                            f"PROVENANCE_DROPPED_IN_EXCEL ({xl_sheet}:{eid}): lost={len(miss_xl)}/{len(dedup_refs)} ({[ _fmt_tup(x) for x in miss_xl[:4] ]})"
                        )
                        for rt in miss_xl:
                            missing_references.append({"stage": f"excel:{xl_sheet}", "category": list_key, "entity_id": eid, "ref": _fmt_tup(rt)})

            if ent_ok:
                preserved_entities += 1

    stage_losses: Dict[str, int] = {
        "resolved_json": max(0, upstream_refs_total - resolved_refs_preserved),
    }
    if cad_checked:
        stage_losses["cad_table"] = max(0, upstream_refs_total - cad_table_refs_preserved)
    if su_by_id:
        stage_losses["sketchup"] = max(0, upstream_refs_total - sketchup_refs_preserved)
    if overlay_data is not None:
        stage_losses["overlay"] = max(0, upstream_refs_total - overlay_refs_preserved)
    if excel_provenance_by_sheet is not None:
        stage_losses["excel"] = max(0, upstream_refs_total - excel_refs_preserved)

    loss_count = sum(stage_losses.values())
    return {
        "provenance_preservation_pass": len(issues) == 0 and loss_count == 0,
        "entities_with_upstream_evidence": checked_entities,
        "entities_fully_preserved": preserved_entities,
        "upstream_evidence_handles": upstream_refs_total,
        "resolved_handles_preserved": resolved_refs_preserved,
        "cad_table_handles_preserved": cad_table_refs_preserved if cad_checked else None,
        "sketchup_handles_preserved": sketchup_refs_preserved,
        "overlay_handles_preserved": overlay_refs_preserved if overlay_data is not None else None,
        "excel_handles_preserved": excel_refs_preserved if excel_provenance_by_sheet is not None else None,
        "stage_loss_breakdown": stage_losses,
        "provenance_loss_count": loss_count,
        "missing_references": missing_references,
        "issues": issues,
    }


# =============================================================================
# P0.4 — BUILDING TYPOLOGY & FIXTURE PLAUSIBILITY AUDIT
# =============================================================================

BUILDING_TYPOLOGIES = (
    "commercial_office",
    "residential_villa",
    "townhouse",
    "apartment",
    "public_institutional",
    "mixed_use",
    "unknown",
)

# Forbidden (building_typology, fixture_category) pairs -> high-severity anomaly
_TYPOLOGY_FORBIDDEN_FIXTURES = {
    "commercial_office": {"bed", "bathtub", "washing_machine"},
}

# Forbidden (space_function, fixture_category) pairs across ALL buildings -> high-severity anomaly
_FUNCTION_FORBIDDEN_FIXTURES = {
    "office": {"bed", "toilet", "urinal", "shower_or_bathtub", "bathtub", "cooktop", "washing_machine"},
    "wc": {"bed", "sofa_set", "dining_set", "cooktop", "kitchen_counter", "tv_unit", "desk_or_study"},
    "bedroom": {"toilet", "urinal", "cooktop", "kitchen_counter", "kitchen_sink", "elevator"},
    "living_hall": {"bed", "toilet", "urinal", "shower_or_bathtub", "bathtub"},
    "living_room": {"bed", "toilet", "urinal", "shower_or_bathtub", "bathtub"},
    "staircase": {"bed", "toilet", "urinal", "shower_or_bathtub", "cooktop", "sofa_set", "dining_set", "desk_or_study"},
    "vestibule": {"bed", "toilet", "urinal", "shower_or_bathtub", "cooktop", "dining_set"},
    "kitchen": {"bed", "toilet", "urinal", "shower_or_bathtub", "bathtub"},
    "void": {"bed", "toilet", "lavabo", "sanitary_set", "shower_or_bathtub", "cooktop", "kitchen_sink", "kitchen_counter", "sofa_set", "dining_set", "wardrobe_or_cabinet", "tv_unit", "desk_or_study", "washing_machine"},
}

# Soft-review pairs (not automatically impossible, require KTS verification)
_FUNCTION_REVIEW_FIXTURES = {
    "office": {"wardrobe_or_cabinet", "dining_set"},
    "balcony": {"bed", "toilet", "cooktop", "wardrobe_or_cabinet"},
}


def _norm_fixture_cat(fx: Dict[str, Any]) -> str:
    raw = _strip_accents_upper(
        fx.get("fixture_kind")
        or fx.get("fixture_category")
        or fx.get("category")
        or fx.get("kind")
        or fx.get("label")
        or ""
    ).replace("_", " ")
    if any(k in raw for k in ("BED", "GIUONG")):
        return "bed"
    if any(k in raw for k in ("URINAL", "BON TIEU")):
        return "urinal"
    if any(k in raw for k in ("TOILET", "BON CAU", "XI BET")):
        return "toilet"
    if any(k in raw for k in ("LAVABO", "CHAU RUA MAT", "BASIN")):
        return "lavabo"
    if any(k in raw for k in ("SHOWER", "BATHTUB", "BON TAM", "VOI SEN")):
        return "shower_or_bathtub"
    if any(k in raw for k in ("SANITARY", "TBVS")):
        return "sanitary_set"
    if any(k in raw for k in ("COOKTOP", "BEP NAU", "STOVE")):
        return "cooktop"
    if any(k in raw for k in ("KITCHEN COUNTER", "QUAY BEP", "TU BEP")):
        return "kitchen_counter"
    if any(k in raw for k in ("KITCHEN SINK", "CHAU RUA CHEN")):
        return "kitchen_sink"
    if any(k in raw for k in ("SOFA", "GHE TIEP KHACH", "LOUNGE")):
        return "sofa_set"
    if any(k in raw for k in ("DINING", "BAN AN")):
        return "dining_set"
    if any(k in raw for k in ("WARDROBE", "TU AO", "CABINET")):
        return "wardrobe_or_cabinet"
    if any(k in raw for k in ("DESK", "BAN LAM VIEC", "STUDY", "WORKSTATION")):
        return "desk_or_study"
    if any(k in raw for k in ("WASHING", "MAY GIAT")):
        return "washing_machine"
    if any(k in raw for k in ("ELEVATOR", "THANG MAY")):
        return "elevator"
    if any(k in raw for k in ("STAIR", "CAU THANG")):
        return "staircase"
    if any(k in raw for k in ("TV", "TIVI")):
        return "tv_unit"
    return raw.lower().replace(" ", "_") or "unclassified_fixture"


def _norm_space_fn_simple(sp: Dict[str, Any]) -> str:
    raw = _strip_accents_upper(
        sp.get("function_code")
        or sp.get("proposed_function_code")
        or sp.get("proposed_function")
        or sp.get("existing_name")
        or sp.get("name")
        or ""
    ).replace("_", " ")
    if any(k in raw for k in ("VOID", "THONG TANG", "GIENG TROI")):
        return "void"
    if any(k in raw for k in ("WC", "VE SINH", "TOILET", "BATHROOM")):
        return "wc"
    if any(k in raw for k in ("OFFICE", "VAN PHONG")):
        return "office"
    if any(k in raw for k in ("BEDROOM", "PHONG NGU", "P. NGU", "PNC")):
        return "bedroom"
    if any(k in raw for k in ("STAIRCASE", "THANG BO", "CAU THANG")):
        return "staircase"
    if any(k in raw for k in ("VESTIBULE", "PHONG DEM", "P. DEM")):
        return "vestibule"
    if any(k in raw for k in ("BALCONY", "TERRACE", "BAN CONG", "SAN THUONG")):
        return "balcony"
    if any(k in raw for k in ("KITCHEN", "BEP")):
        return "kitchen"
    if any(k in raw for k in ("LOBBY", "SANH", "HALL", "CORRIDOR", "LIVING_HALL")):
        return "living_hall"
    if any(k in raw for k in ("LIVING", "PHONG KHACH", "PK")):
        return "living_room"
    return "unknown"


def infer_building_typology(report: Dict[str, Any], *, explicit_typology: Optional[str] = None) -> str:
    if explicit_typology and str(explicit_typology).strip().lower() in BUILDING_TYPOLOGIES:
        return str(explicit_typology).strip().lower()
    if report.get("building_typology") and str(report["building_typology"]).strip().lower() in BUILDING_TYPOLOGIES:
        return str(report["building_typology"]).strip().lower()

    spaces = report.get("spaces") or []
    blob = _strip_accents_upper(
        " ".join(
            [
                str(report.get("source_drawing_name") or ""),
                str(report.get("floor_label") or ""),
                str(report.get("option_label") or ""),
            ]
            + [
                f"{s.get('existing_name') or ''} {s.get('name') or ''} {s.get('proposed_function') or ''} {s.get('function_code') or ''}"
                for s in spaces
            ]
        )
    )
    office_cnt = sum(1 for s in spaces if _norm_space_fn_simple(s) == "office")
    bed_cnt = sum(1 for s in spaces if _norm_space_fn_simple(s) == "bedroom")
    if ("TOA NHA VAN PHONG" in blob or "COMMERCIAL_OFFICE" in blob or (office_cnt >= 2 and bed_cnt == 0)):
        return "commercial_office"
    if "BIET THU" in blob or "VILLA" in blob:
        return "residential_villa"
    if "NHA PHO" in blob or "TOWNHOUSE" in blob:
        return "townhouse"
    if "CHUNG CU" in blob or "APARTMENT" in blob:
        return "apartment"
    if bed_cnt >= 1 and office_cnt == 0:
        return "residential_villa" if len(spaces) >= 10 else "townhouse"
    return "unknown"


def audit_building_fixture_plausibility(
    report: Dict[str, Any],
    *,
    building_typology: Optional[str] = None,
) -> Dict[str, Any]:
    """
    P0.4: Audit EVERY fixture against `(building_typology, space_function, containment)`.
    Routes high/medium anomalies to `needs_confirmation[]` cleanly — NEVER deletes fixtures
    or silently changes room functions!
    """
    typology = infer_building_typology(report, explicit_typology=building_typology)
    report["building_typology"] = typology
    sp_by_id = {str(s.get("space_id") or s.get("id") or ""): s for s in (report.get("spaces") or [])}
    fixtures = list(report.get("fixtures") or [])

    anomalies: List[Dict[str, Any]] = []
    plausible_count = 0
    for fx in fixtures:
        fid = str(fx.get("fixture_id") or fx.get("id") or "FIX")
        fcat = _norm_fixture_cat(fx)
        sid = fx.get("space_id")
        sp = sp_by_id.get(str(sid)) if sid else None
        sfn = _norm_space_fn_simple(sp) if sp else "outside_all_spaces"

        fx_issues: List[Dict[str, Any]] = []
        if sp is None:
            if fcat not in ("staircase", "elevator", "greenery_or_court"):
                fx_issues.append({
                    "fixture_id": fid,
                    "fixture_category": fcat,
                    "space_id": None,
                    "space_function": "outside_all_spaces",
                    "building_typology": typology,
                    "severity": "high",
                    "rule": "FIXTURE_OUTSIDE_ALL_SPACES",
                    "message": f"Vật dụng {fid} ({fcat}) nằm ngoài mọi ranh phòng hoặc rơi vào lỗ trừ.",
                })
        else:
            if fcat in _TYPOLOGY_FORBIDDEN_FIXTURES.get(typology, set()):
                fx_issues.append({
                    "fixture_id": fid,
                    "fixture_category": fcat,
                    "space_id": sid,
                    "space_function": sfn,
                    "building_typology": typology,
                    "severity": "high",
                    "rule": "TYPOLOGY_FIXTURE_CONFLICT",
                    "message": f"Vật dụng {fid} ({fcat}) bất hợp lý với loại công trình '{typology}' trong {sid} ({sfn}).",
                })
            if fcat in _FUNCTION_FORBIDDEN_FIXTURES.get(sfn, set()):
                fx_issues.append({
                    "fixture_id": fid,
                    "fixture_category": fcat,
                    "space_id": sid,
                    "space_function": sfn,
                    "building_typology": typology,
                    "severity": "high",
                    "rule": "SPACE_FUNCTION_FIXTURE_CONFLICT",
                    "message": f"Vật dụng {fid} ({fcat}) mâu thuẫn công năng phòng {sid} ({sfn}) — cần KTS kiểm tra nhận nhầm block/ranh.",
                })
            elif fcat in _FUNCTION_REVIEW_FIXTURES.get(sfn, set()):
                fx_issues.append({
                    "fixture_id": fid,
                    "fixture_category": fcat,
                    "space_id": sid,
                    "space_function": sfn,
                    "building_typology": typology,
                    "severity": "medium",
                    "rule": "SPACE_FUNCTION_FIXTURE_REVIEW",
                    "message": f"Vật dụng {fid} ({fcat}) trong {sid} ({sfn}) cần xác nhận lại loại nội thất thực tế.",
                })

        if fx_issues:
            fx["plausibility_status"] = "anomaly_high" if any(x["severity"] == "high" for x in fx_issues) else "needs_review"
            fx["needs_confirmation"] = True
            anomalies.extend(fx_issues)
        else:
            fx["plausibility_status"] = "plausible"
            plausible_count += 1

    # Route high-severity anomalies into needs_confirmation[] (idempotent by target_id + rule)
    nc = report.setdefault("needs_confirmation", [])
    existing_keys = {(str(x.get("target_id") or ""), str(x.get("category") or "")) for x in nc}
    for an in anomalies:
        key = (str(an["fixture_id"]), an["rule"].lower())
        if key not in existing_keys:
            existing_keys.add(key)
            nc.append({
                "item_id": f"NC-PLAUS-{len(nc) + 1:03d}",
                "category": an["rule"].lower(),
                "severity": an["severity"],
                "target_id": an["fixture_id"],
                "message": an["message"],
                "source_handles": [],
            })

    high_cnt = sum(1 for a in anomalies if a["severity"] == "high")
    audit = {
        "building_typology": typology,
        "fixtures_checked": len(fixtures),
        "plausible_count": plausible_count,
        "anomaly_count": len(anomalies),
        "high_severity_count": high_cnt,
        "plausibility_pass": high_cnt == 0,
        "anomalies": anomalies,
    }
    report["plausibility_audit"] = audit
    return audit


def evaluate_semantic_regression_snapshot(
    corpus_name: str,
    report: Optional[Dict[str, Any]],
    *,
    building_typology: Optional[str] = None,
    allow_zero_fixtures: bool = False,
    explained_orphan_opening_ids: Optional[Sequence[str]] = None,
    exempt_out_of_space_fixtures: Optional[Sequence[Dict[str, Any]]] = None,
    pending_architect_review_fixtures: Optional[Sequence[Dict[str, Any]]] = None,
    max_unexplained_orphans: int = 0,
    provenance_stage: str = "static_snapshot",
) -> Dict[str, Any]:
    """
    Honest Alpha.13.1-r2 semantic regression status evaluator (NEVER hardcodes PASS!).

    Explicitly separates:
      - `BLOCKED`: snapshot missing / unreadable.
      - `NOT_RUN`: zero spaces with valid polygons, or zero eligible fixtures (unless explicitly allowed).
      - `FAIL`: unexplained orphan openings > `max_unexplained_orphans`, OR any unexempted out-of-space
                fixture, OR any high-severity wrong-room / typology fixture anomaly.
      - `PARTIAL`: zero `FAIL` conditions, and one or more out-of-space fixtures explicitly queued for
                   architect confirmation (`pending_architect_review_fixtures` with ID + source_handle + reason).
      - `PASS`: real polygons + eligible objects verified with zero unexplained orphan openings,
                zero unexempted out-of-space fixtures, zero wrong-room high anomalies, and zero pending review items.
    """
    if report is None:
        return {
            "corpus": corpus_name,
            "provenance_stage": provenance_stage,
            "status": "BLOCKED",
            "reason": "MISSING_SNAPSHOT",
            "spaces_count": 0,
            "spaces_with_polygons": 0,
            "openings_checked": 0,
            "fixtures_checked": 0,
            "orphan_openings": 0,
            "unexplained_orphan_openings": 0,
            "out_of_space_fixtures": 0,
            "unexempted_out_of_space_fixtures": 0,
            "pending_review_fixtures": 0,
            "wrong_room_high_anomalies": 0,
            "plausibility_high_anomalies": 0,
            "out_of_space_fixture_details": [],
            "wrong_room_fixture_anomalies": [],
            "invalid_exemptions": [],
        }

    rep_copy = copy.deepcopy(report)
    spaces = list(rep_copy.get("spaces") or [])
    spaces_with_poly = sum(
        1 for s in spaces
        if len(_norm_ring_xy(s.get("boundary_polygon") or s.get("polygon") or [])) >= 3
    )
    openings = list(rep_copy.get("openings") or [])
    fixtures = list(rep_copy.get("fixtures") or [])

    if spaces_with_poly == 0:
        return {
            "corpus": corpus_name,
            "provenance_stage": provenance_stage,
            "status": "NOT_RUN",
            "reason": "ZERO_POLYGONS_IN_SNAPSHOT",
            "spaces_count": len(spaces),
            "spaces_with_polygons": 0,
            "openings_checked": len(openings),
            "fixtures_checked": len(fixtures),
            "orphan_openings": len(openings),
            "unexplained_orphan_openings": len(openings),
            "out_of_space_fixtures": 0,
            "unexempted_out_of_space_fixtures": 0,
            "pending_review_fixtures": 0,
            "wrong_room_high_anomalies": 0,
            "plausibility_high_anomalies": 0,
            "out_of_space_fixture_details": [],
            "wrong_room_fixture_anomalies": [],
            "invalid_exemptions": [],
        }

    if len(fixtures) == 0 and not allow_zero_fixtures:
        return {
            "corpus": corpus_name,
            "provenance_stage": provenance_stage,
            "status": "NOT_RUN",
            "reason": "ZERO_ELIGIBLE_FIXTURES_FOR_PLAUSIBILITY",
            "spaces_count": len(spaces),
            "spaces_with_polygons": spaces_with_poly,
            "openings_checked": len(openings),
            "fixtures_checked": 0,
            "orphan_openings": 0,
            "unexplained_orphan_openings": 0,
            "out_of_space_fixtures": 0,
            "unexempted_out_of_space_fixtures": 0,
            "pending_review_fixtures": 0,
            "wrong_room_high_anomalies": 0,
            "plausibility_high_anomalies": 0,
            "out_of_space_fixture_details": [],
            "wrong_room_fixture_anomalies": [],
            "invalid_exemptions": [],
        }

    topo = rebuild_spatial_relationships(rep_copy)
    plaus = audit_building_fixture_plausibility(rep_copy, building_typology=building_typology)

    # Validate explicit exemptions & pending-review entries (must provide fixture_id + source_handle + reason)
    invalid_exemptions: List[Dict[str, Any]] = []
    valid_exempt_map: Dict[str, Dict[str, str]] = {}
    for ex in (exempt_out_of_space_fixtures or []):
        if not isinstance(ex, dict):
            invalid_exemptions.append({"entry": str(ex), "error": "NOT_A_DICT"})
            continue
        fid = str(ex.get("fixture_id") or "").strip()
        sh = str(ex.get("source_handle") or "").strip()
        rsn = str(ex.get("reason") or "").strip()
        if not fid or not sh or not rsn:
            invalid_exemptions.append({"entry": ex, "error": "MISSING_FIXTURE_ID_SOURCE_HANDLE_OR_REASON"})
            continue
        valid_exempt_map[fid] = {"source_handle": sh, "reason": rsn}

    valid_pending_map: Dict[str, Dict[str, str]] = {}
    for pr in (pending_architect_review_fixtures or []):
        if not isinstance(pr, dict):
            invalid_exemptions.append({"entry": str(pr), "error": "NOT_A_DICT"})
            continue
        fid = str(pr.get("fixture_id") or "").strip()
        sh = str(pr.get("source_handle") or "").strip()
        rsn = str(pr.get("reason") or "").strip()
        if not fid or not sh or not rsn:
            invalid_exemptions.append({"entry": pr, "error": "MISSING_FIXTURE_ID_SOURCE_HANDLE_OR_REASON"})
            continue
        valid_pending_map[fid] = {"source_handle": sh, "reason": rsn}

    fx_by_id = {str(f.get("fixture_id") or f.get("id") or ""): f for f in (rep_copy.get("fixtures") or [])}
    out_ids = list(topo.get("out_of_space_fixture_ids") or [])
    out_details: List[Dict[str, Any]] = []
    unexempted_out_ids: List[str] = []
    pending_out_ids: List[str] = []
    exempted_out_ids: List[str] = []

    for fid in out_ids:
        fx = fx_by_id.get(str(fid), {})
        prov = fx.get("provenance") or {}
        src_h = str(prov.get("handle") or fx.get("source_handle") or "").strip()
        blk = prov.get("block_name") or fx.get("block_name")
        fcat = _norm_fixture_cat(fx)
        pt = _pt_xy(fx.get("centroid") or fx.get("position"))
        if pt is None and isinstance(fx.get("bounds"), dict):
            bmn = _pt_xy(fx["bounds"].get("min"))
            bmx = _pt_xy(fx["bounds"].get("max"))
            if bmn and bmx:
                pt = (0.5 * (bmn[0] + bmx[0]), 0.5 * (bmn[1] + bmx[1]))
        # Compute nearest space polygon distance for audit transparency
        nearest_sid = None
        nearest_dist = None
        if pt is not None:
            for sp in spaces:
                ring = _norm_ring_xy(sp.get("boundary_polygon") or sp.get("polygon") or [])
                if len(ring) >= 3:
                    d_mm = point_to_ring_dist_2d(pt, ring)
                    if nearest_dist is None or d_mm < nearest_dist:
                        nearest_dist = d_mm
                        nearest_sid = str(sp.get("space_id") or sp.get("id") or "")

        if str(fid) in valid_exempt_map:
            ex_info = valid_exempt_map[str(fid)]
            ex_status = "exempted"
            ex_reason = ex_info["reason"]
            exempted_out_ids.append(str(fid))
        elif str(fid) in valid_pending_map:
            pr_info = valid_pending_map[str(fid)]
            ex_status = "pending_architect_review"
            ex_reason = pr_info["reason"]
            pending_out_ids.append(str(fid))
        else:
            ex_status = "unexempted_fail"
            ex_reason = "No verified exemption or architect review disposition"
            unexempted_out_ids.append(str(fid))

        out_details.append({
            "fixture_id": str(fid),
            "fixture_category": fcat,
            "source_handle": src_h or None,
            "block_name": blk,
            "centroid_xy": [round(pt[0], 1), round(pt[1], 1)] if pt else None,
            "nearest_space_id": nearest_sid,
            "nearest_space_distance_mm": round(nearest_dist, 1) if nearest_dist is not None else None,
            "exemption_status": ex_status,
            "exemption_reason": ex_reason,
        })

    # High-severity wrong-room / typology anomalies INSIDE spaces
    wrong_room_anomalies = []
    for an in (plaus.get("anomalies") or []):
        if an.get("severity") == "high" and an.get("rule") in ("SPACE_FUNCTION_FIXTURE_CONFLICT", "TYPOLOGY_FIXTURE_CONFLICT"):
            fx = fx_by_id.get(str(an.get("fixture_id") or ""), {})
            prov = fx.get("provenance") or {}
            wrong_room_anomalies.append({
                "fixture_id": an.get("fixture_id"),
                "fixture_category": an.get("fixture_category"),
                "space_id": an.get("space_id"),
                "space_function": an.get("space_function"),
                "source_handle": str(prov.get("handle") or fx.get("source_handle") or "").strip() or None,
                "rule": an.get("rule"),
                "message": an.get("message"),
            })

    explained_set = {str(x).strip() for x in (explained_orphan_opening_ids or []) if str(x).strip()}
    orphans_all = list(topo.get("orphan_opening_ids") or [])
    unexplained_orphans = [oid for oid in orphans_all if str(oid).strip() not in explained_set]

    fail_reasons: List[str] = []
    if len(unexplained_orphans) > max_unexplained_orphans:
        fail_reasons.append(f"UNEXPLAINED_ORPHAN_OPENINGS ({len(unexplained_orphans)}/{len(openings)})")
    if unexempted_out_ids:
        fail_reasons.append(f"UNEXEMPTED_OUT_OF_SPACE_FIXTURES ({len(unexempted_out_ids)}/{len(fixtures)}: {', '.join(unexempted_out_ids)})")
    if wrong_room_anomalies:
        fail_reasons.append(f"WRONG_ROOM_FIXTURE_ANOMALIES ({len(wrong_room_anomalies)}: {', '.join(str(a['fixture_id']) for a in wrong_room_anomalies)})")
    if invalid_exemptions:
        fail_reasons.append(f"INVALID_EXEMPTION_ENTRIES ({len(invalid_exemptions)})")

    if fail_reasons:
        status = "FAIL"
        reason = "; ".join(fail_reasons)
    elif pending_out_ids:
        status = "PARTIAL"
        reason = f"OUT_OF_SPACE_FIXTURES_PENDING_ARCHITECT_REVIEW ({len(pending_out_ids)}: {', '.join(pending_out_ids)})"
    else:
        status = "PASS"
        reason = "VERIFIED_TOPOLOGY_AND_PLAUSIBILITY"

    return {
        "corpus": corpus_name,
        "provenance_stage": provenance_stage,
        "status": status,
        "reason": reason,
        "spaces_count": len(spaces),
        "spaces_with_polygons": spaces_with_poly,
        "openings_checked": topo["openings_checked"],
        "openings_relinked": topo["openings_relinked"],
        "fixtures_checked": plaus["fixtures_checked"],
        "fixtures_relinked": topo["fixtures_relinked"],
        "orphan_openings": len(orphans_all),
        "orphan_opening_ids": orphans_all,
        "unexplained_orphan_openings": len(unexplained_orphans),
        "unexplained_orphan_opening_ids": unexplained_orphans,
        "out_of_space_fixtures": len(out_ids),
        "unexempted_out_of_space_fixtures": len(unexempted_out_ids),
        "pending_review_fixtures": len(pending_out_ids),
        "exempted_out_of_space_fixtures": exempted_out_ids,
        "out_of_space_fixture_details": out_details,
        "wrong_room_high_anomalies": len(wrong_room_anomalies),
        "wrong_room_fixture_anomalies": wrong_room_anomalies,
        "invalid_exemptions": invalid_exemptions,
        "building_typology": plaus["building_typology"],
        "plausibility_high_anomalies": plaus["high_severity_count"],
        "plausibility_anomalies_total": plaus["anomaly_count"],
    }
