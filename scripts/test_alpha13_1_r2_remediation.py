#!/usr/bin/env python3
"""TDD reproduction & regression suite for alpha.13.1 independent review defects (Groups A, B, C, D).

Written BEFORE fixing production code so every single defect is reproduced with a failing test first:
  - Group A: Wall net_footprint_area_m2 & source_handles lost in Excel Tuong_HoanThien (`0.00`, blank T),
             missing wall area silently defaulting to `0.00` instead of blocking, double-deduction prevention,
             and `--verify-excel` skipping Tuong_HoanThien mutations (I3=0, blank T4, swapped handles,
             deleted row, duplicate row).
  - Group B: Post-AutoCAD ACTUAL entity bounds collision check (MTEXT & DIM vs furniture, grid axes,
             walls, door swings, symbols), partition-vs-furniture & walkway clearance audit without moving
             original furniture, and full geometry/layer/color/attribute neighbor snapshot diff.
  - Group C: `evaluate_semantic_regression_snapshot` returning false `PASS` when 0 doors are orphaned
             but fixtures are outside spaces (`Corpus-B`/`C`) or placed in wrong rooms, plus evidence-backed
             exemption / `PARTIAL` pending-review handling.
  - Group D: `Cua!R` Excel formula unlocking area on conflicted rows (`W1`/`DW1`/`W3`/`W5`) when `Q` is
             changed to `Đã duyệt`, `sync_resolved_model` approving conflicted items without an explicit
             `resolve_conflict` decision + source/history, and Corpus-J 3-level verifier silently skipping
             missing levels instead of failing/reporting all 3 levels (`2.4788 / 2.4788 / 2.5108 m²`).
"""
from __future__ import annotations

import copy
import json
import os
import re
import subprocess
import sys
import tempfile
import unittest
import zipfile
from pathlib import Path

SCRIPTS_DIR = Path(__file__).resolve().parent
REPO_ROOT = SCRIPTS_DIR.parent
sys.path.insert(0, str(SCRIPTS_DIR))

import evaluate_architectural_predictions as ev
import export_takeoff_excel as xlexp
import semantic_integrity as sem
import sync_resolved_model as srm
import verify_plot_pdf as vpdf


def _patch_xlsx_sheet_xml(xlsx_in: Path, xlsx_out: Path, sheet_name: str, transform_fn) -> None:
    """Apply an XML-level transform to one named worksheet inside an .xlsx copy."""
    with zipfile.ZipFile(xlsx_in, "r") as zin:
        wb_xml = zin.read("xl/workbook.xml").decode("utf-8")
        rels_xml = zin.read("xl/_rels/workbook.xml.rels").decode("utf-8")
        m_s = re.search(rf'<sheet[^>]*name="{re.escape(sheet_name)}"[^>]*r:id="(rId\d+)"', wb_xml)
        assert m_s, f"Sheet {sheet_name} not found in workbook.xml"
        rid = m_s.group(1)
        m_t = re.search(rf'Id="{rid}"[^>]*Target="([^"]+)"', rels_xml)
        assert m_t, f"Target for {rid} not found"
        target = "xl/" + m_t.group(1).lstrip("/")
        with zipfile.ZipFile(xlsx_out, "w", zipfile.ZIP_DEFLATED) as zout:
            for item in zin.infolist():
                data = zin.read(item.filename)
                if item.filename == target:
                    data = transform_fn(data.decode("utf-8")).encode("utf-8")
                zout.writestr(item, data)


def _replace_cell_xml(sheet_xml: str, ref: str, new_cell_xml: str) -> str:
    pat = re.compile(rf'<c r="{ref}"[^>]*(?:/>|>.*?</c>)')
    assert pat.search(sheet_xml), f"Cell {ref} not found in sheet XML"
    return pat.sub(new_cell_xml, sheet_xml, count=1)


