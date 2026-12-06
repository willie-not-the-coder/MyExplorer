# MyExplorer build_patch02 — Rust compatibility fixes

This patch addresses the 66 compile errors reported by the Windows GitHub Actions run for the Rust `material-engine` application. It retains the pinned dependency versions in `Cargo.toml` (egui/eframe 0.36.2 and windows 0.61) and adapts the imported source to those APIs instead of changing major dependency versions.

## Fixes

- Enabled `Win32_Security` for the gated `CreateFileW` API and `Win32_UI_Shell_Common` for `ITEMIDLIST`, `SHParseDisplayName`, `SHCreateShellItemArrayFromIDLists`, `ILCreateFromPathW`, `ILFree`, and `SHCreateDataObject`.
- Removed the no-longer-exported `Win32::Foundation::BOOL` import and used the ABI-compatible 32-bit `i32` return type for the dynamically resolved `SetWindowCompositionAttribute` function pointer.
- Replaced unavailable `windows::core::Error::from_thread()` with `Error::from_win32()` for the Win32 `GlobalLock` failure path.
- Migrated repeated `Id::unique` calls to `Id::new` and `Ui::scope_id()` calls to `Ui::id()` for egui 0.36.2.
- Replaced unsupported `TextEdit::align(Align2)` builder calls with the 0.36.2 `horizontal_align` / `vertical_align` methods.
- Reworked fallback-font loading to add `FontData` to `FontDefinitions` and reinstall them with `Context::set_fonts`; this avoids the newer `FontInsert` / `InsertFontFamily` / `FontPriority` API.
- Matched eframe's glow `App::on_exit` signature and removed the unsupported `NativeOptions::clipboard_shortcuts` field.
- Extended `scripts/verify-source.py` with regression guards for these API mismatches.

## Validation status

The full error log was reviewed (66 compile errors, of which many were repetitions of the same removed `Id::unique` method). Source-level checks, manifest parsing, workflow parsing, archive CRC, and regression-pattern checks are run by `scripts/verify-source.py` and the package verification script. The current authoring runtime does not contain Cargo/rustc or a Windows target toolchain, so a real Windows `cargo test` / executable build cannot be claimed here. Run the included `windows-latest` GitHub Actions workflow to obtain the authoritative compile/test result.
