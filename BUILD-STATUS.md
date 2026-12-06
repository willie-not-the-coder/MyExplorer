# Build status

The GNU Windows build now links the generated resource object directly into the portable executable. GitHub Actions verifies that the final PE contains both RT_GROUP_ICON (14) and RT_ICON (3); this must be confirmed by the next Windows runner build.

The reported portable-executable failure with Windows exception 0xC0000409 at offset 0x00000000006C8195 is not attributable to a specific source function from the event text alone. Runtime diagnosis remains open pending %LOCALAPPDATA%\MyExplorer\logs\startup.log and, if necessary, a Windows Error Reporting LocalDumps dump.
