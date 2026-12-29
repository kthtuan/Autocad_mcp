# Evaluation Protocol (`v0.3.0-alpha.11.1`)

This document specifies the independent, reproducible, zero-hardcode evaluation protocol used to measure `MCP_AutoCAD` and `Skill_autocad` across synthetic suites (`L01–L12`, `GEN-01..GEN-15`) and real anonymized architectural corpora (`Corpus-A` through `Corpus-G`).

---

## 1. Zero-Hardcode Independent Evaluator (`scripts/evaluate_architectural_predictions.py`)

All accuracy scores in `v0.3.0-alpha.11.1` are computed strictly by an external deterministic Python evaluator (`SHA-256: 1BBBBB20B08001E24B73F2998F8543F05567BCA7C31A137CB2F964FE395EB829`) taking **three inputs only**:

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

### 1.2. Mandatory Evaluator Mutation Suite (`EV-01..EV-15` — 15/15 PASS)

Before trusting the evaluator on any corpus, 15 adversarial mutations verify that the evaluator catches every failure mode deterministically:

| Test | Adversarial Mutation | Expected Behavior | Measured Result | Status |
|---|---|---|---|---|
| `EV-01` | Set all 7 door marks to `DWC` | Drops to `2/7 (~28.57%)` | `2/7 (28.57%)` | **PASS** |
| `EV-02` | Swap room codes `WC02` and `WC03` | Drops to `2/4`, `right_fn_wrong_code=2` | `2/4 (50.00%)`, `2` | **PASS** |
| `EV-03` | Delete one true room | `spaces FN` increases by `+1` | `FN = 1` (was `0`) | **PASS** |
| `EV-04` | Add one fake door | `openings FP` increases by `+1` | `FP = 1` (was `0`) | **PASS** |
| `EV-05` | Flip glass roof relation `below` → `above` | `direction_errors = 1`, `rel TP = 0` | `direction_errors=1, tp=0` | **PASS** |
| `EV-06` | Inflate one room area by `+10%` (`16.0 → 17.6 m²`) | `max_abs_err = 1.6 m²` | `max_abs_err=1.6 m², mape=2.5%` | **PASS** |
| `EV-07` | Translate one `4×4 m` room polygon by `+500 mm` X | Exact analytic IoU drops to `3500/4500 = 0.7778` | `min_iou = 0.7778` (exact) | **PASS** |
| `EV-08` | Change elevation `+3700 mm` → `+3900 mm` | `max_err = 200 mm`, accuracy drops to `1/2` | `1/2 (50.00%), max_err=200.0 mm` | **PASS** |
| `EV-09` | Duplicate 1 space and 1 opening | `+1 FP` each, `+0 TP`, `duplicate_predictions = 1` | `sp_dup=1 fp=1; op_dup=1 fp=1` | **PASS** |
| `EV-10` | Empty prediction (`0` objects) | `status = FAIL` | `status = FAIL` | **PASS** |
| `EV-11` | Return `unknown` for all claims | `coverage = 0%`, `abstention = 100%` | `0/18 (0.00%)`, `18/18 (100.00%)` | **PASS** |
| `EV-12` | Strip all provenance evidence references | `evidence_coverage = 0%`, `ungrounded > 0` | `0/15 (0.00%)`, `ungrounded=18` | **PASS** |
| `EV-13` | Swap valid marks `L2` ↔ `L3` between two doors | Position-exact mark accuracy drops `7/7 → 5/7` | `5/7 (71.43%)` | **PASS** |
| `EV-14` | Merge two rooms (`WC02 + WC03`) into one polygon | `false_merges_count = 1`, `FN >= 1` | `false_merges=1, FN=1` | **PASS** |
| `EV-15` | Split one true room (`PN01`) into two halves | `false_splits_count = 1`, `FP >= 1` | `false_splits=1, FP=1` | **PASS** |

---

## 2. Freeze, Isolation & Holdout Governance (`P2.3`)

1. **Pre-holdout code & binary freeze:** Before opening an untouched holdout (`Corpus-G`), commit SHA, working tree state (`clean`), toolchain versions, and binary SHA-256 hashes of `autocad-mcp-server.exe`, `AutoCadMcpBridge.dll`, `Skill_autocad/dist/worker.mjs`, `evaluate_architectural_predictions.py`, and `sync_resolved_model.py` are sealed in `freeze_manifest.json`.
2. **Source DWG immutability:** Every original DWG in the holdout suite is hashed (`SHA-256`) at intake and re-verified after all runs (`source_integrity_unchanged = true`, `0` modified source files). All masking, reading, and write trials run strictly on isolated working copies inside gitignored `local-acceptance/`.
3. **Locked ground truth:** Ground truth is built from the unmasked reference dossier in a separate session and locked (`SHA-256` recorded) **before** executing any AI prediction mode. Neither code, evaluator, ground truth, nor scoring thresholds may be modified between modes; all discovered gaps are recorded in the backlog.
4. **Holdout graduation rule:** Once an untouched corpus is used for tuning in a subsequent milestone, it moves to the regression set and is never again reported as an unseen holdout.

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
