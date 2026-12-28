# MCP_AutoCAD v0.3.0-alpha.6 — Architectural Recognition, Governance & Quantity Takeoff Verification Report

> **Privacy & Anonymization Notice:** All real architectural DWG corpus filenames, client names, host paths, and personal identifiers are anonymized (`Corpus-A`, `Corpus-B`, `Corpus-C`). Private DWG copies, synchronized single-run ZIP bundles, true-polygon visual proofs, blinded input images, and Excel workbooks remain strictly local outside the repository.
>
> **Alpha & Ground-Truth Disclaimer:** This milestone remains **`v0.3.0-alpha.6`** (open PR #7). Preliminary reference objects (`GT-CorpusB-v3.0-preliminary`) are labeled **"preliminary cross-check — awaiting architect confirmation"** (`36/37` verified-label GT objects + `1/37` unverified `GT-LAU1-01`). `Skill_autocad #1` remains **DRAFT** and untouched.

---

## 1. Build Provenance & Progression (`tree=clean`)

| Iteration | Commit SHA (`tree=clean`) | Server Binary (`autocad-mcp-server.exe`) SHA-256 | Bridge Binary (`AutoCadMcpBridge.dll`) SHA-256 | Key Upgrades |
|---|---|---|---|---|
| `alpha.1` | `b1dadb1` | `28DE1EA9...05326A` | `4EACB19E...0E3DF3` | Initial `crates/recognition` + native `AcDbTable` (`create_tables`) |
| `alpha.2`–`alpha.4` | `cd06ed5`..`6d0c666` | — | `4EACB19E...0E3DF3` | Layer-independent walls/glazing, OBB dimensions, Room–WC separation, closet filter |
| `alpha.5` | `3de78e0` | `F2453CAE...0A2C3D25` | `4EACB19E...0E3DF3` | True CCW `boundary_polygon` + `boundary_holes`, `HeuristicEstimate`, blind merge-conflict warnings |
| `alpha.6` (takeoff) | `b4192eb` | `B1CB6E52...89CD0F13` | `4EACB19E...0E3DF3` | P0.1 Excel governance + `--verify-excel`, P0.2 wall deduplication & cross-section audit, P0.3 strict evaluator + `Pass B-strict`, unseen `Corpus-C` zero-shot |
| **`alpha.6` (P0/P1 placement + `EB17` fix, PR #7)** | **`c92605e`** | **`(clean release built on c92605e)`** | **`(clean release built on c92605e)`** | **P0 mandatory `placement_guard` on table move/resize/rotate/`table_update`, strict verified `exclude_handles` governance, conservative child bounds for non-uniform/mirrored blocks + fail-closed `INCOMPLETE_SCAN` on unmeasurable potentially-affecting entities; P1 architectural sheet-context recognition (`VIEW-01`/`VIEW-02`), source-plan proximity & confusion guard, 5-factor presentation scorecard, dedicated schedule sheet recommendation, and architect multi-zone preview (`candidate_zones`); `74/74` Rust tests + `14/14` live AutoCAD 2026 checks + `EB17` reopen & `0.0000 mm` rollback** |

- **Automated Rust Tests (Simulated / Unit / Integration):** **`74/74` PASS** (`cargo test --workspace`), including all `10` placement geometry tests in `geometry_core::placement::tests`, `layout::tests::recognizes_dual_floor_sheet_and_flags_floor1_table_under_floor2`, `p0_and_p1_table_modify_guard_exclude_handles_unmeasurable_failclosed_and_layout_preview`, `placement_guard_rejects_unverified_tables_paperspace_and_collisions`, and P0.1/P0.2/Section-2/interior-hole tests:
  1. `missing_measurement_kind_defaults_to_unknown_never_direct_measurement` (missing JSON field defaults strictly to `MeasurementKind::Unknown`).
  2. `p02_wall_shapes_deduplication_door_exclusion_and_multi_floor_z` (uniform L-wall, stepped thickness wall, T-wall, two distinct parallel walls, exact duplicate excluded at same Z, identical instance preserved at Z=3600 mm, partial collinear overlap flagged `OverlapConflictNeedsReview`, and `NCUA` door lines excluded from walls).
  3. `room_with_standalone_interior_column_subtracts_cw_hole_accurately` (verifies `boundary_holes.len() == 1`, CW negative area, exact shoelace net area subtraction, and `boundary_hash`).
  4. `da_nang_label_never_matches_an_substring` (whole-word Vietnamese token matching preventing `"ĐA NĂNG"` from matching `"ĂN"`).
- **Synchronized Single Live AutoCAD 2026 Run (`25.1.0.0`, `simulated=false`, `RunID = 20261228_164127`):**
  - Single-run ZIP SHA-256: `4E568C71D71AA5B0D5B2FE07CB8964EAD3D0FB228A6E71FB7642D5D12E4613BB` (`172` files hashed in `MANIFEST.json`: standalone GT JSON, Pass A/B/B-strict JSONs, untouched Excel/CSV/CAD-table payloads, separate blinded-input PNGs, post-check GT-vs-AI PNGs, and native `AcDbTable` reopen artifacts).
  - **Native `AcDbTable` Live Round-Trip:** Inserted room summary table (`create_tables`, handle `EB17`) on a copy of `Corpus-A` → saved copy (`save_drawing`) → closed AutoCAD → reopened in a brand-new AutoCAD 2026 session → verified `entity_type = "table"` via `inspect_entities` and captured visual proof PNG.

---

## 2. P0.1 / P0.2 / Polygon Consistency Audits (`RunID = 20261228_164127`)

### 2.1. True Boundary Polygon & Interior-Hole Consistency Audit
- **Checked:** **`128 / 128` spaces** across Pass A, Pass B, and Pass B-strict on all 6 live plans (`Corpus-A`, `Corpus-B` × 4 floors, `Corpus-C` unseen zero-shot).
- **Result:** **`max |area_m2 - shoelace(boundary_polygon, holes)| = 0.00500 m²`** (`0` failures), **`29` real interior holes (`boundary_holes`)** verified, every space carries deterministic `boundary_hash`.

### 2.2. P0.2 Wall Deduplication, Door-Layer Exclusion & Cross-Section Audit (All 6 Live Plans)
- **Door-layer (`NCUA` / `DOOR`) lines emitted as masonry walls:** **`0`** (previously caused `WALL-30/44` on Ground and `WALL-40/41, 59..64, 74/79` on Roof).
- **Remaining `< 1 mm` duplicate pairs among `Unique` walls:** **`0`** (down from `10` flagged pairs in `20261228_152940`; `5` exact geometric duplicates marked `ExactDuplicateExcluded` + `39` ambiguous overlaps marked `OverlapConflictNeedsReview`, all downgraded to `MeasurementKind::Unknown`, routed to `Can_XacNhan`, and blocked from Excel totals).
- **Unique Walls:** `84` `DirectMeasurement` | `73` `HeuristicEstimate` (open/clamped/non-uniform cross-section).
- **Multi-vertex wall cross-section audit (`Corpus-A WALL-02, 10, 11` with 8/6/6 cleaned vertices):** Ray-cast local width verification detected non-uniform cross-sections → preserved exact polygon `footprint_area = direct_measurement` while honestly marking `length = heuristic_estimate`, `thickness = heuristic_estimate`, `height = unknown` (`non_uniform_wall_section` item emitted to `Can_XacNhan`).
- **Openings / Columns / Spaces:** Openings = `44` `DirectMeasurement` (`0` heuristic); Columns = `54` `DirectMeasurement` (`0` heuristic); Spaces = **`0` `DirectMeasurement`** (100% `GridEstimate` / `OpenBoundaryEstimate`).

### 2.3. Fixture Recognition Basis & Layer Influence (`Pass A` vs `Pass B` vs `Pass B-strict`, All 6 Live Plans, `121` Fixtures)

| Pass | `block_names_stripped` | `geometry_plus_name` | `geometry_plus_layer` | Pure Geometry / Exploded | Built-in Wardrobes Filtered |
|---|---|---:|---:|---:|---:|
| **Pass A** (Full) | `false` | `48` | `1` | `63` | `9` |
| **Pass B** (Blind — text/attrs stripped) | `false` | `48` | `1` | `63` | `9` |
| **Pass B-strict** (Blind + block names stripped) | **`true`** | **`0`** | `26` (foliage layers) | **`86`** | `9` |

> **Layer-Name Influence Disclosure:** In `Pass B-strict`, `geometry_plus_name` drops cleanly to **`0`**. The remaining `26` layer-assisted fixtures are exclusively landscape/foliage blocks on dedicated tree layers (`geometry_plus_layer`). On unseen `Corpus-C` (`Pass B-strict`), BOTH `geometry_plus_name = 0` AND `geometry_plus_layer = 0` (`11/12` pure geometry + `1` filtered wardrobe).

---

## 3. P0.3 Independent Evaluation — Corpus-B (37 Preliminary GT Objects: 36 Verified Label + 1 Unverified `GT-LAU1-01`)

> **Methodology (`RunID = 20261228_164127`):** Pass A, Pass B, and Pass B-strict are each matched **independently** against `GT-CorpusB-v3.0-preliminary` using a `50 mm` approximate grid (`0.0025 m²/cell`, threshold `GOOD >= 0.700` unrounded, edge cases `[0.680, 0.720]` explicitly flagged). Abstention (`chua_xac_dinh`) and red conflict alerts (`vung_gop_can_kiem_tra`) are **NEVER** scored `CORRECT`. Merged groups are evaluated once against the **union** of their constituent GT polygons.

| Metric (37 Preliminary GT Objects; 36 Verified-Label GT) | Pass A (Full) | Pass B (Blind) | Pass B-strict (Blind + No Block Names) |
|---|---:|---:|---:|
| **1–1 Candidate Matches (out of 37 GT)** | `23` (`22` verified) | `23` (`22` verified) | `22` (`21` verified) |
| **1–1 AND Boundary `GOOD` (`IoU >= 0.700`, unrounded)** | `17` | `17` | `17` |
| **STRICT Correct Function (excludes `chua_xac_dinh` & alerts)** | `21` | `19` | `15` |
| **Abstentions (`chua_xac_dinh`) on 1–1** | `2` | `4` | `7` |
| **Wrong Function (`WRONG`) on 1–1** | **`0`** | **`0`** | **`0`** |
| **1–1 + `GOOD` Boundary + `CORRECT` Function** | `17` | `17` | `15` |
| **+ `|Area Error| <= 5%` screening filter** | `10` | `10` | `9` |
| **Actual GT `MERGE` Groups** | `6` | `6` | `6` |
| **True GT `MERGE` Groups Flagged RED (`Vùng gộp`)** | **`5/6`** | **`5/6`** | **`4/6`** |
| **Total Red Conflict Alerts (including 1–1 spaces)** | `5` (`0` on 1–1) | `5` (`0` on 1–1) | `4` (`0` on 1–1) |
| **Missed (`MISS`) / Extra (`EXTRA`)** | **`1 / 0`** | **`1 / 0`** | **`1 / 0`** |
| **Mean Polygon IoU (1–1 matches)** | `0.772` | `0.772` | `0.781` |
| **Area MAE (`m²`) / MAPE (`%`) — All 1–1** | `0.514 m²` / `10.90%` | `0.514 m²` / `10.90%` | `0.528 m²` / `11.17%` |
| **Area MAE (`m²`) / MAPE (`%`) — Excluding unverified `GT-LAU1-01`** | `0.410 m²` / `8.10%` | `0.410 m²` / `8.10%` | `0.420 m²` / `8.25%` |

- **Notable Section-2 Outcomes:**
  - **Level 1 `SP-02` (`Bed1 + Balc-L`):** Now flagged RED (`vung_gop_can_kiem_tra`) in Pass A & Pass B (union IoU `0.946`, union area `+4.13%`), because engulfed `3300 mm` slider `OP-01` triggers the geometric leak guard! (In `B-strict` without slider block name, it stays unflagged — honestly documented as a remaining gap.)
  - **Level 2 `SP-05` (`Flex + Worship`, `23.05 m²`):** Fixed `"ĐA NĂNG"` matching `"ĂN"`, separated `"THỜ"` from `"ĐA NĂNG"`, and added blind dual-cluster guard → now flagged RED (`vung_gop_can_kiem_tra`) across **ALL 3 passes (`A`, `B`, `B-strict`)**!
  - **Threshold edge cases (`[0.680, 0.720]`):** Explicitly flagged (`GT-THUONG-01` unrounded IoU `0.691` `PARTIAL`; `GT-THUONG-09` unrounded IoU `0.712` `GOOD`).
  - **Corpus-A (`RunID = 20261228_164127`):** `6/6` spaces across Pass A, Pass B, and Pass B-strict (`10.8 ms`); `SP-01` (`SÂN TRƯỚC`) now returns neutral **`san_ngoai_troi`** in Pass B and Pass B-strict instead of guessing `san_sau`.

---

## 4. Unseen Project Zero-Shot Validation — Corpus-C (`s3_floor`, Zero Tuning)

Executed strictly **after freezing all recognition rules** on a brand-new unseen multi-room floor plan from `Corpus-C` (`546` top entities / `1,383` expanded entities, `data_truncated = false`, `10.6–16.1 ms`):
- **Geometry & Walls:** `8` enclosed rooms detected consistently across Pass A, Pass B, and Pass B-strict; `12` unique direct walls, `9` heuristic walls, `13` overlap conflicts cleanly quarantined, **`0` door-layer walls**, **`0` `< 1 mm` unique duplicate pairs**.
- **Pure-Geometry `Pass B-strict`:** `0` `geometry_plus_name` AND `0` `geometry_plus_layer` (`11/12` pure geometry + `1` filtered built-in wardrobe).
- **Zero-Shot Function Consistency (`Pass A` / `Pass B` / `Pass B-strict`):**
  - `SP-02` (`3.09 m²`, `WC 05`), `SP-04` (`3.95 m²`, `WC 04`), `SP-05` (`3.63 m²`, `WC 03`) → **`wc`** identically across ALL 3 passes!
  - `SP-03` (`29.24 m²`, `SẢNH TẦNG`) → **`sanh_thang`** identically across ALL 3 passes!
  - `SP-08` (`6.76 m²`, exterior balcony) → **`ban_cong`** identically across ALL 3 passes!
  - `SP-01` (`10.37 m²`, `P.GIA NHÂN`), `SP-06` (`2.32 m²`, `KHO`), `SP-07` (`2.05 m²`, `SÂN PHƠI`) → honestly abstain (`chua_xac_dinh`) in Pass B & Pass B-strict without hallucinating!

---

## 5. P0.1 Live Microsoft Excel 16.0 (`COM`) Governance & Re-Import Audit (`excel_recalc_test/`)

Executed on two **separate** test copies of untouched `runs/20261228_164127/excel/s2_lau1_pass_a_takeoff.xlsx` (recalculated, saved, closed, reopened in a brand-new Excel 16.0 process, and audited via `scripts/export_takeoff_excel.py --verify-excel`):

1. **Mandatory P0.1 Negative Test (`p01_negative_label_tamper_recalc.xlsx`):**
   - Edited ONLY `Phong!G4` (`"Đo trực tiếp"`) and `Phong!K4` (`"Đã xác nhận"`) on merged `SP-02` (exact repro of `20261228_152940`).
   - **After fresh Excel 16.0 reopen:** `Phong!S4 == ""`, **`EligibleCount = 0`**, **`ConfirmedTotal = 0`**, status note = `"Số dòng đủ điều kiện = 0 (KHÔNG hiểu là khối lượng thực = 0 m²)"`.
   - **MCP `--verify-excel` re-import audit:** Caught `TAMPER_READONLY_G` on `SP-02` (`governance_pass = false`, `rejected_rows = ["SP-02"]`).
2. **P0.1 Positive Test & Strict Error-Blocking (`p01_positive_and_error_guards_recalc.xlsx`):**
   - Row 4 approved WITHOUT verified replacement `L` / split confirmation `R` → **`""` (BLOCKED)**.
   - Separate valid region Row 6 with full manual replacement record (`L=3.14`, `M="PLINE-VERIFIED-01 (CAD)"`, `N="m²"`, `O="KTS. Kiểm duyệt"`, `P="2026-12-28 16:40"`, `Q="Đã duyệt"`, `R="Đã tách/duyệt ranh"`) → **`S6 = 3.14`**, **`Count = 1`**, **`Total = 3.14`** (counted ONCE); `--verify-excel` returns **`governance_pass = true`**.
   - **No silent `MAX(0, ...)` clamping:** Excess opening deduction `L=999` → **`"LỖI: DT trừ ô mở vượt diện tích tường"`** and wall total → **`"LỖI: Có dòng nhập sai — chặn tổng"`**; negative height `K=-2.0` → **`"LỖI: Chiều cao <= 0 hoặc trừ ô mở âm"`**.
   - **Blocked & valid BOQ items after fresh reopen:** `W1(L=0) = 0.2376 m³`, `W2(L=BLANK) = ""`, `W3(L=0.5) = 0.3176 m³`, `HeuristicWall = ""`, `BlockedDupWall = ""`, `TotW = 0.5552 m³ (cnt=2)`, `Col1 = 0.144 m³ (cnt=1)`, `FloorFinish_BlankJ = ""`, `FloorFinish_Measured(J=12.35) = 12.35 m² (cnt=1)`, `Door_BlankH = ""`, `Door_H2200 = 1.7591 m²`.

---

## 6. Verified Empty-Zone Placement, P0 Safety Controls, P1 Architectural Sheet Layout & Live `EB17` Fix (`commit c92605e`, `tree=clean`, AutoCAD 2026 `25.1.0.0`)

Following rejection of the initial unverified `EB17` placement and the P0/P1 placement review, a complete verified-placement & architectural layout pipeline (`plan_object_placement` + mandatory transactional `placement_guard`) was implemented and verified live in AutoCAD 2026 across 3 isolated sessions on separate copies of `Corpus-A`:

### 6.1. Live AutoCAD 2026 P0 & P1 Verification Suite (`14/14 PASS`)
| Case | Scenario Verified Live on AutoCAD 2026 (`25.1.0.0`) | Outcome |
|---|---|---|
| `R1` | Repro old `EB17` position (`[186000..200400, 47174..51500]`) | **PASS** — rejected (`OUTSIDE_ZONE`, `52` exact colliding obstacles reported: titleblock logo hatch/lines/ellipses + neighboring border/grids/DIMs; enclosing frame block `A512` expanded cleanly) |
| `R2` | Empty insertion corner while opposite corner hits floor title (`A88D`) | **PASS** — preview `COLLISION` (`A88D`), live `create_tables` aborted atomically (`PLACEMENT_COLLISION`), `model_space_entity_count` unchanged (`1942`) |
| `R3` | Table growing taller after AutoCAD `GenerateLayout()` word-wrap (`1600 mm` naive → `11436.4 mm` actual) | **PASS** — preview measured exact wrapped height (`NO_SAFE_TABLE_LOCATION`), live `create_tables` aborted atomically, DWG unchanged |
| `R4` | Empty spot belonging to neighboring sheet | **PASS** — rejected (`OUTSIDE_ZONE`), proposed position stays strictly inside target sheet `A512` |
| `R5` | Approved zone too small (`3000 × 1500 mm`) | **PASS** — returns `NO_SAFE_TABLE_LOCATION` (`proposed_position = null`), zero DWG write |
| `R6` | Two tables planned together in one batch | **PASS** — sequential reservation assigns distinct non-overlapping pockets separated by `>= 225 mm` clearance |
| `R7` | Different sheet scales (`1:50` → `150 mm`, `1:100` → `300 mm`) & rotated sheet (`15°`) | **PASS** — scale-proportional clearance and rotated-sheet transform verified |
| `R8` | `PaperSpace` placement request | **PASS** — rejected with `UNSUPPORTED_SPACE` (never silently falls back to `ModelSpace`) |
| `R9` | `create_tables` without `placement_guard` | **PASS** — rejected by validator (`INVALID_PARAMETERS`), zero DWG write |
| `R10` | Stale `drawing_token` after external DWG mutation between preview and write | **PASS** — rejected with `DRAWING_TOKEN_MISMATCH`, zero DWG write |
| `R11` | **P0.1:** `modify_entities` moving/updating a `Table` WITHOUT `placement_guard` | **PASS** — rejected (`INVALID_PARAMETERS`), zero DWG write |
| `R12` | **P0.2:** Unverified obstacle handle (`A88D`) passed in `exclude_handles` | **PASS** — rejected (`INVALID_PARAMETERS`), arbitrary obstacle exclusion blocked |
| `R13` | **P0.3:** Complete obstacle scan with conservative child bounds for non-uniform/mirrored `BlockReference`s + fail-closed on unmeasurable entities | **PASS** — `obstacle_scan_complete = true`, `unmeasurable_entity_count = 0` (`21` real fixture/wall blocks now conservatively measured instead of dropped); offline integration test verifies unmeasurable `OLE2Frame` sets `complete = false` (`INCOMPLETE_SCAN`) and blocks `create_tables` with `PLACEMENT_COLLISION` |
| `R14` | **P1:** Architectural sheet context, plan association, scorecard, dedicated-sheet recommendation & architect multi-zone preview (`candidate_zones`) | **PASS** — detected both plans (`VIEW-01: MẶT BẰNG TẦNG 1`, `VIEW-02: MẶT BẰNG TẦNG 2`), matched `EB17` to `VIEW-01`, flagged in-sheet bottom-left pocket as `ambiguous_near_other_plan` (`risk_of_plan_confusion = true`, `overall_score = 69/100`), set `recommend_dedicated_schedule_sheet = true`, and previewed 3 candidate zones side-by-side (`near_floor1_top` infeasible `0`, `in_sheet_bottom_left` `69/100`, `dedicated_schedule_sheet` `90/100`) |

### 6.2. Separate 7-Point Verification of Relocated `EB17` (Fresh AutoCAD 2026 Reopen + Separate Rollback Copy)
| # | Criterion | Status | Measured Evidence (`Corpus-A` Copy, Sheet `A512`, `1:75`, `clearance = 225.0 mm`) |
|---|---|---|---|
| 1 | Table exists & exact handle preserved (no duplicate) | **PASS** | Handle `EB17` preserved, `total_tables_in_dwg = 1`, `model_space_entity_count = 1942 -> 1942` |
| 2 | Data matches source 6 rooms + readable Vietnamese | **PASS** | All 6 rows (`SP-01`..`SP-06`) verified post-reopen; title `"BẢNG THỐNG KÊ PHÒNG – Tầng 1 – Phương án 1"`, statuses `"Đủ bằng chứng sơ bộ"` / `"Chờ xác nhận"` |
| 3 | Located on the exact target sheet (`A512`) | **PASS** | Bounds `[159778.5..169378.5, 33164.5..35142.5]` (`9600 × 1978 mm`), strictly inside target sheet printable frame `[159390.5..185632.4, 32845.0..54241.7]` |
| 4 | Inside authorized zone with verified clearances | **PASS** | Left border `388.0 mm`, bottom border `319.5 mm`, top to grid `225.0 mm`, right to title `225.0 mm` (all `>= 225 mm` = `3.0 mm` paper margin) |
| 5 | Zero collision verified after fresh reopen | **PASS** | `plan_object_placement` post-reopen returns `VALID`, `collisions = 0` |
| 6 | Readability, grid alignment & typography visual check | **PASS** | Verified via identical-scale full-sheet before/after PNGs & high-res close-up PNG (`RecomputeTableBlock(true)` + proportional cell margins; zero grid/text mismatch, zero clipping) |
| 7 | Rollback on separate DWG copy | **PASS** | `rolled_back = true`, `position_delta_mm = 0.0`, `bounds_delta_mm = 0.0000`, `layer_restored = true`, `cells_restored = true` |

### 6.3. Post-PR #8 P0 Placement Governance, P1 Architectural Layout & 3-Corpus Live AutoCAD 2026 Verification (`commit 9ea321e`, `tree=clean`, AutoCAD 2026 `25.1.0.0`)

Verified on **clean release binaries** (`autocad-mcp-server.exe` SHA-256 `2E8D6C75B490EEE0699AE808657A05F426E73CB15AB5F2B0C1334A7A0CC2FDC4`, `AutoCadMcpBridge.dll` SHA-256 `0BA0D49AE95B0A644A8040F325AF74C2712E90B16935DBF928AF6F99492D73A6`, both stamped `9ea321e (clean)`), with **`77/77` Rust workspace tests PASS** (`0` warnings, C# Release `0 Warning(s), 0 Error(s)`) and live AutoCAD 2026 execution across copies of **all three real architectural corpora** (originals untouched):

#### Separate Geometric Safety vs Architectural Layout Quality Matrix (Live AutoCAD 2026 — `9ea321e`)
| Corpus & Scenario (Anonymized) | Target Sheet & Batch | P0 Governance Checks | Geometric Safety Verdict (Post-Reopen) | Architectural Layout Verdict (Separate!) | Rollback / Notes |
|---|---|---|---|---|---|
| **`Corpus-A`** (`EB17`, multi-floor + multi-option `PA1` vs `PA2`, `12` adjacent frames, `1,942` ents) | Sheet `A512` (`1:75`, `225 mm` clearance), in-place `EB17` relocation + 2-table candidate batch check | **5/5 PASS:** P0.1 single-plan sync (`selected_zone_id`/`token`/`guard`), P0.2 `PREFERRED_ZONE_INFEASIBLE` (no silent switch), P0.3 live `HIGH_RISK_CONFIRMATION_REQUIRED` block when `risk_of_plan_confusion=true` (DWG unchanged, `0.0 mm` drift) + explicit override, P0.4 `1/2` partial batch rejected (`PARTIAL_BATCH_FIT_1_OF_2`), P1 multi-option (`VIEW-03`) + learned conventions + template proposal (`requires_architect_approval=true`) | **`PASS`** (`scan_complete=true`, `unmeasurable=0`, post-reopen `VALID`, **`0` collisions**, `6/6` rooms preserved) | **`NEEDS_ARCHITECT_DECISION`** (`69/100` in-sheet due to `ambiguous_near_other_plan` under Floor 2; dedicated sheet option **`90/100 GOOD`**) | Separate copy rollback **`PASS`** (`PosDelta=0.0000 mm`, `BoundsDelta=0.0000 mm`) |
| **`Corpus-B`** (multi-floor, `5` stacked vertical adjacent frames, `1,391` ents) | Floor 1 frame `11146E39` (`1:100`, `300 mm` clearance), **2-table batch** (Room + Door Schedule) in the same frame | **PASS:** P0.2 tiny strip returns `PREFERRED_ZONE_INFEASIBLE` (`guard=null`, no silent switch); P1 learned layer, `150 mm` median/recommended text height, `5` frames, vertical pitch `21389.5 mm`, template proposal (`requires_architect_approval=true`) | **`PASS`** (`scan_complete=true`, `unmeasurable=0`, post-reopen `VALID / VALID`, **`0, 0` collisions** on `1515437E`, `151543BE`) | **`GOOD`** (`85/100` in-sheet, `risk_of_plan_confusion=false`, `ready_to_execute=true`; dedicated sheet **`90/100 GOOD`**) | Full-frame before/after & zoomed close-up visually verified (clean side-by-side layout flanking floor title) |
| **`Corpus-C`** (`37,833` ents, `19` adjacent horizontal frames, multi-floor `Ground / Mezzanine / Floor 2`) | Mezzanine frame `4459` (`1:100`, `300 mm` clearance), **2-table batch** (Room + Door Schedule) | **PASS:** Oversized batch (`150 mm`) live-blocked by P0.2 + P0.4 (`PARTIAL_BATCH_FIT_1_OF_2`, `PREFERRED_ZONE_INFEASIBLE`, `guard=null`, zero DWG write); balanced `140 mm` batch (`recommended_table_text_height_mm`) placed atomically; P1 correctly kept distinct floors (`Ground`/`Mezzanine`/`Floor 2`) without false option labels | **`PASS`** (`scan_complete=true`, `unmeasurable=0`, post-reopen `VALID / VALID`, **`0, 0` collisions** on `2626C90F`, `2626C94F`) | **`ACCEPTABLE_WITH_NOTES`** (Room Table `82/100 GOOD`, Door Table `78/100 ACCEPTABLE_WITH_NOTES`, `risk_of_plan_confusion=false`; dedicated sheet **`87/100 GOOD`**) | Full-frame before/after & individual table close-ups visually verified (crisp 1-line `140 mm` text side-by-side above plan) |

#### Real-World Bugs Uncovered & Fixed During Live 3-Corpus AutoCAD 2026 Runs
1. **Dry-Run Preview Token Drift (`af70f50`, `2b27d3f`, `64e26a7`):** Live AutoCAD 2026 runs revealed that opening an existing table `ForWrite` inside aborted `MeasureTableLayout`, plotting PNGs via `PlotEngine`, and AutoCAD's background idle notifications on non-entity bookkeeping objects (`SortentsTable`/`DBDictionary`/`BlockTableRecord` extents cache on the 37,833-entity `Corpus-C` DWG) incremented `drawing_token` falsely during read-only multi-zone scans. Fixed by cloning existing tables read-only in `MeasureTableLayout`, wrapping strictly read-only operations in `BeginDryRunReadOnly`, and tracking `DocumentRouter` revisions on `Entity` and `LayerTableRecord` mutations only.
2. **IEEE-754 Flush Boundary / Clearance Round-Trip (`0bb1945`, `9ea321e`):** Reopening saved `Corpus-C` tables placed flush at exact clearance (`299.9999999999927 mm` vs `300.0 mm`, `7.3e-12 mm` IEEE-754 ULP drift) falsely flagged `OUTSIDE_ZONE` / `COLLISION`. Fixed with `1e-6 mm` epsilon in `Rect::inside` and `Rect::overlaps` plus regression test `flush_clearance_roundtrip_tolerates_ieee754_ulp` (real `0.01 mm` violations remain strictly rejected).
3. **Positional Option Disambiguation & Scale Learning (`2b27d3f`, `0bb1945`):** Restricted positional option fallback (`Phương án k`) to horizontal frame rows that repeat the **same floor** (distinguishing `Corpus-A` `PA1` vs `PA2` while keeping `Corpus-C` `Ground`/`Mezzanine`/`Floor 2` clean), and prioritized title-declared drawing scales (`TL 1/100`) for `recommended_table_text_height_mm`.

### 6.4. Parallel `Skill_autocad` + `Autocad_mcp` L01–L04 Live AutoCAD 2026 Evaluation (`commit 0c41c1f`, `tree=clean`, `Skill_autocad 9ea04d7`, `39` MCP Tools)

- **Clean Build Provenance:**
  - `Autocad_mcp`: commit `0c41c1fb12bfac4f83d2a6ba5afc92cf2448bd88` (`tree=clean`), `80/80` Rust workspace tests PASS; `autocad-mcp-server.exe` SHA-256 `056796060FCB0BC169D6DA4641D5ED98E3C5FABC16C1A94761C89BC38833A12E`; `AutoCadMcpBridge.dll` SHA-256 `8EE07B5CC670019684CF243503E84203F3D9970FDD4953B1593964ED222EBA87`.
  - `Skill_autocad`: commit `9ea04d7` (`tree=clean`, PR #1 kept in **DRAFT**), `32/32` Node/MCP tests PASS (`6` read-only guidance tools preserved).
  - Runtime: Autodesk AutoCAD 2026 (`25.1.0.0`, `simulated=false`), working exclusively on local copies with source file SHA-256 verified unchanged.
- **L01 Rough Plan (`18` LINE entities on layer `0`, `mm`, `6200 × 4200 mm`):**
  - Bare `.dxf` `capture_view` verified live (`DXFCapture = true`); `micro_gaps = 1` (`5.001 mm` at `32`/`33` with continuous inner face `38`, `conflict = true`), paired-break rough opening `OP-01` (`900.0 mm`, jambs `3C`/`3F`, `project_mark = null`, `mark_status = "unknown_width_only"`), `unclassified_strokes = 1` (`#40`, `1300.0 mm`, `status = "unknown"`), snapped continuous portal area `23.69 m²` vs virtual face-closure zones `12.00 + 11.60 m²` (`approved_for_boq = false`, mutually exclusive).
  - Guarded review overlay (`KTS_REVIEW_VIRTUAL_CLOSURE` + `KTS_REVIEW_CHECK_MARKERS`): `0` collisions, re-run idempotency `idempotent_no_new_items = true` (`4/4` skipped), fresh AutoCAD 2026 reopen verified `18/18` original layer-`0` lines untouched, separate rollback restored exact `18` entities.
- **Same-Model Isolated `Skill OFF` vs `Skill ON` Comparison (Live AutoCAD 2026):**
  1. **`L01` Blind Run (Answer Key Excluded):** `Skill OFF` proposed tentative door mark `D-01` from `900 mm` width alone, treated `5.001 mm` primarily as a snap error to weld closed, and added ungrounded centerline areas. `Skill ON` (`plan_guide("rough_plan")` + anonymized `plan_intake`, `0` leaked paths/tokens/handles/coords) kept door mark, room name, and floor level (`Z=0`) strictly `Unknown`, flagged `5.001 mm` as `CONFLICT`, and reported conditional areas separately (`100%` rubric match).
  2. **`Corpus-C` Mezzanine `70%`-Masked Real DWG (`21` real openings, `1` remaining `+3.000` datum, `397` entities at `Z = +89.260 mm`):** Both rejected `Z = +89.260 mm` 2D drift and inferred all `3` unlabeled WCs from sanitary fixtures. However, **`Skill OFF` fabricated `17` wrong project door marks** (`D1` instead of held-out `D5`, `D2` instead of `Dw`, `WS3` instead of `WvH`, `VK1` instead of `VK2`, `W5` instead of `WC` → **`22.7%` answered precision** `[5/22]`) and invented `+2.950` (`-50 mm` WC drop) without section datum; **`Skill ON` achieved `100.0%` answered precision** (`5/5` correct, `0` fabricated marks, `16` honest `insufficient_evidence` abstentions), flagged missing `NT`/`KC` surface qualifier on `+3.000`, refused unverified WC step-down values, and additionally caught X-void lines on `SP-11` (`6.84 m²`) and small-WC completion label spillover risk.
- **3-Corpus Progressive Stratified Masking (`0%`, `30%`, `70%`, `100%-strict` across 5 Views: `Corpus-C` Mezzanine, `Corpus-B` Floor 1 & Ground, `Corpus-A` Option 1 & Option 2 Floor 1 — Pre-Blind Leakage Audited & Schedule Table Removed):**

| Masking Tier (Aggregated 5 Views) | Claim Type | Ground Truth (`GT`) | Correct | Wrong | Missed | Extra | Insufficient Evidence | Precision on Answered | Coverage on Total `GT` |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|
| **`0%` Reference** | `door_tag` (L02) | `17` | `17` | `0` | `0` | `0` | `0` | `100.0%` (`17/17`) | `100.0%` |
| **`0%` Reference** | `room_label` (L03) | `34` | `32` | `0` | `0` | `0` | `2` | `100.0%` (`32/32`) | `94.1%` |
| **`0%` Reference** | `floor_level` (L04) | `14` | `14` | `0` | `0` | `0` | `0` | `100.0%` (`14/14`) | `100.0%` |
| **`30%` Masked** | `door_tag` (L02) | `17` | `9` | `1` | `0` | `0` | `7` | `90.0%` (`9/10`) | `52.9%` |
| **`30%` Masked** | `room_label` (L03) | `34` | `27` | `4` | `0` | `0` | `3` | `87.1%` (`27/31`) | `79.4%` |
| **`30%` Masked** | `floor_level` (L04) | `14` | `10` | `0` | `0` | `0` | `4` | `100.0%` (`10/10`) | `71.4%` |
| **`70%` Masked** | `door_tag` (L02) | `17` | `6` | `0` | `0` | `0` | `11` | `100.0%` (`6/6`) | `35.3%` |
| **`70%` Masked** | `room_label` (L03) | `34` | `25` | `4` | `0` | `0` | `5` | `86.2%` (`25/29`) | `73.5%` |
| **`70%` Masked** | `floor_level` (L04) | `14` | `4` | `0` | `0` | `0` | `10` | `100.0%` (`4/4`) | `28.6%` |
| **`100%` Strict Blind** | `door_tag` (L02) | `17` | `0` | `0` | `1` | `0` | `16` | `N/A` (`0` answered, `0` fabricated) | `0.0%` |
| **`100%` Strict Blind** | `room_label` (L03) | `34` | `25` | `2` | `0` | `0` | `7` | `92.6%` (`25/27`) | `73.5%` |
| **`100%` Strict Blind** | `floor_level` (L04) | `14` | `0` | `0` | `0` | `0` | `14` | `N/A` (`0` answered, `0` fabricated) | `0.0%` |

- **Guarded Approved Completion Trial (`Corpus-B` Floor 1 `70%`-Masked Copy):** Restored 2 approved room labels, 1 approved door mark, and 1 approved floor level via `plan_drawing_completion` + `create_texts` (`placement_guard` enforced) → `4/4` created with `0` collisions in proximal neighborhoods, re-run `idempotent_no_new_items = true` (`0` duplicates), verified after fresh AutoCAD 2026 reopen, and separate rollback `PASS`.

---

## 7. Remaining Known Limitations (Honest Alpha Disclosure)
1. **Table Placement & Auto-Completion Remain `alpha`:** Multi-corpus P0 governance, P1 layout scoring, and guarded annotation completion are verified live on 3 corpora, but formal architect sign-off, PaperSpace layout support, dedicated-sheet auto-instantiation, and `MLeader` callouts when small rooms (`< 3.5 m²`) displace labels across thin partitions remain open before exiting `alpha`.
2. **Mis-Layered Door Blocks & Double-Height `X`-Crossed Voids (`Corpus-C` Finding):** Door/window blocks placed by draftsmen on wall layers (with child entities on door layers) or tags placed on `KICHTHUOC` (`WS1`), as well as `X`-crossed double-height voids (`"THÔNG TẦNG"`) separated from usable floor slabs only by wide sliding glass (`3200 mm`), require child-layer inspection and `X`-void boundary recognition in the next alpha iteration.
3. **Bare `.dxf` `Standard` `txt.shx` Font:** Bare `.dxf` files defaulting `Standard` TextStyle to ASCII `txt.shx` render Vietnamese characters `đ`/`ư` as `?` unless switched to a Unicode TTF style.
4. **Stair-shaft open landings & `WC03`/`WC04` inner counter polylines & 50 mm Evaluator Grid:** As documented in `alpha.6`; `Skill_autocad #1` remains **DRAFT** and no stable release is published.

See anonymized live log: [docs/logs/v0.3.0-alpha-live-autocad-2026.log](logs/v0.3.0-alpha-live-autocad-2026.log).
