#!/usr/bin/env python3
"""
MCP_AutoCAD v0.3.0-alpha.11.1 r3 — Comprehensive Unit & Adversarial Mutation Test Suite
=======================================================================================
Verifies ALL r3 P0.1–P0.4 & §4 visual remediation guarantees before freezing binaries:
  - EV-22: Same-sheet valid handle wrong content (`6101:601` "NG/ QUANTITY" cited for WD-07) -> REJECTED & downgraded!
  - EV-23: Swapped mark/qty table cells (`"10"` cited for door mark) -> REJECTED!
  - EV-24: Adjacent door dimension (`"1400x1700 mm"` cited for 800x1700 opening) -> REJECTED!
  - EV-25: 3-tier provenance rate separation (`presence >= existence >= content_verified`, strictly separated!)
  - EV-26: 100% Randomized Opaque ID Invariance Test (rename EVERY ID across spaces, openings, elevations,
           2.5D elements, relationships, conflicts -> IDENTICAL metrics to 6 decimal places!) + GT immutability check!
  - EV-27: Circulation/Stair taxonomy (`SANH THANG` != `living_hall`; `phong_khach` != `cau_thang`;
           `stair_hall` with stair core accepts `staircase`/`stair_hall` cleanly!)
  - P04-HOLE-01: Concave L-notch polygon (e.g. Rear WC minus 0.2091 m² SE shaft notch -> exact 5.511 m² across all 5 stages!)
  - P04-HOLE-02: Interior hole polygon (Stair Hall 16.159 m² minus 2.250 m² stairwell eye -> 13.909 m² net; landing finish 7.650 m² separate!)
  - P04-HOLE-03: Two OVERLAPPING exclusion holes -> exact boolean union subtraction (ZERO double-subtraction!)
  - P04-HOLE-04: BBox-only fallback -> tagged `bbox_fallback_estimate` & locked out of official BOQ (`boq_eligible=False`, Excel lock `EST|BBOX|...`)!
  - P04-HOLE-05: Upstream Prediction->Resolved drift (`+2.46 m²`) caught by `verify_pipeline_area_parity` EVEN WHEN Excel == Resolved JSON!
  - TBL-01: Generic geometric CAD schedule table parser resolves vertical cards & horizontal tables (including real header vs value separation)
  - T8-ACCT-01: Full T8 extractor preserves 100% of LINE/ARC/POLYLINE (>8 vertices + bulge), zero truncation, layer-blind opaque map
  - VIS-01: Fixed vertical section schematic + vector close-up PNG render non-blank verified
"""

from __future__ import annotations

import copy
import json
import os
import random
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


