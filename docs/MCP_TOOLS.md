# MCP_AutoCAD v0.4.0-alpha.1 — Tool API Reference

All **55** tools are exposed by `autocad-mcp-server` over MCP `stdio` with strongly typed `schemars` JSON Schemas, crash-safe idempotent write receipts (`idempotency_key` + in-DWG `NOD["KTS_OP_RECEIPTS"]`), and structured error payloads (`ErrorCode`, `message`, optional `handle` and `layer`). Companion offline verification and synchronization CLIs live in `scripts/` (`evaluate_architectural_predictions.py`, `sync_resolved_model.py`, `export_takeoff_excel.py`, `stair_section_verifier.py`, `verify_plot_pdf.py`).

---

## A. Read, Inspection, Block, Style & Layout Tools (11)

### 1. `remote_status`
Check bridge connectivity, AutoCAD version, bridge version, effective permission mode (`read_only` / `read_write`), open drawing count, active drawing name, embedded build provenance (`server_version`, `server_git_commit`, `server_git_tree_state`, `bridge_git_commit`, `bridge_git_tree_state`), and whether the bridge is live or simulated (`simulated: bool`).
- **Parameters:** none.

### 2. `drawing_info`
Read active AutoCAD drawing metadata: `drawing_id`, `drawing_token`, `name`, `path`, `is_active`, `is_read_only`, `is_modified`, `units`, `active_space`, `model_space_entity_count`, `layer_count`, `block_count`, `extents`, `ucs`, `revision`.
- **Parameters:** none.
- **Note:** Always call `drawing_info` before planning/executing mutations to obtain the current `drawing_token`.

### 3. `list_open_drawings`
List all open MDI drawings in AutoCAD with their individual `drawing_token`, active flag, read-only state, and revision.
- **Parameters:** none.

### 4. `get_selection`
Read the current PickFirst / implied selection set in AutoCAD (`drawing_token`, `count`, `entities[]`).
- **Parameters:** none.

### 5. `inspect_entities`
Deep-inspect specific entities by hexadecimal DWG handle (geometry, layer, color, linetype, lineweight, bounds, `is_from_xref`, `is_on_locked_layer`, `persistent_id`).
- **Parameters:**
  - `handles`: `string[]` (1..=200 hexadecimal handles).

### 6. `query_entities`
Query entities in Model Space or Paper Space with cursor pagination, filtering, and optional recursive `BlockReference` WCS expansion.
- **Parameters:**
  - `entity_types?`: `EntityKind[]` (`line`, `polyline`, `circle`, `arc`, `spline`, `ellipse`, `block_reference`, `text`, `m_text`, `leader`, `m_leader`, `solid`, `table`, `dimension`, `hatch`).
  - `layers?`: `string[]`
  - `window?`: `{ min: Point3D, max: Point3D }` (2D bounding-box intersection)
  - `space?`: `"model_space" | "paper_space"`
  - `expand_blocks?`: `boolean` (default `false` — when `true`, recursively expands `BlockReference` geometry transformed into WCS with unique composite `handle` `"<outer_ref>/<inner_ref>:<leaf>"`, `source_entity_handle`, `block_instance_path`, `block_name_path`, `parent_block_handle`, `parent_block_name`, and `block_depth`)
  - `max_block_depth?`: `number` (`1..=5`, default `3`, only used when `expand_blocks=true`)
  - `limit?`: `number` (default `200`, max `5000`)
  - `offset?`: `number` (default `0`)
  - `cursor?`: `string` (indexed cursor token `idx:<n>`)
  - `max_response_bytes?`: `number` (soft frame budget, default 8 MiB)

### 7. `list_layers`
List all layers in the active drawing with ACI color, linetype, lineweight, `is_off`, `is_frozen`, `is_locked`, `is_plottable`, `is_xref_dependent`, and `entity_count`.
- **Parameters:** none.

### 8. `list_blocks`
List block definitions with handle, `description`, anonymous/layout/xref/overlay-xref/dynamic flags, entity count, direct insertion reference count (`reference_count`), breakdown across ModelSpace/PaperSpace layouts/nested blocks (`model_space_reference_count`, `layout_reference_count`, `nested_reference_count`), transitive `total_affected_reference_count`, `attribute_tags`, and `nested_block_names`.
- **Parameters:** none.

### 9. `inspect_block_definition`
Inspect internal entities of a block definition (in local block coordinates via `block_name`) OR of a specific `BlockReference` instance transformed into WCS (via `block_reference_handle`), with recursive nested-block expansion and Vietnamese VNI-Windows/TCVN3 text decoding.
- **Parameters:**
  - `block_name?`: `string`
  - `block_reference_handle?`: `string` (takes precedence; transforms nested geometry into WCS using `BlockTransform`)
  - `max_depth?`: `number` (`1..=5`, default `3`)
  - `max_entities?`: `number` (`1..=25000`, default `5000`)

### 10. `list_layouts`
Enumerate all Model Space and Paper Space layouts in tab order, including entity counts, **plot/paper/margin metadata** (`canonical_media_name`, `paper_width_mm`, `paper_height_mm`, `printable_margin_mm`, `plot_style_table`, `plot_rotation`, `paper_space_write_enabled: false`), and every user `Viewport` (`handle`, `number`, `center`, `width`, `height`, `view_center`, `view_height`, `custom_scale`, `locked`).
- **Parameters:** none.

### 11. `list_styles` (`v0.3.0-alpha.13` P1.2)
Read-only inventory of existing drawing styles (`text_styles[]` with font/SHX/TTF metadata & height, `dim_styles[]` with text/arrow/scale settings, `table_styles[]`, `linetypes[]`) so AI drafting reuses project standards rather than creating rogue styles.
- **Parameters:** none.

---

## B. Workflow, Validation, Execution, Rollback & Persistence Tools (5)

### 9. `plan_operations`
Stages 4–5 (**Plan & Preview**): inspects live layers and referenced handles, validates all operations, and stores a deterministic `plan_id` bound to the live `drawing_token` without mutating the drawing.
- **Parameters:**
  - `drawing_token?`: `string`
  - `description?`: `string`
  - `operations`: `CadOperation[]` (1..=64 typed operations)
- **Returns:** `OperationPlan` (`plan_id`, `status`, `preview`, `validation`, `completed_stages`).

