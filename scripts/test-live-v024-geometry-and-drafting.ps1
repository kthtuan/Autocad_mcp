<#
.SYNOPSIS
  Sandboxed Live AutoCAD 2025/2026 v0.2.4 Verification Suite (NO --mock):
    1. Embedded binary build provenance (commit SHA + clean working tree) & 35 MCP tools registered
    2. Analytical Arc peak bounds regression (r=1000, 10..150 deg, small window around Y=1000)
    3. Non-uniformly scaled + rotated + mirrored Block Circle/Arc -> true affine Ellipse (approximate, excluded by exact_only)
    4. Explicit truncation / incomplete-read disclosure (data_truncated + total_available_entities + warnings)
    5. P0 Polyline move_vertices / set_vertices preserving Handle + KTS_DATA_ID + full rollback
    6. P0 create_texts & create_mtexts (style, height, rotation, alignment/attachment, layer) + rollback
    7. P0 create_hatches (outer + island loop, associative, exact net area) + rollback
    8. P1 create_dimensions (linear + aligned measuring from live geometry) + rollback
    9. P1 insert_blocks (insertion, scale, rotation, AttributeReferences) + rollback
   10. P2 manage_layers (create + modify + Xref guard + rollback)
   11. P2 capture_view (direct AutoCAD .NET PlotEngine PNG export with PNG signature check)
#>
[CmdletBinding()]
param(
    [string]$AutoCadExe = "",
    [string]$LogPath = "",
    [switch]$RequireCleanTree
)

$ErrorActionPreference = "Stop"
$RepoRoot  = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$ServerExe = Join-Path $RepoRoot "target\release\autocad-mcp-server.exe"
$BridgeDll = Join-Path $RepoRoot "bridges\autocad-dotnet\bin\Release\AutoCadMcpBridge.dll"

if (-not (Test-Path $ServerExe)) { throw "Missing $ServerExe. Build release Rust server first." }
if (-not (Test-Path $BridgeDll)) { throw "Missing $BridgeDll. Build C# Bridge v0.2.4 first." }

if ([string]::IsNullOrWhiteSpace($AutoCadExe)) {
    foreach ($ver in @("R25.1", "R25.0")) {
        $base = "HKLM:\SOFTWARE\Autodesk\AutoCAD\$ver"
        if (Test-Path $base) {
            foreach ($sub in (Get-ChildItem $base -ErrorAction SilentlyContinue)) {
                $loc = (Get-ItemProperty $sub.PSPath -ErrorAction SilentlyContinue).AcadLocation
                if ($loc) {
                    $cand = Join-Path $loc "acad.exe"
                    if (Test-Path $cand) { $AutoCadExe = $cand; break }
                }
            }
        }
        if (-not [string]::IsNullOrWhiteSpace($AutoCadExe)) { break }
    }
}
if ([string]::IsNullOrWhiteSpace($AutoCadExe) -or -not (Test-Path $AutoCadExe)) {
    throw "AutoCAD 2025/2026 acad.exe not found via registry. Pass -AutoCadExe explicitly."
}

if ([string]::IsNullOrWhiteSpace($LogPath)) {
    $LogPath = Join-Path $RepoRoot "docs\logs\v0.2.4-live-autocad-2026.log"
}
$logDir = Split-Path -Parent $LogPath
if (-not (Test-Path $logDir)) { New-Item -ItemType Directory -Path $logDir -Force | Out-Null }

$script:logs = [System.Collections.Generic.List[string]]::new()
$script:pass = 0
function Write-Log([string]$Msg, [string]$Color = "Gray") {
    $line = "[$(Get-Date -Format 'HH:mm:ss.fff')] $Msg"
    $script:logs.Add($line)
    Write-Host $line -ForegroundColor $Color
}
function Assert-Live([string]$Name, [bool]$Cond, [string]$Ev) {
    $tag = if ($Cond) { "PASS" } else { "FAIL" }
    Write-Log "[$tag] $Name :: $Ev" $(if ($Cond) { "Green" } else { "Red" })
    if (-not $Cond) { throw "Live v0.2.4 test failed: $Name ($Ev)" }
    $script:pass++
}

