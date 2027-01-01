#!/usr/bin/env python3
"""
Zero-dependency OOXML Excel (.xlsx with live formulas) + JSON + CSV + AutoCAD Table exporter
and MCP re-import governance verifier for MCP_AutoCAD v0.3.0-alpha.6.

P0.1 Governance Guarantees:
  1. Machine-generated source fields (`Nguồn đo gốc`, `Mã khóa đo & ranh`, `Trạng thái ranh gốc`,
     `Trạng thái trùng tường`) are STRICTLY separated from manual replacement & approval columns.
     Editing display labels (`G`/`K` on Phong or `E`/`F` on Tuong_HoanThien) CANNOT legitimize
     estimated or merged quantities into confirmed totals!
  2. Missing `measurement_kind` defaults to `"unknown"` (BLOCKED), NEVER `"direct_measurement"`.
  3. Negative numbers, non-positive heights (`<= 0`), blank opening deductions, and opening
     deductions exceeding wall area (`L*H > I*K`) emit explicit `"LỖI: ..."` indicators and block
     category totals (NO silent `MAX(0, ...)` clamping!). Explicit `0` is allowed when zero openings exist.
  4. Confirmed totals and pending-review totals are strictly separated; every confirmed total
     explicitly displays `Số dòng đủ điều kiện` (`=COUNT(...)` / `=COUNTIFS(...)`) so 0 eligible
     rows is never misread as 0 real physical quantity.
  5. Built-in `--verify-excel <xlsx> --source-json <report.json>` re-import audit verifies that
     read-only machine columns and `boundary_hash` have not been tampered with or invalidated by
     geometry edits.

Usage:
  python scripts/export_takeoff_excel.py --input recognition_report.json --out-dir out/ --prefix plan_pass_a
  python scripts/export_takeoff_excel.py --verify-excel edited.xlsx --source-json recognition_report.json
"""

import argparse
import csv
import datetime
import json
import os
import sys
import xml.etree.ElementTree as ET
import zipfile
from typing import Optional
from xml.sax.saxutils import escape

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
try:
    from sync_resolved_model import format_door_mark_display
except ImportError:
    def format_door_mark_display(op: dict):
        ms = (op.get("mark_status") or "").strip().lower()
        pm = (op.get("project_mark") or "").strip()
        ok = ms in ("matched", "verified", "dossier_verified", "architect_confirmed") and bool(pm)
        if ok:
            return (pm, True)
        if ms == "conflict" and pm:
            return (f"Xung đột ({pm})", False)
        if op.get("is_rough_candidate"):
            return ("Chưa xác nhận (ô mở)", False)
        return ("Chưa có mã (chờ KTS)", False)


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
# 10 = Editable input cell (light sky #EEF6FF)
# 11 = Read-only machine audit cell (light grey #F2F2F2)
# 12 = Error / Excluded highlight (soft red #FCE4D6)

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
  <fills count="10">
    <fill><patternFill patternType="none"/></fill>
    <fill><patternFill patternType="gray125"/></fill>
    <fill><patternFill patternType="solid"><fgColor rgb="FF1F4E78"/><bgColor indexed="64"/></patternFill></fill>
    <fill><patternFill patternType="solid"><fgColor rgb="FFD9E1F2"/><bgColor indexed="64"/></patternFill></fill>
    <fill><patternFill patternType="solid"><fgColor rgb="FFEDF2F8"/><bgColor indexed="64"/></patternFill></fill>
    <fill><patternFill patternType="solid"><fgColor rgb="FFFFF2CC"/><bgColor indexed="64"/></patternFill></fill>
    <fill><patternFill patternType="solid"><fgColor rgb="FFE2EFDA"/><bgColor indexed="64"/></patternFill></fill>
    <fill><patternFill patternType="solid"><fgColor rgb="FFEEF6FF"/><bgColor indexed="64"/></patternFill></fill>
    <fill><patternFill patternType="solid"><fgColor rgb="FFF2F2F2"/><bgColor indexed="64"/></patternFill></fill>
    <fill><patternFill patternType="solid"><fgColor rgb="FFFCE4D6"/><bgColor indexed="64"/></patternFill></fill>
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
  <cellXfs count="13">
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
    <xf numFmtId="0" fontId="0" fillId="7" borderId="1" applyFont="1" applyFill="1" applyBorder="1" applyAlignment="1"><alignment horizontal="center" vertical="center" wrapText="1"/></xf>
    <xf numFmtId="0" fontId="0" fillId="8" borderId="1" applyFont="1" applyFill="1" applyBorder="1" applyAlignment="1"><alignment vertical="center" wrapText="1"/></xf>
    <xf numFmtId="0" fontId="0" fillId="9" borderId="1" applyFont="1" applyFill="1" applyBorder="1" applyAlignment="1"><alignment vertical="center" wrapText="1"/></xf>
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
        height_attr = ' ht="24" customHeight="1"' if r_idx == 1 else (' ht="28" customHeight="1"' if r_idx == 2 else "")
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
        "wall_enclosed": "Ranh kín (tường / vách kính / cửa)",
        "enclosed_walls_and_doors": "Ranh kín (tường / vách kính / cửa)",
        "open_plan_bay_subdivision": "Không gian mở (chia lưới trục cột - giả định)",
        "semi_open_boundary": "Không gian bán mở (khép dây cung biên ngoài - giả định)",
        "exterior_yard_boundary": "Ranh sân / ngoài trời",
    }.get(bk, bk or "Không rõ loại ranh")


def space_category_vi(sc: str) -> str:
    return {
        "room": "Phòng",
        "functional_zone": "Vùng chức năng",
        "balcony_terrace": "Ban công / Lô gia / Sân",
        "stair_void": "Ô thang",
        "void": "Thông tầng",
        "skylight_void": "Giếng trời",
        "open_void": "Khoảng trống",
        "glass_roof": "Mái kính",
        "built_in_fixture": "Vật dụng / Tủ",
        "merged_needs_review": "Vùng gộp / cần kiểm tra",
    }.get(sc, "Chưa phân loại")


def _format_grid_cell_mm(grid_cell_mm) -> Optional[str]:
    if grid_cell_mm is None or grid_cell_mm == "":
        return None
    try:
        v = float(grid_cell_mm)
    except Exception:
        return None
    if v <= 0.0:
        return None
    if abs(v - round(v)) < 1e-6:
        return f"{int(round(v))}mm"
    return f"{v:.1f}mm"


def _resolve_space_grid_cell_mm(sp: dict, report: dict) -> Optional[float]:
    raw = sp.get("grid_cell_mm") if sp.get("grid_cell_mm") is not None else report.get("grid_cell_mm")
    if raw is None or raw == "":
        return None
    try:
        v = float(raw)
        return v if v > 0.0 else None
    except Exception:
        return None


def _resolve_report_grid_cell_mm(report: dict) -> Optional[float]:
    raw = report.get("grid_cell_mm")
    if raw is not None and raw != "":
        try:
            v = float(raw)
            if v > 0.0:
                return v
        except Exception:
            pass
    for sp in (report.get("spaces") or []):
        sg = sp.get("grid_cell_mm")
        if sg is not None and sg != "":
            try:
                v = float(sg)
                if v > 0.0:
                    return v
            except Exception:
                pass
    return None


def measurement_kind_vi(mk: str, grid_cell_mm=None) -> str:
    """NEVER default missing/unknown measurement_kind to DirectMeasurement, and NEVER hardcode 25mm!"""
    key = (mk or "unknown").strip().lower()
    if key == "grid_estimate":
        res_str = _format_grid_cell_mm(grid_cell_mm)
        if res_str:
            return f"Ước lượng (lưới {res_str})"
        return "Ước lượng theo lưới, chưa có độ phân giải"
    return {
        "direct_measurement": "Đo trực tiếp",
        "heuristic_estimate": "Ước lượng (suy đoán / giới hạn ngưỡng)",
        "open_boundary_estimate": "Ước lượng (ranh mở)",
        "bbox_fallback_estimate": "Ước lượng (bbox fallback — chặn BOQ)",
        "unknown": "Chưa rõ nguồn đo (chặn)",
    }.get(key, "Chưa rõ nguồn đo (chặn)")


def wall_overlap_vi(status: str) -> str:
    return {
        "unique": "Hợp lệ (duy nhất)",
        "exact_duplicate_excluded": "TRÙNG — LOẠI TRỪ",
        "overlap_conflict_needs_review": "XUNG ĐỘT GIAO — CHẶN",
    }.get(status or "unknown", "Chưa kiểm tra trùng (chặn)")


def opening_kind_vi(ok: str) -> str:
    return {
        "single_swing_door": "Cửa đi mở quay 1 cánh",
        "double_swing_door": "Cửa đi mở quay 2 cánh",
        "sliding_door": "Cửa đi lùa / xếp trượt",
        "sliding_or_folding_door": "Cửa đi lùa / xếp trượt",
        "glass_sliding_door": "Cửa đi kính lùa",
        "pocket_door": "Cửa lùa âm tường / Pocket door",
        "glazing_partition": "Vách kính cố định",
        "sanitary_shower_partition": "Vách kính phòng tắm / Shower",
        "window": "Cửa sổ",
        "cased_opening": "Ô thông tường / Cased opening",
        "unclassified_opening": "Ô mở chưa xác định",
    }.get(ok, ok or "Ô mở chưa xác định")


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
    }.get(fk, fk or "Vật dụng chưa phân loại")


def format_path(prov: dict) -> str:
    if not prov:
        return ""
    p = prov.get("block_instance_path") or []
    if p:
        return " -> ".join(p)
    return prov.get("handle", "")


def format_wall_segments(w: dict) -> str:
    refs = w.get("source_segment_refs") or []
    if refs:
        parts = []
        seen = set()
        for r in refs:
            tok = f'{r.get("handle", "")}#seg{r.get("segment_index", 0)}({r.get("layer", "")})'
            if tok not in seen:
                seen.add(tok)
                parts.append(tok)
        return ", ".join(parts)
    handles = []
    seen_h = set()
    prov = w.get("provenance") or {}
    for cand in (
        w.get("source_handles") or [],
        prov.get("source_handles") or [],
        [prov.get("handle"), prov.get("source_entity_handle")],
        [ev.get("handle") for ev in (w.get("source_evidence") or []) if isinstance(ev, dict)],
    ):
        for h in cand:
            hs = str(h or "").strip()
            if hs and hs not in seen_h:
                seen_h.add(hs)
                handles.append(hs)
    return ", ".join(handles)


