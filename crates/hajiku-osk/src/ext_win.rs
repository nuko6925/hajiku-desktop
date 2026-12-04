//! 外付け入力 (Windows): IME の DLL を読み込めないアプリ (Easy Anti-Cheat で守られたゲームなど) 用。
//!
//! 一覧 (%APPDATA%\Hajiku\external-apps.txt、既定は VRChat.exe) のアプリが前面にある間だけ、
//! 低レベルキーボードフックで物理キーを受け取り、このプロセスのセッションで変換して、
//! 確定した文字を Unicode の入力 (SendInput) としてアプリに送る。ゲームのプロセスには何も入れない。
//! オンスクリーンキーボードの操作も、この間はこちらのセッションに入る

use std::collections::HashSet;
use std::path::PathBuf;

use hajiku::{mods, InputMode, KeyInput, Session, SpecialKey};
use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, HWND};
use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId};

/// 調べるための記録 (%TEMP%\hajiku-osk.log。起動ごとに作り直す)
pub fn log(msg: &str) {
    use std::io::Write;
    use std::sync::{Mutex, OnceLock};
    static F: OnceLock<Option<Mutex<std::fs::File>>> = OnceLock::new();
    let f = F.get_or_init(|| std::fs::File::create(std::env::temp_dir().join("hajiku-osk.log")).ok().map(Mutex::new));
    if let Some(Ok(mut f)) = f.as_ref().map(|m| m.lock()) {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
        let _ = writeln!(f, "{t} {msg}");
    }
}

pub struct Ext {
    pub session: Session,
    /// 前面のアプリが対象
    pub active: bool,
    /// 対象のアプリ (exe 名か窓のタイトル。小文字)
    apps: Vec<String>,
    /// 押した時に飲み込んだキー (離した時も飲み込む)
    eaten: HashSet<u32>,
    settings: hajiku::settings::SettingsWatcher,
}

pub fn apps_file() -> PathBuf {
    hajiku::settings::external_apps_path()
}

fn load_apps() -> Vec<String> {
    let p = apps_file();
    if !p.exists() {
        let _ = hajiku::settings::write_external_apps(&hajiku::settings::read_external_apps());
    }
    hajiku::settings::read_external_apps().into_iter().map(|l| l.to_lowercase()).collect()
}

/// 窓のプロセスの exe 名・窓のタイトル・窓のクラス名 (小文字)。
/// exe 名は Easy Anti-Cheat などで守られたプロセスだと取れないことがある (その時は空)
fn window_ids(hwnd: HWND) -> (String, String, String) {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let mut exe = String::new();
        if let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            let mut buf = [0u16; 1024];
            let mut n = buf.len() as u32;
            if QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n).is_ok() {
                let full = String::from_utf16_lossy(&buf[..n as usize]);
                exe = full.rsplit('\\').next().unwrap_or("").to_lowercase();
            }
            let _ = CloseHandle(h);
        }
        let mut t = [0u16; 512];
        let n = GetWindowTextW(hwnd, &mut t);
        let title = String::from_utf16_lossy(&t[..n.max(0) as usize]).to_lowercase();
        let mut c = [0u16; 256];
        let n = GetClassNameW(hwnd, &mut c);
        let class = String::from_utf16_lossy(&c[..n.max(0) as usize]).to_lowercase();
        (exe, title, class)
    }
}

impl Ext {
    pub fn new(engine: hajiku::Engine) -> Ext {
        let session = Session::new(engine);
        let mut e = Ext { session, active: false, apps: load_apps(), eaten: HashSet::new(), settings: hajiku::settings::SettingsWatcher::new() };
        e.apply_settings();
        e.session.set_input_mode(e.start_mode());
        e
    }

    /// 最初の入力モード (既定は直接入力。半角/全角・変換・ひらがなキーで日本語に)
    pub fn start_mode(&self) -> InputMode {
        if self.settings.get().start_direct {
            InputMode::Direct
        } else {
            InputMode::Hiragana
        }
    }

