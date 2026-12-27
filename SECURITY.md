# Security Policy

## Core Security Principles

1. **No Arbitrary Code Execution by Default**
   - `MCP_AutoCAD` exposes a strictly typed, whitelisted set of CAD operations.
   - It does **not** expose AutoLISP evaluation, arbitrary AutoCAD command-line injection (`SendStringToExecute`), or dynamic C# compilation/execution endpoints.
2. **Local-First IPC Isolation**
   - The Rust MCP Server communicates with `AutoCadMcpBridge.dll` over a local Windows Named Pipe (`\\.\pipe\kts-autocad-mcp-<user>`).
   - The C# bridge enforces `PipeOptions.CurrentUserOnly` and an explicit `PipeSecurity` DACL granting access exclusively to the current Windows user SID.
   - No local TCP/HTTP port is opened in v0.1.0.
3. **Permission Modes & Drawing Safety**
   - Supports `read_only` mode (`--read-only` CLI flag or `AUTOCAD_MCP_MODE=read_only`) which blocks all mutating operations before touching the bridge.
   - Mutating operations require a matching `drawing_token` bound to the active drawing and revision to prevent accidental edits on the wrong MDI tab.
   - Entities on **locked layers** or inside **External References (Xrefs)** are strictly protected from modification or deletion.
   - Every mutation runs inside an atomic AutoCAD `Transaction` with deterministic rollback journaling (`rollback_operations`) and native AutoCAD `UNDO` preserved.
4. **No Hardcoded Secrets or Host Paths**
   - Zero API keys, user credentials, or machine-specific paths are committed to the repository.
   - `MCP_AutoCAD` is LLM-provider agnostic and does not store AI account tokens.

## Reporting a Vulnerability

Please report security issues privately to the repository owner (`kthtuan`) via GitHub Security Advisories at <https://github.com/kthtuan/Autocad_mcp/security/advisories>.