def build_takeoff_sheets(payload: dict, meta: dict):
    """Build the 6 required sheets with P0.1/P0.2 anti-tamper governance & strict validation formulas."""
    report = payload.get("report", payload)
    dwg_name = meta.get("dwg_label") or report.get("source_drawing_name") or payload.get("source_drawing_name") or "N/A"
    floor_label = report.get("floor_label") or meta.get("floor_label") or "Chưa gắn nhãn tầng"
    option_label = report.get("option_label") or meta.get("option_label") or "Mặc định"
    blind = report.get("blind_stats") or report.get("blind_filter") or {}
    blind_active = bool(blind.get("blind_mode_active", False))
    block_stripped = bool(blind.get("block_names_stripped", False))

    if blind_active and block_stripped:
        pass_banner = "[LƯỢT B-STRICT - ẨN TÊN PHÒNG + ẨN TÊN BLOCK]"
    elif blind_active:
        pass_banner = "[LƯỢT B - ẨN TÊN PHÒNG]"
    else:
        pass_banner = "[LƯỢT A - ĐẦY ĐỦ]"

    let_layer_banner = report.get("data_layer") or meta.get("data_layer") or "raw_model"
    snap_rev = report.get("snapshot_revision") or meta.get("snapshot_revision") or "rev-0"
    excluded_els = report.get("excluded_elements") or []
    change_log = report.get("change_log") or []

    spaces = report.get("spaces") or []
    openings = report.get("openings") or []
    fixtures = report.get("fixtures") or []
    walls = report.get("walls") or []
    columns = report.get("columns") or []
    needs_conf = report.get("needs_confirmation") or []

    space_name_map = {
        sp["space_id"]: f'{sp["space_id"]} ({sp.get("proposed_function") or sp.get("existing_name") or "Chưa xác định"})'
        for sp in spaces
    }

    # -------------------------------------------------------------------------
    # Sheet 1: Phong (22 columns A..V)
    # P0.1 ANTI-TAMPER ARCHITECTURE:
    #   Read-only machine columns: F (category), G (source measurement kind), H (machine area),
    #                              J (machine lock key DIR|hash / EST|hash / MRG|hash), K (machine boundary state)
    #   Manual review / replacement columns: L (verified replacement area), M (evidence / boundary ref),
    #                              N (unit = "m²"), O (approver), P (timestamp), Q (approval state),
    #                              R (split/boundary confirmation required for non-DIR)
    #   Result column S: Editing ONLY G/K CANNOT unlock machine estimate H!
    # -------------------------------------------------------------------------
    phong_headers = [
        "Tầng",                                  # A
        "Phương án",                             # B
        "Mã vùng",                               # C
        "Tên hiện có (DWG)",                     # D
        "Công năng đề xuất",                     # E
        "Phân loại không gian [máy]",            # F
        "Nguồn đo gốc [máy - chỉ đọc]",          # G
        "DT phân khu máy (m²)",                  # H
        "Chu vi (m)",                            # I
        "Mã khóa đo & ranh [máy - chỉ đọc]",     # J
        "Trạng thái ranh gốc [máy - chỉ đọc]",   # K
        "Số đo thay thế đã kiểm chứng (m²)",     # L (manual input)
        "Bằng chứng / Mã đường bao duyệt",       # M (manual input)
        "Đơn vị xác nhận",                       # N (manual input: "m²")
        "Người duyệt",                           # O (manual input)
        "Thời điểm duyệt",                       # P (manual input)
        "Trạng thái duyệt",                      # Q ("Chờ duyệt" / "Đã duyệt")
        "Xác nhận tách/duyệt ranh",              # R ("Đã tách/duyệt ranh" for EST/MRG)
        "DT phân khu đủ điều kiện đã duyệt (m²)",# S (live anti-tamper formula)
        "Tin cậy mô hình",                       # T
        "Loại ranh, Bằng chứng & Xung đột",      # U
        "Handles nguồn & File DWG",              # V
        "Phân loại ranh (P0.6)",                 # W
        "Bằng chứng nguồn đầy đủ (P0.3)",        # X
    ]
    phong_rows = [
        [Cell.text(f"BẢNG PHÂN KHU KHÔNG GIAN (P0.1 CHỐNG ĐỔI NHÃN HỢP THỨC HÓA ƯỚC LƯỢNG) — {floor_label} ({option_label}) {pass_banner}", 2)]
        + [Cell.blank(2) for _ in range(len(phong_headers) - 1)],
        [Cell.text(h, 1) for h in phong_headers],
    ]
    phong_csv = [phong_headers]
    phong_data_start = 3
    total_area_sum = 0.0
    total_perim_sum = 0.0
    est_room_sum = 0.0
    est_other_sum = 0.0
    merged_sum = 0.0

    for idx_sp, sp in enumerate(spaces):
        r = phong_data_start + idx_sp
        bk = sp.get("boundary_kind", "")
        sc = sp.get("space_category", "unknown")
        mk = sp.get("measurement_kind") or "unknown"
        code = sp.get("proposed_function_code", "")
        bhash = sp.get("boundary_hash") or "nohash"
        sc_vi = space_category_vi(sc)
        sp_grid_mm = _resolve_space_grid_cell_mm(sp, report)
        mk_vi = measurement_kind_vi(mk, sp_grid_mm)

        is_merged = (sc == "merged_needs_review" or code == "vung_gop_can_kiem_tra")
        is_open = bk in ("open_plan_bay_subdivision", "semi_open_boundary")
        is_bbox_fb = (sp.get("geometry_source") == "bbox_fallback_estimate" or mk == "bbox_fallback_estimate")
        has_arch_conflict = bool(sp.get("has_unresolved_conflict") or sp.get("architectural_conflicts") or sp.get("conflict_evidences"))
        is_design_prop = str(sp.get("data_origin") or "").strip().lower() == "design_proposal"
        if has_arch_conflict:
            orig_bstate = "Xung đột kiến trúc — khóa duyệt"
            lock_key = f"BLK|CONFLICT|{bhash}"
        elif is_merged:
            orig_bstate = "Vùng gộp / cần kiểm tra"
            lock_key = f"MRG|{bhash}"
        elif is_bbox_fb:
            orig_bstate = "Ước lượng bbox (chặn BOQ)"
            lock_key = f"EST|BBOX|{bhash}"
        elif code == "chua_xac_dinh":
            orig_bstate = "Chưa xác định"
            lock_key = f"EST|{bhash}"
        elif is_open:
            orig_bstate = "Ranh mở giả định"
            lock_key = f"EST|{bhash}"
        elif mk == "direct_measurement" and bk == "wall_enclosed":
            orig_bstate = "Ranh kín (đề xuất dự thảo)" if is_design_prop else "Ranh kín"
            lock_key = f"DIR|{bhash}"
        else:
            orig_bstate = "Ranh kín (lưới ước lượng)"
            lock_key = f"EST|{bhash}"

        area = round(float(sp.get("net_plan_area_m2", sp.get("area_m2", 0.0))), 2)
        gross_a = sp.get("gross_envelope_area_m2")
        excl_a = sp.get("excluded_holes_area_m2")
        fin_a = sp.get("finish_floor_area_m2")
        perim = round(float(sp.get("perimeter_m", 0.0)), 2)
        conf = round(float(sp.get("confidence", 0.0)), 2)
        total_area_sum += area
        total_perim_sum += perim
        if sc_vi == "Vùng gộp / cần kiểm tra":
            merged_sum += area
        elif sc_vi == "Phòng":
            est_room_sum += area
        else:
            est_other_sum += area

        # STRICT P0.1 FORMULA:
        # 1) Block negative/zero replacement L <= 0 with explicit "LỖI: ..."
        # 2) Manual replacement path: requires Q="Đã duyệt", numeric L>0, evidence M, unit N="m²",
        #    approver O, timestamp P, AND (if original lock J is NOT "DIR|", requires R="Đã tách/duyệt ranh")
        # 3) Machine direct path: ONLY if Q="Đã duyệt", L is blank, J starts with "DIR|",
        #    G="Đo trực tiếp", K="Ranh kín", F<>"Vùng gộp / cần kiểm tra", approver O & timestamp P filled!
        # -> Editing ONLY G and K on an estimated/merged row leaves S="" (BLANK)!
        elig_formula = (
            f'IF(AND(ISNUMBER(L{r}),L{r}<=0),"LỖI: Số đo thay thế <= 0",'
            f'IF(AND(Q{r}="Đã duyệt",ISNUMBER(L{r}),L{r}>0,LEN(TRIM(M{r}))>0,N{r}="m²",LEN(TRIM(O{r}))>0,LEN(TRIM(P{r}))>0,'
            f'OR(LEFT(J{r},4)="DIR|",R{r}="Đã tách/duyệt ranh")),L{r},'
            f'IF(AND(Q{r}="Đã duyệt",L{r}="",LEFT(J{r},4)="DIR|",G{r}="Đo trực tiếp",K{r}="Ranh kín",'
            f'F{r}<>"Vùng gộp / cần kiểm tra",LEN(TRIM(O{r}))>0,LEN(TRIM(P{r}))>0,ISNUMBER(H{r}),H{r}>0),H{r},"")))'
        )

        ev_list = list(sp.get("evidence") or [])
        conflicts = sp.get("conflict_evidences") or []
        if conflicts:
            ev_list.insert(0, "XUNG ĐỘT: " + " vs ".join(conflicts))
        poly_pts = sp.get("boundary_polygon") or []
        holes = sp.get("boundary_holes") or []
        poly_a = sp.get("polygon_area_m2")
        extra_area_parts = []
        if gross_a is not None and excl_a is not None and float(excl_a) > 0.001:
            extra_area_parts.append(f"Bao={float(gross_a):.2f} - Lỗ={float(excl_a):.2f} = Net={area:.2f} m²")
        if fin_a is not None:
            extra_area_parts.append(f"DT lát hoàn thiện tách riêng={float(fin_a):.2f} m²")
        if is_bbox_fb:
            extra_area_parts.append("BBOX FALLBACK — CHẶN BOQ")
        extra_area_str = ("; " + "; ".join(extra_area_parts)) if extra_area_parts else ""
        poly_note = (
            f"{boundary_kind_vi(bk)} ({len(poly_pts)} đỉnh, {len(holes)} lỗ, DT polygon={poly_a:.2f} m²{extra_area_str})"
            if poly_a is not None
            else f"{boundary_kind_vi(bk)}{extra_area_str}"
        )
        ev_strs = [
            (f"{x.get('sheet_id') or x.get('sheet') or ''}:{x.get('handle') or x.get('source_handle') or ''}".strip(":") if isinstance(x, dict) else str(x))
            for x in ev_list
        ]
        unc_txt = "; ".join(str(u) for u in (sp.get("uncertainties") or []))
        ev_full = f"{poly_note} | {'; '.join(s for s in ev_strs if s)}" + (f" | Chưa rõ: {unc_txt}" if unc_txt else "")
        src_full = f'{", ".join(sp.get("source_handles") or [])} [{dwg_name}]'

        sbk_p06 = sp.get("space_boundary_kind") or ""
        # Always write full lossless source_evidence list (never truncated)
        prov_sum_p03 = "; ".join(
            (
                f"{e.get('sheet_id') or ''}:{(e.get('instance_path') + '/') if (e.get('instance_path') and e.get('instance_path') not in str(e.get('handle') or '')) else ''}{e.get('handle') or ''}"
            ).strip(":")
            for e in (sp.get("source_evidence") or [])
            if isinstance(e, dict) and (e.get("handle") or e.get("sheet_id"))
        ) or (sp.get("provenance_summary") or "")
        # NEVER emit AI-invented room names into Phong!D ("Tên hiện có") for design_proposal spaces!
        if is_design_prop:
            parent_lbl = str(sp.get("parent_existing_label") or "").strip()
            parent_h = str(sp.get("parent_existing_label_handle") or "").strip()
            if parent_lbl:
                existing_name_cell = f"(Đề xuất tách từ: {parent_lbl}" + (f" [{parent_h}]" if parent_h else "") + ")"
            else:
                existing_name_cell = "(Đề xuất mới — không có tên hiện trạng)"
        else:
            existing_name_cell = sp.get("existing_name") or ""
        q_default_lbl = "Xung đột kiến trúc — khóa duyệt" if has_arch_conflict else "Chờ duyệt"
        phong_rows.append([
            Cell.text(floor_label, 0),
            Cell.text(option_label, 0),
            Cell.text(sp.get("space_id", ""), 0),
            Cell.text(existing_name_cell, 0),
            Cell.text(sp.get("proposed_function", ""), 0),
            Cell.text(sc_vi, 12 if (is_merged or has_arch_conflict) else 11),
            Cell.text(mk_vi, 9 if mk_vi == "Đo trực tiếp" else 11),
            Cell.num(area, 3),
            Cell.num(perim, 3),
            Cell.text(lock_key, 12 if has_arch_conflict else 11),
            Cell.text(orig_bstate, 12 if (is_merged or has_arch_conflict) else 11),
            Cell.blank(10),  # L: verified replacement area
            Cell.blank(10),  # M: boundary/evidence ref
            Cell.blank(10),  # N: unit ("m²")
            Cell.blank(10),  # O: approver
            Cell.blank(10),  # P: timestamp
            Cell.text(q_default_lbl, 12 if has_arch_conflict else 8),  # Q: approval status
            Cell.blank(10),  # R: split/boundary confirmation
            Cell.formula_text(elig_formula, "", 9),  # S: eligible confirmed area
            Cell.num(conf, 3),
            Cell.text(ev_full, 0),
            Cell.text(src_full, 0),
            Cell.text(sbk_p06, 0),
            Cell.text(prov_sum_p03, 0),
        ])
        phong_csv.append([
            floor_label, option_label, sp.get("space_id", ""), existing_name_cell,
            sp.get("proposed_function", ""), sc_vi, mk_vi, f"{area:.2f}", f"{perim:.2f}",
            lock_key, orig_bstate, "", "", "", "", "", q_default_lbl, "", "",
            f"{conf:.2f}", ev_full, src_full, sbk_p06, prov_sum_p03,
        ])

    phong_data_end = max(phong_data_start, phong_data_start + len(spaces) - 1)
    if spaces:
        # Summary 1: Confirmed Approved Eligible Total + EXPLICIT Eligible Row Count!
        phong_rows.append([
            Cell.text("TỔNG DT PHÂN KHU ĐỦ ĐIỀU KIỆN ĐÃ DUYỆT (m²) — TÁCH BIỆT HOÀN TOÀN VỚI TỔNG CHỜ DUYỆT", 9),
            Cell.blank(9), Cell.blank(9), Cell.blank(9), Cell.blank(9),
            Cell.text("Đủ điều kiện", 9), Cell.text("Đã kiểm chứng", 9),
            Cell.blank(9), Cell.blank(9), Cell.blank(9), Cell.blank(9),
            Cell.blank(9), Cell.blank(9), Cell.text("m²", 9), Cell.blank(9), Cell.blank(9),
            Cell.text("Số dòng đủ ĐK:", 9),
            Cell.formula_num(f"COUNT(S{phong_data_start}:S{phong_data_end})", 0, 7),
            Cell.formula_num(
                f'IF(COUNTIF(S{phong_data_start}:S{phong_data_end},"LỖI*")>0,"LỖI: Có dòng nhập sai — chặn tổng",SUM(S{phong_data_start}:S{phong_data_end}))',
                0.0, 6
            ),
            Cell.blank(9),
            Cell.formula_text(
                f'IF(COUNTIF(S{phong_data_start}:S{phong_data_end},"LỖI*")>0,"CHẶN TỔNG DO LỖI NHẬP LIỆU",IF(COUNT(S{phong_data_start}:S{phong_data_end})=0,"Số dòng đủ điều kiện = 0 (KHÔNG hiểu là khối lượng thực = 0 m²)",COUNT(S{phong_data_start}:S{phong_data_end})&" dòng đủ điều kiện đã duyệt"))',
                "Số dòng đủ điều kiện = 0 (KHÔNG hiểu là khối lượng thực = 0 m²)", 9
            ),
            Cell.blank(9), Cell.blank(9), Cell.blank(9),
        ])
        # Summary 2: Pending Review Total (separate from confirmed total!)
        phong_rows.append([
            Cell.text("TỔNG DT PHÂN KHU CHỜ DUYỆT / THAM KHẢO MÁY (CHƯA ĐƯA VÀO KL ĐÃ DUYỆT) — m²", 8),
            Cell.blank(8), Cell.blank(8), Cell.blank(8), Cell.blank(8),
            Cell.text("Chờ duyệt", 8), Cell.text("Số đo máy", 8),
            Cell.formula_num(f'SUMIF(Q{phong_data_start}:Q{phong_data_end},"<>Đã duyệt",H{phong_data_start}:H{phong_data_end})', round(total_area_sum, 2), 6),
            Cell.formula_num(f"SUM(I{phong_data_start}:I{phong_data_end})", round(total_perim_sum, 2), 6),
            Cell.blank(8), Cell.blank(8), Cell.blank(8), Cell.blank(8), Cell.text("m² | m", 8),
            Cell.blank(8), Cell.blank(8), Cell.text("Số dòng chờ duyệt:", 8),
            Cell.formula_num(f'COUNTIF(Q{phong_data_start}:Q{phong_data_end},"<>Đã duyệt")', len(spaces), 7),
            Cell.blank(8), Cell.blank(8),
            Cell.text("Tách riêng khỏi tổng đã duyệt; không sử dụng làm khối lượng hoàn thiện sàn", 8),
            Cell.blank(8), Cell.blank(8), Cell.blank(8),
        ])
        # Summary 3: Breakdown by space category (Rooms vs Functional/Balcony/Stair vs Merged Excluded)
        phong_rows.append([
            Cell.text("PHÂN TÁCH THAM KHẢO MÁY — PHÒNG (m²) | VÙNG CN-BC-THANG (m²) | VÙNG GỘP LOẠI TRỪ (m²)", 5),
            Cell.blank(5), Cell.blank(5), Cell.blank(5), Cell.blank(5),
            Cell.text("Phòng (m²):", 5),
            Cell.formula_num(f'SUMIF(F{phong_data_start}:F{phong_data_end},"Phòng",H{phong_data_start}:H{phong_data_end})', round(est_room_sum, 2), 6),
            Cell.text("Vùng khác:", 5),
            Cell.formula_num(
                f'SUMIF(F{phong_data_start}:F{phong_data_end},"Vùng chức năng",H{phong_data_start}:H{phong_data_end})'
                f'+SUMIF(F{phong_data_start}:F{phong_data_end},"Ban công / Sân",H{phong_data_start}:H{phong_data_end})'
                f'+SUMIF(F{phong_data_start}:F{phong_data_end},"Ô thang",H{phong_data_start}:H{phong_data_end})',
                round(est_other_sum, 2), 6
            ),
            Cell.text("Vùng gộp loại trừ:", 12),
            Cell.formula_num(f'SUMIF(F{phong_data_start}:F{phong_data_end},"Vùng gộp / cần kiểm tra",H{phong_data_start}:H{phong_data_end})', round(merged_sum, 2), 6),
            Cell.blank(5), Cell.blank(5), Cell.blank(5), Cell.blank(5), Cell.blank(5),
            Cell.blank(5), Cell.blank(5), Cell.blank(5), Cell.blank(5),
            Cell.text("Tủ áo/hộc tủ tách sang sheet VatDung; vùng gộp yêu cầu tách ranh trước khi duyệt", 5),
            Cell.blank(5), Cell.blank(5), Cell.blank(5),
        ])

    # -------------------------------------------------------------------------
    # Sheet 2: Cua (P0.2 Separated DoorMetrics — NEVER conflate swing-arc bbox with frame_depth!)
    # Synced 1-to-1 with JSON `openings[].door_metrics` AND `autocad_tables[]` Door Table!
    # -------------------------------------------------------------------------
    cua_headers = [
        "Tầng",                                # A
        "Phương án",                           # B
        "Mã cửa gốc (xác minh)",               # C
        "Phân loại",                           # D
        "Nguồn đo gốc [máy]",                  # E
        "Số lượng (bộ)",                       # F
        "Rộng ô mở (mm)",                      # G (opening_width_mm)
        "Rộng thông thủy (mm)",                # H (clear_width_mm — blank if unverified)
        "Rộng cánh (mm)",                      # I (leaf_width_mm — blank if unverified)
        "Dày khung (mm)",                      # J (frame_depth_mm — NEVER swing-arc bbox or host wall!)
        "Dày tường chứa (mm)",                 # K (host_wall_thickness_mm — separate reference!)
        "Kích thước BBox Block (mm)",          # L (block_bbox_width x block_bbox_depth)
        "Cao cửa (mm - trống 2D)",             # M (manual input)
        "Block / Attributes nguồn",            # N
        "Phòng liên quan",                     # O
        "Tin cậy mô hình",                     # P
        "Trạng thái duyệt",                    # Q
        "DT ô cửa đủ điều kiện (m²)",          # R (formula using F * G * M / 1e6)
        "Định danh ổn định (Handle/Path)",     # S
        "Đường dẫn Block/Xref",                # T
        "File DWG nguồn",                      # U
        "Cấu tạo cửa chuẩn hóa (P0.2)",        # V
        "Bằng chứng nguồn đầy đủ (P0.3)",      # W
    ]
    cua_rows = [
        [Cell.text(f"BẢNG THỐNG KÊ CỬA ĐI & CỬA SỔ — {floor_label} ({option_label}) — P0.2 TÁCH Ô MỞ / THÔNG THỦY / CÁNH / KHUNG / BBOX", 2)]
        + [Cell.blank(2) for _ in range(len(cua_headers) - 1)],
        [Cell.text(h, 1) for h in cua_headers],
    ]
    cua_csv = [cua_headers]
    cua_start = 3
    for idx_op, op in enumerate(openings):
        r = cua_start + idx_op
        prov = op.get("provenance") or {}
        attrs = op.get("attributes") or {}
        attr_str = ", ".join(f"{k}={v}" for k, v in attrs.items())
        blk_src = prov.get("block_name") or "(Hình học rời)"
        if attr_str:
            blk_src = f"{blk_src} [{attr_str}]"
        linked = ", ".join(space_name_map.get(sid, sid) for sid in (op.get("adjacent_space_ids") or []))
        mk = op.get("measurement_kind") or "unknown"
        mk_vi = measurement_kind_vi(mk)
        dm = op.get("door_metrics") or {}
        opening_w = dm.get("opening_width_mm")
        if opening_w is None:
            opening_w = float(op.get("width_mm", 0.0))
        opening_w = round(float(opening_w), 1)
        clear_w = round(float(dm["clear_width_mm"]), 1) if dm.get("clear_width_mm") is not None else None
        leaf_w = round(float(dm["leaf_width_mm"]), 1) if dm.get("leaf_width_mm") is not None else None
        frame_d = round(float(dm["frame_depth_mm"]), 1) if dm.get("frame_depth_mm") is not None else None
        host_wall_t = round(float(dm["host_wall_thickness_mm"]), 1) if dm.get("host_wall_thickness_mm") is not None else None
        bb_w = round(float(dm.get("block_bbox_width_mm") or op.get("width_mm", 0.0)), 1)
        bb_d = round(float(dm.get("block_bbox_depth_mm") or op.get("depth_mm", 0.0)), 1)
        bbox_str = f"{bb_w:.0f}x{bb_d:.0f}"
        h_mm = op.get("height_mm")
        conf = round(float(op.get("confidence", 0.0)), 2)
        verified_door_code, is_verified_mark = format_door_mark_display(op)
        da = op.get("door_assembly") or {}
        ms_l = str(op.get("mark_status") or "").strip().lower()
        ver_l = str(op.get("verification_status") or "").strip().lower()
        has_conflict = (
            ms_l == "conflict"
            or ver_l == "conflict"
            or bool(da.get("contradictions"))
            or bool(op.get("has_unresolved_conflict"))
            or "xung đột" in verified_door_code.lower()
        )
        if has_conflict:
            status = "Xung đột — khóa duyệt (chờ KTS chọn nguồn)"
        elif h_mm is None:
            status = "Chờ duyệt (thiếu chiều cao 2D)"
        else:
            status = "Chờ duyệt"
        area_formula = (
            f'IF(OR(AND(ISNUMBER(F{r}),F{r}<=0),AND(ISNUMBER(G{r}),G{r}<=0),AND(ISNUMBER(M{r}),M{r}<=0)),'
            f'"LỖI: Kích thước/SL <= 0",'
            f'IF(AND(OR(Q{r}="Đã duyệt",Q{r}="Đã xác nhận"),OR(LEFT(C{r},8)="Xung đột",ISNUMBER(SEARCH("xung đột",LOWER(C{r}))),ISNUMBER(SEARCH("xung đột",LOWER(V{r}))))),'
            f'"LỖI: Còn xung đột chưa giải quyết — khóa duyệt",'
            f'IF(AND(OR(Q{r}="Đã duyệt",Q{r}="Đã xác nhận"),E{r}="Đo trực tiếp",ISNUMBER(F{r}),ISNUMBER(G{r}),ISNUMBER(M{r})),'
            f'F{r}*G{r}*M{r}/1000000,"")))'
        )
        stid = op.get("stable_target_id") or {}
        op_id = str(op.get("opening_id") or "").strip()
        op_pid = str(op.get("persistent_id") or "").strip()
        h_raw = str(stid.get("handle") or prov.get("handle") or op.get("source_handle") or "").strip()
        if stid:
            stable_str = f"dwg:{stid.get('drawing_id','')}|rev:{stid.get('revision','')}|h:{h_raw}"
            if op_id:
                stable_str += f"|id:{op_id}"
        elif op_id and h_raw:
            stable_str = f"id:{op_id}|h:{h_raw}"
        elif op_pid:
            stable_str = f"pid:{op_pid}|h:{h_raw}" if h_raw else f"pid:{op_pid}"
        else:
            stable_str = h_raw or op_id

        da_parts = []
        if da.get("assembly_kind") and da.get("assembly_kind") != "unknown":
            da_parts.append(f"loại={da['assembly_kind']}")
        if da.get("leaf_count") is not None:
            da_parts.append(f"cánh={da['leaf_count']}")
        if da.get("operation_type") and da.get("operation_type") != "unknown":
            da_parts.append(f"mở={da['operation_type']}")
        if da.get("has_fixed_glazing") is not None:
            fg_s = "có" if da["has_fixed_glazing"] else "không"
            if da.get("fixed_glazing_width_mm") is not None:
                fg_s += f"({da['fixed_glazing_width_mm']:.0f}mm)"
            da_parts.append(f"kính_fix={fg_s}")
        if da.get("contradictions"):
            da_parts.append(f"xung đột={len(da['contradictions'])}")
        if da.get("sill_height_mm") is not None:
            da_parts.append(f"bậu={da['sill_height_mm']:.0f}mm")
        if da.get("fire_rated"):
            da_parts.append("chống_cháy")
        if da.get("spec_consistency_issues"):
            da_parts.append("CẢNH_BÁO=" + ";".join(da["spec_consistency_issues"][:2]))
        da_str = " | ".join(da_parts)
        op_prov_p03 = "; ".join(
            (
                f"{e.get('sheet_id') or ''}:{(e.get('instance_path') + '/') if (e.get('instance_path') and e.get('instance_path') not in str(e.get('handle') or '')) else ''}{e.get('handle') or ''}"
            ).strip(":")
            for e in (op.get("source_evidence") or [])
            if isinstance(e, dict) and (e.get("handle") or e.get("sheet_id"))
        ) or (op.get("provenance_summary") or "")

        cua_rows.append([
            Cell.text(floor_label, 0),
            Cell.text(option_label, 0),
            Cell.text(verified_door_code, 9 if is_verified_mark else 8),
            Cell.text(opening_kind_vi(op.get("opening_kind") or op.get("kind", "")), 0),
            Cell.text(mk_vi, 9 if mk_vi == "Đo trực tiếp" else 11),
            Cell.integer(1, 4),
            Cell.num(opening_w, 3),
            Cell.num(clear_w, 3) if clear_w is not None else Cell.blank(10),
            Cell.num(leaf_w, 3) if leaf_w is not None else Cell.blank(10),
            Cell.num(frame_d, 3) if frame_d is not None else Cell.blank(10),
            Cell.num(host_wall_t, 3) if host_wall_t is not None else Cell.blank(11),
            Cell.text(bbox_str, 0),
            Cell.num(h_mm, 3) if h_mm is not None else Cell.blank(10),
            Cell.text(blk_src, 0),
            Cell.text(linked, 0),
            Cell.num(conf, 3),
            Cell.text(status, 8),
            Cell.formula_text(area_formula, "", 9),
            Cell.text(stable_str, 0),
            Cell.text(format_path(prov), 0),
            Cell.text(dwg_name, 0),
            Cell.text(da_str, 12 if da.get("spec_consistency_issues") else 0),
            Cell.text(op_prov_p03, 0),
        ])
        cua_csv.append([
            floor_label, option_label, verified_door_code, opening_kind_vi(op.get("opening_kind") or op.get("kind", "")),
            mk_vi, "1", f"{opening_w:.1f}",
            "" if clear_w is None else f"{clear_w:.1f}",
            "" if leaf_w is None else f"{leaf_w:.1f}",
            "" if frame_d is None else f"{frame_d:.1f}",
            "" if host_wall_t is None else f"{host_wall_t:.1f}",
            bbox_str,
            "" if h_mm is None else f"{h_mm:.1f}",
            blk_src, linked, f"{conf:.2f}", status, "", stable_str, format_path(prov), dwg_name, da_str, op_prov_p03
        ])
    cua_end = max(cua_start, cua_start + len(openings) - 1)
    if openings:
        cua_rows.append([
            Cell.text("TỔNG SỐ LƯỢNG CỬA PHÁT HIỆN (bộ) & DT Ô CỬA ĐỦ ĐIỀU KIỆN (m²)", 5), Cell.blank(5), Cell.blank(5), Cell.blank(5),
            Cell.text("Tách riêng bộ / m²", 5),
            Cell.formula_num(f"SUM(F{cua_start}:F{cua_end})", len(openings), 7),
            Cell.blank(5), Cell.blank(5), Cell.blank(5), Cell.blank(5), Cell.blank(5), Cell.blank(5), Cell.blank(5), Cell.blank(5),
            Cell.text("Số dòng đủ ĐK:", 5),
            Cell.formula_num(f"COUNT(R{cua_start}:R{cua_end})", 0, 7),
            Cell.formula_text(
                f'IF(COUNT(R{cua_start}:R{cua_end})=0,"0 dòng đủ điều kiện",COUNT(R{cua_start}:R{cua_end})&" dòng đủ ĐK")',
                "0 dòng đủ điều kiện", 5
            ),
            Cell.formula_num(
                f'IF(COUNTIF(R{cua_start}:R{cua_end},"LỖI*")>0,"LỖI: Chặn tổng",SUM(R{cua_start}:R{cua_end}))',
                0.0, 6
            ),
            Cell.blank(5), Cell.blank(5), Cell.blank(5), Cell.blank(5), Cell.blank(5),
        ])

    # -------------------------------------------------------------------------
    # Sheet 3: VatDung
    # -------------------------------------------------------------------------
    vd_headers = [
        "Tầng", "Phương án", "Mã vật dụng", "Loại vật dụng", "Nhãn / Mô tả",
        "Số lượng", "Rộng (mm)", "Sâu (mm)", "Phòng chứa", "Cơ sở nhận diện (basis)",
        "Nguồn hình học", "Tin cậy mô hình", "Trạng thái nhận diện",
        "Handle nguồn", "Đường dẫn Block/Xref", "File DWG nguồn", "Tính hợp lý (P0.4)"
    ]
    vd_rows = [
        [Cell.text(f"BẢNG THỐNG KÊ VẬT DỤNG & THIẾT BỊ — {floor_label} ({option_label}) {pass_banner}", 2)]
        + [Cell.blank(2) for _ in range(len(vd_headers) - 1)],
        [Cell.text(h, 1) for h in vd_headers],
    ]
    vd_csv = [vd_headers]
    vd_start = 3
    for f in fixtures:
        prov = f.get("provenance") or {}
        bname = prov.get("block_name") or ""
        if bname.startswith("*U") or bname.startswith("A$C") or bname == "ANON_BLK":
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
        basis = f.get("detection_basis", "unknown")

        plaus_st = f.get("plausibility_status") or "plausible"
        plaus_style = 12 if plaus_st == "anomaly_high" else (8 if plaus_st == "needs_review" else 9)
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
            Cell.text(basis, 0),
            Cell.text(src_kind, 0),
            Cell.num(conf, 3),
            Cell.text(status, st_style),
            Cell.text(prov.get("handle", ""), 0),
            Cell.text(format_path(prov), 0),
            Cell.text(dwg_name, 0),
            Cell.text(plaus_st, plaus_style),
        ])
        vd_csv.append([
            floor_label, option_label, f.get("fixture_id", ""), fixture_kind_vi(f.get("category") or f.get("kind", "")),
            f.get("label", ""), "1", f"{w_mm:.1f}", f"{d_mm:.1f}", sp_disp, basis, src_kind,
            f"{conf:.2f}", status, prov.get("handle", ""), format_path(prov), dwg_name, plaus_st
        ])
    vd_end = max(vd_start, vd_start + len(fixtures) - 1)
    if fixtures:
        vd_rows.append([
            Cell.text("TỔNG SỐ LƯỢNG VẬT DỤNG / THIẾT BỊ", 5), Cell.blank(5), Cell.blank(5), Cell.blank(5), Cell.blank(5),
            Cell.formula_num(f"SUM(F{vd_start}:F{vd_end})", len(fixtures), 7),
            Cell.blank(5), Cell.blank(5), Cell.blank(5), Cell.blank(5), Cell.blank(5), Cell.blank(5), Cell.blank(5),
            Cell.blank(5), Cell.blank(5), Cell.blank(5), Cell.blank(5),
        ])

    # -------------------------------------------------------------------------
    # Sheet 4: Tuong_HoanThien (21 columns A..U)
    # P0.1 + P0.2 STRICT GOVERNANCE:
    #   - Machine lock key N (`DIR|UNIQUE`, `EST|UNIQUE`, `BLK|DUPLICATE`, `BLK|OVERLAP`, `EST|SPACE`)
    #   - Duplicate/overlap walls explicitly marked in F and excluded from BOTH 2D direct total & 3D volume!
    #   - NO `MAX(0, ...)` silent clamping! Explicit `"LỖI: ..."` for K<=0, L<0, L*H > I*K, J<=0!
    #   - Explicit `Số dòng đủ điều kiện` (`COUNTIFS`) on every confirmed summary row!
    # -------------------------------------------------------------------------
    th_headers = [
        "Tầng",                                        # A
        "Phương án",                                   # B
        "Mã cấu kiện",                                 # C
        "Hạng mục",                                    # D
        "Nguồn đo gốc [máy - chỉ đọc]",                # E
        "Kiểm tra trùng hình học [máy - chỉ đọc]",     # F
        "Chiều dài / Chu vi (m)",                      # G
        "Bề dày / Rộng (m)",                           # H
        "DT mặt bằng / Phân khu tham khảo (m²)",       # I
        "DT hoàn thiện thực đo (m² - tách khỏi I)",    # J (manual input)
        "Chiều cao (m - nhập bổ sung)",                # K (manual input)
        "DT trừ ô mở (m² - bắt buộc nhập, 0 nếu ko có)",# L (manual input)
        "Vật liệu hoàn thiện (nhập bổ sung)",          # M (manual input)
        "Mã khóa nguồn [máy - chỉ đọc]",               # N
        "Quy tắc / Công thức",                         # O
        "Đơn vị KL",                                   # P
        "Khối lượng đủ điều kiện đã duyệt",            # Q (live strict formula)
        "Trạng thái duyệt",                            # R ("Chờ duyệt" / "Đã duyệt")
        "Bằng chứng đo & Người duyệt",                 # S (manual input)
        "Handles & Đoạn nguồn (đủ 2 cạnh)",            # T
        "File DWG nguồn",                              # U
    ]
    th_rows = [
        [Cell.text(f"BẢNG BÓC TÁCH TƯỜNG, CỘT & HOÀN THIỆN (P0.1 + P0.2 CHỐNG TRÙNG & CHẶN LỖI) — {floor_label} ({option_label})", 2)]
        + [Cell.blank(2) for _ in range(len(th_headers) - 1)],
        [Cell.text(h, 1) for h in th_headers],
    ]
    th_csv = [th_headers]
    th_start = 3
    cur_r = th_start
    wall_len_direct = 0.0
    wall_fp_direct = 0.0
    wall_len_heur = 0.0
    wall_fp_heur = 0.0
    wall_len_blocked = 0.0
    wall_fp_blocked = 0.0
    col_fp_direct = 0.0

    # Walls
    wall_thresholds = report.get("wall_thresholds") or []
    thresh_fp_sum = 0.0
    for w in walls:
        mk = w.get("measurement_kind") or "unknown"
        ov = w.get("overlap_status") or "unique"
        mk_vi = measurement_kind_vi(mk)
        ov_vi = wall_overlap_vi(ov)
        len_m = round(float(w.get("length_mm", 0.0)) / 1000.0, 3)
        thk_m = round(float(w.get("thickness_mm", 0.0)) / 1000.0, 3)
        raw_fp = w.get("net_footprint_area_m2")
        if raw_fp is None:
            raw_fp = w.get("footprint_area_m2")
        fp_missing = raw_fp is None
        fp_m2 = round(float(raw_fp), 4) if not fp_missing else None
        area_basis = str(w.get("area_basis") or ("net_masonry_after_openings" if w.get("net_footprint_area_m2") is not None else "gross_wall_strip"))
        door_already_deducted = bool(w.get("door_already_deducted", False) or area_basis == "net_masonry_after_openings")

        if fp_missing:
            lock_key = "BLK|MISSING_AREA"
            row_st = 12
        elif ov == "exact_duplicate_excluded":
            lock_key = f'BLK|DUPLICATE|{w.get("duplicate_of_wall_id") or ""}'
            wall_len_blocked += len_m
            wall_fp_blocked += fp_m2
            row_st = 12
        elif ov == "overlap_conflict_needs_review":
            lock_key = "BLK|OVERLAP"
            wall_len_blocked += len_m
            wall_fp_blocked += fp_m2
            row_st = 12
        elif mk == "direct_measurement":
            lock_key = "DIR|UNIQUE|NET" if door_already_deducted else "DIR|UNIQUE"
            wall_len_direct += len_m
            wall_fp_direct += fp_m2
            row_st = 9
        else:
            lock_key = "EST|UNIQUE"
            wall_len_heur += len_m
            wall_fp_heur += fp_m2
            row_st = 8

        # Per-attribute note
        am = w.get("attribute_measurements") or {}
        attr_note = ""
        if am:
            attr_note = f' [DT:{am.get("footprint_area","?")}, Dài:{am.get("length","?")}, Dày:{am.get("thickness","?")}, Cao:{am.get("height","?")}]'

        # STRICT WALL VOLUME FORMULA (NO MAX(0, ...)! Explicit error on K<=0, L<0, missing I, or L*H > I*K!):
        vol_formula = (
            f'IF(OR(AND(ISNUMBER(K{cur_r}),K{cur_r}<=0),AND(ISNUMBER(L{cur_r}),L{cur_r}<0)),'
            f'"LỖI: Chiều cao <= 0 hoặc trừ ô mở âm",'
            f'IF(AND(ISNUMBER(K{cur_r}),ISNUMBER(L{cur_r}),ISNUMBER(I{cur_r}),ISNUMBER(H{cur_r}),L{cur_r}*H{cur_r}>I{cur_r}*K{cur_r}),'
            f'"LỖI: DT trừ ô mở vượt diện tích tường",'
            f'IF(AND(OR(R{cur_r}="Đã duyệt",R{cur_r}="Đã xác nhận"),LEFT(N{cur_r},10)="DIR|UNIQUE",'
            f'E{cur_r}="Đo trực tiếp",F{cur_r}="Hợp lệ (duy nhất)",ISNUMBER(I{cur_r}),I{cur_r}>0,ISNUMBER(H{cur_r}),ISNUMBER(K{cur_r}),ISNUMBER(L{cur_r})),'
            f'I{cur_r}*K{cur_r}-L{cur_r}*H{cur_r},"")))'
        )
        segs_txt = format_wall_segments(w)
        if door_already_deducted:
            rule_txt = f"V = I*K - L*H [I là DT VÁCH RÒNG đã tách ngưỡng cửa; cột L chỉ nhập DT ô mở bổ sung trên chính đoạn vách này — KHÔNG trừ cửa 2 lần]{attr_note}"
        else:
            rule_txt = f"V = I*K - L*H (chặn trùng/ước lượng/thiếu DT/số âm/trừ quá DT; cho phép L=0){attr_note}"
        if fp_missing:
            st_label = "Thiếu diện tích tường (chặn)"
        elif lock_key.startswith("BLK|"):
            st_label = "Loại trừ (trùng/xung đột)"
        else:
            st_label = "Chờ duyệt"

        th_rows.append([
            Cell.text(floor_label, 0),
            Cell.text(option_label, 0),
            Cell.text(w.get("wall_id", ""), 0),
            Cell.text("Tường cắt 2D", 0),
            Cell.text(mk_vi, row_st),
            Cell.text(ov_vi, 12 if lock_key.startswith("BLK|") else 11),
            Cell.num(len_m, 3),
            Cell.num(thk_m, 3),
            Cell.blank(12) if fp_missing else Cell.num(fp_m2, 3),
            Cell.blank(0),
            Cell.blank(10),  # K: height
            Cell.blank(10),  # L: opening deduction
            Cell.blank(10),  # M: material
            Cell.text(lock_key, 12 if fp_missing else 11),
            Cell.text(rule_txt, 0),
            Cell.text("m³", 0),
            Cell.formula_text(vol_formula, "", 9),
            Cell.text(st_label, 12 if lock_key.startswith("BLK|") else 8),
            Cell.blank(10),
            Cell.text(segs_txt, 0),
            Cell.text(dwg_name, 0),
        ])
        th_csv.append([
            floor_label, option_label, w.get("wall_id", ""), "Tường cắt 2D", mk_vi, ov_vi,
            f"{len_m:.3f}", f"{thk_m:.3f}", "" if fp_missing else f"{fp_m2:.3f}", "", "", "", "", lock_key,
            rule_txt, "m³", "", st_label, "", segs_txt, dwg_name
        ])
        cur_r += 1

    # Door thresholds (strictly separated from net masonry walls so door strips are NEVER double-counted!)
    for th_item in wall_thresholds:
        mk = th_item.get("measurement_kind") or "direct_measurement"
        mk_vi = measurement_kind_vi(mk)
        len_m = round(float(th_item.get("length_mm", 0.0)) / 1000.0, 3)
        thk_m = round(float(th_item.get("thickness_mm", 0.0)) / 1000.0, 3)
        raw_ta = th_item.get("area_m2")
        if raw_ta is None:
            raw_ta = th_item.get("threshold_area_m2")
        ta_missing = raw_ta is None
        ta_m2 = round(float(raw_ta), 4) if not ta_missing else None
        if ta_m2 is not None:
            thresh_fp_sum += ta_m2
        t_handles = format_wall_segments(th_item)
        t_id = str(th_item.get("threshold_id") or th_item.get("opening_id") or "NGUONG-CUA")
        t_lock = "BLK|MISSING_AREA" if ta_missing else "REF|THRESHOLD"
        t_rule = "Ngưỡng cửa tách riêng khỏi tường xây ròng (đối chiếu tổng dải vách gộp = Vách ròng + Ngưỡng; KHÔNG cộng vào thể tích xây)"
        th_rows.append([
            Cell.text(floor_label, 0),
            Cell.text(option_label, 0),
            Cell.text(t_id, 0),
            Cell.text("Ngưỡng cửa (tách riêng)", 0),
            Cell.text(mk_vi, 11),
            Cell.text("Tách khỏi vách ròng", 11),
            Cell.num(len_m, 3),
            Cell.num(thk_m, 3),
            Cell.blank(12) if ta_missing else Cell.num(ta_m2, 3),
            Cell.blank(0),
            Cell.blank(0),
            Cell.blank(0),
            Cell.blank(0),
            Cell.text(t_lock, 11),
            Cell.text(t_rule, 0),
            Cell.text("m²", 0),
            Cell.blank(11),
            Cell.text("Tham khảo đối chiếu — không tính xây", 11),
            Cell.blank(10),
            Cell.text(t_handles, 0),
            Cell.text(dwg_name, 0),
        ])
        th_csv.append([
            floor_label, option_label, t_id, "Ngưỡng cửa (tách riêng)", mk_vi, "Tách khỏi vách ròng",
            f"{len_m:.3f}", f"{thk_m:.3f}", "" if ta_missing else f"{ta_m2:.3f}", "", "", "", "", t_lock,
            t_rule, "m²", "", "Tham khảo đối chiếu — không tính xây", "", t_handles, dwg_name
        ])
        cur_r += 1

    # Structural columns
    for col in columns:
        prov = col.get("provenance") or {}
        mk = col.get("measurement_kind") or "unknown"
        mk_vi = measurement_kind_vi(mk)
        lock_key = "DIR|UNIQUE" if mk == "direct_measurement" else "EST|UNIQUE"
        w_m = round(float(col.get("width_mm", 0.0)) / 1000.0, 3)
        d_m = round(float(col.get("depth_mm", 0.0)) / 1000.0, 3)
        a_m2 = round(float(col.get("area_m2", 0.0)), 4)
        if mk == "direct_measurement":
            col_fp_direct += a_m2
        vol_formula = (
            f'IF(AND(ISNUMBER(K{cur_r}),K{cur_r}<=0),"LỖI: Chiều cao <= 0",'
            f'IF(AND(OR(R{cur_r}="Đã duyệt",R{cur_r}="Đã xác nhận"),LEFT(N{cur_r},10)="DIR|UNIQUE",'
            f'E{cur_r}="Đo trực tiếp",ISNUMBER(I{cur_r}),ISNUMBER(K{cur_r})),I{cur_r}*K{cur_r},""))'
        )
        th_rows.append([
            Cell.text(floor_label, 0),
            Cell.text(option_label, 0),
            Cell.text(col.get("column_id", ""), 0),
            Cell.text("Cột kết cấu", 0),
            Cell.text(mk_vi, 9 if mk == "direct_measurement" else 11),
            Cell.text("Hợp lệ (duy nhất)", 11),
            Cell.num(w_m, 3),
            Cell.num(d_m, 3),
            Cell.num(a_m2, 3),
            Cell.blank(0),
            Cell.blank(10),
            Cell.blank(0),
            Cell.blank(10),
            Cell.text(lock_key, 11),
            Cell.text("V_bêtông = I*K (Bắt buộc Duyệt, Đo trực tiếp & K > 0)", 0),
            Cell.text("m³", 0),
            Cell.formula_text(vol_formula, "", 9),
            Cell.text("Chờ duyệt", 8),
            Cell.blank(10),
            Cell.text(prov.get("handle", ""), 0),
            Cell.text(dwg_name, 0),
        ])
        th_csv.append([
            floor_label, option_label, col.get("column_id", ""), "Cột kết cấu", mk_vi, "Hợp lệ (duy nhất)",
            f"{w_m:.3f}", f"{d_m:.3f}", f"{a_m2:.4f}", "", "", "", "", lock_key,
            "V_bêtông = I*K (Bắt buộc Duyệt, Đo trực tiếp & K > 0)", "m³", "",
            "Chờ duyệt", "", prov.get("handle", ""), dwg_name
        ])
        cur_r += 1

    # Floor finishing rows — COMPLETELY SEPARATED from Zone Area I!
    for sp in spaces:
        sc = sp.get("space_category", "unknown")
        if sc in ("stair_void", "built_in_fixture"):
            continue
        perim_m = round(float(sp.get("perimeter_m", 0.0)), 2)
        zone_area_m2 = round(float(sp.get("area_m2", 0.0)), 2)
        bk = sp.get("boundary_kind", "")
        mk = sp.get("measurement_kind") or "unknown"
        mk_vi = measurement_kind_vi(mk, _resolve_space_grid_cell_mm(sp, report))
        is_merged = (sc == "merged_needs_review" or sp.get("proposed_function_code") == "vung_gop_can_kiem_tra")
        if is_merged:
            status_fin = "Vùng gộp / cần kiểm tra"
            lock_key = "BLK|MERGED"
        elif bk in ("open_plan_bay_subdivision", "semi_open_boundary"):
            status_fin = "Ranh mở giả định"
            lock_key = "EST|SPACE"
        else:
            status_fin = "Chờ duyệt (chưa đo DT hoàn thiện)"
            lock_key = "EST|SPACE"

        # Floor finish ONLY unlocks when independently measured positive J > 0 + material M + approver/evidence S + Approved R
        # AND NOT a merged conflict! NEVER copies zone area I!
        fin_formula = (
            f'IF(AND(ISNUMBER(J{cur_r}),J{cur_r}<=0),"LỖI: DT hoàn thiện <= 0",'
            f'IF(AND(OR(R{cur_r}="Đã duyệt",R{cur_r}="Đã xác nhận"),LEFT(N{cur_r},4)<>"BLK|",'
            f'ISNUMBER(J{cur_r}),J{cur_r}>0,LEN(TRIM(M{cur_r}))>0,LEN(TRIM(S{cur_r}))>0),J{cur_r},""))'
        )
        th_rows.append([
            Cell.text(floor_label, 0),
            Cell.text(option_label, 0),
            Cell.text(f'HT-SAN-{sp.get("space_id", "")}', 0),
            Cell.text("Hoàn thiện sàn", 0),
            Cell.text(mk_vi, 11),
            Cell.text("-", 11),
            Cell.num(perim_m, 3),
            Cell.blank(0),
            Cell.num(zone_area_m2, 3),
            Cell.blank(10),  # J: actual measured finish area
            Cell.blank(0),
            Cell.blank(0),
            Cell.blank(10),  # M: material
            Cell.text(lock_key, 11),
            Cell.text(f'S_hoàn_thiện ({sp.get("proposed_function", "")}) = J (KHÔNG lấy tự động từ I; bắt buộc J>0, M, S & Duyệt)', 0),
            Cell.text("m²", 0),
            Cell.formula_text(fin_formula, "", 9),
            Cell.text(status_fin, 12 if is_merged else 8),
            Cell.blank(10),
            Cell.text(", ".join(sp.get("source_handles") or []), 0),
            Cell.text(dwg_name, 0),
        ])
        th_csv.append([
            floor_label, option_label, f'HT-SAN-{sp.get("space_id", "")}',
            "Hoàn thiện sàn", mk_vi, "-",
            f"{perim_m:.2f}", "", f"{zone_area_m2:.2f}", "", "", "", "", lock_key,
            f'S_hoàn_thiện ({sp.get("proposed_function", "")}) = J (KHÔNG lấy tự động từ I; bắt buộc J>0, M, S & Duyệt)', "m²", "",
            status_fin, "", ", ".join(sp.get("source_handles") or []), dwg_name
        ])
        cur_r += 1

    th_end = max(th_start, cur_r - 1)
    if cur_r > th_start:
        # Subtotal 1a: 2D Direct Unique Walls ONLY (excludes duplicates, overlaps & heuristics!)
        th_rows.append([
            Cell.text("TỔNG ĐO TRỰC TIẾP 2D DUY NHẤT — Tường cắt (LOẠI TRỪ TRÙNG/XUNG ĐỘT/ƯỚC LƯỢNG)", 5),
            Cell.blank(5), Cell.blank(5), Cell.text("Tường cắt 2D", 5),
            Cell.text("Đo trực tiếp", 5), Cell.text("Hợp lệ (duy nhất)", 5),
            Cell.formula_num(f'SUMIFS(G{th_start}:G{th_end},D{th_start}:D{th_end},"Tường cắt 2D",N{th_start}:N{th_end},"DIR|UNIQUE*")', round(wall_len_direct, 3), 6),
            Cell.blank(5),
            Cell.formula_num(f'SUMIFS(I{th_start}:I{th_end},D{th_start}:D{th_end},"Tường cắt 2D",N{th_start}:N{th_end},"DIR|UNIQUE*")', round(wall_fp_direct, 3), 6),
            Cell.blank(5), Cell.blank(5), Cell.blank(5), Cell.blank(5), Cell.text("DIR|UNIQUE*", 5),
            Cell.text("Chỉ tính tường đo trực tiếp duy nhất; mỗi phần vật lý tính tối đa 1 lần", 5),
            Cell.text("m | m²", 5), Cell.blank(5), Cell.text("Tham khảo 2D — chưa phải KL 3D", 8),
            Cell.blank(5), Cell.blank(5), Cell.blank(5),
        ])
        # Subtotal 1b: Blocked Duplicate / Overlap Walls (strictly excluded!)
        th_rows.append([
            Cell.text("TỔNG TƯỜNG BỊ CHẶN DO TRÙNG / XUNG ĐỘT GIAO HÌNH HỌC (LOẠI TRỪ KHỎI MỌI TỔNG)", 12),
            Cell.blank(12), Cell.blank(12), Cell.text("Tường cắt 2D", 12),
            Cell.text("Loại trừ", 12), Cell.text("TRÙNG / XUNG ĐỘT", 12),
            Cell.formula_num(f'SUMIFS(G{th_start}:G{th_end},D{th_start}:D{th_end},"Tường cắt 2D",N{th_start}:N{th_end},"BLK|*")', round(wall_len_blocked, 3), 6),
            Cell.blank(12),
            Cell.formula_num(f'SUMIFS(I{th_start}:I{th_end},D{th_start}:D{th_end},"Tường cắt 2D",N{th_start}:N{th_end},"BLK|*")', round(wall_fp_blocked, 3), 6),
            Cell.blank(12), Cell.blank(12), Cell.blank(12), Cell.blank(12), Cell.text("BLK|*", 12),
            Cell.text("Xem chi tiết tại sheet Can_XacNhan", 12),
            Cell.text("m | m²", 12), Cell.blank(12), Cell.text("Bị chặn", 12),
            Cell.blank(12), Cell.blank(12), Cell.blank(12),
        ])
        # Subtotal 1c: Heuristic Walls (open / stepped / clamped)
        th_rows.append([
            Cell.text("TỔNG TƯỜNG ƯỚC LƯỢNG 2D (TƯỜNG HỞ / TIẾT DIỆN KHÔNG ĐỀU — LOẠI TRỪ KHỎI KL DUYỆT)", 8),
            Cell.blank(8), Cell.blank(8), Cell.text("Tường cắt 2D", 8),
            Cell.text("Ước lượng*", 8), Cell.text("Cần kiểm tra", 8),
            Cell.formula_num(f'SUMIFS(G{th_start}:G{th_end},D{th_start}:D{th_end},"Tường cắt 2D",N{th_start}:N{th_end},"EST|*")', round(wall_len_heur, 3), 6),
            Cell.blank(8),
            Cell.formula_num(f'SUMIFS(I{th_start}:I{th_end},D{th_start}:D{th_end},"Tường cắt 2D",N{th_start}:N{th_end},"EST|*")', round(wall_fp_heur, 3), 6),
            Cell.blank(8), Cell.blank(8), Cell.blank(8), Cell.blank(8), Cell.text("EST|*", 8),
            Cell.text("Không gộp vào đo trực tiếp hay khối lượng duyệt", 8),
            Cell.text("m | m²", 8), Cell.blank(8), Cell.text("Ước lượng", 8),
            Cell.blank(8), Cell.blank(8), Cell.blank(8),
        ])

        # Helper to emit a confirmed-quantity total row with explicit Eligible Count + Error Guard
        def make_confirmed_total_row(title: str, cat: str, unit: str, ref_col_fp=None):
            cnt_f = f'COUNTIFS(D{th_start}:D{th_end},"{cat}",P{th_start}:P{th_end},"{unit}",Q{th_start}:Q{th_end},">=0")'
            err_f = f'COUNTIFS(D{th_start}:D{th_end},"{cat}",Q{th_start}:Q{th_end},"LỖI*")'
            sum_f = f'IF({err_f}>0,"LỖI: Có dòng nhập sai — chặn tổng",SUMIFS(Q{th_start}:Q{th_end},D{th_start}:D{th_end},"{cat}",P{th_start}:P{th_end},"{unit}"))'
            note_f = f'IF({err_f}>0,"CHẶN TỔNG: có "&{err_f}&" dòng lỗi",IF({cnt_f}=0,"Số dòng đủ điều kiện = 0 (KHÔNG hiểu là 0 {unit} thực)",{cnt_f}&" dòng đủ điều kiện đã duyệt"))'
            return [
                Cell.text(title, 9), Cell.blank(9), Cell.blank(9), Cell.text(cat, 9),
                Cell.text("Đủ điều kiện", 9), Cell.text("Đã duyệt", 9),
                Cell.blank(9), Cell.blank(9),
                ref_col_fp if ref_col_fp is not None else Cell.blank(9),
                Cell.blank(9), Cell.blank(9), Cell.blank(9), Cell.blank(9), Cell.blank(9),
                Cell.text("Số dòng đủ điều kiện:", 9),
                Cell.text(unit, 9),
                Cell.formula_num(sum_f, 0.0, 6),
                Cell.formula_num(cnt_f, 0, 7),
                Cell.formula_text(note_f, f"Số dòng đủ điều kiện = 0 (KHÔNG hiểu là 0 {unit} thực)", 9),
                Cell.blank(9), Cell.blank(9),
            ]

        th_rows.append(make_confirmed_total_row(
            "TỔNG KHỐI LƯỢNG ĐỦ ĐIỀU KIỆN ĐÃ DUYỆT — Tường cắt (m³)", "Tường cắt 2D", "m³"
        ))
        th_rows.append(make_confirmed_total_row(
            "TỔNG KHỐI LƯỢNG ĐỦ ĐIỀU KIỆN ĐÃ DUYỆT — Cột kết cấu (m³)", "Cột kết cấu", "m³",
            Cell.formula_num(f'SUMIFS(I{th_start}:I{th_end},D{th_start}:D{th_end},"Cột kết cấu",N{th_start}:N{th_end},"DIR|UNIQUE")', round(col_fp_direct, 4), 6)
        ))
        th_rows.append(make_confirmed_total_row(
            "TỔNG KHỐI LƯỢNG ĐỦ ĐIỀU KIỆN ĐÃ DUYỆT — Hoàn thiện sàn (m²)", "Hoàn thiện sàn", "m²"
        ))

    # -------------------------------------------------------------------------
    # Sheet 5: Can_XacNhan
    # -------------------------------------------------------------------------
    nc_headers = [
        "Mã mục", "Mức độ", "Nhóm vấn đề", "Đối tượng liên quan",
        "Nội dung cần kiến trúc sư xác nhận", "Handles nguồn", "Tầng / Phương án", "File DWG nguồn"
    ]
    nc_rows = [
        [Cell.text(f"DANH MỤC CẦN XÁC NHẬN, TRÙNG TƯỜNG & THIẾU DỮ LIỆU — {floor_label} ({option_label})", 2)]
        + [Cell.blank(2) for _ in range(len(nc_headers) - 1)],
        [Cell.text(h, 1) for h in nc_headers],
    ]
    nc_csv = [nc_headers]
    for item in needs_conf:
        sev = item.get("severity", "medium")
        st = 12 if sev == "high" else (8 if sev == "medium" else 0)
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
    dup_walls_cnt = sum(1 for w in walls if w.get("overlap_status") == "exact_duplicate_excluded")
    ov_walls_cnt = sum(1 for w in walls if w.get("overlap_status") == "overlap_conflict_needs_review")
    rep_grid_mm = _resolve_report_grid_cell_mm(report)
    rep_grid_str = _format_grid_cell_mm(rep_grid_mm)
    grid_meta_val = (
        f"{rep_grid_str} ({rep_grid_mm:g} mm)"
        if rep_grid_str and rep_grid_mm is not None
        else "Chưa có thông số độ phân giải lưới (null)"
    )
    dwg_id_meta = str(report.get("drawing_id") or "").strip() or "(chưa có)"
    dwg_rev_meta = str(report.get("drawing_revision") or "").strip() or "(chưa có)"
    nq_entries = [
        ("Lớp dữ liệu (data_layer)", str(let_layer_banner), "Tách biệt 3 lớp: raw_model -> resolved_model -> approved_model"),
        ("Snapshot Revision", str(snap_rev), "Đồng bộ cùng phiên bản giữa JSON, Excel, CAD Table, Overlay và SketchUp intermediate"),
        ("Định danh bản vẽ & Revision (drawing_id / revision)", f"{dwg_id_meta} | {dwg_rev_meta}", "Khóa truy vết nguồn đồng bộ giữa raw recognition, native export_takeoff_summary và Excel"),
        ("Đối tượng đã loại trừ (excluded)", f"{len(excluded_els)} đối tượng loại khỏi BOQ chính thức ({len(change_log)} mục nhật ký thay đổi)",
         "Đối tượng false positive hoặc trùng Xref được tách khỏi bảng chính và ghi nhận tại sheet NhatKy_ThayDoi"),
        ("File DWG nguồn", dwg_name, "Làm việc trên bản sao độc lập; không sửa đổi file gốc"),
        ("Tầng / Phương án (Phạm vi tính)", f"{floor_label} — {option_label}", "Chỉ tổng hợp trong phạm vi đã chọn; loại trừ phương án/tầng khác"),
        ("Cửa sổ tọa độ WCS phạm vi", win_str, "Khóa phạm vi chống đếm trùng giữa nhiều mặt bằng trong cùng ModelSpace"),
        ("Đơn vị bản vẽ (INSUNITS)", str(report.get("units", "millimeters")), "Chuẩn hóa nội bộ về mm; báo cảnh báo nếu khác mm"),
        ("Độ phân giải lưới phân khu (grid_cell_mm)", grid_meta_val, "Truyền trực tiếp từ recognition -> adapter -> native summary -> Excel; KHÔNG gán cứng 25mm"),
        ("Trạng thái hệ tọa độ UCS", "WCS" if payload.get("ucs_is_wcs", True) else "UCS khác WCS (Cần lưu ý)", "Tọa độ hình học xuất từ AutoCAD ở WCS"),
        ("Mức bao phủ dữ liệu (Coverage)", "ĐẦY ĐỦ TRONG CỬA SỔ" if not report.get("data_truncated") else "BỊ CẮT BỚT (PARTIAL — data_truncated=true)",
         "; ".join(report.get("warnings") or ["Không có cảnh báo cắt bớt dữ liệu"])),
        ("Chế độ nhận diện", pass_banner,
         f"Đã ẩn: {blind.get('stripped_text_entities', 0)} text, {blind.get('stripped_block_attributes', 0)} block attributes, {blind.get('stripped_leader_texts', 0)} leader, {blind.get('stripped_table_cells', 0)} ô bảng; ẩn tên block={block_stripped}"),
        ("Kiểm soát chống đổi nhãn (P0.1)", "Tách biệt cột máy chỉ đọc (G, J, K / E, F, N) với cột số đo thay thế & duyệt tay (L..R / J..S). Thiếu measurement_kind mặc định 'unknown' (chặn).",
         "Đổi riêng G/K KHÔNG thể đẩy diện tích ước lượng vào tổng đã duyệt; đối chiếu lại boundary_hash khi nhập về MCP bằng --verify-excel"),
        ("Kiểm soát tường trùng & nét cửa (P0.2)", f"Loại nét cửa/bậc thang khỏi tường xây; phát hiện & chặn {dup_walls_cnt} tường trùng hình học và {ov_walls_cnt} xung đột giao dải tường.",
         "Mỗi tường ghi đủ 2 handle + chỉ số đoạn + nguồn đo riêng từng thuộc tính (DT, dài, dày, cao)"),
        ("Quy tắc chặn dữ liệu sai / số âm", "Chặn số âm, chiều cao <= 0, ô trừ trống hoặc trừ quá diện tích tường bằng thông báo 'LỖI: ...' thay vì ép về 0 bằng MAX(0,...).",
         "Cho phép nhập rõ 0 khi tường thực sự không có ô mở; mỗi tổng hiển thị riêng 'Số dòng đủ điều kiện'"),
        ("Git Commit nguồn & Binary", meta.get("provenance_commit") or "Xem báo cáo kiểm thử", meta.get("provenance_binary") or "MCP_AutoCAD v0.3.0-alpha.6"),
        ("Thời điểm xuất bảng", datetime.datetime.now().strftime("%Y-%m-%d %H:%M:%S"), "Sinh tự động bởi scripts/export_takeoff_excel.py"),
    ]
    nq_rows = [
        [Cell.text("NGUỒN DỮ LIỆU, QUẢN TRỊ P0.1/P0.2 & QUY TẮC ĐO BÓC", 2), Cell.blank(2), Cell.blank(2)],
        [Cell.text(h, 1) for h in nq_headers],
    ]
    nq_csv = [nq_headers]
    for k, v, note in nq_entries:
        nq_rows.append([Cell.text(k, 5), Cell.text(v, 0), Cell.text(note, 0)])
        nq_csv.append([k, v, note])

    # -------------------------------------------------------------------------
    # Sheet 7: CauKien_25D (P0.1 / P0.2 Layered Elements & 2.5D Spatial Relationships)
    # -------------------------------------------------------------------------
    layered_els = report.get("layered_elements") or []
    l25_headers = [
        "Mã cấu kiện 2.5D", "Loại cấu kiện", "Nhãn / Mô tả", "Kiểu hình chiếu",
        "DT hình chiếu (m²)", "DT kính lộ (m²)", "DT khung (m²)",
        "z_min (mm)", "z_max (mm)", "Độ dốc (°)", "Hướng thoát nước",
        "Quan hệ không gian 2.5D", "Trạng thái xác minh", "Bằng chứng (Sheet/Handle/Layer)", "Điểm chưa rõ"
    ]
    l25_rows = [
        [Cell.text(f"CẤU KIỆN KIẾN TRÚC CHỒNG LỚP & QUAN HỆ KHÔNG GIAN 2.5D — {floor_label} ({option_label}) — GIỮ NULL KHI THIẾU CHỨNG CỨ Z", 2)]
        + [Cell.blank(2) for _ in range(len(l25_headers) - 1)],
        [Cell.text(h, 1) for h in l25_headers],
    ]
    l25_csv = [l25_headers]
    for el in layered_els:
        rels = "; ".join(
            f"{r.get('relation')} -> {r.get('target_element_id')} (ov={r.get('xy_overlap_area_m2')}m2, {r.get('verification_status')})"
            for r in (el.get("spatial_relationships") or [])
        )
        evs = "; ".join(
            f"{e.get('sheet_id') or e.get('layer') or ''}:{e.get('handle') or ''}".strip(":")
            for e in (el.get("source_evidence") or [])
            if isinstance(e, dict) and (e.get("handle") or e.get("sheet_id"))
        )
        uncs = "; ".join(el.get("uncertainties") or [])
        ver = el.get("verification_status", "unknown")
        st = 9 if ver in ("dossier_verified", "architect_confirmed") else (12 if ver == "conflict" else 8)
        zmin = el.get("z_min_mm")
        zmax = el.get("z_max_mm")
        proj_a = el.get("projection_area_m2")
        if proj_a is None:
            proj_a = el.get("area_m2")
        ga = el.get("glass_area_m2")
        fa = el.get("frame_area_m2")
        slp = el.get("slope_deg")
        l25_rows.append([
            Cell.text(el.get("element_id", ""), 0),
            Cell.text(el.get("element_type", ""), 0),
            Cell.text(el.get("label", ""), 0),
            Cell.text(el.get("projection_type", ""), 0),
            Cell.num(round(float(proj_a), 3), 3) if proj_a is not None else Cell.blank(10),
            Cell.num(round(float(ga), 3), 3) if ga is not None else Cell.blank(10),
            Cell.num(round(float(fa), 3), 3) if fa is not None else Cell.blank(10),
            Cell.num(round(float(zmin), 1), 3) if zmin is not None else Cell.blank(10),
            Cell.num(round(float(zmax), 1), 3) if zmax is not None else Cell.blank(10),
            Cell.num(round(float(slp), 2), 3) if slp is not None else Cell.blank(10),
            Cell.text(el.get("drainage_direction") or "", 0),
            Cell.text(rels, 0),
            Cell.text(ver, st),
            Cell.text(evs, 0),
            Cell.text(uncs, 8 if uncs else 0),
        ])
        l25_csv.append([
            el.get("element_id", ""), el.get("element_type", ""), el.get("label", ""), el.get("projection_type", ""),
            "" if proj_a is None else f"{float(proj_a):.3f}",
            "" if ga is None else f"{float(ga):.3f}",
            "" if fa is None else f"{float(fa):.3f}",
            "" if zmin is None else f"{float(zmin):.1f}",
            "" if zmax is None else f"{float(zmax):.1f}",
            "" if slp is None else f"{float(slp):.2f}",
            el.get("drainage_direction") or "", rels, ver, evs, uncs
        ])

    # -------------------------------------------------------------------------
    # Sheet 8: NhatKy_ThayDoi (P0.6 Auditable Change Log)
    # -------------------------------------------------------------------------
    cl_headers = [
        "Mã thay đổi", "Thời điểm", "Lớp nguồn -> đích", "Nguồn thực hiện",
        "Hành động", "Nhóm", "Persistent ID", "Display ID", "Trường",
        "Giá trị cũ", "Giá trị mới", "Lý do & Bằng chứng"
    ]
    cl_rows = [
        [Cell.text(f"NHẬT KÝ THAY ĐỔI & ĐỒNG BỘ 3 LỚP ({let_layer_banner} | {snap_rev}) — {len(change_log)} mục, {len(excluded_els)} loại trừ", 2)]
        + [Cell.blank(2) for _ in range(len(cl_headers) - 1)],
        [Cell.text(h, 1) for h in cl_headers],
    ]
    cl_csv = [cl_headers]
    for chg in change_log:
        st_c = 12 if chg.get("action") in ("exclude", "exclude_duplicate") else (9 if chg.get("action") == "approve" else 0)
        reason_ev = f"{chg.get('reason', '')}" + (
            f" | EV: {', '.join(str(x) for x in (chg.get('source_evidence') or []))}" if chg.get("source_evidence") else ""
        )
        row_vals = [
            chg.get("change_id", ""),
            chg.get("timestamp", ""),
            f"{chg.get('layer_from', '')} -> {chg.get('layer_to', '')}",
            chg.get("actor", ""),
            chg.get("action", ""),
            chg.get("category", ""),
            chg.get("target_persistent_id") or "",
            chg.get("target_display_id") or "",
            chg.get("field", ""),
            "" if chg.get("old_value") is None else str(chg.get("old_value")),
            "" if chg.get("new_value") is None else str(chg.get("new_value")),
            reason_ev,
        ]
        cl_rows.append([Cell.text(v, st_c) for v in row_vals])
        cl_csv.append(row_vals)

    sheets = [
        ("Phong", phong_rows, [11, 13, 9, 16, 22, 20, 20, 14, 11, 22, 20, 16, 24, 11, 16, 16, 14, 20, 18, 12, 38, 28, 22, 38], 2),
        ("Cua", cua_rows, [11, 13, 18, 22, 18, 12, 14, 14, 14, 14, 14, 16, 16, 24, 24, 12, 22, 18, 24, 22, 22, 32, 38], 2),
        ("VatDung", vd_rows, [11, 13, 10, 20, 26, 10, 11, 11, 24, 20, 26, 13, 24, 14, 24, 22, 24], 2),
        ("Tuong_HoanThien", th_rows, [11, 13, 13, 18, 20, 22, 13, 13, 16, 18, 16, 18, 20, 18, 42, 10, 18, 18, 24, 26, 20], 2),
        ("CauKien_25D", l25_rows, [14, 16, 30, 18, 14, 14, 14, 12, 12, 11, 16, 42, 16, 34, 42], 2),
        ("Can_XacNhan", nc_rows, [10, 10, 22, 16, 56, 26, 20, 22], 2),
        ("Nguon_QuyTac", nq_rows, [32, 54, 54], 2),
        ("NhatKy_ThayDoi", cl_rows, [12, 20, 22, 20, 16, 14, 24, 12, 20, 18, 18, 44], 2),
    ]
    csv_map = {
        "Phong": phong_csv,
        "Cua": cua_csv,
        "VatDung": vd_csv,
        "Tuong_HoanThien": th_csv,
        "CauKien_25D": l25_csv,
        "Can_XacNhan": nc_csv,
        "Nguon_QuyTac": nq_csv,
        "NhatKy_ThayDoi": cl_csv,
    }

    cad_tables = report.get("autocad_tables") or []
    cad_table = cad_tables[0] if cad_tables else {
        "title": f"BANG THONG KE PHONG - {floor_label} ({option_label})",
        "headers": ["Ma", "Ten hien co", "Cong nang de xuat", "DT (m2)", "Chu vi (m)", "Trang thai"],
        "rows": [
            [
                sp.get("space_id", ""),
                sp.get("existing_name") or "-",
                sp.get("proposed_function", ""),
                f'{sp.get("area_m2", 0.0):.2f}',
                f'{sp.get("perimeter_m", 0.0):.2f}',
                sp.get("confirmation_status", "cho_xac_nhan"),
            ]
            for sp in spaces
        ],
    }

    return sheets, csv_map, cad_table


