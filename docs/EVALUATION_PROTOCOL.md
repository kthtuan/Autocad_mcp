# Evaluation Protocol (`v0.3.0-alpha.13.1`)

This document specifies the independent, reproducible, zero-hardcode evaluation protocol used to measure `MCP_AutoCAD` and `Skill_autocad` across synthetic suites (`L01–L12`, `GEN-01..GEN-15`, `P0.1–P0.3`, `P1.3`) and real anonymized architectural corpora (`Corpus-A` through frozen holdout **`Corpus-K`**).

---

## 1. Zero-Hardcode Independent Evaluator (`scripts/evaluate_architectural_predictions.py`)

All accuracy scores in `v0.3.0-alpha.13.1` are computed strictly by an external deterministic Python evaluator taking **three inputs only** (plus optional read-only geometry/Xref manifest overlay that never mutates frozen GT):

### `v0.3.0-alpha.13.1` Remediation & Honest Evaluation Guarantees
- **3-Way Separated Reporting (Mandatory):** Every post-review remediation report strictly separates (1) **Evaluator-only replay** on unchanged predictions (`SHA-256` verified), (2) **Data-sync-only replay** on unchanged predictions, and (3) **Fresh live recognition** from updated clean binaries (`post_review_remediation_fresh_recognition_change`).
- **Field & 2.5D Evaluator Fixes:** Reads `official_mark` fallback on predictions (`Corpus-K` Mode 3/4: `0/7 → 7/7`), evaluates Z interval and floor level **before** XY overlap in 2.5D split/duplicate grouping (preventing stacked upper/roof slabs from being grouped as ground-slab duplicates), and normalizes window `casement ↔ swing` operation types (`Corpus-K` Mode 4: `2/7 → 6/7`, keeping conflicted `W3` open).
- **Honest Regression Gate (`scripts/semantic_integrity.py:evaluate_semantic_regression_snapshot`):** Hardcoded `PASS` is prohibited. Missing snapshots return **`BLOCKED`**, zero-polygon or zero-eligible-fixture inputs return **`NOT_RUN`**, unexplained orphan openings, unexempted out-of-space fixtures, or high-severity wrong-room fixtures return **`FAIL`**, explicit evidence-backed pending-review fixtures return **`PARTIAL`**, and **`PASS`** requires verified full polygons with zero unexplained orphans, zero unexempted out-of-space fixtures, and zero wrong-room anomalies.
- **Strict Multi-Level Completeness (`load_corpus_j_three_level_summary`):** Multi-level summaries MUST return `status="INCOMPLETE"` + `missing_levels[]` whenever any expected level file is absent (never silently dropping missing levels) and strictly separate historical baseline runs from fresh remediation runs.
- **Full Holdout Session Provenance Rule (Required Before Opening Any Future `Corpus-L`):** Every multi-mode AI holdout evaluation must archive exact model ID, parameters, isolated session transcripts, and raw tool/model responses alongside frozen binary hashes so external auditors can independently reproduce zero-shot isolation.

### `v0.3.0-alpha.13` Evaluator Upgrades (`10/10` P0.1/P0.2 Automated Tests PASS)
- **Order-invariant multi-conflict matching per `target_id`:** Supports multiple distinct conflict events sharing a single door/floor target, preserving `D != Đ` and requiring two-sided evidence (`Corpus-J` Col 2: `2/4 → 4/4`).
- **Geometry/Xref Provenance Indexing:** Optional non-destructive `extra_manifest` (`known_source_handles`, `known_sheet_ids`, `known_sheet_handle_pairs` `[sheet, handle]` tuples, `known_entity_records`) verifies pure geometry handles alongside text/dim records (`Corpus-J` `11/29 → 31/31`; `Corpus-K` `0` invalid handles across all 5 runs).
- **2.5D Z-Aware Matching, XY-Only Guard & Transform Invariance:** Matches stacked slabs by Z interval + XY IoU, catches direction inversions (`above` vs `below`), rejects XY-only vertical claims lacking Z/section evidence, and verifies `axis_swap`, `mirror_x`, `rotate_90`, and `origin_shift` invariance.
- **3-Column Comparison Protocol:** Whenever evaluator rules change, reports present `Col 1 (Old Eval + Old Pred)` vs `Col 2 (New Eval + Old Pred)` vs `Col 3 (New Eval + New Rec)` separately so rule changes are never conflated with model improvements.

