#!/usr/bin/env python3
"""Zero-dependency print-ready BIM Drawing Register & Architectural Schedule Excel (.xlsx) exporter.

Features:
  1. Automatic project template/report discovery (`discover_project_template`) that scans a project
     folder for existing Drawing Register / Template / Report `.xlsx` files before falling back
     to company defaults.
  2. Three official print-ready Drawing Register presets (all include `REV` tracking):
     - `full_bim`  (10 cols): STT | MÃ DỰ ÁN | HẠNG MỤC | GIAI ĐOẠN | BỘ MÔN | SỐ BẢN VẼ | TÊN BẢN VẼ | KHỔ GIẤY | TỶ LỆ | REV
     - `compact_5` (6 cols):  STT | HẠNG MỤC | SỐ BẢN VẼ | TÊN BẢN VẼ | KHỔ GIẤY | REV
     - `minimal_4` (5 cols):  STT | HẠNG MỤC | TÊN BẢN VẼ | KHỔ GIẤY | REV
  3. Clean print-ready formatting (white background, crisp thin black borders, Arial 9pt,
     soft gray #F2F2F2 group/total dividers, F00..F99 numbering, live Excel formulas).
  4. Strict presentation vs traceability separation: coordinates, handles, hashes, and
     companion folder inventories are isolated into `PHU LUC TRUY VET` (never cluttering main sheets).

Usage:
  python scripts/export_drawing_register_excel.py --input register_payload.json --out out.xlsx --preset full_bim --rev 00
"""
from __future__ import annotations

import argparse
import datetime
import json
import os
import sys
import xml.etree.ElementTree as ET
import zipfile
from pathlib import Path
from typing import Any, Dict, List, Optional, Tuple
from xml.sax.saxutils import escape

PRESET_HEADERS: Dict[str, List[str]] = {
    "full_bim": [
        "STT",
        "MÃ DỰ\nÁN",
        "HẠNG\nMỤC",
        "GIAI ĐOẠN",
        "BỘ MÔN",
        "SỐ BẢN VẼ",
        "TÊN BẢN VẼ",
        "KHỔ GIẤY",
        "TỶ LỆ",
        "REV",
    ],
    "compact_5": [
        "STT",
        "HẠNG\nMỤC",
        "SỐ BẢN VẼ",
        "TÊN BẢN VẼ",
        "KHỔ GIẤY",
        "REV",
    ],
    "minimal_4": [
        "STT",
        "HẠNG\nMỤC",
        "TÊN BẢN VẼ",
        "KHỔ GIẤY",
        "REV",
    ],
}

