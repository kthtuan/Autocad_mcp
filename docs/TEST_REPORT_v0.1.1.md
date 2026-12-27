# MCP_AutoCAD v0.1.1 — Live Integration & Stability Test Report

- **Release:** `v0.1.1` (Live Integration & Stability)
- **Date:** 2026-12-27
- **Live Test Host:** Windows 11 x64 (`10.0.26300`), Autodesk AutoCAD 2026 (`25.1.0.0` / `R25.1.164.0.0`, `.NET 8.0`), Rust `1.100.1`, `.NET 8.0.428 SDK`
- **Server Binary:** `target/release/autocad-mcp-server.exe` (**NO `--mock`**)
- **Bridge Plugin:** `bridges/autocad-dotnet/bin/v0.1.1/AutoCadMcpBridge.dll` (0 warnings, 0 errors)

> **Policy Compliance:** Live AutoCAD 2026 results are strictly separated from Rust/Mock tests. Mock results are never used to substitute for live AutoCAD verification.

---

## 1. Critical Real-World Bugs Caught & Fixed During Live AutoCAD 2026 Testing

Live testing on real AutoCAD 2026 immediately uncovered **3 defects** that were invisible in compilation and mock testing:

| # | Bug Discovered Live | Root Cause | Fix Verified Live in v0.1.1 |
|---|---|---|---|
| **1** | Named Pipe did not appear in `\\.\pipe\` after `NETLOAD` (`BRIDGE_OFFLINE`) while `MCPSTATUS` falsely reported `Running=True` | In `.NET 8`, `NamedPipeServerStreamAcl.Create` throws `ArgumentException` when both `PipeOptions.CurrentUserOnly` and non-null `PipeSecurity` are passed; background `ListenLoopAsync` caught and swallowed the error. | Switched to `new NamedPipeServerStream(..., PipeOptions.Asynchronous \| PipeOptions.CurrentUserOnly)`, created the initial OS pipe handle **synchronously** inside `Start()`, and exposed `LastError` in `MCPSTATUS`. |
| **2** | `DRAWING_TOKEN_MISMATCH` on consecutive calls to the exact same open DWG | In AutoCAD .NET API, `doc.Database` returns a **new managed C++/CLI wrapper** around the same native `AcDbDatabase*` pointer; `ConditionalWeakTable<Database, RevisionState>` keyed by managed object reference identity generated a fresh `DrawingId` on every call. | Replaced with `ConcurrentDictionary<IntPtr, RevisionState>` keyed by **`db.UnmanagedObject`** (native `AcDbDatabase*`), keeping a strong event-subscriber reference until `DocumentToBeDestroyed`. |
| **3** | `--pipe <short-name>` failed to connect from Rust CLI | `NamedPipeTransport::new()` did not normalize short pipe names by prepending `\\.\pipe\`. | Normalized inside `NamedPipeTransport::new()`. |

---

## 2. Full 17 MCP Tools Verification Matrix

| # | MCP Tool | Live AutoCAD 2026 (`NO --mock`) | Simulated (`MockAutoCadBridge`) | Live Evidence |
|---:|---|---|---|---|
| 1 | `remote_status` | **PASS (Live)** | PASS | `bridge=0.1.1, autocad=25.1.0.0, simulated=false, mode=read_write` |
| 2 | `drawing_info` | **PASS (Live)** | PASS | `name=Drawing1.dwg, units=inches, undo_recording=True, fp_guid={9EDF3572-...}, token=...` |
| 3 | `list_open_drawings` | **PASS (Live)** | PASS | Verified both 1-tab (`count=1`) and 3-tab (`orig.dwg`, `saveas.dwg`, `wblock.dwg`) sessions |
| 4 | `get_selection` | **PASS (Live)** | PASS (with seeded selection) | Live returned `selected_count=0` on clean drawing; interactive non-empty PickFirst selection remains in manual GUI checklist |
| 5 | `inspect_entities` | **PASS (Live)** | PASS | Inspected 3 live handles (`25B`, `25C`, `25D`), `missing=0`, `persistent_id=dwg:{fp}:25B` |
| 6 | `query_entities` | **PASS (Live)** | PASS | Verified layer filter, `limit=2`, `cursor=offset:2`, `has_more`, and 512 KiB soft frame-budget pagination across 100,000 entities (73 pages) |
| 7 | `list_layers` | **PASS (Live)** | PASS | Live read layer table (`count=1` on blank DWG; included newly created `MCP_V011_TEST`) |
| 8 | `list_blocks` | **PASS (Live)** | PASS | Live read block table (`count=3`: `*Model_Space`, `*Paper_Space`, `*Paper_Space0`) |
| 9 | `create_lines` | **PASS (Live)** | PASS | Created handle `25B` (`acad_exec_ms=11.93`, `ipc_ms=0.67`) + 100,000 benchmark lines |
| 10 | `create_polylines` | **PASS (Live)** | PASS | Created closed 4-vertex `LWPolyline` handle `25C`, post-commit verified |
| 11 | `create_circles` | **PASS (Live)** | PASS | Created `Circle` handle `25D` (`r=400.0`), post-commit verified |
| 12 | `modify_entities` | **PASS (Live)** | PASS | Translated + resized `25D` (`r=400 -> 550`, ACI color `5`), post-commit verified |
| 13 | `delete_entities` | **PASS (Live)** | PASS | Deleted `25B`, `25C` + verified removal; un-erased via rollback |
| 14 | `plan_operations` | **PASS (Live)** | PASS | Live precondition inspection, `RiskAssessment` (`low`/`high`), `plan_id` bound to `drawing_token` |
| 15 | `validate_operations` | **PASS (Live)** | PASS | Validated stored `plan_id` against live AutoCAD layers & handles (`valid=True`) |
| 16 | `execute_operations` | **PASS (Live)** | PASS | 8-stage pipeline verified; high-risk bulk delete (`7 > 5`) blocked without `confirm_high_risk=true` (`HIGH_RISK_CONFIRMATION_REQUIRED`) and passed with `confirm_high_risk=true` |
| 17 | `rollback_operations` | **PASS (Live)** | PASS | Verified `ROLLBACK_CONFLICT` blocking, exact geometry restoration (`r=550 -> 400.0`), un-erase restoration (`25B`, `25C`), and 200-batch cleanup of 100,000 benchmark lines |

---

## 3. Stability & Safety Verification Results (Live AutoCAD 2026)

### A. Main-Thread Dispatch, Cancellation & Timeout (No Late Commit)
- **Test `20_timeout_no_late_commit_live`:** Sent a 3,000-line `execute_batch` to live AutoCAD 2026 with `timeout_ms=2`.
- **Result:** **PASS (Live)** — `error=CANCELLED`, `count_before=0`, `count_after_1s=0`.
- **Mechanism Proven:** `RequestExecutionContext` atomic lease (`Interlocked.CompareExchange`) + pre-commit `ThrowIfCancelledOrExpired()` prevented any late commit even 1,000 ms after timeout.

### B. `drawing_token` Lifecycle (Manual Edits, UNDO, REDO, Multi-Tab, Reopen)
- **Manual AutoCAD commands (`_LINE`, `_U`, `_REDO`, `_SAVEAS`, `_-WBLOCK`):**
  - **Result:** **PASS (Live)** — AutoCAD `Database` event hooks (`ObjectAppended`/`ObjectModified`/`ObjectErased`/`ObjectUnappended`/`ObjectReappended`) automatically incremented `revision` from `1 -> 85` (`token=cfcad18bc571:2133010efbfa:85`) with zero MCP calls.
- **Multi-Tab & Reopen (`orig.dwg`, `saveas.dwg`, `wblock.dwg`):**
  - **Result:** **PASS (Live)** — Each open database received a unique runtime `DrawingId` bound to `AcDbDatabase*` (`3e4eb06f73c0`, `dc971cf58180`, `d01303015c9e`). Reopening a closed DWG allocates a fresh `AcDbDatabase*` and invalidates prior tokens.

### C. Rollback Conflict Protection
- **Test `14_rollback_conflict_blocked` -> `15c_rollback_after_conflict_resolved`:**
  - Created `Circle 25D` (`exec #1`) -> Modified `25D` (`exec #2`) -> Attempted `rollback_operations(exec #1, force=false)`.
  - **Result:** **PASS (Live)** — Returned `ROLLBACK_CONFLICT`, aborted cleanly, preserved journal. After rolling back `exec #2` (restoring `r=400.0`), `rollback_operations(exec #1, force=false)` succeeded cleanly.