### 10. `validate_operations`
Validates an existing `plan_id` or a raw `operations` list against geometry rules (finite coordinates, non-degenerate lines/circles/polylines, large-coordinate warnings, ACI color range) and optional live AutoCAD checks (locked layers, Xrefs, missing handles).
- **Parameters:**
  - `plan_id?`: `string`
  - `operations?`: `CadOperation[]`
  - `check_live_drawing?`: `boolean` (default `true`)

### 11. `execute_operations`
Stages 6–8 (**Execute -> Verify -> Report**): re-validates live preconditions and `drawing_token`, commits all operations atomically inside a single AutoCAD `Transaction`, immediately re-reads all created/modified/deleted handles to verify actual post-commit state, and returns `ExecutionReport` with an `execution_id` for rollback.
- **Parameters:**
  - `plan_id`: `string`

### 12. `rollback_operations`
Atomically reverses a previous `execution_id` (erases created handles, restores modified entities from pre-edit snapshots including `closed` and `text_content`, un-erases deleted entities) and verifies post-rollback state.
- **Parameters:**
  - `execution_id`: `string`
  - `drawing_token?`: `string`
  - `force?`: `boolean` (default `false` — override `ROLLBACK_CONFLICT`)

### 13. `save_drawing`
Safely persist the active AutoCAD drawing to a new copy path (`save_as_path`) using `Database.SaveAs` without overwriting the source file. Refuses to overwrite the currently open DWG path or an existing file unless `confirm_overwrite_source: true` is explicitly passed.
- **Parameters:**
  - `save_as_path`: `string` (`.dwg` destination path)
  - `confirm_overwrite_source?`: `boolean` (default `false`)

---

## C. Direct Typed Mutation Tools (5)

Every direct mutation tool internally runs the full `Inspect -> Validate -> Plan -> [dry_run Preview] -> Execute -> Verify -> Report` pipeline.

### 13. `create_lines`
- **Parameters:** `drawing_token?`, `lines: LineSpec[]` (1..=500), `dry_run?: boolean`

### 14. `create_polylines`
- **Parameters:** `drawing_token?`, `polylines: PolylineSpec[]` (1..=500), `dry_run?: boolean`

### 15. `create_circles`
- **Parameters:** `drawing_token?`, `circles: CircleSpec[]` (1..=500), `dry_run?: boolean`

### 16. `modify_entities`
- **Parameters:** `drawing_token?`, `modifications: EntityModification[]` (1..=500), `dry_run?: boolean`, `confirm_high_risk?: boolean`
- Supports: `layer`, `color_index`, `translate`, `rotate_z_deg`, `pivot`, `scale_factor`, `radius` (for circles), `closed` (open/close `Polyline`), `text_content` (update `DBText`/`MText` string with `AdjustAlignment`), **in-place Polyline vertex editing** (`move_vertices`, `set_vertices`), **in-place `AcDbTable` relocation & formatting updates** (`table_update`: title, headers, rows, column widths/alignments, row/text heights, table style with `RecomputeTableBlock(true)` and full cell-margin rollback), and transactional **`placement_guard`** (**MANDATORY** whenever moving, rotating, scaling, or updating content of an `AcDbTable` that can change bounds; strictly validates `exclude_handles` against handles verified as actively relocating in the same batch). Preserves exact DWG Handle, XDATA, and `KTS_DATA_ID`. Refuses locked layers and Xrefs.

### 17. `delete_entities`
- **Parameters:** `drawing_token?`, `handles: string[]` (1..=500), `dry_run?: boolean`, `confirm_high_risk?: boolean`
- Refuses locked layers and Xrefs; deleted entities are recoverable via `rollback_operations` or AutoCAD `UNDO`.

---

## D. v0.2.0–v0.2.2 Geometry Engine, Spatial Analysis & Cluster Tools (8)

### 18. `create_arcs`
- **Parameters:** `drawing_token?`, `arcs: ArcSpec[]` (1..=500, angles in radians CCW), `dry_run?: boolean`, `confirm_high_risk?: boolean`

### 19. `create_splines`
- **Parameters:** `drawing_token?`, `splines: SplineSpec[]` (1..=500, `fit_points`, `degree 1..=11`, `closed`), `dry_run?: boolean`, `confirm_high_risk?: boolean`

### 20. `measure_geometry`
- Measure 2D/3D point-to-point distance, entity lengths/perimeters/areas (`LINE`, `POLYLINE`, `CIRCLE`, `ARC`, `SPLINE`, `HATCH`, `DIMENSION`), and pairwise 2D intersections across specified `handles`.
- **Parameters:** `handles?: string[]`, `point_a?: Point3D`, `point_b?: Point3D`, `compute_intersections?: boolean`

### 21. `analyze_geometry_quality`
- Run R-tree spatial topology and CAD quality audit across **both `LINE` and `POLYLINE` segments** (plus non-zero Z checks across all entity kinds including `BlockReference` and bounds): duplicate segments, partial collinear overlaps, **near-parallel slight misalignments** (`1–25 mm` constant or single-corner drifted wall/GFA edges across `>= 200 mm`), genuinely dangling open endpoint gaps (filtering closed corners, interior polyline vertices, door-arc endpoints, and optional cross-layer gaps), non-zero Z elevations, large coordinates, micro-segments, and closed-loop topology counts.
- **Parameters:** `layers?: string[]`, `window?: BoundingBox3D`, `snap_tolerance?: number` (default `0.01`), `max_gap_distance?: number` (default `50.0`), `same_layer_gaps_only?: boolean` (default `true`), `expand_blocks?: boolean` (default `false`), `max_block_depth?: number` (default `3`), `max_entities?: number` (default `20000`)

