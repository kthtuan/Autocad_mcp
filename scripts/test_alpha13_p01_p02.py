#!/usr/bin/env python3
"""
MCP_AutoCAD v0.3.0-alpha.13 — P0.1 & P0.2 Adversarial Verification Suite.

Tests EVERY mandatory adversarial case for P0.1 (Conflict-Event Matching, Geometry Provenance,
Two-Sided Conflict Evidence, Lossless 5-Stage Provenance Sync) and P0.2 (2.5D Spatial Direction,
XY-Only Vertical Guard, Datum Separation, Rigid/Mirror/Shift/Layer-Rename Invariance).
"""

from __future__ import annotations

import copy
import json
import math
import os
import sys
import tempfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import evaluate_architectural_predictions as ev
import export_takeoff_excel as exporter
import prepare_raw_eval_packet as prep
import semantic_integrity as sem
import sync_resolved_model as sync_mod


def _rect(x0, y0, x1, y1):
    return [[x0, y0], [x1, y0], [x1, y1], [x0, y1]]


def _base_gt_p01():
    return {
        "corpus_id": "SYNTH_P01",
        "active_sheet_id": "SH-41",
        "spaces": [
            {"gt_id": "S1", "function_code": "bedroom", "boundary_polygon": _rect(0, 0, 4000, 4000), "area_m2": 16.0},
            {"gt_id": "S2", "function_code": "wc", "boundary_polygon": _rect(4000, 0, 6000, 2000), "area_m2": 4.0},
        ],
        "openings": [
            {"gt_id": "O1", "official_mark": "L2", "opening_type": "door", "center": [2000, 0], "rough_opening_width_mm": 3500},
            {"gt_id": "O2", "official_mark": "L3", "opening_type": "door", "center": [4000, 1000], "rough_opening_width_mm": 1100},
            {"gt_id": "O3", "official_mark": "Đ1", "opening_type": "door", "center": [0, 2000], "rough_opening_width_mm": 1200},
            {"gt_id": "O4", "official_mark": "D1", "opening_type": "door", "center": [1000, 4000], "rough_opening_width_mm": 900},
        ],
        "conflicts": [
            {
                "conflict_id": "CF-L2-DIM",
                "target_id": "L2",
                "floor": "Lầu 1",
                "property": "door_width_and_quantity_mismatch",
                "description": "L2 schedule SH-79:170BD6 says 3200x2800 SL: 01 BỘ vs Lầu 1 plan SH-41:577 3500mm.",
            },
            {
                "conflict_id": "CF-L2-OP",
                "target_id": "L2",
                "floor": "Lầu 1",
                "property": "door_operation_contradiction",
                "description": "L2 SH-79:170BDD sliding door vs elevation SH-79:170C42 swing hinge dashes.",
            },
            {
                "conflict_id": "CF-L3-DIM",
                "target_id": "L3",
                "floor": "Lầu 1",
                "property": "door_dimension_text_vs_drawing_mismatch",
                "description": "L3 text SH-79:170BE4 says 4000x3000 vs drawing SH-79:170C87 1100x2150.",
            },
            {
                "conflict_id": "CF-DBAR",
                "target_id": "Đ1",
                "floor": "Lầu 1",
                "property": "width_mismatch",
                "description": "Đ1 schedule 1000 vs plan 1200 (SH-78:AAAA vs SH-41:BBBB).",
            },
        ],
    }


