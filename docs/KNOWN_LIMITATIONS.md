# Known Limitations & Open Backlog (`v0.3.0-alpha.13`)

This registry documents verified technical and architectural limitations remaining after **`v0.3.0-alpha.13`** (built on `main` after PR #11 `v0.3.0-alpha.12` merged at `90c226f`; covering `P0.1–P0.4`, `P1.1–P1.3`, `Corpus-B..J` regressions, and strictly frozen unseen 40-file multi-discipline holdout **`Corpus-K`**), clearly separating resolved milestones from open items queued for `v0.3.0-alpha.14` or awaiting architect sign-off.

---

## 1. Resolved in `v0.3.0-alpha.13` (Verified With Automated Tests, Live AutoCAD 2026 & Frozen Holdout `Corpus-K`)

- **P0.1–P0.2 Evaluator Hardening (`FIXED`):** Deterministic order-invariant multi-conflict matching per shared `target_id` (preserving `D != Đ` & two-sided evidence), geometry/Xref entity provenance indexing (`Corpus-J` Conflicts `2/4 → 4/4`, Provenance `11/29 → 31/31`), Z-aware 2.5D stacked-slab matching, XY-only vertical-claim rejection, and transform invariance (`10/10` P0.1/P0.2 tests PASS).
- **P0.3 U/L Stair Section Verifier (`FIXED — VERIFICATION ONLY`):** Added independent 3D stair plan-vs-section verifier (`scripts/stair_section_verifier.py`, `8/8` tests PASS + live field diagnostic). Automated building elevation/section drafting remains **explicitly disabled**.
- **P0.4 Crash-Safe Write Idempotency (`FIXED`):** Added atomic in-DWG `NOD["KTS_OP_RECEIPTS"]` chunked Xrecord receipts, `KTS_OP_KEY` tagging, `get_execution_receipt` recovery, `IDEMPOTENCY_CONFLICT` / `OUTCOME_UNCERTAIN_SCOPE_LOCKED` / `PROTOCOL_MISMATCH` error codes, and `committed_in_cad_session` vs `persisted_to_disk` distinction (live AutoCAD 2026 20-block recovery `4/4` PASS, `0` duplicates).
- **P1.1 Rough Linework & Fixture Disambiguation (`FIXED`):** Hidden/DEFPOINTS child filtering, compact pocket-sliding doors, `bed` vs `dining_set` / `lavabo` vs `kitchen_sink` disambiguation, taxonomy alignment, `<= 120 mm` gap healing without bridging doors (`40/40` `recognition` tests PASS; `Corpus-J` SH-41 live 3-info-level `100%` SpF1 & `92.3%–100%` OpF1).
- **P1.2 Practical CAD Authoring Tools (`FIXED — 45 MCP Tools`):** Added `list_styles`, `copy_entities`, `mirror_entities`, `apply_geometry_operation` (`Offset`, in-place `Trim`/`Extend`/`Fillet` preserving Handle/XDATA/`KTS_DATA_ID`), `manage_layers` `merge`/`purge`, and enhanced `list_layouts` plot/paper/margin metadata (`paper_space_write_enabled=false`). Verified `132/132` Rust tests PASS, C# `0 Warning(s), 0 Error(s)`, and `5/5` live AutoCAD 2026 checks PASS.
- **P1.3 Sheet Layout Guards & PDF/Raster Verification (`FIXED`):** Added `scripts/verify_plot_pdf.py` (`5/5` fault-injection tests PASS) and verified live AutoCAD 2026 E2E room-split + logo-collision rejection (`NO_SAFE_TABLE_LOCATION`) + idempotency + rollback + fresh reopen (`11/11` handles verified) + `approved_model=0`.

## 2. Resolved in `v0.3.0-alpha.12` & `r4` (Merged to `main` via PR #11 at `90c226f`)

- **P0.1–P0.6 Semantic Integrity & Evaluator (`FIXED`):** Post-polygon room–wall–opening–fixture topology rebuild (`rebuild_spatial_topology`), standardized `DoorAssemblySpec`, lossless 5-stage `source_evidence[]` provenance (`0` loss across `Corpus-G/H/I/J/K`), typology-aware fixture plausibility routing without mutating rooms, multi-threshold IoU (`@0.50/@0.75/@0.85/@0.90`) + property verification + geometric local-ID conflict target mapping (`Corpus-I` `4/4`), and 7-class `space_boundary_kind` taxonomy.
- **r4 Pipeline Sync, Zero-Object Guard & 2.5D Projection (`FIXED`):** Zero-loss 5-stage opening synchronization (`Corpus-H` `30/30`, `Corpus-I` `13/13`, `Corpus-J` `7/7`), strict `FAIL_ZERO_OBJECTS` guard blocking vacuous 0-object `PASS`, exact Shoelace 2D `projection_area_m2`, Z-aware stacked-slab 2.5D matching, `PNC`/`PK`/`PT` room-code preservation, and explicit separation of `recognition_accuracy_only` vs `data_sync_accuracy_only`.
- **P1–P3 Live CAD Hardening (`FIXED`):** `<= 120 mm` endpoint healing, `story_stack[]` multi-floor vertical linking, unified `BatchCollisionAudit` layout, `manage_layers(rename)`, `modify_entities(attributes)`, `remote_status` `version_mismatch`/`capabilities[]`, and font-guided VNI-Windows decoding.

---

## 3. Open Technical & Architectural Limitations (Queued for `v0.3.0-alpha.14`)

1. **Zero-Shot Findings from Frozen Holdout `Corpus-K` (Unpatched Post-Freeze — Logged Honestly):**
   - **Raw MCP Opening False Positives on Non-Standard / Mis-Layered Louvers & Stair Treads:** On `Corpus-K T5_strict`, frozen Raw MCP achieved `94.1%` Spaces F1 (`8/9`) but dropped to **`19.05%` Openings F1 (`TP=4, FP=31, FN=3`)** because mis-layered `V-Column` louver slats and dense stair-tread lines triggered `28` duplicate/false rough-gap openings, and Raw MCP misclassified gibberish dining-table block `sgdxfhgfh` (`FIX-17`) as a `bed` inside the kitchen (caught downstream by `plausibility_audit`).
   - **Raw MCP Uppercase VNI `'Ò'` Decoding Quirk:** `'PHÒNG 02'` decoded as `'PHềNG 02'` in legacy uppercase VNI/TCVN3 decoding; needs uppercase vowel-accent regression tests in `vn_text.rs`.
   - **Skill Space Over-Segmentation on Micro-Voids & Potted-Plant Strips:** On `Corpus-K`, `Mode 4 (Skill ON)` delivered large gains on Elevations (`+20.0 pp`), 2.5D Elements (`+19.61 pp F1`), and Directed 2.5D Relationships (`+75.0 pp`), but split a `1.00 m²` interior stair eye-void and a `1.16 m²` potted-plant strip into two extra space polygons (`Spaces F1 90.0%` vs `Mode 3` `100.0%`, `IoU@90 60.0%` vs `88.9%`). `Skill_autocad` should clarify when small stair eyes and loose furniture-scale plant strips belong inside parent zones vs standalone spaces.
   - **Evaluator Prediction Mark Key Mismatch (`official_mark` vs `project_mark`):** Frozen `evaluate_architectural_predictions.py` reads `official_mark` on GT but only `project_mark`/`mark`/`type_code`/`door_mark` on Prediction, producing `0/7` raw frozen score on `Mode 3` & `Mode 4` despite both recovering `7/7 (100.0%)` exact official marks under read-only alias diagnostics; add `official_mark` fallback in `alpha.14`.
   - **Floor-Level Conflict Target Aliasing:** When GT names a story-wide elevation conflict by floor label (`"TẦNG 2"`) while a prediction names the slab ID (`"K_EL_L2_SLAB"`), conflict matching misses `1/4` despite identical two-sided handles (`57E` vs `188878`, `ED563` vs `18885F`).
2. **Automated Building Elevation & Section Drafting NOT Ready (Explicit Scope Boundary):**
   - While P0.3 provides deterministic verification for existing U/L stair sections, automated AI drafting of full building elevations and longitudinal sections remains **explicitly disabled** in `Skill_autocad` pending full 3D structural/stair/roof projection synthesis.
3. **Remaining Advanced CAD Authoring Gaps (`P2`):**
   - `apply_geometry_operation` currently refuses bulged-polyline `Offset` explicitly (`INVALID_GEOMETRY`) rather than emitting exact arc-offset polylines.
   - No `create_block_definition`, `edit_block_definition`, dynamic-block parameter editing (`flip`/`stretch`/`visibility`), `array_entities`, or `PaperSpace` automated writes (`paper_space_write_enabled = false`, `UNSUPPORTED_SPACE` fail-closed).
4. **Windows AutoCAD .NET Hot-Reload Limit (OS/AutoCAD Constraint):**
   - AutoCAD locks loaded `.NET` assemblies (`AutoCadMcpBridge.dll`) for the lifetime of `acad.exe`. Upgrading the Bridge binary requires one clean AutoCAD restart.
5. **Architect Sign-Off & Governance Locks (Strictly Maintained):**
   - Provisional ground truths (`Corpus-G`, `Corpus-H r4`, `Corpus-I`, `Corpus-J`, **`Corpus-K`**) remain `provisional_ground_truth_awaiting_architect_confirmation`; **`approved_model = 0`** and **`boq_release_allowed = false`**.
   - `MCP_AutoCAD` `feat/v0.3-alpha13` is **not** auto-merged (PR #11 `v0.3.0-alpha.12` was merged to `main` at `90c226f`).
   - `Skill_autocad` remains **Draft PR #1** (exact `6` read-only MCP tools; **no Cloudflare deployment**).
   - `MCP_SketchUp` integration remains strictly **data-contract only** (`auto_3d_generation_enabled = false`, `sync_implemented = false`).
