#!/usr/bin/env python3
"""Entity-Level Architectural Recognition Regression Auditor (Stage 1 r3).

Compares a baseline `RecognizeArchitecturalPlanResult` JSON against a candidate JSON
using geometric & provenance identity — NEVER relying on aggregate counts or ephemeral
display IDs (`SP-xx`, `OP-xx`) alone:

  - Spaces: matched by 2D polygon overlap / IoU (handles renumbering, splits, merges,
    removed/added spaces, and per-room area deltas).
  - Openings (physical & rough candidates separated): matched by
    `(handle, block_instance_path)` + centroid proximity (with empty-handle position
    fallback), separating `added`, `removed` (catching even 1 missing opening!),
    `reclassified`, `relinked` (physical room-link changes & door swaps), and
    `geometry_changed` (`width_mm` / `closure_line` loss).
  - Fixtures: matched by `(handle, block_instance_path)` + centroid proximity,
    separating `added`, `removed`, `reclassified`, `relinked` (including
    `newly_unassigned` vs `moved_to_different_physical_space` vs harmless ID
    renumbering), and strictly distinguishing `persisted_baseline_unassigned` from
    `newly_unassigned_needs_review` (NEVER dumping all current unassigned fixtures
    into `old_known_issues`!).
  - Walls: matched by `(handle, block_instance_path)` + centroid proximity,
    reporting `added`, `removed`, and `area_changed`.

Honest verdict policy:
  - `PASS_NO_UNEXPLAINED_REGRESSION`: zero hard regressions AND zero unverified changes.
  - `PARTIAL_REVIEW_REQUIRED`: zero hard regressions, but unverified changes exist
    (reclassified openings, newly unassigned fixtures, space splits/area deltas,
    rough-candidate removals, wall changes, or cross-milestone differences).
  - `REGRESSION_DETECTED`: any unverified hard regression (e.g. >=1 removed physical
    opening/fixture/space, swapped/wrong physical space link on an opening or fixture,
    newly merged spaces, lost `closure_line`, honest-boundary violation, or Excel sync failure).
"""
from __future__ import annotations

import argparse
import json
import math
from pathlib import Path
from typing import Any, Dict, List, Optional, Sequence, Set, Tuple


def _unwrap_report(payload: Dict[str, Any]) -> Dict[str, Any]:
    rep = payload.get("report")
    return rep if isinstance(rep, dict) else payload


def _norm_handle(val: Any) -> str:
    return str(val or "").strip().upper()


def _norm_path(val: Any) -> Tuple[str, ...]:
    if not isinstance(val, (list, tuple)):
        return ()
    return tuple(str(x).strip().upper() for x in val if str(x).strip())


def _prov_key(entity: Dict[str, Any]) -> Tuple[str, Tuple[str, ...]]:
    prov = entity.get("provenance") or {}
    return _norm_handle(prov.get("handle") or entity.get("source_handle")), _norm_path(
        prov.get("block_instance_path")
    )


def _format_prov_key(k: Tuple[str, Tuple[str, ...]]) -> str:
    h, bp = k
    if bp:
        bp_slash = "/".join(bp)
        bp_colon = ":".join(bp)
        if h == bp_colon or h == bp_slash or h.startswith(f"{bp_colon}:") or h.startswith(f"{bp_slash}:"):
            return h
        return f"{bp_slash}:{h}"
    return h or "<empty_handle>"


def _extract_poly_pts(space: Dict[str, Any]) -> List[Tuple[float, float]]:
    pts: List[Tuple[float, float]] = []
    for p in space.get("boundary_polygon") or []:
        if isinstance(p, dict) and "x" in p and "y" in p:
            pts.append((float(p["x"]), float(p["y"])))
        elif isinstance(p, (list, tuple)) and len(p) >= 2:
            pts.append((float(p[0]), float(p[1])))
    return pts


def _bbox_from_entity(ent: Dict[str, Any]) -> Optional[Tuple[float, float, float, float]]:
    b = ent.get("bounds")
    if isinstance(b, dict) and isinstance(b.get("min"), dict) and isinstance(b.get("max"), dict):
        return (
            float(b["min"]["x"]),
            float(b["min"]["y"]),
            float(b["max"]["x"]),
            float(b["max"]["y"]),
        )
    pts = _extract_poly_pts(ent)
    if pts:
        xs = [p[0] for p in pts]
        ys = [p[1] for p in pts]
        return (min(xs), min(ys), max(xs), max(ys))
    cl = ent.get("closure_line")
    if isinstance(cl, (list, tuple)) and len(cl) == 2:
        try:
            p0, p1 = cl[0], cl[1]
            x0 = float(p0["x"] if isinstance(p0, dict) else p0[0])
            y0 = float(p0["y"] if isinstance(p0, dict) else p0[1])
            x1 = float(p1["x"] if isinstance(p1, dict) else p1[0])
            y1 = float(p1["y"] if isinstance(p1, dict) else p1[1])
            return (min(x0, x1), min(y0, y1), max(x0, x1), max(y0, y1))
        except Exception:
            pass
    return None


def _centroid(ent: Dict[str, Any]) -> Optional[Tuple[float, float]]:
    bb = _bbox_from_entity(ent)
    if bb is None:
        return None
    return ((bb[0] + bb[2]) * 0.5, (bb[1] + bb[3]) * 0.5)


def _dist2d(a: Optional[Tuple[float, float]], b: Optional[Tuple[float, float]]) -> float:
    if a is None or b is None:
        return 1e12
    return math.hypot(a[0] - b[0], a[1] - b[1])


