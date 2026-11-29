# Ariadne installer for Windows. macOS and Linux: install.sh.
#
#   irm https://raw.githubusercontent.com/rembrandtreyes/ariadne/main/install.ps1 | iex
#
# Downloads the release binary, checks it against the release's
# checksums.txt, puts it in $InstallDir and adds that directory to the
# user's PATH.
#
# Environment:
#   ARIADNE_VERSION        release to install, without the `v` (default: latest)
#   ARIADNE_INSTALL_DIR    where the binary goes
#                          (default %LOCALAPPDATA%\Programs\ariadne)
#   ARIADNE_DOWNLOAD_BASE  where the release files are: a URL, or a local
#                          directory holding them (used to try a release
#                          before it is published)

$ErrorActionPreference = 'Stop'

$Repo = 'rembrandtreyes/ariadne'
$Asset = 'ariadne-x86_64-pc-windows-msvc.zip'
$InstallDir = if ($env:ARIADNE_INSTALL_DIR) { $env:ARIADNE_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA 'Programs\ariadne' }

if ($env:PROCESSOR_ARCHITECTURE -notin @('AMD64', 'ARM64')) {
    throw "Unsupported architecture: $($env:PROCESSOR_ARCHITECTURE)"
}

$Version = $env:ARIADNE_VERSION
if (-not $Version -and -not $env:ARIADNE_DOWNLOAD_BASE) {
    $Latest = Invoke-RestMethod "https://api.github.com/repos/$Repo/releases/latest"
    $Version = $Latest.tag_name -replace '^v', ''
}
$Base = if ($env:ARIADNE_DOWNLOAD_BASE) { $env:ARIADNE_DOWNLOAD_BASE } else { "https://github.com/$Repo/releases/download/v$Version" }

function Get-ReleaseFile([string]$Name, [string]$Destination) {
    if ($Base -match '^https?://') {
        Invoke-WebRequest -Uri "$Base/$Name" -OutFile $Destination -UseBasicParsing
    } else {
        Copy-Item -Path (Join-Path $Base $Name) -Destination $Destination
    }
}

$Work = Join-Path ([System.IO.Path]::GetTempPath()) ("ariadne-" + [System.Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $Work | Out-Null
try {
    Write-Host 'Installing Ariadne...'
    $Zip = Join-Path $Work $Asset
    $Sums = Join-Path $Work 'checksums.txt'
    Get-ReleaseFile $Asset $Zip
    Get-ReleaseFile 'checksums.txt' $Sums

    $Line = Get-Content $Sums | Where-Object { $_ -match (' ' + [regex]::Escape($Asset) + '$') } | Select-Object -First 1
    if (-not $Line) { throw "checksums.txt does not list $Asset; refusing to install an unchecked binary." }
    $Wanted = ($Line -split '\s+')[0].ToLower()
    $Got = (Get-FileHash -Algorithm SHA256 $Zip).Hash.ToLower()
    if ($Wanted -ne $Got) { throw "Checksum mismatch for $Asset`n  expected: $Wanted`n  got:      $Got" }
    Write-Host "Checksum verified: $Asset"

    Expand-Archive -Path $Zip -DestinationPath $Work -Force
    New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
    Copy-Item -Path (Join-Path $Work 'ariadne.exe') -Destination (Join-Path $InstallDir 'ariadne.exe') -Force

    $UserPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    if (-not (($UserPath -split ';') -contains $InstallDir)) {
        [Environment]::SetEnvironmentVariable('Path', (($UserPath, $InstallDir) -ne '' -join ';'), 'User')
        Write-Host "Added $InstallDir to your PATH. Open a new terminal to use it."
    }

    Write-Host ''
    Write-Host "ariadne installed to $InstallDir\ariadne.exe"
    Write-Host ''
    Write-Host '  Next, in your project:'
    Write-Host '    ariadne install      # sets up your coding agent and builds the index'
} finally {
    Remove-Item -Recurse -Force $Work -ErrorAction SilentlyContinue
}
