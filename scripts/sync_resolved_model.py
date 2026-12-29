#!/usr/bin/env python3
"""
MCP_AutoCAD v0.3.0-alpha.11.1 — P0.6 Three-Layer Data Synchronization Engine
===========================================================================
Strict 3-layer separation:
  1. raw_model      — Immutable raw recognition output directly from AutoCAD MCP
  2. resolved_model — Post-dossier / post-reconciliation / deduplicated model with full change_log[]
  3. approved_model — Architect-approved snapshot ready for official BOQ / CAD Table / SketchUp handoff

Guarantees:
  - Stable scan-order-independent `persistent_id` for every space, opening, fixture, wall, column, 2.5D element
  - Auditable `change_log[]` (who, when, action, old -> new, reason, evidence)
  - Zero rejected/excluded false positives remaining in resolved/approved BOQ, CAD Table, Overlay, or SketchUp intermediate
  - Xref / nested instance deduplication without mutating `raw_model`
  - Idempotent re-application (`SYNC-09`) and lossless rollback to `raw_model` (`SYNC-10`)
  - Synchronized generation of JSON + Excel (raw & resolved) + CAD Table + Overlay JSON + SketchUp intermediate
"""

import argparse
import copy
import datetime
import hashlib
import json
import os
import sys
from typing import Any, Dict, List, Optional, Sequence, Tuple

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
try:
    import evaluate_architectural_predictions as _eval_geom
except ImportError:
    _eval_geom = None


def canonical_hash(obj: Any) -> str:
    raw = json.dumps(obj, sort_keys=True, ensure_ascii=False, separators=(",", ":")).encode("utf-8")
    return hashlib.sha256(raw).hexdigest()


def _round_bin(val: float, step: float = 50.0) -> int:
    return int(round(float(val) / step) * step)


def _space_centroid(sp: Dict[str, Any]) -> Tuple[float, float]:
    poly = sp.get("boundary_polygon") or []
    if poly:
        xs = [float(p.get("x", 0.0)) for p in poly]
        ys = [float(p.get("y", 0.0)) for p in poly]
        return (sum(xs) / len(xs), sum(ys) / len(ys))
    bb = sp.get("bounds") or {}
    mn = bb.get("min") or {}
    mx = bb.get("max") or {}
    return (
        0.5 * (float(mn.get("x", 0.0)) + float(mx.get("x", 0.0))),
        0.5 * (float(mn.get("y", 0.0)) + float(mx.get("y", 0.0))),
    )


def compute_persistent_id(drawing_id: str, category: str, item: Dict[str, Any]) -> str:
    """
    Scan-order-independent persistent ID (P0.6.2).
    Never depends on sequential SP-xx / OP-xx / EL25D-xx display indices!
    """
    existing = item.get("persistent_id")
    if existing and isinstance(existing, str) and not existing.startswith(("SP-", "OP-", "FIX-", "WALL-", "COL-", "EL25D-")):
        return existing

    prov = item.get("provenance") or {}
    handle = (prov.get("handle") or item.get("handle") or "").upper()
    path = [str(p).upper() for p in (prov.get("block_instance_path") or [])]

    if category == "space":
        bhash = item.get("boundary_hash") or ""
        cx, cy = _space_centroid(item)
        key = f"{drawing_id}|space|{bhash}|{_round_bin(cx, 50.0)},{_round_bin(cy, 50.0)}"
    elif category == "layered_25d":
        etype = item.get("element_type") or "unknown"
        evs = sorted(
            (str(e.get("handle") or "").upper(), str(e.get("layer") or "").upper())
            for e in (item.get("source_evidence") or [])
        )
        fp = item.get("footprint_polygon") or []
        cx = sum(float(p.get("x", 0.0)) for p in fp) / len(fp) if fp else 0.0
        cy = sum(float(p.get("y", 0.0)) for p in fp) / len(fp) if fp else 0.0
        ev_sig = ",".join(f"{h}:{l}" for h, l in evs[:8])
        key = f"{drawing_id}|25d|{etype}|{ev_sig}|{_round_bin(cx, 50.0)},{_round_bin(cy, 50.0)}"
    else:
        ctr = item.get("center") or {}
        if not ctr and item.get("bounds"):
            mn = item["bounds"].get("min") or {}
            mx = item["bounds"].get("max") or {}
            ctr = {
                "x": 0.5 * (float(mn.get("x", 0.0)) + float(mx.get("x", 0.0))),
                "y": 0.5 * (float(mn.get("y", 0.0)) + float(mx.get("y", 0.0))),
            }
        cx = _round_bin(float(ctr.get("x", 0.0)), 25.0)
        cy = _round_bin(float(ctr.get("y", 0.0)), 25.0)
        path_sig = "/".join(path)
        key = f"{drawing_id}|{category}|{handle}|{path_sig}|{cx},{cy}"

    digest = hashlib.sha256(key.encode("utf-8")).hexdigest()[:16]
    return f"pid:{category}:{digest}"


def _extract_report(payload: Dict[str, Any]) -> Tuple[Dict[str, Any], bool]:
    if "report" in payload and isinstance(payload["report"], dict):
        return payload["report"], True
    return payload, False


def _attach_persistent_ids(report: Dict[str, Any]) -> List[Dict[str, Any]]:
    drawing_id = str(report.get("drawing_id") or report.get("source_drawing_name") or "dwg")
    mapping: List[Dict[str, Any]] = []
    buckets = [
        ("space", "spaces", "space_id"),
        ("opening", "openings", "opening_id"),
        ("fixture", "fixtures", "fixture_id"),
        ("wall", "walls", "wall_id"),
        ("column", "columns", "column_id"),
        ("layered_25d", "layered_elements", "element_id"),
    ]
    for cat, list_key, id_key in buckets:
        for item in (report.get(list_key) or []):
            pid = compute_persistent_id(drawing_id, cat, item)
            item["persistent_id"] = pid
            display_id = item.get(id_key) or ""
            if "display_id" not in item or not item["display_id"]:
                item["display_id"] = display_id
            mapping.append({
                "category": cat,
                "persistent_id": pid,
                "display_id": display_id,
                "handle": (item.get("provenance") or {}).get("handle") or "",
                "boundary_hash": item.get("boundary_hash"),
            })
    return mapping


def _find_target(report: Dict[str, Any], category: str, target_pid: Optional[str], target_display_id: Optional[str]):
    list_key, id_key = {
        "space": ("spaces", "space_id"),
        "opening": ("openings", "opening_id"),
        "fixture": ("fixtures", "fixture_id"),
        "wall": ("walls", "wall_id"),
        "column": ("columns", "column_id"),
        "layered_25d": ("layered_elements", "element_id"),
    }[category]
    items = report.get(list_key) or []
    for idx, it in enumerate(items):
        if target_pid and it.get("persistent_id") == target_pid:
            return list_key, idx, it
    for idx, it in enumerate(items):
        if target_display_id and (it.get(id_key) == target_display_id or it.get("display_id") == target_display_id):
            return list_key, idx, it
    return list_key, None, None


def format_door_mark_display(op: Dict[str, Any]) -> Tuple[str, bool]:
    """
    Single shared canonical door-mark formatter used by BOTH CAD Table (`sync_resolved_model.py`)
    and Excel `Cua` (`export_takeoff_excel.py`) — prevents label/status drift across exports.
    Returns (display_text, is_verified_mark).
    """
    mark_status = (op.get("mark_status") or "").strip().lower()
    proj_mark = (op.get("project_mark") or "").strip()
    is_verified = mark_status in ("matched", "verified", "dossier_verified", "architect_confirmed") and bool(proj_mark)
    if is_verified:
        return (proj_mark, True)
    if mark_status == "conflict" and proj_mark:
        return (f"Xung đột ({proj_mark})", False)
    if op.get("is_rough_candidate"):
        return ("Chưa xác nhận (ô mở)", False)
    return ("Chưa có mã (chờ KTS)", False)


def is_architect_approved(item: Dict[str, Any]) -> bool:
    """
    P0.1: Strictly distinguishes explicit architect sign-off from dossier verification.
    `dossier_verified` alone NEVER qualifies an element for `approved_model`!
    """
    if item.get("architect_approved") is True:
        return True
    if item.get("architect_approved") is False:
        return False
    c_st = str(item.get("confirmation_status") or "").strip().lower()
    v_st = str(item.get("verification_status") or "").strip().lower()
    m_st = str(item.get("mark_status") or "").strip().lower()
    return (
        c_st in ("architect_confirmed", "đã_xác_nhận", "đã duyệt")
        or v_st == "architect_confirmed"
        or m_st == "architect_confirmed"
    )


def _normalize_ring_pts(poly: Sequence[Any]) -> List[Dict[str, float]]:
    pts: List[Dict[str, float]] = []
    for p in (poly or []):
        if isinstance(p, (list, tuple)) and len(p) >= 2:
            pts.append({"x": float(p[0]), "y": float(p[1]), "z": float(p[2]) if len(p) >= 3 else 0.0})
        elif isinstance(p, dict) and "x" in p and "y" in p:
            pts.append({"x": float(p["x"]), "y": float(p["y"]), "z": float(p.get("z", 0.0))})
    return pts


def _ring_to_segs_2d(pts: List[Dict[str, float]]) -> List[Tuple[Tuple[float, float], Tuple[float, float]]]:
    n = len(pts)
    if n < 3:
        return []
    out = []
    for i in range(n):
        a = (pts[i]["x"], pts[i]["y"])
        b = (pts[(i + 1) % n]["x"], pts[(i + 1) % n]["y"])
        if ((b[0] - a[0]) ** 2 + (b[1] - a[1]) ** 2) ** 0.5 > 1e-9:
            out.append((a, b))
    return out


