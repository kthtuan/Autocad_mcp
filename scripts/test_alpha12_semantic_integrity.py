#!/usr/bin/env python3
"""
MCP_AutoCAD v0.3.0-alpha.12 — P0.1–P0.6 Semantic Integrity, Topology Rebuild,
DoorAssemblySpec, Lossless Provenance, Plausibility & Multi-IoU Test Suite
"""

import copy
import json
import os
import sys
import tempfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import semantic_integrity as sem
import sync_resolved_model as srm
import export_takeoff_excel as exporter
import evaluate_architectural_predictions as ev


def _rect(x0, y0, x1, y1):
    return [[x0, y0], [x1, y0], [x1, y1], [x0, y1]]


def test_a12_01_p01_topology_rebuild_after_polygon_change():
    # Two adjacent rooms: SP-01 [0..5000, 0..4000] and SP-02 [5200..9000, 0..4000]
    # Wall between them at x=5000..5200, door OP-01 at (5100, 2000), orphan OP-02 at (15000, 15000)
    # Fixtures: FX-1 at (2000, 2000) inside SP-01, FX-2 at (7000, 2000) inside SP-02,
    #           FX-3 at (1000, 1000) inside an interior hole [800..1200, 800..1200] of SP-01!
    report = {
        "spaces": [
            {
                "space_id": "SP-01",
                "proposed_function": "office",
                "boundary_polygon": _rect(0, 0, 5000, 4000),
                "boundary_holes": [_rect(800, 800, 1200, 1200)],
                "contained_fixture_ids": ["STALE_FX"],
                "adjacent_opening_ids": ["STALE_OP"],
            },
            {
                "space_id": "SP-02",
                "proposed_function": "wc",
                "boundary_polygon": _rect(5200, 0, 9000, 4000),
                "boundary_holes": [],
            },
        ],
        "openings": [
            {"opening_id": "OP-01", "center": {"x": 5100, "y": 2000}, "adjacent_space_ids": ["WRONG_SPACE"]},
            {"opening_id": "OP-02", "center": {"x": 15000, "y": 15000}, "adjacent_space_ids": ["SP-01"]},
        ],
        "fixtures": [
            {"fixture_id": "FX-1", "category": "desk_or_study", "center": {"x": 2000, "y": 2000}, "space_id": "SP-02"},
            {"fixture_id": "FX-2", "category": "toilet", "center": {"x": 7000, "y": 2000}, "space_id": None},
            {"fixture_id": "FX-3", "category": "desk_or_study", "center": {"x": 1000, "y": 1000}, "space_id": "SP-01"},
        ],
        "walls": [
            {"wall_id": "W-1", "footprint_polygon": _rect(5000, 0, 5200, 4000), "adjacent_space_ids": []},
        ],
    }
    audit = sem.rebuild_spatial_relationships(report)
    assert audit["rebuilt"] is True
    assert audit["stale_links_cleared"] >= 3
    assert report["fixtures"][0]["space_id"] == "SP-01"
    assert report["fixtures"][1]["space_id"] == "SP-02"
    assert report["fixtures"][2]["space_id"] is None, "Fixture inside hole MUST NOT belong to SP-01"
    assert "FX-3" in audit["out_of_space_fixture_ids"]
    assert set(report["openings"][0]["adjacent_space_ids"]) == {"SP-01", "SP-02"}
    assert report["openings"][1]["adjacent_space_ids"] == []
    assert "OP-02" in audit["orphan_opening_ids"]
    assert set(report["walls"][0]["adjacent_space_ids"]) == {"SP-01", "SP-02"}
    assert "SP-02" in report["spaces"][0]["adjacent_space_ids"]
    assert "STALE_FX" not in report["spaces"][0]["contained_fixture_ids"]
    assert "STALE_OP" not in report["spaces"][0]["adjacent_opening_ids"]
    print("  [A12-01] PASS | P0.1 topology rebuilt from polygons/holes (stale cleared, FX-3 in hole excluded, OP-02 orphan flagged)")


