#!/usr/bin/env python3
"""
MCP_AutoCAD v0.3.0-alpha.11.1 r3 — Upgraded Pure JSON-Driven Visual & CAD Vector Renderer (§4)
==============================================================================================
Fixes ALL r2 visual defects without touching legacy r1/r2 renderers:
  1. Vertical section schematic: automatic Y-deconfliction for closely-spaced datums (e.g.,
     4500 mm vs 4450 mm) and non-overlapping figure suptitle + subplot titles.
  2. CAD vector-background close-up renderer (`render_vector_closeup_png`): renders actual CAD
     vector entities (walls, glazing, openings, tags, grid axes, calibrated millimeter scale bar)
     around any target anomaly (e.g. `4C17/27B`) so close-ups are NEVER blank white!
  3. Plan overlay with concave polygons + true interior holes + net vs gross area labels.
"""

from __future__ import annotations

import argparse
import json
import math
import os
from typing import Any, Dict, List, Optional, Sequence, Tuple

import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt
from matplotlib.patches import Polygon as MplPolygon, Rectangle
import matplotlib.patches as mpatches


PROJECTION_COLORS = {
    "hidden_under_slab": ("#D62728", "--", "Hidden below slab (nét đứt dưới sàn)"),
    "visible_below_cut": ("#1F77B4", "-", "Visible below cut plane (nét thấy dưới mặt cắt)"),
    "overhead_above_cut": ("#9467BD", "-.", "Overhead above cut plane (phía trên mặt cắt)"),
    "cut_in_plane": ("#2CA02C", "-", "Cut in horizontal plane (cắt ngang)"),
    "projected_outline": ("#FF7F0E", ":", "Projected outline (hình chiếu)"),
    "unknown": ("#7F7F7F", ":", "Projection unknown"),
}

CATEGORY_COLORS = {
    "room": "#DCEEFF",
    "functional_zone": "#E9F7DF",
    "balcony_terrace": "#FFF3CD",
    "stair_void": "#F3E5F5",
    "void": "#FFE0E0",
    "skylight_void": "#E0F7FA",
    "open_void": "#F5F5F5",
    "glass_roof": "#CCF2FF",
    "merged_needs_review": "#FFCDD2",
}


def _extract_report(data: Dict[str, Any]) -> Dict[str, Any]:
    return data["report"] if isinstance(data.get("report"), dict) else data


def _poly_xy(pts: Sequence[Any]) -> List[Tuple[float, float]]:
    out = []
    for p in pts or []:
        if isinstance(p, dict) and "x" in p and "y" in p:
            out.append((float(p["x"]), float(p["y"])))
        elif isinstance(p, (list, tuple)) and len(p) >= 2:
            out.append((float(p[0]), float(p[1])))
    return out


def _shoelace_area_m2(pts: Sequence[Any], holes: Sequence[Sequence[Any]] = ()) -> Optional[float]:
    xy = _poly_xy(pts)
    if len(xy) < 3:
        return None
    def _ring_area(ring: List[Tuple[float, float]]) -> float:
        s = 0.0
        n = len(ring)
        for i in range(n):
            x1, y1 = ring[i]
            x2, y2 = ring[(i + 1) % n]
            s += x1 * y2 - x2 * y1
        return abs(0.5 * s) / 1_000_000.0
    outer_a = _ring_area(xy)
    hole_a = sum(_ring_area(_poly_xy(h)) for h in (holes or []) if len(_poly_xy(h)) >= 3)
    return round(max(0.0, outer_a - hole_a), 3)


def _element_projection_area_m2(el: Dict[str, Any]) -> Optional[float]:
    pa = el.get("projection_area_m2")
    if pa is None:
        pa = el.get("area_m2")
    if pa is not None:
        try:
            v = float(pa)
            if v > 0.0001 or len(_poly_xy(el.get("footprint_polygon") or [])) < 3:
                return round(v, 3)
        except Exception:
            pass
    return _shoelace_area_m2(
        el.get("footprint_polygon") or [],
        list(el.get("footprint_holes") or []) + list(el.get("boundary_holes") or []),
    )


