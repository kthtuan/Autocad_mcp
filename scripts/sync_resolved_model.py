#!/usr/bin/env python3
"""
MCP_AutoCAD v0.3.0-alpha.11.1 — P0.6 Three-Layer Data Synchronization Engine
===========================================================================
Strict 3-layer separation:
  1. raw_model      — Immutable raw recognition output directly from AutoCAD MCP
  2. resolved_model — Post-dossier / post-reconciliation / deduplicated model with full change_log[]
  3. approved_model — Architect-approved snapshot ready for official BOQ / CAD Table / SketchUp handoff

Guarantees:
  - Stable scan-order-independent `persistent_id` for every space, opening, fixture, wall, column, 2.5D element
  - Auditable `change_log[]` (who, when, action, old -> new, reason, evidence)
  - Zero rejected/excluded false positives remaining in resolved/approved BOQ, CAD Table, Overlay, or SketchUp intermediate
  - Xref / nested instance deduplication without mutating `raw_model`
  - Idempotent re-application (`SYNC-09`) and lossless rollback to `raw_model` (`SYNC-10`)
  - Synchronized generation of JSON + Excel (raw & resolved) + CAD Table + Overlay JSON + SketchUp intermediate
"""

import argparse
import copy
import datetime
import hashlib
import json
import os
import sys
from typing import Any, Dict, List, Optional, Tuple


def canonical_hash(obj: Any) -> str:
    raw = json.dumps(obj, sort_keys=True, ensure_ascii=False, separators=(",", ":")).encode("utf-8")
    return hashlib.sha256(raw).hexdigest()


def _round_bin(val: float, step: float = 50.0) -> int:
    return int(round(float(val) / step) * step)


def _space_centroid(sp: Dict[str, Any]) -> Tuple[float, float]:
    poly = sp.get("boundary_polygon") or []
    if poly:
        xs = [float(p.get("x", 0.0)) for p in poly]
        ys = [float(p.get("y", 0.0)) for p in poly]
        return (sum(xs) / len(xs), sum(ys) / len(ys))
    bb = sp.get("bounds") or {}
    mn = bb.get("min") or {}
    mx = bb.get("max") or {}
    return (
        0.5 * (float(mn.get("x", 0.0)) + float(mx.get("x", 0.0))),
        0.5 * (float(mn.get("y", 0.0)) + float(mx.get("y", 0.0))),
    )


def compute_persistent_id(drawing_id: str, category: str, item: Dict[str, Any]) -> str:
    """
    Scan-order-independent persistent ID (P0.6.2).
    Never depends on sequential SP-xx / OP-xx / EL25D-xx display indices!
    """
    existing = item.get("persistent_id")
    if existing and isinstance(existing, str) and not existing.startswith(("SP-", "OP-", "FIX-", "WALL-", "COL-", "EL25D-")):
        return existing

    prov = item.get("provenance") or {}
    handle = (prov.get("handle") or item.get("handle") or "").upper()
    path = [str(p).upper() for p in (prov.get("block_instance_path") or [])]

    if category == "space":
        bhash = item.get("boundary_hash") or ""
        cx, cy = _space_centroid(item)
        key = f"{drawing_id}|space|{bhash}|{_round_bin(cx, 50.0)},{_round_bin(cy, 50.0)}"
    elif category == "layered_25d":
        etype = item.get("element_type") or "unknown"
        evs = sorted(
            (str(e.get("handle") or "").upper(), str(e.get("layer") or "").upper())
            for e in (item.get("source_evidence") or [])
        )
        fp = item.get("footprint_polygon") or []
        cx = sum(float(p.get("x", 0.0)) for p in fp) / len(fp) if fp else 0.0
        cy = sum(float(p.get("y", 0.0)) for p in fp) / len(fp) if fp else 0.0
        ev_sig = ",".join(f"{h}:{l}" for h, l in evs[:8])
        key = f"{drawing_id}|25d|{etype}|{ev_sig}|{_round_bin(cx, 50.0)},{_round_bin(cy, 50.0)}"
    else:
        ctr = item.get("center") or {}
        if not ctr and item.get("bounds"):
            mn = item["bounds"].get("min") or {}
            mx = item["bounds"].get("max") or {}
            ctr = {
                "x": 0.5 * (float(mn.get("x", 0.0)) + float(mx.get("x", 0.0))),
                "y": 0.5 * (float(mn.get("y", 0.0)) + float(mx.get("y", 0.0))),
            }
        cx = _round_bin(float(ctr.get("x", 0.0)), 25.0)
        cy = _round_bin(float(ctr.get("y", 0.0)), 25.0)
        path_sig = "/".join(path)
        key = f"{drawing_id}|{category}|{handle}|{path_sig}|{cx},{cy}"

    digest = hashlib.sha256(key.encode("utf-8")).hexdigest()[:16]
    return f"pid:{category}:{digest}"


