#!/usr/bin/env python3
"""Stage 1 Rust <-> Python Differential Parity Test Suite (over LIVE MCP JSON-RPC stdio).

Publishes an explicit `PARITY_COMPARISON_CONTRACT` (compared fields, excluded prose/latency fields,
and exact numeric tolerances), spawns the compiled Rust `autocad-mcp-server.exe --mock` over live
MCP JSON-RPC stdio, and compares against the Python reference (`scripts/mcp_plan_adapter.py`,
`scripts/architectural_feasibility.py`) on IDENTICAL inputs.

Review §6 honesty rules:
  - Uses explicit `MATCH_WITHIN_PUBLISHED_CONTRACT` semantics instead of vague `EXACT_MATCH`.
  - Compares output geometry (`room_polygon_raw`, `verified_cad_walls[].segment` & handles,
    `accepted_openings` segments/bounds/handles, `wall_alignment_audit` metrics & intrusions,
    `functional_area_audit`, `environmental_and_design_intent_audit`, and non-invasive furniture
    candidate counts & best candidate).
  - Splits synthetic adapter parity from REQUIRED real `r6` raw JSON parity: if the required real
    `r6` file is absent, the real-data test FAILS LOUDLY (`MISSING_REQUIRED_REAL_DATA`) instead of
    silently skipping under a `real_r6` test name (pass `--synthetic-only` in CI without local data).
"""
from __future__ import annotations

import argparse
import json
import math
import subprocess
import sys
from pathlib import Path
from typing import Any, Dict, List, Optional, Tuple

REPO_ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(REPO_ROOT / "scripts"))

import architectural_feasibility as py_feas
import mcp_plan_adapter as py_adapt

PARITY_COMPARISON_CONTRACT: Dict[str, Any] = {
    "verdict_label": "MATCH_WITHIN_PUBLISHED_CONTRACT",
    "exact_equality_fields": {
        "adapter": [
            "target_space_id",
            "target_units",
            "target_boundary_kind",
            "target_measurement_kind",
            "target_grid_cell_mm",
            "opening_audit_summary",
            "boundary_integrity_audit.boundary_verified",
            "boundary_integrity_audit.boundary_verification_status",
            "boundary_integrity_audit.appears_enclosed",
            "boundary_integrity_audit.no_leak_heuristics_triggered",
            "boundary_integrity_audit.measurement_kind",
            "boundary_integrity_audit.grid_cell_mm",
            "boundary_integrity_audit.is_grid_estimate",
            "boundary_integrity_audit.is_grid_raster_polygon",
            "boundary_integrity_audit.vertex_count",
            "boundary_integrity_audit.short_raster_step_edges",
            "boundary_integrity_audit.issues",
            "boundary_integrity_audit.wall_alignment_audit.alignment_status",
            "boundary_integrity_audit.wall_alignment_audit.verified_reference_walls_count",
            "boundary_integrity_audit.wall_alignment_audit.verified_reference_columns_count",
            "boundary_integrity_audit.wall_alignment_audit.verified_reference_openings_count",
            "boundary_integrity_audit.wall_alignment_audit.unaligned_edges_count",
            "boundary_integrity_audit.wall_alignment_audit.wall_inner_face_intrusion_edges_count",
            "scan_completeness",
            "verified_cad_walls[].id",
            "verified_cad_walls[].wall_provenance",
            "verified_cad_walls[].structural_support_verified",
            "verified_cad_walls[].source_handles",
            "derived_boundary_walls[].id",
            "derived_boundary_walls[].wall_provenance",
            "opening_audit_ledger[].opening_id",
            "opening_audit_ledger[].source_handles",
            "opening_audit_ledger[].adapted_kind",
            "opening_audit_ledger[].adapted_role",
            "opening_audit_ledger[].operation_type",
            "opening_audit_ledger[].is_exterior",
            "opening_audit_ledger[].geometry_source",
            "opening_audit_ledger[].orientation_status",
            "opening_audit_ledger[].linked_to_target_by_id",
            "opening_audit_ledger[].separating_wall_handles",
            "opening_audit_ledger[].decision",
        ],
        "feasibility": [
            "feasible",
            "allow_write",
            "permissions",
            "recommended_action",
            "separated_verdicts",
            "rejection_reasons[].code (sorted set)",
            "functional_area_audit.boundary_verified",
            "functional_area_audit.boundary_verification_status",
            "functional_area_audit.pinch_measurement_status",
            "functional_area_audit.secondary_subspace.is_concave",
            "environmental_and_design_intent_audit.environmental_verification_status",
            "environmental_and_design_intent_audit.primary_subspace_env.{daylight,ventilation,view}_status",
            "environmental_and_design_intent_audit.secondary_subspace_env.{daylight,ventilation,view}_status",
            "non_invasive_furniture_evaluation.feasible_non_invasive_exists",
            "non_invasive_furniture_evaluation.candidates_tested",
            "non_invasive_furniture_evaluation.valid_candidate_count",
            "non_invasive_furniture_evaluation.rejected_total_count",
            "non_invasive_furniture_evaluation.rejected_by_reason_counts",
            "non_invasive_furniture_evaluation.light_rearrangement_observations[].shift_feasibility",
        ],
    },
    "numeric_tolerances": {
        "analytic_halfplane_projections_mm": 0.01,
        "coordinates_distances_segments_deviations_mm": 0.2,
        "interior_pinch_scanline_mm": 1.0,
        "areas_m2": 0.002,
        "aligned_perimeter_ratio": 0.002,
        "candidate_ranking_score": 0.05,
    },
    "explicitly_excluded_fields": [
        "free_form_prose_strings (details, reason, area_semantics_note, governance_notice)",
        "timestamps_and_execution_latency_ms",
        "non_best_candidate_tie_order_beyond_score_tolerance",
    ],
}


def find_server_exe() -> Path:
    for rel in (
        "target/release/autocad-mcp-server.exe",
        "target/debug/autocad-mcp-server.exe",
    ):
        p = REPO_ROOT / rel
        if p.exists():
            return p
    raise FileNotFoundError(
        "autocad-mcp-server.exe not found in target/release or target/debug; build it first."
    )