### 22. `spatial_query`
- Execute **2D XY planar** R-tree (`spatial-index`) broad-phase queries followed by **narrow-phase 2D geometry verification** (`geometry-core`) and **provably exact branch-and-bound K-nearest** search against live AutoCAD entities (backed by the revision-coherent snapshot cache).
- **2D Scope Note:** Indexing, window intersection, and nearest-neighbor distances operate strictly in the **2D XY plane** (`index_dimensions: "2d_xy"`). Z elevation is ignored and exact 3D spatial queries are **not** claimed.
- **Explicit 3-Tier Accuracy (`verification_accuracy`):**
  - `"exact"`: Analytical 2D math (`Line`, `Polyline` incl. bulge arcs, flat `Circle`/`Arc` with `±Z` normal incl. Arbitrary Axis reflection for `-Z`, `Leader`, filled `Solid`).
  - `"approximate"`: High-resolution curve tessellation (`Ellipse` honoring 3D `normal`/`major_axis`/`radius_ratio`/`start..end`, **tilted 3D `Circle`/`Arc`** whose OCS normal is not parallel to `±Z`, `Spline`) or anchor checks (`Text`/`MText`, `MLeader`).
  - `"unsupported"`: Opaque/composite shells (`BlockReference`, `Table`, `Hatch`, `Dimension`, `Generic`) or degenerate/invalid normals returning `exact_geometry_intersects: null` / `exact_distance: null`. Pass `expand_blocks: true` to inspect nested block geometry directly.
- **Explicit Accuracy Filter (`required_accuracy`):**
  - `"any"` (default when `exact_geometry_only: false`): returns all broad-phase candidates annotated with `verification_accuracy`.
  - `"verified"`: returns confirmed `"exact"` and `"approximate"` hits; excludes misses and `"unsupported"`.
  - `"exact_only"` (also triggered by legacy `exact_geometry_only: true` when `required_accuracy` is omitted): **strictly** returns ONLY analytical `"exact"` matches — NEVER returns `"approximate"` or `"unsupported"` results for window or nearest queries.
- **Parameters:** `layers?: string[]`, `window?: BoundingBox3D`, `nearest_point?: Point3D`, `nearest_k?: number` (default `10`), `exact_geometry_only?: boolean` (default `false`), `required_accuracy?: "any" | "verified" | "exact_only"`, `expand_blocks?: boolean` (default `false`), `max_block_depth?: number` (default `3`), `max_entities?: number` (default `20000`)
- **Returns:** `index_dimensions: "2d_xy"`, `applied_accuracy_mode`, `indexed_entity_count`, `total_available_entities`, `data_truncated`, `warnings[]`, `broad_phase_window_count`, `exact_window_match_count`, `approximate_window_match_count`, `unsupported_window_match_count`, `rtree_build_ms`, `rtree_query_ms`, `narrow_phase_ms`, `window_matches[]` (`bbox_intersects`, `exact_geometry_intersects`, `verification_accuracy`), `nearest_matches[]` (`bbox_distance`, `exact_distance`, `verification_accuracy`).

### 23. `detect_drawing_clusters`
- Segment multi-sheet / multi-floor Model Space drawings into spatially connected floor-plan clusters using R-tree proximity grouping while filtering out infinite `XLINE`s and isolating stray far-away outliers (`is_likely_outlier: true`), returning each cluster's bounding window, entity count, and decoded title labels.
- **Parameters:** `cluster_gap_distance?: number` (default `3000.0`), `min_cluster_entities?: number` (default `10`), `max_entities?: number` (default `20000`)

### 24. `compute_geometry_operation`
- Pure deterministic Rust CAD geometry calculation (`offset`, `trim`, `extend`, `split`, `join`) on live AutoCAD handles. Does not mutate the drawing; returns ready-to-plan `resulting_lines` / `resulting_polylines` specs.
- **`offset` `side` option:** Closed polylines support `side: "inward" | "outward" | "left" | "right"` so inward/outward wall offsets resolve deterministically in a single call regardless of CW/CCW vertex winding.
- **Parameters:** discriminated by `kind` (`offset` | `trim` | `extend` | `split` | `join`).

### 25. `assign_persistent_ids`
- Write, read, or audit durable `KTS_DATA_ID` UUIDs stored inside each entity's AutoCAD `ExtensionDictionary` (`Xrecord`), with deterministic duplicate detection and remint policy for clones produced by `COPY`, `COPYCLIP`/`PASTECLIP`, `ARRAY`, `WBLOCK`, and `INSERT`+`EXPLODE`.
- **Remint Policy:** When `remint_duplicates: true` (default), scans ModelSpace for duplicate `KTS_DATA_ID` values, preserves the original UUID on the oldest entity (lowest numeric DWG handle), mints a fresh UUID on every newer clone, and stores the source UUID in a companion `KTS_PARENT_ID` `Xrecord` for lineage tracking. Refuses locked layers and Xrefs.
- **Parameters:** `handles?: string[]` (1..=200 unless `audit_all_model_space: true`), `remint_duplicates?: boolean` (default `true`), `audit_all_model_space?: boolean` (default `false`)

---

## E. v0.2.4 Architectural Drafting, Annotation, Layer & Capture Tools (7)

### 29. `create_texts`
- Create 1..=500 single-line `DBText` entities reusing existing drawing `TextStyle`s (`content`, `position`, `height`, `rotation_rad`, `text_style?`, `alignment?`, `layer?`, `color_index?`, `placement_guard?`) via the validated transactional pipeline with rollback.

### 30. `create_mtexts`
- Create 1..=500 multi-line `MText` entities reusing existing drawing `TextStyle`s (`content`, `position`, `height`, `width?`, `rotation_rad`, `text_style?`, `attachment?`, `layer?`, `color_index?`, `placement_guard?`) with rollback.

### 31. `create_hatches`
- Create 1..=500 `Hatch` entities (`pattern_name`, `scale`, `angle_rad`, `outer_boundary_handles`, `island_boundary_handles?`, `associative?`, `layer?`, `color_index?`) using `HatchLoopTypes.External` + `HatchStyle.Normal` with rollback.

### 32. `create_dimensions`
- Create 1..=500 `linear` (`RotatedDimension`) or `aligned` (`AlignedDimension`) dimensions (`dim_kind`, `point1`, `point2`, `dim_line_point`, `rotation_rad`, `dim_style?`, `text_override?`, `layer?`, `color_index?`, `placement_guard?`) reusing existing drawing `DimStyle`s and deriving exact measurements directly from live geometry.

### 33. `insert_blocks`
- Insert 1..=500 `BlockReference` instances from existing block definitions (`block_name`, `insertion`, `scale?`, `rotation_rad`, `attributes?`, `layer?`, `color_index?`, `placement_guard?`), automatically instantiating `AttributeReference`s from `AttributeDefinition`s in the block with full rollback.