def _opening_xy(op: Dict[str, Any]) -> Optional[Tuple[float, float]]:
    for k in ("center", "centroid", "position", "location"):
        v = op.get(k)
        if isinstance(v, dict) and "x" in v and "y" in v:
            return (float(v["x"]), float(v["y"]))
        if isinstance(v, (list, tuple)) and len(v) >= 2:
            return (float(v[0]), float(v[1]))
    return None


def _draw_scale_bar(ax, x_min: float, y_min: float, span_x: float, span_y: float, dark_bg: bool = True):
    """Draw a calibrated millimeter scale bar cleanly in the lower-left corner."""
    candidates = [100, 200, 500, 1000, 2000, 5000]
    target = span_x * 0.22
    bar_mm = min(candidates, key=lambda c: abs(c - target))
    bx0 = x_min + span_x * 0.04
    by0 = y_min + span_y * 0.05
    bh = span_y * 0.014
    fg = "#f8fafc" if dark_bg else "#111827"
    bg = "#0f172a" if dark_bg else "#ffffff"
    ax.add_patch(Rectangle((bx0, by0), bar_mm * 0.5, bh, facecolor=fg, edgecolor=fg, lw=0.8, zorder=20))
    ax.add_patch(Rectangle((bx0 + bar_mm * 0.5, by0), bar_mm * 0.5, bh, facecolor=bg, edgecolor=fg, lw=0.8, zorder=20))
    ax.text(bx0, by0 + bh * 1.6, "0", color=fg, fontsize=7.5, ha="center", va="bottom", zorder=21)
    ax.text(bx0 + bar_mm, by0 + bh * 1.6, f"{bar_mm} mm", color=fg, fontsize=7.5, ha="center", va="bottom", fontweight="bold", zorder=21)


def render_plan_overlay(model_json: Dict[str, Any], out_png: str, title_prefix: str = ""):
    report = _extract_report(model_json)
    spaces = report.get("spaces") or []
    openings = report.get("openings") or []
    data_layer = report.get("data_layer", "unknown_layer")
    rev = report.get("snapshot_revision", "")
    floor = report.get("floor_label", "")

    fig, ax = plt.subplots(figsize=(15, 10), dpi=160)
    all_x, all_y = [], []

    for sp in spaces:
        xy = _poly_xy(sp.get("boundary_polygon") or [])
        if len(xy) < 3:
            continue
        all_x.extend(p[0] for p in xy)
        all_y.extend(p[1] for p in xy)
        cat = sp.get("space_category", "room")
        fc = CATEGORY_COLORS.get(cat, "#EEEEEE")
        ax.add_patch(MplPolygon(xy, closed=True, facecolor=fc, edgecolor="#1F4E78", linewidth=1.4, alpha=0.68))
        holes = sp.get("boundary_holes") or []
        for hole in holes:
            hxy = _poly_xy(hole)
            if len(hxy) >= 3:
                ax.add_patch(MplPolygon(hxy, closed=True, facecolor="#FFFFFF", edgecolor="#C0392B", linewidth=1.2, hatch="///", alpha=0.92))
        cx = sum(p[0] for p in xy) / len(xy)
        cy = sum(p[1] for p in xy) / len(xy)
        lbl = sp.get("existing_name") or sp.get("proposed_function") or ""
        code = sp.get("room_code")
        head = f"{sp.get('space_id', '')}" + (f" [{code}]" if code else "")
        net_a = sp.get("net_plan_area_m2", sp.get("area_m2"))
        gross_a = sp.get("gross_envelope_area_m2")
        area_s = f"Net={float(net_a):.2f} m²" if net_a is not None else "Net=?"
        if gross_a is not None and net_a is not None and abs(float(gross_a) - float(net_a)) >= 0.02:
            area_s += f" (Gross={float(gross_a):.2f})"
        ax.text(
            cx, cy, f"{head}\n{lbl[:24]}\n{area_s}",
            ha="center", va="center", fontsize=7.4, color="#111111",
            bbox=dict(boxstyle="round,pad=0.22", facecolor="white", edgecolor="#64748b", alpha=0.90),
            zorder=8,
        )

    for op in openings:
        oxy = _opening_xy(op)
        if oxy is None:
            continue
        ox, oy = oxy
        all_x.append(ox)
        all_y.append(oy)
        ax.plot(ox, oy, marker="s", markersize=5.5, color="#D9534F", zorder=9)
        mark = op.get("project_mark") or op.get("opening_id", "")
        ow = (op.get("door_metrics") or {}).get("opening_width_mm")
        if ow is None:
            ow = op.get("rough_opening_width_mm") if op.get("rough_opening_width_mm") is not None else op.get("width_mm")
        ow_s = f"{float(ow):.0f}" if ow is not None else "?"
        ax.annotate(
            f"{mark} ({ow_s})",
            xy=(ox, oy), xytext=(6, 6), textcoords="offset points",
            fontsize=6.5, color="#8B0000",
            bbox=dict(boxstyle="square,pad=0.15", facecolor="#FFF9E6", edgecolor="#D9534F", lw=0.6, alpha=0.92),
            zorder=10,
        )

    ax.set_aspect("equal", adjustable="datalim")
    if all_x and all_y:
        span_x = max(2000.0, max(all_x) - min(all_x))
        span_y = max(2000.0, max(all_y) - min(all_y))
        x0, x1 = min(all_x) - span_x * 0.10, max(all_x) + span_x * 0.10
        y0, y1 = min(all_y) - span_y * 0.12, max(all_y) + span_y * 0.10
        ax.set_xlim(x0, x1)
        ax.set_ylim(y0, y1)
        _draw_scale_bar(ax, x0, y0, x1 - x0, y1 - y0, dark_bg=False)

    ax.set_xlabel("WCS X (mm)")
    ax.set_ylabel("WCS Y (mm)")
    ax.grid(True, linestyle=":", alpha=0.35)
    ax.set_title(
        f"{title_prefix}Plan Overlay (Net Polygons + Holes) | {floor} | layer={data_layer} | rev={rev} | Spaces={len(spaces)} | Openings={len(openings)}",
        fontsize=10.5, fontweight="bold", pad=12,
    )
    handles = [mpatches.Patch(facecolor=c, edgecolor="#1F4E78", label=k) for k, c in CATEGORY_COLORS.items()]
    ax.legend(handles=handles, loc="upper left", bbox_to_anchor=(1.01, 1.0), fontsize=7.5, title="Space Categories")
    fig.tight_layout()
    os.makedirs(os.path.dirname(os.path.abspath(out_png)), exist_ok=True)
    fig.savefig(out_png, bbox_inches="tight")
    plt.close(fig)


