# Measurement Accuracy & Reconciliation Standards (`v0.3.0-alpha.11.1`)

Every numeric value emitted by `MCP_AutoCAD` is tagged with its exact measurement basis so estimates, heuristic bounds, and missing dimensions are never silently conflated with direct CAD measurements or admitted into confirmed BOQ totals.

---

## 1. Measurement Basis Taxonomy (`MeasurementKind` & `AccuracyTier`)

| Tag | Meaning | Eligible for Confirmed Excel BOQ? |
|---|---|---|
| `direct_measurement` / `exact_analytic` / `exact_native` | Analytical curve/polyline length, exact native `HATCH` area, or verified block frame dimension | Yes — **only after** required missing 2D inputs (e.g. height, opening deduction) & architect approval |
| `grid_estimate` / `open_boundary_estimate` | Space polygon reconstructed via raster/wall-face closure | **No** — requires verified replacement measurement or boundary approval |
| `bounded_approximation` / `convex_hull_fallback_over_open_members` | Convex envelope over open structural linework (e.g. `SteelFrame`) or stair tread union | **No** — labeled `inferred` / reference only |
| `heuristic_estimate` | Single-line wall (`thickness = null`), stepped multi-vertex wall length/thickness, or rough opening gap | **No** — routed to `Can_XacNhan` |
| `unknown` / `null` | Missing Z elevation, missing door height, missing roof slope, or quarantined duplicate/overlap | **No** — strictly left blank/`null` (zero fabricated defaults) |

---

## 2. Separated Door Metrics (`DoorMetrics` — P0.2 / P0.5.3)

| Field | Definition | Non-Conflation Guarantee |
|---|---|---|
| `opening_width_mm` | Structural wall opening / rough clear span | Measured from jambs or wall break — never from face-mounted slider track width (`Corpus-D` `OP-03 = 1200 mm` vs `1800 mm` block bbox) |
| `clear_width_mm` | Usable clear passage width inside jambs | Kept `null` if jamb inset cannot be verified |
| `leaf_width_mm` | Single door leaf width | Measured from swing arc radius or panel geometry |
| `frame_depth_mm` | Actual frame/jamb profile depth | **Never** substituted with swing-arc bbox (`Corpus-C` 6× `780 mm` doors = `100.0 mm`, `0` `780 mm` errors), **never** substituted with sliding-arrow bbox (`Corpus-F` `1636E3`/`1639A2` = `70.0 mm` vs `190 mm` bbox), and **never** defaulted to `host_wall_thickness_mm` (`Corpus-E` `D2`: `frame_depth = null`, `host_wall = 265.0 / 259.1 mm`) |
| `host_wall_thickness_mm` | Adjacent host masonry/partition wall thickness | Reported in its own dedicated column |
| `block_bbox_width_mm × depth_mm` | Raw block bounding box for visual reference | Kept strictly separate from architectural dimensions |

---

## 3. `Corpus-B` Glass Canopy 6-Number Reconciliation (`P0.4.3`)

In `alpha.11`, six distinct areas appeared across plans, detail sheets, and 2.5D outputs without an explicit reconciliation table. In `v0.3.0-alpha.11.1`, every number is explicitly reconciled by scope, layer, and computation method:

| # | Area (`m²`) | Object & Scope | Source Sheet / Handle | Method & Accuracy | Reconciled Relationship |
|---|---:|---|---|---|---|
| **1** | **`8.497`** | Exposed glass canopy visible on Floor 1 plan (`EL25D-05`) | Floor 1 `11146F4E` | `exact_boundary_polyline_analytic` (`exact_analytic`) | Exposed portion outside Floor 1 balcony overhang (`10.839 - 2.342 ≈ 8.497 m²`) |
| **2** | **`8.491`** | Exact XY overlap `EL25D-05 (glass) ∩ EL25D-07 (steel frame)` | Floor 1 `11146F4E ∩ 11146F45` | Exact polygon clipping (`observed`) | Fixes `alpha.11` `8.555 > 8.497` bbox violation (`8.491 <= 8.497`, `0` violations) |
| **3** | **`10.839`** | Full projected glass panel plan area (exposed + concealed under balcony) | Canopy Glass Plan `SH-37` (`15159F77`) | Native closed boundary / `AR-RROOF` (`dossier_verified`) | `8.497 m²` exposed + `~2.342 m²` concealed beneath balcony slab (`actual sloped area = null`, missing slope) |
| **4** | **`11.347`** | Full projected steel frame footprint on Canopy Frame Plan | Canopy Frame Plan `SH-36` (`15159F99`) | Closed frame perimeter (`dossier_verified`) | Exceeds glass `10.839 m²` by `0.509 m²` (`500 mm` glass recess along Axis B) |
| **5** | **`14.939`** | Floor 1 raw 2.5D convex-hull envelope over open hidden steel bars (`EL25D-07`) | Floor 1 `11146F45..92AC` | **`convex_hull_fallback_over_open_members` (`inferred`)** | Intentionally larger than true closed L-frame `11.347 m²` because convex hull spans the chamfered exterior cutout; **explicitly blocked from BOQ** |
| **6** | **`3.402`** | Exact XY overlap `EL25D-02 (balcony 7.017 m²) ∩ EL25D-07 (steel frame)` | Floor 1 `11146B86 ∩ 11146F45` | Exact polygon clipping (`observed` XY, `inferred` Z) | Quantifies concealed under-slab overhang zone (`<= 7.017 m²` invariant holds) |