def test_a12_02_p02_standardized_door_assembly_spec():
    # 1. Double door + fixed sidelight (Đ6)
    op_d6 = {
        "opening_id": "OP-D6",
        "opening_kind": "double_swing_door",
        "width_mm": 3650.0,
        "height_mm": 2600.0,
        "door_metrics": {"opening_width_mm": 3650.0, "leaf_width_mm": 1800.0},
        "source_evidence": [
            {"sheet_id": "DOORS_DETAILS", "handle": "4041772", "claim": "CỬA ĐI 2 CÁNH MỞ + VÁCH KÍNH CỐ ĐỊNH (3650x2600)"},
            {"sheet_id": "DOORS_DETAILS", "handle": "4041771", "claim": "CỬA ĐI 2 CÁNH MỞ : (1800 X 2150)"},
        ],
    }
    da6 = sem.standardize_door_assembly_spec(op_d6)
    assert da6["assembly_kind"] == "door_with_sidelight"
    assert da6["leaf_count"] == 2
    assert da6["operation_type"] == "swing"
    assert da6["has_fixed_glazing"] is True
    assert da6["fixed_glazing_width_mm"] == 1850.0
    assert da6["overall_width_mm"] == 3650.0
    assert da6["overall_height_mm"] == 2600.0
    assert da6["spec_consistency_issues"] == []

    # 2. Fire-rated single door (Đ2)
    op_d2 = {
        "opening_id": "OP-D2",
        "width_mm": 1000.0,
        "height_mm": 2600.0,
        "source_evidence": [
            {"sheet_id": "DOORS_DETAILS", "handle": "4041C32", "claim": "CỬA CHỐNG CHÁY MỘT CÁNH BẰNG THÉP"},
        ],
    }
    da2 = sem.standardize_door_assembly_spec(op_d2)
    assert da2["fire_rated"] is True and da2["leaf_count"] == 1

    # 3. CST contradiction (VÁCH KÍNH CỐ ĐỊNH vs CỬA SỔ 1 CÁNH LẬT)
    op_cst = {
        "opening_id": "OP-CST",
        "width_mm": 2600.0,
        "height_mm": 900.0,
        "source_evidence": [
            {"sheet_id": "DOORS_DETAILS", "handle": "4041649", "claim": "VÁCH KÍNH CỐ ĐỊNH (2600x900)"},
            {"sheet_id": "DOORS_DETAILS", "handle": "4041648", "claim": "CỬA SỔ 1 CÁNH LẬT : (2600 X 900)"},
        ],
    }
    da_cst = sem.standardize_door_assembly_spec(op_cst)
    assert any("OPERATION_CONFLICT_FIXED_VS_OPERABLE" in x for x in da_cst["spec_consistency_issues"])

    # 4. ĐW1 height discrepancy (2200 text vs 2250.4 dim)
    op_dw1 = {
        "opening_id": "OP-DW1",
        "width_mm": 780.0,
        "height_mm": 2250.4,
        "source_evidence": [
            {"sheet_id": "DOORS_DETAILS", "handle": "4041599", "claim": "CỬA ĐI 1 CÁNH (780x2200)"},
        ],
    }
    da_dw1 = sem.standardize_door_assembly_spec(op_dw1)
    assert any("HEIGHT_TEXT_VS_MEASURED_MISMATCH" in x for x in da_dw1["spec_consistency_issues"])
    print("  [A12-02] PASS | P0.2 DoorAssemblySpec standardizes leaves/operation/fixed/fire_rated & flags CST/ĐW1 contradictions")