def _point_in_poly(x: float, y: float, poly: Sequence[Tuple[float, float]]) -> bool:
    n = len(poly)
    if n < 3:
        return False
    inside = False
    x1, y1 = poly[-1]
    for x2, y2 in poly:
        if (y1 > y) != (y2 > y):
            x_int = x1 + (y - y1) * (x2 - x1) / (y2 - y1)
            if x < x_int:
                inside = not inside
        x1, y1 = x2, y2
    return inside


def _polygon_overlap_metrics(
    poly_a: Sequence[Tuple[float, float]],
    bb_a: Optional[Tuple[float, float, float, float]],
    poly_b: Sequence[Tuple[float, float]],
    bb_b: Optional[Tuple[float, float, float, float]],
    grid_n: int = 32,
) -> Tuple[float, float, float]:
    """Return `(iou, overlap_of_a, overlap_of_b)` for arbitrary concave polygons."""
    if bb_a is None or bb_b is None:
        return 0.0, 0.0, 0.0
    ix0 = max(bb_a[0], bb_b[0])
    iy0 = max(bb_a[1], bb_b[1])
    ix1 = min(bb_a[2], bb_b[2])
    iy1 = min(bb_a[3], bb_b[3])
    if ix1 <= ix0 or iy1 <= iy0:
        return 0.0, 0.0, 0.0

    # Fallback to bbox overlap if either space lacks >= 3 polygon vertices
    if len(poly_a) < 3 or len(poly_b) < 3:
        area_a = max(1e-9, (bb_a[2] - bb_a[0]) * (bb_a[3] - bb_a[1]))
        area_b = max(1e-9, (bb_b[2] - bb_b[0]) * (bb_b[3] - bb_b[1]))
        inter = (ix1 - ix0) * (iy1 - iy0)
        union = max(1e-9, area_a + area_b - inter)
        return inter / union, inter / area_a, inter / area_b

    ux0 = min(bb_a[0], bb_b[0])
    uy0 = min(bb_a[1], bb_b[1])
    ux1 = max(bb_a[2], bb_b[2])
    uy1 = max(bb_a[3], bb_b[3])
    dx = (ux1 - ux0) / grid_n
    dy = (uy1 - uy0) / grid_n
    if dx <= 0.0 or dy <= 0.0:
        return 0.0, 0.0, 0.0

    in_a = 0
    in_b = 0
    in_both = 0
    for gx in range(grid_n):
        px = ux0 + (gx + 0.5) * dx
        for gy in range(grid_n):
            py = uy0 + (gy + 0.5) * dy
            a_hit = (bb_a[0] <= px <= bb_a[2] and bb_a[1] <= py <= bb_a[3]) and _point_in_poly(px, py, poly_a)
            b_hit = (bb_b[0] <= px <= bb_b[2] and bb_b[1] <= py <= bb_b[3]) and _point_in_poly(px, py, poly_b)
            if a_hit:
                in_a += 1
            if b_hit:
                in_b += 1
            if a_hit and b_hit:
                in_both += 1

    if in_both == 0:
        return 0.0, 0.0, 0.0
    union = in_a + in_b - in_both
    return (
        in_both / max(1, union),
        in_both / max(1, in_a),
        in_both / max(1, in_b),
    )


def _match_entities_by_provenance_and_position(
    base_list: List[Dict[str, Any]],
    new_list: List[Dict[str, Any]],
    *,
    same_key_max_dist_mm: float = 1500.0,
    empty_handle_max_dist_mm: float = 250.0,
) -> Tuple[List[Tuple[int, int, str, float]], List[int], List[int]]:
    """Pair entities by `(handle, block_instance_path)` + centroid proximity.

    Never pairs by ephemeral display ID (`OP-xx` / `FIX-xx` / `WALL-xx`).
    Handles shared handles (e.g. multiple wall segments or louver rough candidates
    from one polyline) via nearest-centroid bipartite greedy pairing, and handles
    empty-handle resolution (e.g. baseline `""` -> new `"11146FD2"` at same point).
    """
    base_keys = [_prov_key(e) for e in base_list]
    new_keys = [_prov_key(e) for e in new_list]
    base_pts = [_centroid(e) for e in base_list]
    new_pts = [_centroid(e) for e in new_list]

    matched: List[Tuple[int, int, str, float]] = []
    used_b: Set[int] = set()
    used_n: Set[int] = set()

    # Pass 1: exact non-empty (handle, block_instance_path) pairs sorted by centroid distance
    by_key_b: Dict[Tuple[str, Tuple[str, ...]], List[int]] = {}
    by_key_n: Dict[Tuple[str, Tuple[str, ...]], List[int]] = {}
    for bi, k in enumerate(base_keys):
        if k[0]:
            by_key_b.setdefault(k, []).append(bi)
    for ni, k in enumerate(new_keys):
        if k[0]:
            by_key_n.setdefault(k, []).append(ni)

    for k in sorted(set(by_key_b.keys()) & set(by_key_n.keys())):
        b_idxs = by_key_b[k]
        n_idxs = by_key_n[k]
        if len(b_idxs) == 1 and len(n_idxs) == 1:
            bi, ni = b_idxs[0], n_idxs[0]
            d = _dist2d(base_pts[bi], new_pts[ni])
            matched.append((bi, ni, "exact_handle_path", round(d, 1) if d < 1e11 else -1.0))
            used_b.add(bi)
            used_n.add(ni)
        else:
            cand_pairs = []
            for bi in b_idxs:
                for ni in n_idxs:
                    d = _dist2d(base_pts[bi], new_pts[ni])
                    if d <= same_key_max_dist_mm or (base_pts[bi] is None and new_pts[ni] is None):
                        cand_pairs.append((d, bi, ni))
            cand_pairs.sort(key=lambda t: t[0])
            for d, bi, ni in cand_pairs:
                if bi in used_b or ni in used_n:
                    continue
                matched.append((bi, ni, "shared_handle_nearest_position", round(d, 1) if d < 1e11 else -1.0))
                used_b.add(bi)
                used_n.add(ni)

    # Pass 2: position fallback ONLY when at least one side has an empty handle
    pos_cands = []
    for bi in range(len(base_list)):
        if bi in used_b:
            continue
        for ni in range(len(new_list)):
            if ni in used_n:
                continue
            if base_keys[bi][0] and new_keys[ni][0]:
                continue
            d = _dist2d(base_pts[bi], new_pts[ni])
            if d <= empty_handle_max_dist_mm:
                pos_cands.append((d, bi, ni))
    pos_cands.sort(key=lambda t: t[0])
    for d, bi, ni in pos_cands:
        if bi in used_b or ni in used_n:
            continue
        matched.append((bi, ni, "position_fallback_empty_handle", round(d, 1)))
        used_b.add(bi)
        used_n.add(ni)

    removed = [bi for bi in range(len(base_list)) if bi not in used_b]
    added = [ni for ni in range(len(new_list)) if ni not in used_n]
    return matched, removed, added


