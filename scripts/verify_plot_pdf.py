"""P1.3 Plot / PDF & Raster Sheet Verification Utility (`v0.3.0-alpha.13`).

Combines:
1. Plot configuration validation (CTB/STB style sheet, paper size in mm, plot units,
   orientation/rotation, scale numerator/denominator, expected page count).
2. Direct PDF content inspection (pure-Python PDF object & FlateDecode stream parser):
   - Page count, `/MediaBox` & `/CropBox` physical dimensions in mm
   - Vector linework primitive count (`m`, `l`, `c`, `re`, `S`, `f`) and vector extent bounds
   - Extracted text strings (`Tj`, `TJ`, UTF-16BE `<FEFF...>`, literal strings) + Vietnamese diacritic/glyph check
   - Clipped geometry / table overflow detection against printable margins
3. Raster pixel inspection (Pillow / PNG from AutoCAD `capture_view` or rasterized PDF):
   - Blank page detection (near-zero non-background ink density)
   - Missing linework detection (low edge/ink coverage inside main drawing area)
   - Clipped table / border overflow detection (ink intruding into outer margin strips
     or overlapping protected titleblock / logo exclusion zones)
4. Saves annotated diagnostic PNGs clearly marked `DỰ THẢO – CHƯA DUYỆT` highlighting every detected defect.

Zero external binary dependencies required (uses Python stdlib + Pillow/matplotlib).
"""
from __future__ import annotations

import argparse
import json
import math
import re
import unicodedata
import zlib
from pathlib import Path
from typing import Any, Dict, List, Optional, Sequence, Tuple

from PIL import Image, ImageDraw, ImageFont

PT_TO_MM = 25.4 / 72.0

VIETNAMESE_DIACRITIC_CHARS = set(
    "àáạảãâầấậẩẫăằắặẳẵèéẹẻẽêềếệểễìíịỉĩòóọỏõôồốộổỗơờớợởỡùúụủũưừứựửữỳýỵỷỹđ"
    "ÀÁẠẢÃÂẦẤẬẨẪĂẰẮẶẲẴÈÉẸẺẼÊỀẾỆỂỄÌÍỊỈĨÒÓỌỎÕÔỒỐỘỔỖƠỜỚỢỞỠÙÚỤỦŨƯỪỨỰỬỮỲÝỴỶỸĐ"
)


def _decode_pdf_literal(raw: bytes) -> str:
    """Decode a PDF literal string (...) handling basic escapes."""
    out = bytearray()
    i = 0
    n = len(raw)
    while i < n:
        b = raw[i]
        if b == 0x5C and i + 1 < n:  # backslash
            nxt = raw[i + 1]
            if nxt in b"nrtbf()\\":
                mapping = {
                    ord("n"): 10, ord("r"): 13, ord("t"): 9,
                    ord("b"): 8, ord("f"): 12,
                    ord("("): ord("("), ord(")"): ord(")"), ord("\\"): ord("\\"),
                }
                out.append(mapping[nxt])
                i += 2
                continue
            elif 48 <= nxt <= 55:  # octal escape \ddd
                oct_digits = bytes([nxt])
                j = i + 2
                while j < min(n, i + 4) and 48 <= raw[j] <= 55:
                    oct_digits += bytes([raw[j]])
                    j += 1
                out.append(int(oct_digits, 8) & 0xFF)
                i = j
                continue
        out.append(b)
        i += 1
    if out.startswith(b"\xfe\xff"):
        return bytes(out[2:]).decode("utf-16-be", errors="replace")
    try:
        return bytes(out).decode("utf-8")
    except UnicodeDecodeError:
        return bytes(out).decode("latin-1", errors="replace")


def _decode_pdf_hex(hex_str: str) -> str:
    clean = re.sub(r"\s+", "", hex_str)
    if len(clean) % 2 == 1:
        clean += "0"
    try:
        raw = bytes.fromhex(clean)
    except ValueError:
        return ""
    if raw.startswith(b"\xfe\xff"):
        return raw[2:].decode("utf-16-be", errors="replace")
    # Also try UTF-16BE when every even byte is 0x00 or Vietnamese block 0x01/0x1E
    if len(raw) >= 2 and len(raw) % 2 == 0:
        high_bytes = raw[0::2]
        if all(hb in (0x00, 0x01, 0x1E, 0x20) for hb in high_bytes):
            return raw.decode("utf-16-be", errors="replace")
    try:
        return raw.decode("utf-8")
    except UnicodeDecodeError:
        return raw.decode("latin-1", errors="replace")


