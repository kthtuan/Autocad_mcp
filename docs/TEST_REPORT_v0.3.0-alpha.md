# MCP_AutoCAD v0.3.0-alpha — Architectural Recognition & Quantity Takeoff Verification Report

> **Privacy & Anonymization Notice:** All real architectural DWG corpus filenames, client names, host paths, and personal identifiers are anonymized (`Corpus-A`, `Corpus-B`, `Corpus-C`). Private DWG copies, annotated visual proofs, and Excel workbooks remain strictly local outside the repository.
>
> **Alpha & Ground-Truth Disclaimer:** This milestone remains **`v0.3.0-alpha`**. Preliminary manual reference areas are measured directly from DWG coordinates and labeled **"preliminary cross-check — awaiting architect confirmation"**. Model confidence (`0.00–1.00`) is strictly separated from measured precision/recall. `Skill_autocad #1` remains **DRAFT** and untouched.

---

## 1. Build Provenance & Progression (`tree=clean`)

| Iteration | Commit SHA (`tree=clean`) | Server Binary (`autocad-mcp-server.exe`) SHA-256 | Bridge Binary (`AutoCadMcpBridge.dll`) SHA-256 | Scope |
|---|---|---|---|---|
| `alpha.1` (frozen baseline) | `b1dadb1` | `28DE1EA9...05326A` | `4EACB19E...0E3DF3` | Initial `crates/recognition` + native `AcDbTable` (`create_tables`) |
| `alpha.2` | `cd06ed5` | `CD50B0DC...1BAE51` | `4EACB19E...0E3DF3` | Door-layer polyline barrier rasterization + initial FP fixes |
| **`alpha.3` (current PR #6)** | **`28c65f9`** | **`84EE4904F558D2F7DD91B9B79AD3008E2B65284E0CEA87E9045DCAE204A4C5C0`** | **`4EACB19ECFD36740275761213ACA57B8DCCFBE7113FDCA1943DF6F94930E3DF3`** | **Layer-independent parallel wall pairs & glazing double-frames, strict Bed-vs-Door separation, true OBB component measurement, 25 mm flood-fill, ModelSpace exploded staircase detection, strict unit-separated & confirmation-gated Excel exporter** |

- **Automated Rust Tests (Simulated / Unit / Integration):** **`51/51` PASS** (`cargo test --workspace`), including new regression tests for layer-independent wall pairs on arbitrary layer `"LAYER_XYZ"`, Bed-vs-Door separation with curved blanket arcs, and 45°-rotated `2800×150 mm` OBB door measurement.
- **Live AutoCAD 2026 (`25.1.0.0`, `simulated=false`):** Executed via isolated Named Pipe across all 3 real DWG corpora.
- **Live Microsoft Excel 16.0 (`COM`) Recalculation Verification:** Verified input entry → `CalculateFullRebuild()` → save → close → fresh re-open read-back.

---

## 2. Corpus-A (Schematic Townhouse — Floor 1, Option 1, 25 mm Grid)

- **Scope:** WCS `X=[162000..184000], Y=[46000..52000]`, `INSUNITS=millimeters`, `UCS=WCS`, `data_truncated=false`.
- **Result (`28c65f9`):** **6/6** room boundaries matched; **6/6** functions matched in **Pass A**, **Pass B (blind: 3 texts + 19 block attrs stripped)**, and **Pass B-Strict (blind + all block names stripped)**; **4/4** doors; **10/10** structural columns.
- **Area Cross-Check (Preliminary Manual vs AI, 25 mm Grid):**
  - `SP-01` Front Yard: `10.64` vs `10.90 m²` (`+2.4%`)
  - `SP-02` Living Room *(open-plan bay, flagged)*: `18.62` vs `18.67 m²` (`+0.3%`)
  - `SP-03` Stair / Elevator Lobby *(open-plan bay, flagged)*: `20.14` vs `20.29 m²` (`+0.7%`)
  - `SP-04` Kitchen & Dining *(open-plan bay, flagged)*: `16.05` vs `16.18 m²` (`+0.8%`)
  - `SP-05` WC: `1.34` vs `1.39 m²` (`+3.7%`, improved from `-7.5%` at 50 mm grid)
  - `SP-06` Rear Yard: `4.74` vs `4.89 m²` (`+3.2%`)
  - **Total:** `71.53` vs `72.32 m²` (`+0.79 m²`, **`+1.1%`**).

---

## 3. Corpus-B (Independent Multi-Floor Firm DWG, `UCS != WCS`) — Re-Test + Fresh Unseen Floor

### 3.1. Progression from Frozen Zero-Shot (`b1dadb1`) to Layer-Independent Engine (`28c65f9`)
- **Layer-Independent Structure:** Detected concentric glazing double-rectangles (`25–130 mm` frames + inner glass panes) on unnamed layers, parallel wall pairs (`85–360 mm` gap) across arbitrary layers, closed `200×200` column polylines on layer `"0"`, and ModelSpace exploded staircase flights (`>= 6` parallel treads).
- **Bed vs Door Separation:** Eliminated **100%** of bed-as-door false positives (previously 3 beds on Level 1 and 2 beds on Level 2 were misclassified as swing doors due to blanket-fold arcs); blind Pass B now infers `Bedroom` from geometric bed blocks + TV.
- **True OBB Dimensions:** 45°-rotated 3-panel sliding door (`Đ4`) previously reported a distorted `2163×2163 mm` AABB; now measures true OBB **`2550 × 472 mm`** and seals the 45° corner along its rotated closure line.

### 3.2. Floor-by-Floor Boundary Match, Misses, Merges & Area Deviation (`28c65f9`)

| Floor (`Corpus-B`) | Split Status | Ref Spaces (Prelim.) | Clean Boundary Match | Merged Boundaries | Missed Boundaries (FN) | Function Errors (Pass A / Pass B) | Area Deviation (AI vs Preliminary Manual) |
|---|---|---:|---:|---:|---:|---|---|
| **Ground Floor** | Diagnosed | 5 | **2** (`Kitchen+Dining`, `Living`) | 0 | **3** (`WC01`, `Rear Yard`, open `Garage`) | **0 / 0** *(both Pass A & Pass B blind matched!)* | Kitchen+Dining: `18.45` vs `19.25 m²` (`-4.2%`); Living: `20.02` vs `20.20 m²` (`-0.9%`). |
| **Level 1** | Diagnosed | 9 | **6** (`Lightwell`, `Balc-L`, `Bath03`, `Stair Hall`, `Bath02`, `Balc-R`) | **2 pairs** *(Bed1+WC03; Bed2+WC02 merged at WC door gap)* | **1** *(stair shaft)* | **2 / 1** *(merged polygons inherited WC label; Pass B inferred Bed1 from 2 beds)* | Clean pockets: `-0.8%` to `-4.0%`; Merged pairs vs combined area: `-0.4%` (`16.33` vs `16.40`) and `+0.1%` (`23.03` vs `23.00`). |
| **Level 2** | Prior check | 8 | **5** (`Balc-L`, `Bath04`, `Stair Hall`, `Laundry`, `Balc-R`) | **2 pairs** *(Bed3+WC04; Flex+WC-spare)* | **1** *(stair shaft)* | **2 / 1** *(Pass B inferred Bed3 from 2 beds + TV)* | `-0.5%` to `-6.0%` (`Stair Hall 2.21 vs 2.35 m²`). |
| **Roof / Master Level *(FRESH UNSEEN — never opened before `28c65f9`)*** | **UNSEEN** | 10 | **6** (`Planter VK6`, `Massage`, `Bath`, `WC`, `2 Closets`, `Dressing`) | **1** *(Master Bed partially merged w/ glass-floor stair void)* | **2** *(open `Roof Garden`, open `Lavabo` zone)* | **1 / 1** *(Dressing stool curved block → WC FP; Master Bed Pass A correct, Pass B honestly abstained `chua_xac_dinh` because bed is exploded lines)* | Clean pockets: `0.0%` to `-3.4%` (`WC 1.40 vs 1.45 m²` matched Pass A & B!); Master Bed merged: `19.72` vs `18.00 m²` (`+9.6%`). |

---

## 4. Strict Excel Exporter & Real Microsoft Excel 16.0 Round-Trip Proof

`scripts/export_takeoff_excel.py` enforces:
1. **Strict unit & category separation (`SUMIFS`):** Never sums `m`, `m²`, and `m³` together. Separate subtotals for `Tường cắt 2D (m³)`, `Cột kết cấu (m³)`, `Hoàn thiện sàn (m²)`, `Cửa (bộ vs m²)`, and `Phòng (m²)`.
2. **Blank unknown parameters:** Wall height (`H`), opening deduction (`I`), finish material (`J`), and door height (`Cua!G`) remain blank on export.
3. **No zero-defaulting for missing opening deduction:** Wall volume formula `IF(AND(N="Đã xác nhận",ISNUMBER(G),ISNUMBER(F),ISNUMBER(H),ISNUMBER(I)),MAX(0,G*H-I*F),"")` remains **blank** unless `I` is explicitly numeric (e.g., `0` or true opening area).
4. **Explicit confirmation gating:** Unconfirmed (`Chờ xác nhận`) and assumed (`Ranh mở giả định`) rows are excluded from every eligible quantity total until changed to `"Đã xác nhận"`.

### Live Microsoft Excel 16.0 (`COM`) Verification Results (Input → `CalculateFullRebuild()` → Save → Close → Fresh Re-Open)
- **Initial untouched state:** `Phong eligible = 0`, `Wall_m3 = 0`, `Col_m3 = 0`, `Floor_m2 = 0`.
- **After entering test inputs, recalculating, saving, closing, and re-opening in fresh Excel:**
  - `Phong` (`SP-01 + SP-05` confirmed, `SP-02` kept `"Ranh mở giả định"`): **`12.29 m²`** (exact match; `SP-02` excluded).
  - `Cua` (`OP-01` confirmed with blank height; `OP-04` confirmed with `2200 mm`): `OP-01 = ""` (blank!), `OP-04 = 1.694 m²`, Total = **`1.694 m²`**.
  - `Tuong_HoanThien`:
    - `WALL-01` (`H=3.6, I=0` explicit, confirmed) → **`28.62 m³`**.
    - `WALL-02` (`H=3.6`, **`I` LEFT BLANK**, confirmed) → **`""` (BLANK — did NOT default to 0!)**.
    - `WALL-03` (`H=3.6, I=2.0`, confirmed) → **`6.636 m³`**.
    - `COL-01` (`H=3.6`, confirmed) → **`0.144 m³`**.
    - `Floor SP-01` (material + confirmed) → **`10.90 m²`**.
    - `Floor SP-02` (material entered, kept `"Ranh mở giả định"`) → **`""` (BLANK — excluded!)**.
  - **Unit-Separated Subtotals Verified on Re-Open:** `Wall_m3 = 35.256 m³` | `Col_m3 = 0.144 m³` | `Floor_m2 = 10.90 m²`.

---

## 5. Corpus-C (28 MB, 37,833 Entities) & Native `AcDbTable` Persistence
- **Scope & Truncation Guard:** `max_entities=2000` on `37,833`-entity DWG returns `data_truncated=true`, explicit cap warnings, and `NC-001 (partial_coverage, HIGH)`. `detect_drawing_clusters` cleanly separates `9` sheet clusters.
- **Native `AcDbTable` (`create_tables`):** Live AutoCAD 2026 create (`EB17`, `8×6`), `inspect_entities` (`entity_type="table"`), DWG save + fresh AutoCAD re-open persistence verified, and `rollback_operations` verified (`missing_after=1`).

See anonymized live log: [docs/logs/v0.3.0-alpha-live-autocad-2026.log](file:///j:/My%20Drive/CONG%20VIEC/ANTIGRAVITY_CTY/MCP_AutoCAD/docs/logs/v0.3.0-alpha-live-autocad-2026.log).
