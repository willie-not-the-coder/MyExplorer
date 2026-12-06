$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$candidates = @(
    (Join-Path $PSScriptRoot 'MyExplorer.exe'),
    (Join-Path $repoRoot 'MyExplorer.exe'),
    (Join-Path $repoRoot 'build\MyExplorer.exe'),
    (Join-Path $env:LOCALAPPDATA 'Programs\MyExplorer\MyExplorer.exe'),
    (Join-Path $env:LOCALAPPDATA 'Programs\MyExplorer\MyExplorer.exe')
)
$exe = $candidates | Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } | Select-Object -First 1
if (-not $exe) {
    throw 'MyExplorer.exe was not found. The native restore command is required to reapply the saved pre-MyExplorer registry values safely; no registry entries were changed.'
}

& $exe --restore-default
if ($LASTEXITCODE -ne 0) {
    throw "MyExplorer could not restore the saved per-user folder and drive handlers (exit code $LASTEXITCODE)."
}
Write-Output 'The previous per-user folder and drive open handlers have been restored.'
