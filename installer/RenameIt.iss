; Inno Setup script of the Rename-It! installer.
; Built by the CI: iscc /DAppVersion=x.y.z /DDist=..\dist /DOutputDir=.. RenameIt.iss

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef Dist
  #define Dist "..\dist"
#endif
#ifndef OutputDir
  #define OutputDir ".."
#endif

[Setup]
AppId={{6F0E1E2A-3C55-4B8E-9A55-52454E414D45}
AppName=Rename-It!
AppVersion={#AppVersion}
AppPublisher=Rename-It! contributors
AppPublisherURL=https://github.com/Sommer2019/renameit
DefaultDirName={autopf}\Rename-It!
DefaultGroupName=Rename-It!
DisableProgramGroupPage=yes
; Install for the current user (no admin rights) or for all users.
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
LicenseFile={#Dist}\LICENSE
OutputDir={#OutputDir}
OutputBaseFilename=RenameIt-windows-x64-setup
UninstallDisplayIcon={app}\RenameIt.exe
Compression=lzma2
SolidCompression=yes
WizardStyle=modern

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "contextmenu"; Description: "Add ""Rename with Rename-It!"" to the Explorer context menu"; GroupDescription: "Explorer:"

[Files]
Source: "{#Dist}\RenameIt.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Dist}\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Dist}\NOTICE"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Dist}\THIRD-PARTY-LICENSES.html"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Dist}\Filters\*"; DestDir: "{app}\Filters"; Flags: ignoreversion recursesubdirs

[Icons]
Name: "{group}\Rename-It!"; Filename: "{app}\RenameIt.exe"
Name: "{group}\Example filters"; Filename: "{app}\Filters"
Name: "{group}\{cm:UninstallProgram,Rename-It!}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\Rename-It!"; Filename: "{app}\RenameIt.exe"; Tasks: desktopicon

[Registry]
; Context menu of files, folders and of the background of a folder
; (HKCU or HKLM, depending on the install mode).
Root: HKA; Subkey: "Software\Classes\*\shell\RenameIt"; ValueType: string; ValueData: "Rename with Rename-It!"; Flags: uninsdeletekey; Tasks: contextmenu
Root: HKA; Subkey: "Software\Classes\*\shell\RenameIt"; ValueName: "Icon"; ValueType: string; ValueData: "{app}\RenameIt.exe"; Tasks: contextmenu
Root: HKA; Subkey: "Software\Classes\*\shell\RenameIt\command"; ValueType: string; ValueData: """{app}\RenameIt.exe"" ""%1"""; Tasks: contextmenu
Root: HKA; Subkey: "Software\Classes\Directory\shell\RenameIt"; ValueType: string; ValueData: "Rename with Rename-It!"; Flags: uninsdeletekey; Tasks: contextmenu
Root: HKA; Subkey: "Software\Classes\Directory\shell\RenameIt"; ValueName: "Icon"; ValueType: string; ValueData: "{app}\RenameIt.exe"; Tasks: contextmenu
Root: HKA; Subkey: "Software\Classes\Directory\shell\RenameIt\command"; ValueType: string; ValueData: """{app}\RenameIt.exe"" ""%1"" /R"; Tasks: contextmenu
Root: HKA; Subkey: "Software\Classes\Directory\Background\shell\RenameIt"; ValueType: string; ValueData: "Rename with Rename-It!"; Flags: uninsdeletekey; Tasks: contextmenu
Root: HKA; Subkey: "Software\Classes\Directory\Background\shell\RenameIt"; ValueName: "Icon"; ValueType: string; ValueData: "{app}\RenameIt.exe"; Tasks: contextmenu
Root: HKA; Subkey: "Software\Classes\Directory\Background\shell\RenameIt\command"; ValueType: string; ValueData: """{app}\RenameIt.exe"" ""%V"" /R"; Tasks: contextmenu

[Run]
Filename: "{app}\RenameIt.exe"; Description: "{cm:LaunchProgram,Rename-It!}"; Flags: nowait postinstall skipifsilent
