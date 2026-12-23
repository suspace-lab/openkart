param(
    [string]$Version = $env:OPENKART_VERSION,
    [string]$InstallDir = $env:OPENKART_INSTALL_DIR,
    [string]$BaseUrl = ''
)

$ErrorActionPreference = 'Stop'

function Stop-Installer([string]$Message) {
    throw "OpenKart installer: $Message"
}

if ([Environment]::OSVersion.Platform -ne [PlatformID]::Win32NT) {
    Stop-Installer 'this installer supports Windows x64 only.'
}

$architecture = $env:PROCESSOR_ARCHITECTURE
if ($env:PROCESSOR_ARCHITEW6432) {
    $architecture = $env:PROCESSOR_ARCHITEW6432
}
if ($architecture -ne 'AMD64') {
    Stop-Installer "unsupported CPU architecture: $architecture (supported: Windows x64)."
}

if ([string]::IsNullOrWhiteSpace($InstallDir)) {
    if ([string]::IsNullOrWhiteSpace($env:LOCALAPPDATA)) {
        Stop-Installer 'LOCALAPPDATA is not set; pass -InstallDir.'
    }
    $InstallDir = Join-Path $env:LOCALAPPDATA 'OpenKart\bin'
}

function Get-LatestReleaseTag {
    $releases = 'https://github.com/suspace-lab/openkart/releases'
    $hint = 'set OPENKART_VERSION or pass -Version.'
    try {
        $latest = Invoke-RestMethod -UseBasicParsing -TimeoutSec 15 -UserAgent 'OpenKart installer' `
            -Uri 'https://api.github.com/repos/suspace-lab/openkart/releases/latest' `
            -Headers @{ 'Accept' = 'application/vnd.github+json' }
        if ($latest.tag_name) {
            return [string]$latest.tag_name
        }
    }
    catch {
        Write-Verbose "GitHub API unavailable: $($_.Exception.Message)"
    }

    # Inspect just the first redirect, including on Windows PowerShell 5.1.
    $request = [Net.WebRequest]::Create("$releases/latest")
    $request.AllowAutoRedirect = $false
    $request.Timeout = 15000
    try {
        $response = $request.GetResponse()
    }
    catch {
        Stop-Installer "GitHub API and release page unavailable: $($_.Exception.Message) $hint"
    }
    try {
        $status = [int]$response.StatusCode
        $location = [string]$response.Headers['Location']
    }
    finally {
        $response.Close()
    }
    if ($status -notin 301, 302, 303, 307, 308) {
        Stop-Installer "GitHub API returned no tag and releases/latest returned HTTP $status; $hint"
    }
    if ($location -in $releases, "$releases/") {
        Stop-Installer "no stable GitHub release found; $hint"
    }
    $prefix = "$releases/tag/"
    if (-not $location.StartsWith($prefix, [StringComparison]::Ordinal) -or $location.Length -eq $prefix.Length) {
        Stop-Installer "unexpected GitHub releases/latest redirect; $hint"
    }
    return $location.Substring($prefix.Length)
}