### 34. `manage_layers`
- Create, modify, rename, merge, or purge 1..=50 named non-Xref layers (`action: "create" | "modify" | "rename" | "merge" | "purge"`, `name`, `new_name?`, `target_layer?`, `color_index?`, `linetype?`, `lineweight?`, `is_off?`, `is_frozen?`, `is_locked?`, `is_plottable?`) inside a rollback-capable transaction. Rejects Xref-dependent, locked, or protected layers (`0`, `Defpoints`, current layer, non-empty purge targets).

### 35. `capture_view`
- Export a direct PNG visual verification image (`output_path` ending in `.png`, optional WCS `window`, optional `layout_name`, `width_px`, `height_px`) via native AutoCAD `.NET` `PlotEngine` (`PublishToWeb PNG.pc3`), read-only with zero command-line or LISP execution.

### 36a. `copy_entities` (`v0.3.0-alpha.13` P1.2)
- Transactional copy of 1..=500 entities with translation vector (`delta`), optional `count`, optional `target_layer`, automatic unique reminting of `KTS_DATA_ID` (recording lineage in `KTS_PARENT_ID`), `dry_run`, `idempotency_key`, and full rollback.

### 36b. `mirror_entities` (`v0.3.0-alpha.13` P1.2)
- Transactional 2D mirror across axis `(axis_p1, axis_p2)` with optional `erase_source` (default `false`), automatic upright text readability preservation (`MIRRTEXT=0` semantics), unique `KTS_DATA_ID` reminting, `dry_run`, `idempotency_key`, and full rollback.

### 36c. `apply_geometry_operation` (`v0.3.0-alpha.13` P1.2)
- Transactional CAD geometry write-back for `offset` (LINE/ARC/CIRCLE/non-bulged Polyline; explicitly refuses bulged-polyline offset with `INVALID_GEOMETRY`), `trim`, `extend`, and `fillet` (`radius >= 0`). In-place LINE endpoint adjustments (`set_start_point`/`set_end_point`) preserve exact DWG Handle, XDATA, and `KTS_DATA_ID`, with `dry_run`, `idempotency_key`, and full rollback.

### 36d. `array_entities` (`v0.3.0-alpha.14`)
- **Preview-first (`dry_run` defaults to `true`)** transactional creation of independent (non-associative) copies of ModelSpace entities in a rectangular or polar pattern (`handles[]`, `pattern`, `target_layer?`, `drawing_token?`, `dry_run?`, `confirm_high_risk?`, `idempotency_key?`).
- **Rectangular pattern (`kind = "rectangular"`):** `rows >= 1`, `columns >= 1` (`rows * columns >= 2`), `row_spacing` and `column_spacing` (negative values allowed), optional `grid_angle_deg`.
- **Polar pattern (`kind = "polar"`):** `center`, `count >= 2` (includes source entity), `fill_angle_deg` (`0 < |fill_angle_deg| <= 360`, default `360.0`), optional `rotate_items` (default `true`), and optional `base_point` (shared group reference point used when `rotate_items = false`; if omitted for a multi-entity group, defaults to the combined WCS XY bounding-box center so group geometry such as table + chairs stays rigidly aligned without drifting apart). Full `±360°` sweeps divide by `count` so no copy overlaps the original at `0°`.
- Preserves layer, color, block attributes, and Vietnamese Unicode text; remints unique `KTS_DATA_ID` on every copy when the source has one; **hard-capped at 500 copies per call** (rejects with `INVALID_PARAMETERS` if exceeded — never truncates); requires `confirm_high_risk = true` when creating `> 50` copies; verifies re-read WCS coordinates (including `-Z` normal entities) against pre-computed expectations before returning `verified = true`; supports full rollback.

### 36e. `create_block_definition` (`v0.3.0-alpha.14`)
- **Preview-first (`dry_run` defaults to `true`)** creation of a new named `BlockTableRecord` from 1..=500 ModelSpace handles (`name`, `source_handles[]`, `base_point`, `description?`, `attribute_definitions[]?` with `tag`, `prompt`, `default_value`, `position`, `position_is_block_local?`, `height?`, `rotation_rad?`, `layer?`, `color_index?`, `text_style?`, `invisible?`, `replace_source_with_reference?` [default `false` — preserves originals], `reference_layer?`, `drawing_token?`, `confirm_high_risk?`, `idempotency_key?`).
- Rejects duplicate block names (never overwrites), invalid/anonymous `*...`/layout names, Xref/PaperSpace handles, and locked-layer sources when replacing. Re-reads `list_blocks` and any replacement `BlockReference` WCS position before reporting `verified = true`. Full rollback erases any replacement reference created by that execution, restores deleted sources, and removes the created block definition — **unless any external `BlockReference` still references the block (in ModelSpace, any PaperSpace layout, or nested inside another block)**, in which case rollback unconditionally refuses with `ROLLBACK_CONFLICT` without modifying the drawing (cannot be overridden even with `force = true`).

### 36f. `edit_block_definition` (`v0.3.0-alpha.14`)
- **Preview-first (`dry_run` defaults to `true`)** editing of an existing user block definition: rename (`new_name?`), update description (`description?`), replace geometry from 1..=500 ModelSpace handles (`replacement_handles?`, **`base_point` REQUIRED whenever `replacement_handles` is provided — never silently defaults to `(0,0,0)`**), and/or update `attribute_definitions?` (`drawing_token?`, `confirm_high_risk?`, `idempotency_key?`).
- **Dry-run impact report:** Lists `added_attribute_tags`, `removed_attribute_tags`, `locked_layer_skipped_handles` (plus explicit `warnings` whenever newly added attribute tags will be skipped on `BlockReference`s residing on locked layers), and `affected_reference_count` across ModelSpace, PaperSpace layouts, and nested parent blocks (`model_space_reference_count`, `layout_reference_count`, `nested_reference_count`). Requires `confirm_high_risk = true` whenever `affected_reference_count > 50`.
- **Preservation & strict rejections:** Existing inserted `BlockReference`s preserve exact WCS position, scale, rotation, layer, and all existing `AttributeReference` values (existing values are NEVER auto-deleted when a tag is removed from the definition; newly added tags are appended with default values on unlocked layers, while locked-layer references are preserved untouched and explicitly listed in both `dry_run` and execution `warnings`). Explicitly rejects missing `base_point` when `replacement_handles` is given, Xref, anonymous, layout, dynamic, and self-referencing (direct or transitive cyclic) blocks. Full rollback restores both the block definition (old name, description, geometry, attribute definitions) and every affected `BlockReference`.
- **Out of scope:** Dynamic block parameter editing, importing/inserting blocks from external DWG files, and PaperSpace authoring.