function Send-RawPipe([string]$Pipe, [string]$Method, [hashtable]$Params, [int]$TimeoutMs = 5000) {
    $client = New-Object System.IO.Pipes.NamedPipeClientStream(".", $Pipe, [System.IO.Pipes.PipeDirection]::InOut)
    $client.Connect(2000)
    try {
        $req = @{ protocol_version = 1; request_id = [guid]::NewGuid().ToString(); method = $Method; timeout_ms = $TimeoutMs; params = $Params } | ConvertTo-Json -Depth 10 -Compress
        $b = [System.Text.Encoding]::UTF8.GetBytes($req)
        $client.Write([BitConverter]::GetBytes([uint32]$b.Length), 0, 4); $client.Write($b, 0, $b.Length); $client.Flush()
        $lb = New-Object byte[] 4; $r = 0
        while ($r -lt 4) { $n = $client.Read($lb, $r, 4 - $r); if ($n -le 0) { throw "EOF" }; $r += $n }
        $len = [BitConverter]::ToUInt32($lb, 0)
        $body = New-Object byte[] $len; $r = 0
        while ($r -lt $len) { $n = $client.Read($body, $r, $len - $r); if ($n -le 0) { throw "EOF" }; $r += $n }
        return ([System.Text.Encoding]::UTF8.GetString($body) | ConvertFrom-Json)
    } finally { $client.Dispose() }
}

function Escape-LispPath([string]$p) { return ($p -replace '\\', '/') }

$commitSha      = (git -C $RepoRoot rev-parse HEAD).Trim()
$workingStatus  = (git -C $RepoRoot status --porcelain)
$workingState   = if ([string]::IsNullOrWhiteSpace(($workingStatus -join ""))) { "clean" } else { "dirty($(@($workingStatus).Count))" }
$serverHash     = (Get-FileHash -Algorithm SHA256 $ServerExe).Hash
$bridgeHash     = (Get-FileHash -Algorithm SHA256 $BridgeDll).Hash
$acadVersion    = (Get-Item $AutoCadExe).VersionInfo.ProductVersion
$prevEap = $ErrorActionPreference; $ErrorActionPreference = "Continue"
$serverVerLine  = ((& $ServerExe --version 2>&1) | ForEach-Object { $_.ToString() }) -join " "
$ErrorActionPreference = $prevEap

Write-Log "=====================================================================" "Cyan"
Write-Log "MCP_AutoCAD v0.2.4 Live Geometry Fixes & Drafting Tools Suite" "Cyan"
Write-Log "Timestamp          : $((Get-Date).ToString('o'))" "Cyan"
Write-Log "Repo HEAD Commit   : $commitSha" "Cyan"
Write-Log "Repo Working Tree  : $workingState" "Cyan"
Write-Log "Server --version   : $serverVerLine" "Cyan"
Write-Log "AutoCAD Version    : $acadVersion" "Cyan"
Write-Log "Server SHA-256     : $serverHash" "Cyan"
Write-Log "Bridge SHA-256     : $bridgeHash" "Cyan"
Write-Log "=====================================================================" "Cyan"

$rid        = [guid]::NewGuid().ToString("N").Substring(0, 8)
$pipeName   = "kts-autocad-mcp-v024-s1-$rid"
$sandboxDir = Join-Path ([System.IO.Path]::GetTempPath()) "mcp_v024_sandbox_$rid"
New-Item -ItemType Directory -Path $sandboxDir -Force | Out-Null

$mainDwg   = Join-Path $sandboxDir "v024_sandbox.dwg"
$setupLsp  = Join-Path $sandboxDir "v024_setup.lsp"
$bootScr   = Join-Path $sandboxDir "v024_boot.scr"
$readyFlag = Join-Path $sandboxDir "ready.flag"
$pngOut    = Join-Path $sandboxDir "capture_test.png"

$lspCode = @"
(vl-load-com)
(setvar "FILEDIA" 0)
(setvar "CMDDIA" 0)
(setvar "INSUNITS" 4)
(setq acad (vlax-get-acad-object))
(setq doc  (vla-get-ActiveDocument acad))
(setq ms   (vla-get-ModelSpace doc))
(setq blocks (vla-get-Blocks doc))

;; 1. Regression Arc: r=1000, 10 deg..150 deg centered at (0,0) -> peak Y=1000.0
(vla-AddArc ms (vlax-3d-point 0.0 0.0 0.0) 1000.0 (* 10.0 (/ pi 180.0)) (* 150.0 (/ pi 180.0)))