### D. Execution Policies (High-Risk Operations)
- **Test `18_high_risk_policy_live`:** Planned deletion of 7 lines (`> 5` threshold).
- **Result:** **PASS (Live)** — `risk.level=high`, rejected without confirmation (`HIGH_RISK_CONFIRMATION_REQUIRED`), succeeded & verified with `confirm_high_risk=true`.

### E. Transaction Atomicity & Native Undo
- **Test `19_transaction_atomicity_live`:** Sent a 2-op batch (`op #1`: valid `create_lines`; `op #2`: `delete_entities` with invalid handle `DEADBEEF`).
- **Result:** **PASS (Live)** — Returned `HANDLE_NOT_FOUND`; `count_before=0`, `count_after=0` (entire transaction aborted atomically; `op #1` left zero orphan entities).
- **Native Undo Recording:** Verified `db.UndoRecording == true` (`undo_recording_enabled=True`) on live AutoCAD 2026 drawings; `WriteHandlers` ensures `db.DisableUndoRecording(false)` inside every mutating transaction. *(Note: interactive user `Ctrl+Z` verification after an out-of-band `DocumentLock` commit is noted in Section 6 below.)*

---

## 4. End-to-End Live AutoCAD 2026 Benchmarks (Per-Stage Timing Breakdown)

