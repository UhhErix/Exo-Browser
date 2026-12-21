# Builds Exo Browser Setup (artifacts\ExoBrowser-Setup.exe): Exo's setup window (crate exo-browser-setup, the same
# window as Exo Launcher's and Exo Cinema's), then the install engine (tools\ExoBrowser.nsi) carrying the release pair,
# joined behind it. -TestRoot builds one that installs only under that folder, with its own shortcut and Apps entry,
# and leaves Windows' browser registration alone.
#   pwsh -NoProfile -File tools/Build-Setup.ps1 [-NoBuild] [-TestRoot <folder>]
[CmdletBinding()]
param(
    [string]$TestRoot,
    [switch]$NoBuild,
    [string]$MakeNsis = 'C:\Program Files (x86)\NSIS\makensis.exe'
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'build-layout.ps1')
$repo = Split-Path -Parent $PSScriptRoot
$clock = [Diagnostics.Stopwatch]::StartNew()
$version = (Select-String -LiteralPath (Join-Path $repo 'Cargo.toml') -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
if ($version -notmatch '^\d+\.\d+\.\d+$') { throw "The workspace version should be X.Y.Z, not '$version'." }
if (-not (Test-Path -LiteralPath $MakeNsis)) { throw "NSIS not found at $MakeNsis." }
$cargo = Join-Path $PSScriptRoot 'cargo.ps1'
$release = Join-Path (Get-ExoTarget) 'release'

if (-not $NoBuild) {
    if ($env:EXO_LIGHT -eq '1') { throw 'Unset EXO_LIGHT to build the full release.' }
    pwsh -NoProfile -File $cargo build --release -p exo-browser -p exo-agent
    if ($LASTEXITCODE) { throw "The release build failed ($LASTEXITCODE)." }
}
$stamp = Join-Path $release 'exo-pair.sha256'
if (-not [IO.File]::Exists($stamp) -or (Get-ExoHashes $release) -cne [IO.File]::ReadAllText($stamp)) {
    throw 'Missing or mismatched release pair. Build with tools/cargo.ps1 build --release -p exo-browser -p exo-agent.'
}

$root = if ($TestRoot) { [IO.Path]::GetFullPath($TestRoot).TrimEnd('\') } else { $null }
$env:EXO_BROWSER_SETUP_TEST_ROOT = $root
try {
    pwsh -NoProfile -File $cargo build --release -p exo-browser-setup
    if ($LASTEXITCODE) { throw "The Setup window's build failed ($LASTEXITCODE)." }
} finally { $env:EXO_BROWSER_SETUP_TEST_ROOT = $null }

$out = Join-Path $repo 'out\setup'
$payload = Join-Path $out 'payload'
if (Test-Path -LiteralPath $out) { Remove-Item -LiteralPath $out -Recurse -Force }
New-Item -ItemType Directory -Force -Path $payload | Out-Null
foreach ($name in 'exo-browser.exe', 'exo-agent.exe') { Copy-Item -LiteralPath (Join-Path $release $name) -Destination $payload }
$shell = Join-Path $out 'ExoSetup.exe'
Copy-Item -LiteralPath (Join-Path $release 'exo-browser-setup.exe') -Destination $shell

$engine = Join-Path $out 'ExoBrowser-Engine.exe'
$defines = @("/DPAYLOAD_DIR=$payload", "/DOUTFILE=$engine", "/DPRODUCT_VERSION=$version", "/DSETUP_SHELL=$shell")
if ($root) { $defines += "/DEXO_TEST_ROOT=$root" }
& $MakeNsis /V2 @defines (Join-Path $PSScriptRoot 'ExoBrowser.nsi')
if ($LASTEXITCODE) { throw "makensis failed ($LASTEXITCODE)." }

# The finished Setup: the window, then the engine, its size, the app's size (for progress) and the mark.
$artifacts = Join-Path $repo 'artifacts'
New-Item -ItemType Directory -Force -Path $artifacts | Out-Null
$name = if ($root) { 'ExoBrowser-Setup-test.exe' } else { 'ExoBrowser-Setup.exe' }
$setup = Join-Path $artifacts $name
$appBytes = (Get-ChildItem -LiteralPath $payload -Recurse -File | Measure-Object Length -Sum).Sum
$target = [IO.File]::Open($setup, [IO.FileMode]::Create)
try {
    foreach ($part in $shell, $engine) { $source = [IO.File]::OpenRead($part); try { $source.CopyTo($target) } finally { $source.Dispose() } }
    $tail = [IO.BinaryWriter]::new($target)
    $tail.Write([uint64](Get-Item -LiteralPath $engine).Length)
    $tail.Write([uint64]$appBytes)
    $tail.Write([Text.Encoding]::ASCII.GetBytes('EXOSETUP'))
    $tail.Flush()
} finally { $target.Dispose() }
$hash = (Get-FileHash -LiteralPath $setup -Algorithm SHA256).Hash.ToLowerInvariant()
[IO.File]::WriteAllText("$setup.sha256", "$hash  $name", [Text.Encoding]::ASCII)
# A release publishes Setup with its What's New (cloud/updates in Exo Launcher); one for another version stays out.
$notes = Join-Path $repo 'whats-new.json'
$notesOut = Join-Path $artifacts 'whats-new.json'
if (Test-Path -LiteralPath $notesOut) { Remove-Item -LiteralPath $notesOut -Force }
if ((Get-Content -LiteralPath $notes -Raw | ConvertFrom-Json).version -eq $version) { Copy-Item -LiteralPath $notes -Destination $notesOut }
else { Write-Warning "whats-new.json isn't for $version, so artifacts\whats-new.json was left out." }
Write-Output ("Exo Browser {0}: {1} ({2:N1} MB) in {3:N0} s, SHA-256 {4}" -f $version, $setup, ((Get-Item -LiteralPath $setup).Length / 1MB), $clock.Elapsed.TotalSeconds, $hash)
