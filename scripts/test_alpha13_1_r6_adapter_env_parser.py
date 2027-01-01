#!/usr/bin/env python3
"""TDD Verification Suite for alpha.13.1-r6 (Independent Review r5 Remediation):
  1. Real MCP raw JSON schema adaptation (`opening_kind`, `opening_role`, `bounds`, `closure_line`,
     `provenance.handle`, `block_instance_path`, `door_assembly`, `door_metrics`):
     - OP-05 stays `sliding_door` (`sliding_or_folding_door`, `cualua3canh`, 3300 mm) with handle `1114718F`!
     - OP-08 (`11146C11`) and OP-10 (`11146BF0`) preserve source handles and interior roles!
     - OP-13 (`11146FCE`, `VK3`, `window`, `closure_line`) keeps window kind + handle + exact closure_line,
       and is REJECTED from SP-06 by geometry/wall-barrier audit rather than pulled in by ID alone!
  2. Rotated (37 deg), X-mirrored, and missing-field openings NEVER fabricate `swing_door`, `0 deg`, or `is_exterior=False`!
  3. Wall provenance separation: `verified_cad_wall_entity` vs `derived_from_room_boundary` (derived boundary alone
     NEVER satisfies structural solid wall-end support -> `WALL_END_SUPPORT_UNVERIFIED_DERIVED_BOUNDARY_ONLY`).
  4. Four strict environmental evidence cases:
     - (a) No window detected & dossier not checked -> `not_checked`/`unknown` (NEVER `absent`!), blocks write!
     - (b) Fixed glass window -> `daylight=present`, `ventilation=absent`, `failed`, blocks write!
     - (c) Verified windowless enclosure (`no_exterior_opening_verified=True`) -> `absent`, `failed`, blocks write!
     - (d) Verified operable exterior windows with evidence -> `verified_pass`, `pass=True`!
  5. Honest test-log parser (`scripts/parse_test_logs.py`) unit tests:
     - Adversarial `"7 PASS + 1 [A12-08] SKIP + trailing 8/8 PASS"` -> `passed=7, skipped=1, contradiction=True`!
     - `unittest`, standalone `[PASS]/[FAIL]/[ERROR]/[SKIP]`, `node:test`, and `cargo test` exact counts!
"""
from __future__ import annotations

import copy
import math
import sys
import unittest
from pathlib import Path

SCRIPTS_DIR = Path(__file__).resolve().parent
sys.path.insert(0, str(SCRIPTS_DIR))

import architectural_feasibility as af
import mcp_plan_adapter as mpa
import parse_test_logs as tlp
from test_alpha13_1_r4_architectural_reasoning import _make_clean_feasible_split_room


