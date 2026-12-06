# Split-view upstream reference

The imported `split view/` folder is a WPF/C# implementation and contains no standalone `.sln` or `.csproj` build contract. It is retained here as reference material rather than loaded as a binary plugin. Its two-pane navigation model has been ported into `rust/material-engine/src/ui/splitview.rs`, using the app's existing tab model so each pane has independent navigation/history and persists its tab index and sash ratio in SQLite-backed settings.
