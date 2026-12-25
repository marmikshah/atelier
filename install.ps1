# Install atelier on Windows from a GitHub Release and connect it to your coding agents.
#
#   irm https://github.com/marmikshah/atelier/releases/latest/download/install.ps1 | iex
#
# Environment:
#   ATELIER_VERSION         release tag to install, e.g. v0.3.0 (default: latest)
#   ATELIER_INSTALL_DIR     install directory (default: $HOME\.local\bin)
#   ATELIER_NO_MODIFY_PATH  set to 1 to skip updating User PATH
#   ATELIER_NO_CONNECT      set to 1 to skip `atelier connect`
#   ATELIER_DOWNLOAD_URL    override base URL / local directory for mirrors & CI tests

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

function Fail([string]$Message) {
    [Console]::Error.WriteLine("atelier install: $Message")
    exit 1
}

function Fetch-Resource([string]$Base, [string]$Name, [string]$OutFile) {
    if ($Base.StartsWith('file://')) {
        $LocalDir = ([System.Uri]$Base).LocalPath
        $Src = Join-Path $LocalDir $Name
        if (-not (Test-Path -LiteralPath $Src)) {
            Fail "missing local release file $Src"
        }
        Copy-Item -LiteralPath $Src -Destination $OutFile -Force
    } elseif (Test-Path -LiteralPath $Base -PathType Container) {
        $Src = Join-Path $Base $Name
        if (-not (Test-Path -LiteralPath $Src)) {
            Fail "missing local release file $Src"
        }
        Copy-Item -LiteralPath $Src -Destination $OutFile -Force
    } else {
        [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
        $Url = "$($Base.TrimEnd('/'))/$Name"
        Invoke-WebRequest -Uri $Url -OutFile $OutFile -UseBasicParsing | Out-Null
    }
}

$Arch = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
if ($Arch -ne 'X64') {
    Fail "prebuilt Windows binaries currently target X64 (detected $Arch); use Docker or 'cargo install --git https://github.com/marmikshah/atelier atelier'"
}

$Target = 'x86_64-pc-windows-msvc'
$Archive = "atelier-$Target.zip"
$Repo = 'marmikshah/atelier'

$BaseUrl = if ($env:ATELIER_DOWNLOAD_URL) {
    $env:ATELIER_DOWNLOAD_URL
} elseif ($env:ATELIER_VERSION) {
    "https://github.com/$Repo/releases/download/$($env:ATELIER_VERSION)"
} else {
    "https://github.com/$Repo/releases/latest/download"
}

$InstallDir = if ($env:ATELIER_INSTALL_DIR) {
    $env:ATELIER_INSTALL_DIR
} else {
    Join-Path $HOME '.local\bin'
}

$WorkDir = Join-Path ([System.IO.Path]::GetTempPath()) ("atelier-install-" + [System.Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $WorkDir -Force | Out-Null

try {
    $ZipPath = Join-Path $WorkDir $Archive
    $SumsPath = Join-Path $WorkDir 'SHA256SUMS'

    Fetch-Resource -Base $BaseUrl -Name $Archive -OutFile $ZipPath
    Fetch-Resource -Base $BaseUrl -Name 'SHA256SUMS' -OutFile $SumsPath

    $Expected = $null
    foreach ($Line in Get-Content -LiteralPath $SumsPath) {
        $Trimmed = $Line.Trim()
        if (-not $Trimmed) { continue }
        $Parts = $Trimmed -split '\s+', 2
        if ($Parts.Length -eq 2 -and $Parts[1].TrimStart('*') -eq $Archive) {
            $Expected = $Parts[0].ToLowerInvariant()
            break
        }
    }
    if (-not $Expected) {
        Fail "archive $Archive was not listed in SHA256SUMS"
    }

    $Actual = (Get-FileHash -LiteralPath $ZipPath -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($Actual -ne $Expected) {
        Fail "SHA-256 mismatch for $Archive (expected $Expected, got $Actual)"
    }

    $ExtractDir = Join-Path $WorkDir 'unpack'
    Expand-Archive -LiteralPath $ZipPath -DestinationPath $ExtractDir -Force
    $StagedExe = Join-Path $ExtractDir 'atelier.exe'
    if (-not (Test-Path -LiteralPath $StagedExe)) {
        Fail "archive $Archive did not contain atelier.exe"
    }

    # Verify the new binary actually runs before replacing any existing installation.
    $VersionOut = & $StagedExe --version 2>&1
    if ($LASTEXITCODE -ne 0) {
        Fail "downloaded atelier.exe failed '--version' healthcheck ($VersionOut)"
    }

    New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
    $DestExe = Join-Path $InstallDir 'atelier.exe'
    $TempDest = Join-Path $InstallDir ("atelier.exe.new-" + [System.Guid]::NewGuid().ToString('N'))
    Copy-Item -LiteralPath $StagedExe -Destination $TempDest -Force
    Move-Item -LiteralPath $TempDest -Destination $DestExe -Force

    Write-Host "Installed $($VersionOut.Trim()) to $DestExe"

    if ($env:ATELIER_NO_MODIFY_PATH -ne '1') {
        $UserPath = [Environment]::GetEnvironmentVariable('Path', 'User')
        $Entries = if ($UserPath) { $UserPath -split ';' } else { @() }
        $Normalized = $InstallDir.TrimEnd('\')
        $AlreadyPresent = $false
        foreach ($Entry in $Entries) {
            if ($Entry.TrimEnd('\') -ieq $Normalized) {
                $AlreadyPresent = $true
                break
            }
        }
        if (-not $AlreadyPresent) {
            $NewPath = if ($UserPath) { "$UserPath;$InstallDir" } else { $InstallDir }
            [Environment]::SetEnvironmentVariable('Path', $NewPath, 'User')
            $env:Path = "$InstallDir;$env:Path"
            Write-Host "Added $InstallDir to your User PATH"
        }
    }

    if ($env:ATELIER_NO_CONNECT -ne '1') {
        # Older releases only support replacing registrations. Never fall back to that.
        $ConnectHelp = & $DestExe connect --help 2>&1
        if ($LASTEXITCODE -eq 0 -and ($ConnectHelp -match '--if-missing')) {
            & $DestExe connect --if-missing
            if ($LASTEXITCODE -ne 0) {
                Fail "atelier is installed, but connecting it failed. Fix the error above and run 'atelier connect --if-missing'."
            }
        } else {
            Write-Host "Skipped agent setup. This version's 'atelier connect' may replace existing registrations."
        }
    }
} finally {
    Remove-Item -LiteralPath $WorkDir -Recurse -Force -ErrorAction SilentlyContinue
}
