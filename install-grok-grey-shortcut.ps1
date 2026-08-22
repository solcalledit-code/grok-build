# Install/update the Grok Grey Cursor desktop shortcut.
# Does not touch the existing "Grok Grey (no chrome)" or "Grok Agent" shortcuts.
param(
    [string]$RepoRoot = $PSScriptRoot,
    [string]$Exe = "C:\t\gg-matfk\debug\xai-grok-pager.exe",
    [string]$ProfileName = "Grok Grey Cursor"
)

$ErrorActionPreference = "Stop"

$desktop = Join-Path $env:USERPROFILE "OneDrive\Desktop"
if (-not (Test-Path $desktop)) {
    $desktop = [Environment]::GetFolderPath("Desktop")
}

$repo = (Resolve-Path $RepoRoot).Path
$wrap = Join-Path $desktop ($ProfileName + ".cmd")
$cmdHost = if ($env:ComSpec) { $env:ComSpec } else { "C:\Windows\System32\cmd.exe" }
$launch = Join-Path $repo "launch-grok-grey.cmd"

if (-not (Test-Path $launch)) {
    throw "launch-grok-grey.cmd not found at $launch"
}

# Thin desktop wrapper - keeps Explorer WorkingDirectory simple.
$wrapLines = @(
    "@echo off"
    "REM Grok Grey desktop launcher - edge-hug UI, host scrollbar hidden."
    "REM Instant launch of last build; pass --rebuild to recompile first."
    ('cd /d "{0}"' -f $repo)
    'call "launch-grok-grey.cmd" %*'
)
Set-Content -Path $wrap -Value $wrapLines -Encoding ASCII

$ws = New-Object -ComObject WScript.Shell
$names = @($ProfileName)

foreach ($name in $names) {
    $lnkPath = Join-Path $desktop ($name + ".lnk")
    $s = $ws.CreateShortcut($lnkPath)
    # Host via cmd.exe so WorkingDirectory + icon apply reliably under Explorer.
    $s.TargetPath = $cmdHost
    # /d keeps the console from lingering; /c runs the wrapper and exits.
    # WindowStyle 7 = minimized (hides the brief cmd flash before wt opens).
    $s.Arguments = '/d /c ""' + $wrap + '""'
    $s.WorkingDirectory = $repo
    if (Test-Path $Exe) {
        $s.IconLocation = $Exe + ",0"
    }
    $s.WindowStyle = 7
    $s.Description = "Grok Grey + Cursor subscription (matfk) - isolated from desktop Grok Grey"
    $s.Save()
    Write-Host ("Updated " + $lnkPath)
}

Write-Host ("Updated " + $wrap)
