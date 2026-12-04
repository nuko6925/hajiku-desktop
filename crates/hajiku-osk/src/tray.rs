//! タスクトレイのアイコン。左クリックでキーボードの表示 / 非表示、右クリックでメニュー

use tiny_skia::{FillRule, Pixmap, Transform};
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::text::Text;

const WM_TRAY: u32 = WM_APP + 20;
const ID_TOGGLE: usize = 1;
const ID_APPS: usize = 2;
const ID_QUIT: usize = 3;
const ID_SETTINGS: usize = 4;

/// メインの窓へ送るメッセージ
pub const WM_CMD_TOGGLE: u32 = WM_APP + 21;
pub const WM_CMD_APPS: u32 = WM_APP + 22;
pub const WM_CMD_QUIT: u32 = WM_APP + 23;
pub const WM_CMD_SETTINGS: u32 = WM_APP + 24;

pub struct Tray {
    hwnd: HWND,
    icon: HICON,
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_TRAY {
        let main = HWND(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as usize as *mut _);
        let ev = (lp.0 & 0xFFFF) as u32;
        if ev == WM_LBUTTONUP {
            let _ = PostMessageW(Some(main), WM_CMD_TOGGLE, WPARAM(0), LPARAM(0));
        } else if ev == WM_RBUTTONUP || ev == WM_CONTEXTMENU {
            if let Ok(menu) = CreatePopupMenu() {
                let _ = AppendMenuW(menu, MF_STRING, ID_TOGGLE, w!("キーボードを表示 / 隠す"));
                let _ = AppendMenuW(menu, MF_STRING, ID_SETTINGS, w!("設定 (辞書・学習)…"));
                let _ = AppendMenuW(menu, MF_STRING, ID_APPS, w!("外付け入力を使うアプリ…"));
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
                let _ = AppendMenuW(menu, MF_STRING, ID_QUIT, w!("終了"));
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                // メニューを閉じられるように、この (見えない) 窓を前面に
                let _ = SetForegroundWindow(hwnd);
                let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, Some(0), hwnd, None);
                let _ = DestroyMenu(menu);
                let m = match cmd.0 as usize {
                    ID_TOGGLE => WM_CMD_TOGGLE,
                    ID_APPS => WM_CMD_APPS,
                    ID_QUIT => WM_CMD_QUIT,
                    ID_SETTINGS => WM_CMD_SETTINGS,
                    _ => 0,
                };
                if m != 0 {
                    let _ = PostMessageW(Some(main), m, WPARAM(0), LPARAM(0));
                }
            }
        }
        return LRESULT(0);
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

/// 「あ」のアイコンを描いて作る
fn make_icon(text: &mut Text) -> HICON {
    let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16) * 2;
    let Some(mut pix) = Pixmap::new(size as u32, size as u32) else { return HICON::default() };
    let f = size as f32;
    let mut paint = tiny_skia::Paint::default();
    paint.set_color_rgba8(0x3C, 0x86, 0xF4, 0xFF);
    paint.anti_alias = true;
    let r = f * 0.22;
    let mut pb = tiny_skia::PathBuilder::new();
    let k = 0.552_284_8 * r;
    pb.move_to(r, 0.0);
    pb.line_to(f - r, 0.0);
    pb.cubic_to(f - r + k, 0.0, f, r - k, f, r);
    pb.line_to(f, f - r);
    pb.cubic_to(f, f - r + k, f - r + k, f, f - r, f);
    pb.line_to(r, f);
    pb.cubic_to(r - k, f, 0.0, f - r + k, 0.0, f - r);
    pb.line_to(0.0, r);
    pb.cubic_to(0.0, r - k, r - k, 0.0, r, 0.0);
    pb.close();
    if let Some(p) = pb.finish() {
        pix.fill_path(&p, &paint, FillRule::Winding, Transform::identity(), None);
    }
    text.draw_centered(&mut pix, "あ", f / 2.0, f / 2.0, f * 0.7, 0xFFFFFFFF);
    unsafe {
        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size,
                biHeight: -size,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let Ok(color) = CreateDIBSection(None, &bi, DIB_RGB_COLORS, &mut bits, None, 0) else { return HICON::default() };
        let dst = std::slice::from_raw_parts_mut(bits as *mut u8, (size * size * 4) as usize);
        for (d, s) in dst.chunks_exact_mut(4).zip(pix.data().chunks_exact(4)) {
            d[0] = s[2];
            d[1] = s[1];
            d[2] = s[0];
            d[3] = s[3];
        }
        let mask = CreateBitmap(size, size, 1, 1, None);
        let info = ICONINFO { fIcon: true.into(), xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
        let icon = CreateIconIndirect(&info).unwrap_or_default();
        let _ = DeleteObject(color.into());
        let _ = DeleteObject(mask.into());
        icon
    }
}

impl Tray {
    /// main: メニューの操作を送る窓
    pub fn new(main: HWND, text: &mut Text) -> Option<Tray> {
        unsafe {
            let inst = GetModuleHandleW(None).ok()?;
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(wndproc),
                hInstance: inst.into(),
                lpszClassName: w!("HajikuTray"),
                ..Default::default()
            };
            RegisterClassExW(&wc);
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("HajikuTray"),
                w!("Hajiku"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(inst.into()),
                None,
            )
            .ok()?;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, main.0 as _);
            let icon = make_icon(text);
            let mut nid = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: hwnd,
                uID: 1,
                uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
                uCallbackMessage: WM_TRAY,
                hIcon: icon,
                ..Default::default()
            };
            let tip: Vec<u16> = "Hajiku キーボード".encode_utf16().collect();
            nid.szTip[..tip.len()].copy_from_slice(&tip);
            let _ = Shell_NotifyIconW(NIM_ADD, &nid);
            Some(Tray { hwnd, icon })
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            let nid = NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: self.hwnd, uID: 1, ..Default::default() };
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            let _ = DestroyIcon(self.icon);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}
