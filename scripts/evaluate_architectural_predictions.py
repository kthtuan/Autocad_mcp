#!/usr/bin/env python3
"""
MCP_AutoCAD v0.3.0-alpha.11.1 — Independent Zero-Hardcode Architectural Evaluator.

Design guarantees (P0.1):
  1. Zero hardcoded scores, numerators, denominators, or verdicts: every metric is
     computed purely from independent Ground Truth JSON and Prediction JSON.
  2. Exact 2D polygon boolean area & IoU via vertical-slab analytic trapezoid
     decomposition (arbitrary concave polygons, holes, MultiPolygons, zero grid error)
     with runtime geometric-invariant assertions:
       0 <= Area(A & B) <= min(Area(A), Area(B))
       Area(A | B) == Area(A) + Area(B) - Area(A & B)
       Area(A - B) == Area(A) - Area(A & B)
  3. Strict 1-to-1 optimal matching (Hungarian algorithm) by stable ID / geometry /
     centroid proximity within declared tolerances; one prediction can NEVER score TP
     for two GT objects; duplicate predictions, false merges, false splits, and
     overlapping predictions are detected and penalized explicitly.
  4. Per-position exact door mark evaluation (storing both raw and normalized marks
     plus normalization rule), elevation error by datum kind (mm), 2.5D subject /
     relation / target / direction verification, conflict P/R, ungrounded-guess
     separation, and evidence traceability coverage.
  5. Full SHA-256 reproducibility hashes over GT, Prediction, Config, and Evaluator.
"""

from __future__ import annotations

import argparse
import copy
import datetime
import hashlib
import json
import math
import os
import re
import sys
import unicodedata
from typing import Any, Dict, List, Optional, Sequence, Tuple

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
try:
    import semantic_integrity as _sem
except ImportError:
    _sem = None

try:
    from scipy.optimize import linear_sum_assignment
except ImportError:
    linear_sum_assignment = None


# =============================================================================
# 1. EXACT ANALYTIC 2D POLYGON BOOLEAN ENGINE (VERTICAL-SLAB DECOMPOSITION)
# =============================================================================

Point2D = Tuple[float, float]
Ring2D = List[Point2D]
# A polygon is represented as (outer_ring, [hole_ring_1, ...])
PolyWithHoles = Tuple[Ring2D, List[Ring2D]]

EPS_COORD = 1e-9
EPS_AREA = 1e-6


def _to_pt2(p: Any) -> Point2D:
    if isinstance(p, dict):
        return (float(p["x"]), float(p["y"]))
    return (float(p[0]), float(p[1]))


def normalize_ring(pts: Sequence[Any]) -> Ring2D:
    out: Ring2D = []
    for raw in pts or []:
        pt = _to_pt2(raw)
        if not out or math.hypot(pt[0] - out[-1][0], pt[1] - out[-1][1]) > 1e-7:
            out.append(pt)
    if len(out) >= 2 and math.hypot(out[0][0] - out[-1][0], out[0][1] - out[-1][1]) <= 1e-7:
        out.pop()
    return out


def ring_signed_area_mm2(ring: Ring2D) -> float:
    n = len(ring)
    if n < 3:
        return 0.0
    s = 0.0
    for i in range(n):
        x1, y1 = ring[i]
        x2, y2 = ring[(i + 1) % n]
        s += x1 * y2 - x2 * y1
    return 0.5 * s


def ring_perimeter_mm(ring: Ring2D) -> float:
    n = len(ring)
    if n < 2:
        return 0.0
    return sum(
        math.hypot(ring[(i + 1) % n][0] - ring[i][0], ring[(i + 1) % n][1] - ring[i][1])
        for i in range(n)
    )


def ring_centroid(ring: Ring2D) -> Optional[Point2D]:
    n = len(ring)
    if n == 0:
        return None
    if n < 3:
        return (sum(p[0] for p in ring) / n, sum(p[1] for p in ring) / n)
    a2 = 0.0
    cx = 0.0
    cy = 0.0
    for i in range(n):
        x1, y1 = ring[i]
        x2, y2 = ring[(i + 1) % n]
        c = x1 * y2 - x2 * y1
        a2 += c
        cx += (x1 + x2) * c
        cy += (y1 + y2) * c
    if abs(a2) < 1e-9:
        return (sum(p[0] for p in ring) / n, sum(p[1] for p in ring) / n)
    return (cx / (3.0 * a2), cy / (3.0 * a2))


def poly_to_segments(poly: PolyWithHoles) -> List[Tuple[Point2D, Point2D]]:
    segs: List[Tuple[Point2D, Point2D]] = []
    outer, holes = poly
    for ring in [outer] + list(holes):
        n = len(ring)
        if n < 3:
            continue
        for i in range(n):
            a = ring[i]
            b = ring[(i + 1) % n]
            if math.hypot(b[0] - a[0], b[1] - a[1]) > EPS_COORD:
                segs.append((a, b))
    return segs


def _segment_intersection_x(
    a1: Point2D, a2: Point2D, b1: Point2D, b2: Point2D
) -> Optional[Tuple[float, float, float, float]]:
    """Return (x, y, t, u) if segments intersect properly or at interior point."""
    dx1 = a2[0] - a1[0]
    dy1 = a2[1] - a1[1]
    dx2 = b2[0] - b1[0]
    dy2 = b2[1] - b1[1]
    denom = dx1 * dy2 - dy1 * dx2
    if abs(denom) < 1e-12:
        return None
    dx3 = b1[0] - a1[0]
    dy3 = b1[1] - a1[1]
    t = (dx3 * dy2 - dy3 * dx2) / denom
    u = (dx3 * dy1 - dy3 * dx1) / denom
    if -1e-9 <= t <= 1.0 + 1e-9 and -1e-9 <= u <= 1.0 + 1e-9:
        tc = max(0.0, min(1.0, t))
        return (a1[0] + tc * dx1, a1[1] + tc * dy1, tc, max(0.0, min(1.0, u)))
    return None


def detect_ring_self_intersections(ring: Ring2D) -> int:
    n = len(ring)
    if n < 4:
        return 0
    hits = 0
    for i in range(n):
        a1, a2 = ring[i], ring[(i + 1) % n]
        for j in range(i + 2, n):
            if i == 0 and j == n - 1:
                continue
            b1, b2 = ring[j], ring[(j + 1) % n]
            inter = _segment_intersection_x(a1, a2, b1, b2)
            if inter is not None:
                _, _, t, u = inter
                if 1e-6 < t < 1.0 - 1e-6 or 1e-6 < u < 1.0 - 1e-6:
                    hits += 1
    return hits


def _slab_intervals(
    segs: Sequence[Tuple[Point2D, Point2D]], x0: float, x1: float
) -> List[Tuple[float, float, float, float]]:
    """
    Inside a vertical slab [x0, x1] free of edge crossings, compute disjoint covered
    trapezoids as (y0_lo, y1_lo, y0_hi, y1_hi) using exact even-odd fill.
    """
    xm = 0.5 * (x0 + x1)
    crossings: List[Tuple[float, float, float]] = []
    for a, b in segs:
        ax, ay = a
        bx, by = b
        if abs(bx - ax) < 1e-11:
            continue
        if ax > bx:
            ax, ay, bx, by = bx, by, ax, ay
        if ax <= x0 + 1e-9 and bx >= x1 - 1e-9:
            inv = 1.0 / (bx - ax)
            y0 = ay + (x0 - ax) * (by - ay) * inv
            y1 = ay + (x1 - ax) * (by - ay) * inv
            ym = ay + (xm - ax) * (by - ay) * inv
            crossings.append((ym, y0, y1))
    crossings.sort(key=lambda item: (item[0], item[1], item[2]))
    traps: List[Tuple[float, float, float, float]] = []
    i = 0
    while i + 1 < len(crossings):
        _, y0_lo, y1_lo = crossings[i]
        _, y0_hi, y1_hi = crossings[i + 1]
        if (y0_hi - y0_lo) + (y1_hi - y1_lo) > 1e-11:
            traps.append((y0_lo, y1_lo, y0_hi, y1_hi))
        i += 2
    return traps


def _merge_trapezoids(
    traps: Sequence[Tuple[float, float, float, float]]
) -> List[Tuple[float, float, float, float]]:
    if not traps:
        return []
    ordered = sorted(traps, key=lambda t: (0.5 * (t[0] + t[1]), 0.5 * (t[2] + t[3])))
    merged = [ordered[0]]
    for cur in ordered[1:]:
        prev = merged[-1]
        # Inside a crossing-free slab, intervals overlap iff midpoints overlap
        prev_m_hi = 0.5 * (prev[2] + prev[3])
        cur_m_lo = 0.5 * (cur[0] + cur[1])
        if cur_m_lo <= prev_m_hi + 1e-9:
            merged[-1] = (
                min(prev[0], cur[0]),
                min(prev[1], cur[1]),
                max(prev[2], cur[2]),
                max(prev[3], cur[3]),
            )
        else:
            merged.append(cur)
    return merged


def _traps_area(traps: Sequence[Tuple[float, float, float, float]], w: float) -> float:
    total = 0.0
    for y0_lo, y1_lo, y0_hi, y1_hi in traps:
        h0 = max(0.0, y0_hi - y0_lo)
        h1 = max(0.0, y1_hi - y1_lo)
        total += 0.5 * w * (h0 + h1)
    return total


def _intersect_trapezoids(
    ta: Sequence[Tuple[float, float, float, float]],
    tb: Sequence[Tuple[float, float, float, float]],
) -> List[Tuple[float, float, float, float]]:
    out: List[Tuple[float, float, float, float]] = []
    for a0_lo, a1_lo, a0_hi, a1_hi in ta:
        am_lo = 0.5 * (a0_lo + a1_lo)
        am_hi = 0.5 * (a0_hi + a1_hi)
        for b0_lo, b1_lo, b0_hi, b1_hi in tb:
            bm_lo = 0.5 * (b0_lo + b1_lo)
            bm_hi = 0.5 * (b0_hi + b1_hi)
            if max(am_lo, bm_lo) < min(am_hi, bm_hi) - 1e-11:
                y0_lo = max(a0_lo, b0_lo)
                y1_lo = max(a1_lo, b1_lo)
                y0_hi = min(a0_hi, b0_hi)
                y1_hi = min(a1_hi, b1_hi)
                if (y0_hi - y0_lo) + (y1_hi - y1_lo) > 1e-11:
                    out.append((y0_lo, y1_lo, y0_hi, y1_hi))
    return out


def exact_boolean_metrics_mm2(
    polys_a: Sequence[PolyWithHoles], polys_b: Sequence[PolyWithHoles]
) -> Dict[str, float]:
    """
    Exact analytic boolean metrics in mm² for two MultiPolygons (with arbitrary concave
    outer rings and interior holes), verifying all 3 geometric invariants.
    """
    segs_a: List[Tuple[Point2D, Point2D]] = []
    for p in polys_a:
        segs_a.extend(poly_to_segments(p))
    segs_b: List[Tuple[Point2D, Point2D]] = []
    for p in polys_b:
        segs_b.extend(poly_to_segments(p))

    all_segs = segs_a + segs_b
    if not all_segs:
        return {
            "area_a_mm2": 0.0,
            "area_b_mm2": 0.0,
            "intersection_mm2": 0.0,
            "union_mm2": 0.0,
            "diff_a_minus_b_mm2": 0.0,
            "diff_b_minus_a_mm2": 0.0,
            "iou": 0.0,
            "invariants_ok": True,
        }

    xs: List[float] = []
    for a, b in all_segs:
        xs.append(a[0])
        xs.append(b[0])

    # Pairwise intersections across all segments (within A, within B, and A x B)
    n_all = len(all_segs)
    for i in range(n_all):
        a1, a2 = all_segs[i]
        ax_min = min(a1[0], a2[0])
        ax_max = max(a1[0], a2[0])
        ay_min = min(a1[1], a2[1])
        ay_max = max(a1[1], a2[1])
        for j in range(i + 1, n_all):
            b1, b2 = all_segs[j]
            if max(b1[0], b2[0]) < ax_min - EPS_COORD or min(b1[0], b2[0]) > ax_max + EPS_COORD:
                continue
            if max(b1[1], b2[1]) < ay_min - EPS_COORD or min(b1[1], b2[1]) > ay_max + EPS_COORD:
                continue
            inter = _segment_intersection_x(a1, a2, b1, b2)
            if inter is not None:
                xs.append(inter[0])

    xs.sort()
    uniq_x: List[float] = []
    for x in xs:
        if not uniq_x or x - uniq_x[-1] > 1e-8:
            uniq_x.append(x)

    area_a = 0.0
    area_b = 0.0
    area_inter = 0.0
    area_union = 0.0

    for k in range(len(uniq_x) - 1):
        x0, x1 = uniq_x[k], uniq_x[k + 1]
        w = x1 - x0
        if w <= 1e-9:
            continue
        ta = _slab_intervals(segs_a, x0, x1)
        tb = _slab_intervals(segs_b, x0, x1)
        if not ta and not tb:
            continue
        area_a += _traps_area(ta, w)
        area_b += _traps_area(tb, w)
        ti = _intersect_trapezoids(ta, tb) if (ta and tb) else []
        area_inter += _traps_area(ti, w)
        tu = _merge_trapezoids(ta + tb)
        area_union += _traps_area(tu, w)

    diff_ab = max(0.0, area_a - area_inter)
    diff_ba = max(0.0, area_b - area_inter)

    # Geometric invariant checks (before rounding!)
    tol = max(1e-3, 1e-6 * max(area_a, area_b, 1.0))
    inv1 = (-tol <= area_inter <= min(area_a, area_b) + tol)
    inv2 = abs(area_union - (area_a + area_b - area_inter)) <= tol
    inv3 = abs(diff_ab - (area_a - area_inter)) <= tol
    invariants_ok = inv1 and inv2 and inv3

    area_inter_clamped = max(0.0, min(area_inter, min(area_a, area_b)))
    iou = (area_inter_clamped / area_union) if area_union > 1e-9 else 0.0
    return {
        "area_a_mm2": area_a,
        "area_b_mm2": area_b,
        "intersection_mm2": area_inter_clamped,
        "union_mm2": area_union,
        "diff_a_minus_b_mm2": diff_ab,
        "diff_b_minus_a_mm2": diff_ba,
        "iou": iou,
        "invariants_ok": invariants_ok,
    }


def extract_poly_with_holes(item: Dict[str, Any]) -> Optional[PolyWithHoles]:
    raw_outer = item.get("boundary_polygon") or item.get("footprint_polygon") or item.get("polygon")
    if not raw_outer or len(raw_outer) < 3:
        bbox = item.get("bounds") or item.get("bbox")
        if isinstance(bbox, dict) and all(k in bbox for k in ("min_x", "min_y", "max_x", "max_y")):
            raw_outer = [
                [bbox["min_x"], bbox["min_y"]],
                [bbox["max_x"], bbox["min_y"]],
                [bbox["max_x"], bbox["max_y"]],
                [bbox["min_x"], bbox["max_y"]],
            ]
        else:
            return None
    outer = normalize_ring(raw_outer)
    if len(outer) < 3:
        return None
    holes = [normalize_ring(h) for h in (item.get("boundary_holes") or item.get("holes") or [])]
    holes = [h for h in holes if len(h) >= 3]
    return (outer, holes)


def extract_centroid(item: Dict[str, Any]) -> Optional[Point2D]:
    for key in ("centroid", "position", "center", "center_mm", "position_mm", "location"):
        v = item.get(key)
        if v is not None:
            try:
                return _to_pt2(v)
            except Exception:
                pass
    poly = extract_poly_with_holes(item)
    if poly is not None:
        return ring_centroid(poly[0])
    return None


# =============================================================================
# 2. NORMALIZATION & SAFE DIVISION HELPERS (ZERO HARDCODING)
# =============================================================================

UNKNOWN_TOKENS = {
    "", "unknown", "chua_xac_dinh", "chưa xác định", "not_checked",
    "unavailable", "checked_no_hit", "null", "none", "n/a", "undetermined",
    "missing", "unverified",
}

NOT_APPLICABLE_TOKENS = {
    "not_applicable", "not_applicable_void", "not_applicable_open_void",
    "none_void", "void_no_slab",
}


def _decode_vni_d_bar(text: str) -> str:
    s = str(text or "")
    if "Ñ" not in s and "ñ" not in s:
        return s
    out = re.sub(r"(?<![A-Za-z0-9])Ñ(?=\d|[Ww]\b|[Ii]\b|[AaEeOoUuYy])", "Đ", s)
    out = re.sub(r"(?<![A-Za-z0-9])ñ(?=\d|[Ww]\b|[Ii]\b|[AaEeOoUuYy])", "đ", out)
    return out.replace("ÑI", "ĐI").replace("ñi", "đi").replace("ÑỊNH", "ĐỊNH").replace("ñịnh", "định")


def strip_accents_upper(text: str) -> str:
    s = _decode_vni_d_bar(str(text or "")).strip().replace("Đ", "D").replace("đ", "d")
    nfkd = unicodedata.normalize("NFKD", s)
    ascii_s = "".join(ch for ch in nfkd if not unicodedata.combining(ch))
    return re.sub(r"\s+", " ", ascii_s).upper().strip()


