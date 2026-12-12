# Installs the Flutter Windows SDK on a GitHub Actions windows runner.
#
# Why not subosito/flutter-action: that action downloads the SDK and unpacks it with the
# `unzip` binary. The current windows-2022 image (2026-12) no longer ships `unzip`, so the
# action leaves an empty SDK directory behind and still reports success - every later step
# of the job then dies with "flutter is not recognized". This script unpacks with tools that
# are always present on the image (7-Zip, bsdtar, or Expand-Archive) and fails loudly when
# the SDK did not materialize.
param(
    [Parameter(Mandatory = $true)]
    [string]$Version,
    [string]$InstallRoot = "C:\src"
)

$ErrorActionPreference = 'Stop'
# PowerShell 7.4+ can turn a non-zero native exit code into a terminating error; we check
# exit codes ourselves, so switch that off.
if (Get-Variable -Name PSNativeCommandUseErrorActionPreference -ErrorAction SilentlyContinue) {
    $PSNativeCommandUseErrorActionPreference = $false
}

$flutterRoot = Join-Path $InstallRoot 'flutter'
$flutterBat = Join-Path $flutterRoot 'bin\flutter.bat'

if (-not (Test-Path $flutterBat)) {
    $asset = "https://storage.googleapis.com/flutter_infra_release/releases/stable/windows/flutter_windows_$Version-stable.zip"
    try {
        $releases = Invoke-RestMethod -Uri 'https://storage.googleapis.com/flutter_infra_release/releases/releases_windows.json'
        $release = $releases.releases | Where-Object { $_.version_hash -eq $Version } | Select-Object -First 1
        if ($release -and $release.archive) {
            $asset = "$($releases.base_url)/$($release.archive)"
        }
    }
    catch {
        Write-Host "Could not read the release manifest, falling back to $asset"
    }

    $zip = Join-Path $env:RUNNER_TEMP "flutter_windows_$Version-stable.zip"
    Write-Host "Downloading Flutter $Version from $asset"
    curl.exe -L --fail --retry 3 --retry-delay 5 --output $zip $asset
    if ($LASTEXITCODE -ne 0) { throw "flutter download failed (curl exit $LASTEXITCODE)" }

    Write-Host "Extracting $zip into $InstallRoot"
    $sevenZip = 'C:\Program Files\7-Zip\7z.exe'
    if (Test-Path $sevenZip) {
        & $sevenZip x -y "-o$InstallRoot" $zip
        if ($LASTEXITCODE -ne 0) { throw "7z extraction failed (exit $LASTEXITCODE)" }
    }
    elseif (Get-Command tar.exe -ErrorAction SilentlyContinue) {
        New-Item -ItemType Directory -Force -Path $InstallRoot | Out-Null
        & tar.exe -xf $zip -C $InstallRoot
        if ($LASTEXITCODE -ne 0) { throw "tar extraction failed (exit $LASTEXITCODE)" }
    }
    else {
        Expand-Archive -Path $zip -DestinationPath $InstallRoot -Force
    }
    Remove-Item -Force $zip -ErrorAction SilentlyContinue
}

if (-not (Test-Path $flutterBat)) { throw "flutter SDK missing: $flutterBat was not found" }

$flutterBin = Join-Path $flutterRoot 'bin'
Write-Host "Flutter SDK: $flutterRoot"

# Make flutter available to every later step of the job.
if ($env:GITHUB_PATH) { Add-Content -Path $env:GITHUB_PATH -Value $flutterBin }
if ($env:GITHUB_ENV) {
    Add-Content -Path $env:GITHUB_ENV -Value "FLUTTER_ROOT=$flutterRoot"
    Add-Content -Path $env:GITHUB_ENV -Value "PUB_CACHE=$flutterRoot\.pub-cache"
}
$env:PATH = "$flutterBin;$env:PATH"

& $flutterBat --version
if ($LASTEXITCODE -ne 0) { throw "flutter --version failed (exit $LASTEXITCODE)" }
