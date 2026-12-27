# MCP_AutoCAD v0.2.3 — Exact Tilted-OCS Scope, Build Provenance & Real Architectural Task Report

> **Verification Report** for `feat/v0.2.3-exact-tilted-ocs-and-provenance` -> `main`.  
> Executed **independently of `Skill_autocad`** against **Autodesk AutoCAD 2026 (`NO --mock`)**, using binaries compiled from a **100% clean Git working tree** (`server_tree=clean`, `bridge_tree=clean`).

---

## 1. Clean-Tree Build & Binary Provenance

| Field | Value |
|---|---|
| **Tested Source Commit SHA (SHA-256 Git)** | `e680f3f50ac9c36a5aa102af1cc3034d4f8184321005c3801946c94843603bed` |
| **Working Tree State at Build Time** | **`clean`** (verified in both binaries via `remote_status` and `--version`) |
| **Server `--version` Output** | `autocad-mcp-server 0.2.3 (commit=e680f3f50ac9c36a5aa102af1cc3034d4f8184321005c3801946c94843603bed tree=clean)` |
| **Bridge Embedded Provenance** | `bridge_version=0.2.3`, `bridge_git_commit=e680f3f50ac9...`, `bridge_git_tree_state=clean` |
| **AutoCAD Version** | Autodesk AutoCAD 2026 — `R25.1.164.0.0` (API `25.1.0.0`, `net8.0-windows`) |
| **`autocad-mcp-server.exe` SHA-256** | `6EFE25A8FEA24D4918777143C0E9D1C0F8978D84286789820388E3BC50EB92B4` |
| **`AutoCadMcpBridge.dll` SHA-256** | `50409A28864FE8CBF336DEB26B9BB1120A4EADCD63DED08D6D0A8508B18C336D` |
| **Live v0.2.3 Suite Raw Log** | [docs/logs/v0.2.3-live-autocad-2026.log](logs/v0.2.3-live-autocad-2026.log) |
| **Anonymized Real Architectural Task Log** | [docs/logs/v0.2.3-real-arch-task-anonymized.log](logs/v0.2.3-real-arch-task-anonymized.log) |
| **Live Test Driver** | [scripts/test-live-v023-exact-and-provenance.ps1](../scripts/test-live-v023-exact-and-provenance.ps1) |

---

## 2. Tilted OCS `Circle`/`Arc`, Strict `required_accuracy` & Provenance Verification (`6 / 6 Live PASS`, `40 / 40 Rust PASS`)

| # | Live Test (`NO --mock`) | Status | Evidence |
|---|---|---|---|
| 1 | `01_embedded_provenance_server_and_bridge_live` | **PASS (Live)** | `commit_match=True` (`e680f3f50ac9...`), `server_tree=clean`, `bridge_tree=clean` |
| 2 | `02_tilted_circle_rejects_flat_r1000_false_positive_live` | **PASS (Live)** | Tilted `Circle` (`normal=(0,0.6,0.8)`, `r=1000` -> projected `ry=800`): window at `y=850..950` returns `0` matches |
| 3 | `03_exact_only_vs_verified_vs_any_on_tilted_circle_live` | **PASS (Live)** | `required_accuracy="exact_only"` returns **only** the `Exact` line (0 tilted circles, 0 blocks); `verified` returns `Line` (`exact`) + tilted `Circle` (`approximate`, `dist=200.0mm` vs expected `200mm`) and excludes `BlockReference` (`unsupported`); `any` reports `unsupported=1` |
| 4 | `04_tilted_arc_excluded_by_exact_only_included_by_verified_live` | **PASS (Live)** | Tilted `Arc` (`normal=(0,0.6,0.8)`): `exact_only=0`, `verified=1 (accuracy=approximate)` |
| 5 | `05_flipped_minus_z_arc_exact_in_wcs_q2_live` | **PASS (Live)** | Flipped `-Z` `Arc` (`normal=(0,0,-1)`, OCS `0..π/2`): reflected via AutoCAD Arbitrary Axis to WCS Q2 -> `q2_exact_hits=1`, `q1_hits=0` |
| 6 | `06_legacy_exact_geometry_only_rejects_approximate_ellipse_live` | **PASS (Live)** | Legacy `exact_geometry_only=true` maps strictly to `exact_only`: returns `1` exact line and **0** `Ellipse`s; `required_accuracy="verified"` returns `Ellipse` (`approximate`) |

Headless Rust Core (`cargo test --workspace`): **40 / 40 PASSED** (0 warnings), including `narrow_phase::tests::tilted_and_flipped_ocs_circle_and_arc_never_falsely_claim_exact` and `v023_exact_only_rejects_approximate_tilted_arc_and_spline_and_reports_provenance`.

---

## 3. End-to-End Real Architectural Task (Copy of Real Commercial Podium DWG, No `Skill_autocad`)