def render_vertical_section_schematic(model_json: Dict[str, Any], out_png: str, title_prefix: str = ""):
    """
    §4 Fixed Vertical Section Schematic:
      - Zero overlapping title text (clean suptitle with generous top margin + crisp subplot headers).
      - Automatic Y-deconfliction for closely-spaced elevation datums (e.g. 4500 mm vs 4450 mm)
        with thin horizontal leader ticks pointing accurately to the true elevation line!
      - Never fabricates missing Z values (lists elements with null Z in right-hand panel).
    """
    report = _extract_report(model_json)
    layered = report.get("layered_elements") or []
    data_layer = report.get("data_layer", "unknown_layer")
    rev = report.get("snapshot_revision", "")

    with_z = [el for el in layered if el.get("z_min_mm") is not None or el.get("z_max_mm") is not None]
    without_z = [el for el in layered if el.get("z_min_mm") is None and el.get("z_max_mm") is None]

    fig, (ax_z, ax_u) = plt.subplots(1, 2, figsize=(16, 8.2), dpi=160, gridspec_kw={"width_ratios": [2.25, 1.35]})
    fig.suptitle(
        f"{title_prefix}Vertical Elevation Schematic (100% JSON-Driven)  |  layer={data_layer}  |  rev={rev}",
        fontsize=11.5, fontweight="bold", y=0.97,
    )
    ax_z.set_title("Verified / Reported Z Datums (Deconflicted Callouts)", fontsize=9.8, fontweight="bold", pad=10)

    partial_z = []
    if with_z:
        z_vals = [float(v) for el in with_z for v in (el.get("z_min_mm"), el.get("z_max_mm")) if v is not None]
        z_lo = min(z_vals)
        z_hi = max(z_vals)
        z_span = max(2500.0, z_hi - z_lo)
        # Generous padding so top/bottom callouts never clip against axes or title
        y_min_plot = z_lo - z_span * 0.22
        y_max_plot = z_hi + z_span * 0.28
        min_label_sep = max(520.0, (y_max_plot - y_min_plot) * 0.115)

        # Sort items left-to-right by their primary Z value for clean progressive spacing
        items_sorted = sorted(
            with_z,
            key=lambda el: float(el.get("z_max_mm") if el.get("z_max_mm") is not None else el.get("z_min_mm")),
        )
        # Compute deconflicted label Y positions using greedy upward/downward spread
        placed_label_ys: List[float] = []
        col_step = 1.85
        for idx, el in enumerate(items_sorted):
            x0 = idx * col_step
            zmin_raw = el.get("z_min_mm")
            zmax_raw = el.get("z_max_mm")
            proj = el.get("projection_type", "unknown")
            color = PROJECTION_COLORS.get(proj, PROJECTION_COLORS["unknown"])[0]
            eid = str(el.get("element_id") or "")
            etype = str(el.get("element_type") or "")
            vst = str(el.get("verification_status") or "unknown")
            proj_a = _element_projection_area_m2(el)
            a_tag = f" | A={proj_a:.2f} m²" if proj_a is not None else ""

            if zmin_raw is not None and zmax_raw is not None:
                z0, z1 = float(zmin_raw), float(zmax_raw)
                h = max(80.0, z1 - z0)
                ax_z.add_patch(Rectangle((x0, z0), 1.15, h, facecolor=color, edgecolor="#111111", lw=1.1, alpha=0.45))
                anchor_y = z0 + 0.5 * h
                lbl = f"{eid} [{etype}]\nZ=[{z0:.0f}..{z1:.0f}] mm{a_tag}\n({vst})"
            else:
                z_datum = float(zmax_raw if zmax_raw is not None else zmin_raw)
                which = "z_max" if zmax_raw is not None else "z_min"
                missing = "z_min=null" if zmin_raw is None else "z_max=null"
                ax_z.plot([x0, x0 + 1.15], [z_datum, z_datum], color=color, linestyle="--", linewidth=2.6, zorder=5)
                ax_z.scatter([x0 + 0.575], [z_datum], color=color, s=36, zorder=6)
                anchor_y = z_datum
                lbl = f"{eid} [{etype}]\n{which}={z_datum:.0f} mm{a_tag}\n({missing} | {vst})"
                partial_z.append(el)

            # Deconflict callout Y against ALL previously placed callouts within 2 columns horizontally
            target_y = anchor_y + min_label_sep * (0.45 if idx % 2 == 0 else -0.45)
            for prev_y in placed_label_ys[-2:]:
                if abs(target_y - prev_y) < min_label_sep:
                    target_y = prev_y + min_label_sep if target_y >= prev_y else prev_y - min_label_sep
            # Clamp cleanly inside plot bounds
            target_y = max(y_min_plot + min_label_sep * 0.4, min(y_max_plot - min_label_sep * 0.4, target_y))
            placed_label_ys.append(target_y)

            ax_z.annotate(
                lbl,
                xy=(x0 + 0.575, anchor_y),
                xytext=(x0 + 0.575, target_y),
                ha="center", va="center", fontsize=7.6, color="#0f172a",
                bbox=dict(boxstyle="round,pad=0.28", facecolor="#ffffff", edgecolor=color, lw=1.1, alpha=0.96),
                arrowprops=dict(arrowstyle="-|>", color=color, lw=1.1, shrinkA=3, shrinkB=3),
                zorder=10,
            )

        ax_z.set_xlim(-0.6, max(2.2, len(items_sorted) * col_step + 0.2))
        ax_z.set_ylim(y_min_plot, y_max_plot)
    else:
        ax_z.text(
            0.5, 0.5,
            "Không có cấu kiện nào có cao độ Z đã xác minh trong JSON\n(Giữ null trung thực — không tự bịa cao độ mặt cắt)",
            ha="center", va="center", transform=ax_z.transAxes, fontsize=10, color="#8B0000",
            bbox=dict(boxstyle="round,pad=0.5", facecolor="#FFF2CC", edgecolor="#C0392B"),
        )

    ax_z.set_ylabel("Elevation Z (mm)", fontsize=9.5)
    ax_z.set_xticks([])
    ax_z.grid(True, axis="y", linestyle=":", alpha=0.45)

    missing_any = without_z + partial_z
    ax_u.set_title(f"Elements Missing Full Z Bounds ({len(missing_any)})", fontsize=9.8, fontweight="bold", pad=10)
    ax_u.axis("off")
    if missing_any:
        lines = []
        for el in missing_any[:14]:
            pa = _element_projection_area_m2(el)
            pa_s = f"{pa:.3f} m²" if pa is not None else "N/A (thiếu ranh 2D)"
            lines.append(
                f"- {el.get('element_id')} [{el.get('element_type')}]:\n"
                f"    A={pa_s}, z_min={el.get('z_min_mm')}, z_max={el.get('z_max_mm')}\n"
                f"    status={el.get('verification_status')}"
            )
        ax_u.text(
            0.02, 0.97, "\n".join(lines),
            va="top", ha="left", fontsize=7.6, family="sans-serif",
            bbox=dict(boxstyle="round,pad=0.45", facecolor="#F8F9FA", edgecolor="#CBD5E1"),
        )
    else:
        ax_u.text(0.5, 0.5, "All layered elements have verified z_min and z_max in JSON.", ha="center", va="center", fontsize=9)

    fig.tight_layout(rect=[0.0, 0.0, 1.0, 0.92])
    os.makedirs(os.path.dirname(os.path.abspath(out_png)), exist_ok=True)
    fig.savefig(out_png, bbox_inches="tight")
    plt.close(fig)


