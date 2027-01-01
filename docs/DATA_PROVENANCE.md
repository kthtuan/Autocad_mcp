# Data Provenance & Three-Layer Synchronization (`v0.3.0-alpha.13.1`)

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

## 4. Mandatory Synchronization, P0.1/P0.2/P0.4 & `--verify-excel` Suite (`28/28 PASS` in `r2`)

| Suite Group | Tests | Verified Guarantees (`r2`) | Result |
|---|---|---|---|
| **Core 3-Layer Sync** | `SYNC-01..SYNC-10` (`10/10`) | FP exclusion, mark/room/frame propagation, verified-Z unlocking, scan-order-invariant `persistent_id`, Xref dedup, idempotency, lossless rollback | **PASS** |
| **P0.1 Strict `approved_model` Isolation** | `P01-01..P01-04` (`4/4`) | `0` approved → `0` spaces/openings/layered/CAD rows/SketchUp/Excel/leaked IDs (`boq_release_allowed=false`); `dossier_verified` never auto-promoted; `1` door approved isolates strictly that door + prunes dangling room refs; `revoke_approve` returns cleanly to `0` | **PASS** |
| **P0.2 WCS Z-Datum & 100% Accounting** | `P02-01..P02-06` (`6/6`) | Standard window `4500+500=5000..6700`, missing WC FFL blocked, void window blocked, split-level balcony blocked until confirmed, already-absolute WCS Z never double-added, `open_void` never solid-extruded, `ready + z_blocked == objects_count` | **PASS** |
| **P0.4 Data-Driven Pipeline Perturbations** | `P04-01..P04-05` (`5/5`) | `apply_prediction_to_raw` preserves `relation_raw='cuts_through'`; perturbing Z (`4450→4320`), deleting datum (`→unknown/z_blocked`), changing polygon (`12.0 m²`), or flipping 2.5D relation (`above→below`) propagates automatically across JSON, Excel, CAD Tables, Overlays, and SketchUp | **PASS** |
| **§3.4 `--verify-excel` CLI Contract** | `SYNC-VERIFY-01..03` (`3/3`) | Subprocess exits `0` (`sync_pass=True, governance_pass=True`) on valid workbook; exits non-zero (`rc=1`) on mark drift or missing/extra/reversed rows via ID-based matching | **PASS** |

---

## 5. Live 3-Way Parity Check (`--verify-excel`) — `r1` vs `r2`

- **`r1` (`e6ac145`):** `Corpus-G` passed (`10/10`), while `Corpus-B` (`4/8` mismatch) and `Corpus-F` (`7/7` mismatch) failed due to inconsistent unverified/conflict mark string formatting (`"CHUA_XAC_MINH"` vs `"Chưa có mã (chờ KTS)"`).
- **`r2` (`ab378db` + unified `format_door_mark_display`):** **`3/3` real DWG corpora pass subprocess `--verify-excel` cleanly (`exit_code = 0`, `sync_pass = True`, `governance_pass = True`, `0` tamper/stale rows):**
  - `Corpus-B`: `8/8` spaces, `8/8` doors (`0` sync issues).
  - `Corpus-F`: `8/8` spaces, `7/7` doors (`0` sync issues).
  - `Corpus-G r2`: `7/7` spaces, `10/10` doors (`0` sync issues; `approved_model` `0`-leak verified; SketchUp `7` ready + `16` `z_blocked` == `23` total).

---

## 6. Build & DWG Traceability

Every live evaluation run logs:
- `server_git_commit`, `server_git_tree_state`, `bridge_git_commit`, `bridge_git_tree_state` (asserted `server == bridge` and `clean` before holdout intake)
- SHA-256 of `autocad-mcp-server.exe`, `AutoCadMcpBridge.dll`, `Skill_autocad/dist/worker.mjs`, evaluator, sync engine, ground truth, and every source DWG before and after execution
- Every Excel row carries `File DWG nguồn`, `Định danh ổn định (Handle/Path)`, and `Đường dẫn Block/Xref`