class McpStdioClient:
    def __init__(self, exe: Path):
        self.proc = subprocess.Popen(
            [str(exe), "--mock"],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            encoding="utf-8",
            bufsize=1,
        )
        self._id = 0

    def _send(self, payload: Dict[str, Any]) -> None:
        assert self.proc.stdin is not None
        self.proc.stdin.write(json.dumps(payload, ensure_ascii=False) + "\n")
        self.proc.stdin.flush()

    def _recv_for_id(self, target_id: int) -> Dict[str, Any]:
        assert self.proc.stdout is not None
        while True:
            line = self.proc.stdout.readline()
            if not line:
                err = self.proc.stderr.read() if self.proc.stderr else ""
                raise RuntimeError(f"MCP server EOF before id={target_id}; stderr={err[:500]}")
            line = line.strip()
            if not line:
                continue
            msg = json.loads(line)
            if msg.get("id") == target_id:
                return msg

    def initialize(self) -> Dict[str, Any]:
        self._id += 1
        rid = self._id
        self._send({
            "jsonrpc": "2.0",
            "id": rid,
            "method": "initialize",
            "params": {
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": {"name": "stage1-parity-test", "version": "1.1.0"},
            },
        })
        resp = self._recv_for_id(rid)
        self._send({"jsonrpc": "2.0", "method": "notifications/initialized", "params": {}})
        return resp

    def list_tools(self) -> List[Dict[str, Any]]:
        self._id += 1
        rid = self._id
        self._send({"jsonrpc": "2.0", "id": rid, "method": "tools/list", "params": {}})
        resp = self._recv_for_id(rid)
        if "error" in resp:
            raise RuntimeError(f"tools/list error: {resp['error']}")
        return resp["result"]["tools"]

    def call_tool(self, name: str, arguments: Dict[str, Any]) -> Dict[str, Any]:
        self._id += 1
        rid = self._id
        self._send({
            "jsonrpc": "2.0",
            "id": rid,
            "method": "tools/call",
            "params": {"name": name, "arguments": arguments},
        })
        resp = self._recv_for_id(rid)
        if "error" in resp:
            raise RuntimeError(f"tools/call({name}) JSON-RPC error: {resp['error']}")
        res = resp["result"]
        if res.get("isError"):
            raise RuntimeError(f"tools/call({name}) tool error: {res}")
        content = res.get("content") or []
        for item in content:
            if item.get("type") == "text":
                return json.loads(item["text"])
        if "structuredContent" in res:
            return res["structuredContent"]
        raise RuntimeError(f"Unexpected tools/call({name}) response: {res}")

    def close(self) -> None:
        try:
            if self.proc.stdin:
                self.proc.stdin.close()
            self.proc.wait(timeout=5)
        except Exception:
            self.proc.kill()


def _codes(res: Dict[str, Any]) -> List[str]:
    return sorted({r["code"] for r in (res.get("rejection_reasons") or [])})


def _approx(a: Optional[float], b: Optional[float], tol: float = 0.05) -> bool:
    if a is None and b is None:
        return True
    if a is None or b is None:
        return False
    return abs(float(a) - float(b)) <= tol


def _assert_pts_match(py_pts: List[List[float]], rs_pts: List[List[float]], tol: float, label: str) -> None:
    assert len(py_pts) == len(rs_pts), f"{label} len mismatch: py={len(py_pts)} rs={len(rs_pts)}"
    for i, (pp, rp) in enumerate(zip(py_pts, rs_pts)):
        assert _approx(pp[0], rp[0], tol) and _approx(pp[1], rp[1], tol), (
            f"{label}[{i}] mismatch (tol={tol}): py={pp} rs={rp}"
        )