STYLES_XML = '''<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <numFmts count="2">
    <numFmt numFmtId="164" formatCode="#,##0.00"/>
    <numFmt numFmtId="165" formatCode="#,##0"/>
  </numFmts>
  <fonts count="4">
    <font><sz val="9"/><color rgb="FF000000"/><name val="Arial"/></font>
    <font><b/><sz val="9"/><color rgb="FF000000"/><name val="Arial"/></font>
    <font><b/><sz val="13"/><color rgb="FF000000"/><name val="Arial"/></font>
    <font><i/><sz val="8.5"/><color rgb="FF444444"/><name val="Arial"/></font>
  </fonts>
  <fills count="4">
    <fill><patternFill patternType="none"/></fill>
    <fill><patternFill patternType="gray125"/></fill>
    <fill><patternFill patternType="solid"><fgColor rgb="FFF2F2F2"/><bgColor indexed="64"/></patternFill></fill>
    <fill><patternFill patternType="solid"><fgColor rgb="FFFFF8E7"/><bgColor indexed="64"/></patternFill></fill>
  </fills>
  <borders count="4">
    <border><left/><right/><top/><bottom/><diagonal/></border>
    <border>
      <left style="thin"><color rgb="FF000000"/></left>
      <right style="thin"><color rgb="FF000000"/></right>
      <top style="thin"><color rgb="FF000000"/></top>
      <bottom style="thin"><color rgb="FF000000"/></bottom>
      <diagonal/>
    </border>
    <border>
      <left style="thin"><color rgb="FF000000"/></left>
      <right style="thin"><color rgb="FF000000"/></right>
      <top style="medium"><color rgb="FF000000"/></top>
      <bottom style="medium"><color rgb="FF000000"/></bottom>
      <diagonal/>
    </border>
    <border>
      <left style="thin"><color rgb="FF000000"/></left>
      <right style="thin"><color rgb="FF000000"/></right>
      <top style="medium"><color rgb="FF000000"/></top>
      <bottom style="thin"><color rgb="FF000000"/></bottom>
      <diagonal/>
    </border>
  </borders>
  <cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>
  <cellXfs count="15">
    <xf numFmtId="0" fontId="0" fillId="0" borderId="1" applyFont="1" applyBorder="1" applyAlignment="1"><alignment horizontal="left" vertical="center" wrapText="1"/></xf>
    <xf numFmtId="0" fontId="0" fillId="0" borderId="1" applyFont="1" applyBorder="1" applyAlignment="1"><alignment horizontal="center" vertical="center" wrapText="1"/></xf>
    <xf numFmtId="164" fontId="0" fillId="0" borderId="1" applyNumberFormat="1" applyFont="1" applyBorder="1" applyAlignment="1"><alignment horizontal="right" vertical="center"/></xf>
    <xf numFmtId="165" fontId="0" fillId="0" borderId="1" applyNumberFormat="1" applyFont="1" applyBorder="1" applyAlignment="1"><alignment horizontal="right" vertical="center"/></xf>
    <xf numFmtId="0" fontId="1" fillId="0" borderId="2" applyFont="1" applyBorder="1" applyAlignment="1"><alignment horizontal="center" vertical="center" wrapText="1"/></xf>
    <xf numFmtId="0" fontId="2" fillId="0" borderId="0" applyFont="1" applyAlignment="1"><alignment horizontal="center" vertical="center"/></xf>
    <xf numFmtId="0" fontId="1" fillId="2" borderId="3" applyFont="1" applyFill="1" applyBorder="1" applyAlignment="1"><alignment horizontal="center" vertical="center"/></xf>
    <xf numFmtId="0" fontId="1" fillId="2" borderId="3" applyFont="1" applyFill="1" applyBorder="1" applyAlignment="1"><alignment horizontal="center" vertical="center"/></xf>
    <xf numFmtId="0" fontId="1" fillId="2" borderId="3" applyFont="1" applyFill="1" applyBorder="1" applyAlignment="1"><alignment horizontal="left" vertical="center"/></xf>
    <xf numFmtId="0" fontId="1" fillId="2" borderId="2" applyFont="1" applyFill="1" applyBorder="1" applyAlignment="1"><alignment horizontal="center" vertical="center"/></xf>
    <xf numFmtId="164" fontId="1" fillId="2" borderId="2" applyNumberFormat="1" applyFont="1" applyFill="1" applyBorder="1" applyAlignment="1"><alignment horizontal="right" vertical="center"/></xf>
    <xf numFmtId="165" fontId="1" fillId="2" borderId="2" applyNumberFormat="1" applyFont="1" applyFill="1" applyBorder="1" applyAlignment="1"><alignment horizontal="center" vertical="center"/></xf>
    <xf numFmtId="0" fontId="0" fillId="3" borderId="1" applyFont="1" applyFill="1" applyBorder="1" applyAlignment="1"><alignment horizontal="left" vertical="center" wrapText="1"/></xf>
    <xf numFmtId="0" fontId="0" fillId="3" borderId="1" applyFont="1" applyFill="1" applyBorder="1" applyAlignment="1"><alignment horizontal="center" vertical="center" wrapText="1"/></xf>
    <xf numFmtId="0" fontId="3" fillId="0" borderId="0" applyFont="1" applyAlignment="1"><alignment horizontal="left" vertical="center"/></xf>
  </cellXfs>
</styleSheet>'''


def col_letter(idx_1based: int) -> str:
    res = ""
    n = idx_1based
    while n > 0:
        n, rem = divmod(n - 1, 26)
        res = chr(65 + rem) + res
    return res


def xml_str(val: Any) -> str:
    return "" if val is None else escape(str(val))


class Cell:
    __slots__ = ("kind", "value", "formula", "style")

    def __init__(self, kind: str, value: Any = None, formula: Optional[str] = None, style: int = 0):
        self.kind = kind
        self.value = value
        self.formula = formula
        self.style = style

    @staticmethod
    def text(val: Any, style: int = 0) -> "Cell":
        if val is None or val == "":
            return Cell("b", None, None, style)
        return Cell("s", str(val), None, style)

    @staticmethod
    def num(val: Any, style: int = 2) -> "Cell":
        if val is None:
            return Cell("b", None, None, style)
        return Cell("n", float(val), None, style)

    @staticmethod
    def integer(val: Any, style: int = 1) -> "Cell":
        if val is None:
            return Cell("b", None, None, style)
        return Cell("n", int(val), None, style)

    @staticmethod
    def blank(style: int = 0) -> "Cell":
        return Cell("b", None, None, style)

    @staticmethod
    def formula_num(formula: str, cached: Any, style: int = 10) -> "Cell":
        return Cell("f", cached, formula, style)