def is_unknown_value(val: Any, status: Optional[str] = None) -> bool:
    st = str(status or "").strip().lower()
    if st in ("unknown", "not_checked", "unavailable", "checked_no_hit", "missing", "undetermined"):
        return True
    if val is None:
        return True
    s = str(val).strip().lower()
    if s in UNKNOWN_TOKENS:
        return True
    return s.startswith("unknown") or s.startswith("not_checked") or s.startswith("unavailable")


def is_not_applicable_value(val: Any, status: Optional[str] = None) -> bool:
    st = str(status or "").strip().lower()
    if "not_applicable" in st:
        return True
    if val is None:
        return False
    s = str(val).strip().lower()
    return s in NOT_APPLICABLE_TOKENS or "not_applicable" in s


def normalize_door_mark(raw: Any) -> Tuple[Optional[str], Optional[str], str]:
    """
    Returns (raw_mark, normalized_mark, normalization_rule).
    Preserves Vietnamese D vs Đ distinction (`D` vs `Đ` kept distinct when present,
    whitespace, hyphens between prefix and digits, and outer punctuation collapsed, uppercase).
    """
    rule = "trim_upper_collapse_spaces_hyphens_preserve_D_vs_Dbar"
    if raw is None or is_unknown_value(raw):
        return (None if raw is None else str(raw), None, rule)
    raw_s = str(raw).strip()
    norm = re.sub(r"\s+", "", raw_s.upper())
    # Strip trailing parenthetical annotations like "DWC (800x2200)"
    norm = re.sub(r"\(.*?\)", "", norm).strip()
    # Normalize optional hyphen/underscore between alpha prefix and digits (DR-03 == DR03, WD-06 == WD06),
    # strictly preserving D vs Đ distinction!
    norm = re.sub(r"^([A-ZĐ]{1,5})[-_]+(\d)", r"\1\2", norm)
    return (raw_s, norm if norm else None, rule)


def normalize_room_code(raw: Any) -> Optional[str]:
    if raw is None or is_unknown_value(raw):
        return None
    s = strip_accents_upper(str(raw))
    # Normalize "P. WC 2" / "WC 02" / "WC2" -> "WC02"
    m_wc = re.search(r"\bWC\s*0*(\d+)\b", s)
    if m_wc:
        return f"WC{int(m_wc.group(1)):02d}"
    m_pn = re.search(r"\b(?:P\.?\s*NGU|PHONG\s*NGU|PN|BEDROOM|BR)\s*0*(\d+)\b", s)
    if m_pn:
        return f"PN{int(m_pn.group(1)):02d}"
    # Master bedroom Vietnamese full label / standard abbreviation -> "PNC"
    if re.search(r"\b(?:P\.?\s*NGU\s*CHINH|PHONG\s*NGU\s*CHINH|P\.?\s*NGU\s*MASTER|PHONG\s*NGU\s*MASTER|MASTER\s*BEDROOM|PNC)\b", s):
        return "PNC"
    # Only strip prefix "P." or "P " (with dot or space separator); NEVER chop leading "P" off contiguous codes like "PNC", "PK", "PT"!
    s = re.sub(r"^P(?:\.\s*|\s+)", "", s)
    return re.sub(r"\s+", " ", s).strip() or None


def normalize_function_code(raw: Any) -> Optional[str]:
    if raw is None or is_unknown_value(raw):
        return None
    u = re.sub(r"[_-]+", " ", strip_accents_upper(str(raw)))
    u = re.sub(r"\s+", " ", u).strip()
    if any(k in u for k in ("THONG TANG", "GIENG TROI", "ATRIUM", "LIGHTWELL", "SKYLIGHT VOID", "OPEN VOID", "VOID")):
        if any(k in u for k in ("STAIR VOID", "STAIRWELL", "O THANG", "MAT THANG")):
            return "stair_void"
        return "void"
    if any(k in u for k in ("WC", "VE SINH", "BATHROOM", "TOILET")):
        return "wc"
    if any(k in u for k in ("THAY DO", "CLOSET", "DRESSING", "WARDROBE ROOM")):
        return "dressing_closet"
    if any(k in u for k in ("PHONG NGU", "P. NGU", "P.NGU", "BEDROOM")):
        return "bedroom"
    if any(k in u for k in ("LO GIA", "LOGGIA", "SAN PHOI", "LAUNDRY")):
        return "loggia"
    if any(k in u for k in ("BAN CONG", "BALCONY")):
        return "balcony"
    if any(k in u for k in ("SAN THUONG", "TERRACE")):
        return "terrace"
    # P0.3 Clean Circulation Taxonomy: strictly separate stair_hall, stair_void, staircase, and living_hall!
    if any(k in u for k in ("SANH THANG", "STAIR HALL", "STAIR LANDING", "CHIEU NGHI", "STAIR LOBBY")):
        return "stair_hall"
    if any(k in u for k in ("O THANG", "MAT THANG", "STAIRWELL", "STAIR VOID")):
        return "stair_void"
    if any(k in u for k in ("CAU THANG", "STAIRCASE", "STAIR FLIGHT", "STAIR")):
        return "staircase"
    if any(k in u for k in ("PHONG KHACH", "LIVING", "SINH HOAT", "HANH LANG", "CORRIDOR", "LOBBY", "SANH", "HALL")):
        return "living_hall"
    if any(k in u for k in ("BEP", "KITCHEN", "PHONG AN", "DINING")):
        return "kitchen_dining"
    if any(k in u for k in ("KHO", "STORAGE")):
        return "storage"
    if any(k in u for k in ("VAN PHONG", "OFFICE")):
        return "office"
    return re.sub(r"[^A-Z0-9]+", "_", u).strip("_").lower() or None


def normalize_opening_type(raw: Any) -> Optional[str]:
    if raw is None or is_unknown_value(raw):
        return None
    u = strip_accents_upper(str(raw))
    if any(k in u for k in ("SHOWER", "VACH TAM", "SANITARY_SHOWER")):
        return "sanitary_shower_partition"
    if any(k in u for k in ("VACH KINH", "GLAZING", "CURTAIN", "PARTITION")):
        return "glazing_partition"
    if any(k in u for k in ("CUA SO", "WINDOW")):
        return "window"
    if any(k in u for k in ("ROUGH", "O MO", "OPENING_CANDIDATE")):
        return "rough_opening"
    if any(k in u for k in ("DOOR", "CUA", "SLIDING", "SWING", "POCKET", "FOLDING")):
        return "door"
    return u.lower()


def safe_ratio(num: int, den: int, reason_if_zero: str) -> Dict[str, Any]:
    if den <= 0:
        return {
            "numerator": num,
            "denominator": den,
            "value": None,
            "display": "N/A",
            "na_reason": reason_if_zero,
        }
    val = num / den
    return {
        "numerator": num,
        "denominator": den,
        "value": round(val, 6),
        "percent": round(val * 100.0, 2),
        "display": f"{num}/{den} ({val * 100.0:.2f}%)",
    }


def prf1(tp: int, fp: int, fn: int) -> Dict[str, Any]:
    prec = safe_ratio(tp, tp + fp, "No predicted items (TP+FP=0)")
    rec = safe_ratio(tp, tp + fn, "No ground-truth items (TP+FN=0)")
    if prec["value"] is not None and rec["value"] is not None and (prec["value"] + rec["value"]) > 0:
        f1_val = 2.0 * prec["value"] * rec["value"] / (prec["value"] + rec["value"])
        f1 = {"value": round(f1_val, 6), "percent": round(f1_val * 100.0, 2)}
    else:
        f1 = {"value": None, "display": "N/A", "na_reason": "Precision or recall undefined/zero"}
    return {"tp": tp, "fp": fp, "fn": fn, "precision": prec, "recall": rec, "f1": f1}


def sha256_file(path: str) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest().upper()


def sha256_obj(obj: Any) -> str:
    raw = json.dumps(obj, sort_keys=True, ensure_ascii=False).encode("utf-8")
    return hashlib.sha256(raw).hexdigest().upper()


def optimal_assignment(score_matrix: List[List[float]]) -> List[Tuple[int, int]]:
    """
    Returns 1-to-1 optimal (row, col) pairs maximizing total score > 0.
    Uses scipy Hungarian algorithm when available, else exact greedy fallback.
    """
    n_rows = len(score_matrix)
    if n_rows == 0:
        return []
    n_cols = len(score_matrix[0])
    if n_cols == 0:
        return []
    if linear_sum_assignment is not None:
        max_s = max((max(row) for row in score_matrix), default=0.0)
        cost = [[(max_s - score_matrix[r][c]) for c in range(n_cols)] for r in range(n_rows)]
        r_ind, c_ind = linear_sum_assignment(cost)
        return [
            (int(r), int(c))
            for r, c in zip(r_ind, c_ind)
            if score_matrix[int(r)][int(c)] > 0.0
        ]
    # Deterministic greedy fallback
    pairs = [
        (score_matrix[r][c], r, c)
        for r in range(n_rows)
        for c in range(n_cols)
        if score_matrix[r][c] > 0.0
    ]
    pairs.sort(reverse=True)
    used_r, used_c, out = set(), set(), []
    for _, r, c in pairs:
        if r not in used_r and c not in used_c:
            used_r.add(r)
            used_c.add(c)
            out.append((r, c))
    return out


# =============================================================================
# 3. EVIDENCE VALIDATION & CONFLICT MATCHING
# =============================================================================

def _normalize_handle_token(raw: str) -> str:
    s = str(raw or "").strip().upper()
    if ":" in s and not s.startswith("SHEET "):
        # Accept composite nested handles like "BA:BCE" or "BA/CEA:8CA" (also check leaf if needed)
        return s
    return s


def _looks_like_structured_ref_string(tok: str) -> bool:
    """
    Reject vague free-form prose strings (e.g. 'looks like a bedroom') when validating evidence.
    A structured ref token must resemble a CAD handle (hex / composite), sheet ID (SH-xx / Sheet xxx),
    or drawing ref.
    """
    t = tok.strip()
    if not t or len(t) > 96:
        return False
    u = t.upper()
    # Hex CAD handle (e.g. 25F, 11146F4E) or composite path (BA:BCE, BA/CEA:8CA, 404F22:1B28)
    if re.fullmatch(r"[0-9A-F]{2,16}(?:[:/][0-9A-F]{2,16})*", u):
        return True
    # Explicit sheet reference (e.g. SH-22, Sheet 301, Sheet 4001 (02/4001))
    if re.match(r"^(?:SH-\d+|SHEET\s+\d+)", u):
        return True
    # Persistent ID / DWG ref (dwg:... or pid:...)
    if u.startswith(("DWG:", "PID:")):
        return True
    return False


_HEADER_KEYWORDS = (
    "NG/ QUANTITY", "QUANTITY", "QTY", "SO LUONG", "SỐ LƯỢNG",
    "MARK", "KY HIEU", "KÝ HIỆU", "KICH THUOC", "KÍCH THƯỚC",
    "SIZE", "DESCRIPTION", "MO TA", "MÔ TẢ", "NOTE", "GHI CHU", "GHI CHÚ",
)


def _is_header_record(rec: Dict[str, Any]) -> bool:
    raw_txt = _decode_vni_d_bar(str(rec.get("text") or "")).strip()
    txt = strip_accents_upper(raw_txt)
    if not txt:
        return bool(rec.get("is_header_cell") is True)
    # Concrete door/window/louver marks (e.g. Đ2, Đ3, S5, VK4, WD-07, DW) are NEVER table headers!
    if re.fullmatch(r"(?:WD|DW|DR|CD|CS|CL|VK|LV|DWC|D|S|L)\s*-?\s*\d{0,3}[A-Z]?", txt):
        return False
    # Inline "KEY : VALUE" detail specification notes (e.g. "VỊ TRÍ : 01 BỘ LẦU (...)", "SỐ LƯỢNG : 01 BỘ")
    # and detail titles carrying explicit WxH dimensions are data/specification notes, NEVER bare column headers!
    if re.search(r":\s*\S+", raw_txt):
        return False
    if re.search(r"\d{3,4}(?:\.\d+)?\s*[xX×]\s*\d{3,4}(?:\.\d+)?", raw_txt):
        return False
    if len(txt) > 40:
        return False
    # Pure numeric / count / dimension cells are NEVER headers
    if re.fullmatch(r"[+-]?\d+(?:\.\d+)?(?:\s*MM|\s*M|\s*BO)?", txt):
        return False
    # Non-header short detail labels (e.g. "CỬA ĐI", "01 BỘ LẦU (P.NGỦ 02)", "CHI TIẾT CỬA Đ3,Đ4")
    has_hdr_kw = any(k in txt for k in _HEADER_KEYWORDS)
    if rec.get("is_header_cell") is True:
        return has_hdr_kw
    return has_hdr_kw


def _compact_mark_token(s: str) -> str:
    return re.sub(r"[\s\-_]+", "", strip_accents_upper(s))


def _extract_wxh_pairs_mm(txt: str) -> List[Tuple[float, float]]:
    out = []
    for m in re.finditer(r"(\d{3,4}(?:\.\d+)?)\s*[xX×]\s*(\d{3,4}(?:\.\d+)?)", str(txt or "")):
        out.append((float(m.group(1)), float(m.group(2))))
    return out


def _extract_elev_values_mm(txt: str) -> List[float]:
    vals = []
    s = str(txt or "")
    # Match decimal meters like +4.500, FFL 4.500, -0.050, 11.250
    for m in re.finditer(r"(?<![A-Za-z0-9])([+-]?\d{1,2}\.\d{2,3})(?![0-9])", s):
        vals.append(round(float(m.group(1)) * 1000.0, 1))
    # Match integer mm steps like 50, 20, 4500
    for m in re.finditer(r"(?<![A-Za-z0-9\.])([+-]?\d{2,5})(?![0-9\.])", s):
        vals.append(float(m.group(1)))
    return vals


