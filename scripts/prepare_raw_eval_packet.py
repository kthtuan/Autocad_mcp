#!/usr/bin/env python3
"""
MCP_AutoCAD v0.3.0-alpha.11.1 r3 — Verbatim Raw CAD Eval Packet & Manifest Builder (P0.1, P0.2, P1)
===================================================================================================
Strict separation of raw CAD evidence from architectural interpretation:
  1. ZERO English room glosses, ZERO pre-linked handle maps (`linked_s202`), ZERO injected
     `"MISSING_TAG"` or `"balcony step -50mm"` interpretations!
  2. Generic geometric CAD schedule table parser (clusters TEXT/MTEXT/BLOCK_ATTR entities by XY
     into true rows & columns with detected column headers — zero hardcoded handle constants!).
  3. Builds `known_entity_records` manifest per sheet (`entity_type`, `layer`, `text`, `position`,
     `bounds`, `measurement`, `block_name`, `table_row_id`, `table_col_header`, `row_peer_texts`)
     so the evaluator verifies ACTUAL entity content (P0.2), not merely handle existence!
  4. Full 100%-paginated T8 rough-plan extractor preserving ALL LINE, ARC, POLYLINE (+ ALL vertices
     and ALL bulge values) with full before/after entity, footprint, and handle accounting, emitting
     both `T8_with_layers` and `T8_layer_blind` (opaque layer tokens `L_01..`).
  5. Label/position swap perturbation generator (P0.1) to prove zero sample memorization.
"""

from __future__ import annotations

import copy
import datetime
import hashlib
import json
import math
import os
import re
from collections import Counter, defaultdict
from typing import Any, Dict, List, Optional, Sequence, Tuple


def sha256_file(path: str) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for ch in iter(lambda: f.read(65536), b""):
            h.update(ch)
    return h.hexdigest().upper()


def sha256_obj(obj: Any) -> str:
    raw = json.dumps(obj, sort_keys=True, ensure_ascii=False, separators=(",", ":")).encode("utf-8")
    return hashlib.sha256(raw).hexdigest().upper()


def _pt_xy(p: Any) -> Optional[Tuple[float, float]]:
    if isinstance(p, dict) and "x" in p and "y" in p:
        return (float(p["x"]), float(p["y"]))
    if isinstance(p, (list, tuple)) and len(p) >= 2:
        return (float(p[0]), float(p[1]))
    return None


def _entity_pos_xy(ent: Dict[str, Any]) -> Optional[Tuple[float, float]]:
    g = ent.get("geometry") or {}
    for k in ("position", "insertion", "center", "text_position"):
        if k in g and g[k] is not None:
            pt = _pt_xy(g[k])
            if pt is not None:
                return pt
    if "x" in ent and "y" in ent:
        try:
            return (float(ent["x"]), float(ent["y"]))
        except Exception:
            pass
    bb = ent.get("bounds")
    if isinstance(bb, dict) and "min" in bb and "max" in bb:
        mn, mx = _pt_xy(bb["min"]), _pt_xy(bb["max"])
        if mn and mx:
            return (0.5 * (mn[0] + mx[0]), 0.5 * (mn[1] + mx[1]))
    return None


def _entity_text(ent: Dict[str, Any]) -> str:
    g = ent.get("geometry") or {}
    for k in ("plain_text", "content", "text", "text_override"):
        v = g.get(k)
        if isinstance(v, str) and v.strip():
            return v.strip()
    for k in ("plain_text", "text", "content"):
        v = ent.get(k)
        if isinstance(v, str) and v.strip():
            return v.strip()
    attrs = g.get("attributes") or ent.get("attributes") or ent.get("attrs")
    if isinstance(attrs, dict) and attrs:
        vals = [str(v).strip() for v in attrs.values() if str(v).strip()]
        if vals:
            return " | ".join(vals)
    return ""


def _entity_bounds_mm(ent: Dict[str, Any]) -> Optional[List[float]]:
    bb = ent.get("bounds")
    if isinstance(bb, dict) and "min" in bb and "max" in bb:
        mn, mx = _pt_xy(bb["min"]), _pt_xy(bb["max"])
        if mn and mx:
            return [round(mn[0], 2), round(mn[1], 2), round(mx[0], 2), round(mx[1], 2)]
    pos = _entity_pos_xy(ent)
    if pos:
        return [round(pos[0], 2), round(pos[1], 2), round(pos[0], 2), round(pos[1], 2)]
    return None


def _entity_type_norm(ent: Dict[str, Any]) -> str:
    et = str(ent.get("entity_type") or ent.get("type") or "unknown").strip().lower()
    if et in ("block_ref", "blockreference"):
        return "block_reference"
    if et in ("mtext",):
        return "m_text"
    return et


def _decode_vni_d_bar(s: str) -> str:
    """Decode legacy Vietnamese VNI font 'Ñ'/'ñ' -> Unicode 'Đ'/'đ' in door marks & VN words."""
    if not s or ("Ñ" not in s and "ñ" not in s):
        return s
    # Standalone or token-initial door/window marks like Ñ1, Ñ2, Ñ3, Ñ8, ÑW
    out = re.sub(r"(?<![A-Za-z0-9])Ñ(?=\d|[Ww]\b|[Ii]\b|[AaEeOoUuYy])", "Đ", s)
    out = re.sub(r"(?<![A-Za-z0-9])ñ(?=\d|[Ww]\b|[Ii]\b|[AaEeOoUuYy])", "đ", out)
    # Also common Vietnamese VNI stems (CỬA ÑI, CỐ ÑỊNH, ÑỘ, ÑIỂM)
    out = out.replace("ÑI", "ĐI").replace("ñi", "đi").replace("ÑỊNH", "ĐỊNH").replace("ñịnh", "định")
    return out


