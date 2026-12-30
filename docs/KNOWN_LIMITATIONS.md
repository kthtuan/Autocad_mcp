# Known Limitations & Open Backlog (`v0.3.0-alpha.12`)

This registry documents verified technical and architectural limitations remaining after **`v0.3.0-alpha.12`** (including `Corpus-B..I` regressions, frozen zero-shot holdout **`Corpus-J`**, and live architectural drafting audits), clearly separating resolved milestones from open items queued for `v0.3.0-alpha.13` or awaiting architect sign-off.

---

## 1. Resolved in `v0.3.0-alpha.12` & `r4` (Verified With Automated Tests, Live AutoCAD 2026 & Frozen Holdouts)

- **P0.1–P0.6 Semantic Integrity & Evaluator (`FIXED`):** Post-polygon room–wall–opening–fixture topology rebuild (`rebuild_spatial_topology`), standardized `DoorAssemblySpec`, lossless 5-stage `source_evidence[]` provenance (`0` loss across `Corpus-G/H/I/J`), typology-aware fixture plausibility routing without mutating rooms, multi-threshold IoU (`@0.50/@0.75/@0.85/@0.90`) + property verification + geometric local-ID conflict target mapping (`Corpus-I` `4/4`), and 7-class `space_boundary_kind` taxonomy.
- **r4 Pipeline Sync, Zero-Object Guard & 2.5D Projection (`FIXED`):** Zero-loss 5-stage opening synchronization (`Corpus-H` `30/30`, `Corpus-I` `13/13`, `Corpus-J` `7/7`), strict `FAIL_ZERO_OBJECTS` guard blocking vacuous 0-object `PASS`, exact Shoelace 2D `projection_area_m2`, Z-aware stacked-slab 2.5D matching, `PNC`/`PK`/`PT` room-code preservation, and explicit separation of `recognition_accuracy_only` vs `data_sync_accuracy_only`.
- **P1 Rough-Line Healing & Vietnamese CAD Layers (`FIXED`):** `<= 120 mm` endpoint healing (preserving `>= 600 mm` doors) + Vietnamese layer support (`Corpus-H` live Raw MCP Spaces F1 `45.45% → 52.17%`; unseen `Corpus-J` Raw MCP `100.0%` SpF1, `14` healed gaps).
- **P2 Multi-Floor Vertical Stack (`FIXED`):** Automatic `story_stack[]`, North/South floor alias matching (`Lầu 1 ↔ Tầng 2`), `adjacent_below/above` linking, and elevation decimal-anomaly detection (`+5970` vs `+6.000`; verified live on `Corpus-I` 18-level stack).
- **P3 Unified Collision-Free Layout (`FIXED`):** Shared obstacle grid across room labels, `MLeader` detours, door marks, levels, and native `AcDbTable` with `BatchCollisionAudit` (`0` obstacle/inter-annotation/leader collisions, idempotent, exact rollback & reopen verified live on AutoCAD 2026).
- **Operational & Live Drafting Hardening (`FIXED`):**
  - Added atomic `manage_layers(action="rename")` updating `LayerTableRecord.Name` across top-level entities and nested block definitions with full rollback.
  - Added in-place `modify_entities(attributes=...)` for `BlockReference` attribute updates preserving Handle, XDATA, and full rollback.
  - Added `version_mismatch`, `version_warning`, and `capabilities[]` to `remote_status`, plus atomic preflight lock checking & `INSTALL_MANIFEST.json` SHA-256 verification in `scripts/install-autocad-mcp.ps1`.
  - Added `metadata.text_style` / `metadata.font_name` extraction in `ReadHandlers.cs` and font-guided + short-syllable VNI-Windows decoding in `vn_text.rs` (fixing `"VÒ TRÍ"` → `"VỊ TRÍ"`).

---

## 2. Open Technical & Architectural Limitations (Queued for `v0.3.0-alpha.13`)

1. **Automated Building Elevation & Section Drafting NOT Ready (Explicit Scope Boundary):**
   - Live architectural testing demonstrated that current AI/MCP workflows do **not** yet possess sufficient 3D architectural geometry reasoning to auto-draft reliable building elevations or longitudinal sections — in particular, **3D U-shaped / L-shaped staircase projections along actual climb direction**, distinguishing cut-plane vs background elevation lines, and vertical structural coordination. Automated section/elevation generation remains explicitly disabled in `Skill_autocad` until dedicated 3D stair/slab projection verification is built.
2. **Missing Advanced CAD Authoring Tools (`P1`):**
   - No `list_styles` tool yet (`TextStyle`, `DimStyle`, `TableStyle`, `Linetype` inventory).
   - `manage_layers` supports `create`, `modify`, and `rename`, but lacks `merge` (consolidating duplicate layers) and `delete/purge` of unused layers.
   - No `create_block_definition`, `edit_block_definition`, or dynamic-block parameter editing (`flip`/`stretch`/`visibility`).
   - No direct DWG mutation tools for `copy_entities`, `mirror_entities`, `array_entities`, `offset/trim/extend/fillet` write-back, or `PaperSpace`/Viewport layout management (table placement in `PaperSpace` fails closed with `UNSUPPORTED_SPACE`).
3. **Zero-Shot Findings from Frozen Holdout `Corpus-J` (Unpatched Post-Freeze):**
   - **Multi-conflict matching per shared `target_id`:** When a single door mark carries two distinct CAD conflicts (e.g. `L2` width/quantity conflict + `L2` sliding-vs-swing elevation conflict), 1-to-1 conflict matching by `target_id` scores only one (`2/4` automated vs `4/4` human-audited).
   - **Function synonym & stair datum alignment:** Align `corridor ↔ stair_hall` and `skylight ↔ void` taxonomy normalization, distinguish stair arrival datum from sloping stair flights (`not_applicable`), and index pure geometry handles alongside text/dim handles in `known_entity_records`.
   - **Rust Raw Recognition (`crates/recognition`):** Add drywall pocket-door cavity detection (`L3`) and improve double-bed vs `dining_set` / lavabo vs `kitchen_sink` block-geometry disambiguation without AI; filter unplaced/hidden block outliers in `scan_dossier_sheets` (which can inflate stray sheet extents).
4. **Windows AutoCAD .NET Hot-Reload Limit (OS/AutoCAD Constraint):**
   - AutoCAD locks loaded `.NET` assemblies (`AutoCadMcpBridge.dll`) for the lifetime of `acad.exe`. Upgrading the Bridge binary always requires one clean AutoCAD restart (normal daily usage never requires restarting).
5. **Architect Sign-Off & Governance Locks (Strictly Maintained):**
   - Provisional ground truths (`Corpus-G`, `Corpus-H r4`, `Corpus-I`, `Corpus-J`) remain `provisional_ground_truth_awaiting_architect_confirmation`; `approved_model = 0` and `boq_release_allowed = false`.
   - `MCP_AutoCAD` remains **`v0.3.0-alpha.12`** (PR #11 `OPEN` — not merged).
   - `Skill_autocad` remains **Draft PR #1** (exact `6` read-only MCP tools; **no Cloudflare deployment**).
   - `MCP_SketchUp` integration remains strictly **data-contract only** (`auto_3d_generation_enabled = false`, `sync_implemented = false`).