def test_a12_03_p03_lossless_provenance_across_5_stages():
    raw_mcp = {"report": {"source_drawing_name": "test.dwg", "spaces": [], "openings": [], "walls": [], "columns": [], "fixtures": []}}
    pred = {
        "mode": "mode_4_test",
        "spaces": [
            {
                "space_id": "SP-01", "name": "VĂN PHÒNG", "function_code": "office",
                "boundary_polygon": _rect(0, 0, 5000, 4000), "area_m2": 20.0,
                "source_evidence": [{"sheet_id": "ARCH_L2", "handle": "AAA111", "claim": "VĂN PHÒNG"}],
            }
        ],
        "openings": [
            {
                "opening_id": "OP-01", "opening_type": "door", "mark": "Đ4",
                "centroid": [5000, 2000], "rough_opening_width_mm": 1800.0, "height_mm": 2600.0,
                "source_evidence": [
                    {"sheet_id": "DOORS_L2", "handle": "BBB222", "claim": "Đ4"},
                    {"sheet_id": "DOORS_DETAILS", "handle": "CCC333", "claim": "CỬA ĐI 2 CÁNH MỞ (1800x2600)"},
                ],
            }
        ],
        "layered_elements": [
            {
                "element_id": "EL-01", "element_type": "slab", "footprint_polygon": _rect(0, 0, 5000, 4000),
                "z_max_mm": 6000.0, "verification_status": "dossier_verified",
                "source_evidence": [{"sheet_id": "ARCH_SEC", "handle": "DDD444", "claim": "+6.000"}],
            }
        ],
    }
    bundle = srm.apply_prediction_to_raw(raw_mcp, pred)
    res_model = bundle["resolved_model"]
    ov_data = bundle["overlay_data"]

    with tempfile.TemporaryDirectory() as td:
        res_json = os.path.join(td, "resolved.json")
        with open(res_json, "w", encoding="utf-8") as f:
            json.dump(res_model, f, ensure_ascii=False)
        sheets, _csvs, _ = exporter.build_takeoff_sheets(res_model, {"dwg_label": "test_anon.dwg"})
        xlsx_path = os.path.join(td, "test_takeoff.xlsx")
        exporter.write_xlsx(xlsx_path, sheets)

        sync_audit = srm.verify_pipeline_sync_integrity(pred, res_model, excel_path=xlsx_path, overlay_data=ov_data)
        pv = sync_audit["provenance_preservation"]
        assert sync_audit["sync_pass"] is True, f"Expected sync_pass=True, got: {sync_audit}"
        assert pv["provenance_preservation_pass"] is True
        assert pv["provenance_loss_count"] == 0
        assert pv["resolved_handles_preserved"] == 4
        assert pv["sketchup_handles_preserved"] == 4
        assert pv["overlay_handles_preserved"] == 4
        assert pv["excel_handles_preserved"] >= 3

        # Tamper test: strip provenance from resolved opening -> MUST FAIL provenance preservation!
        bad_res = copy.deepcopy(res_model)
        bad_res["report"]["openings"][0]["source_evidence"] = []
        bad_res["report"]["openings"][0]["evidence"] = []
        bad_audit = srm.verify_pipeline_sync_integrity(pred, bad_res, excel_path=xlsx_path, overlay_data=ov_data)
        assert bad_audit["provenance_preservation"]["provenance_preservation_pass"] is False
        assert bad_audit["sync_pass"] is False
    print("  [A12-03] PASS | P0.3 provenance preserved 100% across Prediction->JSON->CAD->Excel->Overlay->SketchUp & drop caught")