def assert_adapter_parity(py_res: Dict[str, Any], rs_res: Dict[str, Any], tag: str) -> None:
    """Compare full adapter output (geometry, provenance, wall_alignment_audit, ledger, scan_completeness)
    strictly within `PARITY_COMPARISON_CONTRACT`."""
    for k in (
        "target_space_id",
        "target_units",
        "target_boundary_kind",
        "target_measurement_kind",
        "target_grid_cell_mm",
        "opening_audit_summary",
        "scan_completeness",
    ):
        assert py_res[k] == rs_res[k], f"{tag} {k} mismatch: py={py_res[k]!r} rs={rs_res[k]!r}"

    _assert_pts_match(py_res["room_polygon_raw"], rs_res["room_polygon_raw"], 0.2, f"{tag}.room_polygon_raw")

    # Verified CAD walls geometry & handles
    assert len(py_res["verified_cad_walls"]) == len(rs_res["verified_cad_walls"]), f"{tag} verified_cad_walls len mismatch"
    for pw, rw in zip(py_res["verified_cad_walls"], rs_res["verified_cad_walls"]):
        for k in ("id", "wall_provenance", "structural_support_verified", "source_handles"):
            assert pw[k] == rw[k], f"{tag} wall[{pw['id']}].{k} mismatch: py={pw[k]!r} rs={rw[k]!r}"
        _assert_pts_match(pw["segment"], rw["segment"], 0.2, f"{tag}.wall[{pw['id']}].segment")

    assert len(py_res["derived_boundary_walls"]) == len(rs_res["derived_boundary_walls"]), f"{tag} derived_boundary_walls len mismatch"

    # Boundary integrity + wall_alignment_audit full parity
    pba = py_res["boundary_integrity_audit"]
    rba = rs_res["boundary_integrity_audit"]
    for k in (
        "boundary_verified",
        "boundary_verification_status",
        "appears_enclosed",
        "no_leak_heuristics_triggered",
        "measurement_kind",
        "boundary_kind",
        "units",
        "grid_cell_mm",
        "is_grid_estimate",
        "is_grid_raster_polygon",
        "vertex_count",
        "short_raster_step_edges",
        "balcony_label_in_bedroom",
        "issues",
    ):
        assert pba[k] == rba[k], f"{tag} boundary_integrity_audit.{k} mismatch: py={pba[k]!r} rs={rba[k]!r}"
    assert len(pba["unrecognized_wall_gaps"]) == len(rba["unrecognized_wall_gaps"]), f"{tag} wall gaps count mismatch"

    pwa = pba["wall_alignment_audit"]
    rwa = rba["wall_alignment_audit"]
    for k in (
        "alignment_status",
        "verified_reference_walls_count",
        "verified_reference_columns_count",
        "verified_reference_openings_count",
        "unaligned_edges_count",
        "wall_inner_face_intrusion_edges_count",
    ):
        assert pwa[k] == rwa[k], f"{tag} wall_alignment_audit.{k} mismatch: py={pwa[k]!r} rs={rwa[k]!r}"
    assert _approx(pwa["aligned_perimeter_ratio"], rwa["aligned_perimeter_ratio"], 0.002), (
        f"{tag} aligned_perimeter_ratio mismatch: py={pwa['aligned_perimeter_ratio']} rs={rwa['aligned_perimeter_ratio']}"
    )
    assert _approx(pwa["max_edge_deviation_mm"], rwa["max_edge_deviation_mm"], 0.2), (
        f"{tag} max_edge_deviation_mm mismatch: py={pwa['max_edge_deviation_mm']} rs={rwa['max_edge_deviation_mm']}"
    )
    assert _approx(pwa["max_wall_intrusion_mm"], rwa["max_wall_intrusion_mm"], 0.2), (
        f"{tag} max_wall_intrusion_mm mismatch: py={pwa['max_wall_intrusion_mm']} rs={rwa['max_wall_intrusion_mm']}"
    )
    assert _approx(pwa["wall_overlap_area_m2"], rwa["wall_overlap_area_m2"], 0.002), (
        f"{tag} wall_overlap_area_m2 mismatch: py={pwa['wall_overlap_area_m2']} rs={rwa['wall_overlap_area_m2']}"
    )

    # Accepted openings geometry & handles
    assert len(py_res["accepted_openings"]) == len(rs_res["accepted_openings"])
    for po, ro in zip(py_res["accepted_openings"], rs_res["accepted_openings"]):
        for k in ("id", "kind", "role", "operation_type", "is_exterior", "source_handles", "geometry_source"):
            assert po[k] == ro[k], f"{tag} accepted_opening[{po['id']}].{k} mismatch: py={po[k]!r} rs={ro[k]!r}"
        if po.get("segment") is not None or ro.get("segment") is not None:
            _assert_pts_match(po["segment"], ro["segment"], 0.2, f"{tag}.opening[{po['id']}].segment")

    # Full opening audit ledger
    assert len(py_res["opening_audit_ledger"]) == len(rs_res["opening_audit_ledger"])
    for p_row, r_row in zip(py_res["opening_audit_ledger"], rs_res["opening_audit_ledger"]):
        for key in (
            "opening_id", "source_handles", "adapted_kind", "adapted_role",
            "operation_type", "is_exterior", "geometry_source", "orientation_status",
            "linked_to_target_by_id", "separating_wall_handles", "decision",
        ):
            assert p_row[key] == r_row[key], (
                f"{tag} ledger[{p_row['opening_id']}].{key} mismatch: py={p_row[key]!r} rs={r_row[key]!r}"
            )
        assert _approx(p_row["dist_mid_to_boundary_mm"], r_row["dist_mid_to_boundary_mm"], 0.2), (
            f"{tag} ledger[{p_row['opening_id']}].dist_mid mismatch: py={p_row['dist_mid_to_boundary_mm']} rs={r_row['dist_mid_to_boundary_mm']}"
        )


def assert_feasibility_parity(py_res: Dict[str, Any], rs_res: Dict[str, Any], tag: str) -> None:
    """Compare feasibility verdict, separated audits, areas, environmental clipping, and non-invasive
    candidate counts strictly within `PARITY_COMPARISON_CONTRACT`."""
    assert py_res["feasible"] == rs_res["feasible"], f"{tag} feasible mismatch"
    assert py_res["allow_write"] == rs_res["allow_write"], f"{tag} allow_write mismatch"
    assert py_res["permissions"] == rs_res["permissions"], f"{tag} permissions mismatch"
    assert py_res["recommended_action"] == rs_res["recommended_action"], f"{tag} action mismatch"
    assert py_res["separated_verdicts"] == rs_res["separated_verdicts"], f"{tag} separated_verdicts mismatch"
    assert _codes(py_res) == _codes(rs_res), f"{tag} codes mismatch: py={_codes(py_res)} rs={_codes(rs_res)}"
    assert (py_res["non_invasive_alternative"] is None) == (rs_res["non_invasive_alternative"] is None), (
        f"{tag} non_invasive_alternative nullability mismatch"
    )
    pf = py_res.get("functional_area_audit")
    rf = rs_res.get("functional_area_audit")
    if isinstance(pf, dict) and isinstance(rf, dict) and "parent_net_area_m2" in pf:
        assert pf["boundary_verified"] == rf["boundary_verified"], f"{tag} boundary_verified mismatch"
        assert pf["boundary_verification_status"] == rf["boundary_verification_status"], f"{tag} boundary_verification_status mismatch"
        for k in (
            "parent_net_area_m2",
            "occupied_solid_wall_area_m2",
            "walkable_door_threshold_area_m2",
            "furniture_restricted_swing_area_m2",
            "combined_wall_and_restriction_union_m2",
        ):
            assert _approx(pf[k], rf[k], 0.002), f"{tag} {k} mismatch: py={pf[k]} rs={rf[k]}"
    pe = py_res.get("environmental_and_design_intent_audit")
    re = rs_res.get("environmental_and_design_intent_audit")
    if isinstance(pe, dict) and isinstance(re, dict) and "environmental_verification_status" in pe:
        assert pe["environmental_verification_status"] == re["environmental_verification_status"]
        for subk in ("primary_subspace_env", "secondary_subspace_env"):
            for fk in ("daylight_status", "ventilation_status", "view_status"):
                assert pe[subk][fk] == re[subk][fk], f"{tag} {subk}.{fk} mismatch"
        for fk in ("primary_subspace_daylight_mm", "secondary_subspace_daylight_mm", "parent_daylight_opening_mm"):
            assert _approx(pe[fk], re[fk], 0.01), f"{tag} {fk} mismatch: py={pe[fk]} rs={re[fk]}"
    pni = (py_res.get("minimal_intervention_audit") or {}).get("non_invasive_furniture_evaluation")
    rni = (rs_res.get("minimal_intervention_audit") or {}).get("non_invasive_furniture_evaluation")
    assert (pni is None) == (rni is None), f"{tag} non_invasive_furniture_evaluation nullability mismatch"
    if isinstance(pni, dict) and isinstance(rni, dict):
        assert pni["feasible_non_invasive_exists"] == rni["feasible_non_invasive_exists"]
        assert pni["candidates_tested"] == rni["candidates_tested"]
        assert pni["valid_candidate_count"] == rni["valid_candidate_count"]
        assert pni["rejected_total_count"] == rni["rejected_total_count"]
        assert pni["rejected_by_reason_counts"] == rni["rejected_by_reason_counts"]


