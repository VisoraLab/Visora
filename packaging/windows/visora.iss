; The installer of Visora for Windows (Inno Setup 6.3 or later), for the current user: neither the
; first install nor an update asks for an administrator. Compiled by build.ps1, which gives:
;   Variant   release or nightly, installed side by side
;   Arch      x86_64 or aarch64
;   Version   as the user reads it
;   Numbers   the same in numbers, for the properties of the file
;   App, Server       the programs, without `.exe`
;   Libraries, Runtime    the folders of the DLLs of FFmpeg and of the C runtime
;   OutputDir, OutputBaseFilename
;
; The app updates itself with it (crates/desktop/src/update.rs):
;   /SILENT /UPDATE=1 /WAITFOR=<pid>
; waits for that process to end, replaces the files, and opens the app again.

#if Variant == "nightly"
  #define Name "Visora Nightly"
  #define Id "io.github.VisoraLab.Visora.Nightly"
  #define Exe "visora-nightly"
  #define Icon "icon-nightly.ico"
#else
  #define Name "Visora"
  #define Id "io.github.VisoraLab.Visora"
  #define Exe "visora"
  #define Icon "icon.ico"
#endif
#if Arch == "aarch64"
  #define Processors "arm64"
#else
  ; Those of ARM run it too, more slowly.
  #define Processors "x64compatible"
#endif
#define Root SourcePath + "..\..\"
; Those of `engine::media`, for the app to be offered in "Open With".
#define Extensions "3g2 3gp asf avi divx f4v flv m2ts m2v m4v mkv mov mp4 mpeg mpg mts mxf ogm ogv rm rmvb ts vob webm wmv aac ac3 aif aiff alac ape dts flac m4a m4b mka mp3 oga ogg opus wav wma wv"