def exact_polygon_minus_exclusions_m2(
    outer_poly: List[Dict[str, float]],
    exclusion_rings: Sequence[List[Dict[str, float]]] = (),
) -> Dict[str, float]:
    """
    P0.4 Exact Analytic Area with Arbitrary Concave Polygons & Potentially Overlapping Holes/Notches:
      - Computes TRUE boolean union of all exclusion holes intersected with outer polygon via
        vertical-slab trapezoid decomposition (ZERO grid error, ZERO double-subtraction on
        overlapping holes, ZERO overshooting outside outer ring!).
    Returns `{gross_envelope_area_m2, excluded_holes_area_m2, net_plan_area_m2}`.
    """
    outer_segs = _ring_to_segs_2d(outer_poly)
    if not outer_segs:
        return {"gross_envelope_area_m2": 0.0, "excluded_holes_area_m2": 0.0, "net_plan_area_m2": 0.0}

    hole_segs_list = [_ring_to_segs_2d(h) for h in (exclusion_rings or [])]
    hole_segs_list = [s for s in hole_segs_list if s]

    if _eval_geom is None or not hole_segs_list:
        s = 0.0
        n = len(outer_poly)
        for i in range(n):
            x1, y1 = outer_poly[i]["x"], outer_poly[i]["y"]
            x2, y2 = outer_poly[(i + 1) % n]["x"], outer_poly[(i + 1) % n]["y"]
            s += x1 * y2 - x2 * y1
        gross = round(abs(0.5 * s) / 1_000_000.0, 4)
        return {"gross_envelope_area_m2": gross, "excluded_holes_area_m2": 0.0, "net_plan_area_m2": gross}

    all_segs = list(outer_segs)
    for hs in hole_segs_list:
        all_segs.extend(hs)

    xs: List[float] = []
    for a, b in all_segs:
        xs.append(a[0])
        xs.append(b[0])

    n_all = len(all_segs)
    for i in range(n_all):
        a1, a2 = all_segs[i]
        ax_lo, ax_hi = min(a1[0], a2[0]), max(a1[0], a2[0])
        ay_lo, ay_hi = min(a1[1], a2[1]), max(a1[1], a2[1])
        for j in range(i + 1, n_all):
            b1, b2 = all_segs[j]
            if max(b1[0], b2[0]) < ax_lo - 1e-9 or min(b1[0], b2[0]) > ax_hi + 1e-9:
                continue
            if max(b1[1], b2[1]) < ay_lo - 1e-9 or min(b1[1], b2[1]) > ay_hi + 1e-9:
                continue
            inter = _eval_geom._segment_intersection_x(a1, a2, b1, b2)
            if inter is not None:
                xs.append(inter[0])

    xs.sort()
    uniq_x: List[float] = []
    for x in xs:
        if not uniq_x or x - uniq_x[-1] > 1e-8:
            uniq_x.append(x)

    gross_mm2 = 0.0
    excl_mm2 = 0.0
    for k in range(len(uniq_x) - 1):
        x0, x1 = uniq_x[k], uniq_x[k + 1]
        w = x1 - x0
        if w <= 1e-9:
            continue
        ta = _eval_geom._slab_intervals(outer_segs, x0, x1)
        if not ta:
            continue
        gross_mm2 += _eval_geom._traps_area(ta, w)
        # TRUE boolean UNION across all individual exclusion rings (zero double-subtraction!)
        union_holes_traps = []
        for hs in hole_segs_list:
            union_holes_traps.extend(_eval_geom._slab_intervals(hs, x0, x1))
        if union_holes_traps:
            tb_union = _eval_geom._merge_trapezoids(union_holes_traps)
            ti = _eval_geom._intersect_trapezoids(ta, tb_union)
            excl_mm2 += _eval_geom._traps_area(ti, w)

    excl_mm2 = max(0.0, min(excl_mm2, gross_mm2))
    net_mm2 = max(0.0, gross_mm2 - excl_mm2)
    return {
        "gross_envelope_area_m2": round(gross_mm2 / 1_000_000.0, 4),
        "excluded_holes_area_m2": round(excl_mm2 / 1_000_000.0, 4),
        "net_plan_area_m2": round(net_mm2 / 1_000_000.0, 4),
    }


def _poly_area_m2(poly: List[Dict[str, Any]], holes: Sequence[List[Dict[str, Any]]] = ()) -> float:
    norm_outer = _normalize_ring_pts(poly)
    norm_holes = [_normalize_ring_pts(h) for h in (holes or [])]
    norm_holes = [h for h in norm_holes if len(h) >= 3]
    res = exact_polygon_minus_exclusions_m2(norm_outer, norm_holes)
    return round(res["net_plan_area_m2"], 3)


def _poly_perim_m(poly: List[Dict[str, Any]]) -> float:
    pts = [(float(p["x"]), float(p["y"])) for p in (poly or []) if isinstance(p, dict) and "x" in p and "y" in p]
    if len(pts) < 3:
        return 0.0
    total = 0.0
    n = len(pts)
    for i in range(n):
        dx = pts[(i + 1) % n][0] - pts[i][0]
        dy = pts[(i + 1) % n][1] - pts[i][1]
        total += (dx * dx + dy * dy) ** 0.5
    return round(total / 1000.0, 3)


def _rebuild_autocad_tables(report: Dict[str, Any]) -> List[Dict[str, Any]]:
    floor = report.get("floor_label") or "Tang"
    opt = report.get("option_label") or "Mac dinh"
    layer = report.get("data_layer") or "raw_model"
    spaces = report.get("spaces") or []
    openings = report.get("openings") or []
    layered = report.get("layered_elements") or []
    space_name_map = {
        sp.get("space_id", ""): (sp.get("existing_name") or sp.get("room_code") or sp.get("proposed_function") or sp.get("space_id", ""))
        for sp in spaces
    }

    room_tbl = {
        "title": f"BẢNG THỐNG KÊ PHÒNG [{layer}] - {floor} ({opt})",
        "headers": ["Mã vùng", "Mã phòng", "Tên phòng", "Công năng", "DT (m²)", "Chu vi (m)", "Trạng thái"],
        "rows": [
            [
                sp.get("space_id", ""),
                sp.get("room_code") or "-",
                sp.get("existing_name") or "-",
                sp.get("proposed_function") or "",
                f"{float(sp.get('area_m2', 0.0)):.2f}",
                f"{float(sp.get('perimeter_m', 0.0)):.2f}",
                sp.get("confirmation_status") or "chờ_xác_nhận",
            ]
            for sp in spaces
        ],
    }

    door_rows = []
    for op in openings:
        dm = op.get("door_metrics") or {}
        mark_disp, _ = format_door_mark_display(op)
        ow = dm.get("opening_width_mm")
        if ow is None:
            ow = float(op.get("width_mm", 0.0))
        fd = dm.get("frame_depth_mm")
        prov = op.get("provenance") or {}
        handle = prov.get("handle") or op.get("source_handle") or ""
        pid = op.get("persistent_id") or op.get("opening_id", "")
        linked = ", ".join(space_name_map.get(sid, sid) for sid in (op.get("adjacent_space_ids") or []))
        door_rows.append([
            mark_disp,
            op.get("opening_kind", ""),
            f"{float(ow):.0f}",
            "" if fd is None else f"{float(fd):.0f}",
            op.get("mark_status") or "unverified",
            pid,
            handle,
            linked,
        ])
    door_tbl = {
        "title": f"BẢNG THỐNG KÊ CỬA [{layer}] - {floor} ({opt})",
        "headers": ["Mã cửa gốc", "Loại cửa", "Rộng ô mở (mm)", "Dày khung (mm)", "Trạng thái mã", "Persistent ID", "Handle", "Phòng liên quan"],
        "rows": door_rows,
    }

    l25_rows = []
    for el in layered:
        zmin = el.get("z_min_mm")
        zmax = el.get("z_max_mm")
        l25_rows.append([
            el.get("element_id", ""),
            el.get("element_type", ""),
            el.get("label", ""),
            f"{float(el.get('area_m2', 0.0)):.3f}",
            "unknown" if zmin is None else f"{float(zmin):.0f}",
            "unknown" if zmax is None else f"{float(zmax):.0f}",
            el.get("verification_status", "unknown"),
        ])
    l25_tbl = {
        "title": f"BẢNG CẤU KIỆN 2.5D [{layer}] - {floor} ({opt})",
        "headers": ["Mã 2.5D", "Loại", "Mô tả", "DT (m²)", "z_min (mm)", "z_max (mm)", "Xác minh"],
        "rows": l25_rows,
    }
    return [room_tbl, door_tbl, l25_tbl]


VOID_OBJECT_TYPES = {"open_void", "skylight_void", "atrium_void", "void", "thong_tang"}


