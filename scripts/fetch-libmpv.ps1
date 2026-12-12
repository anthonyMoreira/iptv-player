<#
.SYNOPSIS
    Downloads the latest Windows x64 libmpv-2.dll from zhongfly/mpv-winbuild releases
    and places it in the project root (and optionally into target/debug & target/release).
#>
param(
    [string]$OutDir = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
)

$ErrorActionPreference = "Stop"

$targetDll = Join-Path $OutDir "libmpv-2.dll"
if (Test-Path $targetDll) {
    Write-Host "libmpv-2.dll already exists at $targetDll"
    exit 0
}

$headers = @{ "User-Agent" = "iptv-player-fetch-libmpv" }
Write-Host "Querying latest zhongfly/mpv-winbuild release..."
$rel = Invoke-RestMethod -Uri "https://api.github.com/repos/zhongfly/mpv-winbuild/releases/latest" -Headers $headers -TimeoutSec 30

$asset = $rel.assets | Where-Object { $_.name -match "^mpv-dev-x86_64-\d{8}-git-.*\.7z$" } | Select-Object -First 1
if (-not $asset) {
    throw "Could not find mpv-dev-x86_64 .7z asset in release $($rel.tag_name)"
}

$tmpDir = Join-Path $env:TEMP ("libmpv-fetch-" + [Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $tmpDir -Force | Out-Null
$archive = Join-Path $tmpDir $asset.name

try {
    Write-Host "Downloading $($asset.name)..."
    Invoke-WebRequest -Uri $asset.browser_download_url -OutFile $archive -UseBasicParsing

    Write-Host "Extracting archive..."
    $extractDir = Join-Path $tmpDir "extracted"
    New-Item -ItemType Directory -Path $extractDir -Force | Out-Null

    # Windows 11 built-in tar supports .7z via libarchive; fall back to 7z if installed
    & tar -xf $archive -C $extractDir
    if ($LASTEXITCODE -ne 0) {
        $sevenZip = Get-Command 7z -ErrorAction SilentlyContinue
        if (-not $sevenZip -and (Test-Path "C:\Program Files\7-Zip\7z.exe")) {
            $sevenZip = "C:\Program Files\7-Zip\7z.exe"
        }
        if (-not $sevenZip) {
            throw "Failed to extract .7z with tar and 7z was not found."
        }
        & $sevenZip x $archive "-o$extractDir" -y | Out-Null
        if ($LASTEXITCODE -ne 0) { throw "7z extraction failed." }
    }

    $dll = Get-ChildItem -Path $extractDir -Recurse -Filter "libmpv-2.dll" | Select-Object -First 1
    if (-not $dll) {
        throw "libmpv-2.dll not found inside archive $($asset.name)"
    }

    Copy-Item -Path $dll.FullName -Destination $targetDll -Force
    Write-Host "Saved libmpv-2.dll ($([math]::Round($dll.Length / 1MB, 2)) MB) to $targetDll"
} finally {
    if (Test-Path $tmpDir) {
        Remove-Item -Path $tmpDir -Recurse -Force -ErrorAction SilentlyContinue
    }
}