[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
if ([string]::IsNullOrWhiteSpace($Version)) {
    $Version = Get-LatestReleaseTag
}
if ($Version -in '.', '..' -or $Version -cnotmatch '\A[A-Za-z0-9._-]+\z') {
    Stop-Installer "invalid release tag: $Version"
}

$archiveName = "openkart-$Version-x86_64-pc-windows-msvc.zip"
if ([string]::IsNullOrWhiteSpace($BaseUrl)) {
    $BaseUrl = "https://github.com/suspace-lab/openkart/releases/download/$Version"
}
$BaseUrl = $BaseUrl.TrimEnd('/')
$manifestPath = Join-Path ([IO.Path]::GetTempPath()) ("openkart-sums-" + [guid]::NewGuid().ToString('N') + '.txt')
$archivePath = Join-Path ([IO.Path]::GetTempPath()) ("openkart-" + [guid]::NewGuid().ToString('N') + '.zip')
$extractDir = Join-Path ([IO.Path]::GetTempPath()) ("openkart-extract-" + [guid]::NewGuid().ToString('N'))
$stagedPath = $null

try {
    try {
        Invoke-WebRequest -Uri "$BaseUrl/SHA256SUMS.txt" -OutFile $manifestPath -UseBasicParsing
        Invoke-WebRequest -Uri "$BaseUrl/$archiveName" -OutFile $archivePath -UseBasicParsing
    }
    catch {
        Stop-Installer "could not download release assets: $($_.Exception.Message)"
    }

    $manifest = [IO.File]::ReadAllText($manifestPath)
    $escapedName = [regex]::Escape($archiveName)
    $hashMatches = [regex]::Matches($manifest, "(?m)^([0-9A-Fa-f]{64})  $escapedName\r?$")
    if ($hashMatches.Count -ne 1) {
        Stop-Installer "SHA256SUMS.txt has no unique valid entry for $archiveName"
    }
    $expectedHash = $hashMatches[0].Groups[1].Value.ToLowerInvariant()
    $actualHash = (Get-FileHash -LiteralPath $archivePath -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($actualHash -ne $expectedHash) {
        Stop-Installer "SHA-256 mismatch for $archiveName"
    }

    Expand-Archive -LiteralPath $archivePath -DestinationPath $extractDir
    $candidatePath = Join-Path $extractDir 'openkart.exe'
    if (-not (Test-Path -LiteralPath $candidatePath -PathType Leaf)) {
        Stop-Installer 'the ZIP does not contain openkart.exe at its root.'
    }

    try {
        [IO.Directory]::CreateDirectory($InstallDir) | Out-Null
    }
    catch {
        Stop-Installer "could not create install directory '$InstallDir': $($_.Exception.Message)"
    }
    $targetPath = Join-Path $InstallDir 'openkart.exe'
    if (Test-Path -LiteralPath $targetPath -PathType Container) {
        Stop-Installer "install target is a directory: $targetPath"
    }

    $stagedPath = Join-Path $InstallDir ('.openkart-' + [guid]::NewGuid().ToString('N') + '.tmp')
    [IO.File]::Copy($candidatePath, $stagedPath, $false)
    try {
        if ([IO.File]::Exists($targetPath)) {
            [IO.File]::Replace($stagedPath, $targetPath, $null)
        }
        else {
            [IO.File]::Move($stagedPath, $targetPath)
        }
        $stagedPath = $null
    }
    catch {
        Stop-Installer "could not replace '$targetPath'. Close any running OpenKart process and try again. Details: $($_.Exception.Message)"
    }

    $installedVersion = (& $targetPath --version | Out-String).Trim()
    if ($LASTEXITCODE -ne 0 -or [string]::IsNullOrWhiteSpace($installedVersion)) {
        Stop-Installer "installed file could not report its version: $targetPath"
    }

    $fullInstallDir = [IO.Path]::GetFullPath($InstallDir).TrimEnd('\', '/')
    $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    $pathEntries = @()
    if (-not [string]::IsNullOrWhiteSpace($userPath)) {
        $pathEntries = $userPath -split ';' | ForEach-Object { $_.Trim().Trim('"').TrimEnd('\', '/') }
    }
    $pathWasAdded = $true
    foreach ($entry in $pathEntries) {
        if ([string]::Equals($entry, $fullInstallDir, [StringComparison]::OrdinalIgnoreCase)) {
            $pathWasAdded = $false
            break
        }
    }
    if ($pathWasAdded) {
        $newUserPath = if ([string]::IsNullOrWhiteSpace($userPath)) { $fullInstallDir } else { "$userPath;$fullInstallDir" }
        [Environment]::SetEnvironmentVariable('Path', $newUserPath, 'User')
        $env:Path = "$fullInstallDir;$env:Path"
    }

    Write-Output "Installed $installedVersion at $targetPath"
    if ($pathWasAdded) {
        Write-Output "Added $fullInstallDir to the user PATH. Open a new terminal to use openkart."
    }
    Write-Output 'Optional agent skill: see openkart skills install --help for the options in this build.'
}
finally {
    if ($stagedPath -and (Test-Path -LiteralPath $stagedPath)) {
        Remove-Item -LiteralPath $stagedPath -Force -ErrorAction SilentlyContinue
    }
    Remove-Item -LiteralPath $manifestPath -Force -ErrorAction SilentlyContinue
    Remove-Item -LiteralPath $archivePath -Force -ErrorAction SilentlyContinue
    Remove-Item -LiteralPath $extractDir -Recurse -Force -ErrorAction SilentlyContinue
}