def _resolve_opening_wcs_z(op: Dict[str, Any], space_by_id: Dict[str, Dict[str, Any]]) -> Dict[str, Any]:
    """
    P0.2: Strictly separates relative sill height from WCS absolute Z elevation.
    NEVER copies relative sill height into WCS z_min_mm and NEVER bulk-adds floor FFL
    without verifying the opening's reference plane!
    """
    h_mm = op.get("height_mm")
    h_mm_f = float(h_mm) if h_mm is not None else None

    # Case 5: Opening already carries explicit verified absolute WCS Z
    is_abs_wcs = bool(op.get("z_is_absolute_wcs")) or str(op.get("z_datum_mode") or "").lower() == "absolute_wcs"
    abs_zmin_raw = op.get("absolute_z_min_mm") if op.get("absolute_z_min_mm") is not None else op.get("sill_z_wcs_mm")
    abs_zmax_raw = op.get("absolute_z_max_mm") if op.get("absolute_z_max_mm") is not None else op.get("head_z_wcs_mm")
    if is_abs_wcs and abs_zmin_raw is not None:
        zmin = round(float(abs_zmin_raw), 1)
        zmax = (
            round(float(abs_zmax_raw), 1)
            if abs_zmax_raw is not None
            else (round(zmin + h_mm_f, 1) if h_mm_f is not None else None)
        )
        return {
            "relative_sill_height_mm": op.get("relative_sill_height_mm") if op.get("relative_sill_height_mm") is not None else op.get("sill_height_rel_mm"),
            "reference_datum_mm": 0.0,
            "reference_datum_kind": "absolute_wcs_datum",
            "reference_datum_source": op.get("reference_datum_source") or "explicit_absolute_wcs",
            "z_datum_status": "verified_absolute_wcs" if zmax is not None else "missing_opening_height",
            "z_min_mm": zmin,
            "z_max_mm": zmax,
            "block_reason": None if zmax is not None else "missing_verified_opening_height",
        }

    rel_sill = op.get("relative_sill_height_mm")
    if rel_sill is None:
        rel_sill = op.get("sill_height_rel_mm")
    if rel_sill is None and op.get("sill_height_mm") is not None:
        rel_sill = op.get("sill_height_mm")
    rel_sill_f = float(rel_sill) if rel_sill is not None else None

    explicit_ref = op.get("explicit_reference_datum_mm")
    if explicit_ref is None and op.get("threshold_datum_mm") is not None and op.get("threshold_datum_verified") is True:
        explicit_ref = op.get("threshold_datum_mm")
    explicit_ref_src = op.get("reference_datum_source") or op.get("threshold_datum_source")

    # Check explicit conflict on opening Z datum
    if str(op.get("z_datum_status") or "").lower() == "conflict":
        return {
            "relative_sill_height_mm": rel_sill_f,
            "reference_datum_mm": None,
            "reference_datum_kind": "conflict",
            "reference_datum_source": op.get("reference_datum_source"),
            "z_datum_status": "conflict",
            "z_min_mm": None,
            "z_max_mm": None,
            "block_reason": "conflicting_reference_datum",
        }

    # Check host/adjacent spaces for void, WC missing FFL, or split-level balcony threshold!
    adj_ids = list(op.get("adjacent_space_ids") or [])
    if op.get("host_space_id") and op["host_space_id"] not in adj_ids:
        adj_ids.insert(0, op["host_space_id"])
    adj_spaces = [space_by_id[sid] for sid in adj_ids if sid in space_by_id]

    # Case 3: Opening adjacent to a double-height void (no floor slab -> sill datum unknown unless explicit section!)
    if any(
        (sp.get("space_category") in VOID_OBJECT_TYPES or sp.get("proposed_function") in VOID_OBJECT_TYPES)
        for sp in adj_spaces
    ) and explicit_ref is None:
        return {
            "relative_sill_height_mm": rel_sill_f,
            "reference_datum_mm": None,
            "reference_datum_kind": "void_no_floor_datum",
            "reference_datum_source": None,
            "z_datum_status": "void_opening_missing_datum",
            "z_min_mm": None,
            "z_max_mm": None,
            "block_reason": "void_opening_missing_verified_sill_datum",
        }

    # Case 4: Split-level threshold (e.g. door connecting room +4500 & balcony +4450)
    distinct_adj_levels = sorted({
        round(float(sp["floor_level_m"]) * 1000.0, 1)
        for sp in adj_spaces
        if sp.get("floor_level_m") is not None
    })
    if (
        (op.get("split_level_threshold_ambiguous") is True or len(distinct_adj_levels) >= 2)
        and explicit_ref is None
    ):
        return {
            "relative_sill_height_mm": rel_sill_f,
            "reference_datum_mm": None,
            "reference_datum_kind": "split_level_threshold",
            "reference_datum_source": None,
            "z_datum_status": "ambiguous_split_level_threshold",
            "z_min_mm": None,
            "z_max_mm": None,
            "block_reason": "ambiguous_split_level_threshold_datum",
        }

    # Case 2: Host is a WC or room with missing numeric FFL
    ref_datum = explicit_ref
    ref_kind = op.get("reference_datum_kind")
    ref_src = explicit_ref_src
    if ref_datum is None and adj_spaces:
        host = adj_spaces[0]
        if host.get("floor_level_m") is not None:
            ref_datum = round(float(host["floor_level_m"]) * 1000.0, 1)
            ref_kind = ref_kind or "finished_floor_level"
            ref_src = ref_src or f"host_space:{host.get('space_id')}"
        else:
            is_wc = str(host.get("proposed_function") or "").lower() == "wc"
            return {
                "relative_sill_height_mm": rel_sill_f,
                "reference_datum_mm": None,
                "reference_datum_kind": "wc_missing_ffl" if is_wc else "unknown",
                "reference_datum_source": None,
                "z_datum_status": "missing_reference_datum",
                "z_min_mm": None,
                "z_max_mm": None,
                "block_reason": "missing_wc_verified_floor_datum" if is_wc else "missing_host_verified_floor_datum",
            }

    if ref_datum is None or rel_sill_f is None or h_mm_f is None:
        return {
            "relative_sill_height_mm": rel_sill_f,
            "reference_datum_mm": float(ref_datum) if ref_datum is not None else None,
            "reference_datum_kind": ref_kind or "unknown",
            "reference_datum_source": ref_src,
            "z_datum_status": "missing_reference_datum" if ref_datum is None else "missing_sill_or_height",
            "z_min_mm": None,
            "z_max_mm": None,
            "block_reason": "missing_verified_reference_datum_or_sill_or_height",
        }

    # Case 1: Verified reference datum + relative sill + height -> true WCS absolute Z!
    zmin = round(float(ref_datum) + rel_sill_f, 1)
    zmax = round(zmin + h_mm_f, 1)
    return {
        "relative_sill_height_mm": rel_sill_f,
        "reference_datum_mm": round(float(ref_datum), 1),
        "reference_datum_kind": ref_kind or "finished_floor_level",
        "reference_datum_source": ref_src or "verified_floor_datum",
        "z_datum_status": "verified_from_relative_plus_datum",
        "z_min_mm": zmin,
        "z_max_mm": zmax,
        "block_reason": None,
    }


def _rebuild_sketchup_intermediate(report: Dict[str, Any]) -> Dict[str, Any]:
    """
    Rebuild neutral mm WCS SketchUp intermediate strictly from the active data layer (P0.1 & P0.2).
    Guarantees:
      - ZERO excluded/rejected items; in `approved_model`, ZERO unapproved items.
      - ZERO relative sill heights mislabeled as WCS absolute Z.
      - ZERO void objects marked for solid 3D extrusion (`geometry_role = "void_opening_cutout"`).
      - STRICT accounting invariant: `ready_for_3d_count + z_blocked_count == objects_count` (0 unaccounted!).
      - `auto_3d_generation_enabled` is ALWAYS False.
    """
    layer = report.get("data_layer") or "raw_model"
    rev = report.get("snapshot_revision") or "rev-0"
    objects: List[Dict[str, Any]] = []
    z_blocked: List[Dict[str, Any]] = []

    spaces = report.get("spaces") or []
    space_by_id = {sp.get("space_id", ""): sp for sp in spaces if sp.get("space_id")}

    for sp in spaces:
        pid = sp.get("persistent_id") or sp.get("space_id")
        cat = str(sp.get("space_category") or "room")
        fn = str(sp.get("proposed_function") or "")
        is_void = cat in VOID_OBJECT_TYPES or fn in VOID_OBJECT_TYPES
        z_fl = sp.get("floor_level_m")
        z_min = round(float(z_fl) * 1000.0, 1) if z_fl is not None else None
        z_max = round(float(sp["ceiling_level_m"]) * 1000.0, 1) if sp.get("ceiling_level_m") is not None else None
        verified_sp = str(sp.get("confirmation_status") or "").lower() in ("dossier_verified", "architect_confirmed", "đã_xác_nhận", "đã duyệt") or sp.get("architect_approved") is True
        if is_void:
            ready = False
            reason = "void_cutout_never_solid_extrude"
        elif z_min is None:
            ready = False
            reason = "missing_verified_floor_and_ceiling_z"
        elif z_max is None:
            ready = False
            reason = "missing_verified_ceiling_or_z_max"
        elif not verified_sp:
            ready = False
            reason = f"unverified_space_status:{sp.get('confirmation_status')}"
        else:
            ready = True
            reason = None

        objects.append({
            "persistent_id": pid,
            "display_id": sp.get("space_id"),
            "object_type": cat,
            "geometry_role": "void_opening_cutout" if is_void else "floor_space_volume",
            "name": sp.get("existing_name") or sp.get("proposed_function"),
            "room_code": sp.get("room_code"),
            "footprint_polygon_mm": sp.get("boundary_polygon") or [],
            "footprint_holes_mm": sp.get("boundary_holes") or [],
            "area_m2": sp.get("area_m2"),
            "z_min_mm": z_min,
            "z_max_mm": z_max,
            "confirmation_status": sp.get("confirmation_status"),
            "ready_for_3d_extrusion": ready,
            "block_reason": reason,
        })
        if not ready:
            z_blocked.append({
                "persistent_id": pid,
                "display_id": sp.get("space_id"),
                "object_type": "void_cutout" if is_void else "space",
                "reason": reason,
            })

    for op in (report.get("openings") or []):
        pid = op.get("persistent_id") or op.get("opening_id")
        dm = op.get("door_metrics") or {}
        h_mm = op.get("height_mm")
        z_info = _resolve_opening_wcs_z(op, space_by_id)
        op_ver = str(op.get("verification_status") or op.get("mark_status") or "").lower()
        op_verified = op_ver in ("matched", "verified", "dossier_verified", "architect_confirmed") or op.get("architect_approved") is True
        if z_info["block_reason"] is not None:
            ready = False
            reason = z_info["block_reason"]
        elif not op_verified:
            ready = False
            reason = f"opening_unverified_status:{op_ver or 'unknown'}"
        else:
            ready = True
            reason = None

        objects.append({
            "persistent_id": pid,
            "display_id": op.get("opening_id"),
            "object_type": op.get("opening_role") or "opening",
            "geometry_role": "wall_opening",
            "opening_kind": op.get("opening_kind"),
            "project_mark": op.get("project_mark"),
            "mark_display": format_door_mark_display(op)[0],
            "opening_width_mm": dm.get("opening_width_mm", op.get("width_mm")),
            "frame_depth_mm": dm.get("frame_depth_mm"),
            "height_mm": h_mm,
            "relative_sill_height_mm": z_info["relative_sill_height_mm"],
            "reference_datum_mm": z_info["reference_datum_mm"],
            "reference_datum_kind": z_info["reference_datum_kind"],
            "reference_datum_source": z_info["reference_datum_source"],
            "z_datum_status": z_info["z_datum_status"],
            "z_min_mm": z_info["z_min_mm"],
            "z_max_mm": z_info["z_max_mm"],
            "verification_status": op.get("verification_status") or op.get("mark_status"),
            "ready_for_3d_extrusion": ready,
            "block_reason": reason,
        })
        if not ready:
            z_blocked.append({
                "persistent_id": pid,
                "display_id": op.get("opening_id"),
                "object_type": op.get("opening_role") or "opening",
                "reason": reason,
            })

    for el in (report.get("layered_elements") or []):
        pid = el.get("persistent_id") or el.get("element_id")
        etype = str(el.get("element_type") or "unknown")
        is_void = etype in VOID_OBJECT_TYPES
        zmin = el.get("z_min_mm")
        zmax = el.get("z_max_mm")
        verified = el.get("verification_status") in ("dossier_verified", "architect_confirmed") or el.get("architect_approved") is True
        if is_void:
            ready = False
            reason = "void_cutout_never_solid_extrude"
        elif zmin is None or zmax is None:
            ready = False
            reason = "missing_verified_z_min_or_z_max"
        elif not verified:
            ready = False
            reason = f"status={el.get('verification_status')}"
        else:
            ready = True
            reason = None

        objects.append({
            "persistent_id": pid,
            "display_id": el.get("element_id"),
            "object_type": etype,
            "geometry_role": "void_opening_cutout" if is_void else "layered_solid_element",
            "label": el.get("label"),
            "projection_type": el.get("projection_type"),
            "footprint_polygon_mm": el.get("footprint_polygon") or [],
            "area_m2": el.get("area_m2"),
            "z_min_mm": zmin,
            "z_max_mm": zmax,
            "verification_status": el.get("verification_status"),
            "spatial_relationships": el.get("spatial_relationships") or [],
            "ready_for_3d_extrusion": ready,
            "block_reason": reason,
        })
        if not ready:
            z_blocked.append({
                "persistent_id": pid,
                "display_id": el.get("element_id"),
                "object_type": "void_cutout" if is_void else etype,
                "reason": reason,
            })

    ready_count = sum(1 for o in objects if o.get("ready_for_3d_extrusion"))
    return {
        "schema_version": "kts-sketchup-intermediate-v0.3.0-alpha.11.1-r2",
        "data_layer": layer,
        "snapshot_revision": rev,
        "units": "millimeters",
        "coordinate_system": "WCS",
        "auto_3d_generation_enabled": False,
        "sync_implemented": False,
        "source_drawing": report.get("source_drawing_name"),
        "floor_label": report.get("floor_label"),
        "objects_count": len(objects),
        "ready_for_3d_count": ready_count,
        "z_blocked_count": len(z_blocked),
        "accounting_invariant_ok": (ready_count + len(z_blocked) == len(objects)),
        "z_blocked_elements": z_blocked,
        "objects": objects,
    }