def _matching_pred_conflicts():
    return [
        {
            "conflict_id": "P-A",
            "target_id": "L2",
            "floor": "Tầng 2",  # North/South alias == Lầu 1!
            "conflict_type": "dimension_and_mark_reuse_mismatch",
            "description": "L2 3500mm on plan contradicts SH-79:170BD6 3200x2800 SL: 01 BỘ.",
            "source_evidence": [{"sheet_id": "SH-41", "handle": "577"}, {"sheet_id": "SH-79", "handle": "170BD6"}],
        },
        {
            "conflict_id": "P-B",
            "target_id": "L2",
            "floor": "Lầu 1",
            "conflict_type": "operation_type_contradiction",
            "description": "L2 sliding note SH-79:170BDD vs swing triangles SH-79:170C42.",
            "source_evidence": [{"sheet_id": "SH-79", "handle": "170BDD"}, {"sheet_id": "SH-79", "handle": "170C42"}],
        },
        {
            "conflict_id": "P-C",
            "target_id": "L3",
            "floor": "Lầu 1",
            "conflict_type": "internal_dimension_contradiction",
            "description": "L3 note SH-79:170BE4 4000x3000 vs 1100x2150 detail SH-79:170C87.",
            "source_evidence": [{"sheet_id": "SH-79", "handle": "170BE4"}, {"sheet_id": "SH-79", "handle": "170C87"}],
        },
        {
            "conflict_id": "P-D",
            "target_id": "Đ1",
            "floor": "Lầu 1",
            "conflict_type": "width_mismatch",
            "description": "Đ1 1000 vs 1200.",
            "source_evidence": [{"sheet_id": "SH-78", "handle": "AAAA"}, {"sheet_id": "SH-41", "handle": "BBBB"}],
        },
    ]


def test_p01_order_invariance():
    gt = _base_gt_p01()
    pred = {"dossier_used": True, "spaces": [], "openings": [], "conflicts": _matching_pred_conflicts()}
    sc1 = ev.evaluate(gt, pred)
    assert sc1["conflicts"]["tp"] == 4 and sc1["conflicts"]["fp"] == 0 and sc1["conflicts"]["fn"] == 0, sc1["conflicts"]
    assert sc1["conflicts"]["two_sided_evidenced_count"] == 4

    gt_rev = copy.deepcopy(gt)
    gt_rev["conflicts"].reverse()
    pred_rev = copy.deepcopy(pred)
    pred_rev["conflicts"].reverse()
    sc2 = ev.evaluate(gt_rev, pred_rev)
    assert sc2["conflicts"]["tp"] == sc1["conflicts"]["tp"]
    assert sc2["conflicts"]["fp"] == sc1["conflicts"]["fp"]
    pairs1 = {(t["gt_conflict_id"], t["matched_pred_conflict_id"]) for t in sc1["conflicts"]["match_trace"]}
    pairs2 = {(t["gt_conflict_id"], t["matched_pred_conflict_id"]) for t in sc2["conflicts"]["match_trace"]}
    assert pairs1 == pairs2, f"Order variance detected: {pairs1} vs {pairs2}"
    print("[PASS] P01-PERM-01: Conflict matching 100% order-invariant + L2/L3/Đ1 matched cleanly")


def test_p01_same_id_wrong_door_rejected():
    gt = _base_gt_p01()
    gt["conflicts"] = [gt["conflicts"][0]]  # CF-L2-DIM on L2
    pred = {
        "dossier_used": True,
        "spaces": [],
        "openings": [],
        "conflicts": [{
            "conflict_id": "CF-L2-DIM",  # EXACT SAME ID!
            "target_id": "L3",           # WRONG DOOR!
            "floor": "Lầu 1",
            "property": "door_width_and_quantity_mismatch",
            "description": "Wrong door L3 carrying L2 conflict ID.",
            "source_evidence": [{"sheet_id": "SH-79", "handle": "170BE4"}, {"sheet_id": "SH-79", "handle": "170C87"}],
        }],
    }
    sc = ev.evaluate(gt, pred)
    assert sc["conflicts"]["tp"] == 0 and sc["conflicts"]["fp"] == 1 and sc["conflicts"]["fn"] == 1, sc["conflicts"]
    print("[PASS] P01-SAMEID-02: Same conflict_id on wrong door REJECTED (tp=0)")


def test_p01_same_door_different_property_rejected():
    gt = _base_gt_p01()
    gt["conflicts"] = [gt["conflicts"][1]]  # CF-L2-OP (operation contradiction on L2)
    pred = {
        "dossier_used": True,
        "spaces": [],
        "openings": [],
        "conflicts": [{
            "conflict_id": "P-DIM",
            "target_id": "L2",
            "floor": "Lầu 1",
            "conflict_type": "door_width_and_quantity_mismatch",
            "description": "L2 3200 vs 3500 width mismatch only.",
            "source_evidence": [{"sheet_id": "SH-41", "handle": "577"}, {"sheet_id": "SH-79", "handle": "170BD6"}],
        }],
    }
    sc = ev.evaluate(gt, pred)
    assert sc["conflicts"]["tp"] == 0 and sc["conflicts"]["fn"] == 1, sc["conflicts"]
    print("[PASS] P01-DIFFPROP-03: Same door L2 with disjoint property REJECTED (tp=0)")