def test_a12_04_p04_typology_and_fixture_plausibility():
    report = {
        "source_drawing_name": "TOA NHA VAN PHONG.dwg",
        "spaces": [
            {"space_id": "SP-01", "existing_name": "VĂN PHÒNG", "function_code": "office"},
            {"space_id": "SP-02", "existing_name": "SẢNH TẦNG / Nơi khách đợi", "function_code": "living_hall"},
            {"space_id": "SP-03", "existing_name": "WC NAM", "function_code": "wc"},
            {"space_id": "SP-04", "existing_name": "THÔNG TẦNG", "function_code": "void"},
        ],
        "fixtures": [
            {"fixture_id": "FX-OK-SOFA", "category": "sofa_set", "space_id": "SP-02"},
            {"fixture_id": "FX-OK-WC", "category": "toilet", "space_id": "SP-03"},
            {"fixture_id": "FX-BAD-BED", "category": "bed", "space_id": "SP-01"},
            {"fixture_id": "FX-BAD-TOILET", "category": "toilet", "space_id": "SP-01"},
            {"fixture_id": "FX-BAD-VOID", "category": "desk_or_study", "space_id": "SP-04"},
            {"fixture_id": "FX-BAD-OUT", "category": "lavabo", "space_id": None},
        ],
    }
    audit = sem.audit_building_fixture_plausibility(report)
    assert audit["building_typology"] == "commercial_office"
    assert audit["plausible_count"] == 2, f"Sofa in waiting hall & toilet in WC should be plausible, got {audit}"
    assert audit["high_severity_count"] >= 4
    assert audit["plausibility_pass"] is False
    rules = {(a["fixture_id"], a["rule"]) for a in audit["anomalies"]}
    assert ("FX-BAD-BED", "TYPOLOGY_FIXTURE_CONFLICT") in rules
    assert ("FX-BAD-BED", "SPACE_FUNCTION_FIXTURE_CONFLICT") in rules
    assert ("FX-BAD-TOILET", "SPACE_FUNCTION_FIXTURE_CONFLICT") in rules
    assert ("FX-BAD-VOID", "SPACE_FUNCTION_FIXTURE_CONFLICT") in rules
    assert ("FX-BAD-OUT", "FIXTURE_OUTSIDE_ALL_SPACES") in rules
    # Room functions MUST NOT be silently mutated
    assert report["spaces"][0]["function_code"] == "office"
    print("  [A12-04] PASS | P0.4 typology/function plausibility flags bed/toilet/void/out anomalies without mutating rooms")


def test_a12_05_p05_multi_threshold_iou_monotonicity():
    # Room 1: exact IoU=1.0; Room 2: shifted rect giving IoU=0.80 (4000x5000 vs 4000x4000 -> intersection 16, union 20 -> 0.80)
    gt = {
        "spaces": [
            {"gt_id": "G1", "function_code": "office", "boundary_polygon": _rect(0, 0, 4000, 4000), "area_m2": 16.0},
            {"gt_id": "G2", "function_code": "wc", "boundary_polygon": _rect(6000, 0, 10000, 5000), "area_m2": 20.0},
        ],
        "openings": [], "elevations": [], "layered_elements": [], "spatial_relationships": [], "conflicts": [],
    }
    pred = {
        "spaces": [
            {"space_id": "P1", "function_code": "office", "boundary_polygon": _rect(0, 0, 4000, 4000), "area_m2": 16.0},
            {"space_id": "P2", "function_code": "wc", "boundary_polygon": _rect(6000, 0, 10000, 4000), "area_m2": 16.0},
        ],
        "openings": [], "elevations": [], "layered_elements": [], "spatial_relationships": [], "conflicts": [],
    }
    res = ev.evaluate(gt, pred)
    mt = res["room_boundaries"]["multi_threshold_iou"]
    assert mt["iou_50"]["tp"] == 2 and mt["iou_50"]["f1"]["percent"] == 100.0
    assert mt["iou_75"]["tp"] == 2 and mt["iou_75"]["f1"]["percent"] == 100.0
    assert mt["iou_85"]["tp"] == 1 and mt["iou_85"]["f1"]["percent"] == 50.0
    assert mt["iou_90"]["tp"] == 1 and mt["iou_90"]["f1"]["percent"] == 50.0
    assert abs(mt["mean_f1_050_090"] - 0.75) < 1e-6
    print("  [A12-05] PASS | P0.5 Multi-threshold IoU (@0.50=100%, @0.75=100%, @0.85=50%, @0.90=50%, mF1=0.75)")