def _read_xlsx_sheet_cells(xlsx_path: str, target_sheet_name: str) -> dict:
    """Zero-dependency OOXML reader returning {(row_int, col_letter): str_value} for MCP re-import audit."""
    ns = {"m": "http://schemas.openxmlformats.org/spreadsheetml/2006/main"}
    with zipfile.ZipFile(xlsx_path, "r") as zf:
        # Shared strings (if saved by Microsoft Excel)
        shared = []
        if "xl/sharedStrings.xml" in zf.namelist():
            sst = ET.fromstring(zf.read("xl/sharedStrings.xml"))
            for si in sst.findall("m:si", ns):
                txt = "".join(t.text or "" for t in si.iter("{http://schemas.openxmlformats.org/spreadsheetml/2006/main}t"))
                shared.append(txt)
        wb = ET.fromstring(zf.read("xl/workbook.xml"))
        rels = ET.fromstring(zf.read("xl/_rels/workbook.xml.rels"))
        rid_to_target = {r.attrib["Id"]: r.attrib["Target"] for r in rels}
        sheet_xml_path = None
        for sh in wb.findall(".//m:sheet", ns):
            if sh.attrib.get("name") == target_sheet_name:
                rid = sh.attrib["{http://schemas.openxmlformats.org/officeDocument/2006/relationships}id"]
                tgt = rid_to_target[rid].lstrip("/")
                sheet_xml_path = tgt if tgt.startswith("xl/") else f"xl/{tgt}"
                break
        if not sheet_xml_path:
            return {}
        root = ET.fromstring(zf.read(sheet_xml_path))
        cells = {}
        for c in root.findall(".//m:c", ns):
            ref = c.attrib.get("r", "")
            col_part = "".join(ch for ch in ref if ch.isalpha())
            row_part = int("".join(ch for ch in ref if ch.isdigit()) or "0")
            t_attr = c.attrib.get("t", "")
            val = ""
            if t_attr == "inlineStr":
                val = "".join(t.text or "" for t in c.iter("{http://schemas.openxmlformats.org/spreadsheetml/2006/main}t"))
            elif t_attr == "s":
                v_el = c.find("m:v", ns)
                if v_el is not None and v_el.text is not None:
                    idx = int(v_el.text)
                    val = shared[idx] if idx < len(shared) else ""
            else:
                v_el = c.find("m:v", ns)
                if v_el is not None and v_el.text is not None:
                    val = v_el.text
            cells[(row_part, col_part)] = val
        return cells


