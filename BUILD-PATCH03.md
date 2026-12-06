# MyExplorer build_patch03 — release staging fix

## Reported failure

The Windows workflow successfully reached its final release validation, but failed because it expected `dist/MyExplorer-portable.exe` while the Cargo build script had copied the portable executable only to `build/MyExplorer-portable.exe`. The installer compiler writes the installer into `dist`; it does not also copy the standalone portable application there.

## Fix

- Added a dedicated `Stage portable executable in the release directory` workflow step after portable build verification and before Inno Setup runs.
- The step verifies the build output exists and exceeds the minimum size, clears stale `dist` content, creates `dist`, and copies `build/MyExplorer-portable.exe` to `dist/MyExplorer-portable.exe`.
- It verifies the staged file exists and that its byte size matches the source executable.
- The installer step remains configured to emit `dist/MyExplorer-installer.exe`; the final release check and artifact upload therefore see the two intended outputs in one directory.
- Added static regression checks to `scripts/verify-source.py` so the portable staging step cannot be accidentally removed.

## Validation boundary

The workflow and verifier changes are source-level fixes. This Linux authoring environment does not contain the Windows runner, Cargo/Rust Windows target, or Inno Setup, so the full Windows workflow has not been executed here. The next GitHub Actions run is the authoritative test for both executable outputs.