def test_a12_06_p05_property_verification_and_local_id_conflict_mapping():
    gt = {
        "spaces": [
            {"gt_id": "G_OFF", "function_code": "office", "space_boundary_kind": "physical_room", "boundary_polygon": _rect(0, 0, 5000, 4000), "area_m2": 20.0},
            {"gt_id": "G_WC", "function_code": "wc", "space_boundary_kind": "physical_room", "boundary_polygon": _rect(5200, 0, 7200, 4000), "area_m2": 8.0},
        ],
        "openings": [
            {
                "gt_id": "G_DW1", "opening_type": "door", "official_mark": "ĐW1", "mark_requires_dossier": True,
                "centroid": [5100, 2000], "rough_opening_width_mm": 780.0, "height_mm": 2200.0,
                "adjacent_space_ids": ["G_OFF", "G_WC"],
                "door_assembly": {"leaf_count": 1, "operation_type": "swing", "has_fixed_glazing": False, "overall_height_mm": 2200.0},
            },
            {
                "gt_id": "G_CST", "opening_type": "window", "official_mark": "CST", "mark_requires_dossier": True,
                "centroid": [2500, 0], "rough_opening_width_mm": 2600.0, "height_mm": 900.0,
                "adjacent_space_ids": ["G_OFF"],
                "door_assembly": {"leaf_count": 1, "operation_type": "awning_tilt", "has_fixed_glazing": False, "overall_height_mm": 900.0, "sill_height_mm": 1800.0},
            },
        ],
        "elevations": [], "layered_elements": [], "spatial_relationships": [],
        "conflicts": [
            {"conflict_id": "CF-DW1-H", "property": "door_height_mismatch", "target_id": "ĐW1", "description": "2200 vs 2250.4 mm"},
            {"conflict_id": "CF-CST-T", "property": "window_type_specification_mismatch", "target_id": "CST", "description": "fixed vs awning"},
        ],
    }
    pred = {
        "dossier_used": True,
        "spaces": [
            {"space_id": "SP-A", "function_code": "office", "space_boundary_kind": "physical_room", "boundary_polygon": _rect(0, 0, 5000, 4000), "area_m2": 20.0},
            {"space_id": "SP-B", "function_code": "wc", "space_boundary_kind": "physical_room", "boundary_polygon": _rect(5200, 0, 7200, 4000), "area_m2": 8.0},
        ],
        "openings": [
            {
                "opening_id": "OP-LOCAL-7", "opening_type": "door", "mark": "ĐW1",
                "centroid": [5100, 2000], "rough_opening_width_mm": 780.0, "height_mm": 2200.0,
                "adjacent_space_ids": ["SP-A", "SP-B"],
                "door_assembly": {"leaf_count": 1, "operation_type": "swing", "has_fixed_glazing": False, "overall_height_mm": 2200.0},
            },
            {
                "opening_id": "OP-LOCAL-9", "opening_type": "window", "mark": "CST",
                "centroid": [2500, 0], "rough_opening_width_mm": 2600.0, "height_mm": 900.0,
                "adjacent_space_ids": ["SP-A"],
                "door_assembly": {"leaf_count": 1, "operation_type": "awning_tilt", "has_fixed_glazing": False, "overall_height_mm": 900.0, "sill_height_mm": 1800.0},
            },
        ],
        "elevations": [], "layered_elements": [], "spatial_relationships": [],
        "conflicts": [
            {"conflict_id": "CF-06", "property": "height_dimension_conflict", "target_id": "OP-LOCAL-7", "description": "text 2200 vs dim 2250.4"},
            {"conflict_id": "CF-04", "property": "opening_type_conflict", "target_id": "OP-LOCAL-9", "description": "fixed glass vs awning window"},
        ],
    }
    res = ev.evaluate(gt, pred)
    pv = res["property_verification"]
    assert pv["space_boundary_kind_accuracy"]["numerator"] == 2
    assert pv["door_assembly_leaf_count_accuracy"]["numerator"] == 2
    assert pv["door_assembly_operation_accuracy"]["numerator"] == 2
    assert pv["door_assembly_fixed_glazing_accuracy"]["numerator"] == 2
    assert pv["door_assembly_height_mae_mm"] == 0.0
    assert pv["door_assembly_sill_mae_mm"] == 0.0
    assert pv["opening_topology_accuracy"]["numerator"] == 2
    assert res["conflicts"]["tp"] == 2 and res["conflicts"]["fn"] == 0, f"Expected 2/2 via local-ID map, got {res['conflicts']}"
    print("  [A12-06] PASS | P0.5 property verification (assembly/sbk/topology) + geometric local-ID conflict mapping (2/2 TP)")


