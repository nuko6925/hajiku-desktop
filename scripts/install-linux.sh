#!/bin/sh
# Hajiku (fcitx5) をビルドしてインストールする。
#
#   scripts/install-linux.sh            # /usr にインストール (sudo を使う)
#   PREFIX=/usr/local scripts/install-linux.sh
#
# 必要なもの: Rust (cargo), cmake, C++17 コンパイラ, fcitx5 の開発用パッケージ, python3
#   Debian/Ubuntu: sudo apt install cmake g++ extra-cmake-modules libfcitx5core-dev fcitx5-modules-dev python3
#   Arch:          sudo pacman -S cmake fcitx5 extra-cmake-modules python
#   Fedora:        sudo dnf install cmake gcc-c++ fcitx5-devel extra-cmake-modules python3
set -eu
cd "$(dirname "$0")/.."
PREFIX=${PREFIX:-/usr}
SUDO=${SUDO-sudo}

# 0. 必要なものが揃っているか (辞書の生成に数分かかるので先に確かめる)
missing=""
for c in cargo cmake c++ python3 pkg-config; do
    command -v "$c" >/dev/null 2>&1 || missing="$missing $c"
done
if ! pkg-config --exists Fcitx5Core 2>/dev/null; then
    missing="$missing fcitx5の開発用パッケージ(Fcitx5Core)"
fi
if [ -n "$missing" ]; then
    echo "足りないもの:$missing" >&2
    if [ -r /etc/os-release ]; then . /etc/os-release; fi
    case " ${ID:-} ${ID_LIKE:-} " in
    *" fedora "*) echo "  sudo dnf install cmake gcc-c++ pkgconf-pkg-config python3 fcitx5-devel extra-cmake-modules" >&2 ;;
    *" arch "*) echo "  sudo pacman -S --needed cmake gcc pkgconf python fcitx5 extra-cmake-modules" >&2 ;;
    *" suse "* | *" opensuse "*) echo "  sudo zypper install cmake gcc-c++ pkg-config python3 fcitx5-devel extra-cmake-modules" >&2 ;;
    *" debian "* | *" ubuntu "*) echo "  sudo apt install cmake g++ pkg-config python3 extra-cmake-modules libfcitx5core-dev libfcitx5config-dev libfcitx5utils-dev fcitx5-modules-dev" >&2 ;;
    *) echo "  cmake / C++ コンパイラ / pkg-config / python3 / fcitx5 の開発用パッケージを入れてください" >&2 ;;
    esac
    command -v cargo >/dev/null 2>&1 || echo "  Rust: https://rustup.rs" >&2
    exit 1
fi

# 1. 辞書 (無ければ Mozc / FrequencyWords / Tatoeba から生成。数分かかる)
if [ ! -f dict/dict.db ] || [ ! -f dict/conn.bin ]; then
    python3 tools/build_dict.py --out-dir dict
fi

# 2. コア (Rust) + fcitx5 アドオン
cmake -S frontends/fcitx5 -B build/fcitx5 -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$PREFIX" -DHAJIKU_BUILD_TESTS=OFF
cmake --build build/fcitx5 -j"$(nproc 2>/dev/null || echo 4)"

# 3. オンスクリーンキーボードと設定
cargo build --release -p hajiku-osk -p hajiku-settings

# 4. インストール
$SUDO cmake --install build/fcitx5
$SUDO install -Dm755 target/release/hajiku-osk "$PREFIX/bin/hajiku-osk"
$SUDO install -Dm644 data/hajiku-osk.desktop "$PREFIX/share/applications/hajiku-osk.desktop"
$SUDO install -Dm755 target/release/hajiku-settings "$PREFIX/bin/hajiku-settings"
$SUDO install -Dm644 data/hajiku-settings.desktop "$PREFIX/share/applications/hajiku-settings.desktop"
$SUDO install -Dm644 data/icon/hajiku.png "$PREFIX/share/icons/hicolor/256x256/apps/hajiku.png"
$SUDO install -d "$PREFIX/share/hajiku"
$SUDO install -m 644 dict/dict.db dict/conn.bin "$PREFIX/share/hajiku/"

cat <<EOF

インストールしました。
  1. fcitx5 を再起動 (読み込み済みの古い libhajiku.so はそのまま使われ続ける)
     - KDE Plasma (Wayland): KWin が起動しているので fcitx5 -r は効かない。
       システム設定 → キーボード → 仮想キーボード で「なし」を適用 → 「Fcitx 5」に戻して適用、またはログインし直す
     - それ以外: fcitx5 -r -d
     確認: ps -o lstart= -C fcitx5  (インストールより後の時刻なら OK)
  2. fcitx5 の設定 (fcitx5-configtool) で「Hajiku」を入力メソッドに追加
  3. オンスクリーンキーボード: アプリ一覧の「Hajiku キーボード」または hajiku-osk
     (もう一度起動すると閉じる。KDE ならシステム設定 → ショートカット で hajiku-osk にキーを割り当てると出し入れできる)
  4. ユーザ辞書・学習・入力の動作: アプリ一覧の「Hajiku の設定」または hajiku-settings
辞書: $PREFIX/share/hajiku   学習・ユーザ辞書: \${XDG_DATA_HOME:-~/.local/share}/hajiku
EOF
