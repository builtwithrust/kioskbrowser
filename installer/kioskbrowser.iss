; The setup.exe, made by tools/package.py with Inno Setup 6. For the signed-in account, without administrator rights: the
; program keeps settings, logs and the browser's data beside itself, so its folder must be one it may write to.
;   /VERYSILENT              asks nothing            /DIR="C:\KioskBrowser"   another folder
;   /START=0                 does not start it at the end
; An update keeps settings and logs. Uninstalling leaves them too: only what setup put there is removed.

#define Name "Kiosk Browser"

[Setup]
AppId={{98684B97-2624-4460-84E4-2ECAC754535B}
AppName={#Name}
AppVersion={#Version}
AppVerName={#Name} {#Version}
AppPublisher=builtwithrust
AppPublisherURL=https://github.com/builtwithrust/kioskbrowser
AppSupportURL=https://github.com/builtwithrust/kioskbrowser
VersionInfoVersion={#Version}
PrivilegesRequired=lowest
DefaultDirName={localappdata}\KioskBrowser
DisableDirPage=no
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.22000
OutputDir={#Out}
OutputBaseFilename=KioskBrowser-{#Version}-setup
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\kioskbrowser.exe
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
; Closed by the program itself (`kioskbrowser close`), so that its log is finished.
CloseApplications=no

[Files]
Source: "{#Files}\kioskbrowser.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Files}\README.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Files}\LICENSE.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#Name}"; Filename: "{app}\kioskbrowser.exe"

[Run]
Filename: "{app}\kioskbrowser.exe"; Description: "Start {#Name}"; Flags: nowait postinstall skipifsilent
Filename: "{app}\kioskbrowser.exe"; Flags: nowait skipifnotsilent; Check: Start

[UninstallRun]
Filename: "{app}\kioskbrowser.exe"; Parameters: "close --forget-startup"; Flags: runhidden; RunOnceId: "close"

[Code]
function Start: Boolean;
begin
  Result := ExpandConstant('{param:START|1}') <> '0';
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Code: Integer;
begin
  ExtractTemporaryFile('kioskbrowser.exe');
  if not Exec(ExpandConstant('{tmp}\kioskbrowser.exe'), 'close', '', SW_HIDE, ewWaitUntilTerminated, Code) or (Code <> 0) then
    Result := 'Kiosk Browser is running and could not be closed. Close it and try again.';
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
begin
  if (Step = usPostUninstall) and not UninstallSilent and DirExists(ExpandConstant('{app}')) then
    MsgBox('Your settings and logs are still in ' + ExpandConstant('{app}') + '. Delete the folder if you don''t need them.', mbInformation, MB_OK);
end;