---

## F. Architectural Recognition, Verified Placement, Guarded Completion, Full-Dossier Search & Native AutoCAD Tables (`v0.3.0-alpha`) (6)

### 36. `plan_object_placement`
- **Read-only, preview-first empty-zone, collision, and architectural sheet layout planner** for `AcDbTable` (new or existing handle relocation), `TEXT`, `MTEXT`, `DIM`, symbols/blocks, and annotations inside an explicitly authorized rectangular zone (`approved_zone`, `owner_space`, `paper_margin_mm?`, `sheet_scale?`, `clearance?`, `sheet_rotation_deg?`, `exclude_handles?`, `target_floor?`, `target_option?`, `candidate_zones?`, `preferred_zone_id?`, `items[]`).
- **P0 Governance & Safety Controls:**
  - Measures real post-`GenerateLayout` / `RecomputeTableBlock` extents via read-only clone inside an aborted transaction (`tr.Abort()` — zero DWG mutation and zero `drawing_token` revision drift).
  - **Single-Plan Synchronization:** Synchronizes `selected_zone_id`, `approved_zone`, `items[*].proposed_position` / `proposed_bounds` / `translation_wcs`, `recommended_placement_guard`, and `drawing_token` strictly to the same selected candidate zone (aborting with `DRAWING_TOKEN_MISMATCH` if the drawing mutates mid-preview).
  - **No Silent Zone Switching:** When `preferred_zone_id` is infeasible (including partial batch fits `PARTIAL_BATCH_FIT_k_OF_n`), returns `selection_status = "PREFERRED_ZONE_INFEASIBLE"`, `ready_to_execute = false`, `recommended_placement_guard = null`, and `execution_blocked_reason` asking the architect to re-select — never switches zones silently to write the DWG.
  - **Plan-Confusion Write-Lock:** When `risk_of_plan_confusion == true`, sets `ready_to_execute = false`, `requires_architect_confirmation = true`, and stamps `recommended_placement_guard.risk_of_plan_confusion = true` (`architect_confirmed_confusion_override = false`). Both Rust validation and the C# AutoCAD Bridge reject automatic writes with `HIGH_RISK_CONFIRMATION_REQUIRED` until the architect explicitly confirms after preview.
  - **Full-Batch Candidate Evaluation:** Evaluates every table in the batch sequentially (with footprint reservation) inside every zone in `candidate_zones[]` (`placed_count / total_items_in_batch`, `item_previews[]`), marking a zone feasible only when all `N/N` tables fit.
  - Strictly verifies `exclude_handles`, measures non-uniformly scaled/mirrored `BlockReference`s conservatively from visible children, and **fails closed (`obstacle_scan_complete = false`, `INCOMPLETE_SCAN`)** whenever any potentially-affecting visible entity remains unmeasurable.
- **P1 Architectural Layout Intelligence:**
  - Recognizes project title, target & adjacent sheet frames (`detected_frames[]`), floor plans, drawing titles, floor/option/scale metadata, and same-floor different-option ambiguity (`same_floor_other_option_plan_ids`, `cross_option_confusion`).
  - Learns existing drawing conventions (`learned_conventions`: dominant annotation layer, median note/title text height, recommended table text height, frame template block/layer/dimensions/pitch).
  - Reports **geometric safety (`geometric_safety_verdict`: `PASS` | `BLOCKED`)** and **architectural layout quality (`architectural_layout_verdict`: `GOOD` | `ACCEPTABLE_WITH_NOTES` | `NEEDS_ARCHITECT_DECISION` | `INFEASIBLE`)** separately — never treating zero collisions alone as acceptance.
  - Proposes a concrete template-matched dedicated schedule sheet (`dedicated_sheet_proposal`, `requires_architect_approval = true`) when in-sheet area is cramped or ambiguous, awaiting architect approval before creation.

### 37. `create_tables`
- **Preview-first (`dry_run` defaults to `true`)** transactional creation of 1..=25 genuine native AutoCAD `AcDbTable` entities (`position`, optional merged `title`, `headers`, `rows`, `row_height?`, `column_width?`, `column_widths?`, `column_alignments?`, `text_height?`, `table_style?`, `layer?`, `color_index?`, **`placement_guard` [MANDATORY]**).
- Refuses any unguarded call (`INVALID_PARAMETERS`), enforces post-`GenerateLayout` + `RecomputeTableBlock(true)` zone & zero-collision verification atomically inside the AutoCAD transaction (`PLACEMENT_COLLISION` aborts cleanly leaving the DWG untouched), verifies via `inspect_entities`, and supports exact `rollback_operations`.

