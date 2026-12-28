# MCP_AutoCAD v0.3.0-alpha — Architectural Recognition & Quantity Takeoff Verification Report

> **Privacy & Anonymization Notice:** All real architectural DWG corpus filenames, client names, host paths, and personal identifiers have been anonymized (`Corpus-A`, `Corpus-B`, `Corpus-C`). Private DWG copies, full visual overlays, and Excel workbooks remain strictly local outside the repository.
>
> **Ground-Truth Disclaimer:** Preliminary manual reference tables were measured directly from DWG coordinates and visual inspection, and are explicitly labeled **"preliminary cross-check — awaiting architect confirmation"**. Model confidence scores (`0.00–1.00`) are internal evidence scores and are strictly distinguished from measured precision/recall.

---

## 1. Build Provenance & Platform Status

| Item | Verified Value |
|---|---|
| **Branch** | `feat/v0.3-recognition-and-quantity-takeoff` |
| **Frozen Baseline Commit (`alpha.1`)** | `b1dadb1671aca0e4b41aab24c49f414f16bdd11a957e7003905a9b38c3355993` (`b1dadb1`, `tree=clean`) |
| **Post-Diagnostic Commit (`alpha.2`)** | `cd06ed574b3c392e79052a0d8938acf60f669d2342f5bdaf7ed3db7ca5c96a50` (`cd06ed5`, `tree=clean`) |
| **Rust MCP Server (`autocad-mcp-server.exe`)** | `v0.3.0-alpha.1` (`37` MCP tools) — SHA-256 `CD50B0DCAF069366E11B187426260B82F93E35C5A0FF36FCFD9EB73AFD1BAE51` |
| **C# AutoCAD Bridge (`AutoCadMcpBridge.dll`)** | `v0.3.0-alpha.1` — SHA-256 `4EACB19ECFD36740275761213ACA57B8DCCFBE7113FDCA1943DF6F94930E3DF3` |
| **Live AutoCAD Runtime** | Autodesk AutoCAD 2026 (`25.1.0.0`, isolated Named Pipe, `simulated=false`) |
| **Upstream PRs** | `PR #5` (`v0.2.4`) OPEN & CI GREEN; `Skill_autocad #1` intentionally kept **DRAFT** |

### Test Execution Separation
- **Live AutoCAD 2026 (`simulated=false`):** Scoped `recognize_architectural_plan` (Pass A, Pass B blind, Pass B-Strict) across 3 real architectural DWG corpora; native AutoCAD `create_tables` (`AcDbTable`) creation, `inspect_entities` read-back, `save_drawing`, fresh AutoCAD re-open persistence verification, `capture_view`, and `rollback_operations`.
- **Automated Rust Tests (Simulated / Unit / Integration):** `49/49` PASS (`cargo test --workspace`), including `crates/recognition` blind-mode & empty-room abstention tests and `v030_recognition_and_tables_tests.rs` (`create_tables` + rollback + validation + Pass A vs Pass B).
- **Not Yet Automated / Out of Scope:** Cross-file fusion (merging plan + door schedule + elevation/section DWGs), layer-agnostic wall-pair extraction, and ModelSpace exploded staircase clustering.

---

## 2. Corpus-A (Schematic Townhouse — Floor 1, Option 1) Results

- **Scope:** WCS window `X=[162000..184000], Y=[46000..52000]`, `INSUNITS=millimeters`, `UCS=WCS`, `105` top-level entities, `2,217` expanded block entities, `data_truncated=false`.
- **Reference Status:** Preliminary cross-check — awaiting architect confirmation.

### 2.1. Category Metrics (Corpus-A, Floor 1 Option 1)