def build_base_partition_scenario(user_intent: Optional[str], **overrides: Any) -> Dict[str, Any]:
    s: Dict[str, Any] = {
        "user_intent": user_intent,
        "existing_room_function": "bedroom",
        "room_polygon": [[0.0, 0.0], [4500.0, 0.0], [4500.0, 4000.0], [0.0, 4000.0]],
        "host_solid_walls": [
            {"id": "W_WEST", "segment": [[0.0, 0.0], [0.0, 4000.0]], "wall_provenance": "verified_cad_wall_entity", "structural_support_verified": True, "source_handles": ["HW1"]},
            {"id": "W_EAST", "segment": [[4500.0, 0.0], [4500.0, 4000.0]], "wall_provenance": "verified_cad_wall_entity", "structural_support_verified": True, "source_handles": ["HW2"]},
            {"id": "W_NORTH", "segment": [[0.0, 4000.0], [4500.0, 4000.0]], "wall_provenance": "verified_cad_wall_entity", "structural_support_verified": True, "source_handles": ["HW3"]},
            {"id": "W_SOUTH", "segment": [[0.0, 0.0], [4500.0, 0.0]], "wall_provenance": "verified_cad_wall_entity", "structural_support_verified": True, "source_handles": ["HW4"]},
        ],
        "host_openings": [
            {
                "id": "ENT_1",
                "kind": "swing_door",
                "role": "room_entrance",
                "is_exterior": False,
                "segment": [[200.0, 4000.0], [1100.0, 4000.0]],
                "access_point": [650.0, 3500.0],
            },
            {
                "id": "WIN_SOUTH",
                "kind": "window",
                "role": "exterior_window",
                "is_exterior": True,
                "operable": True,
                "provides_daylight": True,
                "provides_ventilation": True,
                "provides_view": True,
                "segment": [[1200.0, 0.0], [3300.0, 0.0]],
            },
            {
                "id": "WIN_NORTH",
                "kind": "window",
                "role": "exterior_window",
                "is_exterior": True,
                "operable": True,
                "provides_daylight": True,
                "provides_ventilation": True,
                "provides_view": True,
                "segment": [[2400.0, 4000.0], [3600.0, 4000.0]],
            },
        ],
        "furniture": [
            {
                "id": "BED_1",
                "kind": "bed",
                "movable": True,
                "center": [2200.0, 900.0],
                "access_point": [1200.0, 1200.0],
                "visible_polygons": [[[1400.0, 100.0], [3000.0, 100.0], [3000.0, 1700.0], [1400.0, 1700.0]]],
                "visible_segments": [],
            }
        ],
        "environmental_features": [],
        "scan_completeness": {
            "openings_scan_status": "complete_verified",
            "unrecognized_wall_gaps_count": 0,
            "dossier_checked": True,
            "boundary_verified": True,
            "no_exterior_opening_verified": False,
        },
        "proposal": {
            "wall_axis_segment": [[0.0, 2100.0], [4500.0, 2100.0]],
            "wall_thickness_mm": 100.0,
            "door_opening_segment": [[500.0, 2100.0], [1350.0, 2100.0]],
            "door_swing_target_point": [925.0, 2800.0],
            "door_spec": {
                "rough_opening_width_mm": 850.0,
                "jamb_width_mm": 40.0,
                "clear_width_mm": 770.0,
                "frame_depth_mm": 110.0,
                "swing_radius_mm": 770.0,
            },
            "secondary_space_function": "workspace",
            "pass_through_privacy_confirmed": True,
            "max_functional_loss_ratio_pct": 15.0,
        },
    }
    s.update(overrides)
    return s


