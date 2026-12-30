# 2.5D Layered Spatial Reasoning & Cross-Drawing Alignment (`v0.3.0-alpha.11.1`)

Architectural drawings represent multi-level 3D reality on 2D orthographic planes where canopies, balconies, beams, voids, staircases, and overhead terraces overlap on the same XY coordinates at distinct vertical elevations.

---

## 1. 2.5D Data Model (`crates/project-schema/src/kts.rs`, `crates/recognition/src/spatial_25d.rs`)

Each layered component (`LayeredElement25D`) carries:
- `element_id` (display) and `persistent_id` (scan-order-independent)
- `element_type` (`glass_roof`, `canopy`, `roof_overhang`, `pergola`, `balcony`, `loggia`, `terrace`, `slab`, `beam`, `sun_louver`, `skylight_void`, `atrium_void`, `open_void`, `stair_flight`, `stair_landing`, `stair_upper_run`, `stair_lower_run`, `steel_frame`)
- `footprint_polygon` (exact 2D WCS boundary), `area_m2`, `footprint_method`, `footprint_accuracy`
- `z_min_mm`, `z_max_mm` (**strictly `null` whenever unverified by section/elevation/detail**)
- `reference_level` and `elevation_references[]` separating `finished_floor_level`, `structural_slab_level`, `slab_soffit`, `beam_soffit`, `roof_top`, `steel_frame_bottom`, and `connection_elevation`
- `projection_type` (`cut_in_plane`, `hidden_under_slab`, `visible_below_cut`, `overhead_above_cut`, `projected_outline`, `unknown`)
- `spatial_relationships[]` (`below`, `below_slab`, `above`, `supported_by`, `supports`, `covers`, `penetrates`, `overlaps_xy`) with exact polygon-clipped `xy_overlap_area_m2`
- `source_evidence[]` (DWG, sheet, handle, layer) and 6-state `verification_status`

---

## 2. Exact Polygon-Clipping Invariant (`P0.3.2`)

In `alpha.11`, bounding-box overlap approximations could violate basic set-theory invariants (notably `Corpus-B` glass `EL25D-05` `8.497 m²` reporting `ov = 8.555 m² > 8.497 m²`).

In `v0.3.0-alpha.11.1`, `spatial_25d.rs` uses exact 2D polygon clipping (`polygon_intersection_area_m2`) guaranteeing globally:

$$\text{area}(A \cap B) \le \min(\text{area}(A), \text{area}(B)) + \varepsilon$$

- **Live `Corpus-B` invariant proof (`e6ac145` clean):**
  - `EL25D-05` (glass `8.497 m²`) ∩ `EL25D-07` (steel frame `14.939 m²`) = **`8.491 m² <= 8.497 m²`** (`0` violations).
  - `EL25D-02` (balcony `7.017 m²`) ∩ `EL25D-07` (steel frame `14.939 m²`) = **`3.402 m² <= 7.017 m²`**.
  - `EL25D-03` (`1.995 m²`) ∩ `EL25D-06` (`8.340 m²`) = **`1.995 m² <= 1.995 m²`**.
  - `EL25D-04` (`2.920 m²`) ∩ `EL25D-06` (`8.340 m²`) = **`2.920 m² <= 2.920 m²`**.
- **Open-frame honesty (`P0.4.2`):** `SteelFrame` envelopes derived from open structural linework (`EL25D-06`, `EL25D-07`) explicitly declare `footprint_method = "convex_hull_fallback_over_open_members"` and `verification_status = "inferred"` — never misrepresented as exact closed CAD areas.

---

## 3. Separated 6-State Verification vs 5-State Source Search (`P1.2`)

| Verification Status (Claim Truth) | Meaning | Per-Source Search State (Audit Trail) | Meaning |
|---|---|---|---|
| `observed` | Directly measured/seen in active geometry | `not_checked` | Source not yet inspected |
| `inferred` | Reasoned from indirect evidence (e.g. `HIDDEN` lines) | `unavailable` | Source missing from accessible scope |
| `dossier_verified` | Proven across aligned sheets (grid/callout/section) | `checked_no_hit` | Inspected; no relevant data found |
| `architect_confirmed` | Explicitly signed off by architect | `found` | Relevant evidence located |
| `unknown` | Insufficient evidence after checking available sources | `not_applicable` | Datum/property does not apply (e.g. void FFL) |
| `conflict` | Multiple authoritative sources contradict each other | — | — |

