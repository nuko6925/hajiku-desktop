//! 候補ウィンドウ。フォーカスを取らない半透明のポップアップ (UpdateLayeredWindow) に
//! Direct2D + DirectWrite で描く (カラー絵文字も出る)。Windows 11 の配色 (ライト / ダーク)

use std::cell::RefCell;

use windows::core::{w, Result, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::*;

const CLASS: PCWSTR = w!("HajikuCandidateWindow");

struct Theme {
    bg: D2D1_COLOR_F,
    border: D2D1_COLOR_F,
    text: D2D1_COLOR_F,
    sub: D2D1_COLOR_F,
    sel: D2D1_COLOR_F,
    accent: D2D1_COLOR_F,
}

fn rgba(c: u32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: ((c >> 16) & 0xFF) as f32 / 255.0, g: ((c >> 8) & 0xFF) as f32 / 255.0, b: (c & 0xFF) as f32 / 255.0, a }
}

/// アプリの配色がダークか (HKCU\...\Personalize\AppsUseLightTheme = 0)
pub fn is_dark() -> bool {
    let mut v: u32 = 1;
    let mut n = 4u32;
    let dark = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut u32 as *mut _),
            Some(&mut n),
        )
        .is_ok()
            && v == 0
    };
    dark
}

fn theme() -> Theme {
    if is_dark() {
        Theme {
            bg: rgba(0x2C2C2C, 1.0),
            border: rgba(0x454545, 1.0),
            text: rgba(0xFFFFFF, 1.0),
            sub: rgba(0x9E9E9E, 1.0),
            sel: rgba(0xFFFFFF, 0.08),
            accent: rgba(0x60CDFF, 1.0),
        }
    } else {
        Theme {
            bg: rgba(0xF9F9F9, 1.0),
            border: rgba(0xDADADA, 1.0),
            text: rgba(0x1A1A1A, 1.0),
            sub: rgba(0x6E6E6E, 1.0),
            sel: rgba(0x000000, 0.06),
            accent: rgba(0x005FB8, 1.0),
        }
    }
}

/// ウィンドウプロシージャから使うもの
struct Inner {
    on_select: Box<dyn Fn(usize)>,
    /// 表示中の行 (クライアント座標の上端・下端) と候補の番号
    rows: Vec<(i32, i32, usize)>,
}

pub struct CandWindow {
    hwnd: HWND,
    inner: *mut RefCell<Inner>,
    d2d: ID2D1Factory,
    dw: IDWriteFactory,
}

