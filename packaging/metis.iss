; Inno Setup script for the Metis Windows installer.
; Built in CI:  ISCC /DAppVersion=0.1.2 /DSourceExe=..\metis.exe /DOutputName=metis-v0.1.2-setup-x86_64 packaging\metis.iss
;
; Installs per user by default (no admin prompt), adds Start menu and desktop
; shortcuts, and registers an uninstaller in Settings > Apps. Uninstalling keeps
; the task database in %APPDATA%\metis.

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef SourceExe
  #define SourceExe "..\target\release\metis.exe"
#endif
#ifndef OutputName
  #define OutputName "metis-setup"
#endif

[Setup]
AppId={{6F3B8E2A-9C41-4D7B-A5E2-3F1C8D9B7A40}
AppName=Metis
AppVersion={#AppVersion}
AppVerName=Metis {#AppVersion}
AppPublisher=Metis
AppPublisherURL=https://github.com/honoratkablansi/metis
DefaultDirName={autopf}\Metis
DefaultGroupName=Metis
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
SetupIconFile=metis.ico
UninstallDisplayIcon={app}\metis.exe
UninstallDisplayName=Metis
LicenseFile=..\LICENSE
OutputDir=..\dist
OutputBaseFilename={#OutputName}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Files]
Source: "{#SourceExe}"; DestDir: "{app}"; DestName: "metis.exe"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Metis"; Filename: "{app}\metis.exe"
Name: "{autodesktop}\Metis"; Filename: "{app}\metis.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\metis.exe"; Description: "{cm:LaunchProgram,Metis}"; Flags: nowait postinstall skipifsilent
