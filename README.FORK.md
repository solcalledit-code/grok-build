# Grok Build Fork — Windows Split Stack

Personal fork of [xai-org/grok-build](https://github.com/xai-org/grok-build) configured for an **optimal Windows split**:

| Layer | Binary | Source of truth |
|-------|--------|-----------------|
| **Backend** | Official Windows `grok.exe` (headless / ACP) | `%USERPROFILE%\.grok\bin\grok.exe` via `irm https://x.ai/cli/install.ps1 \| iex` |
| **Frontend** | Optimized ship build of `xai-grok-pager` | This fork: `cargo build -p xai-grok-pager-bin --profile release-dist` |

Upstream does **not** accept external contributions. This fork is for local architecture, scripts, and optional UI builds.

## Why this split

- Official Windows binaries are **release-dist** quality and continuously updated (`grok update`).
- Upstream README: *Windows source builds are best-effort and not currently tested* — so the **runtime agent backend stays official**.
- Frontend builds use the same **`release-dist`** profile xAI ships with (thin LTO, `codegen-units = 1`).

## Architecture

```
Optimized frontend (TUI binary from this fork)
        │
        │  ACP stdio  /  leader socket (~/.grok/leader.sock)
        ▼
Official Windows headless backend
  grok agent stdio | leader | -p | serve
```

## Remotes

```text
origin    https://github.com/solcalledit-code/grok-build.git   # this fork
upstream  https://github.com/xai-org/grok-build.git            # official
```

Sync:

```powershell
git fetch upstream
git merge upstream/main
```

## Official backend (required)

```powershell
# Install / update
irm https://x.ai/cli/install.ps1 | iex
grok --version
grok update --check

# Headless one-shot
grok -p "Explain this repo" --output-format plain

# ACP for IDE / custom clients
grok agent stdio

# Shared multi-client backend
grok agent leader --no-exit-on-disconnect --relay-on-demand
```

Launch helpers (this repo):

```powershell
.\scripts\windows\start-backend-leader.ps1
.\scripts\windows\start-backend-stdio.ps1
.\scripts\windows\smoke-backend.ps1
```

## Optimized frontend binary (from source) — **complete**

One-shot on Windows (prereqs → `release-dist` → stage → smoke):

```powershell
.\scripts\windows\finish-frontend-from-source.ps1
# re-stage + smoke only (skip ~30m LTO rebuild):
.\scripts\windows\finish-frontend-from-source.ps1 -SkipBuild
```

Requirements:

- Rust (see `rust-toolchain.toml`)
- [DotSlash](https://dotslash-cli.com) on `PATH` (Unix hermetic tools)
- **Windows:** real `protoc` 29.3 (win64) — set `PROTOC` to `protoc.exe`. Upstream `bin/protoc` is a DotSlash stub and is **not** a valid Win32 app.
- MSVC Build Tools (`x86_64-pc-windows-msvc`)

```powershell
# One-time Windows protoc (matches upstream DotSlash v29.3)
# Download protoc-29.3-win64.zip from protobuf releases → set:
#   $env:PROTOC = "$env:USERPROFILE\.local\protoc-29.3\bin\protoc.exe"

# Fast compile check
cargo check -p xai-grok-pager-bin

# Ship profile (optimal — same as xAI distribution)
cargo build -p xai-grok-pager-bin --profile release-dist

# Stage into dist/ (sets PROTOC if installed under ~/.local/protoc-29.3)
.\scripts\windows\build-frontend-release-dist.ps1
.\scripts\windows\smoke-frontend.ps1
```

Artifacts (after finish):

```text
dist/frontend/grok-frontend.exe   # release-dist pager
dist/frontend/BUILD_INFO.txt      # SHA, version, size
dist/frontend/README.md
dist/backend/README.md            # points at official grok.exe
```

Run staged frontend:

```powershell
.\scripts\windows\start-frontend.ps1
# Desktop shortcut: "g ref"
# or interactive official TUI still works:
grok
```

### If Windows source build fails

1. **Fallback A** — use official `grok.exe` as TUI frontend too; keep this fork for scripts/source.
2. **Fallback B** — build `release-dist` under **WSL2 Ubuntu** (supported host).
3. **Fallback C** — cross-build from Linux/macOS.

Backend remains the official Windows binary in all cases.

## Config notes

- Auth stays in `%USERPROFILE%\.grok\` (do not rebuild auth).
- Prefer not putting a self-built binary earlier on `PATH` than the official install if you want `grok update` / ACP children to keep using the official agent.
- Optional: set telemetry off in config/env if your channel supports it.

## Versions (snapshot)

| Item | Value |
|------|--------|
| Upstream tree | see `SOURCE_REV` |
| Official CLI (this machine) | `grok 0.2.111` stable |
| Frontend package | `xai-grok-pager-bin` → binary `xai-grok-pager` |

## License

Apache-2.0 first-party code — see `LICENSE` and `THIRD-PARTY-NOTICES`. Not an official xAI product.
