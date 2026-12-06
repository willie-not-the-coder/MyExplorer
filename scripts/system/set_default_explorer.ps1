$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$candidates = @(
    (Join-Path $PSScriptRoot 'MyExplorer.exe'),
    (Join-Path $repoRoot 'MyExplorer.exe'),
    (Join-Path $repoRoot 'build\MyExplorer.exe'),
    (Join-Path $env:LOCALAPPDATA 'Programs\MyExplorer\MyExplorer.exe')
)
$exe = $candidates | Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } | Select-Object -First 1
if (-not $exe) {
    throw 'MyExplorer.exe was not found. Build MyExplorer first; the native command stores a reversible snapshot of the previous per-user handlers.'
}

& $exe --set-default
if ($LASTEXITCODE -ne 0) {
    throw "MyExplorer could not register the current user's folder and drive handlers (exit code $LASTEXITCODE)."
}
Write-Output 'MyExplorer is now the current user folder and drive open handler.'
Write-Output 'Windows-owned surfaces such as Taskbar, Desktop, Start, and Win+E may continue to use explorer.exe.'
Write-Output 'Run restore_windows_explorer.ps1 to restore the previous per-user handlers.'
