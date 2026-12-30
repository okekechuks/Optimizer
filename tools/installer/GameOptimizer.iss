; The install wizard (GO-075). It carries the package made by
; Build-Package.ps1 and runs that package's own Install.ps1, so there is one
; install path. Build it with Build-Setup.ps1.

#ifndef Package
  #error Run Build-Setup.ps1, which passes /DPackage, /DAppVersion and /DOutDir.
#endif
#define Portfolio "https://mycmsportfolio.vercel.app/"
; Only administrators can write here, so the files cannot be swapped between
; being unpacked and being run.
#define Unpacked "{commonpf64}\GameOptimizer\.setup"

[Setup]
AppName=Game Optimizer
AppVersion={#AppVersion}
AppPublisher=Game Optimizer
VersionInfoVersion={#AppVersion}
PrivilegesRequired=admin
ArchitecturesAllowed=x64os
ArchitecturesInstallIn64BitMode=x64os
MinVersion=10.0.26100
; Install.ps1 chooses the folder and adds the Installed apps entry, and
; Uninstall.ps1 removes the product, so Setup does neither.
CreateAppDir=no
Uninstallable=no
CloseApplications=no
DisableWelcomePage=no
DisableProgramGroupPage=yes
WizardStyle=modern
InfoBeforeFile=setup-notice.txt
OutputDir={#OutDir}
OutputBaseFilename=GameOptimizer-{#AppVersion}-Setup
Compression=lzma2/max
SolidCompression=yes
SetupLogging=yes

[Dirs]
Name: "{#Unpacked}"; Flags: deleteafterinstall

[Files]
Source: "{#Package}\*"; DestDir: "{#Unpacked}"; Flags: ignoreversion deleteafterinstall

[Run]
Filename: "{commonpf64}\GameOptimizer\game-optimizer.exe"; Description: "Start Game Optimizer"; Flags: postinstall nowait runasoriginaluser skipifsilent; Check: WasInstalled

[Code]
var
  Installed: Boolean;

function WasInstalled: Boolean;
begin
  Result := Installed;
end;

// Adds each line to the setup log and keeps the last few to show on failure.
procedure Keep(const Lines: TArrayOfString; var Said: String);
var
  I: Integer;
begin
  for I := 0 to GetArrayLength(Lines) - 1 do
  begin
    Log(Lines[I]);
    if (I >= GetArrayLength(Lines) - 6) and (Trim(Lines[I]) <> '') then
      Said := Said + Lines[I] + #13#10;
  end;
end;

procedure RunInstallScript;
var
  Dir, Params, Said: String;
  ResultCode: Integer;
  Output: TExecOutput;
begin
  Dir := ExpandConstant('{#Unpacked}');
  Params := '-NoProfile -ExecutionPolicy Bypass -File "' + Dir + '\Install.ps1" -NoLaunch';
  WizardForm.StatusLabel.Caption := 'Installing the service and the app...';
  Installed := ExecAndCaptureOutput(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'),
    Params, Dir, SW_HIDE, ewWaitUntilTerminated, ResultCode, Output) and (ResultCode = 0);
  Said := '';
  Keep(Output.StdOut, Said);
  Keep(Output.StdErr, Said);
  if not Installed then
    SuppressibleMsgBox('Game Optimizer was not installed.' + #13#10#13#10 + Said,
      mbCriticalError, MB_OK, IDOK);
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  ErrorCode: Integer;
begin
  if CurStep = ssPostInstall then
    RunInstallScript;
  // The browser opens as the signed-in user, never as administrator.
  if (CurStep = ssDone) and Installed and not WizardSilent then
    ShellExecAsOriginalUser('open', '{#Portfolio}', '', '', SW_SHOWNORMAL, ewNoWait, ErrorCode);
end;

procedure CurPageChanged(CurPageID: Integer);
begin
  if (CurPageID = wpFinished) and not Installed then
  begin
    WizardForm.FinishedHeadingLabel.Caption := 'Game Optimizer was not installed';
    WizardForm.FinishedLabel.Caption :=
      'Nothing was opened. Put right what the message said, then run Setup again.';
  end;
end;

function GetCustomSetupExitCode: Integer;
begin
  if Installed then
    Result := 0
  else
    Result := 1;
end;
