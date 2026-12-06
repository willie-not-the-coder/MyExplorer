# MyExplorer BUILD_PATCH04

## Scope
- Avoid repeatedly mutating the native DWM/SetWindowCompositionAttribute state at frame rate. The native appearance is applied after a valid HWND is obtained and only when the selected material, corner style or theme changes.
- Fix the egui style cache: it now keys on light/dark theme, accent, material mode and corner style. Previously material/corner changes could leave standard buttons and controls with stale colors/radii even though custom-painted controls had updated.
- Apply the selected global corner policy to the path/address bar, search/find field, standard buttons, custom toolbar buttons, caption controls and selected/hovered file rows/tiles.
- Add persistent startup/panic diagnostics at `%LOCALAPPDATA%\MyExplorer\logs\startup.log` (override with `MYEXPLORER_LOG_FILE`). The trace records process start, database initialization, settings load, app construction, HWND setup, first frame, normal loop return and panics/backtraces.
- Keep user-visible application labels and application/window identity branded `MyExplorer`. Legacy database and registry identifiers remain only as compatibility paths so existing settings and Windows handler backups are not lost or made impossible to restore.

## Evidence limitation
`logs_patch03.zip` contains GitHub Actions build/test and release-packaging logs. It confirms successful Rust tests, release compilation, portable executable staging, installer build and artifact upload. It does not contain a MyExplorer runtime crash dump, startup trace or Windows Application Error event. The repeated DWM mutation and stale theme-cache key are source-confirmed defects fixed here; the precise reason for the reported 2-second exit cannot be proven from the supplied CI log alone.

## Verification
Run `python scripts/verify-source.py`, then rebuild and run the Windows release. If the app still exits, attach `%LOCALAPPDATA%\MyExplorer\logs\startup.log` and the matching Windows Application Error event so the exact failing startup milestone and backtrace can be identified.
