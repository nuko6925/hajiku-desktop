//! 入力の動作の設定。設定アプリ (hajiku-settings) が書き、IME が読む。
//!
//! - Windows: `%APPDATA%\Hajiku\settings.json`
//! - Linux: fcitx5 のアドオンの設定 (`~/.config/fcitx5/conf/hajiku.conf`)。fcitx5 の設定画面と同じファイル。
//!   書いたあと `fcitx5-remote -r` で読み直させる

use std::path::PathBuf;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// 最初は直接入力 (半角英数)
    pub start_direct: bool,
    /// かなモードの空白を全角に
    pub fullwidth_space: bool,
    /// 確定のあとに次の語の候補を候補ウィンドウにも出す (オンスクリーンキーボードには常に出す)
    pub predict_next: bool,
    /// オンスクリーンキーボードを出している間は候補をそちらにだけ出す
    pub candidates_only_on_osk: bool,
    /// 候補を縦に並べる (Linux のみ)
    pub vertical_candidates: bool,
    /// 確定した語を覚えて次から先に出す
    pub learn: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            start_direct: true,
            fullwidth_space: false,
            predict_next: false,
            candidates_only_on_osk: true,
            vertical_candidates: false,
            learn: true,
        }
    }
}

/// fcitx5 の設定のキーと、Settings の項目
#[cfg(unix)]
const FCITX_KEYS: [&str; 6] = [
    "StartInDirect",
    "FullwidthSpace",
    "PredictNext",
    "CandidatesOnlyOnOsk",
    "VerticalCandidateList",
    "Learn",
];

impl Settings {
    #[cfg(unix)]
    fn fields(&mut self) -> [&mut bool; 6] {
        [
            &mut self.start_direct,
            &mut self.fullwidth_space,
            &mut self.predict_next,
            &mut self.candidates_only_on_osk,
            &mut self.vertical_candidates,
            &mut self.learn,
        ]
    }

    /// 設定ファイルの場所
    pub fn path() -> PathBuf {
        #[cfg(windows)]
        {
            crate::paths::user_dir().join("settings.json")
        }
        #[cfg(unix)]
        {
            let cfg = std::env::var_os("XDG_CONFIG_HOME")
                .filter(|x| !x.is_empty())
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
                .unwrap_or_default();
            cfg.join("fcitx5").join("conf").join("hajiku.conf")
        }
    }

    /// 読む (無い・壊れている時は既定)
    pub fn load() -> Settings {
        let text = std::fs::read_to_string(Self::path()).unwrap_or_default();
        Self::parse(&text)
    }

    #[cfg(windows)]
    fn parse(text: &str) -> Settings {
        serde_json::from_str(text).unwrap_or_default()
    }

    #[cfg(unix)]
    fn parse(text: &str) -> Settings {
        let mut s = Settings::default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            if let Some(i) = FCITX_KEYS.iter().position(|x| *x == k.trim()) {
                *s.fields()[i] = v.trim().eq_ignore_ascii_case("true");
            }
        }
        s
    }

    /// 書く (Linux はほかの項目・コメントを残して、該当の行だけ書き換える)
    pub fn save(&self) -> std::io::Result<()> {
        let p = Self::path();
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d)?;
        }
        let text = self.render(&std::fs::read_to_string(&p).unwrap_or_default());
        // 書きかけを読まれないよう、別名で書いてから置き換える
        let tmp = p.with_extension("tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, &p)
    }

    #[cfg(windows)]
    fn render(&self, _old: &str) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    #[cfg(unix)]
    fn render(&self, old: &str) -> String {
        let mut me = self.clone();
        let vals: Vec<bool> = me.fields().iter().map(|b| **b).collect();
        let mut done = [false; 6];
        let mut out = String::new();
        for line in old.lines() {
            let key = line.split_once('=').map(|(k, _)| k.trim());
            match key.and_then(|k| FCITX_KEYS.iter().position(|x| *x == k)) {
                Some(i) => {
                    out.push_str(&format!("{}={}\n", FCITX_KEYS[i], if vals[i] { "True" } else { "False" }));
                    done[i] = true;
                }
                None => {
                    out.push_str(line);
                    out.push('\n');
                }
            }
        }
        for i in 0..FCITX_KEYS.len() {
            if !done[i] {
                out.push_str(&format!("{}={}\n", FCITX_KEYS[i], if vals[i] { "True" } else { "False" }));
            }
        }
        out
    }
}

// ---- 外付け入力 (Windows) ----

/// 外付け入力を使うアプリの一覧 (`%APPDATA%\\Hajiku\\external-apps.txt`)
pub fn external_apps_path() -> PathBuf {
    crate::paths::user_dir().join("external-apps.txt")
}

const EXTERNAL_APPS_HEADER: &str = "# Hajiku の外付け入力を使うアプリ (1 行に 1 つ。exe の名前か、窓のタイトル)\r\n\
# IME の DLL を読み込めないアプリ (Easy Anti-Cheat などで守られたゲーム) 用\r\n";

/// 一覧 (コメントと空行を除く)。ファイルが無ければ既定の VRChat.exe
pub fn read_external_apps() -> Vec<String> {
    match std::fs::read_to_string(external_apps_path()) {
        Ok(t) => t
            .lines()
            .map(|l| l.trim().to_owned())
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .collect(),
        Err(_) => vec!["VRChat.exe".to_owned()],
    }
}

pub fn write_external_apps(apps: &[String]) -> std::io::Result<()> {
    let p = external_apps_path();
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    let mut out = EXTERNAL_APPS_HEADER.to_owned();
    for a in apps.iter().map(|a| a.trim()).filter(|a| !a.is_empty()) {
        out.push_str(a);
        out.push_str("\r\n");
    }
    std::fs::write(p, out)
}

/// 設定ファイルが変わった時だけ読み直す (IME 側。フォーカスが来た時などに呼ぶ)
#[derive(Default)]
pub struct SettingsWatcher {
    stamp: Option<(SystemTime, u64)>,
    cur: Settings,
    loaded: bool,
}

impl SettingsWatcher {
    pub fn new() -> SettingsWatcher {
        let mut w = SettingsWatcher::default();
        w.refresh();
        w
    }

    /// 変わっていれば読み直して true
    pub fn refresh(&mut self) -> bool {
        let stamp = std::fs::metadata(Settings::path()).ok().and_then(|m| Some((m.modified().ok()?, m.len())));
        if self.loaded && stamp == self.stamp {
            return false;
        }
        self.loaded = true;
        self.stamp = stamp;
        let s = Settings::load();
        let changed = s != self.cur;
        self.cur = s;
        changed
    }

    pub fn get(&self) -> &Settings {
        &self.cur
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn fcitx_ini_keeps_other_lines() {
        let old = "# comment\nDictDir=/x\nStartInDirect=True\nPredictNext=False\n";
        let s = Settings { start_direct: false, predict_next: true, learn: false, ..Default::default() };
        let out = s.render(old);
        assert!(out.contains("# comment\n"));
        assert!(out.contains("DictDir=/x\n"));
        assert!(out.contains("StartInDirect=False\n"));
        assert!(out.contains("PredictNext=True\n"));
        assert!(out.contains("Learn=False\n"));
        assert_eq!(Settings::parse(&out), s);
    }

    #[test]
    fn defaults_when_missing() {
        assert_eq!(Settings::parse(""), Settings::default());
    }
}