---

## 4. `Corpus-E` Door `D2` 6-vs-2 Multi-Floor Reconciliation (`P0.4.4`)

| Scope | Physical Units (`D2`, `3600 mm` 4-leaf folding door) | Source Provenance | Explanation |
|---|---:|---|---|
| **Active Floor 2 Plan (`SH-07`)** | **`2` units** (`8` leaves total) | `OP-09` (`404F22:1B28`, `w=3600 mm`), `OP-27` (`404F22:1B29`, `w=3600 mm`) | Exact count on Floor 2 (`0` missed units on Floor 2) |
| **Project-Wide Door Schedule (All Floors)** | **`6` units** across all levels | Sibling Door Detail DWG `#19` (`26009:2600A`, `39DDC:39DD5`) + Ground Floor (`412AF5`) & sibling levels | Project-wide schedule aggregates Ground + upper floors; reconciling scope prevents double-counting or false "4 missing Floor-2 doors" claims |

---

## 5. Non-Fabrication, WCS Z-Datum Separation & Net Finish-Face Governance (`r2`)

- **Zero fabricated Z elevations:** Across all `Corpus-B..G` live runs (`r1` and `r2`), missing `z_min_mm`, `z_max_mm`, roof slope, WC floor drop, and 2D door height remain strictly `null` / blank (`0` assumed `-30/-50 mm` WC drops without section/detail proof).
- **Relative sill vs WCS Z separation (`P0.2` in `r2`):** `sync_resolved_model.py` never copies relative sill heights (`500 mm`) into WCS Z and never double-adds floor FFL onto already-absolute WCS Z openings (`P02-01..P02-06` PASS). On `Corpus-G r2`: bedroom windows resolve to WCS `[5000..6700]` (`+4500 + 500`), verified `-20 mm` WC windows resolve to `[4980..6680]` (`+4480 + 500`), while split-level `DR-03` (`+4500` vs `+4450`), void window `WD-08`, unverified `5CD`, and `L2_VOID` stay strictly `z_blocked` (`7` ready + `16` blocked == `23` total, `100%` accounting invariant).
- **Provisional Net Finish-Face vs Gross Axis-Bay Boundaries (`Corpus-G` §2):** Independent vector audit against Sheet 202 inner plaster faces and Sheet 232 tile hatches (`BA:907` Front WC `7.01 m²`, `BA:895` Rear WC `5.77 m²`, `442/4AC` Balcony `3.25 m²`, `PN01` `23.56 m²`, `PN02` `22.48 m²`, `SH02` `16.16 m²` = `7.65` landing + `8.37` stair, `VOID` `13.03 m²`) proved `r1`'s `0.7253` IoU stemmed from coarse rectangular axis-bay GT boxes (`WC2 = 11.55 m²` wrongly absorbing `4.53 m²` bedroom vestibule `BE:B80`). Against independent net finish faces, `r1` Mode 4 IoU rises to `0.9612` and `r2` Mode 4 reaches `0.9803` — while keeping `ground_truth_status = provisional_ground_truth_net_finish_awaiting_architect_confirmation` and `boq_release_allowed = false` until licensed architect sign-off.
- **Excel error guards & 3-way parity:** Negative inputs, non-positive heights (`<= 0`), blank opening deductions, and opening deductions exceeding wall area trigger explicit `"LỖI: ..."` formula blocks rather than silent `MAX(0, ...)` clamping. Unified `format_door_mark_display` + ID-based `--verify-excel` passed `3/3` real DWGs (`Corpus-B`, `Corpus-F`, `Corpus-G r2`: `exit_code = 0`, `sync_pass = True`, `governance_pass = True`).
