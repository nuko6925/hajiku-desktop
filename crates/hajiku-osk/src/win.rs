//! Windows: フォーカスを取らない最前面の半透明ウィンドウ (WS_EX_NOACTIVATE + UpdateLayeredWindow) として
//! タスクバーのすぐ上に出す。入力はポインタ (マウス・タッチ・ペン共通)。
//! IME (TSF) とは名前付きパイプでつながる (このプログラムがサーバ)。
//!
//! 常駐してタスクトレイに入る。もう一度起動すると表示 / 非表示を切り替える。
//! IME の DLL を読み込めないアプリ (VRChat など) が前面の間は、外付け入力 (ext_win) が物理キーと OSK を受け持つ

use std::cell::RefCell;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::Instant;

use hajiku::osk_ipc::{self, encode, LineBuf, OskSnapshot, ToIme};
use hajiku::pipe_win::{Pipe, PipeListener};
use hajiku::InputMode;
use tiny_skia::Pixmap;
use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Accessibility::{SetWinEventHook, HWINEVENTHOOK};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::Input::Pointer::EnableMouseInPointer;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::compwin::CompWindow;
use crate::ext_win::Ext;
use crate::text::Text;
use crate::tray::{self, Tray};
use crate::ui::{Action, Ui};
use crate::Options;

const WM_PIPE: u32 = WM_APP + 1;
/// フックの中で受けたキーの表示の更新を、フックの外で行う
const WM_EXT_UPDATE: u32 = WM_APP + 2;
const TIMER_ID: usize = 1;
const PA_NOACTIVATE: isize = 3;
const LLKHF_INJECTED: u32 = 0x10;
const EVENT_SYSTEM_FOREGROUND: u32 = 0x0003;
const WINEVENT_OUTOFCONTEXT: u32 = 0;

enum Event {
    New(u64, Arc<Pipe>),
    Line(u64, String),
    Closed(u64),
}

struct Client {
    id: u64,
    pipe: Arc<Pipe>,
    snap: Option<OskSnapshot>,
    seq: u64,
}

struct App {
    hwnd: HWND,
    ui: Ui,
    text: Text,
    opts: Options,
    rx: Receiver<Event>,
    clients: Vec<Client>,
    seq: u64,
    /// 画面上の位置と、論理ピクセル → 画面ピクセル
    origin: (i32, i32),
    scale: f32,
    /// キーボードを表示している
    visible: bool,
    ext: Ext,
    comp: Option<CompWindow>,
    /// 入力モードを切り替えた: あ / A を出す (フックの外で)
    pending_flash: Option<bool>,
    _tray: Option<Tray>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// 低レベルキーボードフック。処理が遅れると Windows が黙って外すので、対象のアプリが前面になるたびに付け直す
static HOOK: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

fn install_hook() {
    unsafe {
        let old = HOOK.swap(0, std::sync::atomic::Ordering::Relaxed);
        if old != 0 {
            let _ = UnhookWindowsHookEx(HHOOK(old as *mut _));
        }
        let inst = GetModuleHandleW(None).ok();
        match SetWindowsHookExW(WH_KEYBOARD_LL, Some(ll_keyboard), inst.map(|i| i.into()), 0) {
            Ok(h) => HOOK.store(h.0 as isize, std::sync::atomic::Ordering::Relaxed),
            Err(e) => crate::ext_win::log(&format!("キーボードフックを付けられません: {e}")),
        }
    }
}

/// もう起動していれば、そちらに指示 ("toggle" / "quit"、空なら何もしない) を送って true
pub fn signal_existing(msg: &str) -> bool {
    match Pipe::connect() {
        Ok(p) => {
            if !msg.is_empty() {
                let _ = p.write_all(format!("{msg}\n").as_bytes());
            }
            true
        }
        Err(_) => false,
    }
}

/// インストーラーが登録したタスク (ログオン時に最上位の特権で起動) を動かして、待ち受けが始まるまで待つ。
/// 管理者権限で動くゲームにも文字を送れるように (普通の権限のプロセスからは送れない)
pub fn start_task() -> bool {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let sys = std::env::var_os("SystemRoot").map(std::path::PathBuf::from).unwrap_or_else(|| "C:\\Windows".into());
    let ok = std::process::Command::new(sys.join("System32").join("schtasks.exe"))
        .args(["/Run", "/TN", "\\Hajiku\\Keyboard"])
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if !ok {
        return false;
    }
    for _ in 0..50 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        if Pipe::connect().is_ok() {
            return true;
        }
    }
    false
}

