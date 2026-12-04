//! Hajiku デスクトップ版の共通コア。
//!
//! Android 版 Hajiku (https://github.com/nuko6925/hajiku) の変換エンジン・フリック入力をそのまま移植し、
//! 物理キーボードのローマ字入力を足したもの。Windows (TSF)・Linux (fcitx5)・オンスクリーンキーボードから使う

pub mod composer;
pub mod converter;
pub mod dict;
pub mod ffi;
pub mod kana;
pub mod keys;
pub mod lattice;
pub mod osk_ipc;
#[cfg(windows)]
pub mod pipe_win;
pub mod learn;
pub mod romaji;
pub mod session;
pub mod settings;
pub mod userdict;

pub use converter::{Candidate, Converter};
pub use keys::{dir, layout, Key, KeyType, Mode};
pub use session::{mods, Engine, InputMode, KeyInput, OskState, Session, SpecialKey};

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// 辞書と学習データを開いてエンジンを作る。2 つ目は辞書を開けなかった理由
pub fn open_engine(
    dict_dir: impl Into<PathBuf>,
    user_dir: impl Into<PathBuf>,
) -> (Engine, Option<String>) {
    let (c, e) = Converter::open(&dict_dir.into(), &user_dir.into());
    (Arc::new(Mutex::new(c)), e)
}

/// 既定の場所
pub mod paths {
    use std::path::PathBuf;

    /// 学習・ユーザ辞書: Windows は %APPDATA%\Hajiku、それ以外は $XDG_DATA_HOME/hajiku (~/.local/share/hajiku)
    pub fn user_dir() -> PathBuf {
        if cfg!(windows) {
            if let Some(a) = std::env::var_os("APPDATA") {
                return PathBuf::from(a).join("Hajiku");
            }
        }
        if let Some(x) = std::env::var_os("XDG_DATA_HOME").filter(|x| !x.is_empty()) {
            return PathBuf::from(x).join("hajiku");
        }
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .unwrap_or_default();
        PathBuf::from(home).join(".local/share/hajiku")
    }

    /// 辞書: $HAJIKU_DICT_DIR → ユーザのディレクトリ → /usr/share/hajiku (Linux) の順で dict.db がある所
    pub fn dict_dir() -> PathBuf {
        if let Some(d) = std::env::var_os("HAJIKU_DICT_DIR") {
            return PathBuf::from(d);
        }
        let u = user_dir();
        if u.join("dict.db").exists() {
            return u;
        }
        for d in ["/usr/share/hajiku", "/usr/local/share/hajiku"] {
            if std::path::Path::new(d).join("dict.db").exists() {
                return PathBuf::from(d);
            }
        }
        u
    }
}
