# BUILD_PATCH05 — startup, icon resource and rounded UI surfaces

## Main corrections

- Removed the synchronous `VACUUM INTO` legacy-database copy from `db::init()`. Startup now imports only `settings.v1`, up to 500 pinned folders and up to 500 recent items from the first readable legacy database. Thumbnail, directory-list and search-index caches are intentionally regenerated. The old database is preserved.
- Added startup timing for database preference import, executable path, settings load, eframe creation, App construction and the first rendered frame. Known-folder API calls, restored-folder metadata checks, and command-line path resolution are kept off the GUI thread. The fallback log directory is now created before writing.
- Added a Windows PE resource build script using `winres` to embed `res/MyExplorer.ico` and `res/MyExplorer.manifest`. The runtime egui icon remains in place; PE icon resources now cover Explorer file icons, shortcuts and taskbar pins.
- Unified the radius policy: Default follows Windows conventions (rounded on Windows 11; square on Windows 10), Rounded boosts small and large controls consistently on either version, and Square uses zero radius. Fresh installs default to Rounded; old saved Default settings remain rounded with a moderate platform-aware value.
- Added rounded outlines and content gutters to the address bar, main content card, split panes, right details/preview pane and details header so list-selection fills cannot square off their outer surfaces.

## Validation

Static checks and local SQLite/corner-policy tests are included in `scripts/verify-source.py` and Cargo tests. This environment cannot run a Windows GUI executable, so a real application launch remains a required Windows runtime test. The provided `patch04-logs.txt` was a CI build log and did not include the user's live `startup.log` or an Application Error event.

- Replaced UI calls that could initialize known folders synchronously with a read-only cache; the startup worker resolves redirected/network known folders and requests repaint when ready. The Gallery view uses a cached Pictures path or a fast home-directory fallback.
- Command-line/shell folder requests are resolved on a background worker; restored session paths are sent directly to async directory listing without a synchronous `is_dir()` probe.
- The Windows workflow now inspects the PE resource table for both group-icon and icon resources in addition to the `.rsrc` section and MyExplorer version metadata.


## Additional icon and taskbar hardening

- Validate the Windows ICO directory and every embedded image payload in `build.rs` before passing it to winres.
- Emit explicit Cargo build warnings identifying resource-build activation and successful RT_GROUP_ICON / RT_ICON / RT_MANIFEST embedding.
- Set the same `MyExplorer.Desktop` AppUserModelID for portable and installed launches, apply it to both installer-created shortcuts, and use the embedded executable icon for those shortcuts. Log the decoded window icon dimensions.
- Keep a final visible rounded outline around the address/breadcrumb field after hover-state painting.

The supplied Patch04 log is a CI build/test log; it contains no application process trace or Windows Application Error. The startup changes in this package remove synchronous known-folder and path-classification probes from first-frame construction, but a Windows runtime launch test is still required to confirm that the two-second exit is resolved.
