//! オンスクリーンキーボード (hajiku-osk.exe) とのつながり。
//! 別スレッドでパイプにつなぎ・読み、届いた操作はメッセージ専用ウィンドウで UI スレッドに渡す。
//! つなぎに行くのはこのスレッドの窓が前面にある間だけ (開いているだけのアプリは何もしない)

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use hajiku::osk_ipc::{encode, LineBuf, OskSnapshot, ToIme};
use hajiku::pipe_win::Pipe;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;

const CLASS: PCWSTR = w!("HajikuTsfOskLink");
const WM_OSK: u32 = WM_APP + 7;

struct Shared {
    pipe: Mutex<Option<Arc<Pipe>>>,
    stop: AtomicBool,
    /// このスレッドの窓が前面にある (つなぎに行く)
    want: AtomicBool,
}

pub struct OskConn {
    hwnd: HWND,
    shared: Arc<Shared>,
    rx: Receiver<ToIme>,
    thread: Option<JoinHandle<()>>,
    last: RefCell<Option<Vec<u8>>>,
    callback: *mut Box<dyn Fn(isize)>,
    /// キーボードが出ている (隠して常駐している間は false)
    visible: Cell<bool>,
}

/// 処理できなかった時に、メッセージを積み直す (後で on_message がもう一度呼ばれる)
pub fn repost(hwnd: isize) {
    post(hwnd);
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_OSK {
        let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as usize as *const Box<dyn Fn(isize)>;
        if !p.is_null() {
            (*p)(hwnd.0 as isize);
        }
        return LRESULT(0);
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

fn post(hwnd: isize) {
    unsafe {
        let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_OSK, WPARAM(0), LPARAM(0));
    }
}

fn worker(shared: Arc<Shared>, tx: Sender<ToIme>, hwnd: isize) {
    while !shared.stop.load(Ordering::Relaxed) {
        if !shared.want.load(Ordering::Relaxed) {
            std::thread::park_timeout(Duration::from_secs(2));
            continue;
        }
        let Ok(p) = Pipe::connect() else {
            std::thread::park_timeout(Duration::from_secs(2));
            continue;
        };
        let p = Arc::new(p);
        *shared.pipe.lock().unwrap_or_else(|e| e.into_inner()) = Some(p.clone());
        post(hwnd); // つながった
        let mut lb = LineBuf::default();
        let mut buf = vec![0u8; 16384];
        loop {
            match p.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    lb.push(&buf[..n]);
                    while let Some(l) = lb.next_line() {
                        if let Ok(m) = serde_json_from(&l) {
                            let _ = tx.send(m);
                        }
                    }
                    post(hwnd);
                }
            }
        }
        *shared.pipe.lock().unwrap_or_else(|e| e.into_inner()) = None;
        post(hwnd); // 切れた
    }
}

fn serde_json_from(l: &str) -> Result<ToIme, ()> {
    hajiku::osk_ipc::decode_to_ime(l).ok_or(())
}

impl OskConn {
    /// on_message: 操作が届いた・つながった・切れた時に UI スレッドで呼ばれる (引数は積み直し用の窓)
    pub fn new(on_message: Box<dyn Fn(isize)>) -> Option<OskConn> {
        unsafe {
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(wndproc),
                hInstance: crate::dll_instance(),
                lpszClassName: CLASS,
                ..Default::default()
            };
            RegisterClassExW(&wc);
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                CLASS,
                w!(""),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(crate::dll_instance()),
                None,
            )
            .ok()?;
            let callback = Box::into_raw(Box::new(on_message));
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, callback as _);
            let shared = Arc::new(Shared { pipe: Mutex::new(None), stop: AtomicBool::new(false), want: AtomicBool::new(true) });
            let (tx, rx) = channel();
            let (s2, h) = (shared.clone(), hwnd.0 as isize);
            let thread = std::thread::Builder::new().name("hajiku-osk-link".into()).spawn(move || worker(s2, tx, h)).ok();
            Some(OskConn { hwnd, shared, rx, thread, last: RefCell::new(None), callback, visible: Cell::new(true) })
        }
    }

    pub fn is_connected(&self) -> bool {
        self.shared.pipe.lock().map(|p| p.is_some()).unwrap_or(false)
    }

    /// キーボードが出ていて、候補をそちらに任せる
    pub fn is_shown(&self) -> bool {
        self.is_connected() && self.visible.get()
    }

    pub fn set_visible(&self, v: bool) {
        self.visible.set(v);
    }

    /// 前面になった / 外れた
    pub fn set_want(&self, want: bool) {
        let was = self.shared.want.swap(want, Ordering::Relaxed);
        if want && !was {
            if let Some(t) = &self.thread {
                t.thread().unpark();
            }
        }
    }

    pub fn drain(&self) -> Vec<ToIme> {
        self.rx.try_iter().collect()
    }

    pub fn forget_last(&self) {
        *self.last.borrow_mut() = None;
    }

    /// 状態を送る (前回と同じなら送らない)
    pub fn publish(&self, snap: &OskSnapshot) {
        let data = encode(snap);
        if self.last.borrow().as_ref() == Some(&data) {
            return;
        }
        let pipe = self.shared.pipe.lock().ok().and_then(|p| p.clone());
        let Some(p) = pipe else { return };
        if p.write_all(&data).is_err() {
            p.close();
            return;
        }
        *self.last.borrow_mut() = Some(data);
    }
}

impl Drop for OskConn {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        if let Some(p) = self.shared.pipe.lock().ok().and_then(|p| p.clone()) {
            p.close();
        }
        if let Some(t) = self.thread.take() {
            t.thread().unpark();
            let _ = t.join();
        }
        unsafe {
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(self.hwnd);
            drop(Box::from_raw(self.callback));
        }
    }
}