[Setup]
AppId={#Id}
AppName={#Name}
AppVersion={#Version}
AppVerName={#Name} {#Version}
AppPublisher=VisoraLab
AppPublisherURL=https://github.com/VisoraLab/Visora
VersionInfoVersion={#Numbers}
DefaultDirName={autopf}\{#Name}
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed={#Processors}
ArchitecturesInstallIn64BitMode={#Processors}
MinVersion=10.0.17763
SetupIconFile={#Root}assets\windows\{#Icon}
UninstallDisplayIcon={app}\{#Exe}.exe
UninstallDisplayName={#Name}
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
OutputDir={#OutputDir}
OutputBaseFilename={#OutputBaseFilename}
ChangesAssociations=yes
; What still runs once `PrepareToInstall` is done.
CloseApplications=force
RestartApplications=no

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "fr"; MessagesFile: "compiler:Languages\French.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[InstallDelete]
; Those of an older FFmpeg have other names.
Type: files; Name: "{app}\*.dll"

[Files]
Source: "{#App}.exe"; DestDir: "{app}"; DestName: "{#Exe}.exe"; Flags: ignoreversion
Source: "{#Server}.exe"; DestDir: "{app}"; DestName: "{#Exe}-server.exe"; Flags: ignoreversion
Source: "{#Libraries}\*.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Runtime}\vcruntime140.dll"; DestDir: "{app}"; Flags: ignoreversion
; Not every version of the compiler has it for ARM.
#if Arch == "x86_64" || FileExists(Runtime + "\vcruntime140_1.dll")
Source: "{#Runtime}\vcruntime140_1.dll"; DestDir: "{app}"; Flags: ignoreversion
#endif
Source: "{#Root}LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion

[Icons]
; Named as the app names itself (`set_app_identity`), for Windows to know it by its name and its
; icon in the media controls.
Name: "{autoprograms}\{#Name}"; Filename: "{app}\{#Exe}.exe"; AppUserModelID: "{#Id}"
; Shares the library without opening the app, which starts the server: that one is a program of the
; console, whose window would be seen.
Name: "{autoprograms}\{#Name} Server"; Filename: "{app}\{#Exe}.exe"; Parameters: "--share"; Comment: "Share your library with your other devices"; AppUserModelID: "{#Id}.Server"
Name: "{autodesktop}\{#Name}"; Filename: "{app}\{#Exe}.exe"; AppUserModelID: "{#Id}"; Tasks: desktopicon

[Registry]
; Offered in "Open With" and in the default apps of the system, without taking any type of file.
Root: HKA; Subkey: "Software\Classes\{#Id}"; ValueType: string; ValueData: "{#Name}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\{#Id}\DefaultIcon"; ValueType: string; ValueData: "{app}\{#Exe}.exe,0"
Root: HKA; Subkey: "Software\Classes\{#Id}\shell\open\command"; ValueType: string; ValueData: """{app}\{#Exe}.exe"" ""%1"""
Root: HKA; Subkey: "Software\{#Id}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\{#Id}\Capabilities"; ValueType: string; ValueName: "ApplicationName"; ValueData: "{#Name}"
Root: HKA; Subkey: "Software\{#Id}\Capabilities"; ValueType: string; ValueName: "ApplicationDescription"; ValueData: "A media player"
Root: HKA; Subkey: "Software\RegisteredApplications"; ValueType: string; ValueName: "{#Name}"; ValueData: "Software\{#Id}\Capabilities"; Flags: uninsdeletevalue
#define Extension
#define Rest
#sub Associate
Root: HKA; Subkey: "Software\Classes\.{#Extension}\OpenWithProgids"; ValueType: string; ValueName: "{#Id}"; ValueData: ""; Flags: uninsdeletevalue uninsdeletekeyifempty
Root: HKA; Subkey: "Software\{#Id}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".{#Extension}"; ValueData: "{#Id}"
#endsub
#for {Rest = Extensions + " "; Pos(" ", Rest) > 0; Rest = Copy(Rest, Pos(" ", Rest) + 1)} \
  Extension = Copy(Rest, 1, Pos(" ", Rest) - 1), Associate

[Run]
Filename: "{app}\{#Exe}.exe"; Parameters: "--share"; Flags: nowait; Check: WasSharing
Filename: "{app}\{#Exe}.exe"; Flags: nowait; Check: IsUpdate
Filename: "{app}\{#Exe}.exe"; Description: "{cm:LaunchProgram,{#Name}}"; Flags: nowait postinstall skipifsilent

[UninstallRun]
Filename: "{app}\{#Exe}-server.exe"; Parameters: "stop"; Flags: runhidden; RunOnceId: "StopServer"

[Code]
const
  SYNCHRONIZE = $00100000;
  { How long the app has to write its files and end, in milliseconds. }
  CLOSING_TIME = 15000;

var
  Sharing: Boolean;

function OpenProcess(Access: Cardinal; Inherit: Integer; Id: Cardinal): THandle;
  external 'OpenProcess@kernel32.dll stdcall';
function WaitForSingleObject(Handle: THandle; Milliseconds: Cardinal): Cardinal;
  external 'WaitForSingleObject@kernel32.dll stdcall';
function CloseHandle(Handle: THandle): Integer;
  external 'CloseHandle@kernel32.dll stdcall';

{ The app started this installer to update itself. }
function IsUpdate: Boolean;
begin
  Result := ExpandConstant('{param:UPDATE|0}') = '1';
end;

{ The library was shared, by a server that was stopped to replace it. }
function WasSharing: Boolean;
begin
  Result := Sharing;
end;

{ Before Setup looks for the files in use. }
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  App: THandle;
  Server: String;
  Code: Integer;
begin
  App := OpenProcess(SYNCHRONIZE, 0, StrToIntDef(ExpandConstant('{param:WAITFOR|0}'), 0));
  if App <> 0 then
  begin
    WaitForSingleObject(App, CLOSING_TIME);
    CloseHandle(App);
  end;
  { It fails if no server runs. }
  Server := ExpandConstant('{app}\{#Exe}-server.exe');
  if FileExists(Server) then
    Sharing := Exec(Server, 'stop', '', SW_HIDE, ewWaitUntilTerminated, Code) and (Code = 0);
  Result := '';
end;
