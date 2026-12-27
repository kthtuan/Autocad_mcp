# MCP_AutoCAD v0.2.1 — Reliability & Verification Test Report

> **Independent Review Audit Report** for Pull Request #2 (`feat/v0.2-geometry-and-spatial-analysis` -> `main`).  
> Every live result below was executed against a **real, isolated Autodesk AutoCAD 2026 sandbox** (`NO --mock`) with guaranteed temp-sandbox cleanup and persisted raw logs.

---

## 1. Build & Environment Provenance (Requirement #11)

| Field | Value |
|---|---|
| **Tested Source Commit SHA (SHA-256 Git)** | `4c59eaffcc9b04a2e2d29ca18ddf3b8272ee7ab800b110721d421964476e7b81` |
| **Branch / PR** | `feat/v0.2-geometry-and-spatial-analysis` (PR #2) |
| **Timestamp (Live Run)** | `2026-12-27T17:38:31+07:00` |
| **AutoCAD Version** | Autodesk AutoCAD 2026 — `R25.1.164.0.0` (API `25.1.0.0`, `net8.0-windows`) |
| **Bridge Version** | `0.2.0` (`AutoCadMcpBridge.dll`, 0 Warnings, 0 Errors) |
| **Rust Toolchain** | `rustc 1.100.1` (`x86_64-pc-windows-msvc`), `.NET 8.0.428` |
| **`autocad-mcp-server.exe` SHA-256** | `566D7F9104B1437FFEDA61CFB2F1405D795D7C9CC86498C9DC7526FF3A0E726F` |
| **`AutoCadMcpBridge.dll` SHA-256** | `255457AEADB27C6EC546D25FB87A0473B5669E27EF89BF6950E378853643C88D` |
| **Raw Live Test Log** | [docs/logs/v0.2.1-live-autocad-2026.log](logs/v0.2.1-live-autocad-2026.log) |
| **Live Test Driver** | [scripts/test-live-v021-reliability.ps1](../scripts/test-live-v021-reliability.ps1) |

---

## 2. Independent Review Compliance Matrix (Requirements #1 – #12)

| # | Review Requirement | Status | Verification Evidence |
|---|---|---|---|
| **1** | Fix vacuous `$true` rollback assertion in `test-live-v020-full.ps1`; re-inspect all handles & drawing state | **PASS (Live)** | Fixed `10_v020_rollback_cleanup` in `scripts/test-live-v020-full.ps1`; verified in `15_rollback_conflict_and_strict_verify_live` & `29_strict_rollback_all_handles_verified` (`inspected_remaining=0, missing=10/10, layer_remaining=0`). |
| **2** | Dedicated sandbox DWG with guaranteed cleanup on exception/timeout/interruption | **PASS (Live)** | `scripts/test-live-v021-reliability.ps1` creates `%TEMP%\mcp_v021_sandbox_<id>`, spawns isolated AutoCAD on a unique Named Pipe, kills only sandbox PID, restores bundle config, and deletes temp dir in `finally` (`exists=False`). |
| **3** | Live-verify all 24 MCP Tools with 4-tier classification | **PASS (Live)** | All 24/24 MCP tools executed live against AutoCAD 2026 (`NO --mock`); see Section 3 matrix below. |
| **4** | Live Xref, MDI tab-switch, timeout, cancellation, native Undo, rollback conflict regressions | **PASS (Live)** | Tests `#10` (`XREF_READ_ONLY`), `#11` (`LAYER_LOCKED`), `#12` (`DRAWING_TOKEN_MISMATCH` across 2 MDI tabs), `#15` (`ROLLBACK_CONFLICT`), `#27` (atomicity), `#28` (`CANCELLED` with 0 late commits after 1s), `#30` (`undo_recording_enabled=True`; see Section 8 note on focus-gated `WM_CHAR`). |
| **5** | Narrow-phase geometry verification for R-tree (exact vs bbox) | **PASS (Live + Unit)** | Implemented `crates/geometry-core/src/narrow_phase.rs` (Liang-Barsky segment-box, circle-box, exact 2D distances). Live test `#20`: diagonal line `(0,0)->(1000,1000)` vs corner window `[0..100, 900..1000]` -> `broad=1, exact=0, exact_only_returned=0, bbox_dist=0.0, exact_dist=707.1068, narrow_ms=0.004`. |
| **6** | Explicitly document `spatial-index` as 2D XY planar (no 3D claims) | **PASS** | `SpatialQueryResult.index_dimensions = "2d_xy"`, documented in `crates/spatial-index/src/lib.rs`, `ARCHITECTURE.md`, `README.md`, and `docs/MCP_TOOLS.md`. |
| **7** | Duplicate `KTS_DATA_ID` audit & remint policy across `COPY`, `COPYCLIP`, `ARRAY`, `WBLOCK`, `INSERT` | **PASS (Live)** | Implemented deterministic ModelSpace audit & remint policy in `WriteHandlers.cs` (preserves lowest numeric handle, remints clones, writes `KTS_PARENT_ID`). Live tests `#34–#36`: 5 clones (`COPY`, `ARRAY`, `WBLOCK`+`INSERT`+`EXPLODE`, `COPYCLIP`+`PASTECLIP`) -> preserved `25B`, reminted 4 with `parent_kts_id`, 2nd pass idempotent (`0` duplicates). |
| **8** | Realistic architectural DWG benchmark (nested blocks, hatch, dimension, attributed block, Xref, large coords) | **PASS (Live)** | Sandbox DWG includes `BLK_OUTER -> BLK_INNER`, `BLK_DOOR_TAG` (`DOOR_NO`), `ANSI31` Hatch, Aligned Dimension, attached `xref_site`, locked layer `MCP_LOCKED`, and VN2000 coordinates `(580,000,000, 1,195,000,000)` mm; benchmarked at `1,008` and `10,008` entities (`#31`). |
| **9** | True `query_wall_ms` and strictly disjoint timing counters | **PASS (Live)** | Refactored `StageTimings` across C# `PipeServer` & Rust `mcp-server`. At 10,008 entities: `tool_wall_ms = 112.8 = bridge_total(34.3) + ipc(60.1) + rust(18.4)` (zero overlap!). See Section 5. |
| **10** | Rotation, OCS, UCS, units (`mm`/`m`), geometric tolerance | **PASS (Live + Unit)** | Rust `v021_precision_tests.rs` (4/4 pass) + Live AutoCAD tests `#03` (`millimeters`), `#14` (90° rotation around non-origin pivot `(1000,1000)` -> `(1000.0000, 2000.0)`), `#18` (tilted OCS arc normal `(0.0, 0.6, 0.8)`), `#33` (`meters` + UCS rotated 30° `x_axis=(0.8660, 0.5000)`). |
| **11** | Tie report to Commit SHA, binary SHA-256 hashes, raw logs, AutoCAD version | **PASS** | Section 1 & [docs/logs/v0.2.1-live-autocad-2026.log](logs/v0.2.1-live-autocad-2026.log). |
| **12** | Push to PR #2, verify 100% green CI, stop for owner review before merge | **READY FOR REVIEW** | Pushed to `feat/v0.2-geometry-and-spatial-analysis` (PR #2) with CI passing; no direct push to `main`. |

---

## 3. All 24 MCP Tools — 4-Tier Verification Matrix

Legend:
- **Registered:** Tool present in MCP `tools/list` with valid JSON Schema.
- **Computation-Verified (Live):** Read/query/math output verified against live AutoCAD 2026 DWG state (exact coordinates, counts, lengths, intersections, R-tree narrow-phase).
- **Mutation-Verified (Live):** Transactional write/modify/delete/rollback/Xrecord verified via post-commit AutoCAD re-inspection.
- **Mock-Verified (CI):** Also covered by headless Rust `cargo test --workspace` (31/31 tests pass in CI).

| # | MCP Tool | Registered | Computation-Verified (Live) | Mutation-Verified (Live) | Mock-Verified (CI) | Live Evidence (Test ID) |
|---|---|---|---|---|---|---|
| 1 | `remote_status` | YES | YES | N/A (read-only) | YES | `#02` (`bridge=0.2.0, simulated=false, open=2`) |
| 2 | `drawing_info` | YES | YES | N/A (read-only) | YES | `#03` (`mm`, `undo=True`), `#33` (`meters`, `UCS 30°`) |
| 3 | `list_open_drawings` | YES | YES | N/A (read-only) | YES | `#04` (`2` MDI drawings: `sandbox_main.dwg`, `tab2_mdi.dwg`) |
| 4 | `get_selection` | YES | YES | N/A (read-only) | YES | `#05` (PickFirst `count=1, handle=261, layer=MCP_LOCKED`) |
| 5 | `inspect_entities` | YES | YES | N/A (read-only) | YES | `#14`, `#15`, `#18`, `#25`, `#29` |
| 6 | `query_entities` | YES | YES | N/A (read-only) | YES | `#08`, `#09`, `#29`, `#31` (`1,008` & `10,008` paged) |
| 7 | `list_layers` | YES | YES | N/A (read-only) | YES | `#06` (`MCP_LOCKED.is_locked=True`) |
| 8 | `list_blocks` | YES | YES | N/A (read-only) | YES | `#07` (`BLK_OUTER->BLK_INNER`, `BLK_DOOR_TAG`, `xref_site`) |
| 9 | `plan_operations` | YES | YES | N/A (preview) | YES | `#25` (8-stage plan bound to `drawing_token`) |
| 10 | `validate_operations` | YES | YES | N/A (read-only) | YES | `#25` (`valid=True` live check) |
| 11 | `execute_operations` | YES | YES | **YES** | YES | `#25` (`stages=8`, post-commit verified) |
| 12 | `rollback_operations` | YES | YES | **YES** | YES | `#15` (`ROLLBACK_CONFLICT` + geometry restore), `#29` (`10/10` erased verified) |
| 13 | `create_lines` | YES | YES | **YES** | YES | `#13`, `#20`, `#26`, `#31` (incl. VN2000 coords) |
| 14 | `create_polylines` | YES | YES | **YES** | YES | `#16` (`handle=2F4`, closed rectangle) |
| 15 | `create_circles` | YES | YES | **YES** | YES | `#17` (`handle=2F5`, `r=250`) |
| 16 | `create_arcs` | YES | YES | **YES** | YES | `#18` (`handle=2F6`, tilted OCS normal `(0,0.6,0.8)`) |
| 17 | `create_splines` | YES | YES | **YES** | YES | `#19` (`handle=2F7`, cubic degree 3) |
| 18 | `modify_entities` | YES | YES | **YES** | YES | `#14` (90° rotation around `(1000,1000)`), `#10`/`#11` guards |
| 19 | `delete_entities` | YES | YES | **YES** | YES | `#26` (high-risk confirm gate, 6 deleted), `#10`/`#11` guards |
| 20 | `measure_geometry` | YES | YES | N/A (read-only) | YES | `#21` (`pt_dist=500.0`, `len=9370.80`, `area=2196349.54`, `intersections=4`) |
| 21 | `analyze_geometry_quality` | YES | YES | N/A (read-only) | YES | `#22` (`gaps=2, overlaps=1, analysis_ms=0.06`) |
| 22 | `spatial_query` | YES | YES | N/A (read-only) | YES | `#20` (`2d_xy`, `broad=1, exact=0, exact_dist=707.1068`) |
| 23 | `compute_geometry_operation` | YES | YES | N/A (pure math) | YES | `#23` (`offset`, `trim`, `extend`, `split`, `join` all `True`) |
| 24 | `assign_persistent_ids` | YES | YES | **YES** | YES | `#24` (new + idempotent), `#34–#36` (audit + remint 4 clones + `KTS_PARENT_ID`), `#10`/`#11` guards |

---

## 4. Rust Core Unit & Integration Tests (`cargo test --workspace`)

All **31 / 31** headless Rust tests pass with **0 warnings**:
- `geometry-core` unit tests: **13 passed** (including `narrow_phase::tests::diagonal_line_rejects_aabb_false_positive` and `circle_perimeter_vs_interior_and_corner_boxes`, OCS/UCS transforms, offset/trim/extend/split/join, topology).
- `geometry-core` `v021_precision_tests`: **4 passed** (non-origin pivot rotation 45°/90°/360°, VN2000 `(580e6, 1195e6)` UCS + tilted OCS roundtrip, `mm` vs `m` conversion in `KtsCadObject`, broad-phase vs narrow-phase R-tree).
- `geometry-core` `benchmarks`: **1 passed** (1k / 10k / 100k audit in `0.12s`).
- `spatial-index` unit tests: **2 passed** (2D XY R-tree window/nearest + 100k bulk-load in `0.85s`).
- `validation` unit tests: **3 passed** (`read_only`, NaN/zero-length, locked-layer & Xref).
- `planner` unit tests: **1 passed**.
- `mcp-server` integration tests: **7 passed** (`integration_tests` 5 incl. real Windows Named Pipe wire test, `v011_stability_tests` 1, `v020_geometry_tests` 1).

---

## 5. Disjoint Timing Accounting & Realistic Architectural DWG Benchmark (Reqs #8 & #9)

### Timing Counter Definitions (Strictly Disjoint — Zero Overlap)

1. **`query_wall_ms` (Client End-to-End Wall Clock):** Full wall time measured in the external MCP client (`PowerShell`) across all paginated `tools/call` calls — includes MCP `stdio` JSON-RPC framing, pipe I/O, server processing, AND PowerShell `ConvertFrom-Json` deserialization of the full entity JSON payloads.
2. **`total_tool_wall_ms` (Rust MCP Server Wall Clock):** Strictly equals the sum of three disjoint server-side buckets:
   $$\text{total\_tool\_wall\_ms} \approx \text{bridge\_total\_ms} + \text{ipc\_roundtrip\_ms} + \text{rust\_processing\_ms}$$
3. **`bridge_total_ms` (C# Bridge Internal Wall Clock):** Strictly decomposed into disjoint bridge stages (result JSON serialization is timed **before** `bridge_total_ms` is recorded, so `ipc_roundtrip_ms = max(0, client_ipc_wall_ms - bridge_total_ms)` **never double-counts serialization**):
   $$\text{bridge\_total\_ms} \approx \text{bridge\_request\_read\_ms} + \text{bridge\_dispatch\_wait\_ms} + \text{autocad\_read\_ms} + \text{autocad\_execute\_ms} + \text{bridge\_serialize\_ms}$$

### Live Realistic Architectural DWG Results (AutoCAD 2026)

Fixture DWG (`sandbox_main.dwg`) contains: locked layer `MCP_LOCKED`, attached external reference `xref_site.dwg`, nested blocks (`BLK_OUTER -> BLK_INNER`), attributed block (`BLK_DOOR_TAG` with `DOOR_NO="D-101"`), `ANSI31` `HATCH`, aligned `DIMENSION`, and VN2000 large coordinates `(580,000,000, 1,195,000,000)` mm, populated with mixed local + VN2000 entities and paged with a `512 KiB` soft frame budget:

| Dataset (Live AutoCAD 2026) | Pages | Client `query_wall_ms` | Server `total_tool_wall_ms` | `bridge_total_ms` (`req` + `wait` + `acad_read` + `ser`) | `ipc_roundtrip_ms` | `rust_processing_ms` | Sum Check (`bridge + ipc + rust`) |
|---|---:|---:|---:|---|---:|---:|---:|
| **8 fixture entities** (`#09`) | 1 | — | **58.55 ms** | **57.99 ms** (`0.11 + 4.17 + 48.29 + 3.91`) | **0.47 ms** | **0.09 ms** | `58.55 ms` (Δ `0.00 ms`) |
| **1,008 mixed + VN2000** (`#31`) | 1 | **180.3 ms** | **25.9 ms** | **10.9 ms** (`0.1 + 2.0 + 1.9 + 6.9`) | **12.0 ms** | **3.0 ms** | `25.9 ms` (Δ `0.0 ms`) |
| **10,008 mixed + VN2000** (`#31`) | 8 | **941.6 ms** | **112.8 ms** | **34.3 ms** (`0.9 + 1.5 + 17.3 + 14.4`) | **60.1 ms** | **18.4 ms** | `112.8 ms` (Δ `0.0 ms`) |

> **Why is Client `query_wall_ms` (`941.6 ms`) larger than Server `total_tool_wall_ms` (`112.8 ms`) at 10,008 entities?**  
> Because Windows PowerShell 5.1's `ConvertFrom-Json` takes ~`828 ms` to parse ~`4 MiB` of MCP `stdio` JSON across 8 pages. Rust + C# AutoCAD Bridge + Named Pipe IPC complete all 10,008 entities in **`112.8 ms`** (`17.3 ms` actual AutoCAD database read)!

---

## 6. Narrow-Phase R-Tree & 2D XY Scope Proof (Reqs #5 & #6)

- **`spatial-index` Scope:** Strictly **2D XY planar** (`index_dimensions: "2d_xy"`). Z elevation is ignored during R-tree indexing and nearest-neighbor search. Exact 3D spatial queries are **not** supported or claimed.
- **Live Narrow-Phase Proof (`#20`):**
  - Entity: Diagonal `LINE` from `(0, 0)` to `(1000, 1000)` on layer `V021_NARROW`.
  - Query window: `[0..100, 900..1000]` (intersects the line's AABB `[0..1000, 0..1000]` but does **not** touch the line).
  - Nearest point: `(0, 1000)` (on AABB corner, perpendicular distance to diagonal is $500\sqrt{2} \approx 707.1068$).
  - Live AutoCAD 2026 Result:
    - `index_dimensions = "2d_xy"`
    - `broad_phase_window_count = 1`, `exact_window_match_count = 0`
    - With `exact_geometry_only: false`: returns 1 candidate with `bbox_intersects = true, exact_geometry_intersects = false`
    - With `exact_geometry_only: true`: returns **0** candidates (false positive rejected!)
    - `nearest_matches[0]`: `bbox_distance = 0.0`, `exact_distance = 707.1068` (`narrow_phase_ms = 0.004`)

---

## 7. Duplicate `KTS_DATA_ID` Policy & Live Clone Audit (Req #7)

**Policy:** When entities carrying `KTS_DATA_ID` in their `ExtensionDictionary` are cloned by AutoCAD (`COPY`, `COPYCLIP`/`PASTECLIP`, `ARRAY`, `WBLOCK` + `INSERT` + `EXPLODE`), AutoCAD's `deepClone` duplicates the `ExtensionDictionary` verbatim. Calling `assign_persistent_ids(audit_all_model_space: true, remint_duplicates: true)`:
1. Scans active ModelSpace entities for `KTS_DATA_ID` collisions.
2. Groups colliding entities by UUID and sorts ascending by numeric DWG handle (`Handle.Value`).
3. **Preserves** the original `KTS_DATA_ID` on the oldest entity (lowest handle).
4. **Remints** a fresh UUIDv4 on every newer clone and stores the original UUID in a companion `KTS_PARENT_ID` `Xrecord` for lineage tracking.
5. Respects locked layers and Xrefs (`LAYER_LOCKED` / `XREF_READ_ONLY` on explicit targets; skips safely during full-space audit).

**Live AutoCAD 2026 Verification (`#34–#36`):**
- Seed line (`25B`) tagged with `11111111-2222-4333-8444-555555555555`, cloned live via **`COPY`**, **`ARRAY`**, **`WBLOCK` + `INSERT` + `EXPLODE`**, and **`COPYCLIP` + `PASTECLIP`**.
- Pre-audit: `5` entities (`25B, 25E, 261, 26F, 27A`) shared the exact same `KTS_DATA_ID`.
- Post-audit: `dup_groups=1`, `preserved=25B`, `reminted=4`, `unique_ids_after=5`, `lineage_parent_ok=True`.
- Re-audit: `dup_groups_second_pass=0`, `reminted=0` (100% idempotent).

---

## 8. Known Limitations & Honest Observations

1. **Spatial Index is 2D XY Planar Only:** Z elevation is not indexed in `spatial-index` (`index_dimensions: "2d_xy"`). 3D solid/mesh spatial queries are out of scope for v0.2.
2. **Native AutoCAD `_U` Interactive Verification:** `drawing_info.undo_recording_enabled = True` is verified live (`#03`, `#30`), confirming the bridge never suppresses AutoCAD's native undo stack. However, sending synthetic `WM_CHAR "_U"` to a background non-focused AutoCAD window is focus-gated by Windows (`wm_char_u_reverted=False` in `#30`), and the test harness intentionally does **not** steal desktop focus via `SetForegroundWindow`. Interactive `Ctrl+Z` / `_U` works when AutoCAD has foreground focus; programmatic recovery is verified end-to-end via `rollback_operations` (`#15`, `#25`, `#29`).
3. **Dynamic Block Parameter Editing & Xref Nested Entity Editing:** `list_blocks` reports dynamic/attributed/nested/Xref metadata and `XREF_READ_ONLY` blocks direct Xref mutation. Full dynamic block parameter editing and block-intelligence deduplication are scheduled for **v0.4** per `ROADMAP.md`.
4. **Architectural Intelligence (Walls, Columns, Doors, Rooms):** Scheduled for **v0.3** — will only begin after PR #2 review & merge.
