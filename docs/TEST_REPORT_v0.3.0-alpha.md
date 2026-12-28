# MCP_AutoCAD v0.3.0-alpha — Architectural Recognition & Quantity Takeoff Verification Report

> **Privacy & Anonymization Notice:** All real architectural DWG corpus filenames, client names, host paths, and personal identifiers are anonymized (`Corpus-A`, `Corpus-B`, `Corpus-C`). Private DWG copies, synchronized single-run ZIP bundles, true-polygon visual proofs, and Excel workbooks remain strictly local outside the repository.
>
> **Alpha & Ground-Truth Disclaimer:** This milestone remains **`v0.3.0-alpha`**. Preliminary manual reference objects have unique IDs (`GT-<FLOOR>-<NN>`) with true non-rectangular reference polygons and are labeled **"preliminary cross-check — awaiting architect confirmation"**. Model confidence (`0.00–1.00`) is strictly separated from measured precision/recall, and no estimated/clamped quantity is ever admitted into confirmed BOQ totals. `Skill_autocad #1` remains **DRAFT** and untouched.

---

## 1. Build Provenance & Progression (`tree=clean`)

| Iteration | Commit SHA (`tree=clean`) | Server Binary (`autocad-mcp-server.exe`) SHA-256 | Bridge Binary (`AutoCadMcpBridge.dll`) SHA-256 | Key Upgrades |
|---|---|---|---|---|
| `alpha.1` (frozen baseline) | `b1dadb1` | `28DE1EA9...05326A` | `4EACB19E...0E3DF3` | Initial `crates/recognition` + native `AcDbTable` (`create_tables`) |
| `alpha.2` | `cd06ed5` | `CD50B0DC...1BAE51` | `4EACB19E...0E3DF3` | Door-layer polyline barrier rasterization + initial FP fixes |
| `alpha.3` | `28c65f9` | `84EE4904...4C5C0` | `4EACB19E...0E3DF3` | Layer-independent wall pairs & glazing, Bed-vs-Door separation, OBB measurement, 25 mm grid |
| `alpha.4` | `6d0c666` | `6223D440...A77D4` | `4EACB19E...0E3DF3` | Room–WC swing-door threshold separation, mirrored OCS arc fix, closet exclusion, zone-vs-finish Excel gating |
| **`alpha.5` (current PR #6)** | **`3de78e0`** | **`F2453CAEE960514A839CA559D7B2BFF936145071FAC81DD932355B7A0A2C3D25`** | **`4EACB19ECFD36740275761213ACA57B8DCCFBE7113FDCA1943DF6F94930E3DF3`** | **True traced CCW boundary polygons (`boundary_polygon` + `boundary_holes`) with exact shoelace area consistency (`max diff = 0.005 m²` across 72/72 spaces); strict `MeasurementKind::HeuristicEstimate` for clamped/open walls & fallback geometry; annotation-free physical block bounds (100% identical Pass A & Pass B geometry); pure-geometry Pass B blind merge-conflict warnings; independent geometry-only Pass A / Pass B 4-metric polygon IoU evaluation** |

- **Automated Rust Tests (Simulated / Unit / Integration):** **`57/57` PASS** (`cargo test --workspace`), including new regression tests for:
  1. True L-shaped boundary polygon (`>= 6` vertices, never 4-corner bbox) matching exact shoelace area (`<= 0.01 m²`) and perimeter (`<= 0.02 m`).
  2. Open/clamped cut-wall polyline strictly classified `MeasurementKind::HeuristicEstimate` (never `DirectMeasurement`), while closed analytical wall polygons are `DirectMeasurement`.
  3. Blind mode (`blind_mode = true, strip_block_names = true`) flagging merged `Kitchen + Staircase` and `Bed + Toilet` as `SpaceCategory::MergedNeedsReview` (`vung_gop_can_kiem_tra`) with zero text input.
- **Synchronized Single Live AutoCAD 2026 Run (`25.1.0.0`, `simulated=false`, `RunID=20261228_152940`):** Single-run ZIP SHA-256 `A78CC6E9BAA866E3595B8C3A2ED6190E29A14694BCD50C68AAD1C64A31D68DE4` (containing true-polygon PNGs, Pass A & Pass B JSONs, untouched Excel/CSV exports, independent 4-metric ID reconciliation, and SHA-256 `MANIFEST.json`).

---

## 2. Automated Audits (`RunID = 20261228_152940`)

### 2.1. True Boundary Polygon Area Consistency Audit
- **Method:** Every space exports exact CCW `boundary_polygon` + CW `boundary_holes` traced directly from the 4-connected 25 mm grid (exact integer collinear simplification, zero ad-hoc erosion discrepancy).
- **Result:** **`72 / 72` spaces checked** across Pass A and Pass B of `Corpus-A` + `Corpus-B`; **`max |area_m2 - shoelace(boundary_polygon, holes)| = 0.00500 m²`** (`0` failures — purely 2-decimal rounding).

### 2.2. Strict `MeasurementKind` Audit
- **Walls:** `197` `DirectMeasurement` (closed analytical polygons & parallel wall pairs) | **`86` `HeuristicEstimate`** (open/clamped polylines strictly downgraded and blocked from confirmed BOQ totals).
- **Openings:** `28` `DirectMeasurement` (2D plan OBB width; height intentionally left blank) | `0` `HeuristicEstimate`.
- **Columns:** `54` `DirectMeasurement` | `0` `HeuristicEstimate`.
- **Spaces:** **`0` `DirectMeasurement`** (100% of grid/open-boundary spaces explicitly labeled `GridEstimate` or `OpenBoundaryEstimate`).

---

## 3. Corpus-B (Independent Multi-Floor Residential DWG) — Independent Geometry-Only Pass A vs Pass B 4-Metric Results (`RunID = 20261228_152940`)

> **No `SP-xx` cross-pass string joining:** Pass A and Pass B are each matched **independently** to the 37 ID-indexed reference polygons (`GT-<FLOOR>-<NN>`, wardrobes excluded from rooms) via exact 2D polygon cell overlap (`50 mm`). Because annotation children (`Text`/`MText`) are excluded from physical block bounds, **Pass A and Pass B produce 100% identical physical room polygons (`mean IoU = 0.795`, `MAE = 8.9%`)**.

### 3.1. Aggregate 4-Metric Comparison (4 Floors, 37 Reference Objects)

| Metric Group | Pass A (Full Drawing Info) | Pass B (100% Blind — All Room Names Stripped) |
|---|---|---|
| **1. Object Match (`37` GT IDs)** | `26` 1-to-1 \| `6` Merge (`3` groups) \| `0` Split \| `5` Miss \| `1` Extra \| `6` Wardrobes moved to `VatDung` | `26` 1-to-1 \| `6` Merge (`3` groups) \| `0` Split \| `5` Miss \| `1` Extra \| `6` Wardrobes moved to `VatDung` |
| **2. Boundary Accuracy (Polygon IoU)** | **`21` Good (`IoU >= 0.70`)** \| `4` Partial (`0.40..0.70`) \| `12` Fail/Merge/Miss \| **Mean IoU (1-1) = `0.795`** | **`21` Good (`IoU >= 0.70`)** \| `4` Partial (`0.40..0.70`) \| `12` Fail/Merge/Miss \| **Mean IoU (1-1) = `0.795`** |
| **3. Function Accuracy (on 1-1) & Merge Alerts** | **`23/26` Correct, `0` Wrong**, `3` Abstain/Conflict \| **3 real merged regions flagged RED (`Vùng gộp / cần kiểm tra`)**: Ground Kitchen+Stair, Level 2 Bed+Hall, Roof Master Bed+Stair | **`20/26` Correct, `1` Wrong**, `5` Abstain/Conflict \| **ALL 3 same merged regions ALSO flagged RED (`Vùng gộp / cần kiểm tra`) with ZERO room names!** |
| **4. Area Error (1-1 vs Prelim. GT)** | **MAE = `8.9%`** (excluding 1 partial lightwell `-72.5%`: typical room error `0.4%–6.0%`) | **MAE = `8.9%`** (identical true polygons) |

### 3.2. Floor-by-Floor Breakdown (`RunID = 20261228_152940`)

| Floor | Ref IDs | 1-1 Match | Merge / Split / Miss | Polygon IoU Good (`>=0.70`) / Mean IoU | Pass A Func OK / Wrong | Pass B Blind Func OK / Wrong / Abstain | Blind Merge-Conflict Alerts (`Vùng gộp`) |
|---|---:|---:|---|---|---:|---|---|
| **Ground Floor** | 6 | **5** | `0 / 0 / 1` | **5 / `0.914`** | `4 / 0` (+1 conflict) | `4 / 0 / 1` | **YES (`SP-03` Kitchen+Stair)** |
| **Level 1** | 11 | **8** | `2(1g) / 0 / 1` | **6 / `0.761`** | `8 / 0` | `7 / 1 / 0` (`Sảnh thang` → `o_thang`) | `0/1` (`Bed1+Balc-L` unflagged) |
| **Level 2** | 11 | **6** | `4(2g) / 0 / 1` | **5 / `0.797`** | `6 / 0` | **`6 / 0 / 0`** | **YES (`SP-01` Bed3+Stair/Hall)**; `Flex+Worship` unflagged |
| **Roof / Master** | 9 | **7** | `0 / 0 / 2` | **5 / `0.746`** | `5 / 0` (+2 abstain/conflict) | `3 / 0 / 4` | **YES (`SP-07` Master Bed+Stair)** |

- **Corpus-A Floor 1 Option 1 Regression (`RunID = 20261228_152940`):** `6/6` spaces in both Pass A & Pass B (`7.8 ms`), `0` polygon consistency failures.

---

## 4. Separate Live Microsoft Excel 16.0 (`COM`) Verification (`excel_recalc_test/`)

Verified on a **separate test copy** of untouched `s2_lau1_pass_a_takeoff.xlsx` (input → `CalculateFullRebuild()` → Save → Close → Fresh Excel 16.0 Re-Open):
- **Initial untouched totals:** `Phong = 0`, `Wall_m3 = 0`, `Col_m3 = 0`, `FloorFinish_m2 = 0`.
- **Direct-vs-Estimated gate (`Phong`):** Row 3 (`"Đã xác nhận"`, kept `"Ước lượng (lưới 25mm)"`) → **`""` (BLOCKED)**; Row 4 (`"Đã xác nhận"`, `"Đo trực tiếp"`) → **`18.18 m²`**.
- **Heuristic/Clamped Wall Block & No Zero-Default (`Tuong_HoanThien`):**
  - `W1` (`Đo trực tiếp`, `H=3.6, K=0`) → **`0.2376 m³`**;
  - `W2` (`Đo trực tiếp`, `H=3.6`, **`K=BLANK`**) → **`""` (did NOT default to 0)**;
  - `W3` (`Đo trực tiếp`, `H=3.6, K=1.8`) → **`0.0576 m³`**;
  - **`W_Heuristic` (`Ước lượng (suy đoán / giới hạn ngưỡng)`, even with `H=3.6, K=0, Confirmed`) → `""` (BLOCKED!)**;
  - `SubTotal_Wall_m3 = 0.2952 m³` | `SubTotal_Col_m3 = 0.144 m³`.
- **Zone-vs-Finish Separation (`Tuong_HoanThien`):**
  - `F1` (material + `"Đã xác nhận"`, kept `"Ước lượng"` & blank `I`) → **`""` (zone area did NOT leak)**;
  - `F2` (`"Đo trực tiếp"`, direct finish `I=12.35 m²`, material, `"Đã xác nhận"`) → **`12.35 m²`**.

See anonymized live log: [docs/logs/v0.3.0-alpha-live-autocad-2026.log](file:///j:/My%20Drive/CONG%20VIEC/ANTIGRAVITY_CTY/MCP_AutoCAD/docs/logs/v0.3.0-alpha-live-autocad-2026.log).
