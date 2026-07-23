# Smoke-test optimized frontend built from source (staged or target/release-dist).

[CmdletBinding()]
param(
    [string]$Prompt = "Reply with exactly: FRONTEND_OK and nothing else.",
    [int]$MaxTurns = 5
)

$ErrorActionPreference = "Stop"
$RepoRoot = Resolve-Path (Join-Path $PSScriptRoot "..\..")

$candidates = @(
    (Join-Path $RepoRoot "dist\frontend\grok-frontend.exe"),
    (Join-Path $RepoRoot "target\release-dist\xai-grok-pager.exe")
)

$exe = $null
foreach ($c in $candidates) {
    if (Test-Path -LiteralPath $c) {
        $exe = (Resolve-Path -LiteralPath $c).Path
        break
    }
}

if (-not $exe) {
    throw "No frontend binary found. Build with: .\scripts\windows\build-frontend-release-dist.ps1"
}

$item = Get-Item -LiteralPath $exe
Write-Host "Path:    $exe"
Write-Host "Size:    $($item.Length) bytes"
Write-Host "MTime:   $($item.LastWriteTime)"

$ver = & $exe --version 2>&1 | Out-String
Write-Host "Version: $($ver.Trim())"
Write-Host "--- headless -p ---"

$out = & $exe -p $Prompt --output-format plain --max-turns $MaxTurns 2>&1
Write-Host $out

if ($LASTEXITCODE -ne 0) {
    Write-Error "Frontend headless smoke failed with exit $LASTEXITCODE"
    exit $LASTEXITCODE
}

Write-Host "OK: frontend-from-source smoke passed." -ForegroundColor Green