def _extract_report(payload: Dict[str, Any]) -> Tuple[Dict[str, Any], bool]:
    if "report" in payload and isinstance(payload["report"], dict):
        return payload["report"], True
    return payload, False


def _attach_persistent_ids(report: Dict[str, Any]) -> List[Dict[str, Any]]:
    drawing_id = str(report.get("drawing_id") or report.get("source_drawing_name") or "dwg")
    mapping: List[Dict[str, Any]] = []
    buckets = [
        ("space", "spaces", "space_id"),
        ("opening", "openings", "opening_id"),
        ("fixture", "fixtures", "fixture_id"),
        ("wall", "walls", "wall_id"),
        ("column", "columns", "column_id"),
        ("layered_25d", "layered_elements", "element_id"),
    ]
    for cat, list_key, id_key in buckets:
        for item in (report.get(list_key) or []):
            pid = compute_persistent_id(drawing_id, cat, item)
            item["persistent_id"] = pid
            display_id = item.get(id_key) or ""
            if "display_id" not in item or not item["display_id"]:
                item["display_id"] = display_id
            mapping.append({
                "category": cat,
                "persistent_id": pid,
                "display_id": display_id,
                "handle": (item.get("provenance") or {}).get("handle") or "",
                "boundary_hash": item.get("boundary_hash"),
            })
    return mapping


def _find_target(report: Dict[str, Any], category: str, target_pid: Optional[str], target_display_id: Optional[str]):
    list_key, id_key = {
        "space": ("spaces", "space_id"),
        "opening": ("openings", "opening_id"),
        "fixture": ("fixtures", "fixture_id"),
        "wall": ("walls", "wall_id"),
        "column": ("columns", "column_id"),
        "layered_25d": ("layered_elements", "element_id"),
    }[category]
    items = report.get(list_key) or []
    for idx, it in enumerate(items):
        if target_pid and it.get("persistent_id") == target_pid:
            return list_key, idx, it
    for idx, it in enumerate(items):
        if target_display_id and (it.get(id_key) == target_display_id or it.get("display_id") == target_display_id):
            return list_key, idx, it
    return list_key, None, None


def _rebuild_autocad_tables(report: Dict[str, Any]) -> List[Dict[str, Any]]:
    floor = report.get("floor_label") or "Tang"
    opt = report.get("option_label") or "Mac dinh"
    layer = report.get("data_layer") or "raw_model"
    spaces = report.get("spaces") or []
    openings = report.get("openings") or []
    layered = report.get("layered_elements") or []

    room_tbl = {
        "title": f"BẢNG THỐNG KÊ PHÒNG [{layer}] - {floor} ({opt})",
        "headers": ["Mã vùng", "Mã phòng", "Tên phòng", "Công năng", "DT (m²)", "Chu vi (m)", "Trạng thái"],
        "rows": [
            [
                sp.get("space_id", ""),
                sp.get("room_code") or "-",
                sp.get("existing_name") or "-",
                sp.get("proposed_function") or "",
                f"{float(sp.get('area_m2', 0.0)):.2f}",
                f"{float(sp.get('perimeter_m', 0.0)):.2f}",
                sp.get("confirmation_status") or "chờ_xác_nhận",
            ]
            for sp in spaces
        ],
    }

    door_rows = []
    for op in openings:
        dm = op.get("door_metrics") or {}
        mark = op.get("project_mark") or "CHUA_XAC_MINH"
        ow = dm.get("opening_width_mm")
        if ow is None:
            ow = float(op.get("width_mm", 0.0))
        fd = dm.get("frame_depth_mm")
        door_rows.append([
            mark,
            op.get("opening_kind", ""),
            f"{float(ow):.0f}",
            "" if fd is None else f"{float(fd):.0f}",
            op.get("mark_status") or "unverified",
            op.get("persistent_id") or op.get("opening_id", ""),
        ])
    door_tbl = {
        "title": f"BẢNG THỐNG KÊ CỬA [{layer}] - {floor} ({opt})",
        "headers": ["Mã cửa gốc", "Loại cửa", "Rộng ô mở (mm)", "Dày khung (mm)", "Trạng thái mã", "Persistent ID"],
        "rows": door_rows,
    }

    l25_rows = []
    for el in layered:
        zmin = el.get("z_min_mm")
        zmax = el.get("z_max_mm")
        l25_rows.append([
            el.get("element_id", ""),
            el.get("element_type", ""),
            el.get("label", ""),
            f"{float(el.get('area_m2', 0.0)):.3f}",
            "unknown" if zmin is None else f"{float(zmin):.0f}",
            "unknown" if zmax is None else f"{float(zmax):.0f}",
            el.get("verification_status", "unknown"),
        ])
    l25_tbl = {
        "title": f"BẢNG CẤU KIỆN 2.5D [{layer}] - {floor} ({opt})",
        "headers": ["Mã 2.5D", "Loại", "Mô tả", "DT (m²)", "z_min (mm)", "z_max (mm)", "Xác minh"],
        "rows": l25_rows,
    }
    return [room_tbl, door_tbl, l25_tbl]


