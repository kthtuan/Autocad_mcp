# MCP_AutoCAD v0.3.0-alpha — Architectural Recognition & Quantity Takeoff Verification Report

> **Privacy & Anonymization Notice:** All real architectural DWG corpus filenames, client names, host paths, and personal identifiers are anonymized (`Corpus-A`, `Corpus-B`, `Corpus-C`). Private DWG copies, synchronized single-run ZIP bundles, annotated visual proofs, and Excel workbooks remain strictly local outside the repository.
>
> **Alpha & Ground-Truth Disclaimer:** This milestone remains **`v0.3.0-alpha`**. Preliminary manual reference objects have unique IDs (`GT-<FLOOR>-<NN>`) and are labeled **"preliminary cross-check — awaiting architect confirmation"**. Model confidence (`0.00–1.00`) is strictly separated from measured precision/recall, and estimated 2D grid/open-boundary areas are never admitted into confirmed quantities. `Skill_autocad #1` remains **DRAFT** and untouched.

---

## 1. Build Provenance & Progression (`tree=clean`)

| Iteration | Commit SHA (`tree=clean`) | Server Binary (`autocad-mcp-server.exe`) SHA-256 | Bridge Binary (`AutoCadMcpBridge.dll`) SHA-256 | Key Upgrades |
|---|---|---|---|---|
| `alpha.1` (frozen baseline) | `b1dadb1` | `28DE1EA9...05326A` | `4EACB19E...0E3DF3` | Initial `crates/recognition` + native `AcDbTable` (`create_tables`) |
| `alpha.2` | `cd06ed5` | `CD50B0DC...1BAE51` | `4EACB19E...0E3DF3` | Door-layer polyline barrier rasterization + initial FP fixes |
| `alpha.3` | `28c65f9` | `84EE4904...4C5C0` | `4EACB19E...0E3DF3` | Layer-independent parallel wall pairs & glazing double-frames, Bed-vs-Door separation, OBB measurement, 25 mm grid, ModelSpace stairs |
| **`alpha.4` (current PR #6)** | **`6d0c666`** | **`6223D440BD407D56D1B882C9A4DE58663D4DB9A344BB2898675771BF971A77D4`** | **`4EACB19ECFD36740275761213ACA57B8DCCFBE7113FDCA1943DF6F94930E3DF3`** | **Room–WC swing-door threshold separation, mirrored OCS arc OBB fix, `NETTHAY` visible-wall/parapet unblocking, collinear glazing bridging & wall-to-wall glass partitions, conflicting-evidence `"Vùng gộp / cần kiểm tra"` guard, explicit `SpaceCategory` taxonomy (`Room` / `FunctionalZone` / `BalconyTerrace` / `StairVoid` / `MergedNeedsReview`) with built-in closets excluded from rooms, direct-vs-estimated & zone-vs-finish Excel gating** |

- **Automated Rust Tests (Simulated / Unit / Integration):** **`54/54` PASS** (`cargo test --workspace`), including new regression tests for:
  1. Conflicting `Bed + Toilet` inside one region returning `SpaceCategory::MergedNeedsReview` (`vung_gop_can_kiem_tra`), never silently picking a winner.
  2. Narrow built-in wardrobe niche (`550×1700 mm`, `0.94 m²`) moved to `fixtures` (`WardrobeOrCabinet`) and never counted in `spaces`.
  3. Swing door (`780×800 mm`) sitting `100 mm` from a WC side wall sealing the open-air doorway threshold and splitting Bedroom vs WC cleanly into 2 spaces.
- **Synchronized Single Live AutoCAD 2026 Run (`25.1.0.0`, `simulated=false`, `RunID=20261228_124703`):** Generated all base/annotated PNGs, Pass A & Pass B JSONs, untouched 6-sheet Excel/CSV exports, and ID-indexed reconciliation tables from ONE single run and packaged into one synchronized local `.zip` bundle (`MANIFEST.json` with SHA-256 of every file).
- **Separate Live Microsoft Excel 16.0 (`COM`) Recalculation Verification:** Run strictly on a separate copy outside the single-run ZIP (`excel_recalc_test/`).

---

## 2. Corpus-A (Schematic Townhouse — Floor 1, Option 1, Single Run `20261228_124703`)

- **Scope:** WCS `X=[162000..184000], Y=[46000..52000]`, `INSUNITS=millimeters`, `UCS=WCS`, `data_truncated=false`, `analysis_ms=9.0 ms`.
- **Result (`6d0c666`):** **6/6** spaces matched in both Pass A and Pass B (blind: 3 texts + 19 block attributes stripped); **4/4** doors; **12** columns; **21** cut walls; **22** fixtures.

---

## 3. Corpus-B (Independent Multi-Floor Residential DWG, `UCS != WCS`) — ID-Indexed Reconciliation (`RunID=20261228_124703`)

Every reference space across all 4 floors has a unique ID (`GT-TRET-01..06`, `GT-LAU1-01..11`, `GT-LAU2-01..11`, `GT-THUONG-01..09`; total **37 reference objects**). **Built-in wardrobes (`Tủ áo`) are strictly excluded from reference rooms and filtered out of `spaces` into `VatDung` (`4` wardrobe niches filtered across the 4 floors).**

### 3.1. Summary by Floor (Exact 1-to-1 Match vs Merge vs Split vs Miss vs Extra)

| Floor (`Corpus-B`) | Ref IDs (Prelim.) | Match 1-to-1 | Merge Error (IDs / Groups) | Merge Flagged as Conflict | Split Error | Miss Error | Extra / FP | Wardrobes Moved to `VatDung` |
|---|---:|---:|---|---:|---:|---:|---:|---:|
| **Ground Floor (`GT-TRET-01..06`)** | 6 | **4** (`WC01`, `Rear Yard`, `Living`, `Garage` — all 4 matched in Pass A & Pass B blind!) | 2 IDs / 1 group (`Kitchen+Dining` + open `Stair Hall`) | 0 | **0** | **0** | **0** | 1 |
| **Level 1 (`GT-LAU1-01..11`)** | 11 | **10** *(ALL 4 wet rooms `WC03`, `Bath03`, `WC02`, `Bath02` cleanly separated from `Bed1` & `Bed2`!)* | **0** | 0 | **0** | **1** (`GT-LAU1-06` stair shaft) | **0** | 1 |
| **Level 2 (`GT-LAU2-01..11`)** | 11 | **6** *(`WC04`, `Bath04`, `WC-Spare`, `Laundry`, `Balc-L`, `Balc-R` — all 6 matched in Pass A & Pass B blind!)* | 5 IDs / 2 groups (`Bed3 + Stair/Hall`; `Flex + Worship` across 1-line glass `VK5`) | 0 | **0** | **0** | **0** | 0 |
| **Roof / Master Level (`GT-THUONG-01..09`)** | 9 | **6** (`Balc VK6`, `Massage`, `Bath`, `WC 1.40 m² +0.0%`, `Dressing`, `Roof Garden 17.11 m²`) | 2 IDs / 1 group (`Master Bed` + `Glass Void`) | **1 (`Vùng gộp / cần kiểm tra`!)** | **0** | **1** (`GT-THUONG-04` open `Lavabo` zone) | **1** (`0.86 m²` corner pocket `K2`) | **2** (`0.95 m²` closets excluded from rooms!) |
| **TOTAL (4 Floors)** | **37** | **26 / 37 (70.3%)** | **9 IDs (4 groups)** | **1** | **0** | **2** | **1** | **4** |

### 3.2. Selected Per-ID Area & Dimension Verification Highlights (`6d0c666`)
- **Mirrored Swing Doors Fixed (True OBB via Arbitrary Axis Algorithm):** `WC` doors `OP-02` & `OP-06` now measure exact **`800 × 780 mm`** (previously distorted to `1400 mm`); bedroom doors `OP-03` & `OP-05` now measure exact **`1003 × 910 mm`** (previously `1634 mm`); 45°-rotated corner slider `Đ4` remains exact **`2550 × 472 mm`**.
- **Room–WC Separation (`Level 1` & `Level 2`):**
  - `GT-LAU1-03` Bedroom 1: `14.52` vs `13.80 m²` (`+5.2%`) | `GT-LAU1-04` WC03: `1.78` vs `2.31 m²` (`-22.9%`, vanities/counter offset) | `GT-LAU1-05` Bath03: `1.04` vs `1.08 m²` (`-3.7%`).
  - `GT-LAU1-10` Bedroom 2: `20.00` vs `19.86 m²` (`+0.7%`) | `GT-LAU1-08` WC02: `3.03` vs `3.14 m²` (`-3.5%`) | `GT-LAU1-09` Bath02: `1.58` vs `1.62 m²` (`-2.5%`).
  - `GT-LAU2-07` WC-Spare: `1.91` vs `2.15 m²` (`-11.2%`) | `GT-LAU2-08` Laundry: `0.92` vs `0.96 m²` (`-4.2%`, `mgiat` FP fixed — matches Pass A & Pass B blind!).
- **Roof Level Taxonomy & Conflict Guard:**
  - `GT-THUONG-05` WC: `1.40` vs `1.40 m²` (`+0.0%`, Pass A & Pass B blind OK).
  - `GT-THUONG-02` Massage: `3.34` vs `3.40 m²` (`-1.8%`, Pass A & Pass B blind OK).
  - `GT-THUONG-06` Dressing: `2.90` vs `2.95 m²` (`-1.7%`, dressing-stool WC FP fixed!).
  - `GT-THUONG-09` Roof Garden: `17.11` vs `14.50 m²` (`+18.0%`, Pass A & Pass B blind OK).
  - `GT-THUONG-07 + GT-THUONG-08` (`SP-07 = 19.67 m²`): merged across 1-line glass wall → automatically flagged **`SpaceCategory::MergedNeedsReview` (`Vùng gộp / cần kiểm tra`)** and excluded from confirmed quantities!
  - Both `0.95 m²` built-in wardrobes moved to `VatDung` (`FIX-28`, `FIX-29`) and excluded from `Phong`.

---

## 4. Direct-vs-Estimated & Zone-vs-Finish Excel Verification (Live Microsoft Excel 16.0 `COM`)

`scripts/export_takeoff_excel.py` enforces strict accounting separation:
1. **`Phong` (Zone Area — strictly NOT Finish Area):** Records `Phân loại không gian` (`Phòng` / `Vùng chức năng` / `Ban công / Sân` / `Ô thang` / `Vùng gộp / cần kiểm tra`) and `Tính chất đại lượng` (`Đo trực tiếp` vs `Ước lượng (lưới 25mm)` vs `Ước lượng (ranh mở)`). Formula `L = IF(AND(K="Đã xác nhận",G="Đo trực tiếp",F<>"Vùng gộp / cần kiểm tra",ISNUMBER(H)),H,"")` blocks EVERY estimated or conflict row from entering confirmed totals.
2. **`Tuong_HoanThien` (Finish Area strictly separated from Zone Reference Area):**
   - Column `H` (`DT mặt bằng / Phân khu tham khảo`) is NEVER auto-copied into finish quantities!
   - Column `I` (`DT hoàn thiện thực đo`) starts **blank**; finish formula `O = IF(AND(P="Đã xác nhận",E="Đo trực tiếp",LEN(TRIM(L))>0,ISNUMBER(I)),I,"")` rejects both blank `I` and any `Ước lượng*` row.
   - Wall opening deduction `K` starts **blank** and **never defaults to `0`**.
   - All subtotals are separated by category and unit via `SUMIFS` (`Tường m³`, `Cột m³`, `Hoàn thiện sàn m²`).

### Live Microsoft Excel 16.0 (`COM`) Round-Trip Results (Kept in Separate `excel_recalc_test/` Copy)
- **Initial untouched state (from single-run `s2_lau1_pass_a_takeoff.xlsx`):** `Phong_m2 = 0`, `Wall_m3 = 0`, `Col_m3 = 0`, `FloorFinish_m2 = 0`.
- **After entering test inputs, `CalculateFullRebuild()`, Save, Close, and Re-Open in a fresh Excel 16.0 process:**
  - `Phong` Row 3 (`Status = "Đã xác nhận"`, kept `"Ước lượng (lưới 25mm)"`): **`""` (BLOCKED — estimated value did NOT enter confirmed total!)**.
  - `Phong` Row 4 (`Status = "Đã xác nhận"`, `"Đo trực tiếp"`): **`3.57 m²`**; Total = **`3.57 m²`**.
  - `Cua` Row 3 (blank height, confirmed): **`""`**; Row 4 (`H = 2200 mm`, confirmed): **`1.7591 m²`**.
  - `Tuong_HoanThien`:
    - `Wall-1` (`H = 3.6`, `K = 0` explicit, confirmed) → **`0.2376 m³`**.
    - `Wall-2` (`H = 3.6`, **`K = BLANK`**, confirmed) → **`""` (did NOT default to 0!)**.
    - `Wall-3` (`H = 3.6`, `K = 1.8`, confirmed) → **`1.008 m³`** → `SubTotal_Wall_m3 = 1.2456 m³`.
    - `Col-1` (`H = 3.6`, confirmed) → **`0.144 m³`** → `SubTotal_Col_m3 = 0.144 m³`.
    - `Finish-1` (material entered + confirmed, kept `"Ước lượng (lưới 25mm)"` & blank `I`) → **`""` (BLOCKED — zone area did NOT leak into finish area!)**.
    - `Finish-2` (`"Đo trực tiếp"`, direct finish area `I = 12.35 m²`, material entered, confirmed) → **`12.35 m²`** → `SubTotal_Floor_m2 = 12.35 m²`.

---

## 5. Remaining Known Alpha Limitations (`v0.3.0-alpha`)
1. **Stair shafts & open-plan stair transitions:** Level 1 stair shaft (`GT-LAU1-06`) is missed due to stair-well inner handrail opening; Ground Floor `Kitchen+Dining` merges into the adjacent open stair landing (`SP-03`), and Level 2 `Bed3` merges across the hall doorway (`SP-01`).
2. **Single-line glass partitions drawn on non-glazing layers:** `VK5` (`Flex` vs `Worship` on Level 2) and the Roof Level `Master Bed` glass partition (`SP-07`, which is now honestly flagged in red as `Vùng gộp / cần kiểm tra`) still require either explicit glazing-layer metadata or interactive boundary confirmation.
3. **Open `Lavabo` transition zone (`GT-THUONG-04`):** Because the open corridor between `Massage` and `Dressing` has an open glass-rail side, it was not closed as an isolated cell.
4. **Pass A vs Pass B space-index alignment:** On Level 1, 1 tiny unlabeled exterior pocket (`0.99 m²`) shifts `SP-xx` numbering between Pass A (`10` spaces) and Pass B (`9` spaces); future evaluation should match Pass B directly by centroid/IoU rather than `SP-xx` string ID.

See anonymized live log: [docs/logs/v0.3.0-alpha-live-autocad-2026.log](file:///j:/My%20Drive/CONG%20VIEC/ANTIGRAVITY_CTY/MCP_AutoCAD/docs/logs/v0.3.0-alpha-live-autocad-2026.log).