def inspect_pdf_content(pdf_path: Path) -> Dict[str, Any]:
    """Parse PDF structure, MediaBox/CropBox sizes, vector ops, and embedded text."""
    data = pdf_path.read_bytes()
    if not data.startswith(b"%PDF-"):
        return {
            "valid_pdf_header": False,
            "error": "File does not begin with %PDF- header",
            "page_count": 0,
            "pages": [],
            "vector_ops_count": 0,
            "extracted_texts": [],
        }

    # Count /Type /Page objects (excluding /Type /Pages)
    page_objs = re.findall(rb"/Type\s*/Page(?![sA-Za-z0-9])", data)
    page_count = len(page_objs)

    # Extract /MediaBox [x0 y0 x1 y1] declarations
    media_boxes: List[Dict[str, float]] = []
    for m in re.finditer(
        rb"/MediaBox\s*\[\s*([-+]?\d*\.?\d+)\s+([-+]?\d*\.?\d+)\s+([-+]?\d*\.?\d+)\s+([-+]?\d*\.?\d+)\s*\]",
        data,
    ):
        x0, y0, x1, y1 = (float(m.group(k)) for k in range(1, 5))
        media_boxes.append(
            {
                "x0_pt": x0,
                "y0_pt": y0,
                "x1_pt": x1,
                "y1_pt": y1,
                "width_mm": round(abs(x1 - x0) * PT_TO_MM, 2),
                "height_mm": round(abs(y1 - y0) * PT_TO_MM, 2),
            }
        )

    # Decompress all streams (FlateDecode or raw) and inspect vector + text operators.
    # Keep PDF graphics state (CTM + clip_box) across continuation content streams of a page
    # (AutoCAD DWG To PDF.pc3 emits `0.12 0 0 0.12 dx dy cm` in stream 0 and continues drawing in streams 1..N!).
    vector_ops = 0
    vector_coords_pt: List[Tuple[float, float]] = []
    extracted_texts: List[str] = []
    stream_count = 0

    def _mat_mul(m1: Tuple[float, float, float, float, float, float], m2: Tuple[float, float, float, float, float, float]) -> Tuple[float, float, float, float, float, float]:
        a1, b1, c1, d1, e1, f1 = m1
        a2, b2, c2, d2, e2, f2 = m2
        return (
            a1 * a2 + c1 * b2,
            b1 * a2 + d1 * b2,
            a1 * c2 + c1 * d2,
            b1 * c2 + d1 * d2,
            a1 * e2 + c1 * f2 + e1,
            b1 * e2 + d1 * f2 + f1,
        )

    def _mat_pt(m: Tuple[float, float, float, float, float, float], x: float, y: float) -> Tuple[float, float]:
        a, b, c, d, e, f = m
        return (a * x + c * y + e, b * x + d * y + f)

    ctm: Tuple[float, float, float, float, float, float] = (1.0, 0.0, 0.0, 1.0, 0.0, 0.0)
    clip_box: Optional[Tuple[float, float, float, float]] = None
    state_stack: List[Tuple[Tuple[float, float, float, float, float, float], Optional[Tuple[float, float, float, float]]]] = []

    # Linear O(N) stream scanner (zero regex backtracking on binary PDFs; handles nested << /DecodeParms << ... >> >>!)
    pos = 0
    while True:
        s_idx = data.find(b"stream", pos)
        if s_idx < 0:
            break
        # Verify newline immediately after "stream"
        after_s = s_idx + 6
        if data[after_s:after_s + 2] == b"\r\n":
            body_start = after_s + 2
        elif data[after_s:after_s + 1] == b"\n":
            body_start = after_s + 1
        else:
            pos = after_s
            continue
        end_idx = data.find(b"endstream", body_start)
        if end_idx < 0:
            break
        pos = end_idx + 9
        # Extract the enclosing object dictionary immediately preceding `stream` (bounded search backwards <= 1024 bytes)
        dict_window = data[max(0, s_idx - 1024):s_idx]
        obj_start = dict_window.rfind(b" obj")
        if obj_start >= 0:
            dict_bytes = dict_window[obj_start + 4:]
        else:
            dict_bytes = dict_window
        raw_stream = data[body_start:end_idx]
        stream_count += 1
        # Skip embedded raster images and embedded TrueType/Type1 font binary streams (/Length1)
        if b"/Subtype /Image" in dict_bytes or b"/Subtype/Image" in dict_bytes or b"/Length1" in dict_bytes:
            continue
        # Respect explicit /Length when present so FlateDecode gets exact byte count (never truncated!)
        m_len = re.search(rb"/Length\s+(\d+)", dict_bytes)
        cands = []
        if m_len:
            n_len = int(m_len.group(1))
            if 0 < n_len <= len(raw_stream):
                cands.append(raw_stream[:n_len])
        cands.extend([raw_stream, raw_stream.rstrip(b"\r\n"), raw_stream.lstrip(b"\r\n")])
        decoded: Optional[bytes] = None
        if b"/FlateDecode" in dict_bytes:
            for cand in cands:
                try:
                    decoded = zlib.decompress(cand)
                    break
                except zlib.error:
                    try:
                        dobj = zlib.decompressobj()
                        out_b = dobj.decompress(cand) + dobj.flush()
                        if out_b:
                            decoded = out_b
                            break
                    except zlib.error:
                        continue
        else:
            decoded = cands[0] if cands else raw_stream

        if not decoded:
            continue
        # Skip ToUnicode CMap streams & raw TrueType binary tables
        if b"begincmap" in decoded[:256] or decoded[:4] in (b"\x00\x01\x00\x00", b"OTTO", b"true"):
            continue

        pending_path_pts: List[Tuple[float, float]] = []
        pending_rect_box: Optional[Tuple[float, float, float, float]] = None
        num_buf: List[float] = []

        # Strip literal/hex strings before numeric operator scan so string contents never confuse path parser
        stripped_ops = re.sub(rb"\((?:\\.|[^\\)])*\)|<[0-9A-Fa-f\s]*>", b" ", decoded)
        for tok_b in re.findall(rb"[-+]?(?:\d+\.?\d*|\.\d+)|[A-Za-z*]+", stripped_ops):
            tok = tok_b.decode("ascii", errors="ignore")
            try:
                num_buf.append(float(tok))
                continue
            except ValueError:
                pass
            if tok == "q":
                state_stack.append((ctm, clip_box))
            elif tok == "Q":
                if state_stack:
                    ctm, clip_box = state_stack.pop()
            elif tok == "cm" and len(num_buf) >= 6:
                a, b, c, d, e, f = num_buf[-6:]
                ctm = _mat_mul(ctm, (a, b, c, d, e, f))
            elif tok in ("m", "l") and len(num_buf) >= 2:
                vector_ops += 1
                px, py = _mat_pt(ctm, num_buf[-2], num_buf[-1])
                pending_path_pts.append((px, py))
                pending_rect_box = None
            elif tok == "re" and len(num_buf) >= 4:
                vector_ops += 1
                rx, ry, rw, rh = num_buf[-4:]
                c1 = _mat_pt(ctm, rx, ry)
                c2 = _mat_pt(ctm, rx + rw, ry + rh)
                c3 = _mat_pt(ctm, rx + rw, ry)
                c4 = _mat_pt(ctm, rx, ry + rh)
                pts4 = [c1, c2, c3, c4]
                pending_path_pts.extend(pts4)
                pending_rect_box = (
                    min(p[0] for p in pts4),
                    min(p[1] for p in pts4),
                    max(p[0] for p in pts4),
                    max(p[1] for p in pts4),
                )
            elif tok in ("W", "W*"):
                cand_box = pending_rect_box
                if cand_box is None and pending_path_pts:
                    cand_box = (
                        min(p[0] for p in pending_path_pts),
                        min(p[1] for p in pending_path_pts),
                        max(p[0] for p in pending_path_pts),
                        max(p[1] for p in pending_path_pts),
                    )
                if cand_box is not None:
                    if clip_box is None:
                        clip_box = cand_box
                    else:
                        clip_box = (
                            max(clip_box[0], cand_box[0]),
                            max(clip_box[1], cand_box[1]),
                            min(clip_box[2], cand_box[2]),
                            min(clip_box[3], cand_box[3]),
                        )
            elif tok == "n":
                pending_path_pts.clear()
                pending_rect_box = None
            elif tok in ("S", "s", "f", "F", "f*", "B", "B*", "b", "b*"):
                for px, py in pending_path_pts:
                    if clip_box is not None:
                        cx = min(max(px, clip_box[0]), clip_box[2])
                        cy = min(max(py, clip_box[1]), clip_box[3])
                        vector_coords_pt.append((cx, cy))
                    else:
                        vector_coords_pt.append((px, py))
                pending_path_pts.clear()
                pending_rect_box = None
            num_buf.clear()
        # Flush any unstroked synthetic vector paths (preserves backward compatibility with minimal synthetic PDFs)
        if not vector_coords_pt and pending_path_pts:
            vector_coords_pt.extend(pending_path_pts)

        # Extract text from (...) Tj and [...] TJ and <hex> Tj
        for tm in re.finditer(rb"\(((?:\\.|[^\\)])*)\)\s*Tj", decoded):
            txt = _decode_pdf_literal(tm.group(1)).strip()
            if txt:
                extracted_texts.append(txt)
        for hm in re.finditer(rb"<([0-9A-Fa-f\s]+)>\s*Tj", decoded):
            txt = _decode_pdf_hex(hm.group(1).decode("ascii", errors="ignore")).strip()
            if txt:
                extracted_texts.append(txt)
        for tjm in re.finditer(rb"\[(.*?)\]\s*TJ", decoded, re.S):
            arr_bytes = tjm.group(1)
            parts: List[str] = []
            for tok in re.finditer(rb"\(((?:\\.|[^\\)])*)\)|<([0-9A-Fa-f\s]+)>", arr_bytes):
                if tok.group(1) is not None:
                    parts.append(_decode_pdf_literal(tok.group(1)))
                elif tok.group(2) is not None:
                    parts.append(_decode_pdf_hex(tok.group(2).decode("ascii", errors="ignore")))
            joined = "".join(parts).strip()
            if joined:
                extracted_texts.append(joined)

    # Also read optional custom PDF metadata /KTS_TEXT_MANIFEST or /Title /Subject comments if present
    manifest_match = re.search(rb"%KTS_TEXT_MANIFEST:([^\r\n]+)", data)
    manifest_texts: List[str] = []
    if manifest_match:
        try:
            manifest_texts = json.loads(manifest_match.group(1).decode("utf-8"))
        except Exception:
            manifest_texts = []

    vector_bounds_mm = None
    if vector_coords_pt:
        xs = [p[0] * PT_TO_MM for p in vector_coords_pt]
        ys = [p[1] * PT_TO_MM for p in vector_coords_pt]
        vector_bounds_mm = {
            "min_x_mm": round(min(xs), 2),
            "min_y_mm": round(min(ys), 2),
            "max_x_mm": round(max(xs), 2),
            "max_y_mm": round(max(ys), 2),
        }

    all_text = " ".join(extracted_texts)
    has_vn_diacritics = any(ch in VIETNAMESE_DIACRITIC_CHARS for ch in all_text)
    has_replacement_glyph = ("\ufffd" in all_text) or ("???" in all_text)

    return {
        "valid_pdf_header": True,
        "file_size_bytes": len(data),
        "page_count": page_count,
        "media_boxes": media_boxes,
        "stream_count": stream_count,
        "vector_ops_count": vector_ops,
        "vector_bounds_mm": vector_bounds_mm,
        "extracted_text_count": len(extracted_texts),
        "extracted_texts": extracted_texts[:200],
        "manifest_texts": manifest_texts,
        "has_vietnamese_diacritics": has_vn_diacritics,
        "has_replacement_glyph": has_replacement_glyph,
    }


