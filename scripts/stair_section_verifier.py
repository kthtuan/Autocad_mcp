#!/usr/bin/env python3
"""
MCP_AutoCAD v0.3.0-alpha.13 — P0.3 Generic U/L Staircase & Section-Projection Verifier.

Strictly analytical, zero-hardcode geometry verifier:
  - Reads pure 2D CAD stair geometry (tread segments, optional climb arrows / step numbers,
    optional floor/section datums) and an arbitrary orthographic section cut (cut_line + view_direction).
  - Clusters parallel treads into flights (`FL-01`, `FL-02`, ...), identifies landings (`LD-*`)
    and arrival landings (`AR-01`), determines climb direction strictly from arrows / step numbers
    (returning competing hypotheses + `ambiguous_missing_arrow_or_step_numbers` when absent!).
  - Keeps arrival floor FFL (e.g. +3900 mm) strictly on `AR-01` and marks sloping flights
    `ffl_datum_status = "not_applicable_sloping_flight"` — NEVER flattens arrival datum onto sloped flights!
  - Computes exact signed depth from the cut plane to classify every flight/landing as:
      * `cut_longitudinal` (cut along climb direction -> sawtooth cut)
      * `cut_transverse` (cut perpendicular to climb direction)
      * `visible_in_elevation` (on viewing side behind cut plane, unoccluded)
      * `occluded_behind_flight` (on viewing side, hidden behind a nearer flight)
      * `outside_view_behind_cut` (behind viewer, excluded from section)
  - Generates paired Plan + Orthographic Projection diagnostic PNG strictly OUTSIDE source DWGs,
    marked "DỰ THẢO – CHƯA DUYỆT — CHỜ KTS ĐỐI CHIẾU". Does NOT enable auto section drafting!
"""

from __future__ import annotations

import math
import os
from typing import Any, Dict, List, Optional, Sequence, Tuple

import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt
from matplotlib.patches import FancyArrowPatch, Rectangle


Point2D = Tuple[float, float]
Seg2D = Tuple[Point2D, Point2D]


def _vec(a: Point2D, b: Point2D) -> Point2D:
    return (b[0] - a[0], b[1] - a[1])


def _norm(v: Point2D) -> float:
    return math.hypot(v[0], v[1])


def _unit(v: Point2D) -> Point2D:
    n = _norm(v)
    return (v[0] / n, v[1] / n) if n > 1e-9 else (0.0, 0.0)


def _dot(a: Point2D, b: Point2D) -> float:
    return a[0] * b[0] + a[1] * b[1]


def _seg_mid(s: Seg2D) -> Point2D:
    return (0.5 * (s[0][0] + s[1][0]), 0.5 * (s[0][1] + s[1][1]))


def _seg_angle_mod_pi(s: Seg2D) -> float:
    dx = s[1][0] - s[0][0]
    dy = s[1][1] - s[0][1]
    ang = math.atan2(dy, dx) % math.pi
    return ang


def _angle_diff_mod_pi(a: float, b: float) -> float:
    d = abs(a - b) % math.pi
    return min(d, math.pi - d)


