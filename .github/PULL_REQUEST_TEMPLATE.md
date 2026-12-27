## Summary
- Describe what changed and why.

## Verification Status
- [ ] Rust unit & integration tests (`cargo test --workspace`)
- [ ] C# AutoCAD .NET 8 Bridge build (`dotnet build bridges/autocad-dotnet/AutoCadMcpBridge.csproj -c Release`)
- [ ] Live AutoCAD 2025/2026 verification (`scripts/test-live-v011-full.ps1`, NO `--mock`) — *state if N/A for docs-only PR*

## Safety & Governance Checklist
- [ ] No hardcoded host paths, user names, or API keys
- [ ] No arbitrary AutoCAD code/LISP/command execution introduced
- [ ] Live vs. simulated test results clearly distinguished
- [ ] Documentation / `CHANGELOG.md` updated if behavior changed
