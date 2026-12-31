#!/usr/bin/env python3
"""Alpha.13.1 Group A Reproduction & Verification Suite (TDD: written BEFORE fixing Group A).

Reproduces every Group A finding from Review_MCP_AutoCAD_alpha13_2026-12-31.md:
  A1. official_mark (W1..W5, D2, DW1) preserved across resolved JSON, CAD Table, Excel Cua!C, Overlay, SketchUp.
  A2. inferred_function preserved across resolved JSON, CAD Table, Excel Phong!E, and Cua!O (no '(None)').
  A3. opening_type/opening_kind synchronized from prediction (no stale raw 'glazing_partition' / 'unclassified_opening'
      contradicting door_assembly), and explicit conflict preservation (never silently picking one side).
  A4. Untagged openings (project_mark=None) NEVER carry mark_status='dossier_verified'.
  A5. vertical_void_shaft spaces (e.g., SP-09, SP-11) ALWAYS export geometry_role='void_opening_cutout' in SketchUp.
  A6. Independent cell-by-cell verifier MUST FAIL on all 4 deliberate mutations:
      (1) erasing a door mark, (2) mutating opening type, (3) blanking a space function, (4) flipping void -> floor.
  A7. Evaluator reads official_mark on predictions, distinguishes Z/floor BEFORE XY in 2.5D split/duplicate checks
      (roof terrace slab NEVER grouped as duplicate of ground slab), and normalizes window casement <-> swing.
"""
from __future__ import annotations

import copy
import json
import os
import sys
import tempfile
import unittest
import xml.etree.ElementTree as ET
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))

import evaluate_architectural_predictions as ev
import export_takeoff_excel as xlexp
import sync_resolved_model as srm


def _col_to_idx(col: str | int) -> int:
    if isinstance(col, int):
        return col
    val = 0
    for ch in str(col).upper():
        if "A" <= ch <= "Z":
            val = val * 26 + (ord(ch) - ord("A") + 1)
    return val


def _read_xlsx_rows(xlsx_path: Path, sheet_name: str):
    """Pure-stdlib XLSX reader using export_takeoff_excel's own cell reader -> 0-indexed rows."""
    cells = xlexp._read_xlsx_sheet_cells(str(xlsx_path), sheet_name)
    if not cells:
        return []
    norm = {(int(r), _col_to_idx(c)): v for (r, c), v in cells.items()}
    max_r = max(r for (r, _c) in norm.keys())
    max_c = max(c for (_r, c) in norm.keys())
    rows = []
    for r in range(1, max_r + 1):
        row = [norm.get((r, c), "") for c in range(1, max_c + 1)]
        rows.append(row)
    return rows


def _tamper_xlsx_cell(src_xlsx: Path, dst_xlsx: Path, sheet_name: str, row_idx_0: int, col_idx_0: int, new_val: str):
    """Pure-stdlib XLSX cell tamper helper to prove verifier catches Excel drift."""
    sheets_list = []
    for name in ("Phong", "Cua", "VatDung", "CauKien_25D", "Tuong_HoanThien", "Can_XacNhan", "Nguon_QuyTac", "NhatKy_ThayDoi"):
        rows = _read_xlsx_rows(src_xlsx, name)
        if not rows:
            continue
        r2 = [list(r) for r in rows]
        if name == sheet_name:
            while len(r2[row_idx_0]) <= col_idx_0:
                r2[row_idx_0].append("")
            r2[row_idx_0][col_idx_0] = new_val
        max_c = max((len(r) for r in r2), default=1)
        cell_rows = [[xlexp.Cell.text(v) for v in r] for r in r2]
        sheets_list.append((name, cell_rows, [18] * max_c, 2))
    xlexp.write_xlsx(str(dst_xlsx), sheets_list)