def _rebuild_sketchup_intermediate(report: Dict[str, Any]) -> Dict[str, Any]:
    """
    Rebuild neutral mm SketchUp intermediate strictly from the active data layer.
    - ZERO excluded/rejected items
    - ZERO invented Z values (elements lacking verified z_min_mm/z_max_mm stay null and listed in z_blocked_elements)
    - auto_3d_generation_enabled is ALWAYS False
    """
    layer = report.get("data_layer") or "raw_model"
    rev = report.get("snapshot_revision") or "rev-0"
    objects: List[Dict[str, Any]] = []
    z_blocked: List[Dict[str, Any]] = []

    for sp in (report.get("spaces") or []):
        pid = sp.get("persistent_id") or sp.get("space_id")
        z_fl = sp.get("floor_level_m")
        z_mm = round(float(z_fl) * 1000.0, 1) if z_fl is not None else None
        obj = {
            "persistent_id": pid,
            "display_id": sp.get("space_id"),
            "object_type": sp.get("space_category", "room"),
            "name": sp.get("existing_name") or sp.get("proposed_function"),
            "room_code": sp.get("room_code"),
            "footprint_polygon_mm": sp.get("boundary_polygon") or [],
            "footprint_holes_mm": sp.get("boundary_holes") or [],
            "area_m2": sp.get("area_m2"),
            "z_min_mm": z_mm,
            "z_max_mm": None,
            "confirmation_status": sp.get("confirmation_status"),
            "ready_for_3d_extrusion": False,
        }
        objects.append(obj)
        if z_mm is None:
            z_blocked.append({
                "persistent_id": pid,
                "display_id": sp.get("space_id"),
                "object_type": "space",
                "reason": "missing_verified_floor_and_ceiling_z",
            })

    for op in (report.get("openings") or []):
        pid = op.get("persistent_id") or op.get("opening_id")
        dm = op.get("door_metrics") or {}
        h_mm = op.get("height_mm")
        obj = {
            "persistent_id": pid,
            "display_id": op.get("opening_id"),
            "object_type": op.get("opening_role") or "opening",
            "opening_kind": op.get("opening_kind"),
            "project_mark": op.get("project_mark"),
            "opening_width_mm": dm.get("opening_width_mm", op.get("width_mm")),
            "frame_depth_mm": dm.get("frame_depth_mm"),
            "height_mm": h_mm,
            "z_min_mm": op.get("sill_z_mm"),
            "z_max_mm": op.get("head_z_mm"),
            "ready_for_3d_extrusion": bool(h_mm is not None and op.get("sill_z_mm") is not None),
        }
        objects.append(obj)
        if h_mm is None:
            z_blocked.append({
                "persistent_id": pid,
                "display_id": op.get("opening_id"),
                "object_type": "opening",
                "reason": "missing_verified_opening_height_and_sill_z",
            })

    for el in (report.get("layered_elements") or []):
        pid = el.get("persistent_id") or el.get("element_id")
        zmin = el.get("z_min_mm")
        zmax = el.get("z_max_mm")
        verified = el.get("verification_status") in ("dossier_verified", "architect_confirmed")
        ready = bool(zmin is not None and zmax is not None and verified)
        objects.append({
            "persistent_id": pid,
            "display_id": el.get("element_id"),
            "object_type": el.get("element_type"),
            "label": el.get("label"),
            "projection_type": el.get("projection_type"),
            "footprint_polygon_mm": el.get("footprint_polygon") or [],
            "area_m2": el.get("area_m2"),
            "z_min_mm": zmin,
            "z_max_mm": zmax,
            "verification_status": el.get("verification_status"),
            "spatial_relationships": el.get("spatial_relationships") or [],
            "ready_for_3d_extrusion": ready,
        })
        if not ready:
            z_blocked.append({
                "persistent_id": pid,
                "display_id": el.get("element_id"),
                "object_type": el.get("element_type"),
                "reason": "missing_verified_z_min_or_z_max" if (zmin is None or zmax is None) else f"status={el.get('verification_status')}",
            })

    return {
        "schema_version": "kts-sketchup-intermediate-v0.3.0-alpha.11.1",
        "data_layer": layer,
        "snapshot_revision": rev,
        "units": "millimeters",
        "coordinate_system": "WCS",
        "auto_3d_generation_enabled": False,
        "sync_implemented": False,
        "source_drawing": report.get("source_drawing_name"),
        "floor_label": report.get("floor_label"),
        "objects_count": len(objects),
        "ready_for_3d_count": sum(1 for o in objects if o.get("ready_for_3d_extrusion")),
        "z_blocked_count": len(z_blocked),
        "z_blocked_elements": z_blocked,
        "objects": objects,
    }


