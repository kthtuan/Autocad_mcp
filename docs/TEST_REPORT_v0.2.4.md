# Test Report — MCP_AutoCAD v0.2.4 (Geometry Fixes, P0/P1/P2 Drafting Tools & Real Corpus Acceptance)

## 1. Build Provenance & Environment

| Field | Value |
|---|---|
| **Source Commit SHA (Clean Tree)** | `6e3a644fb6562e3af6503a16a50ba49041e34c175d564b4970971de8ce8223b7` |
| **Working Tree State at Build** | `clean` (`server_git_tree_state=clean`, `bridge_git_tree_state=clean`) |
| **AutoCAD Version** | Autodesk AutoCAD 2026 (`R25.1.164.0.0`, `.NET 8.0`) |
| **Rust Toolchain** | `rustc 1.100.1` (`x86_64-pc-windows-msvc`) |
| **.NET SDK** | `.NET 8.0.428` (`net8.0-windows`) |
| **`autocad-mcp-server.exe` SHA-256** | `36D73D50BA3B5B771858FA93DD6A848B8F7C408D946724B50C7F20431B042910` |
| **`AutoCadMcpBridge.dll` SHA-256** | `307B0E2305840B1EB77F8D4D9AA5CD327D629C280DC9CF305C7DEFA67D083A8F` |
| **Live Test Log** | [docs/logs/v0.2.4-live-autocad-2026.log](logs/v0.2.4-live-autocad-2026.log) |
| **Anonymized Real Corpus Log** | [docs/logs/v0.2.4-real-corpus-anonymized.log](logs/v0.2.4-real-corpus-anonymized.log) |

---

## 2. Verification Summary (Distinguishing Simulated vs Live AutoCAD Evidence)