def _normalize_cad_text_for_match(raw: str) -> str:
    s = str(raw or "").strip()
    # Strip AutoCAD MText formatting codes like {\fArial|...;TEXT} or \P
    s = re.sub(r"\\P", " ", s)
    s = re.sub(r"\\[A-Za-z][^;]*;", "", s)
    s = s.replace("{", "").replace("}", "")
    s = _decode_vni_d_bar(s)
    return re.sub(r"\s+", " ", s).strip()


# =============================================================================
# 1. GENERIC GEOMETRIC CAD SCHEDULE TABLE PARSER (ZERO HARDCODED HANDLES!)
# =============================================================================

HEADER_HINT_TOKENS = (
    "MARK", "TYPE", "CODE", "KÝ HIỆU", "KY HIEU", "MÃ", "MA CUA",
    "QTY", "QUANTITY", "SỐ LƯỢNG", "SO LUONG", "NG/", "SL",
    "SIZE", "DIM", "WIDTH", "HEIGHT", "KÍCH THƯỚC", "KICH THUOC", "W X H", "WXH",
    "SILL", "LINTEL", "HEAD", "CAO ĐỘ", "CAO DO", "BẬU", "BAU",
    "MATERIAL", "VẬT LIỆU", "VAT LIEU", "FINISH", "NOTE", "GHI CHÚ", "GHI CHU",
    "LOCATION", "VỊ TRÍ", "VI TRI", "LEVEL", "TẦNG", "TANG", "DESCRIPTION", "MÔ TẢ",
)


def _is_concrete_data_value(txt: str) -> bool:
    u = _normalize_cad_text_for_match(txt).upper()
    if not u:
        return False
    # Door/window/louver mark token (e.g. WD-07, DR-03, LV-01, CĐ1, DWC, Đ2, Đ8, S5, VK4)
    if re.fullmatch(r"(?:WD|DW|DR|CD|CS|CL|VK|LV|DWC|Đ|D|S|L)\s*-?\s*\d{0,3}[A-Z]?", u):
        return True
    # Inline Key : Value specification note on detail drawings (e.g. "SỐ LƯỢNG : 01 BỘ", "VỊ TRÍ : 01 BỘ LẦU (...)")
    if re.search(r":\s*\S+", u):
        return True
    # Explicit WxH dimension pair (e.g. "1100x1700 mm" or "CỬA ĐI 4 CÁNH MỞ ( 4200 X 2950 )")
    if re.search(r"\d{3,4}(?:\.\d+)?\s*[xX×]\s*\d{3,4}(?:\.\d+)?", u):
        return True
    # Pure numeric value / elevation
    if re.fullmatch(r"[+-]?\d+(?:\.\d+)?(?:\s*MM|\s*M)?", u):
        return True
    return False


def _is_header_like_text(txt: str) -> bool:
    u = _normalize_cad_text_for_match(txt).upper()
    if not u or _is_concrete_data_value(u):
        return False
    # Real table column headers are short bare field labels, never long detail paragraphs or KEY:VALUE notes
    if len(u) > 40:
        return False
    return any(tok in u for tok in HEADER_HINT_TOKENS)


