#!/usr/bin/env python3
"""Unit & Negative Tests for Entity-Level Corpus Regression Auditor (`audit_corpus_regression.py`).

Implements all negative test cases required by `Review_AutoCAD_MCP_Stage1_r2_978fe04.md` §4:
  1. Benign display-ID renumbering (`SP-01 <-> SP-02`, `OP-01 <-> OP-02`) with identical geometry
     & provenance passes (`PASS_NO_UNEXPLAINED_REGRESSION`).
  2. Intentionally losing **exactly one** physical door triggers `REGRESSION_DETECTED` and lists
     the missing handle in `openings.removed_physical` (NEVER swallowed by `baseline - 1` tolerance!).
  3. Intentionally swapping the room links (`adjacent_space_ids`) of two doors while preserving
     counts, handles, and kinds triggers `REGRESSION_DETECTED` and lists both doors in `openings.relinked`.
  4. Intentionally changing one door's `opening_kind` (`window -> sliding_or_folding_door`) while
     keeping total opening count identical triggers `PARTIAL_REVIEW_REQUIRED` (NEVER `PASS`!) and
     lists the handle in `openings.reclassified`.
  5. Intentionally changing one fixture's room assignment:
     - Moving to a different physical room (`SP-01 -> SP-02`) -> `REGRESSION_DETECTED`.
     - Unassigning from a preserved room (`SP-01 -> None`) -> `REGRESSION_DETECTED` (NEVER `old_known_issues`!).
     - Unassigning after a merged-conflict space splits (`SP-MERGED -> None`) -> `PARTIAL_REVIEW_REQUIRED`,
       strictly separated from an already-unassigned baseline fixture (`persisted_baseline_unassigned`).
  6. Verified acceptance registry accepts a change ONLY when BOTH `source_reason` and
     `verification_status == "verified"` are explicitly supplied.
"""
from __future__ import annotations

import copy
import sys
import unittest
from pathlib import Path

SCRIPTS_DIR = Path(__file__).resolve().parent
sys.path.insert(0, str(SCRIPTS_DIR))

import audit_corpus_regression as acr


def _rect_poly(x0: float, y0: float, x1: float, y1: float):
    return [{"x": x0, "y": y0}, {"x": x1, "y": y0}, {"x": x1, "y": y1}, {"x": x0, "y": y1}]


def _bbox(x0: float, y0: float, x1: float, y1: float):
    return {"min": {"x": x0, "y": y0}, "max": {"x": x1, "y": y1}}


def _base_plan() -> dict:
    return {
        "drawing_revision": "rev:base:1",
        "grid_cell_mm": 25.0,
        "spaces": [
            {
                "space_id": "SP-01",
                "existing_name": "PHÒNG NGỦ 1",
                "proposed_function_code": "phong_ngu",
                "space_category": "room",
                "area_m2": 14.0,
                "boundary_polygon": _rect_poly(0, 0, 4000, 3500),
                "bounds": _bbox(0, 0, 4000, 3500),
            },
            {
                "space_id": "SP-02",
                "existing_name": "SẢNH TẦNG",
                "proposed_function_code": "sanh_thang",
                "space_category": "functional_zone",
                "area_m2": 8.0,
                "boundary_polygon": _rect_poly(4200, 0, 6200, 4000),
                "bounds": _bbox(4200, 0, 6200, 4000),
            },
        ],
        "openings": [
            {
                "opening_id": "OP-01",
                "opening_kind": "single_swing_door",
                "is_rough_candidate": False,
                "width_mm": 900.0,
                "bounds": _bbox(4000, 1200, 4200, 2100),
                "closure_line": [{"x": 4100, "y": 1200}, {"x": 4100, "y": 2100}],
                "adjacent_space_ids": ["SP-01"],
                "provenance": {"handle": "H_OP01", "block_instance_path": ["BLK_A"]},
            },
            {
                "opening_id": "OP-02",
                "opening_kind": "window",
                "is_rough_candidate": False,
                "width_mm": 1200.0,
                "bounds": _bbox(5000, 3900, 6200, 4100),
                "closure_line": [{"x": 5000, "y": 4000}, {"x": 6200, "y": 4000}],
                "adjacent_space_ids": ["SP-02"],
                "provenance": {"handle": "H_OP02", "block_instance_path": []},
            },
        ],
        "fixtures": [
            {
                "fixture_id": "FIX-01",
                "category": "bed",
                "space_id": "SP-01",
                "bounds": _bbox(1000, 1000, 2800, 3000),
                "provenance": {"handle": "H_FX01", "block_instance_path": []},
            },
            {
                "fixture_id": "FIX-02",
                "category": "plant",
                "space_id": None,
                "bounds": _bbox(6500, 500, 6900, 900),
                "provenance": {"handle": "H_FX02", "block_instance_path": []},
            },
        ],
        "walls": [
            {
                "wall_id": "WALL-01",
                "footprint_area_m2": 0.80,
                "bounds": _bbox(4000, 0, 4200, 4000),
                "provenance": {"handle": "H_W01", "block_instance_path": []},
            }
        ],
    }


