# MCP_AutoCAD — AI-Powered Architectural CAD Platform

[![License: GPL v3](https://img.shields.io/badge/License-GPLv3-blue.svg)](LICENSE)
[![Milestone: v0.1.1](https://img.shields.io/badge/Milestone-v0.1.1-green.svg)](ROADMAP.md)

**MCP_AutoCAD** is an open-source plugin and Rust Core engine connecting **Autodesk AutoCAD** with AI assistants via the **Model Context Protocol (MCP)**. Built within the **KTS Data** ecosystem, it is designed as a foundation for architectural CAD understanding, safe transactional drafting, standards compliance, and future 2D-to-3D interoperability with **MCP_Sketchup**.

---

## Architecture Overview (Rust-First, Not Rust-Only)

- **Rust Core & MCP Server (`crates/`):**
  - `project-schema` — Shared IPC protocol contracts, CAD DTOs, structured error codes, and KTS Data cross-app `KtsCadObject` schema.
  - `geometry-core` — Deterministic 2D/3D CAD math (length, perimeter, area with bulge arcs, segment intersections, WCS/UCS transforms, and O(N) geometry audit).
  - `validation` — Coordinate/parameter guardrails, batch limits, `read_only` enforcement, locked-layer and Xref protection.
  - `planner` — Mandatory 8-stage workflow (`Inspect -> Analyze -> Recognize -> Plan -> Preview -> Execute -> Verify -> Report`), deterministic `PlanStore`, and post-execution verification.
  - `mcp-server` — Official `rmcp` stdio MCP server (`autocad-mcp-server.exe`) + Windows Named Pipe IPC client + `MockAutoCadBridge`.
- **C# AutoCAD .NET 8 Bridge (`bridges/autocad-dotnet/`):**
  - `AutoCadMcpBridge.dll` targeting `net8.0-windows` (AutoCAD 2025/2026) with zero third-party NuGet dependencies and zero hardcoded paths.
  - Current-user SID-secured Windows Named Pipe server (`\\.\pipe\kts-autocad-mcp-<user>`).
  - Safe UI-thread marshalling, `DocumentLock`, atomic `Transaction`, `drawing_token` protection, and deterministic `rollback_operations`.
  - **No arbitrary code, command-line, or AutoLISP execution by default.**

See [ARCHITECTURE.md](ARCHITECTURE.md) and [docs/ADR-001-architecture.md](docs/ADR-001-architecture.md) for detailed design decisions.

---

## v0.1.0 MCP Tools (17)

| Group | Tools |
|---|---|
| **Inspection & Query (8)** | `remote_status`, `drawing_info`, `list_open_drawings`, `get_selection`, `inspect_entities`, `query_entities`, `list_layers`, `list_blocks` |
| **Workflow & Safety (4)** | `plan_operations`, `validate_operations`, `execute_operations`, `rollback_operations` |
| **Typed Drafting (5)** | `create_lines`, `create_polylines`, `create_circles`, `modify_entities`, `delete_entities` |

Full parameter and error code reference: [docs/MCP_TOOLS.md](docs/MCP_TOOLS.md).

---

## Quick Start

1. **Build Rust MCP Server:**
   ```powershell
   cargo build --release --bin autocad-mcp-server
   ```
2. **Build C# AutoCAD .NET 8 Plugin:**
   ```powershell
   dotnet build bridges/autocad-dotnet/AutoCadMcpBridge.csproj -c Release
   ```
3. **Load into AutoCAD 2025/2026:**
   - Run `NETLOAD` inside AutoCAD and select `bridges/autocad-dotnet/bin/Release/AutoCadMcpBridge.dll`.
   - Verify with `MCPSTATUS`.
4. **Register MCP Server** in Antigravity, Claude Desktop, Claude Code, or Codex CLI using [examples/mcp_config.antigravity.json](examples/mcp_config.antigravity.json) and [docs/INSTALL_AND_DEBUG.md](docs/INSTALL_AND_DEBUG.md).

---

## Documentation

- [ARCHITECTURE.md](ARCHITECTURE.md) — System architecture, IPC framing, threading, and rollback design
- [docs/ADR-001-architecture.md](docs/ADR-001-architecture.md) — Technical decisions & environment audit
- [docs/MCP_TOOLS.md](docs/MCP_TOOLS.md) — Complete API reference for all 17 v0.1 tools
- [docs/INSTALL_AND_DEBUG.md](docs/INSTALL_AND_DEBUG.md) — Build, NETLOAD, MCP client config, and debugging guide
- [docs/COMPATIBILITY.md](docs/COMPATIBILITY.md) — AutoCAD / .NET / Rust / MCP compatibility matrix
- [docs/TEST_REPORT_v0.1.1.md](docs/TEST_REPORT_v0.1.1.md) — Live AutoCAD 2026 verification report (28/28 passed), 1k/10k/100k DWG benchmarks, and identity audit
- [docs/TEST_REPORT_v0.1.md](docs/TEST_REPORT_v0.1.md) — Initial v0.1.0 build & simulated test report
- [ROADMAP.md](ROADMAP.md) — Milestone plan from v0.1 through v1.0
- [SECURITY.md](SECURITY.md) — Security model & policy
- [CHANGELOG.md](CHANGELOG.md) — Release history

## License

Licensed under the **GNU General Public License v3.0** — see [LICENSE](LICENSE).
