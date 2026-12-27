; Windows installer, built by the Release workflow:
;   ISCC /DAppVersion=x.y.z installer\borrowdisc.iss

#ifndef AppVersion
  #error Pass /DAppVersion=x.y.z
#endif

[Setup]
; Never change AppId: it is how a newer installer finds the old installation.
AppId={{9282969D-0BF3-445D-8663-2838852F4B54}
AppName=BorrowDisc
AppVersion={#AppVersion}
; Without the version in the name: the app's own updates change the version.
UninstallDisplayName=BorrowDisc
AppPublisher=BorrowDisc project
AppPublisherURL=https://github.com/guru-dadan/borrowdisc
; Installed per user, so updating needs no administrator rights.
PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\BorrowDisc
DisableProgramGroupPage=yes
LicenseFile=..\LICENSE
; The Rust toolchain needs Windows 10.
MinVersion=10.0
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\dist
OutputBaseFilename=BorrowDisc-Setup-{#AppVersion}
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\borrowdisc.exe
CloseApplications=yes
Compression=lzma2
SolidCompression=yes
WizardStyle=modern

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

; The program names used by 0.0.1.
[InstallDelete]
Type: files; Name: "{app}\borrowdisc-gui.exe"
Type: files; Name: "{app}\borrowdisc-cli.exe"

; Uninstalling removes only these files. Documents\BorrowDisc (BIOS, saves and
; settings) is never touched.
[Files]
Source: "..\target\release\borrowdisc.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion

; Left behind if the app was closed right after updating itself.
[UninstallDelete]
Type: files; Name: "{app}\*.old"
Type: filesandordirs; Name: "{app}\.update-*"

[Icons]
Name: "{autoprograms}\BorrowDisc"; Filename: "{app}\borrowdisc.exe"
Name: "{autodesktop}\BorrowDisc"; Filename: "{app}\borrowdisc.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\borrowdisc.exe"; Description: "{cm:LaunchProgram,BorrowDisc}"; Flags: nowait postinstall skipifsilent