    fn apply_settings(&mut self) {
        let s = self.settings.get();
        self.session.fullwidth_space = s.fullwidth_space;
        self.session.no_learn = !s.learn;
    }

    /// 前面が切り替わった時: アプリの一覧と設定を読み直す
    pub fn reload_apps(&mut self) {
        self.apps = load_apps();
        if self.settings.refresh() {
            self.apply_settings();
        }
    }

    /// 前面の窓が対象のアプリか。exe 名が取れない時のために、
    /// 「VRChat.exe」は窓のタイトル「VRChat」とも比べる
    pub fn foreground_is_target(&self) -> bool {
        let fg = unsafe { GetForegroundWindow() };
        if fg.is_invalid() || self.apps.is_empty() {
            return false;
        }
        let (exe, title, class) = window_ids(fg);
        let hit = self.apps.iter().any(|a| {
            let stem = a.strip_suffix(".exe").unwrap_or(a);
            (!exe.is_empty() && *a == exe) || (!title.is_empty() && (*a == title || stem == title))
        });
        log(&format!("前面: exe={exe:?} title={title:?} class={class:?} → {}", if hit { "外付け入力" } else { "対象外" }));
        hit
    }

    /// 低レベルキーボードフックから。true: 飲み込む (アプリへは送らない)
    pub fn on_key(&mut self, vk: u32, scan: u32, down: bool) -> bool {
        if !down {
            return self.eaten.remove(&vk);
        }
        let Some((key, m)) = map_key(vk, scan) else { return false };
        // Alt / Win の組み合わせ (Alt+Tab など) は必ず素通し
        if m & (mods::ALT | mods::SUPER) != 0 {
            return false;
        }
        if !self.session.would_handle(key, m) {
            log(&format!("キー vk={vk:#x}: 素通し"));
            return false;
        }
        log(&format!("キー vk={vk:#x}: 受け取り"));
        self.session.process_key(key, m);
        self.eaten.insert(vk);
        true
    }

    /// 確定した文字・アプリへのキーを送る
    pub fn send_output(&mut self) {
        let commit = self.session.take_commit();
        let forward = self.session.take_forward();
        if !commit.is_empty() {
            send_text(&commit);
        }
        if !forward.is_empty() {
            send_keys(&forward);
        }
    }
}

fn down(k: VIRTUAL_KEY) -> bool {
    unsafe { (GetAsyncKeyState(k.0 as i32) as u16 & 0x8000) != 0 }
}

