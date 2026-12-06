@echo off
setlocal EnableExtensions EnableDelayedExpansion
title MyExplorer Default File Explorer Switcher

set "EXE="
if exist "%~dp0MyExplorer.exe" set "EXE=%~dp0MyExplorer.exe"
if not defined EXE if exist "%~dp0build\MyExplorer.exe" set "EXE=%~dp0build\MyExplorer.exe"
if not defined EXE if exist "%~dp0..\..\build\MyExplorer.exe" set "EXE=%~dp0..\..\build\MyExplorer.exe"
if not defined EXE if exist "%LOCALAPPDATA%\Programs\MyExplorer\MyExplorer.exe" set "EXE=%LOCALAPPDATA%\Programs\MyExplorer\MyExplorer.exe"

if /i "%~1"=="--set" goto :do_set
if /i "%~1"=="--restore" goto :do_restore
if /i "%~1"=="--status" goto :do_status

:menu
cls
echo ============================================================
echo   MyExplorer - Default File Explorer Switcher (HKCU)
echo ============================================================
echo.
call :print_status
echo.
if defined EXE (
    echo   Binary : !EXE!
) else (
    echo   Binary : Not found next to this script
)
echo.
echo   [1] Set MyExplorer as default File Explorer (instant)
echo   [2] Restore original Windows File Explorer (instant)
echo   [3] Exit
echo.
set "CHOICE="
set /p "CHOICE=Select option [1-3]: "
if "%CHOICE%"=="1" goto :interactive_set
if "%CHOICE%"=="2" goto :interactive_restore
if "%CHOICE%"=="3" exit /b 0
goto :menu

:interactive_set
call :do_set
echo.
pause
goto :menu

:interactive_restore
call :do_restore
echo.
pause
goto :menu

:do_status
call :print_status
exit /b %ERRORLEVEL%

:print_status
reg query "HKCU\Software\Classes\Folder\shell\open\command" /ve 2>nul | find /i "MyExplorer.exe" >nul
if %ERRORLEVEL%==0 (
    echo   Status : MyExplorer is currently the DEFAULT File Explorer
    exit /b 0
) else (
    echo   Status : MyExplorer is not the active per-user folder and drive handler
    exit /b 1
)

:do_set
if not defined EXE (
    echo.
    echo MyExplorer.exe was not found in "%~dp0" or "%~dp0build\".
    if /i "%~1"=="--set" exit /b 1
    set /p "EXE=Enter or drag-and-drop full path to MyExplorer.exe: "
    set "EXE=!EXE:"=!"
    if not exist "!EXE!" (
        echo ERROR: File not found: !EXE!
        exit /b 1
    )
)
echo.
echo Registering "!EXE!" as per-user default folder handler...
start "" /wait "!EXE!" --set-default
if not %ERRORLEVEL%==0 (
    echo ERROR: MyExplorer could not register its reversible per-user folder and drive handlers.
    exit /b 1
)
echo.
echo [OK] MyExplorer is now your default File Explorer (no reboot needed).
echo      Taskbar, Desktop, Start menu, and Win+E may still use explorer.exe.
echo      Run this tool again anytime and choose [2] to restore Windows File Explorer.
exit /b 0

:do_restore
echo.
echo Restoring the previous per-user folder and drive handlers...
if not defined EXE (
    echo ERROR: MyExplorer.exe is required to restore the saved previous handlers safely.
    exit /b 1
)
start "" /wait "!EXE!" --restore-default
if not %ERRORLEVEL%==0 (
    echo ERROR: MyExplorer could not restore the saved per-user folder and drive handlers.
    exit /b 1
)
echo.
echo [OK] Previous per-user folder and drive handlers have been restored.
exit /b 0