def _read_xlsx_sheet1_preview_headers(xlsx_path: Path) -> Tuple[List[str], List[str]]:
    """Read sheet names and candidate header texts from the first 5 rows of sheet1 of an `.xlsx` file."""
    ns = {"m": "http://schemas.openxmlformats.org/spreadsheetml/2006/main"}
    with zipfile.ZipFile(xlsx_path, "r") as zf:
        wb = ET.fromstring(zf.read("xl/workbook.xml"))
        sheet_names = [el.attrib.get("name", "") for el in wb.findall(".//m:sheet", ns)]
        shared: List[str] = []
        if "xl/sharedStrings.xml" in zf.namelist():
            sst = ET.fromstring(zf.read("xl/sharedStrings.xml"))
            for si in sst.findall("m:si", ns):
                shared.append("".join(t.text or "" for t in si.findall(".//m:t", ns)))
        header_tokens: List[str] = []
        if "xl/worksheets/sheet1.xml" in zf.namelist():
            ws = ET.fromstring(zf.read("xl/worksheets/sheet1.xml"))
            for row in ws.findall(".//m:sheetData/m:row", ns):
                r_idx = int(row.attrib.get("r", "999"))
                if r_idx > 6:
                    break
                row_vals = []
                for c in row.findall("m:c", ns):
                    t = c.attrib.get("t", "")
                    val = ""
                    if t == "s":
                        v = c.find("m:v", ns)
                        if v is not None and v.text and v.text.isdigit():
                            s_idx = int(v.text)
                            if 0 <= s_idx < len(shared):
                                val = shared[s_idx].strip()
                    elif t == "inlineStr":
                        val = "".join(x.text or "" for x in c.findall(".//m:t", ns)).strip()
                    if val:
                        row_vals.append(val.replace("\n", " "))
                if len(row_vals) >= 4:
                    header_tokens = row_vals
                    break
        return sheet_names, header_tokens


def discover_project_template(project_folder: Path, search_parent: bool = True) -> Optional[Dict[str, Any]]:
    """Auto-scan a project folder (and optionally its immediate parent) for existing
    Drawing Register, Excel template, or report `.xlsx` files before falling back to company defaults.
    """
    if not project_folder.exists():
        return None
    keywords = ("danhmucbanve", "danh_muc", "dmbv", "template", "mau", "report", "register")
    dirs = [project_folder]
    if search_parent and project_folder.parent != project_folder:
        dirs.append(project_folder.parent)
    candidates: List[Path] = []
    for d in dirs:
        if not d.exists():
            continue
        for p in d.glob("*.xlsx"):
            if p.name.startswith("~$"):
                continue
            low = p.name.lower().replace(" ", "").replace("-", "")
            if any(k in low for k in keywords):
                candidates.append(p)
    if not candidates:
        return None
    chosen = sorted(candidates, key=lambda p: p.stat().st_mtime, reverse=True)[0]
    try:
        sheets, headers = _read_xlsx_sheet1_preview_headers(chosen)
    except Exception:
        sheets, headers = [], []
    return {
        "template_path": str(chosen),
        "file_name": chosen.name,
        "sheets": sheets,
        "detected_headers": headers,
    }


def build_sheet_xml(
    rows: List[Tuple[List[Cell], Optional[float]]],
    widths: List[float],
    merges: List[str],
    freeze_row: int = 0,
    landscape: bool = True,
) -> str:
    parts = [
        '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>',
        '<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">',
        '<sheetViews><sheetView showGridLines="1" workbookViewId="0">',
    ]
    if freeze_row > 0:
        parts.append(
            f'<pane ySplit="{freeze_row}" topLeftCell="A{freeze_row + 1}" activePane="bottomLeft" state="frozen"/>'
        )
    parts.append("</sheetView></sheetViews><cols>")
    for idx, w in enumerate(widths, start=1):
        parts.append(f'<col min="{idx}" max="{idx}" width="{w}" customWidth="1"/>')
    parts.append("</cols><sheetData>")
    for r_idx, (row_cells, ht) in enumerate(rows, start=1):
        ht_attr = f' ht="{ht}" customHeight="1"' if ht else ""
        parts.append(f'<row r="{r_idx}"{ht_attr}>')
        for c_idx, cell in enumerate(row_cells, start=1):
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
                else:
                    parts.append(
                        f'<c r="{ref}" t="str" s="{s}"><f>{xml_str(cell.formula)}</f><v>{xml_str(cell.value)}</v></c>'
                    )
        parts.append("</row>")
    parts.append("</sheetData>")
    if merges:
        parts.append(f'<mergeCells count="{len(merges)}">')
        for m in merges:
            parts.append(f'<mergeCell ref="{m}"/>')
        parts.append("</mergeCells>")
    orient = "landscape" if landscape else "portrait"
    parts.append('<pageMargins left="0.4" right="0.4" top="0.5" bottom="0.5" header="0.2" footer="0.2"/>')
    parts.append(f'<pageSetup paperSize="8" orientation="{orient}" fitToWidth="1" fitToHeight="0"/>')
    parts.append("</worksheet>")
    return "".join(parts)


