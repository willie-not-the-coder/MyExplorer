# Build status

The active application is the Rust/egui file manager in `rust/material-engine`. The prior C++ explorer-window sources are retained as legacy/reference material; the Windows release workflow builds the Rust binary only.

## Release outputs

The GitHub Actions workflow produces exactly two application executables:

- `MyExplorer-portable.exe` — standalone portable file manager.
- `MyExplorer-installer.exe` — Inno Setup installer which deploys the portable executable.

The workflow artifact contains only the two executable files. The source repository archive itself does not contain generated executables.

## Imported Rust assets

- The Rust UI, Settings, theme, Material Symbols mappings, selectable font families, and file-manager modules are compiled as the primary application.
- Two-pane split view is integrated in Rust and uses independent existing tabs; the WPF/C# folder is retained as upstream reference only.
- Solid/Glass/Acrylic modes are applied to MyExplorer's own window; the imported Explorer COM DLL is not registered or injected into the Windows shell.
- Settings, split-pane selection/ratio, window geometry, and sidebar/side-pane widths are persisted through the app's SQLite settings store. Appearance includes Themes / Appearance / Fonts sub-pages and a live font sample.

## Validation boundary

Source-level checks validate Cargo manifest structure, workflow YAML, resource presence, archive integrity, and key integration invariants. A successful Windows executable release requires the `windows-latest` GitHub Actions workflow; no cross-platform source check substitutes for that build or for interactive testing on Windows 10 and Windows 11.

## build_patch02 — dependency API compatibility

The Windows compile log reported 66 errors against the repository's pinned `egui/eframe 0.36.2` and `windows 0.61` APIs. `BUILD-PATCH02.md` documents the fixes: Windows feature gates, removed Win32 error/BOOL symbols, egui ID and TextEdit API compatibility, font-definition registration, and the eframe glow shutdown callback. The static verifier now includes regression guards for these patterns. The build still requires an actual `windows-latest` Cargo test/build run; this package is not represented as a locally compiled Windows binary.
## build_patch03 — portable artifact staging

The Windows build script produces `build/MyExplorer-portable.exe`; the release check uploads from `dist/`. The workflow now explicitly stages the verified portable binary into `dist/MyExplorer-portable.exe` before building the Inno Setup installer, which writes `dist/MyExplorer-installer.exe`. The staging step checks file existence and size equality.