def _sample_real_mcp_plan_snippet() -> dict:
    """Verbatim anonymized raw schema snippet matching live AutoCAD 2026 `recognize_architectural_plan`
    output (with real `opening_kind`, `opening_role`, `bounds`, `closure_line`, `door_assembly`, `provenance.handle`)."""
    return {
        "data_truncated": False,
        "spaces": [
            {
                "space_id": "SP-06",
                "existing_name": "P,NGỦ CON 1 / ban công / bàn học",
                "proposed_function": "Phòng Ngủ",
                "proposed_function_code": "phong_ngu",
                "space_boundary_kind": "physical_room",
                "measurement_kind": "grid_estimate",
                "area_m2": 15.08,
                "boundary_polygon": [
                    {"x": -122002.5, "y": 43790.75},
                    {"x": -117269.7, "y": 43790.75},
                    {"x": -117269.7, "y": 45204.91},
                    {"x": -118602.5, "y": 45204.91},
                    {"x": -118602.5, "y": 47885.75},
                    {"x": -122002.5, "y": 47885.75},
                ],
                "adjacent_space_ids": ["SP-12", "SP-16"],
                "adjacent_opening_ids": ["OP-05", "OP-08", "OP-10", "OP-13"],
            },
            {
                "space_id": "SP-12",
                "existing_name": "WC03",
                "proposed_function": "Phòng vệ sinh (WC)",
                "proposed_function_code": "wc",
                "space_boundary_kind": "physical_room",
                "area_m2": 0.93,
                "boundary_polygon": [
                    {"x": -118529.7, "y": 46204.9},
                    {"x": -117269.7, "y": 46204.9},
                    {"x": -117269.7, "y": 46954.9},
                    {"x": -118529.7, "y": 46954.9},
                ],
            },
            {
                "space_id": "SP-16",
                "existing_name": "SẢNH THANG",
                "proposed_function": "Sảnh tầng / Giao thông thang",
                "proposed_function_code": "sanh_thang",
                "space_boundary_kind": "continuous_circulation",
                "area_m2": 6.58,
                "boundary_polygon": [
                    {"x": -117102.5, "y": 44210.75},
                    {"x": -113594.7, "y": 44210.75},
                    {"x": -113594.7, "y": 47675.75},
                    {"x": -117102.5, "y": 47675.75},
                ],
            },
        ],
        "walls": [
            {
                "wall_id": "WALL-10",
                "length_mm": 333.5,
                "thickness_mm": 199.7,
                "bounds": {"min": {"x": -117302.5, "y": 43961.5}, "max": {"x": -117102.5, "y": 44294.9}},
                "provenance": {"handle": "11146BF5", "layer": "NETCAT", "is_from_xref": False},
                "measurement_kind": "heuristic_estimate",
            },
            {
                "wall_id": "WALL-11",
                "length_mm": 3900.0,
                "thickness_mm": 200.0,
                "bounds": {"min": {"x": -122202.5, "y": 47854.9}, "max": {"x": -118702.5, "y": 48054.9}},
                "provenance": {"handle": "11146BF6", "layer": "NETCAT", "is_from_xref": False},
                "measurement_kind": "heuristic_estimate",
            },
            {
                "wall_id": "WALL-32",
                "length_mm": 583.4,
                "thickness_mm": 199.9,
                "bounds": {"min": {"x": -122202.5, "y": 43901.6}, "max": {"x": -122002.5, "y": 44484.9}},
                "provenance": {"handle": "11146C37", "layer": "NETCAT", "is_from_xref": False},
            },
            {
                "wall_id": "WALL-38",
                "length_mm": 1770.0,
                "thickness_mm": 202.0,
                "bounds": {"min": {"x": -122202.5, "y": 45084.9}, "max": {"x": -122000.5, "y": 46854.9}},
                "provenance": {"handle": "11146C65", "layer": "NETCAT", "is_from_xref": False},
            },
            {
                "wall_id": "WALL-33",
                "length_mm": 600.0,
                "thickness_mm": 200.0,
                "bounds": {"min": {"x": -122202.5, "y": 47454.9}, "max": {"x": -122002.5, "y": 48054.9}},
                "provenance": {"handle": "11146C38", "layer": "NETCAT", "is_from_xref": False},
            },
            {
                "wall_id": "WALL-34",
                "length_mm": 1001.0,
                "thickness_mm": 200.0,
                "bounds": {"min": {"x": -122202.5, "y": 43901.6}, "max": {"x": -121201.6, "y": 44113.8}},
                "provenance": {"handle": "11146C39", "layer": "NETCAT", "is_from_xref": False},
            },
            {
                "wall_id": "WALL-35",
                "length_mm": 802.4,
                "thickness_mm": 200.0,
                "bounds": {"min": {"x": -117904.3, "y": 43954.1}, "max": {"x": -117101.9, "y": 44163.9}},
                "provenance": {"handle": "11146C3A", "layer": "NETCAT", "is_from_xref": False},
            },
            {
                "wall_id": "WALL-26",
                "length_mm": 4400.0,
                "thickness_mm": 300.0,
                "bounds": {"min": {"x": -118602.5, "y": 45304.9}, "max": {"x": -117202.5, "y": 47954.9}},
                "provenance": {"handle": "11146C16", "layer": "NETCAT", "is_from_xref": False},
            },
        ],
        "openings": [
            {
                "opening_id": "OP-05",
                "opening_kind": "sliding_or_folding_door",
                "opening_role": "door",
                "block_name": "cualua3canh",
                "width_mm": 3300.0,
                "depth_mm": 100.0,
                "bounds": {"min": {"x": -121202.83, "y": 43627.23}, "max": {"x": -117901.85, "y": 44054.12}},
                "center": {"x": -119552.34, "y": 43840.67},
                "door_assembly": {"assembly_kind": "four_leaf_door", "leaf_count": 4, "operation_type": "sliding", "overall_width_mm": 3300.0},
                "door_metrics": {"opening_width_mm": 3300.0, "frame_depth_mm": 100.0},
                "adjacent_space_ids": ["SP-06"],
                "project_mark": "Đ5",
                "mark_source_handle": "111470C9",
                "provenance": {"block_name": "cualua3canh", "handle": "1114718F", "is_from_xref": False, "layer": "0"},
            },
            {
                "opening_id": "OP-08",
                "opening_kind": "single_swing_door",
                "opening_role": "door",
                "block_name": "sdd",
                "width_mm": 799.6,
                "bounds": {"min": {"x": -118502.50, "y": 45208.62}, "max": {"x": -117722.50, "y": 46008.24}},
                "center": {"x": -118112.50, "y": 45608.43},
                "door_assembly": {"assembly_kind": "single_swing_door", "leaf_count": 1, "operation_type": "swing", "overall_width_mm": 799.6},
                "door_metrics": {"opening_width_mm": 799.6, "clear_width_mm": 703.4, "frame_depth_mm": 96.3},
                "adjacent_space_ids": ["SP-06", "SP-12", "SP-16"],
                "project_mark": "Đv",
                "mark_source_handle": "111470A5",
                "provenance": {"block_name": "sdd", "handle": "11146C11", "is_from_xref": False, "layer": "NCUA"},
            },
            {
                "opening_id": "OP-10",
                "opening_kind": "single_swing_door",
                "opening_role": "door",
                "block_name": "cdi",
                "width_mm": 1002.9,
                "bounds": {"min": {"x": -118119.67, "y": 44294.92}, "max": {"x": -117116.79, "y": 45204.92}},
                "center": {"x": -117618.23, "y": 44749.92},
                "door_assembly": {"assembly_kind": "single_swing_door", "leaf_count": 1, "operation_type": "swing", "overall_width_mm": 1002.9},
                "door_metrics": {"opening_width_mm": 1002.9, "frame_depth_mm": 185.7},
                "adjacent_space_ids": ["SP-06", "SP-16"],
                "provenance": {"block_name": "cdi", "handle": "11146BF0", "is_from_xref": False, "layer": "NCUA"},
            },
            {
                "opening_id": "OP-13",
                "opening_kind": "window",
                "opening_role": "window",
                "width_mm": 680.0,
                "bounds": {"min": {"x": -116841.32, "y": 43867.09}, "max": {"x": -116160.76, "y": 43925.40}},
                "center": {"x": -116501.04, "y": 43896.25},
                "closure_line": [{"x": -116921.01, "y": 43891.11}, {"x": -116081.07, "y": 43901.38}],
                "door_assembly": {"assembly_kind": "window", "operation_type": "unknown", "overall_width_mm": 680.0},
                "adjacent_space_ids": ["SP-06", "SP-16"],
                "project_mark": "VK3",
                "mark_source_handle": "111470E1",
                "provenance": {"handle": "11146FCE", "is_from_xref": False, "layer": "LAYER5"},
            },
        ],
        "fixtures": [
            {
                "fixture_id": "FIX-34",
                "fixture_kind": "lavabo",
                "bounds": {"min": {"x": -117610.16, "y": 45497.80}, "max": {"x": -117232.50, "y": 46019.36}},
                "provenance": {"handle": "11146C25", "layer": "FURNITURE"},
            }
        ],
    }


