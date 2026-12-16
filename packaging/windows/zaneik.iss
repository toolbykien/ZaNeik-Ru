; Inno Setup 6 installer script for ZaNeik (Windows x64 user-level install — zero UAC required)
; Installed into %LOCALAPPDATA%\Programs\ZaNeik so the built-in Rust auto-updater can swap binaries
; seamlessly without Administrator elevation prompts.

#ifndef MyAppVersion
  #define MyAppVersion "1.0.0"
#endif

[Setup]
AppId={{8E94C33A-6D82-4B79-9F45-3B19D4E8A710}
AppName=ZaNeik
AppVersion={#MyAppVersion}
AppVerName=ZaNeik {#MyAppVersion}
AppPublisher=ZaNeik Contributors
AppPublisherURL=https://github.com/toolbykien/zaneik-ru
AppSupportURL=https://github.com/toolbykien/zaneik-ru/issues
AppUpdatesURL=https://github.com/toolbykien/zaneik-ru/releases
DefaultDirName={autopf}\ZaNeik
DefaultGroupName=ZaNeik
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\..\dist
OutputBaseFilename=ZaNeik-Setup-x64
SetupIconFile=..\..\assets\zaneik.ico
UninstallDisplayIcon={app}\zaneik.exe
UninstallDisplayName=ZaNeik
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Files]
Source: "..\..\target\release\zaneik.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\assets\zaneik.ico"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\assets\zaneik.png"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\dist\zaneik-windows-x64\bin\ffmpeg.exe"; DestDir: "{app}\bin"; Flags: ignoreversion
Source: "..\..\dist\zaneik-windows-x64\bin\ffprobe.exe"; DestDir: "{app}\bin"; Flags: ignoreversion
Source: "..\..\dist\zaneik-windows-x64\bin\FFMPEG-LICENSE.txt"; DestDir: "{app}\bin"; Flags: ignoreversion skipifsourcedoesntexist

[Icons]
Name: "{autoprograms}\ZaNeik"; Filename: "{app}\zaneik.exe"; IconFilename: "{app}\zaneik.ico"; AppUserModelID: "me.zaneik.desktop"
Name: "{autodesktop}\ZaNeik"; Filename: "{app}\zaneik.exe"; IconFilename: "{app}\zaneik.ico"; AppUserModelID: "me.zaneik.desktop"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Classes\AppUserModelId\me.zaneik.desktop"; ValueType: string; ValueName: "DisplayName"; ValueData: "ZaNeik"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\AppUserModelId\me.zaneik.desktop"; ValueType: string; ValueName: "IconUri"; ValueData: "{app}\zaneik.png"; Flags: uninsdeletekey

[Run]
Filename: "{app}\zaneik.exe"; Description: "{cm:LaunchProgram,ZaNeik}"; Flags: nowait postinstall skipifsilent runasoriginaluser
