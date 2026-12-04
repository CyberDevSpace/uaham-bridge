; The Windows installers of UaHam Bridge, for Inno Setup 7. CI builds them
; from the root of the repository, after the programs:
;
;   ISCC.exe /DVersion=<the version in Cargo.toml> /DArch=x64 installer\uaham-bridge.iss
;   ISCC.exe /DVersion=<the version in Cargo.toml> /DArch=arm64 installer\uaham-bridge.iss
;
; and the setup files come out in dist\.
;
; The program is installed for the one user who runs the setup, without
; administrator rights, into %LOCALAPPDATA%\Programs\UaHam Bridge: the bridge
; updates itself when its «Update» button is pressed, and it can write there.
; It does so by running the new setup with
;
;   /SILENT /SUPPRESSMSGBOXES /NORESTART /SP- /RELAUNCH=1
;
; which installs over this one and starts the bridge again.

#ifndef Version
  #error Give the version: ISCC.exe /DVersion=<the version in Cargo.toml> /DArch=<x64 or arm64>
#endif
#ifndef Arch
  #error Give the architecture: ISCC.exe /DVersion=<the version in Cargo.toml> /DArch=<x64 or arm64>
#endif
#if Arch == "x64"
  #define Target "x86_64-pc-windows-msvc"
  #define Allowed "x64compatible"
#elif Arch == "arm64"
  #define Target "aarch64-pc-windows-msvc"
  #define Allowed "arm64"
#else
  #error Arch is x64 or arm64
#endif

[Setup]
; how Windows knows the program; a new value would install an update beside
; the program instead of over it
AppId={{6F3C2B9E-4D1A-4E7B-9C55-2A8F1D0B7E43}
AppName=UaHam Bridge
AppVersion={#Version}
AppVerName=UaHam Bridge {#Version}
AppPublisher=Petro Ostapuk
AppPublisherURL=https://github.com/CyberDev-space/uaham-bridge
AppSupportURL=https://uahamaward.com/account/bridge
VersionInfoVersion={#Version}
ArchitecturesAllowed={#Allowed}
ArchitecturesInstallIn64BitMode={#Allowed}
DefaultDirName={autopf}\UaHam Bridge
DisableProgramGroupPage=yes
DisableDirPage=auto
PrivilegesRequired=lowest
MinVersion=10.0
; the running bridge is closed before its file is replaced, and an update
; started from the bridge has already left by the time this runs
CloseApplications=yes
RestartApplications=no
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\uaham-bridge.exe
UninstallDisplayName=UaHam Bridge
WizardStyle=modern
ShowLanguageDialog=auto
LicenseFile=..\LICENSE
OutputDir=..\dist
OutputBaseFilename=uaham-bridge-{#Version}-windows-{#Arch}-setup

[Languages]
Name: "uk"; MessagesFile: "compiler:Languages\Ukrainian.isl"
Name: "en"; MessagesFile: "compiler:Default.isl"

[CustomMessages]
uk.Autostart=Запускати міст разом із Windows (згорнутим у трей)
en.Autostart=Start the bridge with Windows (minimized to the tray)

[Tasks]
Name: "autostart"; Description: "{cm:Autostart}"; Flags: unchecked
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "..\target\{#Target}\release\uaham-bridge.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\UaHam Bridge"; Filename: "{app}\uaham-bridge.exe"
Name: "{autodesktop}\UaHam Bridge"; Filename: "{app}\uaham-bridge.exe"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "UaHam Bridge"; ValueData: """{app}\uaham-bridge.exe"" -minimized"; Tasks: autostart; Flags: uninsdeletevalue

[Run]
Filename: "{app}\uaham-bridge.exe"; Description: "{cm:LaunchProgram,UaHam Bridge}"; Flags: nowait postinstall skipifsilent
; an update the bridge started: it closed itself to be replaced
Filename: "{app}\uaham-bridge.exe"; Flags: nowait; Check: Relaunching

[UninstallRun]
; a bridge left running would hold its file, and its icon in the tray
Filename: "{sys}\WindowsPowerShell\v1.0\powershell.exe"; Parameters: "-NoProfile -NonInteractive -Command ""Get-Process uaham-bridge -ErrorAction SilentlyContinue | Where-Object {{ $_.Path -eq '{app}\uaham-bridge.exe' } | Stop-Process -Force"""; Flags: runhidden; RunOnceId: "StopBridge"

[Code]
function Relaunching: Boolean;
begin
  Result := ExpandConstant('{param:RELAUNCH|0}') = '1';
end;