### 38. `recognize_architectural_plan`
- Read-only scoped architectural recognition & quantity takeoff engine (`window?`, `layers?`, `floor_label?`, `option_label?`, `blind_mode?`, `strip_block_names?`, `subdivide_open_plan_by_columns?`, `max_entities?`, `max_block_depth?`).
- Detects walls (double-line cut walls and single-line schematic walls `L05` with `thickness_mm = null` / `HeuristicEstimate`), columns, doors/windows/glazing partitions, fixtures/equipment (anonymous blocks, nested blocks, Xref base-plan blocks promoted prior to blind filtering, exploded polylines, and exploded `LINE+ARC` swing doors / furniture clusters), room boundaries (including oblique walls `L07` and curved `ARC`/bulge walls `L08`), Pass B blind nameless-room function inference (with explicit abstention `"chua_xac_dinh"`), `needs_confirmation[]`, and `AcDbTable`-ready `autocad_tables[]` payloads without mutating the DWG.
- **P0.2 (`v0.3.0-alpha.10`–`alpha.11`) Separated Door Metrics & 3-Way Parity:** Every opening reports structured `door_metrics` (`opening_width_mm`, `clear_width_mm`, `leaf_width_mm`, `frame_depth_mm`, `host_wall_thickness_mm`, `block_bbox_width_mm`, `block_bbox_depth_mm`, `metric_basis`) decoupling swing-arc bounding depth from jamb/frame depth, never defaulting missing `frame_depth_mm` to host wall thickness, and measuring face-mounted/exploded multi-leaf sliding & folding doors plus closed single-frame windows accurately. Door rows stay synchronized across JSON, native `AcDbTable` (`autocad_tables[]`, 10 columns), and Excel `Cua` (`scripts/export_takeoff_excel.py --verify-excel`).
- **P0.1/P0.2 (`v0.3.0-alpha.11`–`alpha.11.1`) Layered 2.5D Architectural Reasoning & SketchUp Intermediate Contract:** Retains `HIDDEN`/`DASHED` entities after excluding them from cut-plane room boundaries (`hidden_projection_entities_count`), extracts independent layered components (`layered_elements[]`: glass roofs, canopies, steel frames under slabs, balconies/loggias, pergolas, beams, voids, stair flights) supporting coexisting XY footprints at different vertical datums with **exact polygon-clipped** `spatial_relationships[]` (`area(A ∩ B) <= min(area(A), area(B))`, `0` violations), explicit `footprint_method` / `footprint_accuracy` (e.g. `convex_hull_fallback_over_open_members` on open `SteelFrame` envelopes), 6-state verification (`observed`, `inferred`, `dossier_verified`, `architect_confirmed`, `unknown`, `conflict`), strict `null` preservation for unverified `z_min_mm`/`z_max_mm`/slope/drainage, curved parapet balcony enclosure, stair-tread vs pergola separation, TCVN3/VNI decoding (`0` `'ngđ'` mojibake), mis-layered `DIM` opening recovery, slider arrow-filtered `frame_depth_mm`, and an `MCP_SketchUp`-compatible `sketchup_intermediate` payload (`auto_3d_generation_enabled = false`, data handoff only — no automated 3D generation).
- **P0.3 (`v0.3.0-alpha.10`–`alpha.11`) Architectural Space Taxonomy, Non-Boundary Exclusion & Multi-WC Disambiguation:** Classifies `void`, `skylight_void`, `open_void`, `stair_void`, `glass_roof`, `balcony_terrace`, `functional_zone`, `room`, and `merged_needs_review`; excludes `HIDDEN`/`DASHED`/`CENTER` section-cut lines into `excluded_non_boundary_handles[]` while retaining them for 2.5D projection analysis; detects overlay-layer `X`-crossed voids (`crossed_void_bays[]`) using exact polygon/diagonal containment (preventing false void tagging on adjacent curved slab edges); filters pergola/greenery false breaks into `rejected_false_gaps[]`; audits false splits/merges/overlaps (`space_topology_audit`); and stamps `room_code` + `disambiguation_signature` to separate identical-function rooms (e.g. `WC 03`/`WC 04`/`WC 05`).
- **P0 (`v0.3.0-alpha.9`) Identity, Role Taxonomy & Schedule Integrity:**
  - Every recognized opening, space, and wall carries a deterministic `StableTargetId` (`drawing_id`, `drawing_revision`, `entity_handle`, `block_instance_path`, `boundary_hash?`, `display_ref`); ephemeral indices (`OP-xx`, `SP-xx`) are presentation-only and never valid as sole edit-approval keys.
  - Strictly separates `OpeningRole` into `door`, `glazing_partition`, `window`, and `rough_opening_candidate`, quarantining non-opening voids (stair clearances, furniture bays, chases) in `rejected_false_gaps[]`.
  - Recovers mis-layered door/window blocks whose outer insert sits on wall/`0` layers while child entities lie on door layers, and recovers alphanumeric door/window tags placed on dimension layers (`KICHTHUOC`).
  - Door schedules (`autocad_tables[]` and Excel `Cua` sheet) emit verified original `project_mark` ONLY (or `"Chưa có mã (chờ KTS)"`), never ephemeral `OP-xx` IDs.
- **L01–L04 Architectural Intelligence Extensions (excludes `KTS_REVIEW*` diagnostic overlay layers):**
  - **L01 Rough Linework:** `micro_gaps[]` (collinear `0.05..35 mm` breaks with opposite-face continuity check & competing interpretations), paired-break rough opening candidates (`is_rough_candidate = true`, `mark_status = "unknown_width_only"`, never inventing door codes from width), `unclassified_strokes[]` (isolated free-end strokes `>= 300 mm`), 1D stroke raster-hole removal + exact orthogonal/oblique wall-face snapping, and mutually exclusive `virtual_closure_scenarios[]` (`approved_for_boq = false`).
  - **L02 Door & Glazing Reconciliation:** `door_tags[]` + `door_reconciliation` (short VNI prefix decoding `Ñ* -> Đ*`, preserving `D` vs `Đ`, `VK*`, `WS*`, `W*`, `CĐ*`, `CS*`, `CL*`, `S*`, `Dw`, `WvH`, separating `project_mark` from `OP-xx` instance ID, flagging missing/orphan/duplicate/width-conflict marks, and cross-checking schedule `AcDbTable`s).
  - **L03 Room Label Audit:** Strips standalone door marks and floor-level lines from `existing_name`, detects `X`-crossed double-height voids (`THÔNG TẦNG`), and surfaces `room_label_audit` (`labeled_and_consistent_ids`, `inferred_without_label_ids`, `merged_or_conflicting_ids`, `undetermined_space_ids`).
  - **L04 Floor Level & Datum Audit:** `floor_levels[]` + `floor_level_audit` distinguishing `finished_floor` (`NT`/`FFL`), `structural_slab` (`KC`/`SSL`), and `unspecified_surface`, strictly guaranteeing `entity_z_used_as_floor_level = false`.