1. `ground_truth.json` (locked prior to running predictions; tagged `provisional_ground_truth` until signed off by a licensed architect, or `confirmed_ground_truth` once signed off).
2. `prediction.json` (output of Raw MCP or one of the 4 AI evaluation modes).
3. `config.json` (matching tolerances and polygon thresholds).

### 1.1. Hard Evaluation Rules
- **No hardcoded scores or project IDs:** Zero corpus-specific lookup tables, override branches, or baked percentages. Every scorecard embeds `ground_truth_sha256`, `prediction_sha256`, `config_sha256`, and `evaluator_file_sha256` for 100% deterministic replay.
- **Exact geometric matching (never sequential ID matching):**
  - Spaces are matched via 1-to-1 optimal assignment over exact analytic polygon intersection-over-union (`IoU >= 0.10`, centroid distance `<= 1800 mm`). `SP-xx` display labels are never used as join keys.
  - Openings are matched by WCS position (`<= 600 mm`).
  - 2.5D spatial relationships are matched by `(subject, target)` + directed relation type, scoring direction inversions (`above` vs `below`) explicitly as `direction_errors`.
- **Anti-gaming safeguards:**
  - Empty predictions always return `status = FAIL` (never `PASS`).
  - Duplicate predictions on the same GT object are penalized as `FP` (`+0 TP`).
  - `unknown` / abstentions reduce `coverage_rate` and raise `abstention_rate`; they are never counted as correct answers.
  - Correct values lacking traceable `source_handles` / `evidence` are flagged as `ungrounded_correct_guesses`.
  - Door-mark normalization trims whitespace, uppercases, collapses spaces, and **strictly preserves `D` vs `Đ`** (`D1 ≠ Đ1`).
  - False room merges, false splits, overlapping predicted polygons, self-intersections, and 2D polygon intersection invariant violations (`area(A ∩ B) > min(area(A), area(B))`) are reported explicitly.

### 1.2. Mandatory Evaluator Mutation & Provenance Suite (`EV-01..EV-21` — 21/21 PASS in `r2`)

Before trusting the evaluator on any corpus, 21 adversarial mutations (`EV-01..EV-15` from `r1` + `EV-16..EV-21` added in `r2`) verify that the evaluator catches every geometric, semantic, provenance, and 2.5D failure mode deterministically:

