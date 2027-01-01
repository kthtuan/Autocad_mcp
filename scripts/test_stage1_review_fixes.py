#!/usr/bin/env python3
"""TDD Verification Suite for Stage 1 Review Remediation (`Review_AutoCAD_MCP_Stage1_44ddd26.md`).

Verifies:
  1. Review §3 — Honest Boundary Verification (Python reference matching Rust 1-to-1):
     - Exact 3 short stair-step edges (40..160 mm) NEVER verify (`grid_estimate` & `direct_measurement`)
     - Recessed polygon missing a sub-area -> `unverified_alignment_deviation`
     - Polygon protruding past verified wall inner face (80 mm & 200 mm outer face) -> `failed_protrudes_past_wall_inner_face`
     - Clean aligned `direct_measurement` polygon (0°, 37° rotated, X-mirrored) -> `verified`
     - Omitting `boundary_verified` in `evaluate_partition_feasibility` -> `ROOM_BOUNDARY_VERIFICATION_NOT_PROVIDED` & `allow_write=False`
  2. Review §4 — Real `grid_cell_mm` Metadata Propagation to Excel (ZERO hardcoded 25mm!):
     - 25 mm resolution -> `Phong!G* == "Ước lượng (lưới 25mm)"` + `Nguon_QuyTac == "25mm (25 mm)"`
     - 105 mm resolution -> `Phong!G* == "Ước lượng (lưới 105mm)"` + `Nguon_QuyTac == "105mm (105 mm)"` (zero `"25mm"`!)
     - Missing `grid_cell_mm` (`None`) -> `Phong!G* == "Ước lượng theo lưới, chưa có độ phân giải"` + `Nguon_QuyTac == "... (null)"`
  3. Review §5 — Native `export_takeoff_summary` <-> Raw Recognition <-> Excel 3-Way Reconciliation + 5 Negative Tamper Tests:
     - Positive PASS (both full-floor AND filtered SP-06 subset)
     - Negative Tamper 1: mutated space area in summary -> FAIL (`rc != 0`)
     - Negative Tamper 2: dropped handle on space/opening in summary -> FAIL (`rc != 0`)
     - Negative Tamper 3: swapped entity IDs between two openings / spaces -> FAIL (`rc != 0`)
     - Negative Tamper 4: mismatched `grid_cell_mm` (25 vs 105) in summary -> FAIL (`rc != 0`)
     - Negative Tamper 5: hardcoded `"Ước lượng (lưới 25mm)"` tampered into `.xlsx` when source is `105 mm` -> FAIL (`rc != 0`)
"""
from __future__ import annotations

import copy
import json
import math
import subprocess
import sys
import tempfile
import unittest
import zipfile
from pathlib import Path

SCRIPTS_DIR = Path(__file__).resolve().parent
REPO_ROOT = SCRIPTS_DIR.parent
sys.path.insert(0, str(SCRIPTS_DIR))

import architectural_feasibility as af
import export_takeoff_excel as xlexp
import mcp_plan_adapter as mpa


def _tx(x: float, y: float, rot_deg: float = 0.0, mirror_x: bool = False):
    px = -x if mirror_x else x
    py = y
    if abs(rot_deg) > 1e-9:
        r = math.radians(rot_deg)
        c, s = math.cos(r), math.sin(r)
        px, py = px * c - py * s, px * s + py * c
    return round(px, 2), round(py, 2)


def _make_boundary_plan(mk: str, grid_mm, poly_pts, rot_deg: float = 0.0, mirror_x: bool = False) -> dict:
    def tp(pts):
        return [{"x": _tx(x, y, rot_deg, mirror_x)[0], "y": _tx(x, y, rot_deg, mirror_x)[1]} for x, y in pts]

    def bb(pts):
        t = [_tx(x, y, rot_deg, mirror_x) for x, y in pts]
        return {"min": {"x": min(p[0] for p in t), "y": min(p[1] for p in t)}, "max": {"x": max(p[0] for p in t), "y": max(p[1] for p in t)}}

    def mw(wid, h, x0, y0, x1, y1):
        fp = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
        return {
            "wall_id": wid,
            "thickness_mm": 200.0,
            "length_mm": max(abs(x1 - x0), abs(y1 - y0)),
            "bounds": bb(fp),
            "footprint_polygon": tp(fp),
            "provenance": {"handle": h, "layer": "NETCAT"},
        }

    door_fp = [(500.0, -200.0), (1400.0, -200.0), (1400.0, 0.0), (500.0, 0.0)]
    c0 = _tx(500.0, 0.0, rot_deg, mirror_x)
    c1 = _tx(1400.0, 0.0, rot_deg, mirror_x)
    return {
        "drawing_id": "dwg_py_bnd",
        "drawing_revision": "rev:1",
        "units": "millimeters",
        "grid_cell_mm": grid_mm,
        "data_truncated": False,
        "spaces": [{
            "space_id": "SP-01",
            "existing_name": "PHÒNG NGỦ 1",
            "proposed_function": "Phòng Ngủ",
            "boundary_kind": "wall_enclosed",
            "measurement_kind": mk,
            "grid_cell_mm": grid_mm,
            "area_m2": 14.4,
            "boundary_polygon": tp(poly_pts),
        }],
        "walls": [
            mw("W_W", "HW1", -200.0, 0.0, 0.0, 3600.0),
            mw("W_E", "HW2", 4000.0, 0.0, 4200.0, 3600.0),
            mw("W_N", "HW3", 0.0, 3600.0, 4000.0, 3800.0),
            mw("W_SL", "HW4", 0.0, -200.0, 500.0, 0.0),
            mw("W_SR", "HW5", 1400.0, -200.0, 4000.0, 0.0),
        ],
        "columns": [],
        "openings": [{
            "opening_id": "OP-01",
            "opening_kind": "single_swing_door",
            "opening_role": "door",
            "width_mm": 900.0,
            "bounds": bb(door_fp),
            "closure_line": [{"x": c0[0], "y": c0[1]}, {"x": c1[0], "y": c1[1]}],
            "adjacent_space_ids": ["SP-01"],
            "provenance": {"handle": "HOP1", "layer": "NCUA"},
        }],
        "fixtures": [],
    }


