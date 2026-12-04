# Hajiku Desktop

[Hajiku](https://github.com/nuko6925/hajiku)(iOS 風フリック入力の Android IME)の変換エンジンとフリック入力を、Windows と Linux の IME に移植するプロジェクトです。

> **開発中**: 共通コア・Linux(fcitx5)版・オンスクリーンキーボード(Wayland)が動きます。Windows(TSF)版とそのオンスクリーンキーボードは試作です。

## 構成

```
crates/hajiku-core/   共通コア (Rust)。変換・ローマ字・フリック合成・学習・ユーザ辞書と C ABI
  include/hajiku.h    C ABI のヘッダ (fcitx5 / TSF から使う)
crates/hajiku-osk/    オンスクリーンキーボード (Rust、tiny-skia + cosmic-text で描画、Wayland は layer-shell)
crates/hajiku-cli/    動作確認用の CLI
frontends/fcitx5/     Linux: fcitx5 アドオン (C++、コアを静的リンク)
crates/hajiku-tsf/    Windows: TSF テキストサービス (Rust、windows クレート) と候補ウィンドウ (Direct2D / DirectWrite)
installer/            Windows: インストーラー (Inno Setup)
tools/build_dict.py   辞書の生成 (Android 版と同じもの)
scripts/              ビルド・インストール
```

| 予定 | 状態 |
|---|---|
| 共通コア(Rust) | ✅ |
| Linux: fcitx5 アドオン | ✅ |
| オンスクリーンキーボード: Wayland(KDE Plasma / Sway / Hyprland) | ✅ |
| オンスクリーンキーボード: Windows | 試作 |
| Windows: TSF テキストサービス + 候補ウィンドウ + インストーラー | 試作 |
| 設定画面・ユーザ辞書の管理画面 | 未着手 |

## Android 版と同じところ

コアは Android 版の `Converter.kt` / `Lattice.kt` / `Composer.kt` / `Keys.kt` / `UserDict.kt` と学習の処理をそのまま Rust に移したもので、辞書(`dict.db` / `conn.bin`)も同じものを使います。

- Mozc OSS 辞書 + 連接コストによる文変換、N-best の別案
- 候補の並び: 文全体の変換 → 先頭文節の候補(先頭の文節だけ確定して、残りを続けて変換できる)→ 別案・予測・辞書候補
- 予測変換、濁点・小書きの付け忘れの補正、フリックの打ち間違い補正
- 次単語予測(日本語: 確定した語の品詞に続きやすい語 / 文末の後の接続詞、英語: 例文の頻度)と、その学習
- 絵文字・顔文字の候補、「きょう」「あした」で日付
- ユーザ辞書(Google 日本語入力 / Microsoft IME / ATOK のテキスト、Mac の「テキスト置換」.plist を読み込める。データベースの形式は Android 版と同じ)
- 12 キーのフリック・トグル入力・↺↻・小゛゜・`^_^`(オンスクリーンキーボード用。iOS と同じ 750ms の連打判定)

## デスクトップ版で足したもの

物理キーボードのローマ字入力(Microsoft IME と同じ綴り。`nn`/`n'`/`xtu`/`ltsu`/`tch`、`z/` `z.` `zh` などの記号も)と、PC の IME の一般的なキー操作です。

| キー | 未確定あり | 変換中 |
|---|---|---|
| Space / ↓ / Tab | 変換(次の候補) | 次の候補 |
| Shift+Space / ↑ / Shift+Tab | 前の候補 | 前の候補 |
| Enter | そのまま確定 | 選んでいる候補を確定(先頭文節の候補なら残りは未確定のまま) |
| 1〜9 | (数字を入力) | そのページの候補を確定 |
| PageUp / PageDown | | 候補のページ送り |
| Esc | 未確定を取り消し | 読みに戻す |
| BackSpace | 1 文字削除 | 読みに戻す |
| ← → / Home End | 未確定の中でカーソル移動 | 読みに戻してカーソル移動 |
| F6 / F7 / F8 | ひらがな / カタカナ / 半角カタカナ | |
| F9 / F10 | 全角英数 / 半角英数(押すたびに 小文字 → 大文字 → 先頭だけ大文字) | |
| 無変換・英数・半角/全角 | 直接入力に切り替え | |
| 変換・ひらがな | ひらがな入力に戻す(未確定ありなら変換) | |

- Shift を押して打った英字と数字は、ローマ字にならずそのまま未確定に入ります
- 確定のあとの次の語の予測は、fcitx5 では既定で出しません(設定で出せます。クリックで入力、キー操作は横取りしません)。オンスクリーンキーボードの候補バーで使う想定です
- パスワード欄では変換せず、学習もしません

## Linux(fcitx5)

```sh
scripts/install-linux.sh          # 辞書の生成 → ビルド → /usr にインストール (sudo)
fcitx5 -r -d                      # fcitx5 を再起動 (KDE Wayland では効かない。下を参照)
```

fcitx5 の設定(`fcitx5-configtool`)で「Hajiku」を追加します。入力欄ごとに最初は直接入力(半角英数)で、半角/全角・変換・ひらがなキーで日本語、半角/全角・無変換・英数キーで戻します(トレイの「あ / A」でも切り替え)。

設定項目: 最初は直接入力にする / OSK を出している間は候補を OSK にだけ出す(既定: オン) / 空白を全角に / 確定のあとに次の語の候補を出す(既定: 出さない) / 候補を縦に並べる / 辞書のディレクトリ。

KDE Plasma の Wayland では fcitx5 は KWin が起動しているので `fcitx5 -r` では入れ替わりません。システム設定 → キーボード → 仮想キーボードで「なし」→「Fcitx 5」と適用し直すか、ログインし直してください(`ps -o lstart= -C fcitx5` の時刻で確認できます)。

- 辞書: `/usr/share/hajiku`(`$HAJIKU_DICT_DIR` で変更可)
- 学習・ユーザ辞書: `~/.local/share/hajiku/learn.db`, `user.db`

### オンスクリーンキーボード

```sh
hajiku-osk            # 画面の下に出す。もう一度起動すると閉じる
hajiku-osk --zoom 1.25 --dark
```

アプリ一覧の「Hajiku キーボード」からも起動できます。KDE ならシステム設定 → ショートカットで `hajiku-osk` にキーを割り当てると、キー1つで出し入れできます。

- Android 版と同じ 12 キー(かな / ABC / ☆123、フリック・トグル・↺↻・小゛゜・`^_^`、長押しで十字ガイド)と、QWERTY(ローマ字かな。下の帯の「QWERTY」/ キーの「あ」で切り替え)
- 候補バー(タップで確定、横にドラッグ / ホイールでスクロール、∨ で一覧)。確定のあとは次の語の予測も出る
- 絵文字パネル(最近使ったもの + 8 分類)、空白の長押しでカーソル移動、⌫ の押し続けで連続削除
- キーボードのフォーカスを取らない(wlr-layer-shell, keyboard-interactivity: none)ので、押しても入力欄からフォーカスが外れない
- 入力は fcitx5 の Hajiku を通る(OSK が `$XDG_RUNTIME_DIR/hajiku-osk.sock` で待ち受け、アドオンがつなぐ)。物理キーボードの「直接入力」中でも OSK はかなを打てる
- GNOME は wlr-layer-shell に対応していないので使えません
- オプション: `--overlay`(画面の下に場所を取らず窓の上に重ねる)、`--margin N`(下端からの距離)、`--light` / `--dark`(既定は KDE / GNOME の配色から)

### 開発

```sh
python3 tools/build_dict.py --out-dir dict      # 辞書 (約 80MB、数分)
cargo test                                      # コアの単体テスト (辞書不要)
HAJIKU_DICT_DIR=dict cargo run --release -p hajiku-cli -- convert きょうはいいてんき
HAJIKU_DICT_DIR=dict cargo run --release -p hajiku-cli -- repl     # ローマ字で打って :space :enter :f7 :sel3 など

# fcitx5 アドオン + 実際の fcitx5 (testfrontend) に読み込ませる結合テスト
cmake -S frontends/fcitx5 -B build/fcitx5 && cmake --build build/fcitx5
(cd build/fcitx5 && HAJIKU_DICT_DIR=$PWD/../../dict ctest -V)

# OSK: 画面に出さず PNG に描く / IME のふりをしてつなぐ (確定した文字列を出す)
HAJIKU_OSK_DEMO=guide cargo run --release -p hajiku-osk -- --render osk.png
HAJIKU_DICT_DIR=dict cargo run --release -p hajiku-cli -- osk-client
```

## Windows

Windows 10 1809 以降 / Windows 11。64bit・32bit 両方のアプリで使えます(ストアアプリでも動くよう登録しますが、ストアアプリでは学習・ユーザ辞書は保存されません)。

### インストーラーを作る

```powershell
# 必要: Rust (rustup)、Visual Studio Build Tools (C++ によるデスクトップ開発)、Python 3、Inno Setup 6
winget install JRSoftware.InnoSetup
powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1
# → dist\Hajiku-Setup-<版>.exe
```

GitHub Actions(`.github/workflows/windows.yml`)でも作れます(手動実行、または `v*` タグで Release に添付)。

### 使い方

- インストールすると入力方式の一覧に「Hajiku」が追加されます。Win + Space で切り替え。上書きインストールに再起動は要りません(DLL と辞書は版ごとのフォルダ `bin\\<ビルド番号>` に入り、新しく開いたアプリから新しい版になる)
- 最初は直接入力。半角/全角・変換・ひらがなキーで日本語、半角/全角・無変換・英数キーで戻す
- キー操作は Linux 版と同じ(上の表)。候補ウィンドウはクリックでも選べます
- オンスクリーンキーボード: ログオン時からタスクトレイに常駐します。管理者権限で動くゲームにも文字を送れるよう、タスクスケジューラ(`\Hajiku\Keyboard`、最上位の特権)で起動します(アイコンの左クリック、またはスタートメニューの「Hajiku キーボード」で出し入れ、右クリックで終了など)。タスクバーのすぐ上に出て、押しても入力欄からフォーカスが外れない。出している間は候補はキーボードの候補バーだけに出る。IME とは名前付きパイプ (`\\.\pipe\hajiku-osk-<ユーザ名>`) でつながる(ストアアプリからはつながらない)
- 外付け入力: Easy Anti-Cheat などで IME の DLL を読み込めないゲーム(VRChat など)用。一覧のアプリが前面にある間は、常駐しているキーボードのプロセスが物理キー(低レベルキーボードフック)とオンスクリーンキーボードを受け取って変換し、確定した文字だけを Unicode の入力(SendInput)で送ります。ゲームのプロセスには何も入れません。未確定と候補は窓の下寄りに出ます。最初は直接入力で、半角/全角などで日本語に。一覧はトレイの右クリック →「外付け入力を使うアプリ…」(`%APPDATA%\Hajiku\external-apps.txt`、exe の名前か窓のタイトルを 1 行に 1 つ。既定は `VRChat.exe`)
- Easy Anti-Cheat で守られたゲームでは、閉じる時などに「信頼性の低いシステムファイルです (hajiku_tsf.dll)」と出ることがあります。Windows が入力方式の DLL を読み込もうとして EAC に止められたというお知らせで、DLL にコード署名が無いためです。外付け入力はこの DLL を使わないので、そのまま使えます。出したくない時は「アプリ ウィンドウごとに異なる入力方式を設定する」をオンにして、ゲームの中だけ Microsoft IME などに切り替えてください (外付け入力はそれより手前でキーを受け取るので、Hajiku で打てます)
- 学習・ユーザ辞書: `%APPDATA%\Hajiku`。不具合の調べ方: 環境変数 `HAJIKU_TSF_LOG=1` で `%TEMP%\hajiku-tsf.log` に記録

## 設定アプリ (hajiku-settings)

Windows はスタートメニューの「Hajiku の設定」かタスクトレイの右クリック → 「設定 (辞書・学習)…」、Linux はアプリ一覧の「Hajiku の設定」か `hajiku-settings`。

- ユーザ辞書: 一覧・絞り込み・追加・編集・削除。読み込み (Google 日本語入力・Mozc・Microsoft IME・ATOK のテキスト、Mac / iPhone のテキスト置換 .plist) と書き出し (Mozc と同じ形式)
- 学習: 覚えた語の一覧 (回数・最後に使った時)、1 語ずつ忘れる、すべて消去、学習のオン / オフ
- 入力の動作: 最初は直接入力・空白を全角・次の語の候補・OSK を出している間の候補・(Linux) 縦に並べる
- 外付け入力 (Windows): 使うアプリの一覧

辞書と学習は IME と同じファイル (`%APPDATA%\Hajiku` / `~/.local/share/hajiku`) を直接書き換えるので、次の変換から効きます。入力の動作は Windows は `%APPDATA%\Hajiku\settings.json` (次に入力欄を選んだ時から)、Linux は fcitx5 の設定ファイルで、保存すると `fcitx5-remote -r` で読み直させます (fcitx5 の設定画面と同じ設定)。

## ライセンス

ソースコードは [MIT License](LICENSE) です。辞書に含まれる第三者データは [NOTICE.md](NOTICE.md) を参照してください。

本ソフトウェアは Apple Inc. とは関係のない非公式の個人プロジェクトです。
