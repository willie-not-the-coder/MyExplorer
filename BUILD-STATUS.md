# Build status

BUILD_PATCH06 replaces Patch05's brittle GNU objdump text matching with a PowerShell PE parser that reads the executable's resource data-directory and verifies numeric RT_GROUP_ICON (14) and RT_ICON (3) resource types directly. GitHub Actions must confirm the script on the Windows runner.

The user's separate portable-executable failure reports Windows exception 0xC0000409 at offset 0x00000000006C8195. This is not attributable to a specific source function from the event text alone. Runtime diagnosis remains open pending %LOCALAPPDATA%\MyExplorer\logs\startup.log and, if necessary, a Windows Error Reporting LocalDumps dump. See BUILD-PATCH06.md.
