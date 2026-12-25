#if Ver < EncodeVer(6, 7, 4)
  #error Inno Setup 6.7.4 or newer is required.
#endif

[Setup]
AppId={{{#ProductId}}
AppName={#ProductName}
AppVersion={#AppVersion}
VersionInfoVersion={#AppVersion}
DefaultDirName={autopf}\{#ProductName}
DefaultGroupName={#ProductName}
DisableWelcomePage=no
DisableDirPage=no
DisableProgramGroupPage=yes
UsePreviousGroup=no
UsePreviousTasks=no
PrivilegesRequired=admin
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
AppMutex=Local\TrayMon.SingleInstance
RestartApplications=no
UninstallDisplayName={#ProductName}
UninstallDisplayIcon={app}\{#ProductName}.exe
SetupIconFile=..\shared\TrayMon.ico
WizardStyle=modern dynamic windows11
WizardSizePercent=110
WizardImageFile={#Artwork}\banner.png
WizardSmallImageFile={#Artwork}\mark.png
OutputBaseFilename={#ProductName}-{#AppVersion}-Setup-x64
Compression=lzma2
SolidCompression=yes

[Languages]
Name: "ru"; MessagesFile: "compiler:Languages\Russian.isl"

[Messages]
ru.WelcomeLabel1=Установка [name]
ru.WelcomeLabel2=[name] показывает нагрузку, температуры и другие показатели компьютера рядом с часами.%n%nВыберите папку установки и параметры запуска.

[Tasks]
Name: "desktopicon"; Description: "Создать ярлык на рабочем столе"; Flags: unchecked; Check: NeedsDesktopIcon
Name: "autostart"; Description: "Запускать {#ProductName} при входе в Windows"; GroupDescription: "Для вашей учётной записи"; Flags: unchecked
Name: "choosesensors"; Description: "Выбрать показатели при первом запуске"; Check: IsNewInstall

[Files]
Source: "{#Payload}\*"; DestDir: "{app}"; Excludes: "ChooseSensorsOnFirstRun,*.pdb"; Flags: ignoreversion recursesubdirs
Source: "{#Payload}\ChooseSensorsOnFirstRun"; DestDir: "{app}"; Tasks: choosesensors; Check: ShouldChooseSensors

[Icons]
Name: "{group}\{#ProductName}"; Filename: "{app}\{#ProductName}.exe"; WorkingDir: "{app}"
Name: "{group}\Удалить {#ProductName}"; Filename: "{uninstallexe}"
Name: "{commondesktop}\{#ProductName}"; Filename: "{app}\{#ProductName}.exe"; WorkingDir: "{app}"; Check: WantsDesktopIcon

[Run]
Filename: "{app}\{#ProductName}.exe"; WorkingDir: "{app}"; Description: "Открыть {#ProductName}"; Flags: postinstall nowait skipifsilent runascurrentuser

[Code]
var
  PreviousDir: String;
  LegacyUpgrade, OptionsLoaded, AutostartKnown, AutostartFailed: Boolean;
  OptionsShown, ExistingAutostart, LegacyDesktopIcon, ExplicitTasks: Boolean;

function IsNewInstall: Boolean;
begin
  Result := PreviousDir = '';
end;

function ShouldChooseSensors: Boolean;
begin
  Result := IsNewInstall and not FileExists(ExpandConstant('{app}\TrayMon.json')) and
    not FileExists(ExpandConstant('{app}\TrayMon.json.bad'));
end;

function NeedsDesktopIcon: Boolean;
begin
  Result := not FileExists(ExpandConstant('{commondesktop}\{#ProductName}.lnk'));
end;

function HasLegacyFiles(const Dir: String): Boolean;
begin
  Result := ('{#ProductName}' = 'TrayMonR') and FileExists(AddBackslash(Dir) + 'TrayMon.exe') and
    FileExists(AddBackslash(Dir) + 'TrayMon.Provider.dll');
end;

function InitializeSetup: Boolean;
begin
  RegQueryStringValue(HKLM64,
    'Software\Microsoft\Windows\CurrentVersion\Uninstall\{{#ProductId}}_is1',
    'InstallLocation', PreviousDir);
  Result := True;
end;

function RunHelper(const Dir, Params: String; var Value: String): String;
var
  Code, I: Integer;
  Output: TExecOutput;
begin
  Result := '';
  Value := '';
  if not ExecAndCaptureOutput(AddBackslash(Dir) + '{#ProductName}.exe', '--setup ' + Params,
    Dir, SW_HIDE, ewWaitUntilTerminated, Code, Output) then begin
    Result := 'Не удалось запустить модуль установки. ' + SysErrorMessage(Code);
    Exit;
  end;
  for I := 0 to GetArrayLength(Output.StdOut) - 1 do
    Value := Value + Output.StdOut[I] + #13#10;
  Value := Trim(Value);
  if Code = 0 then Exit;
  Result := Value;
  if Result = '' then
    Result := Format('Модуль установки завершился с кодом %d.', [Code]);
end;

function EmbeddedDir: String;
begin
  Result := ExpandConstant('{tmp}\') + '{app}';
end;

function CheckDestination(Target: String): String;
var
  Embedded, Action, Ignored: String;
begin
  Target := RemoveBackslashUnlessRoot(Target);
  if IsNewInstall then
    Action := 'check-new'
  else begin
    if CompareText(RemoveBackslashUnlessRoot(PreviousDir), Target) <> 0 then begin
      Result := 'Для обновления выберите установленную папку. ' + PreviousDir;
      Exit;
    end;
    Action := 'check-update';
  end;
  // Use the embedded copy before writing to or executing from the destination.
  Embedded := EmbeddedDir;
  if not FileExists(AddBackslash(Embedded) + '{#ProductName}.exe') then
    ExtractTemporaryFiles('{app}\*');
  Result := RunHelper(Embedded, Action + ' ' + AddQuotes(Target), Ignored);
end;

function TaskOptionsSpecified: Boolean;
var
  I: Integer;
  Argument: String;
begin
  Result := True;
  for I := 1 to ParamCount do begin
    Argument := Uppercase(ParamStr(I));
    if (Pos('/TASKS=', Argument) = 1) or
      ((Pos('/MERGETASKS=', Argument) = 1) and (Pos('AUTOSTART', Argument) > 0)) then Exit;
  end;
  Result := False;
end;

function LegacyAction(const Action: String; Legacy: Boolean): String;
begin
  Result := Action;
  if Legacy then Result := Action + '-legacy';
end;

procedure LoadOptions;
var
  State, Error: String;
begin
  if OptionsLoaded then Exit;
  OptionsLoaded := True;
  ExplicitTasks := TaskOptionsSpecified;
  if IsNewInstall then Exit;
  LegacyUpgrade := HasLegacyFiles(WizardDirValue);
  if ExplicitTasks then begin
    AutostartKnown := True;
    Exit;
  end;
  Error := RunHelper(EmbeddedDir, LegacyAction('status', LegacyUpgrade) + ' ' +
    AddQuotes(RemoveBackslashUnlessRoot(WizardDirValue)), State);
  AutostartKnown := (Error = '') and ((State = 'enabled') or (State = 'disabled'));
  ExistingAutostart := State = 'enabled';
  Log('Autostart before upgrade: ' + State + ' ' + Error);
  LegacyDesktopIcon := LegacyUpgrade and FileExists(ExpandConstant('{commondesktop}\TrayMon (Rust).lnk'));
end;

procedure CurPageChanged(CurPageID: Integer);
begin
  if (CurPageID <> wpSelectTasks) or OptionsShown or WizardSilent then Exit;
  OptionsShown := True;
  if ExplicitTasks then Exit;
  if ExistingAutostart then WizardSelectTasks('autostart');
  if LegacyDesktopIcon then WizardSelectTasks('desktopicon');
end;

function WantsDesktopIcon: Boolean;
begin
  Result := WizardIsTaskSelected('desktopicon') or
    (WizardSilent and not ExplicitTasks and LegacyDesktopIcon);
end;

function WantsAutostart: Boolean;
begin
  if WizardSilent and not ExplicitTasks then Result := ExistingAutostart
  else Result := WizardIsTaskSelected('autostart');
end;

function NextButtonClick(CurPageID: Integer): Boolean;
var
  Error: String;
begin
  Result := True;
  if CurPageID <> wpSelectDir then Exit;
  Error := CheckDestination(WizardDirValue);
  if Error = '' then begin
    LoadOptions;
    Exit;
  end;
  Log(Error);
  SuppressibleMsgBox(Error, mbError, MB_OK, IDOK);
  Result := False;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := CheckDestination(WizardDirValue);
  if Result = '' then LoadOptions;
end;

procedure RemoveLinkTo(const LinkPath, Target: String);
var
  Shell, Link: Variant;
begin
  if not FileExists(LinkPath) then Exit;
  try
    Shell := CreateOleObject('WScript.Shell');
    Link := Shell.CreateShortcut(LinkPath);
    if CompareText(Link.TargetPath, Target) = 0 then DeleteFile(LinkPath);
  except
    Log(GetExceptionMessage);
  end;
end;

procedure RemoveLegacyFiles;
var
  Dir, Group, Exe: String;
begin
  Dir := ExpandConstant('{app}\');
  Group := ExpandConstant('{commonprograms}\TrayMon (Rust)\');
  Exe := Dir + 'TrayMon.exe';
  RemoveLinkTo(ExpandConstant('{commondesktop}\TrayMon (Rust).lnk'), Exe);
  RemoveLinkTo(Group + 'TrayMon (Rust).lnk', Exe);
  RemoveLinkTo(Group + 'Удалить TrayMon (Rust).lnk', ExpandConstant('{uninstallexe}'));
  RemoveDir(RemoveBackslashUnlessRoot(Group));
  DeleteFile(Exe);
  DeleteFile(Dir + 'TrayMon.Provider.exe');
  DeleteFile(Dir + 'TrayMon.Provider.dll');
  DeleteFile(Dir + 'TrayMon.Provider.deps.json');
  DeleteFile(Dir + 'TrayMon.Provider.runtimeconfig.json');
  DeleteFile(Dir + 'TrayMon.Provider.pdb');
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  Error, Ignored: String;
begin
  if CurStep <> ssPostInstall then Exit;
  if WantsAutostart then
    Error := RunHelper(ExpandConstant('{app}'), LegacyAction('enable', LegacyUpgrade), Ignored)
  else if ExistingAutostart or ExplicitTasks then
    Error := RunHelper(ExpandConstant('{app}'), LegacyAction('disable', LegacyUpgrade), Ignored);
  if Error = '' then begin
    if LegacyUpgrade and (AutostartKnown or WantsAutostart) then RemoveLegacyFiles;
    Exit;
  end;
  AutostartFailed := True;
  Error := '{#ProductName} установлен. Не удалось изменить автозапуск.' + #13#10 + Error;
  Log(Error);
  SuppressibleMsgBox(Error, mbError, MB_OK, IDOK);
end;

function GetCustomSetupExitCode: Integer;
begin
  Result := 0;
  if AutostartFailed then Result := 10;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Dir, Error, Ignored: String;
begin
  if CurUninstallStep <> usUninstall then Exit;
  Dir := ExpandConstant('{app}');
  Error := RunHelper(Dir, LegacyAction('disable', HasLegacyFiles(Dir)), Ignored);
  if Error <> '' then
    RaiseException('Не удалось проверить или удалить задачу автозапуска.' + #13#10 + Error);
  if Ignored <> '' then begin
    Log(Ignored);
    SuppressibleMsgBox(Ignored, mbInformation, MB_OK, IDOK);
  end;
end;