class TestAlpha131R6AdapterEnvAndParser(unittest.TestCase):
    def test_r6_01_real_raw_mcp_schema_preserves_op05_sliding_handles_and_rejects_outside_op13(self):
        raw_plan = _sample_real_mcp_plan_snippet()
        adapted = mpa.audit_and_adapt_space_from_mcp_plan(raw_plan, "SP-06", dossier_checked=False)

        by_id = {op["id"]: op for op in adapted["accepted_openings"]}
        ledger = {row["opening_id"]: row for row in adapted["opening_audit_ledger"]}

        # OP-05 MUST remain sliding_door (NEVER swing_door!) and preserve handle 1114718F + block cualua3canh + 3300 mm!
        self.assertIn("OP-05", by_id)
        op5 = by_id["OP-05"]
        self.assertEqual(op5["kind"], "sliding_door")
        self.assertEqual(op5["raw_opening_kind"], "sliding_or_folding_door")
        self.assertEqual(op5["operation_type"], "sliding")
        self.assertEqual(op5["block_name"], "cualua3canh")
        self.assertAlmostEqual(op5["width_mm"], 3300.0, delta=1.0)
        self.assertEqual(op5["source_handles"], ["1114718F"])
        self.assertTrue(op5["is_exterior"])
        self.assertTrue(op5["provides_daylight"])
        self.assertTrue(op5["provides_ventilation"])
        self.assertEqual(op5["geometry_source"], "mcp_bounds_elongated_axis")

        # OP-08 and OP-10 MUST preserve their provenance handles (11146C11 & 11146BF0) and interior roles!
        self.assertEqual(by_id["OP-08"]["source_handles"], ["11146C11"])
        self.assertEqual(by_id["OP-08"]["kind"], "swing_door")
        self.assertFalse(by_id["OP-08"]["is_exterior"])
        self.assertEqual(by_id["OP-10"]["source_handles"], ["11146BF0"])
        self.assertEqual(by_id["OP-10"]["kind"], "swing_door")
        self.assertEqual(by_id["OP-10"]["role"], "room_entrance")
        self.assertFalse(by_id["OP-10"]["is_exterior"])

        # OP-13 (window VK3, handle 11146FCE) is linked by ID to SP-06 BUT sits East of WALL-10 -> MUST BE REJECTED!
        self.assertNotIn("OP-13", by_id, "OP-13 lies outside SP-06 across WALL-10 and must NOT be pulled in by ID alone!")
        self.assertEqual(ledger["OP-13"]["decision"], "rejected_linked_id_but_geometrically_outside")
        self.assertEqual(ledger["OP-13"]["source_handles"], ["11146FCE"])
        self.assertEqual(ledger["OP-13"]["adapted_kind"], "window")
        self.assertEqual(ledger["OP-13"]["geometry_source"], "mcp_closure_line")

        # Boundary audit MUST detect BOTH unrecognized West wall 600 mm gaps AND balcony/bedroom label merge!
        ba = adapted["boundary_integrity_audit"]
        self.assertFalse(ba["boundary_verified"])
        self.assertTrue(ba["balcony_label_in_bedroom"])
        self.assertGreaterEqual(len(ba["unrecognized_wall_gaps"]), 2, f"Expected 2 West 600 mm gaps, got: {ba['unrecognized_wall_gaps']}")
        self.assertEqual(adapted["scan_completeness"]["openings_scan_status"], "incomplete_or_unverified")

    def test_r6_02_rotated_mirrored_and_missing_field_openings_never_fabricate_defaults(self):
        # 1. Rotated 37 deg closure_line window -> exact angle ~37 deg & length ~1200 mm
        rad = math.radians(37.0)
        p0 = {"x": 1000.0, "y": 2000.0}
        p1 = {"x": 1000.0 + 1200.0 * math.cos(rad), "y": 2000.0 + 1200.0 * math.sin(rad)}
        rot_op = mpa.adapt_mcp_opening({
            "opening_id": "OP_ROT37",
            "opening_kind": "window",
            "opening_role": "window",
            "closure_line": [p0, p1],
            "width_mm": 1200.0,
            "provenance": {"handle": "H_ROT", "block_instance_path": ["BLK_A", "H_ROT"]},
        })
        self.assertEqual(rot_op["kind"], "window")
        self.assertEqual(rot_op["geometry_source"], "mcp_closure_line")
        self.assertEqual(rot_op["orientation_status"], "measured_exact")
        self.assertAlmostEqual(rot_op["orientation_angle_deg"], 37.0, delta=0.1)
        self.assertEqual(rot_op["source_handles"], ["H_ROT"])
        self.assertEqual(rot_op["block_instance_path"], ["BLK_A", "H_ROT"])
        # Exterior not verified when isolated without plan/spaces -> daylight/ventilation MUST be None (unknown)!
        self.assertIsNone(rot_op["is_exterior"])
        self.assertIsNone(rot_op["provides_ventilation"])

        # 2. X-mirrored closure_line (angle = 180 - 37 = 143 deg)
        mir_op = mpa.adapt_mcp_opening({
            "opening_id": "OP_MIRX",
            "opening_kind": "sliding_or_folding_door",
            "closure_line": [{"x": -p0["x"], "y": p0["y"]}, {"x": -p1["x"], "y": p1["y"]}],
            "provenance": {"handle": "H_MIR"},
        })
        self.assertEqual(mir_op["kind"], "sliding_door")
        self.assertAlmostEqual(mir_op["orientation_angle_deg"], 143.0, delta=0.1)

        # 3. Missing opening_kind, missing role, missing closure_line, square bounds, missing angle_deg ->
        #    NEVER default to swing_door, room_entrance, 0 deg, or is_exterior=False!
        sparse_op = mpa.adapt_mcp_opening({
            "opening_id": "OP_MISSING_FIELDS",
            "bounds": {"min": {"x": 500.0, "y": 500.0}, "max": {"x": 1400.0, "y": 1400.0}},
            "center": {"x": 950.0, "y": 950.0},
            "width_mm": 900.0,
            "provenance": {"handle": "H_SPARSE"},
        })
        self.assertEqual(sparse_op["kind"], "unverified_opening")
        self.assertEqual(sparse_op["role"], "unverified")
        self.assertIsNone(sparse_op["is_exterior"])
        self.assertIsNone(sparse_op["provides_daylight"])
        self.assertIsNone(sparse_op["provides_ventilation"])
        self.assertIsNone(sparse_op["segment"])
        self.assertEqual(sparse_op["orientation_status"], "unverified_missing_orientation")
        self.assertIsNone(sparse_op["orientation_angle_deg"])
        self.assertEqual(sparse_op["source_handles"], ["H_SPARSE"])

    def test_r6_03_verified_cad_walls_vs_derived_from_room_boundary_gate(self):
        # Clean feasible room, BUT mark host walls as derived_from_room_boundary (no CAD wall handles!) ->
        # MUST FAIL with WALL_END_SUPPORT_UNVERIFIED_DERIVED_BOUNDARY_ONLY!
        sc_der = _make_clean_feasible_split_room(user_intent="split_enclosed_rooms")
        for w in sc_der["host_solid_walls"]:
            w["wall_provenance"] = "derived_from_room_boundary"
            w["structural_support_verified"] = False
            w["source_handles"] = []
        res_der = af.evaluate_partition_feasibility(sc_der)
        self.assertFalse(res_der["feasible"])
        self.assertFalse(res_der["allow_write"])
        self.assertIn("WALL_END_SUPPORT_UNVERIFIED_DERIVED_BOUNDARY_ONLY", {r["code"] for r in res_der["rejection_reasons"]})

        # Contrast with verified CAD walls -> PASS!
        sc_ver = _make_clean_feasible_split_room(user_intent="split_enclosed_rooms")
        for i, w in enumerate(sc_ver["host_solid_walls"]):
            w["wall_provenance"] = "verified_cad_wall_entity"
            w["structural_support_verified"] = True
            w["source_handles"] = [f"H_WALL_{i}"]
        res_ver = af.evaluate_partition_feasibility(sc_ver)
        self.assertTrue(res_ver["feasible"], f"Verified CAD walls should pass: {res_ver['rejection_reasons']}")
        self.assertTrue(res_ver["allow_write"])

    def test_r6_04_four_strict_environmental_cases_unknown_not_checked_fixed_absent_verified(self):
        # Case 1: No window detected in recognition AND dossier not checked -> MUST be not_checked/unknown (NEVER absent!),
        #         MUST NOT report env pass=True, MUST block write!
        sc_unv = _make_clean_feasible_split_room(user_intent="split_enclosed_rooms", window_in_north=False, window_in_south=False)
        sc_unv["scan_completeness"] = {
            "openings_scan_status": "incomplete_or_unverified",
            "dossier_checked": False,
            "no_exterior_opening_verified": False,
            "unrecognized_wall_gaps_count": 2,
        }
        r_unv = af.evaluate_partition_feasibility(sc_unv)
        env1 = r_unv["environmental_and_design_intent_audit"]
        self.assertFalse(env1["pass"])
        self.assertEqual(env1["environmental_verification_status"], "unverified_insufficient_data")
        self.assertIn(env1["primary_subspace_env"]["daylight_status"], ("unknown", "not_checked"))
        self.assertIn(env1["secondary_subspace_env"]["ventilation_status"], ("unknown", "not_checked"))
        self.assertNotEqual(env1["primary_subspace_env"]["daylight_status"], "absent")
        self.assertFalse(r_unv["allow_write"])
        self.assertIn("ENVIRONMENTAL_DATA_UNVERIFIED_CANNOT_AUTHORIZE_WRITE", {r["code"] for r in r_unv["rejection_reasons"]})

        # Case 2: Fixed glass window -> daylight=present, ventilation=absent, status=failed, blocks write!
        sc_fix = _make_clean_feasible_split_room(user_intent="split_enclosed_rooms")
        for op in sc_fix["host_openings"]:
            if op["id"] == "WIN_NORTH":
                op["kind"] = "fixed_glass_window"
                op["operable"] = False
                op["provides_ventilation"] = False
        r_fix = af.evaluate_partition_feasibility(sc_fix)
        env2 = r_fix["environmental_and_design_intent_audit"]
        self.assertFalse(env2["pass"])
        self.assertEqual(env2["environmental_verification_status"], "failed")
        self.assertEqual(env2["secondary_subspace_env"]["daylight_status"], "present")
        self.assertEqual(env2["secondary_subspace_env"]["ventilation_status"], "absent")
        self.assertIn("SUBSPACE_LACKS_NATURAL_VENTILATION", {r["code"] for r in r_fix["rejection_reasons"]})

        # Case 3: Verified windowless enclosure (no_exterior_opening_verified=True) -> TRUE absent, status=failed, blocks write!
        sc_abs = _make_clean_feasible_split_room(user_intent="split_enclosed_rooms", window_in_north=False, window_in_south=False)
        sc_abs["scan_completeness"] = {
            "openings_scan_status": "complete_verified",
            "dossier_checked": True,
            "no_exterior_opening_verified": True,
            "unrecognized_wall_gaps_count": 0,
        }
        r_abs = af.evaluate_partition_feasibility(sc_abs)
        env3 = r_abs["environmental_and_design_intent_audit"]
        self.assertFalse(env3["pass"])
        self.assertEqual(env3["environmental_verification_status"], "failed")
        self.assertEqual(env3["primary_subspace_env"]["daylight_status"], "absent")
        self.assertEqual(env3["secondary_subspace_env"]["ventilation_status"], "absent")
        self.assertIn("SUBSPACE_LACKS_NATURAL_LIGHT_OR_VENTILATION", {r["code"] for r in r_abs["rejection_reasons"]})
        self.assertIn("SUBSPACE_LACKS_NATURAL_VENTILATION", {r["code"] for r in r_abs["rejection_reasons"]})

        # Case 4: Verified operable exterior windows on BOTH subspaces -> verified_pass & pass=True!
        sc_ok = _make_clean_feasible_split_room(user_intent="split_enclosed_rooms", window_in_north=True, window_in_south=True)
        sc_ok["scan_completeness"] = {
            "openings_scan_status": "complete_verified",
            "dossier_checked": True,
            "no_exterior_opening_verified": False,
            "unrecognized_wall_gaps_count": 0,
            "boundary_verified": True,
        }
        r_ok = af.evaluate_partition_feasibility(sc_ok)
        env4 = r_ok["environmental_and_design_intent_audit"]
        self.assertTrue(env4["pass"])
        self.assertEqual(env4["environmental_verification_status"], "verified_pass")
        self.assertEqual(env4["primary_subspace_env"]["ventilation_status"], "present")
        self.assertEqual(env4["secondary_subspace_env"]["ventilation_status"], "present")
        self.assertTrue(r_ok["allow_write"])

    def test_r6_05_test_log_parser_honestly_counts_pass_fail_error_skip_and_catches_fake_summary(self):
        # 1. Adversarial reproduction from r5 review: 7 PASS + 1 [A12-08] SKIP + misleading "8/8 PASS"
        adv_raw = "\n".join([
            "  [A12-01] PASS | t1",
            "  [A12-02] PASS | t2",
            "  [A12-03] PASS | t3",
            "  [A12-04] PASS | t4",
            "  [A12-05] PASS | t5",
            "  [A12-06] PASS | t6",
            "  [A12-07] PASS | t7",
            "  [A12-08] SKIP | Local Corpus-I gitignored files not present on this host",
            "",
            "ALPHA.12 P0.1-P0.6 SEMANTIC INTEGRITY SUITE: 8/8 PASS",
        ])
        p_adv = tlp.parse_python_script_log(adv_raw, exit_code=0)
        self.assertEqual(p_adv["passed"], 7)
        self.assertEqual(p_adv["skipped"], 1)
        self.assertEqual(p_adv["failed"], 0)
        self.assertEqual(p_adv["errors"], 0)
        self.assertEqual(p_adv["total"], 8)
        self.assertTrue(p_adv["summary_contradiction_detected"])

        # 2. Mixed standalone PASS + FAIL + ERROR + SKIP
        mix_raw = "\n".join([
            "[PASS] case 1",
            "[PASS] case 2",
            "[FAIL] case 3",
            "[ERROR] case 4",
            "[SKIP] case 5",
        ])
        p_mix = tlp.parse_python_script_log(mix_raw, exit_code=1)
        self.assertEqual((p_mix["passed"], p_mix["failed"], p_mix["errors"], p_mix["skipped"], p_mix["total"]), (2, 1, 1, 1, 5))

        # 3. Python unittest with failures, errors, and skipped
        ut_raw = "Ran 10 tests in 0.420s\n\nFAILED (failures=2, errors=1, skipped=3)\n"
        p_ut = tlp.parse_python_script_log(ut_raw, exit_code=1)
        self.assertEqual((p_ut["passed"], p_ut["failed"], p_ut["errors"], p_ut["skipped"], p_ut["total"]), (4, 2, 1, 3, 10))

        # 4. Node.js test runner with skipped and failed
        nd_raw = "ℹ tests 63\nℹ suites 10\nℹ pass 59\nℹ fail 1\nℹ cancelled 1\nℹ skipped 2\nℹ todo 0\n"
        p_nd = tlp.parse_node_test_log(nd_raw, exit_code=1)
        self.assertEqual((p_nd["passed"], p_nd["failed"], p_nd["errors"], p_nd["skipped"], p_nd["total"]), (59, 1, 1, 2, 63))

        # 5. Rust cargo test with ignored (NEVER counted as pass!)
        rs_raw = (
            "test result: ok. 12 passed; 0 failed; 2 ignored; 0 measured; 0 filtered out\n"
            "test result: FAILED. 5 passed; 1 failed; 1 ignored; 0 measured; 0 filtered out\n"
        )
        p_rs = tlp.parse_cargo_test_log(rs_raw, exit_code=101)
        self.assertEqual((p_rs["passed"], p_rs["failed"], p_rs["skipped"], p_rs["total"], p_rs["suites"]), (17, 1, 3, 21, 2))


        # 6. Embedded fraction inside a [PASS] line ("all 3/3 elements & 2/2 relations PASS") MUST NOT falsely trigger contradiction!
        emb_raw = "\n".join([
            "[PASS] P02-01: first check",
            "[PASS] P02-02: all 3/3 elements & 2/2 relations PASS",
            "",
            "ALL 2/2 CHECKS PASSED!",
        ])
        p_emb = tlp.parse_python_script_log(emb_raw, exit_code=0)
        self.assertEqual((p_emb["passed"], p_emb["failed"], p_emb["skipped"], p_emb["total"]), (2, 0, 0, 2))
        self.assertFalse(p_emb["summary_contradiction_detected"])


if __name__ == "__main__":
    unittest.main(verbosity=2)
