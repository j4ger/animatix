# One-line installer for Animatix CLI (`animatix.exe`) and LSP (`animatix-lsp.exe`) on Windows.
#
# Usage:
#   irm https://amx.j4ger.dev/install.ps1 | iex
#   irm https://github.com/j4ger/animatix/releases/latest/download/install.ps1 | iex
#   .\install.ps1 [-Version vX.Y.Z | -Nightly] [-InstallDir DIR] [-NoModifyPath]
#
# Environment overrides:
#   $env:ANIMATIX_INSTALL_DIR       Destination directory (default: %LOCALAPPDATA%\animatix\bin)
#   $env:ANIMATIX_VERSION           Exact tag to install (e.g. v0.1.0 or nightly)
#   $env:ANIMATIX_CHANNEL           "stable" (default) or "nightly"
#   $env:ANIMATIX_NO_MODIFY_PATH    Set to "1" to skip User PATH modification
#   $env:ANIMATIX_INSTALL_BASE_URL  Override release download base URL (also ANIMATIX_RELEASE_BASE_URL)
#   $env:ANIMATIX_REPO              GitHub owner/repo (default: j4ger/animatix)
param(
    [string]$Version = $(if ($env:ANIMATIX_VERSION) { $env:ANIMATIX_VERSION } else { "" }),
    [switch]$Nightly,
    [switch]$NoModifyPath,
    [string]$InstallDir = $(if ($env:ANIMATIX_INSTALL_DIR) { $env:ANIMATIX_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA "animatix\bin" })
)

$ErrorActionPreference = "Stop"

$Repo = if ($env:ANIMATIX_REPO) { $env:ANIMATIX_REPO } else { "j4ger/animatix" }
$GitHubUrl = (if ($env:ANIMATIX_GITHUB_URL) { $env:ANIMATIX_GITHUB_URL } else { "https://github.com" }).TrimEnd("/")
$GitHubApiUrl = (if ($env:ANIMATIX_GITHUB_API_URL) { $env:ANIMATIX_GITHUB_API_URL } else { "https://api.github.com" }).TrimEnd("/")
$Target = "x86_64-pc-windows-msvc"
$SkipPath = $NoModifyPath -or ($env:ANIMATIX_NO_MODIFY_PATH -eq "1")
$BaseUrlOverride = if ($env:ANIMATIX_INSTALL_BASE_URL) { $env:ANIMATIX_INSTALL_BASE_URL } else { $env:ANIMATIX_RELEASE_BASE_URL }
$IsNightly = [bool]$Nightly -or ($env:ANIMATIX_CHANNEL -eq "nightly") -or ($Version -eq "nightly")
if ($Version -eq "nightly") {
    $Version = ""
}
$ExplicitVersion = [bool]$Version

function Write-Info($Message) {
    Write-Host "animatix: $Message"
}

function Write-Note($Message) {
    [Console]::Error.WriteLine("animatix: note: $Message")
}

function Resolve-LatestReleaseTag {
    # Fast path: resolve GitHub's HTTP 302 redirect via HttpWebRequest (compatible
    # across Windows PowerShell 5.1 and PowerShell 7+ without api.github.com rate limits).
    # When zero stable releases exist, GitHub redirects to `/releases` (no `/releases/tag/v*`).
    $Resp = $null
    try {
        $Req = [System.Net.HttpWebRequest]::Create("$GitHubUrl/$Repo/releases/latest")
        $Req.Method = "HEAD"
        $Req.AllowAutoRedirect = $false
        $Req.UserAgent = "animatix-installer"
        $Req.Timeout = 15000
        try {
            $Resp = [System.Net.HttpWebResponse]$Req.GetResponse()
        } catch [System.Net.WebException] {
            $Resp = [System.Net.HttpWebResponse]$_.Exception.Response
        }
        if ($Resp) {
            $Location = [string]$Resp.Headers["Location"]
            if ($Location -match '/releases/tag/(v[^/?#\s]+)') {
                return [string]$Matches[1]
            }
        }
    } catch {
        # Fall through to GitHub REST API below.
    } finally {
        if ($Resp) {
            $Resp.Close()
        }
    }

    try {
        $Release = Invoke-RestMethod -Uri "$GitHubApiUrl/repos/$Repo/releases/latest" -Headers @{ "User-Agent" = "animatix-installer" }
        if ($Release -and $Release.tag_name) {
            return [string]$Release.tag_name
        }
    } catch {
        return ""
    }
    return ""
}

if ([Environment]::Is64BitOperatingSystem -eq $false) {
    throw "Animatix requires 64-bit Windows."
}

$Arch = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString().ToLowerInvariant()
if ($Arch -ne "x64") {
    Write-Warning "Native Windows builds currently target x86_64 (detected $Arch); installing $Target."
}

if ($IsNightly -and $Version) {
    throw "-Version and -Nightly cannot be used together."
}

if ($Version -and -not $Version.StartsWith("v")) {
    $Version = "v$Version"
}