def write_clean_xlsx(path: Path, sheets: list) -> None:
    os.makedirs(path.parent, exist_ok=True)
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as zf:
        ct = [
            '<Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>',
            '<Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>',
        ]
        wb_sheets = []
        wb_rels = [
            '<Relationship Id="rIdStyles" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>'
        ]
        for i, (name, rows, widths, merges, freeze_row, landscape) in enumerate(sheets, start=1):
            ct.append(
                f'<Override PartName="/xl/worksheets/sheet{i}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>'
            )
            wb_sheets.append(f'<sheet name="{xml_str(name)}" sheetId="{i}" r:id="rId{i}"/>')
            wb_rels.append(
                f'<Relationship Id="rId{i}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet{i}.xml"/>'
            )
            zf.writestr(f"xl/worksheets/sheet{i}.xml", build_sheet_xml(rows, widths, merges, freeze_row, landscape))
        zf.writestr(
            "[Content_Types].xml",
            '<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
            '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
            '<Default Extension="xml" ContentType="application/xml"/>' + "".join(ct) + "</Types>",
        )
        zf.writestr(
            "_rels/.rels",
            '<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
            '<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>',
        )
        zf.writestr(
            "xl/workbook.xml",
            '<?xml version="1.0" encoding="UTF-8" standalone="yes"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" '
            'xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets>'
            + "".join(wb_sheets)
            + '</sheets><calcPr fullCalcOnLoad="1"/></workbook>',
        )
        zf.writestr(
            "xl/_rels/workbook.xml.rels",
            '<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
            + "".join(wb_rels)
            + "</Relationships>",
        )
        zf.writestr("xl/styles.xml", STYLES_XML)


