<#
.SYNOPSIS
  Installs this checkout's Exo Browser for the current user through Exo Browser Setup, the same window and engine a
  download runs, or removes it.

.DESCRIPTION
  Builds Setup (tools\Build-Setup.ps1) and runs it: the app goes to %LOCALAPPDATA%\ExoBrowser\app, is registered with
  Windows as a browser (Default apps offers it; nothing is made default without you picking it there), and gets a
  Start menu entry and an entry in Settings > Apps. An install from before Setup (%LOCALAPPDATA%\Programs\Exo Browser)
  is closed, replaced and removed. -Uninstall runs the installed Setup's uninstall. Your history, sign-ins and
  settings in %LOCALAPPDATA%\ExoBrowser stay unless -RemoveData is given. -Quiet skips the window.

.EXAMPLE
  pwsh tools/install.ps1                 # build release and install
  pwsh tools/install.ps1 -NoBuild        # use the release pair already in .cargo-target\release
  pwsh tools/install.ps1 -Uninstall
#>
param(
    [switch]$Uninstall,
    [switch]$NoBuild,
    [switch]$RemoveData,
    [switch]$Quiet
)
$ErrorActionPreference = 'Stop'
if ($RemoveData -and !$Uninstall) { throw '-RemoveData requires -Uninstall' }
if ($Uninstall) {
    $setup = Join-Path $env:LOCALAPPDATA 'ExoBrowser\app\ExoSetup.exe'
    if (![IO.File]::Exists($setup)) { throw "Exo Browser Setup isn't installed ($setup)." }
    $arguments = @('--uninstall')
    if ($Quiet) { $arguments += '/S' }
    if ($RemoveData) { $arguments += '/REMOVEDATA' }
} else {
    $build = @('-NoProfile', '-File', (Join-Path $PSScriptRoot 'Build-Setup.ps1'))
    if ($NoBuild) { $build += '-NoBuild' }
    pwsh @build
    if ($LASTEXITCODE) { throw "Building Setup failed ($LASTEXITCODE)." }
    $setup = Join-Path (Split-Path -Parent $PSScriptRoot) 'artifacts\ExoBrowser-Setup.exe'
    $arguments = if ($Quiet) { @('/S', '/NOLAUNCH') } else { @() }
}
$start = @{ FilePath = $setup; PassThru = $true }
if ($arguments.Count) { $start.ArgumentList = $arguments }
if ($Uninstall) {
    # PowerShell 7 waits for the whole process tree, so an uninstall that moves to a temporary copy is waited for too.
    $process = Start-Process @start -Wait
} else {
    # The browser Setup opens when it is done belongs to that tree, so an install waits for Setup alone.
    $process = Start-Process @start
    $process.WaitForExit()
}
if ($process.ExitCode) { throw "Exo Browser Setup ended with $($process.ExitCode)." }