def _verify_entity_content_for_claim(
    rec: Dict[str, Any],
    claim_context: Optional[Dict[str, Any]],
) -> Tuple[bool, Optional[str], str]:
    """
    P0.2 Actual Entity Content Verification:
    Verifies that the cited CAD entity's actual text/type/measurement/table-row/block-name content
    genuinely supports the claimed field & value — rejecting column headers (e.g. 6101:601
    'NG/ QUANTITY' cited for WD-07), swapped mark/qty cells, and adjacent-row dimensions!
    Returns (content_ok, mismatch_reason_or_None, verdict_tier) where verdict_tier is one of:
      - "proves_claim": positively corroborates the claimed mark/dimension/elevation
      - "supporting_valid": valid non-contradictory geometry/context ref
      - "soft_fail": does not prove mark (fails if no sibling ref proves mark)
      - "hard_fail": header cell misuse, contradictory mark, or contradictory dimension/elevation
    """
    if not claim_context:
        return (True, None, "supporting_valid")

    ckind = str(claim_context.get("claim_kind") or "").lower()
    et = str(rec.get("entity_type") or "").lower()
    txt = _decode_vni_d_bar(str(rec.get("text") or "").strip())
    txt_u = strip_accents_upper(txt)
    bname = _decode_vni_d_bar(str(rec.get("block_name") or "").strip())
    bname_u = strip_accents_upper(bname)
    is_hdr = _is_header_record(rec)

    # 1. Header cell misuse: column/field headers NEVER prove a concrete data value!
    if is_hdr and ckind in ("door_mark", "opening_dim", "elevation", "qty", "opening"):
        return (False, f"header_cell_misuse: '{txt}' cannot prove {ckind}", "hard_fail")

    # 2. Door / Window mark & opening verification
    if ckind in ("door_mark", "opening", "opening_dim"):
        claimed_mark = claim_context.get("claimed_mark")
        claimed_w = claim_context.get("claimed_width_mm")
        claimed_h = claim_context.get("claimed_height_mm")
        cm_compact = _compact_mark_token(str(claimed_mark)) if claimed_mark else ""

        # Check text / mtext / mleader cells strictly!
        if et in ("text", "m_text", "m_leader") and txt:
            # Pure integer cell (e.g. "10" = quantity cell or "50" = step note) CANNOT alone prove a door mark!
            if re.fullmatch(r"\d{1,3}", txt_u):
                if ckind in ("door_mark", "opening_dim"):
                    return (False, f"qty_cell_cited_for_{ckind}: cell text '{txt}' is a numeric/quantity integer", "soft_fail")
                col_h = strip_accents_upper(str(rec.get("table_col_header") or ""))
                if any(k in col_h for k in ("QTY", "QUANTITY", "SO LUONG")):
                    return (False, f"qty_cell_misuse: cell '{txt}' is under column '{col_h}'", "soft_fail")

            # If text contains explicit WxH dimension(s), verify against claimed opening dims!
            wxh = _extract_wxh_pairs_mm(txt)
            if wxh and (claimed_w is not None or claimed_h is not None):
                any_dim_ok = False
                for wv, hv in wxh:
                    w_ok = (claimed_w is None) or abs(wv - float(claimed_w)) <= 15.0 or abs(hv - float(claimed_w)) <= 15.0
                    h_ok = (claimed_h is None) or abs(hv - float(claimed_h)) <= 15.0 or abs(wv - float(claimed_h)) <= 15.0
                    if w_ok and h_ok:
                        any_dim_ok = True
                        break
                if not any_dim_ok:
                    return (False, f"adjacent_or_wrong_dimension: cell '{txt}' contradicts claimed {claimed_w}x{claimed_h} mm", "hard_fail")
                if cm_compact and cm_compact in _compact_mark_token(txt):
                    return (True, None, "proves_claim")
                return (True, None, "supporting_valid")

            # If text contains door/window mark token(s), verify match with claimed_mark!
            # Recognize standard international & Vietnamese door/window marks (WD-07, DR-03, VK4, D3/Đ3, S5, DW, etc.)
            found_marks = re.findall(r"\b(?:WD|DW|DR|CD|CS|CL|VK|LV|DWC|D|S|L)\s*-?\s*\d{1,3}[A-Z]?\b|\bDW\b", txt_u)
            if cm_compact:
                if cm_compact in _compact_mark_token(txt) and re.search(rf"(?<![A-Z0-9]){re.escape(cm_compact)}(?![A-Z0-9])", _compact_mark_token(txt)):
                    return (True, None, "proves_claim")
                # Also match hyphenated/spaced mark inside longer titles (e.g. "CHI TIẾT CỬA Đ3,Đ4" or "CỬA SỔ S5")
                if any(_compact_mark_token(fm) == cm_compact for fm in found_marks):
                    return (True, None, "proves_claim")
                # Allow non-contradictory detail specification notes (e.g. "VỊ TRÍ : 01 BỘ LẦU (...)", "SỐ LƯỢNG : 01 BỘ")
                # as supporting context ONLY when they don't cite a conflicting door mark!
                if found_marks:
                    return (False, f"wrong_mark_content: cell '{txt}' contains {found_marks}, not '{claimed_mark}'", "hard_fail")
                if re.search(r":\s*\S+", txt) or any(k in txt_u for k in ("VI TRI", "SO LUONG", "VAT LIEU", "BO LAU", "BO TRET", "PHONG", "CUA DI", "CUA SO", "VACH KINH")):
                    return (True, None, "supporting_valid")
                return (False, f"unrelated_text_content: cell '{txt}' does not contain mark '{claimed_mark}'", "soft_fail")

        # Check block references (e.g., tag blocks or physical door/window blocks)
        if et == "block_reference":
            combined = f"{txt} {bname}".strip()
            if combined and cm_compact:
                if cm_compact in _compact_mark_token(combined):
                    return (True, None, "proves_claim")
                found_marks = re.findall(r"\b(?:WD|DW|DR|CD|CS|CL|VK|DWC)\s*-?\s*\d{1,3}[A-Z]?\b", strip_accents_upper(combined))
                if found_marks:
                    return (False, f"wrong_block_tag_mark: block '{combined}' != '{claimed_mark}'", "hard_fail")
            return (True, None, "supporting_valid")

        # Check dimension entities
        if "dimension" in et:
            meas = rec.get("measurement_mm")
            if meas is not None and (claimed_w is not None or claimed_h is not None):
                mv = float(meas)
                ok_w = claimed_w is not None and abs(mv - float(claimed_w)) <= 15.0
                ok_h = claimed_h is not None and abs(mv - float(claimed_h)) <= 15.0
                if ok_w or ok_h:
                    return (True, None, "supporting_valid")
            return (True, None, "supporting_valid")

    # 3. Elevation verification against text/dim content
    if ckind == "elevation":
        claimed_z = claim_context.get("claimed_value_mm")
        if et in ("text", "m_text", "m_leader") and txt and claimed_z is not None:
            nums = _extract_elev_values_mm(txt)
            if nums:
                cz = float(claimed_z)
                if any(abs(v - cz) <= 10.0 for v in nums):
                    return (True, None, "proves_claim")
                if any(10.0 <= abs(v) <= 200.0 for v in nums):
                    return (True, None, "supporting_valid")
                # Check if sibling ref provides a step offset (handled at claim level in audit_evidence_list!)
                return (False, f"elevation_content_mismatch: cell '{txt}' values={nums} mm != claimed {cz} mm", "soft_fail")

    # 4. Quantity verification (e.g., schedule qty claims)
    if ckind == "qty":
        claimed_qty = claim_context.get("claimed_qty")
        if et in ("text", "m_text") and txt and claimed_qty is not None:
            if not re.fullmatch(r"\d{1,4}", txt_u):
                return (False, f"non_quantity_cell_for_qty: cell '{txt}' is not a quantity value", "hard_fail")
            if int(txt_u) != int(claimed_qty):
                return (False, f"qty_mismatch: cell '{txt}' != claimed {claimed_qty}", "hard_fail")
            return (True, None, "proves_claim")

    return (True, None, "supporting_valid")


def audit_evidence_list(
    evidence: Any,
    known_handles: Optional[set] = None,
    known_sheets: Optional[set] = None,
    known_sheet_handle_pairs: Optional[set] = None,
    known_entity_records: Optional[Dict[str, Dict[str, Any]]] = None,
    claim_context: Optional[Dict[str, Any]] = None,
) -> Dict[str, Any]:
    """
    §3.3 + P0.2 Strict 3-Tier Provenance Verification:
      Tier 1 (reference_presence): At least one structured CAD handle/sheet reference cited.
      Tier 2 (reference_existence): Cited `(sheet, handle)` pair exists in DWG manifest.
      Tier 3 (content_verified): Actual entity text/type/geometry/table-cell matches claimed field/value!
    """
    if not evidence:
        return {
            "has_reference": False,
            "reference_exists": False,
            "content_verified": False,
            "has_evidence": False,
            "valid_refs": 0,
            "content_verified_refs": 0,
            "wrong_content_refs": 0,
            "header_cell_misuse": 0,
            "content_mismatch_reasons": [],
            "untraceable_refs": 0,
            "unstructured_prose": 0,
            "invalid_handles": 0,
            "invalid_sheets": 0,
            "invalid_pairs": 0,
            "provenance_mode": "empty",
        }
    refs = evidence if isinstance(evidence, list) else [evidence]
    kh_u = {str(x).strip().upper() for x in (known_handles or set()) if str(x).strip()}
    ks_u = {str(x).strip().upper() for x in (known_sheets or set()) if str(x).strip()}
    kpair_u = {
        (str(sh).strip().upper(), str(h).strip().upper())
        for (sh, h) in (known_sheet_handle_pairs or set())
        if str(sh).strip() and str(h).strip()
    }
    rec_map = known_entity_records or {}
    strict_manifest = bool(kh_u or ks_u or kpair_u)
    content_audit_active = bool(rec_map)

    def _sheet_matches(sh_raw: str) -> Optional[str]:
        su = sh_raw.strip().upper()
        if not su:
            return None
        if not ks_u:
            return su
        if su in ks_u:
            return su
        m = re.match(r"^(?:SH-|SHEET\s+)(\d+)", su)
        if m:
            num = m.group(1)
            for cand in (num, f"SH-{num}", f"SHEET {num}"):
                if cand in ks_u:
                    return cand
        return None

    def _canonical_sheet_num(sh_raw: str) -> str:
        su = sh_raw.strip().upper()
        m = re.match(r"^(?:SH-|SHEET\s+)(\d+)", su)
        return m.group(1) if m else su

    def _handle_matches(h_raw: str) -> Optional[str]:
        hu = _normalize_handle_token(h_raw)
        if not hu:
            return None
        if not kh_u:
            return hu if _looks_like_structured_ref_string(hu) else None
        if hu in kh_u:
            return hu
        if ":" in hu:
            leaf = hu.rsplit(":", 1)[-1]
            if leaf in kh_u:
                return leaf
        return None

    def _lookup_entity_record(sh_str: Optional[str], h_str: Optional[str]) -> Optional[Dict[str, Any]]:
        if not rec_map or not h_str:
            return None
        hu = _normalize_handle_token(h_str)
        cands = []
        if sh_str:
            su = sh_str.strip().upper()
            snum = _canonical_sheet_num(su)
            for sc in (su, snum, f"SHEET {snum}", f"SH-{snum}"):
                cands.append(f"{sc}:{hu}")
                if ":" in hu:
                    cands.append(f"{sc}:{hu.rsplit(':', 1)[-1]}")
        else:
            cands.append(hu)
        for k in cands:
            if k in rec_map:
                return rec_map[k]
        return None

    structured_refs = 0
    valid = 0
    content_ok_refs = 0
    proved_claim_refs = 0
    hard_fail_refs = 0
    soft_fail_refs = 0
    header_misuse = 0
    hard_mismatch_reasons: List[str] = []
    soft_mismatch_reasons: List[str] = []
    matched_records: List[Dict[str, Any]] = []
    untraceable = 0
    unstructured_prose = 0
    invalid_handles = 0
    invalid_sheets = 0
    invalid_pairs = 0

    def _audit_rec(ref_label: str, rec: Optional[Dict[str, Any]]) -> None:
        nonlocal content_ok_refs, proved_claim_refs, hard_fail_refs, soft_fail_refs, header_misuse
        if rec is None:
            content_ok_refs += 1
            return
        matched_records.append(rec)
        cok, creason, tier = _verify_entity_content_for_claim(rec, claim_context)
        if cok:
            content_ok_refs += 1
            if tier == "proves_claim":
                proved_claim_refs += 1
        elif tier == "hard_fail":
            hard_fail_refs += 1
            if creason and "header_cell_misuse" in creason:
                header_misuse += 1
            if creason:
                hard_mismatch_reasons.append(f"{ref_label} -> {creason}")
        else:
            soft_fail_refs += 1
            if creason:
                soft_mismatch_reasons.append(f"{ref_label} -> {creason}")

    for ref in refs:
        if isinstance(ref, str):
            tok = ref.strip()
            if not tok or not _looks_like_structured_ref_string(tok):
                untraceable += 1
                if tok:
                    unstructured_prose += 1
                continue
            structured_refs += 1
            tu = tok.upper()
            m_sh = re.match(r"^(?:SH-|SHEET\s+)(\d+)", tu)
            if m_sh:
                matched_sh = _sheet_matches(tu)
                if ks_u and matched_sh is None:
                    untraceable += 1
                    invalid_sheets += 1
                    continue
                paren = re.search(r"\(([^)]+)\)", tu)
                if paren and kpair_u:
                    inner_hex = re.findall(r"\b[0-9A-F]{3,12}\b", paren.group(1))
                    if inner_hex and matched_sh:
                        hit_h = next((hx for hx in inner_hex if (matched_sh, hx) in kpair_u), None)
                        if hit_h is not None:
                            valid += 1
                            _audit_rec(f"{matched_sh}:{hit_h}", _lookup_entity_record(matched_sh, hit_h))
                        else:
                            untraceable += 1
                            invalid_pairs += 1
                        continue
                valid += 1
                content_ok_refs += 1
            else:
                mh = _handle_matches(tu)
                if mh is not None:
                    valid += 1
                    _audit_rec(mh, _lookup_entity_record(None, mh))
                else:
                    untraceable += 1
                    invalid_handles += 1
        elif isinstance(ref, dict):
            h = str(ref.get("handle") or ref.get("source_handle") or "").strip()
            sh = str(ref.get("sheet_id") or ref.get("sheet") or "").strip()
            dwg = str(ref.get("drawing") or ref.get("drawing_id") or "").strip()
            if not (h or sh or dwg):
                untraceable += 1
                continue
            structured_refs += 1
            mh = _handle_matches(h) if h else None
            msh = _sheet_matches(sh) if sh else None
            handle_ok = (not h) or (mh is not None)
            sheet_ok = (not sh) or (msh is not None)
            pair_ok = True
            if h and sh and kpair_u and handle_ok and sheet_ok:
                pair_ok = bool(msh and mh and ((msh, mh) in kpair_u or (msh, h.upper()) in kpair_u))
            if handle_ok and sheet_ok and pair_ok and (mh or msh or (dwg and not strict_manifest)):
                valid += 1
                _audit_rec(f"{msh or sh}:{h or mh}", _lookup_entity_record(msh or sh, h or mh))
            else:
                untraceable += 1
                if h and not handle_ok:
                    invalid_handles += 1
                if sh and not sheet_ok:
                    invalid_sheets += 1
                if handle_ok and sheet_ok and not pair_ok:
                    invalid_pairs += 1
        else:
            untraceable += 1

    # Claim-level reconciliation for multi-evidence sets:
    # 1) For elevation claims (e.g. WC 4480 mm = FFL 4.500 - step 20 mm), if base datum + step note exist together,
    #    reconcile soft elevation mismatches cleanly.
    ckind_l = str((claim_context or {}).get("claim_kind") or "").lower()
    if ckind_l == "elevation" and soft_fail_refs > 0 and (claim_context or {}).get("claimed_value_mm") is not None:
        cz = float(claim_context["claimed_value_mm"])
        all_nums = []
        for mr in matched_records:
            all_nums.extend(_extract_elev_values_mm(str(mr.get("text") or "")))
        steps = [v for v in all_nums if 10.0 <= abs(v) <= 200.0]
        bases = [v for v in all_nums if abs(v) > 200.0 or v == 0.0]
        if any(abs((b - s) - cz) <= 10.0 or abs((b + s) - cz) <= 10.0 for b in bases for s in steps):
            proved_claim_refs += 1
            soft_fail_refs = 0
            soft_mismatch_reasons = []

    # 2) For door_mark claims, split-tag fragments (e.g., 'WD' + '07' on same sheet) or any mark-proving ref
    #    satisfies the mark proof; non-contradictory supporting context refs (e.g. sill/step/finish/qty context)
    #    are allowed ONLY when proved_claim_refs >= 1 AND hard_fail_refs == 0!
    if ckind_l == "door_mark" and (claim_context or {}).get("claimed_mark"):
        cm_compact = _compact_mark_token(str(claim_context["claimed_mark"]))
        if proved_claim_refs == 0 and matched_records:
            # Check concatenated split text fragments from the same sheet (e.g. CAD split glyph tags 'WD' + '06')
            by_sheet: Dict[str, List[str]] = {}
            for mr in matched_records:
                if str(mr.get("entity_type") or "").lower() in ("text", "m_text", "m_leader") and not _is_header_record(mr):
                    by_sheet.setdefault(str(mr.get("sheet_id") or ""), []).append(str(mr.get("text") or ""))
            for sh_txts in by_sheet.values():
                joined = _compact_mark_token("".join(sh_txts))
                if cm_compact and cm_compact in joined:
                    proved_claim_refs += 1
                    break

    if ckind_l == "door_mark" and proved_claim_refs > 0 and hard_fail_refs == 0:
        # Mark genuinely proved by at least 1 ref with zero header/contradiction violations ->
        # sibling contextual refs (e.g. step-down '50', finish 'FF-3', FFL) are valid supporting context!
        content_ok_refs += soft_fail_refs
        wrong_content_refs = 0
        mismatch_reasons = []
    elif (
        ckind_l == "door_mark"
        and (claim_context or {}).get("is_conflict_claim") is True
        and proved_claim_refs > 0
        and header_misuse == 0
        and not any("adjacent_or_wrong_dimension" in r for r in hard_mismatch_reasons)
    ):
        # Cross-sheet conflict openings (`mark_status == "conflict"`) legitimately cite BOTH the
        # proving mark handles AND the opposing sheet's mis-tagged handle as conflict documentation!
        content_ok_refs += hard_fail_refs + soft_fail_refs
        wrong_content_refs = 0
        mismatch_reasons = []
    elif ckind_l == "door_mark" and content_audit_active and matched_records and proved_claim_refs == 0:
        # ZERO refs positively proved the claimed mark (e.g. only citing qty cell '10' or unrelated handles)!
        wrong_content_refs = hard_fail_refs + max(1, soft_fail_refs)
        mismatch_reasons = hard_mismatch_reasons + soft_mismatch_reasons
        if not mismatch_reasons:
            mismatch_reasons.append(f"unproved_door_mark: no cited entity corroborates '{(claim_context or {}).get('claimed_mark')}'")
    else:
        wrong_content_refs = hard_fail_refs + soft_fail_refs
        mismatch_reasons = hard_mismatch_reasons + soft_mismatch_reasons

    has_ref = structured_refs > 0
    ref_exists = valid > 0 and (not strict_manifest or untraceable == 0)
    content_verified = ref_exists and content_ok_refs > 0 and wrong_content_refs == 0

    return {
        "has_reference": has_ref,
        "reference_exists": ref_exists,
        "content_verified": content_verified,
        "has_evidence": content_verified if content_audit_active else ref_exists,
        "strict_manifest_verified": strict_manifest,
        "content_audit_active": content_audit_active,
        "valid_refs": valid,
        "content_verified_refs": content_ok_refs,
        "wrong_content_refs": wrong_content_refs,
        "header_cell_misuse": header_misuse,
        "content_mismatch_reasons": mismatch_reasons,
        "untraceable_refs": untraceable,
        "unstructured_prose": unstructured_prose,
        "invalid_handles": invalid_handles,
        "invalid_sheets": invalid_sheets,
        "invalid_pairs": invalid_pairs,
        "provenance_mode": (
            "content_and_manifest_verified" if content_audit_active
            else ("manifest_verified" if strict_manifest else "format_only_no_gt_manifest")
        ),
    }