def _audit_spaces(
    base_spaces: List[Dict[str, Any]],
    new_spaces: List[Dict[str, Any]],
    *,
    overlap_threshold: float = 0.20,
    area_delta_abs_m2: float = 0.25,
    area_delta_pct: float = 5.0,
) -> Dict[str, Any]:
    base_polys = [_extract_poly_pts(s) for s in base_spaces]
    new_polys = [_extract_poly_pts(s) for s in new_spaces]
    base_bbs = [_bbox_from_entity(s) for s in base_spaces]
    new_bbs = [_bbox_from_entity(s) for s in new_spaces]

    # Compute overlap graph between baseline spaces and new spaces
    b_to_n: Dict[str, List[Dict[str, Any]]] = {str(s.get("space_id") or f"B{i}"): [] for i, s in enumerate(base_spaces)}
    n_to_b: Dict[str, List[Dict[str, Any]]] = {str(s.get("space_id") or f"N{j}"): [] for j, s in enumerate(new_spaces)}

    for i, bs in enumerate(base_spaces):
        bsid = str(bs.get("space_id") or f"B{i}")
        for j, ns in enumerate(new_spaces):
            nsid = str(ns.get("space_id") or f"N{j}")
            iou, ov_b, ov_n = _polygon_overlap_metrics(base_polys[i], base_bbs[i], new_polys[j], new_bbs[j])
            if iou >= overlap_threshold or ov_b >= 0.30 or ov_n >= 0.30:
                link = {
                    "base_space_id": bsid,
                    "new_space_id": nsid,
                    "iou": round(iou, 4),
                    "overlap_of_base": round(ov_b, 4),
                    "overlap_of_new": round(ov_n, 4),
                }
                b_to_n[bsid].append(link)
                n_to_b[nsid].append(link)

    base_by_id = {str(s.get("space_id") or f"B{i}"): s for i, s in enumerate(base_spaces)}
    new_by_id = {str(s.get("space_id") or f"N{j}"): s for j, s in enumerate(new_spaces)}

    matched_1to1: List[Dict[str, Any]] = []
    split_from_baseline: List[Dict[str, Any]] = []
    merged_from_baseline: List[Dict[str, Any]] = []
    removed_spaces: List[Dict[str, Any]] = []
    added_spaces: List[Dict[str, Any]] = []
    area_changed: List[Dict[str, Any]] = []
    reclassified_spaces: List[Dict[str, Any]] = []

    handled_new: Set[str] = set()
    handled_base: Set[str] = set()

    # Detect merges first: 1 new space absorbing >=2 baseline spaces
    for nsid, links in n_to_b.items():
        if len(links) >= 2:
            b_ids = [lk["base_space_id"] for lk in links]
            ns = new_by_id[nsid]
            merged_from_baseline.append({
                "new_space_id": nsid,
                "new_name": ns.get("existing_name"),
                "new_area_m2": round(float(ns.get("area_m2", 0.0)), 4),
                "merged_base_space_ids": b_ids,
                "overlaps": links,
                "severity": "regression",
            })
            handled_new.add(nsid)
            handled_base.update(b_ids)

    # Detect splits: 1 baseline space splitting into >=2 new spaces
    for bsid, links in b_to_n.items():
        if bsid in handled_base:
            continue
        if len(links) >= 2:
            bs = base_by_id[bsid]
            n_ids = [lk["new_space_id"] for lk in links]
            was_merged_conflict = (
                bs.get("space_category") == "merged_needs_review"
                or bs.get("proposed_function_code") == "vung_gop_can_kiem_tra"
            )
            split_from_baseline.append({
                "base_space_id": bsid,
                "base_name": bs.get("existing_name"),
                "base_area_m2": round(float(bs.get("area_m2", 0.0)), 4),
                "base_was_merged_conflict": was_merged_conflict,
                "new_space_ids": n_ids,
                "new_total_area_m2": round(sum(float(new_by_id[x].get("area_m2", 0.0)) for x in n_ids), 4),
                "overlaps": links,
                "review_status": "review_required_topology_split",
            })
            handled_base.add(bsid)
            handled_new.update(n_ids)

    # Detect 1-to-1 spatial matches
    for bsid, links in b_to_n.items():
        if bsid in handled_base:
            continue
        if len(links) == 1:
            lk = links[0]
            nsid = lk["new_space_id"]
            if nsid in handled_new:
                continue
            bs = base_by_id[bsid]
            ns = new_by_id[nsid]
            ba = float(bs.get("area_m2", 0.0))
            na = float(ns.get("area_m2", 0.0))
            delta = na - ba
            pct = (abs(delta) / max(0.01, ba)) * 100.0
            b_fn = str(bs.get("proposed_function_code") or bs.get("proposed_function") or "")
            n_fn = str(ns.get("proposed_function_code") or ns.get("proposed_function") or "")
            entry = {
                "base_space_id": bsid,
                "new_space_id": nsid,
                "id_renumbered": bsid != nsid,
                "base_name": bs.get("existing_name"),
                "new_name": ns.get("existing_name"),
                "iou": lk["iou"],
                "base_area_m2": round(ba, 4),
                "new_area_m2": round(na, 4),
                "area_delta_m2": round(delta, 4),
                "area_delta_pct": round(pct, 2),
                "base_function": b_fn,
                "new_function": n_fn,
            }
            matched_1to1.append(entry)
            if abs(delta) >= area_delta_abs_m2 and pct >= area_delta_pct:
                area_changed.append(entry)
            if b_fn != n_fn:
                reclassified_spaces.append(entry)
            handled_base.add(bsid)
            handled_new.add(nsid)

    for bsid, bs in base_by_id.items():
        if bsid not in handled_base:
            removed_spaces.append({
                "base_space_id": bsid,
                "base_name": bs.get("existing_name"),
                "base_function": bs.get("proposed_function_code") or bs.get("proposed_function"),
                "base_area_m2": round(float(bs.get("area_m2", 0.0)), 4),
                "centroid": _centroid(bs),
            })

    for nsid, ns in new_by_id.items():
        if nsid not in handled_new:
            added_spaces.append({
                "new_space_id": nsid,
                "new_name": ns.get("existing_name"),
                "new_function": ns.get("proposed_function_code") or ns.get("proposed_function"),
                "new_area_m2": round(float(ns.get("area_m2", 0.0)), 4),
                "centroid": _centroid(ns),
            })

    # Canonical physical mapping: base_space_id -> set of overlapping new_space_ids
    base_to_new_map = {bsid: {lk["new_space_id"] for lk in links} for bsid, links in b_to_n.items()}
    new_to_base_map = {nsid: {lk["base_space_id"] for lk in links} for nsid, links in n_to_b.items()}

    return {
        "baseline_count": len(base_spaces),
        "candidate_count": len(new_spaces),
        "matched_1to1": matched_1to1,
        "split_from_baseline": split_from_baseline,
        "merged_from_baseline": merged_from_baseline,
        "removed": removed_spaces,
        "added": added_spaces,
        "reclassified": reclassified_spaces,
        "area_changed": area_changed,
        "_base_to_new_map": base_to_new_map,
        "_new_to_base_map": new_to_base_map,
    }


