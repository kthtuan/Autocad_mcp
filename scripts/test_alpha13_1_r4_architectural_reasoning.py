#!/usr/bin/env python3
"""TDD Suite for alpha.13.1-r4 — 6 General Architectural Capabilities & Skill-vs-MCP Separation:
  1. User Intent (blocks unrequested design changes; separates read/audit vs secondary function vs room split)
  2. Design Intent (preserves existing glazing view, balcony/courtyard/void ventilation & quiet/active zoning)
  3. Functional Area (net usable area, wall+door-swing functional loss, minimum sub-room area/span)
  4. Environmental Analysis (natural daylight, ventilation & view per sub-space; glazing/balcony/courtyard/void)
  5. Furniture Planning (generalized ergonomic clearance, door-swing/entry exclusion, daylight/quiet ranking)
  6. Minimal Intervention (intervention ladder Level 0..4; prefers non-invasive furniture layout over walls)

ZERO hardcoded compass directions (East/West/North/South), handles, or SP-06 coordinates!
All checks verified invariant under translation, arbitrary rotation (37°, 90°, 180°), and X/Y mirror,
and verified on multiple distinct room layouts!
"""
from __future__ import annotations

import copy
import math
import sys
import unittest
from pathlib import Path

SCRIPTS_DIR = Path(__file__).resolve().parent
sys.path.insert(0, str(SCRIPTS_DIR))

import architectural_feasibility as af


def _t_pt(pt, *, dx=0.0, dy=0.0, rot_deg=0.0, mirror_x=False, mirror_y=False):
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


def _t_seg(seg, **kw):
    return [_t_pt(seg[0], **kw), _t_pt(seg[1], **kw)]


def _t_poly(poly, **kw):
    return [_t_pt(p, **kw) for p in poly]


def _rect(x0, y0, x1, y1):
    return [[x0, y0], [x1, y0], [x1, y1], [x0, y1]]


def _rect_edges(x0, y0, x1, y1):
    p = _rect(x0, y0, x1, y1)
    return [[p[i], p[(i + 1) % 4]] for i in range(4)]


def _transform_scenario(sc: dict, **kw) -> dict:
    out = copy.deepcopy(sc)
    out["room_polygon"] = _t_poly(out["room_polygon"], **kw)
    for w in out.get("host_solid_walls") or []:
        w["segment"] = _t_seg(w["segment"], **kw)
    for op in out.get("host_openings") or []:
        op["segment"] = _t_seg(op["segment"], **kw)
        if op.get("visible_segments"):
            op["visible_segments"] = [_t_seg(s, **kw) for s in op["visible_segments"]]
        if op.get("access_point"):
            op["access_point"] = _t_pt(op["access_point"], **kw)
        if op.get("swing_polygon"):
            op["swing_polygon"] = _t_poly(op["swing_polygon"], **kw)
    for ef in out.get("environmental_features") or []:
        if ef.get("polygon"):
            ef["polygon"] = _t_poly(ef["polygon"], **kw)
        if ef.get("segment"):
            ef["segment"] = _t_seg(ef["segment"], **kw)
        if ef.get("center"):
            ef["center"] = _t_pt(ef["center"], **kw)
    for fx in out.get("furniture") or []:
        fx["visible_polygons"] = [_t_poly(p, **kw) for p in fx.get("visible_polygons") or []]
        fx["visible_segments"] = [_t_seg(s, **kw) for s in fx.get("visible_segments") or []]
        if fx.get("access_point"):
            fx["access_point"] = _t_pt(fx["access_point"], **kw)
        if fx.get("center"):
            fx["center"] = _t_pt(fx["center"], **kw)
        if fx.get("front_clearance_polygon"):
            fx["front_clearance_polygon"] = _t_poly(fx["front_clearance_polygon"], **kw)
    p = out.get("proposal") or {}
    if p.get("wall_axis_segment"):
        p["wall_axis_segment"] = _t_seg(p["wall_axis_segment"], **kw)
    if p.get("door_opening_segment"):
        p["door_opening_segment"] = _t_seg(p["door_opening_segment"], **kw)
    if p.get("door_swing_target_point"):
        p["door_swing_target_point"] = _t_pt(p["door_swing_target_point"], **kw)
    if p.get("proposed_workspace_desk_polygon"):
        p["proposed_workspace_desk_polygon"] = _t_poly(p["proposed_workspace_desk_polygon"], **kw)
    return out