def build_drawing_register_sheet(
    groups: List[Dict[str, Any]],
    preset: str = "full_bim",
    project_code: str = "PRJ",
    phase_code: str = "TKKT",
    discipline_code: str = "A",
    default_rev: str = "00",
) -> tuple:
    """Build print-ready `DANH MUC BAN VE` sheet using one of the 3 official presets (`full_bim`, `compact_5`, `minimal_4`)."""
    if preset not in PRESET_HEADERS:
        raise ValueError(f"Unsupported preset '{preset}'. Expected one of: {list(PRESET_HEADERS.keys())}")
    hdrs = PRESET_HEADERS[preset]
    if preset == "full_bim":
        widths = [8, 9, 10, 11, 9, 12, 54, 11, 10, 8]
        title_col_idx, count_col_idx, tot_merge_end = 6, 7, "F"
    elif preset == "compact_5":
        widths = [8, 12, 13, 58, 12, 9]
        title_col_idx, count_col_idx, tot_merge_end = 3, 4, "D"
    else:
        widths = [8, 12, 62, 12, 9]
        title_col_idx, count_col_idx, tot_merge_end = 2, 3, "C"

    ncols = len(hdrs)
    last_col = col_letter(ncols)
    rows: List[Tuple[List[Cell], Optional[float]]] = []
    merges: List[str] = [f"A1:{last_col}1", f"A2:{last_col}2"]

    rows.append(([Cell.blank(5)] * ncols, 10))
    rows.append(([Cell.text("DANH MỤC BẢN VẼ", 5)] + [Cell.blank(5)] * (ncols - 1), 26))
    rows.append(([Cell.text(h, 4) for h in hdrs], 20))
    rows.append(([Cell.blank(4)] * ncols, 14))
    for c_i in range(1, ncols + 1):
        col = col_letter(c_i)
        merges.append(f"{col}3:{col}4")

    stt = 0
    first_data_row: Optional[int] = None
    last_data_row: Optional[int] = None
    active_count = 0
    hold_count = 0

    for grp in groups:
        fcode = str(grp.get("group_code", "F00"))
        ftitle = str(grp.get("group_title", ""))
        default_hm = str(grp.get("category_code", "KT"))
        sec_cells = [Cell.blank(7) for _ in range(ncols)]
        sec_cells[0] = Cell.text(fcode, 6)
        sec_cells[title_col_idx] = Cell.text(ftitle, 7)
        rows.append((sec_cells, 20))

        is_hold = fcode.upper() == "F99"
        for item in grp.get("sheets", []):
            stt += 1
            if is_hold or str(item.get("status", "")).upper() in ("SUPERSEDED_HOLD", "UNFRAMED_DRAFT"):
                hold_count += 1
                row_hold = True
            else:
                active_count += 1
                row_hold = False
            r_num = len(rows) + 1
            if first_data_row is None:
                first_data_row = r_num
            last_data_row = r_num
            sc = 13 if row_hold else 1
            sl = 12 if row_hold else 0
            hm = str(item.get("category_code") or default_hm)
            num = str(item.get("sheet_number", ""))
            name = str(item.get("title", ""))
            paper = str(item.get("paper_size", "A3"))
            scale = str(item.get("scale", "NTS"))
            rev = str(item.get("rev") or default_rev)
            if preset == "full_bim":
                row_vals = [
                    Cell.integer(stt, sc),
                    Cell.text(item.get("project_code") or project_code, sc),
                    Cell.text(hm, sc),
                    Cell.text(item.get("phase_code") or phase_code, sc),
                    Cell.text(item.get("discipline_code") or discipline_code, sc),
                    Cell.text(num, sc),
                    Cell.text(name, sl),
                    Cell.text(paper, sc),
                    Cell.text(scale, sc),
                    Cell.text(rev, sc),
                ]
            elif preset == "compact_5":
                row_vals = [
                    Cell.integer(stt, sc),
                    Cell.text(hm, sc),
                    Cell.text(num, sc),
                    Cell.text(name, sl),
                    Cell.text(paper, sc),
                    Cell.text(rev, sc),
                ]
            else:
                row_vals = [
                    Cell.integer(stt, sc),
                    Cell.text(hm, sc),
                    Cell.text(name, sl),
                    Cell.text(paper, sc),
                    Cell.text(rev, sc),
                ]
            rows.append((row_vals, max(18, ((len(name) + 52) // 53) * 14)))

    tot_r = len(rows) + 1
    merges.append(f"A{tot_r}:{tot_merge_end}{tot_r}")
    tot_cells = [Cell.blank(9) for _ in range(ncols)]
    tot_label = (
        f"TỔNG SỐ BẢN VẼ ({active_count} ĐANG DÙNG + {hold_count} LƯU TRỮ F99)"
        if hold_count > 0
        else "TỔNG SỐ BẢN VẼ"
    )
    tot_cells[0] = Cell.text(tot_label, 9)
    if first_data_row is not None and last_data_row is not None:
        tot_cells[count_col_idx] = Cell.formula_num(f"COUNT(A{first_data_row}:A{last_data_row})", stt, 11)
    else:
        tot_cells[count_col_idx] = Cell.integer(0, 11)
    rows.append((tot_cells, 22))
    return ("DANH MUC BAN VE", rows, widths, merges, 4, False)


def build_area_schedule_sheet(floors: List[Dict[str, Any]]) -> tuple:
    rows: List[Tuple[List[Cell], Optional[float]]] = []
    merges: List[str] = ["A1:I1", "A2:I2"]
    rows.append(([Cell.text("BẢNG THỐNG KÊ DIỆN TÍCH PHÒNG & KHÔNG GIAN", 5)] + [Cell.blank(5)] * 8, 26))
    rows.append(
        (
            [
                Cell.text(
                    "Ghi chú: Tách riêng Trong nhà / Ban công-Sân / Thông tầng (void). Chờ KTS xác nhận trước khi dùng cho BOQ.",
                    14,
                )
            ]
            + [Cell.blank(14)] * 8,
            18,
        )
    )
    hdrs = [
        "STT",
        "TẦNG",
        "MÃ\nPHÒNG",
        "TÊN PHÒNG / CÔNG NĂNG",
        "PHÂN LOẠI",
        "DIỆN TÍCH\n(m²)",
        "CHU VI\n(m)",
        "TRẠNG THÁI",
        "GHI CHÚ",
    ]
    rows.append(([Cell.text(h, 4) for h in hdrs], 26))

    kind_map = {
        "physical_room": "Trong nhà",
        "continuous_circulation": "Giao thông / Sảnh",
        "exterior_space": "Ban công / Sân",
        "vertical_void_shaft": "Thông tầng (Void)",
        "planter_box": "Bồn hoa",
    }
    stt = 0
    first_r: Optional[int] = None
    last_r: Optional[int] = None
    in_total = ext_total = void_total = 0.0

    for fl in floors:
        fl_label = str(fl.get("floor_label", ""))
        sheet_ref = str(fl.get("sheet_ref", ""))
        spaces = fl.get("spaces", [])
        sec_r = len(rows) + 1
        merges.append(f"B{sec_r}:I{sec_r}")
        rows.append(
            ([Cell.text(sheet_ref, 6), Cell.text(f"{fl_label.upper()} ({len(spaces)} vùng)", 8)] + [Cell.blank(8)] * 7, 20)
        )
        f_start = len(rows) + 1
        f_area = f_perim = 0.0
        for sp in spaces:
            stt += 1
            area = round(float(sp.get("area_m2") or 0.0), 2)
            perim = round(float(sp.get("perimeter_m") or 0.0), 2)
            kind = sp.get("space_boundary_kind") or "physical_room"
            kind_vi = kind_map.get(kind, kind)
            existing = (sp.get("existing_name") or "").strip()
            proposed = (sp.get("proposed_function") or "Chưa xác định").strip()
            display = existing if existing else f"{proposed} (chưa có nhãn trên MB)"
            status = sp.get("confirmation_status") or "chờ_xác_nhận"
            is_warn = status == "vùng_gộp_cần_kiểm_tra" or not existing
            s_c = 13 if is_warn else 1
            s_l = 12 if is_warn else 0
            note = str(sp.get("note") or "")
            if not note:
                if status == "vùng_gộp_cần_kiểm_tra":
                    note = "Vùng gộp — cần tách ranh"
                elif kind == "vertical_void_shaft":
                    note = "Ô thông tầng (nét chéo X) — không tính sàn sử dụng"
                elif not existing:
                    note = "Thiếu chữ tên phòng trên bản vẽ"
            f_area += area
            f_perim += perim
            if kind == "vertical_void_shaft":
                void_total += area
            elif kind in ("exterior_space", "planter_box"):
                ext_total += area
            else:
                in_total += area
            est_lines = max(1, (len(display) + 35) // 36, (len(note) + 33) // 34)
            rows.append(
                (
                    [
                        Cell.integer(stt, s_c),
                        Cell.text(fl_label, s_c),
                        Cell.text(sp.get("space_id", ""), s_c),
                        Cell.text(display, s_l),
                        Cell.text(kind_vi, s_c),
                        Cell.num(area, 2),
                        Cell.num(perim, 2),
                        Cell.text("Vùng gộp" if status == "vùng_gộp_cần_kiểm_tra" else "Chờ xác nhận", s_c),
                        Cell.text(note, s_l),
                    ],
                    max(20, est_lines * 14),
                )
            )
            if first_r is None:
                first_r = len(rows)
            last_r = len(rows)
        f_end = len(rows)
        if spaces:
            sub_r = len(rows) + 1
            merges.append(f"A{sub_r}:E{sub_r}")
            rows.append(
                (
                    [
                        Cell.text(f"Cộng {fl_label}", 9),
                        Cell.blank(9),
                        Cell.blank(9),
                        Cell.blank(9),
                        Cell.blank(9),
                        Cell.formula_num(f"SUM(F{f_start}:F{f_end})", round(f_area, 2), 10),
                        Cell.formula_num(f"SUM(G{f_start}:G{f_end})", round(f_perim, 2), 10),
                        Cell.blank(9),
                        Cell.blank(9),
                    ],
                    20,
                )
            )

    if first_r is not None and last_r is not None:
        rows.append(([Cell.blank(14)] * 9, 8))
        for lbl, form, val, note in [
            (
                "TỔNG DIỆN TÍCH TRONG NHÀ & GIAO THÔNG (TRỪ VOID & SÂN)",
                f'SUMIF(E{first_r}:E{last_r},"Trong nhà",F{first_r}:F{last_r})+SUMIF(E{first_r}:E{last_r},"Giao thông / Sảnh",F{first_r}:F{last_r})',
                round(in_total, 2),
                "Chờ KTS xác nhận",
            ),
            (
                "TỔNG DIỆN TÍCH BAN CÔNG / SÂN / BỒN HOA",
                f'SUMIF(E{first_r}:E{last_r},"Ban công / Sân",F{first_r}:F{last_r})+SUMIF(E{first_r}:E{last_r},"Bồn hoa",F{first_r}:F{last_r})',
                round(ext_total, 2),
                "Tách riêng khỏi sàn trong nhà",
            ),
            (
                "TỔNG DIỆN TÍCH THÔNG TẦNG / VOID (KHÔNG CỘNG SÀN)",
                f'SUMIF(E{first_r}:E{last_r},"Thông tầng (Void)",F{first_r}:F{last_r})',
                round(void_total, 2),
                "Ô rỗng nét chéo X",
            ),
        ]:
            sr = len(rows) + 1
            merges.append(f"A{sr}:E{sr}")
            merges.append(f"H{sr}:I{sr}")
            rows.append(
                (
                    [
                        Cell.text(lbl, 9),
                        Cell.blank(9),
                        Cell.blank(9),
                        Cell.blank(9),
                        Cell.blank(9),
                        Cell.formula_num(form, val, 10),
                        Cell.blank(9),
                        Cell.text(note, 9),
                        Cell.blank(9),
                    ],
                    22,
                )
            )
    return ("THONG KE DIEN TICH", rows, [9, 15, 10, 38, 18, 13, 11, 15, 36], merges, 3, True)


def build_door_schedule_sheet(floors: List[Dict[str, Any]]) -> tuple:
    rows: List[Tuple[List[Cell], Optional[float]]] = []
    merges: List[str] = ["A1:J1"]
    rows.append(([Cell.text("BẢNG THỐNG KÊ CỬA ĐI, CỬA SỔ & VÁCH KÍNH", 5)] + [Cell.blank(5)] * 9, 26))
    hdrs = [
        "STT",
        "TẦNG",
        "MÃ Ô MỞ",
        "MÃ CỬA",
        "NHÓM",
        "LOẠI CỬA",
        "SỐ\nCÁNH",
        "RỘNG Ô MỞ\n(mm)",
        "THÔNG THỦY\n(mm)",
        "CAO\n(mm)",
    ]
    rows.append(([Cell.text(h, 4) for h in hdrs], 26))

    okind_map = {
        "single_swing_door": "Cửa đi mở quay 1 cánh",
        "double_swing_door": "Cửa đi mở quay 2 cánh",
        "sliding_or_folding_door": "Cửa đi trượt / xếp trượt",
        "window": "Cửa sổ",
        "glazing_partition": "Vách kính cố định",
    }
    stt = 0
    first_r: Optional[int] = None
    last_r: Optional[int] = None
    c_cd = c_cs = c_vk = 0
    for fl in floors:
        ops = fl.get("openings", [])
        if not ops:
            continue
        fl_label = str(fl.get("floor_label", ""))
        sheet_ref = str(fl.get("sheet_ref", ""))
        sec_r = len(rows) + 1
        merges.append(f"B{sec_r}:J{sec_r}")
        rows.append(
            ([Cell.text(sheet_ref, 6), Cell.text(f"{fl_label.upper()} ({len(ops)} bộ)", 8)] + [Cell.blank(8)] * 8, 20)
        )
        for op in ops:
            stt += 1
            ok = op.get("opening_kind") or ""
            dm = op.get("door_metrics") or {}
            da = op.get("door_assembly") or {}
            if ok == "window":
                grp = "Cửa sổ"
                c_cs += 1
            elif ok == "glazing_partition":
                grp = "Vách kính"
                c_vk += 1
            else:
                grp = "Cửa đi"
                c_cd += 1
            mark = op.get("project_mark") or op.get("official_mark") or "Chờ gắn mã"
            leaf = da.get("leaf_count")
            w_mm = dm.get("opening_width_mm") or op.get("width_mm")
            clr = dm.get("clear_width_mm")
            h_mm = da.get("overall_height_mm") or op.get("height_mm")
            rows.append(
                (
                    [
                        Cell.integer(stt, 1),
                        Cell.text(fl_label, 1),
                        Cell.text(op.get("opening_id", ""), 1),
                        Cell.text(mark, 13 if mark == "Chờ gắn mã" else 1),
                        Cell.text(grp, 1),
                        Cell.text(okind_map.get(ok, ok), 0),
                        Cell.integer(int(leaf), 1) if leaf is not None else Cell.blank(1),
                        Cell.num(round(float(w_mm), 0), 3) if w_mm is not None else Cell.blank(3),
                        Cell.num(round(float(clr), 0), 3) if clr is not None else Cell.blank(3),
                        Cell.num(round(float(h_mm), 0), 3) if h_mm is not None else Cell.blank(1),
                    ],
                    18,
                )
            )
            if first_r is None:
                first_r = len(rows)
            last_r = len(rows)

    if first_r is not None and last_r is not None:
        rows.append(([Cell.blank(14)] * 10, 8))
        for lbl, grp_filter, cnt in [
            ("TỔNG SỐ CỬA ĐI", "Cửa đi", c_cd),
            ("TỔNG SỐ CỬA SỔ", "Cửa sổ", c_cs),
            ("TỔNG SỐ VÁCH KÍNH", "Vách kính", c_vk),
        ]:
            sr = len(rows) + 1
            merges.append(f"A{sr}:F{sr}")
            merges.append(f"H{sr}:J{sr}")
            rows.append(
                (
                    [
                        Cell.text(lbl, 9),
                        Cell.blank(9),
                        Cell.blank(9),
                        Cell.blank(9),
                        Cell.blank(9),
                        Cell.blank(9),
                        Cell.formula_num(f'COUNTIF(E{first_r}:E{last_r},"{grp_filter}")', cnt, 11),
                        Cell.text("bộ", 9),
                        Cell.blank(9),
                        Cell.blank(9),
                    ],
                    20,
                )
            )
        sr = len(rows) + 1
        merges.append(f"A{sr}:F{sr}")
        merges.append(f"H{sr}:J{sr}")
        rows.append(
            (
                [
                    Cell.text("TỔNG CỘNG TOÀN CÔNG TRÌNH", 9),
                    Cell.blank(9),
                    Cell.blank(9),
                    Cell.blank(9),
                    Cell.blank(9),
                    Cell.blank(9),
                    Cell.formula_num(f"COUNT(A{first_r}:A{last_r})", stt, 11),
                    Cell.text("bộ", 9),
                    Cell.blank(9),
                    Cell.blank(9),
                ],
                22,
            )
        )
    return ("THONG KE CUA", rows, [9, 15, 11, 14, 13, 28, 9, 14, 14, 11], merges, 2, True)


def build_traceability_appendix_sheet(traceability_rows: List[Dict[str, Any]]) -> tuple:
    """Isolated technical provenance sheet (`PHU LUC TRUY VET`): handles, coordinates, hashes, commits."""
    rows: List[Tuple[List[Cell], Optional[float]]] = []
    merges: List[str] = ["A1:F1"]
    rows.append(([Cell.text("PHỤ LỤC TRUY VẾT KỸ THUẬT (KHÔNG TRỘN VÀO BẢNG IN CHÍNH)", 5)] + [Cell.blank(5)] * 5, 24))
    hdrs = ["NHÓM", "MÃ ĐỐI TƯỢNG", "NGUỒN / HANDLE", "TỌA ĐỘ / THÔNG SỐ", "TRẠNG THÁI", "GHI CHÚ"]
    rows.append(([Cell.text(h, 4) for h in hdrs], 22))
    for item in traceability_rows:
        rows.append(
            (
                [
                    Cell.text(item.get("category", ""), 1),
                    Cell.text(item.get("code", ""), 1),
                    Cell.text(item.get("source_ref", ""), 0),
                    Cell.text(item.get("coordinates_or_metric", ""), 0),
                    Cell.text(item.get("status", ""), 1),
                    Cell.text(item.get("note", ""), 0),
                ],
                19,
            )
        )
    return ("PHU LUC TRUY VET", rows, [18, 16, 28, 32, 16, 36], merges, 2, True)


def export_register_workbook(
    payload: Dict[str, Any],
    out_path: Path,
    preset: str = "full_bim",
    rev: str = "00",
) -> Dict[str, Any]:
    sheets = [
        build_drawing_register_sheet(
            groups=payload.get("drawing_groups", []),
            preset=preset,
            project_code=str(payload.get("project_code", "PRJ")),
            phase_code=str(payload.get("phase_code", "TKKT")),
            discipline_code=str(payload.get("discipline_code", "A")),
            default_rev=rev,
        ),
        build_area_schedule_sheet(payload.get("floors", [])),
        build_door_schedule_sheet(payload.get("floors", [])),
        build_traceability_appendix_sheet(payload.get("traceability", [])),
    ]
    write_clean_xlsx(out_path, sheets)
    return {
        "output_xlsx": str(out_path),
        "preset": preset,
        "rev": rev,
        "sheets": [s[0] for s in sheets],
        "generated_utc": datetime.datetime.now(datetime.timezone.utc).isoformat(),
    }


def main() -> int:
    ap = argparse.ArgumentParser(description="Export print-ready BIM Drawing Register & Schedules (3 presets + REV).")
    ap.add_argument("--input", required=True, help="Path to structured JSON payload.")
    ap.add_argument("--out", required=True, help="Output .xlsx path.")
    ap.add_argument("--preset", choices=list(PRESET_HEADERS.keys()), default="full_bim")
    ap.add_argument("--rev", default="00", help="Default revision code (e.g. 00, 01, Rev00).")
    ap.add_argument("--scan-folder", default=None, help="Optional project folder to auto-discover existing templates/reports.")
    args = ap.parse_args()

    payload = json.loads(Path(args.input).read_text(encoding="utf-8"))
    discovered = discover_project_template(Path(args.scan_folder)) if args.scan_folder else None
    result = export_register_workbook(payload, Path(args.out), preset=args.preset, rev=args.rev)
    if discovered is not None:
        result["discovered_project_template"] = discovered
    print(json.dumps(result, ensure_ascii=False, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
