# Known Limitations & Open Backlog (`v0.3.0-alpha.11.1 r3`)

This registry documents every verified technical and architectural limitation remaining after `v0.3.0-alpha.11.1 (r3)` and the frozen zero-shot holdout **`Corpus-H`**, clearly marking items resolved in `r2`/`r3` versus items still open for `v0.3.0-alpha.12` or awaiting architect sign-off.

---

## 1. Resolved in `r3` (Verified With Adversarial Tests, Live AutoCAD 2026 & `Corpus-G r3` / `Corpus-B`)

- **Step 1 — Server/Bridge/Autoloader Sync & External ChatGPT Connectivity (`FIXED`):** Synchronized installed Server (`autocad-mcp-server.exe`) and Autoloader Bridge (`AutoCadMcpBridge.dll`) to clean `22356d2` (`41` tools, bit-identical SHA-256), preserving Windows `CurrentUserOnly` pipe security; externally verified live from ChatGPT (`remote_status`, `drawing_info`, `recognize_architectural_plan`).
- **P0.1 — Verbatim Raw CAD Packets & `P0.1-SWAP` Anti-Memorization (`FIXED`):** Replaced pre-interpreted dossier summaries with 100% verbatim CAD packets + generic coordinate-based CAD schedule table parser (`prepare_raw_eval_packet.py`); `P0.1-SWAP` (`138` verbatim swaps: `WD-07 ↔ WD-08`, `FFL +500 mm`) verified literal reading (`137/137` refs, `0` memorization).
- **P0.2 — 3-Tier Content-Verified Provenance (`FIXED` on `Corpus-G`; detail-sheet false positive logged from `Corpus-H`):** Separated `presence` / `existence` / `content_verified` (`EV-22..25` PASS); caught `Corpus-G r3` Mode 3 legend/header citations (`exist=100%` vs `content=85.19%`, `downgraded=4`), while Mode 4 (`Skill ON`) scored `29/29 (100%, hdr=0, down=0)`.
- **P0.3 — Read-Only GT Immutability, Opaque ID Invariance & Circulation Taxonomy (`FIXED`):** Verified `EV-26..27` PASS and `gt_sha256_before == gt_sha256_after` across all `Corpus-G r3` & `Corpus-H` evaluations; cleanly separated `stair_hall` vs `stair_void` vs `staircase` vs `living_hall`.
- **P0.4 — Exact Boolean-Union Hole Subtraction, BBox Lock & 5-Stage Area Parity (`FIXED`):** Verified `P04-HOLE-01..05` PASS (`0` double-subtraction on overlapping holes), `EST|BBOX|...` lock, and `--verify-excel --prediction-json` `exit_code=0` on `Corpus-G r3` (`9/9` spaces, `max_delta=0.005 m²`, `SP-07` `16.49 - 2.325 = 14.165 m²`, landing finish `7.845 m²` separate) and `Corpus-H` (`15/15` spaces, `max_delta=0.01 m²`).
- **P1 — Rust `A-GLAZ` Windows, Sanitary Shower Separation & Anti-Hub-Transitivity (`FIXED`):** Live `Corpus-G r3` Raw MCP improved exterior opening classification from `1/10` (`r2`) → **`10/10` (`16/16` total, `100%` F1 & kind)** and stopped splitting `L2_REAR_WC` across its shower glass (`0` splits); live `Corpus-B` `dossier.rs` cleanly separated `XEL-01` ≠ `XEL-02` (`WC01`) ≠ `XEL-03` (Roof).
- **§4 — Visual Overlays & Vector Close-Ups (`FIXED`):** Fixed blank close-ups (`corpus_g_r3_4c17_vector_closeup.png` `330` vectors, `27B` `509` vectors), vertical Z-callout overlaps (`4450/4480/4500 mm`), title overlap, and Vietnamese Unicode glyphs (all visually inspected).

## 2. Resolved in `r2` (Preserved Immutable)

