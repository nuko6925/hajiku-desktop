# Hajiku の Windows 版をビルドしてインストーラーを作る。
#
#   powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1
#
# 必要なもの:
#   - Rust (rustup) と Visual Studio Build Tools (C++ によるデスクトップ開発)
#   - Python 3 (辞書の生成。dict\dict.db があれば不要)
#   - Inno Setup 6 (winget install JRSoftware.InnoSetup)
# 出力: dist\Hajiku-Setup-<版>.exe

$ErrorActionPreference = "Stop"
Set-Location (Join-Path $PSScriptRoot "..")

function Need($cmd, $hint) {
    if (-not (Get-Command $cmd -ErrorAction SilentlyContinue)) {
        Write-Host "見つかりません: $cmd  ($hint)" -ForegroundColor Red
        exit 1
    }
}

Need cargo "https://rustup.rs"
$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value

# Inno Setup の場所
$iscc = @(
    "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
    "$env:ProgramFiles\Inno Setup 6\ISCC.exe",
    "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
) | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $iscc) {
    Write-Host "Inno Setup 6 が見つかりません: winget install JRSoftware.InnoSetup" -ForegroundColor Red
    exit 1
}

# 1. 辞書 (Mozc / FrequencyWords / Tatoeba から生成。数分かかる)
if (-not (Test-Path dict\dict.db) -or -not (Test-Path dict\conn.bin)) {
    $env:PYTHONUTF8 = "1"  # 日本語の出力で落ちないように (cp1252 のランナー)
    $py = if (Get-Command py -ErrorAction SilentlyContinue) { "py" } elseif (Get-Command python -ErrorAction SilentlyContinue) { "python" } else { $null }
    if (-not $py) { Write-Host "Python 3 が見つかりません (辞書の生成に使います)" -ForegroundColor Red; exit 1 }
    & $py tools\build_dict.py --out-dir dict
    if ($LASTEXITCODE -ne 0) { exit 1 }
}

# 2. TSF の DLL (64bit と 32bit)
rustup target add x86_64-pc-windows-msvc i686-pc-windows-msvc | Out-Null
foreach ($t in "x86_64-pc-windows-msvc", "i686-pc-windows-msvc") {
    cargo build --release -p hajiku-tsf --target $t
    if ($LASTEXITCODE -ne 0) { exit 1 }
}

# 3. オンスクリーンキーボードと設定 (64bit のみ)
cargo build --release -p hajiku-osk -p hajiku-settings --target x86_64-pc-windows-msvc
if ($LASTEXITCODE -ne 0) { exit 1 }

# 4. インストーラー
& $iscc "/DAppVersion=$version" installer\hajiku.iss
if ($LASTEXITCODE -ne 0) { exit 1 }
Write-Host ""
Write-Host "できました: dist\Hajiku-Setup-$version.exe" -ForegroundColor Green
