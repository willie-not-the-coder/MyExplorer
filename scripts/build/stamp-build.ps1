$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$build = Join-Path $repoRoot 'build'
New-Item -ItemType Directory -Force -Path $build | Out-Null
$version = $env:MYEXPLORER_BUILD_VERSION
if (-not $version) { $version = $env:FAST_BUILD_VERSION }
if (-not $version) {
    $version = [DateTimeOffset]::UtcNow.ToOffset([TimeSpan]::FromHours(4)).ToString('yyyy.MM.dd-HH.mm', [Globalization.CultureInfo]::InvariantCulture)
}
$culture = [Globalization.CultureInfo]::InvariantCulture
$date = [DateTime]::ParseExact($version, 'yyyy.MM.dd-HH.mm', $culture)
$number = '{0},{1},{2},0' -f $date.Year, ($date.Month * 100 + $date.Day), ($date.Hour * 100 + $date.Minute)
@"
#define FAST_BUILD_VERSION "$version"
#define FAST_BUILD_VERSION_W L"$version"
#define FAST_BUILD_VERSION_NUM $number
"@ | Set-Content -Encoding ascii (Join-Path $build 'fast_build_version.h')
$version | Set-Content -Encoding ascii (Join-Path $build 'build-version.txt')
Write-Host "Stamped MyExplorer build $version"