def collect_item_evidence(item: Dict[str, Any]) -> List[Any]:
    ev: List[Any] = []
    for k in ("evidence", "source_evidence", "provenance_refs"):
        v = item.get(k)
        if isinstance(v, list):
            for x in v:
                if isinstance(x, dict) or (isinstance(x, str) and _looks_like_structured_ref_string(x)):
                    ev.append(x)
        elif isinstance(v, dict):
            ev.append(v)
    if not ev:
        for k in ("source_handles", "evidence_handles", "source_handles_202", "handles"):
            v = item.get(k)
            if isinstance(v, list):
                for h in v:
                    if str(h).strip():
                        ev.append({"handle": str(h).strip()})
        for hk in ("source_handle", "handle", "sheet_202_handle"):
            if item.get(hk):
                ev.append({"handle": str(item[hk]).strip()})
                break
    return ev


# =============================================================================
# 4. MAIN INDEPENDENT EVALUATOR
# =============================================================================

DEFAULT_CONFIG: Dict[str, Any] = {
    "space_match_min_iou": 0.10,
    "space_match_max_centroid_dist_mm": 1800.0,
    "space_good_iou_threshold": 0.70,
    "space_merge_cover_threshold": 0.35,
    "space_split_cover_threshold": 0.30,
    "space_overlap_threshold": 0.15,
    "space_duplicate_iou_threshold": 0.75,
    "opening_match_max_dist_mm": 600.0,
    "opening_duplicate_dist_mm": 150.0,
    "elevation_tolerance_mm": 5.0,
    "area_rel_error_warn_pct": 5.0,
    "element_25d_match_min_iou": 0.15,
    "element_25d_match_max_dist_mm": 2000.0,
}