### Task Performed
On an isolated copy of a real Vietnamese commercial podium DWG (`448` top-level entities, `93` layers, `1` locked layer, `689` blocks / `20` dynamic / `0` Xrefs, `12` layouts / `21` viewports, `millimeters`, `WCS`, `X ≈ 13.7M mm`):
1. Audited units, UCS, layers, locked layers, blocks, Xrefs, layouts, viewports, and expanded nested elevator-core geometry (`16,041` WCS primitives in zone) to confirm exact neighboring room boundaries.
2. Verified `spatial_query(required_accuracy="exact_only")` returned `31` exact entities with `0` approximate/unsupported leaks (vs `50` broad-phase in `any`).
3. Executed a dedicated **rollback verification pass** (closed boundary + modified label + temporary line -> rolled back -> confirmed `closed=false`, original label restored, temp handle erased, entity count `448` restored).
4. Planned, validated, and atomically executed the architectural edit:
   - Eliminated 100% duplicate misplaced GFA polyline on a road layer,
   - Closed an open boundary polyline,
   - Updated the target community room label with verified net area (`102.3m2`),
   - Computed inward `220 mm` perimeter wall lining in 1 call (`offset(side="inward")`) and subdivided the room with a `200 mm` partition wall creating a `2,800 mm` South storage room, an `8,550 mm` North main hall, and a `900 mm` clear single-leaf doorway (`900 mm` leaf + `90°` swing arc),
   - Assigned 6 durable `KTS_DATA_ID` UUIDs.
5. Verified **0 out-of-scope edits** across all `444 / 444` untouched original entities (including neighboring rooms, elevator core, tables, and locked layer).
6. Saved copy via `save_drawing`, confirmed **original & before DWG SHA-256 unchanged**, closed AutoCAD #1, **re-opened the saved copy in a fresh AutoCAD #2**, plotted BEFORE/AFTER AutoCAD PNGs, and re-measured every dimension from disk.

### Measured Dimensional Deviations (Re-Opened from Disk in Fresh AutoCAD #2)

| Architectural Dimension | Target | Measured (Disk Re-Open) | Deviation (`Δ`) |
|---|---|---|---|
| Clear interior width (room − 2×220 mm) | `8,860.000 mm` | `8,860.005 mm` | `0.0051 mm` *(inherited from source polyline `9300.005 mm`)* |
| Clear interior depth (room − 2×220 mm) | `11,550.000 mm` | `11,550.000 mm` | `0.0000 mm` |
| Clear interior net area | `102.3330 m²` | `102.3331 m²` | `0.000059 m²` |
| Left partition pier width | `1,200.000 mm` | `1,200.000 mm` | `0.0000 mm` |
| Right partition pier width | `6,760.000 mm` | `6,760.005 mm` | `0.0051 mm` |
| Partition wall thickness (L / R) | `200.000 mm` | `200.000 / 200.000 mm` | `0.0000 mm` |
| Door clear opening width | `900.000 mm` | `900.000 mm` | `0.0000 mm` |
| Door leaf length | `900.000 mm` | `900.000 mm` | `0.0000 mm` |
| Door 90° swing arc length | `1,413.717 mm` | `1,413.717 mm` | `0.0000 mm` |
| South storage clear depth | `2,800.000 mm` | `2,800.000 mm` | `0.0000 mm` |
| North main hall clear depth | `8,550.000 mm` | `8,550.000 mm` | `0.0000 mm` |
| Neighbor right room area (untouched) | `109.8000 m²` | `109.8000 m²` | `0.000001 m²` |

---

## 4. What Could NOT Be Completed & Missing MCP Tools Identified from Real Practice

The following genuine architectural drafting steps **could not be performed** through the current 28 MCP tools and define the exact priority backlog before deploying `Skill_autocad`:

| Priority | Uncompleted Architectural Need (Observed in Real Task) | Missing MCP Tool / Capability |
|---|---|---|
| **P0** | **Add a new room label** (`"KHO - 24.8m2"`) inside the newly partitioned South storage room (could only edit an existing text entity) | `create_texts` / `create_mtexts` (with `style`, `height`, `rotation`, `attachment`, `layer`) |
| **P0** | **Fix the `5.001 mm` single-corner tilt** on an existing wall boundary polyline without deleting & recreating the whole entity (losing handle/Xdata/KTS ID) | Vertex-level edit in `modify_entities` (`set_vertices` / `move_vertex` with rollback snapshot) |
| **P0** | **Hatch new cut walls** (`220 mm` lining & `200 mm` partition) to match architectural drafting conventions | `create_hatches` (pattern name, scale, angle, associative boundary handles) |
| **P1** | **Annotate partition & doorway dimensions** (`900`, `200`, `2800`, `8550`, `8860`) directly on the plan | `create_dimensions` (aligned / linear / angular, dimstyle, layer) |
| **P1** | **Insert a reusable standard door block** from the drawing's existing `689` block definitions instead of drafting `LINE` + `ARC` primitives | `insert_blocks` (block name, insertion point, scale, rotation, attribute values, layer) |
| **P2** | **Manage layer properties & visual capture** (create standardized layer if missing, toggle/lock layer, capture viewport/window PNG for AI self-inspection without external scripts) | `manage_layers` (`create`/`modify`) and `capture_view` (window/extents PNG export) |
