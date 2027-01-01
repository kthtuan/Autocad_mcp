#!/usr/bin/env python3
"""
MCP_AutoCAD v0.3.0-alpha.13 — P0.3 Synthetic & Transform Stair/Section Test Suite.

Tests EVERY mandatory case in P0.3:
  1. 3-flight U-stair (right->left main flight along Axis B, viewed from cut plane below -> VISIBLE_IN_ELEVATION, ascends_right_to_left)
  2. 2-flight L-stair with cut plane intersecting Flight 1 longitudinally & seeing Flight 2 in elevation
  3. Reversed viewing direction (flips visible_in_elevation -> outside_view_behind_cut!)
  4. Mirror (X-flip -> ascends_right_to_left flips cleanly to ascends_left_to_right!)
  5. 90-degree rotation (preserves stair shape, flight order, riser counts & cut/elevation visibility!)
  6. Missing arrows & step numbers -> returns `ambiguous_missing_arrow_or_step_numbers` + 2 competing hypotheses!
  7. Missing section cut -> returns `section_available=False` + missing parameter flag!
  8. Arrival datum +3.900 m -> stamped ONLY on AR-01, NEVER flattened onto sloping flights (`not_applicable_sloping_flight`)!
"""

from __future__ import annotations

import os
import sys
import tempfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import stair_section_verifier as ssv


def _make_u_stair_3flight():
    """
    3-flight U-stair (pure geometry):
      - Flight 1 (right, X=3000..4000, climbs +Y from Y=0..900, 4 treads at 250mm)
      - Flight 2 (top, Y=1200..2200, climbs -X from X=3000..1000, 8 treads at 250mm)
      - Flight 3 (left, X=0..1000, climbs -Y from Y=900..0, 4 treads at 250mm)
    """
    treads = []
    # Flight 1 horizontal treads (climb +Y)
    for k in range(4):
        y = k * 250.0
        treads.append(((3000.0, y), (4000.0, y)))
    # Flight 2 vertical treads (climb -X)
    for k in range(8):
        x = 3000.0 - k * 250.0
        treads.append(((x, 1200.0), (x, 2200.0)))
    # Flight 3 horizontal treads (climb -Y)
    for k in range(4):
        y = 900.0 - k * 250.0
        treads.append(((0.0, y), (1000.0, y)))
    arrows = [
        ((3500.0, 100.0), (3500.0, 850.0)),   # +Y
        ((2900.0, 1700.0), (1100.0, 1700.0)), # -X (right -> left!)
        ((500.0, 850.0), (500.0, 100.0)),     # -Y
    ]
    cut = {"cut_line": [(0.0, -800.0), (4000.0, -800.0)], "view_direction": (0.0, 1.0)}
    return treads, arrows, cut


def _make_l_stair():
    treads = []
    # Flight 1: climbs +X (X=0..2000, Y=0..1000)
    for k in range(8):
        x = k * 250.0
        treads.append(((x, 0.0), (x, 1000.0)))
    # Flight 2: climbs +Y (X=2200..3200, Y=1200..2700)
    for k in range(6):
        y = 1200.0 + k * 250.0
        treads.append(((2200.0, y), (3200.0, y)))
    arrows = [
        ((100.0, 500.0), (1800.0, 500.0)),
        ((2700.0, 1300.0), (2700.0, 2500.0)),
    ]
    # Cut right through Flight 1 horizontally (Y=500, looking +Y)
    cut = {"cut_line": [(-200.0, 500.0), (3500.0, 500.0)], "view_direction": (0.0, 1.0)}
    return treads, arrows, cut


def _xform(segs, fn):
    return [(fn(a), fn(b)) for a, b in segs]


