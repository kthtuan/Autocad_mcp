#!/usr/bin/env python3
"""
MCP_AutoCAD v0.3.0-alpha.11.1 r4 — Sync Integrity, Zero-Object Guard, 2.5D Area & Evaluator Test Suite
======================================================================================================
Verifies ALL r4 remediation items (Items 1, 2, 3, 4A-4D, 6) with positive & adversarial tests:
  - R4-01 (Item 1): Loss-free opening propagation across Prediction -> Resolved JSON -> CAD Table
                    -> Excel `Cua` -> Overlay -> SketchUp (including WBLOCK-reminted centroid fallback,
                    prediction-only openings absent from raw MCP, and shared tag handles!)
  - R4-02 (Item 2): Zero-object guard blocks false PASS when openings/spaces/2.5D drop to 0 OR when
                    source JSON + Excel contain 0 objects (non-zero CLI exit code!).
  - R4-03 (Item 3): Exact analytical 2D projection area for 2.5D layered_elements (including `[[x,y]]`
                    list polygons, interior holes, missing-footprint N/A, and zero-area rejection).
  - R4-04 (Item 4A): Z-aware 2.5D layered_elements matching prevents stacked identical-XY floor slab
                     swaps while still catching genuine single-slab elevation errors!
  - R4-05 (Item 4B): `normalize_room_code` preserves `PNC` / `PK` / `PT`, maps `P. NGỦ CHÍNH` -> `PNC`,
                     and keeps numbered rooms (`WC02` vs `WC03`, `PN02` vs `PN03`) strictly distinct.
  - R4-06 (Item 4C): VNI `Ñ3`/`Ñ8` decoding & non-header detail spec notes (`KEY : VALUE`, WxH titles)
                     verified cleanly while bare schedule headers (`NG/ QUANTITY`) remain rejected.
  - R4-07 (Item 4D): Generic conflict concept + 2-char mark target matching (`VK4/VK3`, `Đ8/DW`, `S5`)
                     without any project hardcoding; wrong target still rejected.
  - R4-08 (Item 6): Strict separation between `recognition_accuracy` and `data_sync_accuracy`.
"""

from __future__ import annotations

import copy
import json
import os
import subprocess
import sys
import tempfile

SCRIPT_DIR = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, SCRIPT_DIR)

import evaluate_architectural_predictions as ev  # noqa: E402
import sync_resolved_model as sync_mod  # noqa: E402
import export_takeoff_excel as exporter  # noqa: E402
import prepare_raw_eval_packet as raw_pkt  # noqa: E402
import render_architectural_overlays as vis  # noqa: E402


def rect(x0, y0, x1, y1):
    return [[x0, y0], [x1, y0], [x1, y1], [x0, y1]]