### 39. `plan_drawing_completion`
- **Read-only, preview-first, idempotent architectural completion planner** (`approved_zone`, `window?`, `floor_label?`, `option_label?`, `include_review_overlay?`, **`approved_targets[]`** [mandatory `StableTargetId`], `text_height_mm?`, `paper_margin_mm?`, `sheet_scale?`, `subdivide_open_plan_by_columns?`).
- **P0.1 (`v0.3.0-alpha.10`) Semantic, Target-Identity & Leader-Path Guards:**
  - Enforces exact `drawing_id`, live `revision`, `boundary_hash`, and unique (`== 1`) target match; rejects bare `OP-xx`/`SP-xx` keys (`INVALID_PARAMETERS`), mismatched `drawing_id`/stale `revision` (`DRAWING_TOKEN_MISMATCH`), and missing `boundary_hash` (`INVALID_PARAMETERS`).
  - Cross-checks approved text semantics against detected `space_category`, `proposed_function_code`, contained fixtures, and target polygon (`semantic_checks[]`); rejects mismatches (`P0.1 SEMANTIC_MISMATCH`, e.g. labeling an empty `void`/`thong_tang` as WC/bedroom).
  - Checks room-polygon containment (`rect_inside_space_polygon`) before placing room labels; when a compact room falls back to a native AutoCAD **`MLeader` callout** (`proposed_mleaders[]`), verifies BOTH the external text landing box (`placement_guard`) AND the full leader path (`arrow -> landing -> dogleg -> text`, `LeaderPathAudit`) against `DIM`, `TEXT`, symbols, and geometry — failing closed with zero forced overlapping callouts when no unobstructed path exists.
- Enforces 1-to-1 idempotency (`idempotent_no_new_items = true` on re-runs, covering both `DBText` and `MLeader`) and never fabricates unapproved marks or floor levels.

### 40. `create_mleaders`
- Transactional creation of 1..=500 genuine native AutoCAD `MLeader` callouts (`arrow_point`, `waypoints?` [optional multi-segment detour vertices], `landing_point`, `text_position`, `text_anchor_side?`, `content`, `text_height`, `arrow_size?`, `dogleg_length?`, `text_style?`, `mleader_style?`, `layer?`, `color_index?`, `placement_guard?`, `check_leader_path?`).
- Explicitly sets dogleg direction (`SetDogleg`), selects a true Unicode-capable text style (skipping legacy non-Unicode `.Vn`/VNI TTF fonts), auto-centers `MText` vertically via `GeometricExtents`, enforces BOTH `placement_guard` on the landing box AND `P0.1 MLEADER_PATH_COLLISION` checks across **every polyline segment** (`arrow -> waypoints[] -> landing -> dogleg -> text`) against `DIM`/`TEXT`/symbols/geometry inside the transaction (aborting atomically on collision), verifies via `inspect_entities` (`entity_type = "m_leader"`), and supports exact `rollback_operations`.

### 41. `search_project_dossier`
- **Read-only 7-stage full-dossier search engine** (`active_window?`, `target_floor?`, `option_label?`, `include_active_drawing?`, `reference_dwg_paths?`, `requested_mark_prefixes?`, `max_items_per_drawing?`).
- Searches the active multi-sheet DWG plus optional read-only sibling `.dwg` files (via side-database `ReadDwgFile` without modifying any reference file) in strict architectural order:
  1. **Stage 1:** Current entity (`current_entity`)
  2. **Stage 2:** Similar entities on the same floor plan (`same_plan_peers`)
  3. **Stage 3:** Other floors of the same project (`other_floors_same_project`)
  4. **Stage 4:** Door schedule tables — both native `AcDbTable` and exploded `LINE + TEXT` schedules (`door_schedule_tables`)
  5. **Stage 5:** Door construction detail sheets (`door_details`)
  6. **Stage 6:** Elevations & sections (`elevations_and_sections`)
  7. **Stage 7:** General project notes & conventions (`general_notes_and_conventions`)
- Returns per-stage audit status (`hit` | `searched_no_hit` | `no_sheet_available_in_dossier`), recovered door marks/dimensions/levels/conventions with full provenance (`source_drawing`, `source_sheet`, `source_handles`, `stage_found`), per-sheet `grid_axes`, `key_dimensions_mm`, `section_callouts`, `detail_callouts`, `material_notes`, and `hatch_summaries`, `cross_drawing_alignment` (linking plans, elevations, sections, and detail sheets by grid/bay/dimension/level/callout with Anti-False-Identity `non_equivalent_same_material_separations[]` preventing distinct elements sharing the same material from being conflated), `door_schedule_origin_audit`, and per-claim `dossier_resolutions[]` (`verified_from_dossier` | `candidate_requires_confirmation` | `conflict_needs_architect` | `unknown_after_7_stage_search`). Concludes `UNKNOWN` only after all 7 stages are audited.

### 52. `validate_architectural_layout` (`v0.4.0-alpha.1`)
- **Read-only pre-write & active-drawing architectural collision validator** (`from_active_drawing?`, `window?`, `layers?`, `proposed_layout?`, `fixture_wall_tolerance_mm?`, `swing_clearance_mm?`, `unhosted_wall_distance_mm?`).
- Checks 5 architectural drafting defect classes:
  1. `FIXTURE_OVERLAP`: Overlapping equipment/sanitary/furniture footprints (permits inset fixtures like sink/cooktop hosted inside `casework`).
  2. `FIXTURE_WALL_COLLISION`: Fixtures penetrating wall/column solids beyond tolerance.
  3. `DOOR_SWING_COLLISION`: Exact 2D circular door-swing sector intersecting fixtures, walls, or opposing door leaves.
  4. `UNHOSTED_OPENING`: Floating doors/windows whose jamb endpoints lie beyond `unhosted_wall_distance_mm` (default `180 mm`) from any structural wall.
  5. `ROOM_TAG_CLASH`: Room labels/tags colliding with fixtures, walls, or other annotations.
- Returns `ready_to_write`, `blocker_count`, `warning_count`, and detailed `issues[]` with severity, overlap dimensions, and involved handles/IDs.

### 53. `import_block_from_dwg` (`v0.4.0-alpha.1`)
- **Preview-first (`dry_run` defaults to `true`)** external CAD library block inspector & importer (`source_dwg_path`, `block_names?`, `inspect_only?`, `overwrite_existing?`, `insert_instances[]?`, `drawing_token?`, `dry_run?`, `confirm_high_risk?`, `idempotency_key?`).
- **Inspect mode (`inspect_only = true`):** Reads external `.dwg`/`.dwt` via side-database `OpenForReadAndAllShare` (never modifies or locks the library DWG), reporting units, `suggested_scale_to_mm`, and all user blocks (`name`, `is_dynamic`, `attribute_tags`, `entity_count`).
- **Import & optional insert mode:** Clones selected block definitions (preserving Dynamic Block parameters & Attribute Definitions) via native AutoCAD `WblockCloneObjects` inside a rollback-capable transaction (`createdBlockJournal`), optionally inserts `BlockReference`s at requested WCS coordinates/rotations/scales/layers, verifies via re-read, and supports full `rollback_operations`.

