<#
.SYNOPSIS
  Sandboxed Live AutoCAD 2025/2026 v0.2.3 Verification Suite (NO --mock):
    1. Embedded binary build provenance (server & bridge commit SHA + working-tree state)
    2. Tilted 3D Circle & Arc OCS narrow-phase (Approximate, never falsely Exact)
    3. Flipped -Z Arc OCS Arbitrary Axis reflection (Exact in WCS Q2)
    4. Strict required_accuracy modes: exact_only | verified | any (ensuring exact_only
       NEVER returns approximate or unsupported results for window or nearest queries)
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
$BridgeDll = Join-Path $RepoRoot "bridges\autocad-dotnet\bin\v0.2.3\AutoCadMcpBridge.dll"
if (-not (Test-Path $BridgeDll)) {
    $BridgeDll = Join-Path $RepoRoot "bridges\autocad-dotnet\bin\Release\AutoCadMcpBridge.dll"
}

if (-not (Test-Path $ServerExe)) { throw "Missing $ServerExe. Build release Rust server first." }
if (-not (Test-Path $BridgeDll)) { throw "Missing AutoCadMcpBridge.dll. Build C# Bridge v0.2.3 first." }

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
    $LogPath = Join-Path $RepoRoot "docs\logs\v0.2.3-live-autocad-2026.log"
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
    if (-not $Cond) { throw "Live v0.2.3 test failed: $Name ($Ev)" }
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
Write-Log "MCP_AutoCAD v0.2.3 Live Tilted-OCS, Accuracy Modes & Provenance Suite" "Cyan"
Write-Log "Timestamp          : $((Get-Date).ToString('o'))" "Cyan"
Write-Log "Repo HEAD Commit   : $commitSha" "Cyan"
Write-Log "Repo Working Tree  : $workingState" "Cyan"
Write-Log "Server --version   : $serverVerLine" "Cyan"
Write-Log "AutoCAD Version    : $acadVersion" "Cyan"
Write-Log "Server SHA-256     : $serverHash" "Cyan"
Write-Log "Bridge SHA-256     : $bridgeHash" "Cyan"
Write-Log "=====================================================================" "Cyan"

$rid        = [guid]::NewGuid().ToString("N").Substring(0, 8)
$pipeName   = "kts-autocad-mcp-v023-s1-$rid"
$sandboxDir = Join-Path ([System.IO.Path]::GetTempPath()) "mcp_v023_sandbox_$rid"
New-Item -ItemType Directory -Path $sandboxDir -Force | Out-Null

$mainDwg   = Join-Path $sandboxDir "v023_sandbox.dwg"
$setupLsp  = Join-Path $sandboxDir "v023_setup.lsp"
$bootScr   = Join-Path $sandboxDir "v023_boot.scr"
$readyFlag = Join-Path $sandboxDir "ready.flag"

$lspCode = @"
(vl-load-com)
(setvar "FILEDIA" 0)
(setvar "CMDDIA" 0)
(setvar "INSUNITS" 4)
(setq acad (vlax-get-acad-object))
(setq doc  (vla-get-ActiveDocument acad))
(setq ms   (vla-get-ModelSpace doc))
(setq blocks (vla-get-Blocks doc))

;; Zone 1 (origin 0,0): Tilted Circle normal=(0, 0.6, 0.8), r=1000 -> XY projection is ellipse rx=1000, ry=800!
(setq cTilt (vla-AddCircle ms (vlax-3d-point 0.0 0.0 0.0) 1000.0))
(vla-put-Normal cTilt (vlax-3d-point 0.0 0.6 0.8))

;; Zone 1: Exact flat Line at y=795 (inside tilted circle projected top y=800)
(vla-AddLine ms (vlax-3d-point -200.0 795.0 0.0) (vlax-3d-point 200.0 795.0 0.0))

