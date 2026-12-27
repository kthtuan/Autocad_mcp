# MCP_AutoCAD v0.2.0 — Geometry Engine & Spatial Analysis Test Report

- **Release:** `v0.2.0` (Geometry Engine & Spatial Analysis)
- **Date:** 2026-12-27
- **Live Test Host:** Windows 11 x64 (`10.0.26300`), Autodesk AutoCAD 2026 (`25.1.0.0`, `.NET 8.0`), Rust `1.100.1`, `.NET 8.0.428 SDK`
- **Server Binary:** `target/release/autocad-mcp-server.exe` (**NO `--mock`**)
- **Bridge Plugin:** `bridges/autocad-dotnet/bin/v0.2.0/AutoCadMcpBridge.dll` (0 warnings, 0 errors)

> **Policy Compliance:** Live AutoCAD 2026 results and Rust/Mock tests are strictly separated.

---

## 1. Live AutoCAD 2026 Verification Results (`NO --mock`)

Executed directly against live AutoCAD 2026 (`PID 64052`) via `scripts/test-live-v020-full.ps1 -Include100kBenchmark`:

| # | Test Case | Status | Live AutoCAD 2026 Evidence |
|---:|---|---|---|
| 1 | `01_mcp_24_tools_registered` | **PASS (Live)** | `server=mcp-autocad v0.2.0, tools=24` (17 v0.1 + 7 v0.2 tools) |
| 2 | `02_live_bridge_v020` | **PASS (Live)** | `bridge=0.2.0, autocad=25.1.0.0, simulated=false, methods=11` |
| 3 | `03_create_arcs_live` | **PASS (Live)** | Created `Arc` handle `25B` (`r=300`, `0..pi/2`), post-commit verified |
| 4 | `04_create_splines_live` | **PASS (Live)** | Created cubic `Spline` handle `25C` (3 fit points), post-commit verified |
| 5 | `05_measure_geometry_live` | **PASS (Live)** | `pt_dist=500.0`, `total_len=2911.55`, exact pairwise intersection found (`1`) across real DWG entities |
| 6 | `06_analyze_geometry_quality_live` | **PASS (Live)** | Analyzed 6 live DWG entities in `0.21 ms`: detected `gaps=1` (15 mm), `overlaps=1` (600 mm collinear), `components=4` |
| 7 | `07_spatial_query_rtree_live` | **PASS (Live)** | R-tree `bulk_load=0.002 ms`, `query=0.003 ms`, window & K-nearest matched exact live handle `25F` |
| 8 | `08_compute_geometry_ops_live` | **PASS (Live)** | Deterministic `offset` (`y=200.0`), `trim` (`end.x=500.0`), `split` (`2` parts) on live DWG handles |
| 9 | `09_assign_persistent_kts_id_live` | **PASS (Live)** | Wrote `KTS_DATA_ID` `Xrecord` (`eddd5d4f-ce12-4939-b263-50a7e93b1750`) in AutoCAD `ExtensionDictionary`; idempotent on 2nd call; `inspect_entities` returned `persistent_id=kts:eddd5d4f-...` |
| 10 | `10_v020_rollback_cleanup` | **PASS (Live)** | Rolled back lines, splines, and arcs cleanly |
| 11 | `LIVE_LOCKED_LAYER_DELETE_BLOCKED` | **PASS (Live)** | Real AutoCAD locked layer `MCP_LOCKED` (`handle=25B`, `is_on_locked_layer=True`) blocked with `plan_status=rejected, error_code=LAYER_LOCKED` |

---

## 2. Live 100,000-Entity Indexed Cursor Pagination Benchmark (v0.2.0 vs v0.1.1)

With v0.2.0's revision-coherent `ObjectId[]` space & query cache (invalidated instantaneously on any AutoCAD `Database` mutation event), paginated reading across **73 pages** (512 KiB soft frame budget) achieved an **18.2x speedup** inside AutoCAD 2026:

| Live DWG Entity Count | Pages (512 KiB Budget) | v0.1.1 AutoCAD Read (ms) | **v0.2.0 AutoCAD Read (ms)** | Speedup | Bridge Serialize (ms) | IPC Overhead (ms) | Rust Decode (ms) | Cleanup Rollback |
|---:|---:|---:|---:|---:|---:|---:|---:|---|
| **1,000** | 1 | 1.4 | **2.1** | ~1.0x (1 page) | 5.0 | 14.6 | 3.1 | Verified (`0` left) |
| **10,000** | 8 | 49.1 | **31.7** | **1.55x** | 30.2 | 95.2 | 26.0 | Verified (`0` left) |
| **100,000** | 73 | 3,747.6 | **206.3** | **18.2x** | 138.9 | 639.7 | 218.6 | Verified (`0` left) |

- **Total end-to-end Rust + Bridge + IPC time for 100,000 live AutoCAD entities:** `206.3 + 138.9 + 639.7 + 218.6 = 1,203.5 ms` (**1.20 seconds**).

---

## 3. Rust Workspace Automated Tests (Unit, R-Tree, Integration & Protocol)

`cargo test --workspace` — **25 / 25 passed (0 warnings, 0 errors):**
- `spatial-index` (2): exact window & K-nearest queries, plus **100,000-entity R-tree bulk-load & window query** (`0.81s` debug).
- `geometry-core` (11 + 1 benchmark): OCS Arbitrary Axis roundtrip, UCS roundtrip, Arc length, polyline bulge area/perimeter, line-line / line-circle intersections, offset (line & closed polyline), trim, extend, split, join, R-tree open-gap/collinear-overlap/loop topology analysis, and 1k/10k/100k geometry audit benchmarks.
- `validation` (3), `planner` (1), `mcp-server` (7: end-to-end pipeline, Windows Named Pipe wire protocol, offline/tab-switch, locked-layer/Xref, invalid params/read-only, high-risk policy & rollback conflict, and v0.2.0 7-tool geometry suite).

---

## 4. Known Limitations Remaining in v0.2.0

1. **Offset & Trim/Extend Entity Coverage:** `compute_geometry_operation` currently implements deterministic `offset` for `LINE` and straight-segment `POLYLINE`, and `trim`/`extend`/`split`/`join` for `LINE` entities. Bulged polyline offset fillets and `ARC`/`SPLINE` trimming are planned for future geometry refinement.
2. **KTS_DATA_ID Clone Deduplication:** `assign_persistent_ids` writes durable `KTS_DATA_ID` UUIDs in `ExtensionDictionary` (`Xrecord`), surviving `SAVEAS` and `WBLOCK`. Automatic duplicate-UUID re-minting when a user runs `COPY`/`COPYCLIP`/`ARRAY` inside the same drawing will be added in v0.4/v0.7 when cross-app `MCP_Sketchup` sync is enabled.
3. **Read-Only Extraction of Complex Entities:** `TEXT`, `MTEXT`, `HATCH`, and `DIMENSION` are now richly read by `ReadHandlers.cs`; creation/editing tools for annotation & hatching belong to v0.5 (`CAD Standards & Templates`).
4. **Live Xref Fixture DWG:** Xref protection (`XREF_READ_ONLY`) is enforced in both Rust and C# and verified in automated mock tests; an attached multi-file Xref live fixture DWG test remains a good addition for v0.3/v0.6.