def evaluate(
    gt: Dict[str, Any],
    pred: Dict[str, Any],
    config: Optional[Dict[str, Any]] = None,
    file_hashes: Optional[Dict[str, str]] = None,
) -> Dict[str, Any]:
    # P0.3 Immutability Guard: snapshot GT SHA-256 before scoring and operate strictly read-only!
    gt_sha256_before = sha256_obj(gt)
    gt_ro = copy.deepcopy(gt)

    cfg = copy.deepcopy(DEFAULT_CONFIG)
    if config:
        cfg.update(config)

    known_handles = set(gt_ro.get("known_source_handles") or []) or None
    known_sheets = set(gt_ro.get("known_sheet_ids") or []) or None
    raw_pairs = gt_ro.get("known_sheet_handle_pairs") or []
    known_pairs = set()
    for p in raw_pairs:
        if isinstance(p, (list, tuple)) and len(p) >= 2:
            known_pairs.add((str(p[0]).strip(), str(p[1]).strip()))
        elif isinstance(p, str) and ":" in p:
            sh_p, h_p = p.split(":", 1)
            if sh_p.strip() and h_p.strip():
                known_pairs.add((sh_p.strip(), h_p.strip()))
    known_pairs = known_pairs or None
    known_entity_records: Optional[Dict[str, Dict[str, Any]]] = None
    if isinstance(gt_ro.get("known_entity_records"), dict) and gt_ro["known_entity_records"]:
        known_entity_records = {
            str(k).strip().upper(): v
            for k, v in gt_ro["known_entity_records"].items()
            if isinstance(v, dict)
        }
    dossier_used = bool(pred.get("dossier_used", cfg.get("dossier_used", False)))

    invariant_violations: List[str] = []
    evidence_stats = {
        "evaluated_claims": 0,
        "claims_with_reference": 0,
        "claims_with_existing_reference": 0,
        "claims_with_content_verified_evidence": 0,
        "claims_with_valid_evidence": 0,
        "valid_refs_total": 0,
        "content_verified_refs_total": 0,
        "wrong_content_evidence": 0,
        "header_cell_misuse": 0,
        "downgraded_claims": [],
        "content_mismatch_details": [],
        "untraceable_refs_total": 0,
        "unstructured_prose_evidence": 0,
        "invalid_source_handles": 0,
        "invalid_sheet_ids": 0,
        "invalid_sheet_handle_pairs": 0,
        "missing_evidence_ids": [],
        "manifest_verified_against_gt": bool(known_handles or known_sheets or known_pairs),
        "content_verified_against_gt": bool(known_entity_records),
    }
    inference_stats = {
        "total_scorable_slots": 0,
        "answered_slots": 0,
        "correct_evidenced_slots": 0,
        "ungrounded_correct_guesses": 0,
        "wrong_inferences": 0,
        "abstentions": 0,
        "not_applicable_slots": 0,
        "excluded_from_denominator": 0,
        "wrong_inference_details": [],
        "ungrounded_guess_details": [],
    }

    def record_evidence(
        claim_id: str,
        item: Dict[str, Any],
        claim_context: Optional[Dict[str, Any]] = None,
    ) -> bool:
        evidence_stats["evaluated_claims"] += 1
        ev = collect_item_evidence(item)
        res = audit_evidence_list(
            ev,
            known_handles,
            known_sheets,
            known_pairs,
            known_entity_records=known_entity_records,
            claim_context=claim_context,
        )
        evidence_stats["valid_refs_total"] += res["valid_refs"]
        evidence_stats["content_verified_refs_total"] += res.get("content_verified_refs", 0)
        evidence_stats["wrong_content_evidence"] += res.get("wrong_content_refs", 0)
        evidence_stats["header_cell_misuse"] += res.get("header_cell_misuse", 0)
        evidence_stats["untraceable_refs_total"] += res["untraceable_refs"]
        evidence_stats["unstructured_prose_evidence"] += res.get("unstructured_prose", 0)
        evidence_stats["invalid_source_handles"] += res.get("invalid_handles", 0)
        evidence_stats["invalid_sheet_ids"] += res.get("invalid_sheets", 0)
        evidence_stats["invalid_sheet_handle_pairs"] += res.get("invalid_pairs", 0)
        if res.get("has_reference"):
            evidence_stats["claims_with_reference"] += 1
        if res.get("reference_exists"):
            evidence_stats["claims_with_existing_reference"] += 1
        if res.get("content_verified"):
            evidence_stats["claims_with_content_verified_evidence"] += 1
        if res.get("content_mismatch_reasons"):
            for mr in res["content_mismatch_reasons"]:
                evidence_stats["content_mismatch_details"].append(f"{claim_id}: {mr}")
            # P0.2 Downgrade Rule: claims marked dossier_verified/verified whose evidence failed content check!
            st_raw = str(
                item.get("verification_status") or item.get("mark_status") or item.get("status") or ""
            ).strip().lower()
            if not res.get("content_verified") and st_raw in ("dossier_verified", "verified", "matched", "architect_confirmed"):
                evidence_stats["downgraded_claims"].append({
                    "claim_id": claim_id,
                    "original_status": st_raw,
                    "downgraded_to": "unverified_content_mismatch",
                    "reasons": res["content_mismatch_reasons"],
                })
        if res["has_evidence"]:
            evidence_stats["claims_with_valid_evidence"] += 1
        else:
            evidence_stats["missing_evidence_ids"].append(claim_id)
        return res["has_evidence"]

    # Unwrap raw AutoCAD MCP `{"report": {...}}` envelope transparently (generic schema handling)
    pred_body = pred.get("report") if (isinstance(pred.get("report"), dict) and "spaces" not in pred) else pred

    # -------------------------------------------------------------------------
    # A. SPACES / ROOMS EVALUATION (1-to-1 optimal polygon + centroid matching)
    # -------------------------------------------------------------------------
    gt_spaces: List[Dict[str, Any]] = list(gt_ro.get("spaces") or [])
    pred_spaces_raw: List[Dict[str, Any]] = list(pred_body.get("spaces") or [])

    # 1. Detect duplicate & overlapping predictions BEFORE matching
    pred_polys = [extract_poly_with_holes(p) for p in pred_spaces_raw]
    pred_cents = [extract_centroid(p) for p in pred_spaces_raw]
    gt_polys = [extract_poly_with_holes(g) for g in gt_spaces]
    gt_cents = [extract_centroid(g) for g in gt_spaces]

    # Self-intersection audit on predicted polygons
    pred_self_intersections = 0
    for pp in pred_polys:
        if pp is not None:
            pred_self_intersections += detect_ring_self_intersections(pp[0])

    duplicate_pred_space_indices: set = set()
    overlapping_pred_space_pairs: List[Tuple[int, int, float]] = []
    for i in range(len(pred_spaces_raw)):
        for j in range(i + 1, len(pred_spaces_raw)):
            pi, pj = pred_polys[i], pred_polys[j]
            dup = False
            if pi is not None and pj is not None:
                bm = exact_boolean_metrics_mm2([pi], [pj])
                if not bm["invariants_ok"]:
                    invariant_violations.append(f"pred_space_overlap[{i},{j}]")
                if bm["iou"] >= cfg["space_duplicate_iou_threshold"]:
                    dup = True
                elif bm["iou"] >= cfg["space_overlap_threshold"]:
                    overlapping_pred_space_pairs.append((i, j, round(bm["iou"], 4)))
            elif pred_cents[i] and pred_cents[j]:
                d = math.hypot(pred_cents[i][0] - pred_cents[j][0], pred_cents[i][1] - pred_cents[j][1])
                if d <= 200.0:
                    dup = True
            if dup:
                duplicate_pred_space_indices.add(j)

    # 2. Pairwise GT x Pred exact polygon metrics
    n_gt_sp = len(gt_spaces)
    n_pr_sp = len(pred_spaces_raw)
    sp_iou_mat = [[0.0] * n_pr_sp for _ in range(n_gt_sp)]
    sp_cover_gt_mat = [[0.0] * n_pr_sp for _ in range(n_gt_sp)]  # intersection / gt_area
    sp_cover_pr_mat = [[0.0] * n_pr_sp for _ in range(n_gt_sp)]  # intersection / pred_area
    sp_score_mat = [[0.0] * n_pr_sp for _ in range(n_gt_sp)]

    for gi in range(n_gt_sp):
        for pi in range(n_pr_sp):
            if pi in duplicate_pred_space_indices:
                continue
            gp, pp = gt_polys[gi], pred_polys[pi]
            if gp is not None and pp is not None:
                bm = exact_boolean_metrics_mm2([gp], [pp])
                if not bm["invariants_ok"]:
                    invariant_violations.append(f"space_gt{gi}_pred{pi}")
                iou = bm["iou"]
                sp_iou_mat[gi][pi] = iou
                sp_cover_gt_mat[gi][pi] = (bm["intersection_mm2"] / bm["area_a_mm2"]) if bm["area_a_mm2"] > 1e-6 else 0.0
                sp_cover_pr_mat[gi][pi] = (bm["intersection_mm2"] / bm["area_b_mm2"]) if bm["area_b_mm2"] > 1e-6 else 0.0
                if iou >= cfg["space_match_min_iou"]:
                    sp_score_mat[gi][pi] = iou + 0.01
            elif gt_cents[gi] is not None and pred_cents[pi] is not None:
                d = math.hypot(gt_cents[gi][0] - pred_cents[pi][0], gt_cents[gi][1] - pred_cents[pi][1])
                if d <= cfg["space_match_max_centroid_dist_mm"]:
                    # Proximity score without polygon -> IoU stays 0.0 / N/A
                    sp_score_mat[gi][pi] = max(0.01, 1.0 - d / cfg["space_match_max_centroid_dist_mm"])
            else:
                # Fallback ONLY if exact persistent_id / source_handle matches (never ephemeral SP-xx!)
                gt_pid = gt_spaces[gi].get("persistent_id")
                pr_pid = pred_spaces_raw[pi].get("persistent_id")
                if gt_pid and pr_pid and gt_pid == pr_pid:
                    sp_score_mat[gi][pi] = 0.5

    # 3. Detect false merges (1 prediction covers >=2 GT spaces) & false splits (>=2 non-overlapping predictions partition 1 GT space)
    # P0.6: Distinguish true wall-crossing false merges from deliberate unification of unwalled continuous_circulation zones!
    false_merges: List[Dict[str, Any]] = []
    continuous_circulation_unified: List[Dict[str, Any]] = []
    merged_pred_indices: set = set()
    for pi in range(n_pr_sp):
        if pi in duplicate_pred_space_indices:
            continue
        covered_gts = [
            gi for gi in range(n_gt_sp)
            if sp_cover_gt_mat[gi][pi] >= cfg["space_merge_cover_threshold"]
        ]
        if len(covered_gts) >= 2:
            merged_pred_indices.add(pi)
            g_kinds = [
                (_sem.classify_space_boundary_kind(gt_spaces[gi]) if _sem else str(gt_spaces[gi].get("space_boundary_kind") or "physical_room"))
                for gi in covered_gts
            ]
            g_cgroups = {str(gt_spaces[gi].get("continuous_group_id") or "").strip() for gi in covered_gts}
            all_cont_circ = (
                all(k == "continuous_circulation" for k in g_kinds)
                or (len(g_cgroups) == 1 and "" not in g_cgroups)
            )
            rec = {
                "pred_index": pi,
                "pred_id": pred_spaces_raw[pi].get("id") or pred_spaces_raw[pi].get("space_id"),
                "merged_gt_ids": [gt_spaces[gi].get("gt_id") or gt_spaces[gi].get("id") for gi in covered_gts],
                "gt_space_boundary_kinds": g_kinds,
            }
            if all_cont_circ:
                continuous_circulation_unified.append(rec)
            else:
                false_merges.append(rec)

    # P0.5 Multi-Threshold IoU exact 1-to-1 evaluation (IoU@0.50, 0.75, 0.85, 0.90 + mean F1@[0.50:0.90])
    multi_iou_thresholds = (0.50, 0.75, 0.85, 0.90)
    multi_threshold_iou: Dict[str, Any] = {}
    mt_f1_vals: List[float] = []
    for thr in multi_iou_thresholds:
        thr_mat = [[0.0] * n_pr_sp for _ in range(n_gt_sp)]
        for gi in range(n_gt_sp):
            for pi in range(n_pr_sp):
                if pi in duplicate_pred_space_indices:
                    continue
                if sp_iou_mat[gi][pi] >= thr:
                    thr_mat[gi][pi] = sp_iou_mat[gi][pi]
        thr_matches = optimal_assignment(thr_mat)
        t_tp = len(thr_matches)
        t_fp = n_pr_sp - t_tp
        t_fn = n_gt_sp - t_tp
        t_prf = prf1(t_tp, t_fp, t_fn)
        key = f"iou_{int(round(thr * 100)):02d}"
        multi_threshold_iou[key] = {"threshold": thr, **t_prf}
        if t_prf["f1"]["value"] is not None:
            mt_f1_vals.append(float(t_prf["f1"]["value"]))
    multi_threshold_iou["mean_f1_050_090"] = (
        round(sum(mt_f1_vals) / len(mt_f1_vals), 6) if mt_f1_vals else None
    )

    false_splits: List[Dict[str, Any]] = []
    split_gt_indices: set = set()
    for gi in range(n_gt_sp):
        pieces = [
            pi for pi in range(n_pr_sp)
            if pi not in duplicate_pred_space_indices
            and pi not in merged_pred_indices
            and sp_cover_pr_mat[gi][pi] >= 0.60
            and sp_cover_gt_mat[gi][pi] >= cfg["space_split_cover_threshold"]
        ]
        if len(pieces) >= 2:
            split_gt_indices.add(gi)
            false_splits.append({
                "gt_id": gt_spaces[gi].get("gt_id") or gt_spaces[gi].get("id"),
                "split_pred_indices": pieces,
                "split_pred_ids": [pred_spaces_raw[pi].get("id") or pred_spaces_raw[pi].get("space_id") for pi in pieces],
            })

    # 4. Optimal 1-to-1 assignment for spaces
    sp_matches = optimal_assignment(sp_score_mat)
    matched_gt_sp = {gi for gi, _ in sp_matches}
    matched_pr_sp = {pi for _, pi in sp_matches}

    # Count TP/FP/FN strictly (duplicates and unmatched predictions are FP; unmatched GT are FN)
    sp_tp = len(sp_matches)
    sp_fp = n_pr_sp - len(matched_pr_sp)
    sp_fn = n_gt_sp - len(matched_gt_sp)

    ious: List[float] = []
    area_abs_errs: List[float] = []
    area_rel_errs: List[float] = []
    perim_abs_errs: List[float] = []
    perim_rel_errs: List[float] = []

    fn_correct = fn_den = 0
    name_correct = name_den = 0
    code_correct = code_den = 0
    right_bnd_wrong_fn = 0
    right_fn_wrong_code = 0
    right_name_wrong_bnd = 0

    space_match_details: List[Dict[str, Any]] = []
    for gi, pi in sp_matches:
        g = gt_spaces[gi]
        p = pred_spaces_raw[pi]
        gid = str(g.get("gt_id") or g.get("id") or f"GT-S{gi+1}")
        pid = str(p.get("id") or p.get("space_id") or f"PR-S{pi+1}")
        has_ev = record_evidence(f"space:{pid}", p)

        gp, pp = gt_polys[gi], pred_polys[pi]
        iou_val: Optional[float] = None
        bnd_good = False
        if gp is not None and pp is not None:
            iou_val = sp_iou_mat[gi][pi]
            ious.append(iou_val)
            bnd_good = iou_val >= cfg["space_good_iou_threshold"]

        # Area & perimeter errors (from exact polygon or declared numeric)
        gt_area = g.get("area_m2")
        if gt_area is None and gp is not None:
            gt_area = exact_boolean_metrics_mm2([gp], [])["area_a_mm2"] / 1_000_000.0
        pr_area = p.get("area_m2")
        if pr_area is None and pp is not None:
            pr_area = exact_boolean_metrics_mm2([pp], [])["area_a_mm2"] / 1_000_000.0
        area_err = None
        area_rel = None
        if gt_area is not None and pr_area is not None:
            area_err = abs(float(pr_area) - float(gt_area))
            area_abs_errs.append(area_err)
            if abs(float(gt_area)) > 1e-6:
                area_rel = (area_err / abs(float(gt_area))) * 100.0
                area_rel_errs.append(area_rel)

        gt_perim = g.get("perimeter_mm")
        if gt_perim is None and gp is not None:
            gt_perim = ring_perimeter_mm(gp[0])
        pr_perim = p.get("perimeter_mm")
        if pr_perim is None and pp is not None:
            pr_perim = ring_perimeter_mm(pp[0])
        if gt_perim is not None and pr_perim is not None:
            pe = abs(float(pr_perim) - float(gt_perim))
            perim_abs_errs.append(pe)
            if abs(float(gt_perim)) > 1e-6:
                perim_rel_errs.append((pe / abs(float(gt_perim))) * 100.0)

        # Function evaluation (P0.3 Clean Circulation Taxonomy + declared acceptable_function_codes)
        gt_fn = normalize_function_code(g.get("function_code") or g.get("function"))
        acceptable_fns = set()
        if gt_fn is not None:
            acceptable_fns.add(gt_fn)
        for af in (g.get("acceptable_function_codes") or []):
            af_n = normalize_function_code(af)
            if af_n is not None:
                acceptable_fns.add(af_n)
        # Structural stair-core compatibility: if a stair_hall contains a stair flight/core,
        # predicting 'staircase' on that stair circulation zone is compatible (never confuses living_hall!).
        sub_zones = g.get("sub_zones") or {}
        if gt_fn == "stair_hall" and (
            g.get("has_stair_core") is True
            or any("stair_flight" in str(k).lower() for k in sub_zones.keys())
        ):
            acceptable_fns.add("staircase")

        pr_fn_raw = (
            p.get("function_code")
            or p.get("inferred_function")
            or p.get("proposed_function_code")
            or p.get("proposed_function")
            or p.get("function")
        )
        pr_fn_st = p.get("function_status") or p.get("verification_status") or p.get("verification_state")
        fn_outcome = "not_applicable"
        if gt_fn is not None:
            fn_den += 1
            inference_stats["total_scorable_slots"] += 1
            if is_unknown_value(pr_fn_raw, pr_fn_st):
                fn_outcome = "abstention"
                inference_stats["abstentions"] += 1
            else:
                inference_stats["answered_slots"] += 1
                pr_fn = normalize_function_code(pr_fn_raw)
                if pr_fn in acceptable_fns:
                    fn_correct += 1
                    fn_outcome = "correct" if pr_fn == gt_fn else "correct_compatible_subzone"
                    if has_ev:
                        inference_stats["correct_evidenced_slots"] += 1
                    else:
                        inference_stats["ungrounded_correct_guesses"] += 1
                        inference_stats["ungrounded_guess_details"].append(f"space_fn:{gid}->{pid}")
                else:
                    fn_outcome = "wrong"
                    inference_stats["wrong_inferences"] += 1
                    inference_stats["wrong_inference_details"].append(
                        f"space_fn:{gid} expected={gt_fn} got={pr_fn}"
                    )
                    if bnd_good:
                        right_bnd_wrong_fn += 1

        # Exact room name evaluation (SEPARATE from function)
        gt_name = g.get("official_name") or g.get("exact_name")
        name_outcome = "not_applicable"
        if gt_name and not is_unknown_value(gt_name):
            name_den += 1
            pr_name = p.get("official_name") or p.get("exact_name") or p.get("existing_name")
            if is_unknown_value(pr_name):
                name_outcome = "abstention"
            elif strip_accents_upper(str(pr_name)) == strip_accents_upper(str(gt_name)):
                name_correct += 1
                name_outcome = "correct"
                if iou_val is not None and not bnd_good:
                    right_name_wrong_bnd += 1
            else:
                name_outcome = "wrong"

        # Exact room code evaluation (SEPARATE from function — catches EV-02 WC02/WC03 swap!)
        gt_code = normalize_room_code(g.get("room_code"))
        code_outcome = "not_applicable"
        if gt_code is not None:
            code_den += 1
            inference_stats["total_scorable_slots"] += 1
            pr_code_raw = p.get("room_code")
            pr_code_st = p.get("room_code_status")
            if is_unknown_value(pr_code_raw, pr_code_st):
                code_outcome = "abstention"
                inference_stats["abstentions"] += 1
            else:
                inference_stats["answered_slots"] += 1
                pr_code = normalize_room_code(pr_code_raw)
                if pr_code == gt_code:
                    code_correct += 1
                    code_outcome = "correct"
                    if has_ev:
                        inference_stats["correct_evidenced_slots"] += 1
                    else:
                        inference_stats["ungrounded_correct_guesses"] += 1
                        inference_stats["ungrounded_guess_details"].append(f"room_code:{gid}->{pid}")
                else:
                    code_outcome = "wrong"
                    inference_stats["wrong_inferences"] += 1
                    inference_stats["wrong_inference_details"].append(
                        f"room_code:{gid} expected={gt_code} got={pr_code}"
                    )
                    if fn_outcome == "correct":
                        right_fn_wrong_code += 1

        space_match_details.append({
            "gt_id": gid,
            "pred_id": pid,
            "iou": round(iou_val, 6) if iou_val is not None else None,
            "area_abs_err_m2": round(area_err, 6) if area_err is not None else None,
            "area_rel_err_pct": round(area_rel, 4) if area_rel is not None else None,
            "function_outcome": fn_outcome,
            "exact_name_outcome": name_outcome,
            "exact_code_outcome": code_outcome,
            "has_valid_evidence": has_ev,
        })

    # Unmatched GT spaces also count toward missed semantics denominators
    for gi in range(n_gt_sp):
        if gi in matched_gt_sp:
            continue
        g = gt_spaces[gi]
        if normalize_function_code(g.get("function_code") or g.get("function")) is not None:
            fn_den += 1
            inference_stats["total_scorable_slots"] += 1
            inference_stats["abstentions"] += 1
        if g.get("official_name") or g.get("exact_name"):
            name_den += 1
        if normalize_room_code(g.get("room_code")) is not None:
            code_den += 1
            inference_stats["total_scorable_slots"] += 1
            inference_stats["abstentions"] += 1

    # Build geometric ID equivalence map (pred_id -> matched gt_id) for 100% ID-invariant downstream matching (P0.3)
    entity_id_map: Dict[str, str] = {}
    gt_space_by_id: Dict[str, Dict[str, Any]] = {}
    pred_space_by_id: Dict[str, Dict[str, Any]] = {}
    for g in gt_spaces:
        for k in ("gt_id", "id", "space_id"):
            if g.get(k):
                gt_space_by_id[str(g[k]).strip()] = g
    for p in pred_spaces_raw:
        for k in ("id", "space_id"):
            if p.get(k):
                pred_space_by_id[str(p[k]).strip()] = p
    for gi, pi in sp_matches:
        gid_m = str(gt_spaces[gi].get("gt_id") or gt_spaces[gi].get("id") or gt_spaces[gi].get("space_id") or f"GT-S{gi+1}").strip()
        for pk in ("id", "space_id", "persistent_id"):
            pv = pred_spaces_raw[pi].get(pk)
            if pv:
                entity_id_map[str(pv).strip()] = gid_m
        for gk in ("gt_id", "id", "space_id", "persistent_id"):
            gv = gt_spaces[gi].get(gk)
            if gv:
                entity_id_map[str(gv).strip()] = gid_m

    # -------------------------------------------------------------------------
    # B. OPENINGS / DOORS EVALUATION (Per-position 1-to-1 matching & exact mark!)
    # -------------------------------------------------------------------------
    gt_openings: List[Dict[str, Any]] = list(gt_ro.get("openings") or [])
    pred_openings: List[Dict[str, Any]] = list(pred_body.get("openings") or pred_body.get("openings_and_doors") or [])

    def _op_handle(obj: Dict[str, Any]) -> str:
        return str(obj.get("source_handle") or obj.get("handle") or obj.get("sheet_202_handle") or "").strip()

    def _op_width_dim(obj: Dict[str, Any], dk: str) -> Optional[float]:
        v = obj.get(dk)
        if v is None and dk == "rough_opening_width_mm":
            v = obj.get("opening_width_mm") or obj.get("width_mm")
        if v is None:
            dm = obj.get("door_metrics") or obj.get("metrics") or {}
            if isinstance(dm, dict):
                v = dm.get(dk)
                if v is None and dk == "rough_opening_width_mm":
                    v = dm.get("opening_width_mm") or dm.get("width_mm")
        return float(v) if v is not None else None

    # Duplicate opening predictions detection (EV-09)
    dup_pred_op_indices: set = set()
    for i in range(len(pred_openings)):
        for j in range(i + 1, len(pred_openings)):
            hi = _op_handle(pred_openings[i])
            hj = _op_handle(pred_openings[j])
            if hi and hj and hi == hj:
                dup_pred_op_indices.add(j)
                continue
            ci, cj = extract_centroid(pred_openings[i]), extract_centroid(pred_openings[j])
            if ci and cj and math.hypot(ci[0] - cj[0], ci[1] - cj[1]) <= cfg["opening_duplicate_dist_mm"]:
                dup_pred_op_indices.add(j)

    n_gt_op = len(gt_openings)
    n_pr_op = len(pred_openings)
    op_score_mat = [[0.0] * n_pr_op for _ in range(n_gt_op)]
    for gi in range(n_gt_op):
        g = gt_openings[gi]
        gh = _op_handle(g).upper()
        gc = extract_centroid(g)
        for pi in range(n_pr_op):
            if pi in dup_pred_op_indices:
                continue
            p = pred_openings[pi]
            ph = _op_handle(p).upper()
            pc = extract_centroid(p)
            if gh and ph and gh == ph:
                op_score_mat[gi][pi] = 2.0
            elif gc and pc:
                d = math.hypot(gc[0] - pc[0], gc[1] - pc[1])
                if d <= cfg["opening_match_max_dist_mm"]:
                    op_score_mat[gi][pi] = max(0.05, 1.0 - d / cfg["opening_match_max_dist_mm"])
            elif g.get("persistent_id") and p.get("persistent_id") and g["persistent_id"] == p["persistent_id"]:
                op_score_mat[gi][pi] = 1.5

    op_matches = optimal_assignment(op_score_mat)
    matched_gt_op = {gi for gi, _ in op_matches}
    matched_pr_op = {pi for _, pi in op_matches}
    op_tp = len(op_matches)
    op_fp = n_pr_op - len(matched_pr_op)
    op_fn = n_gt_op - len(matched_gt_op)

    for gi, pi in op_matches:
        gid_o = str(gt_openings[gi].get("gt_id") or gt_openings[gi].get("id") or f"GT-OP{gi+1}").strip()
        for pk in ("opening_id", "id", "persistent_id", "source_handle", "handle"):
            pv = pred_openings[pi].get(pk)
            if pv:
                entity_id_map[str(pv).strip()] = gid_o
        for gk in ("gt_id", "id", "persistent_id", "source_handle", "handle"):
            gv = gt_openings[gi].get(gk)
            if gv:
                entity_id_map[str(gv).strip()] = gid_o

    op_cls_correct = op_cls_den = 0
    right_op_wrong_type = 0
    mark_correct = mark_den = 0
    mark_na_count = 0
    dim_errors: Dict[str, List[float]] = {
        "rough_opening_width_mm": [],
        "clear_width_mm": [],
        "leaf_width_mm": [],
        "frame_depth_mm": [],
        "host_wall_thickness_mm": [],
    }
    opening_match_details: List[Dict[str, Any]] = []

    # Per-scope opening trackers (P1: exterior_openings / interior_doors / sanitary_shower_partitions)
    scope_buckets: Dict[str, Dict[str, Any]] = {}
    def _scope_of(obj: Dict[str, Any]) -> Optional[str]:
        sc = str(obj.get("opening_scope") or obj.get("scope") or obj.get("opening_group") or "").strip().lower()
        if sc == "exterior":
            return "exterior_openings"
        if sc == "interior":
            return "interior_doors"
        if sc in ("sanitary", "shower"):
            return "sanitary_shower_partitions"
        return sc or None

    for gi, pi in op_matches:
        g = gt_openings[gi]
        p = pred_openings[pi]
        gid = str(g.get("gt_id") or g.get("id") or f"GT-OP{gi+1}")
        pid = str(p.get("opening_id") or p.get("id") or f"PR-OP{pi+1}")

        # Exact mark by matched position (EV-01 & EV-13!)
        gt_raw_m, gt_norm_m, norm_rule = normalize_door_mark(g.get("official_mark") or g.get("project_mark"))
        pr_raw_m, pr_norm_m, _ = normalize_door_mark(
            p.get("project_mark") or p.get("mark") or p.get("type_code") or p.get("door_mark")
        )
        pr_m_st = p.get("mark_status")
        mark_requires_dossier = bool(g.get("mark_requires_dossier", False))

        # P0.2 Pass concrete claim_context so content verification checks actual entity text/row/dims!
        pr_w = _op_width_dim(p, "rough_opening_width_mm")
        pr_h = p.get("height_mm")
        if pr_h is None and isinstance(p.get("door_metrics"), dict):
            pr_h = p["door_metrics"].get("height_mm") or p["door_metrics"].get("opening_height_mm")
        op_claim_ctx = {
            "claim_kind": "door_mark" if pr_norm_m else "opening",
            "claimed_mark": pr_norm_m,
            "claimed_width_mm": pr_w,
            "claimed_height_mm": pr_h,
            "is_conflict_claim": (
                str(pr_m_st or "").strip().lower() == "conflict"
                or str(p.get("verification_status") or "").strip().lower() == "conflict"
            ),
        }
        has_ev = record_evidence(f"opening:{pid}", p, claim_context=op_claim_ctx)

        # Classification (generic schema aliases: opening_type / opening_kind / opening_role / role / kind / type)
        gt_ot = normalize_opening_type(g.get("opening_type") or g.get("opening_kind") or g.get("opening_role") or g.get("role"))
        pr_ot_raw = (
            p.get("opening_role") if str(p.get("opening_role") or "").lower() == "sanitary_shower_partition" else None
        ) or p.get("opening_type") or p.get("opening_kind") or p.get("role") or p.get("kind") or p.get("type")
        pr_ot = normalize_opening_type(pr_ot_raw)
        cls_ok = False
        if gt_ot is not None:
            op_cls_den += 1
            if pr_ot == gt_ot:
                op_cls_correct += 1
                cls_ok = True
            elif pr_ot is not None:
                right_op_wrong_type += 1

        mark_outcome = "not_applicable"
        if gt_norm_m is None:
            # Genuinely untagged in dossier -> abstaining is correct, inventing is wrong
            mark_na_count += 1
            inference_stats["not_applicable_slots"] += 1
            if pr_norm_m is not None and not is_unknown_value(pr_raw_m, pr_m_st):
                mark_outcome = "wrong_hallucinated_on_untagged"
                inference_stats["wrong_inferences"] += 1
                inference_stats["wrong_inference_details"].append(
                    f"door_mark:{gid} expected=UNTAGGED got={pr_norm_m}"
                )
        else:
            mark_den += 1
            inference_stats["total_scorable_slots"] += 1
            if pr_norm_m is None or is_unknown_value(pr_raw_m, pr_m_st):
                mark_outcome = "abstention"
                inference_stats["abstentions"] += 1
            else:
                inference_stats["answered_slots"] += 1
                if pr_norm_m == gt_norm_m:
                    if mark_requires_dossier and not dossier_used:
                        mark_outcome = "wrong_unverified_guess"
                        inference_stats["ungrounded_correct_guesses"] += 1
                        inference_stats["wrong_inferences"] += 1
                        inference_stats["wrong_inference_details"].append(
                            f"door_mark:{gid} unverified_guess_without_dossier={pr_norm_m}"
                        )
                    else:
                        mark_correct += 1
                        mark_outcome = "correct"
                        if has_ev:
                            inference_stats["correct_evidenced_slots"] += 1
                        else:
                            inference_stats["ungrounded_correct_guesses"] += 1
                            inference_stats["ungrounded_guess_details"].append(f"door_mark:{gid}->{pid}")
                else:
                    mark_outcome = "wrong"
                    inference_stats["wrong_inferences"] += 1
                    inference_stats["wrong_inference_details"].append(
                        f"door_mark:{gid} expected={gt_norm_m} got={pr_norm_m}"
                    )

        # Dimension errors
        w_err_val = None
        for dk in list(dim_errors.keys()):
            gv = _op_width_dim(g, dk)
            pv = _op_width_dim(p, dk)
            if gv is not None and pv is not None:
                d_err = abs(float(pv) - float(gv))
                dim_errors[dk].append(d_err)
                if dk == "rough_opening_width_mm":
                    w_err_val = d_err

        # Per-scope accounting (if GT specifies opening_scope)
        g_sc = _scope_of(g)
        if g_sc:
            sb = scope_buckets.setdefault(g_sc, {"tp": 0, "fp": 0, "fn": 0, "cls_ok": 0, "cls_den": 0, "mk_ok": 0, "mk_den": 0, "w_errs": []})
            sb["tp"] += 1
            if gt_ot is not None:
                sb["cls_den"] += 1
                if cls_ok:
                    sb["cls_ok"] += 1
            if gt_norm_m is not None:
                sb["mk_den"] += 1
                if mark_outcome == "correct":
                    sb["mk_ok"] += 1
            if w_err_val is not None:
                sb["w_errs"].append(w_err_val)

        opening_match_details.append({
            "gt_id": gid,
            "pred_id": pid,
            "opening_scope": g_sc,
            "gt_mark_raw": gt_raw_m,
            "gt_mark_norm": gt_norm_m,
            "pred_mark_raw": pr_raw_m,
            "pred_mark_norm": pr_norm_m,
            "normalization_rule": norm_rule,
            "mark_outcome": mark_outcome,
            "opening_type_match": (pr_ot == gt_ot) if gt_ot is not None else None,
            "has_valid_evidence": has_ev,
        })

    # Unmatched GT openings count in denominator for marks, classification & scope FN
    for gi in range(n_gt_op):
        if gi in matched_gt_op:
            continue
        g = gt_openings[gi]
        g_sc = _scope_of(g)
        if g_sc:
            sb = scope_buckets.setdefault(g_sc, {"tp": 0, "fp": 0, "fn": 0, "cls_ok": 0, "cls_den": 0, "mk_ok": 0, "mk_den": 0, "w_errs": []})
            sb["fn"] += 1
            if normalize_opening_type(g.get("opening_type") or g.get("role")) is not None:
                sb["cls_den"] += 1
            _, gn_m, _ = normalize_door_mark(g.get("official_mark") or g.get("project_mark"))
            if gn_m is not None:
                sb["mk_den"] += 1
        if normalize_opening_type(g.get("opening_type") or g.get("role")) is not None:
            op_cls_den += 1
        _, gt_norm_m, _ = normalize_door_mark(g.get("official_mark") or g.get("project_mark"))
        if gt_norm_m is not None:
            mark_den += 1
            inference_stats["total_scorable_slots"] += 1
            inference_stats["abstentions"] += 1

    # Unmatched predicted openings count toward scope FP when scope is declared
    for pi in range(n_pr_op):
        if pi in matched_pr_op:
            continue
        p_sc = _scope_of(pred_openings[pi])
        if p_sc and p_sc in scope_buckets:
            scope_buckets[p_sc]["fp"] += 1

    # -------------------------------------------------------------------------
    # C. 2.5D LAYERED ELEMENTS MATCHING FIRST (Z-AWARE so stacked identical-XY slabs never swap!)
    # -------------------------------------------------------------------------
    gt_elevs: List[Dict[str, Any]] = list(gt_ro.get("elevations") or [])
    raw_pred_elevs = pred_body.get("elevations") or pred_body.get("elevations_and_levels") or []
    pred_elevs: List[Dict[str, Any]] = []
    if isinstance(raw_pred_elevs, list):
        pred_elevs = [x for x in raw_pred_elevs if isinstance(x, dict)]
    elif isinstance(raw_pred_elevs, dict):
        for v in raw_pred_elevs.values():
            if isinstance(v, list):
                pred_elevs.extend([x for x in v if isinstance(x, dict)])

    def _norm_dkind(raw: Any) -> str:
        s = str(raw or "finished_floor_ffl").strip().lower()
        if s in ("finished_floor_level", "finished_floor_ffl", "ffl"):
            return "finished_floor_ffl"
        return s

    def _elev_val_mm(obj: Optional[Dict[str, Any]]) -> Optional[float]:
        if not isinstance(obj, dict):
            return None
        for k in ("value_mm", "elevation_mm", "ffl_mm", "level_mm", "floor_level_mm"):
            if obj.get(k) is not None:
                try:
                    return float(obj[k])
                except Exception:
                    pass
        return None

    gt_elev_by_tid: Dict[str, List[float]] = {}
    for ge in gt_elevs:
        tid_e = str(ge.get("target_id") or ge.get("element_id") or "").strip()
        zv = _elev_val_mm(ge)
        if tid_e and zv is not None:
            gt_elev_by_tid.setdefault(tid_e, []).append(zv)
    pr_elev_by_tid: Dict[str, List[float]] = {}
    for pe in pred_elevs:
        tid_e = str(pe.get("target_id") or pe.get("element_id") or "").strip()
        zv = _elev_val_mm(pe)
        if tid_e and zv is not None:
            pr_elev_by_tid.setdefault(tid_e, []).append(zv)

    def _el_z_interval(el: Dict[str, Any], elev_lookup: Dict[str, List[float]]) -> Optional[Tuple[float, float]]:
        vals: List[float] = []
        for zk in ("z_min_mm", "z_max_mm", "elevation_mm", "ffl_mm"):
            if el.get(zk) is not None:
                try:
                    vals.append(float(el[zk]))
                except Exception:
                    pass
        eid = str(el.get("element_id") or el.get("id") or "").strip()
        if eid in elev_lookup:
            vals.extend(elev_lookup[eid])
        if not vals:
            return None
        return (min(vals), max(vals))

    def _z_interval_distance_mm(a: Tuple[float, float], b: Tuple[float, float]) -> float:
        if a[1] < b[0]:
            return b[0] - a[1]
        if b[1] < a[0]:
            return a[0] - b[1]
        return 0.0

    def _el_type_bonus(gt_t: str, pr_t: str) -> float:
        g_l = str(gt_t or "").strip().lower()
        p_l = str(pr_t or "").strip().lower()
        if not g_l or not p_l:
            return 0.0
        if g_l == p_l:
            return 0.50
        slab_roof_family = {"slab", "floor_slab", "attic_slab", "roof", "roof_slab", "deck", "terrace", "balcony"}
        wet_family = {"room_slab", "wet_room_slab", "slab", "floor_slab"}
        void_family = {"void", "open_void", "skylight_void", "atrium_void", "stair_void"}
        wt_family = {"water_tank", "water_tank_slab", "roof_tank", "roof_slab"}
        for fam in (slab_roof_family, wet_family, void_family, wt_family):
            if g_l in fam and p_l in fam:
                return 0.20
        return 0.0

    gt_25d: List[Dict[str, Any]] = list(gt_ro.get("layered_elements") or [])
    pred_25d: List[Dict[str, Any]] = list(pred_body.get("layered_elements") or pred_body.get("elements_25d") or [])

    gt_25d_polys = [extract_poly_with_holes(x) for x in gt_25d]
    pr_25d_polys = [extract_poly_with_holes(x) for x in pred_25d]
    gt_25d_z = [_el_z_interval(x, gt_elev_by_tid) for x in gt_25d]
    pr_25d_z = [_el_z_interval(x, pr_elev_by_tid) for x in pred_25d]

    el_score_mat = [[0.0] * len(pred_25d) for _ in range(len(gt_25d))]
    for gi, g in enumerate(gt_25d):
        for pi, p in enumerate(pred_25d):
            base_2d = 0.0
            if gt_25d_polys[gi] and pr_25d_polys[pi]:
                bm = exact_boolean_metrics_mm2([gt_25d_polys[gi]], [pr_25d_polys[pi]])
                if not bm["invariants_ok"]:
                    invariant_violations.append(f"el25d_gt{gi}_pr{pi}")
                if bm["iou"] >= cfg["element_25d_match_min_iou"]:
                    base_2d = bm["iou"]
            elif g.get("element_id") and p.get("element_id") and g["element_id"] == p["element_id"]:
                base_2d = 2.0
            else:
                gc, pc = extract_centroid(g), extract_centroid(p)
                if gc and pc:
                    d = math.hypot(gc[0] - pc[0], gc[1] - pc[1])
                    if d <= cfg["element_25d_match_max_dist_mm"]:
                        base_2d = max(0.05, 1.0 - d / cfg["element_25d_match_max_dist_mm"])

            if base_2d <= 0.0:
                continue

            type_bonus = _el_type_bonus(g.get("element_type"), p.get("element_type"))
            z_bonus = 0.0
            gz_int, pz_int = gt_25d_z[gi], pr_25d_z[pi]
            if gz_int is not None and pz_int is not None:
                dz = _z_interval_distance_mm(gz_int, pz_int)
                # Smooth monotonic vertical proximity score (1.50 at dz=0, ~0.54 at 2.7m, ~0.19 at 10m):
                # keeps score positive so a unique slab with a real Z error still matches and reports its error,
                # while preventing a ground-floor slab 10m below from stealing a match from a roof/attic element!
                z_bonus = 1.50 / (1.0 + dz / 1500.0)
            else:
                # Level-name tie-breaker when numeric Z is absent (e.g. blind modes)
                g_lvl = strip_accents_upper(str(g.get("reference_level") or g.get("level") or ""))
                p_lvl = strip_accents_upper(str(p.get("reference_level") or p.get("level") or ""))
                if g_lvl and p_lvl and (g_lvl == p_lvl or g_lvl in p_lvl or p_lvl in g_lvl):
                    z_bonus = 0.25
            el_score_mat[gi][pi] = base_2d + type_bonus + z_bonus

    el_matches = optimal_assignment(el_score_mat)
    el_tp = len(el_matches)
    el_fp = len(pred_25d) - el_tp
    el_fn = len(gt_25d) - el_tp

    for gi, pi in el_matches:
        gid_e = str(gt_25d[gi].get("element_id") or gt_25d[gi].get("id") or f"GT-EL{gi+1}").strip()
        for pk in ("element_id", "id", "persistent_id"):
            pv = pred_25d[pi].get(pk)
            if pv:
                entity_id_map[str(pv).strip()] = gid_e
        for gk in ("element_id", "id", "persistent_id"):
            gv = gt_25d[gi].get(gk)
            if gv:
                entity_id_map[str(gv).strip()] = gid_e

    # -------------------------------------------------------------------------
    # D. ELEVATIONS EVALUATION (ID-invariant via entity_id_map + datum kind + mm error)
    # -------------------------------------------------------------------------
    pred_elev_by_key: Dict[Tuple[str, str], Dict[str, Any]] = {}
    for pe in pred_elevs:
        dk = _norm_dkind(pe.get("datum_kind"))
        tids_cand: List[str] = []
        raw_pt = str(pe.get("target_id") or pe.get("space_id") or pe.get("element_id") or "").strip()
        if raw_pt:
            tids_cand.append(raw_pt)
        for lk in ("applicable_space_ids", "space_ids", "target_ids", "spaces"):
            lv = pe.get(lk)
            if isinstance(lv, list):
                tids_cand.extend([str(x).strip() for x in lv if str(x).strip()])
        for rt in tids_cand:
            mp = entity_id_map.get(rt, rt)
            pred_elev_by_key[(mp, dk)] = pe
            pred_elev_by_key.setdefault((rt, dk), pe)

    # Synthesize per-element FFL/datum directly from matched layered_elements ONLY when not already declared in pred_elevs!
    for gi, pi in el_matches:
        pe_el = pred_25d[pi]
        gid_e = str(gt_25d[gi].get("element_id") or gt_25d[gi].get("id") or f"GT-EL{gi+1}").strip()
        if (gid_e, "finished_floor_ffl") in pred_elev_by_key:
            continue
        el_type_l = str(pe_el.get("element_type") or "").strip().lower()
        # For a roof resting on the attic slab, z_min_mm is the attic slab/eave level; for a floor slab, z_max_mm is FFL!
        cand_z = pe_el.get("z_min_mm") if (el_type_l == "roof" and pe_el.get("z_min_mm") is not None) else (
            pe_el.get("z_max_mm") if pe_el.get("z_max_mm") is not None else pe_el.get("z_min_mm")
        )
        if cand_z is not None:
            pred_elev_by_key[(gid_e, "finished_floor_ffl")] = {
                "target_id": gid_e,
                "datum_kind": "finished_floor_ffl",
                "value_mm": float(cand_z),
                "status": str(pe_el.get("verification_status") or ("dossier_verified" if dossier_used else "inferred")),
                "evidence": collect_item_evidence(pe_el),
            }

    # Also synthesize per-space FFL entries directly from polygon-matched spaces[].floor_level_mm / ffl_mm!
    for gi, pi in sp_matches:
        ps = pred_spaces_raw[pi]
        gid_s = str(gt_spaces[gi].get("gt_id") or gt_spaces[gi].get("id") or f"GT-S{gi+1}").strip()
        if (gid_s, "finished_floor_ffl") in pred_elev_by_key:
            continue
        sp_ffl = _elev_val_mm(ps)
        sp_fl_obj = ps.get("floor_level")
        sp_fl_st = str(
            ps.get("floor_level_verification_state")
            or ps.get("floor_level_status")
            or (sp_fl_obj.get("status") if isinstance(sp_fl_obj, dict) else (sp_fl_obj if isinstance(sp_fl_obj, str) else ""))
            or ""
        ).strip().lower()
        if sp_ffl is None and isinstance(sp_fl_obj, dict):
            sp_ffl = _elev_val_mm(sp_fl_obj)
        if sp_ffl is not None or sp_fl_st:
            pred_elev_by_key[(gid_s, "finished_floor_ffl")] = {
                "target_id": gid_s,
                "datum_kind": _norm_dkind(ps.get("floor_level_datum_kind") or "finished_floor_ffl"),
                "value_mm": sp_ffl,
                "status": sp_fl_st or ("dossier_verified" if sp_ffl is not None and dossier_used else "unknown"),
                "evidence": collect_item_evidence(ps),
            }

    elev_by_kind: Dict[str, Dict[str, Any]] = {}
    elev_total_correct = elev_total_den = 0
    elev_insufficient_count = 0
    elev_na_count = 0
    elev_abs_errs_mm: List[float] = []
    right_geom_wrong_elev = 0

    for ge in gt_elevs:
        raw_tid = str(ge.get("target_id") or ge.get("space_id") or ge.get("element_id") or "").strip()
        tid = entity_id_map.get(raw_tid, raw_tid)
        dkind = _norm_dkind(ge.get("datum_kind"))
        gt_val_mm = ge.get("value_mm")
        gt_st = str(ge.get("status") or ge.get("verification_status") or "").strip().lower()
        req_dossier = bool(ge.get("requires_dossier", False))

        bucket = elev_by_kind.setdefault(
            dkind, {"correct": 0, "denominator": 0, "wrong": 0, "insufficient": 0, "not_applicable": 0, "errors_mm": []}
        )
        pe = pred_elev_by_key.get((tid, dkind)) or pred_elev_by_key.get((raw_tid, dkind))
        if pe is None:
            # Fallback geometric/role elevation match (100% ID-invariant when centroid or semantic_role is supplied!)
            gc_e = extract_centroid(ge)
            g_role = str(ge.get("semantic_role") or "").strip().lower()
            for cand in pred_elevs:
                if _norm_dkind(cand.get("datum_kind")) != dkind:
                    continue
                pc_e = extract_centroid(cand)
                if gc_e and pc_e and math.hypot(gc_e[0] - pc_e[0], gc_e[1] - pc_e[1]) <= 1500.0:
                    pe = cand
                    break
                if g_role and str(cand.get("semantic_role") or "").strip().lower() == g_role:
                    pe = cand
                    break

        pr_val_mm = _elev_val_mm(pe)
        pr_st = str((pe.get("status") or pe.get("verification_status") or pe.get("verification_state") or "") if pe else "").strip().lower()
        elev_ctx = {"claim_kind": "elevation", "claimed_value_mm": pr_val_mm} if pe else None
        has_ev = record_evidence(f"elev:{tid}:{dkind}", pe, claim_context=elev_ctx) if pe else False

        if gt_st == "not_applicable":
            elev_na_count += 1
            bucket["not_applicable"] += 1
            inference_stats["not_applicable_slots"] += 1
            if pe is not None and pr_val_mm is not None:
                bucket["wrong"] += 1
                inference_stats["wrong_inferences"] += 1
                inference_stats["wrong_inference_details"].append(
                    f"elev:{tid}:{dkind} expected=not_applicable got={pr_val_mm}mm"
                )
            continue

        if gt_val_mm is None or gt_st in ("unknown", "conflict"):
            # Verifiably unknown or conflict in GT: asserting a single unflagged value is wrong!
            elev_insufficient_count += 1
            bucket["insufficient"] += 1
            if gt_st == "conflict":
                elev_total_den += 1
                bucket["denominator"] += 1
                inference_stats["total_scorable_slots"] += 1
                if pe and pr_st == "conflict" and pr_val_mm is None:
                    elev_total_correct += 1
                    bucket["correct"] += 1
                    inference_stats["answered_slots"] += 1
                    if has_ev:
                        inference_stats["correct_evidenced_slots"] += 1
                    else:
                        inference_stats["ungrounded_correct_guesses"] += 1
                elif pe and pr_val_mm is not None:
                    bucket["wrong"] += 1
                    inference_stats["answered_slots"] += 1
                    inference_stats["wrong_inferences"] += 1
                    inference_stats["wrong_inference_details"].append(
                        f"elev:{tid}:{dkind} expected=conflict(null) got={pr_val_mm}mm"
                    )
                else:
                    inference_stats["abstentions"] += 1
            else:
                if pe and pr_val_mm is not None:
                    bucket["wrong"] += 1
                    inference_stats["wrong_inferences"] += 1
                    inference_stats["wrong_inference_details"].append(
                        f"elev:{tid}:{dkind} expected=unknown(null) got={pr_val_mm}mm"
                    )
            continue

        elev_total_den += 1
        bucket["denominator"] += 1
        inference_stats["total_scorable_slots"] += 1

        if pe is None or pr_val_mm is None or is_unknown_value(pr_val_mm, pr_st):
            inference_stats["abstentions"] += 1
            bucket["insufficient"] += 1
            continue

        inference_stats["answered_slots"] += 1
        err_mm = abs(float(pr_val_mm) - float(gt_val_mm))
        elev_abs_errs_mm.append(err_mm)
        bucket["errors_mm"].append(err_mm)

        if err_mm <= cfg["elevation_tolerance_mm"]:
            if req_dossier and not dossier_used:
                bucket["wrong"] += 1
                inference_stats["ungrounded_correct_guesses"] += 1
                inference_stats["wrong_inferences"] += 1
                inference_stats["wrong_inference_details"].append(
                    f"elev:{tid}:{dkind} unverified_guess_without_dossier={pr_val_mm}mm"
                )
            else:
                elev_total_correct += 1
                bucket["correct"] += 1
                if has_ev:
                    inference_stats["correct_evidenced_slots"] += 1
                else:
                    inference_stats["ungrounded_correct_guesses"] += 1
        else:
            bucket["wrong"] += 1
            right_geom_wrong_elev += 1
            inference_stats["wrong_inferences"] += 1
            inference_stats["wrong_inference_details"].append(
                f"elev:{tid}:{dkind} expected={gt_val_mm}mm got={pr_val_mm}mm err={err_mm:.1f}mm"
            )

    # -------------------------------------------------------------------------
    # E. 2.5D SPATIAL RELATIONSHIPS (ID-invariant via entity_id_map + EV-05!)
    # -------------------------------------------------------------------------
    OPPOSITE_RELATIONS = {
        "above": "below",
        "directly_above": "below",
        "below": "above",
        "below_slab": "above",
        "overhead": "below",
        "supports": "supported_by",
        "supported_by": "supports",
    }
    def _semantic_match_rule(grel: str, prel: str, pr_obj: Dict[str, Any]) -> Optional[str]:
        if prel == grel:
            return "lexical_exact"
        if grel == "above" and prel == "directly_above":
            ov_val = pr_obj.get("xy_overlap_area_m2")
            if ov_val is not None:
                if float(ov_val) > 1e-4:
                    return "semantic:directly_above_with_xy_overlap->above"
                return None
            ev_txt = str(pr_obj.get("evidence") or "").lower()
            has_overlap_proof = any(
                k in ev_txt for k in ("footprint", "overlap", "align", "directly above", "same axes", "identical axes", "bay")
            )
            if has_overlap_proof:
                return "semantic:directly_above_with_xy_overlap->above"
        if grel == "penetrates" and prel == "cuts_through":
            return "semantic:cuts_through->penetrates"
        if grel == "below" and prel == "below_slab":
            return "semantic:below_slab->below"
        return None

    gt_rels: List[Dict[str, Any]] = list(gt_ro.get("spatial_relationships") or [])
    raw_pred_rels = pred_body.get("spatial_relationships") or pred_body.get("vertical_relationships_2_5d") or []
    pred_rels: List[Dict[str, Any]] = [x for x in raw_pred_rels if isinstance(x, dict)] if isinstance(raw_pred_rels, list) else []

    rel_tp = 0
    rel_semantic_tp = 0
    rel_direction_errors = 0
    rel_type_errors = 0
    rel_directly_above_missing_xy = 0
    rel_missed = 0
    matched_pred_rel_indices: set = set()
    rel_match_details: List[Dict[str, Any]] = []

    for gr in gt_rels:
        gs_raw = str(gr.get("subject_id") or "").strip()
        gtgt_raw = str(gr.get("target_id") or "").strip()
        gs = entity_id_map.get(gs_raw, gs_raw)
        gtgt = entity_id_map.get(gtgt_raw, gtgt_raw)
        grel = str(gr.get("relation") or "").strip().lower()
        inference_stats["total_scorable_slots"] += 1

        found_exact = None
        found_dir_err = None
        found_type_err = None
        for idx, pr in enumerate(pred_rels):
            if idx in matched_pred_rel_indices:
                continue
            ps_raw = str(pr.get("subject_id") or pr.get("subject") or "").strip()
            ptgt_raw = str(pr.get("target_id") or pr.get("object_id") or pr.get("target") or "").strip()
            ps = entity_id_map.get(ps_raw, ps_raw)
            ptgt = entity_id_map.get(ptgt_raw, ptgt_raw)
            prel = str(pr.get("relation") or pr.get("verb") or pr.get("predicate") or "").strip().lower()
            if ps == gs and ptgt == gtgt:
                if prel == grel:
                    found_exact = idx
                    break
                if OPPOSITE_RELATIONS.get(grel) == prel:
                    found_dir_err = idx
                else:
                    found_type_err = idx
            elif ps == gtgt and ptgt == gs and OPPOSITE_RELATIONS.get(grel) == prel:
                found_exact = idx
                break
            elif ps == gtgt and ptgt == gs and prel == grel and grel in OPPOSITE_RELATIONS:
                found_dir_err = idx

        if found_exact is not None:
            matched_pred_rel_indices.add(found_exact)
            rel_tp += 1
            rel_semantic_tp += 1
            inference_stats["answered_slots"] += 1
            has_ev = record_evidence(f"rel:{gs}:{grel}:{gtgt}", pred_rels[found_exact])
            if has_ev:
                inference_stats["correct_evidenced_slots"] += 1
            else:
                inference_stats["ungrounded_correct_guesses"] += 1
            rel_match_details.append({
                "subject_id": gs, "target_id": gtgt, "gt_relation": grel,
                "pred_relation": pred_rels[found_exact].get("relation"),
                "lexical_outcome": "exact", "semantic_outcome": "exact", "has_valid_evidence": has_ev,
            })
        elif found_dir_err is not None:
            matched_pred_rel_indices.add(found_dir_err)
            rel_direction_errors += 1
            inference_stats["answered_slots"] += 1
            inference_stats["wrong_inferences"] += 1
            pr = pred_rels[found_dir_err]
            inference_stats["wrong_inference_details"].append(
                f"spatial_rel_direction:{gs}->{gtgt} expected={grel} got={pr.get('relation')}"
            )
            rel_match_details.append({
                "subject_id": gs, "target_id": gtgt, "gt_relation": grel,
                "pred_relation": pr.get("relation"),
                "lexical_outcome": "direction_error", "semantic_outcome": "direction_error",
            })
        elif found_type_err is not None:
            matched_pred_rel_indices.add(found_type_err)
            rel_type_errors += 1
            pr = pred_rels[found_type_err]
            prel_l = str(pr.get("relation") or "").strip().lower()
            sem_rule = _semantic_match_rule(grel, prel_l, pr)
            if prel_l in ("directly_above", "directly_below") and sem_rule is None:
                rel_directly_above_missing_xy += 1
            has_ev = record_evidence(f"rel:{gs}:{grel}:{gtgt}", pr)
            if sem_rule is not None:
                rel_semantic_tp += 1
            inference_stats["answered_slots"] += 1
            inference_stats["wrong_inferences"] += 1
            inference_stats["wrong_inference_details"].append(
                f"spatial_rel_type:{gs}->{gtgt} expected={grel} got={pr.get('relation')}"
                + (f" ({sem_rule})" if sem_rule else "")
            )
            rel_match_details.append({
                "subject_id": gs, "target_id": gtgt, "gt_relation": grel,
                "pred_relation": pr.get("relation"),
                "lexical_outcome": "wrong_type",
                "semantic_outcome": "semantic_equivalent" if sem_rule else "wrong_type",
                "semantic_rule": sem_rule,
                "has_valid_evidence": has_ev,
            })
        else:
            rel_missed += 1
            inference_stats["abstentions"] += 1
            rel_match_details.append({
                "subject_id": gs, "target_id": gtgt, "gt_relation": grel,
                "pred_relation": None, "lexical_outcome": "missed", "semantic_outcome": "missed",
            })

    out_of_gt_scope_extra_rels = [
        {
            "subject_id": pred_rels[i].get("subject_id"),
            "relation": pred_rels[i].get("relation"),
            "target_id": pred_rels[i].get("target_id"),
        }
        for i in range(len(pred_rels))
        if i not in matched_pred_rel_indices
    ]
    rel_out_of_scope_fp = len(out_of_gt_scope_extra_rels)
    rel_lexical_fp = rel_out_of_scope_fp + rel_direction_errors + rel_type_errors
    rel_semantic_fp = rel_out_of_scope_fp + rel_direction_errors + (len(gt_rels) - rel_semantic_tp - rel_missed)
    rel_fp = rel_lexical_fp

    # -------------------------------------------------------------------------
    # F. CONFLICTS EVALUATION (ID-invariant via entity_id_map + generic property/concept match!)
    # -------------------------------------------------------------------------
    gt_conflicts: List[Dict[str, Any]] = list(gt_ro.get("conflicts") or [])
    raw_pred_conflicts = pred_body.get("conflicts") or []
    pred_conflicts: List[Dict[str, Any]] = [x for x in raw_pred_conflicts if isinstance(x, dict)] if isinstance(raw_pred_conflicts, list) else []
    conf_matched_pr: set = set()
    conf_tp = 0
    missed_conflicts: List[str] = []

    # Map GT opening gt_id -> official_mark (so target_id='H_OP_VK4' also matches descriptions citing 'VK4'!)
    gt_op_mark_by_id: Dict[str, str] = {}
    for go in gt_openings:
        goid = str(go.get("gt_id") or go.get("id") or "").strip()
        _, gnm, _ = normalize_door_mark(go.get("official_mark") or go.get("project_mark"))
        if goid and gnm:
            gt_op_mark_by_id[goid] = strip_accents_upper(gnm)

    def _conflict_concept(text_u: str) -> Optional[str]:
        if any(k in text_u for k in ("QTY", "QUANTITY", "COUNT", "SO LUONG", "OPENING_QUANTITY", "SCHEDULE_QUANTITY")):
            return "schedule_quantity_mismatch"
        if any(k in text_u for k in ("MISSING_TAG", "MISSING TAG", "UNTAGGED", "KEYPLAN TAG", "NO TAG")):
            return "missing_tag"
        if any(k in text_u for k in ("MISSING_BLOCK", "MISSING BLOCK", "ABSENT BLOCK")):
            return "missing_block"
        if any(k in text_u for k in ("ELEV_FORMAT", "ELEVATION_FORMAT", "FORMAT_MISMATCH", "FORMATTING", "DECIMAL", "+5970")):
            return "elevation_format_mismatch"
        if any(k in text_u for k in ("FFL", "ELEVATION", "LEVEL", "DATUM", "CAO DO")):
            if any(k in text_u for k in ("MISMATCH", "DISCREPANCY", "CONFLICT", "VS", "50 MM", "50MM", "30 MM", "30MM")):
                return "elevation_mismatch"
        if any(k in text_u for k in ("HEIGHT_MISMATCH", "HEIGHT_DIMENSION", "WIDTH_MISMATCH", "WIDTH_DIMENSION", "DIMENSION_CONFLICT", "CHIEU CAO")):
            return "opening_dimension_mismatch"
        if any(k in text_u for k in ("OPENING_TYPE", "TYPE_SPECIFICATION", "TYPE_MISMATCH", "TYPE_CONFLICT", "FIXED_VS_OPERABLE", "VACH KINH CO DINH", "CANH LAT")):
            return "opening_type_mismatch"
        if any(k in text_u for k in ("MATERIAL_SPEC", "QUI CACH", "CHAT LIEU", "SPEC_MISMATCH")):
            return "material_spec_conflict"
        if any(k in text_u for k in (
            "SCHEDULE_MARK_NAMING", "MARK_NAMING", "NAMING_MISMATCH", "NAMING CONFLICT",
            "PROJECT_MARK_NAMING", "DESIGNATED", "RENAMES", "ORTHOGRAPHY",
        )):
            return "schedule_mark_naming_mismatch"
        if any(k in text_u for k in (
            "CROSS_DRAWING_MARK", "CROSS_DWG_MARK", "CROSS-DWG MARK", "CROSS-SHEET",
            "MARK_MISMATCH", "MARK CONFLICT", "OPENING_MARK", "PROJECT_MARK",
            "MIS-TAGGED", "MISTAGGED", "TAG_MISMATCH", "TAGGED",
        )):
            return "cross_drawing_mark_mismatch"
        return None

    def _concepts_compatible(gc_c: Optional[str], pc_c: Optional[str]) -> bool:
        if not gc_c or not pc_c:
            return False
        if gc_c == pc_c:
            return True
        mark_family = {"cross_drawing_mark_mismatch", "schedule_mark_naming_mismatch"}
        elev_family = {"elevation_mismatch", "elevation_format_mismatch"}
        return (gc_c in mark_family and pc_c in mark_family) or (gc_c in elev_family and pc_c in elev_family)

    def _token_in_blob(tok_u: str, blob_u: str, blob_compact: str) -> bool:
        t = _compact_mark_token(tok_u)
        if not t or len(t) < 2:
            return False
        if len(t) >= 3 and t in blob_compact:
            return True
        # Word-boundary match for 2-char architectural marks like S5, D8, DW, D3, W1
        return bool(re.search(rf"(?<![A-Z0-9]){re.escape(t)}(?![A-Z0-9])", blob_u))

    for gc in gt_conflicts:
        cid = str(gc.get("conflict_id") or gc.get("id") or "")
        g_prop = strip_accents_upper(str(gc.get("property") or gc.get("category") or gc.get("kind") or ""))
        g_target_raw = str(gc.get("target_id") or "").strip()
        g_target = strip_accents_upper(entity_id_map.get(g_target_raw, g_target_raw))
        g_target_mark = gt_op_mark_by_id.get(g_target_raw) or gt_op_mark_by_id.get(entity_id_map.get(g_target_raw, ""))
        g_concept = _conflict_concept(g_prop) or _conflict_concept(f"{g_prop} {strip_accents_upper(cid)} {strip_accents_upper(str(gc.get('description') or ''))}")

        # Collect candidate target tokens (ID, mapped ID, opening official_mark)
        g_target_tokens = [x for x in (g_target, strip_accents_upper(g_target_raw), g_target_mark) if x]

        hit = None
        for idx, pc in enumerate(pred_conflicts):
            if idx in conf_matched_pr:
                continue
            pcid = str(pc.get("conflict_id") or pc.get("id") or "")
            p_prop = strip_accents_upper(str(pc.get("property") or pc.get("category") or pc.get("conflict_type") or pc.get("kind") or ""))
            p_target_raw = str(pc.get("target_id") or "").strip()
            p_target_mapped = entity_id_map.get(p_target_raw, p_target_raw)
            p_target = strip_accents_upper(p_target_mapped)
            # P0.5: Resolve local prediction IDs (e.g. OP-07 -> I_OP_DW1_NU -> DW1) geometrically via entity_id_map!
            p_target_mark = gt_op_mark_by_id.get(p_target_mapped)
            p_aff = [str(x).strip() for x in (pc.get("affected_entities") or pc.get("affected_ids") or []) if str(x).strip()]
            p_aff_mapped = {strip_accents_upper(entity_id_map.get(x, x)) for x in p_aff} | {strip_accents_upper(x) for x in p_aff}
            for x in p_aff:
                xm = gt_op_mark_by_id.get(entity_id_map.get(x, ""))
                if xm:
                    p_aff_mapped.add(xm)
            if p_target_mark:
                p_aff_mapped.add(p_target_mark)
            p_blob = strip_accents_upper(
                f"{p_prop} {pc.get('title') or ''} {pc.get('description') or ''} {pc.get('summary') or ''} {' '.join(p_aff)} {p_target_mark or ''}"
            )
            p_blob_compact = _compact_mark_token(p_blob)
            p_concept = _conflict_concept(p_prop) or _conflict_concept(p_blob)
            exact_match = (cid and pcid and cid == pcid) or (
                g_prop and g_prop == p_prop and (not g_target or not p_target or g_target == p_target)
            )
            target_hit = (
                (not g_target_tokens)
                or (g_target == p_target)
                or (p_target_mark is not None and p_target_mark in g_target_tokens)
                or (g_target in p_aff_mapped)
                or (strip_accents_upper(g_target_raw) in p_aff_mapped)
                or any(_token_in_blob(tok, p_blob, p_blob_compact) for tok in g_target_tokens)
            )
            semantic_match = bool(_concepts_compatible(g_concept, p_concept) and target_hit)
            if exact_match or semantic_match:
                hit = idx
                break
        if hit is not None:
            conf_matched_pr.add(hit)
            conf_tp += 1
            record_evidence(f"conflict:{cid or g_prop}", pred_conflicts[hit])
        else:
            missed_conflicts.append(cid or f"{g_prop}:{g_target}")

    conf_fp = len(pred_conflicts) - len(conf_matched_pr)
    conf_fn = len(gt_conflicts) - conf_tp

    # -------------------------------------------------------------------------
    # P0.5 + P0.6 PROPERTY-LEVEL VERIFICATION (DoorAssemblySpec, SpaceBoundaryKind, Rebuilt Topology, Plausibility)
    # -------------------------------------------------------------------------
    sbk_ok = sbk_den = 0
    for gi, pi in sp_matches:
        g = gt_spaces[gi]
        p = pred_spaces_raw[pi]
        g_sbk = g.get("space_boundary_kind")
        if g_sbk:
            sbk_den += 1
            p_sbk = p.get("space_boundary_kind") or (_sem.classify_space_boundary_kind(p) if _sem else None)
            if str(p_sbk or "").strip().lower() == str(g_sbk).strip().lower():
                sbk_ok += 1

    da_leaf_ok = da_leaf_den = 0
    da_op_ok = da_op_den = 0
    da_fix_ok = da_fix_den = 0
    da_height_errs: List[float] = []
    da_sill_errs: List[float] = []
    topo_op_ok = topo_op_den = 0

    for gi, pi in op_matches:
        g = gt_openings[gi]
        p = pred_openings[pi]
        g_da = g.get("door_assembly") or {}
        p_da = p.get("door_assembly") or (_sem.standardize_door_assembly_spec(copy.deepcopy(p)) if _sem else {})
        if g_da.get("leaf_count") is not None:
            da_leaf_den += 1
            if p_da.get("leaf_count") is not None and int(p_da["leaf_count"]) == int(g_da["leaf_count"]):
                da_leaf_ok += 1
        if g_da.get("operation_type"):
            da_op_den += 1
            if str(p_da.get("operation_type") or "").lower() == str(g_da["operation_type"]).lower():
                da_op_ok += 1
        if g_da.get("has_fixed_glazing") is not None:
            da_fix_den += 1
            if p_da.get("has_fixed_glazing") is not None and bool(p_da["has_fixed_glazing"]) == bool(g_da["has_fixed_glazing"]):
                da_fix_ok += 1
        g_h = g_da.get("overall_height_mm") if g_da.get("overall_height_mm") is not None else g.get("height_mm")
        p_h = p_da.get("overall_height_mm") if p_da.get("overall_height_mm") is not None else p.get("height_mm")
        if g_h is not None and p_h is not None:
            da_height_errs.append(abs(float(p_h) - float(g_h)))
        g_sill = g_da.get("sill_height_mm") if g_da.get("sill_height_mm") is not None else g.get("sill_height_mm")
        p_sill = p_da.get("sill_height_mm") if p_da.get("sill_height_mm") is not None else p.get("relative_sill_height_mm", p.get("sill_height_mm"))
        if g_sill is not None and p_sill is not None:
            da_sill_errs.append(abs(float(p_sill) - float(g_sill)))
        if g.get("adjacent_space_ids"):
            topo_op_den += 1
            g_adj = {str(entity_id_map.get(str(x), str(x))).strip() for x in g["adjacent_space_ids"]}
            p_adj = {str(entity_id_map.get(str(x), str(x))).strip() for x in (p.get("adjacent_space_ids") or [])}
            if g_adj == p_adj:
                topo_op_ok += 1

    plaus_rep = pred_body.get("plausibility_audit") or (_sem.audit_building_fixture_plausibility(copy.deepcopy(pred_body)) if (_sem and pred_body.get("fixtures")) else None)

    # -------------------------------------------------------------------------
    # F. AGGREGATE SCORECARD & OVERALL GATE (EV-10: empty pred NEVER PASSES!)
    # -------------------------------------------------------------------------
    total_gt_objects = n_gt_sp + n_gt_op + len(gt_25d) + len(gt_elevs) + len(gt_rels) + len(gt_conflicts)
    total_pred_objects = n_pr_sp + n_pr_op + len(pred_25d) + len(pred_elevs) + len(pred_rels) + len(pred_conflicts)

    eval_verdict = "EVALUATED"
    verdict_reasons: List[str] = []
    if total_gt_objects == 0:
        eval_verdict = "INVALID_EMPTY_GT"
        verdict_reasons.append("Ground truth contains zero scorable objects")
    elif total_pred_objects == 0:
        eval_verdict = "FAIL"
        verdict_reasons.append("Prediction is completely empty (0 predicted objects)")
    elif invariant_violations:
        eval_verdict = "FAIL"
        verdict_reasons.append(f"Geometric invariant violations: {invariant_violations}")

    def _mean(vals: Sequence[float]) -> Optional[float]:
        return round(sum(vals) / len(vals), 6) if vals else None

    def _max(vals: Sequence[float]) -> Optional[float]:
        return round(max(vals), 6) if vals else None

    elev_by_kind_out = {}
    for dk, b in elev_by_kind.items():
        elev_by_kind_out[dk] = {
            "accuracy": safe_ratio(b["correct"], b["denominator"], f"No verifiable {dk} elevations"),
            "wrong_count": b["wrong"],
            "insufficient_evidence_count": b["insufficient"],
            "not_applicable_count": b["not_applicable"],
            "mae_mm": _mean(b["errors_mm"]),
            "max_abs_err_mm": _max(b["errors_mm"]),
        }

    dim_summary = {
        dk: {
            "count": len(vals),
            "mae_mm": _mean(vals),
            "max_abs_err_mm": _max(vals),
        }
        for dk, vals in dim_errors.items()
    }

    gt_sha256_after = sha256_obj(gt)
    assert gt_sha256_after == gt_sha256_before, "P0.3 VIOLATION: Ground truth object was mutated during evaluation!"

    by_scope_out = {}
    for sc_name, sb in scope_buckets.items():
        by_scope_out[sc_name] = {
            "detection": prf1(sb["tp"], sb["fp"], sb["fn"]),
            "classification_accuracy": safe_ratio(sb["cls_ok"], sb["cls_den"], f"No GT openings with type in {sc_name}"),
            "door_mark_exact_by_position": safe_ratio(sb["mk_ok"], sb["mk_den"], f"No GT marks in {sc_name}"),
            "width_mae_mm": _mean(sb["w_errs"]),
        }

    scorecard = {
        "evaluator_version": "v0.3.0-alpha.12",
        "metric_domain": "recognition_accuracy_only",
        "recognition_vs_sync_separation": {
            "this_report_domain": "architectural_recognition_accuracy_against_ground_truth",
            "data_sync_accuracy_evaluated_here": False,
            "data_sync_auditor": "scripts/sync_resolved_model.py:verify_pipeline_sync_integrity & scripts/export_takeoff_excel.py --verify-excel",
            "separation_policy": "Recognition accuracy (GT vs Prediction) and Data Synchronization accuracy (Prediction -> JSON -> CAD Table -> Excel -> Overlay -> SketchUp) are strictly separated and NEVER blended.",
        },
        "evaluated_at": datetime.datetime.now(datetime.timezone.utc).isoformat(),
        "status": eval_verdict,
        "status_reasons": verdict_reasons,
        "config": cfg,
        "reproducibility_hashes": {
            "ground_truth_sha256": gt_sha256_before,
            "ground_truth_sha256_before": gt_sha256_before,
            "ground_truth_sha256_after": gt_sha256_after,
            "gt_immutable_verified": (gt_sha256_before == gt_sha256_after),
            "prediction_sha256": sha256_obj(pred),
            "config_sha256": sha256_obj(cfg),
            "evaluator_file_sha256": sha256_file(__file__),
            **(file_hashes or {}),
        },
        "ground_truth_meta": {
            "corpus_id": gt_ro.get("corpus_id"),
            "ground_truth_status": gt_ro.get("ground_truth_status", "provisional_ground_truth"),
            "verified_by": gt_ro.get("verified_by"),
            "version": gt_ro.get("version"),
        },
        "prediction_meta": {
            "mode": pred.get("mode"),
            "data_layer": pred.get("data_layer", "unknown"),
            "dossier_used": dossier_used,
            "skill_used": bool(pred.get("skill_used", False)),
        },
        "geometric_invariants": {
            "violations_count": len(invariant_violations),
            "violations": invariant_violations,
            "predicted_polygon_self_intersections": pred_self_intersections,
        },
        "object_detection": {
            "spaces": {
                **prf1(sp_tp, sp_fp, sp_fn),
                "duplicate_predictions": len(duplicate_pred_space_indices),
            },
            "openings": {
                **prf1(op_tp, op_fp, op_fn),
                "duplicate_predictions": len(dup_pred_op_indices),
            },
            "layered_25d_elements": prf1(el_tp, el_fp, el_fn),
        },
        "room_boundaries": {
            "mean_polygon_iou": _mean(ious),
            "min_polygon_iou": round(min(ious), 6) if ious else None,
            "max_polygon_iou": _max(ious),
            "iou_evaluated_count": len(ious),
            "multi_threshold_iou": multi_threshold_iou,
            "false_merges_count": len(false_merges),
            "false_merges": false_merges,
            "continuous_circulation_unified_count": len(continuous_circulation_unified),
            "continuous_circulation_unified": continuous_circulation_unified,
            "false_splits_count": len(false_splits),
            "false_splits": false_splits,
            "overlapping_predictions_count": len(overlapping_pred_space_pairs),
            "overlapping_predictions": overlapping_pred_space_pairs,
        },
        "property_verification": {
            "space_boundary_kind_accuracy": safe_ratio(sbk_ok, sbk_den, "No GT spaces with explicit space_boundary_kind"),
            "door_assembly_leaf_count_accuracy": safe_ratio(da_leaf_ok, da_leaf_den, "No GT openings with door_assembly.leaf_count"),
            "door_assembly_operation_accuracy": safe_ratio(da_op_ok, da_op_den, "No GT openings with door_assembly.operation_type"),
            "door_assembly_fixed_glazing_accuracy": safe_ratio(da_fix_ok, da_fix_den, "No GT openings with door_assembly.has_fixed_glazing"),
            "door_assembly_height_mae_mm": _mean(da_height_errs),
            "door_assembly_sill_mae_mm": _mean(da_sill_errs),
            "opening_topology_accuracy": safe_ratio(topo_op_ok, topo_op_den, "No GT openings with adjacent_space_ids"),
            "fixture_plausibility_audit": plaus_rep,
        },
        "area_and_perimeter": {
            "area_evaluated_count": len(area_abs_errs),
            "area_mae_m2": _mean(area_abs_errs),
            "area_max_abs_err_m2": _max(area_abs_errs),
            "area_mape_pct": _mean(area_rel_errs),
            "perimeter_evaluated_count": len(perim_abs_errs),
            "perimeter_mae_mm": _mean(perim_abs_errs),
            "perimeter_mape_pct": _mean(perim_rel_errs),
        },
        "room_semantics": {
            "function_accuracy": safe_ratio(fn_correct, fn_den, "No GT spaces with function labels"),
            "exact_name_accuracy": safe_ratio(name_correct, name_den, "No GT spaces with official names"),
            "exact_room_code_accuracy": safe_ratio(code_correct, code_den, "No GT spaces with room codes"),
            "right_boundary_wrong_function": right_bnd_wrong_fn,
            "right_function_wrong_code": right_fn_wrong_code,
            "right_name_wrong_boundary": right_name_wrong_bnd,
            "details": space_match_details,
        },
        "openings_and_doors": {
            "detection": prf1(op_tp, op_fp, op_fn),
            "classification_accuracy": safe_ratio(op_cls_correct, op_cls_den, "No GT openings with type"),
            "right_opening_wrong_type": right_op_wrong_type,
            "door_mark_exact_by_position": safe_ratio(mark_correct, mark_den, "No GT openings with verifiable marks"),
            "untagged_na_openings_count": mark_na_count,
            "dimension_errors_mm": dim_summary,
            "by_scope": by_scope_out,
            "details": opening_match_details,
        },
        "elevations": {
            "overall_accuracy": safe_ratio(elev_total_correct, elev_total_den, "No verifiable GT elevations"),
            "by_datum_kind": elev_by_kind_out,
            "mae_mm": _mean(elev_abs_errs_mm),
            "max_abs_err_mm": _max(elev_abs_errs_mm),
            "insufficient_evidence_count": elev_insufficient_count,
            "not_applicable_count": elev_na_count,
            "right_geometry_wrong_elevation": right_geom_wrong_elev,
        },
        "spatial_25d_relationships": {
            **prf1(rel_tp, rel_lexical_fp, rel_missed + rel_direction_errors + rel_type_errors),
            "lexical_exact": prf1(rel_tp, rel_lexical_fp, rel_missed + rel_direction_errors + rel_type_errors),
            "semantic_canonical": prf1(rel_semantic_tp, max(0, rel_semantic_fp), len(gt_rels) - rel_semantic_tp),
            "direction_errors": rel_direction_errors,
            "wrong_type_in_scope": rel_type_errors,
            "relation_type_errors": rel_type_errors,
            "directly_above_missing_xy_proof": rel_directly_above_missing_xy,
            "out_of_gt_scope_extra_count": rel_out_of_scope_fp,
            "out_of_gt_scope_extra_relations": out_of_gt_scope_extra_rels,
            "missed_relations": rel_missed,
            "details": rel_match_details,
        },
        "inference_quality": {
            "wrong_inference_count": inference_stats["wrong_inferences"],
            "wrong_inference_rate": safe_ratio(
                inference_stats["wrong_inferences"],
                inference_stats["total_scorable_slots"],
                "No scorable inference slots",
            ),
            "abstention_count": inference_stats["abstentions"],
            "abstention_rate": safe_ratio(
                inference_stats["abstentions"],
                inference_stats["total_scorable_slots"],
                "No scorable inference slots",
            ),
            "coverage_rate": safe_ratio(
                inference_stats["answered_slots"],
                inference_stats["total_scorable_slots"],
                "No scorable inference slots",
            ),
            "ungrounded_correct_guesses": inference_stats["ungrounded_correct_guesses"],
            "ungrounded_guess_details": inference_stats["ungrounded_guess_details"],
            "not_applicable_slots": inference_stats["not_applicable_slots"],
            "wrong_inference_details": inference_stats["wrong_inference_details"],
        },
        "conflicts": {
            **prf1(conf_tp, conf_fp, conf_fn),
            "missed_conflicts": missed_conflicts,
        },
        "provenance_traceability": {
            "reference_presence_rate": safe_ratio(
                evidence_stats["claims_with_reference"],
                evidence_stats["evaluated_claims"],
                "No evaluated claims",
            ),
            "reference_existence_rate": safe_ratio(
                evidence_stats["claims_with_existing_reference"],
                evidence_stats["evaluated_claims"],
                "No evaluated claims",
            ),
            "content_verified_rate": safe_ratio(
                evidence_stats["claims_with_content_verified_evidence"],
                evidence_stats["evaluated_claims"],
                "No evaluated claims",
            ),
            "evidence_coverage": safe_ratio(
                evidence_stats["claims_with_valid_evidence"],
                evidence_stats["evaluated_claims"],
                "No evaluated claims",
            ),
            "manifest_verified_against_gt": evidence_stats["manifest_verified_against_gt"],
            "content_verified_against_gt": evidence_stats["content_verified_against_gt"],
            "valid_evidence_refs": evidence_stats["valid_refs_total"],
            "content_verified_refs": evidence_stats["content_verified_refs_total"],
            "wrong_content_evidence": evidence_stats["wrong_content_evidence"],
            "header_cell_misuse": evidence_stats["header_cell_misuse"],
            "downgraded_claims_count": len(evidence_stats["downgraded_claims"]),
            "downgraded_claims": evidence_stats["downgraded_claims"],
            "content_mismatch_details": evidence_stats["content_mismatch_details"],
            "untraceable_evidence_refs": evidence_stats["untraceable_refs_total"],
            "unstructured_prose_evidence": evidence_stats["unstructured_prose_evidence"],
            "invalid_source_handles": evidence_stats["invalid_source_handles"],
            "invalid_sheet_ids": evidence_stats["invalid_sheet_ids"],
            "invalid_sheet_handle_pairs": evidence_stats["invalid_sheet_handle_pairs"],
            "missing_evidence_ids": evidence_stats["missing_evidence_ids"],
        },
    }
    return scorecard