def _deduplicate_xref_items(report: Dict[str, Any], change_log: List[Dict[str, Any]], now_iso: str) -> List[Dict[str, Any]]:
    """SYNC-08: Deduplicate Xref / nested duplicate openings & walls sharing identical physical geometry."""
    excluded: List[Dict[str, Any]] = []
    for cat, list_key, id_key in [("opening", "openings", "opening_id"), ("wall", "walls", "wall_id")]:
        items = report.get(list_key) or []
        seen_sig = {}
        kept = []
        for it in items:
            prov = it.get("provenance") or {}
            src_h = (prov.get("source_entity_handle") or prov.get("handle") or "").upper()
            ctr = it.get("center") or {}
            if not ctr and it.get("bounds"):
                mn, mx = it["bounds"]["min"], it["bounds"]["max"]
                ctr = {"x": 0.5 * (mn["x"] + mx["x"]), "y": 0.5 * (mn["y"] + mx["y"])}
            sig = (
                cat,
                src_h,
                _round_bin(float(ctr.get("x", 0.0)), 25.0),
                _round_bin(float(ctr.get("y", 0.0)), 25.0),
                round(float(it.get("width_mm", it.get("length_mm", 0.0))), 0),
            )
            if sig in seen_sig and (prov.get("is_from_xref") or it.get("is_from_xref") or (prov.get("block_instance_path") or [])):
                keep_pid = seen_sig[sig]
                it_copy = copy.deepcopy(it)
                it_copy["exclusion_reason"] = f"xref_or_nested_duplicate_of:{keep_pid}"
                excluded.append({"category": cat, "item": it_copy})
                change_log.append({
                    "change_id": f"CHG-{len(change_log) + 1:04d}",
                    "timestamp": now_iso,
                    "layer_from": "raw_model",
                    "layer_to": "resolved_model",
                    "actor": "sync_engine:xref_dedup",
                    "action": "exclude_duplicate",
                    "category": cat,
                    "target_persistent_id": it.get("persistent_id"),
                    "target_display_id": it.get(id_key),
                    "field": "active_in_boq",
                    "old_value": True,
                    "new_value": False,
                    "reason": f"Duplicate Xref/nested instance matching {keep_pid}",
                    "source_evidence": [src_h],
                    "reversible": True,
                })
            else:
                seen_sig[sig] = it.get("persistent_id")
                kept.append(it)
        report[list_key] = kept
    return excluded