| Test | Adversarial Mutation | Expected Behavior | Measured Result (`r2`) | Status |
|---|---|---|---|---|
| `EV-01` | Set all 7 door marks to `DWC` | Drops to `2/7 (~28.57%)` | `2/7 (28.57%)` | **PASS** |
| `EV-02` | Swap room codes `WC02` and `WC03` | Drops to `2/4`, `right_fn_wrong_code=2` | `2/4 (50.00%)`, `2` | **PASS** |
| `EV-03` | Delete one true room | `spaces FN` increases by `+1` | `FN = 1` (was `0`) | **PASS** |
| `EV-04` | Add one fake door | `openings FP` increases by `+1` | `FP = 1` (was `0`) | **PASS** |
| `EV-05` | Flip glass roof relation `below` → `above` | `direction_errors = 1`, `lex_tp = 0`, `sem_tp = 0` | `dir_err=1, lex_tp=0, sem_tp=0` | **PASS** |
| `EV-06` | Inflate one room area by `+10%` (`16.0 → 17.6 m²`) | `max_abs_err = 1.6 m²` | `max_abs_err=1.6 m²` | **PASS** |
| `EV-07` | Translate one `4×4 m` room polygon by `+500 mm` X | Exact analytic IoU drops to `3500/4500 = 0.7778` | `min_iou = 0.7778` (exact) | **PASS** |
| `EV-08` | Change elevation `+3700 mm` → `+3900 mm` | `max_err = 200 mm`, accuracy drops to `1/2` | `1/2 (50.00%), max_err=200.0 mm` | **PASS** |
| `EV-09` | Duplicate 1 space and 1 opening | `+1 FP` each, `+0 TP`, `duplicate_predictions = 1` | `sp_dup=1, op_dup=1` | **PASS** |
| `EV-10` | Empty prediction (`0` objects) | `status = FAIL` | `status = FAIL` | **PASS** |
| `EV-11` | Return `unknown` for all claims | `coverage = 0%`, `abstention = 100%` | `0/18 (0.00%)`, `18/18 (100.00%)` | **PASS** |
| `EV-12` | Strip all provenance evidence references | `evidence_coverage = 0%`, `ungrounded > 0` | `0/15 (0.00%)`, `ungrounded=18` | **PASS** |
| `EV-13` | Swap valid marks `L2` ↔ `L3` between two doors | Position-exact mark accuracy drops `7/7 → 5/7` | `5/7 (71.43%)` | **PASS** |
| `EV-14` | Merge two rooms (`WC02 + WC03`) into one polygon | `false_merges_count = 1`, `FN >= 1` | `false_merges=1` | **PASS** |
| `EV-15` | Split one true room (`PN01`) into two halves | `false_splits_count = 1`, `FP >= 1` | `false_splits=1` | **PASS** |
| **`EV-16`** | Replace evidence with unstructured prose (`"looks like a bedroom"`) | Rejected as `unstructured_prose_evidence`, `ev_cov = 0%` | `prose_rejected=15, ev_cov=0/15, ungrounded=18` | **PASS** |
| **`EV-17`** | Cite nonexistent CAD handles (`DEAD1`, `DEAD2`) against GT manifest | Flagged `invalid_source_handles = 2`, `ev_cov` drops | `invalid_handles=2, ev_cov=13/15 (86.67%)` | **PASS** |
| **`EV-18`** | Cite nonexistent sheet IDs (`SH-999`, `Sheet 9999`) against GT manifest | Flagged `invalid_sheet_ids = 2`, `ev_cov` drops | `invalid_sheets=2, ev_cov=13/15 (86.67%)` | **PASS** |
| **`EV-19`** | Pair a valid handle with a valid but wrong sheet (`(sheet, handle)` mismatch) | Flagged `invalid_sheet_handle_pairs = 2` while `inv_h=0, inv_sh=0` | `invalid_pairs=2, inv_h=0, inv_sh=0, ev_cov=13/15` | **PASS** |
| **`EV-20`** | Emit `directly_above` once with `xy_overlap_area_m2 > 0` and once with `0` / missing XY proof | Lexical `0/2`; Semantic `1/2` (only proven overlap passes), `directly_above_missing_xy_proof = 1` | `lex_tp=0/2, sem_tp=1/2, missing_xy=1` | **PASS** |
| **`EV-21`** | Mix 1 wrong relation type on a GT pair with 1 extra relation outside GT scope | Separates `wrong_type_in_scope = 1` from `out_of_gt_scope_extra_count = 1` (`dir_err = 0`) | `wrong_type_in_scope=1, extra_out_of_scope=1, dir_err=0` | **PASS** |

- **Manifest-Backed Provenance (`r2`):** When the GT includes real DWG manifests (`known_source_handles`, `known_sheet_ids`, `known_sheet_handle_pairs`), the evaluator verifies every cited handle, sheet, and `(sheet, handle)` pair (`manifest_verified_against_gt = true`) and rejects prose-only evidence.
- **Separated 2.5D Scoring (`r2`):** Scorecards report `lexical_exact` and `semantic_canonical` F1 separately alongside `direction_errors`, `wrong_type_in_scope`, `directly_above_missing_xy_proof`, and `out_of_gt_scope_extra_count`.

---

## 2. Freeze, Isolation, `r1`/`r2` Separation & Holdout Governance (`P2.3`)

