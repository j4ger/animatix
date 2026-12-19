# One-line installer for Animatix CLI (`animatix.exe`) and LSP (`animatix-lsp.exe`) on Windows.
#
# Usage:
#   irm https://github.com/j4ger/animatix/releases/latest/download/install.ps1 | iex
#   .\install.ps1 [-Version vX.Y.Z | -Nightly] [-InstallDir DIR]
param(
    [string]$Version = "",
    [switch]$Nightly,
    [string]$InstallDir = $(if ($env:ANIMATIX_INSTALL_DIR) { $env:ANIMATIX_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA "Animatix\bin" })
)

$ErrorActionPreference = "Stop"

$Repo = if ($env:ANIMATIX_REPO) { $env:ANIMATIX_REPO } else { "j4ger/animatix" }
$Target = "x86_64-pc-windows-msvc"

if ([Environment]::Is64BitOperatingSystem -eq $false) {
    throw "Animatix requires 64-bit Windows (x86_64)."
}

if ($Nightly -and $Version) {
    throw "-Version and -Nightly cannot be used together."
}

if ($Version -and -not $Version.StartsWith("v")) {
    $Version = "v$Version"
}

$InstallDir = $InstallDir.TrimEnd("\", "/")

if ($env:ANIMATIX_INSTALL_BASE_URL) {
    $BaseUrl = $env:ANIMATIX_INSTALL_BASE_URL.TrimEnd("/")
    if ($Nightly) {
        $Label = "nightly"
    } elseif ($Version) {
        $Label = $Version
    } else {
        throw "-Version or -Nightly is required when ANIMATIX_INSTALL_BASE_URL is set."
    }
} elseif ($Nightly) {
    $Label = "nightly"
    $BaseUrl = "https://github.com/$Repo/releases/download/nightly"
} else {
    if (-not $Version) {
        $Release = Invoke-RestMethod -Uri "https://api.github.com/repos/$Repo/releases/latest" -Headers @{ "User-Agent" = "animatix-installer" }
        $Version = $Release.tag_name
        if (-not $Version) {
            throw "Failed to resolve latest release tag for $Repo."
        }
    }
    $Label = $Version
    $BaseUrl = "https://github.com/$Repo/releases/download/$Version"
}

$Archive = "animatix-$Label-$Target.zip"
$TmpDir = Join-Path ([System.IO.Path]::GetTempPath()) ("animatix-install-" + [System.Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $TmpDir -Force | Out-Null

try {
    Write-Host "Installing Animatix ($Label) for $Target..."
    $ArchivePath = Join-Path $TmpDir $Archive
    $SumsPath = Join-Path $TmpDir "SHA256SUMS.txt"

    Invoke-WebRequest -Uri "$BaseUrl/$Archive" -OutFile $ArchivePath -UseBasicParsing
    Invoke-WebRequest -Uri "$BaseUrl/SHA256SUMS.txt" -OutFile $SumsPath -UseBasicParsing

    $Expected = $null
    foreach ($Line in Get-Content -Path $SumsPath) {
        $Parts = $Line -split "\s+", 2
        if ($Parts.Count -eq 2 -and ($Parts[1].TrimStart("*") -eq $Archive)) {
            $Expected = $Parts[0].ToLowerInvariant()
            break
        }
    }
    if (-not $Expected) {
        throw "$Archive not found in SHA256SUMS.txt."
    }

    $Actual = (Get-FileHash -Path $ArchivePath -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($Actual -ne $Expected) {
        throw "SHA-256 mismatch for $Archive (expected $Expected, got $Actual)."
    }

    $ExtractDir = Join-Path $TmpDir "extract"
    Expand-Archive -Path $ArchivePath -DestinationPath $ExtractDir -Force
    New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null

    foreach ($Bin in @("animatix.exe", "animatix-lsp.exe")) {
        $Src = Join-Path $ExtractDir $Bin
        if (-not (Test-Path $Src)) {
            throw "Archive missing expected binary: $Bin"
        }
        $Dest = Join-Path $InstallDir $Bin
        $TmpDest = "$Dest.tmp"
        Copy-Item -Path $Src -Destination $TmpDest -Force
        Move-Item -Path $TmpDest -Destination $Dest -Force
    }

    $UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
    $Entries = if ($UserPath) { ($UserPath -split ";") | ForEach-Object { $_.TrimEnd("\", "/") } } else { @() }
    if ($Entries -notcontains $InstallDir) {
        $NewPath = if ($UserPath) { "$UserPath;$InstallDir" } else { $InstallDir }
        [Environment]::SetEnvironmentVariable("Path", $NewPath, "User")
        Write-Host "Added $InstallDir to your user PATH. Restart your terminal to use 'animatix'."
    }
    Write-Host "Installed animatix.exe and animatix-lsp.exe to $InstallDir"
} finally {
    Remove-Item -Path $TmpDir -Recurse -Force -ErrorAction SilentlyContinue
}