def _extract_handle_from_stable(val: str) -> str:
    s = str(val or "").strip()
    if "|h:" in s:
        s = s.split("|h:", 1)[1].split("|", 1)[0]
    elif s.startswith("h:"):
        s = s[2:].split("|", 1)[0]
    elif "|id:" in s or s.startswith("id:") or s.startswith("pid:"):
        # No explicit h: segment -> leave empty for id-based matching
        return ""
    if "[" in s:
        s = s.split("[", 1)[0]
    return s.strip().upper()


def _extract_id_from_stable(val: str) -> str:
    s = str(val or "").strip()
    if "|id:" in s:
        return s.split("|id:", 1)[1].split("|", 1)[0].strip()
    if s.startswith("id:"):
        return s[3:].split("|", 1)[0].strip()
    if "|pid:" in s:
        return s.split("|pid:", 1)[1].split("|", 1)[0].strip()
    if s.startswith("pid:"):
        return s[4:].split("|", 1)[0].strip()
    return ""


def verify_takeoff_excel_against_source(
    xlsx_path: str,
    source_json_path: str,
    *,
    allow_empty_approved: bool = False,
) -> dict:
    """
    P0.1, §3.4 & r4 MCP Re-Import Governance & ID-Based Cross-Artifact Sync Audit:
      - Matches Excel rows and CAD Table rows by stable ID / handle (NEVER blind positional index!)
      - Supports multi-opening sheets even when two openings share a block/tag handle via `id:OP-xx|h:...`
      - Audits 2.5D layered elements (`CauKien_25D`) count & exact projection areas (Item 3)
      - Zero-Object Guard (Item 2): NEVER reports PASS when 0 objects were verified (unless `allow_empty_approved=True`)
      - Strictly separated Data Sync Accuracy vs Recognition Accuracy (Item 6)
    """
    with open(source_json_path, "r", encoding="utf-8-sig") as f:
        payload = json.load(f)
    report = payload.get("report", payload)

    spaces = report.get("spaces") or []
    cells = _read_xlsx_sheet_cells(xlsx_path, "Phong")
    findings = []
    accepted_rows = []
    rejected_rows = []
    space_sync_issues = []

    xl_phong_by_id = {}
    xl_phong_order = []
    max_phong_r = max((r for (r, _c) in cells.keys()), default=2)
    for r in range(3, max_phong_r + 1):
        col_a = str(cells.get((r, "A"), "")).strip()
        col_c = str(cells.get((r, "C"), "")).strip()
        if col_a.startswith("TỔNG ") or col_a.startswith("PHÂN TÁCH "):
            break
        if col_c:
            xl_phong_by_id[col_c] = r
            xl_phong_order.append(col_c)

    expected_space_ids = [sp.get("space_id", "") for sp in spaces]
    if xl_phong_order != expected_space_ids and set(xl_phong_order) == set(expected_space_ids):
        space_sync_issues.append(f"REORDERED_SPACES: excel={xl_phong_order} != json={expected_space_ids}")
    for extra_sid in [sid for sid in xl_phong_order if sid not in set(expected_space_ids)]:
        space_sync_issues.append(f"EXTRA_SPACE_IN_EXCEL: '{extra_sid}' not present in source JSON")

    for sp in spaces:
        sid = sp.get("space_id", "")
        r = xl_phong_by_id.get(sid)
        if r is None:
            space_sync_issues.append(f"MISSING_SPACE_IN_EXCEL: '{sid}' missing from Phong sheet")
            rejected_rows.append(sid)
            continue
        bhash = sp.get("boundary_hash") or "nohash"
        mk = sp.get("measurement_kind") or "unknown"
        sp_grid_mm = _resolve_space_grid_cell_mm(sp, report)
        expected_mk_vi = measurement_kind_vi(mk, sp_grid_mm)
        sc = sp.get("space_category", "unknown")
        bk = sp.get("boundary_kind", "")
        is_merged = (sc == "merged_needs_review" or sp.get("proposed_function_code") == "vung_gop_can_kiem_tra")
        is_bbox_fb = (sp.get("geometry_source") == "bbox_fallback_estimate" or mk == "bbox_fallback_estimate")
        has_arch_conflict = bool(sp.get("has_unresolved_conflict") or sp.get("architectural_conflicts") or sp.get("conflict_evidences"))
        if has_arch_conflict:
            expected_lock = f"BLK|CONFLICT|{bhash}"
        elif is_merged:
            expected_lock = f"MRG|{bhash}"
        elif is_bbox_fb:
            expected_lock = f"EST|BBOX|{bhash}"
        else:
            expected_prefix = "DIR" if (mk == "direct_measurement" and bk == "wall_enclosed") else "EST"
            expected_lock = f"{expected_prefix}|{bhash}"

        e_val = str(cells.get((r, "E"), "")).strip()
        g_val = cells.get((r, "G"), "")
        h_val = cells.get((r, "H"), "")
        j_val = cells.get((r, "J"), "")
        q_val = cells.get((r, "Q"), "")
        s_val = cells.get((r, "S"), "")

        row_issues = []
        exp_fn = str(sp.get("proposed_function") or sp.get("inferred_function") or "").strip()
        if exp_fn and (not e_val or e_val == "None"):
            row_issues.append(f"MISSING_FUNCTION_E: expected '{exp_fn}', found '{e_val}'")
        if g_val != expected_mk_vi:
            row_issues.append(f"TAMPER_READONLY_G: expected '{expected_mk_vi}', found '{g_val}'")
        if j_val != expected_lock:
            row_issues.append(f"STALE_OR_TAMPERED_BOUNDARY_HASH: expected '{expected_lock}', found '{j_val}' -> approval invalidated!")
        exp_area = round(float(sp.get("net_plan_area_m2", sp.get("area_m2", 0.0))), 2)
        if h_val not in ("", None):
            try:
                if abs(float(h_val) - exp_area) > 0.02:
                    row_issues.append(f"AREA_MISMATCH_H: excel={h_val} != json_net_area={exp_area:.2f}")
            except Exception:
                row_issues.append(f"AREA_NON_NUMERIC_H: '{h_val}'")
        if s_val.startswith("LỖI"):
            row_issues.append(f"FORMULA_ERROR_S: {s_val}")

        if row_issues:
            findings.append({"space_id": sid, "row": r, "issues": row_issues})
            rejected_rows.append(sid)
        elif q_val == "Đã duyệt" and s_val not in ("", None):
            accepted_rows.append({"space_id": sid, "row": r, "approved_area_m2": s_val})

    cua_cells = _read_xlsx_sheet_cells(xlsx_path, "Cua")
    openings = report.get("openings") or []
    cad_tables = report.get("autocad_tables") or []
    door_cad_tbl = next((t for t in cad_tables if "CỬA" in (t.get("title") or "").upper()), None)
    door_sync_issues = []

    max_cua_r = max((r for (r, _c) in cua_cells.keys()), default=2)
    xl_cua_by_key = {}
    xl_cua_by_handle = {}
    xl_cua_order = []
    for r in range(3, max_cua_r + 1):
        col_a = str(cua_cells.get((r, "A"), "")).strip()
        if col_a.startswith("TỔNG "):
            break
        col_s = cua_cells.get((r, "S"), "")
        col_c = cua_cells.get((r, "C"), "")
        if not col_s and not col_c:
            continue
        id_k = _extract_id_from_stable(col_s)
        h_key = _extract_handle_from_stable(col_s)
        row_key = id_k or h_key or f"ROW_{r}"
        xl_cua_by_key[row_key] = r
        if h_key and h_key not in xl_cua_by_handle:
            xl_cua_by_handle[h_key] = r
        xl_cua_order.append(row_key)

    cad_by_pid = {}
    cad_by_handle = {}
    if door_cad_tbl:
        hdrs = [str(h).lower() for h in (door_cad_tbl.get("headers") or [])]
        pid_col = next((i for i, h in enumerate(hdrs) if "persistent" in h), None)
        hdl_col = next((i for i, h in enumerate(hdrs) if "handle" in h or "truy vết" in h), None)
        for crow in (door_cad_tbl.get("rows") or []):
            if pid_col is not None and pid_col < len(crow) and crow[pid_col]:
                cad_by_pid[str(crow[pid_col]).strip()] = crow
            if hdl_col is not None and hdl_col < len(crow) and crow[hdl_col]:
                hk = _extract_handle_from_stable(crow[hdl_col])
                if hk and hk not in cad_by_handle:
                    cad_by_handle[hk] = crow
            elif pid_col is None and hdl_col is None and len(crow) >= 10:
                hk = _extract_handle_from_stable(crow[9])
                if hk and hk not in cad_by_handle:
                    cad_by_handle[hk] = crow

    expected_keys = []
    used_xl_rows = set()
    for idx_op, op in enumerate(openings):
        prov = op.get("provenance") or {}
        op_id = str(op.get("opening_id") or "").strip()
        pid = str(op.get("persistent_id") or "").strip()
        h_key = str(prov.get("handle") or op.get("source_handle") or "").strip().upper()
        # Match by opening_id / persistent_id first, fallback to unique handle (handles shared handles cleanly!)
        r = None
        matched_key = None
        for cand_k in (op_id, pid, h_key):
            if cand_k and cand_k in xl_cua_by_key and xl_cua_by_key[cand_k] not in used_xl_rows:
                r = xl_cua_by_key[cand_k]
                matched_key = cand_k
                break
        if r is None and h_key and h_key in xl_cua_by_handle and xl_cua_by_handle[h_key] not in used_xl_rows:
            r = xl_cua_by_handle[h_key]
            matched_key = h_key
        expected_keys.append(matched_key or op_id or h_key or f"OP_{idx_op}")

        exp_mark, _ = format_door_mark_display(op)
        dm = op.get("door_metrics") or {}
        exp_open_w = round(float(dm.get("opening_width_mm") if dm.get("opening_width_mm") is not None else op.get("width_mm", 0.0)), 1)
        exp_frame_d = round(float(dm["frame_depth_mm"]), 1) if dm.get("frame_depth_mm") is not None else None

        if r is None:
            door_sync_issues.append(f"MISSING_OPENING_IN_EXCEL: id='{op_id}' handle='{h_key}' missing from Cua sheet")
            continue
        used_xl_rows.add(r)

        xl_mark = cua_cells.get((r, "C"), "")
        xl_kind = str(cua_cells.get((r, "D"), "")).strip()
        xl_g = cua_cells.get((r, "G"), "")
        xl_j = cua_cells.get((r, "J"), "")
        xl_o = str(cua_cells.get((r, "O"), "")).strip()
        xl_q = str(cua_cells.get((r, "Q"), "")).strip()
        exp_kind_vi = opening_kind_vi(op.get("opening_kind") or op.get("kind", ""))
        da_chk = op.get("door_assembly") or {}
        op_has_conflict = (
            str(op.get("mark_status") or "").strip().lower() == "conflict"
            or str(op.get("verification_status") or "").strip().lower() == "conflict"
            or bool(da_chk.get("contradictions"))
            or "xung đột" in exp_mark.lower()
        )
        if op_has_conflict and xl_q in ("Đã duyệt", "Đã xác nhận"):
            door_sync_issues.append(f"Cua!Q{r} ({op_id or h_key}): Conflicted opening cannot be approved ('{xl_q}') before resolving conflict")
        if xl_mark != exp_mark:
            door_sync_issues.append(f"Cua!C{r} ({op_id or h_key}): Excel mark='{xl_mark}' != canonical JSON mark='{exp_mark}'")
        if exp_kind_vi and xl_kind != exp_kind_vi:
            door_sync_issues.append(f"Cua!D{r} ({op_id or h_key}): Excel type='{xl_kind}' != canonical JSON type='{exp_kind_vi}'")
        if "(None)" in xl_o:
            door_sync_issues.append(f"Cua!O{r} ({op_id or h_key}): Excel adjacent spaces leaked '(None)': '{xl_o}'")
        if xl_g == "" or abs(float(xl_g) - exp_open_w) > 0.5:
            door_sync_issues.append(f"Cua!G{r} ({op_id or h_key}): Excel='{xl_g}' != JSON opening_width={exp_open_w}")
        if exp_frame_d is None and xl_j != "":
            door_sync_issues.append(f"Cua!J{r} ({op_id or h_key}): Excel frame_depth='{xl_j}' should be blank when JSON frame_depth_mm=None")
        elif exp_frame_d is not None and (xl_j == "" or abs(float(xl_j) - exp_frame_d) > 0.5):
            door_sync_issues.append(f"Cua!J{r} ({op_id or h_key}): Excel frame_depth='{xl_j}' != JSON {exp_frame_d}")

        if door_cad_tbl is not None:
            bp_list = prov.get("block_instance_path") or []
            bp_h_key = f"{'/'.join(str(x).strip() for x in bp_list).upper()}:{h_key}" if bp_list and h_key else ""
            cad_row = cad_by_pid.get(pid) or cad_by_handle.get(h_key) or (cad_by_handle.get(bp_h_key) if bp_h_key else None)
            if cad_row is None:
                door_sync_issues.append(f"MISSING_OPENING_IN_CAD_TABLE: id='{op_id}' handle='{h_key}' missing from CAD Table")
            else:
                if cad_row and cad_row[0] != xl_mark:
                    door_sync_issues.append(f"Row {r} ({op_id or h_key}): CAD Table mark='{cad_row[0]}' != Excel mark='{xl_mark}'")
                if len(cad_row) >= 3 and cad_row[2] != f"{exp_open_w:.0f}":
                    door_sync_issues.append(f"Row {r} ({op_id or h_key}): CAD Table opening_w='{cad_row[2]}' != JSON {exp_open_w:.0f}")

    exp_set = set(expected_keys)
    for eh in xl_cua_order:
        if eh not in exp_set:
            door_sync_issues.append(f"EXTRA_OPENING_IN_EXCEL: key='{eh}' not present in source JSON")
    if set(xl_cua_order) == exp_set and xl_cua_order != expected_keys:
        door_sync_issues.append(f"REORDERED_OPENINGS_IN_EXCEL: excel_order={xl_cua_order} != json_order={expected_keys}")
    if door_cad_tbl is not None and len(door_cad_tbl.get("rows") or []) != len(openings):
        door_sync_issues.append(f"CAD_TABLE_ROW_COUNT_MISMATCH: cad_rows={len(door_cad_tbl.get('rows') or [])} != json_openings={len(openings)}")

    # Audit CauKien_25D sheet (Item 3: exact 2D projection area & count parity!)
    layered_els = report.get("layered_elements") or []
    l25_cells = _read_xlsx_sheet_cells(xlsx_path, "CauKien_25D")
    max_l25_r = max((r for (r, _c) in l25_cells.keys()), default=2)
    xl_l25_by_id = {}
    for r in range(3, max_l25_r + 1):
        eid = str(l25_cells.get((r, "A"), "")).strip()
        if eid:
            xl_l25_by_id[eid] = r
    layered_sync_issues = []
    for el in layered_els:
        eid = str(el.get("element_id") or "").strip()
        r = xl_l25_by_id.get(eid)
        if r is None:
            layered_sync_issues.append(f"MISSING_LAYERED_25D_IN_EXCEL: '{eid}' missing from CauKien_25D sheet")
            continue
        proj_a = el.get("projection_area_m2")
        if proj_a is None:
            proj_a = el.get("area_m2")
        fp = el.get("footprint_polygon") or []
        xl_e = str(l25_cells.get((r, "E"), "")).strip()
        if len(fp) >= 3 and (proj_a is None or float(proj_a) <= 0.0001):
            layered_sync_issues.append(f"ZERO_PROJECTION_AREA_WITH_FOOTPRINT ({eid}): footprint has {len(fp)} pts but area={proj_a}")
        if proj_a is not None:
            if xl_e == "":
                layered_sync_issues.append(f"CauKien_25D!E{r} ({eid}): Excel area blank != JSON {float(proj_a):.3f}")
            else:
                try:
                    if abs(float(xl_e) - float(proj_a)) > 0.02:
                        layered_sync_issues.append(f"CauKien_25D!E{r} ({eid}): Excel area={xl_e} != JSON {float(proj_a):.3f}")
                except Exception:
                    layered_sync_issues.append(f"CauKien_25D!E{r} ({eid}): non-numeric area '{xl_e}'")
    for extra_eid in [k for k in xl_l25_by_id if k not in {str(e.get("element_id") or "").strip() for e in layered_els}]:
        layered_sync_issues.append(f"EXTRA_LAYERED_25D_IN_EXCEL: '{extra_eid}'")

    # Audit Tuong_HoanThien sheet (Group A: wall net areas, source handles, duplicates, missing/extra rows & thresholds!)
    walls_src = report.get("walls") or []
    thresholds_src = report.get("wall_thresholds") or []
    th_cells = _read_xlsx_sheet_cells(xlsx_path, "Tuong_HoanThien")
    max_th_r = max((r for (r, _c) in th_cells.keys()), default=2)
    xl_walls_rows = []
    xl_thresh_rows = []
    for r in range(3, max_th_r + 1):
        col_a = str(th_cells.get((r, "A"), "")).strip()
        if col_a.startswith("TỔNG "):
            break
        col_c = str(th_cells.get((r, "C"), "")).strip()
        col_d = str(th_cells.get((r, "D"), "")).strip()
        if not col_c:
            continue
        if col_d == "Tường cắt 2D":
            xl_walls_rows.append((col_c, r))
        elif col_d.startswith("Ngưỡng cửa"):
            xl_thresh_rows.append((col_c, r))

    wall_sync_issues = []
    xl_walls_by_id = {}
    for wid, r in xl_walls_rows:
        if wid in xl_walls_by_id:
            wall_sync_issues.append(f"DUPLICATE_WALL_IN_EXCEL: Tuong_HoanThien!C{r} duplicate wall_id '{wid}' (first at row {xl_walls_by_id[wid]})")
        else:
            xl_walls_by_id[wid] = r

    src_wall_ids = []
    wall_net_area_sum = 0.0
    for w in walls_src:
        wid = str(w.get("wall_id") or "").strip()
        src_wall_ids.append(wid)
        r = xl_walls_by_id.get(wid)
        if r is None:
            wall_sync_issues.append(f"MISSING_WALL_IN_EXCEL: wall_id '{wid}' missing from Tuong_HoanThien sheet")
            continue
        raw_fp = w.get("net_footprint_area_m2")
        if raw_fp is None:
            raw_fp = w.get("footprint_area_m2")
        xl_i = str(th_cells.get((r, "I"), "")).strip()
        xl_t = str(th_cells.get((r, "T"), "")).strip()
        if raw_fp is None:
            if xl_i != "":
                wall_sync_issues.append(f"Tuong_HoanThien!I{r} ({wid}): expected blank when JSON area missing, found '{xl_i}'")
        else:
            exp_fp = round(float(raw_fp), 4)
            if xl_i == "":
                wall_sync_issues.append(f"Tuong_HoanThien!I{r} ({wid}): Excel wall area is BLANK != JSON {exp_fp:.4f} m²")
            else:
                try:
                    got_fp = float(xl_i)
                    if abs(got_fp - exp_fp) > 0.01:
                        wall_sync_issues.append(f"Tuong_HoanThien!I{r} ({wid}): Excel wall area={got_fp:.4f} != JSON {exp_fp:.4f} m²")
                    else:
                        wall_net_area_sum += got_fp
                except Exception:
                    wall_sync_issues.append(f"Tuong_HoanThien!I{r} ({wid}): non-numeric wall area '{xl_i}'")
        exp_segs = format_wall_segments(w)
        exp_handles = [h.strip().upper() for h in exp_segs.split(",") if h.strip()]
        if exp_handles:
            if not xl_t:
                wall_sync_issues.append(f"Tuong_HoanThien!T{r} ({wid}): Excel source handle cell is BLANK (expected '{exp_segs}')")
            else:
                xl_t_u = xl_t.upper()
                missing_hs = [h for h in exp_handles if h not in xl_t_u]
                if missing_hs:
                    wall_sync_issues.append(f"Tuong_HoanThien!T{r} ({wid}): Excel source handles='{xl_t}' missing/swapped expected {missing_hs} (expected '{exp_segs}')")

    for wid, r in xl_walls_rows:
        if wid not in set(src_wall_ids):
            wall_sync_issues.append(f"EXTRA_WALL_IN_EXCEL: Tuong_HoanThien!C{r} wall_id '{wid}' not present in source JSON")

    # Audit threshold rows if present
    xl_thresh_by_id = {}
    for tid, r in xl_thresh_rows:
        if tid in xl_thresh_by_id:
            wall_sync_issues.append(f"DUPLICATE_THRESHOLD_IN_EXCEL: Tuong_HoanThien!C{r} duplicate threshold_id '{tid}'")
        else:
            xl_thresh_by_id[tid] = r
    threshold_area_sum = 0.0
    for th_item in thresholds_src:
        tid = str(th_item.get("threshold_id") or th_item.get("opening_id") or "NGUONG-CUA").strip()
        r = xl_thresh_by_id.get(tid)
        if r is None:
            wall_sync_issues.append(f"MISSING_THRESHOLD_IN_EXCEL: threshold_id '{tid}' missing from Tuong_HoanThien")
            continue
        raw_ta = th_item.get("area_m2") if th_item.get("area_m2") is not None else th_item.get("threshold_area_m2")
        xl_i = str(th_cells.get((r, "I"), "")).strip()
        xl_t = str(th_cells.get((r, "T"), "")).strip()
        if raw_ta is not None:
            exp_ta = round(float(raw_ta), 4)
            try:
                got_ta = float(xl_i)
                if abs(got_ta - exp_ta) > 0.01:
                    wall_sync_issues.append(f"Tuong_HoanThien!I{r} ({tid}): Excel threshold={got_ta:.4f} != JSON {exp_ta:.4f} m²")
                else:
                    threshold_area_sum += got_ta
            except Exception:
                wall_sync_issues.append(f"Tuong_HoanThien!I{r} ({tid}): invalid threshold area '{xl_i}'")
        exp_t_segs = format_wall_segments(th_item)
        if exp_t_segs and exp_t_segs.upper() not in xl_t.upper():
            wall_sync_issues.append(f"Tuong_HoanThien!T{r} ({tid}): threshold handle '{xl_t}' != expected '{exp_t_segs}'")

    # Audit Nguon_QuyTac metadata (units, drawing_id/revision, and real grid_cell_mm — NO hardcoded 25mm!)
    nq_cells = _read_xlsx_sheet_cells(xlsx_path, "Nguon_QuyTac")
    nq_map = {}
    max_nq_r = max((r for (r, _c) in nq_cells.keys()), default=2)
    for r in range(3, max_nq_r + 1):
        k_txt = str(nq_cells.get((r, "A"), "")).strip()
        v_txt = str(nq_cells.get((r, "B"), "")).strip()
        if k_txt:
            nq_map[k_txt] = v_txt
    metadata_sync_issues = []
    exp_units = str(report.get("units", "millimeters")).strip()
    got_units = nq_map.get("Đơn vị bản vẽ (INSUNITS)", "")
    if got_units and got_units.lower() != exp_units.lower():
        metadata_sync_issues.append(f"METADATA_UNITS_MISMATCH: Nguon_QuyTac='{got_units}' != source='{exp_units}'")
    rep_grid_mm = _resolve_report_grid_cell_mm(report)
    rep_grid_str = _format_grid_cell_mm(rep_grid_mm)
    exp_grid_val = (
        f"{rep_grid_str} ({rep_grid_mm:g} mm)"
        if rep_grid_str and rep_grid_mm is not None
        else "Chưa có thông số độ phân giải lưới (null)"
    )
    if "Độ phân giải lưới phân khu (grid_cell_mm)" in nq_map:
        got_grid_val = nq_map["Độ phân giải lưới phân khu (grid_cell_mm)"]
        if got_grid_val != exp_grid_val:
            metadata_sync_issues.append(
                f"METADATA_GRID_CELL_MM_MISMATCH: Nguon_QuyTac='{got_grid_val}' != expected='{exp_grid_val}'"
            )
    else:
        metadata_sync_issues.append("MISSING_METADATA_GRID_CELL_MM_IN_NGUON_QUYTAC")

    # Item 2 Zero-Object Guard: NEVER return PASS on 0 checked objects!
    total_checked = len(spaces) + len(openings) + len(layered_els) + len(walls_src)
    zero_object_issues = []
    if total_checked == 0 and not allow_empty_approved:
        zero_object_issues.append(
            "ZERO_OBJECTS_CHECKED_INVALID_SYNC: source JSON contains 0 spaces, 0 openings, 0 walls, and 0 layered elements — vacuous PASS forbidden"
        )
    zero_object_guard_passed = len(zero_object_issues) == 0

    all_sync_issues = zero_object_issues + metadata_sync_issues + space_sync_issues + door_sync_issues + layered_sync_issues + wall_sync_issues
    sync_ok = (len(all_sync_issues) == 0) and zero_object_guard_passed
    gov_ok = (len(findings) == 0) and sync_ok
    return {
        "metric_domain": "data_sync_and_governance_only",
        "xlsx_path": xlsx_path,
        "source_json_path": source_json_path,
        "tamper_or_stale_count": len(findings),
        "accepted_approved_rows": accepted_rows,
        "rejected_rows": rejected_rows,
        "findings": findings,
        "metadata_sync_issues": metadata_sync_issues,
        "report_grid_cell_mm": rep_grid_mm,
        "space_sync_checked": len(spaces),
        "space_sync_issues": space_sync_issues,
        "door_sync_checked": len(openings),
        "door_sync_issues": door_sync_issues,
        "wall_sync_checked": len(walls_src),
        "wall_sync_issues": wall_sync_issues,
        "wall_net_area_sum_m2": round(wall_net_area_sum, 4),
        "threshold_sync_checked": len(thresholds_src),
        "threshold_area_sum_m2": round(threshold_area_sum, 4),
        "layered_25d_sync_checked": len(layered_els),
        "layered_25d_sync_issues": layered_sync_issues,
        "zero_object_guard_passed": zero_object_guard_passed,
        "zero_object_issues": zero_object_issues,
        "sync_pass": sync_ok,
        "governance_pass": gov_ok,
        "data_sync_accuracy": {
            "metric_scope": "data_sync_only_not_recognition_accuracy",
            "sync_verdict": "PASS" if sync_ok else ("FAIL_ZERO_OBJECTS" if not zero_object_guard_passed else "FAIL"),
            "sync_pass": sync_ok,
            "zero_object_guard_passed": zero_object_guard_passed,
            "spaces_checked": len(spaces),
            "openings_checked": len(openings),
            "walls_checked": len(walls_src),
            "layered_25d_checked": len(layered_els),
            "total_sync_issues": len(all_sync_issues),
        },
    }