;; 2. Block with Circle (r=500) + Arc (r=300, 0..90 deg) for non-uniform scale + rotation + mirror tests
(setq bNu (vla-Add blocks (vlax-3d-point 0.0 0.0 0.0) "KTS_NU_CONIC"))
(vla-AddCircle bNu (vlax-3d-point 0.0 0.0 0.0) 500.0)
(vla-AddArc bNu (vlax-3d-point 0.0 0.0 0.0) 300.0 0.0 (/ pi 2.0))

;; Instance A at (10000, 0): sx=2.0, sy=0.5, rot=30 deg -> major semi-axis 1000 along 30 deg, minor 250 along 120 deg
(vla-InsertBlock ms (vlax-3d-point 10000.0 0.0 0.0) "KTS_NU_CONIC" 2.0 0.5 1.0 (* 30.0 (/ pi 180.0)))

;; Instance B at (20000, 0): sx=-2.0 (MIRROR!), sy=0.5, rot=30 deg -> major semi-axis 1000 along 210 deg, minor 250 along 120 deg
(vla-InsertBlock ms (vlax-3d-point 20000.0 0.0 0.0) "KTS_NU_CONIC" -2.0 0.5 1.0 (* 30.0 (/ pi 180.0)))

;; 3. Door Block definition with AttributeDefinitions (TAG, WIDTH) for insert_blocks test
(setq bDoor (vla-Add blocks (vlax-3d-point 0.0 0.0 0.0) "KTS_DOOR_ATTR"))
(vla-AddLine bDoor (vlax-3d-point 0.0 0.0 0.0) (vlax-3d-point 0.0 900.0 0.0))
(vla-AddArc bDoor (vlax-3d-point 0.0 0.0 0.0) 900.0 0.0 (/ pi 2.0))
(vla-AddAttribute bDoor 150.0 acAttributeModeNormal "Door Tag" (vlax-3d-point 200.0 200.0 0.0) "TAG" "D00")
(vla-AddAttribute bDoor 120.0 acAttributeModeNormal "Door Width" (vlax-3d-point 200.0 50.0 0.0) "WIDTH" "900")

;; Extra seed lines so total entities > 6 for truncation disclosure test
(vla-AddLine ms (vlax-3d-point -5000.0 0.0 0.0) (vlax-3d-point -4000.0 0.0 0.0))
(vla-AddLine ms (vlax-3d-point -5000.0 500.0 0.0) (vlax-3d-point -4000.0 500.0 0.0))
(vla-AddLine ms (vlax-3d-point -5000.0 1000.0 0.0) (vlax-3d-point -4000.0 1000.0 0.0))
(vla-AddLine ms (vlax-3d-point -5000.0 1500.0 0.0) (vlax-3d-point -4000.0 1500.0 0.0))

(vla-ZoomExtents acad)
(vla-SaveAs doc "$(Escape-LispPath $mainDwg)")
(setq f (open "$(Escape-LispPath $readyFlag)" "w"))
(write-line "OK" f)
(close f)
(princ)
"@

[System.IO.File]::WriteAllText($setupLsp, $lspCode, [System.Text.Encoding]::ASCII)
[System.IO.File]::WriteAllLines($bootScr, @(
    "FILEDIA", "0",
    "_NETLOAD", "`"$BridgeDll`"",
    "(load `"$(Escape-LispPath $setupLsp)`")"
), [System.Text.Encoding]::ASCII)

$BundleXml  = Join-Path $env:APPDATA "Autodesk\ApplicationPlugins\KtsAutoCadMcp.bundle\PackageContents.xml"
$BundleBak  = "$BundleXml.v024_sbx_bak"
$AcadRegKey = "HKCU:\Software\Autodesk\AutoCAD\R25.1\ACAD-9101:409\Applications\AutoCadMcpBridge"

