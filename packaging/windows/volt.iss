; One Inno Setup definition for both VOLT Windows apps. build-installers.ps1 passes
; /DProductName /DExeName /DAppId /DSourceDir /DAppVersion /DIconFile /DOutputDir /DOutputName.
; AppId is fixed per product and arrives already escaped as {{GUID}. Never change it, or upgrades break.

#ifndef ProductName
  #error ProductName is required
#endif

[Setup]
AppId={#AppId}
AppName={#ProductName}
AppVersion={#AppVersion}
AppVerName={#ProductName} {#AppVersion}
AppPublisher=VOLT Media
AppPublisherURL=https://github.com/VOLT-Media/VOLT-Media-Player
AppSupportURL=https://github.com/VOLT-Media/VOLT-Media-Player#readme
DefaultDirName={autopf}\{#ProductName}
DefaultGroupName={#ProductName}
DisableProgramGroupPage=yes
PrivilegesRequired=admin
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
LicenseFile=license.rtf
SetupIconFile={#IconFile}
UninstallDisplayIcon={app}\{#ExeName}
OutputDir={#OutputDir}
OutputBaseFilename={#OutputName}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
#ifdef Sign
SignTool=volt
SignedUninstaller=yes
#endif

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{group}\{#ProductName}"; Filename: "{app}\{#ExeName}"
Name: "{autodesktop}\{#ProductName}"; Filename: "{app}\{#ExeName}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#ExeName}"; Description: "{cm:LaunchProgram,{#ProductName}}"; Flags: nowait postinstall skipifsilent

[Code]
// Windows keeps the files of a running app, so VOLT has to close first. Inno Setup does nothing
// about that when it removes an app. When it updates one it asks Windows to close it, which works
// for the player but not for the server, whose programs have no windows of their own.
var
  ReopenApp: Boolean;
  ReopenParameters: String;

// Found by its path: the player and the server's own program have the same file name.
function RunningApp(var Parameters: String): Integer;
var
  Locator, Service, Found: Variant;
  App, Path: String;
begin
  Result := 0;
  Parameters := '';
  App := ExpandConstant('{app}\{#ExeName}');
  Path := App;
  StringChangeEx(Path, '\', '\\', True);
  try
    Locator := CreateOleObject('WbemScripting.SWbemLocator');
    Service := Locator.ConnectServer('.', 'root\CIMV2');
    Found := Service.ExecQuery('SELECT ProcessId, CommandLine FROM Win32_Process WHERE ExecutablePath = "' + Path + '"');
    if Found.Count > 0 then
    begin
      Result := Found.ItemIndex(0).ProcessId;
      Parameters := Found.ItemIndex(0).CommandLine;
      if Copy(Parameters, 1, 1) = '"' then
        Delete(Parameters, 1, Length(App) + 2)
      else
        Delete(Parameters, 1, Length(App));
      Parameters := Trim(Parameters);
    end;
  except
    Log('Could not look for a running app: ' + GetExceptionMessage);
  end;
end;

procedure CloseApp;
var
  Process, Seconds, Code: Integer;
  Parameters: String;
begin
  Process := RunningApp(Parameters);
  for Seconds := 1 to 40 do
  begin
    if Process = 0 then
      Exit;
    // Asks it to close, which lets the server finish and close its database.
    Exec(ExpandConstant('{sys}\taskkill.exe'), '/PID ' + IntToStr(Process), '', SW_HIDE, ewWaitUntilTerminated, Code);
    Sleep(1000);
    Process := RunningApp(Parameters);
  end;
  if Process <> 0 then
    Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /T /PID ' + IntToStr(Process), '', SW_HIDE, ewWaitUntilTerminated, Code);
end;

#if ExeName == "Volt_Server.exe"
function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  ReopenApp := RunningApp(ReopenParameters) <> 0;
  if ReopenApp then
    CloseApp;
end;
#endif

// As the person who had it open: the installer itself runs as an administrator.
procedure Reopen;
var
  Code: Integer;
begin
  if ReopenApp then
    ExecAsOriginalUser(ExpandConstant('{app}\{#ExeName}'), ReopenParameters, '', SW_SHOWNORMAL, ewNoWait, Code);
  ReopenApp := False;
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
    Reopen;
end;

// An update that failed or was cancelled leaves the old version, which was running before.
procedure DeinitializeSetup;
begin
  Reopen;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then
    CloseApp;
end;