def test_p01_wrong_floor_same_mark_rejected():
    gt = _base_gt_p01()
    gt["conflicts"] = [gt["conflicts"][0]]  # L2 on Lầu 1 (floor_2)
    pred = {
        "dossier_used": True,
        "spaces": [],
        "openings": [],
        "conflicts": [{
            "conflict_id": "P-L2",
            "target_id": "L2",
            "floor": "Lầu 2",  # WRONG FLOOR (floor_3 != floor_2)!
            "conflict_type": "door_width_and_quantity_mismatch",
            "description": "L2 3200 vs 3500 on Lầu 2.",
            "source_evidence": [{"sheet_id": "SH-41", "handle": "577"}, {"sheet_id": "SH-79", "handle": "170BD6"}],
        }],
    }
    sc = ev.evaluate(gt, pred)
    assert sc["conflicts"]["tp"] == 0 and sc["conflicts"]["fn"] == 1, sc["conflicts"]
    print("[PASS] P01-FLOOR-04: Same mark L2 on wrong floor REJECTED (tp=0)")


def test_p01_duplicate_and_one_sided_and_dbar():
    gt = _base_gt_p01()
    gt["conflicts"] = [gt["conflicts"][0], gt["conflicts"][3]]  # L2-DIM + Đ1
    c0 = _matching_pred_conflicts()[0]
    pred = {
        "dossier_used": True,
        "spaces": [],
        "openings": [],
        "conflicts": [
            copy.deepcopy(c0),
            copy.deepcopy(c0),  # DUPLICATE!
            {
                "conflict_id": "P-D1-ASCII",
                "target_id": "D1",  # ASCII D1 != Đ1!
                "floor": "Lầu 1",
                "conflict_type": "width_mismatch",
                "description": "D1 1000 vs 1200.",
                "source_evidence": [{"sheet_id": "SH-78", "handle": "AAAA"}],  # ONE-SIDED!
            },
        ],
    }
    sc = ev.evaluate(gt, pred)
    assert sc["conflicts"]["tp"] == 1, sc["conflicts"]
    assert sc["conflicts"]["duplicate_predictions"] == 1, sc["conflicts"]
    assert sc["conflicts"]["fp"] == 2, sc["conflicts"]  # 1 dup + 1 wrong D1 vs Đ1

    # Also test one-sided evidence detection when Đ1 matches properly
    pred2 = {
        "dossier_used": True,
        "spaces": [],
        "openings": [],
        "conflicts": [{
            "conflict_id": "P-DBAR-1SIDE",
            "target_id": "Đ1",
            "floor": "Lầu 1",
            "conflict_type": "width_mismatch",
            "description": "Đ1 1000 vs 1200.",
            "source_evidence": [{"sheet_id": "SH-78", "handle": "AAAA"}],  # Dropped opposing side!
        }],
    }
    sc2 = ev.evaluate(gt, pred2)
    assert sc2["conflicts"]["tp"] == 1
    assert sc2["conflicts"]["one_sided_conflict_evidence_count"] == 1, sc2["conflicts"]
    print("[PASS] P01-DUP/DBAR/ONESIDED-05..09: Duplicate=1FP, D1!=Đ1 preserved, one-sided evidence flagged")


def test_p01_empty_prediction_fails():
    gt = _base_gt_p01()
    sc = ev.evaluate(gt, {"spaces": [], "openings": [], "conflicts": []})
    assert sc["status"] == "FAIL", sc["status"]
    print("[PASS] P01-EMPTY-08: Empty prediction strictly FAIL")


