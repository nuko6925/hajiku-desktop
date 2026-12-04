; Hajiku Windows インストーラー (Inno Setup 6)
; scripts\build-windows.ps1 から ISCC で作る。/DAppVersion=x.y.z で版を指定

#ifndef AppVersion
  #define AppVersion "0.1.1"
#endif
; DLL と辞書はインストールごとに別のフォルダ (bin\<ビルド番号>) に入れる。
; 開いているアプリが古い DLL を使っていても上書きせずに済み、再起動が要らない。
; 新しく開いたアプリから新しい DLL が使われる。古いフォルダは次のインストールで消す
#define BuildId GetDateTimeString('yyyymmddhhnnss', '', '')
; [Code] の文字列ではかっこを重ねない ({{ は [Setup] などの欄だけの書き方)
#define Clsid "{EA8EC54E-5FEB-415C-9DC6-F03C30015F00}"
#define Profile "{43337C18-EC4B-4075-AD07-3557898300E0}"

[Setup]
; HKCU は前の版の自動起動の登録を消すためだけに触る
UsedUserAreasWarning=no
AppId={{6B0F3C2A-5E1D-4C7B-9A4E-2D8F1B6C3E90}
AppName=Hajiku
AppVersion={#AppVersion}
AppVerName=Hajiku {#AppVersion}
AppPublisher=Chiffon Technology
AppPublisherURL=https://github.com/nuko6925/hajiku-desktop
DefaultDirName={autopf}\Hajiku
DisableProgramGroupPage=yes
DisableDirPage=yes
OutputDir=..\dist
SetupIconFile=..\data\icon\hajiku.ico
; 「アプリと機能」のアイコン
UninstallDisplayIcon={app}\hajiku-settings.exe
OutputBaseFilename=Hajiku-Setup-{#AppVersion}
Compression=lzma2/max
SolidCompression=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=admin
MinVersion=10.0.17763
LicenseFile=..\LICENSE
UninstallDisplayName=Hajiku (日本語入力)
RestartIfNeededByRun=no
CloseApplications=no

[Languages]
Name: "ja"; MessagesFile: "compiler:Languages\Japanese.isl"

[InstallDelete]
; 0.1.0 の最初の版の置き場所 (使用中なら残る。次のインストールで消える)
Type: files; Name: "{app}\hajiku_tsf.dll"
Type: filesandordirs; Name: "{app}\x86"
Type: filesandordirs; Name: "{app}\dict"

[Files]
; 64bit アプリ用 (regserver: インストール時に登録、アンインストール時に解除)
Source: "..\target\x86_64-pc-windows-msvc\release\hajiku_tsf.dll"; DestDir: "{app}\bin\{#BuildId}"; Flags: ignoreversion regserver
; 32bit アプリ用
Source: "..\target\i686-pc-windows-msvc\release\hajiku_tsf.dll"; DestDir: "{app}\bin\{#BuildId}\x86"; Flags: ignoreversion regserver 32bit
;  オンスクリーンキーボード
Source: "..\target\x86_64-pc-windows-msvc\release\hajiku-osk.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\target\x86_64-pc-windows-msvc\release\hajiku-settings.exe"; DestDir: "{app}"; Flags: ignoreversion
; 辞書 (DLL と同じフォルダの dict\)
Source: "..\dict\dict.db"; DestDir: "{app}\bin\{#BuildId}\dict"; Flags: ignoreversion
Source: "..\dict\conn.bin"; DestDir: "{app}\bin\{#BuildId}\dict"; Flags: ignoreversion
; ライセンス
Source: "register-task.ps1"; Flags: dontcopy
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\NOTICE.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\licenses\*"; DestDir: "{app}\licenses"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Hajiku キーボード"; Filename: "{app}\hajiku-osk.exe"; Comment: "Hajiku のオンスクリーンキーボード (もう一度起動すると隠す)"
Name: "{autoprograms}\Hajiku の設定"; Filename: "{app}\hajiku-settings.exe"; Comment: "ユーザ辞書・学習・入力の動作・外付け入力"

[Registry]
; 前の版のログオン時の起動 (今はタスクスケジューラで管理者権限で起動する)
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: none; ValueName: "Hajiku"; Flags: deletevalue

[UninstallDelete]
; 古い版のフォルダ (使用中のものは残る)
Type: filesandordirs; Name: "{app}\bin"

[UninstallRun]
; アンインストール前に OSK を閉じる
Filename: "{sys}\taskkill.exe"; Parameters: "/IM hajiku-osk.exe /F"; Flags: runhidden; RunOnceId: "KillOsk"
Filename: "{sys}\schtasks.exe"; Parameters: "/Delete /TN ""\Hajiku\Keyboard"" /F"; Flags: runhidden; RunOnceId: "DelTask"

[Code]
// 入力方式の一覧に追加 / 削除 (input.dll の InstallLayoutOrTip)
function InstallLayoutOrTip(psz: String; dwFlags: DWORD): BOOL;
  external 'InstallLayoutOrTip@input.dll stdcall';

const
  ILOT_UNINSTALL = $00000001;
  TipId = '0411:{#Clsid}{#Profile}';

// 上書きインストールの前に、動いている OSK を閉じる (exe が使用中で置き換えられないため)
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Code: Integer;
begin
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/IM hajiku-osk.exe /F', '', SW_HIDE, ewWaitUntilTerminated, Code);
  Result := '';
end;

// bin\ のうち今回の版以外のフォルダを消す (使っているアプリがあるものは消せないので、次の機会に)
procedure RemoveOldBuilds();
var
  F: TFindRec;
  Bin: String;
begin
  Bin := ExpandConstant('{app}\bin\');
  if FindFirst(Bin + '*', F) then
  begin
    try
      repeat
        if (F.Attributes and FILE_ATTRIBUTE_DIRECTORY <> 0) and (F.Name <> '.') and (F.Name <> '..') and (F.Name <> '{#BuildId}') then
          DelTree(Bin + F.Name, True, True, True);
      until not FindNext(F);
    finally
      FindClose(F);
    end;
  end;
end;

// ログオン時に管理者権限 (最上位の特権) で常駐させるタスクを登録して、すぐ起動する
procedure RegisterKeyboardTask();
var
  Code: Integer;
  User, Ps: String;
begin
  ExtractTemporaryFile('register-task.ps1');
  User := GetEnv('USERDOMAIN') + '\' + ExpandConstant('{username}');
  Ps := ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe');
  if (not Exec(Ps, '-NoProfile -ExecutionPolicy Bypass -File "' + ExpandConstant('{tmp}\register-task.ps1') +
      '" -Exe "' + ExpandConstant('{app}\hajiku-osk.exe') + '" -User "' + User + '"',
      '', SW_HIDE, ewWaitUntilTerminated, Code)) or (Code <> 0) then
  begin
    MsgBox('Hajiku キーボードの自動起動の登録に失敗しました (' + IntToStr(Code) + ')。' + #13#10 +
      'スタートメニューの「Hajiku キーボード」から起動できます。', mbInformation, MB_OK);
    exit;
  end;
  Exec(ExpandConstant('{sys}\schtasks.exe'), '/Run /TN "\Hajiku\Keyboard"', '', SW_HIDE, ewWaitUntilTerminated, Code);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
  begin
    RemoveOldBuilds();
    RegisterKeyboardTask();
    if not InstallLayoutOrTip(TipId, 0) then
      MsgBox('入力方式の一覧への追加に失敗しました。' + #13#10 +
        '設定 → 時刻と言語 → 言語と地域 → 日本語 → 言語のオプション → キーボードの追加 から「Hajiku」を追加してください。',
        mbInformation, MB_OK);
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then
    InstallLayoutOrTip(TipId, ILOT_UNINSTALL);
end;

[Messages]
FinishedLabel=Hajiku をインストールしました。%n%nWin + Space で「Hajiku」に切り替え、半角/全角 キーで日本語入力を始めます。オンスクリーンキーボードはスタートメニューの「Hajiku キーボード」から。%n%n開いていたアプリでは、アプリを開き直すと新しい版になります (再起動は要りません)。