def test_a12_07_p06_continuous_circulation_vs_wall_crossing_merge():
    assert sem.classify_space_boundary_kind({"existing_name": "BỒN HOA", "space_category": "planter_box"}) == "planter_box"
    assert sem.classify_space_boundary_kind({"existing_name": "Gen CTN"}) == "technical_shaft"
    assert sem.classify_space_boundary_kind({"existing_name": "THÔNG TẦNG", "function_code": "void"}) == "vertical_void_shaft"
    assert sem.classify_space_boundary_kind({"existing_name": "BAN CÔNG", "function_code": "balcony"}) == "exterior_space"
    assert sem.classify_space_boundary_kind({"existing_name": "RELAX", "space_category": "functional_zone"}) == "functional_zone"
    assert sem.classify_space_boundary_kind({"existing_name": "SẢNH TẦNG", "continuous_group_id": "LOBBY_CORE"}) == "continuous_circulation"
    assert sem.classify_space_boundary_kind({"existing_name": "P. NGỦ", "function_code": "bedroom"}) == "physical_room"

    # Evaluator test: unifying two continuous_circulation zones -> continuous_circulation_unified (NOT false_merges!)
    # whereas merging physical_room bedroom + WC -> STILL caught as false_merges!
    gt = {
        "spaces": [
            {"gt_id": "LOB_S", "function_code": "living_hall", "space_boundary_kind": "continuous_circulation", "continuous_group_id": "HALL", "boundary_polygon": _rect(0, 0, 4000, 4000), "area_m2": 16.0},
            {"gt_id": "LOB_N", "function_code": "living_hall", "space_boundary_kind": "continuous_circulation", "continuous_group_id": "HALL", "boundary_polygon": _rect(0, 4000, 4000, 7000), "area_m2": 12.0},
            {"gt_id": "BED", "function_code": "bedroom", "space_boundary_kind": "physical_room", "boundary_polygon": _rect(6000, 0, 10000, 4000), "area_m2": 16.0},
            {"gt_id": "WC", "function_code": "wc", "space_boundary_kind": "physical_room", "boundary_polygon": _rect(10000, 0, 12000, 4000), "area_m2": 8.0},
        ],
        "openings": [], "elevations": [], "layered_elements": [], "spatial_relationships": [], "conflicts": [],
    }
    pred = {
        "spaces": [
            {"space_id": "SP-HALL", "function_code": "living_hall", "boundary_polygon": _rect(0, 0, 4000, 7000), "area_m2": 28.0},
            {"space_id": "SP-BAD-MERGE", "function_code": "bedroom", "boundary_polygon": _rect(6000, 0, 12000, 4000), "area_m2": 24.0},
        ],
        "openings": [], "elevations": [], "layered_elements": [], "spatial_relationships": [], "conflicts": [],
    }
    res = ev.evaluate(gt, pred)
    rb = res["room_boundaries"]
    assert rb["continuous_circulation_unified_count"] == 1
    assert rb["false_merges_count"] == 1 and rb["false_merges"][0]["pred_id"] == "SP-BAD-MERGE"
    print("  [A12-07] PASS | P0.6 7-kind boundary taxonomy separates continuous_circulation unification from wall-crossing false merges")


