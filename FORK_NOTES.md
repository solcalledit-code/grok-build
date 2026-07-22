# Fork notes

## Identity

| | |
|--|--|
| Fork | https://github.com/solcalledit-code/grok-build |
| Upstream | https://github.com/xai-org/grok-build |
| Local path | `g ref/grok-build` |
| Branch | `fork/windows-split-stack` |

## Snapshot

| Field | Value |
|-------|--------|
| `SOURCE_REV` (monorepo) | see file `SOURCE_REV` |
| Git `HEAD` at setup | `a5727c5` (Synced from monorepo) |
| Official Windows CLI | `0.2.111` stable (`94172f2aa4`) |
| Official binary path | `%USERPROFILE%\.grok\bin\grok.exe` |

## Architecture decision

- **Backend:** official Windows headless (`agent stdio` / `leader` / `-p`) — not self-built on Windows.
- **Frontend:** optimized `release-dist` build of `xai-grok-pager-bin` when the Windows toolchain can produce it.
- **Protocol:** ACP stdio + optional leader socket.

## Sync

```powershell
git fetch upstream
git merge upstream/main
```
