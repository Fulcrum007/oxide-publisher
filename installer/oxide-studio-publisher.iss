; Inno Setup script for Oxide Studio Publisher.
; Build the package directory first with `scripts\build-release.ps1` (or -Installer),
; then run: iscc installer\oxide-studio-publisher.iss

#define MyAppName "Oxide Studio Publisher"
#define MyAppVersion "1.156.0"
#define MyAppPublisher "Oxide Studio"
#define MyAppExeName "oxide-studio-publisher.exe"
#define MyAppDiagName "oxide-diag.exe"
#define MyAppProgId "OxideStudio.oxpub"

[Setup]
AppId={{C7A4F1D2-9B86-4A6E-8C67-4A0E8D2B6E31}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
DefaultDirName={autopf}\{#MyAppName}
DefaultGroupName={#MyAppName}
DisableProgramGroupPage=yes
OutputDir=..\dist
OutputBaseFilename=oxide-studio-publisher-{#MyAppVersion}-setup
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
SetupIconFile=..\assets\oxide-icon.ico
; Per-user install: no UAC prompt, and the optional Start-menu diagnostics shortcut can write
; its report to the user's Documents folder without admin/elevation warnings.
PrivilegesRequired=lowest
ChangesAssociations=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
UninstallDisplayIcon={app}\{#MyAppExeName}
VersionInfoVersion={#MyAppVersion}
VersionInfoProductName={#MyAppName}
VersionInfoProductVersion={#MyAppVersion}

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a &desktop shortcut"; GroupDescription: "Additional icons:"; Flags: unchecked

[Files]
Source: "..\target\release\package\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{group}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"
Name: "{group}\Print Diagnostics (console)"; Filename: "{app}\{#MyAppDiagName}"; Parameters: "print-diagnostics --out ""{userdocs}\oxide-print-diagnostics.txt"""; WorkingDir: "{app}"
Name: "{group}\Read Me"; Filename: "{app}\README.md"
Name: "{group}\Uninstall {#MyAppName}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Classes\.oxpub"; ValueType: string; ValueName: ""; ValueData: "{#MyAppProgId}"; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\{#MyAppProgId}"; ValueType: string; ValueName: ""; ValueData: "Oxide Studio Publisher Project"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\{#MyAppProgId}\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\{#MyAppExeName},0"
Root: HKCU; Subkey: "Software\Classes\{#MyAppProgId}\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#MyAppExeName}"" ""%1"""

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "Launch {#MyAppName}"; Flags: nowait postinstall skipifsilent
Filename: "{app}\README.md"; Description: "Open the read me"; Flags: shellexec nowait postinstall skipifsilent unchecked

[Code]
function InitializeSetup(): Boolean;
var
  DirectML: String;
begin
  Result := True;
  DirectML := ExpandConstant('{sys}\DirectML.dll');
  if not FileExists(DirectML) then
  begin
    if MsgBox(
      'DirectML.dll was not found in Windows System32.' + #13#10#13#10 +
      'Oxide Studio Publisher imports DirectML at startup, so it will not launch until DirectML is available.' + #13#10 +
      'On Windows 10, install the DirectML redistributable (or upgrade to Windows 11).' + #13#10#13#10 +
      'Continue installing anyway?',
      mbConfirmation, MB_YESNO) = IDNO then
      Result := False;
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  { Reserved for future post-install checks. }
end;