def test_p01_geometry_index_wrong_entity_and_counter_evidence():
    # Build geometry manifest including LINE, ARC, POLYLINE, nested block & Xref
    sheet_dumps = {
        "SH-41": [
            {"handle": "10A", "entity_type": "line", "layer": "A-WALL", "geometry": {"start": {"x": 0, "y": 0}, "end": {"x": 4000, "y": 0}}},
            {"handle": "10B", "entity_type": "arc", "layer": "A-DOOR", "geometry": {"center": {"x": 2000, "y": 0}, "radius": 900}},
            {"handle": "BLK1:20C", "entity_type": "polyline", "layer": "A-WALL", "block_instance_path": ["BLK1"], "block_name_path": ["WALL_BLK"], "is_from_xref": True, "geometry": {"vertices": [{"x": 0, "y": 0}, {"x": 4000, "y": 0}, {"x": 4000, "y": 4000}, {"x": 0, "y": 4000}], "closed": True}},
            {"handle": "FAR9", "entity_type": "line", "layer": "A-WALL", "geometry": {"start": {"x": 25000, "y": 25000}, "end": {"x": 28000, "y": 25000}}},
        ],
        "SH-79": [
            {"handle": "170BD6", "entity_type": "text", "layer": "A-ANNO", "geometry": {"plain_text": "- Kích thước (phủ bì) : 3200 x 2800", "position": {"x": 100, "y": 100}}},
            {"handle": "170BDF", "entity_type": "text", "layer": "A-ANNO", "geometry": {"plain_text": "L2", "position": {"x": 100, "y": 200}}},
        ],
    }
    man = prep.build_known_entity_records(sheet_dumps)
    rec_poly = man["known_entity_records"]["SH-41:BLK1:20C"]
    assert rec_poly["geometry_class"] == "geometry" and rec_poly["is_from_xref"] is True and rec_poly["length_mm"] == 16000.0
    assert man["known_entity_records"]["SH-41:10B"]["radius_mm"] == 900.0

    gt = _base_gt_p01()
    gt["spaces"] = [gt["spaces"][0]]
    gt["openings"] = [gt["openings"][0]]
    gt["conflicts"] = []

    # Case A: Space cites valid handle FAR9 that exists in manifest but is 25m away -> MUST FAIL!
    pred_wrong_loc = {
        "dossier_used": True,
        "spaces": [{"space_id": "SP-01", "function_code": "bedroom", "boundary_polygon": _rect(0, 0, 4000, 4000), "area_m2": 16.0, "source_evidence": [{"sheet_id": "SH-41", "handle": "FAR9"}]}],
        "openings": [],
    }
    sc_bad = ev.evaluate(gt, pred_wrong_loc, extra_manifest=man)
    assert sc_bad["provenance_traceability"]["content_verified_rate"]["numerator"] == 0, sc_bad["provenance_traceability"]
    assert any("wrong_entity_location" in d for d in sc_bad["provenance_traceability"]["content_mismatch_details"])

    # Case B: Space cites true boundary handle 10A + conflict opening cites BOTH proving mark 170BDF + opposing dim 170BD6 -> PASS with counter_evidence counted!
    pred_good = {
        "dossier_used": True,
        "spaces": [{"space_id": "SP-01", "function_code": "bedroom", "boundary_polygon": _rect(0, 0, 4000, 4000), "area_m2": 16.0, "source_evidence": [{"sheet_id": "SH-41", "handle": "10A"}, {"sheet_id": "SH-41", "handle": "BLK1:20C"}]}],
        "openings": [{
            "opening_id": "OP-01", "project_mark": "L2", "mark_status": "conflict", "opening_type": "door",
            "center": [2000, 0], "rough_opening_width_mm": 3500, "height_mm": 2700,
            "source_evidence": [
                {"sheet_id": "SH-41", "handle": "10B"},
                {"sheet_id": "SH-79", "handle": "170BDF"},
                {"sheet_id": "SH-79", "handle": "170BD6"},  # Opposing 3200x2800 counter-evidence!
            ],
        }],
    }
    sc_ok = ev.evaluate(gt, pred_good, extra_manifest=man)
    pt = sc_ok["provenance_traceability"]
    assert pt["content_verified_rate"]["numerator"] == 2 and pt["content_verified_rate"]["denominator"] == 2, pt
    assert pt["four_tier_ref_breakdown"]["counter_evidence_refs"] == 1, pt

    # Case C: Same opposing dim 170BD6 on a NON-conflict opening MUST FAIL!
    pred_nonconf = copy.deepcopy(pred_good)
    pred_nonconf["openings"][0]["mark_status"] = "dossier_verified"
    sc_nc = ev.evaluate(gt, pred_nonconf, extra_manifest=man)
    assert sc_nc["provenance_traceability"]["content_verified_rate"]["numerator"] == 1, sc_nc["provenance_traceability"]
    print("[PASS] P01-GEOM/WRONGENT/COUNTER-07,10,11: Geometry+Xref indexed, far handle rejected, counter-evidence verified")