def _read_cell_formula(xlsx_path: Path, sheet_name: str, ref: str) -> str:
    with zipfile.ZipFile(xlsx_path, "r") as zf:
        wb_xml = zf.read("xl/workbook.xml").decode("utf-8")
        rels_xml = zf.read("xl/_rels/workbook.xml.rels").decode("utf-8")
        m_s = re.search(rf'<sheet[^>]*name="{re.escape(sheet_name)}"[^>]*r:id="(rId\d+)"', wb_xml)
        assert m_s
        m_t = re.search(rf'Id="{m_s.group(1)}"[^>]*Target="([^"]+)"', rels_xml)
        assert m_t
        sxml = zf.read("xl/" + m_t.group(1).lstrip("/")).decode("utf-8")
        m_c = re.search(rf'<c r="{ref}"[^>]*>.*?<f>(.*?)</f>', sxml)
        return m_c.group(1) if m_c else ""


def _sample_room_split_payload() -> dict:
    return {
        "source_drawing_name": "Townhouse_ExistingRoomSplit_Draft",
        "floor_label": "Mặt bằng tầng",
        "option_label": "DỰ THẢO – CHƯA DUYỆT",
        "data_layer": "resolved_model",
        "approved_model_count": 0,
        "boq_release_allowed": False,
        "spaces": [
            {
                "space_id": "PN-1A",
                "existing_name": "PHÒNG NGỦ 1A",
                "proposed_function": "Phòng ngủ 1A",
                "space_category": "room",
                "boundary_kind": "wall_enclosed",
                "boundary_hash": "split_184C91",
                "area_m2": 8.4219,
                "net_plan_area_m2": 8.4219,
                "perimeter_m": 12.075,
                "measurement_kind": "direct_measurement",
                "confidence": 1.0,
                "source_handles": ["184C91"],
            },
            {
                "space_id": "PLV-01",
                "existing_name": "PHÒNG LÀM VIỆC",
                "proposed_function": "Phòng làm việc",
                "space_category": "room",
                "boundary_kind": "wall_enclosed",
                "boundary_hash": "split_184C92",
                "area_m2": 8.4219,
                "net_plan_area_m2": 8.4219,
                "perimeter_m": 12.075,
                "measurement_kind": "direct_measurement",
                "confidence": 1.0,
                "source_handles": ["184C92"],
            },
        ],
        "openings": [
            {
                "opening_id": "OP-SPLIT-01",
                "project_mark": None,
                "mark_status": "untagged",
                "opening_kind": "single_swing_door",
                "width_mm": 850.0,
                "height_mm": None,
                "door_metrics": {"opening_width_mm": 850.0, "host_wall_thickness_mm": 200.0},
                "adjacent_space_ids": ["PN-1A", "PLV-01"],
                "measurement_kind": "direct_measurement",
                "confidence": 0.95,
                "source_handles": ["184CA8", "184C95"],
                "provenance": {"handle": "184CA8", "block_name": "D1_plan"},
            }
        ],
        "walls": [
            {
                "wall_id": "W-PART-L",
                "length_mm": 1500.0,
                "thickness_mm": 200.0,
                "height_mm": None,
                "net_footprint_area_m2": 0.30,
                "area_basis": "net_masonry_after_openings",
                "door_already_deducted": True,
                "measurement_kind": "direct_measurement",
                "overlap_status": "unique",
                "source_handles": ["184C93"],
                "provenance": {"source_handles": ["184C93"]},
            },
            {
                "wall_id": "W-PART-R",
                "length_mm": 1500.0,
                "thickness_mm": 200.0,
                "height_mm": None,
                "net_footprint_area_m2": 0.30,
                "area_basis": "net_masonry_after_openings",
                "door_already_deducted": True,
                "measurement_kind": "direct_measurement",
                "overlap_status": "unique",
                "source_handles": ["184C94"],
                "provenance": {"source_handles": ["184C94"]},
            },
        ],
        "wall_thresholds": [
            {
                "threshold_id": "NGUONG-CUA-01",
                "opening_id": "OP-SPLIT-01",
                "length_mm": 850.0,
                "thickness_mm": 200.0,
                "area_m2": 0.17,
                "measurement_kind": "direct_measurement",
                "source_handles": ["184C95"],
            }
        ],
        "fixtures": [],
        "layered_elements": [],
        "needs_confirmation": [],
    }


