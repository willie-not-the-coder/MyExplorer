# Build status

BUILD_PATCH05 source updates are packaged. The GitHub Actions build should compile the Windows PE resource step (requires the configured MinGW `windres` tool). CI compilation, unit tests and packaging are not proof of interactive Windows startup; collect `%LOCALAPPDATA%\MyExplorer\logs\startup.log` after launching the executable to diagnose any remaining host-specific exit.

BUILD_PATCH05 also removes startup-time known-folder discovery from UI rendering and avoids synchronous metadata probes for restored/command-line paths. Windows runtime launch must still be tested on the affected system.