def _make_takeoff_report_and_summaries(grid_cell_mm):
    raw_report = {
        "source_drawing_name": "sample_stage1_r2.dwg",
        "drawing_id": "dwg_stage1_r2_test",
        "drawing_revision": "rev:42",
        "floor_label": "Lầu 1",
        "option_label": "PA1",
        "units": "millimeters",
        "grid_cell_mm": grid_cell_mm,
        "data_truncated": False,
        "spaces": [
            {
                "space_id": "SP-01",
                "existing_name": "SẢNH THANG",
                "proposed_function": "Sảnh tầng",
                "proposed_function_code": "sanh_thang",
                "space_category": "functional_zone",
                "boundary_kind": "wall_enclosed",
                "measurement_kind": "grid_estimate",
                "grid_cell_mm": grid_cell_mm,
                "area_m2": 8.50,
                "polygon_area_m2": 8.50,
                "perimeter_m": 12.0,
                "boundary_hash": "hash_sp01_aaa111",
                "boundary_polygon": [{"x": 0.0, "y": 0.0}, {"x": 3000.0, "y": 0.0}, {"x": 3000.0, "y": 2833.0}, {"x": 0.0, "y": 2833.0}],
                "source_handles": ["HW1", "HW2"],
                "adjacent_opening_ids": ["OP-01"],
                "contained_fixture_ids": [],
                "confidence": 0.90,
                "needs_confirmation": True,
                "confirmation_status": "chờ_xác_nhận",
            },
            {
                "space_id": "SP-06",
                "existing_name": "P. NGỦ CON 1",
                "proposed_function": "Phòng Ngủ",
                "proposed_function_code": "phong_ngu",
                "space_category": "room",
                "boundary_kind": "wall_enclosed",
                "measurement_kind": "grid_estimate",
                "grid_cell_mm": grid_cell_mm,
                "area_m2": 14.43,
                "polygon_area_m2": 14.4286,
                "perimeter_m": 15.8,
                "boundary_hash": "hash_sp06_bbb222",
                "boundary_polygon": [{"x": 3200.0, "y": 0.0}, {"x": 7200.0, "y": 0.0}, {"x": 7200.0, "y": 3607.0}, {"x": 3200.0, "y": 3607.0}],
                "source_handles": ["HW2", "HW3"],
                "adjacent_opening_ids": ["OP-01", "OP-02"],
                "contained_fixture_ids": ["FIX-01"],
                "confidence": 0.94,
                "needs_confirmation": True,
                "confirmation_status": "chờ_xác_nhận",
            },
        ],
        "openings": [
            {
                "opening_id": "OP-01",
                "opening_kind": "single_swing_door",
                "opening_role": "door",
                "width_mm": 900.0,
                "door_metrics": {"opening_width_mm": 900.0, "clear_width_mm": 820.0, "frame_depth_mm": 120.0},
                "door_assembly": {"operation_type": "swing"},
                "adjacent_space_ids": ["SP-01", "SP-06"],
                "measurement_kind": "direct_measurement",
                "project_mark": "D1",
                "mark_status": "matched",
                "provenance": {"handle": "H_OP01", "layer": "NCUA", "block_instance_path": [], "is_from_xref": False},
                "confidence": 0.95,
            },
            {
                "opening_id": "OP-02",
                "opening_kind": "window",
                "opening_role": "window",
                "width_mm": 600.0,
                "door_metrics": {"opening_width_mm": 600.0},
                "door_assembly": {"operation_type": "unknown"},
                "adjacent_space_ids": ["SP-06"],
                "measurement_kind": "direct_measurement",
                "project_mark": None,
                "mark_status": "missing",
                "provenance": {"handle": "H_OP02", "layer": "LAYER5", "block_instance_path": [], "is_from_xref": False},
                "confidence": 0.85,
            },
        ],
        "walls": [
            {
                "wall_id": "WALL-01",
                "length_mm": 3600.0,
                "thickness_mm": 200.0,
                "footprint_area_m2": 0.72,
                "height_mm": None,
                "volume_m3": None,
                "overlap_status": "unique",
                "measurement_kind": "direct_measurement",
                "provenance": {"handle": "HW2", "layer": "NETCAT", "block_instance_path": [], "is_from_xref": False},
            },
            {
                "wall_id": "WALL-02",
                "length_mm": 4000.0,
                "thickness_mm": 200.0,
                "footprint_area_m2": 0.80,
                "height_mm": None,
                "volume_m3": None,
                "overlap_status": "unique",
                "measurement_kind": "direct_measurement",
                "provenance": {"handle": "HW3", "layer": "NETCAT", "block_instance_path": [], "is_from_xref": False},
            },
        ],
        "fixtures": [
            {
                "fixture_id": "FIX-01",
                "category": "bed",
                "label": "Giường đôi",
                "space_id": "SP-06",
                "width_mm": 1800.0,
                "depth_mm": 2000.0,
                "confidence": 0.92,
                "provenance": {"handle": "H_FX01", "layer": "NOI_THAT", "block_name": "GIUONG", "block_instance_path": [], "is_from_xref": False},
            }
        ],
        "columns": [],
        "layered_elements": [],
        "needs_confirmation": [],
        "autocad_tables": [],
    }

    def build_summary(space_filter=None):
        sps = [s for s in raw_report["spaces"] if space_filter is None or s["space_id"] == space_filter]
        kept_ids = {s["space_id"] for s in sps}
        kept_handles = {h.upper() for s in sps for h in s["source_handles"]}
        ops = [o for o in raw_report["openings"] if space_filter is None or any(sid in kept_ids for sid in o["adjacent_space_ids"])]
        ws = [w for w in raw_report["walls"] if space_filter is None or w["provenance"]["handle"].upper() in kept_handles]
        fxs = [f for f in raw_report["fixtures"] if space_filter is None or f["space_id"] in kept_ids]
        return {
            "summary": {
                "provenance_summary": {
                    "drawing_id": raw_report["drawing_id"],
                    "drawing_revision": raw_report["drawing_revision"],
                    "source_drawing_name": raw_report["source_drawing_name"],
                    "units": "Millimeters",
                    "grid_cell_mm": grid_cell_mm,
                    "floor_label": raw_report["floor_label"],
                    "option_label": raw_report["option_label"],
                    "scope_kind": "filtered_space" if space_filter is not None else "full_floor",
                    "space_id_filter": space_filter,
                    "data_truncated": False,
                    "boq_release_allowed": False,
                    "approved_model": 0,
                    "total_spaces": len(sps),
                    "confirmed_eligible_space_count": 0,
                    "pending_review_space_count": len(sps),
                    "total_openings": len(ops),
                    "total_walls": len(ws),
                    "unique_direct_wall_count": len(ws),
                    "pending_review_wall_count": 0,
                    "total_fixtures": len(fxs),
                    "needs_confirmation_count": 0,
                    "governance_notice": "draft",
                },
                "spaces": [
                    {
                        "space_id": s["space_id"],
                        "existing_name": s["existing_name"],
                        "proposed_function": s["proposed_function"],
                        "proposed_function_code": s["proposed_function_code"],
                        "space_category": s["space_category"],
                        "area_m2": s["area_m2"],
                        "polygon_area_m2": s["polygon_area_m2"],
                        "perimeter_m": s["perimeter_m"],
                        "boundary_vertex_count": len(s["boundary_polygon"]),
                        "boundary_kind": s["boundary_kind"],
                        "measurement_kind": s["measurement_kind"],
                        "grid_cell_mm": s["grid_cell_mm"],
                        "boundary_hash": s["boundary_hash"],
                        "verification_status": "grid_estimate_pending_boundary_verification",
                        "needs_confirmation": True,
                        "drawing_id": raw_report["drawing_id"],
                        "revision": raw_report["drawing_revision"],
                        "anchor_handle": s["source_handles"][0],
                        "source_handles": list(s["source_handles"]),
                        "adjacent_opening_ids": list(s["adjacent_opening_ids"]),
                        "contained_fixture_ids": list(s["contained_fixture_ids"]),
                    }
                    for s in sps
                ],
                "openings": [
                    {
                        "opening_id": o["opening_id"],
                        "opening_kind": o["opening_kind"],
                        "opening_role": o["opening_role"],
                        "project_mark": o["project_mark"],
                        "mark_status": o["mark_status"],
                        "operation_type": o["door_assembly"]["operation_type"],
                        "width_mm": o["width_mm"],
                        "clear_width_mm": o["door_metrics"].get("clear_width_mm"),
                        "frame_depth_mm": o["door_metrics"].get("frame_depth_mm"),
                        "host_wall_thickness_mm": None,
                        "has_closure_line": False,
                        "adjacent_space_ids": list(o["adjacent_space_ids"]),
                        "measurement_kind": o["measurement_kind"],
                        "verification_status": "geometry_measured_height_unknown",
                        "drawing_id": raw_report["drawing_id"],
                        "revision": raw_report["drawing_revision"],
                        "handle": o["provenance"]["handle"],
                        "source_entity_handle": None,
                        "block_name": None,
                        "block_instance_path": [],
                        "layer": o["provenance"]["layer"],
                        "is_from_xref": False,
                    }
                    for o in ops
                ],
                "walls": [
                    {
                        "wall_id": w["wall_id"],
                        "length_mm": w["length_mm"],
                        "thickness_mm": w["thickness_mm"],
                        "footprint_area_m2": w["footprint_area_m2"],
                        "height_mm": None,
                        "volume_m3": None,
                        "overlap_status": w["overlap_status"],
                        "measurement_kind": w["measurement_kind"],
                        "verification_status": "footprint_measured_height_and_opening_deduction_missing",
                        "drawing_id": raw_report["drawing_id"],
                        "revision": raw_report["drawing_revision"],
                        "handle": w["provenance"]["handle"],
                        "source_entity_handle": None,
                        "block_instance_path": [],
                        "layer": w["provenance"]["layer"],
                        "is_from_xref": False,
                    }
                    for w in ws
                ],
                "fixtures": [
                    {
                        "fixture_id": f["fixture_id"],
                        "category": f["category"],
                        "label": f["label"],
                        "space_id": f["space_id"],
                        "measurement_kind": "direct_measurement",
                        "verification_status": "observed_pending_signoff",
                        "drawing_id": raw_report["drawing_id"],
                        "revision": raw_report["drawing_revision"],
                        "handle": f["provenance"]["handle"],
                        "block_name": f["provenance"].get("block_name"),
                        "block_instance_path": [],
                        "layer": f["provenance"]["layer"],
                        "is_from_xref": False,
                    }
                    for f in fxs
                ],
                "needs_confirmation": [],
                "autocad_tables": [],
            }
        }

    return raw_report, build_summary(None), build_summary("SP-06")