;; Zone 1: Unexpanded BlockReference covering origin (Unsupported shell!)
(setq bShell (vla-Add blocks (vlax-3d-point 0.0 0.0 0.0) "KTS_OPAQUE_SHELL"))
(vla-AddLine bShell (vlax-3d-point -1000.0 -1000.0 0.0) (vlax-3d-point 1000.0 1000.0 0.0))
(vla-InsertBlock ms (vlax-3d-point 0.0 0.0 0.0) "KTS_OPAQUE_SHELL" 1.0 1.0 1.0 0.0)

;; Zone 2 (origin 10000,0): Tilted Arc normal=(0, 0.6, 0.8), r=1000, 0..PI/2 (Approximate!)
(setq aTilt (vla-AddArc ms (vlax-3d-point 10000.0 0.0 0.0) 1000.0 0.0 (/ pi 2.0)))
(vla-put-Normal aTilt (vlax-3d-point 0.0 0.6 0.8))

;; Zone 3 (origin 20000,0): Flipped -Z Arc normal=(0,0,-1), WCS center (20000,0), r=1000, OCS 0..PI/2 -> WCS Q2!
(setq aFlip (vla-AddArc ms (vlax-3d-point 20000.0 0.0 0.0) 1000.0 0.0 (/ pi 2.0)))
(vla-put-Normal aFlip (vlax-3d-point 0.0 0.0 -1.0))

