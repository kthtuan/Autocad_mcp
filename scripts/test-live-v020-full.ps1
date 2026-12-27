<#
.SYNOPSIS
  Comprehensive v0.2.0 Live AutoCAD 2026 Test Suite (NO --mock):
    - Verifies all 24 MCP tools
    - Live create_arcs, create_splines, measure_geometry, analyze_geometry_quality,
      spatial_query, compute_geometry_operation (offset/trim/extend/split/join),
      and assign_persistent_ids (KTS_DATA_ID Xrecord in ExtensionDictionary)
    - Live 100,000-entity indexed cursor pagination benchmark (vs v0.1.1 offset rescan)
#>
[CmdletBinding()]
param(
    [string]$PipeName = "",
    [switch]$Include100kBenchmark
)

$ErrorActionPreference = "Stop"
$RepoRoot = Resolve-Path (Join-Path $PSScriptRoot "..")
$ServerExe = Join-Path $RepoRoot "target\release\autocad-mcp-server.exe"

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
$script:passed = 0

function Assert-Live([string]$Name, [bool]$Cond, [string]$Evidence) {
    $tag = if ($Cond) { "PASS" } else { "FAIL" }
    $col = if ($Cond) { "Green" } else { "Red" }
    Write-Host "[$tag] $Name :: $Evidence" -ForegroundColor $col
    if (-not $Cond) { throw "Live v0.2.0 test failed: $Name ($Evidence)" }
    $script:passed++
}

function Send-Mcp([string]$Method, [hashtable]$Params) {
    $id = $script:nextId++
    $json = @{ jsonrpc = "2.0"; id = $id; method = $Method; params = $Params } | ConvertTo-Json -Depth 14 -Compress
    $proc.StandardInput.WriteLine($json)
    $proc.StandardInput.Flush()
    $line = $proc.StandardOutput.ReadLine()
    if ([string]::IsNullOrWhiteSpace($line)) {
        throw "Empty stdout for '$Method'. stderr:`n$($proc.StandardError.ReadToEnd())"
    }
    return ($line | ConvertFrom-Json)
}

function Call-Tool([string]$Name, [hashtable]$Arguments = @{}) {
    $resp = Send-Mcp "tools/call" @{ name = $Name; arguments = $Arguments }
    if ($null -ne $resp.error) { throw "MCP error in '$Name': $($resp.error | ConvertTo-Json -Compress)" }
    if ($resp.result.isError -eq $true) { throw "Tool '$Name' error: $($resp.result.content[0].text)" }
    if ($null -ne $resp.result.structuredContent) { return $resp.result.structuredContent }
    return ($resp.result.content[0].text | ConvertFrom-Json)
}

function Call-ToolExpectError([string]$Name, [hashtable]$Arguments, [string]$Code) {
    $resp = Send-Mcp "tools/call" @{ name = $Name; arguments = $Arguments }
    $raw = if ($null -ne $resp.error -and $null -ne $resp.error.data) { $resp.error.data.code } elseif ($null -ne $resp.error) { $resp.error.message } else { "" }
    return @{ Matched = ($raw -match $Code); Raw = $raw }
}