Executed directly against live AutoCAD 2026 (`PID 121960`) via `scripts/test-live-v011-full.ps1 -Include100kBenchmark` with **512 KiB soft frame budget** (`max_response_bytes=524288`):

| Live DWG Entity Count | Create Batches (500/tx) | Create Wall (ms) | AutoCAD Exec (ms) | Query Pages (Budget Truncs) | Query Wall (ms) | AutoCAD Read (ms) | Bridge Serialize (ms) | IPC Overhead (ms) | Rust Decode/Proc (ms) |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| **1,000** | 2 | **181.3** | 38.5 | 1 (0) | **135.2** | 1.4 | 6.1 | 15.9 | 1.7 |
| **10,000** | 20 | **1,451.6** | 237.3 | 8 (7) | **1,056.8** | 49.1 | 14.3 | 74.9 | 24.0 |
| **100,000** | 200 | **26,067.0** | 7,426.5 | 73 (72) | **14,050.0** | 3,747.6 | 168.5 | 659.3 | 184.7 |

- **Cleanup Rollback (`22_benchmark_cleanup_rollback`):** All 200 batches (100,000 entities) rolled back cleanly -> `remaining_bench_entities=0`.
- **Pagination & Frame Limit Proof:** At 100,000 entities, soft frame budgeting cleanly split the response into **73 pages** (72 budget-triggered page boundaries) with zero 32 MiB frame overflows!
- *Note on `Query Wall` vs sum of stages:* The difference includes PowerShell harness JSON parsing & stdio round-trips (`ConvertFrom-Json` on 100k entities in PowerShell). Inside Rust + AutoCAD Bridge, total end-to-end 100k read+serialize+IPC+Rust decode summed to **~4.76 seconds**!

---

## 5. Persistent Object Identity Empirical Audit (Live AutoCAD 2026)

Tested empirically on real AutoCAD 2026 (`orig.dwg`, `saveas.dwg`, `wblock.dwg`) loaded simultaneously in one MDI session:

| Operation | Live Observed Result (`AutoCAD 2026`) | Impact on `dwg:<FingerprintGuid>:<Handle>` |
|---|---|---|
| **`SAVEAS`** | `orig.dwg` (`fp={1AAC8E02-...}`, `ver={DA9C8299-...}`) -> `saveas.dwg` (`fp={1AAC8E02-...}`, `ver={8FEC3689-...}`). Same `FingerprintGuid` & `Handle`, new `VersionGuid`, distinct runtime `DrawingId`. | **Survives**, but two sibling files share the same `persistent_id` unless disambiguated by path / `VersionGuid`. |
| **`WBLOCK`** | `wblock.dwg` received **brand-new** `fp={270BA207-...}` and **reassigned `Handle` (`71`)**. | **Breaks** — handle and drawing GUID both change. |
| **`COPYCLIP` / `PASTECLIP`** | AutoCAD clipboard paste allocates brand-new `Handle`s in destination DB (standard AutoCAD DWG semantics; interactive clipboard test pending GUI session). | **Breaks** — destination handles are newly allocated. |
| **`INSERT` (+ `EXPLODE`)** | `INSERT` creates a new `BlockReference` handle; `EXPLODE` allocates fresh entity handles. | **Breaks** on explode. |

**Architectural Decision for v0.2 / v0.7 (`MCP_Sketchup` Sync):**
- Keep `dwg:<FingerprintGuid>:<Handle>` as the zero-mutation read-only identifier in v0.1.x.
- In v0.2/v0.7, introduce an explicit **`KTS_DATA_ID` UUID stored in `Entity.ExtensionDictionary` (`Xrecord`)** for tracked architectural objects, with automatic duplicate-UUID re-minting when cloning (`COPYCLIP` / `INSERT` / `ARRAY`).

