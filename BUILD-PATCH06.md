# BUILD_PATCH06 — PE icon verification and startup-crash diagnostics

## Patch05 CI failure

Patch05 used regular expressions against GNU `objdump -x` output to infer PE resource IDs. That text format is not a stable machine-readable interface, and the workflow failed even though the executable had reached the resource-verification stage.

Patch06 replaces that text match with `scripts/verify-pe-resources.ps1`. The script reads the PE headers and section table, maps the resource data-directory RVA to the `.rsrc` section, and inspects the root resource directory's numeric type IDs. It requires both RT_GROUP_ICON (14) and RT_ICON (3), then checks the executable's ProductName and FileDescription metadata. It does not depend on objdump output formatting.

## Portable executable crash

The reported Windows exception `0xC0000409` is a fail-fast / stack-buffer-overrun-class exception. The reported fault offset alone does not identify the source function or prove that the PE resource code caused the crash. Patch06 does not claim to fix this runtime crash without a crash dump or the application's startup log.

After running the newly built executable once, collect:

- `%LOCALAPPDATA%\MyExplorer\logs\startup.log`
- The matching Windows Event Viewer entry under **Windows Logs → Application**, including the exception code, fault offset, process ID, and faulting module.
- If available, a Windows Error Reporting LocalDumps dump for `MyExplorer-portable.exe`.

The startup log records progress through database initialization, settings loading, native window creation, eframe initialization, App construction, and first-frame rendering. The last recorded event narrows the failing startup phase. If the process fails before the first log line, use the WER dump and Windows event details.

## Validation status

- Source change: implemented.
- Workflow wiring: implemented.
- Windows PowerShell execution: must be confirmed by GitHub Actions.
- Resource parser against the newly built Windows executable: must be confirmed by GitHub Actions.
- Runtime launch / crash resolution: not verified; requires the user's Windows runtime log or dump.
