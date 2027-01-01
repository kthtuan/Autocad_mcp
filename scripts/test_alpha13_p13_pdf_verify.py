"""P1.3 Deliberate Fault-Injection Verification Suite for `scripts/verify_plot_pdf.py`.

Proves the PDF + raster sheet verifier genuinely catches every required defect:
1. Clean valid A3 sheet (proper CTB, scale, margins, vector walls + schedule table, Vietnamese UTF-16BE text) -> PASS
2. Deliberate fault: BLANK_PAGE (empty PDF stream + white PNG) -> FAIL (BLANK_PAGE + MISSING_LINEWORK)
3. Deliberate fault: CLIPPED_TABLE_OR_MARGIN_OVERFLOW (table crosses right margin & titleblock zone) -> FAIL
4. Deliberate fault: MISSING_VIETNAMESE_TEXT (Vietnamese room/table titles stripped or replaced with '???') -> FAIL
5. Deliberate fault: WRONG_PAGE_COUNT + PAPER_SIZE_MISMATCH (2 pages A4 instead of 1 page A3) -> FAIL
6. Deliberate fault: MISSING_PLOT_STYLE_TABLE + UNIT_OR_SCALE_MISMATCH -> FAIL
"""
from __future__ import annotations

import json
import sys
import tempfile
import unittest
from pathlib import Path

from PIL import Image, ImageDraw

SCRIPT_DIR = Path(__file__).resolve().parent
sys.path.insert(0, str(SCRIPT_DIR))
import verify_plot_pdf as vp  # noqa: E402


def _build_minimal_pdf(
    path: Path,
    pages_spec: list[dict],
) -> None:
    """Create a real valid PDF 1.4 file with exact MediaBox, vector commands, and UTF-16BE text."""
    objects: list[bytes] = []

    def add_obj(body: bytes) -> int:
        objects.append(body)
        return len(objects)

    # Reserve 1 = Catalog, 2 = Pages, 3 = Font
    objects.append(b"")  # placeholder 1
    objects.append(b"")  # placeholder 2
    font_id = add_obj(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>")
    page_ids: list[int] = []

    for ps in pages_spec:
        w_pt = ps["w_mm"] / vp.PT_TO_MM
        h_pt = ps["h_mm"] / vp.PT_TO_MM
        ops: list[str] = []
        for x0, y0, x1, y1 in ps.get("lines_mm", []):
            ops.append(f"{x0/vp.PT_TO_MM:.2f} {y0/vp.PT_TO_MM:.2f} m {x1/vp.PT_TO_MM:.2f} {y1/vp.PT_TO_MM:.2f} l S")
        for rx, ry, rw, rh in ps.get("rects_mm", []):
            ops.append(f"{rx/vp.PT_TO_MM:.2f} {ry/vp.PT_TO_MM:.2f} {rw/vp.PT_TO_MM:.2f} {rh/vp.PT_TO_MM:.2f} re S")
        for tx, ty, text in ps.get("texts", []):
            hex_u16 = (b"\xfe\xff" + text.encode("utf-16-be")).hex().upper()
            ops.append(f"BT /F1 10 Tf {tx/vp.PT_TO_MM:.2f} {ty/vp.PT_TO_MM:.2f} Td <{hex_u16}> Tj ET")
        stream_bytes = ("\n".join(ops)).encode("ascii")
        content_id = add_obj(
            f"<< /Length {len(stream_bytes)} >>\nstream\n".encode("ascii")
            + stream_bytes
            + b"\nendstream"
        )
        page_id = add_obj(
            f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w_pt:.2f} {h_pt:.2f}] "
            f"/Resources << /Font << /F1 {font_id} 0 R >> >> /Contents {content_id} 0 R >>".encode("ascii")
        )
        page_ids.append(page_id)

    kids = " ".join(f"{pid} 0 R" for pid in page_ids)
    objects[0] = b"<< /Type /Catalog /Pages 2 0 R >>"
    objects[1] = f"<< /Type /Pages /Kids [{kids}] /Count {len(page_ids)} >>".encode("ascii")

    out = bytearray(b"%PDF-1.4\n")
    offsets = [0]
    for idx, body in enumerate(objects, start=1):
        offsets.append(len(out))
        out.extend(f"{idx} 0 obj\n".encode("ascii"))
        out.extend(body)
        out.extend(b"\nendobj\n")
    xref_pos = len(out)
    out.extend(f"xref\n0 {len(objects) + 1}\n0000000000 65535 f \n".encode("ascii"))
    for off in offsets[1:]:
        out.extend(f"{off:010d} 00000 n \n".encode("ascii"))
    out.extend(
        f"trailer\n<< /Size {len(objects) + 1} /Root 1 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n".encode("ascii")
    )
    path.write_bytes(bytes(out))