class TestStage1ReviewFixes(unittest.TestCase):
    def test_01_boundary_verification_exact_3_steps_recessed_protruding_clean_and_missing_flag(self):
        # 1a. Exact 3 short stair-step edges (105 mm) -> MUST NOT verify
        step3 = [(0, 0), (4000, 0), (4000, 3495), (3895, 3495), (3895, 3600), (220, 3600), (220, 3495), (0, 3495)]
        res_g = mpa.audit_and_adapt_space_from_mcp_plan(_make_boundary_plan("grid_estimate", 105.0, step3), "SP-01")
        ba_g = res_g["boundary_integrity_audit"]
        self.assertEqual(ba_g["short_raster_step_edges"], 3)
        self.assertFalse(ba_g["boundary_verified"])
        self.assertEqual(ba_g["boundary_verification_status"], "unverified_grid_estimate")
        self.assertTrue(ba_g["is_grid_estimate"])
        self.assertTrue(ba_g["is_grid_raster_polygon"])
        self.assertEqual(ba_g["grid_cell_mm"], 105.0)
        self.assertIn("BOUNDARY_MEASUREMENT_IS_GRID_ESTIMATE_NOT_DIRECT_VECTOR", ba_g["issues"])
        self.assertIn("GRID_RASTER_STAIRSTEP_POLYGON_UNVERIFIED", ba_g["issues"])

        # 1b. Recessed polygon missing sub-area -> unverified_alignment_deviation
        rec = [(0, 0), (4000, 0), (4000, 3100), (3100, 3100), (3100, 3600), (0, 3600)]
        res_r = mpa.audit_and_adapt_space_from_mcp_plan(_make_boundary_plan("direct_measurement", None, rec), "SP-01")
        self.assertFalse(res_r["boundary_integrity_audit"]["boundary_verified"])
        self.assertEqual(res_r["boundary_integrity_audit"]["boundary_verification_status"], "unverified_alignment_deviation")
        self.assertGreaterEqual(res_r["boundary_integrity_audit"]["wall_alignment_audit"]["max_edge_deviation_mm"], 450.0)

        # 1c. Protruding past verified wall inner face (80 mm AND 200 mm outer face) -> failed_protrudes_past_wall_inner_face
        for ex in (4080.0, 4200.0):
            res_p = mpa.audit_and_adapt_space_from_mcp_plan(
                _make_boundary_plan("direct_measurement", None, [(0, 0), (ex, 0), (ex, 3600), (0, 3600)]), "SP-01"
            )
            self.assertFalse(res_p["boundary_integrity_audit"]["boundary_verified"])
            self.assertEqual(res_p["boundary_integrity_audit"]["boundary_verification_status"], "failed_protrudes_past_wall_inner_face")
            self.assertIn("BOUNDARY_PROTRUDES_PAST_VERIFIED_WALL_INNER_FACE", res_p["boundary_integrity_audit"]["issues"])

        # 1d. Clean aligned direct_measurement (0°, 37° rotated, X-mirrored) -> verified!
        clean = [(0, 0), (4000, 0), (4000, 3600), (0, 3600)]
        for rot, mx in ((0.0, False), (37.0, False), (0.0, True), (37.0, True)):
            res_c = mpa.audit_and_adapt_space_from_mcp_plan(
                _make_boundary_plan("direct_measurement", None, clean, rot_deg=rot, mirror_x=mx), "SP-01"
            )
            self.assertTrue(res_c["boundary_integrity_audit"]["boundary_verified"], f"rot={rot} mx={mx}: {res_c['boundary_integrity_audit']}")
            self.assertEqual(res_c["boundary_integrity_audit"]["boundary_verification_status"], "verified")
            self.assertEqual(res_c["boundary_integrity_audit"]["issues"], [])

        # 1e. Missing boundary_verified in evaluate_partition_feasibility -> fail-closed (NEVER default True!)
        sc_omit = {
            "user_intent": "split_enclosed_rooms",
            "existing_room_function": "bedroom",
            "room_polygon": [[0, 0], [4500, 0], [4500, 4800], [0, 4800]],
            "host_solid_walls": [
                {"id": "W1", "segment": [[0, 0], [0, 4800]], "wall_provenance": "verified_cad_wall_entity", "structural_support_verified": True, "source_handles": ["H1"]},
                {"id": "W2", "segment": [[4500, 0], [4500, 4800]], "wall_provenance": "verified_cad_wall_entity", "structural_support_verified": True, "source_handles": ["H2"]},
            ],
            "host_openings": [],
            "furniture": [],
            "proposal": {"wall_axis_segment": [[0, 2400], [4500, 2400]], "wall_thickness_mm": 100.0, "secondary_space_function": "workspace"},
        }
        ev = af.evaluate_partition_feasibility(sc_omit)
        self.assertFalse(ev["feasible"])
        self.assertFalse(ev["allow_write"])
        self.assertIsNone(ev["functional_area_audit"]["boundary_verified"])
        self.assertEqual(ev["functional_area_audit"]["boundary_verification_status"], "unverified_not_provided")
        self.assertIn("ROOM_BOUNDARY_VERIFICATION_NOT_PROVIDED", {r["code"] for r in ev["rejection_reasons"]})

    def test_02_excel_grid_cell_mm_two_resolutions_25mm_105mm_and_missing_none(self):
        with tempfile.TemporaryDirectory() as td:
            td_p = Path(td)
            for tag, grid_mm, exp_phong_g, exp_nq_grid in [
                ("res_25", 25.0, "Ước lượng (lưới 25mm)", "25mm (25 mm)"),
                ("res_105", 105.0, "Ước lượng (lưới 105mm)", "105mm (105 mm)"),
                ("res_none", None, "Ước lượng theo lưới, chưa có độ phân giải", "Chưa có thông số độ phân giải lưới (null)"),
            ]:
                raw, sum_full, sum_sp6 = _make_takeoff_report_and_summaries(grid_mm)
                raw_p = td_p / f"{tag}_raw.json"
                full_p = td_p / f"{tag}_sum_full.json"
                sp6_p = td_p / f"{tag}_sum_sp06.json"
                raw_p.write_text(json.dumps(raw, ensure_ascii=False, indent=2), encoding="utf-8")
                full_p.write_text(json.dumps(sum_full, ensure_ascii=False, indent=2), encoding="utf-8")
                sp6_p.write_text(json.dumps(sum_sp6, ensure_ascii=False, indent=2), encoding="utf-8")

                out_dir = td_p / tag
                p_exp = subprocess.run(
                    [sys.executable, "-B", str(SCRIPTS_DIR / "export_takeoff_excel.py"),
                     "--input", str(raw_p), "--out-dir", str(out_dir), "--prefix", tag],
                    capture_output=True, text=True, encoding="utf-8",
                )
                self.assertEqual(p_exp.returncode, 0, f"{tag} export failed: {p_exp.stderr}")
                xlsx_p = out_dir / f"{tag}_takeoff.xlsx"

                phong = xlexp._read_xlsx_sheet_cells(str(xlsx_p), "Phong")
                nq = xlexp._read_xlsx_sheet_cells(str(xlsx_p), "Nguon_QuyTac")
                nq_map = {str(nq.get((r, "A"), "")).strip(): str(nq.get((r, "B"), "")).strip() for r in range(3, 30)}
                self.assertEqual(phong.get((3, "G")), exp_phong_g, f"{tag} Phong!G3 mismatch")
                self.assertEqual(phong.get((4, "G")), exp_phong_g, f"{tag} Phong!G4 mismatch")
                self.assertEqual(nq_map.get("Độ phân giải lưới phân khu (grid_cell_mm)"), exp_nq_grid, f"{tag} Nguon_QuyTac mismatch")
                if grid_mm != 25.0:
                    self.assertNotIn("25mm", str(phong.get((3, "G"))), f"{tag} leaked hardcoded 25mm!")

                # 3-way CLI verify PASS (full + SP-06 filtered)
                p_ver = subprocess.run(
                    [sys.executable, "-B", str(SCRIPTS_DIR / "export_takeoff_excel.py"),
                     "--verify-excel", str(xlsx_p),
                     "--source-json", str(raw_p),
                     "--summary-json", str(full_p),
                     "--filtered-summary-json", str(sp6_p)],
                    capture_output=True, text=True, encoding="utf-8",
                )
                self.assertEqual(p_ver.returncode, 0, f"{tag} verify failed: {p_ver.stdout}\n{p_ver.stderr}")
                ver_j = json.loads(p_ver.stdout)
                self.assertTrue(ver_j["sync_pass"])
                self.assertTrue(ver_j["native_summary_reconciliation_pass"])
                self.assertEqual(len(ver_j["native_summary_reconciliations"]), 2)

    def test_03_negative_tamper_tests_mutated_value_dropped_handle_swapped_ids_and_grid_mismatch(self):
        with tempfile.TemporaryDirectory() as td:
            td_p = Path(td)
            raw, sum_full, sum_sp6 = _make_takeoff_report_and_summaries(105.0)
            raw_p = td_p / "raw.json"
            full_p = td_p / "sum_full.json"
            sp6_p = td_p / "sum_sp06.json"
            raw_p.write_text(json.dumps(raw, ensure_ascii=False, indent=2), encoding="utf-8")
            full_p.write_text(json.dumps(sum_full, ensure_ascii=False, indent=2), encoding="utf-8")
            sp6_p.write_text(json.dumps(sum_sp6, ensure_ascii=False, indent=2), encoding="utf-8")

            p_exp = subprocess.run(
                [sys.executable, "-B", str(SCRIPTS_DIR / "export_takeoff_excel.py"),
                 "--input", str(raw_p), "--out-dir", str(td_p / "xl"), "--prefix", "t"],
                capture_output=True, text=True, encoding="utf-8",
            )
            self.assertEqual(p_exp.returncode, 0)
            xlsx_p = td_p / "xl" / "t_takeoff.xlsx"

            def run_cli(s_path: Path, x_path: Path = xlsx_p, filtered: bool = False):
                cmd = [
                    sys.executable, "-B", str(SCRIPTS_DIR / "export_takeoff_excel.py"),
                    "--verify-excel", str(x_path), "--source-json", str(raw_p),
                ]
                cmd.extend(["--filtered-summary-json" if filtered else "--summary-json", str(s_path)])
                return subprocess.run(cmd, capture_output=True, text=True, encoding="utf-8")

            # Tamper 1: Mutate 1 area value in SP-06 filtered summary (14.43 -> 15.00)
            t1 = copy.deepcopy(sum_sp6)
            t1["summary"]["spaces"][0]["area_m2"] = 15.00
            p1 = td_p / "t1_mutated_area.json"
            p1.write_text(json.dumps(t1), encoding="utf-8")
            r1 = run_cli(p1, filtered=True)
            self.assertNotEqual(r1.returncode, 0, "Tamper 1 (mutated area) MUST fail!")
            self.assertIn("SUMMARY_SPACE_AREA_MISMATCH", r1.stdout)

            # Tamper 2: Drop provenance handle from an opening in summary
            t2 = copy.deepcopy(sum_full)
            t2["summary"]["openings"][0]["handle"] = ""
            p2 = td_p / "t2_dropped_handle.json"
            p2.write_text(json.dumps(t2), encoding="utf-8")
            r2 = run_cli(p2)
            self.assertNotEqual(r2.returncode, 0, "Tamper 2 (dropped handle) MUST fail!")
            self.assertIn("SUMMARY_OPENING_MISSING_HANDLE", r2.stdout)

            # Tamper 3: Swap IDs between OP-01 and OP-02 in summary
            t3 = copy.deepcopy(sum_full)
            t3["summary"]["openings"][0]["opening_id"], t3["summary"]["openings"][1]["opening_id"] = (
                t3["summary"]["openings"][1]["opening_id"],
                t3["summary"]["openings"][0]["opening_id"],
            )
            p3 = td_p / "t3_swapped_ids.json"
            p3.write_text(json.dumps(t3), encoding="utf-8")
            r3 = run_cli(p3)
            self.assertNotEqual(r3.returncode, 0, "Tamper 3 (swapped IDs) MUST fail!")
            self.assertIn("SUMMARY_OPENING_HANDLE_MISMATCH", r3.stdout)

            # Tamper 4: Mismatch grid_cell_mm (25.0 instead of 105.0) in summary
            t4 = copy.deepcopy(sum_full)
            t4["summary"]["provenance_summary"]["grid_cell_mm"] = 25.0
            t4["summary"]["spaces"][0]["grid_cell_mm"] = 25.0
            p4 = td_p / "t4_grid_mismatch.json"
            p4.write_text(json.dumps(t4), encoding="utf-8")
            r4 = run_cli(p4)
            self.assertNotEqual(r4.returncode, 0, "Tamper 4 (grid_cell_mm mismatch) MUST fail!")
            self.assertIn("SUMMARY_GRID_CELL_MM_MISMATCH", r4.stdout)

            # Tamper 5: Tamper Excel Phong sheet XML to replace "lưới 105mm" with hardcoded "lưới 25mm"
            tampered_xlsx = td_p / "t5_hardcoded_25mm.xlsx"
            with zipfile.ZipFile(xlsx_p, "r") as zin, zipfile.ZipFile(tampered_xlsx, "w", zipfile.ZIP_DEFLATED) as zout:
                for info in zin.infolist():
                    data = zin.read(info.filename)
                    if info.filename.startswith("xl/worksheets/sheet1.xml"):
                        txt = data.decode("utf-8").replace("Ước lượng (lưới 105mm)", "Ước lượng (lưới 25mm)")
                        data = txt.encode("utf-8")
                    zout.writestr(info, data)
            r5 = run_cli(full_p, x_path=tampered_xlsx)
            self.assertNotEqual(r5.returncode, 0, "Tamper 5 (hardcoded 25mm in Excel) MUST fail!")
            self.assertIn("TAMPER_READONLY_G", r5.stdout)

    def test_04_reconciler_catches_duplicate_id_replacement_filtered_drop_missing_scope_and_header_mismatch(self):
        """Review r2 §3 negative tests:
        - Replacing OP-02 with an exact duplicate of OP-01 (row count unchanged!) MUST FAIL.
        - Replacing WALL-02 with a duplicate of WALL-01 MUST FAIL.
        - Dropping 1 opening from filtered SP-06 subset (even with faked header total!) MUST FAIL.
        - Passing filtered summary with NO explicit scope (no space_id_filter, no --filtered-space-id) MUST FAIL.
        - Mutating provenance_summary header totals MUST FAIL.
        - Legacy filtered summary without space_id_filter PASSES when --filtered-space-id SP-06 is given explicitly.
        """
        with tempfile.TemporaryDirectory() as td:
            td_p = Path(td)
            raw, sum_full, sum_sp6 = _make_takeoff_report_and_summaries(105.0)
            raw_p = td_p / "raw.json"
            full_p = td_p / "sum_full.json"
            sp6_p = td_p / "sum_sp06.json"
            raw_p.write_text(json.dumps(raw, ensure_ascii=False, indent=2), encoding="utf-8")
            full_p.write_text(json.dumps(sum_full, ensure_ascii=False, indent=2), encoding="utf-8")
            sp6_p.write_text(json.dumps(sum_sp6, ensure_ascii=False, indent=2), encoding="utf-8")

            p_exp = subprocess.run(
                [sys.executable, "-B", str(SCRIPTS_DIR / "export_takeoff_excel.py"),
                 "--input", str(raw_p), "--out-dir", str(td_p / "xl"), "--prefix", "r2"],
                capture_output=True, text=True, encoding="utf-8",
            )
            self.assertEqual(p_exp.returncode, 0)
            xlsx_p = td_p / "xl" / "r2_takeoff.xlsx"

            def run_cli(s_path: Path, x_path: Path = xlsx_p, filtered: bool = False, space_id: str = ""):
                cmd = [
                    sys.executable, "-B", str(SCRIPTS_DIR / "export_takeoff_excel.py"),
                    "--verify-excel", str(x_path), "--source-json", str(raw_p),
                ]
                cmd.extend(["--filtered-summary-json" if filtered else "--summary-json", str(s_path)])
                if space_id:
                    cmd.extend(["--filtered-space-id", space_id])
                return subprocess.run(cmd, capture_output=True, text=True, encoding="utf-8")

            # Negative 6: Replace OP-02 with an exact duplicate of OP-01 (row count unchanged: 2 == 2!)
            t6 = copy.deepcopy(sum_full)
            t6["summary"]["openings"][1] = copy.deepcopy(t6["summary"]["openings"][0])
            p6 = td_p / "t6_dup_op01_over_op02.json"
            p6.write_text(json.dumps(t6), encoding="utf-8")
            r6 = run_cli(p6)
            self.assertNotEqual(r6.returncode, 0, "Tamper 6 (OP-02 replaced by duplicate OP-01) MUST fail!")
            self.assertIn("SUMMARY_OPENING_DUPLICATE_ID (OP-01)", r6.stdout)
            self.assertIn("SUMMARY_OPENING_VS_EXPECTED_MISSING_IDS", r6.stdout)
            self.assertIn("OP-02", r6.stdout)

            # Negative 7: Replace WALL-02 with an exact duplicate of WALL-01 (row count unchanged!)
            t7 = copy.deepcopy(sum_full)
            t7["summary"]["walls"][1] = copy.deepcopy(t7["summary"]["walls"][0])
            p7 = td_p / "t7_dup_wall01_over_wall02.json"
            p7.write_text(json.dumps(t7), encoding="utf-8")
            r7 = run_cli(p7)
            self.assertNotEqual(r7.returncode, 0, "Tamper 7 (WALL-02 replaced by duplicate WALL-01) MUST fail!")
            self.assertIn("SUMMARY_WALL_DUPLICATE_ID (WALL-01)", r7.stdout)
            self.assertIn("SUMMARY_WALL_VS_EXPECTED_MISSING_IDS", r7.stdout)
            self.assertIn("WALL-02", r7.stdout)

            # Negative 8a: Drop 1 opening from filtered SP-06 summary (leaving header total_openings=2)
            t8a = copy.deepcopy(sum_sp6)
            t8a["summary"]["openings"].pop()
            p8a = td_p / "t8a_filtered_drop_op.json"
            p8a.write_text(json.dumps(t8a), encoding="utf-8")
            r8a = run_cli(p8a, filtered=True)
            self.assertNotEqual(r8a.returncode, 0, "Tamper 8a (dropped opening in filtered SP-06) MUST fail!")
            self.assertIn("SUMMARY_OPENING_VS_EXPECTED_MISSING_IDS", r8a.stdout)
            self.assertIn("OP-02", r8a.stdout)
            self.assertIn("SUMMARY_HEADER_TOTAL_OPENINGS_MISMATCH", r8a.stdout)

            # Negative 8b: Drop 1 opening from filtered SP-06 AND fake header total_openings=1 -> STILL MUST FAIL!
            t8b = copy.deepcopy(t8a)
            t8b["summary"]["provenance_summary"]["total_openings"] = 1
            p8b = td_p / "t8b_filtered_drop_op_faked_hdr.json"
            p8b.write_text(json.dumps(t8b), encoding="utf-8")
            r8b = run_cli(p8b, filtered=True)
            self.assertNotEqual(r8b.returncode, 0, "Tamper 8b (dropped opening + faked header in filtered SP-06) MUST fail!")
            self.assertIn("SUMMARY_OPENING_VS_EXPECTED_MISSING_IDS", r8b.stdout)
            self.assertIn("OP-02", r8b.stdout)

            # Negative 9: Filtered summary with NO explicit scope (no space_id_filter and no --filtered-space-id) -> FAIL CLOSED!
            t9 = copy.deepcopy(sum_sp6)
            t9["summary"]["provenance_summary"].pop("space_id_filter", None)
            t9["summary"]["provenance_summary"].pop("scope_kind", None)
            p9 = td_p / "t9_filtered_no_scope.json"
            p9.write_text(json.dumps(t9), encoding="utf-8")
            r9_fail = run_cli(p9, filtered=True)
            self.assertNotEqual(r9_fail.returncode, 0, "Tamper 9 (unscoped filtered summary) MUST fail closed!")
            self.assertIn("SUMMARY_FILTERED_SCOPE_MISSING", r9_fail.stdout)
            # Same legacy JSON PASSES when explicit --filtered-space-id SP-06 is provided!
            r9_ok = run_cli(p9, filtered=True, space_id="SP-06")
            self.assertEqual(r9_ok.returncode, 0, f"Explicit --filtered-space-id SP-06 must pass: {r9_ok.stdout}")

            # Negative 10: Mutate provenance_summary header total_fixtures (1 -> 99) -> MUST FAIL!
            t10 = copy.deepcopy(sum_full)
            t10["summary"]["provenance_summary"]["total_fixtures"] = 99
            p10 = td_p / "t10_hdr_total_mismatch.json"
            p10.write_text(json.dumps(t10), encoding="utf-8")
            r10 = run_cli(p10)
            self.assertNotEqual(r10.returncode, 0, "Tamper 10 (header total_fixtures mismatch) MUST fail!")
            self.assertIn("SUMMARY_HEADER_TOTAL_FIXTURES_MISMATCH", r10.stdout)

            # Negative 11: Duplicate opening ID inside Excel Cua XML (OP-02 -> OP-01) -> MUST FAIL!
            dup_xlsx = td_p / "t11_excel_dup_op.xlsx"
            replaced_excel_op = False
            with zipfile.ZipFile(xlsx_p, "r") as zin, zipfile.ZipFile(dup_xlsx, "w", zipfile.ZIP_DEFLATED) as zout:
                for info in zin.infolist():
                    data = zin.read(info.filename)
                    if info.filename.startswith("xl/worksheets/sheet2.xml"):
                        txt = data.decode("utf-8")
                        self.assertIn("id:OP-02", txt, "Precondition: sheet2.xml must contain id:OP-02")
                        txt = txt.replace("id:OP-02", "id:OP-01")
                        replaced_excel_op = True
                        data = txt.encode("utf-8")
                    zout.writestr(info, data)
            self.assertTrue(replaced_excel_op)
            r11 = run_cli(full_p, x_path=dup_xlsx)
            self.assertNotEqual(r11.returncode, 0, "Tamper 11 (duplicate OP-01 in Excel Cua) MUST fail!")
            self.assertIn("EXCEL_OPENING_DUPLICATE_ID (OP-01)", r11.stdout)
            self.assertIn("EXCEL_OPENING_VS_RAW_MISSING_IDS", r11.stdout)


if __name__ == "__main__":
    unittest.main(verbosity=2)
