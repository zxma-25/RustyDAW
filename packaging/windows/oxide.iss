#define AppName "Oxide"
#ifndef OxideVersion
  #define OxideVersion "0.0.0"
#endif
#define AppVersion OxideVersion

[Setup]
AppId={{61F4C105-4D05-4B89-92A3-7E5F0A1D48CE}
AppName={#AppName}
AppVersion={#AppVersion}
DefaultDirName={localappdata}\Programs\Oxide
DefaultGroupName=Oxide
SetupIconFile=..\..\images\oxide-app.ico
UninstallDisplayIcon={app}\oxide-app.ico
PrivilegesRequired=lowest
OutputDir=..\..\staging
OutputBaseFilename=oxide-windows-x86_64-setup
Compression=lzma
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
Uninstallable=yes

[Files]
Source: "..\..\target\x86_64-pc-windows-msvc\release\oxide.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\settings.toml"; DestDir: "{app}"; Flags: onlyifdoesntexist uninsneveruninstall
Source: "..\..\images\oxide-app.ico"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Oxide"; Filename: "{app}\oxide.exe"; WorkingDir: "{app}"; IconFilename: "{app}\oxide-app.ico"
Name: "{group}\Uninstall Oxide"; Filename: "{uninstallexe}"
Name: "{autodesktop}\Oxide"; Filename: "{app}\oxide.exe"; WorkingDir: "{app}"; IconFilename: "{app}\oxide-app.ico"; Tasks: desktopicon

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Additional shortcuts:"

[Code]
procedure CurStepChanged(CurStep: TSetupStep);
var
  ResultCode: Integer;
begin
  if (CurStep = ssPostInstall) and (ExpandConstant('{param:OXIDEUPDATE|0}') = '1') then
    Exec(ExpandConstant('{app}\oxide.exe'), '', ExpandConstant('{app}'),
      SW_SHOWNORMAL, ewNoWait, ResultCode);
end;
