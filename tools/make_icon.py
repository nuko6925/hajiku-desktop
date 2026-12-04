"""Hajiku のアイコン (青い角丸の四角に白い「あ」) を作る。タスクトレイのアイコン (hajiku-osk の tray.rs) と同じ絵。

出力 (data/icon/):
  hajiku.png        256px (Linux のアプリ一覧)
  hajiku.ico        16〜256px (Windows の exe・インストーラー)
  hajiku-128.rgba   128px の生の RGBA (設定アプリの窓のアイコン。PNG を読むライブラリを入れずに済むように)

使い方: python3 tools/make_icon.py [日本語の太字フォント]
"""
import subprocess
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

BLUE = (0x3C, 0x86, 0xF4, 0xFF)


def font_path():
    if len(sys.argv) > 1:
        return sys.argv[1]
    return subprocess.run(["fc-match", "-f", "%{file}", "sans-serif:lang=ja:weight=bold"], capture_output=True, text=True).stdout


def draw(size, font_file):
    # 4 倍で描いて縮める (縁をなめらかに)
    s = size * 4
    img = Image.new("RGBA", (s, s), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    d.rounded_rectangle((0, 0, s - 1, s - 1), radius=int(s * 0.22), fill=BLUE)
    font = ImageFont.truetype(font_file, int(s * 0.66), index=0)
    l, t, r, b = d.textbbox((0, 0), "あ", font=font)
    d.text(((s - (r - l)) / 2 - l, (s - (b - t)) / 2 - t), "あ", font=font, fill=(255, 255, 255, 255))
    return img.resize((size, size), Image.LANCZOS)


def main():
    out = Path(__file__).resolve().parent.parent / "data" / "icon"
    out.mkdir(parents=True, exist_ok=True)
    f = font_path()
    big = draw(256, f)
    big.save(out / "hajiku.png", optimize=True)
    big.save(out / "hajiku.ico", sizes=[(16, 16), (20, 20), (24, 24), (32, 32), (40, 40), (48, 48), (64, 64), (128, 128), (256, 256)])
    (out / "hajiku-128.rgba").write_bytes(draw(128, f).tobytes())
    print("書き出しました:", out)


if __name__ == "__main__":
    main()
