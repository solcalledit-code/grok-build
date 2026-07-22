# Smoke-test official Windows headless backend.

[CmdletBinding()]
param(
    [string]$Prompt = "Reply with exactly: OK",
    [int]$MaxTurns = 1
)

$ErrorActionPreference = "Stop"
. "$PSScriptRoot\Resolve-GrokBackend.ps1"

$info = Get-GrokBackendInfo
Write-Host "Path:    $($info.Path)"
Write-Host "Version: $($info.Version)"
Write-Host "Size:    $($info.Length) bytes"
Write-Host "--- headless -p ---"

$out = & $info.Path -p $Prompt --output-format plain --max-turns $MaxTurns 2>&1
Write-Host $out

if ($LASTEXITCODE -ne 0) {
    Write-Error "Headless smoke failed with exit $LASTEXITCODE"
    exit $LASTEXITCODE
}

Write-Host "OK: official headless backend responded." -ForegroundColor Green