$InstallDir = $InstallDir.TrimEnd("\", "/")
$TmpDir = Join-Path ([System.IO.Path]::GetTempPath()) ("animatix-install-" + [System.Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $TmpDir -Force | Out-Null

try {
    $SumsPath = Join-Path $TmpDir "SHA256SUMS.txt"
    $SumsFetched = $false

    if ($BaseUrlOverride) {
        $BaseUrl = $BaseUrlOverride.TrimEnd("/")
        if ($IsNightly) {
            $Label = "nightly"
        } elseif ($Version) {
            $Label = $Version
        } else {
            throw "-Version or -Nightly is required when ANIMATIX_INSTALL_BASE_URL is set."
        }
    } elseif ($IsNightly) {
        $Label = "nightly"
        $BaseUrl = "$GitHubUrl/$Repo/releases/download/nightly"
    } elseif ($ExplicitVersion) {
        $Label = $Version
        $BaseUrl = "$GitHubUrl/$Repo/releases/download/$Version"
    } else {
        $LatestTag = Resolve-LatestReleaseTag

        if ($LatestTag -and $LatestTag.StartsWith("v")) {
            $CandidateUrl = "$GitHubUrl/$Repo/releases/download/$LatestTag"
            try {
                Invoke-WebRequest -Uri "$CandidateUrl/SHA256SUMS.txt" -OutFile $SumsPath -UseBasicParsing
                $Label = $LatestTag
                $BaseUrl = $CandidateUrl
                $SumsFetched = $true
            } catch {
                Write-Note "release '$LatestTag' has no SHA256SUMS.txt; falling back to rolling 'nightly' channel"
                $Label = "nightly"
                $BaseUrl = "$GitHubUrl/$Repo/releases/download/nightly"
            }
        } else {
            $ShownTag = if ($LatestTag) { $LatestTag } else { "none" }
            Write-Note "no stable v* release published yet (latest=$ShownTag); falling back to rolling 'nightly' channel"
            $Label = "nightly"
            $BaseUrl = "$GitHubUrl/$Repo/releases/download/nightly"
        }
    }

    $Archive = "animatix-$Label-$Target.zip"
    Write-Info "installing Animatix ($Label) for $Target..."
    $ArchivePath = Join-Path $TmpDir $Archive
    $ReleaseTagUrl = "$GitHubUrl/$Repo/releases/tag/$Label"

    if (-not $SumsFetched) {
        try {
            Invoke-WebRequest -Uri "$BaseUrl/SHA256SUMS.txt" -OutFile $SumsPath -UseBasicParsing
        } catch {
            throw "Failed to download SHA256SUMS.txt from $BaseUrl (see $ReleaseTagUrl)."
        }
    }

    $Expected = $null
    foreach ($Line in Get-Content -Path $SumsPath) {
        $Trimmed = $Line.Trim()
        if (-not $Trimmed) { continue }
        $Parts = $Trimmed -split "\s+", 2
        if ($Parts.Count -eq 2 -and ($Parts[1].TrimStart("*") -eq $Archive)) {
            $Expected = $Parts[0].ToLowerInvariant()
            break
        }
    }
    if (-not $Expected) {
        throw "Prebuilt archive '$Archive' is not available in release '$Label' for target '$Target' (see $ReleaseTagUrl)."
    }

    try {
        Invoke-WebRequest -Uri "$BaseUrl/$Archive" -OutFile $ArchivePath -UseBasicParsing
    } catch {
        throw "Failed to download '$Archive' from $BaseUrl (see $ReleaseTagUrl)."
    }

    $Actual = (Get-FileHash -Path $ArchivePath -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($Actual -ne $Expected) {
        throw "SHA-256 mismatch for $Archive (expected $Expected, got $Actual)."
    }

    $ExtractDir = Join-Path $TmpDir "extract"
    Expand-Archive -Path $ArchivePath -DestinationPath $ExtractDir -Force
    New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null

    foreach ($Bin in @("animatix.exe", "animatix-lsp.exe")) {
        $Match = Get-ChildItem -Path $ExtractDir -Filter $Bin -File -Recurse | Select-Object -First 1
        if (-not $Match) {
            throw "Archive missing expected binary: $Bin"
        }
        $Dest = Join-Path $InstallDir $Bin
        $TmpDest = "$Dest.tmp"
        Copy-Item -Path $Match.FullName -Destination $TmpDest -Force
        Move-Item -Path $TmpDest -Destination $Dest -Force
    }

    Write-Info "installed animatix.exe and animatix-lsp.exe to $InstallDir"
    $AnimatixExe = Join-Path $InstallDir "animatix.exe"
    if (Test-Path $AnimatixExe) {
        & $AnimatixExe --version
    }

    if (-not $SkipPath) {
        $UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
        $Entries = if ($UserPath) { ($UserPath -split ";") | ForEach-Object { $_.TrimEnd("\", "/") } } else { @() }
        $AlreadyPresent = $Entries | Where-Object { $_.Equals($InstallDir, [System.StringComparison]::OrdinalIgnoreCase) }
        if (-not $AlreadyPresent) {
            $NewPath = if ($UserPath) { "$UserPath;$InstallDir" } else { $InstallDir }
            [Environment]::SetEnvironmentVariable("Path", $NewPath, "User")
            Write-Info "added '$InstallDir' to your User PATH (restart your terminal to use 'animatix')"
        }
    }

    if (-not (Get-Command ffmpeg -ErrorAction SilentlyContinue)) {
        Write-Info "tip: run 'animatix doctor --install' to download a managed FFmpeg binary for MP4/WebM/MOV export"
    }
    Write-Info "tip: run 'animatix skills install --global' (or 'animatix init my-project --skills') to enable AI Agent Skills"
} finally {
    Remove-Item -Path $TmpDir -Recurse -Force -ErrorAction SilentlyContinue
}
