#!/bin/sh
# usage: run-test.sh <test_hajiku> <libhajiku.so のあるディレクトリ> <addon conf> <inputmethod conf>
# 辞書は $HAJIKU_DICT_DIR (無ければ既定の場所)。学習は一時ディレクトリに書く
set -e
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/data/fcitx5/addon" "$tmp/data/fcitx5/inputmethod" "$tmp/home" "$tmp/config"
cp /usr/share/fcitx5/testing/addon/testfrontend.conf /usr/share/fcitx5/testing/addon/testui.conf /usr/share/fcitx5/testing/addon/testim.conf "$tmp/data/fcitx5/addon/"
cp "$3" "$tmp/data/fcitx5/addon/hajiku.conf"
cp "$4" "$tmp/data/fcitx5/inputmethod/hajiku.conf"
libdir=$(pkg-config --variable=libdir Fcitx5Core 2>/dev/null || echo /usr/lib/x86_64-linux-gnu)
export FCITX_ADDON_DIRS="$2:$libdir/fcitx5"
export XDG_DATA_DIRS="$tmp/data:/usr/share"
export HAJIKU_OSK_SOCKET="$tmp/osk.sock"
export XDG_DATA_HOME="$tmp/home" XDG_CONFIG_HOME="$tmp/config" HOME="$tmp/home"
exec "$1"
