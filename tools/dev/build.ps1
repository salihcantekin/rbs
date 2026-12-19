<#
.SYNOPSIS
Builds the RBS app and the programs it starts from its own folder, and puts them
together so the app finds them (Windows; macOS and Linux: build.sh).

.DESCRIPTION
    tools\dev\build.ps1 [-Release | -Fast] [-NoBrowser] [-BrowserOnly] [-TestBrowser] [-NoGuests]

What ends up next to rbs.exe in target\debug or target\release
(rbs-app browser_tree::resolve_runner, ai_tools, rbs-vcam-mf):
    rbs-mcp.exe                AI tools server
    rbs_vcam_mf_source.dll     virtual camera source
    rbs-browser-cef.exe        CEF browser runner

The browser engine (CEF runtime) is not built here: the app downloads it in
Settings > Add-ons (ADR-0145). The runner build needs cmake, ninja and the Visual
Studio C++ tools (rc.exe, mt.exe); when rc.exe is not on PATH this script loads the
vcvars64 environment of the newest Visual Studio with C++ tools (vswhere). The first
runner build downloads CEF once for its headers and import library.
Honours CARGO_TARGET_DIR and CARGO_BUILD_JOBS.

Cargo never prunes old incremental data, so each incremental folder under the target
directory grows with every branch and build (241 GB on the owner's Mac, 2026-12-04).
Before building, any target\<profile>\incremental over RBS_INCREMENTAL_CAP_GB (default
20) is removed; the next build is a few minutes longer. A target directory over
RBS_TARGET_WARN_GB (default 120) gets a warning.

.PARAMETER Release
Optimised build (target\release); default is debug (target\debug).
.PARAMETER Fast
Device test build (target\devrel, profile devrel): optimised, but incremental, no
cross-crate LTO and 16 codegen units, so a small change rebuilds in minutes. Not for
hot-path measurements or shipping.
.PARAMETER NoBrowser
Skip the CEF browser runner (browser sources stay Unavailable).
.PARAMETER BrowserOnly
Build only the CEF browser runner.
.PARAMETER TestBrowser
Also build rbs-browser-helper.exe, the synthetic page used without CEF.
.PARAMETER NoGuests
Build rbs.exe without the guest feature, as download builds are (ADR-0245). Writes
build-features.txt beside the binaries either way.
#>
[CmdletBinding()]
param(
    [switch]$Release,
    [switch]$Fast,
    [switch]$NoBrowser,
    [switch]$BrowserOnly,
    [switch]$TestBrowser,
    [switch]$NoGuests
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
if ($Release -and $Fast) { throw '-Release and -Fast cannot be combined' }
$profileName = if ($Fast) { 'devrel' } elseif ($Release) { 'release' } else { 'debug' }
$releaseArgs = if ($Fast) { @('--profile', 'devrel') } elseif ($Release) { @('--release') } else { @() }
$out = Join-Path $target $profileName

function Step([string]$text) { Write-Host "`n== $text" }

function Get-SizeGb([string]$path) {
    $sum = (Get-ChildItem -LiteralPath $path -Recurse -File -Force -ErrorAction SilentlyContinue |
        Measure-Object -Property Length -Sum).Sum
    if ($sum) { [math]::Floor($sum / 1GB) } else { 0 }
}

# Removes incremental folders over the cap and warns when the target directory is big.
function Limit-Target {
    $cap = if ($env:RBS_INCREMENTAL_CAP_GB) { [int]$env:RBS_INCREMENTAL_CAP_GB } else { 20 }
    $warn = if ($env:RBS_TARGET_WARN_GB) { [int]$env:RBS_TARGET_WARN_GB } else { 120 }
    if (-not (Test-Path $target)) { return }
    # Reading the size of a big target directory takes a while; say so first.
    Step "Checking the size of $target"
    foreach ($dir in Get-ChildItem -LiteralPath $target -Directory) {
        $inc = Join-Path $dir.FullName 'incremental'
        if (-not (Test-Path $inc)) { continue }
        $gb = Get-SizeGb $inc
        if ($gb -gt $cap) {
            Step "Removing $inc ($gb GB, over the $cap GB cap)"
            Remove-Item -LiteralPath $inc -Recurse -Force
        }
    }
    $total = Get-SizeGb $target
    if ($total -gt $warn) {
        Write-Host "`nNote: $target is $total GB. A profile you do not use can go, for example"
        Write-Host '      cargo clean --profile dev   (target\debug, tests and debug builds)'
    }
}

function Invoke-Cargo([string[]]$cargoArgs) {
    & cargo @cargoArgs
    if ($LASTEXITCODE -ne 0) { throw "cargo $($cargoArgs -join ' ') failed ($LASTEXITCODE)" }
}

# Loads the vcvars64 environment into this process, once, when rc.exe is missing.
function Import-VcVars {
    if (Get-Command rc.exe -ErrorAction SilentlyContinue) { return }
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    if (-not (Test-Path $vswhere)) { throw 'vswhere.exe not found: install Visual Studio with the C++ tools' }
    $bat = & $vswhere -latest -prerelease -products * `
        -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 `
        -find 'VC\Auxiliary\Build\vcvars64.bat' | Select-Object -First 1
    if (-not $bat) { throw 'vcvars64.bat not found: install the Visual Studio C++ x64 tools' }
    Write-Host "Loading $bat"
    $lines = & cmd.exe /d /s /c "call `"$bat`" >nul && set"
    if ($LASTEXITCODE -ne 0) { throw "vcvars64.bat failed ($LASTEXITCODE)" }
    foreach ($line in $lines) {
        $i = $line.IndexOf('=')
        if ($i -gt 0) { [Environment]::SetEnvironmentVariable($line.Substring(0, $i), $line.Substring($i + 1), 'Process') }
    }
}

# Windows locks a running exe or dll: cargo cannot replace it ("failed to remove file",
# os error 5). rbs-mcp.exe in particular stays alive after RBS closes, because Claude
# Code or Claude Desktop launched it as an MCP server. A locked file can still be
# renamed, so move it aside and let cargo write a fresh one. Nothing is killed; the
# running program keeps using its renamed copy until it exits, and the leftovers are
# deleted on a later build once they are unlocked.
function Move-LockedOutputsAside {
    if (-not (Test-Path -LiteralPath $out)) { return }
    foreach ($old in Get-ChildItem -LiteralPath $out -File -Filter '*.old-*' -ErrorAction SilentlyContinue) {
        Remove-Item -LiteralPath $old.FullName -Force -ErrorAction SilentlyContinue
    }
    $names = @('rbs.exe', 'rbs-mcp.exe', 'rbs-ndi-runner.exe', 'rbs-browser-cef.exe',
        'rbs-browser-helper.exe', 'rbs_vcam_mf_source.dll')
    foreach ($name in $names) {
        $file = Join-Path $out $name
        if (-not (Test-Path -LiteralPath $file)) { continue }
        $locked = $false
        try {
            $fs = [System.IO.File]::Open($file, 'Open', 'ReadWrite', 'None')
            $fs.Dispose()
        } catch { $locked = $true }
        if ($locked) {
            $aside = "$file.old-$([DateTime]::UtcNow.Ticks)"
            Move-Item -LiteralPath $file -Destination $aside -Force
            Write-Host "$name is in use (running program); moved it aside as $(Split-Path $aside -Leaf)"
        }
    }
}

Limit-Target
Move-LockedOutputsAside
Push-Location $root
try {
    if (-not $BrowserOnly) {
        $guests = if ($NoGuests) { 'off' } else { 'on' }
        Step "Building rbs, rbs-mcp, rbs-ndi-runner and the virtual camera ($profileName, guests $guests)"
        $packages = @('-p', 'rbs-app', '-p', 'rbs-mcp', '-p', 'rbs-ndi-runner', '-p', 'rbs-vcam-mf-source')
        if ($TestBrowser) { $packages += @('-p', 'rbs-browser-runner') }
        # Only rbs-app has default features (`guests`); the others in this command have none.
        if ($NoGuests) { $packages += @('--no-default-features') }
        $stamp = Join-Path $out 'build-features.txt'
        if (Test-Path $stamp) { Remove-Item -Force $stamp }
        Invoke-Cargo (@('build') + $releaseArgs + $packages)
        # The package scripts read this stamp to refuse a tree built with guests (ADR-0245).
        New-Item -ItemType Directory -Force $out | Out-Null
        Set-Content -LiteralPath $stamp -Value "guests = $guests" -Encoding ascii
    }
    if (-not $NoBrowser) {
        Step "Building the CEF browser runner ($profileName)"
        Import-VcVars
        # Its own workspace and lock file (ADR-0132 decision 1); the shared target
        # directory puts rbs-browser-cef.exe beside rbs.exe.
        $manifest = Join-Path $root 'crates\rbs-browser-cef\Cargo.toml'
        Invoke-Cargo (@('build') + $releaseArgs + @('--manifest-path', $manifest, '--target-dir', $target))
    }
}
finally {
    Pop-Location
}

# Sample scene collections and output profiles next to the program (ADR-0227).
$samples = Join-Path $out 'samples'
if (Test-Path $samples) { Remove-Item -Recurse -Force $samples }
Copy-Item -Recurse -Force (Join-Path $root 'samples') $samples
# Shipped UI languages next to the program (ADR-0273 decision 5).
$translations = Join-Path (Resolve-Path $out).Path 'translations'
Push-Location $root
try { Invoke-Cargo @('xtask', 'pack-translations', $translations) }
finally { Pop-Location }

Write-Host "`nReady: $(Join-Path $out 'rbs.exe')"
if ($NoBrowser -and -not $BrowserOnly) {
    Write-Host 'No browser runner built: browser sources show helper_missing.'
}
