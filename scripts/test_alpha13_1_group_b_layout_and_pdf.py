#!/usr/bin/env python3
"""Alpha.13.1 Group B Reproduction & Verification Suite (TDD: written BEFORE fixing Group B).

Reproduces every Group B finding from Review_MCP_AutoCAD_alpha13_2026-12-31.md:
  B1. Label bbox intersecting door swing arc sector MUST be flagged as COLLISION (catching 'THẢO' over D1_Plan).
  B2. Wall masonry net area (0.63 m²) + door threshold area (0.17 m²) = gross strip (0.80 m²);
      reporting hardcoded 0.80 m² as net masonry without threshold separation MUST fail audit!
  B3. Logo collision test MUST assert INSIDE_ZONE + non-empty colliding_handles containing target logo handle
      (rejecting 'OUTSIDE_ZONE' with 0 collisions as a false-positive logo collision test!).
  B4. verify_plot_deliverable with require_pdf=True MUST reject PNG-only calls lacking a real PDF/CTB/paper check.
"""
from __future__ import annotations

import math
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))

from PIL import Image, ImageDraw
import verify_plot_pdf as vpdf


class TestAlpha131GroupBLayoutAndPdf(unittest.TestCase):
    def test_b1_label_intersecting_door_swing_arc_must_fail(self):
        # Reproduces exact alpha.13 P1.3 geometry: door hinge at (3500, 1000), swing arc r=720 into Room B (+X,+Y)
        # Label box placed at [4000..5600] x [1650..2400] overlaps the door swing arc (3500+720=4220, 1000+720=1720)!
        self.assertTrue(
            hasattr(vpdf, "audit_label_vs_door_swing_collisions"),
            "verify_plot_pdf must provide audit_label_vs_door_swing_collisions()",
        )
        labels = [
            {"id": "LBL-B", "text": "PHÒNG LÀM VIỆC 9.60 m² (DỰ THẢO)", "bbox": [3950.0, 1520.0, 5600.0, 2300.0]},
        ]
        door_swings = [
            {"id": "DOOR-01", "center": [3500.0, 1000.0], "radius": 720.0, "start_deg": 0.0, "end_deg": 90.0},
        ]
        res = vpdf.audit_label_vs_door_swing_collisions(labels, door_swings, clearance_mm=50.0)
        self.assertFalse(res["pass"], f"Label intersecting door swing arc MUST fail: {res}")
        self.assertEqual(len(res["collisions"]), 1)

        # Clean label shifted clearly outside swing sector (y >= 2100) MUST pass!
        labels_clean = [
            {"id": "LBL-B", "text": "PHÒNG LÀM VIỆC 9.60 m² (DỰ THẢO)", "bbox": [4100.0, 2300.0, 5700.0, 3100.0]},
        ]
        res_ok = vpdf.audit_label_vs_door_swing_collisions(labels_clean, door_swings, clearance_mm=50.0)
        self.assertTrue(res_ok["pass"], f"Clean label outside swing arc should PASS: {res_ok}")

    def test_b2_wall_net_vs_threshold_area_reconciliation(self):
        self.assertTrue(
            hasattr(vpdf, "audit_room_split_area_balance"),
            "verify_plot_pdf must provide audit_room_split_area_balance()",
        )
        # Reproduces alpha.13 defect: wall masonry segments measure 0.20 + 0.43 = 0.63 m², door threshold 0.17 m²,
        # yet table claimed 0.80 m² as net wall without separating threshold!
        bad = vpdf.audit_room_split_area_balance(
            gross_parent_room_m2=24.00,
            child_room_areas_m2=[13.60, 9.60],
            measured_wall_segment_areas_m2=[0.20, 0.43],
            measured_door_threshold_area_m2=0.17,
            table_reported_wall_net_m2=0.80,
            table_reported_threshold_m2=None,
        )
        self.assertFalse(bad["pass"], f"Hardcoded 0.80 m² net wall ignoring 0.17 m² threshold MUST fail: {bad}")

        good = vpdf.audit_room_split_area_balance(
            gross_parent_room_m2=24.00,
            child_room_areas_m2=[13.60, 9.60],
            measured_wall_segment_areas_m2=[0.20, 0.43],
            measured_door_threshold_area_m2=0.17,
            table_reported_wall_net_m2=0.63,
            table_reported_threshold_m2=0.17,
        )
        self.assertTrue(good["pass"], f"Exact 13.60 + 9.60 + 0.63 + 0.17 = 24.00 m² must PASS: {good}")

    def test_b3_logo_collision_check_rejects_outside_zone_vacuous_pass(self):
        self.assertTrue(
            hasattr(vpdf, "verify_logo_collision_test_evidence"),
            "verify_plot_pdf must provide verify_logo_collision_test_evidence()",
        )
        # Reproduces alpha.13 vacuous Check 1: OUTSIDE_ZONE with empty requested_collisions!
        vacuous = vpdf.verify_logo_collision_test_evidence(
            requested_valid=False,
            requested_status="OUTSIDE_ZONE",
            requested_collisions=[],
            expected_logo_handle="A512",
            clean_zone_proposed_position={"x": 165000.0, "y": 35000.0},
        )
        self.assertFalse(vacuous["pass"], "OUTSIDE_ZONE with 0 collisions MUST NOT pass as logo collision proof!")

        real_hit = vpdf.verify_logo_collision_test_evidence(
            requested_valid=False,
            requested_status="COLLISION",
            requested_collisions=[{"handle": "A512:104", "layer": "KHUNG TEN"}],
            expected_logo_handle="A512",
            clean_zone_proposed_position={"x": 165000.0, "y": 35000.0},
        )
        self.assertTrue(real_hit["pass"], f"Real inside-zone collision on A512 + clean shift must PASS: {real_hit}")

    def test_b4_require_pdf_rejects_png_only_bypass(self):
        with tempfile.TemporaryDirectory() as td:
            png = Path(td) / "only.png"
            im = Image.new("RGB", (1200, 800), (255, 255, 255))
            d = ImageDraw.Draw(im)
            d.rectangle([100, 100, 1100, 700], outline=(0, 0, 0), width=4)
            im.save(png)
            # Passing require_pdf=True with pdf_path=None MUST FAIL (no PNG-only bypass!)
            res = vpdf.verify_plot_deliverable(
                pdf_path=None,
                raster_png_path=png,
                require_pdf=True,
                require_plot_style_sheet=True,
            )
            self.assertEqual(res["verdict"], "FAIL", f"require_pdf=True without real PDF MUST FAIL: {res}")


if __name__ == "__main__":
    unittest.main(verbosity=2)
