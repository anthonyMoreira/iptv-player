<#
.SYNOPSIS
    Downloads the latest Windows x64 libmpv-2.dll (baseline x86_64, non-AVX2/v3) from
    zhongfly/mpv-winbuild releases AND the official LunarG Khronos Vulkan Loader
    (compat\vulkan-1.dll) so libmpv-2.dll loads reliably on older Windows GPUs/drivers
    that lack Vulkan 1.1 (vkGetPhysicalDeviceProperties2).
#>
param(
    [string]$OutDir = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
)

$ErrorActionPreference = "Stop"

$headers = @{ "User-Agent" = "iptv-player-fetch-libmpv" }

function Extract-SevenZip {
    param([string]$ArchivePath, [string]$DestDir)
    & tar -xf $ArchivePath -C $DestDir
    if ($LASTEXITCODE -ne 0) {
        $sevenZip = Get-Command 7z -ErrorAction SilentlyContinue
        if (-not $sevenZip -and (Test-Path "C:\Program Files\7-Zip\7z.exe")) {
            $sevenZip = "C:\Program Files\7-Zip\7z.exe"
        }
        if (-not $sevenZip) {
            throw "Failed to extract .7z with tar and 7z was not found."
        }
        & $sevenZip x $ArchivePath "-o$DestDir" -y | Out-Null
        if ($LASTEXITCODE -ne 0) { throw "7z extraction failed." }
    }
}

# ---------------------------------------------------------------------------
# 1. Fetch baseline x86_64 libmpv-2.dll (explicitly NOT -v3/AVX2)
# ---------------------------------------------------------------------------
$targetDll = Join-Path $OutDir "libmpv-2.dll"
if (Test-Path $targetDll) {
    Write-Host "libmpv-2.dll already exists at $targetDll"
} else {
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
        Extract-SevenZip -ArchivePath $archive -DestDir $extractDir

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
}

# ---------------------------------------------------------------------------
# 2. Fetch official Khronos/LunarG Vulkan Loader (compat\vulkan-1.dll)
#    Needed on older Windows PCs where System32\vulkan-1.dll is missing or
#    predates Vulkan 1.1 (e.g. 1.0.26.0 missing vkGetPhysicalDeviceProperties2).
# ---------------------------------------------------------------------------
$compatDir = Join-Path $OutDir "compat"
$targetVk = Join-Path $compatDir "vulkan-1.dll"
if (Test-Path $targetVk) {
    Write-Host "compat\vulkan-1.dll already exists at $targetVk"
} else {
    Write-Host "Querying latest LunarG Vulkan Runtime Components..."
    $manifest = Invoke-RestMethod -Uri "https://vulkan.lunarg.com/sdk/files.json" -Headers $headers -TimeoutSec 30

    $picked = $null
    foreach ($prop in $manifest.windows.PSObject.Properties) {
        $ver = $prop.Name
        $rtZip = $prop.Value.files | Where-Object {
            $_.name -eq "Runtime zip" -and $_.file_name -match "Components\.zip$"
        } | Select-Object -First 1
        if ($rtZip) {
            $picked = [PSCustomObject]@{ Version = $ver; FileName = $rtZip.file_name }
            break
        }
    }
    if (-not $picked) {
        throw "Could not find LunarG Vulkan Runtime zip in https://vulkan.lunarg.com/sdk/files.json"
    }

    $vkUrl = "https://sdk.lunarg.com/sdk/download/$($picked.Version)/windows/$($picked.FileName)"
    $tmpVk = Join-Path $env:TEMP ("vulkan-loader-fetch-" + [Guid]::NewGuid().ToString("N"))
    New-Item -ItemType Directory -Path $tmpVk -Force | Out-Null
    $vkZip = Join-Path $tmpVk $picked.FileName

    try {
        Write-Host "Downloading $($picked.FileName) ($($picked.Version))..."
        Invoke-WebRequest -Uri $vkUrl -OutFile $vkZip -UseBasicParsing

        $extractVk = Join-Path $tmpVk "extracted"
        Expand-Archive -Path $vkZip -DestinationPath $extractVk -Force

        $vkDll = Get-ChildItem -Path $extractVk -Recurse -Filter "vulkan-1.dll" |
            Where-Object { $_.DirectoryName -match "[\\/]x64$" } |
            Select-Object -First 1
        if (-not $vkDll) {
            throw "x64\vulkan-1.dll not found inside $($picked.FileName)"
        }

        New-Item -ItemType Directory -Path $compatDir -Force | Out-Null
        Copy-Item -Path $vkDll.FullName -Destination $targetVk -Force
        Write-Host "Saved compat\vulkan-1.dll ($([math]::Round($vkDll.Length / 1MB, 2)) MB, v$($vkDll.VersionInfo.FileVersion)) to $targetVk"
    } finally {
        if (Test-Path $tmpVk) {
            Remove-Item -Path $tmpVk -Recurse -Force -ErrorAction SilentlyContinue
        }
    }
}
