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
// Inno Setup closes a running app before an update, but not before removing it, and Windows
// keeps the files of a running app. Found by its path: the player and the server's own
// program have the same file name.
function RunningApp: Integer;
var
  Locator, Service, Found: Variant;
  Path: String;
begin
  Result := 0;
  Path := ExpandConstant('{app}\{#ExeName}');
  StringChangeEx(Path, '\', '\\', True);
  try
    Locator := CreateOleObject('WbemScripting.SWbemLocator');
    Service := Locator.ConnectServer('.', 'root\CIMV2');
    Found := Service.ExecQuery('SELECT ProcessId FROM Win32_Process WHERE ExecutablePath = "' + Path + '"');
    if Found.Count > 0 then
      Result := Found.ItemIndex(0).ProcessId;
  except
    Log('Could not look for a running app: ' + GetExceptionMessage);
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Process, Seconds, Code: Integer;
begin
  if CurUninstallStep <> usUninstall then
    Exit;
  Process := RunningApp;
  for Seconds := 1 to 40 do
  begin
    if Process = 0 then
      Exit;
    // Asks it to close, which lets the server finish and close its database.
    Exec(ExpandConstant('{sys}\taskkill.exe'), '/PID ' + IntToStr(Process), '', SW_HIDE, ewWaitUntilTerminated, Code);
    Sleep(1000);
    Process := RunningApp;
  end;
  if Process <> 0 then
    Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /T /PID ' + IntToStr(Process), '', SW_HIDE, ewWaitUntilTerminated, Code);
end;