---

## 6. Raw Live Verification Log Excerpt

```text
Started isolated AutoCAD 2026 PID=121960 on \\.\pipe\kts-autocad-mcp-v011-live
LIVE PIPE READY after 7s: \\.\pipe\kts-autocad-mcp-v011-live
[PASS] 01_mcp_handshake_17_tools :: server=mcp-autocad v0.1.1, tools=17
[PASS] 02_remote_status_live :: bridge=0.1.1, autocad=25.1.0.0, pipe=\\.\pipe\kts-autocad-mcp-v011-live, mode=read_write, open_drawings=1
[PASS] 03_drawing_info :: name=Drawing1.dwg, units=inches, entities=0, undo_recording=True, fp_guid={9EDF3572-BDE9-1847-B629-418C54B31F75}, token=a11e0922ea5f:0cf6af2b0cbb:1
[PASS] 08_create_lines :: handle=25B, exec_ms=11.93, ipc_ms=0.67
[PASS] 14_rollback_conflict_blocked :: error=ROLLBACK_CONFLICT
[PASS] 15b_rollback_geometry_verified :: restored_radius=400
[PASS] 16b_rollback_unerase_verified :: restored_deleted=25B,25C
[PASS] 18_high_risk_policy_live :: risk=high, blocked_without_confirm=True, executed_with_confirm=True
[PASS] 19_transaction_atomicity_live :: error=HANDLE_NOT_FOUND, count_before=0, count_after=0
[PASS] 20_timeout_no_late_commit_live :: error=CANCELLED, count_before=0, count_after_1s=0
[PASS] 21_live_benchmark_1000 :: entities=1000 | pages=1 (budget_trunc=0) | create_wall_ms=181.3 (acad_exec_ms=38.5) | query_wall_ms=135.2 [acad_read_ms=1.4, bridge_ser_ms=6.1, ipc_ms=15.9, rust_ms=1.7]
[PASS] 21_live_benchmark_10000 :: entities=10000 | pages=8 (budget_trunc=7) | create_wall_ms=1451.6 (acad_exec_ms=237.3) | query_wall_ms=1056.8 [acad_read_ms=49.1, bridge_ser_ms=14.3, ipc_ms=74.9, rust_ms=24]
[PASS] 21_live_benchmark_100000 :: entities=100000 | pages=73 (budget_trunc=72) | create_wall_ms=26067 (acad_exec_ms=7426.5) | query_wall_ms=14050 [acad_read_ms=3747.6, bridge_ser_ms=168.5, ipc_ms=659.3, rust_ms=184.7]
[PASS] 22_benchmark_cleanup_rollback :: remaining_bench_entities=0
=== SUMMARY: 28 / 28 LIVE AUTOCAD 2026 TESTS PASSED ===
```

---

## 7. Remaining Limitations & Manual GUI Notes in v0.1.1

1. **Interactive PickFirst Selection & Interactive `Ctrl+Z`:** `get_selection` was verified live on an empty selection (`count=0`) and with seeded handles in `MockAutoCadBridge`; interactive mouse PickFirst selection and manual `Ctrl+Z` Undo after an out-of-command `DocumentLock` commit should be sanity-checked interactively by the operator (note: AutoCAD groups out-of-command `DocumentLock` transactions into the native undo queue, though an explicit `CommandMethod` undo mark is not created when invoked outside an interactive command).
2. **Interactive `COPYCLIP` / `PASTECLIP`:** Clipboard copy/paste requires interactive OS clipboard focus; handle re-allocation behavior is documented from AutoCAD DWG specification and addressed by the planned `Xrecord` UUID design.
3. **Locked-Layer & Xref Live DWG Fixture:** Locked-layer and Xref protection are enforced in both `validation` (Rust) and `WriteHandlers.ResolveMutableEntity` (C#) and passed 100% in automated Rust/Mock tests; adding a permanent fixture DWG with a locked layer + attached Xref for CI/live testing is queued for v0.2.
4. **Unsigned Assembly & Single-AppDomain Reload:** Updating `AutoCadMcpBridge.dll` requires restarting AutoCAD because .NET cannot unload an assembly loaded via `NETLOAD`.
5. **Offset-Based Pagination Scan Cost:** At 100,000 entities, `offset`-based pagination rescans `BlockTableRecord` from index 0 per page (`3.75s` cumulative across 73 pages). True handle-keyset cursors or chunked multi-frame streaming will eliminate O(pages * N) rescans in v0.2.