def parse_cad_schedule_tables(
    entities: Sequence[Dict[str, Any]],
    sheet_id: str,
    *,
    y_cluster_tol_mm: Optional[float] = None,
    x_cluster_tol_mm: Optional[float] = None,
    block_gap_x_mm: float = 1600.0,
    block_gap_y_mm: float = 2200.0,
) -> Dict[str, Any]:
    """
    Generic coordinate-driven CAD schedule table parser:
      - Works on BOTH horizontal tables (headers in top row, data rows below) AND
        transposed/vertical-card schedule sheets (like Revit Window Schedule cards where
        a label column like `MARK` / `SIZE` / `QUANTITY` sits at the left of each card
        and corresponding values sit directly to the right on the SAME Y row!).
      - Computes exact row/col bindings purely from entity `(x, y)` geometry — ZERO hardcoded
        handles or project constants!
    """
    text_items: List[Dict[str, Any]] = []
    heights: List[float] = []
    for e in entities:
        et = _entity_type_norm(e)
        if et not in ("text", "m_text", "block_reference", "dimension", "m_leader"):
            continue
        raw_t = _entity_text(e)
        clean_t = _normalize_cad_text_for_match(raw_t)
        if not clean_t:
            continue
        pos = _entity_pos_xy(e)
        if pos is None:
            continue
        bb = _entity_bounds_mm(e)
        h_est = abs(bb[3] - bb[1]) if (bb and abs(bb[3] - bb[1]) > 1.0) else 0.0
        if 20.0 <= h_est <= 600.0:
            heights.append(h_est)
        text_items.append({
            "handle": str(e.get("handle") or "").strip().upper(),
            "entity_type": et,
            "layer": str(e.get("layer") or ""),
            "raw_text": raw_t,
            "text": clean_t,
            "x": round(pos[0], 2),
            "y": round(pos[1], 2),
            "bounds": bb,
        })

    if not text_items:
        return {"sheet_id": sheet_id, "tables": [], "cell_index": {}}

    med_h = sorted(heights)[len(heights) // 2] if heights else 150.0
    y_tol = float(y_cluster_tol_mm) if y_cluster_tol_mm is not None else max(45.0, min(220.0, med_h * 0.85))
    x_tol = float(x_cluster_tol_mm) if x_cluster_tol_mm is not None else max(180.0, min(650.0, med_h * 2.5))

    # 1. Partition sheet into spatially separated table/card panels using connected components on (dx, dy)
    n = len(text_items)
    visited = [False] * n
    panels: List[List[Dict[str, Any]]] = []
    for i in range(n):
        if visited[i]:
            continue
        visited[i] = True
        stack = [i]
        comp = [text_items[i]]
        while stack:
            u = stack.pop()
            iu = text_items[u]
            for v in range(n):
                if visited[v]:
                    continue
                iv = text_items[v]
                if abs(iu["x"] - iv["x"]) <= block_gap_x_mm and abs(iu["y"] - iv["y"]) <= block_gap_y_mm:
                    visited[v] = True
                    stack.append(v)
                    comp.append(iv)
        panels.append(comp)

    panels.sort(key=lambda comp: (-max(c["y"] for c in comp), min(c["x"] for c in comp)))

    tables_out: List[Dict[str, Any]] = []
    cell_index: Dict[str, Dict[str, Any]] = {}

    for p_idx, comp in enumerate(panels, start=1):
        # Cluster items in this panel into horizontal Y-bands (descending Y = top to bottom)
        comp_sorted = sorted(comp, key=lambda it: (-it["y"], it["x"]))
        rows: List[List[Dict[str, Any]]] = []
        for it in comp_sorted:
            placed = False
            for row in rows:
                row_y = sum(c["y"] for c in row) / len(row)
                if abs(it["y"] - row_y) <= y_tol:
                    row.append(it)
                    placed = True
                    break
            if not placed:
                rows.append([it])
        for row in rows:
            row.sort(key=lambda it: it["x"])

        # Detect whether this panel is a key-value vertical schedule card (left col = labels, right col = values)
        # OR a multi-column horizontal table (top row = headers).
        # Require at least 2 multi-cell rows (`len(row) >= 2`) with a short left header + concrete right value
        # so single-column detail callout blocks (e.g. DOORS_DETAILS) are NEVER misclassified as KV headers!
        left_col_headers = sum(
            1 for row in rows
            if len(row) >= 2
            and _is_header_like_text(row[0]["text"])
            and any(_is_concrete_data_value(x["text"]) for x in row[1:])
        )
        top_row_headers = sum(1 for it in rows[0] if _is_header_like_text(it["text"])) if rows else 0
        is_kv_card = (len(rows) >= 3 and left_col_headers >= 2 and left_col_headers >= top_row_headers)

        # Build X column centroids for horizontal table mode
        col_xs: List[float] = []
        if not is_kv_card:
            all_xs = sorted(it["x"] for it in comp)
            for xv in all_xs:
                if not col_xs or abs(xv - col_xs[-1]) > x_tol:
                    col_xs.append(xv)
                else:
                    col_xs[-1] = 0.5 * (col_xs[-1] + xv)

        header_row_idx: Optional[int] = None
        col_headers: Dict[int, str] = {}
        if not is_kv_card:
            best_hdr_cnt = 0
            for r_i, row in enumerate(rows[:4]):
                hc = sum(1 for it in row if _is_header_like_text(it["text"]))
                if hc > best_hdr_cnt:
                    best_hdr_cnt = hc
                    header_row_idx = r_i
            if header_row_idx is not None and best_hdr_cnt >= 2:
                for it in rows[header_row_idx]:
                    c_idx = min(range(len(col_xs)), key=lambda ci: abs(it["x"] - col_xs[ci]))
                    col_headers[c_idx] = (col_headers.get(c_idx, "") + " " + it["text"]).strip()

        panel_id = f"{sheet_id}_TBL{p_idx:02d}"
        panel_rows_out: List[Dict[str, Any]] = []
        panel_kv_pairs: Dict[str, Dict[str, Any]] = {}
        # Collect key-value card peers (e.g., MARK row + SIZE row + QTY row inside same card!)
        panel_all_kv_texts = [it["text"] for it in comp]

        for r_i, row in enumerate(rows):
            row_id = f"{panel_id}_R{r_i + 1:02d}"
            row_y = round(sum(c["y"] for c in row) / len(row), 2)
            row_texts = [c["text"] for c in row]
            row_handles = [c["handle"] for c in row]
            cells_out = []

            if is_kv_card:
                # Re-merge split glyph runs along the row (e.g., "S" + "Ố" + ... + "NG/ QUANTITY")
                # to identify the field label on the left vs the concrete value on the right!
                label_parts = [x["text"] for x in row if _is_header_like_text(x["text"])]
                val_items = [x for x in row if _is_concrete_data_value(x["text"])]
                row_label = " ".join(label_parts).strip() if label_parts else None
                for c_i, it in enumerate(row):
                    is_val = _is_concrete_data_value(it["text"])
                    # Only mark as header cell when this is a multi-cell KV row AND this cell itself is header-like!
                    is_hdr_cell = (len(row) >= 2) and (not is_val) and _is_header_like_text(it["text"])
                    col_hdr = row_label if (is_val and row_label) else ("FIELD_LABEL" if is_hdr_cell else f"COL_{c_i}")
                    same_row_peers = [x["text"] for j, x in enumerate(row) if j != c_i]
                    meta = {
                        "table_id": panel_id,
                        "table_orientation": "vertical_card",
                        "table_row_id": row_id,
                        "row_index": r_i,
                        "col_index": c_i,
                        "is_header_cell": is_hdr_cell,
                        "table_col_header": col_hdr,
                        "row_label": row_label,
                        "row_peer_texts": same_row_peers,
                        "row_peer_handles": [x["handle"] for j, x in enumerate(row) if j != c_i],
                        "panel_peer_texts": panel_all_kv_texts[:20],
                    }
                    cell_index[it["handle"]] = meta
                    cells_out.append({
                        "handle": it["handle"],
                        "text": it["text"],
                        "col_index": c_i,
                        "is_header_cell": is_hdr_cell,
                        "field_header": col_hdr,
                        "x": it["x"],
                        "y": it["y"],
                    })
                    if row_label and is_val:
                        panel_kv_pairs[row_label] = {"handle": it["handle"], "value": it["text"]}
            else:
                is_hdr_row = (header_row_idx is not None and r_i == header_row_idx)
                for it in row:
                    c_idx = min(range(len(col_xs)), key=lambda ci: abs(it["x"] - col_xs[ci])) if col_xs else 0
                    col_hdr = col_headers.get(c_idx) or f"COL_{c_idx}"
                    # NEVER mark a concrete data value (door mark / dimension / quantity) as a header cell!
                    is_hdr_cell = (not _is_concrete_data_value(it["text"])) and (is_hdr_row or _is_header_like_text(it["text"]))
                    same_row_peers = [x["text"] for x in row if x["handle"] != it["handle"]]
                    meta = {
                        "table_id": panel_id,
                        "table_orientation": "horizontal_table",
                        "table_row_id": row_id,
                        "row_index": r_i,
                        "col_index": c_idx,
                        "is_header_cell": is_hdr_cell,
                        "table_col_header": col_hdr,
                        "row_label": row_texts[0] if row_texts else None,
                        "row_peer_texts": same_row_peers,
                        "row_peer_handles": [x["handle"] for x in row if x["handle"] != it["handle"]],
                        "panel_peer_texts": same_row_peers[:20],
                    }
                    cell_index[it["handle"]] = meta
                    cells_out.append({
                        "handle": it["handle"],
                        "text": it["text"],
                        "col_index": c_idx,
                        "is_header_cell": is_hdr_cell,
                        "field_header": col_hdr,
                        "x": it["x"],
                        "y": it["y"],
                    })

            panel_rows_out.append({
                "row_id": row_id,
                "y_mm": row_y,
                "cells": cells_out,
                "row_handles": row_handles,
            })

        xs_all = [c["x"] for c in comp]
        ys_all = [c["y"] for c in comp]
        tables_out.append({
            "table_id": panel_id,
            "sheet_id": sheet_id,
            "orientation": "vertical_card" if is_kv_card else "horizontal_table",
            "bounds_mm": [round(min(xs_all), 2), round(min(ys_all), 2), round(max(xs_all), 2), round(max(ys_all), 2)],
            "column_headers": col_headers,
            "kv_summary": panel_kv_pairs if is_kv_card else {},
            "row_count": len(panel_rows_out),
            "rows": panel_rows_out,
        })

    return {
        "sheet_id": sheet_id,
        "y_cluster_tol_mm": round(y_tol, 2),
        "x_cluster_tol_mm": round(x_tol, 2),
        "table_count": len(tables_out),
        "tables": tables_out,
        "cell_index": cell_index,
    }


# =============================================================================
# 2. KNOWN ENTITY RECORDS MANIFEST BUILDER (P0.2 CONTENT VERIFICATION)
# =============================================================================

def build_known_entity_records(
    sheet_dumps: Dict[str, Sequence[Dict[str, Any]]],
    *,
    schedule_sheets: Optional[Sequence[str]] = None,
) -> Dict[str, Any]:
    """
    Build manifest for P0.2 content verification strictly from verbatim CAD entity dumps:
      - `known_source_handles`: all verified handles
      - `known_sheet_ids`: all verified sheet IDs
      - `known_sheet_handle_pairs`: all verified `(sheet_id, handle)` pairs
      - `known_entity_records`: `"SHEET:HANDLE" -> {sheet_id, handle, entity_type, layer, text,
         position, bounds, block_name, measurement, is_header_cell, table_id, table_row_id,
         table_col_header, row_peer_texts}`
    """
    sched_set = {str(s).strip().upper() for s in (schedule_sheets or [])}
    known_handles = set()
    known_sheets = set()
    known_pairs = set()
    entity_records: Dict[str, Dict[str, Any]] = {}
    parsed_tables: Dict[str, Any] = {}

    for raw_sid, ents in sheet_dumps.items():
        sid = str(raw_sid).strip().upper()
        known_sheets.add(sid)
        known_sheets.add(f"SHEET {sid}")
        if sid.isdigit():
            known_sheets.add(f"SH-{sid}")

        cell_index: Dict[str, Dict[str, Any]] = {}
        # Run generic table parser on declared schedule sheets OR any sheet with >= 12 text entities
        txt_cnt = sum(1 for e in ents if _entity_type_norm(e) in ("text", "m_text"))
        if sid in sched_set or txt_cnt >= 12:
            t_res = parse_cad_schedule_tables(ents, sid)
            parsed_tables[sid] = t_res
            cell_index = t_res["cell_index"]

        for e in ents:
            h = str(e.get("handle") or "").strip().upper()
            if not h:
                continue
            et = _entity_type_norm(e)
            g = e.get("geometry") or {}
            raw_txt = _entity_text(e)
            clean_txt = _normalize_cad_text_for_match(raw_txt)
            pos = _entity_pos_xy(e)
            bb = _entity_bounds_mm(e)
            bname = g.get("block_name") or e.get("block_name")
            meas = g.get("measurement") if "measurement" in g else e.get("measurement")
            if meas is not None:
                try:
                    meas = round(float(meas), 2)
                except Exception:
                    meas = None

            tmeta = cell_index.get(h) or {}
            geom_class = (
                "annotation" if et in ("text", "m_text", "m_leader", "leader") else (
                    "dimension" if "dimension" in et else (
                        "block" if et == "block_reference" else "geometry"
                    )
                )
            )
            # Compute compact geometry metrics (length/radius/area) for LINE/ARC/POLYLINE/CIRCLE/HATCH verification
            length_mm = None
            radius_mm = None
            area_m2 = None
            if et == "line":
                p1, p2 = _pt_xy(g.get("start")), _pt_xy(g.get("end"))
                if p1 and p2:
                    length_mm = round(math.hypot(p2[0] - p1[0], p2[1] - p1[1]), 2)
                    if pos is None:
                        pos = (0.5 * (p1[0] + p2[0]), 0.5 * (p1[1] + p2[1]))
                    if bb is None:
                        bb = [round(min(p1[0], p2[0]), 2), round(min(p1[1], p2[1]), 2), round(max(p1[0], p2[0]), 2), round(max(p1[1], p2[1]), 2)]
            elif et in ("arc", "circle"):
                if g.get("radius") is not None:
                    radius_mm = round(float(g["radius"]), 2)
                c_pt = _pt_xy(g.get("center"))
                if c_pt and pos is None:
                    pos = c_pt
                if c_pt and radius_mm is not None and bb is None:
                    bb = [round(c_pt[0] - radius_mm, 2), round(c_pt[1] - radius_mm, 2), round(c_pt[0] + radius_mm, 2), round(c_pt[1] + radius_mm, 2)]
            elif et in ("polyline", "lwpolyline"):
                verts = g.get("vertices") or []
                pts = [_pt_xy(v) for v in verts]
                pts = [p for p in pts if p is not None]
                if len(pts) >= 2:
                    seg_len = sum(math.hypot(pts[i + 1][0] - pts[i][0], pts[i + 1][1] - pts[i][1]) for i in range(len(pts) - 1))
                    if g.get("closed"):
                        seg_len += math.hypot(pts[0][0] - pts[-1][0], pts[0][1] - pts[-1][1])
                    length_mm = round(seg_len, 2)
                    xs_p = [p[0] for p in pts]
                    ys_p = [p[1] for p in pts]
                    if bb is None:
                        bb = [round(min(xs_p), 2), round(min(ys_p), 2), round(max(xs_p), 2), round(max(ys_p), 2)]
                    if pos is None:
                        pos = (0.5 * (min(xs_p) + max(xs_p)), 0.5 * (min(ys_p) + max(ys_p)))
            elif et == "hatch" and g.get("area") is not None:
                try:
                    area_m2 = round(abs(float(g["area"])) / 1_000_000.0, 4)
                except Exception:
                    pass

            bip = e.get("block_instance_path") or []
            bnp = e.get("block_name_path") or []
            rec = {
                "sheet_id": sid,
                "handle": h,
                "source_entity_handle": str(e.get("source_entity_handle") or "").strip().upper() or None,
                "entity_type": et,
                "geometry_class": geom_class,
                "layer": str(e.get("layer") or ""),
                "text": clean_txt if clean_txt else None,
                "raw_text": raw_txt if raw_txt else None,
                "block_name": str(bname) if bname else None,
                "block_instance_path": [str(x).strip().upper() for x in bip if str(x).strip()] if isinstance(bip, list) else [],
                "block_name_path": [str(x).strip() for x in bnp if str(x).strip()] if isinstance(bnp, list) else [],
                "is_from_xref": bool(e.get("is_from_xref", False)),
                "measurement": meas,
                "length_mm": length_mm,
                "radius_mm": radius_mm,
                "area_m2": area_m2,
                "position": [round(pos[0], 2), round(pos[1], 2)] if pos else None,
                "bounds": bb,
                "is_header_cell": bool(tmeta.get("is_header_cell", _is_header_like_text(clean_txt) if clean_txt else False)),
                "table_id": tmeta.get("table_id"),
                "table_row_id": tmeta.get("table_row_id"),
                "table_col_header": tmeta.get("table_col_header"),
                "row_peer_texts": tmeta.get("row_peer_texts") or [],
            }

            known_handles.add(h)
            known_pairs.add(f"{sid}:{h}")
            known_pairs.add(f"SHEET {sid}:{h}")
            entity_records[f"{sid}:{h}"] = rec

            # Also register leaf handle if composite (e.g. BA:315C -> 315C) AND intermediate block ref handles
            if ":" in h:
                leaf = h.rsplit(":", 1)[-1]
                known_handles.add(leaf)
                known_pairs.add(f"{sid}:{leaf}")
                known_pairs.add(f"SHEET {sid}:{leaf}")
                entity_records.setdefault(f"{sid}:{leaf}", rec)
                prefix = h.rsplit(":", 1)[0]
                if "/" in prefix:
                    parts = prefix.split("/")
                    for k in range(len(parts) - 1):
                        parent_h = "/".join(parts[: k + 1]) + ":" + parts[k + 1]
                        known_handles.add(parent_h)
                        known_pairs.add(f"{sid}:{parent_h}")
                        known_pairs.add(f"SHEET {sid}:{parent_h}")
                        entity_records.setdefault(f"{sid}:{parent_h}", {
                            "sheet_id": sid,
                            "handle": parent_h,
                            "entity_type": "block_reference",
                            "layer": str(e.get("layer") or ""),
                            "text": None,
                            "raw_text": None,
                            "block_name": (e.get("block_name_path") or [None] * (k + 2))[k + 1] if len(e.get("block_name_path") or []) > k + 1 else None,
                            "measurement": None,
                            "position": rec["position"],
                            "bounds": rec["bounds"],
                            "is_header_cell": False,
                            "table_id": None,
                            "table_row_id": None,
                            "table_col_header": None,
                            "row_peer_texts": [],
                        })

    return {
        "known_source_handles": sorted(known_handles),
        "known_sheet_ids": sorted(known_sheets),
        "known_sheet_handle_pairs": sorted(known_pairs),
        "known_entity_records": entity_records,
        "parsed_schedule_tables": parsed_tables,
    }


# =============================================================================
# 3. VERBATIM RAW DOSSIER SHEET PACKET EXTRACTOR (P0.1 ZERO PRE-INTERPRETATION!)
# =============================================================================

def extract_verbatim_sheet_packet(
    sheet_id: str,
    entities: Sequence[Dict[str, Any]],
    *,
    tool_name: str = "query_entities",
    tool_version: str = "0.3.0-alpha.1",
    source_dump_sha256: Optional[str] = None,
    truncated: bool = False,
    parse_tables: bool = False,
) -> Dict[str, Any]:
    """
    Emit a 100% verbatim CAD sheet packet with ZERO English glosses, ZERO pre-linked handle maps,
    and ZERO injected `"MISSING_TAG"` or semantic annotations!
    """
    texts = []
    dims = []
    hatches = []
    blocks = []
    layer_counts: Counter = Counter()

    for e in entities:
        et = _entity_type_norm(e)
        ly = str(e.get("layer") or "")
        layer_counts[ly] += 1
        h = str(e.get("handle") or "").strip().upper()
        g = e.get("geometry") or {}
        pos = _entity_pos_xy(e)
        bb = _entity_bounds_mm(e)

        if et in ("text", "m_text", "m_leader"):
            raw_t = _entity_text(e)
            if raw_t:
                texts.append({
                    "handle": h,
                    "entity_type": et,
                    "layer": ly,
                    "raw_text": raw_t,
                    "plain_text": _normalize_cad_text_for_match(raw_t),
                    "position_mm": [round(pos[0], 2), round(pos[1], 2)] if pos else None,
                })
        elif et == "dimension":
            meas = g.get("measurement") if "measurement" in g else e.get("measurement")
            dims.append({
                "handle": h,
                "layer": ly,
                "measurement_mm": round(float(meas), 2) if meas is not None else None,
                "text_override": g.get("text_override") or None,
                "position_mm": [round(pos[0], 2), round(pos[1], 2)] if pos else None,
                "bounds_mm": bb,
            })
        elif et == "hatch":
            area = g.get("area")
            hatches.append({
                "handle": h,
                "layer": ly,
                "pattern_name": g.get("pattern_name"),
                "area_m2": round(abs(float(area)) / 1_000_000.0, 4) if area is not None else None,
                "bounds_mm": bb,
            })
        elif et == "block_reference":
            bname = g.get("block_name") or e.get("block_name")
            attrs = g.get("attributes") or e.get("attributes") or e.get("attrs") or {}
            rot = g.get("rotation_rad")
            scl = g.get("scale")
            blocks.append({
                "handle": h,
                "layer": ly,
                "block_name": bname,
                "attributes": attrs if attrs else None,
                "position_mm": [round(pos[0], 2), round(pos[1], 2)] if pos else None,
                "bounds_mm": bb,
                "rotation_rad": round(float(rot), 4) if rot is not None else None,
                "scale": scl,
            })

    out: Dict[str, Any] = {
        "packet_kind": "verbatim_raw_cad_sheet_packet_v1",
        "pre_interpreted_hints_present": False,
        "sheet_id": str(sheet_id).upper(),
        "tool_provenance": {
            "tool_name": tool_name,
            "tool_version": tool_version,
            "truncated": bool(truncated),
            "source_dump_sha256": source_dump_sha256,
            "entity_count_read": len(entities),
        },
        "layer_entity_counts": dict(layer_counts),
        "texts": texts,
        "dimensions": dims,
        "hatches": hatches,
        "block_references": blocks,
    }
    if parse_tables:
        out["geometric_schedule_tables"] = parse_cad_schedule_tables(entities, str(sheet_id).upper())
    return out


# =============================================================================
# 4. FULL 100%-PAGINATED T8 ROUGH-PLAN EXTRACTOR (P1: WITH-LAYERS + LAYER-BLIND)
# =============================================================================

def _bbox_of_geom_primitives(prims: Sequence[Dict[str, Any]]) -> Optional[List[float]]:
    xs, ys = [], []
    for pr in prims:
        t = pr["type"]
        if t == "line":
            xs.extend([pr["p1"][0], pr["p2"][0]])
            ys.extend([pr["p1"][1], pr["p2"][1]])
        elif t == "arc":
            cx, cy, r = pr["center"][0], pr["center"][1], abs(pr["radius"])
            xs.extend([cx - r, cx + r])
            ys.extend([cy - r, cy + r])
        elif t == "circle":
            cx, cy, r = pr["center"][0], pr["center"][1], abs(pr["radius"])
            xs.extend([cx - r, cx + r])
            ys.extend([cy - r, cy + r])
        elif t == "polyline":
            for v in pr["vertices"]:
                xs.append(v[0])
                ys.append(v[1])
        elif t == "ellipse":
            cx, cy = pr["center"]
            mx, my = pr["major_axis"]
            r = math.hypot(mx, my)
            xs.extend([cx - r, cx + r])
            ys.extend([cy - r, cy + r])
        elif t == "spline":
            for v in (pr.get("control_points") or []):
                xs.append(v[0])
                ys.append(v[1])
    if not xs:
        return None
    return [round(min(xs), 2), round(min(ys), 2), round(max(xs), 2), round(max(ys), 2)]


def build_full_t8_packets(
    entities: Sequence[Dict[str, Any]],
    *,
    dwg_label: str,
    dwg_sha256: str,
    tool_version: str = "0.3.0-alpha.1",
    source_dump_sha256: Optional[str] = None,
    truncated: bool = False,
) -> Tuple[Dict[str, Any], Dict[str, Any], Dict[str, str]]:
    """
    P1 Full 100%-paginated T8 Rough-Plan Packet Builder:
      - ZERO fixed bbox clipping, ZERO segment count cap (220/772 bug eliminated!),
        ZERO 8-vertex polyline truncation, ZERO ARC omission!
      - Preserves ALL LINE, ARC, CIRCLE, POLYLINE (with ALL vertices & bulges), ELLIPSE, SPLINE!
      - Strips ALL texts/MTexts/MLeaders/Dimensions/Attributes (strictly counted in accounting).
      - Emits BOTH:
          (1) `t8_with_layers`: full verbatim geometry + real CAD layers
          (2) `t8_layer_blind`: 100% identical geometry with opaque layer tokens (`L_01`, `L_02`, ...)
          (3) `layer_blind_map`: deterministic mapping `real_layer -> L_xx` (kept OUT of AI input!)
    """
    primitives_with_layers: List[Dict[str, Any]] = []
    withheld_texts: List[Dict[str, Any]] = []
    skipped_non_geom = Counter()
    orig_handles_geom: List[str] = []
    orig_xs, orig_ys = [], []

    for e in entities:
        et = _entity_type_norm(e)
        h = str(e.get("handle") or "").strip().upper()
        ly = str(e.get("layer") or "0")
        lt = e.get("linetype")
        g = e.get("geometry") or {}

        if et in ("text", "m_text", "m_leader", "leader", "dimension", "table"):
            txt = _entity_text(e)
            withheld_texts.append({"handle": h, "entity_type": et, "layer": ly, "text_len": len(txt)})
            continue

        bb = _entity_bounds_mm(e)
        if bb:
            orig_xs.extend([bb[0], bb[2]])
            orig_ys.extend([bb[1], bb[3]])

        if et == "line":
            p1, p2 = _pt_xy(g.get("start")), _pt_xy(g.get("end"))
            if p1 and p2:
                primitives_with_layers.append({
                    "handle": h, "type": "line", "layer": ly, "linetype": lt,
                    "p1": [round(p1[0], 2), round(p1[1], 2)],
                    "p2": [round(p2[0], 2), round(p2[1], 2)],
                    "length_mm": round(math.hypot(p2[0] - p1[0], p2[1] - p1[1]), 2),
                })
                orig_handles_geom.append(h)
        elif et == "arc":
            ctr = _pt_xy(g.get("center"))
            if ctr and g.get("radius") is not None:
                primitives_with_layers.append({
                    "handle": h, "type": "arc", "layer": ly, "linetype": lt,
                    "center": [round(ctr[0], 2), round(ctr[1], 2)],
                    "radius": round(float(g["radius"]), 2),
                    "start_angle_rad": round(float(g.get("start_angle_rad", 0.0)), 5),
                    "end_angle_rad": round(float(g.get("end_angle_rad", 0.0)), 5),
                })
                orig_handles_geom.append(h)
        elif et == "circle":
            ctr = _pt_xy(g.get("center"))
            if ctr and g.get("radius") is not None:
                primitives_with_layers.append({
                    "handle": h, "type": "circle", "layer": ly, "linetype": lt,
                    "center": [round(ctr[0], 2), round(ctr[1], 2)],
                    "radius": round(float(g["radius"]), 2),
                })
                orig_handles_geom.append(h)
        elif et == "polyline":
            vs = g.get("vertices") or []
            if len(vs) >= 2:
                # Preserve 100% of vertices AND exact bulge values (NEVER truncate to 8 vertices!)
                verts_full = [
                    [round(float(v["x"]), 2), round(float(v["y"]), 2), round(float(v.get("bulge", 0.0)), 5)]
                    for v in vs if isinstance(v, dict) and "x" in v and "y" in v
                ]
                if len(verts_full) >= 2:
                    primitives_with_layers.append({
                        "handle": h, "type": "polyline", "layer": ly, "linetype": lt,
                        "closed": bool(g.get("closed", False)),
                        "has_bulge": any(abs(v[2]) > 1e-4 for v in verts_full),
                        "vertex_count": len(verts_full),
                        "vertices": verts_full,
                    })
                    orig_handles_geom.append(h)
        elif et == "ellipse":
            ctr = _pt_xy(g.get("center"))
            maj = _pt_xy(g.get("major_axis"))
            if ctr and maj:
                primitives_with_layers.append({
                    "handle": h, "type": "ellipse", "layer": ly, "linetype": lt,
                    "center": [round(ctr[0], 2), round(ctr[1], 2)],
                    "major_axis": [round(maj[0], 2), round(maj[1], 2)],
                    "radius_ratio": round(float(g.get("radius_ratio", 1.0)), 5),
                })
                orig_handles_geom.append(h)
        elif et == "spline":
            cpts = [
                [round(float(p["x"]), 2), round(float(p["y"]), 2)]
                for p in (g.get("control_points") or g.get("fit_points") or [])
                if isinstance(p, dict) and "x" in p and "y" in p
            ]
            if len(cpts) >= 2:
                primitives_with_layers.append({
                    "handle": h, "type": "spline", "layer": ly, "linetype": lt,
                    "control_points": cpts,
                })
                orig_handles_geom.append(h)
        else:
            skipped_non_geom[et] += 1

    # Deterministic opaque layer mapping for `T8_layer_blind` (sorted by layer frequency then hash, never name!)
    ly_counts = Counter(p["layer"] for p in primitives_with_layers)
    ordered_layers = sorted(
        ly_counts.keys(),
        key=lambda ly: (-ly_counts[ly], hashlib.sha256(ly.encode("utf-8")).hexdigest()),
    )
    layer_blind_map = {ly: f"L_{idx:02d}" for idx, ly in enumerate(ordered_layers, start=1)}

    primitives_layer_blind = []
    for p in primitives_with_layers:
        pb = copy.deepcopy(p)
        pb["layer"] = layer_blind_map[p["layer"]]
        primitives_layer_blind.append(pb)

    type_counts = Counter(p["type"] for p in primitives_with_layers)
    after_bbox = _bbox_of_geom_primitives(primitives_with_layers)
    before_bbox = [round(min(orig_xs), 2), round(min(orig_ys), 2), round(max(orig_xs), 2), round(max(orig_ys), 2)] if orig_xs else None
    handle_sha = sha256_obj(sorted(orig_handles_geom))

    accounting = {
        "total_input_entities": len(entities),
        "preserved_geometry_entities": len(primitives_with_layers),
        "withheld_text_annotation_entities": len(withheld_texts),
        "skipped_non_vector_entities": dict(skipped_non_geom),
        "geometry_type_counts": dict(type_counts),
        "polylines_with_bulge_preserved": sum(1 for p in primitives_with_layers if p["type"] == "polyline" and p.get("has_bulge")),
        "max_polyline_vertices_preserved": max((p["vertex_count"] for p in primitives_with_layers if p["type"] == "polyline"), default=0),
        "bbox_before_mm": before_bbox,
        "bbox_after_mm": after_bbox,
        "preserved_handle_count": len(orig_handles_geom),
        "preserved_handles_sha256": handle_sha,
        "truncated": bool(truncated),
        "segment_cap_applied": False,
        "vertex_truncation_applied": False,
    }

    base_meta = {
        "dwg_label": dwg_label,
        "dwg_sha256": dwg_sha256,
        "tool_provenance": {
            "tool_name": "query_entities",
            "tool_version": tool_version,
            "source_dump_sha256": source_dump_sha256,
            "truncated": bool(truncated),
        },
        "pre_interpreted_hints_present": False,
        "raw_mcp_precomputed_output_included": False,
        "geometry_accounting": accounting,
    }

    pkt_with_layers = {
        **base_meta,
        "packet_kind": "T8_full_paginated_with_layers",
        "layer_mode": "original_layers",
        "layer_entity_counts": dict(ly_counts),
        "primitives": primitives_with_layers,
    }
    pkt_layer_blind = {
        **base_meta,
        "packet_kind": "T8_full_paginated_layer_blind",
        "layer_mode": "opaque_blinded_layers",
        "layer_entity_counts": {layer_blind_map[k]: v for k, v in ly_counts.items()},
        "primitives": primitives_layer_blind,
    }
    return pkt_with_layers, pkt_layer_blind, layer_blind_map


# =============================================================================
# 5. P0.1 LABEL/POSITION SWAP PERTURBATION GENERATOR (ANTI-MEMORIZATION CHECK)
# =============================================================================

def build_swapped_perturbation_packet(
    raw_dossier_packets: Dict[str, Dict[str, Any]],
    mark_swaps: Dict[str, str],
    level_offset_mm: float = 0.0,
) -> Tuple[Dict[str, Dict[str, Any]], Dict[str, Any]]:
    """
    Create a deterministic perturbed copy of verbatim raw CAD packets by swapping specified
    mark strings (e.g. `{"WD-07": "WD-08", "WD-08": "WD-07"}`) and/or shifting elevation strings
    by `level_offset_mm` across all verbatim texts/attributes/tables.
    Proves whether AI reads the actual raw CAD packet vs memorizing sample answers!
    """
    perturbed = copy.deepcopy(raw_dossier_packets)
    # Build safe two-pass placeholder substitution so A<->B swaps don't collide!
    placeholders = {k: f"__SWAP_TOK_{idx}__" for idx, k in enumerate(mark_swaps.keys())}
    swapped_hits = 0

    def _swap_str(s: Optional[str]) -> Optional[str]:
        nonlocal swapped_hits
        if not isinstance(s, str) or not s:
            return s
        out = s
        for src, ph in placeholders.items():
            if src in out:
                out = out.replace(src, ph)
                swapped_hits += 1
        for src, dst in mark_swaps.items():
            ph = placeholders[src]
            if ph in out:
                out = out.replace(ph, dst)
        if abs(level_offset_mm) > 1e-6:
            def _shift_m(m):
                sign = m.group(1) or ""
                val_m = float(m.group(2))
                new_m = val_m + (level_offset_mm / 1000.0)
                return f"{sign}{new_m:.3f}"
            out = re.sub(r"(FFL\s*[+-]?|[+-])(\d+\.\d{3})", _shift_m, out)
        return out

    def _walk(obj: Any) -> Any:
        if isinstance(obj, dict):
            return {k: _walk(v) for k, v in obj.items()}
        if isinstance(obj, list):
            return [_walk(v) for v in obj]
        if isinstance(obj, str):
            return _swap_str(obj)
        return obj

    perturbed = _walk(perturbed)
    manifest = {
        "perturbation_kind": "mark_and_elevation_swap_anti_memorization",
        "mark_swaps": mark_swaps,
        "level_offset_mm": level_offset_mm,
        "string_replacements_applied": swapped_hits,
        "original_sha256": sha256_obj(raw_dossier_packets),
        "perturbed_sha256": sha256_obj(perturbed),
    }
    return perturbed, manifest


if __name__ == "__main__":
    print(json.dumps({"module": "prepare_raw_eval_packet.py", "ready": True}, indent=2))