def _render_sheet_png(path: Path, blank: bool = False, clip_right: bool = False, collide_logo: bool = False) -> None:
    w, h = 840, 594  # A3 2px/mm
    img = Image.new("RGB", (w, h), (255, 255, 255))
    if not blank:
        draw = ImageDraw.Draw(img)
        # Inner sheet frame inside safe margins
        draw.rectangle([30, 30, w - 30, h - 30], outline=(20, 20, 20), width=2)
        # Architectural floor plan lines
        for x in range(60, 480, 40):
            draw.line([x, 80, x, 460], fill=(30, 30, 30), width=2)
        for y in range(80, 480, 40):
            draw.line([60, y, 480, y], fill=(30, 30, 30), width=2)
        # Schedule table box
        if clip_right:
            # Deliberately crosses right margin & edge!
            draw.rectangle([620, 80, w - 2, 260], outline=(0, 0, 0), width=3)
            for y in range(100, 260, 20):
                draw.line([620, y, w - 2, y], fill=(0, 0, 0), width=2)
        else:
            draw.rectangle([540, 80, 780, 260], outline=(0, 0, 0), width=2)
            for y in range(100, 260, 20):
                draw.line([540, y, 780, y], fill=(0, 0, 0), width=1)
        if collide_logo:
            # Deliberately draw heavy table grid directly over bottom-right logo exclusion box
            draw.rectangle([680, 460, 805, 555], fill=(40, 40, 40))
    img.save(path)


