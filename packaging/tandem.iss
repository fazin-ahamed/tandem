; SPDX-License-Identifier: AGPL-3.0-only
[Setup]
AppId=surf.fazin.tandem
AppName=Tandem
AppVersion={#Version}
DefaultDirName={localappdata}\Programs\Tandem
DisableDirPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
SetupIconFile=..\apps\recorder\src-tauri\icons\icon.ico
UninstallDisplayIcon={app}\bin\tandem-tray.exe
OutputDir=..\dist
OutputBaseFilename=tandem-recorder-x86_64-pc-windows-msvc-setup
WizardStyle=modern

[Files]
Source: "..\target\release\tandem.exe"; DestDir: "{app}\bin"; Flags: ignoreversion
Source: "..\target\release\tandem-tray.exe"; DestDir: "{app}\bin"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}\doc"
Source: "..\THIRD_PARTY_NOTICES.md"; DestDir: "{app}\doc"
Source: "..\crates\daemon\README.md"; DestDir: "{app}\doc"

[Icons]
Name: "{userprograms}\Tandem"; Filename: "{app}\bin\tandem-tray.exe"
Name: "{userprograms}\Tandem Setup"; Filename: "{app}\bin\tandem.exe"; Parameters: "setup"

[Run]
Filename: "{app}\bin\tandem.exe"; Parameters: "setup"; Description: "Connect your tools and pair this computer"; Flags: postinstall nowait skipifsilent

[UninstallRun]
Filename: "{app}\bin\tandem.exe"; Parameters: "uninstall --yes"; Flags: runhidden waituntilterminated skipifdoesntexist; RunOnceId: "RemoveTandemIntegrations"