def run_all() -> int:
    results = []
    tmpdir = tempfile.mkdtemp(prefix="mcp_r4_tests_")

    def rec(tid, desc, ok, detail=None):
        results.append({"id": tid, "desc": desc, "pass": bool(ok), "detail": detail})
        print(f"  [{tid}] {'PASS' if ok else 'FAIL'} | {desc}")

    # =========================================================================
    # R4-01 (Item 1): Loss-free opening sync across all 5 stages
    #   Raw MCP has 2 openings with WBLOCK-reminted handles (R_WB1, R_WB2) + 1 false raw candidate (R_FP).
    #   Prediction has 5 openings (2 match raw by centroid <= 600mm, 3 absent from raw MCP, 2 share handle!).
    # =========================================================================
    raw_payload = {
        "report": {
            "source_drawing_name": "r4_sync_test.dwg",
            "drawing_id": "dwg-r4-01",
            "floor_label": "L2",
            "units": "millimeters",
            "spaces": [],
            "openings": [
                {
                    "opening_id": "RAW-OP-01",
                    "opening_kind": "single_swing_door",
                    "width_mm": 900.0,
                    "center": {"x": 1020.0, "y": 500.0, "z": 0.0},
                    "provenance": {"handle": "R_WB1", "layer": "A-DOOR"},
                },
                {
                    "opening_id": "RAW-OP-02",
                    "opening_kind": "window",
                    "width_mm": 1400.0,
                    "center": {"x": 4010.0, "y": 0.0, "z": 0.0},
                    "provenance": {"handle": "R_WB2", "layer": "A-WIN"},
                },
                {
                    "opening_id": "RAW-OP-FP",
                    "opening_kind": "unclassified_opening",
                    "width_mm": 500.0,
                    "center": {"x": 9900.0, "y": 9900.0, "z": 0.0},
                    "provenance": {"handle": "R_FP", "layer": "A-MISC"},
                },
            ],
            "layered_elements": [],
            "walls": [],
            "columns": [],
            "fixtures": [],
        }
    }
    pred_payload = {
        "mode": "r4_mode4_test",
        "dossier_used": True,
        "skill_used": True,
        "spaces": [
            {
                "space_id": "SP-01",
                "room_code": "PNC",
                "existing_name": "P. NGỦ CHÍNH",
                "function_code": "bedroom",
                "boundary_polygon": rect(0, 0, 5000, 4000),
                "area_m2": 20.0,
                "floor_level_mm": 3800.0,
                "verification_status": "dossier_verified",
            }
        ],
        "openings": [
            # Matches RAW-OP-01 by centroid (dist=20mm, different WBLOCK handle!)
            {
                "opening_id": "OP-01",
                "opening_scope": "interior_doors",
                "opening_type": "door",
                "centroid": [1000.0, 500.0],
                "rough_opening_width_mm": 900.0,
                "height_mm": 2200.0,
                "project_mark": "Đ6",
                "mark_status": "dossier_verified",
                "verification_status": "dossier_verified",
                "evidence": [{"sheet_id": "ARCH_SH-08", "handle": "8CF44"}],
            },
            # Matches RAW-OP-02 by centroid (dist=10mm)
            {
                "opening_id": "OP-02",
                "opening_scope": "exterior_openings",
                "opening_type": "window",
                "centroid": [4000.0, 0.0],
                "rough_opening_width_mm": 1400.0,
                "height_mm": 2050.0,
                "project_mark": "S5",
                "mark_status": "dossier_verified",
                "verification_status": "dossier_verified",
                "evidence": [{"sheet_id": "ARCH_SH-08", "handle": "8D09F"}],
            },
            # Prediction-only opening #3 (absent from raw MCP!)
            {
                "opening_id": "OP-03",
                "opening_scope": "exterior_openings",
                "opening_type": "door",
                "centroid": [2500.0, 0.0],
                "rough_opening_width_mm": 4200.0,
                "height_mm": 2950.0,
                "project_mark": "Đ3",
                "mark_status": "conflict",
                "verification_status": "conflict",
                "evidence": [{"sheet_id": "ARCH_SH-08", "handle": "8CEF6"}],
            },
            # Prediction-only opening #4 & #5 sharing a tag handle (tests multi-opening unique keying!)
            {
                "opening_id": "OP-04",
                "opening_scope": "exterior_openings",
                "opening_type": "window",
                "centroid": [5000.0, 1500.0],
                "rough_opening_width_mm": 1400.0,
                "height_mm": 2050.0,
                "project_mark": "S5",
                "mark_status": "dossier_verified",
                "verification_status": "dossier_verified",
                "evidence": [{"sheet_id": "ARCH_SH-08", "handle": "SHARED1"}],
            },
            {
                "opening_id": "OP-05",
                "opening_scope": "exterior_openings",
                "opening_type": "window",
                "centroid": [5000.0, 3000.0],
                "rough_opening_width_mm": 1400.0,
                "height_mm": 2050.0,
                "project_mark": "S5",
                "mark_status": "dossier_verified",
                "verification_status": "dossier_verified",
                "evidence": [{"sheet_id": "ARCH_SH-08", "handle": "SHARED1"}],
            },
        ],
        "layered_elements": [
            # List-format [[x,y]] polygon with area_m2=None -> MUST NOT crash & MUST compute exact 20.000 m²!
            {
                "element_id": "EL-01",
                "element_type": "slab",
                "label": "Level 2 Main Slab (+3.800)",
                "projection_type": "cut_in_plane",
                "footprint_polygon": rect(0, 0, 5000, 4000),
                "area_m2": None,
                "z_min_mm": 3400.0,
                "z_max_mm": 3800.0,
                "verification_status": "dossier_verified",
            },
            # List-format polygon WITH interior hole (20.0 - 2.0 = 18.000 m²)
            {
                "element_id": "EL-02",
                "element_type": "roof",
                "label": "Attic Roof Deck (+7.400..+11.565)",
                "projection_type": "overhead_above_cut",
                "footprint_polygon": rect(0, 0, 5000, 4000),
                "footprint_holes": [rect(1000, 1000, 3000, 2000)],
                "area_m2": None,
                "z_min_mm": 7400.0,
                "z_max_mm": 11565.0,
                "verification_status": "dossier_verified",
            },
            # Missing footprint -> area_m2 MUST stay None (never fake 0.000 m²!)
            {
                "element_id": "EL-03",
                "element_type": "canopy",
                "label": "Unmeasured Canopy",
                "projection_type": "projected_outline",
                "footprint_polygon": [],
                "z_min_mm": None,
                "z_max_mm": None,
                "verification_status": "unknown",
            },
        ],
    }

    bundle = sync_mod.apply_prediction_to_raw(raw_payload, pred_payload)
    res_json_p = os.path.join(tmpdir, "r4_resolved.json")
    pred_json_p = os.path.join(tmpdir, "r4_pred.json")
    ov_json_p = os.path.join(tmpdir, "r4_overlay.json")
    with open(res_json_p, "w", encoding="utf-8") as f:
        json.dump(bundle["resolved_model"], f, ensure_ascii=False, indent=2)
    with open(pred_json_p, "w", encoding="utf-8") as f:
        json.dump(pred_payload, f, ensure_ascii=False, indent=2)
    with open(ov_json_p, "w", encoding="utf-8") as f:
        json.dump(bundle["overlay_data"], f, ensure_ascii=False, indent=2)

    sheets, _, _ = exporter.build_takeoff_sheets(bundle["resolved_model"], {})
    xlsx_p = os.path.join(tmpdir, "r4_takeoff.xlsx")
    exporter.write_xlsx(xlsx_p, sheets)

    # Render plan + vertical section overlays to verify opening markers & exact 2.5D areas!
    plan_png = os.path.join(tmpdir, "r4_plan.png")
    vsec_png = os.path.join(tmpdir, "r4_vsec.png")
    vis.render_plan_overlay(bundle["resolved_model"], plan_png, "R4 | ")
    vis.render_vertical_section_schematic(bundle["resolved_model"], vsec_png, "R4 | ")

    # Run real CLI --verify-excel --prediction-json --overlay-json
    proc_ok = subprocess.run(
        [
            sys.executable, os.path.join(SCRIPT_DIR, "export_takeoff_excel.py"),
            "--verify-excel", xlsx_p,
            "--source-json", res_json_p,
            "--prediction-json", pred_json_p,
            "--overlay-json", ov_json_p,
        ],
        capture_output=True, text=True,
    )
    ver_ok = json.loads(proc_ok.stdout)
    op_par = ver_ok["pipeline_sync_integrity"]["openings_parity"]
    l25_par = ver_ok["pipeline_sync_integrity"]["layered_25d_parity"]
    rec(
        "R4-01",
        "Loss-free opening sync (5/5 across Prediction->JSON->CAD->Excel->Overlay->SketchUp) & CLI rc=0",
        proc_ok.returncode == 0
        and ver_ok["sync_pass"] is True
        and ver_ok["door_sync_checked"] == 5
        and op_par["pred_count"] == 5
        and op_par["resolved_count"] == 5
        and op_par["cad_table_count"] == 5
        and op_par["excel_count"] == 5
        and op_par["overlay_count"] == 5
        and op_par["sketchup_count"] == 5
        and op_par["data_loss_count"] == 0
        and os.path.getsize(plan_png) > 8000,
        {"rc": proc_ok.returncode, "op_par": op_par},
    )

    # =========================================================================
    # R4-02 (Item 2): Zero-Object False PASS Blocked!
    #   2a: Broken resolved JSON drops all 5 openings -> MUST FAIL with rc != 0!
    #   2b: Completely empty 0-object JSON + Excel -> MUST FAIL with rc != 0 (unless --allow-empty-approved)!
    # =========================================================================
    broken_res = copy.deepcopy(bundle["resolved_model"])
    broken_res["report"]["openings"] = []
    broken_res["report"]["autocad_tables"] = sync_mod._rebuild_autocad_tables(broken_res["report"])
    broken_res_p = os.path.join(tmpdir, "r4_broken_zero_ops.json")
    with open(broken_res_p, "w", encoding="utf-8") as f:
        json.dump(broken_res, f, ensure_ascii=False, indent=2)
    b_sheets, _, _ = exporter.build_takeoff_sheets(broken_res, {})
    b_xlsx = os.path.join(tmpdir, "r4_broken_zero_ops.xlsx")
    exporter.write_xlsx(b_xlsx, b_sheets)
    proc_2a = subprocess.run(
        [
            sys.executable, os.path.join(SCRIPT_DIR, "export_takeoff_excel.py"),
            "--verify-excel", b_xlsx,
            "--source-json", broken_res_p,
            "--prediction-json", pred_json_p,
        ],
        capture_output=True, text=True,
    )
    ver_2a = json.loads(proc_2a.stdout)

    # 2b: Empty 0-object model
    empty_res = copy.deepcopy(bundle["approved_model"])  # 0 spaces, 0 openings, 0 layered!
    empty_res_p = os.path.join(tmpdir, "r4_empty.json")
    with open(empty_res_p, "w", encoding="utf-8") as f:
        json.dump(empty_res, f, ensure_ascii=False, indent=2)
    e_sheets, _, _ = exporter.build_takeoff_sheets(empty_res, {})
    e_xlsx = os.path.join(tmpdir, "r4_empty.xlsx")
    exporter.write_xlsx(e_xlsx, e_sheets)
    proc_2b = subprocess.run(
        [
            sys.executable, os.path.join(SCRIPT_DIR, "export_takeoff_excel.py"),
            "--verify-excel", e_xlsx,
            "--source-json", empty_res_p,
        ],
        capture_output=True, text=True,
    )
    ver_2b = json.loads(proc_2b.stdout)
    proc_2c = subprocess.run(
        [
            sys.executable, os.path.join(SCRIPT_DIR, "export_takeoff_excel.py"),
            "--verify-excel", e_xlsx,
            "--source-json", empty_res_p,
            "--allow-empty-approved",
        ],
        capture_output=True, text=True,
    )
    rec(
        "R4-02",
        "Zero-Object Guard blocks opening-drop-to-0 (rc=1) AND empty 0-object sync (rc=1), allows explicit --allow-empty-approved",
        proc_2a.returncode != 0
        and ver_2a["sync_pass"] is False
        and ver_2a["zero_object_guard_passed"] is False
        and ver_2a["pipeline_sync_integrity"]["sync_verdict"] == "FAIL_ZERO_OBJECTS"
        and proc_2b.returncode != 0
        and ver_2b["sync_pass"] is False
        and ver_2b["zero_object_guard_passed"] is False
        and proc_2c.returncode == 0,
        {"2a_rc": proc_2a.returncode, "2a_verdict": ver_2a["pipeline_sync_integrity"]["sync_verdict"], "2b_rc": proc_2b.returncode, "2c_rc": proc_2c.returncode},
    )

    # =========================================================================
    # R4-03 (Item 3): Exact 2.5D Projection Area (polygon, polygon+hole, missing->None, zero-reject)
    # =========================================================================
    res_l25 = {el["element_id"]: el for el in bundle["resolved_model"]["report"]["layered_elements"]}
    el1_a = res_l25["EL-01"]["projection_area_m2"]
    el2_a = res_l25["EL-02"]["projection_area_m2"]
    el3_a = res_l25["EL-03"]["projection_area_m2"]
    # Adversarial: force area_m2 = 0.0 on EL-01 despite having a valid polygon -> MUST FAIL parity!
    bad_l25_res = copy.deepcopy(bundle["resolved_model"])
    bad_l25_res["report"]["layered_elements"][0]["area_m2"] = 0.0
    bad_l25_res["report"]["layered_elements"][0]["projection_area_m2"] = 0.0
    bad_par = sync_mod.verify_pipeline_sync_integrity(pred_payload, bad_l25_res)
    rec(
        "R4-03",
        "Exact 2.5D projection area computed from [[x,y]] polygons (20.0, 18.0 w/hole, None w/o poly) & 0.000 rejected",
        abs(el1_a - 20.0) < 1e-3
        and abs(el2_a - 18.0) < 1e-3
        and el3_a is None
        and l25_par["parity_ok"] is True
        and l25_par["zero_area_with_polygon_count"] == 0
        and bad_par["sync_pass"] is False
        and bad_par["layered_25d_parity"]["zero_area_with_polygon_count"] == 1
        and os.path.getsize(vsec_png) > 8000,
        {"el1": el1_a, "el2": el2_a, "el3": el3_a, "bad_zero_caught": bad_par["layered_25d_parity"]["zero_area_with_polygon_count"]},
    )

    # =========================================================================
    # R4-04 (Item 4A): Z-aware 2.5D layered_elements matching prevents stacked identical-XY swaps
    # =========================================================================
    gt_z = {
        "corpus_id": "R4_Z_STACK_TEST",
        "spaces": [],
        "openings": [],
        "layered_elements": [
            {"element_id": "G_L2_SLAB", "element_type": "slab", "footprint_polygon": rect(0, 0, 10000, 10000), "z_max_mm": 3800.0},
            {"element_id": "G_ATTIC_SLAB", "element_type": "slab", "footprint_polygon": rect(0, 0, 10000, 10000), "z_max_mm": 7400.0},
            {"element_id": "G_WC02", "element_type": "room_slab", "footprint_polygon": rect(0, 0, 2000, 2500), "z_max_mm": 3770.0},
            {"element_id": "G_WATERTANK", "element_type": "water_tank", "footprint_polygon": rect(0, 0, 2000, 2500), "z_max_mm": 10075.0},
        ],
        "elevations": [
            {"target_id": "G_L2_SLAB", "datum_kind": "finished_floor_ffl", "value_mm": 3800.0, "status": "dossier_verified"},
            {"target_id": "G_ATTIC_SLAB", "datum_kind": "finished_floor_ffl", "value_mm": 7400.0, "status": "dossier_verified"},
            {"target_id": "G_WC02", "datum_kind": "finished_floor_ffl", "value_mm": 3770.0, "status": "dossier_verified"},
        ],
        "spatial_relationships": [
            {"subject_id": "G_ATTIC_SLAB", "relation": "above", "target_id": "G_L2_SLAB"},
            {"subject_id": "G_WATERTANK", "relation": "above", "target_id": "G_WC02"},
        ],
        "conflicts": [],
    }
    # Prediction includes L1_SLAB (0mm) AND WC01 (-50mm) stacked at the EXACT SAME XY!
    # Plus Roof [7400..11565] resting on Attic Slab!
    pr_z = {
        "mode": "r4_z_test",
        "dossier_used": True,
        "spaces": [],
        "openings": [],
        "layered_elements": [
            {"element_id": "P_L1", "element_type": "slab", "footprint_polygon": rect(0, 0, 10000, 10000), "z_min_mm": -500.0, "z_max_mm": 0.0, "evidence": [{"sheet_id": "SH-12", "handle": "A1"}]},
            {"element_id": "P_L2", "element_type": "slab", "footprint_polygon": rect(0, 0, 10000, 10000), "z_min_mm": 3400.0, "z_max_mm": 3800.0, "evidence": [{"sheet_id": "SH-12", "handle": "A2"}]},
            {"element_id": "P_ROOF", "element_type": "roof", "footprint_polygon": rect(0, 0, 10000, 10000), "z_min_mm": 7400.0, "z_max_mm": 11565.0, "evidence": [{"sheet_id": "SH-12", "handle": "A3"}]},
            {"element_id": "P_WC01", "element_type": "room_slab", "footprint_polygon": rect(0, 0, 2000, 2500), "z_min_mm": -500.0, "z_max_mm": -50.0, "evidence": [{"sheet_id": "SH-13", "handle": "B1"}]},
            {"element_id": "P_WC02", "element_type": "room_slab", "footprint_polygon": rect(0, 0, 2000, 2500), "z_min_mm": 3400.0, "z_max_mm": 3770.0, "evidence": [{"sheet_id": "SH-13", "handle": "B2"}]},
            {"element_id": "P_WT", "element_type": "water_tank", "footprint_polygon": rect(0, 0, 2000, 2500), "z_min_mm": 7300.0, "z_max_mm": 7400.0, "evidence": [{"sheet_id": "SH-13", "handle": "B3"}]},
        ],
        "elevations": [
            {"target_id": "P_L1", "datum_kind": "finished_floor_ffl", "value_mm": 0.0, "status": "dossier_verified", "evidence": [{"sheet_id": "SH-12", "handle": "A1"}]},
            {"target_id": "P_L2", "datum_kind": "finished_floor_ffl", "value_mm": 3800.0, "status": "dossier_verified", "evidence": [{"sheet_id": "SH-12", "handle": "A2"}]},
            {"target_id": "P_WC01", "datum_kind": "finished_floor_ffl", "value_mm": -50.0, "status": "dossier_verified", "evidence": [{"sheet_id": "SH-13", "handle": "B1"}]},
            {"target_id": "P_WC02", "datum_kind": "finished_floor_ffl", "value_mm": 3770.0, "status": "dossier_verified", "evidence": [{"sheet_id": "SH-13", "handle": "B2"}]},
        ],
        "spatial_relationships": [
            {"subject_id": "P_ROOF", "relation": "above", "target_id": "P_L2", "evidence": [{"sheet_id": "SH-12", "handle": "A3"}]},
            {"subject_id": "P_L1", "relation": "below", "target_id": "P_L2", "evidence": [{"sheet_id": "SH-12", "handle": "A1"}]},
            {"subject_id": "P_WT", "relation": "above", "target_id": "P_WC02", "evidence": [{"sheet_id": "SH-13", "handle": "B3"}]},
            {"subject_id": "P_WC01", "relation": "below", "target_id": "P_WC02", "evidence": [{"sheet_id": "SH-13", "handle": "B1"}]},
        ],
        "conflicts": [],
    }
    sc_z = ev.evaluate(gt_z, pr_z)
    # Adversarial: single unique slab with genuinely wrong elevation (+5000 vs +3800) MUST still catch 1200mm error!
    gt_z_single = {
        "corpus_id": "R4_Z_SINGLE_ERR",
        "spaces": [], "openings": [], "spatial_relationships": [], "conflicts": [],
        "layered_elements": [{"element_id": "G_S", "element_type": "slab", "footprint_polygon": rect(0, 0, 5000, 5000), "z_max_mm": 3800.0}],
        "elevations": [{"target_id": "G_S", "datum_kind": "finished_floor_ffl", "value_mm": 3800.0, "status": "dossier_verified"}],
    }
    pr_z_single = {
        "mode": "r4_z_err", "dossier_used": True,
        "spaces": [], "openings": [], "spatial_relationships": [], "conflicts": [],
        "layered_elements": [{"element_id": "P_S", "element_type": "slab", "footprint_polygon": rect(0, 0, 5000, 5000), "z_max_mm": 5000.0, "evidence": [{"sheet_id": "SH-1", "handle": "AA"}]}],
        "elevations": [{"target_id": "P_S", "datum_kind": "finished_floor_ffl", "value_mm": 5000.0, "status": "dossier_verified", "evidence": [{"sheet_id": "SH-1", "handle": "AA"}]}],
    }
    sc_z_err = ev.evaluate(gt_z_single, pr_z_single)
    rec(
        "R4-04",
        "Z-aware 2.5D matching eliminates stacked identical-XY slab swaps (3/3 elev, 0mm err, 0 dir err) while catching real 1200mm error",
        sc_z["elevations"]["overall_accuracy"]["value"] == 1.0
        and sc_z["elevations"]["max_abs_err_mm"] == 0.0
        and sc_z["spatial_25d_relationships"]["direction_errors"] == 0
        and sc_z["spatial_25d_relationships"]["lexical_exact"]["tp"] == 2
        and sc_z_err["elevations"]["overall_accuracy"]["value"] == 0.0
        and sc_z_err["elevations"]["max_abs_err_mm"] == 1200.0,
        {"stacked_elev": sc_z["elevations"]["overall_accuracy"]["display"], "dir_err": sc_z["spatial_25d_relationships"]["direction_errors"], "real_err": sc_z_err["elevations"]["max_abs_err_mm"]},
    )

    # =========================================================================
    # R4-05 (Item 4B): Room code normalization preserves PNC/PK/PT & distinguishes numbered rooms
    # =========================================================================
    rec(
        "R4-05",
        "normalize_room_code preserves PNC/PK/PT, maps P. NGỦ CHÍNH -> PNC, keeps WC02!=WC03 & PN02!=PN03",
        ev.normalize_room_code("PNC") == "PNC"
        and ev.normalize_room_code("P. NGỦ CHÍNH") == "PNC"
        and ev.normalize_room_code("PHÒNG NGỦ MASTER") == "PNC"
        and ev.normalize_room_code("PK") == "PK"
        and ev.normalize_room_code("PT") == "PT"
        and ev.normalize_room_code("P. NGỦ 02") == "PN02"
        and ev.normalize_room_code("WC 02") == "WC02"
        and ev.normalize_room_code("WC 02") != ev.normalize_room_code("WC 03"),
        {
            "PNC": ev.normalize_room_code("PNC"),
            "P. NGỦ CHÍNH": ev.normalize_room_code("P. NGỦ CHÍNH"),
            "PK": ev.normalize_room_code("PK"),
        },
    )

    # =========================================================================
    # R4-06 (Item 4C): VNI Ñ3 decoding + non-header detail spec notes vs bare table header
    # =========================================================================
    detail_ents = [
        {"handle": "B084A", "entity_type": "text", "layer": "TEXT", "geometry": {"plain_text": "Ñ3", "position": {"x": 1000, "y": 5000}}},
        {"handle": "99FC3", "entity_type": "text", "layer": "TEXT", "geometry": {"plain_text": "CỬA ĐI 4 CÁNH MỞ + VK CỐ ĐỊNH ( 4200 X 2950 )", "position": {"x": 1000, "y": 4600}}},
        {"handle": "99FC9", "entity_type": "text", "layer": "TEXT", "geometry": {"plain_text": "VỊ TRÍ : 01 BỘ LẦU ( P.NGỦ CHÍNH)", "position": {"x": 1000, "y": 4300}}},
        {"handle": "99FCA", "entity_type": "text", "layer": "TEXT", "geometry": {"plain_text": "SỐ LƯỢNG : 01 BỘ", "position": {"x": 1000, "y": 4000}}},
        {"handle": "99FCB", "entity_type": "text", "layer": "TEXT", "geometry": {"plain_text": "VẬT LIỆU : CỬA NHỰA EUROWINDOW", "position": {"x": 1000, "y": 3700}}},
    ]
    sched_ents = [
        {"handle": "601", "entity_type": "m_text", "layer": "A-ANNO", "geometry": {"plain_text": "NG/ QUANTITY", "position": {"x": 1000, "y": 5000}}},
        {"handle": "60F", "entity_type": "m_text", "layer": "A-ANNO", "geometry": {"plain_text": "10", "position": {"x": 2200, "y": 5000}}},
        {"handle": "644", "entity_type": "m_text", "layer": "A-ANNO", "geometry": {"plain_text": "MARK", "position": {"x": 1000, "y": 5400}}},
        {"handle": "645", "entity_type": "m_text", "layer": "A-ANNO", "geometry": {"plain_text": "WD-07", "position": {"x": 2200, "y": 5400}}},
        {"handle": "647", "entity_type": "m_text", "layer": "A-ANNO", "geometry": {"plain_text": "SIZE", "position": {"x": 1000, "y": 5200}}},
        {"handle": "646", "entity_type": "m_text", "layer": "A-ANNO", "geometry": {"plain_text": "1100x1700 mm", "position": {"x": 2200, "y": 5200}}},
    ]
    manifest = raw_pkt.build_known_entity_records({"DOORS_DETAILS": detail_ents, "SCHED": sched_ents}, schedule_sheets=["SCHED"])
    recs = manifest["known_entity_records"]
    det_hdrs = [k for k, v in recs.items() if k.startswith("DOORS_DETAILS:") and v["is_header_cell"]]
    aud_d3 = ev.audit_evidence_list(
        [
            {"sheet_id": "DOORS_DETAILS", "handle": "B084A"},
            {"sheet_id": "DOORS_DETAILS", "handle": "99FC3"},
            {"sheet_id": "DOORS_DETAILS", "handle": "99FC9"},
        ],
        known_handles=set(manifest["known_source_handles"]),
        known_sheets=set(manifest["known_sheet_ids"]),
        known_sheet_handle_pairs={tuple(p.split(":", 1)) for p in manifest["known_sheet_handle_pairs"]},
        known_entity_records=recs,
        claim_context={"claim_kind": "door_mark", "claimed_mark": "Đ3", "claimed_width_mm": 4200.0, "claimed_height_mm": 2950.0},
    )
    aud_hdr = ev.audit_evidence_list(
        [{"sheet_id": "SCHED", "handle": "601"}],
        known_handles=set(manifest["known_source_handles"]),
        known_sheets=set(manifest["known_sheet_ids"]),
        known_sheet_handle_pairs={tuple(p.split(":", 1)) for p in manifest["known_sheet_handle_pairs"]},
        known_entity_records=recs,
        claim_context={"claim_kind": "door_mark", "claimed_mark": "WD-07"},
    )
    rec(
        "R4-06",
        "VNI Ñ3->Đ3 & detail spec notes have 0 false header flags and verify cleanly; bare schedule header 601 still rejected",
        len(det_hdrs) == 0
        and recs["DOORS_DETAILS:B084A"]["text"] == "Đ3"
        and aud_d3["content_verified"] is True
        and aud_d3["header_cell_misuse"] == 0
        and recs["SCHED:601"]["is_header_cell"] is True
        and aud_hdr["content_verified"] is False
        and aud_hdr["header_cell_misuse"] == 1,
        {"det_hdrs": det_hdrs, "b084a_txt": recs["DOORS_DETAILS:B084A"]["text"], "d3_ok": aud_d3["content_verified"], "hdr_rej": aud_hdr["header_cell_misuse"]},
    )

    # =========================================================================
    # R4-07 (Item 4D): Generic Conflict Concepts & 2-Char Mark Targets
    # =========================================================================
    gt_cf = {
        "corpus_id": "R4_CONFLICT_TEST",
        "spaces": [],
        "openings": [
            {"gt_id": "G_OP_VK4", "centroid": [1000, 1000], "opening_type": "glazing_partition", "official_mark": "VK4", "rough_opening_width_mm": 1400.0},
        ],
        "layered_elements": [], "elevations": [], "spatial_relationships": [],
        "conflicts": [
            {"conflict_id": "C1", "property": "cross_drawing_mark_mismatch", "target_id": "G_OP_VK4", "description": "Tagged VK4 on plan A vs VK3 on plan B"},
            {"conflict_id": "C2", "property": "window_schedule_quantity_mismatch", "target_id": "S5", "description": "Schedule qty=4 vs 3 plan instances"},
            {"conflict_id": "C3", "property": "schedule_mark_naming_mismatch", "target_id": "Đ8", "description": "Plans tag Đ8 while schedule lists DW"},
        ],
    }
    pr_cf = {
        "mode": "r4_cf_test", "dossier_used": True,
        "spaces": [],
        "openings": [
            {"opening_id": "P_OP_27", "centroid": [1000, 1000], "opening_type": "glazing_partition", "project_mark": "VK4", "rough_opening_width_mm": 1400.0, "evidence": [{"sheet_id": "SH-1", "handle": "AA1"}]},
        ],
        "layered_elements": [], "elevations": [], "spatial_relationships": [],
        "conflicts": [
            {"conflict_id": "X1", "property": "project_mark", "target_id": "P_OP_27", "description": "Cross-DWG mark conflict: VK4 vs VK3", "evidence": [{"sheet_id": "SH-1", "handle": "AA1"}]},
            {"conflict_id": "X2", "property": "schedule_quantity", "target_id": "OP-15", "description": "Schedule quantity mismatch for window S5 (4 vs 3)", "evidence": [{"sheet_id": "SH-2", "handle": "AA2"}]},
            {"conflict_id": "X3", "property": "project_mark_naming", "target_id": "OP-10", "description": "Naming conflict between Đ8 on plans and DW in schedule", "evidence": [{"sheet_id": "SH-2", "handle": "AA3"}]},
        ],
    }
    sc_cf = ev.evaluate(gt_cf, pr_cf)
    # Adversarial: wrong target ("S9" instead of "S5") must NOT match C2!
    pr_cf_wrong = copy.deepcopy(pr_cf)
    pr_cf_wrong["conflicts"][1]["description"] = "Schedule quantity mismatch for window S9 (4 vs 3)"
    sc_cf_wrong = ev.evaluate(gt_cf, pr_cf_wrong)
    rec(
        "R4-07",
        "Generic conflict concept + 2-char mark matching (3/3 TP, F1=100%) and wrong target S9 rejected",
        sc_cf["conflicts"]["tp"] == 3
        and sc_cf["conflicts"]["fn"] == 0
        and sc_cf["conflicts"]["f1"]["value"] == 1.0
        and sc_cf_wrong["conflicts"]["tp"] == 2
        and "C2" in sc_cf_wrong["conflicts"]["missed_conflicts"],
        {"ok_tp": sc_cf["conflicts"]["tp"], "wrong_missed": sc_cf_wrong["conflicts"]["missed_conflicts"]},
    )

    # =========================================================================
    # R4-08 (Item 6): Strict Separation of Recognition Accuracy vs Data Sync Accuracy
    # =========================================================================
    rec(
        "R4-08",
        "Recognition accuracy (`metric_domain=recognition_accuracy_only`) strictly separated from Data Sync accuracy (`data_sync_accuracy_only`)",
        sc_cf.get("metric_domain") == "recognition_accuracy_only"
        and sc_cf.get("recognition_vs_sync_separation", {}).get("data_sync_accuracy_evaluated_here") is False
        and ver_ok.get("metric_domain") == "data_sync_and_governance_only"
        and ver_ok.get("data_sync_accuracy", {}).get("metric_domain") == "data_sync_accuracy_only",
        {
            "eval_domain": sc_cf.get("metric_domain"),
            "sync_domain": ver_ok.get("data_sync_accuracy", {}).get("metric_domain"),
        },
    )

    passed = sum(1 for r in results if r["pass"])
    print(f"\nR4 SYNC INTEGRITY & EVALUATOR SUITE: {passed}/{len(results)} PASS")
    return 0 if passed == len(results) else 1


if __name__ == "__main__":
    raise SystemExit(run_all())
