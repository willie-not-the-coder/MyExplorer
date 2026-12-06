@echo off
setlocal EnableExtensions
cd /d "%~dp0..\.."
if errorlevel 1 exit /b 1
if not defined FAST_OUT_DIR set "FAST_OUT_DIR=build"
if not exist "%FAST_OUT_DIR%" mkdir "%FAST_OUT_DIR%"

where powershell >nul 2>nul
if errorlevel 1 (
  echo ERROR: Windows PowerShell is required to stamp the version.
  exit /b 1
)
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build\stamp-build.ps1
if errorlevel 1 exit /b 1

where cargo >nul 2>nul
if errorlevel 1 (
  echo ERROR: Rust Cargo is required. Install stable Rust with x86_64-pc-windows-gnu target.
  exit /b 1
)
where rustc >nul 2>nul
if errorlevel 1 (
  echo ERROR: rustc is required.
  exit /b 1
)
where windres >nul 2>nul
if errorlevel 1 (
  echo ERROR: MinGW windres is required to embed the MyExplorer icon and manifest.
  echo Install mingw-w64-x86_64-binutils or run the GitHub Actions MSYS2 setup step.
  exit /b 1
)

if not exist "rust\material-engine\Cargo.lock" (
  echo [0/3] Resolving Rust dependency versions and creating Cargo.lock...
  cargo generate-lockfile --manifest-path rust\material-engine\Cargo.toml
  if errorlevel 1 exit /b 1
)

set "RUST_TARGET=x86_64-pc-windows-gnu"
set "RUST_DIR=%FAST_OUT_DIR%\rust-target"
echo [1/3] Building the MyExplorer Rust/egui application...
cargo build --locked --manifest-path rust\material-engine\Cargo.toml --target-dir "%RUST_DIR%" --release --target %RUST_TARGET% --bin MyExplorer-portable
if errorlevel 1 exit /b 1

set "RUST_EXE=%RUST_DIR%\%RUST_TARGET%\release\MyExplorer-portable.exe"
if not exist "%RUST_EXE%" (
  echo ERROR: Rust application executable was not produced: %RUST_EXE%
  exit /b 1
)
copy /y "%RUST_EXE%" "%FAST_OUT_DIR%\MyExplorer-portable.exe" >nul
if errorlevel 1 exit /b 1

echo [2/3] Verifying portable output...
if not exist "%FAST_OUT_DIR%\MyExplorer-portable.exe" exit /b 1
for %%A in ("%FAST_OUT_DIR%\MyExplorer-portable.exe") do echo Built: %%~fA ^(%%~zA bytes^)
echo [3/3] Rust application build completed.
endlocal
exit /b 0