def test_p01_lossless_provenance_196_fix():
    # Space with 12 handles (previously truncated at 8!)
    handles12 = [{"drawing_id": "DWG1", "revision": "r1", "sheet_id": "SH-43", "handle": f"H{i:04X}"} for i in range(1, 13)]
    pred = {
        "spaces": [{
            "space_id": "SP-01", "proposed_function": "bedroom", "space_boundary_kind": "physical_room",
            "area_m2": 16.0, "perimeter_m": 16.0, "boundary_polygon": _rect(0, 0, 4000, 4000),
            "source_evidence": handles12,
        }],
        "openings": [],
        "layered_elements": [],
    }
    res_sp = copy.deepcopy(pred["spaces"][0])
    sem.normalize_provenance_refs(res_sp, default_drawing="DWG1", default_revision="r1")
    # Ensure NO truncation in provenance_summary
    for i in range(1, 13):
        assert f"H{i:04X}" in res_sp["provenance_summary"], f"Truncated handle H{i:04X}!"
    assert "(+" not in res_sp["provenance_summary"]

    resolved_rep = {
        "drawing_id": "DWG1", "snapshot_revision": "r1",
        "spaces": [res_sp], "openings": [], "layered_elements": [],
        "sketchup_intermediate": {"objects": [{"display_id": "SP-01", "source_evidence": copy.deepcopy(res_sp["source_evidence"])}]},
    }
    cad_tables = sync_mod._rebuild_autocad_tables(resolved_rep)
    overlay_data = {"spaces": [{"space_id": "SP-01", "source_evidence": copy.deepcopy(res_sp["source_evidence"])}], "openings": [], "layered_elements": []}

    with tempfile.TemporaryDirectory() as td:
        xlsx_path = os.path.join(td, "test_12.xlsx")
        sheets, _csvs, _summary = exporter.build_takeoff_sheets({"report": resolved_rep}, {"dwg_label": "DWG1"})
        exporter.write_xlsx(xlsx_path, sheets)
        p_cells = exporter._read_xlsx_sheet_cells(xlsx_path, "Phong")
        xl_str = f"{p_cells.get((3, 'U'), '')} {p_cells.get((3, 'V'), '')} {p_cells.get((3, 'W'), '')} {p_cells.get((3, 'X'), '')}"

        audit_ok = sem.audit_provenance_preservation(
            pred, resolved_rep, overlay_data=overlay_data,
            excel_provenance_by_sheet={"Phong": {"SP-01": xl_str}, "Cua": {}, "CauKien_25D": {}},
            cad_tables=cad_tables,
        )
        assert audit_ok["provenance_preservation_pass"] is True, audit_ok
        assert audit_ok["upstream_evidence_handles"] == 12
        assert audit_ok["excel_handles_preserved"] == 12
        assert audit_ok["cad_table_handles_preserved"] == 12
        assert audit_ok["provenance_loss_count"] == 0

        # Deliberately drop 1 handle in Excel -> MUST FAIL with loss=1!
        tampered_xl = xl_str.replace("H000C", "XXXX")
        audit_fail = sem.audit_provenance_preservation(
            pred, resolved_rep, overlay_data=overlay_data,
            excel_provenance_by_sheet={"Phong": {"SP-01": tampered_xl}, "Cua": {}, "CauKien_25D": {}},
            cad_tables=cad_tables,
        )
        assert audit_fail["provenance_preservation_pass"] is False, audit_fail
        assert audit_fail["excel_handles_preserved"] == 11
        assert audit_fail["provenance_loss_count"] == 1
        assert audit_fail["stage_loss_breakdown"]["excel"] == 1
    print("[PASS] P01-SYNC-196-12: 12/12 lossless across all 5 stages + 1-handle Excel drop caught!")