class TestAlpha13P13PdfVerify(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = Path(tempfile.mkdtemp(prefix="p13_pdf_test_"))
        self.good_cfg = {
            "plot_style_sheet": "monochrome.ctb",
            "plot_paper_units": "millimeters",
            "plot_scale_numerator": 1.0,
            "plot_scale_denominator": 100.0,
            "plot_rotation": "degrees_000",
            "paper_width_mm": 420.0,
            "paper_height_mm": 297.0,
        }
        self.logo_zone = [{"name": "titleblock_logo", "x0": 0.80, "y0": 0.77, "x1": 0.96, "y1": 0.94, "max_allowed_ink_ratio": 0.02}]

    def test_01_clean_valid_a3_sheet_passes(self) -> None:
        pdf = self.tmp / "clean_a3.pdf"
        png = self.tmp / "clean_a3.png"
        annot = self.tmp / "clean_a3_annotated.png"
        _build_minimal_pdf(
            pdf,
            [
                {
                    "w_mm": 420.0,
                    "h_mm": 297.0,
                    "lines_mm": [(20 + i * 15, 30, 20 + i * 15, 240) for i in range(12)],
                    "rects_mm": [(20, 20, 380, 257), (270, 80, 120, 140)],
                    "texts": [
                        (275, 210, "BẢNG THỐNG KÊ PHÒNG - TẦNG 1"),
                        (40, 120, "PHÒNG NGỦ 1 - 14.50 m²"),
                    ],
                }
            ],
        )
        _render_sheet_png(png, blank=False, clip_right=False, collide_logo=False)
        res = vp.verify_plot_deliverable(
            pdf_path=pdf,
            raster_png_path=png,
            plot_config=self.good_cfg,
            expected_paper_mm=(420.0, 297.0),
            expected_page_count=1,
            expected_vietnamese_terms=["BẢNG THỐNG KÊ PHÒNG", "PHÒNG NGỦ 1"],
            protected_zones_norm=self.logo_zone,
            annotate_output_path=annot,
        )
        self.assertEqual(res["verdict"], "PASS", json.dumps(res, ensure_ascii=False))
        self.assertTrue(annot.exists())

    def test_02_fault_blank_page_and_missing_linework_caught(self) -> None:
        pdf = self.tmp / "blank.pdf"
        png = self.tmp / "blank.png"
        annot = self.tmp / "blank_annotated.png"
        _build_minimal_pdf(pdf, [{"w_mm": 420.0, "h_mm": 297.0, "lines_mm": [], "rects_mm": [], "texts": []}])
        _render_sheet_png(png, blank=True)
        res = vp.verify_plot_deliverable(
            pdf_path=pdf,
            raster_png_path=png,
            plot_config=self.good_cfg,
            expected_paper_mm=(420.0, 297.0),
            annotate_output_path=annot,
        )
        codes = {d["code"] for d in res["defects"]}
        self.assertEqual(res["verdict"], "FAIL")
        self.assertIn("BLANK_PAGE", codes)
        self.assertIn("MISSING_LINEWORK", codes)
        self.assertTrue(annot.exists())

    def test_03_fault_clipped_table_and_logo_collision_caught(self) -> None:
        pdf = self.tmp / "clipped.pdf"
        png = self.tmp / "clipped.png"
        annot = self.tmp / "clipped_annotated.png"
        _build_minimal_pdf(
            pdf,
            [
                {
                    "w_mm": 420.0,
                    "h_mm": 297.0,
                    "lines_mm": [(20 + i * 15, 30, 20 + i * 15, 240) for i in range(12)],
                    # Table deliberately overflows right edge (310 + 115 = 425 > 420!)
                    "rects_mm": [(310, 80, 115, 140)],
                    "texts": [(315, 200, "BẢNG THỐNG KÊ CỬA")],
                }
            ],
        )
        _render_sheet_png(png, clip_right=True, collide_logo=True)
        res = vp.verify_plot_deliverable(
            pdf_path=pdf,
            raster_png_path=png,
            plot_config=self.good_cfg,
            expected_paper_mm=(420.0, 297.0),
            protected_zones_norm=self.logo_zone,
            annotate_output_path=annot,
        )
        codes = {d["code"] for d in res["defects"]}
        self.assertEqual(res["verdict"], "FAIL")
        self.assertIn("CLIPPED_TABLE_OR_MARGIN_OVERFLOW", codes)
        self.assertGreaterEqual(len(res["raster_inspection"]["zone_collisions"]), 1)
        self.assertTrue(annot.exists())

    def test_04_fault_missing_or_corrupted_vietnamese_text_caught(self) -> None:
        pdf = self.tmp / "broken_vn.pdf"
        png = self.tmp / "broken_vn.png"
        _build_minimal_pdf(
            pdf,
            [
                {
                    "w_mm": 420.0,
                    "h_mm": 297.0,
                    "lines_mm": [(20 + i * 15, 30, 20 + i * 15, 240) for i in range(12)],
                    "texts": [(40, 120, "PH???NG NG??? 1")],
                }
            ],
        )
        _render_sheet_png(png)
        res = vp.verify_plot_deliverable(
            pdf_path=pdf,
            raster_png_path=png,
            plot_config=self.good_cfg,
            expected_paper_mm=(420.0, 297.0),
            expected_vietnamese_terms=["PHÒNG NGỦ 1", "BẢNG THỐNG KÊ PHÒNG"],
        )
        codes = {d["code"] for d in res["defects"]}
        self.assertEqual(res["verdict"], "FAIL")
        self.assertIn("MISSING_VIETNAMESE_TEXT", codes)

    def test_05_fault_wrong_page_count_and_paper_size_and_bad_ctb_caught(self) -> None:
        pdf = self.tmp / "wrong_pages.pdf"
        _build_minimal_pdf(
            pdf,
            [
                {"w_mm": 210.0, "h_mm": 297.0, "lines_mm": [(20 + i * 10, 30, 20 + i * 10, 200) for i in range(12)]},
                {"w_mm": 210.0, "h_mm": 297.0, "lines_mm": [(20, 30, 180, 200)]},
            ],
        )
        bad_cfg = {
            "plot_style_sheet": "",
            "plot_paper_units": "pixels",
            "plot_scale_numerator": 0,
            "plot_scale_denominator": 0,
            "plot_rotation": "",
            "paper_width_mm": 210.0,
            "paper_height_mm": 297.0,
        }
        res = vp.verify_plot_deliverable(
            pdf_path=pdf,
            plot_config=bad_cfg,
            expected_paper_mm=(420.0, 297.0),
            expected_page_count=1,
        )
        codes = {d["code"] for d in res["defects"]}
        self.assertEqual(res["verdict"], "FAIL")
        self.assertIn("WRONG_PAGE_COUNT", codes)
        self.assertIn("PAPER_SIZE_MISMATCH", codes)
        self.assertIn("MISSING_PLOT_STYLE_TABLE", codes)
        self.assertIn("UNIT_OR_SCALE_MISMATCH", codes)


if __name__ == "__main__":
    unittest.main(verbosity=2)
