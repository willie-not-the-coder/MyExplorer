# Blur-engine upstream reference

The imported `ExplorerBlurMica.dll` is a COM/DLL integration aimed at Explorer's shell classes; the accompanying scripts register/unregister it and restart Explorer. MyExplorer does **not** register or inject this DLL into the stock shell. Solid/Glass/Acrylic options are implemented on MyExplorer's own window in `rust/material-engine/src/platform/windows.rs`, with palette opacity and the Windows composition accent policy. The original DLL/config/scripts are preserved here for traceability only.
