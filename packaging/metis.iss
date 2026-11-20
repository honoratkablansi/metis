; Inno Setup script for the Metis Windows installer.
; Built in CI:  ISCC /DAppVersion=0.1.2 /DSourceExe=..\metis.exe /DOutputName=metis-v0.1.2-setup-x86_64 packaging\metis.iss
;
; Installs per user by default (no admin prompt), adds Start menu and desktop
; shortcuts, and registers an uninstaller in Settings > Apps. Uninstalling keeps
; the task database in %APPDATA%\metis.
;
; Updating: running a newer setup over an installed Metis updates it in place
; (same AppId: same folder, shortcuts and install mode; tasks untouched). The
; wizard says "update" and names both versions. Metis's About > Check for
; Updates downloads the new setup and runs it as
;   setup.exe /SILENT /SUPPRESSMSGBOXES /NORESTART /CLOSEAPPLICATIONS /UPDATE=1
; which installs without questions and starts Metis again afterwards.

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
; An update keeps the folder, Start menu group, tasks and install mode
; (per user or all users) of the installed copy.
UsePreviousAppDir=yes
UsePreviousGroup=yes
UsePreviousTasks=yes
UsePreviousPrivileges=yes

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
; Started from Metis (About > Check for Updates): start the new version.
Filename: "{app}\metis.exe"; Flags: nowait runasoriginaluser; Check: IsAppUpdate

[Code]
const
  UninstallKey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{6F3B8E2A-9C41-4D7B-A5E2-3F1C8D9B7A40}_is1';

// Version of the Metis already installed, or '' when there is none.
function InstalledVersion(): String;
begin
  Result := '';
  if not RegQueryStringValue(HKCU, UninstallKey, 'DisplayVersion', Result) then
    if not RegQueryStringValue(HKLM, UninstallKey, 'DisplayVersion', Result) then
      Result := '';
end;

// /UPDATE=1: launched by Metis's updater.
function IsAppUpdate(): Boolean;
begin
  Result := ExpandConstant('{param:UPDATE|0}') = '1';
end;

procedure CurPageChanged(CurPageID: Integer);
var
  Previous: String;
begin
  Previous := InstalledVersion();
  if (CurPageID = wpReady) and (Previous <> '') then
  begin
    WizardForm.PageNameLabel.Caption := 'Ready to Update';
    WizardForm.ReadyLabel.Caption :=
      'Setup will update Metis ' + Previous + ' to {#AppVersion}. ' +
      'Your tasks and settings are kept. Click Install to continue.';
  end;
end;