---

## 4. Content-Based `Corpus-B` Canopy Verification & 4 Identical-Title Controls (`P0.3` in `r2`)

In `r1`, the automated canopy audit relied partly on sheet-title substrings (`"MẶT CẮT MÁI KÍNH"`), risked conflating distinct roofs sharing the same title, and returned `dossier_verified` on `Q3` even though `SH-24` (`KT-12`) carries only local detail dimensions (`100 / 160 / 260 / 3410 / 3994.5 mm`) and **zero absolute Z elevation tags**.

In `v0.3.0-alpha.11.1 (r2)`, the canopy audit (`run_corpus_b_p03_r2_audit.py` + `crates/recognition/src/dossier.rs`) matches sheets strictly by **steel-member spec (`150×150 a=300`, `50×100 a=757`, `100×100`, `50×50`), axis bay (`Axis A–B`), and handle-backed absolute Z datums**:

1. **Live `Corpus-B` Vector Audit (`2,077/2,077` paginated entities):**
   - Matches `SH-22 (KT-11)`, `SH-23 (KT-10)`, `SH-24 (KT-12)` while **automatically rejecting `SH-25 (KT-13 WC01, 40×80 a=620)` and `SH-26 (KT-14..16 Rooftop Axis 4–5, 40×80 a=287)`** as different roofs.
   - Honestly outputs **`Q3 = unknown`** at sheet-elevation level (`SH-24` has zero absolute Z datums; plan-only dashed hidden steel `EL25D-07` `3.402 m²` under balcony stays **`inferred`**, never `dossier_verified`!) and **`Q5 = unknown (z_min=null, z_max=null)`**.
   - Reconciles exposed glass (`8.497 m²`), `glass ∩ frame` (`8.491 m² <= 8.497 m²`), hidden frame under balcony (`3.402 m²`), and explicitly flags convex hull `14.939 m²` as `accuracy_class=inferred, is_material_area=false` vs concave frame `~11.35 m²`.
2. **4 Mandatory Identical-Title Controls (`MẶT CẮT MÁI KÍNH KHUNG SẮT 1-1 TL 1/25` — `4/4 PASS`):**
   - `Ctrl-1` (same title, verified canopy Z above balcony slab): returns **`above` / `dossier_verified`**.
   - `Ctrl-2` (same title, verified canopy Z below balcony + beam soffit): returns **`below_slab` / `dossier_verified`**, separating `FFL +3600`, `slab_soffit +3450`, and `beam_soffit +3150`.
   - `Ctrl-3` (same title, different roof WC01 / Axis 4–5 specs): **rejected → `unknown`**.
   - `Ctrl-4` (same title, missing Z elevation handles): returns **`unknown` (`null/null`)**.

---

## 5. Multi-Level 2.5D Findings on `Corpus-G` (`r1` vs `r2` Zero-Leakage `T5_strict`)

| Evaluation Run | Mode 3 (`AI+MCP+Dossier`, Skill OFF) | Mode 4 (`AI+MCP+Skill+Dossier`, Skill ON) | Key Takeaway |
|---|---|---|---|
| **`r1` (`T5`, `4b18b4d`)** | `0/3` lexical (`directly_above`, `cuts_through`), `WI = 3/25 (12.00%)` | `2/3 (66.67%)` lexical (`cuts_through` vs `penetrates`), `WI = 1/25 (4.00%)` | Revealed need for canonical 2.5D relation enum |
| **`r2` (`T5_strict`, `c798929`)** | **`0/3` lexical, `0/3` semantic**, `wrong_type_in_scope = 3`, `extra_out_of_scope = 5` (invented `directly_above_forms_soffit`, `penetrates_slab_open_to_below`, `directly_above_roof_terrace`), `WI = 4/31 (12.90%)` | **`3/3 (100%)` lexical & `3/3 (100%)` semantic**, `dir_err = 0`, `wrong_type_in_scope = 0`, `extra_out_of_scope = 3` (strict canonical `above`/`penetrates` + `xy_overlap_area_m2`), **`WI = 0/31 (0.00%)`** | Publishing canonical 2.5D enum in `Skill_autocad` eliminated `100%` of relation vocabulary drift |