### 54. `create_wall_chain` (`v0.4.0-alpha.2`)
- **Preview-first (`dry_run` defaults to `true`)** BIM architectural wall-chain generator (`points[]`, `thickness_mm`, `alignment?: "center"|"left"|"right"`, `closed?`, `layer?`, `miter_limit?`, `drawing_token?`, `confirm_high_risk?`, `idempotency_key?`).
- Generates closed `LWPOLYLINE` wall solids with analytical miter/bevel corner joints (open chains -> 1 closed polygon; closed perimeter loops -> outer & inner closed rings), auto-routing thickness `>= 180 mm` to `A-WALL` and `< 180 mm` to `A-WALL-PRTN`, with full idempotency and rollback.

### 55. `place_opening_in_wall` (`v0.4.0-alpha.2`)
- **Preview-first (`dry_run` defaults to `true`)** atomic wall-cutting & hosted opening placement tool (`wall_handle`, `offset_along_wall_mm`, `offset_mode?: "center"|"start"`, `opening_width_mm`, `opening_kind?: "door"|"sliding_door"|"window"|"cased_opening"`, `swing_side?: "left"|"right"`, `hinge_end?: "start"|"end"`, `block_name?`, `block_nominal_width_mm?`, `mark?`, `min_pier_mm?`, `drawing_token?`, `confirm_high_risk?`, `idempotency_key?`).
- Atomically deletes the unbroken rectangular host wall, creates closed left/right wall piers at any rotation angle, inserts either an aligned library block or crisp BIM door/window geometry (`A-DOOR`, `A-DOOR-SWNG`, `A-GLAZ`, `A-GLAZ-SILL`) + optional mark (`A-DOOR-IDEN` / `A-GLAZ-IDEN`), and supports 1-click full rollback restoring the original unbroken wall.

---

## Structured Error Codes

| Code | Meaning |
|---|---|
| `BRIDGE_OFFLINE` | Named Pipe not listening (AutoCAD closed or `MCPSTART` not running). |
| `NO_ACTIVE_DRAWING` | AutoCAD is open with zero active documents. |
| `DRAWING_TOKEN_MISMATCH` | Active drawing changed or was modified since planning. |
| `LAYER_LOCKED` | Target layer or entity's layer is locked. |
| `XREF_READ_ONLY` | Target layer or entity belongs to an External Reference. |
| `HANDLE_NOT_FOUND` | Referenced DWG handle does not exist or is erased. |
| `INVALID_GEOMETRY` | Non-finite coordinates, zero-length line, invalid radius, or out-of-bounds value. |
| `INVALID_PARAMETERS` | Schema/limit violation, unsupported method, or missing mandatory `placement_guard`. |
| `NO_SAFE_TABLE_LOCATION` | No collision-free empty area with required clearance exists inside the authorized sheet zone. |
| `PLACEMENT_COLLISION` | Post-layout bounds collide with an existing obstacle, leave the authorized zone, or obstacle scan was incomplete; transaction aborted atomically. |
| `HIGH_RISK_CONFIRMATION_REQUIRED` | Write blocked pending explicit confirmation (e.g., high-risk batch policy or `risk_of_plan_confusion = true` placement without `architect_confirmed_confusion_override = true`). |
| `UNSUPPORTED_SPACE` | Automated placement requested in an unsupported space (e.g. `PaperSpace`); refuses to silently fall back to `ModelSpace`. |
| `PERMISSION_DENIED` | Server or AutoCAD Bridge is in `read_only` mode, or DWG is read-only. |
| `VERIFICATION_FAILED` | Post-commit re-inspection disagreed with expected transaction outcome. |
| `IDEMPOTENCY_CONFLICT` | Same `idempotency_key` reused with a different operation payload hash (`v0.3.0-alpha.13` P0.4). |
| `OUTCOME_UNCERTAIN_SCOPE_LOCKED` | Previous write timed out or lost connection before response; scope is locked until `get_execution_receipt` / in-DWG `NOD["KTS_OP_RECEIPTS"]` reconciles actual commit status (`v0.3.0-alpha.13` P0.4). |
| `PROTOCOL_MISMATCH` | Server and Bridge protocol/version handshake incompatible (`v0.3.0-alpha.13` P0.4). |
| `TIMEOUT` | AutoCAD did not respond within timeout (e.g., modal dialog open). |

---

## Native AutoCAD 2026 WPF Plugin UI (`KTS BIM Studio`, `v0.4.0-alpha.3`)

In addition to the 55 MCP tools, `AutoCadMcpBridge.dll` registers a native dockable **WPF `.NET 8` PaletteSet** (`KTS BIM Studio`) with a collapsible 42 px vertical vector icon rail + hover tooltips and a native **`KTS BIM` Ribbon Tab**:

| AutoCAD Command | Action |
|---|---|
| `KTSUI` | Toggle the dockable `KTS BIM Studio` PaletteSet (5 tabs: Library, Architectural Drafting, 58 BIM Layers, QA & Excel, AI Bridge & Settings). |
| `KTSLIB` | Open `KTS BIM Studio` directly on **Thư viện Block BIM** (reads the shared `library_manifest.json` used by MCP tool `import_block_from_dwg`, inserts via `WblockCloneObjects` with zero stray layer leak). |
| `KTSWALL` | Open **Vẽ Kiến trúc (KTS)** (custom numeric `mm` wall chain, wall-cut & hosted opening, structural grid & columns, stair U/I with live `2h+b` formula, void/shaft `X`, room boundary area + FFL `NPT`, and auto-numbering). |
| `KTSLAYERS` | Open **58 Layer BIM** (live standard/stray layer audit, 1-click load 58 layers + purge-proof swatch legend, instant `A0–A2` ↔ `A3–A4` plot lineweight switcher). |
| `KTSCHECK` | Open **Kiểm lỗi & Xuất Excel** (active-drawing audit with click-to-zoom issue list). |

Headless safety: `EnsureRibbonTabDeferred()` checks `AUTOCAD_MCP_NO_UI=1` and guards `ComponentManager.Ribbon` so `accoreconsole.exe` batch sessions remain unaffected.
