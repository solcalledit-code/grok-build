# Start official Windows Grok Build as shared headless leader backend.
# Frontends / ACP clients connect via the leader socket (~/.grok/leader.sock).

[CmdletBinding()]
param(
    [switch]$NoExitOnDisconnect = $true,
    [switch]$RelayOnDemand = $true,
    [string]$LeaderSocket = "",
    [switch]$Debug
)

$ErrorActionPreference = "Stop"
. "$PSScriptRoot\Resolve-GrokBackend.ps1"

$backend = Resolve-GrokBackend
Write-Host "Backend: $backend"
& $backend --version

$argsList = @("agent", "leader")
if ($NoExitOnDisconnect) { $argsList += "--no-exit-on-disconnect" }
if ($RelayOnDemand) { $argsList += "--relay-on-demand" }
if ($LeaderSocket) { $argsList += @("--leader-socket", $LeaderSocket) }
if ($Debug) { $argsList += "--debug" }

Write-Host "Starting leader: $backend $($argsList -join ' ')"
& $backend @argsList
