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

## 4. Automated `Corpus-B` Canopy Verification & Two Negative Controls (`P0.3.5`)

On `Corpus-B`, automated 2.5D + dossier evaluation ran alongside two mandatory controls (`scorecards/p035_p043_corpus_b_audit.json`):

1. **Full Live Dossier Run:** Detects `EL25D-07` (`hidden_under_slab`) `below_slab -> EL25D-02` (`balcony`), links dossier canopy sheets (`SH-22..SH-26`), keeps unverified slope/drainage/actual sloped glass area `null` (`unknown`), and enforces `0` polygon invariant violations.
2. **Control 1 (Plan-Only — section/detail sheets removed):** Downgrades `Q3` (relation to balcony soffit) from `dossier_verified` to **`inferred` (`plan-only — requires section proof`)** and `Q4` (frame connection) to **`unknown`**. (`PASS` — never claims `dossier_verified` without section proof.)
3. **Control 2 (Injected Conflicting Elevations `SH-38 +3.45` vs `SH-35 +3.62`):** Immediately upgrades `Q3` and `Q5` to **`conflict`**, preserving `z_min_mm = null, z_max_mm = null` and listing both conflicting sheet readings. (`PASS` — never averages or silently picks one datum.)

---

## 5. Multi-Level 2.5D Findings on Untouched `Corpus-G`

On untouched 53-sheet villa `Corpus-G` (Level 2 active `T5` masked):
- **Mode 3 (Dossier without Skill):** Correctly understood all 3 vertical relations geometrically, but invented non-standard vocabulary (`directly_above`, `cuts_through`) causing strict evaluator `2.5D F1 = N/A (0/3)` and `3/25 (12.00%)` wrong inferences.
- **Mode 4 (Dossier + Skill):** Enforced standard relation taxonomy (`above`), achieving **`2.5D F1 = 66.67% (2/3, 0 direction errors)`** across `L2_BALCONY_BC01 above L1_ENTRANCE_CEILING_CP01` (Sheet 5001 `BC-01/S01/CP01`) and `L3_TERRACE above L2_MASTER_BEDROOM` (Sheet 301 `F3.1` over `F2.2`), with only 1 vocabulary mismatch (`cuts_through` vs GT `penetrates` for `L2_VOID -> L2_FLOOR_SLAB`).

---

## 6. `MCP_SketchUp` Intermediate Data Contract (Data-Only, Zero Auto-3D)

`sketchup_intermediate` exports WCS millimeter footprints, openings, and 2.5D elements with strict safety locks:
- `auto_3d_generation_enabled: false`
- `sync_implemented: false`
- Any element lacking verified `z_min_mm` and `z_max_mm` (or with status below `dossier_verified`) is marked `ready_for_3d_extrusion: false` and listed explicitly in `z_blocked_elements[]` (e.g. `5` elements blocked on `Corpus-G` resolved export).
