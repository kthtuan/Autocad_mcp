#!/usr/bin/env python3
"""Alpha.13.1 Group C Python Regression Guard Test (TDD: written BEFORE fixing regression status logic).

Reproduces Group C findings from Review_MCP_AutoCAD_alpha13_2026-12-31.md:
  - Missing snapshot -> MUST report 'BLOCKED' (NOT 'NO_STATIC_SNAPSHOT' or 'PASS').
  - Zero eligible fixtures or openings -> MUST report 'NOT_RUN' (NEVER hardcoded 'PASS').
  - Unexplained orphan openings (e.g., 21/21, 50/50, 7/7) -> MUST report 'FAIL' (NEVER hardcoded 'PASS').
  - Valid snapshot with spaces + polygons + fixtures + explained/0 orphans -> reports 'PASS'.
"""
from __future__ import annotations

import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))

import semantic_integrity as sem


class TestAlpha131GroupCRegressionGuard(unittest.TestCase):
    def test_c1_semantic_regression_evaluator_rejects_empty_and_orphan_snapshots(self):
        self.assertTrue(
            hasattr(sem, "evaluate_semantic_regression_snapshot"),
            "semantic_integrity.py must expose evaluate_semantic_regression_snapshot()",
        )

        # 1) Missing snapshot -> BLOCKED
        r_missing = sem.evaluate_semantic_regression_snapshot("CORPUS_B", None)
        self.assertEqual(r_missing["status"], "BLOCKED")

        # 2) Zero fixtures / zero polygons (like old alpha.10 Mode 4 summary) -> NOT_RUN or FAIL (NEVER PASS!)
        r_zero_fx = sem.evaluate_semantic_regression_snapshot(
            "CORPUS_C_SUMMARY_ONLY",
            {"spaces": [{"space_id": "SP-1"}], "openings": [{"opening_id": "OP-1"}], "fixtures": []},
        )
        self.assertIn(r_zero_fx["status"], ("NOT_RUN", "FAIL"))
        self.assertNotEqual(r_zero_fx["status"], "PASS")

        # 3) Polygons present + fixtures present, but unexplained orphan openings -> FAIL!
        r_orphan = sem.evaluate_semantic_regression_snapshot(
            "CORPUS_ORPHAN_BUG",
            {
                "spaces": [
                    {
                        "space_id": "SP-1",
                        "proposed_function": "phong_ngu",
                        "boundary_polygon": [[0, 0], [4000, 0], [4000, 3000], [0, 3000]],
                    }
                ],
                "openings": [
                    {"opening_id": "OP-FAR", "center": {"x": 50000.0, "y": 50000.0, "z": 0.0}, "width_mm": 900.0}
                ],
                "fixtures": [
                    {"fixture_id": "FX-1", "category": "bed", "position": {"x": 2000.0, "y": 1500.0, "z": 0.0}}
                ],
            },
        )
        self.assertEqual(r_orphan["status"], "FAIL", f"Unexplained orphan opening MUST FAIL: {r_orphan}")

        # 4) Clean valid snapshot -> PASS!
        r_good = sem.evaluate_semantic_regression_snapshot(
            "CORPUS_VALID",
            {
                "spaces": [
                    {
                        "space_id": "SP-1",
                        "proposed_function": "phong_ngu",
                        "boundary_polygon": [[0, 0], [4000, 0], [4000, 3000], [0, 3000]],
                    }
                ],
                "openings": [
                    {"opening_id": "OP-1", "center": {"x": 4000.0, "y": 1500.0, "z": 0.0}, "width_mm": 900.0}
                ],
                "fixtures": [
                    {"fixture_id": "FX-1", "category": "bed", "position": {"x": 2000.0, "y": 1500.0, "z": 0.0}}
                ],
            },
        )
        self.assertEqual(r_good["status"], "PASS", f"Valid snapshot should PASS: {r_good}")


if __name__ == "__main__":
    unittest.main(verbosity=2)
