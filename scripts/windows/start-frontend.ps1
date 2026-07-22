# Launch optimized staged frontend binary, falling back to official TUI.

[CmdletBinding()]
param(
    [Parameter(ValueFromRemainingArguments = $true)]
    [string[]]$FrontendArgs
)

$ErrorActionPreference = "Stop"
$RepoRoot = Resolve-Path (Join-Path $PSScriptRoot "..\..")
. "$PSScriptRoot\Resolve-GrokBackend.ps1"

$staged = Join-Path $RepoRoot "dist\frontend\grok-frontend.exe"
$releaseDist = Join-Path $RepoRoot "target\release-dist\xai-grok-pager.exe"

$exe = $null
if (Test-Path -LiteralPath $staged) {
    $exe = $staged
    Write-Host "Using staged optimized frontend: $exe" -ForegroundColor Green
}
elseif (Test-Path -LiteralPath $releaseDist) {
    $exe = $releaseDist
    Write-Host "Using release-dist artifact: $exe" -ForegroundColor Green
}
else {
    $exe = Resolve-GrokBackend
    Write-Host "No optimized frontend build found; using official binary as TUI: $exe" -ForegroundColor Yellow
    Write-Host "Build one with: .\scripts\windows\build-frontend-release-dist.ps1"
}

& $exe @FrontendArgs
exit $LASTEXITCODE
