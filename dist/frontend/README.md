# Optimized frontend (from source)

Status: **complete** when `grok-frontend.exe` and `BUILD_INFO.txt` exist.

| File | Role |
|------|------|
| `grok-frontend.exe` | `cargo build -p xai-grok-pager-bin --profile release-dist` staged here |
| `BUILD_INFO.txt` | Version, size, git SHA, build time (written by finish script) |
| `.gitkeep` | Keeps folder in git; `.exe` is gitignored |

## One-shot (build + stage + smoke)

```powershell
cd ...\g ref\grok-build
.\scripts\windows\finish-frontend-from-source.ps1
```

Already built, only re-stage + smoke:

```powershell
.\scripts\windows\finish-frontend-from-source.ps1 -SkipBuild
```

## Manual steps

```powershell
# Requires Windows protoc 29.3:
#   $env:PROTOC = "$env:USERPROFILE\.local\protoc-29.3\bin\protoc.exe"

.\scripts\windows\build-frontend-release-dist.ps1
.\scripts\windows\smoke-frontend.ps1
.\scripts\windows\start-frontend.ps1
```

## Desktop

Shortcut **g ref** on the Desktop targets this `grok-frontend.exe`.

## Backend policy

Agent backend for production updates remains the **official** install:

`%USERPROFILE%\.grok\bin\grok.exe` (`grok agent stdio` / `leader` / `-p`).