;; Zone 4 (origin 30000,0): Flattened Ellipse (major=1200, ratio=0.25 -> minor=300, Approximate) + Exact flat Line
(vla-AddEllipse ms (vlax-3d-point 30000.0 0.0 0.0) (vlax-3d-point 1200.0 0.0 0.0) 0.25)
(vla-AddLine ms (vlax-3d-point 29500.0 295.0 0.0) (vlax-3d-point 30500.0 295.0 0.0))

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
$BundleBak  = "$BundleXml.v023_sbx_bak"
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
                if ($hs.ok -eq $true -and $hs.result.bridge_version -eq "0.2.3") { $ok = $true; break }
            } catch { Start-Sleep -Milliseconds 400 }
        } else { Start-Sleep -Milliseconds 400 }
    }
    $env:AUTOCAD_MCP_PIPE = $prevPipe
    if ($moved -and (Test-Path $BundleBak)) { Move-Item $BundleBak $BundleXml -Force; $moved = $false }
    if ($null -ne $savedLC -and (Test-Path $AcadRegKey)) { Set-ItemProperty $AcadRegKey -Name LOADCTRLS -Value $savedLC }
    if (-not $ok) { throw "Timeout waiting for Bridge v0.2.3" }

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

    $null = & $send "initialize" @{ protocolVersion = "2025-06-18"; capabilities = @{}; clientInfo = @{ name = "v023-live"; version = "0.2.3" } }
    $mcp.StandardInput.WriteLine('{"jsonrpc":"2.0","method":"notifications/initialized","params":{}}'); $mcp.StandardInput.Flush()

    # 1. Embedded Provenance Check (Server + Bridge Commit SHA & Working-Tree State)
    $st = & $call "remote_status" @{}
    $commitMatch = ($st.server_git_commit -eq $commitSha) -and ($st.bridge_git_commit -eq $commitSha)
    $cleanOk = (-not $RequireCleanTree) -or ($st.server_git_tree_state -eq "clean" -and $st.bridge_git_tree_state -eq "clean")
    Assert-Live "01_embedded_provenance_server_and_bridge_live" (
        $st.bridge_version -eq "0.2.3" -and $st.server_version -eq "0.2.3" -and -not $st.simulated -and $commitMatch -and $cleanOk
    ) "commit_match=$commitMatch, server_tree=$($st.server_git_tree_state), bridge_tree=$($st.bridge_git_tree_state)"

    # 2. Tilted Circle normal=(0,0.6,0.8) [ry=800] vs Exact Line [y=795] vs Unsupported BlockReference
    # Window [y=850..950]: INSIDE flat r=1000 circle, OUTSIDE tilted circle (ry=800)!
    $wOutTilt = @{ min = @{ x = -50.0; y = 850.0; z = 0.0 }; max = @{ x = 50.0; y = 950.0; z = 0.0 } }
    $sqOutTilt = & $call "spatial_query" @{ window = $wOutTilt; required_accuracy = "verified"; max_entities = 500 }
    Assert-Live "02_tilted_circle_rejects_flat_r1000_false_positive_live" (@($sqOutTilt.window_matches).Count -eq 0) "matches_above_ry800=$(@($sqOutTilt.window_matches).Count) (expected 0)"

    # Window [y=790..810]: hits BOTH Exact Line (y=795) AND Tilted Circle (ry=800, Approximate) AND BlockReference (Unsupported)
    $wHitTilt = @{ min = @{ x = -50.0; y = 790.0; z = 0.0 }; max = @{ x = 50.0; y = 810.0; z = 0.0 } }
    $ptTop    = @{ x = 0.0; y = 1000.0; z = 0.0 }
    $sqExact  = & $call "spatial_query" @{ window = $wHitTilt; nearest_point = $ptTop; nearest_k = 5; required_accuracy = "exact_only"; max_entities = 500 }
    $sqVer    = & $call "spatial_query" @{ window = $wHitTilt; nearest_point = $ptTop; nearest_k = 5; required_accuracy = "verified"; max_entities = 500 }
    $sqAny    = & $call "spatial_query" @{ window = $wHitTilt; required_accuracy = "any"; max_entities = 500 }

    $exactWinHasOnlyLine = (@($sqExact.window_matches).Count -eq 1 -and $sqExact.window_matches[0].entity_type -eq "line" -and $sqExact.window_matches[0].verification_accuracy -eq "exact")
    $exactNearNoApprox   = (@($sqExact.nearest_matches | Where-Object { $_.verification_accuracy -ne "exact" }).Count -eq 0)
    $verHasTiltCircle    = (@($sqVer.window_matches | Where-Object { $_.entity_type -eq "circle" -and $_.verification_accuracy -eq "approximate" }).Count -eq 1)
    $verExcludesBlk      = (@($sqVer.window_matches | Where-Object { $_.entity_type -eq "block_reference" }).Count -eq 0)
    $tiltCircNear        = $sqVer.nearest_matches | Where-Object { $_.entity_type -eq "circle" } | Select-Object -First 1
    $tiltDistOk          = ($null -ne $tiltCircNear) -and ([math]::Abs($tiltCircNear.exact_distance - 200.0) -lt 2.0) -and ($tiltCircNear.verification_accuracy -eq "approximate")
    Assert-Live "03_exact_only_vs_verified_vs_any_on_tilted_circle_live" (
        $sqExact.applied_accuracy_mode -eq "exact_only" -and $exactWinHasOnlyLine -and $exactNearNoApprox -and
        $sqVer.applied_accuracy_mode -eq "verified" -and $verHasTiltCircle -and $verExcludesBlk -and $tiltDistOk -and
        $sqAny.unsupported_window_match_count -ge 1
    ) "exact_only_win=$(@($sqExact.window_matches).Count) (line only), verified_win=$(@($sqVer.window_matches).Count) (incl tilted_circle approx, dist=$([math]::Round($tiltCircNear.exact_distance,1))mm vs 200mm), any_unsupported=$($sqAny.unsupported_window_match_count)"

    # 3. Tilted Arc normal=(0,0.6,0.8) [OCS Ax=(-1,0,0), Ay=(0,-0.8,0.6) -> spans x=9000..10000, y=-800..0] MUST be Approximate!
    $wArcTilt = @{ min = @{ x = 8900.0; y = -900.0; z = 0.0 }; max = @{ x = 10100.0; y = 100.0; z = 0.0 } }
    $sqArcEx  = & $call "spatial_query" @{ window = $wArcTilt; required_accuracy = "exact_only"; max_entities = 500 }
    $sqArcVer = & $call "spatial_query" @{ window = $wArcTilt; required_accuracy = "verified"; max_entities = 500 }
    Assert-Live "04_tilted_arc_excluded_by_exact_only_included_by_verified_live" (
        @($sqArcEx.window_matches).Count -eq 0 -and
        @($sqArcVer.window_matches | Where-Object { $_.entity_type -eq "arc" -and $_.verification_accuracy -eq "approximate" }).Count -eq 1
    ) "exact_only=$(@($sqArcEx.window_matches).Count), verified=$(@($sqArcVer.window_matches).Count) (accuracy=approximate)"

    # 4. Flipped -Z Arc (normal=(0,0,-1), OCS center (-20000,0) -> WCS center (+20000,0), OCS 0..PI/2 -> WCS Q2!)
    $wFlipQ2 = @{ min = @{ x = 19200.0; y = 650.0; z = 0.0 }; max = @{ x = 19400.0; y = 780.0; z = 0.0 } }
    $wFlipQ1 = @{ min = @{ x = 20600.0; y = 650.0; z = 0.0 }; max = @{ x = 20800.0; y = 780.0; z = 0.0 } }
    $sqFlipQ2 = & $call "spatial_query" @{ window = $wFlipQ2; required_accuracy = "exact_only"; max_entities = 500 }
    $sqFlipQ1 = & $call "spatial_query" @{ window = $wFlipQ1; required_accuracy = "exact_only"; max_entities = 500 }
    Assert-Live "05_flipped_minus_z_arc_exact_in_wcs_q2_live" (
        @($sqFlipQ2.window_matches | Where-Object { $_.entity_type -eq "arc" -and $_.verification_accuracy -eq "exact" }).Count -eq 1 -and
        @($sqFlipQ1.window_matches).Count -eq 0
    ) "q2_exact_hits=$(@($sqFlipQ2.window_matches).Count), q1_hits=$(@($sqFlipQ1.window_matches).Count)"

    # 5. Legacy exact_geometry_only=true strictly maps to exact_only (excludes Ellipse at x=30000, keeps Exact Line!)
    $wEll = @{ min = @{ x = 29900.0; y = 285.0; z = 0.0 }; max = @{ x = 30100.0; y = 310.0; z = 0.0 } }
    $sqEllLegacy = & $call "spatial_query" @{ window = $wEll; exact_geometry_only = $true; max_entities = 500 }
    $sqEllVer    = & $call "spatial_query" @{ window = $wEll; required_accuracy = "verified"; max_entities = 500 }
    Assert-Live "06_legacy_exact_geometry_only_rejects_approximate_ellipse_live" (
        $sqEllLegacy.applied_accuracy_mode -eq "exact_only" -and
        @($sqEllLegacy.window_matches).Count -eq 1 -and
        $sqEllLegacy.window_matches[0].entity_type -eq "line" -and
        @($sqEllVer.window_matches | Where-Object { $_.entity_type -eq "ellipse" -and $_.verification_accuracy -eq "approximate" }).Count -eq 1
    ) "exact_geometry_only=true returned 1 exact line (0 ellipses), required_accuracy=verified returned ellipse (approximate)"

    Write-Log "" "Green"
    Write-Log "=== SUMMARY: $($script:pass) / $($script:pass) SANDBOXED LIVE v0.2.3 TESTS PASSED ===" "Green"
} finally {
    $env:AUTOCAD_MCP_PIPE = $prevPipe
    if ($moved -and (Test-Path $BundleBak)) { Move-Item $BundleBak $BundleXml -Force -ErrorAction SilentlyContinue }
    if ($null -ne $savedLC -and (Test-Path $AcadRegKey)) { Set-ItemProperty $AcadRegKey -Name LOADCTRLS -Value $savedLC -ErrorAction SilentlyContinue }
    if ($null -ne $mcp)  { try { $mcp.StandardInput.Close() } catch {}; try { $mcp.WaitForExit(2000) | Out-Null; if (-not $mcp.HasExited) { $mcp.Kill() } } catch {} }
    if ($null -ne $acad) { try { if (-not $acad.HasExited) { Stop-Process -Id $acad.Id -Force -ErrorAction SilentlyContinue; $acad.WaitForExit(4000) | Out-Null } } catch {} }
    if (Test-Path $sandboxDir) { Remove-Item $sandboxDir -Recurse -Force -ErrorAction SilentlyContinue }
    [System.IO.File]::WriteAllLines($LogPath, $script:logs, [System.Text.Encoding]::UTF8)
}
