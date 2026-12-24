$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$buildDir = Join-Path $repo 'build'
New-Item -ItemType Directory -Force -Path $buildDir | Out-Null
$version = $env:FAST_BUILD_VERSION
if ([string]::IsNullOrWhiteSpace($version)) { $version = $env:MYEXPLORER_BUILD_VERSION }
if ([string]::IsNullOrWhiteSpace($version)) {
    $version = (Get-Date).ToUniversalTime().ToString('yyyy.MM.dd-HH.mm')
}
$version = $version.Trim()
Set-Content -LiteralPath (Join-Path $buildDir 'build-version.txt') -Value $version -NoNewline -Encoding utf8
$header = @"
#ifndef MYEXPLORER_BUILD_VERSION_H
#define MYEXPLORER_BUILD_VERSION_H
#define MYEXPLORER_BUILD_VERSION "$version"
#endif
"@
Set-Content -LiteralPath (Join-Path $repo 'rust/material-engine/src/build_version.h') -Value $header -Encoding utf8
Write-Host "Stamped MyExplorer build version: $version"