class TestStage1CorpusRegressionAuditor(unittest.TestCase):
    def test_01_benign_id_renumbering_passes_via_geometry_and_handle_matching(self):
        base = _base_plan()
        cand = copy.deepcopy(base)
        # Swap display IDs SP-01 <-> SP-02 and OP-01 <-> OP-02 WITHOUT changing physical geometry or links!
        cand["spaces"][0]["space_id"] = "SP-02"
        cand["spaces"][1]["space_id"] = "SP-01"
        cand["openings"][0]["opening_id"] = "OP-99"
        cand["openings"][0]["adjacent_space_ids"] = ["SP-02"]  # same physical bedroom!
        cand["openings"][1]["opening_id"] = "OP-88"
        cand["openings"][1]["adjacent_space_ids"] = ["SP-01"]  # same physical hall!
        cand["fixtures"][0]["fixture_id"] = "FIX-77"
        cand["fixtures"][0]["space_id"] = "SP-02"  # same physical bedroom!

        res = acr.compare_recognition_reports(base, cand, corpus_id="renum", baseline_version="v1")
        self.assertEqual(res["verdict"], "PASS_NO_UNEXPLAINED_REGRESSION", res)
        self.assertEqual(res["hard_regressions"], [])
        self.assertEqual(res["review_required"], [])
        self.assertEqual(len(res["fixtures"]["persisted_baseline_unassigned"]), 1)
        self.assertEqual(res["fixtures"]["persisted_baseline_unassigned"][0]["provenance_key"], "H_FX02")

    def test_02_losing_exactly_one_door_triggers_regression_detected(self):
        base = _base_plan()
        cand = copy.deepcopy(base)
        cand["openings"] = [cand["openings"][0]]  # lose EXACTLY ONE door (H_OP02)

        res = acr.compare_recognition_reports(base, cand, corpus_id="drop1", baseline_version="v1")
        self.assertEqual(res["verdict"], "REGRESSION_DETECTED")
        self.assertEqual(res["summary_counts"]["openings"]["physical_removed"], 1)
        self.assertEqual(res["openings"]["removed_physical"][0]["provenance_key"], "H_OP02")
        self.assertTrue(any("PHYSICAL_OPENING_REMOVED: H_OP02" in x for x in res["hard_regressions"]))

    def test_03_swapping_two_doors_space_links_triggers_regression_detected(self):
        base = _base_plan()
        cand = copy.deepcopy(base)
        # Keep counts, handles, widths, and kinds IDENTICAL — only swap adjacent_space_ids!
        cand["openings"][0]["adjacent_space_ids"] = ["SP-02"]
        cand["openings"][1]["adjacent_space_ids"] = ["SP-01"]

        res = acr.compare_recognition_reports(base, cand, corpus_id="swap_links", baseline_version="v1")
        self.assertEqual(res["verdict"], "REGRESSION_DETECTED")
        self.assertEqual(res["summary_counts"]["openings"]["relinked"], 2)
        relink_keys = {x["provenance_key"] for x in res["openings"]["relinked"]}
        self.assertEqual(relink_keys, {"BLK_A:H_OP01", "H_OP02"})
        self.assertTrue(all(x["relink_reason"] == "physical_space_link_changed" for x in res["openings"]["relinked"]))
        self.assertEqual(len(res["hard_regressions"]), 2)

    def test_04_reclassifying_one_door_with_same_total_flags_review_required_not_pass(self):
        base = _base_plan()
        cand = copy.deepcopy(base)
        cand["openings"][1]["opening_kind"] = "sliding_or_folding_door"  # window -> sliding, total count stays 2!

        res = acr.compare_recognition_reports(base, cand, corpus_id="reclass", baseline_version="v1")
        self.assertEqual(res["verdict"], "PARTIAL_REVIEW_REQUIRED")
        self.assertEqual(res["summary_counts"]["openings"]["reclassified"], 1)
        rc = res["openings"]["reclassified"][0]
        self.assertEqual(rc["provenance_key"], "H_OP02")
        self.assertEqual(rc["base_kind"], "window")
        self.assertEqual(rc["new_kind"], "sliding_or_folding_door")
        self.assertTrue(any("OPENING_RECLASSIFIED: H_OP02" in x for x in res["review_required"]))

    def test_05_changing_one_fixture_room_assignment_caught_and_separated_from_old_issues(self):
        # 5a. Moving 1 fixture to a different physical room (SP-01 -> SP-02) -> REGRESSION_DETECTED
        base = _base_plan()
        cand_move = copy.deepcopy(base)
        cand_move["fixtures"][0]["space_id"] = "SP-02"
        res_move = acr.compare_recognition_reports(base, cand_move, corpus_id="fx_move", baseline_version="v1")
        self.assertEqual(res_move["verdict"], "REGRESSION_DETECTED")
        self.assertEqual(res_move["fixtures"]["relinked"][0]["relink_reason"], "moved_to_different_physical_space")
        self.assertEqual(res_move["fixtures"]["relinked"][0]["provenance_key"], "H_FX01")

        # 5b. Unassigning 1 fixture from a preserved room (SP-01 -> None) -> REGRESSION_DETECTED, NOT persisted old issue!
        cand_drop = copy.deepcopy(base)
        cand_drop["fixtures"][0]["space_id"] = None
        res_drop = acr.compare_recognition_reports(base, cand_drop, corpus_id="fx_unassign", baseline_version="v1")
        self.assertEqual(res_drop["verdict"], "REGRESSION_DETECTED")
        self.assertEqual(len(res_drop["fixtures"]["newly_unassigned"]), 1)
        self.assertEqual(res_drop["fixtures"]["newly_unassigned"][0]["provenance_key"], "H_FX01")
        self.assertEqual(len(res_drop["fixtures"]["persisted_baseline_unassigned"]), 1)
        self.assertEqual(res_drop["fixtures"]["persisted_baseline_unassigned"][0]["provenance_key"], "H_FX02")

        # 5c. Unassigning 1 fixture whose old space was a merged_needs_review space that split -> PARTIAL_REVIEW_REQUIRED
        base_m = _base_plan()
        base_m["spaces"] = [{
            "space_id": "SP-MERGED",
            "existing_name": "P.NGỦ / BAN CÔNG",
            "proposed_function_code": "vung_gop_can_kiem_tra",
            "space_category": "merged_needs_review",
            "area_m2": 22.0,
            "boundary_polygon": _rect_poly(0, 0, 6200, 4000),
            "bounds": _bbox(0, 0, 6200, 4000),
        }]
        base_m["openings"][0]["adjacent_space_ids"] = ["SP-MERGED"]
        base_m["openings"][1]["adjacent_space_ids"] = ["SP-MERGED"]
        base_m["fixtures"][0]["space_id"] = "SP-MERGED"
        cand_s = _base_plan()
        cand_s["fixtures"][0]["space_id"] = None
        res_s = acr.compare_recognition_reports(base_m, cand_s, corpus_id="fx_split_unassign", baseline_version="v1")
        self.assertEqual(res_s["verdict"], "PARTIAL_REVIEW_REQUIRED")
        self.assertEqual(
            res_s["fixtures"]["newly_unassigned"][0]["relink_reason"],
            "newly_unassigned_after_merged_space_split",
        )
        # Persisted old unassigned fixture H_FX02 stays separate from newly unassigned H_FX01!
        self.assertEqual([x["provenance_key"] for x in res_s["fixtures"]["persisted_baseline_unassigned"]], ["H_FX02"])
        self.assertEqual([x["provenance_key"] for x in res_s["fixtures"]["newly_unassigned"]], ["H_FX01"])

    def test_06_verified_acceptance_requires_both_reason_and_verified_status(self):
        base = _base_plan()
        cand = copy.deepcopy(base)
        cand["openings"] = [cand["openings"][0]]

        # Pending / unverified acceptance note MUST NOT suppress regression!
        res_pending = acr.compare_recognition_reports(
            base,
            cand,
            accepted_changes={"opening_removed:H_OP02": {"source_reason": "maybe noise", "verification_status": "pending"}},
        )
        self.assertEqual(res_pending["verdict"], "REGRESSION_DETECTED")

        # Explicit verified acceptance with source_reason accepts ONLY that keyed change
        res_ok = acr.compare_recognition_reports(
            base,
            cand,
            accepted_changes={"opening_removed:H_OP02": {"source_reason": "Confirmed false annotation by KTS", "verification_status": "verified"}},
        )
        self.assertEqual(res_ok["verdict"], "PASS_NO_UNEXPLAINED_REGRESSION")


if __name__ == "__main__":
    unittest.main(verbosity=2)
