@echo off
setlocal
cd /d "%~dp0"
call scripts\build\build-explorer.bat
if errorlevel 1 exit /b %errorlevel%
echo.
echo Portable build ready: build\MyExplorer-portable.exe
echo Build the installer with: ISCC.exe /DAppVersion=1.1.0 installer\MyExplorer.iss
endlocal
