; Inno Setup 6 script for Lecteur IPTV d'Anthony (Windows x64)
; Bundles iptv-player.exe (static CRT, zero VCRuntime dependency) + libmpv-2.dll

#ifndef MyAppVersion
  #define MyAppVersion "0.1.3"
#endif

#define MyAppName "Lecteur IPTV d'Anthony"
#define MyAppPublisher "Anthony Moreira"
#define MyAppURL "https://github.com/anthonyMoreira/iptv-player"
#define MyAppExeName "iptv-player.exe"

[Setup]
AppId={{8E4C7A92-3F61-4C5E-9A2B-7D1F5E8C3B40}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}/issues
AppUpdatesURL={#MyAppURL}/releases
DefaultDirName={autopf}\{#MyAppName}
DefaultGroupName={#MyAppName}
AllowNoIcons=yes
; Per-user install by default (%LOCALAPPDATA%\Programs\Lecteur IPTV d'Anthony) so the in-app
; GitHub auto-updater (self-replace) can update iptv-player.exe without UAC prompts.
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\dist
OutputBaseFilename=iptv-player-setup-windows-x86_64
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\{#MyAppExeName}
UninstallDisplayName={#MyAppName}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
CloseApplications=force
RestartApplications=no
DisableProgramGroupPage=auto

[Languages]
Name: "french"; MessagesFile: "compiler:Languages\French.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[CustomMessages]
french.DesktopIconTask=Créer un raccourci sur le Bureau
english.DesktopIconTask=Create a desktop shortcut
french.StartupIconTask=Lancer {#MyAppName} automatiquement au démarrage de Windows
english.StartupIconTask=Launch Anthony IPTV Player automatically at Windows startup
french.LaunchApp=Lancer {#MyAppName}
english.LaunchApp=Launch Anthony IPTV Player
french.UninstallShortcut=Désinstaller {#MyAppName}
english.UninstallShortcut=Uninstall Anthony IPTV Player

[Tasks]
Name: "desktopicon"; Description: "{cm:DesktopIconTask}"; GroupDescription: "{cm:AdditionalIcons}"
Name: "startupicon"; Description: "{cm:StartupIconTask}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[InstallDelete]
; Clean up old shortcuts when upgrading from the previous "Lecteur IPTV" name
Type: files; Name: "{group}\Lecteur IPTV.lnk"
Type: files; Name: "{group}\Désinstaller Lecteur IPTV.lnk"
Type: files; Name: "{autodesktop}\Lecteur IPTV.lnk"

[Files]
Source: "..\target\release\{#MyAppExeName}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\libmpv-2.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\compat\vulkan-1.dll"; DestDir: "{app}\compat"; Flags: ignoreversion
Source: "..\assets\icon.ico"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
; Start Menu shortcuts (always installed)
Name: "{group}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; IconFilename: "{app}\icon.ico"
Name: "{group}\{cm:UninstallShortcut}"; Filename: "{uninstallexe}"
; Desktop shortcut (checked by default)
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; IconFilename: "{app}\icon.ico"; Tasks: desktopicon
; Optional Windows Startup folder shortcut
Name: "{userstartup}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; IconFilename: "{app}\icon.ico"; Tasks: startupicon

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:LaunchApp}"; Flags: nowait postinstall skipifsilent