def _make_sp06_like_geometry_scenario(user_intent: str = "add_secondary_function_same_room") -> dict:
    """Generic 3800 x 4600 bedroom with glazing/balcony/void on one long side, swing entry opposite,
    wardrobe along entry side, bed centered-south, TV opposite bed. Local coords (0,0) — zero handles."""
    W, H = 3800.0, 4600.0
    return {
        "user_intent": user_intent,
        "boundary_verified": True,
        "room_polygon": _rect(0.0, 0.0, W, H),
        "existing_room_function": "bedroom",
        "existing_label": {"text": "phòng ngủ 1", "handle": "GEN_LBL"},
        "host_solid_walls": [
            {"id": "W_A", "segment": [[0.0, 0.0], [W, 0.0]], "thickness_mm": 200.0},
            {"id": "W_B", "segment": [[0.0, H], [W, H]], "thickness_mm": 200.0},
            {"id": "W_C1", "segment": [[0.0, 0.0], [0.0, 3000.0]], "thickness_mm": 100.0},
            {"id": "W_C2", "segment": [[0.0, 3900.0], [0.0, H]], "thickness_mm": 100.0},
            {"id": "W_D1", "segment": [[W, 0.0], [W, 550.0]], "thickness_mm": 100.0},
            {"id": "W_D2", "segment": [[W, 4050.0], [W, H]], "thickness_mm": 100.0},
        ],
        "host_openings": [
            {
                "id": "OP_ENTRY",
                "kind": "swing_door",
                "role": "room_entrance",
                "segment": [[0.0, 3000.0], [0.0, 3900.0]],
                "swing_polygon": _rect(0.0, 3000.0, 920.0, 3920.0),
                "access_point": [450.0, 3450.0],
            },
            {
                "id": "OP_GLAZING",
                "kind": "sliding_door",
                "role": "balcony_access",
                "provides_daylight": True,
                "provides_ventilation": True,
                "provides_view": True,
                "segment": [[W, 550.0], [W, 4050.0]],
                "visible_segments": [[[W, 550.0], [W, 4050.0]], [[W + 100.0, 550.0], [W + 100.0, 4050.0]]],
                "access_point": [W - 350.0, 2300.0],
            },
        ],
        "environmental_features": [
            {
                "id": "ENV_BALCONY",
                "kind": "balcony",
                "polygon": _rect(W + 100.0, 0.0, W + 2300.0, H),
                "center": [W + 1200.0, H * 0.5],
                "provides_daylight": True,
                "provides_ventilation": True,
                "provides_view": True,
            },
            {
                "id": "ENV_VOID",
                "kind": "void_atrium",
                "polygon": _rect(W + 1100.0, 1800.0, W + 2200.0, H - 100.0),
                "center": [W + 1650.0, 3150.0],
                "provides_daylight": True,
                "provides_ventilation": True,
                "provides_view": True,
                "serves_lower_floors_ventilation": True,
            },
        ],
        "furniture": [
            {
                "id": "FX_WARDROBE",
                "kind": "wardrobe",
                "movable": False,
                "visible_polygons": [_rect(0.0, 0.0, 600.0, 2850.0)],
                "visible_segments": _rect_edges(0.0, 0.0, 600.0, 2850.0),
                "front_clearance_polygon": _rect(600.0, 0.0, 1200.0, 2850.0),
                "center": [300.0, 1425.0],
                "access_point": [950.0, 1425.0],
            },
            {
                "id": "FX_BED",
                "kind": "bed",
                "movable": True,
                "visible_polygons": [_rect(1250.0, 0.0, 3750.0, 2030.0)],
                "visible_segments": _rect_edges(1250.0, 0.0, 3750.0, 2030.0),
                "center": [2500.0, 1015.0],
                "access_point": [950.0, 1600.0],
            },
            {
                "id": "FX_TV",
                "kind": "tv_unit",
                "movable": True,
                "visible_polygons": [_rect(1750.0, 4380.0, 2780.0, 4560.0)],
                "visible_segments": _rect_edges(1750.0, 4380.0, 2780.0, 4560.0),
                "center": [2265.0, 4470.0],
            },
        ],
        "proposal": {
            "wall_axis_segment": [[0.0, 2750.0], [W, 2750.0]],
            "wall_thickness_mm": 200.0,
            "door_opening_segment": [[1800.0, 2750.0], [2650.0, 2750.0]],
            "door_swing_target_point": [2225.0, 3450.0],
            "door_spec": {
                "rough_opening_width_mm": 850.0,
                "jamb_width_mm": 40.0,
                "frame_depth_mm": 200.0,
                "clear_width_mm": 770.0,
                "leaf_width_mm": 770.0,
                "swing_radius_mm": 770.0,
                "scaled_from_arc_radius_only": False,
            },
            "secondary_space_function": "workspace",
            "pass_through_privacy_confirmed": False,
        },
    }