def test_p02_direction_inversion_and_xy_only_and_datum_separation():
    gt = {
        "corpus_id": "SYNTH_P02",
        "spaces": [],
        "openings": [],
        "layered_elements": [
            {"element_id": "G_SLAB1", "element_type": "floor_slab", "reference_level": "Lầu 1", "footprint_polygon": _rect(0, 0, 5000, 10000), "z_min_mm": 3700, "z_max_mm": 3900},
            {"element_id": "G_SLAB2", "element_type": "floor_slab", "reference_level": "Lầu 2", "footprint_polygon": _rect(0, 0, 5000, 10000), "z_min_mm": 7300, "z_max_mm": 7500},
            {"element_id": "G_CANOPY", "element_type": "glass_roof", "reference_level": "Tầng Trệt", "footprint_polygon": _rect(0, 0, 3000, 3000), "z_min_mm": 3100, "z_max_mm": 3300},
        ],
        "elevations": [
            {"target_id": "G_SLAB1", "datum_kind": "finished_floor_ffl", "value_mm": 3900},
            {"target_id": "G_SLAB1", "datum_kind": "slab_soffit", "value_mm": 3700},
            {"target_id": "G_SLAB1", "datum_kind": "beam_soffit", "value_mm": 3400},
        ],
        "spatial_relationships": [
            {"subject_id": "G_SLAB2", "relation": "above", "target_id": "G_SLAB1"},
            {"subject_id": "G_CANOPY", "relation": "below_slab", "target_id": "G_SLAB1"},
        ],
    }

    # Test 1: Inverted directions (below instead of above, above_slab instead of below_slab)
    pred_inv = {
        "dossier_used": True,
        "layered_elements": copy.deepcopy(gt["layered_elements"]),
        "elevations": [
            {"target_id": "G_SLAB1", "datum_kind": "finished_floor_ffl", "value_mm": 3900, "evidence": ["SH-01:100"]},
            {"target_id": "G_SLAB1", "datum_kind": "slab_soffit", "value_mm": 3700, "evidence": ["SH-01:101"]},
            # Missing beam_soffit -> must stay abstained, NOT inferred from FFL!
        ],
        "spatial_relationships": [
            {"subject_id": "G_SLAB2", "relation": "below", "target_id": "G_SLAB1", "verification_status": "dossier_verified", "source_evidence": [{"sheet_id": "SH-01", "handle": "100"}]},
            {"subject_id": "G_CANOPY", "relation": "above_slab", "target_id": "G_SLAB1", "verification_status": "dossier_verified", "source_evidence": [{"sheet_id": "SH-01", "handle": "101"}]},
        ],
    }
    sc_inv = ev.evaluate(gt, pred_inv)
    assert sc_inv["spatial_25d_relationships"]["direction_errors"] == 2, sc_inv["spatial_25d_relationships"]
    assert sc_inv["spatial_25d_relationships"]["tp"] == 0
    assert sc_inv["elevations"]["overall_accuracy"]["numerator"] == 2 and sc_inv["elevations"]["overall_accuracy"]["denominator"] == 3

    # Test 2: XY-only unsupported vertical claim (no Z bounds and no section evidence!)
    pred_xy = {
        "dossier_used": False,
        "layered_elements": [
            {"element_id": "P_A", "element_type": "floor_slab", "footprint_polygon": _rect(0, 0, 5000, 10000)},
            {"element_id": "P_B", "element_type": "glass_roof", "footprint_polygon": _rect(0, 0, 3000, 3000)},
        ],
        "spatial_relationships": [
            {"subject_id": "P_B", "relation": "below_slab", "target_id": "P_A", "verification_status": "dossier_verified"},
        ],
    }
    sc_xy = ev.evaluate(gt, pred_xy)
    assert sc_xy["spatial_25d_relationships"]["xy_only_unsupported_vertical_claims_count"] == 1
    print("[PASS] P02-DIR/XYONLY/DATUM-01,02,04: Direction inversions=2, XY-only vertical guard=1, FFL/soffit/beam separated")


