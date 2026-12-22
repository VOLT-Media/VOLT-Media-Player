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