def inspect_raster_image(
    image_path: Path,
    margin_frac: float = 0.025,
    protected_zones_norm: Optional[Sequence[Dict[str, Any]]] = None,
    annotate_output_path: Optional[Path] = None,
    extra_defects_to_annotate: Optional[Sequence[str]] = None,
) -> Dict[str, Any]:
    """Inspect a rendered sheet PNG for blank page, missing linework, margin overflow, and zone collisions."""
    img = Image.open(image_path).convert("RGB")
    w, h = img.size
    px = img.load()

    # Estimate background color from corners (supports both white paper PDFs and dark AutoCAD captures)
    corners = [px[0, 0], px[w - 1, 0], px[0, h - 1], px[w - 1, h - 1]]
    bg_r = sum(c[0] for c in corners) // 4
    bg_g = sum(c[1] for c in corners) // 4
    bg_b = sum(c[2] for c in corners) // 4
    is_white_bg = (bg_r + bg_g + bg_b) / 3.0 > 200.0

    def is_ink(r: int, g: int, b: int) -> bool:
        return abs(r - bg_r) + abs(g - bg_g) + abs(b - bg_b) > 45

    # Subsample step for fast deterministic pixel audit on high-res sheets
    step = max(1, min(w, h) // 600)
    total_sampled = 0
    ink_sampled = 0
    mx = max(2, int(w * margin_frac))
    my = max(2, int(h * margin_frac))
    margin_ink_hits = {"left": 0, "right": 0, "top": 0, "bottom": 0}
    margin_total = {"left": 0, "right": 0, "top": 0, "bottom": 0}

    min_ix, min_iy, max_ix, max_iy = w, h, -1, -1

    for y in range(0, h, step):
        for x in range(0, w, step):
            total_sampled += 1
            r, g, b = px[x, y]
            ink = is_ink(r, g, b)
            if ink:
                ink_sampled += 1
                if x < min_ix:
                    min_ix = x
                if x > max_ix:
                    max_ix = x
                if y < min_iy:
                    min_iy = y
                if y > max_iy:
                    max_iy = y
            if x < mx:
                margin_total["left"] += 1
                if ink:
                    margin_ink_hits["left"] += 1
            elif x >= w - mx:
                margin_total["right"] += 1
                if ink:
                    margin_ink_hits["right"] += 1
            if y < my:
                margin_total["top"] += 1
                if ink:
                    margin_ink_hits["top"] += 1
            elif y >= h - my:
                margin_total["bottom"] += 1
                if ink:
                    margin_ink_hits["bottom"] += 1

    ink_ratio = (ink_sampled / total_sampled) if total_sampled > 0 else 0.0
    is_blank = ink_ratio < 0.0008

    margin_overflow_edges: List[str] = []
    margin_densities: Dict[str, float] = {}
    for side in ("left", "right", "top", "bottom"):
        dens = (margin_ink_hits[side] / margin_total[side]) if margin_total[side] > 0 else 0.0
        margin_densities[side] = round(dens, 5)
        if dens > 0.015:
            margin_overflow_edges.append(side)

    # Check protected exclusion zones (e.g. titleblock / logo area given in normalized [0..1] coords)
    zone_collisions: List[Dict[str, Any]] = []
    for z in protected_zones_norm or []:
        x0 = max(0, min(w - 1, int(z["x0"] * w)))
        y0 = max(0, min(h - 1, int(z["y0"] * h)))
        x1 = max(x0 + 1, min(w, int(z["x1"] * w)))
        y1 = max(y0 + 1, min(h, int(z["y1"] * h)))
        z_tot = 0
        z_ink = 0
        for y in range(y0, y1, step):
            for x in range(x0, x1, step):
                z_tot += 1
                if is_ink(*px[x, y]):
                    z_ink += 1
        z_dens = (z_ink / z_tot) if z_tot > 0 else 0.0
        max_allowed = float(z.get("max_allowed_ink_ratio", 0.02))
        if z_dens > max_allowed:
            zone_collisions.append(
                {
                    "zone_name": z.get("name", "protected_zone"),
                    "ink_ratio": round(z_dens, 5),
                    "max_allowed_ink_ratio": max_allowed,
                    "pixel_box": [x0, y0, x1, y1],
                }
            )

    if annotate_output_path is not None:
        annot = img.copy()
        draw = ImageDraw.Draw(annot)
        # Draw printable margin boundary in cyan
        draw.rectangle([mx, my, w - mx, h - my], outline=(0, 170, 220), width=2)
        # Highlight overflowing edges in bright red
        if "left" in margin_overflow_edges:
            draw.rectangle([0, 0, mx, h - 1], outline=(230, 30, 30), width=4)
        if "right" in margin_overflow_edges:
            draw.rectangle([w - mx, 0, w - 1, h - 1], outline=(230, 30, 30), width=4)
        if "top" in margin_overflow_edges:
            draw.rectangle([0, 0, w - 1, my], outline=(230, 30, 30), width=4)
        if "bottom" in margin_overflow_edges:
            draw.rectangle([0, h - my, w - 1, h - 1], outline=(230, 30, 30), width=4)
        for zc in zone_collisions:
            draw.rectangle(zc["pixel_box"], outline=(240, 20, 20), width=4)
            draw.text((zc["pixel_box"][0] + 6, zc["pixel_box"][1] + 6), f"COLLISION: {zc['zone_name']}", fill=(240, 20, 20))

        # Banner watermark: DU THAO - CHUA DUYET + summary
        banner_h = 34
        draw.rectangle([0, 0, w, banner_h], fill=(30, 30, 35))
        defect_summary = list(extra_defects_to_annotate or [])
        if is_blank:
            defect_summary.append("BLANK_PAGE")
        if margin_overflow_edges:
            defect_summary.append(f"MARGIN_CLIP:{','.join(margin_overflow_edges)}")
        if zone_collisions:
            defect_summary.append(f"ZONE_COLLISION:{len(zone_collisions)}")
        status_txt = "PASS" if not defect_summary else f"FAIL: {' | '.join(defect_summary)}"
        draw.text((10, 10), f"DU THAO - CHUA DUYET | PDF/RASTER VERIFY: {status_txt}", fill=(255, 220, 80) if defect_summary else (120, 255, 140))
        annotate_output_path.parent.mkdir(parents=True, exist_ok=True)
        annot.save(annotate_output_path)

    return {
        "width_px": w,
        "height_px": h,
        "background_rgb": [bg_r, bg_g, bg_b],
        "is_white_background": is_white_bg,
        "ink_ratio": round(ink_ratio, 6),
        "is_blank_page": is_blank,
        "ink_bbox_px": [min_ix, min_iy, max_ix, max_iy] if max_ix >= 0 else None,
        "margin_densities": margin_densities,
        "margin_overflow_edges": margin_overflow_edges,
        "zone_collisions": zone_collisions,
        "annotated_png": str(annotate_output_path) if annotate_output_path else None,
    }


def _point_in_sector(px: float, py: float, cx: float, cy: float, radius: float, start_deg: float, end_deg: float) -> bool:
    dx = px - cx
    dy = py - cy
    dist = math.hypot(dx, dy)
    if dist > radius + 1e-6:
        return False
    if dist < 1e-6:
        return True
    ang = math.degrees(math.atan2(dy, dx)) % 360.0
    a0 = start_deg % 360.0
    sweep = (end_deg - start_deg) % 360.0
    if sweep <= 1e-6:
        sweep = 360.0
    rel = (ang - a0) % 360.0
    return rel <= sweep + 1e-6


def audit_label_vs_door_swing_collisions(
    labels: Sequence[Dict[str, Any]],
    door_swings: Sequence[Dict[str, Any]],
    clearance_mm: float = 50.0,
) -> Dict[str, Any]:
    """Check whether any room/annotation label bbox intersects any door swing arc sector (+ clearance)."""
    collisions: List[Dict[str, Any]] = []
    for lbl in labels or []:
        bbox = lbl.get("bbox") or []
        if len(bbox) != 4:
            continue
        x0, y0, x1, y1 = float(bbox[0]), float(bbox[1]), float(bbox[2]), float(bbox[3])
        if x0 > x1:
            x0, x1 = x1, x0
        if y0 > y1:
            y0, y1 = y1, y0
        ex0, ey0, ex1, ey1 = x0 - clearance_mm, y0 - clearance_mm, x1 + clearance_mm, y1 + clearance_mm

        for ds in door_swings or []:
            center = ds.get("center") or []
            if len(center) < 2:
                continue
            cx, cy = float(center[0]), float(center[1])
            r = float(ds.get("radius") or 0.0)
            if r <= 0.0:
                continue
            a0 = float(ds.get("start_deg", 0.0))
            a1 = float(ds.get("end_deg", 90.0))
            sweep = (a1 - a0) % 360.0
            if sweep <= 1e-6:
                sweep = 360.0

            hit = False
            hit_reason = ""
            # 1) Check sector boundary points (center, both radial rays, arc curve) against expanded label box
            if ex0 <= cx <= ex1 and ey0 <= cy <= ey1:
                hit = True
                hit_reason = "door_hinge_inside_label_clearance"
            if not hit:
                steps_arc = max(18, int(math.ceil(sweep / 2.0)))
                for i in range(steps_arc + 1):
                    ang_rad = math.radians(a0 + sweep * (i / steps_arc))
                    ax = cx + r * math.cos(ang_rad)
                    ay = cy + r * math.sin(ang_rad)
                    if ex0 <= ax <= ex1 and ey0 <= ay <= ey1:
                        hit = True
                        hit_reason = f"door_swing_arc_intersects_label_at_deg_{round(a0 + sweep * (i / steps_arc), 1)}"
                        break
            if not hit:
                for ray_deg in (a0, a0 + sweep):
                    rad = math.radians(ray_deg)
                    for k in range(1, 21):
                        frac = k / 20.0
                        rx = cx + r * frac * math.cos(rad)
                        ry = cy + r * frac * math.sin(rad)
                        if ex0 <= rx <= ex1 and ey0 <= ry <= ey1:
                            hit = True
                            hit_reason = f"door_leaf_ray_intersects_label_at_deg_{round(ray_deg, 1)}"
                            break
                    if hit:
                        break
            # 2) Check dense sample grid over label bbox against door swing sector (+ clearance)
            if not hit:
                nx, ny = 9, 9
                for ix in range(nx):
                    px = x0 + (x1 - x0) * (ix / (nx - 1))
                    for iy in range(ny):
                        py = y0 + (y1 - y0) * (iy / (ny - 1))
                        if _point_in_sector(px, py, cx, cy, r + clearance_mm, a0, a1):
                            hit = True
                            hit_reason = "label_interior_overlaps_door_swing_sector"
                            break
                    if hit:
                        break

            if hit:
                collisions.append(
                    {
                        "label_id": lbl.get("id"),
                        "label_text": lbl.get("text"),
                        "label_bbox": [x0, y0, x1, y1],
                        "door_id": ds.get("id"),
                        "door_center": [cx, cy],
                        "door_radius_mm": r,
                        "door_sweep_deg": [a0, a1],
                        "reason": hit_reason,
                    }
                )

    return {
        "pass": len(collisions) == 0,
        "labels_checked": len(labels or []),
        "door_swings_checked": len(door_swings or []),
        "clearance_mm": clearance_mm,
        "collision_count": len(collisions),
        "collisions": collisions,
    }


def audit_room_split_area_balance(
    *,
    gross_parent_room_m2: float,
    child_room_areas_m2: Sequence[float],
    measured_wall_segment_areas_m2: Sequence[float],
    measured_door_threshold_area_m2: float,
    table_reported_wall_net_m2: Optional[float],
    table_reported_threshold_m2: Optional[float],
    table_reported_gross_strip_m2: Optional[float] = None,
    tol_m2: float = 0.02,
) -> Dict[str, Any]:
    """Verify net partition masonry wall area vs door threshold area reconciliation without hardcoded strip totals."""
    issues: List[str] = []
    child_sum = round(sum(float(a) for a in child_room_areas_m2), 4)
    measured_wall_net = round(sum(float(a) for a in measured_wall_segment_areas_m2), 4)
    measured_thresh = round(float(measured_door_threshold_area_m2), 4)
    measured_gross_strip = round(measured_wall_net + measured_thresh, 4)
    reconciled_total = round(child_sum + measured_wall_net + measured_thresh, 4)
    delta_parent = round(reconciled_total - float(gross_parent_room_m2), 4)

    if abs(delta_parent) > tol_m2:
        issues.append(
            f"AREA_CONSERVATION_MISMATCH: child({child_sum}) + wall_net({measured_wall_net}) + threshold({measured_thresh}) = {reconciled_total} != parent({gross_parent_room_m2})"
        )
    if table_reported_wall_net_m2 is None:
        issues.append("MISSING_TABLE_WALL_NET_AREA")
    elif abs(float(table_reported_wall_net_m2) - measured_wall_net) > tol_m2:
        issues.append(
            f"TABLE_WALL_NET_MISMATCH: table={table_reported_wall_net_m2} != measured_net_masonry={measured_wall_net} (gross_strip={measured_gross_strip})"
        )
    if measured_thresh > tol_m2:
        if table_reported_threshold_m2 is None:
            issues.append(
                f"MISSING_DOOR_THRESHOLD_SEPARATION: measured threshold={measured_thresh} m² was omitted from table"
            )
        elif abs(float(table_reported_threshold_m2) - measured_thresh) > tol_m2:
            issues.append(
                f"TABLE_DOOR_THRESHOLD_MISMATCH: table={table_reported_threshold_m2} != measured={measured_thresh}"
            )
    if table_reported_gross_strip_m2 is not None and abs(float(table_reported_gross_strip_m2) - measured_gross_strip) > tol_m2:
        issues.append(
            f"TABLE_GROSS_STRIP_MISMATCH: table={table_reported_gross_strip_m2} != measured={measured_gross_strip}"
        )

    return {
        "pass": len(issues) == 0,
        "gross_parent_room_m2": round(float(gross_parent_room_m2), 4),
        "child_rooms_sum_m2": child_sum,
        "measured_wall_net_m2": measured_wall_net,
        "measured_door_threshold_area_m2": measured_thresh,
        "measured_gross_strip_m2": measured_gross_strip,
        "reconciled_total_m2": reconciled_total,
        "delta_vs_parent_m2": delta_parent,
        "table_reported_wall_net_m2": table_reported_wall_net_m2,
        "table_reported_threshold_m2": table_reported_threshold_m2,
        "table_reported_gross_strip_m2": table_reported_gross_strip_m2,
        "issues": issues,
    }


def _bbox_from_any(obj: Any) -> Optional[Tuple[float, float, float, float]]:
    if isinstance(obj, (list, tuple)) and len(obj) == 4:
        return (float(obj[0]), float(obj[1]), float(obj[2]), float(obj[3]))
    if isinstance(obj, dict):
        if "min" in obj and "max" in obj:
            mn, mx = obj["min"], obj["max"]
            return (float(mn["x"]), float(mn["y"]), float(mx["x"]), float(mx["y"]))
        if "bbox" in obj:
            return _bbox_from_any(obj["bbox"])
        if "bounds" in obj:
            return _bbox_from_any(obj["bounds"])
    return None


def _aabb_overlap_metrics(
    a: Tuple[float, float, float, float],
    b: Tuple[float, float, float, float],
    clearance_mm: float = 0.0,
) -> Tuple[bool, float, float]:
    ax0, ay0, ax1, ay1 = min(a[0], a[2]), min(a[1], a[3]), max(a[0], a[2]), max(a[1], a[3])
    bx0, by0, bx1, by1 = min(b[0], b[2]), min(b[1], b[3]), max(b[0], b[2]), max(b[1], b[3])
    dx = max(0.0, max(bx0 - ax1, ax0 - bx1))
    dy = max(0.0, max(by0 - ay1, ay0 - by1))
    dist = math.hypot(dx, dy)
    ov_x = max(0.0, min(ax1, bx1) - max(ax0, bx0))
    ov_y = max(0.0, min(ay1, by1) - max(ay0, by0))
    ov_area = ov_x * ov_y
    return (dist < clearance_mm or ov_area > 0.0), round(dist, 2), round(ov_area, 2)


def _seg_to_aabb_dist(
    p1: Tuple[float, float],
    p2: Tuple[float, float],
    box: Tuple[float, float, float, float],
) -> float:
    """Exact minimum 2D distance between line segment p1-p2 and axis-aligned box (0.0 if intersecting/contained)."""
    bx0, by0, bx1, by1 = min(box[0], box[2]), min(box[1], box[3]), max(box[0], box[2]), max(box[1], box[3])
    # Endpoint inside box
    for px, py in (p1, p2):
        if bx0 <= px <= bx1 and by0 <= py <= by1:
            return 0.0
    # Liang-Barsky segment vs AABB intersection test
    dx = p2[0] - p1[0]
    dy = p2[1] - p1[1]
    t0, t1 = 0.0, 1.0
    for p, q in ((-dx, p1[0] - bx0), (dx, bx1 - p1[0]), (-dy, p1[1] - by0), (dy, by1 - p1[1])):
        if abs(p) < 1e-12:
            if q < 0:
                t0 = 2.0
                break
        else:
            r = q / p
            if p < 0:
                if r > t1:
                    t0 = 2.0
                    break
                if r > t0:
                    t0 = r
            else:
                if r < t0:
                    t0 = 2.0
                    break
                if r < t1:
                    t1 = r
    if t0 <= t1 and 0.0 <= t1 and t0 <= 1.0:
        return 0.0
    # Minimum distance between segment and the 4 box edges / corners
    corners = [(bx0, by0), (bx1, by0), (bx1, by1), (bx0, by1)]
    def _pt_seg(pt, a, b):
        abx, aby = b[0] - a[0], b[1] - a[1]
        l2 = abx * abx + aby * aby
        if l2 < 1e-12:
            return math.hypot(pt[0] - a[0], pt[1] - a[1])
        t = max(0.0, min(1.0, ((pt[0] - a[0]) * abx + (pt[1] - a[1]) * aby) / l2))
        return math.hypot(pt[0] - (a[0] + t * abx), pt[1] - (a[1] + t * aby))
    best = min(_pt_seg(c, p1, p2) for c in corners)
    for i in range(4):
        c1, c2 = corners[i], corners[(i + 1) % 4]
        best = min(best, _pt_seg(p1, c1, c2), _pt_seg(p2, c1, c2))
    return best


def audit_actual_entity_collisions(
    placed_annotations: Sequence[Dict[str, Any]],
    scene_obstacles: Sequence[Dict[str, Any]],
    clearance_mm: float = 40.0,
) -> Dict[str, Any]:
    """Audit ACTUAL AutoCAD-queried bounds of placed MTEXT/DIM/MLeader (including ALL MLeader stem/dogleg segments!)
    against furniture, axes, walls, door swings, existing DIMs & symbols."""
    collisions: List[Dict[str, Any]] = []
    for ann in (placed_annotations or []):
        ab = _bbox_from_any(ann)
        if ab is None:
            collisions.append({
                "annotation_id": ann.get("id") or ann.get("handle"),
                "annotation_kind": ann.get("kind"),
                "reason": "MISSING_ACTUAL_CAD_BOUNDS",
            })
            continue
        ann_handle = str(ann.get("handle") or "").strip().upper()
        leader_segs = ann.get("leader_segments") or []
        for obs in (scene_obstacles or []):
            obs_handle = str(obs.get("handle") or "").strip().upper()
            if ann_handle and obs_handle and ann_handle == obs_handle:
                continue
            ob = _bbox_from_any(obs)
            if ob is None:
                continue
            # For thin axis lines use tighter horizontal/vertical contact check, otherwise full clearance_mm
            eff_clr = 10.0 if str(obs.get("category") or "") == "grid_axis" else float(clearance_mm)
            hit, dist_mm, ov_area = _aabb_overlap_metrics(ab, ob, clearance_mm=eff_clr)
            if hit:
                collisions.append({
                    "annotation_id": ann.get("id") or ann_handle,
                    "annotation_handle": ann_handle,
                    "annotation_kind": ann.get("kind") or ann.get("entity_type"),
                    "collision_part": "ANNOTATION_BBOX",
                    "obstacle_id": obs.get("id") or obs_handle,
                    "obstacle_handle": obs_handle,
                    "obstacle_category": obs.get("category") or "scene_entity",
                    "distance_mm": dist_mm,
                    "overlap_area_mm2": ov_area,
                    "clearance_required_mm": eff_clr,
                })
            # Check EVERY MLeader segment (arrow -> waypoints -> dogleg -> landing) against DIMs, texts, furniture, symbols!
            for s_idx, seg in enumerate(leader_segs):
                if not isinstance(seg, (list, tuple)) or len(seg) < 2:
                    continue
                sp1 = (float(seg[0][0]), float(seg[0][1])) if isinstance(seg[0], (list, tuple)) else (float(seg[0]["x"]), float(seg[0]["y"]))
                sp2 = (float(seg[1][0]), float(seg[1][1])) if isinstance(seg[1], (list, tuple)) else (float(seg[1]["x"]), float(seg[1]["y"]))
                seg_clr = 15.0 if str(obs.get("category") or "") in ("existing_dim", "text", "symbol", "grid_axis") else float(clearance_mm)
                s_dist = _seg_to_aabb_dist(sp1, sp2, ob)
                if s_dist < seg_clr:
                    collisions.append({
                        "annotation_id": ann.get("id") or ann_handle,
                        "annotation_handle": ann_handle,
                        "annotation_kind": ann.get("kind") or ann.get("entity_type"),
                        "collision_part": f"LEADER_SEGMENT_{s_idx}",
                        "obstacle_id": obs.get("id") or obs_handle,
                        "obstacle_handle": obs_handle,
                        "obstacle_category": obs.get("category") or "scene_entity",
                        "distance_mm": round(s_dist, 2),
                        "overlap_area_mm2": 0.0,
                        "clearance_required_mm": seg_clr,
                    })
    return {
        "pass": len(collisions) == 0,
        "annotations_checked": len(placed_annotations or []),
        "obstacles_checked": len(scene_obstacles or []),
        "clearance_mm": clearance_mm,
        "collision_count": len(collisions),
        "collisions": collisions,
    }


def audit_partition_furniture_and_walkway(
    partition_bbox: Sequence[float],
    door_opening_bbox: Sequence[float],
    room_furniture: Sequence[Dict[str, Any]],
    *,
    min_walkway_mm: float = 600.0,
) -> Dict[str, Any]:
    """Check whether a proposed partition crosses original furniture or pinches bed/door walkway (< min_walkway_mm).

    Never silently moves original furniture; emits concrete clashes and walkway measurements for KTS review.
    """
    pb = _bbox_from_any(partition_bbox)
    db = _bbox_from_any(door_opening_bbox)
    assert pb is not None and db is not None
    clashes: List[Dict[str, Any]] = []
    walkway_issues: List[Dict[str, Any]] = []
    min_walkway: Optional[float] = None

    for fx in (room_furniture or []):
        fb = _bbox_from_any(fx)
        if fb is None:
            continue
        hit, dist_mm, ov_area = _aabb_overlap_metrics(pb, fb, clearance_mm=1.0)
        if hit and ov_area > 10.0:
            clashes.append({
                "furniture_id": fx.get("id") or fx.get("handle"),
                "handle": fx.get("handle"),
                "kind": fx.get("kind") or "furniture",
                "overlap_area_mm2": ov_area,
                "reason": "PARTITION_INTERSECTS_EXISTING_FURNITURE",
            })
        # Check walkway clearance from furniture to partition & door opening
        _dh, door_dist_mm, _dov = _aabb_overlap_metrics(db, fb, clearance_mm=0.0)
        _ph, part_dist_mm, _pov = _aabb_overlap_metrics(pb, fb, clearance_mm=0.0)
        eff_walk = min(door_dist_mm, part_dist_mm) if not (hit and ov_area > 10.0) else 0.0
        if str(fx.get("kind") or "").lower() in ("bed", "giuong", "sofa", "desk", "table"):
            if min_walkway is None or eff_walk < min_walkway:
                min_walkway = eff_walk
            if eff_walk < float(min_walkway_mm):
                walkway_issues.append({
                    "furniture_id": fx.get("id") or fx.get("handle"),
                    "handle": fx.get("handle"),
                    "kind": fx.get("kind"),
                    "measured_walkway_mm": round(eff_walk, 1),
                    "required_min_walkway_mm": float(min_walkway_mm),
                    "reason": "INSUFFICIENT_WALKWAY_CLEARANCE",
                })

    passed = (len(clashes) == 0) and (len(walkway_issues) == 0)
    return {
        "pass": passed,
        "needs_architect_review": not passed,
        "furniture_checked": len(room_furniture or []),
        "furniture_clashes": clashes,
        "walkway_issues": walkway_issues,
        "min_measured_walkway_mm": round(min_walkway, 1) if min_walkway is not None else None,
        "required_min_walkway_mm": float(min_walkway_mm),
        "original_furniture_moved": False,
    }


def audit_partition_feasibility_and_circulation(
    scenario: Dict[str, Any],
    *,
    cad_write_ok: Optional[bool] = None,
    mleader_collision_audit: Optional[Dict[str, Any]] = None,
    provenance_audit: Optional[Dict[str, Any]] = None,
) -> Dict[str, Any]:
    """Full R3 architectural feasibility + continuous circulation + 5-axis verdict wrapper.

    Delegates pure geometry, expanded visible block checks, sliding glazing wall-end support,
    door assembly jamb/frame verification, continuous walkable circulation pathfinding, and
    privacy/sightline checks to `architectural_feasibility.evaluate_partition_feasibility`,
    then fuses actual CAD/MLeader collision audit & data-provenance audit into 5 strictly
    separated verdicts (`cad_write`, `collision`, `usability_and_circulation`,
    `data_provenance`, `architectural_approval`).
    """
    import architectural_feasibility as _af

    feas = _af.evaluate_partition_feasibility(scenario)
    v5 = dict(feas.get("separated_verdicts") or {})
    if cad_write_ok is not None:
        v5["cad_write_verdict"] = "PASS" if cad_write_ok else "FAIL"
    else:
        v5["cad_write_verdict"] = "BLOCKED_BEFORE_WRITE" if not feas["allow_write"] else "NOT_EXECUTED"

    ml_ok = True if mleader_collision_audit is None else bool(mleader_collision_audit.get("pass"))
    geom_coll_ok = (v5.get("collision_verdict") == "PASS")
    v5["collision_verdict"] = "PASS" if (geom_coll_ok and ml_ok) else "FAIL"

    if provenance_audit is not None:
        v5["data_provenance_verdict"] = "PASS" if bool(provenance_audit.get("pass")) else "FAIL"

    feas["mleader_collision_audit"] = mleader_collision_audit
    feas["provenance_audit"] = provenance_audit
    feas["separated_verdicts"] = v5
    return feas


def diff_neighbor_entity_snapshots(
    before_entities: Sequence[Dict[str, Any]],
    after_entities: Sequence[Dict[str, Any]],
    *,
    pos_tol_mm: float = 0.05,
) -> Dict[str, Any]:
    """Full field-by-field before/after diff of neighbor entities (bounds, geometry, layer, color, type, text/attributes)."""
    b_map = {str(e.get("handle") or "").strip().upper(): e for e in (before_entities or []) if e.get("handle")}
    a_map = {str(e.get("handle") or "").strip().upper(): e for e in (after_entities or []) if e.get("handle")}
    diffs: List[Dict[str, Any]] = []
    missing_handles: List[str] = []

    for h, be in sorted(b_map.items()):
        ae = a_map.get(h)
        if ae is None:
            missing_handles.append(h)
            diffs.append({"handle": h, "field": "existence", "before": "present", "after": "missing"})
            continue
        ent_changes: List[Dict[str, Any]] = []
        for fld in ("entity_type", "layer", "color", "color_index", "linetype", "lineweight"):
            if be.get(fld) != ae.get(fld):
                ent_changes.append({"field": fld, "before": be.get(fld), "after": ae.get(fld)})
        bb = _bbox_from_any(be.get("bounds"))
        ab = _bbox_from_any(ae.get("bounds"))
        if (bb is None) != (ab is None):
            ent_changes.append({"field": "bounds", "before": bb, "after": ab})
        elif bb is not None and ab is not None:
            max_delta = max(abs(bb[i] - ab[i]) for i in range(4))
            if max_delta > pos_tol_mm:
                ent_changes.append({"field": "bounds", "before": list(bb), "after": list(ab), "max_delta_mm": round(max_delta, 4)})
        bg = be.get("geometry") or {}
        ag = ae.get("geometry") or {}
        for gfld in ("kind", "plain_text", "content", "block_name"):
            if bg.get(gfld) != ag.get(gfld):
                ent_changes.append({"field": f"geometry.{gfld}", "before": bg.get(gfld), "after": ag.get(gfld)})
        for nfld in ("length", "area", "radius", "rotation_rad"):
            bv, av = bg.get(nfld), ag.get(nfld)
            if (bv is None) != (av is None):
                ent_changes.append({"field": f"geometry.{nfld}", "before": bv, "after": av})
            elif bv is not None and av is not None and abs(float(bv) - float(av)) > pos_tol_mm:
                ent_changes.append({"field": f"geometry.{nfld}", "before": bv, "after": av})
        if (be.get("attributes") or {}) != (ae.get("attributes") or {}):
            ent_changes.append({"field": "attributes", "before": be.get("attributes"), "after": ae.get("attributes")})
        if ent_changes:
            diffs.append({"handle": h, "changes": ent_changes})

    return {
        "pass": len(diffs) == 0 and len(missing_handles) == 0,
        "entities_checked": len(b_map),
        "missing_handles": missing_handles,
        "changed_count": len(diffs),
        "diffs": diffs,
    }


def verify_logo_collision_test_evidence(
    *,
    requested_valid: bool,
    requested_status: str,
    requested_collisions: Sequence[Dict[str, Any]],
    expected_logo_handle: str,
    clean_zone_proposed_position: Optional[Dict[str, Any]] = None,
) -> Dict[str, Any]:
    """Validate that a logo/titleblock collision check truly collided INSIDE an approved zone (never OUTSIDE_ZONE)."""
    issues: List[str] = []
    status_u = str(requested_status or "").strip().upper()
    if requested_valid:
        issues.append("LOGO_OVERLAP_WAS_ACCEPTED: requested_valid=True despite target overlap on logo")
    if status_u != "COLLISION":
        issues.append(
            f"VACUOUS_NON_COLLISION_REJECTION: requested_status='{status_u}' (expected 'COLLISION' inside approved zone, not '{status_u}')"
        )
    colls = list(requested_collisions or [])
    if not colls:
        issues.append("EMPTY_COLLISION_LIST: requested_collisions is empty")
    target_h = str(expected_logo_handle or "").strip().upper()
    matched_handles: List[str] = []
    for c in colls:
        ch = str(c.get("handle") or c.get("entity_handle") or c.get("id") or "").strip().upper()
        parts = [p.strip() for p in ch.split(":") if p.strip()]
        if target_h and (ch == target_h or target_h in parts):
            matched_handles.append(ch)
    if target_h and not matched_handles:
        issues.append(
            f"TARGET_LOGO_HANDLE_NOT_IN_COLLISIONS: expected handle '{target_h}' not found in {[c.get('handle') for c in colls]}"
        )
    if clean_zone_proposed_position is None:
        issues.append("MISSING_CLEAN_ZONE_CONTROL_SHIFT: must also verify clean-zone placement control")
    return {
        "pass": len(issues) == 0,
        "requested_valid": requested_valid,
        "requested_status": status_u,
        "collision_count": len(colls),
        "matched_target_handles": matched_handles,
        "clean_zone_control_verified": clean_zone_proposed_position is not None,
        "issues": issues,
    }


def verify_plot_deliverable(
    pdf_path: Optional[Path] = None,
    raster_png_path: Optional[Path] = None,
    plot_config: Optional[Dict[str, Any]] = None,
    expected_paper_mm: Optional[Tuple[float, float]] = None,
    expected_page_count: int = 1,
    expected_vietnamese_terms: Optional[Sequence[str]] = None,
    require_plot_style_sheet: bool = True,
    require_pdf: bool = False,
    min_vector_ops: int = 10,
    margin_mm: float = 5.0,
    protected_zones_norm: Optional[Sequence[Dict[str, Any]]] = None,
    annotate_output_path: Optional[Path] = None,
) -> Dict[str, Any]:
    """Combined PDF content + plot metadata + raster pixel sheet verifier."""
    defects: List[Dict[str, Any]] = []
    checked_scope: List[str] = []

    if require_pdf and (pdf_path is None or not Path(pdf_path).exists()):
        defects.append(
            {
                "code": "MISSING_PDF_DELIVERABLE",
                "message": f"require_pdf=True but no real plotted PDF file was provided or found (pdf_path={pdf_path}).",
            }
        )
    if require_pdf and require_plot_style_sheet and plot_config is None:
        defects.append(
            {
                "code": "MISSING_PLOT_STYLE_TABLE",
                "message": "require_pdf=True and require_plot_style_sheet=True require plot_config metadata with CTB/STB plot style sheet.",
            }
        )

    # 1. Plot config check (CTB/STB, paper size, units, orientation, scale)
    if plot_config is not None:
        checked_scope.append("plot_config_metadata")
        ctb = (plot_config.get("plot_style_sheet") or "").strip()
        if require_plot_style_sheet and not (ctb.lower().endswith(".ctb") or ctb.lower().endswith(".stb")):
            defects.append(
                {
                    "code": "MISSING_PLOT_STYLE_TABLE",
                    "message": f"Plot style sheet (CTB/STB) missing or invalid: '{ctb}'",
                }
            )
        units = (plot_config.get("plot_paper_units") or "").lower()
        if units not in ("millimeters", "mm", "inches"):
            defects.append(
                {
                    "code": "UNIT_OR_SCALE_MISMATCH",
                    "message": f"Unsupported or missing plot_paper_units: '{units}'",
                }
            )
        s_num = plot_config.get("plot_scale_numerator")
        s_den = plot_config.get("plot_scale_denominator")
        if s_num is None or s_den is None or float(s_num) <= 0 or float(s_den) <= 0:
            defects.append(
                {
                    "code": "UNIT_OR_SCALE_MISMATCH",
                    "message": f"Invalid plot scale ({s_num}:{s_den})",
                }
            )
        rot = (plot_config.get("plot_rotation") or "").strip()
        if not rot:
            defects.append(
                {
                    "code": "ORIENTATION_UNSPECIFIED",
                    "message": "Plot orientation/rotation is missing.",
                }
            )
        if expected_paper_mm is not None:
            pw = plot_config.get("paper_width_mm")
            ph = plot_config.get("paper_height_mm")
            if pw is None or ph is None or abs(float(pw) - expected_paper_mm[0]) > 3.0 or abs(float(ph) - expected_paper_mm[1]) > 3.0:
                defects.append(
                    {
                        "code": "PAPER_SIZE_MISMATCH",
                        "message": f"Config paper size ({pw}x{ph} mm) does not match expected {expected_paper_mm[0]}x{expected_paper_mm[1]} mm.",
                    }
                )

    # 2. PDF content inspection
    pdf_info: Optional[Dict[str, Any]] = None
    if pdf_path is not None:
        checked_scope.append("pdf_structure_vectors_and_text")
        pdf_info = inspect_pdf_content(pdf_path)
        if not pdf_info.get("valid_pdf_header"):
            defects.append({"code": "INVALID_PDF", "message": pdf_info.get("error", "Invalid PDF")})
        else:
            if pdf_info["page_count"] != expected_page_count:
                defects.append(
                    {
                        "code": "WRONG_PAGE_COUNT",
                        "message": f"Expected {expected_page_count} page(s), found {pdf_info['page_count']}.",
                    }
                )
            if expected_paper_mm is not None and pdf_info["media_boxes"]:
                mb = pdf_info["media_boxes"][0]
                if abs(mb["width_mm"] - expected_paper_mm[0]) > 3.0 or abs(mb["height_mm"] - expected_paper_mm[1]) > 3.0:
                    defects.append(
                        {
                            "code": "PAPER_SIZE_MISMATCH",
                            "message": f"PDF MediaBox ({mb['width_mm']}x{mb['height_mm']} mm) != expected {expected_paper_mm[0]}x{expected_paper_mm[1]} mm.",
                        }
                    )
            if pdf_info["vector_ops_count"] < min_vector_ops:
                defects.append(
                    {
                        "code": "MISSING_LINEWORK",
                        "message": f"PDF vector operations ({pdf_info['vector_ops_count']}) below minimum threshold ({min_vector_ops}).",
                    }
                )
            # Check vector geometry clipping beyond printable margins
            if pdf_info["media_boxes"] and pdf_info["vector_bounds_mm"]:
                mb = pdf_info["media_boxes"][0]
                vb = pdf_info["vector_bounds_mm"]
                if (
                    vb["min_x_mm"] < margin_mm - 0.5
                    or vb["min_y_mm"] < margin_mm - 0.5
                    or vb["max_x_mm"] > mb["width_mm"] - margin_mm + 0.5
                    or vb["max_y_mm"] > mb["height_mm"] - margin_mm + 0.5
                ):
                    defects.append(
                        {
                            "code": "CLIPPED_TABLE_OR_MARGIN_OVERFLOW",
                            "message": f"Vector geometry bounds {vb} exceed printable margin ({margin_mm} mm inside {mb['width_mm']}x{mb['height_mm']} mm).",
                        }
                    )
            if expected_vietnamese_terms:
                # Check against extracted text streams + optional embedded manifest
                corpus = unicodedata.normalize("NFC", " ".join(pdf_info["extracted_texts"]))
                missing_terms = [
                    t for t in expected_vietnamese_terms
                    if unicodedata.normalize("NFC", t).lower() not in corpus.lower()
                ]
                if pdf_info["has_replacement_glyph"]:
                    defects.append(
                        {
                            "code": "MISSING_VIETNAMESE_TEXT",
                            "message": "Detected replacement/corrupted glyph markers (U+FFFD or '???') in PDF text.",
                        }
                    )
                if missing_terms:
                    defects.append(
                        {
                            "code": "MISSING_VIETNAMESE_TEXT",
                            "message": f"Expected Vietnamese text term(s) missing in PDF: {missing_terms}",
                            "missing_terms": missing_terms,
                        }
                    )

    # 3. Raster pixel inspection
    raster_info: Optional[Dict[str, Any]] = None
    if raster_png_path is not None:
        checked_scope.append("raster_pixel_inspection")
        defect_codes = [d["code"] for d in defects]
        raster_info = inspect_raster_image(
            raster_png_path,
            protected_zones_norm=protected_zones_norm,
            annotate_output_path=annotate_output_path,
            extra_defects_to_annotate=defect_codes,
        )
        if raster_info["is_blank_page"]:
            defects.append(
                {
                    "code": "BLANK_PAGE",
                    "message": f"Raster sheet appears blank (ink_ratio={raster_info['ink_ratio']}).",
                }
            )
        if raster_info["margin_overflow_edges"]:
            defects.append(
                {
                    "code": "CLIPPED_TABLE_OR_MARGIN_OVERFLOW",
                    "message": f"Raster ink intrudes into outer plot margin edge(s): {raster_info['margin_overflow_edges']}.",
                }
            )
        for zc in raster_info["zone_collisions"]:
            defects.append(
                {
                    "code": "CLIPPED_TABLE_OR_MARGIN_OVERFLOW",
                    "message": f"Raster ink collides with protected zone '{zc['zone_name']}' (ink_ratio={zc['ink_ratio']} > {zc['max_allowed_ink_ratio']}).",
                }
            )

    return {
        "verdict": "PASS" if not defects else "FAIL",
        "checked_scope": checked_scope,
        "defect_count": len(defects),
        "defects": defects,
        "pdf_inspection": pdf_info,
        "raster_inspection": raster_info,
    }


def main() -> int:
    ap = argparse.ArgumentParser(description="Verify plotted architectural PDF and/or raster PNG sheet.")
    ap.add_argument("--pdf", type=Path, default=None)
    ap.add_argument("--png", type=Path, default=None)
    ap.add_argument("--paper-w-mm", type=float, default=None)
    ap.add_argument("--paper-h-mm", type=float, default=None)
    ap.add_argument("--pages", type=int, default=1)
    ap.add_argument("--expect-vn", action="append", default=[])
    ap.add_argument("--annotate-png", type=Path, default=None)
    ap.add_argument("--out-json", type=Path, default=None)
    args = ap.parse_args()

    paper = (args.paper_w_mm, args.paper_h_mm) if (args.paper_w_mm and args.paper_h_mm) else None
    res = verify_plot_deliverable(
        pdf_path=args.pdf,
        raster_png_path=args.png,
        expected_paper_mm=paper,
        expected_page_count=args.pages,
        expected_vietnamese_terms=args.expect_vn or None,
        require_plot_style_sheet=False,
        annotate_output_path=args.annotate_png,
    )
    if args.out_json:
        args.out_json.parent.mkdir(parents=True, exist_ok=True)
        args.out_json.write_text(json.dumps(res, indent=2, ensure_ascii=False), encoding="utf-8")
    print(json.dumps(res, indent=2, ensure_ascii=False))
    return 0 if res["verdict"] == "PASS" else 1


if __name__ == "__main__":
    raise SystemExit(main())