def build_p02_content_fixture():
    """Fixture with real sheet_id:handle entity records modeling Sheet 6101 / 4001 / 202 / 232."""
    gt = {
        "corpus_id": "SYNTHETIC_R3_P02_P03",
        "ground_truth_status": "verified_synthetic_test_fixture",
        "version": "3.0-r3",
        "known_source_handles": [
            "H-S1", "H-S2", "2A6", "568", "5CB", "601", "645", "646", "60D", "60F", "685", "686",
            "Z-L2", "Z-BALC", "EL-1", "EL-2", "CF-1",
        ],
        "known_sheet_ids": ["202", "232", "4001", "6101", "301"],
        "known_sheet_handle_pairs": [
            "202:H-S1", "202:H-S2", "202:2A6", "202:568", "202:5CB",
            "6101:601", "6101:645", "6101:646", "6101:60D", "6101:60F", "6101:685", "6101:686",
            "232:Z-L2", "232:Z-BALC", "301:EL-1", "301:EL-2", "6101:CF-1",
        ],
        "known_entity_records": {
            "202:H-S1": {"sheet_id": "202", "handle": "H-S1", "entity_type": "polyline", "layer": "A-WALL", "text": None, "is_header_cell": False},
            "202:H-S2": {"sheet_id": "202", "handle": "H-S2", "entity_type": "polyline", "layer": "A-WALL", "text": None, "is_header_cell": False},
            "202:2A6": {"sheet_id": "202", "handle": "2A6", "entity_type": "block_reference", "layer": "A-GLAZ", "text": None, "is_header_cell": False},
            "202:568": {"sheet_id": "202", "handle": "568", "entity_type": "block_reference", "layer": "A-GLAZ", "text": None, "is_header_cell": False},
            "202:5CB": {"sheet_id": "202", "handle": "5CB", "entity_type": "block_reference", "layer": "A-GLAZ", "text": None, "is_header_cell": False},
            # Exact reproduction of Sheet 6101 bug: 601 is header "NG/ QUANTITY", 645 is "WD-07", 646 is "1100x1700 mm"
            "6101:601": {"sheet_id": "6101", "handle": "601", "entity_type": "m_text", "layer": "A-ANNO-TEXT", "text": "NG/ QUANTITY", "is_header_cell": True, "table_col_header": "FIELD_LABEL"},
            "6101:645": {"sheet_id": "6101", "handle": "645", "entity_type": "m_text", "layer": "A-ANNO-TEXT", "text": "WD-07", "is_header_cell": False, "table_col_header": "MARK"},
            "6101:646": {"sheet_id": "6101", "handle": "646", "entity_type": "m_text", "layer": "A-ANNO-TEXT", "text": "1100x1700 mm", "is_header_cell": False, "table_col_header": "SIZE"},
            "6101:60D": {"sheet_id": "6101", "handle": "60D", "entity_type": "m_text", "layer": "A-ANNO-TEXT", "text": "WD-06", "is_header_cell": False, "table_col_header": "MARK"},
            "6101:60F": {"sheet_id": "6101", "handle": "60F", "entity_type": "m_text", "layer": "A-ANNO-TEXT", "text": "10", "is_header_cell": False, "table_col_header": "QUANTITY"},
            "6101:685": {"sheet_id": "6101", "handle": "685", "entity_type": "m_text", "layer": "A-ANNO-TEXT", "text": "WD-08", "is_header_cell": False, "table_col_header": "MARK"},
            "6101:686": {"sheet_id": "6101", "handle": "686", "entity_type": "m_text", "layer": "A-ANNO-TEXT", "text": "1400x1700 mm", "is_header_cell": False, "table_col_header": "SIZE"},
            "232:Z-L2": {"sheet_id": "232", "handle": "Z-L2", "entity_type": "m_text", "layer": "A-ANNO-TEXT", "text": "FFL 4.500", "is_header_cell": False},
            "232:Z-BALC": {"sheet_id": "232", "handle": "Z-BALC", "entity_type": "m_text", "layer": "A-ANNO-TEXT", "text": "50", "is_header_cell": False},
            "301:EL-1": {"sheet_id": "301", "handle": "EL-1", "entity_type": "polyline", "layer": "A-FLOR", "text": None, "is_header_cell": False},
            "301:EL-2": {"sheet_id": "301", "handle": "EL-2", "entity_type": "polyline", "layer": "A-FLOR", "text": None, "is_header_cell": False},
            "6101:CF-1": {"sheet_id": "6101", "handle": "CF-1", "entity_type": "m_text", "layer": "A-ANNO-TEXT", "text": "10", "is_header_cell": False},
        },
        "spaces": [
            {"gt_id": "SP_BED", "official_name": "PHONG NGU 1", "room_code": "PN01", "function_code": "bedroom", "boundary_polygon": rect(0, 0, 4000, 4000), "area_m2": 16.0},
            {"gt_id": "SP_BALC", "official_name": "BAN CONG", "room_code": "BC01", "function_code": "balcony", "boundary_polygon": rect(-1500, 0, 0, 4000), "area_m2": 6.0},
        ],
        "openings": [
            {"gt_id": "OP_W7", "source_handle": "2A6", "centroid": [0, 1000], "opening_scope": "exterior_openings", "opening_type": "window", "official_mark": "WD-07", "rough_opening_width_mm": 1100.0, "height_mm": 1700.0},
            {"gt_id": "OP_W6", "source_handle": "568", "centroid": [1500, 4000], "opening_scope": "exterior_openings", "opening_type": "window", "official_mark": "WD-06", "rough_opening_width_mm": 800.0, "height_mm": 1700.0},
            {"gt_id": "OP_W8", "source_handle": "5CB", "centroid": [3000, 4000], "opening_scope": "exterior_openings", "opening_type": "window", "official_mark": "WD-08", "rough_opening_width_mm": 1400.0, "height_mm": 1700.0},
        ],
        "elevations": [
            {"target_id": "SP_BED", "datum_kind": "finished_floor_ffl", "value_mm": 4500.0, "status": "dossier_verified"},
            {"target_id": "SP_BALC", "datum_kind": "finished_floor_ffl", "value_mm": 4450.0, "status": "dossier_verified"},
        ],
        "layered_elements": [
            {"element_id": "EL_BALC", "element_type": "balcony", "footprint_polygon": rect(-1500, 0, 0, 4000)},
            {"element_id": "EL_TERR", "element_type": "terrace", "footprint_polygon": rect(-1500, 0, 0, 4000)},
        ],
        "spatial_relationships": [
            {"subject_id": "EL_TERR", "relation": "above", "target_id": "EL_BALC"},
        ],
        "conflicts": [
            {"conflict_id": "CF_QTY", "property": "window_schedule_quantity_mismatch", "target_id": "OP_W6"},
        ],
    }
    pred = {
        "mode": "clean_r3_baseline",
        "data_layer": "resolved_model",
        "dossier_used": True,
        "skill_used": True,
        "spaces": [
            {"id": "P_BED", "official_name": "PHONG NGU 1", "room_code": "PN01", "function_code": "bedroom", "boundary_polygon": rect(0, 0, 4000, 4000), "area_m2": 16.0, "evidence": [{"sheet_id": "202", "handle": "H-S1"}]},
            {"id": "P_BALC", "official_name": "BAN CONG", "room_code": "BC01", "function_code": "balcony", "boundary_polygon": rect(-1500, 0, 0, 4000), "area_m2": 6.0, "evidence": [{"sheet_id": "202", "handle": "H-S2"}]},
        ],
        "openings": [
            {"opening_id": "P_W7", "source_handle": "2A6", "centroid": [0, 1000], "opening_scope": "exterior_openings", "opening_type": "window", "project_mark": "WD-07", "mark_status": "dossier_verified", "rough_opening_width_mm": 1100.0, "height_mm": 1700.0,
             "evidence": [{"sheet_id": "202", "handle": "2A6"}, {"sheet_id": "6101", "handle": "645"}, {"sheet_id": "6101", "handle": "646"}]},
            {"opening_id": "P_W6", "source_handle": "568", "centroid": [1500, 4000], "opening_scope": "exterior_openings", "opening_type": "window", "project_mark": "WD-06", "mark_status": "dossier_verified", "rough_opening_width_mm": 800.0, "height_mm": 1700.0,
             "evidence": [{"sheet_id": "202", "handle": "568"}, {"sheet_id": "6101", "handle": "60D"}]},
            {"opening_id": "P_W8", "source_handle": "5CB", "centroid": [3000, 4000], "opening_scope": "exterior_openings", "opening_type": "window", "project_mark": "WD-08", "mark_status": "dossier_verified", "rough_opening_width_mm": 1400.0, "height_mm": 1700.0,
             "evidence": [{"sheet_id": "202", "handle": "5CB"}, {"sheet_id": "6101", "handle": "685"}, {"sheet_id": "6101", "handle": "686"}]},
        ],
        "elevations": [
            {"target_id": "P_BED", "datum_kind": "finished_floor_ffl", "value_mm": 4500.0, "status": "dossier_verified", "evidence": [{"sheet_id": "232", "handle": "Z-L2"}]},
            {"target_id": "P_BALC", "datum_kind": "finished_floor_ffl", "value_mm": 4450.0, "status": "dossier_verified", "evidence": [{"sheet_id": "232", "handle": "Z-BALC"}]},
        ],
        "layered_elements": [
            {"element_id": "P_EL_BALC", "element_type": "balcony", "footprint_polygon": rect(-1500, 0, 0, 4000), "evidence": [{"sheet_id": "301", "handle": "EL-1"}]},
            {"element_id": "P_EL_TERR", "element_type": "terrace", "footprint_polygon": rect(-1500, 0, 0, 4000), "evidence": [{"sheet_id": "301", "handle": "EL-2"}]},
        ],
        "spatial_relationships": [
            {"subject_id": "P_EL_TERR", "relation": "above", "target_id": "P_EL_BALC", "evidence": [{"sheet_id": "301", "handle": "EL-2"}]},
        ],
        "conflicts": [
            {"conflict_id": "P_CF_1", "property": "window_schedule_quantity_mismatch", "target_id": "P_W6", "evidence": [{"sheet_id": "6101", "handle": "CF-1"}]},
        ],
    }
    return gt, pred


