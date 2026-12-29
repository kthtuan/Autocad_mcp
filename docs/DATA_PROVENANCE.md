# Data Provenance & Three-Layer Synchronization (`v0.3.0-alpha.11.1`)

To prevent reconciled findings, excluded false positives, or manual edits from silently drifting across JSON, Excel BOQs, AutoCAD `AcDbTable`s, visual overlays, and `MCP_SketchUp` handoff payloads, `v0.3.0-alpha.11.1` implements a strict three-layer synchronization model (`scripts/sync_resolved_model.py`, `SHA-256: CEEA580987995D97D953A498377D86D877FDF923AD4C580EF70F4ECF46A2DA99`).

---

## 1. Three-Layer Data Architecture (`P0.6.1`)

| Layer | File Suffix | Immutability & Role | Official BOQ Eligibility |
|---|---|---|---|
| **Layer 1: `raw_model`** | `*_raw_model.json`, `*_raw_takeoff.xlsx` | **Immutable** verbatim output from `recognize_architectural_plan` | Reference only — preserves raw FPs & heuristics for audit |
| **Layer 2: `resolved_model`** | `*_resolved_model.json`, `*_resolved_takeoff.xlsx` | Deterministic projection of `raw_model` + ordered `resolutions[]`, with Xref deduplication & full `change_log[]` | Excluded FPs removed (`0` rejected objects remain); awaiting architect approval |
| **Layer 3: `approved_model`** | `*_approved_model.json` | Contains **only** items with explicit `architect_confirmed` sign-off; unapproved items stay in `pending_approval_counts` | Official BOQ / CAD Table / SketchUp handoff gate |

---

## 2. Scan-Order-Independent `persistent_id` & Auditable `change_log[]` (`P0.6.2`)

- Sequential display indices (`SP-01`, `OP-03`, `EL25D-02`) can shift when scan order changes. Every object therefore receives a deterministic `persistent_id` computed from `(drawing_id, category, handle, block_instance_path, quantized_centroid / boundary_hash)`.
- Every mutation from `raw_model` → `resolved_model` appends an immutable record to `change_log[]` (exported as the 8th Excel worksheet **`NhatKy_ThayDoi`**) recording: `timestamp`, `actor`, `action`, `category`, `persistent_id`, `display_id`, `field`, `old_value`, `new_value`, `reason`, and `evidence[]`.

---

## 3. Pure Data-Driven Visual Presentation (`P0.3.1`)

All overlays (`*_plan_overlay.png`, `*_25d_overlay.png`, `*_vertical_section.png`) are rendered exclusively from `resolved_model.json` / `raw_model.json` via `render_from_json.py`:
- **Zero hardcoded coordinates, areas, sheet names, or elevations** inside the plotting script.
- When `z_min_mm` or `z_max_mm` is `null`, the vertical schematic never invents slab thickness; it plots an explicit dashed datum line (if one bound is verified) or lists the element in the `Elements Missing Full Z Bounds` panel.
- Callout boxes use staggered above/below leader arrows outside the building envelope with legends anchored outside the axes so labels never occlude geometry or titles.

---

## 4. Mandatory Synchronization Test Suite (`SYNC-01..SYNC-10` — 10/10 PASS)

| Test | Verification Scenario | Result |
|---|---|---|
| `SYNC-01` | Exclude a false positive (`EL25D-03` pergola) → stays in `raw_model` + `change_log[]`, vanishes from resolved Excel, CAD Table, Overlay, and SketchUp | **PASS** |
| `SYNC-02` | Update door mark (`D2`) → propagates identically across JSON, Excel `Cua`, CAD Table, Overlay, and SketchUp | **PASS** |
| `SYNC-03` | Update room name/code (`PN1` / `PHÒNG NGỦ 1`) → propagates identically across JSON, Excel `Phong`, CAD Table, Overlay, and SketchUp | **PASS** |
| `SYNC-04` | Verified Z (`3450.0 mm`) unlocks `ready_for_3d_extrusion=true`, while unverified item remains `null` in `z_blocked_elements` | **PASS** |
| `SYNC-05` | Door `frame_depth_mm` fix (`190 → 100 mm`) propagates identically to Excel, CAD Table, and SketchUp | **PASS** |
| `SYNC-06` | `persistent_id` remains bit-identical when `SP-09` re-indexes to `SP-08` under reversed scan order | **PASS** |
| `SYNC-07` | `approved_model` strictly isolates architect-approved items (`1`) from pending items (`1`) | **PASS** |
| `SYNC-08` | Duplicate Xref opening (`3 → 2`) deduplicated cleanly in `resolved_model` with `change_log[]` audit | **PASS** |
| `SYNC-09` | Idempotent re-application yields identical `resolved_model` SHA-256 and `0` duplicate log entries | **PASS** |
| `SYNC-10` | Lossless rollback restores exact bit-for-bit `raw_model` SHA-256 | **PASS** |

---

## 5. Live 3-Way Parity Check (`--verify-excel`) & Honest Finding

- **`Corpus-G` (Mode 4 Resolved):** `15` raw openings (`5` decorative facade moldings preserved in `raw_takeoff.xlsx`) → `10` resolved openings (`5` moldings excluded via `22` `change_log[]` entries; `0` rejected items in resolved Excel/CAD Table/SketchUp; `5` elements in `z_blocked_elements`). `--verify-excel` passed **`10/10` doors (`door_sync_issues = []`, `sync_pass = true`, `governance_pass = true`)**.
- **Honest Parity Discrepancy Caught on `Corpus-B` / `Corpus-F` Unresolved Exports:** Running `--verify-excel` on zero-resolution `sync_resolved_model.py` outputs for `Corpus-B` (`8` doors) and `Corpus-F` (`7` doors) confirmed `0` tamper/stale rows and `0` numeric mismatches, but flagged a string-formatting divergence in `sync_resolved_model.py`'s CAD-table rebuilder (`"CHUA_XAC_MINH"` / `"Đ5"` vs Excel's `"Chưa có mã (chờ KTS)"` / `"Xung đột (Đ5)"`). Kept frozen code untouched per `P2.3.4` and logged for the next patch.

---

## 6. Build & DWG Traceability

Every live evaluation run logs:
- `server_git_commit`, `server_git_tree_state`, `bridge_git_commit`, `bridge_git_tree_state` (asserted `server == bridge` and `clean` before holdout intake)
- SHA-256 of `autocad-mcp-server.exe`, `AutoCadMcpBridge.dll`, `Skill_autocad/dist/worker.mjs`, evaluator, sync engine, ground truth, and every source DWG before and after execution
- Every Excel row carries `File DWG nguồn`, `Định danh ổn định (Handle/Path)`, and `Đường dẫn Block/Xref`
