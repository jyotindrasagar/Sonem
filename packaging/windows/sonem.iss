; Sonem-Setup.exe. Installs for the current user to the same folder as install.ps1, so updates work alike.
[Setup]
AppId=Sonem
AppName=Sonem
AppVersion={#Version}
AppPublisher=Sonem
AppContact=hello@dieablo.com
LicenseFile=..\..\LICENSE
DefaultDirName={localappdata}\Programs\Sonem
DisableDirPage=yes
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ChangesEnvironment=yes
CloseApplications=yes
OutputDir=..\..\dist
OutputBaseFilename=Sonem-Setup
SetupIconFile=..\..\assets\sonem.ico
UninstallDisplayIcon={app}\SonemApp.exe
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
[Files]
Source: "..\..\dist\Sonem\SonemApp.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\dist\Sonem\sonem.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\dist\Sonem\AI_GUIDE.md"; DestDir: "{app}"; Flags: ignoreversion
[Tasks]
Name: desktop; Description: "Put an icon on the desktop"
[Icons]
Name: "{autoprograms}\Sonem"; Filename: "{app}\SonemApp.exe"
Name: "{autodesktop}\Sonem"; Filename: "{app}\SonemApp.exe"; Tasks: desktop
[Registry]
Root: HKCU; Subkey: "Environment"; ValueType: expandsz; ValueName: "Path"; ValueData: "{olddata};{app}"; Check: NotOnPath
[Run]
Filename: "{app}\SonemApp.exe"; Description: "Open Sonem"; Flags: nowait postinstall skipifsilent
[UninstallDelete]
Type: files; Name: "{app}\*.old"
Type: files; Name: "{app}\*.new"
Type: files; Name: "{app}\update.staged"
[Code]
function NotOnPath: Boolean;
var P: string;
begin
  if not RegQueryStringValue(HKCU, 'Environment', 'Path', P) then P := '';
  Result := Pos(';' + Uppercase(ExpandConstant('{app}')) + ';', ';' + Uppercase(P) + ';') = 0;
end;
