# Runs one cargo command for Exo Browser under a build lock, with a shared target dir, Idle
# priority (children inherit it) and limited jobs, so parallel lanes never starve the PC.
# Usage: pwsh -NoProfile -File tools/cargo.ps1 build -p exo-browser
# EXO_LIGHT=1: for crates that don't depend on Rune (exo-webview, exo-shield, exo-import): own
# lock, own target dir, 2 jobs, so they build beside a Rune build instead of waiting for it.
# EXO_JOBS overrides the job count.
$CargoArgs = $args
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'build-layout.ps1')
$light = $env:EXO_LIGHT -eq '1'
$env:CARGO_TARGET_DIR = Get-ExoTarget -Light:$light
$env:CARGO_BUILD_JOBS = if ($env:EXO_JOBS) { $env:EXO_JOBS } elseif ($light) { '2' } else { '4' }
$env:CARGO_NET_GIT_FETCH_WITH_CLI = 'true'
try { (Get-Process -Id $PID).PriorityClass = 'Idle' } catch { }
# Cargo selects the nearest manifest. Respect a member checkout, and keep
# unrelated callers from filling this directory with their own projects.
$root = Split-Path -Parent $PSScriptRoot
$here = (Get-Location).Path
$outside = $here -ne $root -and !$here.StartsWith("$root\", [StringComparison]::OrdinalIgnoreCase)
$command = $CargoArgs -join ' '
$paired = $command -cin @(
    'build --release -p exo-browser -p exo-agent', 'build -p exo-browser -p exo-agent --release'
)
$releaseBuild = !$light -and ($paired -or $command -cin @(
    'build --release --workspace', 'build --workspace --release', 'build --release',
    'build -r --workspace', 'build --workspace -r', 'build -r'
))
$mutex = Enter-ExoBuildLock -Light:$light
try {
    if ($outside) { Push-Location -LiteralPath $root }
    if (!$releaseBuild) {
        & cargo @CargoArgs
        $code = $LASTEXITCODE
    } else {
        $release = Join-Path $env:CARGO_TARGET_DIR 'release'
        $outputs = @()
        & cargo @CargoArgs --message-format=json-render-diagnostics |
            ForEach-Object {
                if ($_ -match '"reason":"compiler-artifact"' -and $_ -match '"executable":"') {
                    $outputs += ($_ | ConvertFrom-Json).executable
                }
            }
        $code = $LASTEXITCODE
        # A member-only build must not bless a stale sibling executable.
        if ($code -eq 0 -and $outputs -contains (Join-Path $release 'exo-browser.exe') -and
            $outputs -contains (Join-Path $release 'exo-agent.exe')) {
            [IO.File]::WriteAllText((Join-Path $release 'exo-pair.sha256'), (Get-ExoHashes $release))
        } elseif ($code -eq 0 -and $paired) {
            throw "Cargo did not produce both binaries in $release. Check CARGO_BUILD_TARGET and Cargo's target setting."
        }
    }
} finally {
    $mutex.ReleaseMutex()
    $mutex.Dispose()
    if ($outside) { Pop-Location }
}
exit $code