fn register_class() {
    unsafe {
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: crate::dll_instance(),
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        // 2 回目以降は「既にある」で失敗するが問題ない
        RegisterClassExW(&wc);
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_LBUTTONUP => {
            let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as usize as *mut RefCell<Inner>;
            if !p.is_null() {
                let y = ((lp.0 >> 16) & 0xFFFF) as i16 as i32;
                let hit = (*p).borrow().rows.iter().find(|r| y >= r.0 && y < r.1).map(|r| r.2);
                if let Some(i) = hit {
                    // 選んだ後の処理で自分が消されることがあるので、借用を外してから呼ぶ
                    let f: *const dyn Fn(usize) = &*(*p).borrow().on_select;
                    (*f)(i);
                }
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

impl CandWindow {
    pub fn new(on_select: Box<dyn Fn(usize)>) -> Option<CandWindow> {
        register_class();
        unsafe {
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_LAYERED,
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
            let inner = Box::into_raw(Box::new(RefCell::new(Inner { on_select, rows: Vec::new() })));
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, inner as _);
            let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).ok()?;
            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()?;
            Some(CandWindow { hwnd, inner, d2d, dw })
        }
    }

    pub fn hide(&self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    /// anchor: 未確定文字列の先頭の位置 (画面座標)。その下 (入らなければ上) に出す
    pub fn show(&mut self, cands: &[String], selected: Option<usize>, page_size: usize, anchor: RECT) {
        if let Err(e) = self.draw(cands, selected, page_size, anchor) {
            crate::debug_log(&format!("candidate window: {e:?}"));
        }
    }

    fn draw(&mut self, cands: &[String], selected: Option<usize>, page_size: usize, anchor: RECT) -> Result<()> {
        unsafe {
            let dpi = GetDpiForWindow(self.hwnd).max(96) as f32;
            let s = dpi / 96.0;
            let th = theme();
            let page_size = page_size.max(1);
            let page = selected.unwrap_or(0) / page_size;
            let pages = cands.len().div_ceil(page_size);
            let start = page * page_size;
            let items = &cands[start..(start + page_size).min(cands.len())];

            let fmt = self.dw.CreateTextFormat(
                w!("Yu Gothic UI"),
                None,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                16.0 * s,
                w!("ja-jp"),
            )?;
            let small = self.dw.CreateTextFormat(
                w!("Segoe UI"),
                None,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                12.0 * s,
                w!("ja-jp"),
            )?;
            for f in [&fmt, &small] {
                f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            }

            // 寸法
            let pad = 5.0 * s;
            let row_h = (32.0 * s).round();
            let num_w = 26.0 * s;
            let mut text_w: f32 = 0.0;
            let layouts: Vec<IDWriteTextLayout> = items
                .iter()
                .map(|t| {
                    let w16: Vec<u16> = t.encode_utf16().collect();
                    self.dw.CreateTextLayout(&w16, &fmt, 4096.0, row_h)
                })
                .collect::<Result<_>>()?;
            for l in &layouts {
                let mut m = DWRITE_TEXT_METRICS::default();
                l.GetMetrics(&mut m)?;
                text_w = text_w.max(m.widthIncludingTrailingWhitespace);
            }
            let footer = if pages > 1 { 22.0 * s } else { 0.0 };
            let w = (pad * 2.0 + num_w + text_w + 18.0 * s).max(150.0 * s).ceil() as i32;
            let h = (pad * 2.0 + row_h * items.len() as f32 + footer).ceil() as i32;

            // 位置: 未確定の下。画面からはみ出すなら上
            let mon = MonitorFromPoint(POINT { x: anchor.left, y: anchor.bottom }, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(mon, &mut mi);
            let wa = mi.rcWork;
            let mut x = anchor.left - (pad + num_w) as i32;
            let mut y = anchor.bottom + (4.0 * s) as i32;
            if y + h > wa.bottom {
                y = anchor.top - h - (4.0 * s) as i32;
            }
            x = x.clamp(wa.left, (wa.right - w).max(wa.left));
            y = y.max(wa.top);

            // 描画先 (32bit, 上から下)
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
            rt.BindDC(mem, &RECT { left: 0, top: 0, right: w, bottom: h })?;
            rt.BeginDraw();
            rt.Clear(Some(&D2D1_COLOR_F::default()));
            let brush = |c: &D2D1_COLOR_F| rt.CreateSolidColorBrush(c, None);
            let rr = |l: f32, t: f32, r: f32, b: f32, rad: f32| D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: l, top: t, right: r, bottom: b },
                radiusX: rad,
                radiusY: rad,
            };
            let (wf, hf) = (w as f32, h as f32);
            rt.FillRoundedRectangle(&rr(0.5, 0.5, wf - 0.5, hf - 0.5, 8.0 * s), &brush(&th.bg)?);
            rt.DrawRoundedRectangle(&rr(0.5, 0.5, wf - 0.5, hf - 0.5, 8.0 * s), &brush(&th.border)?, 1.0, None);

            let text_b = brush(&th.text)?;
            let sub_b = brush(&th.sub)?;
            let mut rows = Vec::new();
            for (i, l) in layouts.iter().enumerate() {
                let top = pad + row_h * i as f32;
                let idx = start + i;
                if Some(idx) == selected {
                    rt.FillRoundedRectangle(&rr(pad, top + 1.0, wf - pad, top + row_h - 1.0, 5.0 * s), &brush(&th.sel)?);
                    // 左の青い印 (Windows 11 の選択表示)
                    rt.FillRoundedRectangle(
                        &rr(pad + 1.0, top + row_h * 0.28, pad + 1.0 + 3.0 * s, top + row_h * 0.72, 1.5 * s),
                        &brush(&th.accent)?,
                    );
                }
                let num: Vec<u16> = format!("{}", i + 1).encode_utf16().collect();
                rt.DrawText(
                    &num,
                    &small,
                    &D2D_RECT_F { left: pad + 9.0 * s, top, right: pad + num_w, bottom: top + row_h },
                    &sub_b,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
                rt.DrawTextLayout(
                    windows_numerics::Vector2 { X: pad + num_w, Y: top },
                    l,
                    &text_b,
                    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                );
                rows.push((top as i32, (top + row_h) as i32, idx));
            }
            if pages > 1 {
                let f: Vec<u16> = format!("{}/{}", page + 1, pages).encode_utf16().collect();
                let small_r = self.dw.CreateTextLayout(&f, &small, wf - pad * 2.0 - 8.0 * s, footer)?;
                small_r.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING)?;
                rt.DrawTextLayout(
                    windows_numerics::Vector2 { X: pad, Y: pad + row_h * items.len() as f32 },
                    &small_r,
                    &sub_b,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
            }
            let _ = rt.EndDraw(None, None);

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
            (*self.inner).borrow_mut().rows = rows;
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
        Ok(())
    }
}

impl Drop for CandWindow {
    fn drop(&mut self) {
        unsafe {
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(self.hwnd);
            drop(Box::from_raw(self.inner));
        }
    }
}
