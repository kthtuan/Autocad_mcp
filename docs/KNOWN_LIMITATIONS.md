# Known Limitations & Open Backlog (`v0.3.0-alpha.11.1 r2`)

This registry documents every verified technical and architectural limitation remaining after `v0.3.0-alpha.11.1 (r2)`, clearly marking items resolved in `r2` versus items still open or awaiting architect sign-off.

---

## 1. Resolved in `r2` (Verified With Regression & Live Controls)

- **P0.1 `approved_model` Isolation (`FIXED`):** `0` approvals now emits `0` objects across JSON, Excel, CAD Tables, Overlays, and SketchUp (`P01-01..P01-04` PASS); `revoke_approve` verified.
- **P0.2 WCS Z-Datum Separation & 100% SketchUp Accounting (`FIXED`):** Relative sill vs WCS Z separated; split-level thresholds (`DR-03`), void windows (`WD-08`), unverified openings (`5CD`), and `open_void` extrusions strictly blocked (`P02-01..P02-06` PASS).
- **P0.3 `Corpus-B` Content-Based Canopy Audit (`FIXED`):** Filtered Vietnamese title-phrase `grid_axes` pollution, rejected `SH-25` (WC01) & `SH-26` (Rooftop Axis 4–5), honestly downgraded sheet-level `Q3`/`Q5` to `unknown` (`SH-24` lacks absolute Z tags), and passed `4/4` identical-title controls.
- **P0.4 Data-Driven `Corpus-G` Pipeline (`FIXED`):** Replaced manual patch script with pure `apply_prediction_to_raw` (`P04-01..P04-05` PASS, `relation_raw` preserved).
- **§3.1 Zero-Leakage `T5_strict` & Revit Raw Recovery (`FIXED`):** Visual LISP `(vla-Delete)` eliminated depth-2 `BA:3281` (`0` leaks across `11,151/11,151` entities); post-tuning Raw MCP improved on `Corpus-G` `T5_strict` from `0/7` → `6/7` spaces (`85.71%` F1) and `5` → `0` decorative facade molding FPs.
- **§3.3 Evaluator Manifest Provenance & 2.5D Vocabulary (`FIXED`):** `EV-01..EV-21` (`21/21` PASS) verifies real handle/sheet/`(sheet, handle)` pairs, rejects prose-only evidence, separates lexical vs semantic 2.5D; canonical 2.5D enum in `Skill_autocad@c798929` lifted `Corpus-G` Mode 4 to `3/3 (100%)` lexical & semantic 2.5D and `WI = 0/31 (0.00%)`.
- **§3.4 Real-DWG `--verify-excel` Parity (`FIXED`):** Unified `format_door_mark_display` + ID-based CLI verification now passes **`3/3` real DWGs (`Corpus-B`, `Corpus-F`, `Corpus-G r2`: `exit_code=0`, `sync_pass=True`, `governance_pass=True`)**.
- **§3.5 Live Write-Safety & Unlocked Control (`FIXED`):** `6/6` live AutoCAD 2026 checks PASS (`N1..N5` negative rejections + `P1` positive unlocked-layer create/inspect/rollback + wrong-error anti-false-pass self-check).

---

## 2. Open Technical & Architectural Limitations (Remaining After `r2`)

1. **Raw MCP Unwalled Open Zones & Interior Glass Shower Over-Segmentation (`Corpus-G` `T5_strict`):**
   - Post-tuning Raw MCP recovers `6/7` (`85.71%` F1) spaces on `Corpus-G`, but still misses unclosed/railing-bounded spaces (`L2_BALCONY_BC01` bounded by `A-FLOR-HRAL`, and open `L2_STAIR_HALL` landing open to `L2_VOID`) and splits `L2_REAR_WC` across its internal glass shower screen (`SP-06 + SP-07`). AI Modes 1/3/4 recover `7/7 (100%)`.
