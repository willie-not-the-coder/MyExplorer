#ifndef AppVersion
  #define AppVersion "1.0.0"
#endif

#define AppName "MyExplorer"

[Setup]
AppId={{A7B4F5E2-80C6-4B76-9A1C-46D85C1A0E71}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher=MyExplorer
DefaultDirName={localappdata}\Programs\MyExplorer
DefaultGroupName=MyExplorer
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64
ArchitecturesInstallIn64BitMode=x64
OutputDir=..\dist
OutputBaseFilename=MyExplorer-installer
SetupIconFile=..\res\MyExplorer.ico
UninstallDisplayIcon={app}\MyExplorer-portable.exe
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
RestartApplications=no
ChangesAssociations=yes
Uninstallable=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Additional shortcuts:"
Name: "defaultfolderhandler"; Description: "Use MyExplorer for folder and drive open requests (current Windows user)"; GroupDescription: "Default file manager (optional):"; Flags: unchecked

[Files]
Source: "..\build\MyExplorer-portable.exe"; DestDir: "{app}"; DestName: "MyExplorer-portable.exe"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\MyExplorer"; Filename: "{app}\MyExplorer-portable.exe"; WorkingDir: "{app}"; IconFilename: "{app}\MyExplorer-portable.exe"; AppUserModelID: "MyExplorer.Desktop"
Name: "{autodesktop}\MyExplorer"; Filename: "{app}\MyExplorer-portable.exe"; WorkingDir: "{app}"; IconFilename: "{app}\MyExplorer-portable.exe"; AppUserModelID: "MyExplorer.Desktop"; Tasks: desktopicon

[Run]
Filename: "{app}\MyExplorer-portable.exe"; Parameters: "--set-default"; Flags: runhidden waituntilterminated; Tasks: defaultfolderhandler; StatusMsg: "Registering MyExplorer as the per-user folder and drive handler..."
Filename: "{app}\MyExplorer-portable.exe"; Description: "Launch MyExplorer"; Flags: postinstall nowait skipifsilent

[UninstallRun]
Filename: "{app}\MyExplorer-portable.exe"; Parameters: "--restore-default"; Flags: runhidden waituntilterminated skipifdoesntexist
