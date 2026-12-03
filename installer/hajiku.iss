; Hajiku Windows インストーラー (Inno Setup 6)
; scripts\build-windows.ps1 から ISCC で作る。/DAppVersion=x.y.z で版を指定

#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif
; [Code] の文字列ではかっこを重ねない ({{ は [Setup] などの欄だけの書き方)
#define Clsid "{EA8EC54E-5FEB-415C-9DC6-F03C30015F00}"
#define Profile "{43337C18-EC4B-4075-AD07-3557898300E0}"

[Setup]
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
OutputBaseFilename=Hajiku-Setup-{#AppVersion}
Compression=lzma2/max
SolidCompression=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=admin
MinVersion=10.0.17763
LicenseFile=..\LICENSE
UninstallDisplayName=Hajiku (日本語入力)
; 使用中の DLL を置き換えるので、必要なら再起動
RestartIfNeededByRun=no
CloseApplications=no

[Languages]
Name: "ja"; MessagesFile: "compiler:Languages\Japanese.isl"

[Files]
; 64bit アプリ用 (regserver: インストール時に登録、アンインストール時に解除)
Source: "..\target\x86_64-pc-windows-msvc\release\hajiku_tsf.dll"; DestDir: "{app}"; Flags: ignoreversion regserver restartreplace uninsrestartdelete
; 32bit アプリ用
Source: "..\target\i686-pc-windows-msvc\release\hajiku_tsf.dll"; DestDir: "{app}\x86"; Flags: ignoreversion regserver 32bit restartreplace uninsrestartdelete
; 辞書
Source: "..\dict\dict.db"; DestDir: "{app}\dict"; Flags: ignoreversion
Source: "..\dict\conn.bin"; DestDir: "{app}\dict"; Flags: ignoreversion
; ライセンス
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\NOTICE.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\licenses\*"; DestDir: "{app}\licenses"; Flags: ignoreversion

[Code]
// 入力方式の一覧に追加 / 削除 (input.dll の InstallLayoutOrTip)
function InstallLayoutOrTip(psz: String; dwFlags: DWORD): BOOL;
  external 'InstallLayoutOrTip@input.dll stdcall';

const
  ILOT_UNINSTALL = $00000001;
  TipId = '0411:{#Clsid}{#Profile}';

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
  begin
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
FinishedLabel=Hajiku をインストールしました。%n%nWin + Space で「Hajiku」に切り替え、半角/全角 キーで日本語入力を始めます。%n%n開いていたアプリでは、アプリを開き直すと使えるようになります。