---

## 6. `MCP_SketchUp` Intermediate Data Contract & P0.2 WCS Z-Datum Resolver (`r2`, Zero Auto-3D)

`sketchup_intermediate` exports WCS millimeter footprints, openings, and 2.5D elements with strict P0.2 safety invariants (`P02-01..P02-06` PASS, `auto_3d_generation_enabled: false`, `sync_implemented: false`):
- **Relative sill vs WCS Z strictly separated:** `sill_z_wcs = host_ffl_mm + relative_sill_height_mm` ONLY when host FFL is single-datum and `dossier_verified`/`architect_confirmed` (e.g. `Corpus-G` bedroom windows `+4500 + 500 = 5000..6700 mm`, verified `-20 mm` WC windows `+4480 + 500 = 4980..6680 mm`).
- **Already-absolute WCS Z never double-added:** openings carrying `z_is_absolute_wcs = true` keep their exact WCS range (`5000..6700 mm`).
- **Ambiguous, void, and unverified cases fail closed (`ready_for_3d_extrusion = false`):**
  - Split-level balcony door `DR-03` (`+4500` vs `+4450`) → `z_blocked` (`ambiguous_split_level_threshold_datum`).
  - Void-adjacent window `WD-08` (`5CB`) → `z_blocked` (`void_opening_missing_verified_sill_datum`).
  - Unverified (`inferred`) `5CD` → `z_blocked` (`opening_unverified_status:inferred`).
  - `open_void` (`L2_VOID`) → NEVER solid-extruded (`geometry_role = void_opening_cutout`, `ready_for_3d_extrusion = false`).
- **100% Accounting Invariant:** `ready_for_3d_count + z_blocked_count == objects_count` verified (`Corpus-G r2`: `7 + 16 == 23`, `accounting_invariant_ok = true`).

---

## 7. `v0.3.0-alpha.13` Upgrades: Z-Aware Matching, Stair Section Verification & Unseen Holdout `Corpus-K`

1. **Z-Aware Matching & XY-Only Vertical Guard (`P0.2`):** Stacked slabs sharing identical XY envelopes are matched by combined XY IoU + Z-interval distance + floor label (`test_alpha13_p01_p02_evaluator.py`, `10/10` PASS including `axis_swap`, `mirror_x`, `rotate_90`, `origin_shift`). Verified `above`/`below`/`supports` claims backed only by XY overlap without Z bounds or section/detail evidence are explicitly flagged (`xy_only_unsupported_vertical_claims`).
2. **Independent U/L Stair Section Verifier (`P0.3`):** `scripts/stair_section_verifier.py` (`8/8` PASS + live anonymized townhouse field diagnostic) verifies 3D stair run direction, cut-plane vs background line projection, landing heights, and riser/tread math. Automated drafting of full building elevations/sections remains **explicitly disabled** (`Skill_autocad`).
3. **Unseen Multi-Discipline Holdout `Corpus-K` (`052b4ab` / `1278a28` Frozen):**
   - Multi-story vertical stack (`Tầng 1 ±0.000`, conflicting `Tầng 2 +3.950 vs +4.100`, `Tầng 3 +7.250 vs +7.400`, `Tầng Thượng +10.550 vs +10.700`, `Tầng Mái +13.750`), front `Mái sáng` skylight canopy, 25-step U-stair, and rear `Ô thông tầng` shaft.
   - `Skill_autocad` drove clear 2.5D & elevation lift on `Corpus-K`: Blind `Mode 2` vs `Mode 1` gained `+10.53 pp` 2.5D F1 (`0` XY-only unsupported vertical claims); Full Dossier **`Mode 4` vs `Mode 3`** lifted Elevations **`80% → 100% (+20.0 pp)`** (flagging every conflicting `Tầng 2` slab datum as `status="conflict", value_mm=null`), 2.5D Elements **`4/6 → 6/6 (+19.61 pp F1)`**, and Directed 2.5D Relationships **`0/4 → 3/4 (+75.0 pp)`**.