pub fn run(opts: Options, ui: Ui, hidden: bool) -> Result<(), String> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = EnableMouseInPointer(true);
        let inst = GetModuleHandleW(None).map_err(|e| e.to_string())?;
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: inst.into(),
            lpszClassName: w!("HajikuKeyboard"),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("HajikuKeyboard"),
            w!("Hajiku キーボード"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(inst.into()),
            None,
        )
        .map_err(|e| e.to_string())?;

        // IME からの接続を受け付ける
        let (tx, rx) = channel();
        start_listener(tx, hwnd.0 as isize);

        let (engine, err) = hajiku::open_engine(crate::ext_win::dict_dir(), hajiku::paths::user_dir());
        if let Some(e) = err {
            eprintln!("辞書を開けません (外付け入力はかなのまま確定): {e}");
        }
        let mut text = Text::new();
        let tray = Tray::new(hwnd, &mut text);
        APP.with(|a| {
            *a.borrow_mut() = Some(App {
                hwnd,
                ui,
                text,
                opts,
                rx,
                clients: Vec::new(),
                seq: 0,
                origin: (0, 0),
                scale: 1.0,
                visible: !hidden,
                ext: Ext::new(engine),
                comp: CompWindow::new(),
                pending_flash: None,
                _tray: tray,
            })
        });

        // 物理キー (外付け入力) と、前面の窓の切り替わり
        install_hook();
        crate::ext_win::log(&format!("起動: 対象の一覧 {:?}", crate::ext_win::apps_file()));
        // 最初のキーでフックの中が遅くならないよう、文字の描画と変換を一度ずつ済ませておく
        with_app(|app| app.warm_up());
        let _fg: HWINEVENTHOOK = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(on_foreground), 0, 0, WINEVENT_OUTOFCONTEXT);
        with_app(|app| {
            app.check_foreground();
            app.ui.dirty = true;
            app.after_event();
        });
        if !hidden {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let h = HOOK.swap(0, std::sync::atomic::Ordering::Relaxed);
        if h != 0 {
            let _ = UnhookWindowsHookEx(HHOOK(h as *mut _));
        }
        APP.with(|a| a.borrow_mut().take());
    }
    Ok(())
}

fn start_listener(tx: Sender<Event>, hwnd: isize) {
    std::thread::spawn(move || {
        let listener = PipeListener::new();
        let mut id = 0u64;
        loop {
            match listener.accept() {
                Ok(p) => {
                    id += 1;
                    let p = Arc::new(p);
                    let _ = tx.send(Event::New(id, p.clone()));
                    post(hwnd, WM_PIPE);
                    let (tx2, cid) = (tx.clone(), id);
                    std::thread::spawn(move || reader(cid, p, tx2, hwnd));
                }
                Err(_) => std::thread::sleep(std::time::Duration::from_millis(200)),
            }
        }
    });
}

fn post(hwnd: isize, msg: u32) {
    unsafe {
        let _ = PostMessageW(Some(HWND(hwnd as *mut _)), msg, WPARAM(0), LPARAM(0));
    }
}

fn reader(id: u64, p: Arc<Pipe>, tx: Sender<Event>, hwnd: isize) {
    // 今の状態を送ってもらう
    let _ = p.write_all(&encode(&ToIme::Hello));
    let mut lb = LineBuf::default();
    let mut buf = vec![0u8; 65536];
    loop {
        match p.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                lb.push(&buf[..n]);
                while let Some(l) = lb.next_line() {
                    let _ = tx.send(Event::Line(id, l));
                }
                post(hwnd, WM_PIPE);
            }
        }
    }
    let _ = tx.send(Event::Closed(id));
    post(hwnd, WM_PIPE);
}

fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f)))
}

fn lparam_point(lp: LPARAM) -> (i32, i32) {
    ((lp.0 & 0xFFFF) as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as i16 as i32)
}

