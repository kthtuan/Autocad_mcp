<#
.SYNOPSIS
  Comprehensive v0.1.1 Live Integration & Stability Test Suite against REAL AutoCAD 2026.
  NO --mock flag is ever used.

.DESCRIPTION
  Verifies all 17 MCP tools, execution policies, rollback conflicts, transaction atomicity,
  cancellation/timeout late-execution prevention, cursor pagination + frame budget, and
  end-to-end live DWG benchmarks (1k, 10k, optional 100k entities) with per-stage timing breakdown.
#>
[CmdletBinding()]
param(
    [string]$PipeName = "",
    [switch]$Include100kBenchmark
)

$ErrorActionPreference = "Stop"
$RepoRoot = Resolve-Path (Join-Path $PSScriptRoot "..")
$ServerExe = Join-Path $RepoRoot "target\release\autocad-mcp-server.exe"
if (-not (Test-Path $ServerExe)) {
    throw "Missing $ServerExe. Run scripts\build-all.ps1 first."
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
$script:nextId = 1
$script:results = [System.Collections.Generic.List[object]]::new()

function Record-Result([string]$Name, [bool]$Passed, [string]$Evidence) {
    $status = if ($Passed) { "PASS" } else { "FAIL" }
    $color = if ($Passed) { "Green" } else { "Red" }
    Write-Host "[$status] $Name :: $Evidence" -ForegroundColor $color
    $script:results.Add([pscustomobject]@{ Test = $Name; Status = $status; Evidence = $Evidence })
    if (-not $Passed) { throw "Live test failed: $Name ($Evidence)" }
}

function Send-McpRaw([string]$Method, [hashtable]$Params) {
    $id = $script:nextId++
    $payload = @{ jsonrpc = "2.0"; id = $id; method = $Method; params = $Params } | ConvertTo-Json -Depth 14 -Compress
    $proc.StandardInput.WriteLine($payload)
    $proc.StandardInput.Flush()
    $line = $proc.StandardOutput.ReadLine()
    if ([string]::IsNullOrWhiteSpace($line)) {
        throw "Empty MCP stdout for '$Method'. stderr:`n$($proc.StandardError.ReadToEnd())"
    }
    return ($line | ConvertFrom-Json)
}

function Call-Tool([string]$Name, [hashtable]$Arguments = @{}) {
    $resp = Send-McpRaw "tools/call" @{ name = $Name; arguments = $Arguments }
    if ($null -ne $resp.error) {
        throw "MCP RPC error in '$Name': $($resp.error | ConvertTo-Json -Compress)"
    }
    if ($resp.result.isError -eq $true) {
        throw "Tool '$Name' error: $($resp.result.content[0].text)"
    }
    if ($null -ne $resp.result.structuredContent) { return $resp.result.structuredContent }
    return ($resp.result.content[0].text | ConvertFrom-Json)
}

function Call-ToolExpectError([string]$Name, [hashtable]$Arguments, [string]$ExpectedCode) {
    $resp = Send-McpRaw "tools/call" @{ name = $Name; arguments = $Arguments }
    $errCode = $null
    if ($null -ne $resp.error -and $null -ne $resp.error.data) {
        $errCode = $resp.error.data.code
    } elseif ($null -ne $resp.error) {
        $errCode = $resp.error.message
    } elseif ($resp.result.isError -eq $true) {
        $errCode = $resp.result.content[0].text
    }
    return @{ Matched = ($errCode -match $ExpectedCode); Raw = $errCode }
}

# Raw direct Named Pipe frame helper for low-level timeout & atomicity verification
function Send-RawPipeRequest([string]$PipeShortOrFull, [string]$Method, [hashtable]$Params, [int]$TimeoutMs = 15000) {
    $short = $PipeShortOrFull -replace '^\\\\\.\\pipe\\', ''
    $client = New-Object System.IO.Pipes.NamedPipeClientStream(".", $short, [System.IO.Pipes.PipeDirection]::InOut)
    $client.Connect(5000)
    try {
        $reqObj = @{
            protocol_version = 1
            request_id       = [guid]::NewGuid().ToString()
            method           = $Method
            timeout_ms       = $TimeoutMs
            params           = $Params
        }
        $json = $reqObj | ConvertTo-Json -Depth 12 -Compress
        $bytes = [System.Text.Encoding]::UTF8.GetBytes($json)
        $lenBytes = [BitConverter]::GetBytes([uint32]$bytes.Length)
        $client.Write($lenBytes, 0, 4)
        $client.Write($bytes, 0, $bytes.Length)
        $client.Flush()

        $rLenBuf = New-Object byte[] 4
        $read = 0
        while ($read -lt 4) {
            $n = $client.Read($rLenBuf, $read, 4 - $read)
            if ($n -le 0) { throw "EOF reading header" }
            $read += $n
        }
        $rLen = [BitConverter]::ToUInt32($rLenBuf, 0)
        $rBody = New-Object byte[] $rLen
        $read = 0
        while ($read -lt $rLen) {
            $n = $client.Read($rBody, $read, $rLen - $read)
            if ($n -le 0) { throw "EOF reading body" }
            $read += $n
        }
        return ([System.Text.Encoding]::UTF8.GetString($rBody) | ConvertFrom-Json)
    } finally {
        $client.Dispose()
    }
}

try {
    # -------------------------------------------------------------------------
    # 1. MCP Handshake & 17 Tools Registration
    # -------------------------------------------------------------------------
    $init = Send-McpRaw "initialize" @{
        protocolVersion = "2025-06-18"
        capabilities    = @{}
        clientInfo      = @{ name = "v011-live-suite"; version = "0.1.1" }
    }
    $proc.StandardInput.WriteLine('{"jsonrpc":"2.0","method":"notifications/initialized","params":{}}')
    $proc.StandardInput.Flush()
    $toolsList = Send-McpRaw "tools/list" @{}
    $toolNames = @($toolsList.result.tools | ForEach-Object { $_.name })
    Record-Result "01_mcp_handshake_17_tools" ($toolNames.Count -eq 17) "server=$($init.result.serverInfo.name) v$($init.result.serverInfo.version), tools=$($toolNames.Count)"

    # -------------------------------------------------------------------------
    # 2. Read Tools: remote_status, drawing_info, list_open_drawings, list_layers, list_blocks, get_selection
    # -------------------------------------------------------------------------
    $status = Call-Tool "remote_status"
    Record-Result "02_remote_status_live" ($status.connected -eq $true -and $status.simulated -eq $false) "bridge=$($status.bridge_version), autocad=$($status.autocad_version), pipe=$($status.pipe_name), mode=$($status.permission_mode), open_drawings=$($status.open_drawing_count)"
    $livePipe = $status.pipe_name

    $info = Call-Tool "drawing_info"
    Record-Result "03_drawing_info" (-not [string]::IsNullOrEmpty($info.drawing_token)) "name=$($info.name), units=$($info.units), entities=$($info.model_space_entity_count), undo_recording=$($info.undo_recording_enabled), fp_guid=$($info.fingerprint_guid), token=$($info.drawing_token)"

    $openDwgs = Call-Tool "list_open_drawings"
    Record-Result "04_list_open_drawings" (@($openDwgs.drawings).Count -ge 1) "count=$(@($openDwgs.drawings).Count)"

    $layers = Call-Tool "list_layers"
    Record-Result "05_list_layers" (@($layers.layers).Count -ge 1) "count=$(@($layers.layers).Count)"

    $blocks = Call-Tool "list_blocks"
    Record-Result "06_list_blocks" ($null -ne $blocks.blocks) "count=$(@($blocks.blocks).Count)"

    $sel = Call-Tool "get_selection"
    Record-Result "07_get_selection" ($null -ne $sel.entities) "selected_count=$($sel.count)"

    # -------------------------------------------------------------------------
    # 3. Direct Typed Mutation Tools (create_lines, create_polylines, create_circles, inspect_entities, query_entities, modify_entities, delete_entities)
    # -------------------------------------------------------------------------
    $resLines = Call-Tool "create_lines" @{
        drawing_token = $info.drawing_token
        lines = @(
            @{ start = @{ x = 0.0; y = 0.0; z = 0.0 }; end = @{ x = 4000.0; y = 0.0; z = 0.0 }; layer = "MCP_V011_TEST"; color_index = 1 }
        )
    }
    $hLine = $resLines.report.created_handles[0]
    Record-Result "08_create_lines" ($resLines.report.verification.verified -eq $true) "handle=$hLine, exec_ms=$([math]::Round($resLines.report.timings.autocad_execute_ms,2)), ipc_ms=$([math]::Round($resLines.report.timings.ipc_roundtrip_ms,2))"

    $resPl = Call-Tool "create_polylines" @{
        drawing_token = $resLines.report.drawing_token_after
        polylines = @(
            @{
                vertices = @(
                    @{ x = 0.0; y = 0.0; bulge = 0.0 },
                    @{ x = 4000.0; y = 0.0; bulge = 0.0 },
                    @{ x = 4000.0; y = 3000.0; bulge = 0.0 },
                    @{ x = 0.0; y = 3000.0; bulge = 0.0 }
                )
                closed = $true
                elevation = 0.0
                layer = "MCP_V011_TEST"
            }
        )
    }
    $hPoly = $resPl.report.created_handles[0]
    Record-Result "09_create_polylines" ($resPl.report.verification.verified -eq $true) "handle=$hPoly"

    $resCirc = Call-Tool "create_circles" @{
        drawing_token = $resPl.report.drawing_token_after
        circles = @(
            @{ center = @{ x = 2000.0; y = 1500.0; z = 0.0 }; radius = 400.0; layer = "MCP_V011_TEST"; color_index = 3 }
        )
    }
    $hCirc = $resCirc.report.created_handles[0]
    Record-Result "10_create_circles" ($resCirc.report.verification.verified -eq $true) "handle=$hCirc"

    $insp = Call-Tool "inspect_entities" @{ handles = @($hLine, $hPoly, $hCirc) }
    Record-Result "11_inspect_entities" (@($insp.entities).Count -eq 3 -and @($insp.missing_handles).Count -eq 0) "inspected=3, persistent_id=$($insp.entities[0].persistent_id)"

    $q = Call-Tool "query_entities" @{ layers = @("MCP_V011_TEST"); limit = 2 }
    Record-Result "12_query_entities_pagination" ($q.total_matched -ge 3 -and $q.returned_count -eq 2 -and $q.has_more -eq $true -and -not [string]::IsNullOrEmpty($q.next_cursor)) "total=$($q.total_matched), page1=$($q.returned_count), next_cursor=$($q.next_cursor)"

    $q2 = Call-Tool "query_entities" @{ layers = @("MCP_V011_TEST"); limit = 2; cursor = $q.next_cursor }
    Record-Result "12b_query_entities_cursor_page2" ($q2.returned_count -ge 1) "page2=$($q2.returned_count), has_more=$($q2.has_more)"

    # Modify circle & test rollback conflict!
    $mod = Call-Tool "modify_entities" @{
        drawing_token = $resCirc.report.drawing_token_after
        modifications = @(
            @{ handle = $hCirc; translate = @{ x = 250.0; y = 0.0; z = 0.0 }; radius = 550.0; color_index = 5 }
        )
    }
    Record-Result "13_modify_entities" ($mod.report.verification.verified -eq $true) "modified=$hCirc, exec_id=$($mod.report.execution_id)"

    # -------------------------------------------------------------------------
    # 4. Rollback Conflict Test (Req #6)
    # Trying to rollback $resCirc (creation of $hCirc) AFTER $mod modified $hCirc MUST return ROLLBACK_CONFLICT!
    # -------------------------------------------------------------------------
    $conflictCheck = Call-ToolExpectError "rollback_operations" @{ execution_id = $resCirc.report.execution_id; force = $false } "ROLLBACK_CONFLICT"
    Record-Result "14_rollback_conflict_blocked" $conflictCheck.Matched "error=$($conflictCheck.Raw)"

    # Clean rollback in proper LIFO order ($mod first, then $resCirc, $resPl, $resLines)
    $rbMod = Call-Tool "rollback_operations" @{ execution_id = $mod.report.execution_id }
    Record-Result "15_rollback_operations_clean" ($rbMod.rolled_back -eq $true -and $rbMod.verified -eq $true) "restored_modified=$($rbMod.restored_modified_handles -join ',')"

    # Verify circle radius actually restored to 400.0
    $inspAfterRb = Call-Tool "inspect_entities" @{ handles = @($hCirc) }
    $restoredRad = [double]$inspAfterRb.entities[0].geometry.radius
    Record-Result "15b_rollback_geometry_verified" ([math]::Abs($restoredRad - 400.0) -lt 1e-6) "restored_radius=$restoredRad"

    # Now rollback $resCirc with force=false succeeds because $hCirc is back to post-creation state!
    $rbCirc = Call-Tool "rollback_operations" @{ execution_id = $resCirc.report.execution_id }
    Record-Result "15c_rollback_after_conflict_resolved" ($rbCirc.rolled_back -eq $true -and $rbCirc.verified -eq $true) "erased=$($rbCirc.erased_created_handles -join ',')"

    # Delete $hLine & $hPoly via delete_entities, then rollback deletion and verify un-erase!
    $delRes = Call-Tool "delete_entities" @{ handles = @($hLine, $hPoly) }
    Record-Result "16_delete_entities" ($delRes.report.verification.verified -eq $true -and @($delRes.report.deleted_handles).Count -eq 2) "deleted=$($delRes.report.deleted_handles -join ',')"

    $rbDel = Call-Tool "rollback_operations" @{ execution_id = $delRes.report.execution_id }
    Record-Result "16b_rollback_unerase_verified" ($rbDel.rolled_back -eq $true -and $rbDel.verified -eq $true) "restored_deleted=$($rbDel.restored_deleted_handles -join ',')"

    # Clean up remaining 2 entities permanently via plan_operations + validate_operations + execute_operations
    $infoNow = Call-Tool "drawing_info"
    $planDel = Call-Tool "plan_operations" @{
        drawing_token = $infoNow.drawing_token
        description = "Clean up test line and polyline"
        operations = @( @{ op = "delete_entities"; handles = @($hLine, $hPoly) } )
    }
    $valPlan = Call-Tool "validate_operations" @{ plan_id = $planDel.plan_id; check_live_drawing = $true }
    $execDel = Call-Tool "execute_operations" @{ plan_id = $planDel.plan_id }
    Record-Result "17_plan_validate_execute_pipeline" ($valPlan.valid -eq $true -and $execDel.verification.verified -eq $true) "stages=$($execDel.completed_stages.Count), deleted=2"

    # -------------------------------------------------------------------------
    # 5. High-Risk Execution Policy Test (Req #7): Delete > 5 entities blocked unless confirm_high_risk=true
    # -------------------------------------------------------------------------
    $sevenLines = @()
    for ($i = 0; $i -lt 7; $i++) {
        $sevenLines += @{ start = @{ x = [double]($i * 100); y = 5000.0; z = 0.0 }; end = @{ x = [double]($i * 100 + 60); y = 5000.0; z = 0.0 }; layer = "MCP_V011_TEST" }
    }
    $c7 = Call-Tool "create_lines" @{ lines = $sevenLines }
    $h7 = @($c7.report.created_handles)
    $p7 = Call-Tool "plan_operations" @{
        description = "High-risk bulk delete 7 lines"
        operations = @( @{ op = "delete_entities"; handles = $h7 } )
    }
    $blockedHr = Call-ToolExpectError "execute_operations" @{ plan_id = $p7.plan_id; confirm_high_risk = $false } "HIGH_RISK_CONFIRMATION_REQUIRED"
    $confirmedHr = Call-Tool "execute_operations" @{ plan_id = $p7.plan_id; confirm_high_risk = $true }
    Record-Result "18_high_risk_policy_live" ($p7.risk.level -eq "high" -and $blockedHr.Matched -and $confirmedHr.verification.verified -eq $true) "risk=$($p7.risk.level), blocked_without_confirm=True, executed_with_confirm=True"

    # -------------------------------------------------------------------------
    # 6. Transaction Atomicity Test (Req #8): 2-op raw batch where op #1 creates a valid Line, op #2 deletes bogus handle -> 0 entities committed!
    # -------------------------------------------------------------------------
    $infoPreAtom = Call-Tool "drawing_info"
    $countBeforeAtom = [int]$infoPreAtom.model_space_entity_count
    $atomResp = Send-RawPipeRequest $livePipe "execute_batch" @{
        execution_id  = [guid]::NewGuid().ToString()
        drawing_token = $infoPreAtom.drawing_token
        operations    = @(
            @{ op = "create_lines"; lines = @( @{ start = @{ x = 0.0; y = 9000.0; z = 0.0 }; end = @{ x = 500.0; y = 9000.0; z = 0.0 }; layer = "MCP_V011_TEST" } ) },
            @{ op = "delete_entities"; handles = @("DEADBEEF") }
        )
    }
    $infoPostAtom = Call-Tool "drawing_info"
    $countAfterAtom = [int]$infoPostAtom.model_space_entity_count
    Record-Result "19_transaction_atomicity_live" ($atomResp.ok -eq $false -and $atomResp.error.code -eq "HANDLE_NOT_FOUND" -and $countBeforeAtom -eq $countAfterAtom) "error=$($atomResp.error.code), count_before=$countBeforeAtom, count_after=$countAfterAtom"

    # -------------------------------------------------------------------------
    # 7. Cancellation / Timeout Late-Execution Guard Test (Req #4):
    # Send 3,000-line batch with timeout_ms=2 -> must expire mid-transaction BEFORE tr.Commit()
    # and leave entity count unchanged even after 1s wait!
    # -------------------------------------------------------------------------
    $infoPreTo = Call-Tool "drawing_info"
    $countBeforeTo = [int]$infoPreTo.model_space_entity_count
    $manyLines = [System.Collections.Generic.List[hashtable]]::new(3000)
    for ($i = 0; $i -lt 3000; $i++) {
        $manyLines.Add(@{ start = @{ x = [double]($i * 10); y = 12000.0; z = 0.0 }; end = @{ x = [double]($i * 10 + 5); y = 12000.0; z = 0.0 }; layer = "MCP_V011_TEST" })
    }
    $toResp = Send-RawPipeRequest $livePipe "execute_batch" @{
        execution_id  = [guid]::NewGuid().ToString()
        drawing_token = $infoPreTo.drawing_token
        operations    = @( @{ op = "create_lines"; lines = $manyLines.ToArray() } )
    } -TimeoutMs 2
    Start-Sleep -Milliseconds 1000
    $infoPostTo = Call-Tool "drawing_info"
    $countAfterTo = [int]$infoPostTo.model_space_entity_count
    $toTriggered = ($toResp.ok -eq $false -and ($toResp.error.code -eq "TIMEOUT" -or $toResp.error.code -eq "CANCELLED"))
    Record-Result "20_timeout_no_late_commit_live" ($toTriggered -and $countBeforeTo -eq $countAfterTo) "error=$($toResp.error.code), count_before=$countBeforeTo, count_after_1s=$countAfterTo"

    # -------------------------------------------------------------------------
    # 8. Live End-to-End DWG Benchmark (Req #9 & #10): 1,000 -> 10,000 (-> optional 100,000) real AutoCAD entities
    # -------------------------------------------------------------------------
    $targets = if ($Include100kBenchmark) { @(1000, 10000, 100000) } else { @(1000, 10000) }
    $createdBenchExecIds = [System.Collections.Generic.List[string]]::new()
    $currentCreated = 0

    foreach ($target in $targets) {
        $toAdd = $target - $currentCreated
        $createSw = [System.Diagnostics.Stopwatch]::StartNew()
        $totalExecMs = 0.0
        while ($toAdd -gt 0) {
            $chunk = [Math]::Min(500, $toAdd)
            $batchLines = [System.Collections.Generic.List[hashtable]]::new($chunk)
            for ($k = 0; $k -lt $chunk; $k++) {
                $idx = $currentCreated + $k
                $row = [math]::Floor($idx / 200)
                $col = $idx % 200
                $batchLines.Add(@{
                    start = @{ x = [double]($col * 50); y = [double](20000 + $row * 50); z = 0.0 }
                    end   = @{ x = [double]($col * 50 + 40); y = [double](20000 + $row * 50); z = 0.0 }
                    layer = "MCP_BENCH"
                })
            }
            $r = Call-Tool "create_lines" @{ lines = $batchLines.ToArray(); confirm_high_risk = $true }
            $createdBenchExecIds.Add($r.report.execution_id)
            $totalExecMs += [double]$r.report.timings.autocad_execute_ms
            $currentCreated += $chunk
            $toAdd -= $chunk
        }
        $createSw.Stop()

        # Paginated query across ALL entities on MCP_BENCH with 512 KiB soft frame budget (tests Req #10 too!)
        $qSw = [System.Diagnostics.Stopwatch]::StartNew()
        $pages = 0
        $fetched = 0
        $sumAcadRead = 0.0
        $sumBridgeSer = 0.0
        $sumIpc = 0.0
        $sumRust = 0.0
        $truncCount = 0
        $cursor = $null
        do {
            $qArgs = @{ layers = @("MCP_BENCH"); limit = 5000; max_response_bytes = 524288 }
            if ($null -ne $cursor) { $qArgs["cursor"] = $cursor }
            $page = Call-Tool "query_entities" $qArgs
            $pages++
            $fetched += [int]$page.returned_count
            if ($page.truncated_for_frame_budget) { $truncCount++ }
            if ($null -ne $page.timings) {
                $sumAcadRead += [double]$page.timings.autocad_read_ms
                $sumBridgeSer += [double]$page.timings.bridge_serialize_ms
                $sumIpc += [double]$page.timings.ipc_roundtrip_ms
                $sumRust += [double]$page.timings.rust_processing_ms
            }
            $cursor = $page.next_cursor
        } while ($page.has_more -eq $true)
        $qSw.Stop()

        Record-Result "21_live_benchmark_$target" ($fetched -eq $target) (
            "entities=$fetched | pages=$pages (budget_trunc=$truncCount) | " +
            "create_wall_ms=$([math]::Round($createSw.Elapsed.TotalMilliseconds,1)) (acad_exec_ms=$([math]::Round($totalExecMs,1))) | " +
            "query_wall_ms=$([math]::Round($qSw.Elapsed.TotalMilliseconds,1)) " +
            "[acad_read_ms=$([math]::Round($sumAcadRead,1)), bridge_ser_ms=$([math]::Round($sumBridgeSer,1)), ipc_ms=$([math]::Round($sumIpc,1)), rust_ms=$([math]::Round($sumRust,1))]"
        )
    }

    # Rollback all benchmark batches in reverse order to leave drawing clean!
    for ($i = $createdBenchExecIds.Count - 1; $i -ge 0; $i--) {
        $null = Call-Tool "rollback_operations" @{ execution_id = $createdBenchExecIds[$i] }
    }
    $afterClean = Call-Tool "query_entities" @{ layers = @("MCP_BENCH"); limit = 10 }
    Record-Result "22_benchmark_cleanup_rollback" ($afterClean.total_matched -eq 0) "remaining_bench_entities=$($afterClean.total_matched)"

    Write-Host ""
    Write-Host "=== SUMMARY: $($script:results.Count) / $($script:results.Count) LIVE AUTOCAD 2026 TESTS PASSED ===" -ForegroundColor Green
} finally {
    try { $proc.StandardInput.Close() } catch {}
    $proc.WaitForExit(3000) | Out-Null
    if (-not $proc.HasExited) { $proc.Kill() }
}