def test_p02_geometric_transforms_invariance():
    """Verify 2.5D matching & directional relations survive mirror, 90° rotation, origin shift, axis swap & layer rename."""
    def _xform_poly(poly, fn):
        return [list(fn(p[0], p[1])) for p in poly]

    transforms = {
        "axis_swap": lambda x, y: (y, x),
        "mirror_x": lambda x, y: (-x, y),
        "rotate_90": lambda x, y: (-y, x),
        "origin_shift": lambda x, y: (x + 50000.0, y - 30000.0),
    }
    base_slab = _rect(0, 0, 5000, 12000)
    base_void = _rect(1500, 4000, 3500, 7000)
    for name, fn in transforms.items():
        gt_t = {
            "corpus_id": f"XFORM_{name}",
            "spaces": [],
            "openings": [],
            "layered_elements": [
                {"element_id": "S1", "element_type": "floor_slab", "reference_level": "Lầu 1", "layer": "A-SLAB", "footprint_polygon": _xform_poly(base_slab, fn), "z_min_mm": 3700, "z_max_mm": 3900},
                {"element_id": "S2", "element_type": "floor_slab", "reference_level": "Lầu 2", "layer": "A-SLAB", "footprint_polygon": _xform_poly(base_slab, fn), "z_min_mm": 7300, "z_max_mm": 7500},
                {"element_id": "V1", "element_type": "void", "reference_level": "Lầu 1", "layer": "A-VOID", "footprint_polygon": _xform_poly(base_void, fn), "z_min_mm": 3900, "z_max_mm": 11100},
            ],
            "spatial_relationships": [
                {"subject_id": "S2", "relation": "above", "target_id": "S1"},
                {"subject_id": "V1", "relation": "penetrates", "target_id": "S1"},
            ],
        }
        pred_t = copy.deepcopy(gt_t)
        # Rename layers & opaque IDs in prediction!
        for i, el in enumerate(pred_t["layered_elements"]):
            el["element_id"] = f"OPQ_{i}"
            el["layer"] = f"CUSTOM_LAYER_{i}"
        pred_t["spatial_relationships"] = [
            {"subject_id": "OPQ_1", "relation": "above", "target_id": "OPQ_0", "verification_status": "dossier_verified", "source_evidence": [{"sheet_id": "SH-1", "handle": "1A"}]},
            {"subject_id": "OPQ_2", "relation": "penetrates", "target_id": "OPQ_0", "verification_status": "dossier_verified", "source_evidence": [{"sheet_id": "SH-1", "handle": "1B"}]},
        ]
        sc = ev.evaluate(gt_t, pred_t)
        assert sc["object_detection"]["layered_25d_elements"]["tp"] == 3, (name, sc["object_detection"]["layered_25d_elements"])
        assert sc["spatial_25d_relationships"]["tp"] == 2 and sc["spatial_25d_relationships"]["direction_errors"] == 0, (name, sc["spatial_25d_relationships"])
    print("[PASS] P02-TRANSFORMS-03: axis_swap, mirror_x, rotate_90, origin_shift + layer rename all 3/3 elements & 2/2 relations PASS")


def main():
    test_p01_order_invariance()
    test_p01_same_id_wrong_door_rejected()
    test_p01_same_door_different_property_rejected()
    test_p01_wrong_floor_same_mark_rejected()
    test_p01_duplicate_and_one_sided_and_dbar()
    test_p01_empty_prediction_fails()
    test_p01_geometry_index_wrong_entity_and_counter_evidence()
    test_p01_lossless_provenance_196_fix()
    test_p02_direction_inversion_and_xy_only_and_datum_separation()
    test_p02_geometric_transforms_invariance()
    print("\nALL 10/10 ALPHA.13 P0.1 & P0.2 ADVERSARIAL TESTS PASSED!")


if __name__ == "__main__":
    main()