def _collect_unique_ids(
    items: list,
    get_id,
    *,
    source_tag: str,
    entity_tag: str,
    issues: list,
) -> tuple[list[str], dict]:
    """Enforce non-empty and unique IDs across raw, summary, and Excel tables."""
    ordered: list[str] = []
    by_id: dict = {}
    dup_seen: set[str] = set()
    for idx, item in enumerate(items):
        eid = str(get_id(item) or "").strip()
        if not eid:
            issues.append(f"{source_tag}_{entity_tag}_EMPTY_ID (index={idx})")
            continue
        ordered.append(eid)
        if eid in by_id:
            if eid not in dup_seen:
                issues.append(f"{source_tag}_{entity_tag}_DUPLICATE_ID ({eid})")
                dup_seen.add(eid)
        else:
            by_id[eid] = item
    return ordered, by_id


def _check_id_set_equality(
    expected_ids: set[str],
    actual_ids: set[str],
    *,
    prefix: str,
    issues: list,
) -> None:
    missing = sorted(expected_ids - actual_ids)
    extra = sorted(actual_ids - expected_ids)
    if missing:
        issues.append(f"{prefix}_MISSING_IDS: {missing}")
    if extra:
        issues.append(f"{prefix}_UNEXPECTED_IDS: {extra}")