def _cluster_treads_into_runs(tread_segments: Sequence[Seg2D]) -> List[Dict[str, Any]]:
    """
    Cluster parallel tread segments into distinct linear stair runs purely from geometry
    (angle similarity <= 6 deg, tread pitch <= 550 mm, lateral overlap >= 35%).
    """
    items = []
    for idx, s in enumerate(tread_segments):
        L = _norm(_vec(s[0], s[1]))
        if L < 250.0 or L > 4500.0:
            continue
        ang = _seg_angle_mod_pi(s)
        t_hat = (math.cos(ang), math.sin(ang))
        n_hat = (-math.sin(ang), math.cos(ang))
        p0, p1 = s[0], s[1]
        t_lo = min(_dot(p0, t_hat), _dot(p1, t_hat))
        t_hi = max(_dot(p0, t_hat), _dot(p1, t_hat))
        n_pos = 0.5 * (_dot(p0, n_hat) + _dot(p1, n_hat))
        items.append({
            "idx": idx, "seg": s, "len": L, "ang": ang,
            "t_hat": t_hat, "n_hat": n_hat,
            "t_lo": t_lo, "t_hi": t_hi, "n_pos": n_pos,
            "mid": _seg_mid(s),
        })

    if not items:
        return []

    n = len(items)
    parent = list(range(n))

    def find(x: int) -> int:
        while parent[x] != x:
            parent[x] = parent[parent[x]]
            x = parent[x]
        return x

    def union(a: int, b: int) -> None:
        ra, rb = find(a), find(b)
        if ra != rb:
            parent[ra] = rb

    for i in range(n):
        for j in range(i + 1, n):
            ii, jj = items[i], items[j]
            if _angle_diff_mod_pi(ii["ang"], jj["ang"]) > math.radians(6.0):
                continue
            # Project jj onto ii's frame
            t_hat, n_hat = ii["t_hat"], ii["n_hat"]
            jt0, jt1 = _dot(jj["seg"][0], t_hat), _dot(jj["seg"][1], t_hat)
            jt_lo, jt_hi = min(jt0, jt1), max(jt0, jt1)
            ov = min(ii["t_hi"], jt_hi) - max(ii["t_lo"], jt_lo)
            min_w = min(ii["len"], jj["len"])
            if ov < 0.35 * min_w:
                continue
            jn = 0.5 * (_dot(jj["seg"][0], n_hat) + _dot(jj["seg"][1], n_hat))
            dn = abs(jn - ii["n_pos"])
            if 80.0 <= dn <= 520.0:
                union(i, j)

    groups: Dict[int, List[Dict[str, Any]]] = {}
    for i in range(n):
        groups.setdefault(find(i), []).append(items[i])

    runs = []
    for grp in groups.values():
        if len(grp) < 2:
            continue
        ref = grp[0]
        t_hat, n_hat = ref["t_hat"], ref["n_hat"]
        # Sort treads along normal direction n_hat
        for g in grp:
            g["n_proj"] = _dot(g["mid"], n_hat)
            g["t_proj_lo"] = min(_dot(g["seg"][0], t_hat), _dot(g["seg"][1], t_hat))
            g["t_proj_hi"] = max(_dot(g["seg"][0], t_hat), _dot(g["seg"][1], t_hat))
        grp.sort(key=lambda x: x["n_proj"])
        # Deduplicate coincident tread lines (< 40 mm apart)
        dedup = [grp[0]]
        for g in grp[1:]:
            if abs(g["n_proj"] - dedup[-1]["n_proj"]) >= 40.0:
                dedup.append(g)
        if len(dedup) < 2:
            continue
        pitches = [dedup[k + 1]["n_proj"] - dedup[k]["n_proj"] for k in range(len(dedup) - 1)]
        med_pitch = sorted(pitches)[len(pitches) // 2]
        t_lo_all = min(g["t_proj_lo"] for g in dedup)
        t_hi_all = max(g["t_proj_hi"] for g in dedup)
        n_lo = dedup[0]["n_proj"]
        n_hi = dedup[-1]["n_proj"]
        t_mid = 0.5 * (t_lo_all + t_hi_all)
        end_a = (t_mid * t_hat[0] + n_lo * n_hat[0], t_mid * t_hat[1] + n_lo * n_hat[1])
        end_b = (t_mid * t_hat[0] + n_hi * n_hat[0], t_mid * t_hat[1] + n_hi * n_hat[1])
        corners = [
            (t_lo_all * t_hat[0] + n_lo * n_hat[0], t_lo_all * t_hat[1] + n_lo * n_hat[1]),
            (t_hi_all * t_hat[0] + n_lo * n_hat[0], t_hi_all * t_hat[1] + n_lo * n_hat[1]),
            (t_hi_all * t_hat[0] + n_hi * n_hat[0], t_hi_all * t_hat[1] + n_hi * n_hat[1]),
            (t_lo_all * t_hat[0] + n_hi * n_hat[0], t_lo_all * t_hat[1] + n_hi * n_hat[1]),
        ]
        runs.append({
            "treads": [g["seg"] for g in dedup],
            "tread_count": len(dedup),
            "riser_count_est": len(dedup),  # n tread lines ~ n risers along run
            "median_tread_mm": round(med_pitch, 1),
            "flight_width_mm": round(t_hi_all - t_lo_all, 1),
            "run_length_mm": round(n_hi - n_lo, 1),
            "t_hat": t_hat,
            "n_hat": n_hat,
            "end_a": end_a,
            "end_b": end_b,
            "corners": corners,
            "centroid": (0.5 * (end_a[0] + end_b[0]), 0.5 * (end_a[1] + end_b[1])),
        })
    return runs


def _dist(a: Point2D, b: Point2D) -> float:
    return math.hypot(a[0] - b[0], a[1] - b[1])


def _point_to_box_dist(pt: Point2D, corners: Sequence[Point2D]) -> float:
    xs = [c[0] for c in corners]
    ys = [c[1] for c in corners]
    dx = max(min(xs) - pt[0], 0.0, pt[0] - max(xs))
    dy = max(min(ys) - pt[1], 0.0, pt[1] - max(ys))
    return math.hypot(dx, dy)


def _orient_and_order_runs(
    runs: List[Dict[str, Any]],
    climb_arrows: Sequence[Seg2D],
    step_numbers: Sequence[Tuple[float, float, int]],
) -> Tuple[List[Dict[str, Any]], str, List[Dict[str, Any]], List[str]]:
    """
    Determine exact flight sequence (FL-01 -> FL-02 -> ...) and climb vector per flight
    strictly from CAD evidence (step numbers > climb arrows > chained run connectivity).
    When direction evidence is absent, returns `ambiguous_missing_arrow_or_step_numbers`
    plus both competing hypotheses (forward vs reversed) instead of guessing silently!
    """
    if not runs:
        return ([], "no_stair_runs_detected", [], ["stair_tread_geometry"])

    # 1. Assign per-run evidence from step_numbers and climb_arrows
    run_dir_votes: List[Optional[int]] = [None] * len(runs)  # +1: end_a->end_b, -1: end_b->end_a
    run_step_min: List[Optional[int]] = [None] * len(runs)
    run_step_max: List[Optional[int]] = [None] * len(runs)
    ev_sources: List[str] = []

    for ri, r in enumerate(runs):
        n_hat = r["n_hat"]
        # Check step numbers inside/near run box
        near_nums = []
        for sx, sy, num in step_numbers:
            if _point_to_box_dist((sx, sy), r["corners"]) <= 350.0:
                near_nums.append((_dot((sx, sy), n_hat), num))
        if len(near_nums) >= 2:
            near_nums.sort(key=lambda x: x[1])
            run_step_min[ri] = near_nums[0][1]
            run_step_max[ri] = near_nums[-1][1]
            dp = near_nums[-1][0] - near_nums[0][0]
            if abs(dp) > 50.0:
                run_dir_votes[ri] = 1 if dp > 0 else -1
                ev_sources.append(f"step_numbers[{near_nums[0][1]}..{near_nums[-1][1]}]")

        # Check climb arrows passing over/along this run
        if run_dir_votes[ri] is None and climb_arrows:
            best_score = 0.0
            best_sign = None
            for a_start, a_tip in climb_arrows:
                avec = _vec(a_start, a_tip)
                alen = _norm(avec)
                if alen < 100.0:
                    continue
                amid = _seg_mid((a_start, a_tip))
                if _point_to_box_dist(amid, r["corners"]) > 650.0 and _point_to_box_dist(a_start, r["corners"]) > 650.0 and _point_to_box_dist(a_tip, r["corners"]) > 650.0:
                    continue
                proj = _dot(_unit(avec), n_hat)
                if abs(proj) >= 0.70 and abs(proj) * alen > best_score:
                    best_score = abs(proj) * alen
                    best_sign = 1 if proj > 0 else -1
            if best_sign is not None:
                run_dir_votes[ri] = best_sign
                ev_sources.append("climb_arrow")

    # 2. Build undirected connectivity chain across runs (adjacent run endpoints within 2600 mm landing span)
    m = len(runs)
    # Build ordered path through runs via endpoint proximity
    if m == 1:
        chain_indices = [0]
    elif all(x is not None for x in run_step_min):
        chain_indices = sorted(range(m), key=lambda i: run_step_min[i])
    else:
        # Find best open Hamiltonian path minimizing landing transition distance between consecutive runs
        from itertools import permutations
        best_perm = list(range(m))
        best_cost = float("inf")
        for perm in permutations(range(m)):
            cost = 0.0
            for k in range(m - 1):
                ra, rb = runs[perm[k]], runs[perm[k + 1]]
                d_min = min(
                    _dist(ra["end_a"], rb["end_a"]),
                    _dist(ra["end_a"], rb["end_b"]),
                    _dist(ra["end_b"], rb["end_a"]),
                    _dist(ra["end_b"], rb["end_b"]),
                )
                cost += d_min
            if cost < best_cost:
                best_cost = cost
                best_perm = list(perm)
        chain_indices = best_perm

    def _build_oriented_sequence(order: List[int], force_first_sign: Optional[int] = None) -> List[Dict[str, Any]]:
        seq: List[Dict[str, Any]] = []
        for idx_in_seq, ri in enumerate(order):
            r = runs[ri]
            if idx_in_seq == 0 and force_first_sign is not None:
                sign = force_first_sign
            elif run_dir_votes[ri] is not None and force_first_sign is None:
                sign = run_dir_votes[ri]
            elif len(order) > 1:
                if idx_in_seq == 0:
                    # Pick end closer to next run as TOP (end), far end as START
                    nxt = runs[order[1]]
                    da = min(_dist(r["end_a"], nxt["end_a"]), _dist(r["end_a"], nxt["end_b"]))
                    db = min(_dist(r["end_b"], nxt["end_a"]), _dist(r["end_b"], nxt["end_b"]))
                    sign = 1 if db <= da else -1
                else:
                    # Pick end closer to previous flight's top as START
                    prev_top = seq[-1]["end_pt"]
                    da = _dist(r["end_a"], prev_top)
                    db = _dist(r["end_b"], prev_top)
                    sign = 1 if da <= db else -1
            else:
                sign = 1
            st_pt = r["end_a"] if sign == 1 else r["end_b"]
            en_pt = r["end_b"] if sign == 1 else r["end_a"]
            cvec = _unit(_vec(st_pt, en_pt))
            seq.append({
                "run_index": ri,
                "flight_id": f"FL-{idx_in_seq + 1:02d}",
                "start_pt": (round(st_pt[0], 1), round(st_pt[1], 1)),
                "end_pt": (round(en_pt[0], 1), round(en_pt[1], 1)),
                "climb_dir": (round(cvec[0], 6), round(cvec[1], 6)),
                "tread_count": r["tread_count"],
                "riser_count_est": r["riser_count_est"],
                "median_tread_mm": r["median_tread_mm"],
                "flight_width_mm": r["flight_width_mm"],
                "run_length_mm": r["run_length_mm"],
                "corners": r["corners"],
                "treads": r["treads"],
                "step_range_observed": [run_step_min[ri], run_step_max[ri]] if run_step_min[ri] is not None else None,
            })
        return seq

    # Decide chain direction (forward vs reversed) from arrows/step_numbers!
    has_dir_evidence = any(v is not None for v in run_dir_votes)
    if not has_dir_evidence:
        hyp_a = _build_oriented_sequence(chain_indices)
        hyp_b = _build_oriented_sequence(list(reversed(chain_indices)), force_first_sign=-1 if m == 1 else None)
        return (
            hyp_a,
            "ambiguous_missing_arrow_or_step_numbers",
            [
                {"hypothesis_id": "HYP_A", "flight_order": [f["flight_id"] for f in hyp_a], "first_flight_dir": hyp_a[0]["climb_dir"], "note": "Forward traversal along detected runs"},
                {"hypothesis_id": "HYP_B", "flight_order": [f["flight_id"] for f in hyp_b], "first_flight_dir": hyp_b[0]["climb_dir"], "note": "Reversed traversal (equally consistent geometrically without UP arrow or step numbers)"},
            ],
            ["climb_direction_arrow_or_step_numbers"],
        )

    # Check both forward & reversed chain orientations against run_dir_votes (and arrow chain order!)
    def _alignment_score(order: List[int]) -> float:
        seq_try = _build_oriented_sequence(order)
        sc = 0.0
        for k, fl in enumerate(seq_try):
            ri = fl["run_index"]
            if run_dir_votes[ri] is not None:
                expected_vec = runs[ri]["n_hat"] if run_dir_votes[ri] == 1 else (-runs[ri]["n_hat"][0], -runs[ri]["n_hat"][1])
                sc += _dot(fl["climb_dir"], expected_vec)
            # Check transitions matching next run
            if k + 1 < len(seq_try):
                d_link = _dist(fl["end_pt"], seq_try[k + 1]["start_pt"])
                sc -= d_link / 10000.0
        return sc

    # For multi-flight chains with arrows, check which order matches the arrow directions best!
    cand_fwd = chain_indices
    cand_rev = list(reversed(chain_indices))
    if all(x is not None for x in run_step_min):
        chosen = cand_fwd
    else:
        chosen = cand_fwd if _alignment_score(cand_fwd) >= _alignment_score(cand_rev) else cand_rev

    # Build final sequence honoring explicit per-run arrow votes
    seq_final = _build_oriented_sequence(chosen)
    return (seq_final, "verified_from_cad_arrows_or_numbers", [], [])


def analyze_stair_and_section(
    *,
    case_name: str,
    tread_segments: Sequence[Seg2D],
    climb_arrows: Sequence[Seg2D] = (),
    step_numbers: Sequence[Tuple[float, float, int]] = (),
    section_cut: Optional[Dict[str, Any]] = None,
    lower_ffl_mm: Optional[float] = None,
    upper_ffl_mm: Optional[float] = None,
    riser_mm: Optional[float] = None,
    waist_slab_thickness_mm: Optional[float] = None,
    structural_slab_level_mm: Optional[float] = None,
    prior_wrong_section_note: Optional[str] = None,
) -> Dict[str, Any]:
    """
    Full P0.3 analytical staircase & section-projection verification.
    Returns structured flights, landings, arrival datum separation, section cut/elevation
    classifications, missing parameter flags, and competing hypotheses when ambiguous.
    """
    missing_params: List[str] = []
    if riser_mm is None:
        missing_params.append("verified_riser_height_mm_from_section")
    if waist_slab_thickness_mm is None:
        missing_params.append("waist_slab_structural_thickness_mm")
    if structural_slab_level_mm is None:
        missing_params.append("structural_slab_level_ssl_mm")
    if lower_ffl_mm is None or upper_ffl_mm is None:
        missing_params.append("adjacent_floor_ffl_datums_mm")

    runs = _cluster_treads_into_runs(tread_segments)
    flights, dir_status, competing_hyps, dir_missing = _orient_and_order_runs(runs, climb_arrows, step_numbers)
    missing_params.extend(dir_missing)

    # Classify stair configuration purely from flight turn angles (straight / L / U / multi-turn)
    turns_deg: List[float] = []
    for k in range(len(flights) - 1):
        d1, d2 = flights[k]["climb_dir"], flights[k + 1]["climb_dir"]
        c_ang = max(-1.0, min(1.0, _dot(d1, d2)))
        cross = d1[0] * d2[1] - d1[1] * d2[0]
        deg = math.degrees(math.acos(c_ang))
        turns_deg.append(round(deg if cross >= 0 else -deg, 1))

    if len(flights) == 1:
        stair_shape = "straight"
    elif len(flights) == 2:
        stair_shape = "U_stair" if abs(abs(turns_deg[0]) - 180.0) <= 25.0 else (
            "L_stair" if 60.0 <= abs(turns_deg[0]) <= 120.0 else "multi_flight"
        )
    elif len(flights) >= 3:
        net_turn = sum(abs(t) for t in turns_deg)
        stair_shape = "U_stair_3flight" if net_turn >= 150.0 else "L_stair_multi"
    else:
        stair_shape = "unknown"

    # Compute exact Z intervals along flights (NEVER apply arrival FFL flat to sloping flights!)
    total_risers = sum(f["riser_count_est"] for f in flights)
    z_has_datums = (lower_ffl_mm is not None and upper_ffl_mm is not None and total_risers > 0)
    z_step = ((upper_ffl_mm - lower_ffl_mm) / total_risers) if z_has_datums else riser_mm
    cur_z = float(lower_ffl_mm) if lower_ffl_mm is not None else None

    landings: List[Dict[str, Any]] = []
    for k, fl in enumerate(flights):
        fl["ffl_datum_status"] = "not_applicable_sloping_flight"
        fl["arrival_datum_applied_to_flight"] = False
        if cur_z is not None and z_step is not None:
            z_end = cur_z + fl["riser_count_est"] * z_step
            fl["z_start_mm"] = round(cur_z, 1)
            fl["z_end_mm"] = round(z_end, 1)
            fl["z_basis"] = "linear_interpolation_between_verified_ffls" if riser_mm is None else "verified_section_riser"
            cur_z = z_end
        else:
            fl["z_start_mm"] = None
            fl["z_end_mm"] = None
            fl["z_basis"] = "unknown_missing_section_datums"

        # Intermediate turn landing between FL-k and FL-(k+1)
        if k + 1 < len(flights):
            nxt = flights[k + 1]
            lx = 0.5 * (fl["end_pt"][0] + nxt["start_pt"][0])
            ly = 0.5 * (fl["end_pt"][1] + nxt["start_pt"][1])
            landings.append({
                "landing_id": f"LD-{k + 1:02d}",
                "kind": "intermediate_landing",
                "between_flights": [fl["flight_id"], nxt["flight_id"]],
                "turn_angle_deg": turns_deg[k],
                "center_xy": (round(lx, 1), round(ly, 1)),
                "z_mm": fl["z_end_mm"],
                "z_status": "inferred_from_riser_count" if riser_mm is None else "dossier_verified",
            })

    arrival_landing = None
    if flights:
        last_fl = flights[-1]
        arrival_landing = {
            "landing_id": "AR-01",
            "kind": "arrival_landing",
            "from_flight": last_fl["flight_id"],
            "position_xy": last_fl["end_pt"],
            "datum_kind": "finished_floor_ffl",
            "z_mm": round(float(upper_ffl_mm), 1) if upper_ffl_mm is not None else None,
            "z_status": "dossier_verified" if upper_ffl_mm is not None else "unknown",
        }

    # Orthographic section projection analysis
    section_result: Dict[str, Any] = {
        "section_available": section_cut is not None,
        "flights_projection": [],
        "landings_projection": [],
        "auto_section_drafting_enabled": False,
    }
    if section_cut is None:
        missing_params.append("section_cut_plane_and_view_direction")
    else:
        p0, p1 = section_cut["cut_line"][0], section_cut["cut_line"][1]
        u_hat = _unit(_vec(p0, p1))
        v_raw = section_cut["view_direction"]
        # Ensure v_hat is orthogonal to u_hat and points into the viewing half-space
        n_left = (-u_hat[1], u_hat[0])
        v_hat = n_left if _dot(v_raw, n_left) >= 0 else (-n_left[0], -n_left[1])
        view_depth = section_cut.get("view_depth_mm")

        def _depth(pt: Point2D) -> float:
            return _dot(_vec(p0, pt), v_hat)

        def _u_coord(pt: Point2D) -> float:
            return _dot(_vec(p0, pt), u_hat)

        proj_flights = []
        for fl in flights:
            depths = [_depth(c) for c in fl["corners"]]
            d_min, d_max = min(depths), max(depths)
            u_st = _u_coord(fl["start_pt"])
            u_en = _u_coord(fl["end_pt"])
            u_proj_dir = _dot(fl["climb_dir"], u_hat)
            v_proj_dir = _dot(fl["climb_dir"], v_hat)

            if d_max <= -1e-3:
                vis_class = "outside_view_behind_cut"
            elif view_depth is not None and d_min > float(view_depth):
                vis_class = "outside_view_beyond_depth"
            elif d_min < -1e-3 < d_max:
                vis_class = "cut_longitudinal" if abs(u_proj_dir) >= 0.707 else "cut_transverse"
            else:
                vis_class = "visible_in_elevation"

            if abs(u_proj_dir) >= 0.707:
                proj_slope_dir = "ascends_left_to_right" if u_proj_dir > 0 else "ascends_right_to_left"
                view_aspect = "side_profile_slope"
            else:
                proj_slope_dir = "ascends_away_from_viewer" if v_proj_dir > 0 else "ascends_toward_viewer"
                view_aspect = "front_or_back_riser_face"

            proj_flights.append({
                "flight_id": fl["flight_id"],
                "visibility_class": vis_class,
                "view_aspect": view_aspect,
                "projected_climb_direction": proj_slope_dir,
                "depth_range_mm": [round(d_min, 1), round(d_max, 1)],
                "u_start_mm": round(u_st, 1),
                "u_end_mm": round(u_en, 1),
                "z_start_mm": fl["z_start_mm"],
                "z_end_mm": fl["z_end_mm"],
                "u_dot_climb": round(u_proj_dir, 4),
            })

        # Occlusion check among visible_in_elevation flights: if a farther flight shares >70% U-span AND Z-span behind a nearer flight
        for i, pf in enumerate(proj_flights):
            if pf["visibility_class"] != "visible_in_elevation":
                continue
            u_lo_i, u_hi_i = min(pf["u_start_mm"], pf["u_end_mm"]), max(pf["u_start_mm"], pf["u_end_mm"])
            span_i = max(1.0, u_hi_i - u_lo_i)
            for j, near in enumerate(proj_flights):
                if i == j or near["visibility_class"] not in ("cut_longitudinal", "cut_transverse", "visible_in_elevation"):
                    continue
                if near["depth_range_mm"][1] < pf["depth_range_mm"][0] - 50.0:
                    u_lo_j, u_hi_j = min(near["u_start_mm"], near["u_end_mm"]), max(near["u_start_mm"], near["u_end_mm"])
                    ov_u = max(0.0, min(u_hi_i, u_hi_j) - max(u_lo_i, u_lo_j))
                    if ov_u / span_i >= 0.70 and pf["z_end_mm"] is not None and near["z_end_mm"] is not None:
                        if pf["z_end_mm"] <= near["z_end_mm"] + 50.0:
                            pf["visibility_class"] = "occluded_behind_flight"
                            pf["occluded_by"] = near["flight_id"]
                            break

        section_result.update({
            "cut_line": [list(p0), list(p1)],
            "u_axis": [round(u_hat[0], 6), round(u_hat[1], 6)],
            "view_direction": [round(v_hat[0], 6), round(v_hat[1], 6)],
            "flights_projection": proj_flights,
            "landings_projection": [
                {
                    "landing_id": ld["landing_id"],
                    "u_mm": round(_u_coord(ld["center_xy"]), 1),
                    "depth_mm": round(_depth(ld["center_xy"]), 1),
                    "z_mm": ld["z_mm"],
                    "visibility_class": "outside_view_behind_cut" if _depth(ld["center_xy"]) < -1e-3 else "visible_in_elevation",
                }
                for ld in landings
            ],
        })

    return {
        "case_name": case_name,
        "status_banner": "DỰ THẢO – CHƯA DUYỆT (CHỜ KTS ĐỐI CHIẾU)",
        "auto_section_drafting_enabled": False,
        "stair_shape": stair_shape,
        "direction_status": dir_status,
        "flight_count": len(flights),
        "total_risers_est": total_risers,
        "turn_angles_deg": turns_deg,
        "flights": flights,
        "landings": landings,
        "arrival_landing": arrival_landing,
        "section_projection": section_result,
        "competing_hypotheses": competing_hyps,
        "missing_parameters": sorted(set(missing_params)),
        "prior_wrong_section_note": prior_wrong_section_note,
    }


def render_stair_verification_diagram(analysis: Dict[str, Any], out_png: str) -> str:
    """
    Render paired Plan View + Orthographic Section Projection Verification PNG
    sharing exact flight IDs (`FL-01`, `FL-02`, ...), highlighting cut vs elevation vs occluded,
    differences from any prior erroneous draft, and all missing structural parameters.
    """
    fig, (ax_plan, ax_sec) = plt.subplots(2, 1, figsize=(11, 10), dpi=150, gridspec_kw={"height_ratios": [1.05, 1.0]})
    colors = ["#e63946", "#1d3557", "#2a9d8f", "#f4a261"]

    # --- Top Panel: Plan View ---
    ax_plan.set_aspect("equal")
    for idx, fl in enumerate(analysis["flights"]):
        col = colors[idx % len(colors)]
        for s0, s1 in fl["treads"]:
            ax_plan.plot([s0[0], s1[0]], [s0[1], s1[1]], color=col, linewidth=1.2, alpha=0.85)
        st, en = fl["start_pt"], fl["end_pt"]
        arr = FancyArrowPatch(st, en, arrowstyle="-|>", mutation_scale=16, linewidth=2.4, color=col)
        ax_plan.add_patch(arr)
        mx, my = 0.5 * (st[0] + en[0]), 0.5 * (st[1] + en[1])
        ax_plan.text(
            mx, my,
            f"{fl['flight_id']}\n({fl['tread_count']} treads)",
            fontsize=8.5, fontweight="bold", ha="center", va="center", color="white",
            bbox=dict(boxstyle="round,pad=0.25", fc=col, ec="black", alpha=0.9),
        )
    for ld in analysis["landings"]:
        cx, cy = ld["center_xy"]
        ax_plan.plot(cx, cy, "s", color="#457b9d", markersize=7)
        ax_plan.text(cx, cy, f" {ld['landing_id']}", fontsize=8, color="#1d3557", fontweight="bold")
    arr_ld = analysis.get("arrival_landing")
    if arr_ld:
        ax_plan.plot(arr_ld["position_xy"][0], arr_ld["position_xy"][1], "^", color="#2b9348", markersize=9)
        z_lbl = f"+{arr_ld['z_mm']/1000:.3f}m" if arr_ld["z_mm"] is not None else "Z=unknown"
        ax_plan.text(arr_ld["position_xy"][0], arr_ld["position_xy"][1], f" {arr_ld['landing_id']} ({z_lbl})", fontsize=8, color="#2b9348", fontweight="bold")

    sec = analysis["section_projection"]
    if sec.get("section_available"):
        p0, p1 = sec["cut_line"]
        vh = sec["view_direction"]
        ax_plan.plot([p0[0], p1[0]], [p0[1], p1[1]], color="#ffb703", linewidth=2.5, linestyle="-.", label="Section Cut Plane")
        for end_pt in (p0, p1):
            tip = (end_pt[0] + vh[0] * 600.0, end_pt[1] + vh[1] * 600.0)
            ax_plan.add_patch(FancyArrowPatch(end_pt, tip, arrowstyle="-|>", mutation_scale=14, linewidth=2.0, color="#fb8500"))
        ax_plan.legend(loc="upper right", fontsize=8)

    ax_plan.set_title(
        f"PLAN VIEW — {analysis['case_name']} ({analysis['stair_shape']}, dir={analysis['direction_status']})\n"
        f"{analysis['status_banner']}",
        fontsize=9.5, fontweight="bold",
    )
    ax_plan.set_xlabel("X (mm)")
    ax_plan.set_ylabel("Y (mm)")
    ax_plan.grid(True, linestyle=":", alpha=0.4)

    # --- Bottom Panel: Orthographic Section Projection Verification ---
    if sec.get("section_available"):
        style_map = {
            "cut_longitudinal": ("-", 3.0, "CUT (longitudinal)"),
            "cut_transverse": ("-", 3.0, "CUT (transverse)"),
            "visible_in_elevation": ("--", 2.2, "VISIBLE IN ELEVATION (behind cut)"),
            "occluded_behind_flight": (":", 1.8, "OCCLUDED (hidden behind nearer flight)"),
            "outside_view_behind_cut": (":", 1.0, "OUTSIDE VIEW (behind cut)"),
        }
        for idx, pf in enumerate(sec["flights_projection"]):
            col = colors[idx % len(colors)]
            ls, lw, tag = style_map.get(pf["visibility_class"], ("--", 1.5, pf["visibility_class"]))
            if pf["visibility_class"] == "outside_view_behind_cut":
                continue
            z0 = pf["z_start_mm"] if pf["z_start_mm"] is not None else idx * 1000.0
            z1 = pf["z_end_mm"] if pf["z_end_mm"] is not None else (idx + 1) * 1000.0
            u0, u1 = pf["u_start_mm"], pf["u_end_mm"]
            if abs(u1 - u0) < 120.0:
                # Front/back riser face seen head-on -> draw horizontal riser ladder!
                w_box = 450.0
                ax_sec.add_patch(Rectangle((u0 - w_box / 2, min(z0, z1)), w_box, abs(z1 - z0), fill=False, edgecolor=col, linestyle=ls, linewidth=lw))
                n_r = max(3, min(8, int(abs(z1 - z0) / 200)))
                for r_i in range(1, n_r):
                    zr = min(z0, z1) + r_i * abs(z1 - z0) / n_r
                    ax_sec.plot([u0 - w_box / 2, u0 + w_box / 2], [zr, zr], color=col, linestyle=ls, linewidth=1.0, alpha=0.8)
            else:
                ax_sec.plot([u0, u1], [z0, z1], color=col, linestyle=ls, linewidth=lw)
                ax_sec.add_patch(FancyArrowPatch((u0, z0), (u1, z1), arrowstyle="-|>", mutation_scale=15, color=col, linewidth=lw))
            ax_sec.text(
                0.5 * (u0 + u1), 0.5 * (z0 + z1) + 180.0,
                f"{pf['flight_id']}: {pf['visibility_class']}\n{pf['projected_climb_direction']} (d={pf['depth_range_mm'][0]:.0f}..{pf['depth_range_mm'][1]:.0f}mm)",
                fontsize=7.5, ha="center", color=col,
                bbox=dict(boxstyle="round,pad=0.2", fc="white", ec=col, alpha=0.88),
            )
        import textwrap
        ax_sec.set_xlabel("Section Horizontal Axis U along Cut Line (mm)")
        ax_sec.set_ylabel("Elevation Z (mm)\n[sloping flights = ramp; arrival datum on AR-01 ONLY]", fontsize=8.5)
        note_lines = [f"Missing params: {', '.join(analysis['missing_parameters']) or 'None'}"]
        if analysis.get("prior_wrong_section_note"):
            note_lines.append(f"DIFF vs Prior Draft: {analysis['prior_wrong_section_note']}")
        wrapped = "\n".join(textwrap.fill(line, width=102) for line in note_lines)
        ax_sec.set_title("ORTHOGRAPHIC SECTION PROJECTION VERIFICATION\n" + wrapped, fontsize=8.2)
        ax_sec.grid(True, linestyle=":", alpha=0.4)
    else:
        ax_sec.text(0.5, 0.5, "SECTION CUT NOT PROVIDED\nMissing: section_cut_plane_and_view_direction", ha="center", va="center", fontsize=11, color="#b51717")
        ax_sec.axis("off")

    fig.tight_layout()
    os.makedirs(os.path.dirname(os.path.abspath(out_png)), exist_ok=True)
    fig.savefig(out_png)
    plt.close(fig)
    return out_png