| Category | Reference (Prelim.) | True Positive | False Positive | False Negative | Unclassified | Precision | Recall |
|---|---:|---:|---:|---:|---:|---:|---:|
| **Room Boundaries** | 6 | 6 | 0 | 0 | 0 | 100.0% | 100.0% |
| **Room Function — Pass A (Full DWG)** | 6 | 6 | 0 | 0 | 0 | 100.0% | 100.0% |
| **Room Function — Pass B (Blind: 0 texts, 0 attrs)** | 6 | 6 | 0 | 0 | 0 | 100.0% | 100.0% |
| **Room Function — Pass B-Strict (Blind + 0 block names)** | 6 | 6 | 0 | 0 | 0 | 100.0% | 100.0% |
| **Doors / Gates (`OP-01..04`)** | 4 | 4 | 0 | 0 | 0 | 100.0% | 100.0% |
| **Structural Columns (`COL-01..10`)** | 10 | 10 | 0 | 0 | 0 | 100.0% | 100.0% |
| **Fixtures & Equipment (`FIX-01..26`)** | 26 | 25 | 0 | 0 | 1 | 100.0% | 96.2% |

### 2.2. Manual vs AI Area Cross-Check (Corpus-A, Floor 1 Option 1)

| Space ID | Boundary Type | Preliminary Manual Area (m²) | AI Area (m²) | Deviation (m²) | Deviation (%) | Pass B Function (No Labels) | Pass B Model Confidence |
|---|---|---:|---:|---:|---:|---|---:|
| `SP-01` | Wall-enclosed | 10.64 | 10.57 | -0.07 | -0.7% | Front Yard | 0.82 |
| `SP-02` | Open-plan bay *(flagged)* | 18.62 | 18.29 | -0.33 | -1.8% | Living Room | 0.95 |
| `SP-03` | Open-plan bay *(flagged)* | 20.14 | 20.06 | -0.08 | -0.4% | Stair / Elevator Lobby | 0.95 |
| `SP-04` | Open-plan bay *(flagged)* | 16.05 | 15.87 | -0.18 | -1.1% | Kitchen & Dining | 0.96 |
| `SP-05` | Wall-enclosed | 1.34 | 1.24 | -0.10 | -7.5% | WC / Bathroom | 0.88 |
| `SP-06` | Wall-enclosed | 4.74 | 4.63 | -0.11 | -2.3% | Rear Yard / Lightwell | 0.82 |
| **TOTAL** | — | **71.53** | **70.66** | **-0.87** | **-1.2%** | **6/6 matched** | — |

---

## 3. Unseen Generalization Test — Corpus-B (Independent Multi-Floor Firm DWG)

Corpus-B was produced by an independent design office with `UCS != WCS`, negative WCS coordinates, 5 stacked floors in ModelSpace, completely different layer conventions (`NCUA`, `NETCAT`, `CHITIET`, `LAYER5`, `FURNITURE`, `BEP`, `HATCH-TREE`), and windows/sliding doors drafted as raw `LINE`/`POLYLINE` segments rather than `BlockReference`s.

### 3.1. Frozen Zero-Shot Baseline (`b1dadb1`, zero prior inspection)
- **Ground Floor:** `0/5` room boundaries (`0%` recall) because raw `NCUA` glazing/door polylines were not rasterized as enclosure barriers; `2/5` doors (only block doors); `9 TP / 4 FP` on block fixtures (`rug fringe -> staircase`, `dining -> sofa`, `4-burner stove on BEP -> greenery`, `shower valve -> toilet`).
- **Level 1:** `0/6` room boundaries (`0%` recall); `4 TP / 3 FP` openings (3 bed blocks with quarter-circle duvet arcs matched the `480..1350 mm` door swing arc detector!); `8 TP / 3 FP / 6 Unclassified` fixtures.

