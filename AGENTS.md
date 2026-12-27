# AGENTS.md — Contributor & AI Agent Guidelines for MCP_AutoCAD

## Project Identity
- **Project:** MCP_AutoCAD (KTS Data Ecosystem)
- **Repository:** `https://github.com/kthtuan/Autocad_mcp`
- **License:** GPL-3.0-only
- **Architecture:** Rust Core (`crates/*`) + C# AutoCAD .NET 8 Bridge (`bridges/autocad-dotnet`)

## Engineering Rules
1. **Rust-first, not Rust-only:** Put geometry, planning, validation, schemas, and MCP protocol logic in Rust crates; keep the C# AutoCAD Bridge strictly focused on AutoCAD .NET API interop, thread marshalling, DocumentLock, Transactions, and rollback journaling.
2. **No empty modules or fake tools:** Never add stub crates or placeholder MCP tools that return fabricated data.
3. **No hardcoded paths or secrets:** Never commit `C:\Users\...`, `E:\Program Files\...`, API keys, or machine names into source files or `.csproj`. Use environment variables (`AUTOCAD_DIR`, `AUTOCAD_MCP_PIPE`, `AUTOCAD_MCP_MODE`) and registry auto-discovery.
4. **Mandatory 8-stage mutation workflow:** All mutating operations must run through `Inspect -> Analyze -> Recognize -> Plan -> Preview -> Execute -> Verify -> Report`. Never report success without verifying actual post-execution state.
5. **No arbitrary code execution:** Never add unrestricted `SendStringToExecute`, LISP eval, or shell execution tools.
6. **Honest test reporting:** Always distinguish between:
   - Live AutoCAD tests (verified inside a real AutoCAD process),
   - Simulated tests (verified via `MockAutoCadBridge` or Named Pipe loopbacks), and
   - Pending / untested scenarios.
7. **Stderr logging only:** In `autocad-mcp-server`, all logs/diagnostics must write to `stderr` so MCP JSON-RPC framing on `stdout` is never corrupted.
8. **Respect sibling repositories:** Never modify or publish `MCP_Sketchup` source files without explicit authorization.
9. **Mandatory Pull Request workflow (no direct pushes to `main`):** Every code, documentation, or packaging update MUST be committed on a dedicated branch (`feat/...`, `fix/...`, `chore/...`, `docs/...`) and submitted as a GitHub Pull Request into `main` with clear summary and verification evidence. Never push directly to `main`.
