#!/usr/bin/env python3
"""Unit tests for `scripts/export_drawing_register_excel.py` (3 presets + REV + template scanner + traceability split)."""
from __future__ import annotations

import sys
import tempfile
import unittest
import xml.etree.ElementTree as ET
import zipfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import export_drawing_register_excel as exporter  # noqa: E402

NS = {"m": "http://schemas.openxmlformats.org/spreadsheetml/2006/main"}


def read_sheet_texts(xlsx_path: Path, sheet_idx_1based: int) -> list[list[str]]:
    with zipfile.ZipFile(xlsx_path, "r") as zf:
        ws = ET.fromstring(zf.read(f"xl/worksheets/sheet{sheet_idx_1based}.xml"))
        out = []
        for row in ws.findall(".//m:sheetData/m:row", NS):
            vals = []
            for c in row.findall("m:c", NS):
                t = c.attrib.get("t", "")
                if t == "inlineStr":
                    vals.append("".join(x.text or "" for x in c.findall(".//m:t", NS)))
                else:
                    v = c.find("m:v", NS)
                    vals.append(v.text if v is not None and v.text is not None else "")
            out.append(vals)
        return out


def read_sheet_formulas(xlsx_path: Path, sheet_idx_1based: int) -> list[str]:
    with zipfile.ZipFile(xlsx_path, "r") as zf:
        ws = ET.fromstring(zf.read(f"xl/worksheets/sheet{sheet_idx_1based}.xml"))
        return [f.text or "" for f in ws.findall(".//m:f", NS)]


def sample_payload() -> dict:
    return {
        "project_code": "PRJ",
        "phase_code": "TKKT",
        "discipline_code": "A",
        "drawing_groups": [
            {
                "group_code": "F00",
                "group_title": "GHI CHÚ CHUNG",
                "category_code": "CHUNG",
                "sheets": [
                    {"sheet_number": "1", "title": "TỜ BÌA", "paper_size": "A3", "scale": "NTS"},
                    {"sheet_number": "2", "title": "DANH MỤC BẢN VẼ", "paper_size": "A3", "scale": "NTS", "rev": "01"},
                ],
            },
            {
                "group_code": "F01",
                "group_title": "MẶT BẰNG KIẾN TRÚC",
                "category_code": "MB",
                "sheets": [
                    {"sheet_number": "1001", "title": "MẶT BẰNG TẦNG 1", "paper_size": "A3", "scale": "1/100"},
                    {"sheet_number": "1002", "title": "MẶT BẰNG TẦNG 2", "paper_size": "A3", "scale": "1/100"},
                ],
            },
            {
                "group_code": "F99",
                "group_title": "LƯU TRỮ / GẠCH CHÉO / CHỜ KTS XÁC NHẬN",
                "category_code": "HOLD",
                "sheets": [
                    {"sheet_number": "9001", "title": "[GẠCH CHÉO X] BẢN CŨ", "paper_size": "A3", "scale": "1/50", "status": "SUPERSEDED_HOLD"},
                ],
            },
        ],
        "floors": [
            {
                "floor_label": "Tầng 1",
                "sheet_ref": "A-1001",
                "spaces": [
                    {"space_id": "SP-01", "existing_name": "Phòng khách", "area_m2": 24.5, "perimeter_m": 20.0, "space_boundary_kind": "physical_room"},
                    {"space_id": "SP-02", "existing_name": "Thông tầng", "area_m2": 2.0, "perimeter_m": 6.0, "space_boundary_kind": "vertical_void_shaft"},
                ],
                "openings": [
                    {"opening_id": "OP-01", "project_mark": "D1", "opening_kind": "double_swing_door", "width_mm": 1600, "door_metrics": {"opening_width_mm": 1600, "clear_width_mm": 1500}, "door_assembly": {"leaf_count": 2}},
                    {"opening_id": "OP-02", "opening_kind": "window", "width_mm": 1200, "door_metrics": {"opening_width_mm": 1200}},
                ],
            }
        ],
        "traceability": [
            {"category": "TỌA ĐỘ TỜ", "code": "A-1001", "source_ref": "HANDLE_ABC123", "coordinates_or_metric": "X:0..27455, Y:-30000..-10587", "status": "VERIFIED", "note": "SHA256_TEST_ONLY"},
        ],
    }


class DrawingRegisterExcelTests(unittest.TestCase):
    def test_all_three_presets_headers_rev_formulas_and_traceability_isolation(self) -> None:
        expected_cols = {
            "full_bim": 10,
            "compact_5": 6,
            "minimal_4": 5,
        }
        with tempfile.TemporaryDirectory() as td:
            for preset, exp_len in expected_cols.items():
                out = Path(td) / f"register_{preset}.xlsx"
                res = exporter.export_register_workbook(sample_payload(), out, preset=preset, rev="00")
                self.assertEqual(res["preset"], preset)
                self.assertTrue(out.exists())

                rows = read_sheet_texts(out, 1)
                header_row = rows[2]  # Row 3 (0-based idx 2)
                self.assertEqual(len(header_row), exp_len, f"preset={preset} headers={header_row}")
                self.assertEqual(header_row[0], "STT")
                self.assertEqual(header_row[-1], "REV")

                # Verify per-row REV override ("01") and default ("00")
                data_rows = [r for r in rows if r and r[0].isdigit()]
                self.assertEqual(len(data_rows), 5)
                self.assertEqual(data_rows[0][-1], "00")
                self.assertEqual(data_rows[1][-1], "01")

                # Verify F00, F01, F99 section rows exist
                first_col = [r[0] for r in rows if r]
                self.assertIn("F00", first_col)
                self.assertIn("F01", first_col)
                self.assertIn("F99", first_col)

                # Verify live formulas across Sheets 1, 2, 3
                f1 = read_sheet_formulas(out, 1)
                f2 = read_sheet_formulas(out, 2)
                f3 = read_sheet_formulas(out, 3)
                self.assertTrue(any(f.startswith("COUNT(") for f in f1))
                self.assertTrue(any(f.startswith("SUM(") for f in f2))
                self.assertTrue(any("SUMIF(" in f for f in f2))
                self.assertTrue(any("COUNTIF(" in f for f in f3))

                # Verify technical traceability (HANDLE_ABC123 / SHA256_TEST_ONLY) NEVER leaks into Sheet 1
                flat_s1 = " ".join(" ".join(r) for r in rows)
                self.assertNotIn("HANDLE_ABC123", flat_s1)
                self.assertNotIn("SHA256_TEST_ONLY", flat_s1)

                # Verify traceability IS preserved in Sheet 4 (`PHU LUC TRUY VET`)
                flat_s4 = " ".join(" ".join(r) for r in read_sheet_texts(out, 4))
                self.assertIn("HANDLE_ABC123", flat_s4)
                self.assertIn("SHA256_TEST_ONLY", flat_s4)

    def test_discover_project_template_finds_existing_register_and_headers(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            proj = Path(td) / "CAD"
            proj.mkdir()
            tpl_path = Path(td) / "20260906_PRJ-A-DanhMucBanVe-Rev00.xlsx"
            exporter.export_register_workbook(sample_payload(), tpl_path, preset="compact_5", rev="00")

            found = exporter.discover_project_template(proj, search_parent=True)
            self.assertIsNotNone(found)
            assert found is not None
            self.assertEqual(found["file_name"], tpl_path.name)
            self.assertIn("DANH MUC BAN VE", found["sheets"])
            self.assertIn("STT", found["detected_headers"])
            self.assertIn("REV", found["detected_headers"])


if __name__ == "__main__":
    unittest.main()