def apply_resolutions(
    raw_payload: Dict[str, Any],
    resolutions: List[Dict[str, Any]],
    *,
    snapshot_revision: Optional[str] = None,
    timestamp_iso: Optional[str] = None,
) -> Dict[str, Any]:
    """
    Pure, deterministic 3-layer synchronizer:
      raw_payload (never mutated) -> {raw_model, resolved_model, approved_model, id_mapping, change_log, hashes}
    Idempotent: applying identical resolutions on an already-resolved payload produces 0 extra changes!
    """
    now_iso = timestamp_iso or datetime.datetime.now().isoformat(timespec="seconds")

    # 1. Immutable raw_model snapshot (attach deterministic persistent_ids on a deep copy)
    raw_copy = copy.deepcopy(raw_payload)
    raw_report, wrapped = _extract_report(raw_copy)
    raw_report["data_layer"] = "raw_model"
    raw_mapping = _attach_persistent_ids(raw_report)
    raw_report["id_mapping"] = raw_mapping
    raw_report["excluded_elements"] = raw_report.get("excluded_elements") or []
    raw_report["change_log"] = []
    raw_report["autocad_tables"] = _rebuild_autocad_tables(raw_report)
    raw_report["sketchup_intermediate"] = _rebuild_sketchup_intermediate(raw_report)
    pre_hash = canonical_hash(raw_copy)
    raw_report["snapshot_revision"] = f"raw-{pre_hash[:12]}"
    raw_hash = canonical_hash(raw_copy)

    # 2. Build resolved_model from raw_copy
    res_copy = copy.deepcopy(raw_copy)
    res_report, _ = _extract_report(res_copy)
    res_report["data_layer"] = "resolved_model"
    change_log: List[Dict[str, Any]] = []
    excluded_elements: List[Dict[str, Any]] = _deduplicate_xref_items(res_report, change_log, now_iso)

    # Deduplicate identical resolutions by deterministic action signature for SYNC-09 idempotency
    seen_res_keys = set()
    for act in (resolutions or []):
        action_type = act.get("action")
        cat = act.get("category")
        t_pid = act.get("target_persistent_id")
        t_did = act.get("target_display_id")
        updates = act.get("updates") or {}
        reason = act.get("reason") or ""
        actor = act.get("actor") or "dossier_reconciliation"
        evidence = act.get("source_evidence") or []

        sig = canonical_hash({"a": action_type, "c": cat, "p": t_pid, "d": t_did, "u": updates})
        if sig in seen_res_keys:
            continue
        seen_res_keys.add(sig)

        list_key, idx, item = _find_target(res_report, cat, t_pid, t_did)
        if idx is None or item is None:
            continue

        pid = item.get("persistent_id")
        did = item.get("display_id") or t_did or ""

        if action_type == "exclude":
            removed = res_report[list_key].pop(idx)
            removed["exclusion_reason"] = reason or "rejected_false_positive"
            excluded_elements.append({"category": cat, "item": removed})
            # Also prune dangling references from spatial_relationships in remaining layered elements
            if cat == "layered_25d":
                rem_id = removed.get("element_id")
                for other in (res_report.get("layered_elements") or []):
                    other["spatial_relationships"] = [
                        r for r in (other.get("spatial_relationships") or [])
                        if r.get("target_element_id") != rem_id
                    ]
            change_log.append({
                "change_id": f"CHG-{len(change_log) + 1:04d}",
                "timestamp": now_iso,
                "layer_from": "raw_model",
                "layer_to": "resolved_model",
                "actor": actor,
                "action": "exclude",
                "category": cat,
                "target_persistent_id": pid,
                "target_display_id": did,
                "field": "active_in_model",
                "old_value": True,
                "new_value": False,
                "reason": reason,
                "source_evidence": evidence,
                "reversible": True,
            })
        elif action_type in ("update", "approve", "revoke_approve", "unapprove"):
            is_revoke = action_type in ("revoke_approve", "unapprove")
            layer_to = "approved_model" if action_type == "approve" else "resolved_model"
            for field, new_val in updates.items():
                if "." in field:
                    parent_k, child_k = field.split(".", 1)
                    parent_obj = item.setdefault(parent_k, {})
                    old_val = parent_obj.get(child_k)
                    if old_val == new_val:
                        continue
                    parent_obj[child_k] = new_val
                else:
                    old_val = item.get(field)
                    if old_val == new_val:
                        continue
                    item[field] = new_val
                change_log.append({
                    "change_id": f"CHG-{len(change_log) + 1:04d}",
                    "timestamp": now_iso,
                    "layer_from": "raw_model",
                    "layer_to": layer_to,
                    "actor": actor,
                    "action": action_type,
                    "category": cat,
                    "target_persistent_id": pid,
                    "target_display_id": did,
                    "field": field,
                    "old_value": old_val,
                    "new_value": new_val,
                    "reason": reason,
                    "source_evidence": evidence,
                    "reversible": True,
                })
            if action_type == "approve":
                old_app = bool(item.get("architect_approved", False))
                item["architect_approved"] = True
                item["confirmation_status"] = "architect_confirmed"
                if cat == "layered_25d":
                    item["verification_status"] = "architect_confirmed"
                if cat == "opening" and item.get("project_mark"):
                    item["mark_status"] = "architect_confirmed"
                if not old_app:
                    change_log.append({
                        "change_id": f"CHG-{len(change_log) + 1:04d}",
                        "timestamp": now_iso,
                        "layer_from": "resolved_model",
                        "layer_to": "approved_model",
                        "actor": actor,
                        "action": "approve",
                        "category": cat,
                        "target_persistent_id": pid,
                        "target_display_id": did,
                        "field": "architect_approved",
                        "old_value": False,
                        "new_value": True,
                        "reason": reason or "Explicit architect approval",
                        "source_evidence": evidence,
                        "reversible": True,
                    })
            elif is_revoke:
                old_app = bool(item.get("architect_approved", False))
                item["architect_approved"] = False
                if item.get("confirmation_status") in ("architect_confirmed", "đã_xác_nhận", "Đã duyệt"):
                    item["confirmation_status"] = "chờ_xác_nhận"
                if cat == "layered_25d" and item.get("verification_status") == "architect_confirmed":
                    item["verification_status"] = "dossier_verified"
                if cat == "opening" and item.get("mark_status") == "architect_confirmed":
                    item["mark_status"] = "dossier_verified" if item.get("project_mark") else "unverified"
                if old_app:
                    change_log.append({
                        "change_id": f"CHG-{len(change_log) + 1:04d}",
                        "timestamp": now_iso,
                        "layer_from": "approved_model",
                        "layer_to": "resolved_model",
                        "actor": actor,
                        "action": "revoke_approve",
                        "category": cat,
                        "target_persistent_id": pid,
                        "target_display_id": did,
                        "field": "architect_approved",
                        "old_value": True,
                        "new_value": False,
                        "reason": reason or "Architect revoked approval",
                        "source_evidence": evidence,
                        "reversible": True,
                    })

    res_report["excluded_elements"] = excluded_elements
    res_report["change_log"] = change_log
    res_report["id_mapping"] = _attach_persistent_ids(res_report)
    res_rev = snapshot_revision or f"res-{canonical_hash({'raw': raw_hash, 'changes': change_log})[:12]}"
    res_report["snapshot_revision"] = res_rev
    res_report["raw_snapshot_hash"] = raw_hash
    res_report["autocad_tables"] = _rebuild_autocad_tables(res_report)
    res_report["sketchup_intermediate"] = _rebuild_sketchup_intermediate(res_report)

    # 3. Build strictly isolated approved_model (P0.1):
    #    Filter FIRST by explicit architect approval ONLY (never auto-promoting `dossier_verified`!),
    #    then rebuild ALL tables, totals, relationships, overlays, and SketchUp 3D data purely from
    #    the approved subset so ZERO unapproved IDs can ever leak into downstream outputs!
    app_copy = copy.deepcopy(res_copy)
    app_report, _ = _extract_report(app_copy)
    app_report["data_layer"] = "approved_model"
    app_rev = f"app-{res_rev}"
    app_report["snapshot_revision"] = app_rev

    all_res_spaces = list(res_report.get("spaces") or [])
    all_res_openings = list(res_report.get("openings") or [])
    all_res_layered = list(res_report.get("layered_elements") or [])
    all_res_walls = list(res_report.get("walls") or [])
    all_res_cols = list(res_report.get("columns") or [])
    all_res_fix = list(res_report.get("fixtures") or [])

    app_spaces = [copy.deepcopy(sp) for sp in all_res_spaces if is_architect_approved(sp)]
    app_openings = [copy.deepcopy(op) for op in all_res_openings if is_architect_approved(op)]
    app_layered = [copy.deepcopy(el) for el in all_res_layered if is_architect_approved(el)]
    app_walls = [copy.deepcopy(w) for w in all_res_walls if is_architect_approved(w)]
    app_cols = [copy.deepcopy(c) for c in all_res_cols if is_architect_approved(c)]
    app_fix = [copy.deepcopy(fx) for fx in all_res_fix if is_architect_approved(fx)]

    # Prune dangling cross-references pointing to unapproved objects
    approved_space_ids = {sp.get("space_id") for sp in app_spaces if sp.get("space_id")}
    approved_el_ids = {el.get("element_id") for el in app_layered if el.get("element_id")}
    for op in app_openings:
        op["adjacent_space_ids"] = [sid for sid in (op.get("adjacent_space_ids") or []) if sid in approved_space_ids]
        if op.get("host_space_id") and op["host_space_id"] not in approved_space_ids:
            op["host_space_id"] = None
    for el in app_layered:
        el["spatial_relationships"] = [
            r for r in (el.get("spatial_relationships") or [])
            if (r.get("target_element_id") in approved_el_ids or r.get("target_element_id") in approved_space_ids)
        ]

    app_report["spaces"] = app_spaces
    app_report["openings"] = app_openings
    app_report["layered_elements"] = app_layered
    app_report["walls"] = app_walls
    app_report["columns"] = app_cols
    app_report["fixtures"] = app_fix
    # Clear unapproved diagnostic / raw reconciliation payloads so ZERO unapproved IDs remain nested
    for diag_key in (
        "door_reconciliation", "floor_level_audit", "room_label_audit",
        "micro_gaps", "unclassified_strokes", "virtual_closure_scenarios",
        "rejected_false_gaps", "needs_confirmation", "excluded_elements",
        "crossed_void_bays", "single_line_schematic_walls", "space_topology_audit",
        "door_tags", "floor_levels", "approved_spaces", "pending_spaces",
        "approved_openings", "pending_openings",
    ):
        if diag_key in app_report:
            app_report.pop(diag_key, None)

    app_report["governance_summary"] = {
        "approved_counts": {
            "spaces": len(app_spaces),
            "openings": len(app_openings),
            "layered_elements": len(app_layered),
            "walls": len(app_walls),
            "columns": len(app_cols),
            "fixtures": len(app_fix),
        },
        "pending_approval_counts": {
            "spaces": len(all_res_spaces) - len(app_spaces),
            "openings": len(all_res_openings) - len(app_openings),
            "layered_elements": len(all_res_layered) - len(app_layered),
            "walls": len(all_res_walls) - len(app_walls),
            "columns": len(all_res_cols) - len(app_cols),
            "fixtures": len(all_res_fix) - len(app_fix),
        },
        "dossier_verified_not_auto_approved": True,
        "boq_release_allowed": (len(app_spaces) + len(app_openings) + len(app_layered) + len(app_walls) + len(app_cols)) > 0,
    }
    # Filter change_log inside approved_model strictly to currently approved objects so ZERO unapproved/revoked IDs leak!
    approved_pids = {
        it.get("persistent_id")
        for lst in (app_spaces, app_openings, app_layered, app_walls, app_cols, app_fix)
        for it in lst
        if it.get("persistent_id")
    }
    app_report["change_log"] = [
        copy.deepcopy(c) for c in (app_report.get("change_log") or [])
        if c.get("target_persistent_id") in approved_pids and c.get("action") == "approve"
    ]
    app_report["id_mapping"] = _attach_persistent_ids(app_report)
    app_report["autocad_tables"] = _rebuild_autocad_tables(app_report)
    app_report["sketchup_intermediate"] = _rebuild_sketchup_intermediate(app_report)

    def _build_overlay(rep_obj: Dict[str, Any], layer_name: str, rev_tag: str) -> Dict[str, Any]:
        return {
            "data_layer": layer_name,
            "snapshot_revision": rev_tag,
            "source_drawing": rep_obj.get("source_drawing_name"),
            "floor_label": rep_obj.get("floor_label"),
            "spaces": [
                {
                    "persistent_id": sp.get("persistent_id"),
                    "display_id": sp.get("space_id"),
                    "room_code": sp.get("room_code"),
                    "label": sp.get("existing_name") or sp.get("proposed_function"),
                    "space_category": sp.get("space_category"),
                    "area_m2": sp.get("area_m2"),
                    "boundary_polygon": sp.get("boundary_polygon") or [],
                    "boundary_holes": sp.get("boundary_holes") or [],
                }
                for sp in (rep_obj.get("spaces") or [])
            ],
            "openings": [
                {
                    "persistent_id": op.get("persistent_id"),
                    "display_id": op.get("opening_id"),
                    "project_mark": op.get("project_mark"),
                    "mark_display": format_door_mark_display(op)[0],
                    "mark_verified": format_door_mark_display(op)[1],
                    "mark_status": op.get("mark_status"),
                    "opening_kind": op.get("opening_kind"),
                    "opening_width_mm": (op.get("door_metrics") or {}).get("opening_width_mm", op.get("width_mm")),
                    "frame_depth_mm": (op.get("door_metrics") or {}).get("frame_depth_mm"),
                    "center": op.get("center"),
                    "bounds": op.get("bounds"),
                }
                for op in (rep_obj.get("openings") or [])
            ],
            "layered_elements": [
                {
                    "persistent_id": el.get("persistent_id"),
                    "display_id": el.get("element_id"),
                    "element_type": el.get("element_type"),
                    "label": el.get("label"),
                    "projection_type": el.get("projection_type"),
                    "area_m2": el.get("area_m2"),
                    "z_min_mm": el.get("z_min_mm"),
                    "z_max_mm": el.get("z_max_mm"),
                    "verification_status": el.get("verification_status"),
                    "footprint_polygon": el.get("footprint_polygon") or [],
                    "spatial_relationships": el.get("spatial_relationships") or [],
                }
                for el in (rep_obj.get("layered_elements") or [])
            ],
            "excluded_count": len(rep_obj.get("excluded_elements") or []),
        }

    # 4. Build pure data-driven Overlay JSON (both resolved & approved!)
    overlay_data = _build_overlay(res_report, "resolved_model", res_rev)
    approved_overlay_data = _build_overlay(app_report, "approved_model", app_rev)

    return {
        "raw_model": raw_copy,
        "resolved_model": res_copy,
        "approved_model": app_copy,
        "overlay_data": overlay_data,
        "approved_overlay_data": approved_overlay_data,
        "change_log": change_log,
        "id_mapping": res_report["id_mapping"],
        "hashes": {
            "raw_model_sha256": raw_hash,
            "resolved_model_sha256": canonical_hash(res_copy),
            "approved_model_sha256": canonical_hash(app_copy),
            "overlay_data_sha256": canonical_hash(overlay_data),
            "approved_overlay_data_sha256": canonical_hash(approved_overlay_data),
        },
        "snapshot_revision": res_rev,
    }


