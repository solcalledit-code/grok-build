# Resolves the official Windows Grok Build backend binary.
# Prefer the internal installer path; fall back to PATH.

function Resolve-GrokBackend {
    $candidates = @(
        (Join-Path $env:USERPROFILE ".grok\bin\grok.exe"),
        (Join-Path $env:USERPROFILE ".grok\bin\agent.exe")
    )
    foreach ($c in $candidates) {
        if (Test-Path -LiteralPath $c) {
            return (Resolve-Path -LiteralPath $c).Path
        }
    }
    $cmd = Get-Command grok -ErrorAction SilentlyContinue
    if ($cmd -and $cmd.Source) {
        return $cmd.Source
    }
    throw "Official grok backend not found. Install with: irm https://x.ai/cli/install.ps1 | iex"
}

function Get-GrokBackendInfo {
    $path = Resolve-GrokBackend
    $ver = & $path --version 2>&1 | Out-String
    [pscustomobject]@{
        Path    = $path
        Version = $ver.Trim()
        Length  = (Get-Item -LiteralPath $path).Length
    }
}
