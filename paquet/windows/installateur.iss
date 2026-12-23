; Installateur Windows (Inno Setup), pour l'utilisateur courant : pas de droits administrateur.
#define Version GetVersionNumbersString("..\..\target\release\vigie.exe")

[Setup]
AppId={{6E0B8B5B-6E0A-4C57-9C5B-0D6A1E9D7F21}
AppName=Vigie
AppVersion={#Copy(Version, 1, RPos(".", Version) - 1)}
AppPublisher=ToEvenStay
AppPublisherURL=https://vigie.toevenstay.com
DefaultDirName={autopf}\Vigie
DisableProgramGroupPage=yes
DisableDirPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
OutputDir=..\..\dist
OutputBaseFilename=Vigie-Setup
SetupIconFile=vigie.ico
UninstallDisplayIcon={app}\vigie.exe
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
CloseApplications=force
RestartApplications=no

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "fr"; MessagesFile: "compiler:Languages\French.isl"

[Files]
Source: "..\..\target\release\vigie.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Vigie"; Filename: "{app}\vigie.exe"

[Run]
Filename: "{app}\vigie.exe"; Description: "{cm:LaunchProgram,Vigie}"; Flags: nowait postinstall skipifsilent

[UninstallRun]
Filename: "{sys}\taskkill.exe"; Parameters: "/IM vigie.exe /F"; Flags: runhidden; RunOnceId: "Fermer"

[Registry]
; Écrite par l'app si l'on choisit de l'ouvrir au démarrage : la désinstallation la retire.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: none; ValueName: "Vigie"; Flags: uninsdeletevalue dontcreatekey