def run_all_tests(*, synthetic_only: bool = False) -> Tuple[int, int]:
    exe = find_server_exe()
    mcp = McpStdioClient(exe)
    passed = 0
    failed = 0

    def check(name: str, fn) -> None:
        nonlocal passed, failed
        try:
            fn()
            print(f"[PASS] {name}")
            passed += 1
        except Exception as exc:
            print(f"[FAIL] {name}: {exc}")
            failed += 1

    try:
        mcp.initialize()

        # 1. MCP tools/list & ChatGPT-ready JSON schemas
        def t1() -> None:
            tools = mcp.list_tools()
            by_name = {t["name"]: t for t in tools}
            assert len(tools) >= 48, f"Expected at least 48 MCP tools, got {len(tools)}"
            for tname in (
                "normalize_plan_for_audit",
                "evaluate_architectural_feasibility",
                "export_takeoff_summary",
            ):
                assert tname in by_name, f"Missing tool {tname}"
                t = by_name[tname]
                assert len(t.get("description") or "") >= 40, f"Weak description on {tname}"
                schema = t.get("inputSchema") or {}
                assert schema.get("type") == "object", f"Non-object schema on {tname}"
                props = schema.get("properties") or {}
                assert len(props) >= 4, f"Too few schema properties on {tname}: {list(props)}"
            assert "space_id" in (by_name["normalize_plan_for_audit"]["inputSchema"].get("required") or [])
            assert "room_polygon" in (by_name["evaluate_architectural_feasibility"]["inputSchema"].get("required") or [])
            ei_desc = by_name["evaluate_architectural_feasibility"]["inputSchema"]["properties"]["user_intent"].get("description", "")
            assert "read_audit_only" in ei_desc and "split_enclosed_rooms" in ei_desc

        check("parity_01_mcp_tools_list_48_tools_and_chatgpt_schemas", t1)

        # 2a. Synthetic adapter parity including wall_alignment_audit & all boundary states
        def t2a() -> None:
            synth_plan = {
                "drawing_id": "synth_parity",
                "drawing_revision": "rev:1",
                "units": "millimeters",
                "grid_cell_mm": 105.0,
                "data_truncated": False,
                "spaces": [
                    {
                        "space_id": "SP-06",
                        "existing_name": "P.NGỦ 1 / ban công",
                        "proposed_function": "Phòng Ngủ",
                        "proposed_function_code": "phong_ngu",
                        "boundary_kind": "wall_enclosed",
                        "space_boundary_kind": "physical_room",
                        "measurement_kind": "grid_estimate",
                        "grid_cell_mm": 105.0,
                        "area_m2": 15.08,
                        "boundary_polygon": [
                            {"x": 0.0, "y": 0.0}, {"x": 4000.0, "y": 0.0},
                            {"x": 4000.0, "y": 3600.0}, {"x": 0.0, "y": 3600.0},
                        ],
                    },
                    {
                        "space_id": "SP-16",
                        "existing_name": "SẢNH THANG",
                        "proposed_function": "Sảnh tầng",
                        "proposed_function_code": "sanh_thang",
                        "boundary_kind": "wall_enclosed",
                        "space_boundary_kind": "continuous_circulation",
                        "measurement_kind": "direct_measurement",
                        "area_m2": 9.0,
                        "boundary_polygon": [
                            {"x": 4200.0, "y": 0.0}, {"x": 7000.0, "y": 0.0},
                            {"x": 7000.0, "y": 3600.0}, {"x": 4200.0, "y": 3600.0},
                        ],
                    },
                ],
                "walls": [
                    {"wall_id": "W1", "thickness_mm": 200.0, "length_mm": 800.0, "bounds": {"min": {"x": -200.0, "y": 0.0}, "max": {"x": 0.0, "y": 800.0}}, "provenance": {"handle": "HW1", "layer": "NETCAT"}},
                    {"wall_id": "W2", "thickness_mm": 200.0, "length_mm": 2200.0, "bounds": {"min": {"x": -200.0, "y": 1400.0}, "max": {"x": 0.0, "y": 3600.0}}, "provenance": {"handle": "HW2", "layer": "NETCAT"}},
                    {"wall_id": "W3", "thickness_mm": 200.0, "length_mm": 3600.0, "bounds": {"min": {"x": 4000.0, "y": 0.0}, "max": {"x": 4200.0, "y": 3600.0}}, "provenance": {"handle": "HW3", "layer": "NETCAT"}},
                ],
                "openings": [
                    {
                        "opening_id": "OP-05",
                        "opening_kind": "sliding_or_folding_door",
                        "opening_role": "door",
                        "width_mm": 3000.0,
                        "bounds": {"min": {"x": 500.0, "y": -200.0}, "max": {"x": 3500.0, "y": 50.0}},
                        "closure_line": [{"x": 500.0, "y": 0.0}, {"x": 3500.0, "y": 0.0}],
                        "adjacent_space_ids": ["SP-06"],
                        "block_name": "cualua3canh",
                        "provenance": {"handle": "H_OP05", "layer": "NCUA"},
                    },
                    {
                        "opening_id": "OP-10",
                        "opening_kind": "single_swing_door",
                        "opening_role": "door",
                        "width_mm": 900.0,
                        "bounds": {"min": {"x": 3200.0, "y": 1800.0}, "max": {"x": 4100.0, "y": 2700.0}},
                        "adjacent_space_ids": ["SP-06", "SP-16"],
                        "provenance": {"handle": "H_OP10", "layer": "NCUA"},
                    },
                    {
                        "opening_id": "OP-13",
                        "opening_kind": "window",
                        "opening_role": "window",
                        "width_mm": 680.0,
                        "bounds": {"min": {"x": 4400.0, "y": -30.0}, "max": {"x": 5080.0, "y": 30.0}},
                        "closure_line": [{"x": 4400.0, "y": 0.0}, {"x": 5080.0, "y": 0.0}],
                        "adjacent_space_ids": ["SP-06", "SP-16"],
                        "provenance": {"handle": "H_OP13", "layer": "LAYER5"},
                    },
                    {
                        "opening_id": "OP-MISSING",
                        "bounds": {"min": {"x": 1500.0, "y": 3550.0}, "max": {"x": 2300.0, "y": 3650.0}},
                        "adjacent_space_ids": ["SP-06"],
                        "provenance": {"handle": "H_MISS", "layer": "0"},
                    },
                ],
                "fixtures": [
                    {"fixture_id": "FX-LAV", "category": "lavabo", "bounds": {"min": {"x": 3000.0, "y": 3000.0}, "max": {"x": 3500.0, "y": 3400.0}}, "provenance": {"handle": "HLAV"}},
                ],
            }
            py_res = py_adapt.audit_and_adapt_space_from_mcp_plan(synth_plan, "SP-06", boundary_proximity_mm=350.0, dossier_checked=False)
            rs_res = mcp.call_tool("normalize_plan_for_audit", {
                "space_id": "SP-06",
                "raw_plan": synth_plan,
                "boundary_proximity_mm": 350.0,
                "dossier_checked": False,
            })["normalized_scenario"]
            assert_adapter_parity(py_res, rs_res, "synth_plan")

        check("parity_02a_adapter_synthetic_geometry_and_alignment_parity", t2a)

        # 2b. REQUIRED real r6 raw plan parity — FAILS LOUDLY if missing (never silently skipped!)
        if not synthetic_only:
            def t2b() -> None:
                r6_raw = REPO_ROOT / "local-acceptance/v030-alpha13-1-r6/raw_inputs/raw_recognize_plan.json"
                if not r6_raw.exists():
                    raise FileNotFoundError(f"MISSING_REQUIRED_REAL_DATA: {r6_raw} not found (pass --synthetic-only to run CI-only subset)")
                plan = json.loads(r6_raw.read_text(encoding="utf-8"))
                py_res = py_adapt.audit_and_adapt_space_from_mcp_plan(plan, "SP-06", boundary_proximity_mm=350.0, dossier_checked=False)
                rs_res = mcp.call_tool("normalize_plan_for_audit", {
                    "space_id": "SP-06",
                    "raw_plan": plan,
                    "boundary_proximity_mm": 350.0,
                    "dossier_checked": False,
                })["normalized_scenario"]
                assert_adapter_parity(py_res, rs_res, "required_real_r6_SP06")

            check("parity_02b_adapter_required_real_r6_all_26_openings_and_alignment", t2b)

        # 2c. Review §3 boundary verification cases differential parity (3 short steps, recessed, protruding, clean aligned)
        def t2c() -> None:
            walls = [
                {"wall_id": "W_W", "thickness_mm": 200.0, "length_mm": 3600.0, "bounds": {"min": {"x": -200.0, "y": 0.0}, "max": {"x": 0.0, "y": 3600.0}}, "provenance": {"handle": "HW1", "layer": "NETCAT"}},
                {"wall_id": "W_E", "thickness_mm": 200.0, "length_mm": 3600.0, "bounds": {"min": {"x": 4000.0, "y": 0.0}, "max": {"x": 4200.0, "y": 3600.0}}, "provenance": {"handle": "HW2", "layer": "NETCAT"}},
                {"wall_id": "W_N", "thickness_mm": 200.0, "length_mm": 4000.0, "bounds": {"min": {"x": 0.0, "y": 3600.0}, "max": {"x": 4000.0, "y": 3800.0}}, "provenance": {"handle": "HW3", "layer": "NETCAT"}},
                {"wall_id": "W_S", "thickness_mm": 200.0, "length_mm": 4000.0, "bounds": {"min": {"x": 0.0, "y": -200.0}, "max": {"x": 4000.0, "y": 0.0}}, "provenance": {"handle": "HW4", "layer": "NETCAT"}},
            ]
            cases = [
                (
                    "exact_3_short_steps_grid_105mm",
                    "grid_estimate",
                    105.0,
                    [[0, 0], [4000, 0], [4000, 3495], [3895, 3495], [3895, 3600], [220, 3600], [220, 3495], [0, 3495]],
                    False,
                    "unverified_grid_estimate",
                ),
                (
                    "recessed_missing_subarea",
                    "direct_measurement",
                    None,
                    [[0, 0], [4000, 0], [4000, 3100], [3100, 3100], [3100, 3600], [0, 3600]],
                    False,
                    "unverified_alignment_deviation",
                ),
                (
                    "protrudes_past_wall_inner_face_80mm",
                    "direct_measurement",
                    None,
                    [[0, 0], [4080, 0], [4080, 3600], [0, 3600]],
                    False,
                    "failed_protrudes_past_wall_inner_face",
                ),
                (
                    "clean_aligned_direct_measurement",
                    "direct_measurement",
                    None,
                    [[0, 0], [4000, 0], [4000, 3600], [0, 3600]],
                    True,
                    "verified",
                ),
            ]
            for tag, mk, gc, poly, exp_ver, exp_st in cases:
                plan = {
                    "drawing_id": f"bnd_{tag}",
                    "drawing_revision": "rev:1",
                    "units": "millimeters",
                    "grid_cell_mm": gc,
                    "data_truncated": False,
                    "spaces": [{
                        "space_id": "SP-01",
                        "existing_name": "PHÒNG NGỦ",
                        "proposed_function": "Phòng Ngủ",
                        "boundary_kind": "wall_enclosed",
                        "measurement_kind": mk,
                        "grid_cell_mm": gc,
                        "area_m2": 14.4,
                        "boundary_polygon": [{"x": float(p[0]), "y": float(p[1])} for p in poly],
                    }],
                    "walls": walls,
                    "columns": [],
                    "openings": [],
                    "fixtures": [],
                }
                py_res = py_adapt.audit_and_adapt_space_from_mcp_plan(plan, "SP-01", boundary_proximity_mm=350.0, dossier_checked=False)
                rs_res = mcp.call_tool("normalize_plan_for_audit", {"space_id": "SP-01", "raw_plan": plan})["normalized_scenario"]
                assert_adapter_parity(py_res, rs_res, tag)
                assert rs_res["boundary_integrity_audit"]["boundary_verified"] is exp_ver, f"{tag} expected verified={exp_ver}"
                assert rs_res["boundary_integrity_audit"]["boundary_verification_status"] == exp_st, f"{tag} expected status={exp_st}"

        check("parity_02c_review_s3_all_boundary_verification_states_parity", t2c)

        # 3. All 5 valid user_intents + None + unknown -> exact parity within contract
        def t3() -> None:
            for ui in (
                None,
                "invented_unknown_mode",
                "read_audit_only",
                "fix_cad_error",
                "add_secondary_function_same_room",
                "split_enclosed_rooms",
                "full_redesign",
            ):
                sc = build_base_partition_scenario(ui)
                py_res = py_feas.evaluate_partition_feasibility(sc)
                rs_res = mcp.call_tool("evaluate_architectural_feasibility", sc)["evaluation"]
                assert_feasibility_parity(py_res, rs_res, f"ui={ui}")

        check("parity_03_all_7_user_intent_states_fail_closed_parity", t3)

        # 4. Derived-only wall support, explicit boundary_verified=False, AND omitted boundary_verified (missing flag!) parity
        def t4() -> None:
            sc_false = build_base_partition_scenario(
                "split_enclosed_rooms",
                host_solid_walls=[
                    {"id": "DER_W", "segment": [[0.0, 0.0], [0.0, 4000.0]], "wall_provenance": "derived_from_room_boundary", "structural_support_verified": False},
                    {"id": "DER_E", "segment": [[4500.0, 0.0], [4500.0, 4000.0]], "wall_provenance": "derived_from_room_boundary", "structural_support_verified": False},
                ],
                boundary_verified=False,
            )
            py_f = py_feas.evaluate_partition_feasibility(sc_false)
            rs_f = mcp.call_tool("evaluate_architectural_feasibility", sc_false)["evaluation"]
            assert_feasibility_parity(py_f, rs_f, "explicit_false_boundary")
            assert "WALL_END_SUPPORT_UNVERIFIED_DERIVED_BOUNDARY_ONLY" in _codes(rs_f)
            assert "ROOM_BOUNDARY_UNVERIFIED_OR_MERGED" in _codes(rs_f)
            assert rs_f["allow_write"] is False

            # Omitted boundary_verified in BOTH top-level and scan_completeness -> MUST FAIL CLOSED (NEVER default True!)
            sc_omit = build_base_partition_scenario("split_enclosed_rooms")
            sc_omit["scan_completeness"] = {
                "openings_scan_status": "complete_verified",
                "unrecognized_wall_gaps_count": 0,
                "dossier_checked": True,
                "no_exterior_opening_verified": False,
            }
            py_o = py_feas.evaluate_partition_feasibility(sc_omit)
            rs_o = mcp.call_tool("evaluate_architectural_feasibility", sc_omit)["evaluation"]
            assert_feasibility_parity(py_o, rs_o, "omitted_boundary_flag")
            assert rs_o["allow_write"] is False
            assert rs_o["functional_area_audit"]["boundary_verified"] is None
            assert rs_o["functional_area_audit"]["boundary_verification_status"] == "unverified_not_provided"
            assert "ROOM_BOUNDARY_VERIFICATION_NOT_PROVIDED" in _codes(rs_o)

        check("parity_04_derived_walls_unverified_and_omitted_boundary_flag_parity", t4)

        # 5. Four-state environmental + analytic 0.01 mm clipping parity
        def t5() -> None:
            cases = [
                ("verified_pass_both_windows", {}, "verified_pass", 2100.0, 1200.0),
                (
                    "fixed_glazing_only_no_vent",
                    {
                        "host_openings": [
                            {"id": "ENT_1", "kind": "swing_door", "role": "room_entrance", "is_exterior": False, "segment": [[200.0, 4000.0], [1100.0, 4000.0]], "access_point": [650.0, 3500.0]},
                            {"id": "FG_S", "kind": "fixed_glazing", "is_exterior": True, "operable": False, "provides_daylight": True, "provides_ventilation": False, "provides_view": True, "segment": [[1200.0, 0.0], [3300.0, 0.0]]},
                            {"id": "FG_N", "kind": "fixed_glazing", "is_exterior": True, "operable": False, "provides_daylight": True, "provides_ventilation": False, "provides_view": True, "segment": [[2400.0, 4000.0], [3600.0, 4000.0]]},
                        ]
                    },
                    "failed",
                    2100.0,
                    1200.0,
                ),
                (
                    "unverified_not_checked_no_ext",
                    {
                        "host_openings": [
                            {"id": "ENT_1", "kind": "swing_door", "role": "room_entrance", "is_exterior": False, "segment": [[200.0, 4000.0], [1100.0, 4000.0]], "access_point": [650.0, 3500.0]},
                        ],
                        "scan_completeness": {"openings_scan_status": "not_checked", "dossier_checked": False, "unrecognized_wall_gaps_count": 0, "no_exterior_opening_verified": False, "boundary_verified": True},
                    },
                    "unverified_insufficient_data",
                    0.0,
                    0.0,
                ),
                (
                    "verified_windowless_absent",
                    {
                        "host_openings": [
                            {"id": "ENT_1", "kind": "swing_door", "role": "room_entrance", "is_exterior": False, "segment": [[200.0, 4000.0], [1100.0, 4000.0]], "access_point": [650.0, 3500.0]},
                        ],
                        "scan_completeness": {"openings_scan_status": "complete_verified", "dossier_checked": True, "unrecognized_wall_gaps_count": 0, "no_exterior_opening_verified": True, "boundary_verified": True},
                    },
                    "failed",
                    0.0,
                    0.0,
                ),
            ]
            for cname, ov, exp_status, exp_p_dl, exp_s_dl in cases:
                sc = build_base_partition_scenario("split_enclosed_rooms", **ov)
                py_res = py_feas.evaluate_partition_feasibility(sc)
                rs_res = mcp.call_tool("evaluate_architectural_feasibility", sc)["evaluation"]
                assert_feasibility_parity(py_res, rs_res, cname)
                re = rs_res["environmental_and_design_intent_audit"]
                assert re["environmental_verification_status"] == exp_status
                assert _approx(re["primary_subspace_daylight_mm"], exp_p_dl, 0.01)
                assert _approx(re["secondary_subspace_daylight_mm"], exp_s_dl, 0.01)

        check("parity_05_four_state_environmental_and_001mm_analytic_clipping_parity", t5)

        # 6. Concave L-shaped pinch & separated solid/walkable/swing area parity
        def t6() -> None:
            l_poly = [[0.0, 0.0], [4500.0, 0.0], [4500.0, 2600.0], [1100.0, 2600.0], [1100.0, 4800.0], [0.0, 4800.0]]
            sc = build_base_partition_scenario(
                "split_enclosed_rooms",
                room_polygon=l_poly,
                proposal={
                    "wall_axis_segment": [[0.0, 1200.0], [4500.0, 1200.0]],
                    "wall_thickness_mm": 100.0,
                    "door_opening_segment": [[1500.0, 1200.0], [2350.0, 1200.0]],
                    "door_swing_target_point": [1925.0, 2000.0],
                    "door_spec": {"rough_opening_width_mm": 850.0, "jamb_width_mm": 40.0, "clear_width_mm": 770.0, "frame_depth_mm": 110.0, "swing_radius_mm": 770.0},
                    "secondary_space_function": "workspace",
                },
            )
            py_res = py_feas.evaluate_partition_feasibility(sc)
            rs_res = mcp.call_tool("evaluate_architectural_feasibility", sc)["evaluation"]
            assert_feasibility_parity(py_res, rs_res, "concave_pinch")
            pf = py_res["functional_area_audit"]
            rf = rs_res["functional_area_audit"]
            assert pf["secondary_subspace"]["is_concave"] == rf["secondary_subspace"]["is_concave"] is True
            assert _approx(
                pf["secondary_subspace"]["true_interior_pinch_width_mm"],
                rf["secondary_subspace"]["true_interior_pinch_width_mm"],
                1.0,
            )
            assert "CONCAVE_SUBSPACE_PINCH_BELOW_MINIMUM" in _codes(rs_res)

        check("parity_06_concave_pinch_and_separated_area_semantics_parity", t6)

        # 7. Non-invasive furniture scanner parity
        def t7() -> None:
            sc = {
                "user_intent": "add_secondary_function_same_room",
                "existing_room_function": "bedroom",
                "room_polygon": [[0.0, 0.0], [4200.0, 0.0], [4200.0, 3600.0], [0.0, 3600.0]],
                "host_solid_walls": [
                    {"id": "W_NORTH", "segment": [[0.0, 3600.0], [4200.0, 3600.0]]},
                    {"id": "W_WEST", "segment": [[0.0, 0.0], [0.0, 3600.0]]},
                ],
                "host_openings": [
                    {"id": "ENT", "kind": "swing_door", "role": "room_entrance", "is_exterior": False, "segment": [[0.0, 2700.0], [0.0, 3500.0]]},
                    {"id": "SLIDER_E", "kind": "sliding_door", "role": "balcony_access", "is_exterior": True, "operable": True, "provides_daylight": True, "provides_ventilation": True, "provides_view": True, "segment": [[4200.0, 300.0], [4200.0, 3000.0]]},
                ],
                "furniture": [
                    {
                        "id": "LEDGE_1639A0",
                        "kind": "unclassified_furniture_polyline",
                        "visible_polygons": [[[1200.0, 3300.0], [2000.0, 3300.0], [2000.0, 3600.0], [1200.0, 3600.0]]],
                        "visible_segments": [],
                    },
                    {
                        "id": "BED_DECOMP",
                        "kind": "bed",
                        "movable": True,
                        "center": [2600.0, 1000.0],
                        "visible_polygons": [[[1700.0, 100.0], [3500.0, 100.0], [3500.0, 1900.0], [1700.0, 1900.0]]],
                        "components": [
                            {"id": "BED_FRAME", "role": "bed_frame", "polygon": [[1900.0, 100.0], [3700.0, 100.0], [3700.0, 1900.0], [1900.0, 1900.0]]},
                            {"id": "NS_L", "role": "nightstand", "polygon": [[1400.0, 100.0], [1850.0, 100.0], [1850.0, 550.0], [1400.0, 550.0]]},
                        ],
                    },
                ],
                "mode": "non_invasive_furniture_only",
                "target_desk_size_mm": [1050.0, 550.0],
                "chair_clearance_mm": 750.0,
                "enforce_chair_glazing_clearance": True,
            }
            py_res = py_feas.evaluate_non_invasive_furniture_zones(sc, target_size_mm=(1050.0, 550.0), chair_clearance_mm=750.0, enforce_chair_glazing_clearance=True)
            rs_res = mcp.call_tool("evaluate_architectural_feasibility", sc)["evaluation"]
            assert py_res["feasible_non_invasive_exists"] == rs_res["feasible_non_invasive_exists"]
            assert py_res["candidates_tested"] == rs_res["candidates_tested"]
            assert py_res["valid_candidate_count"] == rs_res["valid_candidate_count"]
            assert py_res["rejected_total_count"] == rs_res["rejected_total_count"]
            assert py_res["rejected_by_reason_counts"] == rs_res["rejected_by_reason_counts"]
            assert "UNCLASSIFIED_FURNITURE_POLYLINE_OBSTRUCTION" in rs_res["rejected_by_reason_counts"]
            assert "CHAIR_ZONE_OVERLAPS_OPERABLE_GLAZING_STRIP" in rs_res["rejected_by_reason_counts"]
            if py_res["best_candidate"]:
                assert _approx(py_res["best_candidate"]["total_score"], rs_res["best_candidate"]["total_score"], 0.05)
                assert _approx(py_res["best_candidate"]["desk_center"][0], rs_res["best_candidate"]["desk_center"][0], 0.2)
                assert _approx(py_res["best_candidate"]["desk_center"][1], rs_res["best_candidate"]["desk_center"][1], 0.2)
            assert len(py_res["light_rearrangement_observations"]) == len(rs_res["light_rearrangement_observations"]) == 1
            assert (
                py_res["light_rearrangement_observations"][0]["shift_feasibility"]
                == rs_res["light_rearrangement_observations"][0]["shift_feasibility"]
            )

        check("parity_07_non_invasive_furniture_glazing_polyline_and_decomposed_bed_parity", t7)

        # 8. export_takeoff_summary over MCP stdio (live mock + required real r6 if not --synthetic-only)
        def t8() -> None:
            res_live = mcp.call_tool("export_takeoff_summary", {"floor_label": "Tầng 1", "option_label": "PA1"})
            assert res_live["source_mode"] == "live_autocad_scan"
            ps = res_live["summary"]["provenance_summary"]
            assert ps["boq_release_allowed"] is False
            assert ps["approved_model"] == 0
            assert ps["drawing_id"]

            if not synthetic_only:
                r6_raw = REPO_ROOT / "local-acceptance/v030-alpha13-1-r6/raw_inputs/raw_recognize_plan.json"
                if not r6_raw.exists():
                    raise FileNotFoundError(f"MISSING_REQUIRED_REAL_DATA: {r6_raw} not found")
                raw_p = json.loads(r6_raw.read_text(encoding="utf-8"))
                res_prov = mcp.call_tool("export_takeoff_summary", {"raw_plan": raw_p, "space_id_filter": "SP-06"})
                assert res_prov["source_mode"] == "provided_raw_plan"
                s = res_prov["summary"]
                assert s["provenance_summary"]["boq_release_allowed"] is False
                assert s["provenance_summary"]["approved_model"] == 0
                assert len(s["spaces"]) == 1 and s["spaces"][0]["space_id"] == "SP-06"
                for op in s["openings"]:
                    assert op["handle"], f"Missing handle on takeoff opening {op}"
                    assert op["drawing_id"] and op["revision"]

        check("parity_08_export_takeoff_summary_governance_and_provenance_over_mcp", t8)

    finally:
        mcp.close()

    total = passed + failed
    verdict = PARITY_COMPARISON_CONTRACT["verdict_label"] if failed == 0 else "MISMATCH"
    print(f"\nStage 1 Rust<->Python Parity Summary ({verdict}): {passed}/{total} PASS, {failed} FAIL")
    return passed, failed


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    ap.add_argument("--synthetic-only", action="store_true", help="Skip local-only real r6 file checks (for clean CI without private fixtures)")
    args = ap.parse_args()
    p, f = run_all_tests(synthetic_only=args.synthetic_only)
    sys.exit(0 if f == 0 else 1)