/// 仮想キー → コアのキー (フックの中なので修飾キーは GetAsyncKeyState で見る)
fn map_key(vk: u32, scan: u32) -> Option<(KeyInput, u32)> {
    let mut m = 0;
    if down(VK_SHIFT) {
        m |= mods::SHIFT;
    }
    if down(VK_CONTROL) {
        m |= mods::CTRL;
    }
    if down(VK_MENU) {
        m |= mods::ALT;
    }
    if down(VK_LWIN) || down(VK_RWIN) {
        m |= mods::SUPER;
    }
    use SpecialKey as S;
    let k = VIRTUAL_KEY(vk as u16);
    let sp = match k {
        VK_BACK => Some(S::Backspace),
        VK_DELETE => Some(S::Delete),
        VK_RETURN => Some(S::Enter),
        VK_ESCAPE => Some(S::Escape),
        VK_TAB => Some(S::Tab),
        VK_SPACE => Some(S::Space),
        VK_LEFT => Some(S::Left),
        VK_RIGHT => Some(S::Right),
        VK_UP => Some(S::Up),
        VK_DOWN => Some(S::Down),
        VK_HOME => Some(S::Home),
        VK_END => Some(S::End),
        VK_PRIOR => Some(S::PageUp),
        VK_NEXT => Some(S::PageDown),
        VK_F6 => Some(S::F6),
        VK_F7 => Some(S::F7),
        VK_F8 => Some(S::F8),
        VK_F9 => Some(S::F9),
        VK_F10 => Some(S::F10),
        VK_CONVERT => Some(S::Henkan),
        VK_NONCONVERT => Some(S::Muhenkan),
        VK_KANA | VK_DBE_HIRAGANA | VK_DBE_KATAKANA => Some(S::Kana),
        VK_DBE_ALPHANUMERIC => Some(S::Eisu),
        VK_KANJI | VK_DBE_SBCSCHAR | VK_DBE_DBCSCHAR => Some(S::ZenkakuHankaku),
        VK_SHIFT | VK_CONTROL | VK_MENU | VK_LSHIFT | VK_RSHIFT | VK_LCONTROL | VK_RCONTROL | VK_LMENU | VK_RMENU
        | VK_LWIN | VK_RWIN | VK_CAPITAL | VK_NUMLOCK | VK_SCROLL => return None,
        _ => None,
    };
    if let Some(s) = sp {
        return Some((KeyInput::Special(s), m));
    }
    if m & mods::CTRL != 0 {
        return Some((KeyInput::Char('\u{1}'), m));
    }
    // 前面のアプリのキー配列で文字に
    let mut state = [0u8; 256];
    if m & mods::SHIFT != 0 {
        state[VK_SHIFT.0 as usize] = 0x80;
    }
    if unsafe { GetKeyState(VK_CAPITAL.0 as i32) } & 1 != 0 {
        state[VK_CAPITAL.0 as usize] = 0x01;
    }
    let layout = unsafe {
        let fg = GetForegroundWindow();
        GetKeyboardLayout(GetWindowThreadProcessId(fg, None))
    };
    let mut buf = [0u16; 8];
    let n = unsafe { ToUnicodeEx(vk, scan, &state, &mut buf, 0x4, Some(layout)) };
    if n == 1 {
        if let Some(c) = char::from_u32(buf[0] as u32) {
            if c >= ' ' && c != '\u{7f}' {
                return Some((KeyInput::Char(c), m));
            }
        }
    }
    None
}

/// 文字を Unicode の入力として送る (VK_PACKET。アプリには WM_CHAR で届く)
pub fn send_text(s: &str) {
    let mut inputs = Vec::new();
    for u in s.encode_utf16() {
        for up in [false, true] {
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(0),
                        wScan: u,
                        dwFlags: if up { KEYEVENTF_UNICODE | KEYEVENTF_KEYUP } else { KEYEVENTF_UNICODE },
                        ..Default::default()
                    },
                },
            });
        }
    }
    let n = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
    log(&format!("送信 {s:?}: {n}/{} {}", inputs.len(), if (n as usize) < inputs.len() { format!("{:?}", windows::core::Error::from_win32()) } else { String::new() }));
}

/// OSK の BS・改行・カーソルなど
pub fn send_keys(keys: &[SpecialKey]) {
    let mut inputs = Vec::new();
    for k in keys {
        let vk = match k {
            SpecialKey::Backspace => VK_BACK,
            SpecialKey::Delete => VK_DELETE,
            SpecialKey::Enter => VK_RETURN,
            SpecialKey::Escape => VK_ESCAPE,
            SpecialKey::Tab => VK_TAB,
            SpecialKey::Space => VK_SPACE,
            SpecialKey::Left => VK_LEFT,
            SpecialKey::Right => VK_RIGHT,
            SpecialKey::Up => VK_UP,
            SpecialKey::Down => VK_DOWN,
            SpecialKey::Home => VK_HOME,
            SpecialKey::End => VK_END,
            _ => continue,
        };
        for up in [false, true] {
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: vk,
                        dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) },
                        ..Default::default()
                    },
                },
            });
        }
    }
    unsafe {
        SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

/// 辞書の場所: インストール先の bin\<ビルド番号>\dict のいちばん新しいもの
pub fn dict_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("HAJIKU_DICT_DIR") {
        return PathBuf::from(d);
    }
    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf())).unwrap_or_default();
    let mut best: Option<PathBuf> = None;
    if let Ok(rd) = std::fs::read_dir(exe_dir.join("bin")) {
        let mut dirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.join("dict").join("dict.db").exists()).collect();
        dirs.sort();
        best = dirs.pop().map(|d| d.join("dict"));
    }
    best.unwrap_or_else(|| exe_dir.join("dict"))
}
