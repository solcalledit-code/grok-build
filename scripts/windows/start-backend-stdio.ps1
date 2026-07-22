# Start official Windows Grok Build in ACP stdio mode (headless agent).
# Use as child process for IDE extensions or custom binary frontends.

[CmdletBinding()]
param(
    [string]$LeaderSocket = "",
    [switch]$Debug
)

$ErrorActionPreference = "Stop"
. "$PSScriptRoot\Resolve-GrokBackend.ps1"

$backend = Resolve-GrokBackend
Write-Host "Backend: $backend" -ForegroundColor Cyan
& $backend --version

$argsList = @("agent", "stdio")
if ($LeaderSocket) { $argsList += @("--leader-socket", $LeaderSocket) }
if ($Debug) { $argsList += "--debug" }

Write-Host "Starting ACP stdio backend (reads stdin)..." -ForegroundColor Cyan
& $backend @argsList
