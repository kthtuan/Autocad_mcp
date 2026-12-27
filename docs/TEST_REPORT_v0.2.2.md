# MCP_AutoCAD v0.2.2 — Real-DWG Hardening Test Report

> **Pre-v0.3 Hardening Verification Report** for Pull Request #3 (`feat/v0.2.2-real-dwg-hardening` -> `main`).  
> Every live result below was executed against **Autodesk AutoCAD 2026 (`NO --mock`)** in isolated processes with zero impact on user drawings or running AutoCAD sessions.

---

## 1. Build & Environment Provenance

| Field | Value |
|---|---|
| **Base Commit SHA (SHA-256 Git)** | `efe59417952ce31a89d2dc74aa9985701bf52d840167846b72a7ee832c3c0432` (`main`) |
| **Feature Branch / PR** | `feat/v0.2.2-real-dwg-hardening` (PR #3) |
| **Timestamp (Live Run)** | `2026-12-27T19:11:49+07:00` |
| **AutoCAD Version** | Autodesk AutoCAD 2026 — `R25.1.164.0.0` (API `25.1.0.0`, `net8.0-windows`) |
| **Bridge Version** | `0.2.2` (`AutoCadMcpBridge.dll`, 0 Warnings, 0 Errors) |
| **Rust Toolchain** | `rustc 1.100.1` (`x86_64-pc-windows-msvc`), `.NET 8.0.428` |
| **`autocad-mcp-server.exe` SHA-256** | `53C6E26007542E1DFE17DE119F10073304038994BD903981952D1D8F334F5B34` |
| **`AutoCadMcpBridge.dll` SHA-256** | `7A9A87A5A9F36281A3E51C45DCF44921A15A2B627AD1313837C3B1F71F7F9CD0` |
| **Public Sandboxed Raw Log** | [docs/logs/v0.2.2-live-autocad-2026.log](logs/v0.2.2-live-autocad-2026.log) |
| **Public Sandboxed Test Driver** | [scripts/test-live-v022-hardening.ps1](../scripts/test-live-v022-hardening.ps1) |

---

## 2. Public Sandboxed Live AutoCAD 2026 Results (`13 / 13 PASS`, `NO --mock`)

Executed cleanly in an isolated `%TEMP%` sandbox DWG with guaranteed `try/finally` cleanup:

| # | Test Name | Status | Live Evidence |
|---|---|---|---|
| 1 | `01_28_mcp_tools_registered` | **PASS (Live)** | `tools=28` registered via MCP `tools/list` |
| 2 | `02_bridge_v022_live` | **PASS (Live)** | `bridge=0.2.2, acad=25.1.0.0, simulated=false` |
| 3 | `03_table_classified_with_cells_live` | **PASS (Live)** | `AcDbTable` classified as `table` (not `block_reference`), `rows=3, cols=3` |
| 4 | `04_ellipse_solid_leader_extraction_live` | **PASS (Live)** | `ellipse=1, solid=1, leader=1` extracted with exact geometry |
| 5 | `05_nested_block_wcs_expansion_live` | **PASS (Live)** | `KTS_OUTER_MODULE -> KTS_INNER_CORE` expanded to WCS: `"LIFT LOBBY"` at `(11500.0, 12000.0)`, `block_depth=2`, `total_expanded=36` |
| 6 | `06_vni_vietnamese_text_decoding_live` | **PASS (Live)** | Legacy VNI-Windows + `%%U` strings decoded to `["HẦM", "Ram dốc", "P. KỸ THUẬT", "FLOOR 2 PLAN"]` |
| 7 | `07_list_layouts_and_viewports_live` | **PASS (Live)** | `layouts=4`, `A101_FLOOR` unactivated PaperSpace tab `viewports=2` |
| 8 | `08_qa_poly_dup_5mm_tilt_nonzero_z_and_clean_gaps_live` | **PASS (Live)** | `dups=2`, `misalignments=2` (5mm tilted edge), `non_zero_z=1` (`Z=-450mm` block), `open_gaps=0` (zero false positives on 30mm-spaced closed boxes) |
| 9 | `09_snapshot_cache_hit_live` | **PASS (Live)** | Revision-coherent snapshot cache: `cold=7.4ms -> cached=1.6ms` |
| 10 | `10_detect_drawing_clusters_live` | **PASS (Live)** | Separated `main_clusters=3`, isolated `outliers=1`, resilient to infinite `XLINE` |
| 11 | `11_offset_side_inward_outward_live` | **PASS (Live)** | Single-call `side="inward"` -> `8860.0mm`, `side="outward"` -> `9740.0mm` on `9300×11990mm` rectangle |
| 12 | `12_modify_closed_and_text_with_rollback_live` | **PASS (Live)** | `closed=true` + `text_content="FLOOR 2 (UPDATED)"` committed, verified, then rolled back cleanly to `closed=false` + `"FLOOR 2 PLAN"` |
| 13 | `13_save_drawing_guard_and_safe_copy_live` | **PASS (Live)** | Overwriting open DWG refused (`overwrite_blocked=true`); copy saved cleanly (`35,118 bytes`) |

---

## 3. Real Architectural DWG Regression Summary (`16 / 16 PASS`, Local Private Corpus)

To validate that v0.2.2 resolves every real-world defect observed prior to v0.3, the identical `v0.2.2` binaries were tested live (`NO --mock`) against **4 real Vietnamese architectural DWG projects** (commercial tower podium, preliminary townhouse, multi-story townhouse, and basic design drawing; private files kept strictly local and `.gitignore`'d):

| Capability Verified on Real DWGs | Prior Behavior (`v0.2.1`) | Verified `v0.2.2` Live Result |
|---|---|---|
| **`AcDbTable` classification** | Misclassified as `block_reference` | Classified as `table` (`9 rows × 3 cols`) with cell contents |
| **Multi-layout + Viewport enumeration** | Only active PaperSpace; missed 10/11 layouts | Enumerated all **12 layouts** and all **21 viewports** |
| **Nested `BlockReference` WCS expansion** | Blind to interior walls/doors/labels (`50` block shells in zone) | Expanded **16,041 WCS primitives** in zone (`1.66 s`); extracted elevator-core room labels (`LIFT LOBBY`, `P.ĐỆM`, `P. KTĐ`, `P. KTN`) |
| **Polyline duplicate & 5mm wall misalignment QA** | `0` duplicates, `0` misalignments (ignored polylines) | Detected **22** exact polyline duplicates, **82** collinear overlaps, and **15** near-parallel `5–10 mm` misalignments (including single-corner `5.001 mm` drift across `15 m`) |
| **`BlockReference` non-zero Z detection** | `0` detected (`analysis.rs` ignored blocks/bounds) | Detected **65** non-zero Z entities (`> 0.01 mm`) in Drawing A and **5** in Drawing C |
| **Revision-coherent snapshot cache** | Every QA call re-read AutoCAD (`~480–720 ms`) | `cold=483.7 ms -> cached=8.8 ms` (**55× speedup** on identical `drawing_token`) |
| **VNI-Windows Vietnamese CAD text decoding** | Garbled CP1252 (`HAÀM`, `Ram doác`, `P. KYÕ THUAÄT`, `KHOAÛNG LUØI XAÂY DÖÏNG`) | Decoded cleanly to `HẦM`, `Ram dốc`, `P. KỸ THUẬT`, `KHOẢNG LÙI XÂY DỰNG` (`detected_encoding=vni_windows`) |
| **Extended entity extraction** | Fell into `Other` | Extracted `101` ellipses + `24` solids (Drawing B), `5` leaders (Drawing C), `24` MLeaders + `32` ellipses (Drawing D) |
| **Cluster & stray outlier isolation** | Single outlier stretched extents | Isolated `1` far-away stray outlier from the `5,946`-entity main cluster |
| **Filtered dangling-only `open_gaps`** | False positives on door swings / closed corners | Reduced zone false-positive `open_gaps` while preserving real open gaps |
| **Single-call `offset(side="inward")`** | Required 2 trial calls due to CW/CCW winding | Exact `8860.0 mm` inward offset in 1 call |
| **`modify_entities` (`closed` + `text_content`) + rollback** | Unsupported | Mutated & rolled back cleanly with post-rollback verification |
| **Safe `save_drawing` copy** | Missing tool | Saved verified `2.38 MB` DWG copy in `250 ms` without modifying source DWG |

---

## 4. Headless Rust Core & CI Tests (`cargo test --workspace`)

All **35 / 35** Rust unit & integration tests pass with **0 warnings**:
- `geometry-core` unit tests: **16 passed** (including `vn_text::tests::decodes_real_vietnamese_vni_cad_strings`, `clusters::tests::separates_two_floor_plans_and_flags_stray_outlier`, `topology::tests::detects_single_corner_5mm_tilted_wall_misalignment_and_skips_closed_corners`).
- `geometry-core` precision & benchmark suites: **5 passed** (`v021_precision_tests` 4 + `benchmarks` 1).
- `spatial-index` unit tests: **2 passed** (`2d_xy` window/nearest + 100k bulk-load).
- `validation` & `planner` unit tests: **4 passed**.
- `mcp-server` integration tests: **8 passed** (`integration_tests` 5 + `v011_stability_tests` 1 + `v020_geometry_tests` 1 + `v022_hardening_tests` 1).

---

## 5. Known Remaining Limits (Scoped to v0.3+)

1. **`AcDbOle2Frame` embedded objects:** Exposed as `other("Ole2Frame")`; embedded OLE spreadsheets/images are not parsed in v0.2.2.
2. **Expanded-block mutations remain read-only by design:** `expand_blocks=true` lets AI inspect and analyze nested geometry in WCS, while mutating shared block definitions is deferred to v0.4 (`block-intelligence`) with explicit shared-block blast-radius protection.
3. **Architectural semantic recognition (Walls, Columns, Doors/Windows, Rooms, Stairs, Grids):** Ready to begin in **v0.3 (`crates/recognition`)** on top of this hardened v0.2.2 foundation.