---

## 7. `v0.3.0-alpha.13` Write Idempotency Receipts & `Corpus-K` 5-Stage Lossless Sync

1. **In-DWG Write Receipts (`P0.4`):** Every mutating MCP execution persists an atomic chunked Xrecord receipt inside `NOD["KTS_OP_RECEIPTS"]` plus entity-level `KTS_OP_KEY` tags, distinguishing `committed_in_cad_session` from `persisted_to_disk`. On lost response or MCP server restart, `get_execution_receipt` reconciles the exact committed state and blocks unsafe blind retries (`OUTCOME_UNCERTAIN_SCOPE_LOCKED`, `IDEMPOTENCY_CONFLICT`; live AutoCAD 2026 20-block recovery `4/4` PASS, `0` duplicates).
2. **`Corpus-K` Unseen Holdout 5-Stage Sync (`Mode 4`, Strictly Separated from Recognition Accuracy):**
   - `sync_verdict = PASS`, `total_objects_synced = 31`, **`184/184` provenance handles preserved (`0` loss across Resolved JSON, CAD Table, SketchUp, Overlay, and Excel)**, `CLI --verify-excel rc=0`, `topology_integrity_ok = True` (`0` orphan openings, `0` out-of-space fixtures), `approved_model = 0`, `boq_release_allowed = false`, `auto_3d_generation_enabled = false`.
   - `plausibility_audit` independently caught raw MCP's misclassified `FIX-17` (`bed` inside `SP-10` kitchen) and routed it for architect inspection.

---

## 8. `v0.3.0-alpha.13.1` Per-ID Sync Enforcement & Fail-Closed Cross-Process `WriteJournal`

1. **Per-ID Field Preservation & Independent Verification (`scripts/sync_resolved_model.py`, `scripts/export_takeoff_excel.py`):**
   - Preserves `official_mark` (including conflict display `Xung đột (<mark>)` and `mark_status="untagged"` guard so untagged `OP-08` never claims `dossier_verified`), `inferred_function` (`Phong!E` & CAD Table), canonical `opening_kind` (`Cua!D` ↔ `Cua!V`, preserving `sanitary_shower_partition`, `glass_sliding_door`, `pocket_door`, `cased_opening`, `0` `(None)` leaks in `Cua!O`), and maps `vertical_void_shaft` (`SP-09`, `SP-11`) strictly to `void_opening_cutout` (`ready_for_3d_extrusion=false`).
   - Verified with TDD mutation tests (`test_alpha13_1_group_a_sync_eval.py`): clearing a mark, altering a door type, clearing a room function, or emitting `floor_space_volume` for a void causes both `verify_pipeline_sync_integrity` and `export_takeoff_excel.py --verify-excel` to exit non-zero (`rc=1`).
2. **Fail-Closed Cross-Process Atomic `WriteJournal` (`crates/mcp-server/src/{idempotency.rs, service.rs}`):**
   - Corrupt or unwritable journal storage blocks all mutating CAD calls fail-closed (`InternalError`) without silently falling back to in-memory storage, while keeping read-only inspection tools operational.
   - Commits journal updates via atomic Win32 `MoveFileExW(MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)` (zero pre-commit `remove_file`) guarded by Win32 `LockFileEx`/`UnlockFileEx` cross-process locking (`write_journal.lock`) + `reload_from_disk()`.
   - Re-verified live on isolated AutoCAD 2026 from clean commit **`31c5d75`** (`server_exe_sha256 = 0D2C6839...`, `bridge_dll_sha256 = 3AF66DBD...`, `server_git_tree_state = clean`, `bridge_git_tree_state = clean`) across 2 separate OS `autocad-mcp-server.exe` processes, corrupt-journal fail-closed test, `20/20` pre/post retry handles, raw JSON-RPC logs, and fresh reopen of `41/41` handles.