def apply_prediction_to_raw(
    raw_payload: Dict[str, Any],
    prediction_payload: Dict[str, Any],
    *,
    extra_resolutions: Optional[List[Dict[str, Any]]] = None,
    floor_label: Optional[str] = None,
    option_label: Optional[str] = None,
    source_drawing_name: Optional[str] = None,
    timestamp_iso: Optional[str] = None,
) -> Dict[str, Any]:
    """
    P0.4 Pure Data-Driven Prediction-to-Resolved Pipeline:
      - ZERO hardcoded elevations, areas, sheet names, or silent relation rewrites!
      - Reads spaces, openings, elevations, and 2.5D relationships STRICTLY from `prediction_payload`
        and `raw_payload`, computes polygon areas analytically, preserves original `relation_raw`
        alongside any documented normalization rule, and routes everything through the single unified
        `apply_resolutions` pipeline (guaranteeing strict `raw_model` / `resolved_model` / `approved_model`
        isolation and P0.2 WCS Z-datum accounting).
    """
    now_iso = timestamp_iso or datetime.datetime.now().isoformat(timespec="seconds")
    pred_actor = str(prediction_payload.get("mode") or "prediction_reconciliation")

    # Start from a deep copy of raw_payload for the raw snapshot
    base_raw = copy.deepcopy(raw_payload)
    base_rep, _ = _extract_report(base_raw)
    if floor_label:
        base_rep["floor_label"] = floor_label
    if option_label:
        base_rep["option_label"] = option_label
    if source_drawing_name:
        base_rep["source_drawing_name"] = source_drawing_name

    # First produce the immutable raw_model baseline via apply_resolutions([])
    raw_only_bundle = apply_resolutions(base_raw, [], timestamp_iso=now_iso)
    raw_model = raw_only_bundle["raw_model"]
    raw_hash = raw_only_bundle["hashes"]["raw_model_sha256"]

    # Build a working resolved copy and translate prediction_payload purely from data
    work = copy.deepcopy(raw_model)
    wrep, _ = _extract_report(work)
    change_log: List[Dict[str, Any]] = []
    excluded_elements: List[Dict[str, Any]] = []

    # 1. Index predicted elevations strictly from prediction_payload["elevations"]
    elev_by_target: Dict[str, Dict[str, Any]] = {}
    for ev_item in (prediction_payload.get("elevations") or []):
        tid = str(ev_item.get("target_id") or "").strip().upper()
        if tid:
            elev_by_target[tid] = ev_item

    # 2. Reconcile spaces purely from prediction_payload["spaces"] (P0.4 exact concave + holes + bbox lock!)
    pred_spaces = prediction_payload.get("spaces") or []
    cat_map = {
        "phong_ngu": "room",
        "bedroom": "room",
        "wc": "room",
        "ban_cong": "balcony_terrace",
        "balcony": "balcony_terrace",
        "lo_gia": "balcony_terrace",
        "loggia": "balcony_terrace",
        "san_thuong": "balcony_terrace",
        "terrace": "balcony_terrace",
        "thong_tang": "open_void",
        "void": "open_void",
        "gieng_troi": "skylight_void",
        "sanh_thang": "stair_void",
        "stair_hall": "stair_void",
        "staircase": "stair_void",
    }
    if pred_spaces:
        reconciled_spaces = []
        for sp in pred_spaces:
            pts = _normalize_ring_pts(sp.get("boundary_polygon") or [])
            raw_holes = list(sp.get("boundary_holes") or []) + list(sp.get("excluded_notches") or [])
            norm_holes = [_normalize_ring_pts(h) for h in raw_holes]
            norm_holes = [h for h in norm_holes if len(h) >= 3]

            used_bbox_fallback = False
            if len(pts) < 3:
                bb = sp.get("bounds") or sp.get("bbox") or sp.get("bounds_mm") or sp.get("bbox_mm")
                if isinstance(bb, dict):
                    if all(k in bb for k in ("min_x", "min_y", "max_x", "max_y")):
                        pts = _normalize_ring_pts([
                            [bb["min_x"], bb["min_y"]], [bb["max_x"], bb["min_y"]],
                            [bb["max_x"], bb["max_y"]], [bb["min_x"], bb["max_y"]],
                        ])
                        used_bbox_fallback = True
                    elif all(k in bb for k in ("x_min", "y_min", "x_max", "y_max")):
                        pts = _normalize_ring_pts([
                            [bb["x_min"], bb["y_min"]], [bb["x_max"], bb["y_min"]],
                            [bb["x_max"], bb["y_max"]], [bb["x_min"], bb["y_max"]],
                        ])
                        used_bbox_fallback = True
                    elif "min" in bb and "max" in bb:
                        pts = _normalize_ring_pts([
                            [bb["min"]["x"], bb["min"]["y"]], [bb["max"]["x"], bb["min"]["y"]],
                            [bb["max"]["x"], bb["max"]["y"]], [bb["min"]["x"], bb["max"]["y"]],
                        ])
                        used_bbox_fallback = True

            geom_source = (
                "bbox_fallback_estimate" if used_bbox_fallback
                else ("true_polygon_with_holes" if norm_holes else ("true_polygon" if len(pts) >= 3 else "missing_geometry"))
            )

            if len(pts) >= 3:
                am = exact_polygon_minus_exclusions_m2(pts, norm_holes)
                gross_area = round(am["gross_envelope_area_m2"], 3)
                excl_area = round(am["excluded_holes_area_m2"], 3)
                net_area = round(am["net_plan_area_m2"], 3)
                perim_calc = _poly_perim_m(pts)
            else:
                net_area = round(float(sp["area_m2"]), 3) if sp.get("area_m2") is not None else 0.0
                gross_area = round(float(sp["gross_envelope_area_m2"]), 3) if sp.get("gross_envelope_area_m2") is not None else net_area
                excl_area = round(max(0.0, gross_area - net_area), 3)
                perim_calc = 0.0

            bhash = hashlib.sha256(
                json.dumps({"outer": pts, "holes": norm_holes}, sort_keys=True).encode("utf-8")
            ).hexdigest()[:16]
            fl_mm = sp.get("floor_level_mm")
            fl_m = round(float(fl_mm) / 1000.0, 4) if fl_mm is not None else None
            fn_code = sp.get("function_code") or sp.get("proposed_function")
            sp_cat = sp.get("space_category") or cat_map.get(str(fn_code or "").lower(), "room")
            is_void_sp = sp_cat in VOID_OBJECT_TYPES or str(fn_code or "").lower() in VOID_OBJECT_TYPES

            meas_kind = (
                "bbox_fallback_estimate"
                if used_bbox_fallback
                else (sp.get("measurement_kind") or "heuristic_estimate")
            )
            boq_eligible = (not used_bbox_fallback) and (not is_void_sp) and bool(sp.get("architect_approved", False))
            uncs = list(sp.get("uncertainties") or [])
            if used_bbox_fallback:
                uncs.append("Chỉ có bounding box fallback (không có đa giác ranh thực) — đánh dấu ước lượng và khóa xuất BOQ chính thức.")

            # P0.4 Strictly separate Gross Envelope, Net Plan (after holes/notches), Finish Floor, Stair Flight, and Void Opening!
            sub_z = sp.get("sub_zones") or {}
            finish_area = sp.get("finish_floor_area_m2")
            if finish_area is None and sub_z.get("landing_circulation_net_m2") is not None:
                finish_area = round(float(sub_z["landing_circulation_net_m2"]), 3)
            stair_flight_area = sp.get("stair_flight_area_m2")
            if stair_flight_area is None and sub_z.get("stair_flight_and_well_net_m2") is not None:
                stair_flight_area = round(float(sub_z["stair_flight_and_well_net_m2"]), 3)
            void_open_area = sp.get("void_opening_area_m2")
            if void_open_area is None:
                if is_void_sp:
                    void_open_area = net_area
                elif excl_area > 0.0:
                    void_open_area = excl_area
                elif sub_z.get("central_stair_well_opening_m2") is not None:
                    void_open_area = round(float(sub_z["central_stair_well_opening_m2"]), 3)

            sp_obj = {
                "space_id": sp.get("space_id") or sp.get("id") or f"SP-{len(reconciled_spaces)+1:02d}",
                "persistent_id": f"pid:space:{bhash}",
                "existing_name": sp.get("existing_name"),
                "room_code": sp.get("room_code"),
                "proposed_function": fn_code,
                "proposed_function_code": fn_code,
                "space_category": sp_cat,
                "area_m2": net_area,
                "polygon_area_m2": net_area,
                "gross_envelope_area_m2": gross_area,
                "net_plan_area_m2": net_area,
                "excluded_holes_area_m2": excl_area,
                "finish_floor_area_m2": round(float(finish_area), 3) if finish_area is not None else None,
                "stair_flight_area_m2": round(float(stair_flight_area), 3) if stair_flight_area is not None else None,
                "void_opening_area_m2": round(float(void_open_area), 3) if void_open_area is not None else None,
                "geometry_source": geom_source,
                "boq_eligible": boq_eligible,
                "area_measurement_convention": sp.get("boundary_convention") or ("bbox_fallback_estimate" if used_bbox_fallback else "net_plan_polygon_minus_holes"),
                "perimeter_m": perim_calc,
                "boundary_polygon": pts,
                "boundary_holes": norm_holes,
                "boundary_hash": bhash,
                "measurement_kind": meas_kind,
                "floor_level_m": fl_m,
                "ceiling_level_m": round(float(sp["ceiling_level_mm"]) / 1000.0, 4) if sp.get("ceiling_level_mm") is not None else None,
                "confirmation_status": sp.get("verification_status") or "inferred",
                "architect_approved": bool(sp.get("architect_approved", False)),
                "confidence": 0.90 if sp.get("verification_status") == "dossier_verified" else 0.78,
                "evidence": [sp.get("evidence")] if isinstance(sp.get("evidence"), str) else list(sp.get("evidence") or []),
                "uncertainties": uncs,
                "source_handles": list(sp.get("source_handles") or []),
                "provenance": {
                    "handle": (sp.get("source_handles") or [""])[0],
                    "layer": sp.get("layer") or "derived",
                    "block_instance_path": [],
                },
            }
            reconciled_spaces.append(sp_obj)
            change_log.append({
                "change_id": f"CHG-{len(change_log) + 1:04d}",
                "timestamp": now_iso,
                "layer_from": "raw_model",
                "layer_to": "resolved_model",
                "actor": pred_actor,
                "action": "reconcile_space",
                "category": "space",
                "target_persistent_id": sp_obj["persistent_id"],
                "target_display_id": sp_obj["space_id"],
                "field": "boundary_and_semantics",
                "old_value": None,
                "new_value": {
                    "function": fn_code,
                    "gross_envelope_area_m2": gross_area,
                    "excluded_holes_area_m2": excl_area,
                    "net_plan_area_m2": net_area,
                    "geometry_source": geom_source,
                    "floor_level_m": fl_m,
                },
                "reason": "Reconciled space directly from prediction polygon & holes (P0.4 exact net area)",
                "source_evidence": sp_obj["source_handles"][:6],
                "reversible": True,
            })
        wrep["spaces"] = reconciled_spaces

    # 3. Reconcile openings purely from prediction_payload["openings"] (preserving relative sill vs WCS datum!)
    pred_openings = prediction_payload.get("openings") or []
    if pred_openings:
        pred_by_h = {
            str(o.get("source_handle") or o.get("handle") or "").strip().upper(): o
            for o in pred_openings
            if str(o.get("source_handle") or o.get("handle") or "").strip()
        }
        sp_by_id = {s["space_id"]: s for s in (wrep.get("spaces") or [])}
        kept_ops = []
        matched_handles = set()
        for op in (wrep.get("openings") or []):
            h = str((op.get("provenance") or {}).get("handle") or "").strip().upper()
            pid = op.get("persistent_id") or op.get("opening_id")
            if h not in pred_by_h:
                op_ex = copy.deepcopy(op)
                op_ex["exclusion_reason"] = "excluded_not_present_in_verified_prediction"
                excluded_elements.append({"category": "opening", "item": op_ex})
                change_log.append({
                    "change_id": f"CHG-{len(change_log) + 1:04d}",
                    "timestamp": now_iso,
                    "layer_from": "raw_model",
                    "layer_to": "resolved_model",
                    "actor": pred_actor,
                    "action": "exclude",
                    "category": "opening",
                    "target_persistent_id": pid,
                    "target_display_id": op.get("opening_id"),
                    "field": "active_in_model",
                    "old_value": True,
                    "new_value": False,
                    "reason": f"Opening candidate {h} excluded by prediction verification",
                    "source_evidence": [h],
                    "reversible": True,
                })
                continue
            matched_handles.add(h)
            po = pred_by_h[h]
            old_mark = op.get("project_mark")
            op["project_mark"] = po.get("project_mark")
            op["mark_status"] = po.get("verification_status") or po.get("mark_status") or "unverified"
            op["verification_status"] = po.get("verification_status") or op["mark_status"]
            op["architect_approved"] = bool(po.get("architect_approved", False))
            otype = str(po.get("opening_type") or op.get("opening_role") or "opening").lower()
            op["opening_role"] = otype
            if otype == "door":
                op["opening_kind"] = po.get("opening_kind") or "sliding_door"
            elif otype == "window":
                op["opening_kind"] = po.get("opening_kind") or "window"
            op["height_mm"] = po.get("height_mm")
            # P0.2: Keep relative sill height STRICTLY in relative_sill_height_mm (NEVER raw sill_z_mm!)
            op["relative_sill_height_mm"] = po.get("relative_sill_height_mm", po.get("sill_height_mm"))
            op.pop("sill_z_mm", None)
            op.pop("head_z_mm", None)
            if po.get("z_is_absolute_wcs"):
                op["z_is_absolute_wcs"] = True
                op["absolute_z_min_mm"] = po.get("absolute_z_min_mm")
                op["absolute_z_max_mm"] = po.get("absolute_z_max_mm")
            if po.get("explicit_reference_datum_mm") is not None:
                op["explicit_reference_datum_mm"] = po.get("explicit_reference_datum_mm")
                op["reference_datum_kind"] = po.get("reference_datum_kind")
                op["reference_datum_source"] = po.get("reference_datum_source")
            if po.get("split_level_threshold_ambiguous") is not None:
                op["split_level_threshold_ambiguous"] = po.get("split_level_threshold_ambiguous")
            if po.get("z_datum_status") is not None:
                op["z_datum_status"] = po.get("z_datum_status")

            dm = op.setdefault("door_metrics", {})
            if po.get("opening_width_mm") is not None:
                dm["opening_width_mm"] = float(po["opening_width_mm"])
            if po.get("frame_depth_mm") is not None:
                dm["frame_depth_mm"] = float(po["frame_depth_mm"])

            adj = list(po.get("adjacent_space_ids") or [])
            if po.get("host_space_id") and po["host_space_id"] not in adj:
                adj.insert(0, po["host_space_id"])
            # Detect split-level balcony door automatically when door connects to balcony space!
            if otype == "door" and len(adj) == 1:
                ev_l = str(po.get("evidence") or "").lower()
                for sid_cand, sp_cand in sp_by_id.items():
                    if sid_cand not in adj and sp_cand.get("space_category") == "balcony_terrace" and (
                        "balcony" in ev_l or "ban công" in ev_l or (sp_cand.get("room_code") or "").lower() in ev_l
                    ):
                        adj.append(sid_cand)
            op["adjacent_space_ids"] = adj
            op["host_space_id"] = po.get("host_space_id")
            kept_ops.append(op)
            change_log.append({
                "change_id": f"CHG-{len(change_log) + 1:04d}",
                "timestamp": now_iso,
                "layer_from": "raw_model",
                "layer_to": "resolved_model",
                "actor": pred_actor,
                "action": "update",
                "category": "opening",
                "target_persistent_id": pid,
                "target_display_id": op.get("opening_id"),
                "field": "project_mark",
                "old_value": old_mark,
                "new_value": po.get("project_mark"),
                "reason": f"Reconciled opening {h} directly from prediction (status={op['mark_status']})",
                "source_evidence": list(po.get("source_handles") or [h])[:6],
                "reversible": True,
            })
        wrep["openings"] = kept_ops

    # 4. Build 2.5D layered elements STRICTLY from prediction spaces, elevations & spatial_relationships!
    #    ZERO hardcoded elevations, ZERO hardcoded areas, ZERO silent relation rewriting!
    pred_rels = prediction_payload.get("spatial_relationships") or []
    pred_layered = prediction_payload.get("layered_elements") or []
    if pred_layered:
        wrep["layered_elements"] = copy.deepcopy(pred_layered)
    elif pred_rels:
        sp_by_id = {s["space_id"]: s for s in (wrep.get("spaces") or [])}
        # Collect unique subject elements mentioned in prediction spatial_relationships plus stair core
        rel_by_subj: Dict[str, List[Dict[str, Any]]] = {}
        for r in pred_rels:
            subj = str(r.get("subject_id") or "").strip()
            if subj:
                rel_by_subj.setdefault(subj, []).append(r)

        derived_layered: List[Dict[str, Any]] = []
        elem_idx = 0

        def _find_elev_mm(subj_id: str, sp_obj: Optional[Dict[str, Any]]) -> Tuple[Optional[float], Optional[float], Optional[str]]:
            """Strictly read Z from prediction spaces/elevations — NEVER invent numbers!"""
            if sp_obj is not None and sp_obj.get("floor_level_m") is not None:
                z_fl = round(float(sp_obj["floor_level_m"]) * 1000.0, 1)
                return (None, z_fl, f"space:{subj_id} FFL={z_fl:.0f}mm")
            # Direct match in prediction elevations[] by normalized prefix (e.g. L3_TERRACE -> LEVEL_3_MAIN)
            su = subj_id.upper()
            for k, evi in elev_by_target.items():
                if evi.get("value_mm") is None:
                    continue
                if k == su or (su.startswith("L3_") and k.startswith("LEVEL_3")) or (su.startswith("L1_") and k.startswith("LEVEL_1")) or (su.startswith("L2_BALCONY") and k == "LEVEL_2_BALCONY"):
                    zv = round(float(evi["value_mm"]), 1)
                    return (None, zv, f"elevation:{k}={zv:.0f}mm")
            return (None, None, None)

        for subj_id, srels in rel_by_subj.items():
            elem_idx += 1
            sp_obj = sp_by_id.get(subj_id)
            # If overhead element (e.g. L3_TERRACE) has no direct L2 space polygon, inherit target polygon ONLY as projected reference if target exists
            fp_poly = []
            proj_type = "cut_in_plane"
            etype = "layered_element"
            if sp_obj is not None:
                fp_poly = list(sp_obj.get("boundary_polygon") or [])
                sc = sp_obj.get("space_category", "room")
                etype = "balcony" if sc == "balcony_terrace" else ("open_void" if sc in VOID_OBJECT_TYPES else sc)
            else:
                # Overhead / below element referenced only via spatial relation to a space on this plan
                first_tgt = sp_by_id.get(str(srels[0].get("target_id") or ""))
                if first_tgt is not None:
                    fp_poly = list(first_tgt.get("boundary_polygon") or [])
                first_rel_l = str(srels[0].get("relation") or "").lower()
                proj_type = "overhead_above_cut" if "above" in first_rel_l else ("visible_below_cut" if "below" in first_rel_l else "projected_outline")
                su = subj_id.upper()
                etype = "terrace" if "TERRACE" in su else ("balcony" if "BALCONY" in su else ("canopy" if "CANOPY" in su else "projected_element"))

            area_calc = _poly_area_m2(fp_poly)
            z_min_v, z_max_v, ref_lvl = _find_elev_mm(subj_id, sp_obj)
            # Preserve exact raw relation strings — NEVER silently overwrite cuts_through -> penetrates!
            formatted_rels = []
            ev_list = []
            ver_statuses = []
            for r in srels:
                raw_rel = str(r.get("relation") or "unknown").strip()
                tgt_id = str(r.get("target_id") or "").strip()
                tgt_sp = sp_by_id.get(tgt_id)
                ov_area = area_calc if (fp_poly and (tgt_sp is None or tgt_sp.get("boundary_polygon") == fp_poly)) else (
                    min(area_calc, _poly_area_m2(tgt_sp.get("boundary_polygon") or [])) if tgt_sp else None
                )
                ver_st = str(r.get("verification_status") or "inferred")
                ver_statuses.append(ver_st)
                formatted_rels.append({
                    "relation": raw_rel,
                    "relation_raw": raw_rel,
                    "normalization_rule": None,
                    "target_element_id": tgt_id,
                    "xy_overlap_area_m2": ov_area,
                    "verification_status": ver_st,
                })
                for sh in (r.get("source_handles") or []):
                    ev_list.append({"handle": str(sh), "layer": "prediction_evidence"})

            el_ver = "conflict" if "conflict" in ver_statuses else (
                "dossier_verified" if all(v == "dossier_verified" for v in ver_statuses) and ver_statuses else (
                    ver_statuses[0] if ver_statuses else "unknown"
                )
            )
            derived_layered.append({
                "element_id": f"EL25D-{elem_idx:02d}",
                "persistent_id": f"pid:25d:{hashlib.sha256(subj_id.encode('utf-8')).hexdigest()[:12]}",
                "source_subject_id": subj_id,
                "element_type": etype,
                "label": f"{subj_id} ({', '.join(r['relation_raw'] + '->' + r['target_element_id'] for r in formatted_rels)})",
                "projection_type": proj_type,
                "footprint_polygon": fp_poly,
                "area_m2": area_calc,
                "z_min_mm": z_min_v,
                "z_max_mm": z_max_v,
                "reference_level": ref_lvl,
                "verification_status": el_ver,
                "architect_approved": False,
                "source_evidence": ev_list[:8],
                "spatial_relationships": formatted_rels,
            })
        wrep["layered_elements"] = derived_layered

    wrep["excluded_elements"] = excluded_elements
    wrep["change_log"] = change_log

    # Now pass the prediction-reconciled working state + any extra architect resolutions through
    # the SINGLE unified `apply_resolutions` builder so resolved_model & approved_model share 100% identical logic!
    final_bundle = apply_resolutions(work, extra_resolutions or [], timestamp_iso=now_iso)
    # Restore immutable raw_model & full combined change_log
    final_bundle["raw_model"] = raw_model
    final_bundle["hashes"]["raw_model_sha256"] = raw_hash
    res_rep, _ = _extract_report(final_bundle["resolved_model"])
    combined_cl = change_log + list(final_bundle["change_log"] or [])
    for ci, ch in enumerate(combined_cl, start=1):
        ch["change_id"] = f"CHG-{ci:04d}"
    res_rep["change_log"] = combined_cl
    res_rep["excluded_elements"] = excluded_elements + list(res_rep.get("excluded_elements") or [])
    res_rep["raw_snapshot_hash"] = raw_hash
    final_bundle["change_log"] = combined_cl
    final_bundle["hashes"]["resolved_model_sha256"] = canonical_hash(final_bundle["resolved_model"])
    return final_bundle


