#!/usr/bin/env python3
"""Independent Remediation Verification Suite for alpha.13.1-r5 (Review_AutoCAD_MCP_alpha13_1_r4.md).

Verifies every P0 and P1 fix required by the r4 independent review:
  1. Fail-closed user_intent across evaluate_partition_feasibility AND evaluate_non_invasive_furniture_zones:
     - Missing / unknown user_intent -> blocked (USER_INTENT_MISSING_OR_UNKNOWN), ZERO design/furniture suggestions
     - read_audit_only & fix_cad_error -> blocked (USER_INTENT_FORBIDS_DESIGN_CHANGE), ZERO desk/shift/alternative
     - add_secondary_function_same_room when NO desk fits -> STILL blocked (USER_INTENT_DOES_NOT_AUTHORIZE_ROOM_SPLIT)
     - Separated permissions: geometric_feasibility vs design_proposal_allowed vs cad_write_allowed
  2. Furniture operating clearances & SP-06 audit fixes:
     - Chair zone vs operable glazing strip overlap caught (0.1825 m2 on SP-06-like corner)
     - Standalone non-block furniture polyline obstruction caught (1639A0 3800x300 mm ledge, 0.24 m2 overlap)
     - Explicit evaluated_target_size_mm separation (1050x550 vs 800x550 never mixed) + unclipped rejection counts
     - Decomposed bed-frame vs nightstand components + opposite-side wardrobe clearance gating Level-2 shifts
  3. Separated area semantics & EXACT analytic segment clipping:
     - occupied_solid_wall_area_m2 (0.59 m2) vs walkable_door_threshold_area_m2 (0.17 m2) vs clipped swing sector
     - Analytic glazing clipping: 3500 mm glazing cut by 200 mm wall -> EXACT 2100.0 mm & 1200.0 mm (<= 0.1 mm error!)
     - measurement_meaning explicitly discloses 2d_plan_projection_only_not_operable_vent_area
  4. All 6 mandatory Section-4 environmental & geometric edge cases:
     - (a) Concave / L-shaped room pinch width (< 1600 mm internal leg despite 3600 mm bbox)
     - (b) Fixed glass window (daylight=present, view=present, ventilation=absent -> SUBSPACE_LACKS_NATURAL_VENTILATION)
     - (c) Interior sliding door (scope=interior_only -> daylight=absent, ventilation=absent, NOT exterior light)
     - (d) Unclear/unspecified facade opening (daylight=unknown, ventilation=unknown != absent)
     - (e) Capped void (absent_capped) vs unverified bare void (unknown_requires_section_verification)
     - (f) Window lacking operability proof (daylight=present, ventilation=unknown -> SUBSPACE_VENTILATION_UNVERIFIED_UNKNOWN)
"""
from __future__ import annotations

import copy
import sys
import unittest
from pathlib import Path

SCRIPTS_DIR = Path(__file__).resolve().parent
sys.path.insert(0, str(SCRIPTS_DIR))

import architectural_feasibility as af
from test_alpha13_1_r4_architectural_reasoning import (
    _make_clean_feasible_split_room,
    _make_sp06_like_geometry_scenario,
    _rect,
    _rect_edges,
)