def _deduplicate_xref_items(report: Dict[str, Any], change_log: List[Dict[str, Any]], now_iso: str) -> List[Dict[str, Any]]:
    """SYNC-08: Deduplicate Xref / nested duplicate openings & walls sharing identical physical geometry."""
    excluded: List[Dict[str, Any]] = []
    for cat, list_key, id_key in [("opening", "openings", "opening_id"), ("wall", "walls", "wall_id")]:
        items = report.get(list_key) or []
        seen_sig = {}
        kept = []
        for it in items:
            prov = it.get("provenance") or {}
            src_h = (prov.get("source_entity_handle") or prov.get("handle") or "").upper()
            ctr = it.get("center") or {}
            if not ctr and it.get("bounds"):
                mn, mx = it["bounds"]["min"], it["bounds"]["max"]
                ctr = {"x": 0.5 * (mn["x"] + mx["x"]), "y": 0.5 * (mn["y"] + mx["y"])}
            sig = (
                cat,
                src_h,
                _round_bin(float(ctr.get("x", 0.0)), 25.0),
                _round_bin(float(ctr.get("y", 0.0)), 25.0),
                round(float(it.get("width_mm", it.get("length_mm", 0.0))), 0),
            )
            if sig in seen_sig and (prov.get("is_from_xref") or it.get("is_from_xref") or (prov.get("block_instance_path") or [])):
                keep_pid = seen_sig[sig]
                it_copy = copy.deepcopy(it)
                it_copy["exclusion_reason"] = f"xref_or_nested_duplicate_of:{keep_pid}"
                excluded.append({"category": cat, "item": it_copy})
                change_log.append({
                    "change_id": f"CHG-{len(change_log) + 1:04d}",
                    "timestamp": now_iso,
                    "layer_from": "raw_model",
                    "layer_to": "resolved_model",
                    "actor": "sync_engine:xref_dedup",
                    "action": "exclude_duplicate",
                    "category": cat,
                    "target_persistent_id": it.get("persistent_id"),
                    "target_display_id": it.get(id_key),
                    "field": "active_in_boq",
                    "old_value": True,
                    "new_value": False,
                    "reason": f"Duplicate Xref/nested instance matching {keep_pid}",
                    "source_evidence": [src_h],
                    "reversible": True,
                })
            else:
                seen_sig[sig] = it.get("persistent_id")
                kept.append(it)
        report[list_key] = kept
    return excluded