def _make_clean_feasible_split_room(
    *,
    user_intent: str = "split_enclosed_rooms",
    width_mm: float = 4200.0,
    height_mm: float = 5400.0,
    split_y: float = 3600.0,
    window_in_north: bool = True,
    window_in_south: bool = True,
) -> dict:
    W, H = width_mm, height_mm
    openings = [
        {
            "id": "ENT_SOUTH",
            "kind": "swing_door",
            "role": "room_entrance",
            "segment": [[0.0, 300.0], [0.0, 1200.0]],
            "swing_polygon": _rect(0.0, 300.0, 900.0, 1200.0),
            "access_point": [550.0, 750.0],
        },
        {
            "id": "ENT_NORTH",
            "kind": "swing_door",
            "role": "room_entrance",
            "segment": [[0.0, H - 1300.0], [0.0, H - 400.0]],
            "swing_polygon": _rect(0.0, H - 1300.0, 900.0, H - 400.0),
            "access_point": [550.0, H - 850.0],
        },
    ]
    if window_in_south:
        openings.append({
            "id": "WIN_SOUTH",
            "kind": "window",
            "role": "daylight_ventilation",
            "provides_daylight": True,
            "provides_ventilation": True,
            "provides_view": True,
            "segment": [[1400.0, 0.0], [2800.0, 0.0]],
        })
    if window_in_north:
        openings.append({
            "id": "WIN_NORTH",
            "kind": "window",
            "role": "daylight_ventilation",
            "provides_daylight": True,
            "provides_ventilation": True,
            "provides_view": True,
            "segment": [[1600.0, H], [3000.0, H]],
        })
    return {
        "user_intent": user_intent,
        "boundary_verified": True,
        "room_polygon": _rect(0.0, 0.0, W, H),
        "existing_room_function": "bedroom",
        "existing_label": {"text": "PHONG NGU", "handle": "CTRL_LBL"},
        "host_solid_walls": [
            {"id": "W_S1", "segment": [[0.0, 0.0], [1400.0, 0.0]], "thickness_mm": 200.0},
            {"id": "W_S2", "segment": [[2800.0, 0.0], [W, 0.0]], "thickness_mm": 200.0},
            {"id": "W_N1", "segment": [[0.0, H], [1600.0, H]], "thickness_mm": 200.0},
            {"id": "W_N2", "segment": [[3000.0, H], [W, H]], "thickness_mm": 200.0},
            {"id": "W_E", "segment": [[W, 0.0], [W, H]], "thickness_mm": 200.0},
            {"id": "W_W1", "segment": [[0.0, 0.0], [0.0, 300.0]], "thickness_mm": 200.0},
            {"id": "W_W2", "segment": [[0.0, 1200.0], [0.0, H - 1300.0]], "thickness_mm": 200.0},
            {"id": "W_W3", "segment": [[0.0, H - 400.0], [0.0, H]], "thickness_mm": 200.0},
        ],
        "host_openings": openings,
        "environmental_features": [
            {"id": "EXT_SOUTH", "kind": "courtyard", "segment": [[0.0, -500.0], [W, -500.0]], "provides_daylight": True, "provides_ventilation": True, "provides_view": True},
        ],
        "furniture": [
            {"id": "BED_1", "kind": "bed", "movable": True, "visible_polygons": [_rect(2200.0, 1300.0, 4150.0, 2800.0)], "visible_segments": _rect_edges(2200.0, 1300.0, 4150.0, 2800.0), "center": [3175.0, 2050.0], "access_point": [1650.0, 2050.0]},
            {"id": "TV_1", "kind": "tv_unit", "movable": True, "visible_polygons": [_rect(40.0, 1550.0, 160.0, 2550.0)], "visible_segments": _rect_edges(40.0, 1550.0, 160.0, 2550.0), "center": [100.0, 2050.0]},
        ],
        "proposal": {
            "wall_axis_segment": [[0.0, split_y], [W, split_y]],
            "wall_thickness_mm": 200.0,
            "door_opening_segment": [[1100.0, split_y], [1950.0, split_y]],
            "door_swing_target_point": [1525.0, split_y + 600.0],
            "door_spec": {
                "rough_opening_width_mm": 850.0,
                "jamb_width_mm": 40.0,
                "frame_depth_mm": 200.0,
                "clear_width_mm": 770.0,
                "leaf_width_mm": 770.0,
                "swing_radius_mm": 770.0,
                "scaled_from_arc_radius_only": False,
            },
            "secondary_space_function": "workspace",
            "pass_through_privacy_confirmed": False,
        },
    }