def test_a12_08_real_corpus_i_mode4_alpha12_check():
    base = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "local-acceptance", "v030-alpha11-1-r4", "corpus_i")
    gt_p = os.path.join(base, "ground_truth", "corpus_i_gt_provisional_frozen.json")
    m4_p = os.path.join(base, "predictions", "mode_4", "corpus_i_mode4_pred.json")
    raw_p = os.path.join(base, "predictions", "raw_mcp", "corpus_i_raw_mcp_t5_strict.json")
    if not (os.path.exists(gt_p) and os.path.exists(m4_p) and os.path.exists(raw_p)):
        print("  [A12-08] SKIP | Local Corpus-I gitignored files not present on this host")
        return "SKIP"
    gt = json.load(open(gt_p, "r", encoding="utf-8"))
    m4 = json.load(open(m4_p, "r", encoding="utf-8"))
    m4["dossier_used"] = True
    res = ev.evaluate(gt, m4)
    # Local-ID conflict mapping recovers ALL 4/4 GT conflicts on Corpus-I Mode 4!
    assert res["conflicts"]["tp"] == 4, f"Expected 4/4 conflicts via Alpha.12 local-ID map, got {res['conflicts']}"
    mt = res["room_boundaries"]["multi_threshold_iou"]
    assert mt["iou_50"]["tp"] == 11, f"Strict IoU@0.50 catches low-IoU lobby mismatch (11/12 vs 12/12 at 0.15), got {mt['iou_50']}"
    assert mt["iou_50"]["tp"] >= mt["iou_75"]["tp"] >= mt["iou_85"]["tp"] >= mt["iou_90"]["tp"]
    assert mt["mean_f1_050_090"] is not None

    # Full 5-stage sync + topology rebuild + provenance preservation + door assembly standardization
    raw_obj = json.load(open(raw_p, "r", encoding="utf-8"))
    bundle = srm.apply_prediction_to_raw(raw_obj, m4, floor_label="Tang 2 (+6.000)", option_label="Typical Office 2-8")
    res_rep = bundle["resolved_model"]["report"]
    assert res_rep["rebuilt_topology_audit"]["rebuilt"] is True
    assert res_rep["rebuilt_topology_audit"]["orphan_opening_ids"] == []
    assert res_rep["building_typology"] == "commercial_office"
    # Verify standardized DoorAssemblySpec parsed Đ6 & CST contradictions automatically!
    da_by_id = {o["opening_id"]: o["door_assembly"] for o in res_rep["openings"]}
    assert da_by_id["OP-01"]["leaf_count"] == 2
    assert da_by_id["OP-01"]["has_fixed_glazing"] is True
    sync_chk = srm.verify_pipeline_sync_integrity(m4, bundle["resolved_model"], overlay_data=bundle["overlay_data"])
    assert sync_chk["sync_pass"] is True
    assert sync_chk["provenance_preservation"]["provenance_preservation_pass"] is True
    assert sync_chk["provenance_preservation"]["provenance_loss_count"] == 0
    print(
        f"  [A12-08] PASS | Real Corpus-I Mode 4 Alpha.12: Conflicts={res['conflicts']['tp']}/4, "
        f"IoU@50={mt['iou_50']['f1']['percent']:.1f}% @75={mt['iou_75']['f1']['percent']:.1f}% "
        f"@85={mt['iou_85']['f1']['percent']:.1f}% @90={mt['iou_90']['f1']['percent']:.1f}%, "
        f"TopoOrphans=0, ProvLoss=0, Typology={res_rep['building_typology']}"
    )
    return "PASS"


if __name__ == "__main__":
    tests = [
        test_a12_01_p01_topology_rebuild_after_polygon_change,
        test_a12_02_p02_standardized_door_assembly_spec,
        test_a12_03_p03_lossless_provenance_across_5_stages,
        test_a12_04_p04_typology_and_fixture_plausibility,
        test_a12_05_p05_multi_threshold_iou_monotonicity,
        test_a12_06_p05_property_verification_and_local_id_conflict_mapping,
        test_a12_07_p06_continuous_circulation_vs_wall_crossing_merge,
        test_a12_08_real_corpus_i_mode4_alpha12_check,
    ]
    passed = 0
    skipped = 0
    for fn in tests:
        outcome = fn()
        if outcome == "SKIP":
            skipped += 1
        else:
            passed += 1
    total = len(tests)
    if skipped > 0:
        print(f"\nALPHA.12 P0.1-P0.6 SEMANTIC INTEGRITY SUITE: {passed}/{total} PASS, {skipped} SKIP")
    else:
        print(f"\nALPHA.12 P0.1-P0.6 SEMANTIC INTEGRITY SUITE: {passed}/{total} PASS (0 SKIP)")
