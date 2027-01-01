#!/usr/bin/env python3
"""TDD reproduction & verification suite for alpha.13.1-r3 Architectural Feasibility,
Visible Block Geometry, Continuous Circulation, Transform Invariance, MLeader Segment Checks,
and Strict Existing-vs-Proposed Data Provenance.

Zero hardcoded coordinates/handles/project names in the engine under test!
"""
from __future__ import annotations

import copy
import json
import math
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPTS_DIR = Path(__file__).resolve().parent
REPO_ROOT = SCRIPTS_DIR.parent
sys.path.insert(0, str(SCRIPTS_DIR))

import export_takeoff_excel as xlexp
import sync_resolved_model as srm
import verify_plot_pdf as vpdf


def _transform_pt(pt, *, dx=0.0, dy=0.0, rot_deg=0.0, mirror_x=False, mirror_y=False):
    x, y = float(pt[0]), float(pt[1])
    if mirror_x:
        x = -x
    if mirror_y:
        y = -y
    if abs(rot_deg) > 1e-9:
        r = math.radians(rot_deg)
        c, s = math.cos(r), math.sin(r)
        x, y = x * c - y * s, x * s + y * c
    return [round(x + dx, 4), round(y + dy, 4)]


def _transform_seg(seg, **kw):
    return [_transform_pt(seg[0], **kw), _transform_pt(seg[1], **kw)]


def _transform_poly(poly, **kw):
    return [_transform_pt(p, **kw) for p in poly]


def _rect_poly(x0, y0, x1, y1):
    return [[x0, y0], [x1, y0], [x1, y1], [x0, y1]]


def _rect_edges(x0, y0, x1, y1):
    pts = _rect_poly(x0, y0, x1, y1)
    return [[pts[i], pts[(i + 1) % 4]] for i in range(4)]


def _transform_scenario(sc: dict, **kw) -> dict:
    out = copy.deepcopy(sc)
    out["room_polygon"] = _transform_poly(out["room_polygon"], **kw)
    for w in out["host_solid_walls"]:
        w["segment"] = _transform_seg(w["segment"], **kw)
    for op in out["host_openings"]:
        op["segment"] = _transform_seg(op["segment"], **kw)
        if op.get("visible_segments"):
            op["visible_segments"] = [_transform_seg(s, **kw) for s in op["visible_segments"]]
        if op.get("access_point"):
            op["access_point"] = _transform_pt(op["access_point"], **kw)
    for fx in out["furniture"]:
        fx["visible_polygons"] = [_transform_poly(p, **kw) for p in fx.get("visible_polygons") or []]
        fx["visible_segments"] = [_transform_seg(s, **kw) for s in fx.get("visible_segments") or []]
        if fx.get("access_point"):
            fx["access_point"] = _transform_pt(fx["access_point"], **kw)
        if fx.get("center"):
            fx["center"] = _transform_pt(fx["center"], **kw)
    p = out["proposal"]
    p["wall_axis_segment"] = _transform_seg(p["wall_axis_segment"], **kw)
    p["door_opening_segment"] = _transform_seg(p["door_opening_segment"], **kw)
    if p.get("door_swing_target_point"):
        p["door_swing_target_point"] = _transform_pt(p["door_swing_target_point"], **kw)
    if p.get("proposed_workspace_desk_polygon"):
        p["proposed_workspace_desk_polygon"] = _transform_poly(p["proposed_workspace_desk_polygon"], **kw)
    return out