def run_all() -> int:
    results = []
    tmpdir = tempfile.mkdtemp(prefix="mcp_r3_tests_")

    def rec(tid, desc, ok, detail=None):
        results.append({"id": tid, "desc": desc, "pass": bool(ok), "detail": detail})
        print(f"  [{tid}] {'PASS' if ok else 'FAIL'} | {desc}")

    gt, base_pred = build_p02_content_fixture()
    base_sc = ev.evaluate(gt, base_pred)
    assert base_sc["reproducibility_hashes"]["gt_immutable_verified"] is True
    assert base_sc["provenance_traceability"]["reference_presence_rate"]["value"] == 1.0
    assert base_sc["provenance_traceability"]["reference_existence_rate"]["value"] == 1.0
    assert base_sc["provenance_traceability"]["content_verified_rate"]["value"] == 1.0
    assert base_sc["provenance_traceability"]["wrong_content_evidence"] == 0

    # EV-22: Exact reproduction of 6101:601 ("NG/ QUANTITY" cited for WD-07!)
    p22 = copy.deepcopy(base_pred)
    p22["openings"][0]["evidence"] = [{"sheet_id": "202", "handle": "2A6"}, {"sheet_id": "6101", "handle": "601"}]
    sc22 = ev.evaluate(gt, p22)
    pt22 = sc22["provenance_traceability"]
    rec(
        "EV-22",
        "Same-sheet valid handle wrong content (6101:601 'NG/ QUANTITY' for WD-07) rejected & downgraded",
        pt22["reference_existence_rate"]["value"] == 1.0
        and pt22["content_verified_rate"]["value"] < 1.0
        and pt22["wrong_content_evidence"] >= 1
        and pt22["header_cell_misuse"] >= 1
        and pt22["downgraded_claims_count"] >= 1,
        {"exist": pt22["reference_existence_rate"]["display"], "content": pt22["content_verified_rate"]["display"], "downgraded": pt22["downgraded_claims_count"]},
    )

    # EV-23: Swapped mark/qty cells ("10" handle 60F cited as proof of mark WD-06!)
    p23 = copy.deepcopy(base_pred)
    p23["openings"][1]["evidence"] = [{"sheet_id": "6101", "handle": "60F"}]
    sc23 = ev.evaluate(gt, p23)
    pt23 = sc23["provenance_traceability"]
    rec(
        "EV-23",
        "Swapped mark/qty table cell (qty '10' handle 60F cited for mark WD-06) rejected & downgraded",
        pt23["reference_existence_rate"]["value"] == 1.0
        and pt23["content_verified_rate"]["value"] < 1.0
        and pt23["wrong_content_evidence"] >= 1
        and pt23["downgraded_claims_count"] >= 1,
        {"wrong_content": pt23["wrong_content_evidence"], "details": pt23["content_mismatch_details"]},
    )

    # EV-24: Adjacent door dimension (1400x1700 handle 686 cited for 800x1700 WD-06!)
    p24 = copy.deepcopy(base_pred)
    p24["openings"][1]["evidence"] = [{"sheet_id": "202", "handle": "568"}, {"sheet_id": "6101", "handle": "60D"}, {"sheet_id": "6101", "handle": "686"}]
    sc24 = ev.evaluate(gt, p24)
    pt24 = sc24["provenance_traceability"]
    rec(
        "EV-24",
        "Adjacent door dimension (6101:686 '1400x1700' cited for 800x1700 WD-06) rejected & downgraded",
        pt24["reference_existence_rate"]["value"] == 1.0
        and pt24["content_verified_rate"]["value"] < 1.0
        and pt24["wrong_content_evidence"] >= 1
        and any("adjacent_or_wrong_dimension" in d for d in pt24["content_mismatch_details"]),
        {"details": pt24["content_mismatch_details"]},
    )

    # EV-25: 3-tier provenance separation: presence > existence > content_verified simultaneously!
    p25 = copy.deepcopy(base_pred)
    # Claim 1: missing handle on existing sheet (present, NOT existing, NOT content)
    p25["spaces"][0]["evidence"] = [{"sheet_id": "202", "handle": "NONEXIST99"}]
    # Claim 2: existing handle, WRONG content (present, existing, NOT content)
    p25["openings"][0]["evidence"] = [{"sheet_id": "6101", "handle": "601"}]
    sc25 = ev.evaluate(gt, p25)
    pt25 = sc25["provenance_traceability"]
    r_pres = pt25["reference_presence_rate"]["value"]
    r_ex = pt25["reference_existence_rate"]["value"]
    r_cnt = pt25["content_verified_rate"]["value"]
    rec(
        "EV-25",
        "3-tier provenance strictly separated (presence > existence > content_verified)",
        r_pres == 1.0 and (r_pres > r_ex > r_cnt),
        {"presence": pt25["reference_presence_rate"]["display"], "existence": pt25["reference_existence_rate"]["display"], "content": pt25["content_verified_rate"]["display"]},
    )

    # EV-26: 100% Randomized Opaque ID Invariance + Read-Only GT SHA-256 check!
    rng = random.Random(20261229)
    def rand_id(prefix):
        return f"OPQ_{prefix}_{rng.randint(100000, 999999)}"
    gt26 = copy.deepcopy(gt)
    pr26 = copy.deepcopy(base_pred)
    # Rename EVERY GT ID
    gt_sp_map = {s["gt_id"]: rand_id("GTS") for s in gt26["spaces"]}
    for s in gt26["spaces"]:
        s["gt_id"] = gt_sp_map[s["gt_id"]]
    gt_op_map = {o["gt_id"]: rand_id("GTO") for o in gt26["openings"]}
    for o in gt26["openings"]:
        o["gt_id"] = gt_op_map[o["gt_id"]]
    gt_el_map = {e["element_id"]: rand_id("GTE") for e in gt26["layered_elements"]}
    for e in gt26["layered_elements"]:
        e["element_id"] = gt_el_map[e["element_id"]]
    for elv in gt26["elevations"]:
        elv["target_id"] = gt_sp_map.get(elv["target_id"], elv["target_id"])
    for rel in gt26["spatial_relationships"]:
        rel["subject_id"] = gt_el_map.get(rel["subject_id"], rel["subject_id"])
        rel["target_id"] = gt_el_map.get(rel["target_id"], rel["target_id"])
    for cf in gt26["conflicts"]:
        cf["conflict_id"] = rand_id("GTCF")
        cf["target_id"] = gt_op_map.get(cf["target_id"], cf["target_id"])
    # Rename EVERY Pred ID independently (COMPLETELY DIFFERENT random strings from GT!)
    pr_sp_map = {s["id"]: rand_id("PRS") for s in pr26["spaces"]}
    for s in pr26["spaces"]:
        s["id"] = pr_sp_map[s["id"]]
    pr_op_map = {o["opening_id"]: rand_id("PRO") for o in pr26["openings"]}
    for o in pr26["openings"]:
        o["opening_id"] = pr_op_map[o["opening_id"]]
    pr_el_map = {e["element_id"]: rand_id("PRE") for e in pr26["layered_elements"]}
    for e in pr26["layered_elements"]:
        e["element_id"] = pr_el_map[e["element_id"]]
    for elv in pr26["elevations"]:
        elv["target_id"] = pr_sp_map.get(elv["target_id"], elv["target_id"])
    for rel in pr26["spatial_relationships"]:
        rel["subject_id"] = pr_el_map.get(rel["subject_id"], rel["subject_id"])
        rel["target_id"] = pr_el_map.get(rel["target_id"], rel["target_id"])
    for cf in pr26["conflicts"]:
        cf["conflict_id"] = rand_id("PRCF")
        cf["target_id"] = pr_op_map.get(cf["target_id"], cf["target_id"])

    gt26_before = ev.sha256_obj(gt26)
    sc26 = ev.evaluate(gt26, pr26)
    gt26_after = ev.sha256_obj(gt26)
    def core_metrics(sc):
        return (
            sc["object_detection"]["spaces"]["f1"]["value"],
            sc["room_boundaries"]["mean_polygon_iou"],
            sc["room_semantics"]["function_accuracy"]["value"],
            sc["object_detection"]["openings"]["f1"]["value"],
            sc["openings_and_doors"]["door_mark_exact_by_position"]["value"],
            sc["elevations"]["overall_accuracy"]["value"],
            sc["spatial_25d_relationships"]["lexical_exact"]["f1"]["value"],
            sc["conflicts"]["f1"]["value"],
            sc["provenance_traceability"]["content_verified_rate"]["value"],
        )
    rec(
        "EV-26",
        "100% Randomized Opaque ID Invariance (exact identical metrics to 6 dp) + GT immutable",
        core_metrics(base_sc) == core_metrics(sc26) and gt26_before == gt26_after and sc26["reproducibility_hashes"]["gt_immutable_verified"],
        {"base": core_metrics(base_sc), "opaque": core_metrics(sc26)},
    )

    # EV-27: Circulation & Stair Taxonomy
    gt27 = {
        "corpus_id": "TAXONOMY_TEST",
        "spaces": [
            {"gt_id": "S_STAIR_HALL", "function_code": "sanh_thang", "has_stair_core": True, "boundary_polygon": rect(0, 0, 3000, 4000)},
            {"gt_id": "S_LIVING", "function_code": "phong_khach", "boundary_polygon": rect(4000, 0, 8000, 4000)},
        ],
        "openings": [], "elevations": [], "layered_elements": [], "spatial_relationships": [], "conflicts": [],
    }
    # Case 27a: Predicting 'staircase' on stair_hall with stair core = COMPATIBLE; predicting 'staircase' on living_room = WRONG!
    pr27 = {
        "mode": "tax_test",
        "spaces": [
            {"id": "P1", "function_code": "staircase", "boundary_polygon": rect(0, 0, 3000, 4000), "evidence": [{"sheet_id": "SH-01", "handle": "AA1"}]},
            {"id": "P2", "function_code": "staircase", "boundary_polygon": rect(4000, 0, 8000, 4000), "evidence": [{"sheet_id": "SH-01", "handle": "AA2"}]},
        ],
        "openings": [], "elevations": [], "layered_elements": [], "spatial_relationships": [], "conflicts": [],
    }
    sc27 = ev.evaluate(gt27, pr27)
    d27 = {x["gt_id"]: x["function_outcome"] for x in sc27["room_semantics"]["details"]}
    rec(
        "EV-27",
        "Circulation taxonomy: sanh_thang!=living_hall, stair_hall+core accepts staircase, living_room rejects staircase",
        ev.normalize_function_code("sanh_thang") == "stair_hall"
        and ev.normalize_function_code("phong_khach") == "living_hall"
        and ev.normalize_function_code("cau_thang") == "staircase"
        and d27.get("S_STAIR_HALL") == "correct_compatible_subzone"
        and d27.get("S_LIVING") == "wrong",
        {"outcomes": d27},
    )

    # =========================================================================
    # P0.4 HOLE, CONCAVE NOTCH, OVERLAPPING EXCLUSION, BBOX LOCK & PARITY TESTS
    # =========================================================================
    raw_stub = {"report": {"source_drawing_name": "p04_holes.dwg", "drawing_id": "dwg-p04", "floor_label": "L2", "units": "millimeters", "spaces": [], "openings": [], "layered_elements": [], "walls": [], "columns": [], "fixtures": []}}

    # P04-HOLE-01: Concave Rear WC minus SE shaft notch (1810x3160 = 5.7196 m² minus 457x457.5 = 0.2091 m² => 5.5105 m²)
    pred_h1 = {
        "mode": "p04_test",
        "spaces": [
            {
                "space_id": "L2_REAR_WC",
                "function_code": "wc",
                "room_code": "WC02",
                "boundary_polygon": rect(0, 0, 1810, 3160),
                "excluded_notches": [rect(1353, 0, 1810, 457.5)],
                "area_m2": 5.511,
                "verification_status": "dossier_verified",
            }
        ],
    }
    b_h1 = sync_mod.apply_prediction_to_raw(raw_stub, pred_h1)
    sheets_h1, _, _ = exporter.build_takeoff_sheets(b_h1["resolved_model"], {})
    xp_h1 = os.path.join(tmpdir, "p04_h1.xlsx")
    exporter.write_xlsx(xp_h1, sheets_h1)
    par_h1 = sync_mod.verify_pipeline_area_parity(pred_h1, b_h1["resolved_model"], excel_path=xp_h1)
    sp_h1 = b_h1["resolved_model"]["report"]["spaces"][0]
    rec(
        "P04-HOLE-01",
        "Concave shaft notch preserved exact across Prediction->JSON->CAD->Excel->SketchUp (5.511 m² vs gross 5.720 m²)",
        par_h1["parity_pass"] and abs(sp_h1["gross_envelope_area_m2"] - 5.720) < 0.005 and abs(sp_h1["net_plan_area_m2"] - 5.511) < 0.005,
        {"gross": sp_h1["gross_envelope_area_m2"], "excl": sp_h1["excluded_holes_area_m2"], "net": sp_h1["net_plan_area_m2"], "parity": par_h1["parity_pass"]},
    )

    # P04-HOLE-02: Stair Hall with interior stairwell hole (16.159 m² - 2.250 m² = 13.909 m²; landing finish = 7.650 m² separate!)
    pred_h2 = {
        "mode": "p04_test",
        "spaces": [
            {
                "space_id": "L2_STAIR_HALL",
                "function_code": "sanh_thang",
                "room_code": "SH02",
                "boundary_polygon": rect(0, 0, 3370, 4795),
                "boundary_holes": [rect(900, 900, 2400, 2400)],  # 1500x1500 = 2.250 m²
                "finish_floor_area_m2": 7.650,
                "stair_flight_area_m2": 6.259,
                "area_m2": 13.909,
                "verification_status": "dossier_verified",
            }
        ],
    }
    b_h2 = sync_mod.apply_prediction_to_raw(raw_stub, pred_h2)
    sheets_h2, _, _ = exporter.build_takeoff_sheets(b_h2["resolved_model"], {})
    xp_h2 = os.path.join(tmpdir, "p04_h2.xlsx")
    exporter.write_xlsx(xp_h2, sheets_h2)
    par_h2 = sync_mod.verify_pipeline_area_parity(pred_h2, b_h2["resolved_model"], excel_path=xp_h2)
    sp_h2 = b_h2["resolved_model"]["report"]["spaces"][0]
    rec(
        "P04-HOLE-02",
        "Interior stairwell hole deducted cleanly (16.159 - 2.250 = 13.909 m²) & finish_floor_area (7.650 m²) kept separate",
        par_h2["parity_pass"]
        and abs(sp_h2["gross_envelope_area_m2"] - 16.159) < 0.005
        and abs(sp_h2["excluded_holes_area_m2"] - 2.250) < 0.005
        and abs(sp_h2["net_plan_area_m2"] - 13.909) < 0.005
        and abs(sp_h2["finish_floor_area_m2"] - 7.650) < 0.005,
        {"gross": sp_h2["gross_envelope_area_m2"], "net": sp_h2["net_plan_area_m2"], "finish": sp_h2["finish_floor_area_m2"]},
    )

    # P04-HOLE-03: Two OVERLAPPING exclusion holes -> TRUE union subtraction (ZERO double-subtraction!)
    # Outer: 4000x4000 = 16.000 m²
    # Hole 1: [1000..2500, 1000..2000] = 1.500 m²; Hole 2: [1500..3000, 1000..2000] = 1.500 m²
    # Overlap = [1500..2500, 1000..2000] = 1.000 m² -> Union = 2.000 m² (NOT 3.000 m²!) -> Net = 14.000 m²!
    am_ov = sync_mod.exact_polygon_minus_exclusions_m2(
        sync_mod._normalize_ring_pts(rect(0, 0, 4000, 4000)),
        [sync_mod._normalize_ring_pts(rect(1000, 1000, 2500, 2000)), sync_mod._normalize_ring_pts(rect(1500, 1000, 3000, 2000))],
    )
    rec(
        "P04-HOLE-03",
        "Overlapping exclusion holes use exact boolean union (16.0 - 2.0 = 14.0 m², zero double-subtraction)",
        abs(am_ov["gross_envelope_area_m2"] - 16.0) < 1e-4
        and abs(am_ov["excluded_holes_area_m2"] - 2.0) < 1e-4
        and abs(am_ov["net_plan_area_m2"] - 14.0) < 1e-4,
        am_ov,
    )

    # P04-HOLE-04: BBox-only fallback -> tagged bbox_fallback_estimate & locked out of BOQ!
    pred_h4 = {
        "mode": "p04_test",
        "spaces": [
            {
                "space_id": "SP_BBOX_ONLY",
                "function_code": "bedroom",
                "bounds": {"min_x": 0, "min_y": 0, "max_x": 4000, "max_y": 3000},
                "architect_approved": True,
            }
        ],
    }
    b_h4 = sync_mod.apply_prediction_to_raw(raw_stub, pred_h4)
    sp_h4 = b_h4["resolved_model"]["report"]["spaces"][0]
    sheets_h4, _, _ = exporter.build_takeoff_sheets(b_h4["resolved_model"], {})
    xp_h4 = os.path.join(tmpdir, "p04_h4.xlsx")
    exporter.write_xlsx(xp_h4, sheets_h4)
    lock_j4 = exporter._read_xlsx_sheet_cells(xp_h4, "Phong").get((3, "J"), "")
    rec(
        "P04-HOLE-04",
        "BBox-only fallback tagged bbox_fallback_estimate, boq_eligible=False & locked (EST|BBOX|...)",
        sp_h4["geometry_source"] == "bbox_fallback_estimate"
        and sp_h4["measurement_kind"] == "bbox_fallback_estimate"
        and sp_h4["boq_eligible"] is False
        and lock_j4.startswith("EST|BBOX|"),
        {"geom_src": sp_h4["geometry_source"], "boq_eligible": sp_h4["boq_eligible"], "excel_lock": lock_j4},
    )

    # P04-HOLE-05: Catch upstream Prediction -> Resolved drift (+2.46 m²) EVEN WHEN Excel == Resolved JSON!
    pred_drifted = copy.deepcopy(pred_h2)
    res_drifted = copy.deepcopy(b_h2["resolved_model"])
    res_drifted["report"]["spaces"][0]["area_m2"] = 16.369
    res_drifted["report"]["spaces"][0]["net_plan_area_m2"] = 16.369
    sheets_d, _, _ = exporter.build_takeoff_sheets(res_drifted, {})
    xp_d = os.path.join(tmpdir, "p04_drift.xlsx")
    exporter.write_xlsx(xp_d, sheets_d)
    # Notice Excel == Resolved JSON (both 16.37), yet parity auditor MUST FAIL on upstream Prediction (13.909) drift!
    par_d = sync_mod.verify_pipeline_area_parity(pred_drifted, res_drifted, excel_path=xp_d)
    rec(
        "P04-HOLE-05",
        "End-to-end parity catches upstream +2.46 m² drift EVEN WHEN Excel == Resolved JSON",
        par_d["parity_pass"] is False
        and par_d["discrepancies_count"] == 1
        and any("UPSTREAM_DRIFT_PRED_TO_RESOLVED" in iss for iss in par_d["discrepancies"][0]["issues"]),
        {"parity_pass": par_d["parity_pass"], "issues": par_d["discrepancies"][0]["issues"]},
    )

    # TBL-01: Generic CAD schedule table parser on vertical schedule card (header vs value cells!)
    sched_ents = [
        {"handle": "601", "entity_type": "m_text", "layer": "A-ANNO", "geometry": {"plain_text": "NG/ QUANTITY", "position": {"x": 1000, "y": 5000}}},
        {"handle": "60F", "entity_type": "m_text", "layer": "A-ANNO", "geometry": {"plain_text": "10", "position": {"x": 2200, "y": 5000}}},
        {"handle": "644", "entity_type": "m_text", "layer": "A-ANNO", "geometry": {"plain_text": "MARK", "position": {"x": 1000, "y": 5400}}},
        {"handle": "645", "entity_type": "m_text", "layer": "A-ANNO", "geometry": {"plain_text": "WD-07", "position": {"x": 2200, "y": 5400}}},
        {"handle": "647", "entity_type": "m_text", "layer": "A-ANNO", "geometry": {"plain_text": "SIZE", "position": {"x": 1000, "y": 5200}}},
        {"handle": "646", "entity_type": "m_text", "layer": "A-ANNO", "geometry": {"plain_text": "1100x1700 mm", "position": {"x": 2200, "y": 5200}}},
    ]
    tbl_res = raw_pkt.parse_cad_schedule_tables(sched_ents, "6101")
    ci = tbl_res["cell_index"]
    rec(
        "TBL-01",
        "Generic CAD table parser flags 601 as header cell and binds 645->MARK, 646->SIZE, 60F->NG/ QUANTITY",
        ci["601"]["is_header_cell"] is True
        and ci["645"]["is_header_cell"] is False and ci["645"]["table_col_header"] == "MARK"
        and ci["646"]["table_col_header"] == "SIZE"
        and "QUANTITY" in ci["60F"]["table_col_header"],
        {"601": ci["601"]["is_header_cell"], "645": ci["645"]["table_col_header"], "646": ci["646"]["table_col_header"]},
    )

    # T8-ACCT-01: Full T8 extractor preserves 100% LINE/ARC/POLYLINE (>8 vertices + bulge) + opaque layer-blind map
    t8_ents = [
        {"handle": "L1", "entity_type": "line", "layer": "A-WALL", "geometry": {"start": {"x": 0, "y": 0}, "end": {"x": 5000, "y": 0}}},
        {"handle": "A1", "entity_type": "arc", "layer": "A-DOOR", "geometry": {"center": {"x": 1000, "y": 0}, "radius": 800, "start_angle_rad": 0.0, "end_angle_rad": 1.57}},
        {"handle": "P1", "entity_type": "polyline", "layer": "I-WALL", "geometry": {"closed": False, "vertices": [{"x": i * 200.0, "y": (i % 2) * 150.0, "bulge": 0.25 if i == 3 else 0.0} for i in range(12)]}},
        {"handle": "T1", "entity_type": "text", "layer": "A-ANNO", "geometry": {"plain_text": "SECRET ROOM", "position": {"x": 500, "y": 500}}},
    ]
    pwl, pbl, lmap = raw_pkt.build_full_t8_packets(t8_ents, dwg_label="test_t8.dwg", dwg_sha256="ABC")
    acc = pwl["geometry_accounting"]
    rec(
        "T8-ACCT-01",
        "Full T8 preserves ARC + 12-vertex bulged polyline, withholds text, and blinds layers cleanly",
        acc["preserved_geometry_entities"] == 3
        and acc["withheld_text_annotation_entities"] == 1
        and acc["geometry_type_counts"].get("arc") == 1
        and acc["max_polyline_vertices_preserved"] == 12
        and acc["polylines_with_bulge_preserved"] == 1
        and all(p["layer"].startswith("L_") for p in pbl["primitives"])
        and "SECRET ROOM" not in json.dumps(pbl),
        acc,
    )

    # VIS-01: Upgraded renderer produces non-blank vector close-up & deconflicted vertical section PNGs
    cu_png = os.path.join(tmpdir, "test_closeup.png")
    cu_res = vis.render_vector_closeup_png(
        t8_ents[:3], center_xy=(1000, 0), half_extent_mm=1500, out_png=cu_png,
        title="Test Close-Up", highlight_handles=["A1"], grid_lines=[{"axis": "x", "coord": 1000, "label": "4"}],
    )
    vs_png = os.path.join(tmpdir, "test_vsec.png")
    vis.render_vertical_section_schematic({
        "report": {
            "data_layer": "resolved_model", "snapshot_revision": "r3-test",
            "layered_elements": [
                {"element_id": "E1", "element_type": "slab", "projection_type": "cut_in_plane", "area_m2": 10.0, "z_min_mm": None, "z_max_mm": 4500.0, "verification_status": "dossier_verified"},
                {"element_id": "E2", "element_type": "balcony", "projection_type": "cut_in_plane", "area_m2": 3.25, "z_min_mm": None, "z_max_mm": 4450.0, "verification_status": "dossier_verified"},
            ],
        }
    }, vs_png, title_prefix="Test | ")
    rec(
        "VIS-01",
        "Vector close-up & deconflicted vertical section PNGs created and non-blank verified",
        cu_res["non_blank_verified"] and os.path.getsize(cu_png) > 8000 and os.path.getsize(vs_png) > 8000,
        {"closeup_vectors": cu_res["drawn_vectors"], "closeup_bytes": os.path.getsize(cu_png), "vsec_bytes": os.path.getsize(vs_png)},
    )

    passed = sum(1 for r in results if r["pass"])
    print(f"\nR3 PYTHON CORE & ADVERSARIAL SUITE: {passed}/{len(results)} PASS")
    return 0 if passed == len(results) else 1


if __name__ == "__main__":
    raise SystemExit(run_all())
