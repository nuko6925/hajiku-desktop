//! Windows: フォーカスを取らない最前面の半透明ウィンドウ (WS_EX_NOACTIVATE + UpdateLayeredWindow) として
//! タスクバーのすぐ上に出す。入力はポインタ (マウス・タッチ・ペン共通)。
//! IME (TSF) とは名前付きパイプでつながる (このプログラムがサーバ)

use std::cell::RefCell;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::Instant;

use hajiku::osk_ipc::{encode, LineBuf, OskSnapshot, ToIme};
use hajiku::pipe_win::{Pipe, PipeListener};
use tiny_skia::Pixmap;
use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::Input::Pointer::EnableMouseInPointer;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::text::Text;
use crate::ui::{Action, Ui};
use crate::Options;

const WM_PIPE: u32 = WM_APP + 1;
const TIMER_ID: usize = 1;
const PA_NOACTIVATE: isize = 3;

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
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// もう起動していれば閉じさせて true
pub fn toggle_existing() -> bool {
    match Pipe::connect() {
        Ok(p) => {
            let _ = p.write_all(b"quit\n");
            true
        }
        Err(_) => false,
    }
}

pub fn run(opts: Options, ui: Ui) -> Result<(), String> {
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

        APP.with(|a| {
            *a.borrow_mut() = Some(App {
                hwnd,
                ui,
                text: Text::new(),
                opts,
                rx,
                clients: Vec::new(),
                seq: 0,
                origin: (0, 0),
                scale: 1.0,
            })
        });
        with_app(|app| {
            app.ui.dirty = true;
            app.after_event();
        });
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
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
                    post(hwnd);
                    let (tx2, cid) = (tx.clone(), id);
                    std::thread::spawn(move || reader(cid, p, tx2, hwnd));
                }
                Err(_) => std::thread::sleep(std::time::Duration::from_millis(200)),
            }
        }
    });
}

fn post(hwnd: isize) {
    unsafe {
        let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_PIPE, WPARAM(0), LPARAM(0));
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
                post(hwnd);
            }
        }
    }
    let _ = tx.send(Event::Closed(id));
    post(hwnd);
}

fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f)))
}

fn lparam_point(lp: LPARAM) -> (i32, i32) {
    ((lp.0 & 0xFFFF) as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as i16 as i32)
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_POINTERACTIVATE => return LRESULT(PA_NOACTIVATE),
        WM_PIPE => {
            with_app(|a| a.on_pipe());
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
        WM_POINTERCAPTURECHANGED => {
            with_app(|a| {
                a.ui.pointer_cancel();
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

    fn active_client(&mut self) -> Option<&mut Client> {
        self.clients.iter_mut().filter(|c| c.snap.is_some()).max_by_key(|c| c.seq)
    }

    fn on_pipe(&mut self) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                Event::New(id, pipe) => self.clients.push(Client { id, pipe, snap: None, seq: 0 }),
                Event::Closed(id) => self.clients.retain(|c| c.id != id),
                Event::Line(id, line) => {
                    if line.trim() == "quit" {
                        unsafe { PostQuitMessage(0) };
                        continue;
                    }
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
            }
        }
        // 「入力欄なし」になった IME が残っていても、最後に入力欄があったものを使う
        self.ui.set_connected(!self.clients.is_empty());
        let snap = self.active_client().and_then(|c| c.snap.clone()).unwrap_or_else(OskSnapshot::inactive);
        self.ui.set_snapshot(snap);
        self.after_event();
    }

    fn send(&mut self, m: &ToIme) {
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
                Action::Quit => unsafe { PostQuitMessage(0) },
            }
        }
        if self.ui.dirty {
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
                self.hwnd,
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
        }
    }
}
