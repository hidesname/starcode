; Star Code — Windows x64 Inno Setup 6 Installer
; Runs elevated so upgrades can cleanly stop an already-elevated Star Code instance,
; while preserving the user's install folder (%LOCALAPPDATA%\Programs\Star Code) and data.

#ifndef AppVersion
  #define AppVersion "0.2.5"
#endif

#ifndef StageDir
  #define StageDir "..\dist\star-code-windows-x64"
#endif

#ifndef OutputDir
  #define OutputDir "..\dist"
#endif

#define AppName "Star Code"
#define AppPublisher "hidesname"
#define AppURL "https://github.com/hidesname/starcode"
#define AppExeName "Star Code.exe"

[Setup]
AppId={{7D84B4A9-3C2D-4C1F-A8B5-9C6E2E8C4D11}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher={#AppPublisher}
AppPublisherURL={#AppURL}
AppSupportURL={#AppURL}/issues
AppUpdatesURL={#AppURL}/releases
DefaultDirName={localappdata}\Programs\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
LicenseFile=..\LICENSE
PrivilegesRequired=admin
; Intentional: keep %LOCALAPPDATA%\Programs\Star Code so upgrades preserve existing .star-data
UsedUserAreasWarning=no
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
OutputDir={#OutputDir}
OutputBaseFilename=StarCode-Setup-x64
SetupIconFile=..\crates\star-desktop\assets\star-code.ico
UninstallDisplayIcon={app}\{#AppExeName}
UninstallDisplayName={#AppName}
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
RestartApplications=no
ChangesEnvironment=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "spanish"; MessagesFile: "compiler:Languages\Spanish.isl"
Name: "german"; MessagesFile: "compiler:Languages\German.isl"
Name: "french"; MessagesFile: "compiler:Languages\French.isl"
Name: "japanese"; MessagesFile: "compiler:Languages\Japanese.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Files]
Source: "{#StageDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExeName}"; WorkingDir: "{app}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExeName}"; WorkingDir: "{app}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#AppExeName}"; WorkingDir: "{app}"; Description: "{cm:LaunchProgram,{#StringChange(AppName, '&', '&&')}}"; Flags: nowait postinstall skipifsilent shellexec

[Code]
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  ResultCode: Integer;
begin
  { Ensure any running (elevated) Star Code instance is closed cleanly before replacing files }
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/IM "Star Code.exe" /T /F', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Sleep(300);
  Result := '';
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssInstall then
  begin
    { Remove legacy per-user uninstall entry from <= v0.2.3 so Installed Apps has no duplicate }
    RegDeleteKeyIncludingSubkeys(
      HKCU,
      'Software\Microsoft\Windows\CurrentVersion\Uninstall\{7D84B4A9-3C2D-4C1F-A8B5-9C6E2E8C4D11}_is1'
    );
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  DataDir: String;
  ResultCode: Integer;
begin
  if CurUninstallStep = usUninstall then
  begin
    Exec(ExpandConstant('{sys}\taskkill.exe'), '/IM "Star Code.exe" /T /F', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
    Sleep(250);
  end;
  if CurUninstallStep = usPostUninstall then
  begin
    DataDir := ExpandConstant('{app}\.star-data');
    if DirExists(DataDir) and not UninstallSilent then
    begin
      if MsgBox('Do you also want to delete Star Code''s local data (threads, projects, and settings)?' + #13#10 +
                'Your API keys in Windows Credential Manager are unaffected.',
                mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES then
      begin
        DelTree(DataDir, True, True, True);
        RemoveDir(ExpandConstant('{app}'));
      end;
    end;
  end;
end;