def apply_resolutions(
    raw_payload: Dict[str, Any],
    resolutions: List[Dict[str, Any]],
    *,
    snapshot_revision: Optional[str] = None,
    timestamp_iso: Optional[str] = None,
) -> Dict[str, Any]:
    """
    Pure, deterministic 3-layer synchronizer:
      raw_payload (never mutated) -> {raw_model, resolved_model, approved_model, id_mapping, change_log, hashes}
    Idempotent: applying identical resolutions on an already-resolved payload produces 0 extra changes!
    """
    now_iso = timestamp_iso or datetime.datetime.now().isoformat(timespec="seconds")

    # 1. Immutable raw_model snapshot (attach deterministic persistent_ids on a deep copy)
    raw_copy = copy.deepcopy(raw_payload)
    raw_report, wrapped = _extract_report(raw_copy)
    raw_report["data_layer"] = "raw_model"
    raw_mapping = _attach_persistent_ids(raw_report)
    raw_report["id_mapping"] = raw_mapping
    raw_report["excluded_elements"] = raw_report.get("excluded_elements") or []
    raw_report["change_log"] = []
    raw_report["autocad_tables"] = _rebuild_autocad_tables(raw_report)
    raw_report["sketchup_intermediate"] = _rebuild_sketchup_intermediate(raw_report)
    pre_hash = canonical_hash(raw_copy)
    raw_report["snapshot_revision"] = f"raw-{pre_hash[:12]}"
    raw_hash = canonical_hash(raw_copy)

    # 2. Build resolved_model from raw_copy
    res_copy = copy.deepcopy(raw_copy)
    res_report, _ = _extract_report(res_copy)
    res_report["data_layer"] = "resolved_model"
    change_log: List[Dict[str, Any]] = []
    excluded_elements: List[Dict[str, Any]] = _deduplicate_xref_items(res_report, change_log, now_iso)

    # Deduplicate identical resolutions by deterministic action signature for SYNC-09 idempotency
    seen_res_keys = set()
    for act in (resolutions or []):
        action_type = act.get("action")
        cat = act.get("category")
        t_pid = act.get("target_persistent_id")
        t_did = act.get("target_display_id")
        updates = act.get("updates") or {}
        reason = act.get("reason") or ""
        actor = act.get("actor") or "dossier_reconciliation"
        evidence = act.get("source_evidence") or []

        sig = canonical_hash({"a": action_type, "c": cat, "p": t_pid, "d": t_did, "u": updates})
        if sig in seen_res_keys:
            continue
        seen_res_keys.add(sig)

        list_key, idx, item = _find_target(res_report, cat, t_pid, t_did)
        if idx is None or item is None:
            continue

        pid = item.get("persistent_id")
        did = item.get("display_id") or t_did or ""

        if action_type == "exclude":
            removed = res_report[list_key].pop(idx)
            removed["exclusion_reason"] = reason or "rejected_false_positive"
            excluded_elements.append({"category": cat, "item": removed})
            # Also prune dangling references from spatial_relationships in remaining layered elements
            if cat == "layered_25d":
                rem_id = removed.get("element_id")
                for other in (res_report.get("layered_elements") or []):
                    other["spatial_relationships"] = [
                        r for r in (other.get("spatial_relationships") or [])
                        if r.get("target_element_id") != rem_id
                    ]
            change_log.append({
                "change_id": f"CHG-{len(change_log) + 1:04d}",
                "timestamp": now_iso,
                "layer_from": "raw_model",
                "layer_to": "resolved_model",
                "actor": actor,
                "action": "exclude",
                "category": cat,
                "target_persistent_id": pid,
                "target_display_id": did,
                "field": "active_in_model",
                "old_value": True,
                "new_value": False,
                "reason": reason,
                "source_evidence": evidence,
                "reversible": True,
            })
        elif action_type in ("update", "approve"):
            layer_to = "approved_model" if action_type == "approve" else "resolved_model"
            for field, new_val in updates.items():
                # Support nested dot paths like "door_metrics.frame_depth_mm"
                if "." in field:
                    parent_k, child_k = field.split(".", 1)
                    parent_obj = item.setdefault(parent_k, {})
                    old_val = parent_obj.get(child_k)
                    if old_val == new_val:
                        continue
                    parent_obj[child_k] = new_val
                else:
                    old_val = item.get(field)
                    if old_val == new_val:
                        continue
                    item[field] = new_val
                change_log.append({
                    "change_id": f"CHG-{len(change_log) + 1:04d}",
                    "timestamp": now_iso,
                    "layer_from": "raw_model",
                    "layer_to": layer_to,
                    "actor": actor,
                    "action": action_type,
                    "category": cat,
                    "target_persistent_id": pid,
                    "target_display_id": did,
                    "field": field,
                    "old_value": old_val,
                    "new_value": new_val,
                    "reason": reason,
                    "source_evidence": evidence,
                    "reversible": True,
                })
            if action_type == "approve":
                item["architect_approved"] = True
                item["confirmation_status"] = "đã_xác_nhận"
                if cat == "layered_25d":
                    item["verification_status"] = "architect_confirmed"

    res_report["excluded_elements"] = excluded_elements
    res_report["change_log"] = change_log
    res_report["id_mapping"] = _attach_persistent_ids(res_report)
    res_rev = snapshot_revision or f"res-{canonical_hash({'raw': raw_hash, 'changes': change_log})[:12]}"
    res_report["snapshot_revision"] = res_rev
    res_report["raw_snapshot_hash"] = raw_hash
    res_report["autocad_tables"] = _rebuild_autocad_tables(res_report)
    res_report["sketchup_intermediate"] = _rebuild_sketchup_intermediate(res_report)

    # 3. Build approved_model (strictly separates architect-approved elements from pending-review items!)
    app_copy = copy.deepcopy(res_copy)
    app_report, _ = _extract_report(app_copy)
    app_report["data_layer"] = "approved_model"
    app_report["approved_spaces"] = [
        sp for sp in (app_report.get("spaces") or [])
        if sp.get("architect_approved") or sp.get("confirmation_status") in ("đã_xác_nhận", "Đã duyệt")
    ]
    app_report["pending_spaces"] = [
        sp for sp in (app_report.get("spaces") or [])
        if not (sp.get("architect_approved") or sp.get("confirmation_status") in ("đã_xác_nhận", "Đã duyệt"))
    ]
    app_report["approved_openings"] = [
        op for op in (app_report.get("openings") or [])
        if op.get("architect_approved") or op.get("mark_status") in ("verified", "dossier_verified", "architect_confirmed")
    ]
    app_report["pending_openings"] = [
        op for op in (app_report.get("openings") or [])
        if not (op.get("architect_approved") or op.get("mark_status") in ("verified", "dossier_verified", "architect_confirmed"))
    ]
    app_report["snapshot_revision"] = f"app-{res_rev}"

    # 4. Build pure data-driven Overlay JSON (consumed by render_from_json.py!)
    overlay_data = {
        "data_layer": "resolved_model",
        "snapshot_revision": res_rev,
        "source_drawing": res_report.get("source_drawing_name"),
        "floor_label": res_report.get("floor_label"),
        "spaces": [
            {
                "persistent_id": sp.get("persistent_id"),
                "display_id": sp.get("space_id"),
                "room_code": sp.get("room_code"),
                "label": sp.get("existing_name") or sp.get("proposed_function"),
                "space_category": sp.get("space_category"),
                "area_m2": sp.get("area_m2"),
                "boundary_polygon": sp.get("boundary_polygon") or [],
                "boundary_holes": sp.get("boundary_holes") or [],
            }
            for sp in (res_report.get("spaces") or [])
        ],
        "openings": [
            {
                "persistent_id": op.get("persistent_id"),
                "display_id": op.get("opening_id"),
                "project_mark": op.get("project_mark"),
                "opening_kind": op.get("opening_kind"),
                "opening_width_mm": (op.get("door_metrics") or {}).get("opening_width_mm", op.get("width_mm")),
                "frame_depth_mm": (op.get("door_metrics") or {}).get("frame_depth_mm"),
                "center": op.get("center"),
                "bounds": op.get("bounds"),
            }
            for op in (res_report.get("openings") or [])
        ],
        "layered_elements": [
            {
                "persistent_id": el.get("persistent_id"),
                "display_id": el.get("element_id"),
                "element_type": el.get("element_type"),
                "label": el.get("label"),
                "projection_type": el.get("projection_type"),
                "area_m2": el.get("area_m2"),
                "z_min_mm": el.get("z_min_mm"),
                "z_max_mm": el.get("z_max_mm"),
                "verification_status": el.get("verification_status"),
                "footprint_polygon": el.get("footprint_polygon") or [],
                "spatial_relationships": el.get("spatial_relationships") or [],
            }
            for el in (res_report.get("layered_elements") or [])
        ],
        "excluded_count": len(excluded_elements),
    }

    return {
        "raw_model": raw_copy,
        "resolved_model": res_copy,
        "approved_model": app_copy,
        "overlay_data": overlay_data,
        "change_log": change_log,
        "id_mapping": res_report["id_mapping"],
        "hashes": {
            "raw_model_sha256": raw_hash,
            "resolved_model_sha256": canonical_hash(res_copy),
            "approved_model_sha256": canonical_hash(app_copy),
            "overlay_data_sha256": canonical_hash(overlay_data),
        },
        "snapshot_revision": res_rev,
    }