/// 低レベルキーボードフック: 外付け入力の対象アプリが前面の時だけキーを受け取る
unsafe extern "system" fn ll_keyboard(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let kb = &*(lp.0 as *const KBDLLHOOKSTRUCT);
        // 自分で送った入力 (SendInput) は見ない
        if kb.flags.0 & LLKHF_INJECTED == 0 {
            let msg = wp.0 as u32;
            let down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
            let eat = with_app(|a| a.on_ll_key(kb.vkCode, kb.scanCode, down)).unwrap_or(false);
            if eat {
                return LRESULT(1);
            }
        }
    }
    CallNextHookEx(None, code, wp, lp)
}

unsafe extern "system" fn on_foreground(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    with_app(|a| {
        a.check_foreground();
        a.after_event();
    });
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_POINTERACTIVATE => return LRESULT(PA_NOACTIVATE),
        WM_PIPE => {
            with_app(|a| a.on_pipe());
            return LRESULT(0);
        }
        WM_EXT_UPDATE => {
            with_app(|a| {
                if let (Some(h), Some(c)) = (a.pending_flash.take(), &a.comp) {
                    let theme = a.ui.theme;
                    c.flash_mode(&mut a.text, &theme, h);
                }
                a.refresh_snapshot();
                a.update_comp();
                a.after_event();
            });
            return LRESULT(0);
        }
        tray::WM_CMD_TOGGLE => {
            with_app(|a| a.set_visible(!a.visible));
            return LRESULT(0);
        }
        tray::WM_CMD_SETTINGS => {
            open_settings(None);
            return LRESULT(0);
        }
        tray::WM_CMD_APPS => {
            if open_settings(Some("external")) {
                return LRESULT(0);
            }
            // 設定アプリが無ければ一覧をメモ帳で開く (保存したら、次に前面が切り替わった時から反映)
            let p = crate::ext_win::apps_file();
            let _ = std::fs::OpenOptions::new().create(true).append(true).open(&p);
            let path: Vec<u16> = p.to_string_lossy().encode_utf16().chain(std::iter::once(0)).collect();
            ShellExecuteW(None, w!("open"), w!("notepad.exe"), windows::core::PCWSTR(path.as_ptr()), None, SW_SHOWNORMAL);
            return LRESULT(0);
        }
        tray::WM_CMD_QUIT => {
            PostQuitMessage(0);
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == TIMER_ID => {
            let _ = KillTimer(Some(hwnd), TIMER_ID);
            with_app(|a| {
                a.ui.on_timer(Instant::now());
                a.after_event();
            });
            return LRESULT(0);
        }
        WM_POINTERDOWN | WM_POINTERUPDATE | WM_POINTERUP => {
            let id = (wp.0 & 0xFFFF) as i64;
            let (sx, sy) = lparam_point(lp);
            with_app(|a| {
                let (x, y) = a.to_ui(sx, sy);
                match msg {
                    WM_POINTERDOWN => {
                        let _ = SetCapture(hwnd);
                        a.ui.pointer_down(id, x, y);
                    }
                    WM_POINTERUPDATE => a.ui.pointer_move(id, x, y),
                    _ => {
                        a.ui.pointer_up(id);
                        let _ = ReleaseCapture();
                    }
                }
                a.after_event();
            });
            return LRESULT(0);
        }
        WM_POINTERCAPTURECHANGED => {
            with_app(|a| {
                a.ui.pointer_cancel();
                a.after_event();
            });
            return LRESULT(0);
        }
        WM_POINTERWHEEL | WM_POINTERHWHEEL => {
            let delta = ((wp.0 >> 16) & 0xFFFF) as i16 as f32 / 120.0 * 48.0;
            let (sx, sy) = lparam_point(lp);
            with_app(|a| {
                let (x, y) = a.to_ui(sx, sy);
                if msg == WM_POINTERWHEEL {
                    a.ui.scroll(x, y, 0.0, -delta);
                } else {
                    a.ui.scroll(x, y, delta, 0.0);
                }
                a.after_event();
            });
            return LRESULT(0);
        }
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE | WM_DPICHANGED => {
            with_app(|a| {
                a.ui.dirty = true;
                a.after_event();
            });
        }
        WM_DESTROY => PostQuitMessage(0),
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

impl App {
    fn to_ui(&self, sx: i32, sy: i32) -> (f32, f32) {
        ((sx - self.origin.0) as f32 / self.scale, (sy - self.origin.1) as f32 / self.scale)
    }

    fn warm_up(&mut self) {
        let t0 = Instant::now();
        let (lw, lh) = self.ui.size();
        if let Some(mut pix) = Pixmap::new(lw as u32, lh as u32) {
            self.ui.render(&mut pix, &mut self.text, 1.0);
        }
        for size in [18.0f32, 16.56, 22.0, 26.0, 36.0] {
            let _ = self.text.image("あいう変換候補アA1", size, 0xFF000000);
        }
        let s = &mut self.ext.session;
        s.set_input_mode(InputMode::Hiragana);
        for c in "kyouhaii".chars() {
            s.process_key(hajiku::KeyInput::Char(c), 0);
        }
        s.process_key(hajiku::KeyInput::Special(hajiku::SpecialKey::Space), 0);
        s.reset();
        let m = self.ext.start_mode();
        let s = &mut self.ext.session;
        s.set_input_mode(m);
        let _ = s.take_commit();
        let _ = s.take_forward();
        self.ui.dirty = true;
        crate::ext_win::log(&format!("準備: {} ms", t0.elapsed().as_millis()));
    }

    fn set_visible(&mut self, v: bool) {
        self.visible = v;
        // IME へ: 隠している間は候補を IME 側で出す
        let data = encode(&ToIme::Visible { visible: v });
        for c in &self.clients {
            if c.pipe.write_all(&data).is_err() {
                c.pipe.close();
            }
        }
        unsafe {
            let _ = ShowWindow(self.hwnd, if v { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
        if v {
            self.ui.dirty = true;
            self.after_event();
        }
    }

    fn active_client(&mut self) -> Option<&mut Client> {
        self.clients.iter_mut().filter(|c| c.snap.is_some()).max_by_key(|c| c.seq)
    }

    /// 前面の窓が外付け入力の対象か調べ直す
    fn check_foreground(&mut self) {
        self.ext.reload_apps();
        let t = self.ext.foreground_is_target();
        if t != self.ext.active {
            // 対象のアプリから離れた: 未確定は捨てる (よそのアプリに送らない)
            if !t {
                self.ext.session.reset();
                let _ = self.ext.session.take_commit();
                let _ = self.ext.session.take_forward();
            }
            self.ext.active = t;
            if t {
                install_hook();
            }
        }
        self.refresh_snapshot();
        self.update_comp();
    }

    /// OSK に出す状態: 外付け入力の間はそのセッション、それ以外は最後に入力欄があった IME
    fn refresh_snapshot(&mut self) {
        if self.ext.active {
            self.ui.set_connected(true);
            self.ui.set_snapshot(OskSnapshot::of(&self.ext.session, true));
        } else {
            self.ui.set_connected(!self.clients.is_empty());
            let snap = self.active_client().and_then(|c| c.snap.clone()).unwrap_or_else(OskSnapshot::inactive);
            self.ui.set_snapshot(snap);
        }
    }

    /// 外付け入力の未確定・候補の表示
    fn update_comp(&mut self) {
        let Some(comp) = &self.comp else { return };
        if !self.ext.active {
            comp.hide();
            return;
        }
        let (pre, _, hl) = self.ext.session.preedit();
        let snap = OskSnapshot::of(&self.ext.session, true);
        let theme = self.ui.theme;
        comp.show(&mut self.text, &theme, &pre, hl, &snap);
    }

    fn on_ll_key(&mut self, vk: u32, scan: u32, down: bool) -> bool {
        if !self.ext.active {
            return false;
        }
        let before = self.ext.session.input_mode();
        let eat = self.ext.on_key(vk, scan, down);
        if eat && down {
            self.ext.send_output();
            let after = self.ext.session.input_mode();
            if after != before {
                self.pending_flash = Some(after == InputMode::Hiragana);
            }
            // 表示の更新はフックの外で (フックは早く返す)
            post(self.hwnd.0 as isize, WM_EXT_UPDATE);
        }
        eat
    }

    fn on_pipe(&mut self) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                Event::New(id, pipe) => {
                    let _ = pipe.write_all(&encode(&ToIme::Visible { visible: self.visible }));
                    self.clients.push(Client { id, pipe, snap: None, seq: 0 })
                }
                Event::Closed(id) => self.clients.retain(|c| c.id != id),
                Event::Line(id, line) => match line.trim() {
                    "quit" => unsafe { PostQuitMessage(0) },
                    "toggle" => self.set_visible(!self.visible),
                    _ => {
                        if let Ok(s) = serde_json::from_str::<OskSnapshot>(&line) {
                            if s.active {
                                self.seq += 1;
                            }
                            let seq = self.seq;
                            if let Some(c) = self.clients.iter_mut().find(|c| c.id == id) {
                                if s.active {
                                    c.seq = seq;
                                }
                                c.snap = Some(s);
                            }
                        }
                    }
                },
            }
        }
        self.refresh_snapshot();
        self.after_event();
    }

    fn send(&mut self, m: &ToIme) {
        if self.ext.active {
            // 外付け入力: このプロセスのセッションに入れて、確定した文字を送る
            osk_ipc::apply(&mut self.ext.session, m);
            self.ext.send_output();
            self.refresh_snapshot();
            self.update_comp();
            return;
        }
        let data = encode(m);
        if let Some(c) = self.active_client() {
            if c.pipe.write_all(&data).is_err() {
                c.pipe.close();
            }
        }
    }

    fn after_event(&mut self) {
        for a in self.ui.take_actions() {
            match a {
                Action::Send(m) => self.send(&m),
                Action::Resize => self.ui.dirty = true,
                // ∨: 隠す (常駐は続ける)
                Action::Quit => self.set_visible(false),
            }
        }
        if self.ui.dirty && self.visible {
            self.draw();
        }
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_ID);
            if let Some(t) = self.ui.next_deadline() {
                let ms = t.saturating_duration_since(Instant::now()).as_millis().clamp(1, 60_000) as u32;
                SetTimer(Some(self.hwnd), TIMER_ID, ms, None);
            }
        }
    }

    /// 前面の窓があるモニタの、作業領域 (タスクバーを除く) の下の中央に描く
    fn draw(&mut self) {
        unsafe {
            let fg = GetForegroundWindow();
            let mon = if fg.is_invalid() {
                MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY)
            } else {
                MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST)
            };
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(mon, &mut mi);
            let (mut dx, mut dy) = (96u32, 96u32);
            let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
            self.scale = dx as f32 / 96.0 * self.opts.zoom;
            let (lw, lh) = self.ui.size();
            let (w, h) = ((lw * self.scale).round() as i32, (lh * self.scale).round() as i32);
            let wa = mi.rcWork;
            let x = wa.left + ((wa.right - wa.left) - w) / 2;
            let y = wa.bottom - h - (self.opts.margin_bottom as f32 * self.scale) as i32;
            self.origin = (x, y);
            let Some(mut pix) = Pixmap::new(w.max(1) as u32, h.max(1) as u32) else { return };
            self.ui.render(&mut pix, &mut self.text, self.scale);
            blit_layered(self.hwnd, &pix, x, y);
        }
    }
}