def reconcile_native_summary_against_raw_and_excel(
    summary_json_path: str,
    source_json_path: str,
    xlsx_path: str,
    *,
    is_filtered_subset: bool = False,
    expected_space_id_filter: str = "",
) -> dict:
    """Field-by-field 3-way reconciliation: Native MCP `export_takeoff_summary` <-> Raw Recognition <-> Excel (.xlsx).

    Enforces:
      - Non-empty & unique IDs in raw, summary, and Excel (Spaces, Openings, Walls, Fixtures).
      - Exact ID set equality (NOT just row count!) for full-floor summaries.
      - Explicit scope (`provenance_summary.space_id_filter` or `--filtered-space-id`) and exact expected subset
        computation using the native `build_takeoff_summary` filtering rules for filtered summaries.
      - Exact header count parity (`provenance_summary.total_*`, space/wall breakdowns, `needs_confirmation_count`)
        against actual summary rows.
    Tampering a single value, duplicating one row to replace another, dropping a row from a filtered subset,
    dropping a handle, swapping two entity IDs, or mismatching `grid_cell_mm` ALL FAIL!
    """
    with open(summary_json_path, "r", encoding="utf-8-sig") as sf:
        sum_payload = json.load(sf)
    summary = sum_payload.get("summary") if isinstance(sum_payload.get("summary"), dict) else sum_payload
    ps = summary.get("provenance_summary") or {}

    with open(source_json_path, "r", encoding="utf-8-sig") as rf:
        raw_payload = json.load(rf)
    raw = raw_payload.get("report") if isinstance(raw_payload.get("report"), dict) else raw_payload

    issues: list = []

    # 1. Header governance, scope & metadata
    if ps.get("boq_release_allowed") is not False:
        issues.append(f"SUMMARY_BOQ_LOCK_VIOLATED: boq_release_allowed={ps.get('boq_release_allowed')!r}")
    if ps.get("approved_model") != 0:
        issues.append(f"SUMMARY_APPROVED_MODEL_NONZERO: approved_model={ps.get('approved_model')!r}")

    ps_scope_kind = str(ps.get("scope_kind") or "").strip().lower()
    ps_space_filter = str(ps.get("space_id_filter") or "").strip()
    cli_space_filter = str(expected_space_id_filter or "").strip()
    resolved_space_filter = ""

    if is_filtered_subset:
        if ps_scope_kind and ps_scope_kind != "filtered_space":
            issues.append(f"SUMMARY_SCOPE_MISMATCH_EXPECTED_FILTERED: scope_kind='{ps_scope_kind}'")
        if ps_space_filter and cli_space_filter and ps_space_filter.upper() != cli_space_filter.upper():
            issues.append(
                f"SUMMARY_FILTERED_SCOPE_CONFLICT: summary space_id_filter='{ps_space_filter}' != cli='{cli_space_filter}'"
            )
        resolved_space_filter = ps_space_filter or cli_space_filter
        if not resolved_space_filter:
            issues.append(
                "SUMMARY_FILTERED_SCOPE_MISSING: filtered summary requires explicit provenance_summary.space_id_filter or --filtered-space-id"
            )
    else:
        if ps_scope_kind and ps_scope_kind != "full_floor":
            issues.append(f"SUMMARY_SCOPE_MISMATCH_EXPECTED_FULL_FLOOR: scope_kind='{ps_scope_kind}'")
        if ps_space_filter:
            issues.append(f"SUMMARY_UNEXPECTED_SPACE_FILTER_ON_FULL_FLOOR: space_id_filter='{ps_space_filter}'")

    sum_dwg_id = str(ps.get("drawing_id") or "").strip()
    raw_dwg_id = str(raw.get("drawing_id") or "").strip()
    if not sum_dwg_id:
        issues.append("SUMMARY_MISSING_DRAWING_ID")
    elif raw_dwg_id and sum_dwg_id != raw_dwg_id:
        issues.append(f"SUMMARY_DRAWING_ID_MISMATCH: summary='{sum_dwg_id}' != raw='{raw_dwg_id}'")

    sum_rev = str(ps.get("drawing_revision") or "").strip()
    raw_rev = str(raw.get("drawing_revision") or "").strip()
    if not sum_rev:
        issues.append("SUMMARY_MISSING_DRAWING_REVISION")
    elif raw_rev and sum_rev != raw_rev:
        issues.append(f"SUMMARY_REVISION_MISMATCH: summary='{sum_rev}' != raw='{raw_rev}'")

    sum_units = str(ps.get("units") or "").strip().lower()
    raw_units = str(raw.get("units") or "").strip().lower()
    if raw_units and sum_units != raw_units:
        issues.append(f"SUMMARY_UNITS_MISMATCH: summary='{sum_units}' != raw='{raw_units}'")

    sum_grid = ps.get("grid_cell_mm")
    raw_grid = _resolve_report_grid_cell_mm(raw)
    if (sum_grid is None) != (raw_grid is None):
        issues.append(f"SUMMARY_GRID_CELL_MM_MISMATCH: summary={sum_grid!r} != raw={raw_grid!r}")
    elif sum_grid is not None and raw_grid is not None and abs(float(sum_grid) - float(raw_grid)) > 0.01:
        issues.append(f"SUMMARY_GRID_CELL_MM_MISMATCH: summary={sum_grid} != raw={raw_grid}")

    # Verify Nguon_QuyTac sheet matches summary header metadata
    nq_cells = _read_xlsx_sheet_cells(xlsx_path, "Nguon_QuyTac")
    nq_map = {
        str(nq_cells.get((r, "A"), "")).strip(): str(nq_cells.get((r, "B"), "")).strip()
        for r in range(3, max((r for (r, _c) in nq_cells.keys()), default=2) + 1)
        if str(nq_cells.get((r, "A"), "")).strip()
    }
    xl_units = nq_map.get("Đơn vị bản vẽ (INSUNITS)", "").strip().lower()
    if sum_units and xl_units and xl_units != sum_units:
        issues.append(f"EXCEL_UNITS_MISMATCH_VS_SUMMARY: excel='{xl_units}' != summary='{sum_units}'")
    xl_dwg_rev = nq_map.get("Định danh bản vẽ & Revision (drawing_id / revision)", "")
    if sum_dwg_id and sum_dwg_id not in xl_dwg_rev:
        issues.append(f"EXCEL_MISSING_DRAWING_ID_VS_SUMMARY: '{sum_dwg_id}' not in '{xl_dwg_rev}'")
    if sum_rev and sum_rev not in xl_dwg_rev:
        issues.append(f"EXCEL_MISSING_REVISION_VS_SUMMARY: '{sum_rev}' not in '{xl_dwg_rev}'")
    exp_grid_str = _format_grid_cell_mm(sum_grid)
    exp_grid_meta = (
        f"{exp_grid_str} ({float(sum_grid):g} mm)"
        if exp_grid_str and sum_grid is not None
        else "Chưa có thông số độ phân giải lưới (null)"
    )
    if nq_map.get("Độ phân giải lưới phân khu (grid_cell_mm)") != exp_grid_meta:
        issues.append(
            f"EXCEL_GRID_CELL_MM_MISMATCH_VS_SUMMARY: excel='{nq_map.get('Độ phân giải lưới phân khu (grid_cell_mm)')}' != summary_expected='{exp_grid_meta}'"
        )

    # Index Excel sheets by stable ID — enforcing non-empty & unique IDs across all 4 sheets!
    phong_cells = _read_xlsx_sheet_cells(xlsx_path, "Phong")
    xl_phong_rows = []
    for r in range(3, max((r for (r, _c) in phong_cells.keys()), default=2) + 1):
        col_a = str(phong_cells.get((r, "A"), "")).strip()
        if col_a.startswith(("TỔNG ", "PHÂN TÁCH ")):
            break
        if any(str(phong_cells.get((r, c), "")).strip() for c in ("A", "C", "D", "H")):
            xl_phong_rows.append((r, str(phong_cells.get((r, "C"), "")).strip()))
    _, xl_phong_map = _collect_unique_ids(
        xl_phong_rows, lambda t: t[1], source_tag="EXCEL", entity_tag="SPACE", issues=issues
    )
    xl_phong = {sid: item[0] for sid, item in xl_phong_map.items()}

    cua_cells = _read_xlsx_sheet_cells(xlsx_path, "Cua")
    xl_cua_rows = []
    for r in range(3, max((r for (r, _c) in cua_cells.keys()), default=2) + 1):
        col_a = str(cua_cells.get((r, "A"), "")).strip()
        if col_a.startswith("TỔNG "):
            break
        if any(str(cua_cells.get((r, c), "")).strip() for c in ("A", "C", "D", "S")):
            col_s = str(cua_cells.get((r, "S"), "")).strip()
            xl_cua_rows.append((r, _extract_id_from_stable(col_s)))
    _, xl_cua_map = _collect_unique_ids(
        xl_cua_rows, lambda t: t[1], source_tag="EXCEL", entity_tag="OPENING", issues=issues
    )
    xl_cua_by_id = {oid: item[0] for oid, item in xl_cua_map.items()}

    th_cells = _read_xlsx_sheet_cells(xlsx_path, "Tuong_HoanThien")
    xl_wall_rows = []
    for r in range(3, max((r for (r, _c) in th_cells.keys()), default=2) + 1):
        col_a = str(th_cells.get((r, "A"), "")).strip()
        if col_a.startswith("TỔNG "):
            break
        if str(th_cells.get((r, "D"), "")).strip() == "Tường cắt 2D":
            xl_wall_rows.append((r, str(th_cells.get((r, "C"), "")).strip()))
    _, xl_wall_map = _collect_unique_ids(
        xl_wall_rows, lambda t: t[1], source_tag="EXCEL", entity_tag="WALL", issues=issues
    )
    xl_walls = {wid: item[0] for wid, item in xl_wall_map.items()}

    vd_cells = _read_xlsx_sheet_cells(xlsx_path, "VatDung")
    xl_fx_rows = []
    for r in range(3, max((r for (r, _c) in vd_cells.keys()), default=2) + 1):
        col_a = str(vd_cells.get((r, "A"), "")).strip()
        if col_a.startswith("TỔNG "):
            break
        if any(str(vd_cells.get((r, c), "")).strip() for c in ("A", "C", "D", "N")):
            xl_fx_rows.append((r, str(vd_cells.get((r, "C"), "")).strip()))
    _, xl_fx_map = _collect_unique_ids(
        xl_fx_rows, lambda t: t[1], source_tag="EXCEL", entity_tag="FIXTURE", issues=issues
    )
    xl_fixtures = {fid: item[0] for fid, item in xl_fx_map.items()}

    # Validate non-empty & unique IDs in raw JSON
    raw_space_list = raw.get("spaces") or []
    raw_opening_list = raw.get("openings") or []
    raw_wall_list = raw.get("walls") or []
    raw_fixture_list = raw.get("fixtures") or []
    _, raw_spaces = _collect_unique_ids(
        raw_space_list, lambda x: x.get("space_id"), source_tag="RAW", entity_tag="SPACE", issues=issues
    )
    _, raw_openings = _collect_unique_ids(
        raw_opening_list, lambda x: x.get("opening_id"), source_tag="RAW", entity_tag="OPENING", issues=issues
    )
    _, raw_walls = _collect_unique_ids(
        raw_wall_list, lambda x: x.get("wall_id"), source_tag="RAW", entity_tag="WALL", issues=issues
    )
    _, raw_fixtures = _collect_unique_ids(
        raw_fixture_list, lambda x: x.get("fixture_id"), source_tag="RAW", entity_tag="FIXTURE", issues=issues
    )

    # Validate non-empty & unique IDs in summary JSON
    sum_spaces = summary.get("spaces") or []
    sum_openings = summary.get("openings") or []
    sum_walls = summary.get("walls") or []
    sum_fixtures = summary.get("fixtures") or []
    _, sum_spaces_by_id = _collect_unique_ids(
        sum_spaces, lambda x: x.get("space_id"), source_tag="SUMMARY", entity_tag="SPACE", issues=issues
    )
    _, sum_openings_by_id = _collect_unique_ids(
        sum_openings, lambda x: x.get("opening_id"), source_tag="SUMMARY", entity_tag="OPENING", issues=issues
    )
    _, sum_walls_by_id = _collect_unique_ids(
        sum_walls, lambda x: x.get("wall_id"), source_tag="SUMMARY", entity_tag="WALL", issues=issues
    )
    _, sum_fixtures_by_id = _collect_unique_ids(
        sum_fixtures, lambda x: x.get("fixture_id"), source_tag="SUMMARY", entity_tag="FIXTURE", issues=issues
    )

    # Derive exact expected ID sets (full floor OR exact native filtered-space rule from takeoff_summary.rs!)
    if is_filtered_subset:
        if resolved_space_filter:
            f_up = resolved_space_filter.upper()
            exp_spaces_objs = [s for s in raw_space_list if str(s.get("space_id") or "").strip().upper() == f_up]
            if not exp_spaces_objs:
                issues.append(f"SUMMARY_FILTERED_SPACE_NOT_IN_RAW: space_id_filter='{resolved_space_filter}'")
            exp_space_ids = {str(s.get("space_id") or "").strip() for s in exp_spaces_objs if str(s.get("space_id") or "").strip()}
            exp_space_handles = {
                str(h).strip().upper()
                for s in exp_spaces_objs
                for h in (s.get("source_handles") or [])
                if str(h).strip()
            }
            exp_opening_ids = {
                str(o.get("opening_id") or "").strip()
                for o in raw_opening_list
                if str(o.get("opening_id") or "").strip()
                and any(sid in exp_space_ids for sid in (o.get("adjacent_space_ids") or []))
            }
            exp_wall_ids = {
                str(w.get("wall_id") or "").strip()
                for w in raw_wall_list
                if str(w.get("wall_id") or "").strip()
                and str((w.get("provenance") or {}).get("handle") or "").strip().upper() in exp_space_handles
            }
            exp_fixture_ids = {
                str(fx.get("fixture_id") or "").strip()
                for fx in raw_fixture_list
                if str(fx.get("fixture_id") or "").strip() and fx.get("space_id") in exp_space_ids
            }
        else:
            exp_space_ids = set()
            exp_opening_ids = set()
            exp_wall_ids = set()
            exp_fixture_ids = set()
    else:
        exp_space_ids = set(raw_spaces.keys())
        exp_opening_ids = set(raw_openings.keys())
        exp_wall_ids = set(raw_walls.keys())
        exp_fixture_ids = set(raw_fixtures.keys())

    # Exact ID set checks: summary vs expected (BOTH full floor AND filtered subset!)
    if not is_filtered_subset or resolved_space_filter:
        _check_id_set_equality(exp_space_ids, set(sum_spaces_by_id.keys()), prefix="SUMMARY_SPACE_VS_EXPECTED", issues=issues)
        _check_id_set_equality(exp_opening_ids, set(sum_openings_by_id.keys()), prefix="SUMMARY_OPENING_VS_EXPECTED", issues=issues)
        _check_id_set_equality(exp_wall_ids, set(sum_walls_by_id.keys()), prefix="SUMMARY_WALL_VS_EXPECTED", issues=issues)
        _check_id_set_equality(exp_fixture_ids, set(sum_fixtures_by_id.keys()), prefix="SUMMARY_FIXTURE_VS_EXPECTED", issues=issues)

    # Exact ID set checks: Excel vs raw (full floor) or expected subset contained in Excel (filtered)
    if not is_filtered_subset:
        _check_id_set_equality(set(raw_spaces.keys()), set(xl_phong.keys()), prefix="EXCEL_SPACE_VS_RAW", issues=issues)
        _check_id_set_equality(set(raw_openings.keys()), set(xl_cua_by_id.keys()), prefix="EXCEL_OPENING_VS_RAW", issues=issues)
        _check_id_set_equality(set(raw_walls.keys()), set(xl_walls.keys()), prefix="EXCEL_WALL_VS_RAW", issues=issues)
        _check_id_set_equality(set(raw_fixtures.keys()), set(xl_fixtures.keys()), prefix="EXCEL_FIXTURE_VS_RAW", issues=issues)
    elif resolved_space_filter:
        for lbl, exp_s, xl_s in (
            ("EXCEL_FILTERED_SPACE", exp_space_ids, set(xl_phong.keys())),
            ("EXCEL_FILTERED_OPENING", exp_opening_ids, set(xl_cua_by_id.keys())),
            ("EXCEL_FILTERED_WALL", exp_wall_ids, set(xl_walls.keys())),
            ("EXCEL_FILTERED_FIXTURE", exp_fixture_ids, set(xl_fixtures.keys())),
        ):
            missing_xl = sorted(exp_s - xl_s)
            if missing_xl:
                issues.append(f"{lbl}_MISSING_IDS: {missing_xl}")

    # Reconcile provenance_summary header counts against actual summary row lists!
    actual_confirmed_sp = sum(
        1
        for s in sum_spaces
        if (not bool(s.get("needs_confirmation"))) and str(s.get("measurement_kind") or "") == "direct_measurement"
    )
    actual_pending_sp = len(sum_spaces) - actual_confirmed_sp
    actual_unique_direct_w = sum(
        1
        for w in sum_walls
        if str(w.get("overlap_status") or "") == "unique" and str(w.get("measurement_kind") or "") == "direct_measurement"
    )
    actual_pending_w = len(sum_walls) - actual_unique_direct_w
    actual_nc = len(summary.get("needs_confirmation") or [])
    header_checks = [
        ("total_spaces", len(sum_spaces), "SUMMARY_HEADER_TOTAL_SPACES_MISMATCH"),
        ("confirmed_eligible_space_count", actual_confirmed_sp, "SUMMARY_HEADER_CONFIRMED_SPACES_MISMATCH"),
        ("pending_review_space_count", actual_pending_sp, "SUMMARY_HEADER_PENDING_SPACES_MISMATCH"),
        ("total_openings", len(sum_openings), "SUMMARY_HEADER_TOTAL_OPENINGS_MISMATCH"),
        ("total_walls", len(sum_walls), "SUMMARY_HEADER_TOTAL_WALLS_MISMATCH"),
        ("unique_direct_wall_count", actual_unique_direct_w, "SUMMARY_HEADER_UNIQUE_DIRECT_WALLS_MISMATCH"),
        ("pending_review_wall_count", actual_pending_w, "SUMMARY_HEADER_PENDING_WALLS_MISMATCH"),
        ("total_fixtures", len(sum_fixtures), "SUMMARY_HEADER_TOTAL_FIXTURES_MISMATCH"),
        ("needs_confirmation_count", actual_nc, "SUMMARY_HEADER_NEEDS_CONFIRMATION_MISMATCH"),
    ]
    for hkey, actual_val, err_code in header_checks:
        hdr_val = ps.get(hkey)
        if hdr_val is None:
            issues.append(f"{err_code}: header missing '{hkey}' (actual={actual_val})")
        elif int(hdr_val) != int(actual_val):
            issues.append(f"{err_code}: header {hkey}={hdr_val} != actual={actual_val}")

    # 2. Spaces field-by-field reconciliation
    for srow in sum_spaces:
        sid = str(srow.get("space_id") or "").strip()
        if not sid:
            continue
        if srow.get("drawing_id") != sum_dwg_id or srow.get("revision") != sum_rev:
            issues.append(f"SUMMARY_SPACE_PROVENANCE_HEADER_MISMATCH ({sid})")
        sh = [str(h).strip().upper() for h in (srow.get("source_handles") or []) if str(h).strip()]
        if not sh:
            issues.append(f"SUMMARY_SPACE_MISSING_HANDLES ({sid})")
        rsp = raw_spaces.get(sid)
        if rsp is None:
            issues.append(f"SUMMARY_SPACE_NOT_IN_RAW ({sid})")
            continue
        r = xl_phong.get(sid)
        if r is None:
            issues.append(f"SUMMARY_SPACE_NOT_IN_EXCEL ({sid})")
            continue
        # Handle parity (detect dropped or swapped handles!)
        raw_sh = {str(h).strip().upper() for h in (rsp.get("source_handles") or []) if str(h).strip()}
        xl_src = str(phong_cells.get((r, "V"), "")).upper()
        for h in sh:
            if h not in raw_sh:
                issues.append(f"SUMMARY_SPACE_HANDLE_MISMATCH_RAW ({sid}): handle '{h}' not in raw {sorted(raw_sh)}")
            if h not in xl_src:
                issues.append(f"SUMMARY_SPACE_HANDLE_MISSING_EXCEL ({sid}): handle '{h}' not in Phong!V{r}='{xl_src}'")
        if raw_sh and not raw_sh.issubset(set(sh)):
            issues.append(f"SUMMARY_SPACE_DROPPED_RAW_HANDLES ({sid}): missing {sorted(raw_sh - set(sh))}")
        # Boundary hash parity (catches ID-swapped spaces!)
        sbhash = str(srow.get("boundary_hash") or "").strip()
        if sbhash != str(rsp.get("boundary_hash") or "").strip():
            issues.append(f"SUMMARY_SPACE_HASH_MISMATCH_RAW ({sid}): '{sbhash}' != '{rsp.get('boundary_hash')}'")
        if sbhash and sbhash not in str(phong_cells.get((r, "J"), "")):
            issues.append(f"SUMMARY_SPACE_HASH_MISMATCH_EXCEL ({sid}): '{sbhash}' not in Phong!J{r}='{phong_cells.get((r, 'J'), '')}'")
        # Area & perimeter parity
        sa = float(srow.get("area_m2", 0.0))
        ra = float(rsp.get("area_m2", 0.0))
        if abs(sa - ra) > 0.02:
            issues.append(f"SUMMARY_SPACE_AREA_MISMATCH_RAW ({sid}): summary={sa} != raw={ra}")
        try:
            xa = float(phong_cells.get((r, "H"), ""))
            if abs(sa - xa) > 0.02:
                issues.append(f"SUMMARY_SPACE_AREA_MISMATCH_EXCEL ({sid}): summary={sa} != Phong!H{r}={xa}")
        except Exception:
            issues.append(f"SUMMARY_SPACE_EXCEL_AREA_INVALID ({sid}): Phong!H{r}='{phong_cells.get((r, 'H'), '')}'")
        # Measurement kind & grid_cell_mm parity
        smk = str(srow.get("measurement_kind") or "unknown")
        sgc = srow.get("grid_cell_mm")
        rmk = str(rsp.get("measurement_kind") or "unknown")
        rgc = _resolve_space_grid_cell_mm(rsp, raw)
        if smk != rmk:
            issues.append(f"SUMMARY_SPACE_MEAS_KIND_MISMATCH_RAW ({sid}): '{smk}' != '{rmk}'")
        if (sgc is None) != (rgc is None) or (sgc is not None and rgc is not None and abs(float(sgc) - float(rgc)) > 0.01):
            issues.append(f"SUMMARY_SPACE_GRID_CELL_MISMATCH_RAW ({sid}): summary={sgc!r} != raw={rgc!r}")
        exp_mk_vi = measurement_kind_vi(smk, sgc)
        got_mk_vi = str(phong_cells.get((r, "G"), ""))
        if got_mk_vi != exp_mk_vi:
            issues.append(f"SUMMARY_SPACE_MEAS_KIND_MISMATCH_EXCEL ({sid}): Phong!G{r}='{got_mk_vi}' != expected='{exp_mk_vi}'")
        # Approval status governance
        xl_q = str(phong_cells.get((r, "Q"), "")).strip()
        if srow.get("needs_confirmation") and xl_q == "Đã duyệt":
            issues.append(f"SUMMARY_SPACE_UNCONFIRMED_APPROVED_IN_EXCEL ({sid}): Phong!Q{r}='{xl_q}'")

    # 3. Openings field-by-field reconciliation
    for orow in sum_openings:
        oid = str(orow.get("opening_id") or "").strip()
        if not oid:
            continue
        oh = str(orow.get("handle") or "").strip().upper()
        if not oh:
            issues.append(f"SUMMARY_OPENING_MISSING_HANDLE ({oid})")
        rop = raw_openings.get(oid)
        if rop is None:
            issues.append(f"SUMMARY_OPENING_NOT_IN_RAW ({oid})")
            continue
        r = xl_cua_by_id.get(oid)
        if r is None:
            issues.append(f"SUMMARY_OPENING_NOT_IN_EXCEL ({oid})")
            continue
        raw_h = str((rop.get("provenance") or {}).get("handle") or "").strip().upper()
        if oh != raw_h:
            issues.append(f"SUMMARY_OPENING_HANDLE_MISMATCH_RAW ({oid}): summary='{oh}' != raw='{raw_h}'")
        xl_s = str(cua_cells.get((r, "S"), ""))
        xl_h = _extract_handle_from_stable(xl_s)
        if oh != xl_h:
            issues.append(f"SUMMARY_OPENING_HANDLE_MISMATCH_EXCEL ({oid}): summary='{oh}' != Cua!S{r} handle='{xl_h}'")
        sw = float(orow.get("width_mm", 0.0))
        rw = float(rop.get("width_mm", 0.0))
        if abs(sw - rw) > 0.5:
            issues.append(f"SUMMARY_OPENING_WIDTH_MISMATCH_RAW ({oid}): summary={sw} != raw={rw}")
        try:
            xw = float(cua_cells.get((r, "G"), ""))
            if abs(sw - xw) > 0.5:
                issues.append(f"SUMMARY_OPENING_WIDTH_MISMATCH_EXCEL ({oid}): summary={sw} != Cua!G{r}={xw}")
        except Exception:
            issues.append(f"SUMMARY_OPENING_EXCEL_WIDTH_INVALID ({oid}): Cua!G{r}='{cua_cells.get((r, 'G'), '')}'")
        exp_k_vi = opening_kind_vi(str(orow.get("opening_kind") or ""))
        got_k_vi = str(cua_cells.get((r, "D"), "")).strip()
        if exp_k_vi and got_k_vi != exp_k_vi:
            issues.append(f"SUMMARY_OPENING_KIND_MISMATCH_EXCEL ({oid}): Cua!D{r}='{got_k_vi}' != expected='{exp_k_vi}'")

    # 4. Walls field-by-field reconciliation
    for wrow in sum_walls:
        wid = str(wrow.get("wall_id") or "").strip()
        if not wid:
            continue
        wh = str(wrow.get("handle") or "").strip().upper()
        if not wh:
            issues.append(f"SUMMARY_WALL_MISSING_HANDLE ({wid})")
        rw = raw_walls.get(wid)
        if rw is None:
            issues.append(f"SUMMARY_WALL_NOT_IN_RAW ({wid})")
            continue
        r = xl_walls.get(wid)
        if r is None:
            issues.append(f"SUMMARY_WALL_NOT_IN_EXCEL ({wid})")
            continue
        raw_h = str((rw.get("provenance") or {}).get("handle") or "").strip().upper()
        if wh != raw_h:
            issues.append(f"SUMMARY_WALL_HANDLE_MISMATCH_RAW ({wid}): summary='{wh}' != raw='{raw_h}'")
        xl_t = str(th_cells.get((r, "T"), "")).upper()
        if wh not in xl_t:
            issues.append(f"SUMMARY_WALL_HANDLE_MISSING_EXCEL ({wid}): '{wh}' not in Tuong_HoanThien!T{r}='{xl_t}'")
        sfp = float(wrow.get("footprint_area_m2", 0.0))
        try:
            xfp = float(th_cells.get((r, "I"), ""))
            if abs(sfp - xfp) > 0.01:
                issues.append(f"SUMMARY_WALL_AREA_MISMATCH_EXCEL ({wid}): summary={sfp} != Tuong_HoanThien!I{r}={xfp}")
        except Exception:
            issues.append(f"SUMMARY_WALL_EXCEL_AREA_INVALID ({wid})")
        exp_wmk = measurement_kind_vi(str(wrow.get("measurement_kind") or "unknown"))
        if str(th_cells.get((r, "E"), "")).strip() != exp_wmk:
            issues.append(f"SUMMARY_WALL_MEAS_KIND_MISMATCH_EXCEL ({wid}): Tuong_HoanThien!E{r}='{th_cells.get((r, 'E'), '')}' != '{exp_wmk}'")
        exp_wov = wall_overlap_vi(str(wrow.get("overlap_status") or "unknown"))
        if str(th_cells.get((r, "F"), "")).strip() != exp_wov:
            issues.append(f"SUMMARY_WALL_OVERLAP_MISMATCH_EXCEL ({wid}): Tuong_HoanThien!F{r}='{th_cells.get((r, 'F'), '')}' != '{exp_wov}'")

    # 5. Fixtures field-by-field reconciliation
    for frow in sum_fixtures:
        fid = str(frow.get("fixture_id") or "").strip()
        if not fid:
            continue
        fh = str(frow.get("handle") or "").strip().upper()
        if not fh:
            issues.append(f"SUMMARY_FIXTURE_MISSING_HANDLE ({fid})")
        rfx = raw_fixtures.get(fid)
        if rfx is None:
            issues.append(f"SUMMARY_FIXTURE_NOT_IN_RAW ({fid})")
            continue
        r = xl_fixtures.get(fid)
        if r is None:
            issues.append(f"SUMMARY_FIXTURE_NOT_IN_EXCEL ({fid})")
            continue
        raw_h = str((rfx.get("provenance") or {}).get("handle") or "").strip().upper()
        if fh != raw_h:
            issues.append(f"SUMMARY_FIXTURE_HANDLE_MISMATCH_RAW ({fid}): summary='{fh}' != raw='{raw_h}'")
        xl_n = str(vd_cells.get((r, "N"), "")).strip().upper()
        if fh != xl_n:
            issues.append(f"SUMMARY_FIXTURE_HANDLE_MISMATCH_EXCEL ({fid}): summary='{fh}' != VatDung!N{r}='{xl_n}'")
        if frow.get("space_id") != rfx.get("space_id"):
            issues.append(f"SUMMARY_FIXTURE_SPACE_MISMATCH_RAW ({fid}): summary={frow.get('space_id')!r} != raw={rfx.get('space_id')!r}")

    total_rows = len(sum_spaces) + len(sum_openings) + len(sum_walls) + len(sum_fixtures)
    if total_rows == 0:
        issues.append("SUMMARY_ZERO_ROWS_CHECKED_VACUOUS_PASS_FORBIDDEN")

    return {
        "summary_json_path": summary_json_path,
        "scope": "filtered_subset" if is_filtered_subset else "full_floor",
        "space_id_filter": resolved_space_filter or None,
        "reconcile_pass": len(issues) == 0,
        "checked_counts": {
            "spaces": len(sum_spaces),
            "unique_spaces": len(sum_spaces_by_id),
            "expected_spaces": len(exp_space_ids),
            "openings": len(sum_openings),
            "unique_openings": len(sum_openings_by_id),
            "expected_openings": len(exp_opening_ids),
            "walls": len(sum_walls),
            "unique_walls": len(sum_walls_by_id),
            "expected_walls": len(exp_wall_ids),
            "fixtures": len(sum_fixtures),
            "unique_fixtures": len(sum_fixtures_by_id),
            "expected_fixtures": len(exp_fixture_ids),
        },
        "header_verified": {
            "drawing_id": sum_dwg_id,
            "drawing_revision": sum_rev,
            "units": sum_units,
            "grid_cell_mm": sum_grid,
            "scope_kind": ps_scope_kind or ("filtered_space" if is_filtered_subset else "full_floor"),
            "space_id_filter": resolved_space_filter or None,
            "boq_release_allowed": ps.get("boq_release_allowed"),
            "approved_model": ps.get("approved_model"),
        },
        "issues": issues,
    }