def _make_sample_raw_and_pred():
    """Generic architectural fixture (zero project names) mirroring real schema patterns."""
    raw = {
        "source_drawing_name": "Generic_Plan.dwg",
        "floor_label": "Level 2",
        "option_label": "Main",
        "spaces": [
            {
                "space_id": "SP-RAW-01",
                "boundary_polygon": [[0, 0], [4000, 0], [4000, 3000], [0, 3000]],
                "area_m2": 12.0,
            }
        ],
        "openings": [
            {
                "opening_id": "OP-RAW-01",
                "opening_role": "glazing_partition",
                "opening_kind": "glazing_partition",
                "center": {"x": 0.0, "y": 1500.0, "z": 0.0},
                "width_mm": 2250.0,
                "provenance": {"handle": "H101", "layer": "A-GLAZ"},
            },
            {
                "opening_id": "OP-RAW-02",
                "opening_role": "rough_opening_candidate",
                "opening_kind": "unclassified_opening",
                "center": {"x": 4000.0, "y": 1200.0, "z": 0.0},
                "width_mm": 910.0,
                "provenance": {"handle": "H102", "layer": "A-DOOR"},
            },
        ],
        "fixtures": [],
        "walls": [],
        "layered_elements": [],
    }
    pred = {
        "mode": "mode_4_test",
        "dossier_used": True,
        "spaces": [
            {
                "space_id": "SP-01",
                "official_name": "PHÒNG NGỦ",
                "room_code": "PN-01",
                "inferred_function": "phong_ngu",
                "space_boundary_kind": "physical_room",
                "boundary_polygon": [[0, 0], [4000, 0], [4000, 3000], [0, 3000]],
                "area_m2": 12.0,
                "source_handles": ["H001"],
                "source_evidence": [{"sheet": "SH-01", "handle": "H001", "basis": "Room walls"}],
                "verification_status": "dossier_verified",
            },
            {
                "space_id": "SP-02",
                "official_name": "Ô THÔNG TẦNG",
                "room_code": None,
                "inferred_function": "thong_tang",
                "space_boundary_kind": "vertical_void_shaft",
                "boundary_polygon": [[4000, 0], [5500, 0], [5500, 3000], [4000, 3000]],
                "area_m2": 4.5,
                "source_handles": ["H002"],
                "source_evidence": [{"sheet": "SH-01", "handle": "H002", "basis": "X-crossed open shaft"}],
                "verification_status": "conflict",
            },
        ],
        "openings": [
            {
                "opening_id": "OP-01",
                "official_mark": "W1",
                "opening_scope": "exterior_openings",
                "opening_type": "window",
                "centroid": [0.0, 1500.0],
                "rough_opening_width_mm": 2250.0,
                "height_mm": 1350.0,
                "door_assembly": {
                    "assembly_kind": "window",
                    "leaf_count": 4,
                    "operation_type": "casement",
                    "has_fixed_glazing": False,
                    "overall_width_mm": 2250.0,
                    "overall_height_mm": 1350.0,
                },
                "source_handles": ["H101"],
                "source_evidence": [{"sheet": "SH-01", "handle": "H101", "basis": "Window W1"}],
                "verification_status": "dossier_verified",
            },
            {
                "opening_id": "OP-02",
                "official_mark": "D2",
                "opening_scope": "interior_doors",
                "opening_type": "single_swing_door",
                "centroid": [4000.0, 1200.0],
                "rough_opening_width_mm": 910.0,
                "height_mm": 2250.0,
                "door_assembly": {
                    "assembly_kind": "single_swing_door",
                    "leaf_count": 1,
                    "operation_type": "swing",
                    "has_fixed_glazing": False,
                    "overall_width_mm": 910.0,
                    "overall_height_mm": 2250.0,
                },
                "source_handles": ["H102"],
                "source_evidence": [{"sheet": "SH-01", "handle": "H102", "basis": "Door D2"}],
                "verification_status": "dossier_verified",
            },
            {
                "opening_id": "OP-03",
                "official_mark": None,
                "opening_scope": "interior_openings",
                "opening_type": "cased_opening",
                "centroid": [2000.0, 3000.0],
                "rough_opening_width_mm": 880.0,
                "height_mm": None,
                "door_assembly": {
                    "assembly_kind": "cased_opening",
                    "leaf_count": 0,
                    "operation_type": "fixed",
                    "has_fixed_glazing": False,
                },
                "source_handles": ["H103"],
                "source_evidence": [{"sheet": "SH-01", "handle": "H103", "basis": "Untagged cased opening"}],
                "verification_status": "dossier_verified",
            },
            {
                "opening_id": "OP-04",
                "official_mark": "W3",
                "opening_scope": "interior_openings",
                "opening_type": "window",
                "centroid": [4000.0, 2200.0],
                "rough_opening_width_mm": 1200.0,
                "height_mm": 1350.0,
                "door_assembly": {
                    "assembly_kind": "window",
                    "leaf_count": 2,
                    "operation_type": "sliding",
                    "has_fixed_glazing": False,
                    "contradictions": ["Schedule text says 600x1750 1-leaf swing vs detail 1200x1350 2-leaf sliding"],
                },
                "source_handles": ["H104"],
                "source_evidence": [{"sheet": "SH-01", "handle": "H104", "basis": "Conflicting W3"}],
                "verification_status": "conflict",
            },
        ],
        "layered_elements": [
            {
                "element_id": "EL-GND",
                "element_type": "slab",
                "reference_level": "Tầng 1 / Tầng Trệt",
                "footprint_polygon": [[0, 0], [5500, 0], [5500, 3000], [0, 3000]],
                "z_max_mm": 0.0,
                "source_handles": ["H001"],
                "source_evidence": [{"sheet": "SH-01", "handle": "H001", "basis": "Ground slab"}],
            },
            {
                "element_id": "EL-ROOF",
                "element_type": "slab",
                "reference_level": "Tầng Thượng",
                "footprint_polygon": [[0, 0], [5500, 0], [5500, 3000], [0, 3000]],
                "z_max_mm": 10550.0,
                "source_handles": ["H002"],
                "source_evidence": [{"sheet": "SH-01", "handle": "H002", "basis": "Roof terrace slab"}],
            },
        ],
    }
    return raw, pred


