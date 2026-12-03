//! 入力モードの表示: 半角/全角 などで切り替えた時に、文字カーソルのそばに「あ」「A」を少しのあいだ出す。
//! 候補ウィンドウと同じく、フォーカスを取らない半透明のポップアップに Direct2D で描く

use windows::core::{w, Result, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::*;

const CLASS: PCWSTR = w!("HajikuModeIndicator");
const TIMER_HIDE: usize = 1;
/// 表示しておく時間
const SHOW_MS: u32 = 900;

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        // クリックは下の窓へ素通し
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_TIMER if wp.0 == TIMER_HIDE => {
            let _ = KillTimer(Some(hwnd), TIMER_HIDE);
            let _ = ShowWindow(hwnd, SW_HIDE);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

pub struct ModeIndicator {
    hwnd: HWND,
    d2d: ID2D1Factory,
    dw: IDWriteFactory,
}

impl ModeIndicator {
    pub fn new() -> Option<ModeIndicator> {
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
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT,
                CLASS,
                w!(""),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                Some(crate::dll_instance()),
                None,
            )
            .ok()?;
            let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).ok()?;
            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()?;
            Some(ModeIndicator { hwnd, d2d, dw })
        }
    }

    /// caret: 文字カーソルの位置 (画面座標)。その右下に出す
    pub fn show(&self, hiragana: bool, caret: RECT) {
        if let Err(e) = self.draw(hiragana, caret) {
            crate::debug_log(&format!("mode indicator: {e:?}"));
        }
    }

    fn draw(&self, hiragana: bool, caret: RECT) -> Result<()> {
        unsafe {
            let s = GetDpiForWindow(self.hwnd).max(96) as f32 / 96.0;
            let size = (30.0 * s).round() as i32;
            let (dark, bg, border, fg, accent) = colors();
            let _ = dark;

            let mon = MonitorFromPoint(POINT { x: caret.left, y: caret.bottom }, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(mon, &mut mi);
            let wa = mi.rcWork;
            let mut x = caret.right + (4.0 * s) as i32;
            let mut y = caret.bottom + (2.0 * s) as i32;
            if y + size > wa.bottom {
                y = caret.top - size - (2.0 * s) as i32;
            }
            x = x.clamp(wa.left, (wa.right - size).max(wa.left));
            y = y.max(wa.top);

            let screen = GetDC(None);
            let mem = CreateCompatibleDC(Some(screen));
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
            let bmp = CreateDIBSection(Some(mem), &bi, DIB_RGB_COLORS, &mut bits, None, 0)?;
            let old = SelectObject(mem, bmp.into());
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0,
                dpiY: 96.0,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            };
            let rt = self.d2d.CreateDCRenderTarget(&props)?;
            rt.BindDC(mem, &RECT { left: 0, top: 0, right: size, bottom: size })?;
            rt.BeginDraw();
            rt.Clear(Some(&D2D1_COLOR_F::default()));
            let f = size as f32;
            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: 0.5, top: 0.5, right: f - 0.5, bottom: f - 0.5 },
                radiusX: 6.0 * s,
                radiusY: 6.0 * s,
            };
            rt.FillRoundedRectangle(&rr, &rt.CreateSolidColorBrush(&bg, None)?);
            rt.DrawRoundedRectangle(&rr, &rt.CreateSolidColorBrush(&border, None)?, 1.0, None);
            let fmt = self.dw.CreateTextFormat(
                w!("Yu Gothic UI"),
                None,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                17.0 * s,
                w!("ja-jp"),
            )?;
            fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            let label: Vec<u16> = (if hiragana { "あ" } else { "A" }).encode_utf16().collect();
            let color = if hiragana { accent } else { fg };
            rt.DrawText(
                &label,
                &fmt,
                &D2D_RECT_F { left: 0.0, top: 0.0, right: f, bottom: f },
                &rt.CreateSolidColorBrush(&color, None)?,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
                DWRITE_MEASURING_MODE_NATURAL,
            );
            let _ = rt.EndDraw(None, None);
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
            let _ = UpdateLayeredWindow(
                self.hwnd,
                Some(screen),
                Some(&POINT { x, y }),
                Some(&SIZE { cx: size, cy: size }),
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
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            SetTimer(Some(self.hwnd), TIMER_HIDE, SHOW_MS, None);
        }
        Ok(())
    }
}

fn colors() -> (bool, D2D1_COLOR_F, D2D1_COLOR_F, D2D1_COLOR_F, D2D1_COLOR_F) {
    let c = |v: u32| D2D1_COLOR_F {
        r: ((v >> 16) & 0xFF) as f32 / 255.0,
        g: ((v >> 8) & 0xFF) as f32 / 255.0,
        b: (v & 0xFF) as f32 / 255.0,
        a: 1.0,
    };
    if crate::candwin::is_dark() {
        (true, c(0x2C2C2C), c(0x454545), c(0xFFFFFF), c(0x60CDFF))
    } else {
        (false, c(0xF9F9F9), c(0xDADADA), c(0x1A1A1A), c(0x005FB8))
    }
}

impl Drop for ModeIndicator {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}
