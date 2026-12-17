<#
.SYNOPSIS
  Build and package Moyue Desktop for Windows x64 (engv2).

.DESCRIPTION
  Builds moyue_sdk_ffi.dll for x86_64-pc-windows-msvc, copies it into
  apps/moyue-app/windows/.moyue-native/ so CMake installs it alongside
  moyue_app.exe, runs `flutter build windows --release`, packages the
  release bundle into moyue-app-<version>-engv2-windows-x64.zip, and
  generates SHA256SUMS.txt.
#>
[CmdletBinding()]
param(
    [switch]$DllOnly,
    [string]$AppVersion = $(if ($env:MOYUE_APP_VERSION) { $env:MOYUE_APP_VERSION } else { '0.1.5' }),
    [string]$BuildNumber = $(if ($env:MOYUE_BUILD_NUMBER) { $env:MOYUE_BUILD_NUMBER } else { '6' }),
    [string]$ApiBase = $(if ($env:MOYUE_API_BASE) { $env:MOYUE_API_BASE } else { 'https://me.chen-cn.top/api' }),
    [string]$AuthBase = $(if ($env:MOYUE_AUTH_BASE) { $env:MOYUE_AUTH_BASE } else { 'https://me.chen-cn.top' }),
    [string]$OutputDir = '',
    [string]$RustTargetDir = ''
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

function Assert-Command {
    param([Parameter(Mandatory)][string]$Name)
    if (-not (Get-Command $Name -ErrorAction SilentlyContinue)) {
        throw "Required command '$Name' was not found on PATH."
    }
}

function Invoke-Native {
    param(
        [Parameter(Mandatory)][string]$FilePath,
        [Parameter(Mandatory)][string[]]$ArgumentList
    )
    Write-Host "+ $FilePath $($ArgumentList -join ' ')"
    & $FilePath @ArgumentList
    if ($LASTEXITCODE -ne 0) {
        throw "Command failed with exit code ${LASTEXITCODE}: $FilePath"
    }
}

if ($AppVersion -notmatch '^[0-9A-Za-z._-]+$') {
    throw "AppVersion contains unsupported characters: $AppVersion"
}
if ($BuildNumber -notmatch '^[1-9][0-9]*$') {
    throw "BuildNumber must be a positive integer: $BuildNumber"
}

$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$AppSource = Join-Path $RepoRoot 'apps\moyue-app'
$ManifestPath = Join-Path $RepoRoot 'moyue-sdk-ffi\Cargo.toml'
$TargetTriple = 'x86_64-pc-windows-msvc'
$LibraryName = 'moyue_sdk_ffi.dll'
$ZipName = "moyue-app-$AppVersion-engv2-windows-x64.zip"

if (-not $RustTargetDir) {
    $BaseTemp = if ($env:TEMP) { $env:TEMP } else { [System.IO.Path]::GetTempPath() }
    $RustTargetDir = Join-Path $BaseTemp 'moyue-build-windows'
}

if (-not $OutputDir) {
    $DateDir = if ($env:MOYUE_PACKAGE_DATE) {
        $env:MOYUE_PACKAGE_DATE
    } else {
        Get-Date -Format 'yyyy年MM月dd日'
    }
    $OutputDir = Join-Path $RepoRoot "dist\每日安装包\$DateDir\Windows"
}

Assert-Command 'cargo'
if (-not $DllOnly) {
    Assert-Command 'flutter'
}

Push-Location $RepoRoot
try {
    Invoke-Native -FilePath 'cargo' -ArgumentList @(
        'build',
        '--locked',
        '--manifest-path', $ManifestPath,
        '--release',
        '--no-default-features',
        '--features', 'moyue-engine',
        '--target', $TargetTriple,
        '--target-dir', $RustTargetDir
    )
} finally {
    Pop-Location
}

$BuiltDll = Join-Path $RustTargetDir "$TargetTriple\release\$LibraryName"
if (-not (Test-Path -LiteralPath $BuiltDll -PathType Leaf)) {
    throw "Expected Rust build output at: $BuiltDll"
}

New-Item -ItemType Directory -Path $OutputDir -Force | Out-Null
$StageDir = Join-Path ([System.IO.Path]::GetTempPath()) ("moyue-win-stage-" + [System.Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $StageDir -Force | Out-Null

try {
    $StagedDll = Join-Path $StageDir $LibraryName
    Copy-Item -LiteralPath $BuiltDll -Destination $StagedDll -Force
    $ArtifactFiles = [System.Collections.Generic.List[string]]::new()
    $ArtifactFiles.Add($LibraryName)

    if (-not $DllOnly) {
        $NativeDir = Join-Path $AppSource 'windows\.moyue-native'
        New-Item -ItemType Directory -Path $NativeDir -Force | Out-Null
        Copy-Item -LiteralPath $StagedDll -Destination (Join-Path $NativeDir $LibraryName) -Force

        Push-Location $AppSource
        try {
            Invoke-Native -FilePath 'flutter' -ArgumentList @('pub', 'get')
            Invoke-Native -FilePath 'flutter' -ArgumentList @(
                'build', 'windows', '--release',
                "--build-name=$AppVersion",
                "--build-number=$BuildNumber",
                "--dart-define=MOYUE_API_BASE=$ApiBase",
                "--dart-define=MOYUE_AUTH_BASE=$AuthBase"
            )
        } finally {
            Pop-Location
        }

        $ReleaseDir = Join-Path $AppSource 'build\windows\x64\runner\Release'
        foreach ($Required in @('moyue_app.exe', $LibraryName, 'flutter_windows.dll', 'data\icudtl.dat', 'data\app.so')) {
            $RequiredPath = Join-Path $ReleaseDir $Required
            if (-not (Test-Path -LiteralPath $RequiredPath -PathType Leaf)) {
                throw "Expected Windows release artifact missing: $RequiredPath"
            }
        }

        $BundleRootName = "moyue-app-$AppVersion-engv2-windows-x64"
        $BundleStageDir = Join-Path $StageDir $BundleRootName
        New-Item -ItemType Directory -Path $BundleStageDir -Force | Out-Null
        Copy-Item -Path (Join-Path $ReleaseDir '*') -Destination $BundleStageDir -Recurse -Force

        $StagedZip = Join-Path $StageDir $ZipName
        Compress-Archive -Path $BundleStageDir -DestinationPath $StagedZip -CompressionLevel Optimal -Force
        if (-not (Test-Path -LiteralPath $StagedZip -PathType Leaf)) {
            throw "Failed to create archive: $StagedZip"
        }
        $ArtifactFiles.Add($ZipName)
    }

    $ChecksumLines = foreach ($FileName in $ArtifactFiles) {
        $Hash = (Get-FileHash -LiteralPath (Join-Path $StageDir $FileName) -Algorithm SHA256).Hash.ToLowerInvariant()
        "$Hash  $FileName"
    }
    $StagedSums = Join-Path $StageDir 'SHA256SUMS.txt'
    $Utf8NoBom = [System.Text.UTF8Encoding]::new($false)
    [System.IO.File]::WriteAllText($StagedSums, (($ChecksumLines -join "`n") + "`n"), $Utf8NoBom)

    foreach ($FileName in $ArtifactFiles) {
        Copy-Item -LiteralPath (Join-Path $StageDir $FileName) -Destination (Join-Path $OutputDir $FileName) -Force
    }
    Copy-Item -LiteralPath $StagedSums -Destination (Join-Path $OutputDir 'SHA256SUMS.txt') -Force

    # Verify published checksums.
    foreach ($Line in (Get-Content -LiteralPath (Join-Path $OutputDir 'SHA256SUMS.txt'))) {
        if ($Line -match '^([0-9a-f]{64})  (.+)$') {
            $ExpectedHash = $Matches[1]
            $FileName = $Matches[2]
            $ActualHash = (Get-FileHash -LiteralPath (Join-Path $OutputDir $FileName) -Algorithm SHA256).Hash.ToLowerInvariant()
            if ($ActualHash -ne $ExpectedHash) {
                throw "SHA256 mismatch for ${FileName}: expected $ExpectedHash, got $ActualHash"
            }
        }
    }

    Write-Host "Artifacts: $OutputDir"
    Get-Content -LiteralPath (Join-Path $OutputDir 'SHA256SUMS.txt')
} finally {
    if (Test-Path -LiteralPath $StageDir) {
        Remove-Item -LiteralPath $StageDir -Recurse -Force
    }
}