def _make_synthetic_courtyard_control_fixture() -> dict:
    """SYNTHETIC control fixture (NOT a real DWG building!):
    4400 x 3900 mm; entrance door at South-East corner; courtyard window on West wall;
    bed against North wall; wardrobe on East wall; TV along South wall.
    Expected top non-invasive study desk zone (purely from geometry): South-West corner
    adjacent to West courtyard window & far from South-East entrance!"""
    W, H = 4400.0, 3900.0
    return {
        "data_source": "synthetic_control_fixture_not_real_building",
        "user_intent": "add_secondary_function_same_room",
        "room_polygon": _rect(0.0, 0.0, W, H),
        "existing_room_function": "bedroom",
        "host_solid_walls": [
            {"id": "S_WALL", "segment": [[0.0, 0.0], [3300.0, 0.0]], "thickness_mm": 200.0},
            {"id": "S_STUB", "segment": [[4200.0, 0.0], [W, 0.0]], "thickness_mm": 200.0},
            {"id": "N_WALL", "segment": [[0.0, H], [W, H]], "thickness_mm": 200.0},
            {"id": "E_WALL", "segment": [[W, 0.0], [W, H]], "thickness_mm": 200.0},
            {"id": "W_WALL_S", "segment": [[0.0, 0.0], [0.0, 700.0]], "thickness_mm": 200.0},
            {"id": "W_WALL_N", "segment": [[0.0, 2900.0], [0.0, H]], "thickness_mm": 200.0},
        ],
        "host_openings": [
            {
                "id": "SE_DOOR",
                "kind": "swing_door",
                "role": "room_entrance",
                "segment": [[3300.0, 0.0], [4200.0, 0.0]],
                "swing_polygon": _rect(3300.0, 0.0, 4200.0, 900.0),
                "access_point": [3750.0, 500.0],
            },
            {
                "id": "WEST_COURTYARD_WINDOW",
                "kind": "window",
                "role": "courtyard_view",
                "provides_daylight": True,
                "provides_ventilation": True,
                "provides_view": True,
                "segment": [[0.0, 700.0], [0.0, 2900.0]],
                "access_point": [400.0, 1800.0],
            },
        ],
        "environmental_features": [
            {
                "id": "WEST_COURTYARD",
                "kind": "courtyard",
                "polygon": _rect(-2500.0, 0.0, 0.0, H),
                "center": [-1250.0, H * 0.5],
                "provides_daylight": True,
                "provides_ventilation": True,
                "provides_view": True,
            }
        ],
        "furniture": [
            {"id": "ALT_BED", "kind": "bed", "movable": True, "visible_polygons": [_rect(1100.0, 1900.0, 2900.0, 3880.0)], "visible_segments": _rect_edges(1100.0, 1900.0, 2900.0, 3880.0), "center": [2000.0, 2890.0], "access_point": [2000.0, 1450.0]},
            {"id": "ALT_WARDROBE", "kind": "wardrobe", "movable": False, "visible_polygons": [_rect(3800.0, 1200.0, 4380.0, 3600.0)], "visible_segments": _rect_edges(3800.0, 1200.0, 4380.0, 3600.0), "front_clearance_polygon": _rect(3200.0, 1200.0, 3800.0, 3600.0), "center": [4090.0, 2400.0], "access_point": [3450.0, 2400.0]},
            {"id": "ALT_TV", "kind": "tv_unit", "movable": True, "visible_polygons": [_rect(1450.0, 20.0, 2550.0, 220.0)], "visible_segments": _rect_edges(1450.0, 20.0, 2550.0, 220.0), "center": [2000.0, 120.0]},
        ],
    }


