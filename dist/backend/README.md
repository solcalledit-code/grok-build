# Official Windows headless backend

This directory intentionally does **not** vendor a binary.

## Use the official install

```powershell
# Install
irm https://x.ai/cli/install.ps1 | iex

# Path
%USERPROFILE%\.grok\bin\grok.exe
```

## Modes (headless / ACP)

| Command | Role |
|---------|------|
| `grok -p "..."` | Single-turn headless |
| `grok agent stdio` | ACP over stdio (IDE / custom FE) |
| `grok agent leader` | Shared multi-client backend |
| `grok agent headless` | WebSocket relay headless |
| `grok agent serve` | Local WebSocket server |

## Scripts

From repo root:

```powershell
.\scripts\windows\smoke-backend.ps1
.\scripts\windows\start-backend-leader.ps1
.\scripts\windows\start-backend-stdio.ps1
```

## Policy

Prefer official Windows binaries for the **agent backend** (updated, tested).
Build optimized frontends from this fork with `--profile release-dist`.