class TestAlpha131GroupASyncAndEval(unittest.TestCase):
    def test_a1_a5_sync_preserves_marks_functions_types_conflicts_and_voids(self):
        raw, pred = _make_sample_raw_and_pred()
        bundle = srm.apply_prediction_to_raw(raw, pred, floor_label="Level 2", source_drawing_name="Generic_Plan.dwg")
        res = bundle["resolved_model"]
        ov = bundle["overlay_data"]
        su = res["sketchup_intermediate"]

        with tempfile.TemporaryDirectory() as td:
            xlsx = Path(td) / "out.xlsx"
            sheets, _, _ = xlexp.build_takeoff_sheets(res, {"dwg_label": "Generic_Plan.dwg"})
            xlexp.write_xlsx(str(xlsx), sheets)

            rows_phong = _read_xlsx_rows(xlsx, "Phong")
            rows_cua = _read_xlsx_rows(xlsx, "Cua")

            # A1: official_mark preserved across resolved JSON, Excel Cua!C, CAD Table, Overlay, SketchUp
            op_by_id = {o["opening_id"]: o for o in res["openings"]}
            self.assertEqual(op_by_id["OP-01"]["project_mark"], "W1")
            self.assertEqual(op_by_id["OP-02"]["project_mark"], "D2")
            self.assertEqual(op_by_id["OP-04"]["project_mark"], "W3")
            cua_marks = {
                xlexp._extract_id_from_stable(str(r[18])): str(r[2])
                for r in rows_cua[2:6]
                if len(r) > 18 and xlexp._extract_id_from_stable(str(r[18]))
            }
            self.assertIn("W1", cua_marks["OP-01"])
            self.assertIn("D2", cua_marks["OP-02"])
            self.assertIn("W3", cua_marks["OP-04"])

            # Overlay & SketchUp preserve marks too
            ov_ops = {o["display_id"]: o for o in ov["openings"]}
            self.assertEqual(ov_ops["OP-01"]["project_mark"], "W1")
            su_ops = {o["display_id"]: o for o in su["objects"] if o.get("geometry_role") == "wall_opening"}
            self.assertEqual(su_ops["OP-01"]["project_mark"], "W1")

            # A2: inferred_function preserved across resolved JSON, Excel Phong!E, CAD Table, and Cua!O (NO '(None)'!)
            sp_by_id = {s["space_id"]: s for s in res["spaces"]}
            self.assertEqual(sp_by_id["SP-01"]["proposed_function"], "phong_ngu")
            self.assertEqual(sp_by_id["SP-02"]["proposed_function"], "thong_tang")
            phong_fn_col_e = {str(r[2]): (r[4] if len(r) > 4 else "") for r in rows_phong[2:4] if len(r) > 2}
            self.assertTrue(phong_fn_col_e["SP-01"] and str(phong_fn_col_e["SP-01"]).strip() not in ("", "None"))
            for r in rows_cua[2:6]:
                adj_txt = str(r[14] if len(r) > 14 else "")
                self.assertNotIn("(None)", adj_txt, f"Cua!O leaked '(None)': {adj_txt}")

            # A3: opening_kind synced from prediction (NOT stale raw 'glazing_partition' / 'unclassified_opening'!)
            self.assertEqual(op_by_id["OP-01"]["opening_kind"], "window")
            self.assertEqual(op_by_id["OP-02"]["opening_kind"], "single_swing_door")
            cua_types = {
                xlexp._extract_id_from_stable(str(r[18])): str(r[3]).lower()
                for r in rows_cua[2:6]
                if len(r) > 18 and xlexp._extract_id_from_stable(str(r[18]))
            }
            self.assertNotIn("vách kính", cua_types["OP-01"])
            self.assertNotIn("chưa xác định", cua_types["OP-02"])
            # Conflict opening OP-04 preserves explicit conflict status
            self.assertEqual(op_by_id["OP-04"]["verification_status"], "conflict")
            self.assertEqual(op_by_id["OP-04"]["mark_status"], "conflict")

            # A4: Untagged opening OP-03 (official_mark=None) MUST NOT carry mark_status='dossier_verified'!
            self.assertIsNone(op_by_id["OP-03"]["project_mark"])
            self.assertNotEqual(op_by_id["OP-03"]["mark_status"], "dossier_verified")

            # A5: vertical_void_shaft SP-02 MUST export geometry_role='void_opening_cutout' in SketchUp!
            su_sp2 = next(o for o in su["objects"] if o.get("display_id") == "SP-02")
            self.assertEqual(su_sp2["geometry_role"], "void_opening_cutout")
            self.assertFalse(su_sp2["ready_for_3d_extrusion"])

            # Baseline integrity audit passes cleanly on valid output
            audit_ok = srm.verify_pipeline_sync_integrity(pred, res, excel_path=str(xlsx), overlay_data=ov)
            self.assertTrue(audit_ok["sync_pass"], f"Expected valid sync to PASS, got: {audit_ok}")

    def test_a6_independent_verifier_catches_all_4_mutations(self):
        raw, pred = _make_sample_raw_and_pred()
        bundle = srm.apply_prediction_to_raw(raw, pred, floor_label="Level 2", source_drawing_name="Generic_Plan.dwg")
        res_ok = bundle["resolved_model"]
        ov_ok = bundle["overlay_data"]

        with tempfile.TemporaryDirectory() as td:
            xlsx_ok = Path(td) / "ok.xlsx"
            sheets, _, _ = xlexp.build_takeoff_sheets(res_ok, {"dwg_label": "Generic_Plan.dwg"})
            xlexp.write_xlsx(str(xlsx_ok), sheets)

            # Mutation 1: Erase a door mark in resolved JSON & Excel -> MUST FAIL!
            res_m1 = copy.deepcopy(res_ok)
            res_m1["openings"][0]["project_mark"] = None
            a1 = srm.verify_pipeline_sync_integrity(pred, res_m1, excel_path=str(xlsx_ok), overlay_data=ov_ok)
            self.assertFalse(a1["sync_pass"], "Mutation 1 (erased official_mark) MUST fail sync audit!")

            # Mutation 2: Mutate opening type (window -> glazing_partition) -> MUST FAIL!
            res_m2 = copy.deepcopy(res_ok)
            res_m2["openings"][0]["opening_kind"] = "glazing_partition"
            a2 = srm.verify_pipeline_sync_integrity(pred, res_m2, excel_path=str(xlsx_ok), overlay_data=ov_ok)
            self.assertFalse(a2["sync_pass"], "Mutation 2 (mutated opening type) MUST fail sync audit!")

            # Mutation 3: Blank space function in resolved JSON -> MUST FAIL!
            res_m3 = copy.deepcopy(res_ok)
            res_m3["spaces"][0]["proposed_function"] = None
            res_m3["spaces"][0]["proposed_function_code"] = None
            a3 = srm.verify_pipeline_sync_integrity(pred, res_m3, excel_path=str(xlsx_ok), overlay_data=ov_ok)
            self.assertFalse(a3["sync_pass"], "Mutation 3 (blanked inferred_function) MUST fail sync audit!")

            # Mutation 4: Flip vertical_void_shaft SketchUp role to floor_space_volume -> MUST FAIL!
            res_m4 = copy.deepcopy(res_ok)
            for obj in res_m4["sketchup_intermediate"]["objects"]:
                if obj.get("display_id") == "SP-02":
                    obj["geometry_role"] = "floor_space_volume"
            a4 = srm.verify_pipeline_sync_integrity(pred, res_m4, excel_path=str(xlsx_ok), overlay_data=ov_ok)
            self.assertFalse(a4["sync_pass"], "Mutation 4 (vertical_void_shaft as floor_space_volume) MUST fail sync audit!")

            # Mutation 5: Tamper Excel cell directly (blank Cua!C3 mark) -> MUST FAIL!
            xlsx_m5 = Path(td) / "tampered.xlsx"
            _tamper_xlsx_cell(xlsx_ok, xlsx_m5, "Cua", 2, 2, "Chưa có mã (chờ KTS)")
            a5 = srm.verify_pipeline_sync_integrity(pred, res_ok, excel_path=str(xlsx_m5), overlay_data=ov_ok)
            self.assertFalse(a5["sync_pass"], "Mutation 5 (tampered Excel Cua!C3 mark) MUST fail sync audit!")

            xlsx_m6 = Path(td) / "tampered_fn.xlsx"
            _tamper_xlsx_cell(xlsx_ok, xlsx_m6, "Phong", 2, 4, "")
            a6 = srm.verify_pipeline_sync_integrity(pred, res_ok, excel_path=str(xlsx_m6), overlay_data=ov_ok)
            self.assertFalse(a6["sync_pass"], "Mutation 6 (blanked Excel Phong!E3 function) MUST fail sync audit!")

    def test_a7_evaluator_official_mark_z_before_xy_and_casement_swing(self):
        _, pred = _make_sample_raw_and_pred()
        gt = {
            "corpus_id": "GENERIC_TEST",
            "spaces": [
                {
                    "gt_id": "G-SP-01",
                    "official_name": "PHÒNG NGỦ",
                    "room_code": "PN-01",
                    "function_code": "phong_ngu",
                    "space_boundary_kind": "physical_room",
                    "boundary_polygon": [[0, 0], [4000, 0], [4000, 3000], [0, 3000]],
                    "area_m2": 12.0,
                },
                {
                    "gt_id": "G-SP-02",
                    "official_name": "Ô THÔNG TẦNG",
                    "room_code": None,
                    "function_code": "thong_tang",
                    "space_boundary_kind": "vertical_void_shaft",
                    "boundary_polygon": [[4000, 0], [5500, 0], [5500, 3000], [4000, 3000]],
                    "area_m2": 4.5,
                },
            ],
            "openings": [
                {
                    "gt_id": "G-OP-01",
                    "opening_scope": "exterior_openings",
                    "opening_type": "window",
                    "official_mark": "W1",
                    "mark_requires_dossier": True,
                    "centroid": [0.0, 1500.0],
                    "rough_opening_width_mm": 2250.0,
                    "door_assembly": {"assembly_kind": "window", "leaf_count": 4, "operation_type": "swing"},
                },
                {
                    "gt_id": "G-OP-02",
                    "opening_scope": "interior_doors",
                    "opening_type": "single_swing_door",
                    "official_mark": "D2",
                    "mark_requires_dossier": True,
                    "centroid": [4000.0, 1200.0],
                    "rough_opening_width_mm": 910.0,
                    "door_assembly": {"assembly_kind": "single_swing_door", "leaf_count": 1, "operation_type": "swing"},
                },
            ],
            "layered_elements": [
                {
                    "element_id": "G-EL-GND",
                    "element_type": "slab",
                    "reference_level": "Tầng 1 / Tầng Trệt",
                    "footprint_polygon": [[0, 0], [5500, 0], [5500, 3000], [0, 3000]],
                    "z_max_mm": 0.0,
                }
            ],
            "elevations": [],
            "spatial_relationships": [],
            "conflicts": [],
            "known_source_handles": ["H001", "H002", "H101", "H102", "H103", "H104"],
            "known_sheet_ids": ["SH-01"],
            "known_sheet_handle_pairs": [["SH-01", h] for h in ("H001", "H002", "H101", "H102", "H103", "H104")],
        }
        # Note: pred has EL-ROOF at z_max_mm=10550.0 (Tầng Thượng) AND same XY as G-EL-GND (0.0mm)
        # Also pred OP-01 uses official_mark="W1" and operation_type="casement" vs GT "swing"
        rep = ev.evaluate(gt, pred, config={"dossier_used": True})
        # 1) official_mark must score 2/2 (100%)
        self.assertEqual(rep["openings_and_doors"]["door_mark_exact_by_position"]["numerator"], 2)
        # 2) casement vs swing on window must match (2/2 operation_type)
        self.assertEqual(rep["property_verification"]["door_assembly_operation_accuracy"]["numerator"], 2)
        # 3) EL-ROOF (+10550mm) MUST be 'valid_out_of_gt_scope', NEVER 'split_or_duplicate_of_gt' of ground slab!
        el_audit = rep["object_detection"]["layered_25d_elements"]["audit_breakdown"]
        roof_row = next(r for r in el_audit if r["pred_element_id"] == "EL-ROOF")
        self.assertEqual(
            roof_row["audit_category"],
            "valid_out_of_gt_scope",
            f"Roof slab (+10550mm) wrongly grouped as duplicate of Ground slab (0mm): {roof_row}",
        )


if __name__ == "__main__":
    unittest.main(verbosity=2)