def _make_base_scenario(
    *,
    with_wardrobe: bool = True,
    with_sliding_door: bool = True,
    with_circulation_blocker: bool = False,
    independent_bedroom_access: bool = False,
    tv_behind_partition: bool = True,
    verified_door_frame: bool = True,
) -> dict:
    """Clean 3800 x 4600 mm room (local origin 0,0) mirroring real architectural geometry without handle hardcoding."""
    W, H = 3800.0, 4600.0
    solid_walls = [
        {"id": "W_SOUTH", "segment": [[0.0, 0.0], [W, 0.0]], "thickness_mm": 200.0},
        {"id": "W_NORTH", "segment": [[0.0, H], [W, H]], "thickness_mm": 200.0},
        # West wall: solid [0..3000], entrance door [3000..3900], solid [3900..4600]
        {"id": "W_WEST_1", "segment": [[0.0, 0.0], [0.0, 3000.0]], "thickness_mm": 100.0},
        {"id": "W_WEST_2", "segment": [[0.0, 3900.0], [0.0, H]], "thickness_mm": 100.0},
    ]
    openings = [
        {
            "id": "ENT_DOOR",
            "kind": "swing_door",
            "role": "room_entrance",
            "segment": [[0.0, 3000.0], [0.0, 3900.0]],
            "access_point": [350.0, 3450.0],
        }
    ]
    if independent_bedroom_access:
        # Independent hall door into South bedroom zone at West [1200..2100]
        solid_walls[2] = {"id": "W_WEST_1A", "segment": [[0.0, 0.0], [0.0, 1200.0]], "thickness_mm": 100.0}
        solid_walls.append({"id": "W_WEST_1B", "segment": [[0.0, 2100.0], [0.0, 3000.0]], "thickness_mm": 100.0})
        openings.append({
            "id": "BED_INDEP_DOOR",
            "kind": "swing_door",
            "role": "room_entrance",
            "segment": [[0.0, 1200.0], [0.0, 2100.0]],
            "access_point": [350.0, 1650.0],
        })

    if with_sliding_door:
        solid_walls.append({"id": "W_EAST_1", "segment": [[W, 0.0], [W, 550.0]], "thickness_mm": 100.0})
        solid_walls.append({"id": "W_EAST_2", "segment": [[W, 4050.0], [W, H]], "thickness_mm": 100.0})
        openings.append({
            "id": "BALCONY_SLIDER",
            "kind": "sliding_door",
            "role": "balcony_access",
            "segment": [[W, 550.0], [W, 4050.0]],
            "visible_segments": [[[W, 600.0], [W, 4000.0]], [[W + 100.0, 600.0], [W + 100.0, 4000.0]]],
            "access_point": [W - 350.0, 1900.0],
        })
    else:
        solid_walls.append({"id": "W_EAST_FULL", "segment": [[W, 0.0], [W, H]], "thickness_mm": 200.0})
        # Verified operable exterior windows on North & South walls so a solid-east-wall room
        # genuinely has verified daylight & ventilation in BOTH sub-rooms!
        openings.append({
            "id": "WIN_SOUTH_EXT",
            "kind": "window",
            "role": "daylight_ventilation",
            "provides_daylight": True,
            "provides_ventilation": True,
            "provides_view": True,
            "segment": [[1200.0, 0.0], [2600.0, 0.0]],
        })
        openings.append({
            "id": "WIN_NORTH_EXT",
            "kind": "window",
            "role": "daylight_ventilation",
            "provides_daylight": True,
            "provides_ventilation": True,
            "provides_view": True,
            "segment": [[1200.0, H], [2600.0, H]],
        })

    furniture = [
        {
            "id": "BED_01",
            "kind": "bed",
            "visible_polygons": [_rect_poly(1700.0, 0.0, 3550.0, 2000.0)],
            "visible_segments": _rect_edges(1700.0, 0.0, 3550.0, 2000.0),
            "center": [2625.0, 1000.0],
            "access_point": [1250.0, 1400.0],
        },
    ]
    if with_wardrobe:
        furniture.append({
            "id": "WARDROBE_01",
            "kind": "wardrobe",
            "visible_polygons": [_rect_poly(0.0, 0.0, 600.0, 2850.0)],
            "visible_segments": _rect_edges(0.0, 0.0, 600.0, 2850.0),
            "coarse_bbox_ymax_bloated": 3420.0,
            "center": [300.0, 1425.0],
            "access_point": [1000.0, 1425.0],
        })
    if with_circulation_blocker:
        # Large credenza/chest narrowing the only corridor between west wall & bed to 250 mm (< 600 mm walkable!)
        furniture.append({
            "id": "BLOCKER_CHEST",
            "kind": "cabinet",
            "visible_polygons": [_rect_poly(0.0, 2050.0, 1500.0, 2550.0), _rect_poly(1650.0, 2050.0, 3800.0, 2550.0)],
            "visible_segments": _rect_edges(0.0, 2050.0, 1500.0, 2550.0) + _rect_edges(1650.0, 2050.0, 3800.0, 2550.0),
            "center": [1900.0, 2300.0],
        })
    if tv_behind_partition:
        furniture.append({
            "id": "TV_01",
            "kind": "tv_unit",
            "visible_polygons": [_rect_poly(2000.0, 4350.0, 3000.0, 4550.0)],
            "visible_segments": _rect_edges(2000.0, 4350.0, 3000.0, 4550.0),
            "center": [2500.0, 4450.0],
        })

    door_spec = (
        {
            "rough_opening_width_mm": 850.0,
            "jamb_width_mm": 40.0,
            "frame_depth_mm": 200.0,
            "clear_width_mm": 770.0,
            "leaf_width_mm": 770.0,
            "swing_radius_mm": 770.0,
            "scaled_from_arc_radius_only": False,
        }
        if verified_door_frame
        else {
            "rough_opening_width_mm": 850.0,
            "jamb_width_mm": None,
            "frame_depth_mm": None,
            "clear_width_mm": None,
            "leaf_width_mm": None,
            "swing_radius_mm": 850.0,
            "scaled_from_arc_radius_only": True,
        }
    )

    return {
        "user_intent": "split_enclosed_rooms",
        "boundary_verified": True,
        "room_polygon": _rect_poly(0.0, 0.0, W, H),
        "existing_room_function": "bedroom",
        "existing_label": {"text": "phòng ngủ 1", "handle": "SRC_LBL_01"},
        "host_solid_walls": solid_walls,
        "host_openings": openings,
        "furniture": furniture,
        "proposal": {
            "wall_axis_segment": [[0.0, 2750.0], [W, 2750.0]],
            "wall_thickness_mm": 200.0,
            "door_opening_segment": [[950.0, 2750.0], [1800.0, 2750.0]],
            "door_swing_target_point": [1375.0, 3450.0],
            "door_spec": door_spec,
            "secondary_space_function": "workspace",
            "pass_through_privacy_confirmed": False,
            "proposed_workspace_desk_polygon": _rect_poly(2300.0, 3850.0, 3500.0, 4450.0),
        },
    }


