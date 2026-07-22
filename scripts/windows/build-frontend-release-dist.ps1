# Build optimized binary frontend (xAI shipping profile: release-dist).
# Stages to dist/frontend/grok-frontend.exe
#
# Upstream notes Windows source builds as best-effort. If this fails, use the
# official grok.exe as TUI frontend and keep the official binary as backend.

[CmdletBinding()]
param(
    [switch]$CheckOnly,
    [switch]$SkipStage
)

$ErrorActionPreference = "Stop"
$RepoRoot = Resolve-Path (Join-Path $PSScriptRoot "..\..")
Set-Location $RepoRoot

Write-Host "Repo: $RepoRoot" -ForegroundColor Cyan

# Ensure DotSlash is available (hermetic bin/protoc on Unix).
$ds = Get-Command dotslash -ErrorAction SilentlyContinue
if (-not $ds) {
    Write-Warning "dotslash not on PATH. Install: cargo install dotslash"
}

# Windows: DotSlash bin/protoc is not a Win32 app. Prefer PROTOC env or a local install.
if (-not $env:PROTOC) {
    $winProtoc = Join-Path $env:USERPROFILE ".local\protoc-29.3\bin\protoc.exe"
    if (Test-Path -LiteralPath $winProtoc) {
        $env:PROTOC = $winProtoc
        Write-Host "Using PROTOC=$env:PROTOC"
    }
    else {
        $onPath = Get-Command protoc -ErrorAction SilentlyContinue
        if ($onPath) {
            $env:PROTOC = $onPath.Source
            Write-Host "Using PROTOC from PATH: $env:PROTOC"
        }
        else {
            Write-Warning "No Windows protoc found. Install v29.3 win64 and set PROTOC. DotSlash bin/protoc will fail on Windows (os error 193)."
        }
    }
}
else {
    Write-Host "Using PROTOC=$env:PROTOC"
}

if ($CheckOnly) {
    Write-Host "cargo check -p xai-grok-pager-bin"
    cargo check -p xai-grok-pager-bin
    exit $LASTEXITCODE
}

Write-Host "Building optimized frontend: cargo build -p xai-grok-pager-bin --profile release-dist" -ForegroundColor Cyan
cargo build -p xai-grok-pager-bin --profile release-dist
if ($LASTEXITCODE -ne 0) {
    Write-Error @"
release-dist build failed (exit $LASTEXITCODE).

Fallbacks:
  A) Use official frontend:  grok
  B) Build under WSL2 Ubuntu (supported host)
  C) Keep scripts; backend still works via official grok.exe
"@
    exit $LASTEXITCODE
}

$built = Join-Path $RepoRoot "target\release-dist\xai-grok-pager.exe"
if (-not (Test-Path $built)) {
    # Some toolchains emit without .exe in path resolution edge cases
    $alt = Join-Path $RepoRoot "target\release-dist\xai-grok-pager"
    if (Test-Path $alt) { $built = $alt }
    else { throw "Build succeeded but artifact not found under target/release-dist/" }
}

if (-not $SkipStage) {
    $destDir = Join-Path $RepoRoot "dist\frontend"
    $dest = Join-Path $destDir "grok-frontend.exe"
    New-Item -ItemType Directory -Force -Path $destDir | Out-Null
    Copy-Item -LiteralPath $built -Destination $dest -Force
    Write-Host "Staged: $dest" -ForegroundColor Green
    Write-Host "Size:   $((Get-Item $dest).Length) bytes"
}

Write-Host "Done." -ForegroundColor Green