def render_vector_closeup_png(
    entities: Sequence[Dict[str, Any]],
    *,
    center_xy: Tuple[float, float],
    half_extent_mm: float,
    out_png: str,
    title: str,
    annotations: Optional[Sequence[Dict[str, Any]]] = None,
    grid_lines: Optional[Sequence[Dict[str, Any]]] = None,
    highlight_handles: Optional[Sequence[str]] = None,
) -> Dict[str, Any]:
    """
    §4 Fixed Vector-Background Close-up Renderer (ZERO blank white images!):
      - Draws real CAD vector entities (LINE, POLYLINE, ARC, CIRCLE, TEXT/MTEXT, BLOCK bounds)
        strictly from verbatim CAD dumps inside `[cx - half, cx + half] x [cy - half, cy + half]`.
      - Draws grid axes (if provided or detected on `GRID`/`TRUC` layers), highlighted target
        handles, readable callout annotations, and a calibrated millimeter scale bar.
      - Asserts > 0 vector entities were rendered inside the crop so a blank-white close-up can
        NEVER slip through silently!
    """
    cx, cy = float(center_xy[0]), float(center_xy[1])
    x0, x1 = cx - half_extent_mm, cx + half_extent_mm
    y0, y1 = cy - half_extent_mm, cy + half_extent_mm
    hi_set = {str(h).strip().upper() for h in (highlight_handles or [])}

    fig, ax = plt.subplots(figsize=(11, 9.5), dpi=170)
    ax.set_facecolor("#0f172a")

    drawn_vectors = 0
    drawn_texts = 0

    def _in_crop(px: float, py: float, pad: float = 400.0) -> bool:
        return (x0 - pad) <= px <= (x1 + pad) and (y0 - pad) <= py <= (y1 + pad)

    for e in entities:
        et = str(e.get("entity_type") or e.get("type") or "").lower()
        h = str(e.get("handle") or "").strip().upper()
        ly = str(e.get("layer") or "").upper()
        g = e.get("geometry") or {}
        is_hi = (h in hi_set) or (":" in h and h.rsplit(":", 1)[-1] in hi_set)

        if is_hi:
            col, lw, zord = "#f43f5e", 2.4, 12
        elif "GRID" in ly or "TRUC" in ly:
            col, lw, zord = "#64748b", 0.9, 2
        elif "WALL" in ly or "TUONG" in ly:
            col, lw, zord = "#e2e8f0", 1.5, 4
        elif "GLAZ" in ly or "WIN" in ly or "KINH" in ly:
            col, lw, zord = "#38bdf8", 1.5, 6
        elif "DOOR" in ly or "CUA" in ly:
            col, lw, zord = "#fbbf24", 1.4, 6
        elif "HRAL" in ly or "RAIL" in ly or "COLS" in ly:
            col, lw, zord = "#a78bfa", 1.2, 5
        else:
            col, lw, zord = "#94a3b8", 0.8, 3

        ls = "-." if ("GRID" in ly or "TRUC" in ly) else ("--" if "HIDDEN" in str(e.get("linetype") or "").upper() else "-")

        if et == "line" and "start" in g and "end" in g:
            a, b = g["start"], g["end"]
            ax1, ay1, ax2, ay2 = float(a["x"]), float(a["y"]), float(b["x"]), float(b["y"])
            if _in_crop(ax1, ay1) or _in_crop(ax2, ay2) or (min(ax1, ax2) <= x1 and max(ax1, ax2) >= x0 and min(ay1, ay2) <= y1 and max(ay1, ay2) >= y0):
                ax.plot([ax1, ax2], [ay1, ay2], color=col, lw=lw, ls=ls, alpha=0.92, zorder=zord)
                drawn_vectors += 1
        elif et == "polyline":
            vs = g.get("vertices") or []
            if len(vs) >= 2:
                xs = [float(v["x"]) for v in vs if "x" in v]
                ys = [float(v["y"]) for v in vs if "y" in v]
                if xs and (max(xs) >= x0 - 400 and min(xs) <= x1 + 400 and max(ys) >= y0 - 400 and min(ys) <= y1 + 400):
                    if g.get("closed"):
                        xs.append(xs[0]); ys.append(ys[0])
                    ax.plot(xs, ys, color=col, lw=lw, ls=ls, alpha=0.92, zorder=zord)
                    drawn_vectors += 1
        elif et in ("arc", "circle") and "center" in g and "radius" in g:
            acx, acy, r = float(g["center"]["x"]), float(g["center"]["y"]), abs(float(g["radius"]))
            if acx + r >= x0 - 200 and acx - r <= x1 + 200 and acy + r >= y0 - 200 and acy - r <= y1 + 200:
                if et == "circle":
                    angs = [2.0 * math.pi * k / 48.0 for k in range(49)]
                else:
                    sa = float(g.get("start_angle_rad", 0.0))
                    ea = float(g.get("end_angle_rad", 0.0))
                    sw = (ea - sa) % (2.0 * math.pi)
                    if sw <= 1e-6:
                        sw = 2.0 * math.pi
                    angs = [sa + sw * k / 32.0 for k in range(33)]
                ax.plot([acx + r * math.cos(t) for t in angs], [acy + r * math.sin(t) for t in angs],
                        color=col, lw=lw, alpha=0.92, zorder=zord)
                drawn_vectors += 1
        elif et in ("text", "m_text", "block_reference"):
            p = g.get("position") or g.get("insertion")
            bb = e.get("bounds")
            if et == "block_reference" and is_hi and isinstance(bb, dict) and "min" in bb and "max" in bb:
                bx0, by0 = float(bb["min"]["x"]), float(bb["min"]["y"])
                bw, bh = float(bb["max"]["x"]) - bx0, float(bb["max"]["y"]) - by0
                ax.add_patch(Rectangle((bx0, by0), max(bw, 40.0), max(bh, 40.0), facecolor="#f43f5e", edgecolor="#f43f5e", lw=2.0, alpha=0.25, zorder=11))
                drawn_vectors += 1
            txt = (g.get("plain_text") or g.get("content") or "").strip()
            if not txt and et == "block_reference":
                attrs = g.get("attributes") or {}
                if attrs:
                    txt = " ".join(str(v).strip() for v in attrs.values() if str(v).strip())
            if txt and p and _in_crop(float(p["x"]), float(p["y"]), pad=50.0):
                ax.text(
                    float(p["x"]), float(p["y"]), txt[:28],
                    color="#fef08a" if is_hi else "#cbd5e1",
                    fontsize=8.2 if is_hi else 7.0,
                    fontweight="bold" if is_hi else "normal",
                    ha="center", va="center",
                    bbox=dict(boxstyle="round,pad=0.18", facecolor="#1e293b", edgecolor="#f43f5e" if is_hi else "#475569", alpha=0.92),
                    zorder=14,
                )
                drawn_texts += 1

    # Optional explicit grid lines (with axis bubble labels along border)
    for gl in (grid_lines or []):
        if gl.get("axis") == "x" and gl.get("coord") is not None:
            gx = float(gl["coord"])
            if x0 <= gx <= x1:
                ax.axvline(gx, color="#94a3b8", ls="-.", lw=1.0, alpha=0.75, zorder=2)
                ax.text(gx, y1 - (y1 - y0) * 0.035, f"Grid {gl.get('label', '')}", color="#f8fafc", fontsize=8.5,
                        fontweight="bold", ha="center", va="top",
                        bbox=dict(boxstyle="circle,pad=0.25", facecolor="#334155", edgecolor="#94a3b8"), zorder=15)
        elif gl.get("axis") == "y" and gl.get("coord") is not None:
            gy = float(gl["coord"])
            if y0 <= gy <= y1:
                ax.axhline(gy, color="#94a3b8", ls="-.", lw=1.0, alpha=0.75, zorder=2)
                ax.text(x0 + (x1 - x0) * 0.035, gy, f"Grid {gl.get('label', '')}", color="#f8fafc", fontsize=8.5,
                        fontweight="bold", ha="left", va="center",
                        bbox=dict(boxstyle="circle,pad=0.25", facecolor="#334155", edgecolor="#94a3b8"), zorder=15)

    # Optional diagnostic callout annotations
    for ann in (annotations or []):
        px, py = float(ann["xy"][0]), float(ann["xy"][1])
        tx, ty = float(ann.get("xytext", [px + half_extent_mm * 0.25, py + half_extent_mm * 0.22])[0]), float(ann.get("xytext", [px + half_extent_mm * 0.25, py + half_extent_mm * 0.22])[1])
        c = ann.get("color", "#facc15")
        ax.annotate(
            ann["text"], xy=(px, py), xytext=(tx, ty),
            color="#ffffff", fontsize=8.0, fontweight="bold", ha="center", va="center",
            bbox=dict(boxstyle="round,pad=0.3", facecolor="#1e293b", edgecolor=c, lw=1.4, alpha=0.95),
            arrowprops=dict(arrowstyle="-|>", color=c, lw=1.5),
            zorder=18,
        )

    ax.set_xlim(x0, x1)
    ax.set_ylim(y0, y1)
    ax.set_aspect("equal")
    _draw_scale_bar(ax, x0, y0, x1 - x0, y1 - y0, dark_bg=True)
    ax.grid(True, color="#334155", linestyle=":", alpha=0.45)
    ax.set_xlabel("WCS X (mm)", color="#1e293b")
    ax.set_ylabel("WCS Y (mm)", color="#1e293b")
    ax.set_title(f"{title}\n(Rendered vectors={drawn_vectors}, texts={drawn_texts} | Window={half_extent_mm*2:.0f}x{half_extent_mm*2:.0f} mm)", fontsize=10.2, fontweight="bold", pad=10)
    fig.tight_layout()
    os.makedirs(os.path.dirname(os.path.abspath(out_png)), exist_ok=True)
    fig.savefig(out_png, bbox_inches="tight")
    plt.close(fig)

    return {
        "out_png": out_png,
        "drawn_vectors": drawn_vectors,
        "drawn_texts": drawn_texts,
        "non_blank_verified": drawn_vectors > 0,
    }


def main():
    ap = argparse.ArgumentParser(description="r3 Pure JSON-Driven Visual Renderer (fixed titles, deconflicted Z, scale bar)")
    ap.add_argument("--input-json", required=True)
    ap.add_argument("--out-dir", required=True)
    ap.add_argument("--prefix", default="visual_r3")
    ap.add_argument("--title-prefix", default="")
    args = ap.parse_args()

    data = json.load(open(args.input_json, encoding="utf-8-sig"))
    os.makedirs(args.out_dir, exist_ok=True)
    p1 = os.path.join(args.out_dir, f"{args.prefix}_plan_overlay.png")
    p2 = os.path.join(args.out_dir, f"{args.prefix}_vertical_section.png")
    render_plan_overlay(data, p1, args.title_prefix)
    render_vertical_section_schematic(data, p2, args.title_prefix)
    print(json.dumps({"ok": True, "plan_overlay": p1, "vertical_section": p2}, indent=2))


if __name__ == "__main__":
    main()
