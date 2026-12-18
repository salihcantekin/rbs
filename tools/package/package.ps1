<#
.SYNOPSIS
Makes the download zip of RBS for Windows. The same script runs on a developer
machine and in CI (macOS and Linux: package.sh).

.DESCRIPTION
    tools\package\package.ps1 [-NoBuild] [-Version <text>] [-Label <text>] [-Out <dir>]

Builds the release app with tools\dev\build.ps1 -Release -NoGuests (rbs.exe without the
guest feature, ADR-0245; rbs-mcp.exe and the
CEF browser runner), collects exactly the files a user needs, plus the notes in tools\package\windows\, into
<out>\RBS-<version>-<label>\ and zips it to <out>\RBS-<version>-<label>.zip, with a
.sha256 file beside it. The browser engine (CEF runtime) is not included: the app
downloads it in Settings > Add-ons (ADR-0145). The virtual camera is not included
either: it needs a signed installation under Program Files (ADR-0066). Prints the zip
path on its last line. Honours CARGO_TARGET_DIR and CARGO_BUILD_JOBS.

.PARAMETER NoBuild
Package what is already built in target\release. It must come from
tools\dev\build.ps1 -Release -NoGuests (checked, ADR-0245).
.PARAMETER Version
Version in the name and VERSION.txt (default: Cargo.toml).
.PARAMETER Label
Name part after the version (default: windows-x64).
.PARAMETER Out
Where the zip goes (default: dist\ in the repository).
#>
[CmdletBinding()]
param(
    [switch]$NoBuild,
    [string]$Version,
    [string]$Label = 'windows-x64',
    [string]$Out
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
if (-not $Out) { $Out = Join-Path $root 'dist' }
$versionOverride = $Version   # PowerShell names are case-insensitive: $Version and $version are one variable
$cargoToml = Get-Content (Join-Path $root 'Cargo.toml')
$version = ($cargoToml | Where-Object { $_ -match '^version = "(.*)"' } | Select-Object -First 1) -replace '^version = "(.*)".*$', '$1'
if ($versionOverride) { $version = $versionOverride }
if (-not $version) { throw 'no version in Cargo.toml' }
$name = "RBS-$version-$Label"
$bin = Join-Path $target 'release'

if (-not $NoBuild) {
    & (Join-Path $root 'tools\dev\build.ps1') -Release -NoGuests
    if ($LASTEXITCODE -ne 0) { throw "build.ps1 failed ($LASTEXITCODE)" }
}
# A download never carries the guest feature (ADR-0245).
$stamp = Join-Path $bin 'build-features.txt'
if (-not (Test-Path $stamp) -or ((Get-Content -LiteralPath $stamp | Select-Object -First 1).Trim() -ne 'guests = off')) {
    throw "$bin was not built with -NoGuests (see build-features.txt); run tools\dev\build.ps1 -Release -NoGuests or drop -NoBuild"
}

New-Item -ItemType Directory -Force -Path $Out | Out-Null
$Out = (Resolve-Path $Out).Path
$stage = Join-Path $Out $name
$zip = Join-Path $Out "$name.zip"
Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $stage, $zip, "$zip.sha256"
New-Item -ItemType Directory -Force -Path $stage | Out-Null

foreach ($file in 'rbs.exe', 'rbs-mcp.exe') {
    $path = Join-Path $bin $file
    if (-not (Test-Path $path)) { throw "missing $path (build first, or drop -NoBuild)" }
    Copy-Item $path $stage
}
# The browser runner is optional: without it browser sources are unavailable.
$runner = Join-Path $bin 'rbs-browser-cef.exe'
if (Test-Path $runner) { Copy-Item $runner $stage }

Copy-Item (Join-Path $root 'LICENSE') (Join-Path $stage 'LICENSE')
Copy-Item (Join-Path $root 'NOTICE') (Join-Path $stage 'NOTICE')
# Made by the release workflow (cargo about, tools/release/about.toml); optional locally.
$licences = Join-Path $root 'THIRD_PARTY_LICENSES.txt'
if (Test-Path $licences) { Copy-Item $licences $stage }
# Sample scene collections and output profiles, next to the program (ADR-0227).
Copy-Item -Recurse -Force (Join-Path $root 'samples') (Join-Path $stage 'samples')
# Shipped UI languages next to the program (ADR-0273 decision 5).
Push-Location $root
try {
    & cargo xtask pack-translations (Join-Path $stage 'translations')
    if ($LASTEXITCODE -ne 0) { throw "cargo xtask pack-translations failed ($LASTEXITCODE)" }
}
finally { Pop-Location }
# Everything in tools\package\windows\ (README.txt and any other notes) goes in as is.
Copy-Item -Recurse -Force (Join-Path $root 'tools\package\windows\*') $stage
Set-Content -Path (Join-Path $stage 'VERSION.txt') -Value $version

Compress-Archive -Path $stage -DestinationPath $zip -CompressionLevel Optimal
$hash = (Get-FileHash -Algorithm SHA256 $zip).Hash.ToLower()
Set-Content -Path "$zip.sha256" -Value "$hash  $name.zip"
Remove-Item -Recurse -Force $stage
Write-Output $zip
