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

## 3. Honest Real-World Generalization Limits (Discovered on Untouched `Corpus-G`)

When evaluated **frozen (`e6ac145`)** on a completely new international BIM/Revit AIA-layer villa dossier (`Corpus-G`, `53` separate DWG sheets, never used for tuning):

1. **Nested Shell-and-Core Partitions (`Raw MCP Spaces = 0/7`):** `Corpus-G` exports interior room partitions as `DASHED`/`HIDDEN` polylines on layer `I-WALL` inside a single giant nested Revit block (`BA`), while exterior shell walls (`A-WALL`) consist of disconnected wall segments split around window inserts. Because `alpha.11.1` excludes `DASHED` lines from cut-plane walls globally and did not bridge non-touching Revit exterior segments across window blocks, Raw MCP emitted `0` closed rooms across `T0–T7`. Live AI modes (`Modes 1–4`) recovered `7/7 (100%)` spaces by inspecting block `BA` via `inspect_block_definition` and `query_entities`.
2. **Exterior Decorative Facade Moldings (`Raw MCP Openings = 10 TP + 5 FP`):** Thin `50 mm`-deep decorative window trim blocks placed `30 mm` outside exterior walls on layer `A-GLAZ` were detected by Raw MCP as `5` extra windows (`5E0, 5E1, 615, 64E, D9C`), giving Raw Opening F1 `80.00%`. All 4 AI modes rejected all `5` moldings (`10/10 TP, 0 FP, F1 = 100.00%`).
3. **Block-Embedded Titleblocks (`Corpus-F`):** `SH-36` (`floor_plan`) and `SH-77/78/80` (`door_detail`) now classify correctly after TCVN3 decoding, while `SH-75/76/79` (whose title texts are non-standard vector strokes/attributes) remain `sheet_kind = other`.

All three findings are logged for the next milestone without modifying frozen `alpha.11.1` code.
