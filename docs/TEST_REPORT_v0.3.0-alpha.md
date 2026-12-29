# MCP_AutoCAD v0.3.0-alpha — Architectural Recognition, Governance, Placement, Full-Dossier Search & Evaluation Report

> **Privacy & Anonymization Notice:** All real architectural DWG corpus filenames, client names, developer/project codes, host paths, and personal identifiers are anonymized (`Corpus-A`, `Corpus-B`, `Corpus-C`, sealed holdout `Corpus-D`, sealed multi-DWG Xref holdout `Corpus-E`, sealed 3-DWG holdout `Corpus-F`, and untouched sealed 53-sheet BIM/Revit AIA holdout **`Corpus-G`**). Private DWG copies, synchronized single-run bundles, true-polygon visual proofs, 2.5D overlay/section diagrams, blinded input images, raw JSON-RPC dumps, and Excel workbooks remain strictly local outside the repository.
>
> **Alpha & Ground-Truth Disclaimer:** Development remains in **`v0.3.0-alpha.11.1`** (PR #11 awaiting review — not merged; `Skill_autocad #1` remains **DRAFT**; no Cloudflare deployment; no automated 3D SketchUp generation). Preliminary reference objects (`GT-CorpusB-v3.0-preliminary`, `Corpus-F`, `Corpus-G` `provisional_ground_truth`) are labeled **"preliminary cross-check — awaiting architect confirmation"**. Sealed `Corpus-G` was never opened until after frozen clean binaries (`e6ac145` / `4b18b4d`) were sealed.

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

### 6.5. `v0.3.0-alpha.9` — P0 6-Issue Review Fixes, P1 7-Stage Full-Dossier Search, P3 `L05–L12` Suite & P4 3-Mode + Sealed `Corpus-D` Holdout (`41` MCP Tools)

#### 6.5.1. Build Provenance & Automated Test Verification (Honest Binary Mapping)
| Component / Run Scope | Source Commit & Tree State | Binary SHA-256 (Actual Executed Binary) | Automated Suite |
|---|---|---|---|
| **P3 Live Run (`L05–L12`) — Rust Server** | `Autocad_mcp` `26c221e` (`tree=clean`) | `D12B21171A6DF208822013E6FF21084E6913F8E4672CE6A25BBADF5155A280F3` | `cargo test --workspace` |
| **P3 Live Run (`L05–L12`) — C# Bridge** | `Autocad_mcp` `26c221e` (`tree=clean`) | `77D68B264B8B8AD17EE6952DEA41290E06A3B97158BD34AC79606E3660E8A2C7` | `dotnet build -c Release` (`0` warnings/errors) |
| **P0/P1 (`Corpus-B/C`), P4 (`Corpus-C`) & Sealed Holdout (`Corpus-D`) — Rust Server** | `Autocad_mcp` `4826228` (`tree=clean`; Rust source identical to embedded `80c997d clean`) | `C9E1504F1F2E3B69822AB6DE6EEFFD7D89A3BD2DD6504834785D65E285514A1A` | **`84/84` Rust tests PASS** (`0` warnings, `41` MCP tools) |
| **P0/P1 (`Corpus-B/C`), P4 (`Corpus-C`) & Sealed Holdout (`Corpus-D`) — C# Bridge** | `Autocad_mcp` `4826228` (compiled from exact `4826228` `WriteHandlers.cs` immediately prior to commit; embedded stamp `9b9c7cc dirty`) | `A9CC521D8D7D9BD7BD713EF7B360C032EA22E3F9E688412BDC87D2A6112BBA44` | `dotnet build -c Release` (`0` warnings/errors) |
| **Co-Developed `Skill_autocad` (Draft PR #1)** | `Skill_autocad` `9393645` (`tree=clean`) | Bundled `dist/worker.mjs` (`383.0 kB`) | **`37/37` Node/MCP tests PASS** (exact `6` read-only tools) |
| **Live Runtime** | Autodesk AutoCAD 2026 (`25.1.0.0`, `simulated=false`) | All mutations run on isolated local copies; source DWG SHA-256 verified unchanged | `privacy_leaks_to_skill = 0` across all 4 live Skill sessions |

#### 6.5.2. P0 Six Review Issues Verification Matrix
| # | Review Issue | Verification Method & Evidence | Status |
|---|---|---|---|
| **P0.1** | `StableTargetId` (`drawing_id + revision + handle + block_instance_path + boundary_hash`), rejecting bare `OP-xx`/`SP-xx` as sole approval key | Rust integration test `p0_stable_target_id_enforcement_rejects_ephemeral_op_sp_and_stale_revision` verifies both `INVALID_PARAMETERS` (bare `OP-xx`/`SP-xx`) and `DRAWING_TOKEN_MISMATCH` (stale revision / boundary hash); live `Corpus-B` `plan_drawing_completion` succeeded exclusively via `approved_targets[]` bound to `StableTargetId`. *(Note: the local PowerShell audit script checked `$err.result.isError` instead of JSON-RPC `$err.error` on negative live probes, so live negative rejection flags recorded `false` in the wrapper summary; rejection logic itself is verified in the `rmcp` integration suite.)* | **PASS** (Rust integration + live positive path) |
| **P0.2** | Door schedules emit verified original `project_mark` ONLY (never `OP-xx`) | Live `Corpus-C` Mezzanine: AutoCAD `"BẢNG THỐNG KÊ CỬA"` Column 0 has **`0` `OP-xx` strings** (`VK2`, `WS2`, `D5`, `WS1`, `W4`, `"Chưa có mã (chờ KTS)"`); verified identically in exported Excel `Cua` sheet (`corpus_c_tang_lung_a9_takeoff.xlsx`) | **PASS (Live AutoCAD + Excel)** |
| **P0.3** | Separate `door` / `glazing_partition` / `window` / `rough_opening_candidate` / `rejected_false_gaps[]`; recover mis-layered openings & `KICHTHUOC` tags | Live `Corpus-C` Mezzanine: recovered `VK2` ×3 (`glazing_partition`, `3000 mm`), `WS1` ×2 (`window`, `1370 mm` from `KICHTHUOC`), `WS2` (`2500 mm`), `D5` ×3 (`780 mm`), `W4` ×2 (`1000 mm`); quarantined `19` non-opening voids in `rejected_false_gaps[]` (eliminating all 3 prior false gaps). Live `L06`: `3` physical doors + `1` bare rough opening + `4` rejected false gaps | **PASS (Live AutoCAD)** |
| **P0.4** | Check room-polygon containment (`rect_inside_space_polygon`) & fall back to native AutoCAD **`MLeader`** (`create_mleaders`) with `placement_guard` | Live `Corpus-B` Floor 1 compact WC (`SP-01`): detected label overflow outside polygon → proposed `mleader_callout` → created native `AcDbMLeader` (`151542A7`) with `0` collisions (visually verified via before/after PNGs), re-run `idempotent_no_new_items = true` (`0` duplicates), fresh AutoCAD 2026 reopen verified `151542A7:m_leader`, separate copy rollback `rolled_back = true` (`0` remaining handles) | **PASS (Live AutoCAD + Reopen + Rollback)** |
| **P0.5** | Reconcile true origin of `CD-01…CD-04` vs real project door schedules & details | Live `search_project_dossier` `door_schedule_origin_audit` across `Corpus-A`, `Corpus-B`, `Corpus-C`, and `Corpus-D` (see table below) | **PASS (Live AutoCAD across 4 real projects)** |
| **P0.6** | Separate `X`-crossed double-height voids & handle bare `.dxf` styles cleanly | Live `L05–L12` (`8/8` bare `.dxf` `capture_view` PASS); `X`-void separation verified in unit tests + `Corpus-C` Mode 2/3 & `Corpus-D` Mode 2/3 audits *(overlay-layer `X`-void geometry auto-detection in `elements.rs` remains tracked for `alpha.10`)* | **PARTIAL (Live DXF PASS; overlay `X`-void auto-detector in `alpha.10`)** |

#### 6.5.3. `CD-01…CD-04` Origin Audit Across Real Projects vs Synthetic `L12`
| Project (Anonymized) | Sheets / Frames Scanned | Native `AcDbTable` Schedules | Exploded `LINE+TEXT` Schedules | Door Detail Sheets | Actual Original Mark Families Found | `CD-01…CD-04` Present? |
|---|---:|---:|---:|---:|---|---|
| **`Corpus-A`** (Preliminary) | `12` frames (1 DWG) | `0` | `0` | `0` | None on floor plans (`0` door tags) | **NO** |
| **`Corpus-B`** (3-DWG Cross-File Dossier) | `40` sheets (active + 2 read-only sibling DWGs, source SHA-256 unchanged) | `0` | `2` | `7` | `27` marks: `D1..D7, Dn, Dv, S1..S2, VK1..VK7, Đ1..Đ7, Đn, Đv` (`30` section/elev datums) | **NO** |
| **`Corpus-C`** (Multi-Sheet DWG) | `104` regions / `19` frames (1 DWG) | `0` | `0` | `14` | `28` marks: `D1..D10, VK1..VK2, W1..W13, WD1, WS1..WS2` (`83` section/elev datums, `5` general notes) | **NO** |
| **`Corpus-D`** (Sealed Holdout DWG) | `27` sheets (1 DWG) | `0` | `0` | `6` actual (`1` false-hit Drawing List) | Real layout/detail marks: `L1..L3, DWC, ĐR, D1..D9, S1..S6` | **NO** |
| **`L12`** (Synthetic Dossier Fixture) | `5` sheets (1 DXF) | `0` | `1` | `1` | `CD-01..CD-04` (synthetic fixture built from spec example) | **YES (Synthetic fixture only)** |

**Conclusion:** `CD-01…CD-04` originated exclusively as an illustrative example in the rough-plan specification document and does **not** exist in any of the 4 real architectural projects.

#### 6.5.4. P3 Extended Rough-Plan Suite (`L05–L12`, Live AutoCAD 2026 `25.1.0.0`, `capture_view` `8/8` PASS)
| Test | Scenario | Live AutoCAD 2026 Verified Output | Area / Width Accuracy | Honest Abstention & Provenance |
|---|---|---|---|---|
| **`L05`** | Single-line `LINE` walls (no thickness) | `walls=0`, `single_line_walls=7` (`thickness_mm=null`, `HeuristicEstimate`), `2` rooms | `14.00 m²` & `10.50 m²` (`0.00%` err, `4` verts each) | `2/2` rooms `chua_xac_dinh`; `0` fabricated thicknesses |
| **`L06`** | Double-line walls + multiple door breaks + chase gap | `walls=16`, **`3` physical doors** (`900, 800, 750 mm`, `rough=false`), **`1` bare rough opening** (`950 mm`, `rough=true`), **`4` `rejected_false_gaps`** (incl. `180 mm` chase) | `15.33 m²` interior; `0.0 mm` width error on all `4` openings | `0` fabricated marks; chase gap cleanly rejected |
| **`L07`** | Oblique `45°` & `30°` walls | `walls=8` (oblique double-line pairing), `2` crisp `4`-vertex rooms | `15.61 m²` (vs `16.00`, `-2.4%`) & `8.81 m²` (vs `9.00`, `-2.1%`) | `2/2` `chua_xac_dinh`; `StableTargetId` present |
| **`L08`** | Curved `ARC` & bulged `POLYLINE` walls | `walls=6`, `2` curved rooms (`10` & `13` polygon vertices) | `6.82 m²` (vs `7.07`, `-3.5%`) & `9.31 m²` (vs `9.53`, `-2.3%`) | `2/2` `chua_xac_dinh`; `StableTargetId` present |
| **`L09`** | 5-room empty townhouse (no furniture) | `walls=8`, `5/5` rooms (`4` verts each) | `18.40, 15.64, 14.72, 11.44, 7.92 m²` (`0.00%` error) | **`5/5` abstained `chua_xac_dinh`** (`0` hallucinations) |
| **`L10`** | 5-room nameless plan with exploded geometry furniture | `walls=15`, `8` exploded fixtures (`bed`, `sofa_set`, `wardrobe`, `toilet`, `lavabo`, `cooktop`, `kitchen_counter`, `kitchen_sink`), `5/5` rooms | `17.60, 17.60, 8.80, 17.60, 8.00 m²` (`0.00%` error) | **`5/5` exact function** (`phong_ngu`, `phong_khach`, `wc`, `bep`, empty room `chua_xac_dinh`) |
| **`L11`** | Missing doors, tags, DIM & floor levels | `walls=10`, **`3/3` bare breaks** (`900, 1200, 800 mm`, `rough=true`), `1` virtual closure scenario | `0.0 mm` width error | **`0` fabricated marks**, **`0` fabricated levels (`Z=0` rejected)** |
| **`L12`** | Multi-sheet full-dossier recovery (`5` sheets) | `3` physical doors (`900, 780, 700 mm`), `3` spaces; `search_project_dossier` ran all **7 stages** (`S4` schedule, `S5` details, `S6` Section A-A, `S7` WC `-50 mm` note) | Recovered **6/6 missing items**: `OP-01..03 -> CD-01..03 (S4)`, `SP-01/03 -> NT ±0.000 (S6)`, `SP-02 (WC) -> -0.050 candidate_requires_confirmation (S7)` | WC drop strictly marked `candidate_requires_confirmation` |

#### 6.5.5. P4 Independent 3-Mode Evaluation on `Corpus-C` Mezzanine (`70%` Masked, Frozen `MCP@4826228` + `Skill@9393645`, Same Model, Live AutoCAD 2026 Read-Only)
| Mode | Existing Info Read | Masked Info Recovery | Wrong Inference | Undetermined (`UNKNOWN`) | Geometric Accuracy | P2 7-Field & Privacy |
|---|---:|---:|---:|---:|---|---|
| **Mode 1: `AI + MCP`** (Skill OFF, single window) | **`7/7` (`100.0%`)** | **`14/37` (`37.8%`)** — Doors `0/15`, Rooms `7/11`, Levels `7/11` *(incl. 3 ungrounded single-window `+3.000` guesses on `SP-04/09/10`)* | **`0/45` (`0.0%`)** | **`24/45` (`53.3%`)** (abstained on genuinely untagged `OP-10`) | `12/12` spaces (`0.00 m²` err), `21/21` openings (`0.0 mm` err) | No P2 schema (`N/A` privacy) |
| **Mode 2: `AI + MCP + Skill`** (single window) | **`7/7` (`100.0%`)** | **`7/37` (`18.9%`)** — Doors `0/15`, Rooms `7/11`, Levels `0/11` *(strictly refused to guess levels without section!)* | **`0/45` (`0.0%`)** | **`31/45` (`68.9%`)** (abstained on `OP-10` + all missing levels/marks) | `12/12` spaces (`0.00 m²` err), `21/21` openings (`0.0 mm` err) | Full P2 7-field (`68` anon claims `e1..e68`), **`0` privacy leaks**; caught `SP-02` merge conflict & `Vườn khô` |
| **Mode 3: `AI + MCP + Skill + Full Dossier`** (all `19` sheets, `7` stages) | **`7/7` (`100.0%`)** | **`37/37` (`100.0%` by role/mark/level)** — Doors **`15/15`** (`VK2, WVP, D5, Dw1, WC2, WC1`), Rooms **`11/11`** *(honest note: 1 room-number swap `SP-05` labeled `WC 03` vs held-out `WC 05`, while WC function & `+2.970` level are exact)*, Levels **`11/11`** (incl. exact **`+2.970` `-30 mm` WC drop** from 1:50 WC detail sections!) | **`0/45` (`0.0%`)** *(corrected automated `W3` suggestion to true `WC1`, abstained on genuinely untagged `OP-10`)* | **`1/45` (`2.2%`)** (`OP-10` genuinely untagged in entire dossier) | `12/12` spaces (`0.00 m²` err), `21/21` openings (`0.0 mm` err) | Full P2 7-field, **`0` privacy leaks** |

#### 6.5.6. Final Zero-Shot Evaluation on Completely Untouched Sealed Holdout `Corpus-D` (`SH-07` Floor 1, `27` Sheets, `5,529` Entities)
- **Holdout Integrity:** Sealed `Corpus-D` had never been inspected or used for tuning prior to this run. Original source DWG SHA-256 (`2158ECB498463F5E9FE6050863115E30F08EDC47EE5FFD3B4F4675C2C71D2433`) verified **100% unchanged** before & after (a working copy was resaved from AutoCAD 2007 to 2018 with missing legacy SHX fonts substituted solely on the copy to avoid GUI modal blocking).

| Mode | Existing Info Read | Masked / Dossier Recovery | Wrong Inference | Undetermined (`UNKNOWN`) | Geometric Accuracy | P2 7-Field & Audit Notes |
|---|---:|---:|---:|---:|---|---|
| **Mode 1: `AI + MCP`** (Skill OFF, single `SH-07` window) | **`2/2` (`100.0%`)** | **`10/17` (`58.8%`)** — Doors `0/7`, Rooms `8/8` *(incl. ungrounded guesswork on empty `SP-01/02/06`)*, Levels `2/2` | **`0/23` (`0.0%`)** | **`11/23` (`47.8%`)** (`4/4` unrecoverable wet levels abstained) | `8/8` spaces (`0.00 m²`), `7/7` openings (`0.0 mm` vs DIMs) | No P2 schema |
| **Mode 2: `AI + MCP + Skill`** (single `SH-07` window) | **`2/2` (`100.0%`)** | **`5/17` (`29.4%`)** — Doors `0/7`, Rooms `5/8` *(refused to guess empty `SP-01/02/06`)*, Levels `0/2` | **`0/23` (`0.0%`)** | **`16/23` (`69.6%`)** (`4/4` wet levels + empty rooms abstained) | `8/8` spaces (`0.00 m²`), `7/7` openings (`0.0 mm` vs DIMs) | Full P2 7-field, **`0` privacy leaks**; caught `14B4AC` hidden section-cut split & `SP-08` X-void |
| **Mode 3: `AI + MCP + Skill + Full Dossier`** (all `27` sheets, `7` stages) | **`2/2` (`100.0%`)** | **`16/17` (`94.1%`)** — Doors **`7/7` (`100%`)** (`L2, DWC, L3, ĐR, DWC, ĐR, L1` from `SH-12` + `SH-19/21/23`), Rooms **`8/8` (`100%`)** proved from `SH-05`, Dry Levels **`1/2`** (`+3.900` on `SP-02`; `SP-08` documented as open floor void) | **`0/23` (`0.0%`)** *(rejected `SH-13` Drawing List `D1..D9` false-positive trap, caught 4 real drafting typos in the DWG, abstained `4/4` on wet/loggia levels where `SH-10` section was drawn flat)* | **`5/23` (`21.7%`)** (`4/4` unrecoverable wet levels + `SP-08` void datum) | `8/8` spaces (`0.00 m²` err); `OP-03` face-mounted slider raw OBB `1800 mm` vs clear `1200 mm` (`600 mm` delta documented in `observed_data`) | Full P2 7-field, **`0` privacy leaks** |

### 6.6. `v0.3.0-alpha.10` — P0.1 Semantic/MLeader Guards, P0.2 Door Metrics & 3-Way Sync, P0.3 Void/WC Disambiguation, Xref Hardening, P1 Skill Upgrade & P2 4-Mode Evaluation (`Corpus-C` & Sealed New `Corpus-E`)

#### 6.6.1. Unified Clean Build Provenance & Automated Tests (`server_git_commit == bridge_git_commit`, `tree=clean`)
| Component | Source Commit & Tree State | Actual Executed Binary SHA-256 | Automated Suite |
|---|---|---|---|
| **Rust MCP Server (`autocad-mcp-server.exe`)** | `Autocad_mcp` `4edc609c34853afcd6dcb89a6ff9102da19afc41428c039a49d4bb572db8b4d7` (`tree=clean`) | `249732582ADF3E82F06D66B0E6165F86CAE20839EBABF2B9997FFE0083757ADC` | **`88/88` Rust tests PASS** (`0` warnings, `41` MCP tools) |
| **C# AutoCAD Bridge (`AutoCadMcpBridge.dll`)** | `Autocad_mcp` `4edc609c34853afcd6dcb89a6ff9102da19afc41428c039a49d4bb572db8b4d7` (`tree=clean`) | `8004EF114F15214863DAA302318AF8C8CA7FDCDF5EE9BFB3E5F0141D5CF7F6E6` | `dotnet build -c Release` (`0` warnings, `0` errors) |
| **Live `remote_status` Check** | `simulated=false`, AutoCAD 2026 `25.1.0.0`, **`unified_clean_match = true`** | Server & bridge hashes match clean HEAD `4edc609` identically | *(Positive `Corpus-B` before/after PNG + reopen + rollback trial was captured at `5c8e115` `tree=clean` with identical `WriteHandlers.cs`; all R1..R6 live rejections, Corpus-C/D/E P0 audits, and all 8 P2 4-mode runs ran on `4edc609`)* |
| **Co-Developed `Skill_autocad` (Draft PR #1)** | `Skill_autocad` `04cdf5d69890e83a6533d5b2bf807b5d1f8c71660d8a7cf7ca536168dd02a162` (`tree=clean`) | Bundled `dist/worker.mjs` (`388.5 kB`) | **`39/39` Node/MCP tests PASS** (exact `6` read-only tools) |

#### 6.6.2. P0.1 Live Negative JSON-RPC Rejection Proofs (`6/6` REJECTED LIVE on `Corpus-B`, `4edc609`) & Positive Unicode `MLeader` Proof
| Case | Rejected / Verified Scenario (Live AutoCAD 2026) | Raw JSON-RPC Error / Live Result | Verdict |
|---|---|---|---|
| **`R1`** | Bare ephemeral `SP-01` key (missing `StableTargetId`) | `-32602 [InvalidParameters]`: ephemeral `OP-xx`/`SP-xx` rejected without `approved_targets[]` | **PASS (Live)** |
| **`R2`** | `Corpus-B` `SP-01` (`void/thong_tang`, `1.03 m²`, 0 fixtures) labeled `"WC PHÒNG NGỦ"` (exact repro of `alpha.9` `151542A7` defect) | `-32602 [InvalidParameters] P0.1 SEMANTIC_MISMATCH`: void/open-space rejected against WC/habitable text | **PASS (Live)** |
| **`R3`** | Wrong `drawing_id` (`other_project_999` vs active `2d622f4293f2`) | `-32602 [DrawingTokenMismatch]`: rejected before planning/write | **PASS (Live)** |
| **`R4`** | Stale `revision` (`stale:999` vs live `...:1`) | `-32602 [DrawingTokenMismatch]`: re-inspect & re-approve required | **PASS (Live)** |
| **`R5`** | Missing `boundary_hash` on space target | `-32602 [InvalidParameters]`: valid `boundary_hash` mandatory for space writes | **PASS (Live)** |
| **`R6`** | Direct `create_mleaders` reproducing `alpha.9` leader path slashing through `"mái kính cường lực"` + `2000` DIM | `-32602 [PlacementCollision] P0.1 MLEADER_PATH_COLLISION`: caught obstacle `11146B77` (`dimension/KICHTHUOC`), transaction aborted atomically | **PASS (Live)** |
| **`Pos-1`** | `plan_drawing_completion` on compact `WC03` (`SP-05`, `1.82 m²`, `fixtures=["Toilet"]`) | Semantic check `compatible=true`; straight leader paths blocked by dense surrounding DIM/TEXT → **failed closed honestly** (`0` forced collisions) | **PASS (Safe fail-closed; multi-segment routing = PARTIAL)** |
| **`Pos-2`** | Unobstructed native `MLeader` `151542A7` (`"MÁI KÍNH CƯỜNG LỰC"`) exiting right into clean margin (`placement_guard` + `check_leader_path=true`) | `0` collisions, crisp Vietnamese Unicode (legacy VNI TTF skipped), fresh AutoCAD 2026 reopen verified `151542A7:m_leader`, separate-copy rollback `rollback_verified=true` | **PASS (Live + Reopen + Rollback)** |

#### 6.6.3. P0.2 Door Metrics, P0.3 Space Topology & 3-Way JSON/CAD-Table/Excel Sync (`Corpus-C`, `Corpus-D`, `Corpus-E` — `4edc609`)
| Real Corpus | Key P0.2 Door Metrics Verified Live | Key P0.3 Space Topology & Disambiguation Verified Live | `--verify-excel` 3-Way Sync |
|---|---|---|---|
| **`Corpus-C`** (Mezzanine, `21` openings) | All **`6/6`** `780 mm` swing doors (`OP-07, 08, 11, 12, 13, 15`): **`opening=780.0`, `clear=660.0`, `leaf=680.0`, `frame_depth=100.0`, `bbox=780×780 mm`** (`any_frame_depth_780 = false`) | All **`3/3`** WCs separated with unique `room_code` + `disambiguation_signature`: `SP-06 (WC 05, 3.20 m²)`, `SP-09 (WC 04, 3.98 m²)`, `SP-10 (WC 03, 3.71 m²)`; `4` `crossed_void_bays` (`VOID-01..04`) | **`21/21` rows**, `issues=[]`, **`sync_pass=true`**, **`governance_pass=true`** |
| **`Corpus-D`** (`SH-07` Floor 1, `7` openings) | **`OP-03`** (`14B12F`, `*U38` slider): **`opening=1200.0`, `clear=1200.0`, `leaf=1100.0`, `frame_depth=245.0`, `bbox=1800×245 mm`**; swing doors `OP-02/04/05/06`: `frame_depth=100.0` decoupled from `850/900 mm` swing bbox | `HIDDEN` section line `14B4AC` excluded (`excluded_non_boundary_handles=["14B4AC"]`), reducing false-split `8 -> 6` true spaces + `VOID-01` (`2.50 m²`); `SH-13` Drawing List excluded (`drawing_list_sheets_excluded=1`, `0` false `D1..D9` door details) | **`7/7` rows**, `issues=[]`, **`sync_pass=true`**, **`governance_pass=true`** |
| **`Corpus-E`** (Sealed new Villa `SH-07` Floor 2, Xref base plan, `50` openings) | All `4/4` WC doors (`Dw`): **`opening=800.0`, `clear=680.0`, `frame_depth=100.0`**; all `3/3` bedroom doors (`Dg3`): **`opening=1300.0`, `clear=1220.0`, `frame_depth=100.0`**; terrace doors `D7/D6`: `opening=1500/1600`, `frame=115/89` | Zero `eInvalidInput` on Xref base plan (`64` walls, `26` cols, `40` fixtures, `10` spaces, `23` door tags); `WC 02` (`7.83 m²`), `WC 03` (`6.71 m²`), `WC 04` (`4.97 m²`) & `PHÒNG NGỦ CHÍNH / 02 / 03` cleanly separated | **`50/50` rows**, `issues=[]`, **`sync_pass=true`**, **`governance_pass=true`** *(fixed 1-word rough-opening label mismatch caught by `--verify-excel`)* |

#### 6.6.4. P2 Independent 4-Mode Evaluation (Identical Model, Frozen Clean `MCP@4edc609` + `Skill@04cdf5d`, Live AutoCAD 2026 Read-Only)
- **Sealed New `Corpus-E` Integrity:** Multi-DWG detached residential villa (`17` original `.dwg` files, Xref-based floor plans + sections/elevations + WC details + door details). All **`17/17`** original DWG SHA-256 hashes verified **`0` mismatches** before and after evaluation. Working copy had ~`70%` of `SH-07` room labels (`18` labels), door/window tags (`14` tags), and WC callout banners (`4` callouts) physically erased and visually verified (`0` leakage) while sibling reference DWGs remained intact for Modes 3 & 4.

| Corpus | Mode | Geometry (`Area` / `Width` / `f=780` bugs) | Room Function | Room Code (`WC/PN`) | Door / Win Mark | Floor Elevation (`Unverif. WC Drops`) | Wrong Inference | Undetermined | P1 4-State / Epistemic & Skill Leaks |
|---|---|---|---:|---:|---:|---:|---:|---:|---|
| **`Corpus-C`** (`Tầng Lửng`, `70%` masked, `14` spaces, `21` ops) | **1. `AI + MCP`** | `14/14`, `21/21` (`0.00 m²`, `0.0 mm`, `0`) | `10/14` (`71.4%`) | `0/4` (`0.0%`) | `6/21` (`28.6%`) | `7/14` (`50.0%`, `0`) | `0/53` (`0.0%`) | `31/53` (`58.5%`) | Collapsed to generic `unknown` (`N/A` leaks) |
| **`Corpus-C`** | **2. `AI + MCP + Skill`** | `14/14`, `21/21` (`0.00 m²`, `0.0 mm`, `0`) | `10/14` (`71.4%`) | `0/4` (`0.0%`) | `6/21` (`28.6%`) | `7/14` (`50.0%`, `0`) | `0/53` (`0.0%`) | `31/53` (`58.5%`) | **`100% / 100%`**, **`0` leaks** (`unavailable`/`not_applicable`/`conflict`) |
| **`Corpus-C`** | **3. `AI + MCP + Full Dossier`** | `14/14`, `21/21` (`0.00 m²`, `0.0 mm`, `0`) | `14/14` (`100.0%`) | `4/4` (`100.0%`) | `21/21` (`100.0%`) | `8/14` (`57.1%`*, `0`) | `0/53` (`0.0%`) | `7/53` (`13.2%`) | `0% / 0%` (ad-hoc strings; left 6 void levels `null`) |
| **`Corpus-C`** | **4. `AI + MCP + Skill + Full Dossier`** | `14/14`, `21/21` (`0.00 m²`, `0.0 mm`, `0`) | **`14/14` (`100.0%`)** | **`4/4` (`100.0%`)** | **`21/21` (`100.0%`)** *(incl. `OP-10=UNKNOWN`)* | **`14/14` (`100.0%`)** *(incl. `+2.970` WC, `NONE` voids)* | **`0/53` (`0.0%`)** | **`1/53` (`1.9%`)** *(true untagged `OP-10`)* | **`100% / 100%`**, **`0` leaks** *(caught `MB BTVD` `WC 03` typo via 1:50 WC detail sheets!)* |
| **`Corpus-E`** *(Sealed New Holdout, `SH-07` Floor 2, `70%` masked, `10` spaces, `19` target ops)* | **1. `AI + MCP`** | `10/10`, `19/19` (`0.00 m²`, `0.0 mm`, `0`) | `10/10` (`100.0%`) | `1/6` (`16.7%`) | `5/19` (`26.3%`) | `2/10` (`20.0%`, `0`) | `1/45` (`2.2%`)† | `26/45` (`57.8%`) | Single-window only (`N/A` leaks) |
| **`Corpus-E`** | **2. `AI + MCP + Skill`** | `10/10`, `19/19` (`0.00 m²`, `0.0 mm`, `0`) | `10/10` (`100.0%`) | `1/6` (`16.7%`) | `5/19` (`26.3%`) | `3/10` (`30.0%`, `0`) | **`0/45` (`0.0%`)** | `26/45` (`57.8%`) | **`100% / 100%`**, **`0` leaks** *(flagged `SP-08` curved-rail split conflict & `OP-39..50` pergola)* |
| **`Corpus-E`** | **3. `AI + MCP + Full Dossier`** | `10/10`, `19/19` (`0.00 m²`, `0.0 mm`, `0`) | `10/10` (`100.0%`) | **`1/6` (`16.7%`)** *(missed all 5 masked `WC/PN` codes)* | `17/19` (`89.5%`) *(missed `S11`, `S13`)* | `9/10` (`90.0%`, `0`) *(recovered `+3.750` WC)* | `1/45` (`2.2%`)† | `7/45` (`15.6%`) | `0% / 0%` (ad-hoc schema; stopped at shallow dossier summary) |
| **`Corpus-E`** | **4. `AI + MCP + Skill + Full Dossier`** | `10/10`, `19/19` (`0.00 m²`, `0.0 mm`, `0`) | **`10/10` (`100.0%`)** | **`6/6` (`100.0%`)** *(`WC 02/03/04`, `PN 02/03`, Master)* | **`19/19` (`100.0%`)** *(+ secondary `Sw2..Sw4`)* | **`10/10` (`100.0%`)** *(`+3.800` / `+3.750` WC / `NONE`)* | **`0/45` (`0.0%`)** | **`0/45` (`0.0%`)** | **`100% / 100%`**, **`0` leaks** *(resolved legacy `WC 3/4/5` & `S8/S9` drafting typos across 8 DWGs!)* |

> \* `Corpus-C` Mode 3 left all 6 void `floor_level` fields as ambiguous `null` without `not_applicable` (`8/14` vs Mode 4's explicit `"NONE"` + `not_applicable` `14/14`).
> † **Honest Architectural Note on `Corpus-E` `SP-08` (`1.45 m²`):** `SP-08` is a narrow curved cantilevered gallery sliver (`R2450` balustrade) extending slightly into the bounding box of the `THÔNG TẦNG` atrium X-lines. MCP classified `SP-08` as `void` due to X-line bbox intersection (causing Mode 1 & Mode 3's architectural reclassification of `SP-08` to `+3.800` slab edge to register as `1/45` mismatch against the automated `NONE` void key, while Mode 2 explicitly flagged the curved-railing false-split conflict). Logged honestly below as a curved-void boundary limitation.

#### 6.6.5. Honest Technical & Architectural Verdict Summary (`v0.3.0-alpha.10`)
| Axis | Technical Verdict | Architectural Verdict | Evidence & Remaining Gaps |
|---|---|---|---|
| **P0.1 Semantic & MLeader Write Guards** | **PASS** (`6/6` live rejections + reopen + rollback) | **PARTIAL** | Blocks semantic/identity/path defects atomically & renders Unicode cleanly; compact rooms surrounded on all 4 sides (`WC03` `1.82 m²`) fail closed safely instead of auto-routing bent multi-segment leaders. |
| **P0.2 Separated Door Metrics & 3-Way Sync** | **PASS** (`Corpus-C 21/21`, `Corpus-D 7/7`, `Corpus-E 50/50`) | **PASS** *(on recognized blocks)* / **PARTIAL** *(exploded multi-leaf)* | All swing & face-mounted slider metrics decoupled cleanly (`0` `frame_depth=780` bugs); `Corpus-E` still misses `6` exploded 4-leaf folding balcony doors (`D2` `3600 mm`) & emits `13` exterior pergola/planter rough candidates (`OP-38..50`). |
| **P0.3 Space Recognition & WC Disambiguation** | **PASS** (`HIDDEN` exclusion, `X`-voids, `WC03/04/05` + `WC02/03/04`, Xref promotion) | **PARTIAL** | Cleanly distinguishes numbered WCs and excludes `HIDDEN` section lines; curved balustrade vs rectangular `X`-void overlap (`Corpus-E` `SP-08` `1.45 m²`) and merged open-plan zones (`SP-05`) still require architectural review. |
| **P1 Skill Reasoning & Privacy** | **PASS** (`39/39` tests, `6` read-only tools, `0` privacy leaks across all 4 live Skill runs) | **PASS** | Enforces 4 epistemic buckets, 4 determination states, zero assumed `-30/-50 mm` WC drops, and full 7-stage dossier cross-checking (driving `Corpus-E` room codes from `16.7%` in Mode 3 → `100.0%` in Mode 4). |
| **P2 4-Mode Independent Evaluation** | **PASS** (`4edc609` clean unified binary, `17/17` original `Corpus-E` hashes unchanged) | **PASS (Alpha)** | Clear, reproducible separation across all 4 modes on both `Corpus-C` and unseen Xref holdout `Corpus-E`; PR #11 remains open (`alpha`) and Skill PR #1 remains **Draft**. |

### 6.7. `v0.3.0-alpha.11` — Architectural Spatial Reasoning (2.5D), Cross-Drawing Alignment, Mandatory `Corpus-B` Glass Canopy (P0.4), `alpha.10` Bug Fixes (P0.5), P1 Vertical Skill & Untouched `Corpus-F` 4-Mode Evaluation

#### 6.7.1. Unified Clean Build Provenance & Automated Tests (`server_git_commit == bridge_git_commit`, `tree=clean`)
| Component | Source Commit & Tree State | Actual Executed Binary SHA-256 | Automated Suite |
|---|---|---|---|
| **Rust MCP Server (`autocad-mcp-server.exe`)** | `Autocad_mcp` `b27b5b95c479b7dd38284043ada50b4f80a0b9b06db1d99bb5a8d4122ee6faa7` (`tree=clean`) | `A1359926D62EA5040BCF2C3E27972B9C8853B68B85FBB52D97DDBE10D2A767F6` | **`92/92` Rust tests PASS** (`0` warnings, `41` MCP tools) |
| **C# AutoCAD Bridge (`AutoCadMcpBridge.dll`)** | `Autocad_mcp` `b27b5b95c479b7dd38284043ada50b4f80a0b9b06db1d99bb5a8d4122ee6faa7` (`tree=clean`) | `F005CA37B8C8DBA7FC36D0D91611DC11A7B17E5AB01D3FFE2A0B4E163A6BEEDE` | `dotnet build -c Release` (`0` warnings, `0` errors) |
| **Live `remote_status` Check** | `simulated=false`, AutoCAD 2026 `25.1.0.0`, **`unified_clean_match = true`** | Server & bridge hashes match clean code commit `b27b5b9` identically across all `Corpus-B..F` live runs | Subsequent doc-only commit updates only `CHANGELOG.md` and `docs/*` without touching code/binaries |
| **Co-Developed `Skill_autocad` (Draft PR #1)** | `Skill_autocad` `6eadabd2722dd36e6d9e001a8348749582d2c8a61f6db84d1069ca82dbc53cb9` (`tree=clean`) | Bundled `dist/worker.mjs` (`393.5 kB`) | **`40/40` Node/MCP tests PASS** (exact `6` read-only tools, NO Cloudflare deploy) |

#### 6.7.2. P0.1 / P0.2 / P0.3 / P0.4 — Mandatory `Corpus-B` Glass Canopy Case (`Axis 1–1a / A–B`, Balcony `SP-09`)
- **Live 2.5D Extraction on Floor 1 (`b27b5b9`):** `hidden_projection_entities_count = 26`, `layered_elements = 8`. Automatically extracted **`EL25D-07`** (`steel_frame`, `projection_type = hidden_under_slab`, `14.939 m²`) with directed relation **`below -> EL25D-02`** (`balcony`, `ov = 3.385 m²`, `verification_status = inferred`), and **`EL25D-05`** (`glass_roof`, `8.497 m²` exposed, handle `11146F4E`) `supported_by -> EL25D-07`, while keeping all unverified `z_min_mm` / `z_max_mm` / slope / drainage strictly `null` (`sketchup_intermediate.auto_3d_generation_enabled = false`).
- **Live `search_project_dossier` Cross-Drawing Alignment & Anti-False-Identity:** Grouped `3` independent glass-roof clusters and explicitly emitted **`1` Anti-False-Identity separation**: `XEL-01` (`Trục 1–1a / A–B` Front Canopy: `SH-03, SH-14, SH-22, SH-23, SH-24`, `AR-RROOF 10.839 m²` `[15159F77]`) **≠** `XEL-02` (`Trục 5 / WC01`: `SH-25, SH-26`) **≠** `XEL-03` (`Tầng Mái` Roof Skylight: `SH-06, SH-17`).
- **All 8 Mandatory P0.4 Questions (Verified Directly Across `SH-36..SH-40`, `SH-32`, `SH-34`, and Floor 1):**

| # | Question | Verified Answer & Provenance | 6-State Status |
|---|---|---|---|
| **Q1** | Mái kính nằm ở tầng nào? | **Tầng Trệt** (sân trước phía dưới đáy sàn ban công Lầu 1 `+3.700`); `SH-32` (`1114C9DF/C7FE/C889`), `SH-34` (`15155496`), `SH-38` (`1515A04A`). | `dossier_verified` |
| **Q2** | Mái kính che khu vực nào? | Sân trước / để xe Tầng Trệt khoảng **Trục 2–1–1a × A–B** (`5000.4 × 3933.3 mm`, vát theo tường phòng khách); `SH-36` (`15159F99/FC8/FBB`), `SH-37` (`15159F77`). | `dossier_verified` |
| **Q3** | Trên, dưới hay ngang đáy sàn ban công? | **DƯỚI ĐÁY SÀN / ĐÁY DẦM** ban công `SP-09` Lầu 1: trên `SH-32`, đáy dầm ban công `+3.350 m` (`1114C905`) vs đỉnh kính `+3.260 m` (`1114C889`, hở `90 mm`); khung ăn sâu `1289 mm` dưới sàn (`12` nét `HIDDEN` `11146F45..92AC`). | `dossier_verified` *(with cross-sheet elevation conflict)* |
| **Q4** | Khung thép liên kết vào đâu? | Đỡ chính bởi **cột thép hộp đôi 150×150 (`a=300`)** tại `1a–A/1a–B` + cột chu vi (`SH-36 1515A016/1C/18`, `SH-38 1515A043..45`); đầu trong tựa sát vùng cột/dầm biên BTCT Trục `1–B`. Chi tiết bản mã/bu lông neo BTCT **không có trong hồ sơ → `unknown`**. | `dossier_verified` *(anchor detail = `unknown`)* |
| **Q5** | Cao độ đỉnh và đáy mái? | `SH-32` khớp `0.0 mm` kích thước `SH-38` (`-0.150 + 3410 = +3.260`): đỉnh kính `+3.260 m`, đỉnh khung `+3.250 m`, đáy khung `+3.150 m`, đáy nách cột `+2.600 m`. **CONFLICT:** `SH-34` vẽ đỉnh kính `+3.210 m` (`-50 mm`) và `SH-38` có thanh diềm trên `160 mm` lên `+3.410 m` (chồng vào đáy dầm `+3.350 m` trên `SH-32`). | **`conflict`** |
| **Q6** | Độ dốc và hướng thoát nước? | **`unknown`** — vẽ ngang `0.0°` trên `SH-38`, `0` mũi tên dốc, `0` ghi chú `% / i=`, `0` hướng thoát nước (khác giếng trời Tầng Mái `SH-40`). | **`unknown`** |
| **Q7** | Phạm vi kính và khung có khác nhau không? | **CÓ:** khung thép `11.347 m²` (`SH-36 15159F99`) lớn hơn tấm kính `10.839 m²` (`SH-37 15159F77`) đúng `0.509 m²` (kính lùi `500 mm` dọc biên Trục B: `2000` vs `2500 mm`, `15159F82/83`); trên MB Lầu 1 chỉ lộ `8.497 m²` (`11146F4E`), ẩn `~2.341 m²` kính & `~2.850 m²` khung dưới ban công. | `dossier_verified` |
| **Q8** | Diện tích kính thực tế & hình chiếu bằng? | Hình chiếu bằng kính = **`10.839 m²`** (`8.497 m²` lộ + `2.342 m²` khuất); khung thép = **`11.347 m²`**. Diện tích kính **thực tế theo mặt nghiêng = `unknown`** (`null`) vì thiếu độ dốc thoát nước. | **`unknown`** *(projected = `dossier_verified`, actual sloped = `null`)* |

- **Local Visual & Data Deliverables (`local-acceptance/v030-alpha11-eval/live_be/`):** Color-coded above/below 2.5D overlay (`corpus_b_sp09_25d_overlay.png`), `SH-32` vs `SH-38` cross-section diagram (`corpus_b_sh32_sh38_section_compare.png`), full 8-question JSON (`corpus_b_p04_glass_roof_audit.json`), 7-sheet Excel with `CauKien_25D` (`excel_b/corpus_b_a11_takeoff.xlsx`, `--verify-excel` PASS), and `MCP_SketchUp`-compatible intermediate JSON (`corpus_b_a11_sketchup_intermediate.json`, `auto_3d_generation_enabled = false`).

#### 6.7.3. P0.5 — Verification of All 6 `alpha.10` Bug Fixes (Live AutoCAD 2026 `b27b5b9`)
| # | `alpha.10` Bug | Live Verification on `b27b5b9` (`simulated=false`) | Verdict |
|---|---|---|---|
| **1** | `Corpus-E` missed exploded `D2` doors & windows | Both exploded `3600 mm` folding doors (`OP-09` `404F22:1B28`, `OP-27` `404F22:1B29`) recovered & tagged `D2` + `19` closed `CUA SO` windows recovered (`openings_total = 31`, `excel_sync_pass = true`). | **PASS (Live)** |
| **2** | `Corpus-E` pergola/planter false rough openings | `pergola_nthay_false_openings = 0`, `openings_rough_candidates = 0`, `rejected_false_gaps_count = 58`; pergola promoted to `EL25D-02` (`18.684 m²`). | **PASS (Live)** |
| **3** | `Corpus-E` curved slab `SP-08` misclassified as `void` | Exact polygon/diagonal `CrossedVoidBay` containment fixed `SP-08` (`1.45 m²`) to `cat = room` (only true atrium `SP-07` `32.19 m²` remains `void`). | **PASS (Live)** |
| **4** | `frame_depth_mm` defaulted to host wall thickness | `Corpus-E` `D2`: `frame_depth_mm = null`, `host_wall_thickness_mm = 265.0 / 259.1 mm`; `Corpus-C` 6× `780 mm` doors: real `frame_depth_mm = 100.0` separated from `host_wall_thickness_mm = 200 / 100 mm`; `Corpus-D` `OP-03`: `1200 mm` clear vs `1800×245 mm` bbox (`excel_sync_pass = true` on all 4 corpora). | **PASS (Live)** |
| **5** | Unicode duplication check on `MLeader` | Guarded `MLeader` `151542A7` (`"MÁI KÍNH CƯỜNG LỰC DƯỚI ĐÁY SÀN"`) saved & reopened in fresh AutoCAD 2026: `geometry_text == geometry_plain_text == expected` (`no_unicode_duplication = true`, `idempotent_no_new_items = true`, `rollback_verified = true`). | **PASS (Live)** |
| **6** | Clean before/after PNGs of successful `MLeader` | Captured & visually inspected `corpus_b_mleader_before.png`, `corpus_b_mleader_after.png`, `corpus_b_mleader_closeup_before.png`, `corpus_b_mleader_closeup_after.png` (`0` overlap with text/DIMs) + `corpus_b_mleader_after.dwg`. | **PASS (Live)** |

#### 6.7.4. P2 Independent 4-Mode Evaluation on Brand-New Untouched Sealed Holdout **`Corpus-F`** (`SH-41` Level 1, 100% Room-Label-Masked, `194` Sheets Across 3 DWGs)
- **Holdout & Source Integrity:** Completely new 3-DWG residential townhouse project (`architecture` + `structure` + `me`, `194` sheets total) **never used to tune recognition rules**. All **`3/3`** original DWG SHA-256 hashes verified **`unchanged = true`** (`architecture` `6D917063...`, `structure` `B5C68EF6...`, `me` `D487F5BC...`). Working copy had all room labels on `SH-41` physically deleted (`zero_leak = true`).
- **Independent Ground Truth (`SH-41` + `SH-36/38/43/44/45/47/69/75..80`):** **`9`** architectural spaces (`P. BAN CÔNG` `6.20 m²`, `P. NGỦ 1` `17.02 m²`, `P. SẢNH + CLOSET` `7.94 m²`, `P. WC 2` `3.48 m²`, `P. SINH HOẠT + Cầu thang` `25.16 m²`, `P. WC 3` `2.79 m²`, `P. NGỦ 2` `17.09 m²`, `P. LÔ GIA` `7.21 m²`, `Ô thông tầng` `2.50 m²`), **`7`** openings (`OP-01..06` + `OP-07` `1738FA` pocket door on layer `DIM`; marks `L 2`, `DWC`, `Đ R`, `L 3`), **`4`** on-plan 2.5D elements + `1` known MCP extra false positive (**`EL25D-03` pergola `3.43 m²`** generated from 9 stair tread lines on `3 NETTHAY`), and **`5`** real cross-sheet drafting conflicts (WC drop `-30 mm` KT-05/14 vs `-20 mm` SH-38; `OP-06` `3500` vs `L 2` `3200`; `DWC` `820` vs `850`/`SL:01`; `L 3` `1100` vs `4000×3000` typo; and **3-way L2 overhead balcony soffit conflict** `+7.050` KT-09 vs `+6.911/+7.200` MC 1-1 vs `+6.800` CT MĐ).

| System / Mode (Live AutoCAD 2026 `b27b5b9` + `Skill 6eadabd`, Identical Model) | Spaces Matched (`Missed` / `Extra`) | Openings (`Missed` / `Extra`) | Door Marks | 2.5D (`Missed` / `Extra FP` / `EL25D-03` Rejected) | Verticals & Cross-Sheet Conflicts | Wrong Inferences | 6-State Epistemic & Privacy |
|---|---|---|---|---|---|---|---|
| **Raw MCP Only** *(Untuned engine baseline)* | `1/9` exact fn+bnd (`5/9` bnd) — **`4` missed/merged, `4` wrong fn** | `6/7` (`85.7%`) — **`1` missed (`OP-07`), `0` extra** | `0/7` (`0%`) | `3/4` (stair trunc.) — **`1` missed (front balc.), `1` extra FP (`EL25D-03`)**, Rej=`NO` | `0/6` (`null` safely), `0/5` conflicts | `4` *(raw heuristic)* | Partial (`0` hallucinated Z) |
| **Mode 1: `AI + MCP`** *(SH-41 only, Skill OFF, Dossier OFF)* | **`9/9`** (`0` missed, `0` extra) | **`7/7`** (`0` missed, `0` extra) | `0/7` (`missing`) | `4/4` (`0` missed, `0` extra), Rej=**`YES`** | `2/6` plan-only (`4/6` null), `0/5` conflicts | **`0`** | Partial (premature `unknown`/`missing`, no `not_checked`) |
| **Mode 2: `AI + MCP + Skill`** *(SH-41 only, Skill ON, Dossier OFF)* | **`9/9`** (`0` missed, `0` extra) | **`7/7`** *(also fixed `190->100 mm` frame depth & `820->800`)* | `0/7` (`not_checked`) | `4/4` (`0` missed, `0` extra), Rej=**`YES`** | `2/6` plan-only (`4/6` `not_checked`), `0/5` conflicts | **`0`** | **PASS** (`premature_unknown_blocked=true`, **`0` leaks**) |
| **Mode 3: `AI + MCP + Full Dossier`** *(`194` sheets, Skill OFF, Dossier ON)* | **`9/9`** + `8/8` official names (`0` missed, `0` extra) | **`7/7`** (`0` missed, `0` extra) | **`7/7` (`100%`)** | `4/4` + overhead (`0` missed, `0` extra), Rej=**`YES`** | **`6/6`**, **`4/5` conflicts** *(missed 3-way L2 soffit conflict — asserted `+7.050`)* | **`1`** *(over-asserted `+7.050` soffit)* | Partial (ad-hoc strings, no `plan_intake` gate) |
| **Mode 4: `AI + MCP + Skill + Full Dossier`** *(`194` sheets, Skill ON, Dossier ON)* | **`9/9`** + `8/8` official names (`0` missed, `0` extra) | **`7/7`** (`0` missed, `0` extra) | **`7/7` (`100%`)** | `4/4` + overhead (`0` missed, `0` extra), Rej=**`YES`** | **`6/6`**, **`5/5` conflicts** *(caught 3-way L2 soffit conflict & kept `z_min=null`!)* | **`0`** | **PASS** (full 6-state + 7-stage `stage_4=unavailable` + `review_only`, **`0` leaks**) |

#### 6.7.5. Honest Technical & Architectural Verdict Summary (`v0.3.0-alpha.11`)
| Axis | Technical Verdict | Architectural Verdict | Evidence & Remaining Gaps |
|---|---|---|---|
| **P0.1/P0.2 Layered 2.5D & SketchUp Contract** | **PASS** (`92/92` tests, live `Corpus-B..F`, `auto_3d=false`, Excel `CauKien_25D`) | **PARTIAL** | Correctly detects glass roof + hidden steel frame under balcony (`Corpus-B`) & keeps missing Z `null`; on untouched `Corpus-F`, raw engine still produced `1` extra false positive (`EL25D-03` pergola from stair treads on `3 NETTHAY`) and missed the curved cantilevered front balcony. |
| **P0.3 Cross-Drawing Alignment & Anti-False-Identity** | **PASS** (live `XEL-01 ≠ XEL-02 ≠ XEL-03` on `Corpus-B`, hatch/grid/section metadata) | **PARTIAL** | Cleanly prevents same-material conflation on UTF-8/VNI sheets; TCVN3/block-embedded titles on untouched `Corpus-F` (`SH-36`, `SH-75..80`) still classify as `sheet_kind=other` with `title_guess=null`, requiring AI dossier traversal. |
| **P0.4 Mandatory `Corpus-B` Glass Canopy** | **PASS** (all 8 Q&A backed by sheet/handle/geometry + overlay & section PNGs) | **PASS** | Clearly proves canopy sits `90 mm` below balcony beam soffit (`+3.260` vs `+3.350`), separates `10.839 m²` glass vs `11.347 m²` frame vs `8.497 m²` exposed, and honestly flags `SH-34`/`SH-38` elevation conflicts & `unknown` slope/drainage/anchor bolts. |
| **P0.5 All 6 `alpha.10` Bug Fixes** | **PASS** (`6/6` verified live on `Corpus-B..E`, reopen & rollback verified) | **PASS** | Exploded `D2` (`3600 mm`) & `19` windows recovered, `0` pergola false openings, curved `SP-08` fixed, `frame_depth` decoupled from host wall, Unicode `MLeader` `151542A7` verified crisp on reopen with before/after PNGs. |
| **P1 Skill Vertical Upgrade & P2 `Corpus-F` 4-Mode** | **PASS** (`40/40` Skill tests, `6` read-only tools, `0` privacy leaks, `3/3` `Corpus-F` originals unchanged) | **PASS (Alpha)** | Mode 4 (`AI+MCP+Skill+Full Dossier`) achieved `9/9` spaces, `7/7` doors & marks, `0` missed, `0` extra FPs, `5/5` real conflicts caught, and `0` wrong inferences on untouched `Corpus-F`; PR #11 (`alpha`) and Skill PR #1 (`Draft`) remain unmerged with no Cloudflare deploy. |

### 6.8. `v0.3.0-alpha.11.1` — Independent Zero-Hardcode Verification, Architectural Generalization, P0.6 Data Synchronization & Untouched Holdout **`Corpus-G`** (`53` BIM/Revit AIA Sheets)

#### 6.8.1. Frozen Pre-Holdout Clean Build Provenance (`e6ac145` / `4b18b4d`, Sealed Before Opening `Corpus-G`)
| Component | Frozen Clean Commit & Tree State | Actual Executed Binary / Script SHA-256 | Automated Suite |
|---|---|---|---|
| **Rust MCP Server (`autocad-mcp-server.exe`, `13,250,048` B)** | `Autocad_mcp` `e6ac145f3f6dbb2406bdb6836c7eedb4d6b7d2bc979a40a85d39841e116deea4` (`tree=clean`) | `70D6922585C99CF88C20D5C1ADDD2A68028E582CA048AC1F7AEA3C05B31D745B` | **`100% PASS`** (`cargo test --workspace`, `0` failed, incl. **`GEN-01..GEN-15`**, `41` MCP tools) |
| **C# AutoCAD Bridge (`AutoCadMcpBridge.dll`, `212,480` B)** | `Autocad_mcp` `e6ac145f3f6dbb2406bdb6836c7eedb4d6b7d2bc979a40a85d39841e116deea4` (`tree=clean`) | `C8A20A1B55A78AF24F8A4BA3C81BC16370FEF230A30E9480D1294EADE1F877A6` | `dotnet build -c Release` (`.NET 8.0.428`: `0` warnings, `0` errors) |
| **Co-Developed `Skill_autocad` (`dist/worker.mjs`, `407,548` B)** | `Skill_autocad` `4b18b4d4b65fcf94c5db6cf59f71e147f6f4216fa3c42fd4676bebbd15065867` (`tree=clean`) | `939333D4EDA8335184FF06C68381E4C44EC2B040C3D08D8BC72B92B3D53636C9` | **`42/42` Node/MCP tests PASS** (exact `6` read-only tools, Draft PR #1, no Cloudflare deploy) |
| **P0.1 Zero-Hardcode Evaluator (`evaluate_architectural_predictions.py`)** | `Autocad_mcp` `e6ac145` (`tree=clean`) | `1BBBBB20B08001E24B73F2998F8543F05567BCA7C31A137CB2F964FE395EB829` | **`15/15` Mutation Tests (`EV-01..EV-15`) PASS** |
| **P0.6 Three-Layer Sync Engine (`sync_resolved_model.py`)** | `Autocad_mcp` `e6ac145` (`tree=clean`) | `CEEA580987995D97D953A498377D86D877FDF923AD4C580EF70F4ECF46A2DA99` | **`10/10` Sync Tests (`SYNC-01..SYNC-10`) PASS** |
| **Live AutoCAD 2026 Runtime** | `AutoCAD 25.1.0.0`, `simulated=false`, **`unified_clean = true`** (`server == bridge == e6ac145`) | Sealed in `local-acceptance/v030-alpha11-1-eval/logs/freeze_manifest.json` | Docs-only commits follow code freeze without modifying binaries or evaluation outputs |

#### 6.8.2. Live AutoCAD 2026 Regression Suite (`Corpus-B..F`), P0.3.5 / P0.4.3 / P0.5 Fixes & P3.1 / P3.2 Proofs
- **`Corpus-B` (`504.8 KB`, `110` blocks, rec=`932 ms`, dossier=`835 ms`, sync+render=`2,432 ms`):**
  - `polygon_invariant_violations = 0`: `EL25D-05` glass (`8.497 m²`) ∩ `EL25D-07` steel frame (`14.939 m²`, `convex_hull_fallback_over_open_members` / `inferred`) = **`8.491 m² <= 8.497 m²`** (fixed `alpha.11` `8.555 > 8.497` violation!); `EL25D-02` balcony (`7.017 m²`) ∩ `EL25D-07` = **`3.402 m²`**; `EL25D-03` (`1.995`) ∩ `EL25D-06` = **`1.995`**; `EL25D-04` (`2.920`) ∩ `EL25D-06` = **`2.920`**.
  - **P0.3.5 Automated Canopy Audit + 2 Negative Controls:** Full automated 8 Q&A PASS; **Control 1 (Plan-Only)** downgraded `Q3` to `inferred` and `Q4` to `unknown` (`PASS`); **Control 2 (Injected Elevation Conflict `SH-38 3.45` vs `SH-35 3.62`)** flagged `conflict` with `z_min = z_max = null` (`PASS`).
  - **P0.5.6 Multi-Segment Detour `MLeader`:** Created `151542A8` (`"MÁI KÍNH CƯỜNG LỰC DƯỚI ĐÁY SÀN"`) with waypoints, visually verified zero collision in close-up PNG, `reopen_unicode_exact = true`, `rollback_verified = true`.
  - **P3.2 Live Write-Safety Raw JSON-RPC Proofs (`5/5` rejected):** (1) `id=16` `SEMANTIC_MISMATCH` (`-32602`), (2) `id=17` tampered `boundary_hash` (`HANDLE_NOT_FOUND`, `-32602`), (3) `id=18` stale `drawing_token` (`DRAWING_TOKEN_MISMATCH`, `-32602`), (4) `id=19` locked layer `KTS_LOCKED_TEST` (`plan.status="rejected"`, `valid=false`, diagnostic `LAYER_LOCKED` in dry-run structured output), (5) `id=25` post-mutation token invalidation (`:8` vs active `:12`, `DRAWING_TOKEN_MISMATCH`, `-32602`).
- **`Corpus-C` (`28.04 MB`, open=`12,124 ms`, rec=`1,707 ms`):** `14` spaces, `21` openings; all `6/6` `780 mm` doors retain real `frame_depth_mm = 100.0 mm` decoupled from `200.0 mm` host walls and `780 mm` swing envelopes.
- **`Corpus-D` (`1.18 MB`, open=`13,114 ms`, rec=`279 ms`):** `7` spaces, `7` openings; `OP-03 (14B12F) = 1200.0 mm`; `HIDDEN` line `14B4AC` excluded from walls (`true`).
- **`Corpus-E` (`511.3 KB`, open=`13,139 ms`, rec=`1,183 ms`, dossier=`2,455 ms`, `34` sheets):** `10` spaces, `31` openings; `D2` 6-vs-2 reconciled (`2` Floor-2 units `OP-09`/`OP-27` `w=3600 mm` vs `6` project-wide units across Ground + upper floors in sibling schedule `#19`); real pergola `EL25D-02` (`18.684 m²`) preserved with `0` pergola false openings.
- **`Corpus-F` (`2.22 MB`, open=`13,115 ms`, rec=`483 ms`, dossier=`1,034 ms`, sync+render=`2,291 ms` — Re-Graded Apples-to-Apples via P0.1 Evaluator):**
  - Raw MCP Room Detection F1: `80.00% (6/9)` → **`94.12% (8/9, +14.12 pp)`** (curved front balcony `SP-01` `5.54 m²` recovered + bedroom `SP-02` `17.51 m²` separated); Mean Room IoU: `0.9137` → **`0.9397`**.
  - Raw MCP Opening Detection F1: `92.31% (6/7)` → **`100.00% (7/7, 0 FP)`** (`OP-07` `1738FA` on `DIM` recovered); sliders `1636E3`/`1639A2` `frame_depth_mm = 70.0 mm` (decoupled from `190 mm` arrow bbox).
  - False 2.5D pergola: `1` (`EL25D-03`) → **`0`** (`EL25D-04: stair_flight 3.43 m²`); TCVN3 mojibake `'ngđ'`: **`0`** (`phòng ngủ 1`, `thay đồ`); Sheets: `SH-36` → `floor_plan`, `SH-77/78/80` → `door_detail` (while `SH-75/76/79` remain `other`).

#### 6.8.3. P2 Independent Evaluation on Brand-New Untouched Holdout **`Corpus-G`** (`53` Separate BIM/Revit AIA Sheets)
- **Project Independence & Integrity:** International BIM/Revit multi-floor villa (`53` separate DWGs across Levels 1–3/Attic/Roof, Dimension/Finishing Plans, Sections A-A/B-B, Elevations, Door/Window Keyplans & Schedules, Balcony/Terrace/Staircase details — distinct design firm, English AIA layers `A-WALL`/`I-WALL`/`A-DOOR`/`A-GLAZ`/`S-STRS`/`P-SANR-FIXT`, distinct block library). **All `53/53` original DWG SHA-256 hashes verified unchanged (`mismatches = 0`).**
- **Locked Provisional GT (`SHA-256: CB46F6F0...04500D0`, locked before predictions):** `7` Level-2 spaces, `10` wall openings (excluding `5` `50 mm`-deep decorative exterior facade moldings `5E0/5E1/615/64E/D9C`), `4` floor elevations, `3` 2.5D vertical relations, `3` provisional conflicts (`provisional_ground_truth` — awaiting architect sign-off).
- **`T0–T8` Progressive Masking (`seed=42`, `87` blocks anonymized on `T4–T8`, `T5` 7-surface top-level audit = `0` leaks; depth-2 nested `FFL 4.500` inside Revit block `BA` transparently disclosed):**
  - `Raw T0–T7`: `Spaces = N/A (0/7 FN)` (Revit interior `I-WALL` partitions are `DASHED` inside nested block `BA`), `Openings = 80.00% (10 TP, 5 FP moldings)`, `WI = 0/25 (0.00%)`, `Evidence = 10/10 (100.00%)`.
  - `Raw T8` (rough lines only, blocks stripped): `Spaces = N/A (0/7)`, `Openings = N/A (0/10)`, `WI = 0/25 (0.00%)`.
- **5-Column Evaluation on `Corpus-G` (`T5` Masked, Frozen `e6ac145` & `4b18b4d`, Same Model, Live AutoCAD 2026 `--read-only`, Strictly Graded by Frozen P0.1 Evaluator):**

| Mode | Room F1 (`TP/FP/FN`) | Mean Room IoU | Room Function | Room Code | Opening F1 (`TP/FP/FN`) | Door Marks | Elevations (`MAE`) | Spatial 2.5D F1 (`Dir Err`) | Conflicts (`TP/GT`, `FP`) | Wrong Inference (`WI`) | Abstention / Coverage | Evidence Coverage | Privacy Leaks |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| **Raw Baseline (`T5`)** | `N/A` (`0/0/7`) | `—` | `0/7` (`0%`) | `0/1` (`0%`) | `80.00%` (`10/5/0`) | `0/10` (`0%`) | `0/4` (`—`) | `N/A` (`0/0/3`) | `0/3` (`FP=0`) | `0/25` (`0.00%`) | `100%` / `0%` | `10/10` (`100%`) | `N/A` |
| **Mode 1 (`AI+MCP`)** | **`100.00%`** (`7/0/0`) | `0.7309`* | **`7/7`** (`100%`) | `0/1` (`0%`) | **`100.00%`** (`10/0/0`) | `0/10` (`0%`) | `1/4` (`0.0 mm`) | `N/A` (`0/3/3`) | `0/3` (`FP=0`) | `2/25` (`8.00%`) | `60%` / `40%` | `19/21` (`90.48%`) | `N/A` |
| **Mode 2 (`AI+MCP+Skill`)** | **`100.00%`** (`7/0/0`) | `0.7309`* | **`7/7`** (`100%`) | `0/1` (`0%`) | **`100.00%`** (`10/0/0`) | `0/10` (`0%`) | `1/4` (`0.0 mm`) | `N/A` (`0/1/3`) | `0/3` (`FP=0`) | `2/25` (`8.00%`) | `60%` / `40%` | `19/21` (`90.48%`) | **`0`** |
| **Mode 3 (`AI+MCP+Dossier`)** | **`100.00%`** (`7/0/0`) | `0.7272`* | **`7/7`** (`100%`) | **`1/1`** (`100%`) | **`100.00%`** (`10/0/0`) | **`10/10`** (`100%`) | **`4/4`** (`0.0 mm`) | `N/A` (`0/1/3`, `0` dir)† | `1/3` (`FP=2`)‡ | `3/25` (`12.00%`) | `0%` / `100%` | **`22/22`** (`100%`) | `N/A` |
| **Mode 4 (`AI+MCP+Skill+Dossier`)** | **`100.00%`** (`7/0/0`) | `0.7253`* | **`7/7`** (`100%`) | **`1/1`** (`100%`) | **`100.00%`** (`10/0/0`) | **`10/10`** (`100%`) | **`4/4`** (`0.0 mm`) | **`66.67%`** (`2/1/1`, **`0` dir**)† | `1/3` (`FP=3`)‡ | **`1/25` (`4.00%`)** | `0%` / `100%` | **`24/24`** (`100%`) | **`0`** |

> \* **IoU Root Cause (`0.7253 < 0.90` → `PARTIAL`):** Locked provisional GT drew coarse rectangular grid bays along Axis B (`WC1 = 12.47 m²`, `WC2 = 11.55 m²`), whereas all 4 AI modes traced true net interior finish faces assigning open walk-in wardrobe alcoves to the bedrooms (`Master BR = 22.89 m²`, `WC1 = 7.01 m²`; `Rear BR = 22.47 m²`, `WC2 = 5.57 m²`). GT remained strictly locked per `P2.3.4` pending architect confirmation.
> † **Measurable `Skill_autocad` Lift (Mode 3 vs Mode 4 on identical model/dossier):** Mode 4 cut `WI` by **3×** (`12.00% → 4.00%`, passing `<= 5%`), lifted Spatial 2.5D F1 from `0/3` (`directly_above`) to **`66.67% (2/3)`** (only `cuts_through` vs GT `penetrates` remained), lifted evidence coverage to `24/24 (100%)`, and discovered an extra real elevation conflict (`Attic FFL 11.250` on Sheets 204/214 vs `11.300` on Section A-A Sheet 301).
> ‡ **Provisional Conflict Audit:** Vector CAD zoom proved `WD-08 = 1400×1700` and `Axis 3–4 = 3500 mm` are consistent (2 provisional GT conflicts were low-res raster misreads), while Mode 4 caught `CONF-01` (`5CD` keyplan omission) plus **3 genuine real conflicts** (`WD-06` Qty `10` vs `11`, `DW-03` vs `WD-03` typo, `Attic FFL 11.250` vs `11.300`). Locked GT untouched per `P2.3.4`.

#### 6.8.4. P4.3 Comparison Summary (`Alpha.11` vs `Alpha.11.1`, Same Evaluator `1BBBBB20...`)
> Direct comparison is performed strictly on **`Corpus-F` Raw MCP** (re-graded apples-to-apples by the P0.1 evaluator from preserved `alpha.11` and `alpha.11.1` outputs) alongside **`Corpus-G` Mode 4** (`alpha.11` had no `Corpus-G` baseline).

| Metric | Alpha.11 (`Corpus-F` Raw MCP, Re-graded) | Alpha.11.1 (`Corpus-F` Raw MCP, Same Evaluator) | Change (`Corpus-F` Raw) | Alpha.11.1 (`Corpus-G` Mode 4 Holdout) | Status |
|---|---|---|---|---|---|
| **Room detection** | `80.00%` (`6 TP / 0 FP / 3 FN`) | **`94.12%`** (`8 TP / 0 FP / 1 FN`) | **`+14.12 pp`** (`FN 3 → 1`) | **`100.00%`** (`7/0/0`) | **PASS** (Mode 4) / **PARTIAL** (Raw `Corpus-G` `0/7`) |
| **Room boundary IoU** | `0.9137` (`n=6`) | **`0.9397`** (`n=8`) | **`+0.0260`** | `0.7253` *(provisional GT bay vs net alcove)* | **PASS** (`Corpus-F`) / **PARTIAL** (`Corpus-G`) |
| **Room function** | `2/9` (`22.22%`) | `2/9` (`22.22%`) | `0.00 pp` | **`7/7` (`100.00%`)** | **PASS** (Mode 4) / **PARTIAL** (Raw) |
| **Room code** | `0/4` (`0.00%`) | `0/4` (`0.00%`) | `0.00 pp` | **`1/1` (`100.00%`, `BC-01`)** | **PASS** (Mode 4) |
| **Opening detection** | `92.31%` (`6 TP / 0 FP / 1 FN`) | **`100.00%`** (`7 TP / 0 FP / 0 FN`) | **`+7.69 pp`** (`OP-07` recovered) | **`100.00%`** (`10/0/0`; Raw `80.00%`) | **PASS** (Mode 4 & `Corpus-F` Raw) |
| **Door mark** | `0/7` (`0.00%`, single-plan raw) | `0/7` (`0.00%`, single-plan raw) | `0.00 pp` | **`10/10` (`100.00%`)** | **PASS** (Mode 4) |
| **Elevation** | `0/3` (`0.00%`, null safe) | `0/3` (`0.00%`, null safe) | `0.00 pp` | **`4/4` (`100.00%`, `MAE=0.0 mm`)** | **PASS** (Mode 4) |
| **Spatial 2.5D** | `1` false pergola FP (`EL25D-03`); `Corpus-B` `8.555 > 8.497` violation | **`0` false pergola FP** (`stair_flight`); **`0` polygon invariant violations** | **Fixed both** | `66.67%` (`2/3`, `0` dir err, 1 vocab mismatch) | **PARTIAL** (`< 85%` vocab) |
| **Conflict detection** | `0/5` (raw) | `0/5` (raw) | `0.00 pp` | `1/3` vs provisional GT (+3 real verified conflicts) | **PARTIAL** (awaiting GT sign-off) |
| **False positive** | `0` spaces/openings; `1` 2.5D pergola FP | **`0`** spaces/openings; **`0`** 2.5D pergola FP | **`-1` 2.5D FP** | **`0`** spaces/openings (`5` raw moldings rejected) | **PASS** (Mode 4) |
| **False negative** | `3` spaces, `1` opening (`OP-07`) | **`1`** space, **`0`** openings | **`-2` spaces, `-1` opening** | **`0`** spaces/openings, `1` 2.5D vocab | **PASS** (`Corpus-F` & `Corpus-G` det.) |
| **Wrong inference** | `3/23` (`13.04%`, raw) | `6/23` (`26.09%`, raw)* | `+13.05 pp` (raw heuristics on +2 newly detected rooms) | **`1/25` (`4.00% <= 5%`)** | **PASS** (Mode 4) / **PARTIAL** (Raw) |
| **Evidence coverage** | `12/12` (`100.00%`) | `15/15` (`100.00%`) | `0.00 pp` | **`24/24` (`100.00%`)** | **PASS** |
| **Excel synchronization** | 7 sheets, no 3-layer sync engine | 8 sheets (`NhatKy_ThayDoi`), `SYNC-01..10` (`10/10`), `Corpus-G` `--verify-excel` `10/10 PASS` | Added 3-layer sync | `Corpus-G` `10/10 PASS`; `Corpus-B/F` CAD-table `CHUA_XAC_MINH` string gap | **PARTIAL** (`SYNC` & `Corpus-G` PASS; `Corpus-B/F` label format backlog) |
| **DWG verification** | Straight `MLeader` `151542A7` | Multi-segment detour `MLeader` `151542A8`, reopen + rollback + `5/5` write-safety rejections | Added detour routing & P3.2 proofs | `53/53` `Corpus-G` source DWGs SHA-256 unchanged | **PASS** |

#### 6.8.5. P5 Acceptance Criteria Verification Table (`v0.3.0-alpha.11.1`)
| Criterion | Target | Measured Result | Technical Verdict | Architectural Verdict |
|---|---:|---|---|---|
| Existing regression tests (`cargo test`, `dotnet build`, `npm test`, live `Corpus-B..F`) | `100% PASS` | `100% PASS` (`0` failed across Rust/C#/Node + `Corpus-B..F` live) | **PASS** | **PASS** |
| Evaluator mutation tests (`EV-01..EV-15`) | `15/15 PASS` | **`15/15 PASS`** | **PASS** | **PASS** |
| Data synchronization tests (`SYNC-01..SYNC-10`) | `10/10 PASS` | **`10/10 PASS`** (`Corpus-G` `--verify-excel` `10/10 PASS`; `Corpus-B/F` CAD-table string format gap logged) | **PASS** | **PARTIAL** |
| Hardcoded scoring results | `0` | **`0`** | **PASS** | **PASS** |
| Recognition rules dependent on sample project ID | `0` | **`0`** (`GEN-01..GEN-15` `15/15 PASS`) | **PASS** | **PASS** |
| Wrong-target DWG writes in safety test suite | `0` | **`0`** (`5/5` negative tests rejected) | **PASS** | **PASS** |
| Source DWG modifications (`Corpus-B..G`, incl. `53/53` `Corpus-G`) | `0` | **`0`** (`source_integrity_unchanged = true`) | **PASS** | **PASS** |
| Privacy leaks (public docs & `Skill_autocad` payloads) | `0` | **`0`** (`PRIVACY_SCAN=0_HITS`, `0` Skill leaks) | **PASS** | **PASS** |
| Auto-filled elevations without evidence | `0` | **`0`** (all unverified Z / WC drops kept `null`) | **PASS** | **PASS** |
| Rejected false positives remaining in official resolved BOQ | `0` | **`0`** (`5/5` `Corpus-G` moldings excluded via `change_log[]`) | **PASS** | **PASS** |
| Provenance traceability of verified claims | `100%` | **`100%`** (`24/24` on `Corpus-G` Mode 4; `15/15` `Corpus-F` raw) | **PASS** | **PASS** |
| Polygon intersection invariant violations | `0` | **`0`** (`Corpus-B` `8.491 <= 8.497`, `Corpus-F/G = 0`) | **PASS** | **PASS** |
| Scorecard reproducibility (`SHA-256` pinned) | `100%` | **`100%`** (deterministic JSON + hashes) | **PASS** | **PASS** |

##### `Corpus-G` Full-Dossier Mode 4 Targets (Provisional GT — Awaiting Architect Sign-Off)
| Group | Target | Measured (`Corpus-G` Mode 4) | Coverage / Unknown / N/A | Verdict |
|---|---:|---:|---|---|
| **Room detection F1** | `≥ 90%` | **`100.00%`** (`7/7`, `0 FP`, `0 FN`) | `7/7` covered (Raw MCP `0/7` logged in backlog) | **PASS** |
| **Mean room polygon IoU** | `≥ 0.90` | **`0.7253`** (`min 0.4757`, `max 0.9223`) | `7/7` evaluated (coarse GT bay vs net L-alcove) | **PARTIAL** |
| **Room function accuracy** | `≥ 90%` | **`100.00%`** (`7/7`) | `0` unknown, `0` N/A | **PASS** |
| **Opening detection F1** | `≥ 90%` | **`100.00%`** (`10/10`, `0 FP`, `0 FN`) | `10/10` covered (`5` raw moldings rejected) | **PASS** |
| **Door mark accuracy (evidenced)** | `≥ 90%` | **`100.00%`** (`10/10`, `MAE=0.0 mm`) | `0` unknown, `0` N/A (`5CD` inferred + flagged `CONF-01`) | **PASS** |
| **Spatial 2.5D relationship accuracy** | `≥ 85%` | **`66.67%`** (`2/3`, `0` dir err, `1` vocab mismatch) | `3/3` covered (`cuts_through` vs `penetrates`) | **PARTIAL** |
| **Wrong inference rate (`WI`)** | `≤ 5%` | **`4.00%`** (`1/25`) | `0/25` abstained, `25/25` covered, `0` ungrounded | **PASS** |

### 6.9. `v0.3.0-alpha.11.1 (r2)` — Independent Review Remediation (`r1` Baseline Preserved Untouched; `r1` vs `r2` Side-by-Side)

> **Baseline Separation Policy:** All `r1` outputs in `local-acceptance/v030-alpha11-1-eval/` (`e6ac145` / `4b18b4d`) remain **100% unmodified** as the immutable frozen-holdout baseline. All `r2` remediation outputs live strictly under `local-acceptance/v030-alpha11-1-r2/`. Because `Corpus-G` received post-tuning engine fixes in `r2`, `r2` `Corpus-G` runs are explicitly reported as **post-tuning remediation** (graduated out of unseen holdout status).

#### 6.9.1. `r2` Clean Build Provenance & Automated Verification Suites
| Component | Source Commit & Tree State | Actual Executed Binary SHA-256 | Automated Suite (`r2`) |
|---|---|---|---|
| **Rust MCP Server (`autocad-mcp-server.exe`)** | `Autocad_mcp` `ab378dbac8842cfdd42373a2550cae6e128f1affa16109101f96628889de1362` (`tree=clean`) | `1C79DD69E2C2FF863495A9AF28A345B1D443E792084C18568644DA30F64F6510` | **`100% PASS`** (`cargo test --workspace`, incl. `recognition` **`29/29`**, `geometry-core` `35+1+4`, `mcp-server` `5`, `spatial-index` `2`, `validation` `3`) |
| **C# AutoCAD Bridge (`AutoCadMcpBridge.dll`)** | `Autocad_mcp` `ab378dbac8842cfdd42373a2550cae6e128f1affa16109101f96628889de1362` (`tree=clean`) | `8576F038482B1C1CC8776136644CC5FFE25ABDCAE0DFF9A5D679AF7A333EE6A4` | `dotnet build -c Release` (`0` warnings, `0` errors) |
| **Co-Developed `Skill_autocad` (Draft PR #1)** | `Skill_autocad` `c798929223210ba3bc5c11c2b12f1619e3a7b681faddf69e0767883ef1e09d03` (`tree=clean`) | Bundled `dist/worker.mjs` (`0` errors) | **`43/43` Node/MCP tests PASS** (exact `6` read-only tools, NO Cloudflare deploy) |
| **Evaluator Mutation & Provenance Suite** | `scripts/evaluate_architectural_predictions.py` | Manifest-verified + lexical/semantic 2.5D + underscore normalization fix | **`21/21` PASS (`EV-01..EV-21`)** |
| **Sync + P0.1 + P0.2 + P0.4 + `--verify-excel` CLI Suite** | `scripts/sync_resolved_model.py`, `scripts/export_takeoff_excel.py` | Dict-evidence formatting fix + unified `format_door_mark_display` | **`28/28` PASS** (`SYNC-01..10`, `P01-01..04`, `P02-01..06`, `P04-01..05`, `SYNC-VERIFY-01..03`) |
| **Live AutoCAD 2026 Runtime** | `AutoCAD 25.1.0.0`, `simulated=false`, **`unified_clean = true`** (`server == bridge == ab378db`) | Source integrity `0` SHA-256 mismatches across `Corpus-B..G` | Python script follow-up fixes & docs-only updates do not modify Rust/C# binaries |

#### 6.9.2. `r1` vs `r2` Remediation Summary (Every Review Finding Verified With Controls)
| Review Item | `r1` Baseline (`e6ac145` / `4b18b4d`) | `r2` Remediation (`ab378db` / `c798929`) | Technical Verdict | Architectural Verdict | Architect Sign-Off |
|---|---|---|---|---|---|
| **P0.1 `approved_model` Isolation** | Leaked unapproved items / IDs into `approved_model` | `0` approvals → `0` spaces/openings/layered/CAD rows/SketchUp/Excel/leaked IDs (`boq_release_allowed=false`); `dossier_verified` never auto-promoted; `revoke_approve` verified (`P01-01..04` PASS) | **PASS** | **PASS** | `PENDING` *(0 approved)* |
| **P0.2 WCS Z-Datum & SketchUp 100% Accounting** | Relative sill height vs WCS Z risked conflation; void extrusion & accounting unguarded | Relative sill (`+500`) separated from WCS Z (`5000..6700` BR, `4980..6680` WC); `DR-03` split-level, `WD-08` void, `5CD` inferred, and `L2_VOID` blocked (`7` ready + `16` blocked == `23`, `P02-01..06` PASS) | **PASS** | **PASS** | `PENDING` *(auto-3D disabled)* |
| **P0.3 `Corpus-B` Canopy Content Matching & Controls** | Title-substring matching risked roof conflation; `Q3` returned `dossier_verified` without absolute Z on `SH-24`; title-phrase tokens polluted `grid_axes` | `100%` paginated dump (`2,077/2,077`); `grid_axes` clean; steel-spec + Axis `A–B` rejects `SH-25` (WC01) & `SH-26` (Rooftop 4–5); live sheet `Q3`/`Q5` honestly `unknown` (`EL25D-07` plan-only `inferred`); **`4/4` identical-title controls PASS** | **PASS** | **PASS** *(Rust `dossier.rs` hub transitivity logged)* | `PENDING` |
| **P0.4 Data-Driven `Corpus-G` Pipeline** | Manual patch list script; fragile `relation` sync | Pure `apply_prediction_to_raw` preserves `relation_raw='cuts_through'`; Z/datum/polygon/relation perturbations propagate across JSON/Excel/CAD/Overlay/SketchUp (`P04-01..05` PASS) | **PASS** | **PASS** | `PENDING` |
| **§2 `Corpus-G` Forensics & Net Finish-Face GT** | Coarse rectangular axis-bay GT (`WC2 = 11.55 m²`, Mode 4 IoU `0.7253`); stale raster conflicts (`WD-08`, `Axis 3–4`) | `100%`-paginated dumps (`4001`: `15,076`, `202`: `11,445`, `232`: `10,730`, `5001`: `6,201`): proved `WD-06` `11` physical vs `10` scheduled (`27B` missing block + `5CD` missing tag), `WD-08=1400×1700`, `Axis 3–4=3500`, `Attic FFL` `11.300` story vs `11.250` spot (`23/08/2021` → `needs_architect_confirmation`); independent net finish GT lifts `r1` Mode 4 IoU `0.7253→0.9612` and `r2` Mode 4 to **`0.9803`** | **PASS** | **PARTIAL** *(provisional GT awaiting KTS)* | **`BLOCKED / PENDING KTS`** |
| **§3.1 Zero-Leak `T5_strict` & Revit Raw Recovery** | Depth-2 `BA:3281` (`FFL 4.500`) leaked in `T5`; Raw MCP `0/7` spaces & `5` molding FPs | Visual LISP `(vla-Delete)` scrubbed **`0` non-grid texts & `0` `BA:3281` leaks** (`11,151/11,151` entities); post-tuning Raw MCP `6/7` spaces (`85.71%` F1) & **`0` facade molding FPs**; Mode 4 `3/3 (100%)` 2.5D & `WI = 0/31 (0.00%)` | **PASS** | **PARTIAL** *(unwalled balcony/hall & WC glass split still need AI)* | `PENDING` |
| **§3.2 `T8` Bare Rough Linework (4-Axis)** | Raw `0/7, 0/10`; no `Skill OFF` vs `Skill ON` AI run | Raw `r2` `5` spaces / `6` openings; `Skill OFF` guessed **`12/12`** bare room functions (`0` fixtures) & `6` unisolated proposals; **`Skill ON` honestly abstained `11/12` (`91.7%`)**, rejected `5` false gaps, isolated `3` `design_proposals` (`promoted_to_observed=false`) | **PASS** | **PARTIAL** *(raw `T8` misses unclosed perimeter bays)* | `PENDING` |
| **§3.3 Evaluator Manifest Provenance & 2.5D** | `EV-01..15` (`15/15`); no manifest check or lexical/semantic split | **`EV-01..21` (`21/21` PASS)** verifying `38,954+` real handles / `24` sheets / `114,640+` pairs, rejecting prose-only evidence, requiring `xy_overlap_area_m2 > 0` for `directly_above`, separating `wrong_type_in_scope` vs `out_of_gt_scope_extra_count` | **PASS** | **PASS** | `N/A` *(tooling)* |
| **§3.4 Real-DWG `--verify-excel` Parity** | `Corpus-G` PASS, `Corpus-B` (`4/8`) & `Corpus-F` (`7/7`) failed string formatting | **`3/3` real DWGs PASS** (`Corpus-B`, `Corpus-F`, `Corpus-G r2`: subprocess `exit_code=0`, `sync_pass=True`, `governance_pass=True`) + ID-based mismatch detection (`SYNC-VERIFY-01..03` PASS) | **PASS** | **PASS** | `PENDING` |
| **§3.5 Live Write-Safety + Unlocked Control** | `5/5` negative checks (`locked_layer` wrapper returned `false`), no unlocked positive control | **`6/6` live AutoCAD 2026 checks PASS** (`N1..N5` negative rejections + `P1` positive unlocked `KTS_UNLOCKED_TEST` create/inspect/rollback + wrong-error anti-false-pass self-check) | **PASS** | **PASS** | `N/A` *(safety gate)* |
| **§3.6 `Corpus-B..F` Regressions & `Corpus-F` Raw `WI`** | `Corpus-F` Raw `WI = 6/23 (26.09%)`, `fn_acc = 2/9` | `Corpus-B..F` live regressions PASS; `Corpus-F` Raw `WI` cut in half to **`3/23 (13.04%)`**, `fn_acc = 5/9` (`spaces_f1 = 94.12%`, `op_f1 = 100%`, `false_pergola = 0`) | **PASS** | **PARTIAL** *(3/23 blind heuristic errors remain without AI+Skill)* | `PENDING` |

#### 6.9.3. `r2` Zero-Leakage `T5_strict` 4-Mode & `T8` Rough-Linework Results (`0` `BA:3281` Leaks, Manifest-Verified)
| Run (`Corpus-G` `T5_strict`, `0` Non-Grid Texts) | Room F1 (`TP/FP/FN`) | IoU (`r1 Rect` / `r2 Net`) | Opening F1 | Door Marks | Elevations | 2.5D (`Lex` / `Sem` / `wt` / `ext`) | Conflicts (`TP/GT`, F1) | Wrong Inf (`WI`) | Evidence (Manifest) | Leaks |
|---|---:|---|---:|---:|---:|---|---|---:|---:|---:|
| `Raw Baseline (r1 frozen)` | `0.00%` (`0/0/7`) | `—` / `—` | `80.00%` (`5` FP) | `0/10` | `0/4` | `0/3` / `0/3` / `0` / `0` | `0/3` (`N/A`) | `0/31` (`0.00%`) | `10/10` (`100%`, `0` inv) | `N/A` |
| `Raw Post-Tuning (r2)` | `85.71%` (`6/1/1`) | `0.558` / `0.757` | `76.92%` (`0` mld) | `0/10` | `0/4` | `0/3` / `0/3` / `0` / `0` | `0/3` (`N/A`) | `1/31` (`3.23%`) | `16/16` (`100%`, `0` inv) | `N/A` |
| `Mode 1 (AI+MCP)` | `100.00%` (`7/0/0`) | `0.673` / `0.862` | `100.00%` (`10/10`) | `0/10` | `0/4` | `0/3` / `0/3` / `0` / `6` | `0/3` (`N/A`) | `0/31` (`0.00%`) | `17/18` (`94.44%`, `0` inv) | `N/A` |
| `Mode 2 (AI+MCP+Skill)` | `87.50%` (`7/1/0`) | `0.676` / `0.872` | `100.00%` (`10/10`) | `0/10` | `0/4` | **`1/3` / `1/3`** / `0` / `7` | `1/3` (`22.2%`) | `0/31` (`0.00%`) | `19/19` (`100%`, `0` inv) | **`0`** |
| `Mode 3 (AI+MCP+Dossier)` | `100.00%` (`7/0/0`) | `0.746` / `0.961` | `100.00%` (`10/10`) | `10/10` | `4/4` | `0/3` / `0/3` / `wt=3` / `5` | `3/3` (`75.0%`) | `4/31` (`12.90%`) | `27/27` (`100%`, `0` inv) | `N/A` |
| **`Mode 4 (AI+MCP+Skill+Dossier)`** | **`100.00%`** (`7/0/0`) | `0.740` / **`0.980`** | **`100.00%`** (`10/10`) | **`10/10`** | **`4/4`** | **`3/3` / `3/3` / `wt=0` / `3`** | **`3/3` (`85.7%`)** | **`0/31` (`0.00%`)** | **`27/27` (`100%`, `0` inv)** | **`0`** |

- **`T8` Bare Rough-Linework Summary (`Corpus-G` `T8`, blocks & fixtures removed, `22` nested texts withheld):**
  - `t8_raw_r1_baseline`: `0` spaces, `0` openings, `100%` abstention.
  - `t8_raw_r2_post_tuning`: `5` spaces (`4 TP / 1 FP / 3 FN`), `6` openings, `87.10%` abstention, `WI = 1/31`.
  - `t8_ai_skill_off`: `12` enclosures (`6 TP / 6 FP / 1 FN`), `17` openings, **guessed room functions on `12/12` bare enclosures without fixtures**, `6` unisolated proposals (`isolated = false`).
  - **`t8_ai_skill_on`**: `12` enclosures (`6 TP / 6 FP / 1 FN`), `17` openings (`5` false structural gaps rejected), **honestly abstained `11/12` (`91.7%`) room functions** (`30/31 = 96.77%` overall abstention; inferred ONLY U-stair `SP-06` from `79` `S-STRS` treads at `250 mm` pitch), **`3` strictly isolated `design_proposals`** (`promoted_to_observed = false`, `0` leaks).

### 6.10. `v0.3.0-alpha.11.1 (r3)` — Verbatim Raw-Packet Evaluation, P0.1–P0.4 & P1 Fixes, `Corpus-G r3` Regression & Frozen Zero-Shot Holdout **`Corpus-H`**

> **Strict Separation & Freeze Policy:** Both `local-acceptance/v030-alpha11-1-eval/` (`r1`) and `local-acceptance/v030-alpha11-1-r2/` (`r2`) remain **100% unmodified**. All `r3` outputs live strictly under `local-acceptance/v030-alpha11-1-r3/`. Before opening a single DWG of the brand-new unseen holdout **`Corpus-H`** (a 3-DWG residential villa construction dossier from a completely different firm, era, and Vietnamese CAD layer standard), all binaries (`22356d2` `clean`, bit-identical Server & Bridge), evaluator/sync/export/overlay scripts (`ebf52d3` `clean`), and `Skill_autocad` (`49b1010` `clean`, Draft PR #1) were locked in `freeze_manifest_r3.json` (`corpus_h_opened_before_freeze = false`) and verified bit-identical after the entire `Corpus-H` evaluation. All `3/3` original `Corpus-H` source DWG SHA-256 hashes remained **100% unchanged**.

#### 6.10.1. Step 1 Live Installation Sync & `r3` Frozen Build Provenance (`tree=clean`)
| Component | Source Commit (`tree=clean`) | Executed Binary / Bundle SHA-256 | Verification |
|---|---|---|---|
| **Rust MCP Server (`autocad-mcp-server.exe`)** | `Autocad_mcp` `22356d2` *(binary)* / `ebf52d3` *(pre-`Corpus-H` freeze)* | `47CAD59F938280FDD3CB2A73771EB883BFDAD0EC08D7297C6EBD48BCF86CBFB3` *(repo == installed)* | `cargo test --workspace` **`100% PASS`** (`recognition 31/31`, `geometry-core 35+1+4`, `mcp-server 5`, `spatial-index 2`, `validation 3`); **41 MCP tools** synced to local install & external client configs (`CurrentUserOnly` pipe security preserved) |
| **C# AutoCAD Bridge (`AutoCadMcpBridge.dll`)** | `Autocad_mcp` `22356d2` | `1BC7F81B023366675394806C96DF8D33F83F1264F8814E6F1A81ACDD2B1833F6` *(repo == Autoloader bundle)* | `dotnet build -c Release` (`0` warnings, `0` errors); independent external ChatGPT client live check **PASS** (`remote_status`, `drawing_info`, `detect_drawing_clusters`, `query_entities`, `recognize_architectural_plan` across full/blind/strip-block modes) |
| **Co-Developed `Skill_autocad` (Draft PR #1)** | `Skill_autocad` `49b1010` (`tree=clean`) | `guide.mjs` `3DAF58E7...`, `dist/worker.mjs` `94668173...` | **`44/44` Node/MCP tests PASS** (exact `6` read-only tools, NO Cloudflare deploy) |
| **Python Core & Adversarial Suite (`r3`)** | `ebf52d3` (`scripts/test_r3_evaluator_and_sync.py`) | `evaluate_architectural_predictions.py`, `sync_resolved_model.py`, `export_takeoff_excel.py`, `prepare_raw_eval_packet.py`, `render_architectural_overlays.py` | **`14/14` PASS** (`EV-22..EV-27`, `P04-HOLE-01..05`, `TBL-01`, `T8-ACCT-01`, `VIS-01`) |

#### 6.10.2. `r3` P0.1–P0.4, P1 & §4 Remediation Matrix
| Item | Implemented Fix (`22356d2` / `ebf52d3` / `49b1010`) | Verification Evidence | Technical Verdict | Architectural Verdict | Architect Sign-Off |
|---|---|---|---|---|---|
| **Step 1 — Live Server/Bridge/Autoloader Sync** | Unified installed Server & Autoloader Bridge to clean `v0.3.0-alpha.1` (`41` tools), kept Windows `CurrentUserOnly` pipe security intact | Repo == installed SHA-256 bit-identical; external ChatGPT client live-verified `remote_status`, `drawing_info`, `recognize_architectural_plan` (`0` DWG mutations) | **PASS** | **PASS** | `N/A` *(infra)* |
| **P0.1 — Verbatim Raw CAD Packets & Anti-Memorization (`P0.1-SWAP`)** | Built `prepare_raw_eval_packet.py` emitting 100% verbatim CAD text/block/dim entities + generic geometric schedule parser (`0` pre-interpreted glosses/hints); created `P0.1-SWAP` (`138` verbatim swaps: `WD-07 ↔ WD-08`, `FFL +500 mm`) | Isolated `P0.1-SWAP` subagent read literal perturbed marks (`2A6 → WD-08`, `5CB → WD-07`) and `+500 mm` datums (`+5000/+4950/+4980/+8400 mm`), flagged split-glyph `"07"/"08"` conflict on `4001`, `137/137` entity refs verified | **PASS** | **PASS** | `N/A` *(eval gate)* |
| **P0.2 — 3-Tier Content-Verified Provenance** | Separated `reference_presence_rate` / `reference_existence_rate` / `content_verified_rate` against `known_entity_records`; rejects header cells (`6101:601`), quantity-only cells (`6101:60F`), and contradictory adjacent dims (`6101:686`); auto-downgrades mismatched claims | `EV-22..25` PASS; live `Corpus-G r3`: caught Mode 3 (`Skill OFF`) citing legend/header cells (`exist=100%` vs `content=85.19%`, `downgraded=4`), while Mode 4 (`Skill ON`) achieved **`29/29 (100.00%, hdr=0, down=0)`** | **PASS** *(Corpus-G)* / **PARTIAL** *(Corpus-H detail-sheet `is_header_cell` FP logged)* | **PARTIAL** | `N/A` |
| **P0.3 — Read-Only GT Immutability, Opaque ID Invariance & Circulation Taxonomy** | Deep-copy read-only GT + SHA-256 before/after assertion; geometric `entity_id_map` across spaces/openings/elevations/2.5D/conflicts; separated `stair_hall` vs `stair_void` vs `staircase` vs `living_hall` | `EV-26..27` PASS (`0` diff across 100% randomized IDs); GT SHA-256 verified immutable (`True`) across all `Corpus-G r3` (`6D9B6DAE...`) and `Corpus-H` (`F0A6D1DD...`) runs | **PASS** | **PASS** | `PENDING` *(provisional GT)* |
| **P0.4 — Exact Boolean-Union Hole Subtraction, BBox Lock & 5-Stage Area Parity** | Exact per-hole slab union subtraction (`0` double-subtraction on overlapping holes); separated `gross_envelope`, `net_plan`, `excluded_holes`, `finish_floor`, `stair_flight`, `void_opening`; locked `bbox_fallback_estimate` (`EST|BBOX|...`); `--verify-excel --prediction-json` 5-stage parity auditor | `P04-HOLE-01..05` PASS; `Corpus-G r3` Mode 4 **`9/9` spaces `parity_pass=True` (`max_delta=0.005 m²`, `SP-07` `16.49 - 2.325 = 14.165 m²`, landing finish `7.845 m²` separate)**; real subprocess `--verify-excel --prediction-json` `exit_code=0`; `Corpus-H` Mode 4 `15/15` spaces `parity_pass=True` (`max_delta=0.01 m²`, `exit_code=0` after wrapping `[[x,y]]` `layered_elements` bug at `sync_resolved_model.py:83`) | **PARTIAL** *(`sync_resolved_model.py:83` crash on `[[x,y]]` `layered_elements` logged)* | **PASS** | **`BLOCKED / PENDING KTS`** (`approved=0`) |
| **P1 — Rust `A-GLAZ` Windows, Shower Partition Separation & Anti-Hub-Transitivity** | Classified `A-GLAZ` windows accurately; separated `P-SANR` glass shower screens (`opening_role = sanitary_shower_partition`) and skipped them as room-splitting barriers; replaced unconstrained DFS in `dossier.rs` with complete-linkage anti-hub clustering | Live `Corpus-G T5_strict r3`: **`16/16 (100%)` opening F1 & `16/16 (100%)` kind (`ext10: 10/10` up from `1/10` in `r2`)**, Rear WC `SP-06` no longer split (`0` splits); live `Corpus-B` `dossier.rs` separated `XEL-01` (L1 canopy) ≠ `XEL-02` (`WC01`) ≠ `XEL-03` (Roof); honest Raw MCP gap on unwalled balcony/stair hall & non-AIA `Corpus-H` | **PASS** *(Corpus-G/B)* / **PARTIAL** *(Raw MCP `Corpus-H` `45.45%` spF1)* | **PARTIAL** | `PENDING` |
| **§4 — Visual Defect Fixes (`render_architectural_overlays.py`)** | Added CAD vector close-up renderer (`non_blank_verified=True` + calibrated scale bar), automatic vertical Z-callout Y-deconfliction, title spacing, and sans-serif Unicode diacritics | Visually inspected all `Corpus-G r3` (`4C17` `330` vectors, `27B` `509` vectors, plan overlay with stairwell hole, deconflicted `4450/4480/4500 mm` section) & `Corpus-H` overlays (`0` blank frames, `0` overlapping boxes) | **PASS** | **PASS** | `N/A` |

#### 6.10.3. `Corpus-G r3` Regression Results (Verbatim Raw CAD Packets, Frozen Read-Only GT `6D9B6DAE...`, 16 Openings Across 3 Scopes)
| Run (`Corpus-G r3`, Verbatim Packets, `0` Hints) | Room F1 (`TP/FP/FN`) | Net IoU | Room Fn | Openings (`16`, 3 Scopes) | `ext10` Kind / Marks | Elev (`5` GT) | Wrong Inf (`WI`) | Provenance (`Pres` / `Exist` / `Content` / `Hdr` / `Down`) |
|---|---:|---:|---:|---|---:|---:|---:|---|
| `Raw MCP T5_strict (22356d2)` | `76.92%` (`5/1/2`) | `0.943` | `3/7` (`42.9%`) | **`16/16` (`100%` F1, `100%` kind, `0.0 mm` MAE)** | **`10/10` (`100%`)** / `0/10` | `0/5` | `0/31` (`0.00%`) | `36% / 36% / 36%` / `0` / `0` |
| `Mode 1 (AI+MCP)` | `85.71%` (`6/1/1`) | `0.948` | `6/7` (`85.7%`) | **`16/16` (`100%` F1, `100%` kind, `0.0 mm`)** | `10/10` / `0/10` | `0/5` | **`0/31` (`0.00%`)** | `22/22 (100% / 100% / 100%)` / `0` / `0` |
| `Mode 2 (AI+MCP+Skill)` | `76.92%` (`5/1/2`) | `0.943` | `5/7` (`71.4%`) | **`16/16` (`100%` F1, `100%` kind, `0.0 mm`)** | `10/10` / `0/10` | `0/5` | **`0/31` (`0.00%`)** | `26/26 (100% / 100% / 100%)` / `0` / `0` |
| `Mode 3 (AI+MCP+Dossier, Skill OFF)` | **`93.33%`** (`7/1/0`) | `0.914` | **`7/7` (`100%`)** | **`16/16` (`100%` F1, `100%` kind, `0.0 mm`)** | `10/10` / **`10/10`** | `4/5` (`0.0 mm`) | `0/31` (`0.00%`) | `27/27 (100% / 100%)` / **`85.19%` (`hdr=10, down=4`)** |
| **`Mode 4 (AI+MCP+Skill+Dossier)`** | `87.50%` (`7/2/0`) | `0.909` | **`7/7` (`100%`)** | **`16/16` (`100%` F1, `100%` kind, `0.0 mm`)** | `10/10` / **`10/10`** | `4/5` (`0.0 mm`) | **`0/31` (`0.00%`)** | **`29/29 (100% / 100% / 100%)` / `hdr=0` / `down=0`** |
| `Raw MCP T8 (22356d2)` | `66.67%` (`4/1/3`) | `0.917` | `3/7` (`42.9%`) | `54.55%` (`6/16`, `0.0 mm`) | — | `0/5` | `0/31` (`0.00%`) | `53.85% / 53.85% / 53.85%` |
| `T8 With-Layers (Skill OFF)` *(2,071 vectors, 0 Raw MCP)* | `93.33%` (`7/1/0`) | `0.885` | **`7/7` (`100%`)** | `90.91%` (`15/16`, `93.8%` kind) | — | `0/5` | `0/31` (`0.00%`) | `22/22 (100% / 100% / 100%)` |
| `T8 With-Layers (Skill ON)` *(2,071 vectors, 0 Raw MCP)* | `77.78%` (`7/4/0`) | `0.892` | **`7/7` (`100%`)** | **`93.75%`** (`15/16`, `93.8%` kind) | — | `0/5` | `0/31` (`0.00%`) | `27/27 (100% / 100% / 100%)` |
| `T8 Layer-Blind (Skill OFF)` *(opaque `L_01..23`, 0 Raw MCP)* | `93.33%` (`7/1/0`) | `0.891` | **`7/7` (`100%`)** | `90.91%` (`15/16`, `93.8%` kind) | — | `0/5` | `0/31` (`0.00%`) | `22/22 (100% / 100% / 100%)` |
| `T8 Layer-Blind (Skill ON)` *(opaque `L_01..23`, 0 Raw MCP)* | `82.35%` (`7/3/0`) | `0.882` | **`7/7` (`100%`)** | `90.91%` (`15/16`, `93.8%` kind) | — | `0/5` | `0/31` (`0.00%`) | `22/22 (100% / 100% / 100%)` |

> **Honest `Corpus-G r3` Notes:** (1) Mode 3 (`Skill OFF`) mixed floor-finish legend headers into space elevation evidence (`exist=100%` vs `content=85.19%`, `downgraded=4`), directly demonstrating P0.2's catching power and Mode 4's (`Skill ON`) `100%` clean content provenance (`0` header citations). (2) Mode 3 & Mode 4 got `4/5` GT elevations (`0.0 mm` error on all 4 L2 rooms + `N/A` on void; the 5th GT elevation target was on L3 `EL_L3_TERRACE` without a matching L2 `layered_elements` polygon). (3) All 4 `T8` runs preserved `2,071/2,071` raw vectors (`trunc=False`, `segment_cap=False`, `bbox_before == bbox_after`) with zero precomputed Raw MCP answers and `0` fabricated Z levels; `T8` Layer-Blind matched With-Layers almost identically (`7/7` rooms, `15/16` openings).

#### 6.10.4. Frozen Independent Zero-Shot Holdout **`Corpus-H`** (Unseen 3-DWG Residential Villa, Upper Floor `+3.800`, Strictly Frozen `ebf52d3` / `22356d2` / `49b1010`)
- **Zero-Leakage & Integrity Proofs:** `3/3` original `Corpus-H` source DWG SHA-256 hashes verified bit-identical before & after; `corpus_h_T5_strict.dwg` verified **`0/4` channels leaked** (`top=448`, `exp=1,728`, `0` top texts, `0` expanded texts, `0` block attributes, `18/18` blocks renamed `H_ANON_BLK_1..18`); provisional GT (`15` spaces, `27` openings [`20` ext + `7` int], `10` elevations [`7` verified + `1` void `N/A` + `2` unlabelled WCs `unknown`], `5` 2.5D elements / `3` relations, `3` cross-DWG conflicts, `59,287` P0.2 records) locked read-only (`0o444`, `SHA-256 = F0A6D1DD...`) BEFORE recognition and verified immutable after scoring; `freeze_manifest_r3.json` verified **100% unchanged** after scoring.

| Run (`Corpus-H` Zero-Shot Holdout, Frozen `ebf52d3`/`22356d2`/`49b1010`) | Room F1 (`TP/FP/FN`, `mrg/spl`) | Net IoU | Room Fn / Code | Openings (`27`) F1 / Kind / Marks / wMAE | Elev (`7` Ver + `2` Unk + `1` NA) | Wrong Inf (`WI`) | Provenance (`Exist` / `Content`) |
|---|---|---:|---|---|---|---:|---|
| `Raw MCP T5_strict (22356d2)` *(165 ms)* | `45.45%` (`5/2/10`, `0/0`) | `0.883` | `3/15` / `0/6` | `58.54%` (`12/27`) / `5/27` / `0/27` / `278.3 mm` | `0/7` (`0` wrong) | `0/58` (`0.00%`) | `0%` *(WBLOCK reminted handles)* |
| `Mode 1 (AI+MCP, Blind)` | `90.32%` (`14/2/1`, `1/0`) | `0.866` | `14/15` (`93.3%`) / `0/6` | `93.10%` (`27/27`, `4` FP) / `21/27` / `0/27` / `0.0 mm` | `0/7` (`0` wrong) | **`0/58` (`0.00%`)** | `84.31% / 84.31%` (`0` hdr) |
| **`Mode 2 (AI+MCP+Skill, Blind)`** | **`90.91%`** (`15/3/0`, **`0/0`**) | `0.837` | **`15/15` (`100%`)** / `0/6` | `93.10%` (`27/27`, `4` FP) / `21/27` / `0/27` / `0.0 mm` | `0/7` (`0` wrong) | **`0/58` (`0.00%`)** | **`52/52 (100% / 100%)`** (`0` hdr) |
| `Mode 3 (AI+MCP+Dossier, Skill OFF)` | **`96.55%`** (`14/0/1`, `1/0`) | `0.865` | `14/15` (`93.3%`) / **`6/6` (`100%`)** | **`94.74%`** (`27/27`, `3` FP*) / **`27/27` (`100%`)** / **`27/27` (`100%`)** / `0.0 mm` | **`7/7` (`100%`, `0.0 mm` MAE, `0` wrong, `2` unk abstained!)** | `2/58` (`3.45%`) | `96.15%` / `42.31%`* |
| `Mode 4 (AI+MCP+Skill+Dossier)` | `93.33%` (`14/1/1`, `1/0`) | `0.868` | `14/15` (`93.3%`) / `5/6` (`83.3%`) | **`94.74%`** (`27/27`, `3` FP*) / `26/27` (`96.3%`) / **`27/27` (`100%`)** / `0.0 mm` | `5/7` (`71.4%` — stacked XY slab match bug*) | `4/58` (`6.90%`)* | `94.12%` / `39.22%`* |

> **Honest Zero-Shot Engineering Defects Exposed by Frozen `Corpus-H` (Logged Unpatched for `v0.3.0-alpha.12`):**
> 1. **Detail-Sheet `is_header_cell` False Positives (`prepare_raw_eval_packet.py`):** Both Mode 3 (`42.31%`) and Mode 4 (`39.22%`) cited genuine door-detail titles (`DOORS_DETAILS:B084A` `'Ñ3'`, `99FC3` `'CỬA ĐI 4 CÁNH MỞ (4200 X 2950)'`) which the table-header heuristic flagged as `is_header_cell=True` on non-schedule detail sheets (`hdr=53 / 78`).
> 2. **2D-Only Stacked-Slab 2.5D Element Matching (`evaluate_architectural_predictions.py`):** Because `L1_SLAB (0 mm)`, `L2_SLAB (+3800 mm)`, and `ATTIC_SLAB (+7400 mm)` — as well as `WC 01 (-50 mm)`, `WC 02 (+3770 mm)`, and `ROOF_WATERTANK (+10075 mm)` — share identical 2D XY footprints (`IoU=1.00`), 2D-only Hungarian matching mismatched `ATTIC_SLAB` to `L1_SLAB (0 mm)` on Mode 4 (causing the `7400 mm` elevation error and `2` inverted `above/below` direction flags even though Mode 4's raw JSON had exact Z heights & Z-ordered predicates).
> 3. **`sync_resolved_model.py:83` `AttributeError` & WBLOCK Handle Opening Join:** `compute_persistent_id` expected `{"x","y"}` dicts in `layered_elements[].footprint_polygon` and crashed on standard `[[x,y]]` lists; additionally, `apply_prediction_to_raw` matched `0` openings (`door_sync_checked=0`) when `raw_mcp` came from WBLOCK-reminted handles while `pred` cited original sheet handles. Wrapping `[[x,y]]` for export verified `15/15` spaces `P0.4 parity_pass=True` (`max_delta=0.01 m²`) and real subprocess `--verify-excel --prediction-json` `exit_code=0` (`approved=0`).
> 4. **Raw MCP Non-AIA Generalization Gap (`crates/recognition`):** Raw MCP `22356d2` dropped from `76.92%` spF1 / `100%` opF1 on `Corpus-G` to `45.45%` spF1 / `58.54%` opF1 on unseen non-AIA Vietnamese villa `Corpus-H` (unclosed line-drawn windows/terraces, `KX- NET TUONG`/`NCUA`/`cua` layers, 4-leaf French doors), while AI Modes 1–4 recovered `90.3%–96.6%` spF1, `93.1%–94.7%` opF1, and `27/27 (100%)` exact door marks (the `3` "FP" openings in Mode 3/4 are real unmarked glass shower partitions in `WC 02/03/04` outside the 27-opening tagged GT scope). Both Mode 3 and Mode 4 also surfaced ALL 3 genuine cross-DWG conflicts (`VK4` vs `VK3`, `S5` `3 vs 4`, `Đ8` vs `DW`) plus 7–9 extra genuine dossier discrepancies, though automated conflict ID/property matching scored `0/3` because models emitted fine-grained category names (`cross_dwg_mark_mismatch` vs `cross_drawing_mark_mismatch`).
> 5. **Room Code & VNI Normalization:** `normalize_room_code` stripped leading `"P"` from `"PNC"` → `"NC"`, causing 1 false `room_code` mismatch on Mode 4 (`P. NGỦ CHÍNH`).

---

## 7. Remaining Known Limitations & Next Priorities

See the complete categorized backlog in [docs/KNOWN_LIMITATIONS.md](KNOWN_LIMITATIONS.md). Top priorities remaining after `v0.3.0-alpha.11.1 (r3)`:
1. **Licensed Architect Review & Sign-Off (`BLOCKED / PENDING`):** Confirm both `Corpus-G` and `Corpus-H` provisional ground truths, discrepancies, and net/finish conventions before releasing any official BOQ or merging PR #11 (`approved_model = 0`, `boq_release_allowed = false`).
2. **Next Milestone (`v0.3.0-alpha.12`) Backlog (Directly Proven by Frozen `Corpus-H` Holdout):**
   - Restrict `is_header_cell` parsing strictly to schedule tables (exclude non-schedule detail titles & decode VNI `'Ñ'` in entity records).
   - Add Z-proximity tie-breaking to `layered_elements` matching in `evaluate_architectural_predictions.py` for stacked same-XY slabs/wet stacks, plus `PNC` room-code & conflict category synonym handling.
   - Support both `[[x,y]]` and `{"x","y"}` in `sync_resolved_model.py:83` (`compute_persistent_id`) and geometric centroid fallback for opening joins when handles are reminted.
   - Expand Rust `crates/recognition` for unclosed terrace/window gaps, non-AIA Vietnamese CAD layers (`KX- NET TUONG`, `NCUA`, `cua`), 4-leaf French doors, and multi-story glazing assemblies.
3. **Release Governance (Strictly Preserved):** `Autocad_mcp` remains **`v0.3.0-alpha.11.1`** (PR #11 `OPEN` — not merged), `Skill_autocad` PR #1 remains **DRAFT** (exact `6` read-only tools, no Cloudflare deployment), `MCP_SketchUp` remains strictly data-contract only (`auto_3d_generation_enabled = false`), and `local-acceptance/v030-alpha11-1-eval/` + `v030-alpha11-1-r2/` remain 100% unmodified.

See anonymized live log: [docs/logs/v0.3.0-alpha-live-autocad-2026.log](logs/v0.3.0-alpha-live-autocad-2026.log).
