# Complete the "frontend from source" pipeline on Windows:
#   prereqs -> release-dist build -> stage -> smoke -> write BUILD_INFO
#
# Usage:
#   .\scripts\windows\finish-frontend-from-source.ps1
#   .\scripts\windows\finish-frontend-from-source.ps1 -SkipBuild
#   .\scripts\windows\finish-frontend-from-source.ps1 -CheckOnly

[CmdletBinding()]
param(
    [switch]$SkipBuild,
    [switch]$CheckOnly,
    [switch]$SkipSmoke
)

$ErrorActionPreference = "Stop"
$RepoRoot = Resolve-Path (Join-Path $PSScriptRoot "..\..")
Set-Location $RepoRoot

function Write-Step {
    param([string]$Message)
    Write-Host ""
    Write-Host "==> $Message" -ForegroundColor Cyan
}

# --- PATH / toolchain ---
Write-Step "Toolchain"
$cargoHome = Join-Path $env:USERPROFILE ".cargo\bin"
if (Test-Path $cargoHome) {
    $env:Path = "$cargoHome;" + $env:Path
}
$protocDir = Join-Path $env:USERPROFILE ".local\protoc-29.3\bin"
if (Test-Path $protocDir) {
    $env:Path = "$protocDir;" + $env:Path
    if (-not $env:PROTOC) {
        $env:PROTOC = Join-Path $protocDir "protoc.exe"
    }
}

$missing = @()
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    $missing += "cargo/rustup"
}
if (-not $env:PROTOC -or -not (Test-Path -LiteralPath $env:PROTOC)) {
    if (-not (Get-Command protoc -ErrorAction SilentlyContinue)) {
        $missing += "protoc 29.3 (set PROTOC)"
    }
}
if ($missing.Count -gt 0) {
    throw "Missing prerequisites: $($missing -join ', ')"
}

Write-Host "cargo:  $((Get-Command cargo).Source)"
if ($env:PROTOC) {
    Write-Host "PROTOC: $env:PROTOC"
    & $env:PROTOC --version
}
else {
    $protocCmd = Get-Command protoc
    Write-Host "PROTOC: $($protocCmd.Source)"
    & protoc --version
}
$gitSha = git rev-parse --short HEAD 2>$null
Write-Host "git:    $gitSha"

# --- Build / stage ---
if ($CheckOnly) {
    Write-Step "cargo check -p xai-grok-pager-bin"
    & "$PSScriptRoot\build-frontend-release-dist.ps1" -CheckOnly
    exit $LASTEXITCODE
}

if (-not $SkipBuild) {
    Write-Step "Build release-dist frontend from source"
    & "$PSScriptRoot\build-frontend-release-dist.ps1"
    if ($LASTEXITCODE -ne 0) {
        exit $LASTEXITCODE
    }
}
else {
    Write-Step "Skip build - staging existing artifact"
    $built = Join-Path $RepoRoot "target\release-dist\xai-grok-pager.exe"
    if (-not (Test-Path -LiteralPath $built)) {
        throw "No target/release-dist/xai-grok-pager.exe - run without -SkipBuild"
    }
    $destDir = Join-Path $RepoRoot "dist\frontend"
    $dest = Join-Path $destDir "grok-frontend.exe"
    New-Item -ItemType Directory -Force -Path $destDir | Out-Null
    Copy-Item -LiteralPath $built -Destination $dest -Force
    $size = (Get-Item -LiteralPath $dest).Length
    Write-Host "Staged: $dest ($size bytes)"
}

# --- BUILD_INFO ---
Write-Step "Write dist/frontend/BUILD_INFO.txt"
$staged = Join-Path $RepoRoot "dist\frontend\grok-frontend.exe"
if (-not (Test-Path -LiteralPath $staged)) {
    throw "Staged frontend missing: $staged"
}
$verLine = (& $staged --version 2>&1 | Out-String).Trim()
$sizeBytes = (Get-Item -LiteralPath $staged).Length
$builtAt = [DateTime]::UtcNow.ToString("o")
$infoLines = @(
    "frontend-from-source = complete",
    "built_at_utc = $builtAt",
    "git_sha = $gitSha",
    "binary = $staged",
    "size_bytes = $sizeBytes",
    "version = $verLine",
    "profile = release-dist",
    "package = xai-grok-pager-bin",
    "backend_policy = official Windows headless (%USERPROFILE%\.grok\bin\grok.exe)"
)
$infoPath = Join-Path $RepoRoot "dist\frontend\BUILD_INFO.txt"
$infoLines | Set-Content -Path $infoPath -Encoding UTF8
$infoLines | ForEach-Object { Write-Host $_ }

# --- Smoke ---
if (-not $SkipSmoke) {
    Write-Step "Smoke frontend"
    & "$PSScriptRoot\smoke-frontend.ps1"
    if ($LASTEXITCODE -ne 0) {
        exit $LASTEXITCODE
    }
}

Write-Step "Frontend from source: DONE"
Write-Host "Launch:  .\scripts\windows\start-frontend.ps1" -ForegroundColor Green
Write-Host "Desktop: g ref.lnk -> dist\frontend\grok-frontend.exe" -ForegroundColor Green
Write-Host "Info:    dist\frontend\BUILD_INFO.txt" -ForegroundColor Green