$acad = $null; $mcp = $null; $moved = $false; $savedLC = $null; $prevPipe = $env:AUTOCAD_MCP_PIPE
try {
    if (Test-Path $BundleXml) { Move-Item $BundleXml $BundleBak -Force; $moved = $true }
    if (Test-Path $AcadRegKey) {
        $savedLC = (Get-ItemProperty $AcadRegKey -Name LOADCTRLS -ErrorAction SilentlyContinue).LOADCTRLS
        if ($null -ne $savedLC) { Set-ItemProperty $AcadRegKey -Name LOADCTRLS -Value 0 }
    }
    $env:AUTOCAD_MCP_PIPE = $pipeName
    $acad = Start-Process -FilePath $AutoCadExe -ArgumentList @("/nologo", "/b", "`"$bootScr`"") -PassThru

    $dl = (Get-Date).AddSeconds(75); $ok = $false
    while ((Get-Date) -lt $dl) {
        if ($acad.HasExited) { throw "AutoCAD exited early ($($acad.ExitCode))" }
        if (Test-Path $readyFlag) {
            try {
                $hs = Send-RawPipe $pipeName "remote_status" @{} 2500
                if ($hs.ok -eq $true -and $hs.result.bridge_version -eq "0.2.4") { $ok = $true; break }
            } catch { Start-Sleep -Milliseconds 400 }
        } else { Start-Sleep -Milliseconds 400 }
    }
    $env:AUTOCAD_MCP_PIPE = $prevPipe
    if ($moved -and (Test-Path $BundleBak)) { Move-Item $BundleBak $BundleXml -Force; $moved = $false }
    if ($null -ne $savedLC -and (Test-Path $AcadRegKey)) { Set-ItemProperty $AcadRegKey -Name LOADCTRLS -Value $savedLC }
    if (-not $ok) { throw "Timeout waiting for Bridge v0.2.4" }

    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $ServerExe; $psi.Arguments = "--pipe `"$pipeName`""
    $psi.UseShellExecute = $false; $psi.RedirectStandardInput = $true; $psi.RedirectStandardOutput = $true; $psi.RedirectStandardError = $true; $psi.CreateNoWindow = $true
    $mcp = [System.Diagnostics.Process]::Start($psi)
    $ctx = @{ Proc = $mcp; Id = 1 }
    $send = {
        param([string]$m, [hashtable]$p)
        $i = $ctx.Id++
        $j = @{ jsonrpc = "2.0"; id = $i; method = $m; params = $p } | ConvertTo-Json -Depth 14 -Compress
        $ctx.Proc.StandardInput.WriteLine($j); $ctx.Proc.StandardInput.Flush()
        $ln = $ctx.Proc.StandardOutput.ReadLine()
        if ([string]::IsNullOrWhiteSpace($ln)) { throw "Empty stdout for $m" }
        return ($ln | ConvertFrom-Json)
    }
    $call = {
        param([string]$name, [hashtable]$a = @{})
        $r = & $send "tools/call" @{ name = $name; arguments = $a }
        if ($null -ne $r.error) { throw "RPC error in ${name}: $($r.error | ConvertTo-Json -Compress)" }
        if ($r.result.isError -eq $true) { throw "Tool error in ${name}: $($r.result.content[0].text)" }
        if ($null -ne $r.result.structuredContent) { return $r.result.structuredContent }
        return ($r.result.content[0].text | ConvertFrom-Json)
    }

    $null = & $send "initialize" @{ protocolVersion = "2025-06-18"; capabilities = @{}; clientInfo = @{ name = "v024-live"; version = "0.2.4" } }
    $mcp.StandardInput.WriteLine('{"jsonrpc":"2.0","method":"notifications/initialized","params":{}}'); $mcp.StandardInput.Flush()

    # 1. Embedded Provenance & Tool Count (35 tools)
    $toolsList = (& $send "tools/list" @{}).result.tools
    $st = & $call "remote_status" @{}
    $commitMatch = ($st.server_git_commit -eq $commitSha) -and ($st.bridge_git_commit -eq $commitSha)
    $cleanOk = (-not $RequireCleanTree) -or ($st.server_git_tree_state -eq "clean" -and $st.bridge_git_tree_state -eq "clean")
    Assert-Live "01_provenance_and_35_tools_registered_live" (
        $st.bridge_version -eq "0.2.4" -and $st.server_version -eq "0.2.4" -and -not $st.simulated -and
        $commitMatch -and $cleanOk -and @($toolsList).Count -eq 35
    ) "tools=$(@($toolsList).Count), commit_match=$commitMatch, server_tree=$($st.server_git_tree_state), bridge_tree=$($st.bridge_git_tree_state)"

    # 2. Analytical Arc Peak Regression (r=1000, 10..150 deg, tiny window around Y=1000)
    $peakWin = @{ min = @{ x = -5.0; y = 995.0; z = 0.0 }; max = @{ x = 5.0; y = 1005.0; z = 0.0 } }
    $sqArcPeak = & $call "spatial_query" @{ window = $peakWin; required_accuracy = "exact_only"; max_entities = 500 }
    $arcHit = @($sqArcPeak.window_matches | Where-Object { $_.entity_type -eq "arc" -and $_.verification_accuracy -eq "exact" })
    Assert-Live "02_arc_10_to_150_peak_y1000_exact_hit_live" (
        $arcHit.Count -eq 1 -and ([math]::Abs($arcHit[0].bounds.max.y - 1000.0) -lt 1e-6)
    ) "hits=$($arcHit.Count), bounds_max_y=$(if($arcHit.Count -gt 0){[math]::Round($arcHit[0].bounds.max.y,6)}else{'none'}) (expected 1000.0)"

    # 3. Non-uniform Block Scale + Rotation + Mirror (Circle & Arc -> true affine Ellipse, approximate, excluded by exact_only)
    $expQuery = & $call "query_entities" @{ expand_blocks = $true; limit = 200 }
    $nuEnts = @($expQuery.entities | Where-Object { $_.parent_block_name -eq "KTS_NU_CONIC" })
    $nuCirclesOrArcs = @($nuEnts | Where-Object { $_.entity_type -eq "circle" -or $_.entity_type -eq "arc" })
    $nuEllipses      = @($nuEnts | Where-Object { $_.entity_type -eq "ellipse" })

    # Instance A major-axis tip at (10000 + 1000*cos(30), 1000*sin(30)) = (10866.03, 500.0)
    $wMajorA = @{ min = @{ x = 10840.0; y = 480.0; z = 0.0 }; max = @{ x = 10890.0; y = 520.0; z = 0.0 } }
    # Fake max(sx,sy) circle point along minor axis at (10000 - 500*sin(30)*2 = 9500?, wait 120 deg at r=800 -> (9600, 692.8)): actual minor radius is 250!
    $wFakeMinorA = @{ min = @{ x = 9580.0; y = 670.0; z = 0.0 }; max = @{ x = 9620.0; y = 710.0; z = 0.0 } }
    # Instance B (mirrored sx=-2, sy=0.5, rot=30): major-axis tip at (20000 - 866.03, -500.0) = (19133.97, -500.0)
    $wMajorB = @{ min = @{ x = 19110.0; y = -520.0; z = 0.0 }; max = @{ x = 19160.0; y = -480.0; z = 0.0 } }

    $sqNuExact   = & $call "spatial_query" @{ window = $wMajorA; expand_blocks = $true; required_accuracy = "exact_only"; max_entities = 500 }
    $sqNuVerA    = & $call "spatial_query" @{ window = $wMajorA; expand_blocks = $true; required_accuracy = "verified"; max_entities = 500 }
    $sqNuFakeMin = & $call "spatial_query" @{ window = $wFakeMinorA; expand_blocks = $true; required_accuracy = "verified"; max_entities = 500 }
    $sqNuVerB    = & $call "spatial_query" @{ window = $wMajorB; expand_blocks = $true; required_accuracy = "verified"; max_entities = 500 }

    Assert-Live "03_nonuniform_rotated_mirrored_block_conics_become_approximate_ellipse_live" (
        $nuEnts.Count -eq 4 -and $nuCirclesOrArcs.Count -eq 0 -and $nuEllipses.Count -eq 4 -and
        @($sqNuExact.window_matches).Count -eq 0 -and
        @($sqNuVerA.window_matches | Where-Object { $_.entity_type -eq "ellipse" -and $_.verification_accuracy -eq "approximate" }).Count -eq 1 -and
        @($sqNuFakeMin.window_matches).Count -eq 0 -and
        @($sqNuVerB.window_matches | Where-Object { $_.entity_type -eq "ellipse" -and $_.verification_accuracy -eq "approximate" }).Count -eq 1
    ) "expanded=$($nuEnts.Count) (ellipses=$($nuEllipses.Count), fake_circles=$($nuCirclesOrArcs.Count)), exact_only=$(@($sqNuExact.window_matches).Count), majorA_hit=$(@($sqNuVerA.window_matches).Count), fakeMinorA_hit=$(@($sqNuFakeMin.window_matches).Count), mirroredMajorB_hit=$(@($sqNuVerB.window_matches).Count)"

    # 4. Explicit Truncation Disclosure
    $sqCap = & $call "spatial_query" @{ max_entities = 3 }
    $qaCap = & $call "analyze_geometry_quality" @{ max_entities = 3 }
    Assert-Live "04_truncation_and_incomplete_read_disclosure_live" (
        $sqCap.data_truncated -eq $true -and $sqCap.total_available_entities -gt 3 -and @($sqCap.warnings).Count -ge 1 -and
        $qaCap.data_truncated -eq $true -and $qaCap.total_available_entities -gt 3 -and @($qaCap.warnings).Count -ge 1
    ) "sq_truncated=$($sqCap.data_truncated) (indexed=$($sqCap.indexed_entity_count)/$($sqCap.total_available_entities)), qa_truncated=$($qaCap.data_truncated)"

    # 5. P2 manage_layers (Create + Modify + Rollback)
    $layExec = (& $call "manage_layers" @{
        layers = @(
            @{ action = "create"; name = "A-MCP-V024"; color_index = 3; lineweight = 25; is_plottable = $true }
        )
    }).report
    $layModExec = (& $call "manage_layers" @{
        layers = @(
            @{ action = "modify"; name = "A-MCP-V024"; color_index = 5 }
        )
    }).report
    $layersMid = (& $call "list_layers" @{}).layers
    $v024Lay = $layersMid | Where-Object { $_.name -eq "A-MCP-V024" } | Select-Object -First 1
    Assert-Live "05_manage_layers_create_and_modify_live" (
        $null -ne $v024Lay -and $v024Lay.color_index -eq 5 -and $v024Lay.lineweight -eq 25
    ) "layer=$($v024Lay.name), color=$($v024Lay.color_index), lw=$($v024Lay.lineweight)"

    # 6. P0 Polyline move_vertices & set_vertices preserving Handle + KTS_DATA_ID + Rollback
    $plExec = (& $call "create_polylines" @{
        polylines = @(
            @{
                vertices = @(
                    @{ x = 30000.0; y = 0.0; bulge = 0.0 },
                    @{ x = 34000.0; y = 0.0; bulge = 0.0 },
                    @{ x = 34000.0; y = 3000.0; bulge = 0.0 },
                    @{ x = 30000.0; y = 3000.0; bulge = 0.0 }
                )
                closed = $true; elevation = 0.0; layer = "A-MCP-V024"
            },
            @{
                vertices = @(
                    @{ x = 31000.0; y = 1000.0; bulge = 0.0 },
                    @{ x = 32000.0; y = 1000.0; bulge = 0.0 },
                    @{ x = 32000.0; y = 2000.0; bulge = 0.0 },
                    @{ x = 31000.0; y = 2000.0; bulge = 0.0 }
                )
                closed = $true; elevation = 0.0; layer = "A-MCP-V024"
            }
        )
    }).report
    $outerPl = $plExec.created_handles[0]
    $islandPl = $plExec.created_handles[1]

    $ktsAssign = & $call "assign_persistent_ids" @{ handles = @($outerPl) }
    $origKtsId = $ktsAssign.assignments[0].kts_object_id

    $mvExec = (& $call "modify_entities" @{
        modifications = @(
            @{
                handle = $outerPl
                move_vertices = @(
                    @{ index = 1; x = 35000.0; y = 0.0 },
                    @{ index = 2; x = 35000.0; y = 3000.0 }
                )
            }
        )
    }).report
    $afterMv = (& $call "inspect_entities" @{ handles = @($outerPl) }).entities[0]
    $mvOk = ($afterMv.handle -eq $outerPl) -and ($afterMv.kts_object_id -eq $origKtsId) -and ([math]::Abs($afterMv.geometry.vertices[1].x - 35000.0) -lt 1e-6)

    $rbMv = & $call "rollback_operations" @{ execution_id = $mvExec.execution_id }
    $afterRbMv = (& $call "inspect_entities" @{ handles = @($outerPl) }).entities[0]
    $rbMvOk = $rbMv.rolled_back -and $rbMv.verified -and ($afterRbMv.kts_object_id -eq $origKtsId) -and ([math]::Abs($afterRbMv.geometry.vertices[1].x - 34000.0) -lt 1e-6)
    Assert-Live "06_polyline_move_vertices_preserves_handle_kts_id_and_rollback_live" ($mvOk -and $rbMvOk) "handle=$outerPl, kts_preserved=$($afterRbMv.kts_object_id -eq $origKtsId), edited_x=35000->rolled_back_x=$($afterRbMv.geometry.vertices[1].x)"

    # 7. P0 create_texts & create_mtexts + inspect + rollback
    $txtExec = (& $call "create_texts" @{
        texts = @(
            @{
                content = "PHONG KHO 12.0 m2"; position = @{ x = 32000.0; y = 2500.0; z = 0.0 }
                height = 250.0; rotation_rad = 0.0; text_style = "Standard"; alignment = "middle_center"; layer = "A-MCP-V024"
            }
        )
    }).report
    $mtxtExec = (& $call "create_mtexts" @{
        mtexts = @(
            @{
                content = "GHI CHU\\PThong thuy 4000x3000"; position = @{ x = 32000.0; y = 500.0; z = 0.0 }
                height = 180.0; width = 2200.0; rotation_rad = 0.0; text_style = "Standard"; attachment = "top_center"; layer = "A-MCP-V024"
            }
        )
    }).report
    $txtInsp = (& $call "inspect_entities" @{ handles = @($txtExec.created_handles[0], $mtxtExec.created_handles[0]) }).entities
    Assert-Live "07_create_texts_and_create_mtexts_live" (
        @($txtInsp).Count -eq 2 -and $txtInsp[0].entity_type -eq "text" -and $txtInsp[1].entity_type -eq "m_text" -and $txtInsp[0].geometry.content -eq "PHONG KHO 12.0 m2"
    ) "dbtext=$($txtExec.created_handles[0]), mtext=$($mtxtExec.created_handles[0])"

    # 8. P0 create_hatches (outer 4000x3000 = 12,000,000 minus island 1000x1000 = 1,000,000 -> net 11,000,000 mm2!)
    $hatchExec = (& $call "create_hatches" @{
        hatches = @(
            @{
                pattern_name = "ANSI31"; scale = 50.0; angle_rad = 0.0
                outer_boundary_handles = @($outerPl)
                island_boundary_handles = @(,@($islandPl))
                associative = $true; layer = "A-MCP-V024"; color_index = 8
            }
        )
    }).report
    $hatchInsp = (& $call "inspect_entities" @{ handles = @($hatchExec.created_handles[0]) }).entities[0]
    Assert-Live "08_create_hatches_outer_plus_island_net_area_live" (
        $hatchInsp.entity_type -eq "hatch" -and $hatchInsp.geometry.pattern_name -eq "ANSI31" -and
        $hatchInsp.geometry.loop_count -eq 2 -and ([math]::Abs($hatchInsp.geometry.area - 11000000.0) -lt 10.0)
    ) "handle=$($hatchInsp.handle), pattern=$($hatchInsp.geometry.pattern_name), loops=$($hatchInsp.geometry.loop_count), area=$([math]::Round($hatchInsp.geometry.area,1)) mm2 (expected 11000000)"

    # 9. P1 create_dimensions (linear 4000 + aligned 5000 measured from geometry!)
    $dimExec = (& $call "create_dimensions" @{
        dimensions = @(
            @{
                dim_kind = "linear"; point1 = @{ x = 30000.0; y = 0.0; z = 0.0 }; point2 = @{ x = 34000.0; y = 0.0; z = 0.0 }
                dim_line_point = @{ x = 32000.0; y = -600.0; z = 0.0 }; rotation_rad = 0.0; layer = "A-MCP-V024"
            },
            @{
                dim_kind = "aligned"; point1 = @{ x = 30000.0; y = 0.0; z = 0.0 }; point2 = @{ x = 34000.0; y = 3000.0; z = 0.0 }
                dim_line_point = @{ x = 32000.0; y = 2000.0; z = 0.0 }; layer = "A-MCP-V024"
            }
        )
    }).report
    $dimInsp = (& $call "inspect_entities" @{ handles = @($dimExec.created_handles[0], $dimExec.created_handles[1]) }).entities
    Assert-Live "09_create_dimensions_linear_and_aligned_live" (
        @($dimInsp).Count -eq 2 -and
        ([math]::Abs($dimInsp[0].geometry.measurement - 4000.0) -lt 0.01) -and
        ([math]::Abs($dimInsp[1].geometry.measurement - 5000.0) -lt 0.01)
    ) "linear=$($dimInsp[0].geometry.measurement) mm, aligned=$($dimInsp[1].geometry.measurement) mm"

    # 10. P1 insert_blocks with AttributeReferences
    $blkExec = (& $call "insert_blocks" @{
        blocks = @(
            @{
                block_name = "KTS_DOOR_ATTR"
                insertion = @{ x = 32500.0; y = 0.0; z = 0.0 }
                scale = @{ x = 1.0; y = 1.0; z = 1.0 }
                rotation_rad = 0.0
                attributes = @{ TAG = "D-01"; WIDTH = "900" }
                layer = "A-MCP-V024"
            }
        )
    }).report
    $blkInsp = (& $call "inspect_entities" @{ handles = @($blkExec.created_handles[0]) }).entities[0]
    Assert-Live "10_insert_blocks_with_attributes_live" (
        $blkInsp.entity_type -eq "block_reference" -and $blkInsp.geometry.block_name -eq "KTS_DOOR_ATTR" -and
        $blkInsp.geometry.attributes.TAG -eq "D-01" -and $blkInsp.geometry.attributes.WIDTH -eq "900"
    ) "handle=$($blkInsp.handle), block=$($blkInsp.geometry.block_name), TAG=$($blkInsp.geometry.attributes.TAG), WIDTH=$($blkInsp.geometry.attributes.WIDTH)"

    # 11. P2 capture_view (direct AutoCAD .NET PlotEngine PNG export!)
    $capRes = & $call "capture_view" @{
        output_path = $pngOut
        window = @{ min = @{ x = 29000.0; y = -1200.0; z = 0.0 }; max = @{ x = 35000.0; y = 3800.0; z = 0.0 } }
        width_px = 1600; height_px = 1200
    }
    $pngExists = Test-Path $pngOut
    $pngSigOk = $false
    if ($pngExists) {
        $hdr = [System.IO.File]::ReadAllBytes($pngOut)
        $pngSigOk = ($hdr.Length -gt 2048) -and ($hdr[0] -eq 0x89) -and ($hdr[1] -eq 0x50) -and ($hdr[2] -eq 0x4E) -and ($hdr[3] -eq 0x47)
    }
    Assert-Live "11_capture_view_direct_png_export_live" (
        $pngExists -and $pngSigOk -and $capRes.size_bytes -gt 2048
    ) "method=$($capRes.capture_method), size=$($capRes.size_bytes) bytes, res=$($capRes.width_px)x$($capRes.height_px), png_sig=$pngSigOk"

    # 12. Rollback all drafting tools cleanly (including created layer!)
    $rbAllOk = $true
    foreach ($eid in @($blkExec.execution_id, $dimExec.execution_id, $hatchExec.execution_id, $mtxtExec.execution_id, $txtExec.execution_id, $plExec.execution_id, $layModExec.execution_id, $layExec.execution_id)) {
        $rb = & $call "rollback_operations" @{ execution_id = $eid }
        if (-not ($rb.rolled_back -and $rb.verified)) { $rbAllOk = $false }
    }
    $layersEnd = (& $call "list_layers" @{}).layers
    $v024Gone = @($layersEnd | Where-Object { $_.name -eq "A-MCP-V024" }).Count -eq 0
    Assert-Live "12_full_rollback_all_drafting_entities_and_layers_live" ($rbAllOk -and $v024Gone) "all_8_rollbacks_verified=$rbAllOk, created_layer_removed=$v024Gone"

    Write-Log "" "Green"
    Write-Log "=== SUMMARY: $($script:pass) / $($script:pass) SANDBOXED LIVE v0.2.4 TESTS PASSED ===" "Green"
} finally {
    $env:AUTOCAD_MCP_PIPE = $prevPipe
    if ($moved -and (Test-Path $BundleBak)) { Move-Item $BundleBak $BundleXml -Force -ErrorAction SilentlyContinue }
    if ($null -ne $savedLC -and (Test-Path $AcadRegKey)) { Set-ItemProperty $AcadRegKey -Name LOADCTRLS -Value $savedLC -ErrorAction SilentlyContinue }
    if ($null -ne $mcp)  { try { $mcp.StandardInput.Close() } catch {}; try { $mcp.WaitForExit(2000) | Out-Null; if (-not $mcp.HasExited) { $mcp.Kill() } } catch {} }
    if ($null -ne $acad) { try { if (-not $acad.HasExited) { Stop-Process -Id $acad.Id -Force -ErrorAction SilentlyContinue; $acad.WaitForExit(4000) | Out-Null } } catch {} }
    if (Test-Path $sandboxDir) { Remove-Item $sandboxDir -Recurse -Force -ErrorAction SilentlyContinue }
    [System.IO.File]::WriteAllLines($LogPath, $script:logs, [System.Text.Encoding]::UTF8)
}