1. **Immutable `r1` Baseline vs `r2` Remediation:** The frozen pre-tuning `r1` evaluation directory (`local-acceptance/v030-alpha11-1-eval/`) is preserved 100% unmodified. All post-review `r2` runs live exclusively under `local-acceptance/v030-alpha11-1-r2/` and report `r1` vs `r2` side-by-side — explicitly distinguishing **frozen untouched holdout (`r1`)** from **post-tuning remediation (`r2`)**.
2. **True Zero-Leakage Masking (`T5_strict`):** Classic AutoLISP `(entdel)` silently skips text entities inside `BlockTableRecord`s (which left depth-2 nested `BA:3281` `FFL 4.500` readable in `r1`). In `r2`, Visual LISP `(vla-Delete)` across unlocked layers scrubs nested block text cleanly (`11,151/11,151` reopened entities verified: `0` non-grid texts, `0` attributes, `0` semantic block names, `0` `BA:3281` leaks).
3. **4-Axis `T8` Rough-Plan Scoring:** Rough-linework evaluations (`T8`, all blocks removed) are scored separately across (a) Geometry Detection, (b) Room Function / Wrong Inference, (c) Honest Abstention on bare enclosures without fixtures, and (d) Strict Isolation of `design_proposals` (`promoted_to_observed = false`).
4. **Source DWG Immutability & Holdout Graduation:** Every original DWG SHA-256 is verified `0` mismatches before and after runs. Once `Corpus-G` received post-tuning engine fixes in `r2`, it graduated out of "untouched holdout" status and is explicitly labeled as post-tuning remediation (`r2`) rather than unseen holdout.

---

## 3. Five-Column Evaluation Matrix (`Raw Baseline` + 4 Isolated AI Modes)

| Run | AI Model | Local MCP (`read_only`) | `Skill_autocad` | Full Project Dossier | Purpose |
|---|---|---|---|---|---|
| **Raw Baseline** | No | Yes | No | No | Measures untuned Rust+C# engine directly |
| **Mode 1** | Yes | Yes | No | No | AI reading masked single floor plan with raw MCP tools |
| **Mode 2** | Yes | Yes | Yes | No | Isolates Skill discipline (abstention, 6-state/5-state, rough-plan logic) without dossier |
| **Mode 3** | Yes | Yes | No | Yes | Isolates cross-sheet dossier access without Skill methodology |
| **Mode 4** | Yes | Yes | Yes | Yes | Full workflow: AI + MCP + Skill + multi-sheet dossier |

All 4 AI modes use the **same model, identical masked DWG copy, identical read-only pipe, and independent conversation sessions** (no cross-mode memory). Every session records `tools_called[]`, `skill_tools_called[]`, and `sheets_read[]`.

---

## 4. Progressive Missing-Data Masking (`T0–T8`) & Leakage Audit

| Code | Input Variant | Leakage Audit Surfaces Verified |
|---|---|---|
| `T0` | Untouched working copy | Baseline entity & text inventory |
| `T1` | Hide `30%` text/tag annotations (`seed=42`) | Manifest records exact deleted handles & actual ratio (`29.41%`) |
| `T2` | Hide `70%` text/tag annotations (`seed=42`) | Manifest records exact deleted handles & actual ratio (`70.59%`) |
| `T3` | Hide `100%` room names & plan text annotations | Checked top-level texts & captures |
| `T4` | Hide `100%` door/window marks & anonymize block names (`G_ANON_BLK_1..16`) | Block table names audited |
| **`T5`** | **Hide `100%` room names + door/window marks + elevations + anonymize blocks (4-mode input)** | **7-surface audit:** block names (`87` checked, `0` leaks), layer names (`0` leaks), top-level room texts (`0` leaks), door marks (`0` leaks), attributes (`0`), XDATA (`0`), hidden sheets (`0`); any residual depth-2 nested block text (e.g. `FFL 4.500` inside Revit shell block `BA` on `Corpus-G`) is transparently disclosed rather than hidden |
| `T6` | Architectural geometry + furniture/fixtures only | Annotations & symbols stripped |
| `T7` | Walls, columns & openings only | Furniture & annotations stripped |
| `T8` | Rough `LINE`/`ARC`/`POLYLINE` geometry only | Block references stripped |

---

## 5. Reproducibility Commands

```powershell
# 1) Verify evaluator mutation suite (EV-01..EV-15)
python local-acceptance/v030-alpha11-1-eval/evaluator/run_p01_mutation_tests.py

# 2) Verify P0.6 three-layer synchronization suite (SYNC-01..SYNC-10)
python local-acceptance/v030-alpha11-1-eval/evaluator/run_p06_sync_tests.py

# 3) Evaluate any prediction against locked ground truth
python scripts/evaluate_architectural_predictions.py `
  --gt <ground_truth.json> `
  --pred <prediction.json> `
  --out <scorecard.json>
```
