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

# 1. 辞書 (無ければ Mozc / FrequencyWords / Tatoeba から生成。数分かかる)
if [ ! -f dict/dict.db ] || [ ! -f dict/conn.bin ]; then
    python3 tools/build_dict.py --out-dir dict
fi

# 2. コア (Rust) + fcitx5 アドオン
cmake -S frontends/fcitx5 -B build/fcitx5 -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$PREFIX" -DHAJIKU_BUILD_TESTS=OFF
cmake --build build/fcitx5 -j"$(nproc 2>/dev/null || echo 4)"

# 3. インストール
$SUDO cmake --install build/fcitx5
$SUDO install -d "$PREFIX/share/hajiku"
$SUDO install -m 644 dict/dict.db dict/conn.bin "$PREFIX/share/hajiku/"

cat <<EOF

インストールしました。
  1. fcitx5 を再起動:  fcitx5 -r -d
  2. fcitx5 の設定 (fcitx5-configtool) で「Hajiku」を入力メソッドに追加
辞書: $PREFIX/share/hajiku   学習・ユーザ辞書: \${XDG_DATA_HOME:-~/.local/share}/hajiku
EOF