def main() -> int:
    parser = argparse.ArgumentParser(description="Independent zero-hardcode architectural evaluator (v0.3.0-alpha.11.1)")
    parser.add_argument("--gt", required=True, help="Path to independent ground truth JSON")
    parser.add_argument("--pred", required=True, help="Path to prediction JSON")
    parser.add_argument("--config", help="Optional path to evaluator config JSON")
    parser.add_argument("--out", help="Optional path to write scorecard JSON")
    args = parser.parse_args()

    gt = json.load(open(args.gt, encoding="utf-8-sig"))
    pred = json.load(open(args.pred, encoding="utf-8-sig"))
    cfg = json.load(open(args.config, encoding="utf-8-sig")) if args.config else None

    file_hashes = {
        "gt_file_sha256": sha256_file(args.gt),
        "pred_file_sha256": sha256_file(args.pred),
    }
    if args.config:
        file_hashes["config_file_sha256"] = sha256_file(args.config)

    sc = evaluate(gt, pred, config=cfg, file_hashes=file_hashes)
    text = json.dumps(sc, ensure_ascii=False, indent=2)
    if args.out:
        os.makedirs(os.path.dirname(os.path.abspath(args.out)), exist_ok=True)
        with open(args.out, "w", encoding="utf-8") as f:
            f.write(text)
    else:
        print(text)
    return 0 if sc["status"] != "FAIL" else 2


if __name__ == "__main__":
    raise SystemExit(main())