class TestAlpha131R4GeneralArchitecturalReasoning(unittest.TestCase):
    def test_r4_01_user_intent_blocks_unrequested_design_and_enforces_minimal_intervention(self):
        # Even on a geometrically feasible split room, read_audit_only & fix_cad_error MUST block design changes!
        for intent in ("read_audit_only", "fix_cad_error"):
            sc = _make_clean_feasible_split_room(user_intent=intent)
            res = af.evaluate_partition_feasibility(sc)
            self.assertFalse(res["feasible"], f"Intent {intent} must block partition write")
            self.assertFalse(res["allow_write"])
            codes = {r["code"] for r in res["rejection_reasons"]}
            self.assertIn("USER_INTENT_FORBIDS_DESIGN_CHANGE", codes)

        # When user only asks to add a secondary function in the same room (e.g. study corner),
        # and a valid non-invasive furniture zone exists -> Minimal Intervention MUST block invasive wall!
        sc_sec = _make_clean_feasible_split_room(user_intent="add_secondary_function_same_room")
        res_sec = af.evaluate_partition_feasibility(sc_sec)
        self.assertFalse(res_sec["feasible"])
        codes_sec = {r["code"] for r in res_sec["rejection_reasons"]}
        self.assertIn("MINIMAL_INTERVENTION_PREFERS_NON_INVASIVE_LAYOUT", codes_sec)
        self.assertEqual(res_sec["minimal_intervention_audit"]["recommended_level"], 1)

    def test_r4_02_functional_area_loss_and_minimum_subspace_dimensions(self):
        # Tiny 3400 x 3600 room split at Y=2550 -> study sub-space is only 950 mm deep (3.23 m2 < 5.0 m2) -> REJECT!
        sc_small = _make_clean_feasible_split_room(
            user_intent="split_enclosed_rooms", width_mm=3400.0, height_mm=3600.0, split_y=2550.0
        )
        res = af.evaluate_partition_feasibility(sc_small)
        self.assertFalse(res["feasible"])
        fa = res["functional_area_audit"]
        self.assertGreater(fa["total_functional_loss_m2"], 0.6)
        self.assertGreater(fa["functional_loss_ratio_pct"], 8.0)
        codes = {r["code"] for r in res["rejection_reasons"]}
        self.assertIn("SUBSPACE_BELOW_MIN_FUNCTIONAL_DIMENSIONS", codes)

    def test_r4_03_environmental_analysis_and_design_intent_glazing_balcony_void(self):
        # 1. Clean room where North sub-space loses its window (window_in_north=False while South has window)
        #    -> enclosed workspace has ZERO natural daylight/ventilation -> REJECT!
        sc_dark = _make_clean_feasible_split_room(
            user_intent="split_enclosed_rooms", window_in_north=False, window_in_south=True
        )
        res_dark = af.evaluate_partition_feasibility(sc_dark)
        self.assertFalse(res_dark["feasible"])
        codes_dark = {r["code"] for r in res_dark["rejection_reasons"]}
        self.assertIn("SUBSPACE_LACKS_NATURAL_LIGHT_OR_VENTILATION", codes_dark)

        # 2. Both sub-rooms retain windows -> environmental check PASS!
        sc_lit = _make_clean_feasible_split_room(
            user_intent="split_enclosed_rooms", window_in_north=True, window_in_south=True
        )
        res_lit = af.evaluate_partition_feasibility(sc_lit)
        self.assertTrue(res_lit["environmental_and_design_intent_audit"]["pass"], f"Expected lit split pass: {res_lit['environmental_and_design_intent_audit']}")
        self.assertTrue(res_lit["feasible"], f"Expected clean dual-lit split feasible: {res_lit['rejection_reasons']}")

        # 3. SP-06-like geometry with glazing wall + balcony + void atrium -> partition degrades glazing view & design intent!
        sc_sp06 = _make_sp06_like_geometry_scenario(user_intent="split_enclosed_rooms")
        res_sp06 = af.evaluate_partition_feasibility(sc_sp06)
        self.assertFalse(res_sp06["feasible"])
        codes_sp06 = {r["code"] for r in res_sp06["rejection_reasons"]}
        self.assertIn("DESIGN_INTENT_VIEW_AND_DAYLIGHT_DEGRADED", codes_sp06)
        self.assertTrue(res_sp06["environmental_and_design_intent_audit"]["void_serves_lower_floors_detected"])

    def test_r4_04_furniture_planning_general_scoring_prefers_quiet_daylight_over_door_zone(self):
        # On SP-06-like geometry (ZERO compass/handle hardcoding):
        #   - A 1000 x 550 mm desk at [2800..3800] places its chair zone inside the 250 mm operable glazing strip
        #     by 0.1825 m2 and MUST be rejected by r5's chair-vs-glazing check!
        #   - A compact 750 x 550 mm desk clears BOTH TV (2780) and the 250 mm glazing strip (3550),
        #     and MUST rank the quiet glazing-adjacent corner (X > 2600, Y > 3800) above the entry door zone!
        sc = _make_sp06_like_geometry_scenario(user_intent="add_secondary_function_same_room")
        plan_1000 = af.evaluate_non_invasive_furniture_zones(sc, target_size_mm=(1000.0, 550.0), chair_clearance_mm=750.0)
        self.assertFalse(plan_1000["feasible_non_invasive_exists"])
        self.assertEqual(plan_1000["rejected_by_reason_counts"].get("CHAIR_ZONE_OVERLAPS_OPERABLE_GLAZING_STRIP"), 1)
        self.assertAlmostEqual(plan_1000["rejected_chair_glazing_overlap_candidates"][0]["chair_glazing_overlap_m2"], 0.1825, places=4)

        plan = af.evaluate_non_invasive_furniture_zones(sc, target_size_mm=(750.0, 550.0), chair_clearance_mm=750.0)
        self.assertTrue(plan["feasible_non_invasive_exists"], f"Expected valid compact desk zone clearing glazing strip: {plan}")
        best = plan["best_candidate"]
        bx, by = best["desk_center"]
        # Best desk MUST be on the quiet glazing side (X > 2600, Y > 3800), NOT near the entrance door (X < 1500)!
        self.assertGreater(bx, 2600.0, f"Best desk should be adjacent to glazing/daylight, not entry door! Got: {best}")
        self.assertGreater(by, 3800.0, f"Best desk should align along TV/north wall quiet corner! Got: {best}")
        self.assertEqual(best["occupied_solid_wall_area_m2"], 0.0)
        self.assertEqual(best["chair_glazing_overlap_mm2"], 0.0)
        # Verify candidates overlapping/adjacent to entrance door swing are explicitly penalized or rejected!
        self.assertTrue(len(plan["rejected_or_penalized_door_zone_candidates"]) >= 1)

    def test_r4_05_synthetic_courtyard_control_fixture_different_orientation(self):
        # SYNTHETIC control fixture (NOT a real building): entrance SE, courtyard window West, bed North, TV South.
        # Pure geometry MUST automatically select South-West corner (X < 1400, Y < 900) next to West courtyard!
        sc_alt = _make_synthetic_courtyard_control_fixture()
        self.assertEqual(sc_alt["data_source"], "synthetic_control_fixture_not_real_building")
        plan = af.evaluate_non_invasive_furniture_zones(sc_alt, target_size_mm=(1100.0, 550.0), chair_clearance_mm=750.0)
        self.assertTrue(plan["feasible_non_invasive_exists"], f"Expected valid courtyard desk zone: {plan}")
        best = plan["best_candidate"]
        bx, by = best["desk_center"]
        self.assertLess(bx, 1500.0, f"In synthetic courtyard layout, best desk must sit near WEST courtyard window, got: {best}")
        self.assertLess(by, 1000.0, f"In synthetic courtyard layout, best desk must align on SOUTH TV wall away from SE door, got: {best}")

    def test_r4_06_full_transform_invariance_across_all_6_capabilities(self):
        transforms = [
            {"dx": 50000.0, "dy": -30000.0, "rot_deg": 0.0, "mirror_x": False, "mirror_y": False},
            {"dx": 10000.0, "dy": 5000.0, "rot_deg": 90.0, "mirror_x": False, "mirror_y": False},
            {"dx": -7500.0, "dy": 18000.0, "rot_deg": 37.0, "mirror_x": False, "mirror_y": False},
            {"dx": 0.0, "dy": 0.0, "rot_deg": 180.0, "mirror_x": False, "mirror_y": False},
            {"dx": 2000.0, "dy": -4000.0, "rot_deg": 0.0, "mirror_x": True, "mirror_y": False},
            {"dx": -1500.0, "dy": 3200.0, "rot_deg": 27.0, "mirror_x": False, "mirror_y": True},
        ]
        # 1. Partition feasibility invariance (including environmental + functional area + user intent)
        base_part = _make_sp06_like_geometry_scenario(user_intent="split_enclosed_rooms")
        ref_part = af.evaluate_partition_feasibility(base_part)
        ref_codes = sorted({r["code"] for r in ref_part["rejection_reasons"]})
        ref_loss = ref_part["functional_area_audit"]["combined_wall_and_restriction_union_m2"]

        # 2. Non-invasive furniture planning invariance (for compact 750 x 550 desk clearing glazing strip!)
        ref_furn = af.evaluate_non_invasive_furniture_zones(base_part, target_size_mm=(750.0, 550.0), chair_clearance_mm=750.0)
        self.assertTrue(ref_furn["feasible_non_invasive_exists"])
        ref_center = ref_furn["best_candidate"]["desk_center"]
        ref_score = ref_furn["best_candidate"]["total_score"]

        for tf in transforms:
            t_sc = _transform_scenario(base_part, **tf)
            t_part = af.evaluate_partition_feasibility(t_sc)
            t_codes = sorted({r["code"] for r in t_part["rejection_reasons"]})
            self.assertEqual(t_part["feasible"], ref_part["feasible"], f"Feasible drift on tf={tf}")
            self.assertEqual(t_codes, ref_codes, f"Rejection codes drift on tf={tf}: {t_codes} != {ref_codes}")
            self.assertAlmostEqual(
                t_part["functional_area_audit"]["combined_wall_and_restriction_union_m2"], ref_loss, places=2,
                msg=f"Functional area union drifted under tf={tf}",
            )

            t_furn = af.evaluate_non_invasive_furniture_zones(t_sc, target_size_mm=(750.0, 550.0), chair_clearance_mm=750.0)
            self.assertTrue(t_furn["feasible_non_invasive_exists"], f"Furniture zone lost under tf={tf}")
            exp_center = _t_pt(ref_center, **tf)
            got_center = t_furn["best_candidate"]["desk_center"]
            err = math.hypot(got_center[0] - exp_center[0], got_center[1] - exp_center[1])
            self.assertLessEqual(err, 60.0, f"Best desk center drifted by {err:.1f} mm under tf={tf}: got={got_center} exp={exp_center}")
            self.assertAlmostEqual(t_furn["best_candidate"]["total_score"], ref_score, delta=0.05, msg=f"Score drifted under tf={tf}")

    def test_r4_07_mcp_vs_skill_responsibility_boundary_contract(self):
        sc = _make_clean_feasible_split_room(user_intent="split_enclosed_rooms")
        res = af.evaluate_partition_feasibility(sc)
        rb = res["responsibility_boundary"]
        self.assertEqual(rb["layer"], "mcp_geometry_measurement_and_verification")
        self.assertIn("geometry_measurement", rb["mcp_owns"])
        self.assertIn("architectural_reasoning_and_option_selection", rb["skill_owns"])
        for k in (
            "user_intent_audit",
            "functional_area_audit",
            "environmental_and_design_intent_audit",
            "minimal_intervention_audit",
            "responsibility_boundary",
        ):
            self.assertIn(k, res, f"Missing audit section: {k}")


if __name__ == "__main__":
    unittest.main(verbosity=2)
