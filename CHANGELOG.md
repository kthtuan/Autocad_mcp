# Changelog

All notable changes to `MCP_AutoCAD` will be documented in this file.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and Semantic Versioning.

## [0.3.0-alpha.11] - 2026-12-29

### Added & Fixed (P0.1/P0.2 Layered 2.5D Spatial Reasoning, P0.3 Cross-Drawing Alignment & Anti-False-Identity, P0.4 Corpus-B Glass Canopy Verification, P0.5 Alpha.10 Bug Fixes, P1 Skill Vertical Upgrade & P2 Untouched `Corpus-F` 4-Mode Evaluation)
- **P0.1 & P0.2 — Layered Architectural Elements & 2.5D Spatial Relationships (`crates/project-schema/src/kts.rs`, `crates/recognition/src/spatial_25d.rs`, `elements.rs`, `model.rs`, `scripts/export_takeoff_excel.py`):**
  - Added independent layered element extraction (`GlassRoof`, `Canopy`, `RoofOverhang`, `Pergola`, `Balcony`, `Loggia`, `Terrace`, `Slab`, `Beam`, `SunLouver`, `SkylightVoid`, `AtriumVoid`, `OpenVoid`, `StairFlight`, `StairLanding`, `StairUpperRun`, `StairLowerRun`, `SteelFrame`) allowing multiple elements to coexist on overlapping XY footprints at different vertical datums.
  - Retained `HIDDEN`/`DASHED` entities after excluding them from cut-plane room boundaries (`hidden_projection_entities_count`) to infer concealed/projected components (`projection_type = hidden_under_slab | overhead_above_cut | visible_below_cut | cut_in_plane | projected_outline`).
  - Added full 2.5D schema (`element_id`, `element_type`, `footprint_polygon`, `z_min_mm`, `z_max_mm`, `reference_level`, `elevation_references[]` separating FFL/SSL/slab soffit/beam soffit/roof top/steel-frame bottom/connection elevation, `projection_type`, `spatial_relationships[]`, `source_evidence[]`, `verification_status` 6-state: `observed`, `inferred`, `dossier_verified`, `architect_confirmed`, `unknown`, `conflict`), keeping missing Z/slope/drainage strictly `null`.
  - Prepared `MCP_SketchUp`-compatible intermediate export (`SketchUpIntermediateExport`, `*_sketchup_intermediate.json`) with **`auto_3d_generation_enabled = false`** (data contract only — no automated 3D generation), and added a 7th Excel sheet `CauKien_25D` plus separated `Dày tường chứa (mm)` column on `Cua` (`--verify-excel` 3-way sync PASS).
- **P0.3 — Cross-Drawing Alignment & Anti-False-Identity Guard (`crates/recognition/src/dossier.rs`, `bridges/autocad-dotnet/ProtocolModels.cs`, `Handlers/ReadHandlers.cs`):**
  - Extended `search_project_dossier` extraction with architectural `Hatches` (`DossierHatchItemDto`), per-sheet `grid_axes`, `key_dimensions_mm`, `section_callouts`, `detail_callouts`, `material_notes`, and `hatch_summaries`.
  - Fixed `detect_floor_hint` so `"MAT BANG MAI KINH"` (glass canopy plan) is no longer misclassified as `"Tầng Mái"` (roof level).
  - Added `CrossDrawingAlignmentReport` grouping plans, elevations, sections, and detail sheets by grid axes, bay spans, section/detail refs, dimensions, levels, and materials — with strict Anti-False-Identity separation (`non_equivalent_same_material_separations[]`) preventing distinct elements sharing the same name/material from being conflated.
- **P0.4 — Mandatory `Corpus-B` Glass Canopy Verification (`Trục 1–1a / A–B`, Balcony `SP-09`):**
  - Cross-checked `SH-36 (KT-11)`, `SH-37 (KT-10)`, `SH-38 (KT-12)`, `SH-39 (KT-13)`, `SH-40 (KT-14/15/16)`, `SH-32 (MC A-A)`, `SH-34 (MĐ 6-1a)`, and Floor 1 live on AutoCAD 2026 (`b27b5b9` clean).
  - Verified live: `EL25D-07` (`steel_frame`, `hidden_under_slab`) `below -> EL25D-02` (`balcony`, `ov=3.385 m²`, `inferred`), `EL25D-05` (`glass_roof`, `8.497 m²` exposed) `supported_by -> EL25D-07`, and Anti-False-Identity separated `XEL-01` (Front Canopy) ≠ `XEL-02` (Axis 5 / WC01) ≠ `XEL-03` (Roof Skylight). Answered all 8 mandatory questions with sheet/handle/geometry provenance, flagging real conflicts (`SH-32 +3.260` vs `SH-34 +3.210` vs `SH-38 +3.410`) and `unknown`s (slope/drainage/anchor bolts/actual sloped glass area).
- **P0.5 — Fixed All 6 Remaining `alpha.10` Issues (`elements.rs`, `spaces.rs`, `rough_doors_levels.rs`, `lib.rs`):**
  - Recovered exploded multi-leaf folding doors (`Corpus-E` `D2` `3600 mm`: `404F22:1B28`, `404F22:1B29`) and `19` closed `CUA SO` single-frame windows.
  - Filtered pergola (`NTHAY`/`NTHAY2`/`NETTHAY`) and greenery/planter (`HATCH-TREE`) false breaks into `rejected_false_gaps[]` (`Corpus-E`: `0` pergola rough candidates, `58` rejected false gaps, pergola promoted to `EL25D-02` `18.684 m²`).
  - Fixed curved slab `SP-08` (`1.45 m²`) on `Corpus-E` by requiring exact polygon/diagonal containment for `CrossedVoidBay` instead of loose AABB overlap (`SP-08` no longer misclassified as `void`).
  - Decoupled `frame_depth_mm` from `host_wall_thickness_mm` across recognized & rough openings (never defaulting missing frame depth to host wall thickness; CAD door table expanded to 10 columns).
  - Verified live Unicode `MLeader` `151542A7` on `Corpus-B` after fresh DWG reopen (`geometry_text == geometry_plain_text == expected`, `no_unicode_duplication = true`, `idempotent_no_new_items = true`, `rollback_verified = true`) with clean before/after full & close-up PNG captures.
