#!/usr/bin/env python3
"""
Zero-dependency OOXML Excel (.xlsx with live formulas) + JSON + CSV + AutoCAD Table exporter
for MCP_AutoCAD v0.3.0-alpha.1 architectural recognition & quantity takeoff reports.

Produces 6 standardized sheets:
  1. Phong             - Rooms/spaces with boundary type, area, perimeter, model confidence vs confirmation status
  2. Cua               - Doors & windows with dimensions, source block/attributes, linked rooms, instance paths
  3. VatDung           - Furniture & fixtures (anonymous blocks, named blocks, exploded polylines) with room links
  4. Tuong_HoanThien   - Walls, columns & finishes with live Excel formulas; missing parameters intentionally left blank
  5. Can_XacNhan       - Explicit register of missing params, open boundaries, uncertain functions, partial coverage
  6. Nguon_QuyTac      - Source DWG/commit/scope, coverage, measurement rules & explicit assumptions

Usage:
  python scripts/export_takeoff_excel.py --input recognition_report.json --out-dir out/ --prefix source1_pass_a
"""

import argparse
import csv
import datetime
import json
import os
import sys
import zipfile
from xml.sax.saxutils import escape


def col_letter(idx_1based: int) -> str:
    res = ""
    n = idx_1based
    while n > 0:
        n, rem = divmod(n - 1, 26)
        res = chr(65 + rem) + res
    return res


def xml_str(val) -> str:
    if val is None:
        return ""
    return escape(str(val))


class Cell:
    """Represents a typed Excel cell (string, number, blank, or live formula with cached result)."""
    __slots__ = ("kind", "value", "formula", "style")

    def __init__(self, kind: str, value=None, formula: str = None, style: int = 0):
        self.kind = kind      # "s" | "n" | "b" | "f"
        self.value = value
        self.formula = formula
        self.style = style

    @staticmethod
    def text(val, style: int = 0):
        if val is None or val == "":
            return Cell("b", None, None, style)
        return Cell("s", str(val), None, style)

    @staticmethod
    def num(val, style: int = 3):
        if val is None:
            return Cell("b", None, None, style)
        return Cell("n", float(val), None, style)

    @staticmethod
    def integer(val, style: int = 4):
        if val is None:
            return Cell("b", None, None, style)
        return Cell("n", int(val), None, style)

    @staticmethod
    def blank(style: int = 0):
        return Cell("b", None, None, style)

    @staticmethod
    def formula_num(formula: str, cached_val, style: int = 3):
        return Cell("f", cached_val, formula, style)

    @staticmethod
    def formula_text(formula: str, cached_val: str, style: int = 0):
        return Cell("f", cached_val, formula, style)


# Style IDs in styles.xml:
# 0 = Normal text (left, wrap)
# 1 = Header row (bold white on navy #1F4E78, centered)
# 2 = Title banner (bold 12pt navy #1F4E78 on light ice #D9E1F2)
# 3 = Number 2-decimal (0.00, right)
# 4 = Integer (#,##0, right)
# 5 = Summary / Total label (bold on #EDF2F8)
# 6 = Summary / Total 2-decimal (bold 0.00 on #EDF2F8)
# 7 = Summary / Total integer (bold #,##0 on #EDF2F8)
# 8 = Warning / Needs Confirmation highlight (soft amber #FFF2CC)
# 9 = Confirmed highlight (soft green #E2EFDA)
# 10 = Missing / Blank cell (light grey dashed/italic #F2F2F2)


STYLES_XML = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <numFmts count="2">
    <numFmt numFmtId="164" formatCode="0.00"/>
    <numFmt numFmtId="165" formatCode="#,##0"/>
  </numFmts>
  <fonts count="4">
    <font><sz val="10"/><name val="Calibri"/><color rgb="FF1F1F1F"/></font>
    <font><b/><sz val="10"/><name val="Calibri"/><color rgb="FFFFFFFF"/></font>
    <font><b/><sz val="12"/><name val="Calibri"/><color rgb="FF1F4E78"/></font>
    <font><b/><sz val="10"/><name val="Calibri"/><color rgb="FF1F1F1F"/></font>
  </fonts>
  <fills count="7">
    <fill><patternFill patternType="none"/></fill>
    <fill><patternFill patternType="gray125"/></fill>
    <fill><patternFill patternType="solid"><fgColor rgb="FF1F4E78"/><bgColor indexed="64"/></patternFill></fill>
    <fill><patternFill patternType="solid"><fgColor rgb="FFD9E1F2"/><bgColor indexed="64"/></patternFill></fill>
    <fill><patternFill patternType="solid"><fgColor rgb="FFEDF2F8"/><bgColor indexed="64"/></patternFill></fill>
    <fill><patternFill patternType="solid"><fgColor rgb="FFFFF2CC"/><bgColor indexed="64"/></patternFill></fill>
    <fill><patternFill patternType="solid"><fgColor rgb="FFE2EFDA"/><bgColor indexed="64"/></patternFill></fill>
  </fills>
  <borders count="2">
    <border><left/><right/><top/><bottom/><diagonal/></border>
    <border>
      <left style="thin"><color rgb="FFD0D7DE"/></left>
      <right style="thin"><color rgb="FFD0D7DE"/></right>
      <top style="thin"><color rgb="FFD0D7DE"/></top>
      <bottom style="thin"><color rgb="FFD0D7DE"/></bottom>
      <diagonal/>
    </border>
  </borders>
  <cellStyleXfs count="1">
    <xf numFmtId="0" fontId="0" fillId="0" borderId="0"/>
  </cellStyleXfs>
  <cellXfs count="11">
    <xf numFmtId="0" fontId="0" fillId="0" borderId="1" applyFont="1" applyBorder="1" applyAlignment="1"><alignment vertical="center" wrapText="1"/></xf>
    <xf numFmtId="0" fontId="1" fillId="2" borderId="1" applyFont="1" applyFill="1" applyBorder="1" applyAlignment="1"><alignment horizontal="center" vertical="center" wrapText="1"/></xf>
    <xf numFmtId="0" fontId="2" fillId="3" borderId="1" applyFont="1" applyFill="1" applyBorder="1" applyAlignment="1"><alignment horizontal="left" vertical="center"/></xf>
    <xf numFmtId="164" fontId="0" fillId="0" borderId="1" applyNumberFormat="1" applyFont="1" applyBorder="1" applyAlignment="1"><alignment horizontal="right" vertical="center"/></xf>
    <xf numFmtId="165" fontId="0" fillId="0" borderId="1" applyNumberFormat="1" applyFont="1" applyBorder="1" applyAlignment="1"><alignment horizontal="right" vertical="center"/></xf>
    <xf numFmtId="0" fontId="3" fillId="4" borderId="1" applyFont="1" applyFill="1" applyBorder="1" applyAlignment="1"><alignment horizontal="left" vertical="center" wrapText="1"/></xf>
    <xf numFmtId="164" fontId="3" fillId="4" borderId="1" applyNumberFormat="1" applyFont="1" applyFill="1" applyBorder="1" applyAlignment="1"><alignment horizontal="right" vertical="center"/></xf>
    <xf numFmtId="165" fontId="3" fillId="4" borderId="1" applyNumberFormat="1" applyFont="1" applyFill="1" applyBorder="1" applyAlignment="1"><alignment horizontal="right" vertical="center"/></xf>
    <xf numFmtId="0" fontId="0" fillId="5" borderId="1" applyFont="1" applyFill="1" applyBorder="1" applyAlignment="1"><alignment vertical="center" wrapText="1"/></xf>
    <xf numFmtId="0" fontId="0" fillId="6" borderId="1" applyFont="1" applyFill="1" applyBorder="1" applyAlignment="1"><alignment vertical="center" wrapText="1"/></xf>
    <xf numFmtId="0" fontId="0" fillId="5" borderId="1" applyFont="1" applyFill="1" applyBorder="1" applyAlignment="1"><alignment horizontal="center" vertical="center"/></xf>
  </cellXfs>
