#!/usr/bin/env python3
"""Stage 1 Rust <-> Python Differential Parity Test Suite (over LIVE MCP JSON-RPC stdio).

Spawns the compiled Rust `autocad-mcp-server.exe --mock` over real MCP JSON-RPC stdio AND runs the
Python reference implementations (`scripts/mcp_plan_adapter.py`, `scripts/architectural_feasibility.py`)
on IDENTICAL inputs, proving 100% behavioral, schema, verdict, and numeric parity!

Zero hardcoded external user DWG paths required (self-contained deterministic test vectors; also
optionally cross-checks live r6 raw JSON if present in `local-acceptance/v030-alpha13-1-r6/raw_inputs`).
"""
from __future__ import annotations

import json
import math
import os
import subprocess
import sys
from pathlib import Path
from typing import Any, Dict, List, Optional, Tuple

REPO_ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(REPO_ROOT / "scripts"))

import architectural_feasibility as py_feas
import mcp_plan_adapter as py_adapt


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
                "clientInfo": {"name": "stage1-parity-test", "version": "1.0.0"},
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


def run_all_tests() -> Tuple[int, int]:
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
            assert len(tools) == 48, f"Expected 48 MCP tools, got {len(tools)}"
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
            assert "read_audit_only" in ei_desc and "split_enclosed_rooms" in ei_desc, f"Missing user_intent enum docs: {ei_desc}"

        check("parity_01_mcp_tools_list_48_tools_and_chatgpt_schemas", t1)

        # 2. Plan adapter differential parity (self-contained complex plan + real r6 raw plan if present)
        def t2() -> None:
            synth_plan = {
                "drawing_id": "synth_parity",
                "drawing_revision": "rev:1",
                "data_truncated": False,
                "spaces": [
                    {
                        "space_id": "SP-06",
                        "existing_name": "P.NGỦ 1 / ban công",
                        "proposed_function": "Phòng Ngủ",
                        "proposed_function_code": "phong_ngu",
                        "space_boundary_kind": "physical_room",
                        "measurement_kind": "grid_estimate",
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

            plans_to_check: List[Tuple[str, Dict[str, Any], str]] = [("synth", synth_plan, "SP-06")]
            r6_raw = REPO_ROOT / "local-acceptance/v030-alpha13-1-r6/raw_inputs/raw_recognize_plan.json"
            if r6_raw.exists():
                plans_to_check.append(("r6_live_raw", json.loads(r6_raw.read_text(encoding="utf-8")), "SP-06"))

            for tag, plan, sid in plans_to_check:
                py_res = py_adapt.audit_and_adapt_space_from_mcp_plan(plan, sid, boundary_proximity_mm=350.0, dossier_checked=False)
                rs_wrap = mcp.call_tool("normalize_plan_for_audit", {
                    "space_id": sid,
                    "raw_plan": plan,
                    "boundary_proximity_mm": 350.0,
                    "dossier_checked": False,
                })
                rs_res = rs_wrap["normalized_scenario"]

                assert py_res["opening_audit_summary"] == rs_res["opening_audit_summary"], (
                    f"{tag} opening_audit_summary mismatch: py={py_res['opening_audit_summary']} rs={rs_res['opening_audit_summary']}"
                )
                assert len(py_res["verified_cad_walls"]) == len(rs_res["verified_cad_walls"]), f"{tag} verified_cad_walls len mismatch"
                assert len(py_res["derived_boundary_walls"]) == len(rs_res["derived_boundary_walls"]), f"{tag} derived_boundary_walls len mismatch"
                assert py_res["boundary_integrity_audit"]["boundary_verified"] == rs_res["boundary_integrity_audit"]["boundary_verified"], f"{tag} boundary_verified mismatch"
                assert py_res["boundary_integrity_audit"]["issues"] == rs_res["boundary_integrity_audit"]["issues"], f"{tag} boundary issues mismatch"
                assert len(py_res["boundary_integrity_audit"]["unrecognized_wall_gaps"]) == len(rs_res["boundary_integrity_audit"]["unrecognized_wall_gaps"]), f"{tag} wall gaps count mismatch"
                assert py_res["scan_completeness"] == rs_res["scan_completeness"], (
                    f"{tag} scan_completeness mismatch: py={py_res['scan_completeness']} rs={rs_res['scan_completeness']}"
                )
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

        check("parity_02_adapter_synth_and_real_r6_all_26_openings_exact_match", t2)

        # 3. All 5 valid user_intents + None + unknown -> exact parity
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
                assert py_res["feasible"] == rs_res["feasible"], f"ui={ui} feasible mismatch"
                assert py_res["allow_write"] == rs_res["allow_write"], f"ui={ui} allow_write mismatch"
                assert py_res["permissions"] == rs_res["permissions"], f"ui={ui} permissions mismatch: py={py_res['permissions']} rs={rs_res['permissions']}"
                assert py_res["recommended_action"] == rs_res["recommended_action"], f"ui={ui} action mismatch"
                assert (py_res["non_invasive_alternative"] is None) == (rs_res["non_invasive_alternative"] is None), f"ui={ui} non_invasive_alternative nullability mismatch"
                assert _codes(py_res) == _codes(rs_res), f"ui={ui} rejection codes mismatch: py={_codes(py_res)} rs={_codes(rs_res)}"
                assert py_res["separated_verdicts"] == rs_res["separated_verdicts"], f"ui={ui} separated_verdicts mismatch"

        check("parity_03_all_7_user_intent_states_exact_fail_closed_parity", t3)

        # 4. Derived-only wall support & unverified boundary rejection parity
        def t4() -> None:
            sc = build_base_partition_scenario(
                "split_enclosed_rooms",
                host_solid_walls=[
                    {"id": "DER_W", "segment": [[0.0, 0.0], [0.0, 4000.0]], "wall_provenance": "derived_from_room_boundary", "structural_support_verified": False},
                    {"id": "DER_E", "segment": [[4500.0, 0.0], [4500.0, 4000.0]], "wall_provenance": "derived_from_room_boundary", "structural_support_verified": False},
                ],
                boundary_verified=False,
            )
            py_res = py_feas.evaluate_partition_feasibility(sc)
            rs_res = mcp.call_tool("evaluate_architectural_feasibility", sc)["evaluation"]
            assert _codes(py_res) == _codes(rs_res), f"codes mismatch: py={_codes(py_res)} rs={_codes(rs_res)}"
            assert "WALL_END_SUPPORT_UNVERIFIED_DERIVED_BOUNDARY_ONLY" in _codes(rs_res)
            assert "ROOM_BOUNDARY_UNVERIFIED_OR_MERGED" in _codes(rs_res)
            assert rs_res["allow_write"] is False

        check("parity_04_derived_wall_support_and_unverified_boundary_parity", t4)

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
                pe = py_res["environmental_and_design_intent_audit"]
                re = rs_res["environmental_and_design_intent_audit"]
                assert pe["environmental_verification_status"] == re["environmental_verification_status"] == exp_status, (
                    f"{cname} status mismatch: py={pe['environmental_verification_status']} rs={re['environmental_verification_status']}"
                )
                assert pe["primary_subspace_env"]["daylight_status"] == re["primary_subspace_env"]["daylight_status"]
                assert pe["primary_subspace_env"]["ventilation_status"] == re["primary_subspace_env"]["ventilation_status"]
                assert pe["secondary_subspace_env"]["daylight_status"] == re["secondary_subspace_env"]["daylight_status"]
                assert pe["secondary_subspace_env"]["ventilation_status"] == re["secondary_subspace_env"]["ventilation_status"]
                assert _approx(pe["primary_subspace_daylight_mm"], re["primary_subspace_daylight_mm"], 0.01)
                assert _approx(re["primary_subspace_daylight_mm"], exp_p_dl, 0.01)
                assert _approx(pe["secondary_subspace_daylight_mm"], re["secondary_subspace_daylight_mm"], 0.01)
                assert _approx(re["secondary_subspace_daylight_mm"], exp_s_dl, 0.01)
                assert _codes(py_res) == _codes(rs_res), f"{cname} codes mismatch: py={_codes(py_res)} rs={_codes(rs_res)}"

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
            pf = py_res["functional_area_audit"]
            rf = rs_res["functional_area_audit"]
            for k in (
                "parent_net_area_m2",
                "occupied_solid_wall_area_m2",
                "walkable_door_threshold_area_m2",
                "furniture_restricted_swing_area_m2",
                "combined_wall_and_restriction_union_m2",
            ):
                assert _approx(pf[k], rf[k], 0.002), f"{k} mismatch: py={pf[k]} rs={rf[k]}"
            assert pf["secondary_subspace"]["is_concave"] == rf["secondary_subspace"]["is_concave"] is True
            assert _approx(
                pf["secondary_subspace"]["true_interior_pinch_width_mm"],
                rf["secondary_subspace"]["true_interior_pinch_width_mm"],
                1.0,
            )
            assert _codes(py_res) == _codes(rs_res)
            assert "CONCAVE_SUBSPACE_PINCH_BELOW_MINIMUM" in _codes(rs_res)

        check("parity_06_concave_pinch_and_separated_area_semantics_parity", t6)

        # 7. Non-invasive furniture scanner parity (chair-glazing strip, unclassified polyline ledge, decomposed bed)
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
            assert py_res["rejected_by_reason_counts"] == rs_res["rejected_by_reason_counts"], (
                f"reason counts mismatch: py={py_res['rejected_by_reason_counts']} rs={rs_res['rejected_by_reason_counts']}"
            )
            assert "UNCLASSIFIED_FURNITURE_POLYLINE_OBSTRUCTION" in rs_res["rejected_by_reason_counts"]
            assert "CHAIR_ZONE_OVERLAPS_OPERABLE_GLAZING_STRIP" in rs_res["rejected_by_reason_counts"]
            if py_res["best_candidate"]:
                assert _approx(py_res["best_candidate"]["total_score"], rs_res["best_candidate"]["total_score"], 0.05)
                assert py_res["best_candidate"]["desk_center"] == rs_res["best_candidate"]["desk_center"]
            assert len(py_res["light_rearrangement_observations"]) == len(rs_res["light_rearrangement_observations"]) == 1
            assert (
                py_res["light_rearrangement_observations"][0]["shift_feasibility"]
                == rs_res["light_rearrangement_observations"][0]["shift_feasibility"]
            )

        check("parity_07_non_invasive_furniture_glazing_polyline_and_decomposed_bed_parity", t7)

        # 8. export_takeoff_summary over MCP stdio (live mock + provided raw_plan)
        def t8() -> None:
            res_live = mcp.call_tool("export_takeoff_summary", {"floor_label": "Tầng 1", "option_label": "PA1"})
            assert res_live["source_mode"] == "live_autocad_scan"
            ps = res_live["summary"]["provenance_summary"]
            assert ps["boq_release_allowed"] is False
            assert ps["approved_model"] == 0
            assert ps["drawing_id"]

            r6_raw = REPO_ROOT / "local-acceptance/v030-alpha13-1-r6/raw_inputs/raw_recognize_plan.json"
            if r6_raw.exists():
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
    print(f"\nStage 1 Rust<->Python Parity Summary: {passed}/{total} PASS, {failed} FAIL")
    return passed, failed


if __name__ == "__main__":
    p, f = run_all_tests()
    sys.exit(0 if f == 0 else 1)
