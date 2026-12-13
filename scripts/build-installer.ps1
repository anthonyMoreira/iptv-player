<#
.SYNOPSIS
    Builds the Windows x64 Inno Setup installer (dist/iptv-player-setup-windows-x86_64.exe).
#>
param(
    [switch]$SkipCargoBuild
)

$ErrorActionPreference = "Stop"
$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
Push-Location $repoRoot

try {
    # 1. Read version from Cargo.toml
    $cargoToml = Get-Content (Join-Path $repoRoot "Cargo.toml") -Raw
    if ($cargoToml -match '(?m)^version\s*=\s*"([^"]+)"') {
        $version = $Matches[1]
    } else {
        throw "Could not parse version from Cargo.toml"
    }
    Write-Host "Building installer for Lecteur IPTV d'Anthony v$version..."

    # 2. Ensure libmpv-2.dll and compat\vulkan-1.dll exist
    if (-not (Test-Path (Join-Path $repoRoot "libmpv-2.dll")) -or -not (Test-Path (Join-Path $repoRoot "compat\vulkan-1.dll"))) {
        & (Join-Path $PSScriptRoot "fetch-libmpv.ps1")
        if ($LASTEXITCODE -ne 0) { throw "fetch-libmpv.ps1 failed" }
    }

    # 3. Build release binary unless skipped (e.g. CI already built it)
    if (-not $SkipCargoBuild) {
        $env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
        cargo build --release
        if ($LASTEXITCODE -ne 0) { throw "cargo build --release failed" }
    }

    # 4. Locate Inno Setup Compiler (ISCC.exe)
    $iscc = Get-Command ISCC.exe -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source -ErrorAction SilentlyContinue
    if (-not $iscc) {
        foreach ($candidate in @(
            "C:\Program Files (x86)\Inno Setup 6\ISCC.exe",
            "C:\Program Files\Inno Setup 6\ISCC.exe",
            "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
        )) {
            if (Test-Path $candidate) {
                $iscc = $candidate
                break
            }
        }
    }
    if (-not $iscc) {
        throw "Inno Setup 6 (ISCC.exe) not found. Install it with: winget install -e --id JRSoftware.InnoSetup"
    }

    Write-Host "Using ISCC: $iscc"
    New-Item -ItemType Directory -Path (Join-Path $repoRoot "dist") -Force | Out-Null

    & $iscc "/DMyAppVersion=$version" (Join-Path $repoRoot "installer\iptv-player.iss")
    if ($LASTEXITCODE -ne 0) { throw "Inno Setup compilation failed with exit code $LASTEXITCODE" }

    $setupExe = Join-Path $repoRoot "dist\iptv-player-setup-windows-x86_64.exe"
    if (-not (Test-Path $setupExe)) {
        throw "Expected installer not found at $setupExe"
    }
    $sizeMb = [math]::Round((Get-Item $setupExe).Length / 1MB, 2)
    Write-Host "Installer created: $setupExe ($sizeMb MB)"
} finally {
    Pop-Location
}
