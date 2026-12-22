# Builds the UI and the Windows release binary.
[CmdletBinding()]
param()

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

# Runs one program and stops on a nonzero exit.
function Invoke-Step {
    param([string]$Program, [string[]]$Arguments)
    Write-Host "> $Program $($Arguments -join ' ')" -ForegroundColor Cyan
    & $Program @Arguments
    if ($LASTEXITCODE -ne 0) {
        throw "$Program $($Arguments -join ' ') failed with exit code $LASTEXITCODE."
    }
}

if ($env:OS -ne "Windows_NT") {
    throw "This script builds the Windows binary. Run it on Windows."
}
foreach ($tool in "node", "pnpm", "cargo") {
    if (-not (Get-Command $tool -ErrorAction SilentlyContinue)) {
        throw "$tool is not on PATH. See 'Build it yourself' in README.md."
    }
}

$repo = Split-Path -Parent $PSScriptRoot
$ui = "crates/chibipop-windows/ui"

Push-Location $repo
try {
    Invoke-Step pnpm @("--dir", $ui, "install", "--frozen-lockfile")
    Invoke-Step pnpm @("--dir", $ui, "check")
    Invoke-Step pnpm @("--dir", $ui, "build")
    foreach ($page in "index.html", "popup.html") {
        if (-not (Test-Path "$ui/dist/$page" -PathType Leaf)) {
            throw "The UI build did not produce $ui/dist/$page."
        }
    }

    Invoke-Step cargo @("build", "--release", "--locked", "-p", "chibipop-windows")

    $metadata = cargo metadata --no-deps --format-version 1 | ConvertFrom-Json
    $binary = Join-Path $metadata.target_directory "release\chibipop.exe"
    if (-not (Test-Path $binary -PathType Leaf)) {
        throw "Cargo did not produce $binary."
    }
    Write-Host "Built $binary" -ForegroundColor Green
}
finally {
    Pop-Location
}
