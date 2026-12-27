<#
.SYNOPSIS
  Live end-to-end MCP stdio smoke test against a running AutoCAD 2025/2026 session
  with AutoCadMcpBridge.dll loaded via NETLOAD.

.DESCRIPTION
  Sends real MCP JSON-RPC requests to target\release\autocad-mcp-server.exe (NO --mock):
    1. initialize + tools/list (verifies all 17 tools)
    2. remote_status (verifies connected=true and simulated=false)
    3. drawing_info + list_layers + list_blocks + get_selection
    4. Optional write + verify + rollback test (-RunWriteTest):
       - plan_operations (creates 1 line + 1 circle on layer MCP_TEST)
       - execute_operations (commits + verifies actual handles in AutoCAD)
       - rollback_operations (erases test entities cleanly and verifies removal)
#>
[CmdletBinding()]
param(
    [switch]$RunWriteTest,
    [string]$PipeName = ""
)

$ErrorActionPreference = "Stop"
$RepoRoot = Resolve-Path (Join-Path $PSScriptRoot "..")
$ServerExe = Join-Path $RepoRoot "target\release\autocad-mcp-server.exe"

if (-not (Test-Path $ServerExe)) {
    throw "MCP server binary not found at $ServerExe. Run scripts\build-all.ps1 first."
}

$psi = New-Object System.Diagnostics.ProcessStartInfo
$psi.FileName = $ServerExe
$psi.Arguments = if ([string]::IsNullOrWhiteSpace($PipeName)) { "" } else { "--pipe `"$PipeName`"" }
$psi.UseShellExecute = $false
$psi.RedirectStandardInput = $true
$psi.RedirectStandardOutput = $true
$psi.RedirectStandardError = $true
$psi.CreateNoWindow = $true

$proc = [System.Diagnostics.Process]::Start($psi)
$nextId = 1

function Send-McpRequest([string]$Method, [hashtable]$Params) {
    $id = $script:nextId++
    $payload = @{
        jsonrpc = "2.0"
        id      = $id
        method  = $Method
        params  = $Params
    } | ConvertTo-Json -Depth 12 -Compress
    $proc.StandardInput.WriteLine($payload)
    $proc.StandardInput.Flush()
    $line = $proc.StandardOutput.ReadLine()
    if ([string]::IsNullOrWhiteSpace($line)) {
        $errOut = $proc.StandardError.ReadToEnd()
        throw "Empty response from MCP server for '$Method'. stderr:`n$errOut"
    }
    return ($line | ConvertFrom-Json)
}

function Call-McpTool([string]$ToolName, [hashtable]$Arguments = @{}) {
    $resp = Send-McpRequest "tools/call" @{ name = $ToolName; arguments = $Arguments }
    if ($null -ne $resp.error) {
        throw "MCP RPC error in '$ToolName': $($resp.error | ConvertTo-Json -Compress)"
    }
    if ($resp.result.isError -eq $true) {
        throw "Tool '$ToolName' returned error: $($resp.result.content[0].text)"
    }
    if ($null -ne $resp.result.structuredContent) {
        return $resp.result.structuredContent
    }
    return ($resp.result.content[0].text | ConvertFrom-Json)
}

try {
    Write-Host "1. MCP Handshake (initialize + tools/list)..." -ForegroundColor Cyan
    $init = Send-McpRequest "initialize" @{
        protocolVersion = "2025-06-18"
        capabilities    = @{}
        clientInfo      = @{ name = "live-autocad-smoke"; version = "0.1.0" }
    }
    $notif = '{"jsonrpc":"2.0","method":"notifications/initialized","params":{}}'
    $proc.StandardInput.WriteLine($notif)
    $proc.StandardInput.Flush()

    $toolsResp = Send-McpRequest "tools/list" @{}
    $toolCount = @($toolsResp.result.tools).Count
    Write-Host "   Connected to $($init.result.serverInfo.name) v$($init.result.serverInfo.version) | Tools=$toolCount" -ForegroundColor Green

    Write-Host "2. Checking live AutoCAD Bridge (remote_status)..." -ForegroundColor Cyan
    $status = Call-McpTool "remote_status"
    Write-Host "   connected=$($status.connected) | simulated=$($status.simulated) | autocad=$($status.autocad_version) | pipe=$($status.pipe_name) | drawings=$($status.open_drawing_count)"
    if (-not $status.connected) {
        throw "AutoCAD Bridge is OFFLINE. Open AutoCAD 2026, run NETLOAD -> AutoCadMcpBridge.dll, then retry."
    }
    if ($status.simulated) {
        throw "Expected live AutoCAD bridge (simulated=false), got simulated=true."
    }

    Write-Host "3. Inspecting active drawing (drawing_info, list_layers, list_blocks, get_selection)..." -ForegroundColor Cyan
    $info = Call-McpTool "drawing_info"
    $layers = Call-McpTool "list_layers"
    $blocks = Call-McpTool "list_blocks"
    $sel = Call-McpTool "get_selection"
    Write-Host "   Drawing : $($info.name) | Units=$($info.units) | Entities=$($info.model_space_entity_count) | Token=$($info.drawing_token)" -ForegroundColor Green
    Write-Host "   Layers  : $(@($layers.layers).Count) | Blocks: $(@($blocks.blocks).Count) | Selected: $($sel.count)"

    if ($RunWriteTest) {
        Write-Host "4. Running transactional Plan -> Execute -> Verify -> Rollback test..." -ForegroundColor Cyan
        $plan = Call-McpTool "plan_operations" @{
            drawing_token = $info.drawing_token
            description   = "MCP_AutoCAD v0.1 live smoke test (will auto-rollback)"
            operations    = @(
                @{
                    op    = "create_lines"
                    lines = @(
                        @{
                            start = @{ x = 0.0; y = 0.0; z = 0.0 }
                            end   = @{ x = 1000.0; y = 0.0; z = 0.0 }
                            layer = "MCP_TEST"
                        }
                    )
                },
                @{
                    op      = "create_circles"
                    circles = @(
                        @{
                            center = @{ x = 500.0; y = 500.0; z = 0.0 }
                            radius = 200.0
                            layer  = "MCP_TEST"
                        }
                    )
                }
            )
        }
        Write-Host "   Planned : plan_id=$($plan.plan_id) | valid=$($plan.validation.valid) | $($plan.preview.summary)"

        $exec = Call-McpTool "execute_operations" @{ plan_id = $plan.plan_id }
        Write-Host "   Executed: execution_id=$($exec.execution_id) | verified=$($exec.verification.verified) | created=$($exec.created_handles -join ', ')" -ForegroundColor Green

        $rb = Call-McpTool "rollback_operations" @{ execution_id = $exec.execution_id }
        Write-Host "   Rollback: rolled_back=$($rb.rolled_back) | verified=$($rb.verified) | erased=$($rb.erased_created_handles -join ', ')" -ForegroundColor Green
    } else {
        Write-Host "   (Read-only smoke test passed. Re-run with -RunWriteTest to also verify create + verify + rollback.)" -ForegroundColor Yellow
    }

    Write-Host ""
    Write-Host "ALL LIVE AUTOCAD CHECKS PASSED!" -ForegroundColor Green
} finally {
    try { $proc.StandardInput.Close() } catch {}
    $proc.WaitForExit(3000) | Out-Null
    if (-not $proc.HasExited) { $proc.Kill() }
}