- **P0.1 `approved_model` Isolation (`FIXED`):** `0` approvals now emits `0` objects across JSON, Excel, CAD Tables, Overlays, and SketchUp (`P01-01..P01-04` PASS); `revoke_approve` verified.
- **P0.2 WCS Z-Datum Separation & 100% SketchUp Accounting (`FIXED`):** Relative sill vs WCS Z separated; split-level thresholds (`DR-03`), void windows (`WD-08`), unverified openings (`5CD`), and `open_void` extrusions strictly blocked (`P02-01..P02-06` PASS).
- **P0.3 `Corpus-B` Content-Based Canopy Audit (`FIXED`):** Filtered Vietnamese title-phrase `grid_axes` pollution, rejected `SH-25` (WC01) & `SH-26` (Rooftop Axis 4–5), honestly downgraded sheet-level `Q3`/`Q5` to `unknown` (`SH-24` lacks absolute Z tags), and passed `4/4` identical-title controls.
- **P0.4 Data-Driven `Corpus-G` Pipeline (`FIXED`):** Replaced manual patch script with pure `apply_prediction_to_raw` (`P04-01..P04-05` PASS, `relation_raw` preserved).
- **§3.1 Zero-Leakage `T5_strict` & Revit Raw Recovery (`FIXED`):** Visual LISP `(vla-Delete)` eliminated depth-2 `BA:3281` (`0` leaks across `11,151/11,151` entities); post-tuning Raw MCP improved on `Corpus-G` `T5_strict` from `0/7` → `6/7` spaces (`85.71%` F1) and `5` → `0` decorative facade molding FPs.
- **§3.3 Evaluator Manifest Provenance & 2.5D Vocabulary (`FIXED`):** `EV-01..EV-21` (`21/21` PASS) verifies real handle/sheet/`(sheet, handle)` pairs, rejects prose-only evidence, separates lexical vs semantic 2.5D; canonical 2.5D enum in `Skill_autocad@c798929` lifted `Corpus-G` Mode 4 to `3/3 (100%)` lexical & semantic 2.5D and `WI = 0/31 (0.00%)`.
- **§3.4 Real-DWG `--verify-excel` Parity (`FIXED`):** Unified `format_door_mark_display` + ID-based CLI verification now passes **`3/3` real DWGs (`Corpus-B`, `Corpus-F`, `Corpus-G r2`: `exit_code=0`, `sync_pass=True`, `governance_pass=True`)**.
- **§3.5 Live Write-Safety & Unlocked Control (`FIXED`):** `6/6` live AutoCAD 2026 checks PASS (`N1..N5` negative rejections + `P1` positive unlocked-layer create/inspect/rollback + wrong-error anti-false-pass self-check).

---

## 3. Open Technical & Architectural Limitations (Remaining After `r3` & Frozen `Corpus-H` Holdout — Backlog for `v0.3.0-alpha.12`)

1. **Detail-Sheet `is_header_cell` False Positives & VNI Decoding (`prepare_raw_eval_packet.py`, Discovered on `Corpus-H`):**
   - Non-schedule door-detail sheet titles (`DOORS_DETAILS`, e.g. `'Ñ3'`, `'CỬA ĐI 4 CÁNH MỞ (4200 X 2950)'`) were marked `is_header_cell=True` during `known_entity_records` generation, artificially depressing `Corpus-H` Mode 3 (`42.31%`) and Mode 4 (`39.22%`) `content_verified_rate`. Fix in `alpha.12`: restrict `is_header_cell` strictly to table headers on explicit schedule sheets and decode VNI `'Ñ'` in entity records.
2. **2D-Only `layered_elements` Matching on Stacked Identical-XY Slabs (`evaluate_architectural_predictions.py`, Discovered on `Corpus-H`):**
   - When multiple vertical elements share identical 2D XY footprints (`L1_SLAB 0 mm`, `L2_SLAB +3800 mm`, `ATTIC_SLAB +7400 mm`; or `WC 01`, `WC 02`, `ROOF_WATERTANK`), 2D XY IoU matching arbitrarily swaps levels, causing false elevation errors (`7400 mm`) and inverted `above`/`below` flags on `Corpus-H` Mode 4. Fix in `alpha.12`: include Z-level proximity in `layered_elements` Hungarian cost matrix.
