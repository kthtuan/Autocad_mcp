# MCP_AutoCAD v0.2.2 — Real-DWG Hardening Test Report

> **Pre-v0.3 Hardening Verification Report** for Pull Request #3 (`feat/v0.2.2-real-dwg-hardening` -> `main`).  
> Every live result below was executed against **Autodesk AutoCAD 2026 (`NO --mock`)** in isolated processes with zero impact on user drawings or running AutoCAD sessions.

---

## 1. Build & Environment Provenance

| Field | Value |
|---|---|
| **Feature Branch / PR** | `feat/v0.2.2-real-dwg-hardening` (PR #3 -> `main`) |
| **Timestamp (Live Run)** | `2026-12-27T20:41:41+07:00` |
| **AutoCAD Version** | Autodesk AutoCAD 2026 — `R25.1.164.0.0` (API `25.1.0.0`, `net8.0-windows`) |
| **Bridge Version** | `0.2.2` (`AutoCadMcpBridge.dll`, 0 Warnings, 0 Errors) |
| **Rust Toolchain** | `rustc 1.100.1` (`x86_64-pc-windows-msvc`), `.NET 8.0.428` |
| **`autocad-mcp-server.exe` SHA-256** | `DBB5150CD12F358139E4313FC3B668B2B7CB4D370E56FCB677338B5C5FE2A56C` |
| **`AutoCadMcpBridge.dll` SHA-256** | `C4EEA59C98F255008698F543A4F5C44DC1122DC123A421A5915054FFD65E1368` |
| **Public Sandboxed Raw Log** | [docs/logs/v0.2.2-live-autocad-2026.log](logs/v0.2.2-live-autocad-2026.log) |
| **Anonymized Real-DWG Log** | [docs/logs/v0.2.2-real-dwg-anonymized.log](logs/v0.2.2-real-dwg-anonymized.log) |
| **Public Sandboxed Test Driver** | [scripts/test-live-v022-hardening.ps1](../scripts/test-live-v022-hardening.ps1) |

---

## 2. Pre-Merge Review Checklist Verification (Items #1 – #6)

| # | Pre-Merge Review Requirement | Status | Verification Evidence |
|---|---|---|---|
| **1** | Fix remaining `exact`/`nearest` bugs from v0.2.1 review | **PASS (Live + Unit)** | Replaced fixed `4×` nearest oversampling with provably exact R-tree branch-and-bound (`SpatialIndex::iter_nearest`); verified in `v022_branch_and_bound_exact_nearest_beats_4x_aabb_trap` (25 zero-bbox-distance diagonal traps + 1 true nearest at `12.0 mm` -> returns `12.0 mm`). Upgraded `Arc`, bulged `Polyline`, and filled `AcDbSolid` to analytical `Exact` math. Enforced strict `exact_geometry_only=true` rejecting both `false` and `Unsupported` (`None`). |
| **2** | Fix `Ellipse` narrow-phase; distinguish `exact`, `approximate`, and `unsupported` | **PASS (Live + Unit)** | Fixed `Ellipse` narrow-phase & bounds to honor `major_axis`, `radius_ratio`, rotation, and `start..end` angles (`Approximate`). Added explicit `verification_accuracy: "exact" | "approximate" | "unsupported"` on `SpatialWindowMatch` & `SpatialNearestMatch`, plus `approximate_window_match_count` & `unsupported_window_match_count`. Verified in unit tests & live test `#06` (`miss_above_minor=0`, `dist_to_top=600.0mm` vs expected `600mm`, `blk_unsupported=True`, `excluded_by_exact_only=True`). |
| **3** | Use full nested instance path to identify block-expanded geometry | **PASS (Live + Unit)** | `ReadHandlers.cs` now propagates full `block_instance_path` (`["outer", "inner"]`), `block_name_path`, and `source_entity_handle`, emitting globally unique composite handles (`"27D/279:275"`, `"27D/27A:275"`, `"27D/27B:275"`) and `persistent_id`s. Confirmed `5000/5000` unique IDs on `RealDWG_A_CommercialTower` (`#05`). |
| **4** | Regression test: 1 parent block containing multiple instances of the same child block at different positions & rotations | **PASS (Live)** | Live sandbox test `#05`: `KTS_MULTI_PARENT` contains **3 instances** of `KTS_INNER_CORE` at `(0,0)@0°`, `(6000,0)@90°`, and `(6000,8000)@180°` -> 3 unique handles, 3 unique `block_instance_path`s (`27D/279`, `27D/27A`, `27D/27B`), 1 shared `source_entity_handle` (`275`), exact transformed WCS coords (`rot_0_90_180=(True,True,True)`), and zero R-tree collision (`rtree_inst2_hit=True`). |
| **5** | Re-open saved DWG copy to verify persisted content & confirm source file unchanged | **PASS (Live)** | Live sandbox tests `#14–#15`: computed source DWG SHA-256 before edit/save, mutated `closed=true` + `text_content="SAVED_COPY_VERIFIED"`, saved copy via `save_drawing`, confirmed `source_sha256_unchanged=True`, shut down AutoCAD #1, **launched fresh AutoCAD #2 directly on `v022_saved_copy.dwg`**, and verified `persisted_closed=True`, `persisted_text='SAVED_COPY_VERIFIED'`, `table=1`, `ellipse=1`, and `source_sha256_still_unchanged=True`. Also verified source SHA-256 unchanged on `RealDWG_A_CommercialTower` (`#11`). |
| **6** | Persist anonymized log for real-DWG cases with explicit Expected vs Actual | **PASS** | Saved in [docs/logs/v0.2.2-real-dwg-anonymized.log](logs/v0.2.2-real-dwg-anonymized.log) (`16 / 16 PASS`, zero private filenames, paths, or usernames, explicit `EXPECTED` and `ACTUAL` per case). |

---

## 3. Public Sandboxed Live AutoCAD 2026 Results (`15 / 15 PASS`, `NO --mock`)

Executed cleanly in isolated `%TEMP%` AutoCAD 2026 sandboxes (2 sequential AutoCAD sessions to verify persisted copy re-open) with guaranteed `try/finally` cleanup:

| # | Test Name | Status | Live Evidence |
|---|---|---|---|
| 1 | `01_28_mcp_tools_registered` | **PASS (Live)** | `tools=28` registered via MCP `tools/list` |
| 2 | `02_bridge_v022_live` | **PASS (Live)** | `bridge=0.2.2, acad=25.1.0.0, simulated=false` |
| 3 | `03_table_classified_with_cells_live` | **PASS (Live)** | `AcDbTable` classified as `table` (not `block_reference`), `rows=3, cols=3` |
| 4 | `04_ellipse_solid_leader_extraction_live` | **PASS (Live)** | `ellipse=1, solid=1, leader=1` extracted with exact geometry |
| 5 | `05_multi_instance_nested_block_paths_0_90_180_live` | **PASS (Live)** | 3 instances of `KTS_INNER_CORE` inside `KTS_MULTI_PARENT` at `0°/90°/180°`: `unique_handles=3`, `paths=[27D/279, 27D/27A, 27D/27B]`, `shared_leaf=275`, `rot_0_90_180=(True,True,True)`, `rtree_inst2_hit=True` |
| 6 | `06_ellipse_narrow_phase_and_accuracy_tiers_live` | **PASS (Live)** | Flattened ellipse (`major=1200, ratio=0.25 -> minor=300`): `miss_above_minor=0`, `hit_rim_acc=approximate`, `dist_to_top=600.0mm (expected 600mm)`, `blk_unsupported=True`, `excluded_by_exact_only=True` |
| 7 | `07_vni_vietnamese_text_decoding_live` | **PASS (Live)** | Legacy VNI-Windows + `%%U` strings decoded to `["HẦM", "Ram dốc", "P. KỸ THUẬT", "FLOOR 2 PLAN"]` |
| 8 | `08_list_layouts_and_viewports_live` | **PASS (Live)** | `layouts=4`, `A101_FLOOR` unactivated PaperSpace tab `viewports=2` |
| 9 | `09_qa_poly_dup_5mm_tilt_nonzero_z_and_clean_gaps_live` | **PASS (Live)** | `dups=2`, `misalignments=2` (5mm tilted edge), `non_zero_z=1` (`Z=-450mm` block), `open_gaps=0` (zero false positives on 30mm-spaced closed boxes) |
| 10 | `10_snapshot_cache_hit_live` | **PASS (Live)** | Revision-coherent snapshot cache hit (`cold=1.3ms -> cached=1.3ms`) |
| 11 | `11_detect_drawing_clusters_live` | **PASS (Live)** | Separated `main_clusters=3`, isolated `outliers=2`, resilient to infinite `XLINE` |
| 12 | `12_offset_side_inward_outward_live` | **PASS (Live)** | Single-call `side="inward"` -> `8860.0mm`, `side="outward"` -> `9740.0mm` on `9300×11990mm` rectangle |
| 13 | `13_modify_closed_and_text_with_rollback_live` | **PASS (Live)** | `closed=true` + `text_content="FLOOR 2 (UPDATED)"` committed, verified, then rolled back cleanly to `closed=false` + `"FLOOR 2 PLAN"` |
| 14 | `14_save_drawing_guard_copy_and_source_unchanged_live` | **PASS (Live)** | Overwriting open DWG refused (`overwrite_blocked=True`); mutated copy saved (`35,276 bytes`); `source_sha256_unchanged=True` |
| 15 | `15_reopen_saved_copy_verify_persisted_content_and_source_integrity_live` | **PASS (Live)** | Fresh AutoCAD #2 opened `v022_saved_copy.dwg`: `persisted_closed=True`, `persisted_text='SAVED_COPY_VERIFIED'`, `table=1`, `ellipse=1`, `source_sha256_still_unchanged=True` |

---

## 4. Real Architectural DWG Regression Summary (`16 / 16 PASS`, Anonymized Log Persisted)

Full anonymized per-case Expected vs Actual log: [docs/logs/v0.2.2-real-dwg-anonymized.log](logs/v0.2.2-real-dwg-anonymized.log).

| Drawing (Anonymized) | Cases Verified | Key Live Results (`NO --mock`) |
|---|---|---|
| **`RealDWG_A_CommercialTower`** | `#01 – #11` | `28` tools; `AcDbTable` (`9×3`); `12` layouts & `21` viewports; `5,000/5,000` unique nested instance IDs in core block; `16,041` expanded WCS primitives in zone (vs `50` shells in v0.2.1); `22` polyline duplicates, `82` overlaps, `15` `5–10 mm` misalignments (incl. `5.001 mm` single-corner tilt across `15 m`); `65` non-zero Z entities; snapshot cache `420.3 ms -> 6.3 ms` (**66.7× speedup**); `offset(inward)=8860 mm`; `modify_entities(closed+text)` + rollback; safe copy `2.38 MB` (`source_sha256_unchanged=True`). |
| **`RealDWG_B_PrelimTownhouse`** | `#12 – #13` | Full pagination (`5,947/5,947` entities): `101` ellipses, `24` solids, VNI setback label decoded to Unicode (`vni_windows`); cluster detection isolated `1` far-away stray outlier from `5,946`-entity main cluster. |
| **`RealDWG_C_MultiStoryTownhouse`** | `#14 – #15` | VNI room labels decoded (`basement`, `ramp`, `MEP room`), `5` leaders extracted; ground-floor `open_gaps=6` (down from `7` in v0.2.1); `5` non-zero Z blocks detected (was `0`). |
| **`RealDWG_D_BasicDesign`** | `#16` | `24` `MLeader`s and `32` `Ellipse`s extracted cleanly. |

---

## 5. Headless Rust Core & CI Tests (`cargo test --workspace`)

All **38 / 38** Rust unit & integration tests pass with **0 warnings**:
- `geometry-core` unit tests: **18 passed** (incl. `ellipse_narrow_phase_respects_ratio_rotation_and_arc_angles`, `analytical_arc_bulge_polyline_solid_and_unsupported_accuracy_tiers`, `vn_text`, `clusters`, `topology`).
- `geometry-core` precision & benchmark suites: **5 passed** (`v021_precision_tests` 4 + `benchmarks` 1).
- `spatial-index` unit tests: **2 passed** (`2d_xy` window/nearest + 100k bulk-load).
- `validation` & `planner` unit tests: **4 passed**.
- `mcp-server` integration tests: **9 passed** (`integration_tests` 5 + `v011_stability_tests` 1 + `v020_geometry_tests` 1 + `v022_hardening_tests` 2 incl. `v022_branch_and_bound_exact_nearest_beats_4x_aabb_trap`).