def main():
    ap = argparse.ArgumentParser(description="Export MCP_AutoCAD recognition report to 8-sheet Excel (.xlsx) & verify P0.1 governance.")
    ap.add_argument("--input", help="Path to RecognizeArchitecturalPlanResult JSON")
    ap.add_argument("--out-dir", help="Output directory")
    ap.add_argument("--prefix", default="takeoff", help="Output filename prefix")
    ap.add_argument("--dwg-label", default="", help="Override DWG display label (e.g. anonymized label)")
    ap.add_argument("--commit", default="", help="Source git commit SHA for Nguon_QuyTac")
    ap.add_argument("--binary-info", default="", help="Binary hash/version metadata for Nguon_QuyTac")
    ap.add_argument("--verify-excel", default="", help="Run P0.1 MCP re-import governance audit on an edited .xlsx")
    ap.add_argument("--source-json", default="", help="Original recognition JSON for --verify-excel comparison")
    ap.add_argument("--summary-json", default="", help="Native MCP export_takeoff_summary (full floor) JSON for 3-way field-by-field reconciliation")
    ap.add_argument("--filtered-summary-json", action="append", default=[], help="Optional filtered native MCP export_takeoff_summary JSON (e.g. SP-06 subset) for 3-way reconciliation")
    ap.add_argument("--filtered-space-id", action="append", default=[], help="Explicit space_id scope matching each --filtered-summary-json (required when summary lacks provenance_summary.space_id_filter)")
    ap.add_argument("--prediction-json", default="", help="Optional upstream prediction JSON for 5-stage sync integrity audit")
    ap.add_argument("--overlay-json", default="", help="Optional overlay_data.json for 5-stage sync integrity audit")
    ap.add_argument("--allow-empty-approved", action="store_true", help="Explicitly allow 0-object check only for empty approved_model verification")
    args = ap.parse_args()

    if args.verify_excel:
        if not args.source_json:
            ap.error("--verify-excel requires --source-json")
        res = verify_takeoff_excel_against_source(
            args.verify_excel,
            args.source_json,
            allow_empty_approved=args.allow_empty_approved,
        )
        summary_reconciliations = []
        if args.summary_json:
            sr = reconcile_native_summary_against_raw_and_excel(
                args.summary_json,
                args.source_json,
                args.verify_excel,
                is_filtered_subset=False,
            )
            summary_reconciliations.append(sr)
            if not sr["reconcile_pass"]:
                res["sync_pass"] = False
                res["governance_pass"] = False
        f_spaces = list(args.filtered_space_id or [])
        for idx_f, fsum_path in enumerate(args.filtered_summary_json or []):
            cli_sid = f_spaces[idx_f] if idx_f < len(f_spaces) else ""
            fsr = reconcile_native_summary_against_raw_and_excel(
                fsum_path,
                args.source_json,
                args.verify_excel,
                is_filtered_subset=True,
                expected_space_id_filter=cli_sid,
            )
            summary_reconciliations.append(fsr)
            if not fsr["reconcile_pass"]:
                res["sync_pass"] = False
                res["governance_pass"] = False
        if summary_reconciliations:
            res["native_summary_reconciliations"] = summary_reconciliations
            res["native_summary_reconciliation_pass"] = all(x["reconcile_pass"] for x in summary_reconciliations)
        if args.prediction_json:
            import sync_resolved_model as _sync_mod
            pred_j = json.load(open(args.prediction_json, "r", encoding="utf-8-sig"))
            src_j = json.load(open(args.source_json, "r", encoding="utf-8-sig"))
            ov_j = json.load(open(args.overlay_json, "r", encoding="utf-8-sig")) if args.overlay_json else None
            integrity = _sync_mod.verify_pipeline_sync_integrity(
                pred_j,
                src_j,
                excel_path=args.verify_excel,
                overlay_data=ov_j,
                allow_empty_approved=args.allow_empty_approved,
            )
            res["pipeline_sync_integrity"] = integrity
            res["area_parity_audit"] = integrity["spaces_parity"]["area_parity_audit"]
            res["data_sync_accuracy"] = integrity
            if not integrity["sync_pass"]:
                res["sync_pass"] = False
                res["governance_pass"] = False
                res["zero_object_guard_passed"] = bool(
                    res.get("zero_object_guard_passed", True) and integrity.get("zero_object_guard_passed", True)
                )
        print(json.dumps(res, ensure_ascii=False, indent=2))
        if not res["sync_pass"] or not res["governance_pass"]:
            sys.exit(1)
        return

    if not args.input or not args.out_dir:
        ap.error("--input and --out-dir are required for export mode")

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

    su_payload = (payload.get("report", payload)).get("sketchup_intermediate")
    if su_payload is not None:
        su_path = os.path.join(args.out_dir, f"{args.prefix}_sketchup_intermediate.json")
        with open(su_path, "w", encoding="utf-8") as sf:
            json.dump(su_payload, sf, ensure_ascii=False, indent=2)
        print(f"OK_SKETCHUP_JSON={su_path}")

    print(f"OK_XLSX={xlsx_path}")
    print(f"OK_JSON={json_path}")
    print(f"OK_CSV_DIR={csv_dir}")
    print(f"OK_ACAD_TABLE={tbl_path}")


if __name__ == "__main__":
    main()
