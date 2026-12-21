# Asks Exo Browser running from its app folder (and from the install before Setup) to close, the way its own close
# button does, so it saves its session first, and waits for it and for exo-agent.exe. A browser that won't close (a
# dialog is open, a form is half filled) is never forced: exit 1, and the engine says to close it. exo-agent.exe is a
# client of the browser; once the browser is gone one still running is ended. Copies running from anywhere else are
# left alone. ExoBrowser.nsi runs it with Windows PowerShell, browser-window.cs beside it.
param(
    [Parameter(Mandatory)][string]$AppDirectory,
    [string]$OldDirectory,
    [int]$SetupProcessId = 0,
    [int]$AskSeconds = 15,
    [int]$AgentSeconds = 5
)
$ErrorActionPreference = 'Stop'
$folders = @($AppDirectory, $OldDirectory) | Where-Object { $_ } | ForEach-Object { [IO.Path]::GetFullPath($_).TrimEnd('\') }

function Get-Ours([string]$Name) {
    @(Get-CimInstance Win32_Process -Filter "Name = '$Name'" | Where-Object {
        $_.ProcessId -ne $SetupProcessId -and $_.ExecutablePath -and
        ($folders -contains [IO.Path]::GetDirectoryName([IO.Path]::GetFullPath($_.ExecutablePath)))
    })
}

if (@(Get-Ours 'exo-browser.exe').Count -gt 0) {
    # Beside this script in the engine; one folder up (tools\) in the source.
    $helper = @((Join-Path $PSScriptRoot 'browser-window.cs'), (Join-Path (Split-Path -Parent $PSScriptRoot) 'browser-window.cs')) |
        Where-Object { [IO.File]::Exists($_) } | Select-Object -First 1
    if (-not ('ExoBrowserWindow' -as [type])) { Add-Type -Path $helper }
    foreach ($found in @(Get-Ours 'exo-browser.exe')) {
        try { [void][ExoBrowserWindow]::RequestClose((Get-Process -Id $found.ProcessId -ErrorAction Stop)) } catch {}
    }
    $deadline = [DateTime]::UtcNow.AddSeconds($AskSeconds)
    while (@(Get-Ours 'exo-browser.exe').Count -gt 0 -and [DateTime]::UtcNow -lt $deadline) { Start-Sleep -Milliseconds 200 }
    if (@(Get-Ours 'exo-browser.exe').Count -gt 0) { exit 1 }
}

$deadline = [DateTime]::UtcNow.AddSeconds($AgentSeconds)
while (@(Get-Ours 'exo-agent.exe').Count -gt 0 -and [DateTime]::UtcNow -lt $deadline) { Start-Sleep -Milliseconds 200 }
foreach ($agent in @(Get-Ours 'exo-agent.exe')) { Stop-Process -Id $agent.ProcessId -Force -ErrorAction SilentlyContinue }
Start-Sleep -Milliseconds 300
if (@(Get-Ours 'exo-agent.exe').Count -gt 0) { exit 1 }
exit 0