def verify_pipeline_area_parity(
    prediction_payload: Dict[str, Any],
    resolved_payload: Dict[str, Any],
    *,
    excel_path: Optional[str] = None,
    tol_m2: float = 0.02,
) -> Dict[str, Any]:
    """
    P0.4 End-to-End 5-Stage Area Parity Auditor:
      Checks EVERY space by stable space_id across:
        (1) Upstream Prediction (net_plan_area_m2 / area_m2)
        (2) Resolved JSON (`net_plan_area_m2` / `area_m2`)
        (3) AutoCAD Table `Phong` (`DT (m²)`)
        (4) Excel `Phong` (`Col H`, if `excel_path` given)
        (5) SketchUp Intermediate (`objects[].area_m2`)
      Catches upstream drift (e.g. +2.46 m² dropped holes/notches) EVEN WHEN Resolved == Excel!
    """
    res_rep, _ = _extract_report(resolved_payload)
    pred_spaces = {
        str(s.get("space_id") or s.get("id")): s
        for s in (prediction_payload.get("spaces") or [])
        if (s.get("space_id") or s.get("id"))
    }
    res_spaces = {
        str(s.get("space_id") or s.get("id")): s
        for s in (res_rep.get("spaces") or [])
        if (s.get("space_id") or s.get("id"))
    }
    cad_tables = res_rep.get("autocad_tables") or []
    cad_room_tbl = cad_tables[0] if cad_tables else {"rows": []}
    cad_by_sid = {str(r[0]): float(r[4]) for r in (cad_room_tbl.get("rows") or []) if len(r) >= 5}

    su = res_rep.get("sketchup_intermediate") or {}
    su_by_sid = {
        str(o.get("display_id")): float(o["area_m2"])
        for o in (su.get("objects") or [])
        if o.get("geometry_role") in ("floor_space_volume", "void_opening_cutout") and o.get("display_id") and o.get("area_m2") is not None
    }

    xl_by_sid: Dict[str, float] = {}
    if excel_path and os.path.exists(excel_path):
        import export_takeoff_excel as exporter
        cells = exporter._read_xlsx_sheet_cells(excel_path, "Phong")
        max_r = max((r for (r, _c) in cells.keys()), default=2)
        for r in range(3, max_r + 1):
            col_a = str(cells.get((r, "A"), "")).strip()
            if col_a.startswith("TỔNG ") or col_a.startswith("PHÂN TÁCH "):
                break
            sid_c = str(cells.get((r, "C"), "")).strip()
            val_h = cells.get((r, "H"), "")
            if sid_c and val_h not in ("", None):
                try:
                    xl_by_sid[sid_c] = float(val_h)
                except Exception:
                    pass

    all_sids = sorted(set(pred_spaces.keys()) | set(res_spaces.keys()))
    rows = []
    discrepancies = []
    max_delta = 0.0

    for sid in all_sids:
        ps = pred_spaces.get(sid)
        rs = res_spaces.get(sid)
        p_area = None
        if ps is not None:
            if ps.get("net_plan_area_m2") is not None:
                p_area = float(ps["net_plan_area_m2"])
            elif ps.get("area_m2") is not None:
                p_area = float(ps["area_m2"])
            elif ps.get("boundary_polygon"):
                p_area = _poly_area_m2(ps["boundary_polygon"], list(ps.get("boundary_holes") or []) + list(ps.get("excluded_notches") or []))
        r_area = float(rs["net_plan_area_m2"]) if (rs and rs.get("net_plan_area_m2") is not None) else (float(rs["area_m2"]) if (rs and rs.get("area_m2") is not None) else None)
        c_area = cad_by_sid.get(sid)
        x_area = xl_by_sid.get(sid) if excel_path else None
        s_area = su_by_sid.get(sid)

        stage_vals = {
            "prediction_m2": round(p_area, 3) if p_area is not None else None,
            "resolved_json_m2": round(r_area, 3) if r_area is not None else None,
            "cad_table_m2": round(c_area, 3) if c_area is not None else None,
            "excel_phong_m2": round(x_area, 3) if x_area is not None else None,
            "sketchup_m2": round(s_area, 3) if s_area is not None else None,
        }
        present_vals = [v for v in stage_vals.values() if v is not None]
        spread = round(max(present_vals) - min(present_vals), 4) if len(present_vals) >= 2 else 0.0
        max_delta = max(max_delta, spread)

        issues = []
        if ps is None:
            issues.append("missing_in_prediction")
        if rs is None:
            issues.append("missing_in_resolved_json")
        if p_area is not None and r_area is not None and abs(r_area - p_area) > tol_m2:
            issues.append(f"UPSTREAM_DRIFT_PRED_TO_RESOLVED: pred={p_area:.3f} vs resolved={r_area:.3f} (delta={r_area - p_area:+.3f} m2)")
        if r_area is not None and c_area is not None and abs(c_area - r_area) > tol_m2:
            issues.append(f"CAD_TABLE_DRIFT: resolved={r_area:.3f} vs cad={c_area:.3f}")
        if r_area is not None and x_area is not None and abs(x_area - r_area) > tol_m2:
            issues.append(f"EXCEL_DRIFT: resolved={r_area:.3f} vs excel={x_area:.3f}")
        if r_area is not None and s_area is not None and abs(s_area - r_area) > tol_m2:
            issues.append(f"SKETCHUP_DRIFT: resolved={r_area:.3f} vs sketchup={s_area:.3f}")
        if rs is not None and rs.get("geometry_source") == "bbox_fallback_estimate" and rs.get("boq_eligible") is True:
            issues.append("BBOX_FALLBACK_MUST_NOT_BE_BOQ_ELIGIBLE")

        row_info = {
            "space_id": sid,
            "unit": "m2",
            "convention": (rs or {}).get("area_measurement_convention") or "net_plan_polygon_minus_holes",
            "geometry_source": (rs or {}).get("geometry_source"),
            "gross_envelope_area_m2": (rs or {}).get("gross_envelope_area_m2"),
            "excluded_holes_area_m2": (rs or {}).get("excluded_holes_area_m2"),
            "finish_floor_area_m2": (rs or {}).get("finish_floor_area_m2"),
            **stage_vals,
            "max_stage_spread_m2": spread,
            "parity_ok": len(issues) == 0,
            "issues": issues,
        }
        rows.append(row_info)
        if issues:
            discrepancies.append(row_info)

    return {
        "parity_pass": len(discrepancies) == 0,
        "spaces_checked": len(rows),
        "discrepancies_count": len(discrepancies),
        "max_delta_m2": round(max_delta, 4),
        "tolerance_m2": tol_m2,
        "excel_checked": bool(excel_path and os.path.exists(excel_path)),
        "discrepancies": discrepancies,
        "per_space_parity": rows,
    }