- **P1 & P2 — Co-Developed `Skill_autocad` Vertical Upgrade (`6eadabd`, `40/40` tests, Draft PR #1, `6` read-only tools) & Independent 4-Mode Evaluation on Untouched Sealed `Corpus-F`:**
  - Verified `Corpus-B, C, D, E` regressions (`92/92` Rust tests, unified clean binaries `b27b5b9`) and ran a strict 4-mode evaluation on a brand-new untouched 3-DWG architectural holdout **`Corpus-F`** (`194` sheets, `3/3` original DWG SHA-256 unchanged, never tuned), scoring both missed (`bỏ sót`) and extra false-positive (`nhận diện thừa`, e.g. `EL25D-03` pergola on stair treads) objects.

## [0.3.0-alpha.10] - 2026-12-29

### Fixed & Added (P0.1 Semantic & MLeader Path Write Guards, P0.2 Separated Door Metrics & 3-Way Sync, P0.3 Void/Non-Boundary/WC Disambiguation, Xref Base-Plan Hardening, P1 Skill Upgrade & P2 4-Mode + Sealed `Corpus-E` Evaluation)
- **P0.1 — Semantic Write Guards, MLeader Path Collision & Unicode Font Resolution (`crates/recognition`, `crates/mcp-server`, `bridges/autocad-dotnet`):**
  - Audited prior `Corpus-B` `MLeader` `151542A7` defect (`SP-01` was an open void/glass roof `1.03 m²` mistakenly labeled as bedroom WC with a leader slashing across text/DIMs and corrupted by a legacy VNI font).
  - Added semantic compatibility validation (`SemanticCompatibilityReport`) cross-checking approved annotation text against target space category, inferred function, contained fixtures, and target polygon; blocks mismatches (`SEMANTIC_MISMATCH`) such as labeling an empty `void`/`thong_tang` as a WC or habitable room.
  - Added leader-path segment intersection checks (`segment_intersects_rect`, `LeaderPathAudit`, `check_leader_path`) across `arrow -> landing -> dogleg -> text` against `DIM`, `TEXT`, symbols, and architectural geometry in both Rust `plan_drawing_completion` and C# `WriteHandlers.cs` (`MLEADER_PATH_COLLISION` atomic transaction abort).
  - Enforced strict target pinning (`drawing_id`, live `revision`, `boundary_hash`, and exact unique `== 1` entity match) before every write; live raw JSON-RPC rejection proofs (`6/6`) verified on AutoCAD 2026 (`4edc609` clean).
  - Fixed `ResolveUnicodeFriendlyTextStyle` to skip legacy non-Unicode `.Vn`/VNI TTF fonts so Vietnamese Unicode renders accurately in `MLeader` / `MText` / `DBText`.
- **P0.2 — Separated Door Metrics & 3-Way JSON/CAD-Table/Excel Parity (`crates/recognition`, `scripts/export_takeoff_excel.py`):**
  - Added structured `DoorMetrics` separating `opening_width_mm`, `clear_width_mm`, `leaf_width_mm`, `frame_depth_mm`, `block_bbox_width_mm`, and `block_bbox_depth_mm` — never substituting swing-arc bounding depth for frame depth.
  - Fixed `Corpus-C` 6× `780 mm` swing doors (`opening=780`, `clear=660`, `leaf=680`, `frame_depth=100`, `bbox=780×780 mm`) and `Corpus-D` `OP-03` face-mounted slider (`opening=1200`, `clear=1200`, `leaf=1100`, `frame_depth=245`, `bbox=1800×245 mm`).
  - Synchronized final recognized opening columns across JSON, native AutoCAD `AcDbTable`, and Excel `Cua` sheet with automated `--verify-excel` parity checks (`sync_pass = true`, `governance_pass = true` across `Corpus-C` `21/21`, `Corpus-D` `7/7`, and `Corpus-E` `50/50`).
- **P0.3 — Architectural Space Recognition, Non-Boundary Filtering & Multi-WC Disambiguation (`crates/recognition`, `dossier.rs`):**
  - Expanded `SpaceCategory` with `Void`, `SkylightVoid`, `OpenVoid`, and `GlassRoof`; added overlay-layer `X`-void detection (`crossed_void_bays[]`), `SpaceTopologyAudit` (false splits, merged rooms, overlapping polygons), and `excluded_non_boundary_handles[]` filtering `HIDDEN`/`DASHED`/`CENTER` section-cut lines (fixing `Corpus-D` `14B4AC` false room split from `8 -> 6` true spaces).
  - Added `room_code` + `disambiguation_signature` accurately distinguishing identical-function WCs (`WC 03 / WC 04 / WC 05` on `Corpus-C`; `WC 02 / WC 03 / WC 04` on `Corpus-E`).
  - Excluded `DANH MỤC BẢN VẼ` / `DRAWING LIST` sheets (`drawing_list_sheets_excluded`) and added attributed door-detail block mark extraction in `dossier.rs`.
- **Xref Base-Plan Hardening (`bridges/autocad-dotnet/Handlers/ReadHandlers.cs`, `crates/recognition`):**
  - Guarded degenerate curves/zero-length bulged polylines/splines inside Xref blocks against `eInvalidInput`, added transaction-safe `tr.GetObject` BTR lookup, nested-block window culling, and Xref depth-1 entity & nested-block promotion before `apply_blind_filter` (enabling live recognition on Xref-based multi-DWG architectural dossiers such as sealed `Corpus-E`).
- **P1 & P2 — Co-Developed `Skill_autocad` Upgrade (`04cdf5d`, `39/39` tests, PR #1 Draft) & Independent 4-Mode Evaluation (`Corpus-C` & Sealed New `Corpus-E`):**
  - Ran all 4 modes (`AI+MCP`, `AI+MCP+Skill`, `AI+MCP+Full Dossier`, `AI+MCP+Skill+Full Dossier`) on unified clean binaries (`4edc609`, `88/88` Rust tests, `0` privacy leaks to Skill) across `Corpus-C` (`70%` masked) and completely new sealed multi-DWG Xref project `Corpus-E` (`70%` masked, `17/17` original DWG SHA-256 unchanged).

## [0.3.0-alpha.9] - 2026-12-29

### Fixed & Added (P0 6-Issue Review Fixes, P1 7-Stage Full-Dossier Search, P2 7-Field Skill Reasoning, P3 `L05–L12` Rough Suite & P4 3-Mode + Sealed `Corpus-D` Evaluation — 41 MCP Tools)
- **P0 — Stable Target Identity, Opening Taxonomy, Schedule Integrity & Native `MLeader` Callouts (`crates/project-schema`, `crates/recognition`, `crates/mcp-server`, `bridges/autocad-dotnet`, `scripts/export_takeoff_excel.py`):**
  - Added deterministic `StableTargetId` (`drawing_id`, `drawing_revision`, `entity_handle`, `block_instance_path`, optional `boundary_hash`, `display_ref`) across recognized entities; `plan_drawing_completion` strictly requires `approved_targets[]` and rejects bare `OP-xx`/`SP-xx` ephemeral keys (`INVALID_PARAMETERS`) or stale revisions/hashes (`DRAWING_TOKEN_MISMATCH`).
  - Enforced original `project_mark`-only output in both AutoCAD `"BẢNG THỐNG KÊ CỬA"` (`autocad_tables[]`) and Excel `Cua` sheet (`"Chưa có mã (chờ KTS)"` when untagged; `0` ephemeral `OP-xx` codes in Column 0).
  - Separated `OpeningRole` into `door`, `glazing_partition`, `window`, and `rough_opening_candidate`, parking non-opening voids in `rejected_false_gaps[]`; recovered mis-layered opening blocks (`KX- NET TUONG`/`0` inserts with `CUA DI` children) and alphanumeric tags on `KICHTHUOC` (`WS1`).
  - Added room-polygon containment verification (`rect_inside_space_polygon`) in `plan_drawing_completion` and native AutoCAD **`MLeader`** tool **#40 `create_mleaders`** (with `SetDogleg`, `text_anchor_side`, vertical `GeometricExtents` auto-centering, `placement_guard` on landing text box, idempotency, reopen verification, and exact rollback).
  - Reconciled real origin of `CD-01…CD-04` across `Corpus-A`, `Corpus-B`, `Corpus-C`, and `Corpus-D` via `door_schedule_origin_audit`, confirming `CD-01…CD-04` was an illustrative spec example not present in any of the 4 real architectural projects.
- **P1 — 7-Stage Full-Dossier Search Tool #41 (`search_project_dossier`, `crates/recognition/src/dossier.rs`, `bridges/autocad-dotnet/Handlers/ReadHandlers.cs`):**
  - Scans all sheets/frames in the active DWG plus optional read-only sibling `.dwg` files (`ReadDwgFile` side-database, preserving source SHA-256 unchanged) in strict 7-stage order: (1) Current entity → (2) Same-plan peers → (3) Other floors same project → (4) Door schedule tables (`AcDbTable` + exploded `LINE+TEXT`) → (5) Door construction details → (6) Elevations & sections → (7) General project notes & conventions. Concludes `UNKNOWN` only after all 7 stages are audited.
- **P2 — Co-Developed `Skill_autocad` Structured 7-Field Reasoning (Draft PR #1, `9393645`, `37/37` tests, exact `6` read-only tools):**
  - Added `full_dossier_search` and `structured_reasoning` guide topics, mandatory 7-stage `dossier_search_audit` gate blocking premature `UNKNOWN`, and mandatory 7-field `structured_reasoning` schema (`observed_data`, `supporting_evidence`, `contradicting_evidence`, `competing_interpretations`, `next_info_to_search`, `conclusion_and_confidence`, `implementation_conditions`).
- **P3 — Extended Rough-Plan Suite (`L05–L12`, Live AutoCAD 2026):**
  - Added single-line schematic wall detection (`L05`, `thickness_mm = null`, `HeuristicEstimate`), exploded `LINE+ARC` swing-door detection (`L06`/`L12`), oblique wall face pairing & 42 mm RDP polygon simplification (`L07`), curved `ARC`/bulge wall room tracing (`L08`), empty townhouse abstention (`L09`), exploded geometry furniture/sanitary detection (`L10`), missing-info abstention (`L11`), and multi-sheet 7-stage dossier recovery (`L12`).
- **P4 — Independent 3-Mode Evaluation (`Corpus-C` 70% Masked & Sealed Zero-Shot Holdout `Corpus-D`):**
  - Evaluated `AI + MCP` vs `AI + MCP + Skill` vs `AI + MCP + Skill + Full Dossier` on frozen binaries (`4826228` / `9393645`) over live AutoCAD 2026 (`25.1.0.0`, `84/84` Rust tests, `37/37` Skill tests, `0` privacy leaks to Skill).
  - Logged 4 honest zero-shot findings discovered on untouched sealed `Corpus-D` for `v0.3.0-alpha.10` (`DRAWING LIST` exclusion in `dossier.rs`, TCVN3/attributed door-detail extraction, `HIDDEN`/`DASHED` non-wall linetype filtering, and overlay-layer `X`-void + face-mounted sliding-door clear-opening width measurement).

## [0.3.0-alpha.8] - 2026-12-28

### Fixed & Added (Parallel `Skill_autocad` Co-Development, L01–L04 Architectural Intelligence, Bare `.dxf` `capture_view` & Idempotent `plan_drawing_completion` — 39 MCP Tools)
- **Bare `.dxf` `capture_view` Fix (`bridges/autocad-dotnet/Handlers/WriteHandlers.cs`):**
  - Fixed `[InternalError] eInvalidInput` when plotting bare `.dxf` `Model` layouts whose saved plot device is `"None"` by falling back to a clean `PlotSettings(layout.ModelType)`, computing padded WCS extents via `db.UpdateExt(false)`, and applying `SetPlotWindowArea` + `SetPlotType(Window)` prior to `SetStdScaleType(ScaleToFit)` + `SetPlotCentered(true)`. Verified live on `L01` `.dxf` in AutoCAD 2026.
- **Dangling Endpoint Provenance (`crates/geometry-core/src/topology.rs`):**
  - Added `dangling_endpoints: Vec<DanglingEndpoint>` (`handle`, `layer`, `point`) to `analyze_geometry_quality` so open wall breaks and free stroke ends return exact entity provenance.
- **L01 Rough Linework, L02 Door Reconciliation, L03 Room Audit & L04 Floor Level Audit (`crates/recognition/src/rough_doors_levels.rs`, `model.rs`, `elements.rs`, `lib.rs`):**
  - **L01:** Added `micro_gaps[]` (`5.001 mm` single-face break with opposite continuous face detection & competing interpretations), paired-break rough opening candidates (`900.0 mm` with jamb caps, `mark_status = "unknown_width_only"` without fabricating `D1`), `unclassified_strokes[]` (`1300.0 mm` free-end single stroke), 1D raster-hole removal + exact orthogonal wall-face polygon snapping (`23.69 m²`, `26.20 m`), mutually exclusive `virtual_closure_scenarios[]` (`12.00 + 11.60 m²` vs `23.69 m²`, `approved_for_boq = false`), and strict exclusion of `KTS_REVIEW*` diagnostic overlay layers from physical recognition.
  - **L02:** Added short VNI prefix decoding (`Ñ4 -> Đ4`, `Ñn -> Đn`, `Ñv -> Đv`), `D` vs `Đ`-preserving `door_tags[]` (`Đ*`, `D*`, `VK*`, `WS*`, `W*`, `CĐ*`, `CS*`, `CL*`, `S*`, `Dw`, `WvH`), instance-vs-type separation (`OP-xx` vs `project_mark`), cross-instance width-conflict detection, and `AcDbTable` door schedule reconciliation.
  - **L03 & L04:** Stripped standalone door tags and level lines from `RecognizedSpace.existing_name`, added `room_label_audit`, and added `floor_levels[]` + `floor_level_audit` (`finished_floor` `NT`/`FFL` vs `structural_slab` `KC`/`SSL` vs `unspecified_surface`, strictly enforcing `entity_z_used_as_floor_level = false`).
- **Guarded Idempotent Completion Tool #39 (`plan_drawing_completion` in `crates/mcp-server`):**
  - Preview-first planner for `KTS_REVIEW_*` overlays and architect-approved `KTS_COMPLETED_*` room/door/level annotations with conservative Vietnamese `DBText` bounds, concentric local-neighborhood placement (`±1.8 m -> ±4.2 m -> ±7.5 m`), `placement_guard`, and 1-to-1 idempotency (`idempotent_no_new_items = true`, `0` duplicates on re-run).
- **Verification (`docs/TEST_REPORT_v0.3.0-alpha.md`, commit `0c41c1f` `tree=clean`, `80/80` Rust tests):** Live AutoCAD 2026 verification across `L01`, stratified `0% / 30% / 70% / 100%` progressive masking on 5 views across `Corpus-C`, `Corpus-B`, and `Corpus-A`, guarded completion + idempotency + fresh reopen + rollback, and two isolated same-model `Skill OFF` vs `Skill ON` live experiments.

## [0.3.0-alpha.6] - 2026-12-28

### Fixed & Added (Verified Empty-Zone Placement Engine, Universal Collision Guard & In-Place `AcDbTable` Relocation)
- **Universal Verified Placement Engine (`crates/geometry-core/src/placement.rs`, `crates/mcp-server/src/service.rs`, `mcp.rs` — 38 MCP Tools):**
  - Integrated deterministic 2D empty-zone detection, collision checking, and nearest-free-spot suggestion (`Rect`, `Stop`, `Scene::validate`, `Scene::suggest`) with rotated-sheet coordinate transforms (`sheet_rotation_deg`), scale-aware paper margin clearance (`paper_margin_mm * sheet_scale`), sequential multi-object batch reservation, and strict fail-closed handling (`NO_SAFE_TABLE_LOCATION`, `PLACEMENT_COLLISION`, `UNSUPPORTED_SPACE`).
  - Added read-only preview tool **`plan_object_placement`** supporting new `AcDbTable` specs, in-place relocation of existing tables (`existing_table_handle` + `table_update`), and generic footprints for `TEXT`, `MTEXT`, `DIM`, symbols/blocks, and annotations.
  - Made `placement_guard` **mandatory** on `create_tables` and switched `create_tables.dry_run` default to **`true`** (preview-first); hooked optional transactional `placement_guard` onto `create_texts`, `create_mtexts`, `create_dimensions`, `insert_blocks`, and `modify_entities`.
- **AutoCAD .NET Bridge Post-Layout Measurement, Complete Obstacle Scan & Exact `AcDbTable` Relocation/Rollback (`bridges/autocad-dotnet`):**
  - Added `measure_table_layout` (guaranteed `tr.Abort()` dry-run after real `GenerateLayout()` + `RecomputeTableBlock(true)`) and `scan_placement_obstacles` (rejects non-ModelSpace with `UNSUPPORTED_SPACE`, skips hidden/frozen layers while protecting locked/Xref layers, expands enclosing sheet-frame blocks & hollow frame polylines into real border edges + inner logos/titleblock/attributes).
  - Enforced atomic in-transaction `EnforcePlacementGuardInTransaction` before `Commit()` so any collision, out-of-zone overhang, word-wrap overflow, or incomplete scan aborts cleanly with zero DWG mutation.
  - Added in-place `table_update` on `modify_entities` (preserving exact DWG handle without duplicating tables), fixed AutoCAD `*T` anonymous block grid regeneration (`RecomputeTableBlock(true)` + modern `Columns`/`Rows` API + proportional cell margins), and upgraded `EntitySnapshot` / `RestoreEntitySnapshot` to preserve full `Table` XYZ position, dimensions, cell texts/heights/alignments, and cell margins (`0.0000 mm` exact rollback).
  - Upgraded `crates/recognition` CAD table formatting to proper Vietnamese Unicode with human-readable statuses (`"Đủ bằng chứng sơ bộ"`, `"Chờ xác nhận"`), content-aware column widths, and column alignments (`center`/`left`/`right`).
- **P0 Placement Safety Hardening (`crates/validation`, `bridges/autocad-dotnet`, `crates/mcp-server`):**
  - Enforced mandatory `placement_guard` on `modify_entities` whenever moving, rotating, scaling, or updating content (`table_update`) of an `AcDbTable` (both Rust validation and C# bridge defense-in-depth).
  - Enforced strict `exclude_handles` governance: creation tools reject any external `exclude_handles`, while `plan_object_placement` and `modify_entities` only permit handles verified as actively relocating in the same operation/batch.
  - Added conservative child-entity WCS bounding measurement for non-uniformly scaled/mirrored `BlockReference`s (recovering `21` previously unmeasurable real blocks) and strict fail-closed blocking (`complete = false`, `INCOMPLETE_SCAN`, `PLACEMENT_COLLISION`) whenever any visible potentially-affecting entity remains unmeasurable.
- **P1 Architectural Sheet Layout Intelligence (`crates/recognition/src/layout.rs`, `plan_object_placement`):**
  - Recognizes floor plans, drawing titles, floor/option/scale metadata, and annotation text heights inside the target sheet (`sheet_context`).
  - Prioritizes placing schedules near their matching source floor plan, explicitly flags risk of confusion with competing plans (`ambiguous_near_other_plan`), computes a 5-factor presentation scorecard (`alignment`, `whitespace`, `reading_order`, `text_scale`, `sheet_balance`), automatically recommends a dedicated schedule sheet (`recommend_dedicated_schedule_sheet`) when in-sheet space is insufficient or ambiguous, and supports architect-selectable multi-zone side-by-side previews (`candidate_zones[]`, `preferred_zone_id`).
- **Post-PR #8 P0 Placement Governance & P1 Architectural Layout Hardening (`crates/project-schema`, `crates/validation`, `crates/recognition/src/layout.rs`, `crates/geometry-core/src/placement.rs`, `crates/mcp-server`, `bridges/autocad-dotnet`):**
  - **P0.1 Single-Plan Synchronization:** Synchronized `selected_zone_id`, `approved_zone`, `items[*].proposed_position` / `proposed_bounds` / `translation_wcs`, `recommended_placement_guard`, and `drawing_token` to the exact same selected candidate plan (aborting with `DRAWING_TOKEN_MISMATCH` if the drawing mutates mid-preview).
  - **P0.2 Strict No-Silent-Zone-Switching:** When the architect's `preferred_zone_id` is infeasible (including partial batch fits), returns `selection_status = "PREFERRED_ZONE_INFEASIBLE"`, `ready_to_execute = false`, `recommended_placement_guard = None`, and actionable `execution_blocked_reason` without ever silently switching zones to write DWG.
  - **P0.3 Plan-Confusion Write-Lock:** Blocked automatic DWG writes whenever `risk_of_plan_confusion == true` in both Rust validation and C# AutoCAD Bridge (`HIGH_RISK_CONFIRMATION_REQUIRED`) unless explicitly overridden (`architect_confirmed_confusion_override = true`) after architect preview.
  - **P0.4 Full-Batch Candidate Zone Evaluation:** Evaluated every table in the batch sequentially inside every candidate zone (`placed_count / total_items_in_batch`, `CandidateZoneItemPreview[]`, `PARTIAL_BATCH_FIT_k_OF_n`).
  - **P1 Multi-Option Disambiguation, Convention Learning & Template Proposal:** Added drawing-wide sheet frame recognition (`SheetFrameInfo`), same-floor different-option disambiguation (`same_floor_other_option_plan_ids`, `cross_option_confusion`, restricting positional option fallback strictly to repeated-floor rows), drawing convention learning (`DrawingLayoutConventions` preferring title-declared scale), template-matched `DedicatedScheduleSheetProposal` (`requires_architect_approval = true`), and separate `geometric_safety_verdict` vs `architectural_layout_verdict` reporting.
  - **Live 3-Corpus Bridge & Numerical Stability Fixes:** Prevented dry-run `MeasureTableLayout` clones, `CaptureView`, read-only `ScanPlacementObstacles`, and non-entity AutoCAD bookkeeping events (`SortentsTable`/`DBDictionary`/extents cache) from drifting `drawing_token` revisions; added `1e-6 mm` IEEE-754 tolerance to flush boundary/clearance checks (`Rect::inside` / `Rect::overlaps`).
  - **Verification (`docs/TEST_REPORT_v0.3.0-alpha.md`, commit `9ea321e` `tree=clean`):** `77/77` Rust tests + live AutoCAD 2026 verification across copies of all 3 real architectural corpora (`Corpus-A` `EB17` 5/5 P0/P1 checks + `Geo=PASS` / `Arch=NEEDS_ARCHITECT_DECISION` + separate rollback `0.0000 mm`, `Corpus-B` 2-table batch in same frame `Geo=PASS` / `Arch=GOOD` + reopen `0,0` collisions, `Corpus-C` 37,833-entity drawing partial-fit fail-closed + balanced 2-table batch `Geo=PASS` / `Arch=ACCEPTABLE_WITH_NOTES` + reopen `0,0` collisions).
- **Verification (`docs/TEST_REPORT_v0.3.0-alpha.md`, commit `c92605e` `tree=clean`):** `74/74` Rust unit & integration tests + `14/14` live AutoCAD 2026 P0/P1 placement tests + live in-place `EB17` relocation on a copy of `Corpus-A` (`0` collisions, fresh AutoCAD 2026 reopen verified, full-sheet before/after & close-up visual inspection, and separate-copy rollback `PosDelta = 0.0 mm`, `BoundsDelta = 0.0000 mm`).

### Fixed & Added (P0.1 Takeoff Governance, P0.2 Wall Deduplication, P0.3 Strict Evaluator & Pass B-strict)
- **P0.1 Anti-Tamper Takeoff Governance (`crates/recognition/src/model.rs`, `scripts/export_takeoff_excel.py`):**
  - Replaced unsafe `DirectMeasurement` serde/Python defaults with `MeasurementKind::Unknown` so missing measurement fields are always blocked.
  - Added deterministic `boundary_hash` on `RecognizedSpace` so geometry edits invalidate prior approvals.
  - Separated immutable machine-generated Excel columns (`Nguồn đo gốc`, `Mã khóa đo & ranh`, `Trạng thái ranh gốc`, `Trạng thái trùng tường`) from manual replacement & approval fields (`Số đo thay thế đã kiểm chứng`, `Bằng chứng / Mã đường bao duyệt`, `Đơn vị`, `Người duyệt`, `Thời điểm`, `Trạng thái duyệt`, `Xác nhận tách/duyệt ranh`), preventing label edits (`G`/`K`) from legitimizing estimated or merged quantities.
  - Replaced silent `MAX(0, ...)` clamping with explicit `"LỖI: ..."` error guards rejecting negative numbers, non-positive heights (`<= 0`), blank opening deductions, and opening deductions exceeding wall area (`L*H > I*K`), while permitting explicit `0` when zero openings exist and displaying `Số dòng đủ điều kiện` (`=COUNT(...)` / `=COUNTIFS(...)`) separately from confirmed and pending totals.
  - Added `--verify-excel <xlsx> --source-json <json>` MCP re-import audit detecting tampered read-only columns or stale `boundary_hash`.
- **P0.2 Wall Deduplication, Door-Layer Exclusion & Cross-Section Validation (`crates/recognition/src/elements.rs`, `model.rs`, `lib.rs`):**
  - Excluded door/glazing layers (`NCUA` / `DOOR`) and stair treads from masonry wall takeoff while retaining shell barriers for room enclosure (`0` door-layer walls across all 6 live plans).
  - Recorded full multi-segment provenance (`WallSegmentRef`: handle, segment index, layer, elevation, block path) and per-attribute `WallAttributeMeasurements` (`footprint_area`, `length`, `thickness`, `height`).
  - Added 2D geometric wall-strip overlap reconciliation (`reconcile_wall_overlaps`) within matching Z elevation bands (`|dZ| <= 50 mm`), excluding exact duplicates (`ExactDuplicateExcluded`), quarantining partial/ambiguous overlaps (`OverlapConflictNeedsReview`) into `Can_XacNhan`, preserving perpendicular L/T corner junctions and stacked multi-floor instances, and eliminating all `< 1 mm` unique duplicate wall pairs (`0` remaining across all 6 live plans).
  - Added ray-cast cross-section uniformity validation on multi-vertex closed cut-wall polylines (`> 4` vertices) so stepped/non-uniform walls keep exact `footprint_area = DirectMeasurement` while marking inferred `length`/`thickness` as `HeuristicEstimate`.
- **Section-2 Blind & `Pass B-strict` Improvements (`crates/recognition/src/spaces.rs`, `elements.rs`):**
  - Fixed whole-word Vietnamese token matching (`contains_vi_token`) so `"ĐA NĂNG"` never matches `"ĂN"`, separated `"THỜ"` from `"ĐA NĂNG"` in conflict detection, and added blind multi-zone dual-cluster & engulfed wide-slider leak detection (`MergedNeedsReview`).
  - Distinguished stair flights (`o_thang`) strictly inside a space from adjacent stair halls (`sanh_thang`), returned neutral `san_ngoai_troi` for exterior yards in blind mode instead of guessing front vs rear, separated `geometry_plus_layer` from `geometry_plus_name` (`0` block-name hints in `Pass B-strict`), and filtered tiny inaccessible zero-door/zero-fixture shafts.
- **Verification (`docs/TEST_REPORT_v0.3.0-alpha.md`, `RunID = 20261228_164127`):** `61/61` Rust tests (including L/T/stepped/duplicate/Z-floor walls and standalone interior-hole CW subtraction) + single-run live AutoCAD 2026 batch across 5 regression plans + 1 unseen zero-shot `Corpus-C` plan (`Pass A / B / B-strict`) + native `AcDbTable` (`EB17`) fresh reopen check + live Microsoft Excel 16.0 negative/positive/error-guard round-trip & `--verify-excel` audit.

## [0.3.0-alpha.1] - 2026-12-28

### Added (Architectural Recognition, Blind Inference, Native `AcDbTable` & 6-Sheet Takeoff — 37 MCP Tools Total)
- **Architectural Recognition Engine (`crates/recognition` + MCP tool `recognize_architectural_plan`):**
  - Read-only scoped architectural recognition of cut walls, structural columns (anonymous blocks & closed rectangular polylines on any non-overlay layer), doors/windows, fixtures/equipment (anonymous blocks, named blocks, exploded polylines, ModelSpace exploded staircases, and blocks synthesized from `expanded_entities` when top-level `GeometricExtents` misses the scope window), and 2D room boundaries (25 mm adaptive flood-fill with diagonal opening closure + optional open-plan structural column-bay subdivision explicitly flagged for architect confirmation).
  - **Layer-Independent Structural & Glazing Detection (`crates/recognition/src/elements.rs`):** Detects parallel wall pairs (`85–360 mm` gap, any angle, any non-overlay layer), concentric double-rectangle glazing frames (`25–130 mm` outer + inner glass pane regardless of layer name), closed rectangular column polylines on `"0"`/unlabeled layers, and raw ModelSpace exploded staircase flights.
  - **True Geometric Dimensioning (OBB) & Strict Bed-vs-Door Separation (`crates/recognition/src/elements.rs`, `model.rs`):** Measures rotated doors, walls, and fixtures along Oriented Bounding Box (OBB) local principal axes instead of distorted AABBs (e.g. 45° rotated corner slider measured at exact `2550×472 mm` with rotated `closure_line`); prevents furniture/bed blocks containing curved blanket arcs (`> 6` arcs or furniture layers) from ever being misclassified as swing doors.
  - **Room–WC Threshold Separation, Glass/Semi-Open Boundaries & Conflicting-Evidence Guard (`crates/recognition/src/elements.rs`, `spaces.rs`, `model.rs`):**
    - Scores swing-door threshold edges by jamb hits across open interior air (eliminating wall-hugging misses on WC doors) with `140 mm` jamb clearance and exact Arbitrary Axis Algorithm OCS arc sampling (fixing mirrored door OBB inflation from `1400/1634 mm` to true `800/1003 mm`).
    - Unblocks `NETTHAY` visible parapet/curb layers, bridges collinear glazing frames (`<= 750 mm`), detects wall-to-wall single-line glass partitions, excludes ModelSpace stair treads on `NCUA` from solid barriers, and detects 3-sided semi-open exterior bays (`SemiOpenBoundary`).
    - **True Boundary Polygons & Exact Area Consistency (`spaces.rs`, `model.rs`):** Traces exact CCW outer polygons (`boundary_polygon`) and CW interior holes (`boundary_holes`) directly from 4-connected 25 mm grid cells (removing 4-corner bbox rectangle placeholders and ad-hoc erosion offsets), ensuring exact shoelace consistency `|area_m2 - polygon_area_m2| <= 0.01 m²` (`72/72` live spaces verified, `max_diff = 0.005 m²`).
    - **Strict `MeasurementKind` Audit & Annotation-Free Physical Bounds (`elements.rs`, `model.rs`):** Adds `MeasurementKind::HeuristicEstimate` so open/clamped cut-wall polylines, AABB fallbacks, and arc-radius substitutions never claim `DirectMeasurement`; excludes child `Text`/`MText`/`Dimension`/`Leader` annotations from physical block bounds so Pass A and Pass B produce 100% identical room geometry.
    - **Pure-Geometry Blind Merge-Conflict Detection (`spaces.rs`):** Flags merged regions containing conflicting physical fixtures (e.g., `Bed + Toilet`, `Kitchen + Staircase`, `Bed + Staircase`) as `SpaceCategory::MergedNeedsReview` (`Vùng gộp / cần kiểm tra`) even in Pass B blind mode with all room names stripped.
    - Introduces explicit `SpaceCategory` taxonomy (`Room` / `FunctionalZone` / `BalconyTerrace` / `StairVoid` / `MergedNeedsReview`) and moves narrow built-in wardrobes (`Tủ áo`) out of `spaces` into `fixtures` (`WardrobeOrCabinet`) so closets never inflate recognized room counts.
  - **Pass B Nameless-Room Blind Mode (`blind_mode: true`, optional `strip_block_names: true`):** Strips all `Text`, `MText`, `Leader`/`MLeader`, `Table` cells, `Dimension.text_override`, and `BlockReference.attributes` before recognition, reporting exact `BlindFilterStats` and abstaining honestly (`chua_xac_dinh`) whenever geometric/fixture evidence is insufficient.
  - **Explicit Needs-Confirmation Register & Scope Guards:** Surfaces `needs_confirmation[]` for missing 2D parameters (wall heights, opening deductions, finish materials), merged functional conflicts (`merged_conflict`), open/semi-open boundaries, `INSUNITS != millimeters`, and `data_truncated = true` partial reads.
- **Native AutoCAD `AcDbTable` Tool (`create_tables`):**
  - Transactional creation of genuine `Autodesk.AutoCAD.DatabaseServices.Table` entities (`position`, optional merged `title`, `headers`, `rows`, `row_height`, `column_width`/`column_widths`, `text_height`, existing `table_style`, `layer`, `color_index`) with `inspect_entities` round-trip verification and full `rollback_operations` support.
- **Zero-Dependency 6-Sheet OOXML Excel + CSV + JSON Exporter (`scripts/export_takeoff_excel.py`):**
  - Generates valid `.xlsx` workbooks with live Excel formulas (`SUM`, `SUMIF`, `SUMIFS`, `IF(AND(...))`) across `Phong`, `Cua`, `VatDung`, `Tuong_HoanThien`, `Can_XacNhan`, and `Nguon_QuyTac`.
  - **Strict Zone-vs-Finish Separation & Direct-vs-Estimated Gating:** Separates Zone Reference Area (`DT phân khu`) completely from Actual Measured Floor Finish Area (`DT hoàn thiện thực đo`, left blank by default); separates totals by category & unit via `SUMIFS`; **never defaults missing opening deduction area to `0`**; and strictly requires BOTH `"Đã xác nhận"` AND `"Đo trực tiếp"` (blocking all `Ước lượng*` and `"Vùng gộp / cần kiểm tra"` rows from confirmed totals). Verified live in Microsoft Excel 16.0 (`COM`) via separate test-copy input → recalculate → save → close → fresh re-open round-trip.

### Fixed
- **Vietnamese Unicode Preservation (`crates/geometry-core/src/vn_text.rs`):** Removed normal Latin-1 accented Vietnamese letters (`á, â, ã, ù`) from `looks_like_tcvn3` markers so valid UTF-8 strings (e.g. `"Mã phòng"`) are never misclassified and corrupted as TCVN3.
- **C# `Table` Fingerprint Ordering (`bridges/autocad-dotnet/Handlers/WriteHandlers.cs`):** Ordered `case Table` before `case BlockReference` in `ComputeEntityFingerprint` (since `AcDbTable` inherits `AcDbBlockReference`).
- **Live & ID-Indexed Generalization Verification (`docs/TEST_REPORT_v0.3.0-alpha.md`):** 57/57 Rust tests + synchronized single-run live AutoCAD 2026 verification (`3de78e0`, `tree=clean`, `RunID=20261228_152940`, `72/72` true-polygon shoelace checks `max_diff=0.005 m²`, independent geometry-only Pass A/Pass B 4-metric reconciliation) + separate live Microsoft Excel 16.0 recalculation round-trip verification (including heuristic-wall blocking).

## [0.2.4] - 2026-12-27

### Fixed (Geometry Accuracy, Block Affine Conics, Disclosure & Aligned DBText Rollback)
- **Analytical Conic Arc Bounds (`crates/geometry-core/src/metrics.rs`, `bridges/autocad-dotnet/Handlers/ReadHandlers.cs`):** Replaced 9-point arc sampling with exact closed-form critical-angle extrema (`P(t) = C + u·cos(t) + v·sin(t)`, `t = atan2(v_i, u_i)` ± `π` + endpoints) for `Circle`, `Arc`, `Ellipse`, and bulged `Polyline` segments (fixes R-tree peak misses such as `Arc(r=1000 mm, 10°–150°)` at `Y=1000`).
- **Non-Uniformly Scaled Block `Circle`/`Arc` & `Ellipse` (`ReadHandlers.cs`):** Removed `radius * max(sx, sy)` circle fabrication; affine-transformed OCS axes `(u, v)` with `|u| ≠ |v|` or `u·v ≠ 0` (including rotation & mirror) are now diagonalized via exact 2×2 Gram decomposition into true `entity_type: "ellipse"` (`verification_accuracy: "approximate"`, strictly excluded by `required_accuracy: "exact_only"`), or `generic` (`unsupported`) if degenerate.
- **Explicit Truncation & Incomplete-Read Disclosure (`service.rs`, `ReadHandlers.cs`, `protocol.rs`):** Added `total_available_entities`, `data_truncated`, and `warnings` to `SpatialQueryResult`, `AnalyzeGeometryQualityResult`, and `DetectDrawingClustersResult`, plus `truncated_by_safety_cap` on `QueryEntitiesResult`.
- **Aligned `DBText` Rollback Stability (`WriteHandlers.cs`):** Anchored `DBText` rollback fingerprints on invariant `AlignmentPoint` for non-left-baseline text and invoked `AdjustAlignment(db)` on edit/restore to prevent false `ROLLBACK_CONFLICT` after `Regen()`.

### Added (7 Architectural Drafting Tools — 35 MCP Tools Total)
- **P0 `create_texts` & `create_mtexts`:** Single-line `DBText` (style reuse, height, rotation, 13 alignments with `AdjustAlignment`) and multi-line `MText` (style reuse, width, attachment, rotation) with full transactional rollback.
- **P0 In-Place Polyline Vertex Editing (`modify_entities`):** Added `move_vertices` and `set_vertices` mutating existing `LWPOLYLINE` entities in-place while preserving exact DWG Handle, XDATA, `KTS_DATA_ID`, layer, elevation, and full vertex-level rollback.
- **P0 `create_hatches`:** Pattern, scale, angle, outer (`HatchLoopTypes.External`) and island loops, `associative` flag, and rollback.
- **P1 `create_dimensions`:** `linear` (`RotatedDimension`) and `aligned` (`AlignedDimension`) reusing existing drawing `DimStyle` and deriving exact measurements directly from live geometry.
- **P1 `insert_blocks`:** Insert existing block definitions with scale, rotation, and `AttributeReference` population (also surfaced in `inspect_entities` `BlockReference.attributes`).
- **P2 `capture_view` & `manage_layers`:** Native AutoCAD `.NET` `PlotEngine` PNG visual-proof export (`PublishToWeb PNG.pc3`, zero command-line/LISP execution) and scoped rollback-capable non-Xref layer create/modify.
- **Live Verification & Real-Corpus Acceptance (`docs/TEST_REPORT_v0.2.4.md`):** 44/44 Rust tests + 12/12 clean-tree live AutoCAD 2026 tests + 3-source real architectural corpus verification + end-to-end fresh-reopen acceptance task (`Δ = 0.0000 mm`).

## [0.2.3] - 2026-12-27

### Added & Fixed (Tilted OCS Exact Scope, Accuracy Modes & Build Provenance)
- **Tilted 3D `Circle`/`Arc` & `Ellipse` OCS Narrow-Phase (`crates/geometry-core/src/narrow_phase.rs`, `metrics.rs`):**
  - Classified OCS normals into `+Z` (`Exact`), `-Z` (`Exact`, with AutoCAD Arbitrary Axis angle reflection `[π - end, π - start]` for `Arc`), `Tilted` (`Approximate`, tessellated through `ocs_basis(normal)` into 2D XY — NEVER falsely claiming `Exact`), and `Invalid`/zero (`Unsupported`).
  - Upgraded `tessellate_ellipse` to use the true 3D `normal × major_axis` cross product and updated C# `TryComputeFastBounds` to fall back to native `GeometricExtents` for tilted/flipped `Circle` and `Arc`.
- **Explicit `required_accuracy` Modes (`any` | `verified` | `exact_only`) in `spatial_query`:**
  - Added `SpatialAccuracyMode` (`required_accuracy`) and `applied_accuracy_mode` in `SpatialQueryResult`.
  - Both `required_accuracy: "exact_only"` and legacy `exact_geometry_only: true` strictly exclude ALL `approximate` (including `Ellipse`, `Spline`, tilted `Circle`/`Arc`) and `unsupported` entities for both window and branch-and-bound K-nearest queries.
- **Embedded Build Provenance (Commit SHA & Working-Tree State):**
  - Added `crates/mcp-server/build.rs` and MSBuild `GenerateBuildProvenance` in `AutoCadMcpBridge.csproj` to stamp exact `git rev-parse HEAD` and working-tree state (`clean` / `dirty`) into both `autocad-mcp-server.exe` (`--version` + `remote_status`) and `AutoCadMcpBridge.dll` (`remote_status`).

## [0.2.2] - 2026-12-27

### Added (Real-DWG Hardening — Prerequisite for v0.3 Architectural Intelligence)
- **Recursive `BlockReference` WCS Expansion (`inspect_block_definition` + `expand_blocks`):** C# Bridge `v0.2.2` recursively expands nested `BlockReference` geometry transformed into WCS (`max_block_depth: 1..5`, 25,000 entity safety cap, Layer `"0"` inheritance, mirror-aware arc/bulge transforms), tagging each expanded entity with a globally unique nested instance handle (`"<outer_ref>/<inner_ref>:<leaf>"`), `source_entity_handle`, `block_instance_path`, `block_name_path`, `parent_block_handle`, `parent_block_name`, and `block_depth` (preventing collisions when a parent block holds multiple instances of the same child block at different positions/rotations). Supported in `inspect_block_definition`, `query_entities`, `spatial_query`, and `analyze_geometry_quality`.
- **Exact Branch-and-Bound K-Nearest & 3-Tier Narrow-Phase Accuracy (`exact` / `approximate` / `unsupported`):** Replaced fixed `4×` nearest oversampling with provably exact R-tree branch-and-bound K-nearest (`SpatialIndex::iter_nearest`), upgraded `Arc`, bulged `Polyline`, and filled `AcDbSolid` to analytical `Exact` math, fixed `Ellipse` narrow-phase & bounds to honor `major_axis`, `radius_ratio`, and arc angles (`Approximate`), classified opaque/composite shells (`BlockReference`, `Table`, `Hatch`, `Dimension`, `Generic`) honestly as `Unsupported`, and enforced strict `exact_geometry_only: true` filtering (excluding both confirmed misses and `Unsupported` entities).
- **Full Architectural Entity Extraction:** Fixed `AcDbTable` classification (checked before `BlockReference` since `Table` inherits `BlockReference`) with cell extraction (`rows`, `columns`, `cells`), plus native extraction for `AcDbEllipse`, `AcDbLeader`, `AcDbMLeader`, and `AcDbSolid`.
- **Vietnamese CAD Text Normalization (`crates/geometry-core/src/vn_text.rs`):** Automatic single-pass AutoCAD formatting stripper (`%%U`, `%%C`, `{\f...;}`) + **VNI-Windows & TCVN3 → Unicode** decoder surfacing `plain_text` and `detected_encoding` on all `Text`, `MText`, `Leader`, and `MLeader` entities.
- **Multi-Sheet Drawing Cluster & Outlier Segmentation (`detect_drawing_clusters`):** R-tree connected-component clustering (`crates/geometry-core/src/clusters.rs`) resilient to infinite `XLINE`s and stray outliers, returning bounding windows and decoded titles per floor-plan sheet.
- **Full Layout & Viewport Enumeration (`list_layouts`):** Enumerates all Model Space and Paper Space layouts in tab order along with all user `Viewport`s (including viewports on un-activated layout tabs where `Viewport.Number == -1`).
- **Safe Drawing Persistence (`save_drawing`):** Saves a copy via `Database.SaveAs` to a distinct path; blocks overwriting the open source DWG or existing files unless `confirm_overwrite_source: true` is explicitly passed.
- **Drafting Ergonomics:** Added `closed` (open/close `Polyline`) and `text_content` (`DBText`/`MText` update with full rollback snapshot support) to `modify_entities`, plus `side: "inward" | "outward" | "left" | "right"` to `compute_geometry_operation(kind="offset")`.
- **Revision-Coherent Snapshot Cache:** Cached ModelSpace entity snapshots in `mcp-server` keyed by `(drawing_token, expand_blocks, max_block_depth)`, cutting repeated `spatial_query` / `analyze_geometry_quality` calls from `~500 ms` to `~5 ms` (~93× faster) while auto-invalidating on any drawing edit.

### Fixed
- **Polyline & Misalignment QA (`analysis.rs`, `topology.rs`):** Exploded `Polyline` edges into duplicate-segment and collinear-overlap checks; added `near_parallel_misalignments` detection (covering both constant `1–25 mm` offsets and single-corner drifted wall edges); restricted `open_gaps` to genuinely dangling endpoints (degree ≤ 1, excluding closed corners, interior polyline vertices, door-arc endpoints, and optional cross-layer noise); extended `non_zero_z_handles` audit across ALL entity kinds including `BlockReference` and entity bounds.
- **`BlockReference` Narrow-Phase False Negative (`narrow_phase.rs`):** Returns `None` (indeterminate without block expansion) instead of `false` when a `BlockReference` insertion point lies outside the query window while its AABB intersects the window.

## [0.2.1] - 2026-12-27

### Added (Reliability & Verification)
- **Exact 2D Narrow-Phase Geometry Verification (`crates/geometry-core/src/narrow_phase.rs`):** Added Liang-Barsky segment-box intersection, circle-box perimeter intersection, polyline/arc/spline exact window checks, and exact 2D point-to-entity distance. `spatial_query` now explicitly distinguishes `broad_phase_window_count` vs `exact_window_match_count`, `bbox_intersects` vs `exact_geometry_intersects`, `bbox_distance` vs `exact_distance`, and supports `exact_geometry_only: true`.
- **Explicit 2D XY Planar Spatial-Index Scope:** Documented and surfaced `index_dimensions: "2d_xy"` across `spatial-index`, `spatial_query`, `ARCHITECTURE.md`, `README.md`, and `docs/MCP_TOOLS.md` (no unsupported 3D spatial query claims).
- **Duplicate `KTS_DATA_ID` Audit & Deterministic Remint Policy:** `assign_persistent_ids` now supports `audit_all_model_space` and `remint_duplicates` (default `true`), detecting clones from `COPY`, `COPYCLIP`/`PASTECLIP`, `ARRAY`, `WBLOCK`, and `INSERT`+`EXPLODE`, preserving the oldest entity's UUID (lowest DWG handle), reminting fresh UUIDs on newer clones, and recording `KTS_PARENT_ID` lineage in `ExtensionDictionary`.
- **Strictly Disjoint `StageTimings`:** Refactored C# `PipeServer` & Rust `mcp-server` telemetry (`bridge_request_read_ms`, `bridge_dispatch_wait_ms`, `autocad_read_ms`, `autocad_execute_ms`, `bridge_serialize_ms`, `bridge_total_ms`, `ipc_roundtrip_ms`, `rust_processing_ms`, `total_tool_wall_ms`) to eliminate serialization/IPC overlap.
- **VN2000/UTM Millimeter Coordinate Support:** Raised `ValidationPolicy.max_abs_coordinate` to `1.5e10` mm (preserving `large_coordinate_warning` at `1e6` mm) so real Vietnamese VN2000/UTM drawings (`580,000,000, 1,195,000,000` mm) draft and benchmark cleanly.
- **Sandboxed Live AutoCAD 2026 Reliability Suite (`scripts/test-live-v021-reliability.ps1`):** 37/37 live tests on isolated temp DWG sandboxes with guaranteed `try/finally` cleanup, raw logs (`docs/logs/v0.2.1-live-autocad-2026.log`), and provenance report (`docs/TEST_REPORT_v0.2.1.md`).

### Fixed
- **Strict Rollback Verification (`scripts/test-live-v020-full.ps1`):** Replaced vacuous `$true` assertion in `10_v020_rollback_cleanup` with full post-rollback handle re-inspection and layer count verification.
- **Rotation, OCS, UCS & Units Precision Tests (`crates/geometry-core/tests/v021_precision_tests.rs`):** Added unit + live tests for non-origin pivot rotation, tilted OCS normal, rotated UCS (30°), and `mm` vs `m` units.

## [0.2.0] - 2026-12-27

### Added
- **New Crate `crates/spatial-index`:** Pure-Rust R-tree spatial index (`rstar`) with STR bulk-loading, 2D window queries, K-nearest neighbor lookups, and proximity pair broad-phase (verified on 100,000 entities).
- **Expanded `crates/geometry-core`:**
  - AutoCAD Arbitrary Axis Algorithm (OCS <-> WCS transforms).
  - `ARC` and `SPLINE` length, tessellation, and bounding-box calculations.
  - Deterministic 2D CAD operations: `offset` (line & closed/open polyline), `trim`, `extend`, `split`, `join`, line-circle and circle-circle intersections.
  - R-tree spatial topology & QA engine: open endpoint gaps, partial collinear overlaps, connected components, dangling endpoints, and independent closed-loop counts.
- **7 New v0.2 MCP Tools (24 Total):** `create_arcs`, `create_splines`, `measure_geometry`, `analyze_geometry_quality`, `spatial_query`, `compute_geometry_operation`, `assign_persistent_ids`.
- **Upgraded C# AutoCAD .NET 8 Bridge (`v0.2.0`):**
  - Full read extraction for `ARC`, `SPLINE`, `TEXT`/`MTEXT`, `HATCH`, `DIMENSION`, plus transactional creation/rollback for `ARC` and `SPLINE`.
  - **Revision-coherent `ObjectId[]` indexed cursor cache** (`idx:<n>`), accelerating 100,000-entity live AutoCAD paginated reads by **18.2x** (`3,747.6 ms` -> `206.3 ms`).
  - Durable `KTS_DATA_ID` `Xrecord` storage in AutoCAD `ExtensionDictionary` via `assign_persistent_ids`.
- **Live Verification Report:** `docs/TEST_REPORT_v0.2.0.md` and `scripts/test-live-v020-full.ps1` (14/14 live AutoCAD 2026 tests + live locked-layer verification + 100k benchmark).

## [0.1.1] - 2026-12-27

### Fixed (Live AutoCAD 2026 Integration)
- **Named Pipe Startup on .NET 8:** Fixed `ArgumentException` in `PipeServer` caused by passing both `PipeOptions.CurrentUserOnly` and a non-null `PipeSecurity` object; initial OS pipe handle is now created synchronously in `Start()` and errors are surfaced directly via `MCPSTATUS` (`LastError`).
- **AutoCAD .NET Wrapper Identity:** Keyed `DocumentRouter` revision state by native `AcDbDatabase*` (`db.UnmanagedObject`) instead of managed `Database` object reference identity so `drawing_token` remains stable across calls on the same open drawing.
- **CLI `--pipe` Normalization:** Normalized short pipe names in `NamedPipeTransport::new()` to prepend `\\.\pipe\`.

### Added
- **Late-Execution Prevention:** Atomic `RequestExecutionContext` lease (`Interlocked.CompareExchange`) in `MainThreadDispatcher` plus pre-commit cancellation/deadline guards in `WriteHandlers`.
- **Live `Database` & `DocumentManager` Event Hooks:** Automatic `drawing_token` revision invalidation on manual user edits, `UNDO`, `REDO`, MDI tab switches, and close/reopen.
- **Rollback Conflict Detection (`ROLLBACK_CONFLICT`):** Post-execution entity fingerprinting in `ExecutionJournal`; aborts rollback cleanly unless `force: true` is explicitly passed.
- **High-Risk Execution Policies (`HIGH_RISK_CONFIRMATION_REQUIRED`):** Risk classification (`Low` / `Medium` / `High`) in `validation` + `planner`, requiring `confirm_high_risk: true` for high-impact batches.
- **Cursor Pagination & Soft Frame Budget:** `cursor`, `has_more`, `next_cursor`, `max_response_bytes` (default 8 MiB, safely under 32 MiB hard cap) in `query_entities`.
- **Per-Stage Timing Telemetry (`StageTimings`):** Real breakdown of `autocad_read_ms`, `autocad_execute_ms`, `bridge_serialize_ms`, `ipc_roundtrip_ms`, and `rust_processing_ms`, plus `fingerprint_guid`, `version_guid`, and `undo_recording_enabled` in `drawing_info`.
- **Live Verification Suite & Report:** `scripts/test-live-v011-full.ps1` (28/28 live AutoCAD 2026 tests passed including 1k/10k/100k DWG benchmarks) and `docs/TEST_REPORT_v0.1.1.md`.

## [0.1.0] - 2026-12-27

### Added
- **Rust Workspace (`crates/`):**
  - `project-schema`: IPC protocol envelopes, CAD entity/layer/block DTOs, structured error codes, and KTS Data cross-app `KtsCadObject` schema.
  - `geometry-core`: 2D/3D measurements (length, perimeter, area with bulge arcs, segment intersection), WCS/UCS transforms, and fast O(N) geometry audit (duplicates, non-zero Z, large coordinates).
  - `validation`: Coordinate/parameter guardrails, batch caps, `read_only` mode enforcement, locked-layer and Xref protection.
  - `planner`: 8-stage workflow engine (`Inspect -> Analyze -> Recognize -> Plan -> Preview -> Execute -> Verify -> Report`), `PlanStore`, preview builder, and post-execution verification comparator.
  - `mcp-server`: `autocad-mcp-server` binary using official `rmcp` (`stdio`), Windows Named Pipe IPC transport, in-memory `MockAutoCadBridge`, and all 17 v0.1 MCP tools.
- **C# AutoCAD .NET 8 Bridge (`bridges/autocad-dotnet/`):**
  - `AutoCadMcpBridge.csproj` targeting `net8.0-windows` (AutoCAD 2025/2026) with zero hardcoded paths (`AutoCadDir` env/registry discovery).
  - `BridgePlugin` (`IExtensionApplication`, `MCPSTART`, `MCPSTOP`, `MCPSTATUS`).
  - Current-user ACL `PipeServer`, UI-thread `MainThreadDispatcher`, `DocumentRouter`, `ReadHandlers`, and transactional `WriteHandlers` with deterministic `rollback_execution` journaling.
- **Tests, Benchmarks & Docs:**
  - Rust unit tests, end-to-end 17-tool integration tests, Named Pipe wire-protocol tests, and 1k / 10k / 100k geometry audit benchmarks.
  - Architecture docs, ADR-001, Compatibility Matrix, MCP Tool API Reference, Install/Debug Guide, and v0.1 Test Report.