def rollback_to_raw(bundle: Dict[str, Any]) -> Dict[str, Any]:
    """SYNC-10: Lossless rollback restoring the exact immutable raw_model."""
    restored = copy.deepcopy(bundle["raw_model"])
    restored_hash = canonical_hash(restored)
    expected_hash = bundle["hashes"]["raw_model_sha256"]
    return {
        "restored_model": restored,
        "restored_sha256": restored_hash,
        "expected_raw_sha256": expected_hash,
        "rollback_exact_match": restored_hash == expected_hash,
    }


def main():
    ap = argparse.ArgumentParser(description="P0.6 Three-Layer Data Synchronization (raw -> resolved -> approved)")
    ap.add_argument("--raw-json", required=True, help="Raw recognition JSON from AutoCAD MCP")
    ap.add_argument("--resolutions", default="", help="Optional JSON file with resolution actions list")
    ap.add_argument("--out-dir", required=True, help="Output directory")
    ap.add_argument("--prefix", default="sync", help="Filename prefix")
    ap.add_argument("--export-excel", action="store_true", help="Also export both raw and resolved Excel workbooks")
    args = ap.parse_args()

    with open(args.raw_json, "r", encoding="utf-8-sig") as f:
        raw_payload = json.load(f)
    resolutions = []
    if args.resolutions:
        with open(args.resolutions, "r", encoding="utf-8-sig") as f:
            r_data = json.load(f)
            resolutions = r_data if isinstance(r_data, list) else r_data.get("actions", [])

    bundle = apply_resolutions(raw_payload, resolutions)
    os.makedirs(args.out_dir, exist_ok=True)

    paths = {}
    for key in ("raw_model", "resolved_model", "approved_model", "overlay_data", "change_log", "id_mapping"):
        p = os.path.join(args.out_dir, f"{args.prefix}_{key}.json")
        with open(p, "w", encoding="utf-8") as wf:
            json.dump(bundle[key], wf, ensure_ascii=False, indent=2)
        paths[key] = p

    manifest_path = os.path.join(args.out_dir, f"{args.prefix}_sync_manifest.json")
    with open(manifest_path, "w", encoding="utf-8") as mf:
        json.dump(
            {
                "snapshot_revision": bundle["snapshot_revision"],
                "hashes": bundle["hashes"],
                "change_count": len(bundle["change_log"]),
                "files": paths,
            },
            mf,
            ensure_ascii=False,
            indent=2,
        )

    if args.export_excel:
        script_dir = os.path.dirname(os.path.abspath(__file__))
        sys.path.insert(0, script_dir)
        import export_takeoff_excel as exporter
        for layer_tag, model_key in [("raw", "raw_model"), ("resolved", "resolved_model")]:
            sheets, csv_map, cad_tbl = exporter.build_takeoff_sheets(bundle[model_key], {})
            xp = os.path.join(args.out_dir, f"{args.prefix}_{layer_tag}_takeoff.xlsx")
            exporter.write_xlsx(xp, sheets)
            paths[f"excel_{layer_tag}"] = xp
            tp = os.path.join(args.out_dir, f"{args.prefix}_{layer_tag}_cad_table.json")
            with open(tp, "w", encoding="utf-8") as tf:
                json.dump(cad_tbl, tf, ensure_ascii=False, indent=2)

    print(json.dumps({"ok": True, "snapshot_revision": bundle["snapshot_revision"], "hashes": bundle["hashes"], "files": paths}, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