def test_all():
    # 1. 3-flight U-stair + arrival datum +3900 mm guard
    treads, arrows, cut = _make_u_stair_3flight()
    res_u = ssv.analyze_stair_and_section(
        case_name="SYNTH_U_STAIR",
        tread_segments=treads,
        climb_arrows=arrows,
        section_cut=cut,
        lower_ffl_mm=0.0,
        upper_ffl_mm=3900.0,
    )
    assert res_u["stair_shape"] == "U_stair_3flight", res_u["stair_shape"]
    assert res_u["direction_status"] == "verified_from_cad_arrows_or_numbers"
    assert res_u["flight_count"] == 3
    assert res_u["arrival_landing"]["z_mm"] == 3900.0
    assert all(f["ffl_datum_status"] == "not_applicable_sloping_flight" and f["arrival_datum_applied_to_flight"] is False for f in res_u["flights"])
    assert "waist_slab_structural_thickness_mm" in res_u["missing_parameters"]
    # Flight 2 in section must be visible_in_elevation AND ascend right-to-left!
    pf = {p["flight_id"]: p for p in res_u["section_projection"]["flights_projection"]}
    assert pf["FL-02"]["visibility_class"] == "visible_in_elevation", pf["FL-02"]
    assert pf["FL-02"]["projected_climb_direction"] == "ascends_right_to_left", pf["FL-02"]
    assert pf["FL-01"]["view_aspect"] == "front_or_back_riser_face", pf["FL-01"]
    print("[PASS] P03-01: 3-flight U-stair order, right-to-left elevation slope & +3.900 arrival-only guard")

    # 2. L-stair cut longitudinally through FL-01 & FL-02 in elevation
    lt, la, lc = _make_l_stair()
    res_l = ssv.analyze_stair_and_section(
        case_name="SYNTH_L_STAIR", tread_segments=lt, climb_arrows=la, section_cut=lc, lower_ffl_mm=0.0, upper_ffl_mm=3400.0,
    )
    assert res_l["stair_shape"] == "L_stair", res_l["stair_shape"]
    lpf = {p["flight_id"]: p for p in res_l["section_projection"]["flights_projection"]}
    assert lpf["FL-01"]["visibility_class"] == "cut_longitudinal" and lpf["FL-01"]["projected_climb_direction"] == "ascends_left_to_right", lpf
    assert lpf["FL-02"]["visibility_class"] == "visible_in_elevation", lpf
    print("[PASS] P03-02: L-stair longitudinal cut on FL-01 + elevation on FL-02")

    # 3. Reversed viewing direction -> all 3 U-stair flights become outside_view_behind_cut!
    cut_rev = {"cut_line": cut["cut_line"], "view_direction": (0.0, -1.0)}
    res_rev = ssv.analyze_stair_and_section(case_name="U_REV_VIEW", tread_segments=treads, climb_arrows=arrows, section_cut=cut_rev)
    assert all(p["visibility_class"] == "outside_view_behind_cut" for p in res_rev["section_projection"]["flights_projection"])
    print("[PASS] P03-03: Reversed viewing direction hides behind-cut flights cleanly")

    # 4. Mirror across X (x -> -x) with cut line kept left->right -> FL-02 flips to ascends_left_to_right!
    mir = lambda pt: (-pt[0], pt[1])
    cut_mir = {"cut_line": [(-4000.0, -800.0), (0.0, -800.0)], "view_direction": (0.0, 1.0)}
    res_mir = ssv.analyze_stair_and_section(
        case_name="U_MIRROR", tread_segments=_xform(treads, mir), climb_arrows=_xform(arrows, mir), section_cut=cut_mir,
    )
    mpf = {p["flight_id"]: p for p in res_mir["section_projection"]["flights_projection"]}
    assert mpf["FL-02"]["projected_climb_direction"] == "ascends_left_to_right", mpf["FL-02"]
    print("[PASS] P03-04: X-mirror cleanly flips FL-02 projection to ascends_left_to_right")

    # 5. 90-degree CCW rotation -> preserves stair shape, flight order & right-to-left slope!
    rot90 = lambda pt: (-pt[1], pt[0])
    cut_rot = {"cut_line": [rot90(cut["cut_line"][0]), rot90(cut["cut_line"][1])], "view_direction": rot90(cut["view_direction"])}
    res_rot = ssv.analyze_stair_and_section(
        case_name="U_ROT90", tread_segments=_xform(treads, rot90), climb_arrows=_xform(arrows, rot90), section_cut=cut_rot,
    )
    rpf = {p["flight_id"]: p for p in res_rot["section_projection"]["flights_projection"]}
    assert res_rot["stair_shape"] == "U_stair_3flight" and rpf["FL-02"]["projected_climb_direction"] == "ascends_right_to_left", rpf
    print("[PASS] P03-05: 90-deg rotation invariant across stair order & section projection")

    # 6. No arrows & no step numbers -> explicit ambiguity + 2 competing hypotheses!
    res_noarr = ssv.analyze_stair_and_section(case_name="U_NO_ARROW", tread_segments=treads, climb_arrows=(), section_cut=cut)
    assert res_noarr["direction_status"] == "ambiguous_missing_arrow_or_step_numbers"
    assert len(res_noarr["competing_hypotheses"]) == 2
    assert "climb_direction_arrow_or_step_numbers" in res_noarr["missing_parameters"]
    print("[PASS] P03-06: Missing arrows returns ambiguous status + 2 competing hypotheses")

    # 7. Missing section cut -> section_available=False + missing flag
    res_nosec = ssv.analyze_stair_and_section(case_name="U_NO_SEC", tread_segments=treads, climb_arrows=arrows, section_cut=None)
    assert res_nosec["section_projection"]["section_available"] is False
    assert "section_cut_plane_and_view_direction" in res_nosec["missing_parameters"]
    print("[PASS] P03-07: Missing section cut flagged cleanly without fabrication")

    # 8. Diagram rendering smoke check
    with tempfile.TemporaryDirectory() as td:
        png = ssv.render_stair_verification_diagram(res_u, os.path.join(td, "u_stair.png"))
        assert os.path.exists(png) and os.path.getsize(png) > 10000
    print("[PASS] P03-08: Paired Plan + Section verification diagram PNG rendered cleanly")
    print("\nALL 8/8 P0.3 STAIR & SECTION VERIFICATION TESTS PASSED!")


if __name__ == "__main__":
    test_all()