class TestAlpha131R2Remediation(unittest.TestCase):
    # =========================================================================
    # GROUP A: Wall net area, source handle, missing-area block, & 5 mutations
    # =========================================================================
    def test_a1_wall_net_area_handles_threshold_and_missing_area_block(self):
        payload = _sample_room_split_payload()
        with tempfile.TemporaryDirectory() as td:
            tdp = Path(td)
            src_json = tdp / "split.json"
            xlsx = tdp / "split.xlsx"
            src_json.write_text(json.dumps(payload, ensure_ascii=False), encoding="utf-8")
            sheets, _, _ = xlexp.build_takeoff_sheets(payload, {"dwg_label": "SplitTest"})
            xlexp.write_xlsx(str(xlsx), sheets)

            cells = xlexp._read_xlsx_sheet_cells(str(xlsx), "Tuong_HoanThien")
            # Row 3 = W-PART-L, Row 4 = W-PART-R
            self.assertEqual(cells.get((3, "C")), "W-PART-L")
            self.assertAlmostEqual(float(cells.get((3, "I"), -1)), 0.30, places=3)
            self.assertIn("184C93", str(cells.get((3, "T"), "")))
            self.assertEqual(cells.get((4, "C")), "W-PART-R")
            self.assertAlmostEqual(float(cells.get((4, "I"), -1)), 0.30, places=3)
            self.assertIn("184C94", str(cells.get((4, "T"), "")))

            # Separate threshold row 0.17 m2 (handle 184C95), NOT double-counted in masonry wall total
            all_ids = {str(cells.get((r, "C"), "")): r for r in range(3, 20) if cells.get((r, "C"))}
            self.assertIn("NGUONG-CUA-01", all_ids)
            tr = all_ids["NGUONG-CUA-01"]
            self.assertAlmostEqual(float(cells.get((tr, "I"), -1)), 0.17, places=3)
            self.assertIn("184C95", str(cells.get((tr, "T"), "")))

            # Clean verify MUST PASS
            v_ok = xlexp.verify_takeoff_excel_against_source(str(xlsx), str(src_json))
            self.assertTrue(v_ok["sync_pass"], f"Expected clean verify PASS, got: {v_ok}")
            self.assertEqual(v_ok.get("wall_sync_checked"), 2)
            self.assertAlmostEqual(v_ok.get("wall_net_area_sum_m2", 0.0), 0.60, places=3)
            self.assertAlmostEqual(v_ok.get("threshold_area_sum_m2", 0.0), 0.17, places=3)

            # Missing area on a wall MUST NOT default to 0.00 — must leave I blank and lock BLK|MISSING_AREA!
            p_missing = copy.deepcopy(payload)
            p_missing["walls"][0].pop("net_footprint_area_m2", None)
            p_missing["walls"][0].pop("footprint_area_m2", None)
            xlsx_miss = tdp / "split_miss.xlsx"
            s_m, _, _ = xlexp.build_takeoff_sheets(p_missing, {"dwg_label": "SplitMiss"})
            xlexp.write_xlsx(str(xlsx_miss), s_m)
            c_m = xlexp._read_xlsx_sheet_cells(str(xlsx_miss), "Tuong_HoanThien")
            self.assertEqual(str(c_m.get((3, "I"), "")).strip(), "", "Missing wall area must stay BLANK, never 0.00!")
            self.assertTrue(str(c_m.get((3, "N"), "")).startswith("BLK|"), f"Missing wall area must lock BLK|, got {c_m.get((3, 'N'))}")

    def test_a2_verify_excel_catches_all_five_wall_mutations(self):
        payload = _sample_room_split_payload()
        with tempfile.TemporaryDirectory() as td:
            tdp = Path(td)
            src_json = tdp / "split.json"
            xlsx = tdp / "split.xlsx"
            src_json.write_text(json.dumps(payload, ensure_ascii=False), encoding="utf-8")
            sheets, _, _ = xlexp.build_takeoff_sheets(payload, {"dwg_label": "SplitTest"})
            xlexp.write_xlsx(str(xlsx), sheets)

            # Mutation 1: Change I3 to 0
            m1 = tdp / "m1_i3_zero.xlsx"
            _patch_xlsx_sheet_xml(xlsx, m1, "Tuong_HoanThien", lambda s: _replace_cell_xml(s, "I3", '<c r="I3" s="3"><v>0</v></c>'))
            r1 = xlexp.verify_takeoff_excel_against_source(str(m1), str(src_json))
            self.assertFalse(r1["sync_pass"], "Mutation I3=0 MUST fail verification!")
            msg1 = " ".join(r1.get("wall_sync_issues") or [])
            self.assertIn("I3", msg1)
            self.assertIn("W-PART-L", msg1)

            # Mutation 2: Blank T4
            m2 = tdp / "m2_t4_blank.xlsx"
            _patch_xlsx_sheet_xml(xlsx, m2, "Tuong_HoanThien", lambda s: _replace_cell_xml(s, "T4", '<c r="T4" s="0"/>'))
            r2 = xlexp.verify_takeoff_excel_against_source(str(m2), str(src_json))
            self.assertFalse(r2["sync_pass"], "Mutation blank T4 MUST fail verification!")
            msg2 = " ".join(r2.get("wall_sync_issues") or [])
            self.assertIn("T4", msg2)
            self.assertIn("W-PART-R", msg2)

            # Mutation 3: Swap handles between T3 and T4
            m3 = tdp / "m3_swap_handles.xlsx"
            def _swap_t3_t4(s: str) -> str:
                s = _replace_cell_xml(s, "T3", '<c r="T3" t="inlineStr" s="0"><is><t>184C94</t></is></c>')
                s = _replace_cell_xml(s, "T4", '<c r="T4" t="inlineStr" s="0"><is><t>184C93</t></is></c>')
                return s
            _patch_xlsx_sheet_xml(xlsx, m3, "Tuong_HoanThien", _swap_t3_t4)
            r3 = xlexp.verify_takeoff_excel_against_source(str(m3), str(src_json))
            self.assertFalse(r3["sync_pass"], "Mutation swapped handles MUST fail verification!")
            msg3 = " ".join(r3.get("wall_sync_issues") or [])
            self.assertIn("W-PART-L", msg3)
            self.assertIn("W-PART-R", msg3)

            # Mutation 4: Delete row 4 (W-PART-R)
            m4 = tdp / "m4_delete_row.xlsx"
            _patch_xlsx_sheet_xml(xlsx, m4, "Tuong_HoanThien", lambda s: re.sub(r'<row r="4"[^>]*>.*?</row>', "", s, count=1))
            r4 = xlexp.verify_takeoff_excel_against_source(str(m4), str(src_json))
            self.assertFalse(r4["sync_pass"], "Mutation deleted W-PART-R row MUST fail verification!")
            self.assertIn("W-PART-R", " ".join(r4.get("wall_sync_issues") or []))

            # Mutation 5: Duplicate row W-PART-L (replace row 4 C4 with W-PART-L)
            m5 = tdp / "m5_dup_row.xlsx"
            _patch_xlsx_sheet_xml(xlsx, m5, "Tuong_HoanThien", lambda s: _replace_cell_xml(s, "C4", '<c r="C4" t="inlineStr" s="0"><is><t>W-PART-L</t></is></c>'))
            r5 = xlexp.verify_takeoff_excel_against_source(str(m5), str(src_json))
            self.assertFalse(r5["sync_pass"], "Mutation duplicate W-PART-L row MUST fail verification!")
            msg5 = " ".join(r5.get("wall_sync_issues") or [])
            self.assertIn("DUPLICATE", msg5.upper())
            self.assertIn("W-PART-L", msg5)

    # =========================================================================
    # GROUP B: Post-AutoCAD actual bounds collisions, furniture clash, neighbor diff
    # =========================================================================
    def test_b1_actual_cad_bounds_collision_furniture_walkway_and_neighbor_diff(self):
        # 1. Actual AutoCAD MTEXT & DIM bounds colliding with bed & grid axis 5 MUST FAIL!
        placed_anns = [
            {"id": "LBL-1A", "handle": "184CAD", "kind": "m_text", "bbox": [17167.0, 50791.0, 18817.0, 51271.0]},
            {"id": "DIM-850", "handle": "184CCE", "kind": "dimension", "bbox": [17847.0, 51180.0, 18697.0, 51480.0]},
        ]
        obstacles = [
            {"id": "BED-01", "handle": "163901", "category": "furniture", "bbox": [18150.0, 49600.0, 19850.0, 51550.0]},
            {"id": "AXIS-5", "handle": "163801", "category": "grid_axis", "bbox": [18220.0, 46500.0, 18240.0, 56500.0]},
        ]
        res_bad = vpdf.audit_actual_entity_collisions(placed_anns, obstacles, clearance_mm=40.0)
        self.assertFalse(res_bad["pass"], "MTEXT/DIM overlapping bed & grid axis MUST FAIL!")
        self.assertGreaterEqual(res_bad["collision_count"], 2)

        # Clean placement outside bed & axis -> PASS
        placed_clean = [
            {"id": "LBL-1A-CALLOUT", "handle": "184D01", "kind": "m_leader", "bbox": [20650.0, 50200.0, 22400.0, 50750.0]},
            {"id": "DIM-850-CLEAR", "handle": "184D02", "kind": "dimension", "bbox": [18400.0, 52050.0, 19250.0, 52320.0]},
        ]
        res_ok = vpdf.audit_actual_entity_collisions(placed_clean, obstacles, clearance_mm=40.0)
        self.assertTrue(res_ok["pass"], f"Clean non-overlapping annotations should PASS, got: {res_ok}")

        # 2. Partition-vs-furniture clash & bed-foot walkway clearance audit
        part_audit = vpdf.audit_partition_furniture_and_walkway(
            partition_bbox=[16347.0, 51691.5, 20197.0, 51891.5],
            door_opening_bbox=[17847.0, 51691.5, 18697.0, 51891.5],
            room_furniture=[
                {"id": "WARDROBE-L", "handle": "163910", "kind": "wardrobe", "bbox": [16347.0, 49600.0, 16950.0, 52300.0]},
                {"id": "BED-01", "handle": "163901", "kind": "bed", "bbox": [18150.0, 49600.0, 19850.0, 51550.0]},
            ],
            min_walkway_mm=600.0,
        )
        self.assertFalse(part_audit["pass"])
        self.assertTrue(part_audit["needs_architect_review"])
        self.assertEqual(len(part_audit["furniture_clashes"]), 1)
        self.assertLess(part_audit["min_measured_walkway_mm"], 600.0)

        # 3. Neighbor diff must catch layer change OR 5mm geometry shift even when handle count stays identical!
        before_ents = [
            {"handle": "H1", "entity_type": "line", "layer": "WALL", "color": 7, "bounds": {"min": {"x": 0.0, "y": 0.0, "z": 0.0}, "max": {"x": 1000.0, "y": 0.0, "z": 0.0}}, "geometry": {"kind": "line", "length": 1000.0}},
            {"handle": "H2", "entity_type": "m_text", "layer": "TEXT", "color": 2, "bounds": {"min": {"x": 10.0, "y": 10.0, "z": 0.0}, "max": {"x": 200.0, "y": 100.0, "z": 0.0}}, "geometry": {"plain_text": "WC"}},
        ]
        after_drifted = copy.deepcopy(before_ents)
        after_drifted[0]["layer"] = "KTS_DRAFT_SPLIT"
        after_drifted[1]["bounds"]["max"]["x"] = 205.0
        nd = vpdf.diff_neighbor_entity_snapshots(before_ents, after_drifted)
        self.assertFalse(nd["pass"], "Neighbor layer & geometry drift MUST FAIL diff check!")
        self.assertEqual(nd["changed_count"], 2)

    # =========================================================================
    # GROUP C: Regression evaluator must FAIL on unexempted out-of-space / wrong-room fixture
    # =========================================================================
    def test_c1_zero_orphan_doors_with_wrong_room_or_out_of_space_fixture_must_not_pass(self):
        base_room = {
            "space_id": "SP-01",
            "proposed_function": "Phòng ngủ 1",
            "proposed_function_code": "phong_ngu",
            "boundary_polygon": [[0, 0], [4000, 0], [4000, 4000], [0, 4000]],
        }
        base_door = {
            "opening_id": "OP-01",
            "centroid": {"x": 2000.0, "y": 0.0},
            "width_mm": 900.0,
        }
        # Case 1: 0 orphan doors, 1 fixture placed in WRONG room (toilet inside bedroom) -> MUST FAIL!
        rep_wrong_room = {
            "spaces": [copy.deepcopy(base_room)],
            "openings": [copy.deepcopy(base_door)],
            "fixtures": [
                {"fixture_id": "FIX-BAD-WC", "fixture_kind": "toilet", "centroid": {"x": 2000.0, "y": 2000.0}, "provenance": {"handle": "H_WC1"}},
            ],
        }
        r_wrong = sem.evaluate_semantic_regression_snapshot("TEST_WRONG_ROOM", rep_wrong_room, building_typology="residential_house")
        self.assertEqual(r_wrong["orphan_openings"], 0)
        self.assertEqual(r_wrong["status"], "FAIL", f"0 orphan doors + toilet in bedroom MUST FAIL, got: {r_wrong}")

        # Case 2: 0 orphan doors, 1 UNEXEMPTED out-of-space fixture (like Corpus-B/C) -> MUST FAIL (never PASS)!
        rep_outside = {
            "spaces": [copy.deepcopy(base_room)],
            "openings": [copy.deepcopy(base_door)],
            "fixtures": [
                {"fixture_id": "FIX-BED", "fixture_kind": "bed", "centroid": {"x": 2000.0, "y": 2000.0}, "provenance": {"handle": "H_BED1"}},
                {"fixture_id": "FIX-OUT", "fixture_kind": "lavabo", "centroid": {"x": 9500.0, "y": 9500.0}, "provenance": {"handle": "H_OUT1"}},
            ],
        }
        r_out = sem.evaluate_semantic_regression_snapshot("TEST_OUTSIDE", rep_outside, building_typology="residential_house")
        self.assertEqual(r_out["orphan_openings"], 0)
        self.assertEqual(r_out["status"], "FAIL", f"Unexempted out-of-space fixture MUST FAIL, got: {r_out}")
        self.assertEqual(len(r_out.get("out_of_space_fixture_details") or []), 1)
        self.assertEqual(r_out["out_of_space_fixture_details"][0]["source_handle"], "H_OUT1")

        # Case 3: Pending architect review exemption -> PARTIAL (not PASS!)
        r_part = sem.evaluate_semantic_regression_snapshot(
            "TEST_PENDING",
            rep_outside,
            building_typology="residential_house",
            pending_architect_review_fixtures=[{"fixture_id": "FIX-OUT", "source_handle": "H_OUT1", "reason": "Outside modeled room boundary; needs KTS confirmation"}],
        )
        self.assertEqual(r_part["status"], "PARTIAL", f"Pending architect review fixture MUST return PARTIAL, got: {r_part}")

        # Case 4: Valid evidence-backed exemption -> PASS; incomplete exemption (missing reason/handle) -> rejected (FAIL)
        r_bad_ex = sem.evaluate_semantic_regression_snapshot(
            "TEST_BAD_EX",
            rep_outside,
            building_typology="residential_house",
            exempt_out_of_space_fixtures=[{"fixture_id": "FIX-OUT"}],  # missing source_handle & reason!
        )
        self.assertEqual(r_bad_ex["status"], "FAIL")

        r_good_ex = sem.evaluate_semantic_regression_snapshot(
            "TEST_GOOD_EX",
            rep_outside,
            building_typology="residential_house",
            exempt_out_of_space_fixtures=[{"fixture_id": "FIX-OUT", "source_handle": "H_OUT1", "reason": "Verified exterior garden washbasin outside interior rooms"}],
        )
        self.assertEqual(r_good_ex["status"], "PASS")

    # =========================================================================
    # GROUP D: Conflict approval lock in Excel & sync + Corpus-J 3-level strict loader
    # =========================================================================
    def test_d1_conflict_blocks_excel_cua_formula_and_sync_approve_until_resolved(self):
        raw_min = {
            "source_drawing_name": "CORPUS_K_TEST",
            "spaces": [],
            "openings": [
                {
                    "opening_id": "OP-01",
                    "project_mark": "W1",
                    "mark_status": "conflict",
                    "verification_status": "conflict",
                    "opening_kind": "window",
                    "width_mm": 2250.0,
                    "height_mm": 1350.0,
                    "door_metrics": {"opening_width_mm": 2250.0},
                    "door_assembly": {
                        "assembly_kind": "window",
                        "leaf_count": 4,
                        "operation_type": "swing",
                        "overall_width_mm": 2250.0,
                        "overall_height_mm": 1350.0,
                        "contradictions": ["Schedule floor quantity mismatch: SH-19 lists 02 BỘ vs plan 01 unit (CONF-08)"],
                    },
                    "measurement_kind": "direct_measurement",
                    "confidence": 0.9,
                    "source_handles": ["1D1"],
                    "provenance": {"handle": "1D1"},
                }
            ],
            "fixtures": [],
            "walls": [],
            "layered_elements": [],
        }
        with tempfile.TemporaryDirectory() as td:
            tdp = Path(td)
            xlsx = tdp / "conflict_k.xlsx"
            sheets, _, _ = xlexp.build_takeoff_sheets(raw_min, {"dwg_label": "CORPUS_K_TEST"})
            xlexp.write_xlsx(str(xlsx), sheets)

            # 1. Excel Cua!R3 formula MUST explicitly guard against unresolved conflicts!
            f_r3 = _read_cell_formula(xlsx, "Cua", "R3")
            self.assertTrue(
                ("Xung đột" in f_r3 or "xung đột" in f_r3.lower()),
                f"Cua!R3 formula MUST check for unresolved conflict before returning area! Got: {f_r3}",
            )
            cells_cua = xlexp._read_xlsx_sheet_cells(str(xlsx), "Cua")
            self.assertIn("Xung đột", str(cells_cua.get((3, "C"), "")))
            self.assertIn("Xung đột", str(cells_cua.get((3, "Q"), "")))

            # 2. sync_resolved_model MUST block `approve` on conflicted opening unless `resolve_conflict` with source/reason ran first!
            res_blocked = srm.apply_resolutions(
                raw_min,
                resolutions=[{"action": "approve", "category": "opening", "target_id": "OP-01", "actor": "KTS", "reason": "Try approve without resolving conflict"}],
            )
            self.assertEqual(len(res_blocked["approved_model"]["openings"]), 0, "Conflicted opening MUST NOT enter approved_model without resolving conflict!")
            self.assertTrue(any(b.get("blocked_reason") == "UNRESOLVED_CONFLICT" for b in res_blocked["resolved_model"].get("blocked_approvals") or []))

            # 3. After explicit `resolve_conflict` with source & reason + `approve` -> approved_model unlocks & Excel stays synced!
            res_ok = srm.apply_resolutions(
                raw_min,
                resolutions=[
                    {
                        "action": "resolve_conflict",
                        "category": "opening",
                        "target_id": "OP-01",
                        "actor": "KTS_Lead",
                        "reason": "Confirmed Tầng 2 has 01 physical W1 unit per SH-11 & KT_TANG_2 (SH-19 '02 BỘ' is typo)",
                        "source_evidence": [{"sheet_id": "SH-11", "handle": "12FE4D"}, {"sheet_id": "SH-19", "handle": "17AB0B"}],
                        "updates": {"chosen_quantity": 1, "mark_status": "architect_confirmed", "verification_status": "architect_confirmed"},
                    },
                    {"action": "approve", "category": "opening", "target_id": "OP-01", "actor": "KTS_Lead", "reason": "Approved after conflict resolution"},
                ],
            )
            self.assertEqual(len(res_ok["approved_model"]["openings"]), 1)
            # Re-export approved/resolved Excel and verify JSON <-> Excel parity after decision!
            res_json = tdp / "resolved_after_choice.json"
            res_xlsx = tdp / "resolved_after_choice.xlsx"
            res_json.write_text(json.dumps(res_ok["resolved_model"], ensure_ascii=False), encoding="utf-8")
            s2, _, _ = xlexp.build_takeoff_sheets(res_ok["resolved_model"], {"dwg_label": "CORPUS_K_TEST"})
            xlexp.write_xlsx(str(res_xlsx), s2)
            ver = xlexp.verify_takeoff_excel_against_source(str(res_xlsx), str(res_json))
            self.assertTrue(ver["sync_pass"], f"Post-approval JSON<->Excel verify failed: {ver}")

    def test_d2_corpus_j_three_level_loader_never_silently_skips_missing_levels(self):
        with tempfile.TemporaryDirectory() as td:
            tdp = Path(td)
            # Create only level 1 -> strict loader MUST report INCOMPLETE & list missing level 2 and 3!
            (tdp / "eval_level_1_full_labels.json").write_text(
                json.dumps({
                    "object_detection": {"spaces": {"f1": {"percent": 100.0}}, "openings": {"f1": {"percent": 100.0}}},
                    "area_and_perimeter": {"area_mae_m2": 2.4788},
                    "room_semantics": {"function_accuracy": {"display": "7/10 (70.00%)"}},
                }),
                encoding="utf-8",
            )
            inc = ev.load_corpus_j_three_level_summary(str(tdp))
            self.assertEqual(inc["status"], "INCOMPLETE")
            self.assertEqual(len(inc["missing_levels"]), 2)

        # Against real frozen alpha.13 p11_eval directory -> MUST load ALL 3 exact MAEs!
        p11_dir = REPO_ROOT / "local-acceptance" / "v030-alpha13" / "p11_eval"
        if p11_dir.exists():
            full = ev.load_corpus_j_three_level_summary(str(p11_dir))
            self.assertEqual(full["status"], "COMPLETE", f"Expected all 3 Corpus-J levels loaded, got: {full}")
            self.assertEqual(len(full["missing_levels"]), 0)
            self.assertAlmostEqual(full["levels"]["level_1_full_labels"]["area_mae_m2"], 2.4788, places=4)
            self.assertAlmostEqual(full["levels"]["level_2_hidden_function_labels"]["area_mae_m2"], 2.4788, places=4)
            self.assertAlmostEqual(full["levels"]["level_3_rough_linework_t5_strict"]["area_mae_m2"], 2.5108, places=4)


if __name__ == "__main__":
    unittest.main(verbosity=2)
