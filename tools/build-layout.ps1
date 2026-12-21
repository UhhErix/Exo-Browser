# All build, staging and verification commands agree on the current checkout.
function Get-ExoTarget([switch]$Light) {
    $dir = if ($Light) { '.cargo-target-light' } else { '.cargo-target' }
    Join-Path (Split-Path -Parent $PSScriptRoot) $dir
}

function Enter-ExoBuildLock([switch]$Light) {
    $name = if ($Light) { 'Global\ExoBrowserCargoLight' } else { 'Global\ExoBrowserCargo' }
    $lock = [Threading.Mutex]::new($false, $name)
    $waited = [Diagnostics.Stopwatch]::StartNew()
    try { [void]$lock.WaitOne() } catch [Threading.AbandonedMutexException] { }
    if ($waited.Elapsed.TotalSeconds -gt 5) { Write-Host ("Waited {0:N0} s for the build lock" -f $waited.Elapsed.TotalSeconds) }
    return $lock
}

# Written only under the build lock after Cargo confirms both executables
# were outputs of the same release build. Detect a later single-crate build.
function Get-ExoHashes([string]$Directory) {
    $lines = foreach ($name in 'exo-browser.exe', 'exo-agent.exe') {
        $hash = Get-FileHash -LiteralPath (Join-Path $Directory $name) -Algorithm SHA256 -ErrorAction Stop
        "$($hash.Hash)  $name"
    }
    $lines -join "`n"
}
