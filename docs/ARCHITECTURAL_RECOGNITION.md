# Architectural Recognition Engine (`v0.3.0-alpha.11.1`)

`crates/recognition` provides deterministic, project-agnostic architectural parsing over live AutoCAD entities returned by `AutoCadMcpBridge.dll`.

---

## 1. Generalization Principle (Zero Sample-Project Rules)

In `v0.3.0-alpha.11.1` (P0.2 & P0.5), all sample-specific constants (such as hardcoded axis names `"1A"` or project-specific layer shortcuts) were audited and removed (`0` rules dependent on sample project IDs). Recognition relies exclusively on **geometric structure, topology, relative dimensions, block child composition, and standard encoding tables**.

### 1.1. Core Recognition Stages (`recognize_architectural_plan`)
1. **Unit & Coordinate Normalization:** Preserves WCS coordinates and reports active `units` (`millimeters` / `meters` / `inches`), `ucs`, and non-zero `Entity.Z` drift without ever treating `Entity.Z` as architectural floor level (`entity_z_used_as_floor_level = false`).
2. **Vietnamese Legacy Font Decoding (`text_encoding.rs`):** Full VNI-Windows and **TCVN3 (ABC)** mapping, including uppercase/lowercase diacritics and cluster fixes (`ngủ`, `phòng`, `đồ` — verified `0` `'ngđ'` mojibake on `Corpus-F`).
3. **Non-Boundary Filtering with 2.5D Retention:** Excludes `HIDDEN` / `DASHED` / `CENTER` section lines, grids, dimensions, and `KTS_REVIEW*` overlays from cut-plane room boundaries (`excluded_non_boundary_handles[]`) while retaining hidden geometry in `hidden_projection_entities_count` for 2.5D projection analysis.
4. **Wall & Opening Extraction (`elements.rs`):**
   - Pairs parallel double-line cut walls and tracks single-line schematic walls (`L05`, `thickness_mm = null`, `HeuristicEstimate`).
   - Recovers openings from blocks (including non-standard/annotation outer layers such as `DIM` when child geometry contains `>= 2` door/glazing primitives — fixing `Corpus-F` `OP-07` `1738FA`), exploded `LINE+ARC` swing doors, exploded multi-leaf folding doors (`Corpus-E` `D2`), and closed single-frame windows.
   - Emits exact rotated threshold `closure_line` + `140 mm` jamb extension across swung/rotated openings so arbitrary-angle plans (`30°`, `45°`) close room polygons cleanly without merging adjacent rooms (`GEN-02`).
   - Decouples sliding-door directional arrows from `frame_depth_mm` by computing jamb depth from parallel frame rails rather than raw block bounding boxes (`Corpus-F` sliders `1636E3` & `1639A2`: `70 mm` frame depth vs `190 mm` arrow bbox).
   - Filters exterior pergola bars and greenery/planter hatches into `rejected_false_gaps[]`.
5. **Space Polygon Tracing & Topology Audit (`spaces.rs`):**
   - Traces true CCW `boundary_polygon` + CW interior column holes (`boundary_holes`) with deterministic `boundary_hash`.
   - Encloses curved/open parapet balconies using arc/bulge tessellation (`Corpus-F` curved front balcony `SP-01` `5.54 m²` recovered).
   - Distinguishes `room`, `functional_zone`, `balcony_terrace`, `stair_void`, `open_void`, `skylight_void`, `glass_roof`, and `merged_needs_review`, plus exact diagonal-containment `X`-void detection (never misclassifying curved adjacent slabs like `Corpus-E` `SP-08`).
6. **Stair vs Pergola Disambiguation (`spatial_25d.rs`):**
   - Recognizes indoor parallel tread runs bounded by handrails/landings/arrows as `stair_flight` rather than exterior `pergola` (eliminating `Corpus-F` false-positive `EL25D-03` pergola -> `EL25D-04: stair_flight 3.43 m²`).
7. **Multi-Segment Detour `MLeader` Routing (`plan_drawing_completion` + `create_mleaders`):**
   - Supports optional `waypoints[]` polyline routing when straight leaders are blocked by adjacent `DIM`/`TEXT`/symbols, validating every segment (`arrow -> waypoint_1 -> ... -> landing -> dogleg -> text`) inside the AutoCAD transaction (`P0.1 MLEADER_PATH_COLLISION` atomic abort on collision).