class TestAlpha131R3ArchitecturalFeasibility(unittest.TestCase):
    def test_r3_01_sp06_horizontal_split_auto_rejected_before_write_from_visible_geometry(self):
        import architectural_feasibility as af

        sc = _make_base_scenario(
            with_wardrobe=True,
            with_sliding_door=True,
            with_circulation_blocker=False,
            independent_bedroom_access=False,
            tv_behind_partition=True,
            verified_door_frame=False,
        )
        res = af.evaluate_partition_feasibility(sc)
        self.assertFalse(res["feasible"], f"SP-06 horizontal split MUST be rejected: {res}")
        self.assertFalse(res["allow_write"])
        self.assertEqual(res["recommended_action"], "KEEP_EXISTING_STATE")
        codes = {r["code"] for r in res["rejection_reasons"]}
        self.assertIn("WALL_END_TERMINATES_ON_SLIDING_GLAZING", codes)
        self.assertIn("WALL_INTERSECTS_FURNITURE_VISIBLE_GEOMETRY", codes)
        self.assertIn("FORCED_PASS_THROUGH_PRIVACY_VIOLATION", codes)
        self.assertIn("TV_BED_SIGHTLINE_SEVERED", codes)
        self.assertIn("DOOR_FRAME_GEOMETRY_UNVERIFIED", codes)
        # Must expose all 5 separated verdicts
        for k in ("cad_write_verdict", "collision_verdict", "usability_and_circulation_verdict", "data_provenance_verdict", "architectural_approval_verdict"):
            self.assertIn(k, res["separated_verdicts"])

    def test_r3_02_controlled_matrix_4_cases_zero_hardcoding(self):
        import architectural_feasibility as af

        # Case 1: No wardrobe, sliding door remains -> REJECTED at east wall end
        c1 = af.evaluate_partition_feasibility(_make_base_scenario(with_wardrobe=False, with_sliding_door=True, independent_bedroom_access=True, tv_behind_partition=False))
        self.assertFalse(c1["feasible"])
        c1_codes = {r["code"] for r in c1["rejection_reasons"]}
        self.assertIn("WALL_END_TERMINATES_ON_SLIDING_GLAZING", c1_codes)
        self.assertNotIn("WALL_INTERSECTS_FURNITURE_VISIBLE_GEOMETRY", c1_codes)

        # Case 2: Solid east wall, wardrobe remains -> REJECTED by visible wardrobe clash
        c2 = af.evaluate_partition_feasibility(_make_base_scenario(with_wardrobe=True, with_sliding_door=False, independent_bedroom_access=True, tv_behind_partition=False))
        self.assertFalse(c2["feasible"])
        c2_codes = {r["code"] for r in c2["rejection_reasons"]}
        self.assertIn("WALL_INTERSECTS_FURNITURE_VISIBLE_GEOMETRY", c2_codes)
        self.assertNotIn("WALL_END_TERMINATES_ON_SLIDING_GLAZING", c2_codes)

        # Case 3: Both wall ends solid, wardrobe clear, BUT continuous 600 mm circulation path blocked -> REJECTED!
        c3 = af.evaluate_partition_feasibility(_make_base_scenario(with_wardrobe=False, with_sliding_door=False, with_circulation_blocker=True, independent_bedroom_access=True, tv_behind_partition=False))
        self.assertFalse(c3["feasible"])
        c3_codes = {r["code"] for r in c3["rejection_reasons"]}
        self.assertIn("CIRCULATION_PATH_BLOCKED", c3_codes)

        # Case 4: Genuinely feasible split (solid ends, 0 furniture clash, continuous circulation >= 600 mm,
        # independent bedroom access, no TV severance, verified door jamb/frame) -> FEASIBLE!
        c4 = af.evaluate_partition_feasibility(_make_base_scenario(with_wardrobe=False, with_sliding_door=False, with_circulation_blocker=False, independent_bedroom_access=True, tv_behind_partition=False, verified_door_frame=True))
        self.assertTrue(c4["feasible"], f"Genuinely feasible case MUST pass! Got: {c4['rejection_reasons']}")
        self.assertTrue(c4["allow_write"])
        self.assertTrue(c4["circulation_audit"]["all_paths_clear"])

    def test_r3_03_transform_invariance_translate_rotate_mirror(self):
        import architectural_feasibility as af

        cases = [
            ("sliding_fail", _make_base_scenario(with_wardrobe=False, with_sliding_door=True, independent_bedroom_access=True, tv_behind_partition=False)),
            ("wardrobe_fail", _make_base_scenario(with_wardrobe=True, with_sliding_door=False, independent_bedroom_access=True, tv_behind_partition=False)),
            ("circ_fail", _make_base_scenario(with_wardrobe=False, with_sliding_door=False, with_circulation_blocker=True, independent_bedroom_access=True, tv_behind_partition=False)),
            ("feasible_ok", _make_base_scenario(with_wardrobe=False, with_sliding_door=False, with_circulation_blocker=False, independent_bedroom_access=True, tv_behind_partition=False)),
        ]
        transforms = [
            {"dx": 50000.0, "dy": -30000.0, "rot_deg": 0.0, "mirror_x": False, "mirror_y": False},
            {"dx": 12000.0, "dy": 8500.0, "rot_deg": 90.0, "mirror_x": False, "mirror_y": False},
            {"dx": -4000.0, "dy": 22000.0, "rot_deg": 37.0, "mirror_x": False, "mirror_y": False},
            {"dx": 0.0, "dy": 0.0, "rot_deg": 0.0, "mirror_x": True, "mirror_y": False},
            {"dx": 1500.0, "dy": -2500.0, "rot_deg": 180.0, "mirror_x": False, "mirror_y": True},
        ]
        for cname, base_sc in cases:
            ref = af.evaluate_partition_feasibility(base_sc)
            ref_codes = sorted({r["code"] for r in ref["rejection_reasons"]})
            for tf in transforms:
                t_res = af.evaluate_partition_feasibility(_transform_scenario(base_sc, **tf))
                t_codes = sorted({r["code"] for r in t_res["rejection_reasons"]})
                self.assertEqual(t_res["feasible"], ref["feasible"], f"Transform invariance failed on {cname} tf={tf}")
                self.assertEqual(t_codes, ref_codes, f"Rejection codes changed under transform {cname} tf={tf}: {t_codes} != {ref_codes}")

    def test_r3_04_mleader_all_segments_collision_check_catches_r2_dim_crossing(self):
        # Exact r2 MLeader stem crossing bottom exterior DIMs (Y=48654 & Y=48000) MUST FAIL!
        r2_mleader = {
            "id": "MLEADER_PN_1A",
            "handle": "184CB1",
            "kind": "m_leader",
            "bbox": [14300.0, 47120.0, 17050.0, 47480.0],  # text landing box itself is clear
            "leader_segments": [
                [[17320.0, 51780.0], [17320.0, 47350.0]],  # vertical stem crosses bottom dims!
                [[17320.0, 47350.0], [17050.0, 47350.0]],
            ],
        }
        obstacles = [
            {"id": "DIM_4000", "handle": "1646C5", "category": "existing_dim", "bbox": [13891.8, 48600.0, 18101.8, 49050.0]},
            {"id": "DIM_21200", "handle": "1646C9", "category": "existing_dim", "bbox": [11500.0, 47950.0, 22800.0, 48200.0]},
        ]
        bad = vpdf.audit_actual_entity_collisions([r2_mleader], obstacles, clearance_mm=30.0)
        self.assertFalse(bad["pass"], f"MLeader stem crossing DIM lines MUST FAIL! Got: {bad}")
        self.assertTrue(any("LEADER_SEGMENT" in str(c.get("collision_part", "")) for c in bad["collisions"]))

        # Clean detour MLeader whose arrow, all stem segments, and text box clear all DIMs -> PASS
        clean_ml = {
            "id": "MLEADER_CLEAN",
            "handle": "184D99",
            "kind": "m_leader",
            "bbox": [19150.0, 52600.0, 20050.0, 53300.0],
            "leader_segments": [[[18700.0, 52800.0], [19150.0, 52800.0]]],
        }
        ok = vpdf.audit_actual_entity_collisions([clean_ml], obstacles, clearance_mm=30.0)
        self.assertTrue(ok["pass"], f"Clean MLeader should PASS, got: {ok}")

    def test_r3_05_provenance_blocks_proposed_name_as_existing_name_and_blocks_boq_on_conflict(self):
        # 1. Proposed room masquerading as existing_name="PHÒNG LÀM VIỆC" with verification_status="observed" & conf=1.0
        #    MUST be caught by provenance audit and NEVER written into Phong!D as observed existing name!
        bad_payload = {
            "source_drawing_name": "SplitDraft",
            "spaces": [
                {
                    "space_id": "PLV-01",
                    "data_origin": "design_proposal",
                    "parent_space_id": "SP-06",
                    "parent_existing_label": "phòng ngủ 1",
                    "parent_existing_label_handle": "16397F",
                    "existing_name": "PHÒNG LÀM VIỆC",  # INVALID: invented name stuffed into existing_name!
                    "proposed_function": "Phòng làm việc",
                    "space_category": "room",
                    "boundary_kind": "wall_enclosed",
                    "boundary_hash": "prop_1",
                    "area_m2": 6.65,
                    "perimeter_m": 11.1,
                    "measurement_kind": "direct_measurement",
                    "verification_status": "observed",  # INVALID for design_proposal!
                    "confidence": 1.0,  # INVALID for design_proposal!
                    "has_unresolved_conflict": True,
                    "architectural_conflicts": ["WALL_END_TERMINATES_ON_SLIDING_GLAZING"],
                    "source_handles": ["184C92"],
                }
            ],
            "openings": [],
            "walls": [],
            "fixtures": [],
            "layered_elements": [],
        }
        with tempfile.TemporaryDirectory() as td:
            tdp = Path(td)
            src_j = tdp / "bad_prov.json"
            xlsx = tdp / "bad_prov.xlsx"
            src_j.write_text(json.dumps(bad_payload, ensure_ascii=False), encoding="utf-8")
            sheets, _, _ = xlexp.build_takeoff_sheets(bad_payload, {"dwg_label": "SplitDraft"})
            xlexp.write_xlsx(str(xlsx), sheets)

            # Phong!D3 MUST NOT emit AI-invented "PHÒNG LÀM VIỆC" as observed existing_name!
            cells_p = xlexp._read_xlsx_sheet_cells(str(xlsx), "Phong")
            d3 = str(cells_p.get((3, "D"), ""))
            self.assertNotEqual(d3.strip().upper(), "PHÒNG LÀM VIỆC", f"Design proposal name leaked into Phong!D3 existing_name: {d3}")
            # Phong!J3 lock key MUST lock unresolved architectural conflict (BLK|CONFLICT|...)!
            j3 = str(cells_p.get((3, "J"), ""))
            self.assertTrue(j3.startswith("BLK|"), f"Space with unresolved architectural conflict MUST be locked BLK| in Phong!J3, got: {j3}")

            # Verify audit flags proposal-as-observed masquerading AND blocks approval in sync_resolved_model!
            prov_audit = srm.audit_proposal_vs_existing_provenance(bad_payload)
            self.assertFalse(prov_audit["pass"], f"Expected provenance audit FAIL on proposal-as-observed: {prov_audit}")
            self.assertTrue(any("PROPOSAL_AS_EXISTING_NAME" in x for x in prov_audit["issues"]))
            self.assertTrue(any("PROPOSAL_MARKED_OBSERVED" in x for x in prov_audit["issues"]))

            res_blk = srm.apply_resolutions(
                bad_payload,
                resolutions=[{"action": "approve", "category": "space", "target_display_id": "PLV-01", "actor": "KTS", "reason": "Try approve conflicted space"}],
            )
            self.assertEqual(len(res_blk["approved_model"]["spaces"]), 0, "Conflicted proposed space MUST NOT enter approved_model!")


if __name__ == "__main__":
    unittest.main(verbosity=2)