/// 設定アプリ (同じフォルダの hajiku-settings.exe) を開く
fn open_settings(tab: Option<&str>) -> bool {
    let Some(exe) = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("hajiku-settings.exe"))) else {
        return false;
    };
    let mut cmd = std::process::Command::new(exe);
    if let Some(t) = tab {
        cmd.args(["--tab", t]);
    }
    cmd.spawn().is_ok()
}

/// tiny-skia の画像を半透明のウィンドウに貼る (画面座標 x, y)
pub fn blit_layered(hwnd: HWND, pix: &Pixmap, x: i32, y: i32) {
    let (w, h) = (pix.width() as i32, pix.height() as i32);
    unsafe {
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let Ok(bmp) = CreateDIBSection(Some(mem), &bi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(mem);
            ReleaseDC(None, screen);
            return;
        };
        // tiny-skia: RGBA (乗算済み) → DIB: BGRA (乗算済み)
        let dst = std::slice::from_raw_parts_mut(bits as *mut u8, (w * h * 4) as usize);
        for (d, s) in dst.chunks_exact_mut(4).zip(pix.data().chunks_exact(4)) {
            d[0] = s[2];
            d[1] = s[1];
            d[2] = s[0];
            d[3] = s[3];
        }
        let old = SelectObject(mem, bmp.into());
        let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
        let _ = UpdateLayeredWindow(
            hwnd,
            Some(screen),
            Some(&POINT { x, y }),
            Some(&SIZE { cx: w, cy: h }),
            Some(mem),
            Some(&POINT { x: 0, y: 0 }),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        );
        SelectObject(mem, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
}