---

## 2. Generalization Test Suite (`GEN-01..GEN-15` — 15/15 PASS)

Implemented as deterministic Rust integration tests (`crates/mcp-server/tests/`), proving invariance under geometric, naming, and convention perturbations:

| Group | Tests | Verified Invariant |
|---|---|---|
| **Coordinate & Transform Invariance** | `GEN-01..GEN-04` | Identical recognition under WCS translation (`+100 km`), `30°`/`45°` rotation (no room merging), `mirror X`, and `mm`/`m` scaling |
| **Layer & Naming Independence** | `GEN-05..GEN-07` | Works with arbitrary random layers (`L_001..L_999`), anonymous blocks (`G_ANON_*`), and mis-layered `DIM` doors |
| **Vietnamese Encodings & Marks** | `GEN-08..GEN-09` | UTF-8, VNI-Windows, and TCVN3 decoding (`0` mojibake) + strict `D` vs `Đ` preservation |
| **Geometry & Topology Guards** | `GEN-10..GEN-12` | Curved parapet enclosure, stair-tread vs pergola separation, `frame_depth` arrow-filtering & host-wall decoupling |
| **Cross-Drawing & 2.5D Safety** | `GEN-13..GEN-15` | Dynamic grid-axis cross-sheet alignment (zero hardcoded axis names), polygon-clipping intersection invariant, `MLeader` multi-segment detour & collision abort |

---

## 3. Generalization Progression: Frozen `r1` vs Post-Tuning `r2` (`Corpus-G` & `Corpus-F`)

When evaluated **frozen (`r1`, `e6ac145`)** on a completely new international BIM/Revit AIA-layer villa dossier (`Corpus-G`, `53` separate DWG sheets, never used for tuning), three real architectural gaps were uncovered and subsequently remediated in **`r2` (`ab378db` — explicitly classified as post-tuning, no longer an unseen holdout)**:

| Area | `r1` Frozen Baseline (`e6ac145`) | `r2` Post-Tuning (`ab378db`) | Remaining Limit |
|---|---|---|---|
| **Revit Nested `DASHED` `I-WALL` Partitions (`Corpus-G` `T5_strict`)** | `0/7` Raw spaces (`N/A` F1) because global `DASHED` exclusion dropped interior cut partitions inside block `BA` | **`6/7` Raw spaces (`85.71%` F1, `net IoU = 0.757`)** via context-aware paired-dashed partition recovery (`detect_paired_dashed_partition_layers`) | Unwalled/railing-bounded spaces (`L2_BALCONY_BC01`, open `L2_STAIR_HALL`) and glass-screen WC split (`SP-06+SP-07`) still require AI reconciliation |
| **Thin Exterior Facade Moldings (`Corpus-G` `T5_strict`)** | `10 TP / 5 FP` (`80.00%` Raw F1) — `50 mm` exterior trim blocks (`5E0/5E1/615/64E/D9C`) emitted as windows | **`0` facade molding FPs** (all `5/5` suppressed cleanly by depth/exterior-offset geometric guard; `10` ext + `6` interior = `16` real openings) | Raw opening F1 vs exterior-only GT (`76.92%`) reflects interior swing/shower doors outside exterior-wall GT scope |
| **Blind Room Heuristics (`Corpus-F` Raw MCP)** | `WI = 6/23 (26.09%)`, `fn_acc = 2/9` | **`WI = 3/23 (13.04%)`, `fn_acc = 5/9`** (`spaces_f1 = 94.12%`, `op_f1 = 100.00%`, `false_pergola = 0`) | `3/23` heuristic room guesses remain on unlabeled rooms without AI+Skill |
| **Vietnamese Phrase Pollution in `grid_axes` (`Corpus-B`)** | Non-axis tokens from Vietnamese title phrases polluted `grid_axes[]` | **`0` phrase tokens** (`['1','1A','2','2A','3','3A','4','5','6','A','B']`), verified by unit test `alpha11_1_r2_kien_truc_phrase_never_pollutes_grid_axes` | `SH-75/76/79` non-standard titleblocks on `Corpus-F` still classify as `sheet_kind = other` |
