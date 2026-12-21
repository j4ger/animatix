# Animatix CLI + LSP installer for Windows (PowerShell).
#
# Usage:
#   powershell -ExecutionPolicy ByPass -c "irm https://amx.j4ger.dev/install.ps1 | iex"
#
# Environment overrides:
#   $env:ANIMATIX_VERSION          Exact tag to install (e.g. v0.1.0 or nightly)
#   $env:ANIMATIX_CHANNEL          "stable" (default) or "nightly"
#   $env:ANIMATIX_INSTALL_DIR      Destination directory (default: %LOCALAPPDATA%\animatix\bin)
#   $env:ANIMATIX_NO_MODIFY_PATH   Set to "1" to skip User PATH modification
#   $env:ANIMATIX_RELEASE_BASE_URL Override base download URL (for mirrors/testing)
$ErrorActionPreference = "Stop"

$Repo = "j4ger/animatix"
$InstallDir = if ($env:ANIMATIX_INSTALL_DIR) { $env:ANIMATIX_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA "animatix\bin" }
$Channel = if ($env:ANIMATIX_CHANNEL) { $env:ANIMATIX_CHANNEL } else { "stable" }
$Version = $env:ANIMATIX_VERSION
$NoModifyPath = ($env:ANIMATIX_NO_MODIFY_PATH -eq "1")
$BaseUrl = $env:ANIMATIX_RELEASE_BASE_URL

function Write-Info($Message) {
    Write-Host "animatix: $Message"
}

function Resolve-Tag {
    if ($Version) {
        return $Version
    }
    if ($Channel -eq "nightly") {
        return "nightly"
    }
    $release = Invoke-RestMethod -Uri "https://api.github.com/repos/$Repo/releases/latest" -Headers @{ "User-Agent" = "animatix-installer" }
    if (-not $release.tag_name) {
        throw "Could not resolve latest release tag from GitHub. Set `$env:ANIMATIX_VERSION or `$env:ANIMATIX_CHANNEL='nightly'."
    }
    return $release.tag_name
}

function Get-ExpectedHash($SumsPath, $ArchiveName) {
    foreach ($line in Get-Content -Path $SumsPath) {
        $trimmed = $line.Trim()
        if (-not $trimmed) { continue }
        $parts = $trimmed -split '\s+', 2
        if ($parts.Length -eq 2) {
            $name = $parts[1].TrimStart('*')
            if ($name -eq $ArchiveName) {
                return $parts[0].ToLowerInvariant()
            }
        }
    }
    throw "Checksum for '$ArchiveName' was not found in SHA256SUMS.txt"
}

$arch = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString().ToLowerInvariant()
if ($arch -ne "x64") {
    Write-Warning "Native Windows builds currently target x86_64 (detected $arch); installing x86_64-pc-windows-msvc."
}
$Target = "x86_64-pc-windows-msvc"
$Tag = Resolve-Tag
$Archive = "animatix-$Tag-$Target.zip"
$DownloadRoot = if ($BaseUrl) { $BaseUrl.TrimEnd('/') } else { "https://github.com/$Repo/releases/download/$Tag" }

$TmpDir = Join-Path ([System.IO.Path]::GetTempPath()) ("animatix-install-" + [System.Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $TmpDir -Force | Out-Null

try {
    $ArchivePath = Join-Path $TmpDir $Archive
    $SumsPath = Join-Path $TmpDir "SHA256SUMS.txt"

    Write-Info "downloading $Archive ($Tag)..."
    Invoke-WebRequest -Uri "$DownloadRoot/$Archive" -OutFile $ArchivePath -UseBasicParsing
    Invoke-WebRequest -Uri "$DownloadRoot/SHA256SUMS.txt" -OutFile $SumsPath -UseBasicParsing

    Write-Info "verifying SHA-256 checksum..."
    $Expected = Get-ExpectedHash -SumsPath $SumsPath -ArchiveName $Archive
    $Actual = (Get-FileHash -Path $ArchivePath -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($Actual -ne $Expected) {
        throw "SHA-256 mismatch for '$Archive' (expected $Expected, got $Actual)"
    }

    $ExtractDir = Join-Path $TmpDir "extract"
    Expand-Archive -Path $ArchivePath -DestinationPath $ExtractDir -Force

    New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
    $installedAny = $false
    foreach ($bin in @("animatix.exe", "animatix-lsp.exe")) {
        $match = Get-ChildItem -Path $ExtractDir -Filter $bin -File -Recurse | Select-Object -First 1
        if ($match) {
            Copy-Item -Path $match.FullName -Destination (Join-Path $InstallDir $bin) -Force
            $installedAny = $true
        }
    }
    if (-not $installedAny) {
        throw "Archive '$Archive' did not contain animatix.exe"
    }

    Write-Info "installed to $InstallDir"
    $AnimatixExe = Join-Path $InstallDir "animatix.exe"
    if (Test-Path $AnimatixExe) {
        & $AnimatixExe --version
    }

    if (-not $NoModifyPath) {
        $userPath = [Environment]::GetEnvironmentVariable("Path", "User")
        $entries = if ($userPath) { $userPath -split ';' } else { @() }
        if ($entries -notcontains $InstallDir) {
            $newPath = if ($userPath) { "$userPath;$InstallDir" } else { $InstallDir }
            [Environment]::SetEnvironmentVariable("Path", $newPath, "User")
            Write-Info "added '$InstallDir' to User PATH (restart your terminal to pick it up)"
        }
    }

    if (-not (Get-Command ffmpeg -ErrorAction SilentlyContinue)) {
        Write-Info "tip: run 'animatix doctor --install' to download a managed FFmpeg binary for MP4/WebM export"
    }
}
finally {
    Remove-Item -Path $TmpDir -Recurse -Force -ErrorAction SilentlyContinue
}