2. **Raw MCP `Corpus-G` `T8` Bare Rough Linework (`5/7` Spaces, `6` Openings vs `12` Enclosures / `17` Gaps):**
   - Post-tuning Raw MCP improved `T8` from `0/7, 0/10` (`r1`) to `5` spaces (`4 TP`) and `6` openings (`r2`), but still misses unclosed rough perimeter bays where exterior Revit wall faces are split across removed window blocks.
3. **Raw Blind Room Semantics (`Corpus-F` Raw MCP):**
   - `r2` cut `Corpus-F` Raw `WI` in half (`26.09% → 13.04%`, `fn_acc 2/9 → 5/9`), but `3/23` raw heuristic room-function errors remain on unlabeled rooms without AI+Skill.
4. **Rust `dossier.rs` Hub Transitivity on `Corpus-B` Active DWG (`XEL-01`):**
   - While `r2`'s content-based canopy matcher (`run_corpus_b_p03_r2_audit.py`) cleanly separates `SH-22..24` from `SH-25` (WC01) and `SH-26` (Rooftop Axis 4–5), Rust `search_project_dossier`'s union-find transitive linking still merges sheets linked through full-plan hub `SH-03` into `1` group (`XEL-01`) when no per-element zone filter is applied. Logged for next Rust dossier refactor.
5. **Remaining `other` Sheet Classifications (`Corpus-F`):**
   - `SH-36` (`floor_plan`) and `SH-77/78/80` (`door_detail`) classify correctly; `SH-75/76/79` (non-standard stroke/attribute titleblocks) remain `sheet_kind = other`.
6. **Locked-Layer Tool Rejection Envelope (`P3.2`):**
   - `create_lines` on locked layer `KTS_LOCKED_TEST` cleanly rejects (`PLAN_REJECTED` / `LAYER_LOCKED`, zero mutation) via structured plan output rather than JSON-RPC `-32602`; callers must inspect both JSON-RPC `error` and `plan.status`.
7. **Architect Confirmation Still Required (`NOT APPROVED` / `BOQ BLOCKED`):**
   - **`Corpus-G` Independent Net Finish-Face GT** (`r2` Mode 4 IoU `0.9803` vs `r1` coarse rect GT `0.7403`) remains `provisional_ground_truth_net_finish_awaiting_architect_confirmation` — requires licensed architect sign-off on net finish faces, dressing alcove inclusion, `WD-06` `11 vs 10` discrepancy (`27B` missing block, `5CD` missing tag), `DR-03` split-level threshold datum (`+4500` vs `+4450`), and `Attic FFL` `11.300` vs `11.250` (`-50 mm` wet roof-deck step hypothesis).
   - **New Unseen Holdout Needed for Next Milestone:** Because `Corpus-G` received post-tuning fixes in `r2`, it has graduated to regression/remediation status; a fresh unseen project (`Corpus-H`) is required for zero-shot holdout testing in the next milestone.
8. **Intrinsic Source Drawing Absences (Not Software Bugs):**
   - `Corpus-B` glass canopy slope, drainage direction, actual sloped glass area, anchor bolt details, and absolute Z tags on `SH-24` are absent from the source dossier (`unknown`).
   - `Corpus-G` structural slab levels (`SSL`), slab/beam soffits, and interior swing door marks (`BA:CEA/CE9/CE4/CE8`) are absent from the supplied sheets (`unknown`).
9. **Governance Locks Maintained:**
   - `MCP_AutoCAD` remains **`v0.3.0-alpha.11.1`** (PR #11 `OPEN` — not merged).
   - `Skill_autocad` remains **Draft PR #1** (exact `6` read-only MCP tools; **no Cloudflare deployment**).
   - `MCP_SketchUp` integration remains strictly **data-contract only** (`auto_3d_generation_enabled = false`, `sync_implemented = false`).
   - Automatic `AcDbTable` placement supports `ModelSpace` only (`PaperSpace` fails closed with `UNSUPPORTED_SPACE`).