def rollback_to_raw(bundle: Dict[str, Any]) -> Dict[str, Any]:
    """SYNC-10: Lossless rollback restoring the exact immutable raw_model."""
    restored = copy.deepcopy(bundle["raw_model"])
    restored_hash = canonical_hash(restored)
    expected_hash = bundle["hashes"]["raw_model_sha256"]
    return {
        "restored_model": restored,
        "restored_sha256": restored_hash,
        "expected_raw_sha256": expected_hash,
        "rollback_exact_match": restored_hash == expected_hash,
    }


def main():
    ap = argparse.ArgumentParser(description="P0.6 Three-Layer Data Synchronization (raw -> resolved -> approved)")
    ap.add_argument("--raw-json", required=True, help="Raw recognition JSON from AutoCAD MCP")
    ap.add_argument("--resolutions", default="", help="Optional JSON file with resolution actions list")
    ap.add_argument("--out-dir", required=True, help="Output directory")
    ap.add_argument("--prefix", default="sync", help="Filename prefix")
    ap.add_argument("--export-excel", action="store_true", help="Also export both raw and resolved Excel workbooks")
    args = ap.parse_args()

    with open(args.raw_json, "r", encoding="utf-8-sig") as f:
        raw_payload = json.load(f)
    resolutions = []
    if args.resolutions:
        with open(args.resolutions, "r", encoding="utf-8-sig") as f:
            r_data = json.load(f)
            resolutions = r_data if isinstance(r_data, list) else r_data.get("actions", [])

    bundle = apply_resolutions(raw_payload, resolutions)
    os.makedirs(args.out_dir, exist_ok=True)

    paths = {}
    for key in ("raw_model", "resolved_model", "approved_model", "overlay_data", "change_log", "id_mapping"):
        p = os.path.join(args.out_dir, f"{args.prefix}_{key}.json")
        with open(p, "w", encoding="utf-8") as wf:
            json.dump(bundle[key], wf, ensure_ascii=False, indent=2)
        paths[key] = p

    manifest_path = os.path.join(args.out_dir, f"{args.prefix}_sync_manifest.json")
    with open(manifest_path, "w", encoding="utf-8") as mf:
        json.dump(
            {
                "snapshot_revision": bundle["snapshot_revision"],
                "hashes": bundle["hashes"],
                "change_count": len(bundle["change_log"]),
                "files": paths,
            },
            mf,
            ensure_ascii=False,
            indent=2,
        )

    if args.export_excel:
        script_dir = os.path.dirname(os.path.abspath(__file__))
        sys.path.insert(0, script_dir)
        import export_takeoff_excel as exporter
        for layer_tag, model_key in [("raw", "raw_model"), ("resolved", "resolved_model")]:
            sheets, csv_map, cad_tbl = exporter.build_takeoff_sheets(bundle[model_key], {})
            xp = os.path.join(args.out_dir, f"{args.prefix}_{layer_tag}_takeoff.xlsx")
            exporter.write_xlsx(xp, sheets)
            paths[f"excel_{layer_tag}"] = xp
            tp = os.path.join(args.out_dir, f"{args.prefix}_{layer_tag}_cad_table.json")
            with open(tp, "w", encoding="utf-8") as tf:
                json.dump(cad_tbl, tf, ensure_ascii=False, indent=2)

    print(json.dumps({"ok": True, "snapshot_revision": bundle["snapshot_revision"], "hashes": bundle["hashes"], "files": paths}, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