3. **`sync_resolved_model.py:83` `AttributeError` & WBLOCK-Reminted Handle Opening Join (Discovered on `Corpus-H`):**
   - `compute_persistent_id` assumes `{"x","y"}` dicts in `layered_elements[].footprint_polygon` and throws `AttributeError` on `[[x,y]]` lists; opening merge joins on raw handle alone (`door_sync_checked=0` when `raw_mcp` came from a WBLOCK-reminted file). Fix in `alpha.12`: accept both point formats and add centroid fallback for opening joins.
4. **Raw MCP Non-AIA Generalization Gap (`crates/recognition`, Discovered on `Corpus-H`):**
   - On unseen non-AIA Vietnamese villa `Corpus-H`, Raw MCP `22356d2` achieved `45.45%` spF1 (`5/15`) and `58.54%` opF1 (`12/27`) due to unclosed line-drawn windows/terraces, Vietnamese layers (`KX- NET TUONG`, `NCUA`, `cua`), and 4-leaf French doors (while AI Modes 1–4 recovered `90.3%–96.6%` spF1 and `27/27` exact door marks). Similarly on `Corpus-G`, unwalled railing balconies (`L2_BALCONY_BC01`) and open stair halls remain open in Raw MCP (`5/7` spaces).
5. **Room Code Prefix Stripping & Conflict Category Synonyms (`evaluate_architectural_predictions.py`, Discovered on `Corpus-H`):**
   - `normalize_room_code` stripped `"P"` from `"PNC"` → `"NC"`, and strict conflict category tokens missed valid cross-DWG conflict paraphrases (`cross_dwg_mark_mismatch` vs `cross_drawing_mark_mismatch`).
6. **Raw Blind Room Semantics (`Corpus-F` Raw MCP):**
   - `3/23` (`13.04%`) raw heuristic room-function errors remain on unlabeled rooms without AI+Skill.
7. **Remaining `other` Sheet Classifications (`Corpus-F`) & Locked-Layer Tool Rejection Envelope:**
   - `SH-75/76/79` non-standard stroke titleblocks remain `sheet_kind = other`; `create_lines` on locked layers rejects via `PLAN_REJECTED` / `LAYER_LOCKED` plan payload (callers must check both JSON-RPC `error` and `plan.status`).
8. **Architect Confirmation Still Required (`NOT APPROVED` / `BOQ BLOCKED`):**
   - Both **`Corpus-G`** and **`Corpus-H`** provisional ground truths remain `provisional_ground_truth_awaiting_architect_confirmation`; `approved_model` has `0` objects and `boq_release_allowed = false`.
9. **Intrinsic Source Drawing Absences (Not Software Bugs):**
   - `Corpus-B` canopy slope, drainage, anchor bolts, and absolute Z on `SH-24` (`unknown`).
   - `Corpus-G` structural slab levels (`SSL`), soffits, and interior swing door marks (`unknown`).
   - `Corpus-H` `WC 03`, `WC 04`, and North `TERRACE` lack explicit FFL tags (`unknown` — zero assumed WC drops).
10. **Governance Locks Maintained:**
    - `MCP_AutoCAD` remains **`v0.3.0-alpha.11.1`** (PR #11 `OPEN` — not merged).
    - `Skill_autocad` remains **Draft PR #1** (exact `6` read-only MCP tools; **no Cloudflare deployment**).
    - `MCP_SketchUp` integration remains strictly **data-contract only** (`auto_3d_generation_enabled = false`, `sync_implemented = false`).
    - Automatic `AcDbTable` placement supports `ModelSpace` only (`PaperSpace` fails closed with `UNSUPPORTED_SPACE`).