| Suite | Mode | Passed | Evidence |
|---|---|---:|---|
| Rust Unit & Integration Tests (`cargo test --workspace`) | Simulated (`MockAutoCadBridge` + pure Rust geometry/validation/planner) | **44 / 44** | Includes analytical Arc peak `Y=1000`, truncation disclosure, and P0/P1/P2 tool & rollback tests (`v024_geometry_and_drafting_tests.rs`). |
| Live AutoCAD 2026 Regression Suite (`scripts/test-live-v024-geometry-and-drafting.ps1 -RequireCleanTree`) | **Live AutoCAD 2026 (`NO --mock`)** | **12 / 12** | Clean-tree provenance, 35 MCP tools, Arc `r=1000, 10°–150°` peak `Y=1000`, non-uniform + rotated + mirrored block Circle/Arc -> Ellipse (`approximate`), truncation disclosure, P0/P1/P2 drafting tools, `capture_view` PNG export, full rollback. |
| Real Architectural DWG Corpus (3 Anonymized Sources: 1 schematic, 35-DWG multi-discipline residential set, 1 large 28 MB DWG) | **Live AutoCAD 2026 (`NO --mock`)** | **All verified** | Full inventory, 8/8 architectural sheets, 15-Xref structural read-only audit, M&E unit-mismatch detection, 37,833-entity 28 MB regression + rollback. |
| End-to-End Real Architectural Acceptance Task (on Schematic Townhouse Copy, Re-opened in Fresh AutoCAD #2) | **Live AutoCAD 2026 (`NO --mock`)** | **10 / 10 checks (`Δ = 0.0000 mm`)** | Vertex edit preserving Handle + `KTS_DATA_ID`, cut walls + associative `ANSI31` hatch, reused door block, 6 geometric dims, updated room labels + area breakdown, dedicated rollback pass, fresh AutoCAD #2 re-open verification, `1,939` out-of-scope neighbor audit. |

---

## 3. PR #4 Geometry & Disclosure Fixes Verified Live

1. **Analytical Conic Arc Bounds (`ReadHandlers.cs` + `metrics.rs`):**
   - Replaced 9-point arc sampling with exact analytical extrema (`P(t) = C + u·cos(t) + v·sin(t)` critical angles `atan2(v_i, u_i)` ± `π` + endpoints) for `Circle`, `Arc`, `Ellipse`, and bulged `Polyline` segments.
   - **Live Regression (`02_arc_10_to_150_peak_y1000_exact_hit_live`):** `Arc(r=1000 mm, 10°..150°)` queried with tiny window `[-5..5, 995..1005]` hit R-tree broad-phase and narrow-phase `exact` with `bounds.max.y = 1000.0` (exact).
2. **Non-Uniformly Scaled + Rotated + Mirrored Block `Circle`/`Arc` (`ReadHandlers.cs`):**
   - Eliminated `radius * max(sx, sy)` approximation. Transformed OCS basis vectors `(u, v)` through the composed `BlockTransform`; non-uniformly scaled/sheared curves are diagonalized via exact 2×2 Gram principal-axis decomposition into `entity_type: "ellipse"` (`verification_accuracy: "approximate"`), or `generic` (`unsupported`) if degenerate.
   - **Live Regression (`03_nonuniform_rotated_mirrored_block_conics_become_approximate_ellipse_live`):** Block containing `Circle(r=500)` + `Arc(r=300, 0°..90°)` inserted at `(sx=2.0, sy=0.5, rot=30°)` and mirrored `(sx=-2.0, sy=0.5, rot=30°)` expanded into `4` `ellipse` entities (`0` fake `circle`/`arc`), returned `0` hits under `required_accuracy="exact_only"`, hit both true rotated/mirrored major tips under `"verified"`, and missed the fake `max(sx, sy)` minor-axis false positive.
3. **Explicit Truncation / Incomplete-Read Disclosure (`service.rs` + `ReadHandlers.cs`):**
   - Added `total_available_entities`, `data_truncated`, and `warnings` to `SpatialQueryResult`, `AnalyzeGeometryQualityResult`, and `DetectDrawingClustersResult`, plus `truncated_by_safety_cap` on `QueryEntitiesResult`.
   - Verified both in sandbox (`indexed=3/7`, `data_truncated=true`) and on the real 28 MB DWG (`indexed=10,000/37,833`, `data_truncated=true`).
4. **Aligned `DBText` Rollback Stability Fix (Caught Live on Real DWG!):**
   - Real-DWG rollback testing caught a false `ROLLBACK_CONFLICT` when editing text length on centered `DBText` entities because AutoCAD recalculates `DBText.Position` during `Regen()`. Fixed in `WriteHandlers.cs` by calling `AdjustAlignment(db)` immediately upon edit/restore and anchoring `ComputeEntityFingerprint` on invariant `AlignmentPoint` for non-left-baseline text.

---

## 4. Anonymized Real-DWG Corpus Verification (3 Sources)

| Anonymized Source | Size / Files | Units / UCS | Entities / Layers / Blocks | Key Real-World Findings |
|---|---|---|---|---|
| **Corpus-A (Schematic Multi-Option Townhouse)** | `637 KB` (1 DWG) | `mm` / `wcs` | `1,941` ents / `31` layers / `218` blocks (`0` Xrefs) | 2 clusters (layer legend + 4 design options), VNI-Windows Vietnamese decoded cleanly, `60` open gaps & `111` near-parallel misalignments; missing schedules/levels flagged without guessing. |
| **Corpus-B (Multi-Discipline Residential Project)** | `35` DWGs (`8` Arch, `26` Struct, `1` M&E) + `6` non-DWG | Arch `mm` (**3/8 `ucs != wcs`**), Struct `mm`/`wcs`, **M&E `inches`/`wcs`** | Arch `261–5,672` ents/sheet; Struct `KC03`: `15` resolved Xrefs (`78` Xref layers); M&E: `4,684` ents | Preserving folder structure resolved all 15 Xrefs cleanly; audit flagged **inter-discipline unit mismatch** (M&E in `inches` vs Arch/Struct in `mm`), `0` bundled `.ctb`/`.stb`/fonts, and active non-WCS UCS on 3 architectural sheets. Structural/M&E read-only only. |
| **Corpus-C (Large Construction DWG Regression)** | `28.0 MB` (1 DWG) | `mm` / `wcs` | `37,833` ents / `105` layers / `4,803` blocks | `drawing_info` `147 ms`, `query_entities` page 1 (`5,000`) `959 ms`, `spatial_query(cap=10000)` `913 ms` with `data_truncated=true`; non-destructive write + rollback verified `37,833 -> 37,833`. |

---

## 5. Anonymized End-to-End Acceptance Task (Corpus-A, Rooftop Terrace Bay Partition)

- **Scope:** Partition rear `2,000 mm` clear depth of a `5,100 × 3,800 mm` (`19.380 m²`) open terrace into an enclosed utility room (`7.600 m²`) + remaining open terrace (`11.020 m²`) using a `200 mm` cut wall (`0.590 m²`, associative `ANSI31` hatch) and an `850 mm` doorway (`0.170 m²`, reusing existing door block `*U31`).
- **Verification from Fresh AutoCAD #2 Re-Open of Saved Copy:**
  - In-place `move_vertices` on inner parapet polyline `A678`: exact Handle `A678` and `KTS_DATA_ID` preserved; target `x` deviation = **`0.0000 mm`**.
  - All 6 linear dimensions (`2900`, `200`, `2000`, `1300`, `850`, `1650 mm`, zero `text_override`): **`0.0000 mm` deviation** across all 6 measurements.
  - Associative `ANSI31` cut-wall hatches (`2` closed walls): `260,000 + 330,000 = 590,000 mm²` (`0.5900 m²`, **`0.0000 m²` deviation**).
  - Updated existing room label (`A864`), added new room label (`create_texts`) + 4-line area-accounting `MText` (`create_mtexts`), visually verified via MCP `capture_view` with zero text overlap.
  - Dedicated rollback pass (`rollback_operations`) verified `100%` restoration (`A678` original vertices, `A864` original raw VNI string, `1,941/1,941` entity count).
  - Out-of-scope audit across all `1,939` untouched original entities: **`0` missing/moved/altered architectural entities** (12 title-block logo ellipses 54 m away had 1-ULP `2.22e-16` `normal.z` re-normalization on AutoCAD `SaveAs`).
  - Source DWG SHA-256 unchanged (`orig_unchanged=True`).

---

## 6. Area-Convention Clarification (Prior Room-Split Case: `102.3 m²`)

In the earlier `v0.2.3` hall-split acceptance case, the original **`102.3 m²`** label represented the **total unsplit clear interior lining (`102.333 m²`)**. After inserting a `200 mm × 7.96 m` partition wall with a `900 mm` doorway, the exact breakdown is:
- North main hall: **`75.753 m²`** (`75.8 m²`)
- South storage: **`24.808 m²`** (`24.8 m²`)
- `200 mm` partition wall footprint: **`1.592 m²`**
- `900 × 200 mm` doorway threshold footprint: **`0.180 m²`**
- Sum check: `75.753 + 24.808 + 1.592 + 0.180 = 102.333 m²` (`Δ = 0.000 m²`).

Keeping the old `102.3 m²` label after splitting into two rooms is misleading even though the outer boundary remains intact. Going forward (and demonstrated in the `v0.2.4` acceptance task above), room splits must replace the old total label with per-room net clear area labels and explicit wall/doorway footprint accounting.

---

## 7. Known Gaps & Untested Scope

- **UCS Input Helper:** Drawings with active `UCS != WCS` (observed on 3/8 architectural sheets in Corpus-B) still require callers to pass WCS coordinates; an explicit UCS-space drafting option is not yet implemented.
- **Extended Dimension Types & Style Enumeration:** `create_dimensions` currently supports `linear` and `aligned` (not `angular`, `radial`, `diameter`, or `ordinate`); a `list_styles` tool (`TextStyle` font inspection + `DimStyle` properties) is not yet implemented.
- **Legacy Vietnamese Font Reverse-Encoding:** VNI/TCVN3 decoding on read works reliably, but writing Vietnamese diacritics into legacy VNI-encoded TextStyles requires ASCII or VNI encoding until font-aware reverse-encoding is added.
- **Dynamic Block Parameters & Block Creation:** `insert_blocks` populates `AttributeReference` values but does not yet edit `DynamicBlockReferenceProperty` values or create new `BlockTableRecord` definitions (planned for v0.4).
- **`capture_view` Plot Styles & Multi-Sheet PDF Export:** `capture_view` uses `PublishToWeb PNG.pc3` (prefer explicit `window` since `PlotType.Extents` uses cached `EXTMIN`/`EXTMAX`); custom `.ctb`/`.stb` plot styles and batch PDF publishing are planned for v0.6.
- **Structural & M&E Writes:** Intentionally untested/unmodified per discipline safety rules.