class TestAlpha131R5IndependentAudit(unittest.TestCase):
    def test_r5_01_fail_closed_missing_unknown_and_read_only_intents_emit_zero_suggestions(self):
        # 1a. Missing user_intent -> fail closed, ZERO desk/shift/alternative
        sc_missing = _make_clean_feasible_split_room(user_intent="split_enclosed_rooms")
        del sc_missing["user_intent"]
        res_m = af.evaluate_partition_feasibility(sc_missing)
        self.assertFalse(res_m["feasible"])
        self.assertFalse(res_m["allow_write"])
        self.assertEqual(res_m["permissions"]["geometric_feasibility"], "PASS")
        self.assertFalse(res_m["permissions"]["design_proposal_allowed"])
        self.assertFalse(res_m["permissions"]["cad_write_allowed"])
        self.assertIn("USER_INTENT_MISSING_OR_UNKNOWN", {r["code"] for r in res_m["rejection_reasons"]})
        self.assertIsNone(res_m["non_invasive_alternative"])
        self.assertIsNone(res_m["minimal_intervention_audit"]["non_invasive_furniture_evaluation"])

        # Direct call to evaluate_non_invasive_furniture_zones without intent also fails closed!
        ni_m = af.evaluate_non_invasive_furniture_zones(sc_missing)
        self.assertFalse(ni_m["feasible_non_invasive_exists"])
        self.assertTrue(ni_m["blocked_by_user_intent"])
        self.assertEqual(ni_m["rejection_reason_code"], "USER_INTENT_MISSING_OR_UNKNOWN")
        self.assertEqual(ni_m["candidates_tested"], 0)
        self.assertEqual(ni_m["light_rearrangement_observations"], [])

        # 1b. Unknown / bogus user_intent -> fail closed
        sc_unk = _make_clean_feasible_split_room(user_intent="invent_new_room")
        res_u = af.evaluate_partition_feasibility(sc_unk)
        self.assertFalse(res_u["feasible"])
        self.assertFalse(res_u["permissions"]["design_proposal_allowed"])
        self.assertIn("USER_INTENT_MISSING_OR_UNKNOWN", {r["code"] for r in res_u["rejection_reasons"]})
        self.assertIsNone(res_u["non_invasive_alternative"])

        # 1c. read_audit_only & fix_cad_error on BOTH clean room AND rejected SP-06-like room ->
        #     ZERO desk candidates, ZERO shift observations, ZERO non_invasive_alternative!
        for intent in ("read_audit_only", "fix_cad_error"):
            for sc_builder in (_make_clean_feasible_split_room, _make_sp06_like_geometry_scenario):
                sc_ro = sc_builder(user_intent=intent)
                res_ro = af.evaluate_partition_feasibility(sc_ro)
                self.assertFalse(res_ro["feasible"])
                self.assertFalse(res_ro["allow_write"])
                self.assertFalse(res_ro["permissions"]["design_proposal_allowed"])
                self.assertFalse(res_ro["permissions"]["cad_write_allowed"])
                self.assertIn("USER_INTENT_FORBIDS_DESIGN_CHANGE", {r["code"] for r in res_ro["rejection_reasons"]})
                self.assertIsNone(res_ro["non_invasive_alternative"], f"{intent} must NEVER emit non_invasive_alternative")
                self.assertIsNone(
                    res_ro["minimal_intervention_audit"]["non_invasive_furniture_evaluation"],
                    f"{intent} must NEVER run furniture suggestion generator",
                )
                ni_ro = af.evaluate_non_invasive_furniture_zones(sc_ro)
                self.assertFalse(ni_ro["feasible_non_invasive_exists"])
                self.assertTrue(ni_ro["blocked_by_user_intent"])
                self.assertEqual(ni_ro["candidates_tested"], 0)
                self.assertEqual(ni_ro["light_rearrangement_observations"], [])

    def test_r5_02_add_secondary_function_blocks_room_split_even_when_zero_desk_fits(self):
        # Clean room that IS geometrically splittable, BUT we fill all walls with furniture so NO desk fits ->
        # under add_secondary_function_same_room, failing to find a desk MUST STILL BLOCK room splitting!
        sc = _make_clean_feasible_split_room(user_intent="add_secondary_function_same_room")
        # Add wall-hugging cabinets along all walls except doors so 0 non-invasive desk fits,
        # while staying clear of the partition line Y=3600 (keep cabinets away from Y=3500..3700)
        sc["furniture"].extend([
            {"id": "CAB_N", "kind": "cabinet", "visible_polygons": [_rect(50.0, 4800.0, 4150.0, 5380.0)], "visible_segments": _rect_edges(50.0, 4800.0, 4150.0, 5380.0)},
            {"id": "CAB_S", "kind": "cabinet", "visible_polygons": [_rect(50.0, 20.0, 4150.0, 600.0)], "visible_segments": _rect_edges(50.0, 20.0, 4150.0, 600.0)},
            {"id": "CAB_E1", "kind": "cabinet", "visible_polygons": [_rect(3600.0, 620.0, 4180.0, 3400.0)], "visible_segments": _rect_edges(3600.0, 620.0, 4180.0, 3400.0)},
            {"id": "CAB_E2", "kind": "cabinet", "visible_polygons": [_rect(3600.0, 3800.0, 4180.0, 4780.0)], "visible_segments": _rect_edges(3600.0, 3800.0, 4180.0, 4780.0)},
            {"id": "CAB_W", "kind": "cabinet", "visible_polygons": [_rect(20.0, 1250.0, 600.0, 3400.0)], "visible_segments": _rect_edges(20.0, 1250.0, 600.0, 3400.0)},
        ])
        res = af.evaluate_partition_feasibility(sc, target_desk_size_mm=(1050.0, 550.0))
        ni = res["minimal_intervention_audit"]["non_invasive_furniture_evaluation"]
        self.assertFalse(ni["feasible_non_invasive_exists"], f"Expected 0 desk fits in packed test room, got: {ni['best_candidate']}")
        # Crucial P0 assertion: even with 0 desk fits, partition wall MUST remain BLOCKED!
        self.assertFalse(res["feasible"])
        self.assertFalse(res["allow_write"])
        self.assertFalse(res["permissions"]["cad_write_allowed"])
        self.assertTrue(res["permissions"]["design_proposal_allowed"])
        self.assertIn("USER_INTENT_DOES_NOT_AUTHORIZE_ROOM_SPLIT", {r["code"] for r in res["rejection_reasons"]})

    def test_r5_03_chair_glazing_overlap_1639a0_polyline_explicit_sizes_and_bed_decomposition(self):
        # 1. Chair-zone vs operable glazing strip overlap = exact 0.1825 m2 on SP-06-like corner (1000x550 & 800x550)
        sc = _make_sp06_like_geometry_scenario(user_intent="add_secondary_function_same_room")
        p_800 = af.evaluate_non_invasive_furniture_zones(sc, target_size_mm=(800.0, 550.0), chair_clearance_mm=750.0)
        p_1050 = af.evaluate_non_invasive_furniture_zones(sc, target_size_mm=(1050.0, 550.0), chair_clearance_mm=750.0)
        self.assertEqual(p_800["evaluated_target_size_mm"], [800.0, 550.0])
        self.assertEqual(p_1050["evaluated_target_size_mm"], [1050.0, 550.0])
        self.assertEqual(p_800["rejected_total_count"], sum(p_800["rejected_by_reason_counts"].values()))
        self.assertEqual(p_800["candidates_tested"], p_800["valid_candidate_count"] + p_800["rejected_total_count"])
        self.assertGreaterEqual(p_800["rejected_by_reason_counts"].get("CHAIR_ZONE_OVERLAPS_OPERABLE_GLAZING_STRIP", 0), 1)
        # Verify exact 0.1825 m2 overlap on the rightmost 800x550 candidate at X=[3000..3800]
        overlaps_m2 = [c["chair_glazing_overlap_m2"] for c in p_800["rejected_chair_glazing_overlap_candidates"]]
        self.assertIn(0.1825, overlaps_m2, f"Expected exact 0.1825 m2 chair-glazing overlap, got: {overlaps_m2}")

        # 2. Standalone non-block furniture polyline 1639A0 (full 3800x300 mm ledge along North wall) ->
        #    blocks even a compact 750x550 desk with UNCLASSIFIED_FURNITURE_POLYLINE_OBSTRUCTION (~0.225-0.24 m2)!
        sc_ledge = copy.deepcopy(sc)
        sc_ledge["furniture"].append({
            "id": "1639A0",
            "kind": "unclassified_furniture_polyline",
            "visible_polygons": [_rect(0.0, 4300.0, 3800.0, 4600.0)],
            "visible_segments": [[[0.0, 4300.0], [3800.0, 4300.0]], [[3800.0, 4300.0], [3800.0, 4600.0]]],
        })
        p_ledge = af.evaluate_non_invasive_furniture_zones(sc_ledge, target_size_mm=(800.0, 550.0), chair_clearance_mm=750.0)
        self.assertFalse(p_ledge["feasible_non_invasive_exists"])
        self.assertGreater(p_ledge["rejected_by_reason_counts"].get("UNCLASSIFIED_FURNITURE_POLYLINE_OBSTRUCTION", 0), 0)
        self.assertTrue(any(round(c["desk_overlap_mm2"] / 1e6, 2) == 0.24 for c in p_ledge["rejected_unclassified_polyline_candidates"]))

        # 3. Bed decomposition vs merged block bbox:
        #    - Without components: shift_recommended=False (unverified_merged_block_bbox_requires_component_decomposition)
        self.assertEqual(
            p_800["light_rearrangement_observations"][0]["shift_feasibility"],
            "unverified_merged_block_bbox_requires_component_decomposition",
        )
        self.assertFalse(p_800["light_rearrangement_observations"][0]["shift_recommended"])

        #    - With REAL SP-06 decomposed components (West nightstand at X=1274..1723 -> only 74 mm from 1200 mm wardrobe clearance;
        #      Main bed frame at X=1723..3323 -> 477 mm from East glazing at X=3800; East nightstand at X=3339..3789):
        #      opposite_wardrobe_clearance_margin_mm ~ 74 mm (< 150 mm) -> shift_recommended MUST BE FALSE!
        sc_decomp = copy.deepcopy(sc)
        for fx in sc_decomp["furniture"]:
            if fx["id"] == "FX_BED":
                fx["components"] = [
                    {"id": "BED_FRAME", "role": "bed_frame", "polygon": _rect(1723.4, 0.0, 3323.4, 2030.0)},
                    {"id": "NS_WEST", "role": "nightstand_west", "polygon": _rect(1274.0, 0.0, 1723.4, 420.0)},
                    {"id": "NS_EAST", "role": "nightstand_east", "polygon": _rect(3339.5, 0.0, 3788.9, 420.0)},
                ]
        p_dec = af.evaluate_non_invasive_furniture_zones(sc_decomp, target_size_mm=(800.0, 550.0))
        obs = p_dec["light_rearrangement_observations"][0]
        self.assertAlmostEqual(obs["bed_frame_glazing_gap_mm"], 476.6, delta=1.0)
        self.assertAlmostEqual(obs["opposite_wardrobe_clearance_margin_mm"], 74.0, delta=1.0)
        self.assertFalse(obs["shift_recommended"], f"Only 74 mm left to wardrobe clearance; must NOT suggest shifting bed! Got: {obs}")
        self.assertEqual(obs["shift_feasibility"], "blocked_or_insufficient_opposite_clearance")

    def test_r5_04_separated_area_semantics_and_exact_analytic_segment_clipping(self):
        # SP-06-like 3800x4600 room with 3500 mm glazing [550..4050] cut by 200 mm wall at Y=2750 (strip Y=2650..2850):
        #   - Solid wall = (3800 - 850) * 200 = 0.59 m2
        #   - Walkable door threshold = 850 * 200 = 0.17 m2
        #   - Exact clipped glazing projections: south = 2650 - 550 = 2100.0 mm; north = 4050 - 2850 = 1200.0 mm!
        sc = _make_sp06_like_geometry_scenario(user_intent="split_enclosed_rooms")
        res = af.evaluate_partition_feasibility(sc)
        fa = res["functional_area_audit"]
        self.assertAlmostEqual(fa["occupied_solid_wall_area_m2"], 0.59, places=4)
        self.assertAlmostEqual(fa["walkable_door_threshold_area_m2"], 0.17, places=4)
        self.assertGreater(fa["furniture_restricted_swing_area_m2"], 0.4)
        self.assertLess(fa["furniture_restricted_swing_area_m2"], 0.5)  # quarter circle r=770 -> 0.4657 m2
        self.assertAlmostEqual(
            fa["combined_wall_and_restriction_union_m2"],
            round(fa["occupied_solid_wall_area_m2"] + fa["walkable_door_threshold_area_m2"] + fa["furniture_restricted_swing_area_m2"], 4),
            places=4,
        )
        self.assertIn("walkable circulation", fa["area_semantics_note"])

        env = res["environmental_and_design_intent_audit"]
        self.assertEqual(env["measurement_meaning"], "2d_plan_projection_only_not_operable_vent_area")
        self.assertAlmostEqual(env["primary_subspace_daylight_mm"], 2100.0, delta=0.1)
        self.assertAlmostEqual(env["secondary_subspace_daylight_mm"], 1200.0, delta=0.1)
        self.assertAlmostEqual(env["parent_daylight_opening_mm"], 3500.0, delta=0.1)

    def test_r5_05_all_six_section4_edge_cases_concave_fixed_interior_unclear_void_unverified(self):
        # (a) Concave / L-shaped room whose secondary subspace has outer bbox 3600x2400 (>= 1600)
        #     but pinches internally to an 1100 mm leg (< 1600 mm minimum!) -> MUST FAIL with CONCAVE_SUBSPACE_PINCH_BELOW_MINIMUM!
        sc_l = _make_clean_feasible_split_room(user_intent="split_enclosed_rooms", width_mm=4200.0, height_mm=5600.0, split_y=3200.0)
        # Carve a 3100x1200 notch out of the North-East corner so North subspace is L-shaped:
        #   - Lower arm: X=0..4200, Y=3300..4400 (pinched depth = 1100 mm!)
        #   - Upper arm: X=0..1100, Y=4400..5600 (pinched width = 1100 mm!)
        #   - Outer bbox of North subspace: 4200 x 2300 mm (bbox_min_span = 2300 mm >= 1600 mm, would fool bbox-only check!)
        sc_l["room_polygon"] = [
            [0.0, 0.0], [4200.0, 0.0], [4200.0, 4400.0],
            [1100.0, 4400.0], [1100.0, 5600.0], [0.0, 5600.0],
        ]
        res_l = af.evaluate_partition_feasibility(sc_l)
        sec_sub = res_l["functional_area_audit"]["secondary_subspace"]
        self.assertTrue(sec_sub["is_concave"])
        self.assertGreaterEqual(sec_sub["bbox_min_span_mm"], 2200.0)
        self.assertLessEqual(sec_sub["true_interior_pinch_width_mm"], 1150.0)
        self.assertIn("CONCAVE_SUBSPACE_PINCH_BELOW_MINIMUM", {r["code"] for r in res_l["rejection_reasons"]})

        # (b) Fixed glass window in North subspace (provides daylight & view, ZERO ventilation) ->
        #     daylight=present, view=present, ventilation=absent -> SUBSPACE_LACKS_NATURAL_VENTILATION!
        sc_fix = _make_clean_feasible_split_room(user_intent="split_enclosed_rooms")
        for op in sc_fix["host_openings"]:
            if op["id"] == "WIN_NORTH":
                op["kind"] = "fixed_glass_window"
                op["operable"] = False
                op["provides_ventilation"] = False
        res_fix = af.evaluate_partition_feasibility(sc_fix)
        sec_env_fix = res_fix["environmental_and_design_intent_audit"]["secondary_subspace_env"]
        self.assertEqual(sec_env_fix["daylight_status"], "present")
        self.assertEqual(sec_env_fix["view_status"], "present")
        self.assertEqual(sec_env_fix["ventilation_status"], "absent")
        self.assertFalse(res_fix["feasible"])
        self.assertIn("SUBSPACE_LACKS_NATURAL_VENTILATION", {r["code"] for r in res_fix["rejection_reasons"]})

        # (c) Interior sliding door in North subspace (NOT exterior daylight/ventilation!) ->
        #     daylight=absent, ventilation=absent -> SUBSPACE_LACKS_NATURAL_LIGHT_OR_VENTILATION!
        sc_int = _make_clean_feasible_split_room(user_intent="split_enclosed_rooms", window_in_north=False, window_in_south=True)
        sc_int["host_openings"].append({
            "id": "INT_SLIDER",
            "kind": "interior_sliding_door",
            "is_exterior": False,
            "role": "internal_partition",
            "segment": [[1600.0, 5400.0], [3000.0, 5400.0]],
        })
        res_int = af.evaluate_partition_feasibility(sc_int)
        sec_env_int = res_int["environmental_and_design_intent_audit"]["secondary_subspace_env"]
        self.assertEqual(sec_env_int["daylight_status"], "absent")
        self.assertEqual(sec_env_int["ventilation_status"], "absent")
        self.assertIn("SUBSPACE_LACKS_NATURAL_LIGHT_OR_VENTILATION", {r["code"] for r in res_int["rejection_reasons"]})

        # (d) Unclear / unspecified facade opening (neither glazed nor proven operable) ->
        #     daylight=unknown, ventilation=unknown (distinct from absent!), emits unverified notes!
        sc_unk_op = _make_clean_feasible_split_room(user_intent="split_enclosed_rooms", window_in_north=False, window_in_south=False)
        sc_unk_op["host_openings"].append({
            "id": "UNCLEAR_FACADE_OPENING",
            "kind": "facade_opening_unspecified",
            "role": "exterior_unknown",
            "segment": [[1600.0, 5400.0], [3000.0, 5400.0]],
        })
        res_unk_op = af.evaluate_partition_feasibility(sc_unk_op)
        sec_env_unk = res_unk_op["environmental_and_design_intent_audit"]["secondary_subspace_env"]
        self.assertEqual(sec_env_unk["daylight_status"], "unknown")
        self.assertEqual(sec_env_unk["ventilation_status"], "unknown")
        unv_codes = {n["code"] for n in res_unk_op["environmental_and_design_intent_audit"]["unverified_environmental_claims"]}
        self.assertIn("SUBSPACE_DAYLIGHT_UNVERIFIED_UNKNOWN", unv_codes)
        self.assertIn("SUBSPACE_VENTILATION_UNVERIFIED_UNKNOWN", unv_codes)

        # (e) Capped void vs bare unverified void -> NEVER auto-inferred as serving lower-floor ventilation!
        sc_void = _make_clean_feasible_split_room(user_intent="split_enclosed_rooms")
        sc_void["environmental_features"] = [
            {"id": "VOID_CAPPED", "kind": "void_atrium", "void_capped": True},
            {"id": "VOID_BARE_LABEL", "kind": "void_atrium"},  # no section proof!
        ]
        res_void = af.evaluate_partition_feasibility(sc_void)
        env_v = res_void["environmental_and_design_intent_audit"]
        self.assertFalse(env_v["void_serves_lower_floors_detected"])
        v_map = {v["feature_id"]: v["lower_floor_ventilation_status"] for v in env_v["void_assessments"]}
        self.assertEqual(v_map["VOID_CAPPED"], "absent_capped")
        self.assertEqual(v_map["VOID_BARE_LABEL"], "unknown_requires_section_verification")

        # (f) Window with daylight=present but NO operability proof -> ventilation=unknown + SUBSPACE_VENTILATION_UNVERIFIED_UNKNOWN!
        sc_unv_v = _make_clean_feasible_split_room(user_intent="split_enclosed_rooms")
        for op in sc_unv_v["host_openings"]:
            if op["id"] == "WIN_NORTH":
                op.pop("provides_ventilation", None)
                op.pop("operable", None)
        res_unv_v = af.evaluate_partition_feasibility(sc_unv_v)
        sec_env_uv = res_unv_v["environmental_and_design_intent_audit"]["secondary_subspace_env"]
        self.assertEqual(sec_env_uv["daylight_status"], "present")
        self.assertEqual(sec_env_uv["ventilation_status"], "unknown")
        self.assertIn(
            "SUBSPACE_VENTILATION_UNVERIFIED_UNKNOWN",
            {n["code"] for n in res_unv_v["environmental_and_design_intent_audit"]["unverified_environmental_claims"]},
        )


if __name__ == "__main__":
    unittest.main(verbosity=2)
