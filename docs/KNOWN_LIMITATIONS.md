# Known Limitations & Open Backlog (`v0.3.0-alpha.11.1`)

This registry documents every verified technical and architectural limitation remaining at the end of `v0.3.0-alpha.11.1`. Nothing below is hidden or discounted from acceptance reporting.

---

## 1. Architectural Recognition & Generalization Gaps (Discovered on Untouched `Corpus-G`)

1. **BIM/Revit Shell-and-Core Nested `DASHED` Partitions (`Raw MCP Spaces = 0/7` on `Corpus-G`):**
   - When an exported Revit/BIM drawing places all interior partitions on `I-WALL` with `DASHED` linetype inside a giant nested block (`BA`) and splits exterior `A-WALL` segments around window blocks, Raw MCP's global `DASHED` non-boundary exclusion prevents closed room tracing (`0` raw spaces across `T0–T7`).
   - *Current mitigation:* AI modes (`Modes 1–4`) recovered `7/7 (100%)` spaces by inspecting block `BA` via `inspect_block_definition` + `query_entities`.
   - *Planned fix:* Context-aware partition-layer recovery (separating cut-wall `I-WALL` partitions from overhead `HIDDEN` projections) and exterior wall-gap bridging across door/window inserts.
2. **Thin Exterior Decorative Facade Moldings (`Raw MCP Openings = 5 FP` on `Corpus-G`):**
   - Decorative `50 mm`-deep trim blocks (`A-GLAZ`) offset `30 mm` outside exterior walls were classified as extra windows by Raw MCP (`80.00%` raw F1). AI modes filtered all `5` (`100.00%` F1).
   - *Planned fix:* Depth/wall-containment & parallel-duplicate suppression in `elements.rs`.
3. **Raw Blind Room Semantics (`Corpus-F` Raw MCP):**
   - While `alpha.11.1` improved Raw MCP `Corpus-F` Room F1 (`80.00% → 94.12%`) and Opening F1 (`92.31% → 100.00%`), Raw MCP's heuristic room-function classifier still mis-assigned `5` matched spaces (`WI = 6/23`, `26.09%`) when labels were masked, compared to `0–4.35%` with AI+Skill.

---

## 2. Evaluation, Ground-Truth & Vocabulary Gaps

4. **`Corpus-G` Mean Room Polygon IoU (`0.7253` vs `≥ 0.90` Target — `PARTIAL`):**
   - The locked `provisional_ground_truth` drew coarse rectangular axis bays along Axis B (`WC1 = 12.47 m²`, `WC2 = 11.55 m²`), whereas all 4 AI modes traced net interior finish faces including the L-shaped open dressing/wardrobe alcoves (`Master BR = 22.89 m²`, `WC1 = 7.01 m²`, `Rear BR = 22.47 m²`, `WC2 = 5.57 m²`). Per `P2.3.4`, the locked GT was **not** altered mid-run; architect sign-off is required to confirm whether dressing alcoves belong to bedrooms (net finish-face polygons) or gross structural bays.
5. **`Corpus-G` Provisional Conflict GT vs Vector-Verified Findings (`1/3` vs Locked GT):**
   - Zooming 6× into vector CAD texts proved `WD-08 = 1400×1700` and `Axis 3–4 = 3500 mm` are actually consistent (two provisional GT conflicts originated from low-resolution raster misreads), while Mode 4 discovered **3 genuine cross-sheet conflicts** (`WD-06` Qty `10` vs `11`, `DW-03` vs `WD-03`, and `Attic FFL 11.250` vs `11.300`). Locked GT was kept untouched per `P2.3.4` and awaits architect adjudication.
6. **`Corpus-G` Spatial 2.5D Vocabulary Mismatch (`66.67%` vs `≥ 85%` Target — `PARTIAL`):**
   - Mode 4 achieved `2/3` exact 2.5D relations (`0` direction errors) but emitted `cuts_through` where GT expected canonical `penetrates` for `L2_VOID -> L2_FLOOR_SLAB`. Standardizing the exact 2.5D relation enum in `Skill_autocad`'s `vertical_cross_drawing` guide will resolve this cleanly.
7. **Depth-2 Nested Block Masking Residual (`Corpus-G` `T5`):**
   - Top-level leakage audit passed `0` leaks across 7 surfaces (`87` blocks anonymized), while a single depth-2 nested spot-elevation (`FFL 4.500` inside Revit block `BA`) remained readable inside `BA` in `corpus_g_T5_clean.dwg` and is disclosed transparently in the masking report (allowing Modes 1 & 2 to read `1/4` elevations legitimately from the active drawing).

---

## 3. Synchronization, Classification & Drafting Limits

8. **P0.6 CAD-Table Unverified Mark String Formatting (`Corpus-B` / `Corpus-F`):**
   - While `SYNC-01..SYNC-10` (`10/10`) and `Corpus-G` resolved `--verify-excel` (`10/10`, `sync_pass = true`) pass, `scripts/sync_resolved_model.py` (`_rebuild_autocad_tables`) currently formats unverified/conflict marks as `"CHUA_XAC_MINH"` / `"Đ5"` whereas `export_takeoff_excel.py` formats them as `"Chưa có mã (chờ KTS)"` / `"Xung đột (Đ5)"`. Frozen `e6ac145` code was not altered post-freeze; fix scheduled for the next patch.
9. **Remaining `other` Sheet Classifications (`Corpus-F`):**
   - `SH-36` (`floor_plan`) and `SH-77/78/80` (`door_detail`) now classify correctly, while `SH-75/76/79` (non-standard title attributes/strokes) remain `sheet_kind = other`.
10. **Locked-Layer Tool Rejection Envelope (`P3.2`):**
    - Attempting `create_lines` on locked layer `KTS_LOCKED_TEST` cleanly rejected the plan (`plan.status = "rejected"`, `valid = false`, diagnostic `LAYER_LOCKED`), preventing execution; however, the dry-run JSON-RPC envelope returned `isError: false` (tool-level rejection inside `structuredContent`) rather than a JSON-RPC `-32602` error envelope. Callers must inspect both JSON-RPC `error` and `plan.status`.
11. **Intrinsic Drawing Data Absences (Not Software Bugs):**
    - `Corpus-B` glass canopy slope, drainage direction, actual sloped glass area, and steel-to-RC anchor details are absent from the source dossier (`unknown`).
    - `Corpus-G` WC finished floor elevations are omitted numerically on Sheet 232 / Section A-A (only `-20 mm` step-down symbols exist) and remain strictly `null`.
12. **Deferred Capabilities & Governance Locks:**
    - `MCP_AutoCAD` remains **`v0.3.0-alpha.11.1`** (PR #11 open — not merged).
    - `Skill_autocad` remains **Draft PR #1** (exact `6` read-only MCP tools; **no Cloudflare deployment**).
    - `MCP_SketchUp` integration remains strictly **data-contract only** (`auto_3d_generation_enabled = false`, `sync_implemented = false`).
    - Automatic `AcDbTable` placement supports `ModelSpace` only (`PaperSpace` fails closed with `UNSUPPORTED_SPACE`).