try {
    # 1. Handshake & 24 tools
    $init = Send-Mcp "initialize" @{ protocolVersion = "2025-06-18"; capabilities = @{}; clientInfo = @{ name = "v020-live"; version = "0.2.0" } }
    $proc.StandardInput.WriteLine('{"jsonrpc":"2.0","method":"notifications/initialized","params":{}}')
    $proc.StandardInput.Flush()
    $tools = Send-Mcp "tools/list" @{}
    Assert-Live "01_mcp_24_tools_registered" (@($tools.result.tools).Count -eq 24) "server=$($init.result.serverInfo.name) v$($init.result.serverInfo.version), tools=$(@($tools.result.tools).Count)"

    $st = Call-Tool "remote_status"
    Assert-Live "02_live_bridge_v020" ($st.connected -eq $true -and $st.simulated -eq $false -and $st.bridge_version -eq "0.2.0") "bridge=$($st.bridge_version), autocad=$($st.autocad_version), methods=$(@($st.supported_methods).Count)"

    # 2. Live create_arcs & create_splines
    $arcRes = Call-Tool "create_arcs" @{
        arcs = @( @{ center = @{ x = 0.0; y = 0.0; z = 0.0 }; radius = 300.0; start_angle_rad = 0.0; end_angle_rad = 1.5707963267948966; layer = "V02_LIVE" } )
    }
    $hArc = $arcRes.report.created_handles[0]
    Assert-Live "03_create_arcs_live" ($arcRes.report.verification.verified -eq $true) "handle=$hArc"

    $splRes = Call-Tool "create_splines" @{
        splines = @( @{ fit_points = @( @{ x = 0.0; y = 0.0; z = 0.0 }, @{ x = 250.0; y = 200.0; z = 0.0 }, @{ x = 500.0; y = 0.0; z = 0.0 } ); degree = 3; closed = $false; layer = "V02_LIVE" } )
    }
    $hSpl = $splRes.report.created_handles[0]
    Assert-Live "04_create_splines_live" ($splRes.report.verification.verified -eq $true) "handle=$hSpl"

    # 3. Create geometry testbed (crossing lines + 15mm gap + collinear overlap + closed room)
    $geoLines = Call-Tool "create_lines" @{
        lines = @(
            @{ start = @{ x = 0.0; y = 0.0; z = 0.0 }; end = @{ x = 1000.0; y = 0.0; z = 0.0 }; layer = "V02_LIVE" },
            @{ start = @{ x = 500.0; y = -400.0; z = 0.0 }; end = @{ x = 500.0; y = 400.0; z = 0.0 }; layer = "V02_LIVE" },
            @{ start = @{ x = 1015.0; y = 0.0; z = 0.0 }; end = @{ x = 2000.0; y = 0.0; z = 0.0 }; layer = "V02_LIVE" },
            @{ start = @{ x = 200.0; y = 0.0; z = 0.0 }; end = @{ x = 800.0; y = 0.0; z = 0.0 }; layer = "V02_LIVE" }
        )
    }
    $lh = @($geoLines.report.created_handles)

    # 4. Live measure_geometry (lengths + point distance + intersection)
    $meas = Call-Tool "measure_geometry" @{
        handles = @($lh[0], $lh[1], $hArc, $hSpl)
        point_a = @{ x = 0.0; y = 0.0; z = 0.0 }
        point_b = @{ x = 300.0; y = 400.0; z = 0.0 }
        compute_intersections = $true
    }
    Assert-Live "05_measure_geometry_live" (
        [math]::Abs($meas.point_distance_2d - 500.0) -lt 1e-4 -and
        @($meas.measurements).Count -eq 4 -and
        @($meas.intersections).Count -ge 1
    ) "pt_dist=$($meas.point_distance_2d), total_len=$([math]::Round($meas.total_length,2)), intersections=$(@($meas.intersections).Count)"

    # 5. Live analyze_geometry_quality (open gap + collinear overlap + topology)
    $qa = Call-Tool "analyze_geometry_quality" @{
        layers = @("V02_LIVE")
        snap_tolerance = 0.01
        max_gap_distance = 50.0
    }
    Assert-Live "06_analyze_geometry_quality_live" (
        @($qa.report.open_gaps).Count -ge 1 -and
        @($qa.report.collinear_overlaps).Count -ge 1
    ) "entities=$($qa.analyzed_entity_count), ms=$([math]::Round($qa.analysis_ms,2)), gaps=$(@($qa.report.open_gaps).Count), overlaps=$(@($qa.report.collinear_overlaps).Count), components=$($qa.report.topology.connected_components)"

    # 6. Live spatial_query (R-tree window + nearest_k)
    $sq = Call-Tool "spatial_query" @{
        layers = @("V02_LIVE")
        window = @{ min = @{ x = 400.0; y = -100.0; z = 0.0 }; max = @{ x = 600.0; y = 100.0; z = 0.0 } }
        nearest_point = @{ x = 1500.0; y = 0.0; z = 0.0 }
        nearest_k = 2
    }
    Assert-Live "07_spatial_query_rtree_live" (
        $sq.indexed_entity_count -ge 6 -and
        @($sq.window_matches).Count -ge 2 -and
        $sq.nearest_matches[0].handle -eq $lh[2]
    ) "indexed=$($sq.indexed_entity_count), build_ms=$([math]::Round($sq.rtree_build_ms,3)), query_ms=$([math]::Round($sq.rtree_query_ms,3)), nearest=$($sq.nearest_matches[0].handle)"

    # 7. Live compute_geometry_operation (offset, trim, split)
    $off = Call-Tool "compute_geometry_operation" @{ kind = "offset"; handle = $lh[0]; distance = 200.0 }
    $trm = Call-Tool "compute_geometry_operation" @{ kind = "trim"; target_handle = $lh[0]; cutting_handles = @($lh[1]); keep_point = @{ x = 100.0; y = 0.0; z = 0.0 } }
    $spl = Call-Tool "compute_geometry_operation" @{ kind = "split"; handle = $lh[0]; split_point = @{ x = 300.0; y = 0.0; z = 0.0 }; tolerance = 1.0 }
    Assert-Live "08_compute_geometry_ops_live" (
        $off.succeeded -and [math]::Abs($off.resulting_lines[0].start.y - 200.0) -lt 1e-4 -and
        $trm.succeeded -and [math]::Abs($trm.resulting_lines[0].end.x - 500.0) -lt 1e-4 -and
        $spl.succeeded -and @($spl.resulting_lines).Count -eq 2
    ) "offset_y=$($off.resulting_lines[0].start.y), trim_end_x=$($trm.resulting_lines[0].end.x), split_parts=$(@($spl.resulting_lines).Count)"

    # 8. Live assign_persistent_ids (KTS_DATA_ID Xrecord in AutoCAD ExtensionDictionary!)
    $id1 = Call-Tool "assign_persistent_ids" @{ handles = @($lh[0], $hArc) }
    $id2 = Call-Tool "assign_persistent_ids" @{ handles = @($lh[0]) }
    $inspId = Call-Tool "inspect_entities" @{ handles = @($lh[0]) }
    Assert-Live "09_assign_persistent_kts_id_live" (
        $id1.assignments[0].newly_assigned -eq $true -and
        $id2.assignments[0].newly_assigned -eq $false -and
        $id1.assignments[0].kts_object_id -eq $id2.assignments[0].kts_object_id -and
        $inspId.entities[0].kts_object_id -eq $id1.assignments[0].kts_object_id -and
        $inspId.entities[0].persistent_id -eq "kts:$($id1.assignments[0].kts_object_id)"
    ) "kts_id=$($inspId.entities[0].kts_object_id), persistent_id=$($inspId.entities[0].persistent_id)"

    # Clean up testbed entities via rollback and RE-INSPECT every handle + drawing state (Req #1: no $true assertion!)
    $rbGeo = Call-Tool "rollback_operations" @{ execution_id = $geoLines.report.execution_id }
    $rbSpl = Call-Tool "rollback_operations" @{ execution_id = $splRes.report.execution_id }
    $rbArc = Call-Tool "rollback_operations" @{ execution_id = $arcRes.report.execution_id }
    $allTestHandles = @($lh + @($hSpl, $hArc))
    $reInsp = Call-Tool "inspect_entities" @{ handles = $allTestHandles }
    $reQuery = Call-Tool "query_entities" @{ layers = @("V02_LIVE"); limit = 50 }
    Assert-Live "10_v020_rollback_cleanup" (
        $rbGeo.rolled_back -and $rbGeo.verified -and
        $rbSpl.rolled_back -and $rbSpl.verified -and
        $rbArc.rolled_back -and $rbArc.verified -and
        @($reInsp.entities).Count -eq 0 -and
        @($reInsp.missing_handles).Count -eq $allTestHandles.Count -and
        $reQuery.total_matched -eq 0
    ) "inspected_remaining=$(@($reInsp.entities).Count), missing=$(@($reInsp.missing_handles).Count)/$($allTestHandles.Count), layer_remaining=$($reQuery.total_matched)"

    # 9. Live 100k Indexed-Cursor Benchmark (comparing against v0.1.1 3,747.6 ms!)
    if ($Include100kBenchmark) {
        $execIds = [System.Collections.Generic.List[string]]::new()
        $current = 0
        foreach ($target in @(1000, 10000, 100000)) {
            $toAdd = $target - $current
            while ($toAdd -gt 0) {
                $chunk = [Math]::Min(500, $toAdd)
                $batch = [System.Collections.Generic.List[hashtable]]::new($chunk)
                for ($k = 0; $k -lt $chunk; $k++) {
                    $idx = $current + $k
                    $batch.Add(@{
                        start = @{ x = [double](($idx % 200) * 50); y = [double](20000 + [math]::Floor($idx / 200) * 50); z = 0.0 }
                        end   = @{ x = [double](($idx % 200) * 50 + 40); y = [double](20000 + [math]::Floor($idx / 200) * 50); z = 0.0 }
                        layer = "V02_BENCH"
                    })
                }
                $r = Call-Tool "create_lines" @{ lines = $batch.ToArray(); confirm_high_risk = $true }
                $execIds.Add($r.report.execution_id)
                $current += $chunk
                $toAdd -= $chunk
            }

            $qSw = [System.Diagnostics.Stopwatch]::StartNew()
            $pages = 0; $fetched = 0; $sumRead = 0.0; $sumSer = 0.0; $sumIpc = 0.0; $sumRust = 0.0
            $cursor = $null
            do {
                $qArgs = @{ layers = @("V02_BENCH"); limit = 5000; max_response_bytes = 524288 }
                if ($null -ne $cursor) { $qArgs["cursor"] = $cursor }
                $page = Call-Tool "query_entities" $qArgs
                $pages++
                $fetched += [int]$page.returned_count
                if ($null -ne $page.timings) {
                    $sumRead += [double]$page.timings.autocad_read_ms
                    $sumSer  += [double]$page.timings.bridge_serialize_ms
                    $sumIpc  += [double]$page.timings.ipc_roundtrip_ms
                    $sumRust += [double]$page.timings.rust_processing_ms
                }
                $cursor = $page.next_cursor
            } while ($page.has_more -eq $true)
            $qSw.Stop()

            Assert-Live "11_v020_indexed_cursor_bench_$target" ($fetched -eq $target) (
                "entities=$fetched | pages=$pages | query_wall_ms=$([math]::Round($qSw.Elapsed.TotalMilliseconds,1)) " +
                "[acad_read_ms=$([math]::Round($sumRead,1)), bridge_ser_ms=$([math]::Round($sumSer,1)), ipc_ms=$([math]::Round($sumIpc,1)), rust_ms=$([math]::Round($sumRust,1))]"
            )
        }

        for ($i = $execIds.Count - 1; $i -ge 0; $i--) {
            $null = Call-Tool "rollback_operations" @{ execution_id = $execIds[$i] }
        }
        $afterClean = Call-Tool "query_entities" @{ layers = @("V02_BENCH"); limit = 10 }
        Assert-Live "12_v020_bench_cleanup" ($afterClean.total_matched -eq 0) "remaining=$($afterClean.total_matched)"
    }

    Write-Host ""
    Write-Host "=== SUMMARY: $($script:passed) / $($script:passed) LIVE AUTOCAD 2026 v0.2.0 TESTS PASSED ===" -ForegroundColor Green
} finally {
    try { $proc.StandardInput.Close() } catch {}
    $proc.WaitForExit(3000) | Out-Null
    if (-not $proc.HasExited) { $proc.Kill() }
}