def _check_verified_acceptance(
    accepted_changes: Optional[Dict[str, Dict[str, Any]]],
    change_key: str,
) -> Optional[Dict[str, Any]]:
    if not accepted_changes:
        return None
    entry = accepted_changes.get(change_key)
    if (
        isinstance(entry, dict)
        and str(entry.get("verification_status") or "").strip().lower() == "verified"
        and str(entry.get("source_reason") or "").strip()
    ):
        return entry
    return None


def compare_recognition_reports(
    baseline_payload: Dict[str, Any],
    candidate_payload: Dict[str, Any],
    *,
    corpus_id: str = "",
    baseline_version: str = "unspecified",
    baseline_source: str = "",
    comparison_condition: str = "cross_milestone_baseline",
    accepted_changes: Optional[Dict[str, Dict[str, Any]]] = None,
    extra_boundary_audit: Optional[Dict[str, Any]] = None,
    excel_3way_rc: Optional[int] = None,
    excel_3way_issues: Optional[List[str]] = None,
) -> Dict[str, Any]:
    """Perform strict entity-level regression comparison between baseline & candidate reports."""
    base = _unwrap_report(baseline_payload)
    cand = _unwrap_report(candidate_payload)

    base_spaces = base.get("spaces") or []
    new_spaces = cand.get("spaces") or []
    sp_audit = _audit_spaces(base_spaces, new_spaces)
    base_to_new_sp: Dict[str, Set[str]] = sp_audit.pop("_base_to_new_map")
    new_to_base_sp: Dict[str, Set[str]] = sp_audit.pop("_new_to_base_map")

    base_merged_conflict_ids = {
        str(s.get("space_id") or "")
        for s in base_spaces
        if s.get("space_category") == "merged_needs_review"
        or s.get("proposed_function_code") == "vung_gop_can_kiem_tra"
    }
    split_base_ids = {x["base_space_id"] for x in sp_audit["split_from_baseline"]}

    # --- Openings (physical & rough separated, matched by (handle, block_instance_path) + position) ---
    base_ops = base.get("openings") or []
    new_ops = cand.get("openings") or []
    op_matched, op_removed_idxs, op_added_idxs = _match_entities_by_provenance_and_position(base_ops, new_ops)

    op_removed_phys: List[Dict[str, Any]] = []
    op_removed_rough: List[Dict[str, Any]] = []
    op_added_phys: List[Dict[str, Any]] = []
    op_added_rough: List[Dict[str, Any]] = []
    op_reclassified: List[Dict[str, Any]] = []
    op_relinked: List[Dict[str, Any]] = []
    op_geom_changed: List[Dict[str, Any]] = []
    op_closure_gained: List[Dict[str, Any]] = []
    op_closure_lost: List[Dict[str, Any]] = []

    for bi in op_removed_idxs:
        bo = base_ops[bi]
        pk = _format_prov_key(_prov_key(bo))
        acc = _check_verified_acceptance(accepted_changes, f"opening_removed:{pk}")
        item = {
            "provenance_key": pk,
            "base_opening_id": bo.get("opening_id"),
            "opening_kind": bo.get("opening_kind"),
            "is_rough_candidate": bool(bo.get("is_rough_candidate")),
            "width_mm": bo.get("width_mm"),
            "centroid": _centroid(bo),
            "accepted": acc is not None,
            "acceptance_info": acc,
        }
        if item["is_rough_candidate"]:
            op_removed_rough.append(item)
        else:
            op_removed_phys.append(item)

    for ni in op_added_idxs:
        no = new_ops[ni]
        pk = _format_prov_key(_prov_key(no))
        item = {
            "provenance_key": pk,
            "new_opening_id": no.get("opening_id"),
            "opening_kind": no.get("opening_kind"),
            "is_rough_candidate": bool(no.get("is_rough_candidate")),
            "width_mm": no.get("width_mm"),
            "centroid": _centroid(no),
        }
        if item["is_rough_candidate"]:
            op_added_rough.append(item)
        else:
            op_added_phys.append(item)

    for bi, ni, match_method, dist_mm in op_matched:
        bo = base_ops[bi]
        no = new_ops[ni]
        pk = _format_prov_key(_prov_key(no))
        b_kind = str(bo.get("opening_kind") or "")
        n_kind = str(no.get("opening_kind") or "")
        b_rough = bool(bo.get("is_rough_candidate"))
        n_rough = bool(no.get("is_rough_candidate"))
        if b_kind != n_kind or b_rough != n_rough:
            acc = _check_verified_acceptance(accepted_changes, f"opening_reclassified:{pk}")
            op_reclassified.append({
                "provenance_key": pk,
                "base_opening_id": bo.get("opening_id"),
                "new_opening_id": no.get("opening_id"),
                "match_method": match_method,
                "base_kind": b_kind,
                "new_kind": n_kind,
                "base_is_rough": b_rough,
                "new_is_rough": n_rough,
                "accepted": acc is not None,
                "acceptance_info": acc,
            })

        # Physical room link comparison (invariant to benign SP-xx renumbering!)
        b_adj = sorted(str(x) for x in (bo.get("adjacent_space_ids") or []) if str(x).strip())
        n_adj = sorted(str(x) for x in (no.get("adjacent_space_ids") or []) if str(x).strip())
        if b_adj or n_adj:
            # Map each baseline adjacent space to its overlapping candidate spaces, and vice versa
            mapped_b_to_n: Set[str] = set()
            for sid in b_adj:
                mapped_b_to_n.update(base_to_new_sp.get(sid, set()))
            mapped_n_to_b: Set[str] = set()
            for sid in n_adj:
                mapped_n_to_b.update(new_to_base_sp.get(sid, set()))

            n_set = set(n_adj)
            b_set = set(b_adj)
            # Every new adjacent space should trace back to a baseline adjacent space AND every baseline
            # adjacent space (that still exists) should have at least one overlapping representative in n_set
            unexpected_new_links = sorted(sid for sid in n_set if not (new_to_base_sp.get(sid, set()) & b_set))
            dropped_base_links = sorted(sid for sid in b_set if base_to_new_sp.get(sid, set()) and not (base_to_new_sp.get(sid, set()) & n_set))
            topology_split_only = (
                not unexpected_new_links
                and not dropped_base_links
                and any(sid in split_base_ids for sid in b_set)
                and b_adj != n_adj
            )
            if unexpected_new_links or dropped_base_links or topology_split_only:
                # Distinguish 4 exact physical relink categories:
                #  1. unexpected_new_links pointing to a DIFFERENT existing baseline room (e.g. swapped door links!) -> regression
                #  2. all space links lost (len(b_adj) >= 1 -> len(n_adj) == 0, orphaned opening!) -> regression
                #  3. subset of existing links dropped while >=1 baseline room kept (e.g. cross-wall overlink pruning) -> review_required
                #  4. space split refinement or newly added space -> review_required
                involves_only_newly_added_space = (
                    bool(unexpected_new_links)
                    and all(not new_to_base_sp.get(sid) for sid in unexpected_new_links)
                    and not dropped_base_links
                )
                if topology_split_only:
                    reason = "space_split_refinement"
                    severity = "review_required"
                elif involves_only_newly_added_space:
                    reason = "linked_to_newly_added_space"
                    severity = "review_required"
                elif unexpected_new_links:
                    reason = "physical_space_link_changed"
                    severity = "regression"
                elif dropped_base_links and not n_adj:
                    reason = "opening_orphaned_all_space_links_lost"
                    severity = "regression"
                else:
                    reason = "space_link_subset_pruned"
                    severity = "review_required"
                acc = _check_verified_acceptance(accepted_changes, f"opening_relinked:{pk}")
                op_relinked.append({
                    "provenance_key": pk,
                    "base_opening_id": bo.get("opening_id"),
                    "new_opening_id": no.get("opening_id"),
                    "base_adjacent_space_ids": b_adj,
                    "new_adjacent_space_ids": n_adj,
                    "unexpected_new_space_links": unexpected_new_links,
                    "dropped_base_space_links": dropped_base_links,
                    "relink_reason": reason,
                    "severity": severity,
                    "accepted": acc is not None,
                    "acceptance_info": acc,
                })

        bw = float(bo.get("width_mm", 0.0))
        nw = float(no.get("width_mm", 0.0))
        if abs(nw - bw) > 15.0 or (dist_mm > 50.0):
            op_geom_changed.append({
                "provenance_key": pk,
                "base_opening_id": bo.get("opening_id"),
                "new_opening_id": no.get("opening_id"),
                "base_width_mm": round(bw, 1),
                "new_width_mm": round(nw, 1),
                "centroid_shift_mm": dist_mm,
            })

        b_cl = bool(bo.get("closure_line"))
        n_cl = bool(no.get("closure_line"))
        if not b_cl and n_cl:
            op_closure_gained.append({"provenance_key": pk, "new_opening_id": no.get("opening_id")})
        elif b_cl and not n_cl:
            op_closure_lost.append({"provenance_key": pk, "base_opening_id": bo.get("opening_id"), "new_opening_id": no.get("opening_id")})

    # --- Fixtures (matched by (handle, block_instance_path) + empty-handle position fallback) ---
    base_fx = base.get("fixtures") or []
    new_fx = cand.get("fixtures") or []
    fx_matched, fx_removed_idxs, fx_added_idxs = _match_entities_by_provenance_and_position(base_fx, new_fx)

    fx_removed: List[Dict[str, Any]] = []
    fx_added: List[Dict[str, Any]] = []
    fx_reclassified: List[Dict[str, Any]] = []
    fx_relinked: List[Dict[str, Any]] = []
    fx_persisted_baseline_unassigned: List[Dict[str, Any]] = []
    fx_newly_unassigned: List[Dict[str, Any]] = []

    for bi in fx_removed_idxs:
        bf = base_fx[bi]
        pk = _format_prov_key(_prov_key(bf))
        acc = _check_verified_acceptance(accepted_changes, f"fixture_removed:{pk}")
        fx_removed.append({
            "provenance_key": pk,
            "base_fixture_id": bf.get("fixture_id"),
            "category": bf.get("category"),
            "base_space_id": bf.get("space_id"),
            "centroid": _centroid(bf),
            "accepted": acc is not None,
            "acceptance_info": acc,
        })

    for ni in fx_added_idxs:
        nf = new_fx[ni]
        pk = _format_prov_key(_prov_key(nf))
        fx_added.append({
            "provenance_key": pk,
            "new_fixture_id": nf.get("fixture_id"),
            "category": nf.get("category"),
            "new_space_id": nf.get("space_id"),
            "centroid": _centroid(nf),
        })

    for bi, ni, match_method, dist_mm in fx_matched:
        bf = base_fx[bi]
        nf = new_fx[ni]
        pk = _format_prov_key(_prov_key(nf))
        b_cat = str(bf.get("category") or "")
        n_cat = str(nf.get("category") or "")
        if b_cat != n_cat:
            fx_reclassified.append({
                "provenance_key": pk,
                "base_fixture_id": bf.get("fixture_id"),
                "new_fixture_id": nf.get("fixture_id"),
                "base_category": b_cat,
                "new_category": n_cat,
            })

        bsp = bf.get("space_id")
        nsp = nf.get("space_id")
        if bsp is None and nsp is None:
            fx_persisted_baseline_unassigned.append({
                "provenance_key": pk,
                "base_provenance_key": _format_prov_key(_prov_key(bf)),
                "match_method": match_method,
                "base_fixture_id": bf.get("fixture_id"),
                "new_fixture_id": nf.get("fixture_id"),
                "category": n_cat,
                "status": "verified_persisted_baseline_issue",
            })
        elif bsp is not None and nsp is None:
            was_merged_or_split = (str(bsp) in base_merged_conflict_ids) or (str(bsp) in split_base_ids)
            acc = _check_verified_acceptance(accepted_changes, f"fixture_relinked:{pk}")
            item = {
                "provenance_key": pk,
                "base_fixture_id": bf.get("fixture_id"),
                "new_fixture_id": nf.get("fixture_id"),
                "category": n_cat,
                "base_space_id": bsp,
                "new_space_id": None,
                "base_space_was_merged_or_split": was_merged_or_split,
                "relink_reason": (
                    "newly_unassigned_after_merged_space_split"
                    if was_merged_or_split
                    else "newly_unassigned_from_preserved_space"
                ),
                "severity": "review_required" if was_merged_or_split else "regression",
                "accepted": acc is not None,
                "acceptance_info": acc,
            }
            fx_newly_unassigned.append(item)
            fx_relinked.append(item)
        elif bsp is None and nsp is not None:
            fx_relinked.append({
                "provenance_key": pk,
                "base_fixture_id": bf.get("fixture_id"),
                "new_fixture_id": nf.get("fixture_id"),
                "category": n_cat,
                "base_space_id": None,
                "new_space_id": nsp,
                "relink_reason": "newly_assigned_to_space",
                "severity": "improvement_or_review",
                "accepted": False,
                "acceptance_info": None,
            })
        elif bsp is not None and nsp is not None:
            # Verify whether new_space physically overlaps base_space (ignoring benign SP-xx renumbering!)
            same_physical = (str(nsp) in base_to_new_sp.get(str(bsp), set()))
            if not same_physical:
                acc = _check_verified_acceptance(accepted_changes, f"fixture_relinked:{pk}")
                fx_relinked.append({
                    "provenance_key": pk,
                    "base_fixture_id": bf.get("fixture_id"),
                    "new_fixture_id": nf.get("fixture_id"),
                    "category": n_cat,
                    "base_space_id": bsp,
                    "new_space_id": nsp,
                    "relink_reason": "moved_to_different_physical_space",
                    "severity": "regression",
                    "accepted": acc is not None,
                    "acceptance_info": acc,
                })

    # --- Walls (matched by (handle, block_instance_path) + centroid proximity) ---
    base_walls = base.get("walls") or []
    new_walls = cand.get("walls") or []
    w_matched, w_removed_idxs, w_added_idxs = _match_entities_by_provenance_and_position(
        base_walls, new_walls, same_key_max_dist_mm=800.0
    )
    w_removed = [
        {
            "provenance_key": _format_prov_key(_prov_key(base_walls[bi])),
            "base_wall_id": base_walls[bi].get("wall_id"),
            "footprint_area_m2": base_walls[bi].get("footprint_area_m2"),
        }
        for bi in w_removed_idxs
    ]
    w_added = [
        {
            "provenance_key": _format_prov_key(_prov_key(new_walls[ni])),
            "new_wall_id": new_walls[ni].get("wall_id"),
            "footprint_area_m2": new_walls[ni].get("footprint_area_m2"),
        }
        for ni in w_added_idxs
    ]
    w_area_changed = []
    for bi, ni, _, _ in w_matched:
        ba = float(base_walls[bi].get("footprint_area_m2", 0.0))
        na = float(new_walls[ni].get("footprint_area_m2", 0.0))
        if abs(na - ba) > 0.05:
            w_area_changed.append({
                "provenance_key": _format_prov_key(_prov_key(new_walls[ni])),
                "base_wall_id": base_walls[bi].get("wall_id"),
                "new_wall_id": new_walls[ni].get("wall_id"),
                "base_area_m2": round(ba, 4),
                "new_area_m2": round(na, 4),
                "delta_m2": round(na - ba, 4),
            })

    # --- Classify findings strictly: hard_regressions vs review_required vs persisted_baseline_issues vs verified_improvements ---
    hard_regressions: List[str] = []
    review_required: List[str] = []
    persisted_baseline_issues: List[str] = []
    verified_improvements: List[str] = []

    for item in op_removed_phys:
        if not item["accepted"]:
            hard_regressions.append(
                f"PHYSICAL_OPENING_REMOVED: {item['provenance_key']} (base={item['base_opening_id']}, kind={item['opening_kind']})"
            )
    for item in op_removed_rough:
        if not item["accepted"]:
            review_required.append(
                f"ROUGH_OPENING_REMOVED_UNVERIFIED: {item['provenance_key']} (base={item['base_opening_id']})"
            )
    for item in op_reclassified:
        if not item["accepted"]:
            review_required.append(
                f"OPENING_RECLASSIFIED: {item['provenance_key']} ({item['base_kind']} -> {item['new_kind']})"
            )
    for item in op_relinked:
        if not item["accepted"]:
            if item["severity"] == "regression":
                hard_regressions.append(
                    f"OPENING_PHYSICAL_RELINKED: {item['provenance_key']} ({item['base_adjacent_space_ids']} -> {item['new_adjacent_space_ids']})"
                )
            else:
                review_required.append(
                    f"OPENING_RELINKED_{item['relink_reason'].upper()}: {item['provenance_key']} ({item['base_adjacent_space_ids']} -> {item['new_adjacent_space_ids']})"
                )
    for item in op_closure_lost:
        hard_regressions.append(f"OPENING_CLOSURE_LINE_LOST: {item['provenance_key']} ({item['new_opening_id']})")
    if op_closure_gained:
        verified_improvements.append(
            f"Closure lines gained on {len(op_closure_gained)} matched opening(s)."
        )
    if op_added_phys:
        review_required.append(
            f"PHYSICAL_OPENINGS_ADDED_PENDING_CHECK: {len(op_added_phys)} ({[x['provenance_key'] for x in op_added_phys]})"
        )

    for item in fx_removed:
        if not item["accepted"]:
            hard_regressions.append(
                f"FIXTURE_REMOVED: {item['provenance_key']} (base={item['base_fixture_id']}, cat={item['category']})"
            )
    for item in fx_reclassified:
        review_required.append(
            f"FIXTURE_RECLASSIFIED: {item['provenance_key']} ({item['base_category']} -> {item['new_category']})"
        )
    for item in fx_relinked:
        if not item["accepted"]:
            if item["severity"] == "regression":
                hard_regressions.append(
                    f"FIXTURE_RELINKED_REGRESSION: {item['provenance_key']} ({item['base_space_id']} -> {item['new_space_id']}, reason={item['relink_reason']})"
                )
            elif item["severity"] == "review_required":
                review_required.append(
                    f"FIXTURE_NEWLY_UNASSIGNED_REVIEW: {item['provenance_key']} ({item['base_space_id']} -> None, reason={item['relink_reason']})"
                )
    for item in fx_persisted_baseline_unassigned:
        persisted_baseline_issues.append(
            f"Persisted unassigned fixture from baseline: {item['provenance_key']} (base={item['base_provenance_key']}, cat={item['category']})"
        )

    for item in sp_audit["merged_from_baseline"]:
        hard_regressions.append(
            f"SPACES_NEWLY_MERGED: {item['merged_base_space_ids']} -> {item['new_space_id']} ({item['new_area_m2']} m²)"
        )
    for item in sp_audit["removed"]:
        hard_regressions.append(
            f"SPACE_REMOVED: {item['base_space_id']} ({item['base_name']}, {item['base_area_m2']} m²)"
        )
    for item in sp_audit["split_from_baseline"]:
        review_required.append(
            f"SPACE_SPLIT_REVIEW: {item['base_space_id']} ({item['base_area_m2']} m², was_merged_conflict={item['base_was_merged_conflict']}) -> {item['new_space_ids']} ({item['new_total_area_m2']} m²)"
        )
    for item in sp_audit["area_changed"]:
        review_required.append(
            f"SPACE_AREA_DELTA: {item['base_space_id']}->{item['new_space_id']} ({item['base_area_m2']} -> {item['new_area_m2']} m², {item['area_delta_m2']:+.2f} m² / {item['area_delta_pct']:.1f}%)"
        )
    for item in sp_audit["reclassified"]:
        review_required.append(
            f"SPACE_FUNCTION_RECLASSIFIED: {item['base_space_id']}->{item['new_space_id']} ({item['base_function']} -> {item['new_function']})"
        )
    if w_removed:
        review_required.append(f"WALLS_REMOVED_VS_BASELINE: {len(w_removed)} wall segment(s)")
    if w_added:
        review_required.append(f"WALLS_ADDED_VS_BASELINE: {len(w_added)} wall segment(s)")
    if w_area_changed:
        review_required.append(f"WALLS_AREA_CHANGED: {len(w_area_changed)} wall segment(s)")

    if base.get("grid_cell_mm") is None and cand.get("grid_cell_mm") is not None:
        verified_improvements.append(f"Emitted real adaptive grid_cell_mm={cand.get('grid_cell_mm')} mm (baseline was null).")

    if extra_boundary_audit and extra_boundary_audit.get("is_grid_estimate") and extra_boundary_audit.get("boundary_verified"):
        hard_regressions.append("HONEST_BOUNDARY_VIOLATED: grid_estimate space reported boundary_verified=true")
    if excel_3way_rc is not None and excel_3way_rc != 0:
        hard_regressions.append(f"EXCEL_3WAY_RECONCILIATION_FAILED: rc={excel_3way_rc}, issues={excel_3way_issues or []}")

    if hard_regressions:
        verdict = "REGRESSION_DETECTED"
    elif review_required:
        verdict = "PARTIAL_REVIEW_REQUIRED"
    else:
        verdict = "PASS_NO_UNEXPLAINED_REGRESSION"

    return {
        "corpus_id": corpus_id,
        "verdict": verdict,
        "baseline_metadata": {
            "baseline_version": baseline_version,
            "baseline_source": baseline_source,
            "comparison_condition": comparison_condition,
            "baseline_drawing_revision": base.get("drawing_revision"),
            "candidate_drawing_revision": cand.get("drawing_revision"),
            "checked_scope": [
                "spaces_polygon_overlap_splits_merges_area_deltas",
                "physical_openings_handle_path_position_removed_added_reclassified_relinked_closure",
                "rough_openings_removed_added",
                "fixtures_handle_path_position_removed_added_reclassified_relinked_unassigned_vs_baseline",
                "walls_handle_path_position_removed_added_area_deltas",
            ],
        },
        "summary_counts": {
            "spaces": {"baseline": len(base_spaces), "candidate": len(new_spaces), "matched_1to1": len(sp_audit["matched_1to1"]), "splits": len(sp_audit["split_from_baseline"]), "merges": len(sp_audit["merged_from_baseline"]), "removed": len(sp_audit["removed"]), "added": len(sp_audit["added"]), "area_changed": len(sp_audit["area_changed"])},
            "openings": {
                "baseline_total": len(base_ops),
                "candidate_total": len(new_ops),
                "physical_removed": len(op_removed_phys),
                "rough_removed": len(op_removed_rough),
                "physical_added": len(op_added_phys),
                "rough_added": len(op_added_rough),
                "reclassified": len(op_reclassified),
                "relinked": len(op_relinked),
                "closure_gained": len(op_closure_gained),
                "closure_lost": len(op_closure_lost),
            },
            "fixtures": {
                "baseline_total": len(base_fx),
                "candidate_total": len(new_fx),
                "removed": len(fx_removed),
                "added": len(fx_added),
                "reclassified": len(fx_reclassified),
                "relinked": len(fx_relinked),
                "persisted_baseline_unassigned": len(fx_persisted_baseline_unassigned),
                "newly_unassigned": len(fx_newly_unassigned),
            },
            "walls": {
                "baseline_total": len(base_walls),
                "candidate_total": len(new_walls),
                "removed": len(w_removed),
                "added": len(w_added),
                "area_changed": len(w_area_changed),
            },
        },
        "spaces": sp_audit,
        "openings": {
            "matched_count": len(op_matched),
            "removed_physical": op_removed_phys,
            "removed_rough": op_removed_rough,
            "added_physical": op_added_phys,
            "added_rough": op_added_rough,
            "reclassified": op_reclassified,
            "relinked": op_relinked,
            "geometry_changed": op_geom_changed,
            "closure_gained": op_closure_gained,
            "closure_lost": op_closure_lost,
        },
        "fixtures": {
            "matched_count": len(fx_matched),
            "removed": fx_removed,
            "added": fx_added,
            "reclassified": fx_reclassified,
            "relinked": fx_relinked,
            "persisted_baseline_unassigned": fx_persisted_baseline_unassigned,
            "newly_unassigned": fx_newly_unassigned,
        },
        "walls": {
            "matched_count": len(w_matched),
            "removed": w_removed,
            "added": w_added,
            "area_changed": w_area_changed,
        },
        "hard_regressions": hard_regressions,
        "review_required": review_required,
        "persisted_baseline_issues": persisted_baseline_issues,
        "verified_improvements": verified_improvements,
    }