### 3.2. After Universal Barrier & Fixture Fixes (`cd06ed5`)
- **Ground Floor:** `1/5` room boundaries (`SP-01 Living Room = 19.52 m²`, correct in BOTH Pass A and Pass B blind `conf=0.87`); **`13 TP / 0 FP`** on block fixtures (all 4 zero-shot FPs resolved); 4 rooms remain open because exterior perimeter walls sit on `CHITIET`/`LAYER5`/`0` rather than `NETCAT`.
- **Level 1:** `3/6` partial enclosed pockets detected (`3.36 m²`, `2.38 m²`, `1.44 m²`); Pass B properly **abstained (`chua_xac_dinh`, `conf=0.00`)** on all 3 rather than hallucinating; `10 TP / 0 FP / 6 Unclassified` on fixtures; `3` bed blocks still captured by swing-arc door rule before bed rule.
- **Level 2 (Fresh Unseen Floor — never inspected before `cd06ed5`):** `0/5` room boundaries (same non-`NETCAT` perimeter wall layer limitation); `7 TP / 1 FP` (`washing machine -> greenery`) / `6 Unclassified` fixtures; `4 TP / 2 FP` openings.

---

## 4. Large-Drawing Scope, Truncation & Native `AcDbTable` Verification

- **Corpus-C (`28 MB`, `37,833` ModelSpace entities):** Full-ModelSpace recognition with `max_entities=2000` returned `data_truncated=true` with explicit warnings covering both `max_entities` and the `25,000` expanded-block bridge cap, and logged `NC-001 (partial_coverage, HIGH)` in `Can_XacNhan`. `detect_drawing_clusters` separated `9` drawing clusters cleanly (`truncated=false`).
- **Native AutoCAD `AcDbTable` (`create_tables`):** Created real `Autodesk.AutoCAD.DatabaseServices.Table` (`handle=EB17`, `8 rows × 6 cols`) on live AutoCAD 2026, verified via `inspect_entities` (`entity_type="table"`), saved to copy DWG, re-opened in a fresh AutoCAD 2026 process (`REOPENED AcDbTable COUNT=1`, cell text intact), and verified `rollback_operations` (`erased_created_handles=["EB17"], missing_after=1`).
- **6-Sheet Excel Export (`scripts/export_takeoff_excel.py`):** Validated all 6 OOXML `.xlsx` workbooks (`Phong`, `Cua`, `VatDung`, `Tuong_HoanThien`, `Can_XacNhan`, `Nguon_QuyTac`) with `32–43` live Excel formulas (`SUM`, `SUMIF`, `IF(ISNUMBER(...))`), blank missing parameters (wall heights, opening deductions, finish materials), and accompanying UTF-8 CSV + JSON outputs.
- **Bug Caught & Fixed During Testing:** `crates/geometry-core/src/vn_text.rs` previously included Latin-1 Vietnamese letters (`á, â, ã, ù`) in `tcvn_markers`, corrupting valid Unicode strings like `"Mã phòng"` into `"Mó phũng"`. Restricted `tcvn_markers` to TCVN3-exclusive symbols only and verified with `v030_recognition_and_tables_tests.rs`.

---

## 5. Known Limitations & `v0.3.1` Priorities

1. **Layer-agnostic wall detection (P0):** Replace cut-wall layer heuristics with geometric parallel-line wall-pair extraction (`90–320 mm` spacing) to close rooms regardless of CAD firm layer naming (`LAYER5`, `CHITIET`, `0`).
2. **Furniture-layer precedence over swing-arc detection (P0):** Exclude `FURNITURE` layers from door swing-arc classification so beds with curved duvet arcs are never misclassified as doors.
3. **Exploded ModelSpace stairs & furniture clustering (P1):** Detect parallel stair treads and multi-primitive exploded beds directly in ModelSpace, not only inside `BlockReference`s.
4. **Cross-file takeoff fusion (P1):** Link floor plans with separate door schedules and section DWGs to supply wall heights and door heights without manual assumptions.

See anonymized live log: [docs/logs/v0.3.0-alpha-live-autocad-2026.log](file:///j:/My%20Drive/CONG%20VIEC/ANTIGRAVITY_CTY/MCP_AutoCAD/docs/logs/v0.3.0-alpha-live-autocad-2026.log).
