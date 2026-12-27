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
UninstallDisplayIcon={app}\borrowdisc-gui.exe
CloseApplications=yes
Compression=lzma2
SolidCompression=yes
WizardStyle=modern

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

; Uninstalling removes only these files. Documents\BorrowDisc (BIOS, saves and
; settings) is never touched.
[Files]
Source: "..\target\release\borrowdisc-gui.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\target\release\borrowdisc-cli.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\BorrowDisc"; Filename: "{app}\borrowdisc-gui.exe"
Name: "{autodesktop}\BorrowDisc"; Filename: "{app}\borrowdisc-gui.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\borrowdisc-gui.exe"; Description: "{cm:LaunchProgram,BorrowDisc}"; Flags: nowait postinstall skipifsilent