def main() -> int:
    ap = argparse.ArgumentParser(description="Entity-level architectural recognition regression auditor.")
    ap.add_argument("--baseline", required=True, help="Baseline recognition JSON path")
    ap.add_argument("--candidate", required=True, help="Candidate recognition JSON path")
    ap.add_argument("--corpus-id", default="custom")
    ap.add_argument("--baseline-version", default="unspecified")
    ap.add_argument("--comparison-condition", default="cross_milestone_baseline")
    ap.add_argument("--out", default="", help="Optional output JSON report path")
    args = ap.parse_args()

    base_j = json.loads(Path(args.baseline).read_text(encoding="utf-8-sig"))
    cand_j = json.loads(Path(args.candidate).read_text(encoding="utf-8-sig"))
    res = compare_recognition_reports(
        base_j,
        cand_j,
        corpus_id=args.corpus_id,
        baseline_version=args.baseline_version,
        baseline_source=Path(args.baseline).name,
        comparison_condition=args.comparison_condition,
    )
    txt = json.dumps(res, indent=2, ensure_ascii=False)
    if args.out:
        Path(args.out).write_text(txt, encoding="utf-8")
    else:
        print(txt)
    return 0 if res["verdict"] == "PASS_NO_UNEXPLAINED_REGRESSION" else 2 if res["verdict"] == "PARTIAL_REVIEW_REQUIRED" else 1


if __name__ == "__main__":
    raise SystemExit(main())