</styleSheet>
"""


def build_sheet_xml(rows: list, col_widths: list, freeze_row: int = 2) -> str:
    parts = [
        '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>',
        '<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">',
        '<sheetViews><sheetView workbookViewId="0">',
    ]
    if freeze_row > 0:
        parts.append(
            f'<pane ySplit="{freeze_row}" topLeftCell="A{freeze_row + 1}" activePane="bottomLeft" state="frozen"/>'
        )
    parts.append("</sheetView></sheetViews>")
    parts.append("<cols>")
    for idx, w in enumerate(col_widths, start=1):
        parts.append(f'<col min="{idx}" max="{idx}" width="{w}" customWidth="1"/>')
    parts.append("</cols>")
    parts.append("<sheetData>")

    for r_idx, row in enumerate(rows, start=1):
        height_attr = ' ht="24" customHeight="1"' if r_idx == 1 else (' ht="22" customHeight="1"' if r_idx == 2 else "")
        parts.append(f'<row r="{r_idx}"{height_attr}>')
        for c_idx, cell in enumerate(row, start=1):
            ref = f"{col_letter(c_idx)}{r_idx}"
            s = cell.style
            if cell.kind == "b":
                parts.append(f'<c r="{ref}" s="{s}"/>')
            elif cell.kind == "s":
                parts.append(f'<c r="{ref}" t="inlineStr" s="{s}"><is><t>{xml_str(cell.value)}</t></is></c>')
            elif cell.kind == "n":
                parts.append(f'<c r="{ref}" s="{s}"><v>{cell.value}</v></c>')
            elif cell.kind == "f":
                if isinstance(cell.value, (int, float)):
                    parts.append(f'<c r="{ref}" s="{s}"><f>{xml_str(cell.formula)}</f><v>{cell.value}</v></c>')
                elif cell.value is None or cell.value == "":
                    parts.append(f'<c r="{ref}" t="str" s="{s}"><f>{xml_str(cell.formula)}</f><v/></c>')
                else:
                    parts.append(f'<c r="{ref}" t="str" s="{s}"><f>{xml_str(cell.formula)}</f><v>{xml_str(cell.value)}</v></c>')
        parts.append("</row>")

    parts.append("</sheetData>")
    parts.append("</worksheet>")
    return "".join(parts)


def write_xlsx(path: str, sheets: list):
    """sheets = list of (sheet_name, rows_of_Cell, col_widths, freeze_row)"""
    os.makedirs(os.path.dirname(os.path.abspath(path)), exist_ok=True)
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as zf:
        ct_overrides = [
            '<Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>',
            '<Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>',
        ]
        wb_sheets = []
        wb_rels = [
            '<Relationship Id="rIdStyles" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>'
        ]
        for idx, (name, rows, widths, freeze_row) in enumerate(sheets, start=1):
            ct_overrides.append(
                f'<Override PartName="/xl/worksheets/sheet{idx}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>'
            )
            wb_sheets.append(f'<sheet name="{xml_str(name)}" sheetId="{idx}" r:id="rId{idx}"/>')
            wb_rels.append(
                f'<Relationship Id="rId{idx}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet{idx}.xml"/>'
            )
            zf.writestr(f"xl/worksheets/sheet{idx}.xml", build_sheet_xml(rows, widths, freeze_row))

        content_types = (
            '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
            '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
            '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
            '<Default Extension="xml" ContentType="application/xml"/>'
            + "".join(ct_overrides)
            + "</Types>"
        )
        root_rels = (
            '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
            '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
            '<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>'
            "</Relationships>"
        )
        workbook = (
            '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
            '<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" '
            'xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">'
            "<sheets>"
            + "".join(wb_sheets)
            + "</sheets><calcPr fullCalcOnLoad=\"1\"/></workbook>"
        )
        workbook_rels = (
            '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
            '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
            + "".join(wb_rels)
            + "</Relationships>"
        )
        zf.writestr("[Content_Types].xml", content_types)
        zf.writestr("_rels/.rels", root_rels)
        zf.writestr("xl/workbook.xml", workbook)
        zf.writestr("xl/_rels/workbook.xml.rels", workbook_rels)
        zf.writestr("xl/styles.xml", STYLES_XML)


def boundary_kind_vi(bk: str) -> str:
    return {
        "wall_enclosed": "Ranh kín (tường + cửa)",
        "enclosed_walls_and_doors": "Ranh kín (tường + cửa)",
        "open_plan_bay_subdivision": "Không gian mở (chia lưới trục cột - giả định)",
        "exterior_yard_boundary": "Ranh sân / ngoài trời",
    }.get(bk, bk)


def opening_kind_vi(ok: str) -> str:
    return {
        "single_swing_door": "Cửa đi mở quay 1 cánh",
        "double_swing_door": "Cửa đi mở quay 2 cánh",
        "sliding_or_folding_door": "Cửa đi lùa / xếp trượt",
        "window": "Cửa sổ",
        "unclassified_opening": "Ô mở chưa xác định",
    }.get(ok, ok)


def fixture_kind_vi(fk: str) -> str:
    return {
        "sofa_set": "Bộ Sofa",
        "dining_set": "Bộ bàn ăn",
        "tv_unit": "Tivi / Kệ Tivi",
        "wardrobe_or_cabinet": "Tủ / Kệ / Tủ giày",
        "kitchen_counter": "Tủ bếp / Bàn bếp",
        "cooktop": "Bếp nấu",
        "kitchen_sink": "Chậu rửa bếp",
        "refrigerator": "Tủ lạnh",
        "toilet": "Bàn cầu (WC)",
        "lavabo": "Lavabo (Rửa mặt)",
        "sanitary_set": "Bộ thiết bị WC (Bàn cầu + Lavabo)",
        "shower_or_bathtub": "Vách tắm / Bồn tắm",
        "bed": "Giường ngủ",
        "desk_or_study": "Bàn làm việc",
        "washing_machine": "Máy giặt",
        "staircase": "Cầu thang bộ",
        "elevator": "Thang máy",
        "greenery_or_court": "Cây xanh / Tiểu cảnh",
        "unclassified_fixture": "Vật dụng chưa phân loại",
    }.get(fk, fk)


def format_path(prov: dict) -> str:
    if not prov:
        return ""
    p = prov.get("block_instance_path") or []
    if p:
        return " -> ".join(p)
    return prov.get("handle", "")


def build_takeoff_sheets(payload: dict, meta: dict):
    """Build the 6 required sheets from a RecognizeArchitecturalPlanResult or RecognitionReport JSON."""
    report = payload.get("report", payload)
    dwg_name = meta.get("dwg_label") or report.get("source_drawing_name") or payload.get("source_drawing_name") or "N/A"
    floor_label = report.get("floor_label") or meta.get("floor_label") or "Chưa gắn nhãn tầng"
    option_label = report.get("option_label") or meta.get("option_label") or "Mặc định"
    blind = report.get("blind_stats") or report.get("blind_filter") or {}
    blind_active = bool(blind.get("blind_mode_active", False))

    spaces = report.get("spaces") or []
    openings = report.get("openings") or []
    fixtures = report.get("fixtures") or []
    walls = report.get("walls") or []
    columns = report.get("columns") or []
    needs_conf = report.get("needs_confirmation") or []

    # Map space_id -> display label for cross-sheet joins
    space_name_map = {sp["space_id"]: f'{sp["space_id"]} ({sp["proposed_function"]})' for sp in spaces}

    # -------------------------------------------------------------------------
    # Sheet 1: Phong (Explicit confirmation gating — separate confirmed vs unconfirmed vs assumed!)
    # -------------------------------------------------------------------------
    phong_headers = [
        "Tầng", "Phương án", "Mã phòng", "Tên hiện có (DWG)", "Công năng đề xuất",
        "Loại ranh & cách đo", "Diện tích đo (m²)", "Chu vi đo (m)",
        "Tin cậy mô hình", "Trạng thái xác nhận", "DT đủ điều kiện (m²)",
        "Bằng chứng nhận diện", "Điểm chưa rõ", "Handles nguồn", "File DWG nguồn"
    ]
    phong_rows = [
        [Cell.text(f"BẢNG THỐNG KÊ PHÒNG / KHÔNG GIAN — {floor_label} ({option_label}) {'[LƯỢT B - KHÔNG TÊN PHÒNG]' if blind_active else '[LƯỢT A - ĐẦY ĐỦ]'}", 2)]
        + [Cell.blank(2) for _ in range(len(phong_headers) - 1)],
        [Cell.text(h, 1) for h in phong_headers],
    ]
    phong_csv = [phong_headers]
    phong_data_start = 3
    total_area_sum = 0.0
    total_perim_sum = 0.0

    for idx_sp, sp in enumerate(spaces):
        r_no = phong_data_start + idx_sp
        bk = sp.get("boundary_kind", "")
        code = sp.get("proposed_function_code", "")
        # Never pre-mark auto-detected boundaries as confirmed! Architect changes to "Đã xác nhận" to unlock eligible area.
        if code == "chua_xac_dinh":
            status = "Chưa xác định"
            st_style = 8
        elif bk == "open_plan_bay_subdivision":
            status = "Ranh mở giả định"
            st_style = 8
        else:
            status = "Chờ xác nhận"
            st_style = 8

        area = round(float(sp.get("area_m2", 0.0)), 2)
        perim = round(float(sp.get("perimeter_m", 0.0)), 2)
        conf = round(float(sp.get("confidence", 0.0)), 2)
        total_area_sum += area
        total_perim_sum += perim

        elig_formula = f'IF(AND(J{r_no}="Đã xác nhận",ISNUMBER(G{r_no})),G{r_no},"")'

        row_cells = [
            Cell.text(floor_label, 0),
            Cell.text(option_label, 0),
            Cell.text(sp.get("space_id", ""), 0),
            Cell.text(sp.get("existing_name") or "", 0),
            Cell.text(sp.get("proposed_function", ""), 0),
            Cell.text(boundary_kind_vi(bk), 0),
            Cell.num(area, 3),
            Cell.num(perim, 3),
            Cell.num(conf, 3),
            Cell.text(status, st_style),
            Cell.formula_text(elig_formula, "", 10),
            Cell.text("; ".join(sp.get("evidence") or []), 0),
            Cell.text("; ".join(sp.get("uncertainties") or []), 0),
            Cell.text(", ".join(sp.get("source_handles") or []), 0),
            Cell.text(dwg_name, 0),
        ]
        phong_rows.append(row_cells)
        phong_csv.append([
            floor_label, option_label, sp.get("space_id", ""), sp.get("existing_name") or "",
            sp.get("proposed_function", ""), boundary_kind_vi(bk), f"{area:.2f}", f"{perim:.2f}",
            f"{conf:.2f}", status, "", "; ".join(sp.get("evidence") or []),
            "; ".join(sp.get("uncertainties") or []), ", ".join(sp.get("source_handles") or []), dwg_name
        ])

    phong_data_end = max(phong_data_start, phong_data_start + len(spaces) - 1)
    if spaces:
        phong_rows.append([
            Cell.text("TỔNG DIỆN TÍCH ĐỦ ĐIỀU KIỆN (ĐÃ XÁC NHẬN) — m²", 9), Cell.blank(9), Cell.blank(9), Cell.blank(9),
            Cell.blank(9), Cell.text("Chỉ tính dòng có Trạng thái = 'Đã xác nhận'", 9),
            Cell.blank(9), Cell.blank(9), Cell.blank(9), Cell.text("m²", 9),
            Cell.formula_num(f"SUM(K{phong_data_start}:K{phong_data_end})", 0.0, 6),
            Cell.blank(9), Cell.blank(9), Cell.blank(9), Cell.blank(9),
        ])
        phong_rows.append([
            Cell.text("TỔNG DIỆN TÍCH CHỜ XÁC NHẬN (RANH KÍN CHƯA DUYỆT) — m²", 8), Cell.blank(8), Cell.blank(8), Cell.blank(8),
            Cell.blank(8), Cell.text("Tách riêng khỏi tổng đủ điều kiện", 8),
            Cell.formula_num(f'SUMIF(J{phong_data_start}:J{phong_data_end},"Chờ xác nhận",G{phong_data_start}:G{phong_data_end})', round(sum(float(s.get("area_m2",0)) for s in spaces if s.get("boundary_kind")!="open_plan_bay_subdivision" and s.get("proposed_function_code")!="chua_xac_dinh"), 2), 6),
            Cell.blank(8), Cell.blank(8), Cell.text("m²", 8), Cell.blank(8),
            Cell.blank(8), Cell.blank(8), Cell.blank(8), Cell.blank(8),
        ])
        phong_rows.append([
            Cell.text("TỔNG DIỆN TÍCH RANH MỞ GIẢ ĐỊNH / CHƯA XÁC ĐỊNH — m²", 8), Cell.blank(8), Cell.blank(8), Cell.blank(8),
            Cell.blank(8), Cell.text("Tách riêng hoàn toàn khỏi khối lượng đủ điều kiện", 8),
            Cell.formula_num(f'SUMIF(J{phong_data_start}:J{phong_data_end},"Ranh mở giả định",G{phong_data_start}:G{phong_data_end})+SUMIF(J{phong_data_start}:J{phong_data_end},"Chưa xác định",G{phong_data_start}:G{phong_data_end})', round(sum(float(s.get("area_m2",0)) for s in spaces if s.get("boundary_kind")=="open_plan_bay_subdivision" or s.get("proposed_function_code")=="chua_xac_dinh"), 2), 6),
            Cell.blank(8), Cell.blank(8), Cell.text("m²", 8), Cell.blank(8),
            Cell.blank(8), Cell.blank(8), Cell.blank(8), Cell.blank(8),
        ])
        phong_rows.append([
            Cell.text("TỔNG THAM KHẢO TOÀN BỘ VÙNG ĐO ĐƯỢC (KHÔNG DÙNG LÀM KL NGHIỆM THU)", 5), Cell.blank(5), Cell.blank(5), Cell.blank(5),
            Cell.blank(5), Cell.text("Đơn vị tách riêng: DT (m²) | Chu vi (m)", 5),
            Cell.formula_num(f"SUM(G{phong_data_start}:G{phong_data_end})", round(total_area_sum, 2), 6),
            Cell.formula_num(f"SUM(H{phong_data_start}:H{phong_data_end})", round(total_perim_sum, 2), 6),
            Cell.blank(5), Cell.blank(5), Cell.blank(5), Cell.blank(5), Cell.blank(5), Cell.blank(5), Cell.blank(5),
        ])

    # -------------------------------------------------------------------------
    # Sheet 2: Cua (Strict height blanking + eligible opening area formula gated by confirmation!)
    # -------------------------------------------------------------------------
    cua_headers = [
        "Tầng", "Phương án", "Mã cửa", "Loại cửa", "Số lượng (bộ)",
        "Rộng hình học thực (mm)", "Cao cửa (mm - trống 2D)", "Bề dày / Khung (mm)",
        "Block / Attributes nguồn", "Phòng liên quan", "Tin cậy mô hình",
        "Trạng thái xác nhận", "DT ô cửa đủ điều kiện (m²)", "Handle nguồn", "Đường dẫn Block/Xref", "File DWG nguồn"
    ]
    cua_rows = [
        [Cell.text(f"BẢNG THỐNG KÊ CỬA ĐI & CỬA SỔ — {floor_label} ({option_label}) — KÍCH THƯỚC THEO HÌNH HỌC THỰC (OBB)", 2)]
        + [Cell.blank(2) for _ in range(len(cua_headers) - 1)],
        [Cell.text(h, 1) for h in cua_headers],
    ]
    cua_csv = [cua_headers]
    cua_start = 3
    for idx_op, op in enumerate(openings):
        r_no = cua_start + idx_op
        prov = op.get("provenance") or {}
        attrs = op.get("attributes") or {}
        attr_str = ", ".join(f"{k}={v}" for k, v in attrs.items())
        blk_src = prov.get("block_name") or "(Hình học rời)"
        if attr_str:
            blk_src = f"{blk_src} [{attr_str}]"
        linked = ", ".join(space_name_map.get(sid, sid) for sid in (op.get("adjacent_space_ids") or []))
        w_mm = round(float(op.get("width_mm", 0.0)), 1)
        h_mm = op.get("height_mm")
        d_mm = round(float(op.get("depth_mm", 0.0)), 1)
        conf = round(float(op.get("confidence", 0.0)), 2)
        status = "Chờ xác nhận (thiếu chiều cao 2D)" if h_mm is None else "Chờ xác nhận"
        area_formula = f'IF(AND(L{r_no}="Đã xác nhận",ISNUMBER(E{r_no}),ISNUMBER(F{r_no}),ISNUMBER(G{r_no})),E{r_no}*F{r_no}*G{r_no}/1000000,"")'

        cua_rows.append([
            Cell.text(floor_label, 0),
            Cell.text(option_label, 0),
            Cell.text(op.get("opening_id", ""), 0),
            Cell.text(opening_kind_vi(op.get("opening_kind") or op.get("kind", "")), 0),
            Cell.integer(1, 4),
            Cell.num(w_mm, 3),
            Cell.num(h_mm, 3) if h_mm is not None else Cell.blank(10),
            Cell.num(d_mm, 3),
            Cell.text(blk_src, 0),
            Cell.text(linked, 0),
            Cell.num(conf, 3),
            Cell.text(status, 8),
            Cell.formula_text(area_formula, "", 10),
            Cell.text(prov.get("handle", ""), 0),
            Cell.text(format_path(prov), 0),
            Cell.text(dwg_name, 0),
        ])
        cua_csv.append([
            floor_label, option_label, op.get("opening_id", ""), opening_kind_vi(op.get("opening_kind") or op.get("kind", "")),
            "1", f"{w_mm:.1f}", "" if h_mm is None else f"{h_mm:.1f}", f"{d_mm:.1f}",
            blk_src, linked, f"{conf:.2f}", status, "", prov.get("handle", ""), format_path(prov), dwg_name
        ])
    cua_end = max(cua_start, cua_start + len(openings) - 1)
    if openings:
        cua_rows.append([
            Cell.text("TỔNG SỐ LƯỢNG CỬA PHÁT HIỆN (bộ) & DT Ô CỬA ĐỦ ĐIỀU KIỆN (m²)", 5), Cell.blank(5), Cell.blank(5), Cell.blank(5),
            Cell.formula_num(f"SUM(E{cua_start}:E{cua_end})", len(openings), 7),
            Cell.blank(5), Cell.blank(5), Cell.blank(5), Cell.blank(5), Cell.blank(5),
            Cell.blank(5), Cell.text("Tách riêng bộ / m²", 5),
            Cell.formula_num(f"SUM(M{cua_start}:M{cua_end})", 0.0, 6),
            Cell.blank(5), Cell.blank(5), Cell.blank(5),
        ])

    # -------------------------------------------------------------------------
    # Sheet 3: VatDung
    # -------------------------------------------------------------------------
    vd_headers = [
        "Tầng", "Phương án", "Mã vật dụng", "Loại vật dụng", "Nhãn / Mô tả",
        "Số lượng", "Rộng (mm)", "Sâu (mm)", "Phòng chứa", "Nguồn hình học",
        "Tin cậy mô hình", "Trạng thái nhận diện", "Handle nguồn", "Đường dẫn Block/Xref", "File DWG nguồn"
    ]
    vd_rows = [
        [Cell.text(f"BẢNG THỐNG KÊ VẬT DỤNG & THIẾT BỊ — {floor_label} ({option_label})", 2)]
        + [Cell.blank(2) for _ in range(len(vd_headers) - 1)],
        [Cell.text(h, 1) for h in vd_headers],
    ]
    vd_csv = [vd_headers]
    vd_start = 3
    for f in fixtures:
        prov = f.get("provenance") or {}
        bname = prov.get("block_name") or ""
        if bname.startswith("*U") or bname.startswith("A$C"):
            src_kind = f"Block ẩn danh ({bname})"
        elif bname:
            src_kind = f"Block có tên ({bname})"
        else:
            src_kind = f"Hình học rời / Explode (layer {prov.get('layer', '')})"
        sp_id = f.get("space_id") or ""
        sp_disp = space_name_map.get(sp_id, sp_id or "Ngoài ranh phòng / Chưa gán")
        need_c = bool(f.get("needs_confirmation", False))
        status = "Cần xác nhận" if need_c else "Nhận diện có bằng chứng hình học"
        st_style = 8 if need_c else 9
        w_mm = round(float(f.get("width_mm", 0.0)), 1)
        d_mm = round(float(f.get("depth_mm", 0.0)), 1)
        conf = round(float(f.get("confidence", 0.0)), 2)

        vd_rows.append([
            Cell.text(floor_label, 0),
            Cell.text(option_label, 0),
            Cell.text(f.get("fixture_id", ""), 0),
            Cell.text(fixture_kind_vi(f.get("category") or f.get("kind", "")), 0),
            Cell.text(f.get("label", ""), 0),
            Cell.integer(1, 4),
            Cell.num(w_mm, 3),
            Cell.num(d_mm, 3),
            Cell.text(sp_disp, 0),
            Cell.text(src_kind, 0),
            Cell.num(conf, 3),
            Cell.text(status, st_style),
            Cell.text(prov.get("handle", ""), 0),
            Cell.text(format_path(prov), 0),
            Cell.text(dwg_name, 0),
        ])
        vd_csv.append([
            floor_label, option_label, f.get("fixture_id", ""), fixture_kind_vi(f.get("category") or f.get("kind", "")),
            f.get("label", ""), "1", f"{w_mm:.1f}", f"{d_mm:.1f}", sp_disp, src_kind,
            f"{conf:.2f}", status, prov.get("handle", ""), format_path(prov), dwg_name
        ])
    vd_end = max(vd_start, vd_start + len(fixtures) - 1)
    if fixtures:
        vd_rows.append([
            Cell.text("TỔNG SỐ LƯỢNG VẬT DỤNG / THIẾT BỊ", 5), Cell.blank(5), Cell.blank(5), Cell.blank(5), Cell.blank(5),
            Cell.formula_num(f"SUM(F{vd_start}:F{vd_end})", len(fixtures), 7),
            Cell.blank(5), Cell.blank(5), Cell.blank(5), Cell.blank(5), Cell.blank(5), Cell.blank(5),
            Cell.blank(5), Cell.blank(5), Cell.blank(5),
        ])

    # -------------------------------------------------------------------------
    # Sheet 4: Tuong_HoanThien
    # STRICT RULES:
    #  1) Separate totals by category AND unit (NEVER sum m, m², m³ together!).
    #  2) Keep unknown 2D parameters BLANK (H=height, I=opening deduction, J=finish material).
    #  3) DO NOT default missing opening deduction I to 0! Wall volume stays BLANK unless I is explicitly numeric (e.g. 0 or actual opening m²).
    #  4) ONLY include confirmed boundaries & dimensions (col N = "Đã xác nhận") in eligible quantities (col M)!
    # -------------------------------------------------------------------------
    th_headers = [
        "Tầng", "Phương án", "Mã cấu kiện", "Hạng mục",
        "Chiều dài đo (m)", "Bề dày / Rộng (m)", "DT mặt bằng đo (m²)",
        "Chiều cao (m - nhập bổ sung)", "DT trừ ô mở (m² - bắt buộc nhập)", "Vật liệu hoàn thiện (nhập bổ sung)",
        "Quy tắc / Công thức", "Đơn vị KL", "Khối lượng đủ điều kiện",
        "Trạng thái ranh & kích thước", "Handle nguồn", "File DWG nguồn"
    ]
    th_rows = [
        [Cell.text(f"BẢNG BÓC TÁCH TƯỜNG, CỘT & HOÀN THIỆN — {floor_label} ({option_label}) — CHỈ TÍNH KHI ĐÃ XÁC NHẬN & ĐỦ THÔNG SỐ", 2)]
        + [Cell.blank(2) for _ in range(len(th_headers) - 1)],
        [Cell.text(h, 1) for h in th_headers],
    ]
    th_csv = [th_headers]
    th_start = 3
    cur_r = th_start
    wall_len_sum = 0.0
    wall_fp_sum = 0.0
    col_fp_sum = 0.0

    # Walls — DO NOT default missing opening deduction I to 0! Require N="Đã xác nhận", G, H, AND I all numeric!
    for w in walls:
        prov = w.get("provenance") or {}
        len_m = round(float(w.get("length_mm", 0.0)) / 1000.0, 3)
        thk_m = round(float(w.get("thickness_mm", 0.0)) / 1000.0, 3)
        fp_m2 = round(float(w.get("footprint_area_m2", 0.0)), 3)
        wall_len_sum += len_m
        wall_fp_sum += fp_m2
        vol_formula = f'IF(AND(N{cur_r}="Đã xác nhận",ISNUMBER(G{cur_r}),ISNUMBER(F{cur_r}),ISNUMBER(H{cur_r}),ISNUMBER(I{cur_r})),MAX(0,G{cur_r}*H{cur_r}-I{cur_r}*F{cur_r}),"")'
        th_rows.append([
            Cell.text(floor_label, 0),
            Cell.text(option_label, 0),
            Cell.text(w.get("wall_id", ""), 0),
            Cell.text("Tường cắt 2D", 0),
            Cell.num(len_m, 3),
            Cell.num(thk_m, 3),
            Cell.num(fp_m2, 3),
            Cell.blank(10),
            Cell.blank(10),
            Cell.blank(10),
            Cell.text("V = DT_mb*H - DT_trừ_cửa*Dày (Bắt buộc N='Đã xác nhận' & nhập cả H, I)", 0),
            Cell.text("m³", 0),
            Cell.formula_text(vol_formula, "", 10),
            Cell.text("Chờ xác nhận", 8),
            Cell.text(prov.get("handle", ""), 0),
            Cell.text(dwg_name, 0),
        ])
        th_csv.append([
            floor_label, option_label, w.get("wall_id", ""), "Tường cắt 2D",
            f"{len_m:.3f}", f"{thk_m:.3f}", f"{fp_m2:.3f}", "", "", "",
            "V = DT_mb*H - DT_trừ_cửa*Dày (Bắt buộc N='Đã xác nhận' & nhập cả H, I)", "m³", "",
            "Chờ xác nhận", prov.get("handle", ""), dwg_name
        ])
        cur_r += 1

    # Structural columns — require N="Đã xác nhận" AND H numeric
    for col in columns:
        prov = col.get("provenance") or {}
        w_m = round(float(col.get("width_mm", 0.0)) / 1000.0, 3)
        d_m = round(float(col.get("depth_mm", 0.0)) / 1000.0, 3)
        a_m2 = round(float(col.get("area_m2", 0.0)), 4)
        col_fp_sum += a_m2
        vol_formula = f'IF(AND(N{cur_r}="Đã xác nhận",ISNUMBER(G{cur_r}),ISNUMBER(H{cur_r})),G{cur_r}*H{cur_r},"")'
        th_rows.append([
            Cell.text(floor_label, 0),
            Cell.text(option_label, 0),
            Cell.text(col.get("column_id", ""), 0),
            Cell.text("Cột kết cấu", 0),
            Cell.num(w_m, 3),
            Cell.num(d_m, 3),
            Cell.num(a_m2, 3),
            Cell.blank(10),
            Cell.blank(0),
            Cell.blank(10),
            Cell.text("V_bêtông = Tiết_diện*Chiều_cao (Bắt buộc N='Đã xác nhận' & nhập H)", 0),
            Cell.text("m³", 0),
            Cell.formula_text(vol_formula, "", 10),
            Cell.text("Chờ xác nhận", 8),
            Cell.text(prov.get("handle", ""), 0),
            Cell.text(dwg_name, 0),
        ])
        th_csv.append([
            floor_label, option_label, col.get("column_id", ""), "Cột kết cấu",
            f"{w_m:.3f}", f"{d_m:.3f}", f"{a_m2:.4f}", "", "", "",
            "V_bêtông = Tiết_diện*Chiều_cao (Bắt buộc N='Đã xác nhận' & nhập H)", "m³", "",
            "Chờ xác nhận", prov.get("handle", ""), dwg_name
        ])
        cur_r += 1

    # Floor finishing rows — strictly gated by N="Đã xác nhận" AND non-empty material J!
    for sp in spaces:
        perim_m = round(float(sp.get("perimeter_m", 0.0)), 2)
        area_m2 = round(float(sp.get("area_m2", 0.0)), 2)
        bk = sp.get("boundary_kind", "")
        status_fin = "Ranh mở giả định" if bk == "open_plan_bay_subdivision" else "Chờ xác nhận"
        fin_formula = f'IF(AND(N{cur_r}="Đã xác nhận",LEN(TRIM(J{cur_r}))>0,ISNUMBER(G{cur_r})),G{cur_r},"")'
        th_rows.append([
            Cell.text(floor_label, 0),
            Cell.text(option_label, 0),
            Cell.text(f'HT-SAN-{sp.get("space_id", "")}', 0),
            Cell.text("Hoàn thiện sàn", 0),
            Cell.num(perim_m, 3),
            Cell.blank(0),
            Cell.num(area_m2, 3),
            Cell.blank(0),
            Cell.blank(0),
            Cell.blank(10),
            Cell.text(f'S_sàn ({sp.get("proposed_function", "")}) — Bắt buộc N="Đã xác nhận" & có vật liệu J', 0),
            Cell.text("m²", 0),
            Cell.formula_text(fin_formula, "", 10),
            Cell.text(status_fin, 8),
            Cell.text(", ".join(sp.get("source_handles") or []), 0),
            Cell.text(dwg_name, 0),
        ])
        th_csv.append([
            floor_label, option_label, f'HT-SAN-{sp.get("space_id", "")}',
            "Hoàn thiện sàn",
            f"{perim_m:.2f}", "", f"{area_m2:.2f}", "", "", "",
            f'S_sàn ({sp.get("proposed_function", "")}) — Bắt buộc N="Đã xác nhận" & có vật liệu J', "m²", "",
            status_fin, ", ".join(sp.get("source_handles") or []), dwg_name
        ])
        cur_r += 1

    th_end = max(th_start, cur_r - 1)
    if cur_r > th_start:
        # Subtotal 1: 2D measured walls (separate m and m²; NEVER mix units into col M!)
        th_rows.append([
            Cell.text("TỔNG ĐO 2D THAM KHẢO — Tường cắt (Chiều dài: m | DT mặt bằng: m²)", 5), Cell.blank(5), Cell.blank(5), Cell.blank(5),
            Cell.formula_num(f'SUMIF(D{th_start}:D{th_end},"Tường cắt 2D",E{th_start}:E{th_end})', round(wall_len_sum, 3), 6),
            Cell.blank(5),
            Cell.formula_num(f'SUMIF(D{th_start}:D{th_end},"Tường cắt 2D",G{th_start}:G{th_end})', round(wall_fp_sum, 3), 6),
            Cell.blank(5), Cell.blank(5), Cell.blank(5), Cell.text("Chỉ tổng hợp đại lượng 2D đo trực tiếp (tách riêng theo cột)", 5),
            Cell.text("m | m²", 5), Cell.blank(5), Cell.text("Tham khảo 2D — chưa phải KL đủ điều kiện", 8), Cell.blank(5), Cell.blank(5),
        ])
        # Subtotal 2: Eligible Wall Volume (m³ ONLY!)
        th_rows.append([
            Cell.text("TỔNG KHỐI LƯỢNG ĐỦ ĐIỀU KIỆN — Tường cắt", 9), Cell.blank(9), Cell.blank(9), Cell.text("Tường cắt 2D", 9),
            Cell.blank(9), Cell.blank(9), Cell.blank(9),
            Cell.blank(9), Cell.blank(9), Cell.blank(9), Cell.text("=SUMIFS theo Hạng mục='Tường cắt 2D' & Đơn vị='m³'", 9),
            Cell.text("m³", 9),
            Cell.formula_num(f'SUMIFS(M{th_start}:M{th_end},D{th_start}:D{th_end},"Tường cắt 2D",L{th_start}:L{th_end},"m³")', 0.0, 6),
            Cell.text("Chỉ gồm dòng Đã xác nhận + đủ H & DT trừ cửa", 9), Cell.blank(9), Cell.blank(9),
        ])
        # Subtotal 3: Eligible Column Concrete Volume (m³ ONLY!)
        th_rows.append([
            Cell.text("TỔNG KHỐI LƯỢNG ĐỦ ĐIỀU KIỆN — Cột kết cấu", 9), Cell.blank(9), Cell.blank(9), Cell.text("Cột kết cấu", 9),
            Cell.blank(9), Cell.blank(9),
            Cell.formula_num(f'SUMIF(D{th_start}:D{th_end},"Cột kết cấu",G{th_start}:G{th_end})', round(col_fp_sum, 4), 6),
            Cell.blank(9), Cell.blank(9), Cell.blank(9), Cell.text("=SUMIFS theo Hạng mục='Cột kết cấu' & Đơn vị='m³'", 9),
            Cell.text("m³", 9),
            Cell.formula_num(f'SUMIFS(M{th_start}:M{th_end},D{th_start}:D{th_end},"Cột kết cấu",L{th_start}:L{th_end},"m³")', 0.0, 6),
            Cell.text("Chỉ gồm dòng Đã xác nhận + đủ chiều cao H", 9), Cell.blank(9), Cell.blank(9),
        ])
        # Subtotal 4: Eligible Floor Finish Area (m² ONLY!)
        th_rows.append([
            Cell.text("TỔNG KHỐI LƯỢNG ĐỦ ĐIỀU KIỆN — Hoàn thiện sàn", 9), Cell.blank(9), Cell.blank(9), Cell.text("Hoàn thiện sàn", 9),
            Cell.blank(9), Cell.blank(9), Cell.blank(9),
            Cell.blank(9), Cell.blank(9), Cell.blank(9), Cell.text("=SUMIFS theo Hạng mục='Hoàn thiện sàn' & Đơn vị='m²'", 9),
            Cell.text("m²", 9),
            Cell.formula_num(f'SUMIFS(M{th_start}:M{th_end},D{th_start}:D{th_end},"Hoàn thiện sàn",L{th_start}:L{th_end},"m²")', 0.0, 6),
            Cell.text("Loại trừ mọi ranh mở giả định / chưa xác nhận", 9), Cell.blank(9), Cell.blank(9),
        ])

    # -------------------------------------------------------------------------
    # Sheet 5: Can_XacNhan
    # -------------------------------------------------------------------------
    nc_headers = [
        "Mã mục", "Mức độ", "Nhóm vấn đề", "Đối tượng liên quan",
        "Nội dung cần kiến trúc sư xác nhận", "Handles nguồn", "Tầng / Phương án", "File DWG nguồn"
    ]
    nc_rows = [
        [Cell.text(f"DANH MỤC CẦN XÁC NHẬN & THIẾU DỮ LIỆU — {floor_label} ({option_label})", 2)]
        + [Cell.blank(2) for _ in range(len(nc_headers) - 1)],
        [Cell.text(h, 1) for h in nc_headers],
    ]
    nc_csv = [nc_headers]
    for item in needs_conf:
        sev = item.get("severity", "medium")
        st = 8 if sev in ("high", "medium") else 0
        nc_rows.append([
            Cell.text(item.get("item_id", ""), st),
            Cell.text(sev.upper(), st),
            Cell.text(item.get("category", ""), st),
            Cell.text(item.get("target_id") or "(Toàn phạm vi)", st),
            Cell.text(item.get("message", ""), st),
            Cell.text(", ".join(item.get("source_handles") or []), 0),
            Cell.text(f"{floor_label} / {option_label}", 0),
            Cell.text(dwg_name, 0),
        ])
        nc_csv.append([
            item.get("item_id", ""), sev.upper(), item.get("category", ""),
            item.get("target_id") or "(Toàn phạm vi)", item.get("message", ""),
            ", ".join(item.get("source_handles") or []), f"{floor_label} / {option_label}", dwg_name
        ])

    # -------------------------------------------------------------------------
    # Sheet 6: Nguon_QuyTac
    # -------------------------------------------------------------------------
    nq_headers = ["Hạng mục", "Giá trị / Quy tắc áp dụng", "Ghi chú kiểm toán"]
    win = report.get("scope_window")
    win_str = (
        f"X=[{win['min']['x']:.1f}..{win['max']['x']:.1f}], Y=[{win['min']['y']:.1f}..{win['max']['y']:.1f}]"
        if win else "Toàn bộ ModelSpace (không giới hạn cửa sổ)"
    )
    nq_entries = [
        ("File DWG nguồn", dwg_name, "Làm việc trên bản sao độc lập; không sửa đổi file gốc"),
        ("Tầng / Phương án (Phạm vi tính)", f"{floor_label} — {option_label}", "Chỉ tổng hợp trong phạm vi đã chọn; loại trừ phương án/tầng khác"),
        ("Cửa sổ tọa độ WCS phạm vi", win_str, "Khóa phạm vi chống đếm trùng giữa nhiều mặt bằng trong cùng ModelSpace"),
        ("Đơn vị bản vẽ (INSUNITS)", str(report.get("units", "millimeters")), "Chuẩn hóa nội bộ về mm; báo cảnh báo nếu khác mm"),
        ("Trạng thái hệ tọa độ UCS", "WCS" if payload.get("ucs_is_wcs", True) else "UCS khác WCS (Cần lưu ý)", "Tọa độ hình học xuất từ AutoCAD ở WCS"),
        ("Mức bao phủ dữ liệu (Coverage)", "ĐẦY ĐỦ TRONG CỬA SỔ" if not report.get("data_truncated") else "BỊ CẮT BỚT (PARTIAL — data_truncated=true)",
         "; ".join(report.get("warnings") or ["Không có cảnh báo cắt bớt dữ liệu"])),
        ("Chế độ nhận diện", "Lượt B — Ẩn toàn bộ tên phòng (blind_mode=true)" if blind_active else "Lượt A — Đầy đủ thông tin bản vẽ",
         f"Đã ẩn: {blind.get('stripped_text_entities', 0)} text, {blind.get('stripped_block_attributes', 0)} block attributes, {blind.get('stripped_leader_texts', 0)} leader, {blind.get('stripped_table_cells', 0)} ô bảng; ẩn tên block={blind.get('block_names_stripped', False)}"),
        ("Số lượng entity đã quét", f"Top-level: {payload.get('top_entities_scanned', 'N/A')} | Expanded blocks: {payload.get('expanded_entities_scanned', 'N/A')}",
         "Đọc đầy đủ cả block lồng (depth<=3) và đường dẫn instance_path"),
        ("Quy tắc đo diện tích phòng", "Ranh thông thủy bên trong lưới tường cắt + vạch đóng cửa (lưới 50mm); không gian mở chia theo trục cột kết cấu và gắn cờ 'Cần xác nhận'",
         "Phân biệt ranh kín thực tế với ranh giả định không gian mở"),
        ("Quy tắc bóc tách tường & hoàn thiện", "Chỉ tính chiều dài & diện tích mặt bằng 2D đo trực tiếp. Chiều cao tầng/tường, trừ ô mở, vật liệu hoàn thiện để TRỐNG chờ xác nhận",
         "Khối lượng đủ điều kiện tách riêng hoàn toàn khỏi các giả định"),
        ("Phân biệt Tin cậy mô hình vs Độ chính xác thực đo", "Cột 'Tin cậy mô hình' (0..1) chỉ là điểm heuristic nội bộ của thuật toán, KHÔNG PHẢI tỷ lệ chính xác nghiệm thu",
         "Độ chính xác thực đo được đối chiếu riêng với bảng tham chiếu ở báo cáo kiểm thử"),
        ("Git Commit nguồn & Binary", meta.get("provenance_commit") or "Xem báo cáo kiểm thử", meta.get("provenance_binary") or "MCP_AutoCAD v0.3.0-alpha.1"),
        ("Thời điểm xuất bảng", datetime.datetime.now().strftime("%Y-%m-%d %H:%M:%S"), "Sinh tự động bởi scripts/export_takeoff_excel.py"),
    ]
    nq_rows = [
        [Cell.text("NGUỒN DỮ LIỆU, PHẠM VI KIỂM SOÁT & QUY TẮC ĐO BÓC", 2), Cell.blank(2), Cell.blank(2)],
        [Cell.text(h, 1) for h in nq_headers],
    ]
    nq_csv = [nq_headers]
    for k, v, note in nq_entries:
        nq_rows.append([Cell.text(k, 5), Cell.text(v, 0), Cell.text(note, 0)])
        nq_csv.append([k, v, note])

    sheets = [
        ("Phong", phong_rows, [12, 14, 10, 18, 24, 28, 14, 12, 14, 22, 16, 38, 30, 22, 24], 2),
        ("Cua", cua_rows, [12, 14, 10, 22, 12, 18, 18, 16, 26, 26, 14, 24, 18, 14, 24, 24], 2),
        ("VatDung", vd_rows, [12, 14, 10, 22, 26, 10, 12, 12, 24, 28, 14, 24, 14, 24, 24], 2),
        ("Tuong_HoanThien", th_rows, [12, 14, 14, 20, 14, 14, 16, 18, 20, 22, 42, 10, 18, 24, 18, 24], 2),
        ("Can_XacNhan", nc_rows, [10, 10, 20, 16, 56, 24, 22, 24], 2),
        ("Nguon_QuyTac", nq_rows, [32, 48, 52], 2),
    ]
    csv_map = {
        "Phong": phong_csv,
        "Cua": cua_csv,
        "VatDung": vd_csv,
        "Tuong_HoanThien": th_csv,
        "Can_XacNhan": nc_csv,
        "Nguon_QuyTac": nq_csv,
    }

    # AutoCAD native AcDbTable payload (rooms summary ready for `create_tables`)
    cad_tables = report.get("autocad_tables") or []
    cad_table = cad_tables[0] if cad_tables else {
        "title": f"BẢNG THỐNG KÊ PHÒNG - {floor_label} ({option_label})",
        "headers": ["Mã", "Tên hiện có", "Công năng đề xuất", "DT (m²)", "Chu vi (m)", "Trạng thái"],
        "rows": [
            [
                sp.get("space_id", ""),
                sp.get("existing_name") or "-",
                sp.get("proposed_function", ""),
                f'{sp.get("area_m2", 0.0):.2f}',
                f'{sp.get("perimeter_m", 0.0):.2f}',
                "Cần xác nhận" if (sp.get("boundary_kind") == "open_plan_bay_subdivision" or sp.get("proposed_function_code") == "chua_xac_dinh") else "Sơ bộ",
            ]
            for sp in spaces
        ],
    }

    return sheets, csv_map, cad_table


def main():
    ap = argparse.ArgumentParser(description="Export MCP_AutoCAD recognition report to 6-sheet Excel (.xlsx), JSON, CSV & AcDbTable payload.")
    ap.add_argument("--input", required=True, help="Path to RecognizeArchitecturalPlanResult JSON")
    ap.add_argument("--out-dir", required=True, help="Output directory")
    ap.add_argument("--prefix", default="takeoff", help="Output filename prefix")
    ap.add_argument("--dwg-label", default="", help="Override DWG display label (e.g. anonymized label)")
    ap.add_argument("--commit", default="", help="Source git commit SHA for Nguon_QuyTac")
    ap.add_argument("--binary-info", default="", help="Binary hash/version metadata for Nguon_QuyTac")
    args = ap.parse_args()

    with open(args.input, "r", encoding="utf-8-sig") as f:
        payload = json.load(f)

    meta = {
        "dwg_label": args.dwg_label,
        "provenance_commit": args.commit,
        "provenance_binary": args.binary_info,
    }
    sheets, csv_map, cad_table = build_takeoff_sheets(payload, meta)

    os.makedirs(args.out_dir, exist_ok=True)
    xlsx_path = os.path.join(args.out_dir, f"{args.prefix}_takeoff.xlsx")
    write_xlsx(xlsx_path, sheets)

    csv_dir = os.path.join(args.out_dir, f"{args.prefix}_csv")
    os.makedirs(csv_dir, exist_ok=True)
    for sheet_name, rows in csv_map.items():
        cpath = os.path.join(csv_dir, f"{sheet_name}.csv")
        with open(cpath, "w", encoding="utf-8-sig", newline="") as cf:
            writer = csv.writer(cf)
            writer.writerows(rows)

    json_path = os.path.join(args.out_dir, f"{args.prefix}_takeoff.json")
    with open(json_path, "w", encoding="utf-8") as jf:
        json.dump(
            {
                "exported_at": datetime.datetime.now().isoformat(),
                "meta": meta,
                "sheets": csv_map,
                "autocad_table_payload": cad_table,
                "raw_recognition": payload,
            },
            jf,
            ensure_ascii=False,
            indent=2,
        )

    tbl_path = os.path.join(args.out_dir, f"{args.prefix}_autocad_table.json")
    with open(tbl_path, "w", encoding="utf-8") as tf:
        json.dump(cad_table, tf, ensure_ascii=False, indent=2)

    print(f"OK_XLSX={xlsx_path}")
    print(f"OK_JSON={json_path}")
    print(f"OK_CSV_DIR={csv_dir}")
    print(f"OK_ACAD_TABLE={tbl_path}")


if __name__ == "__main__":
    main()
