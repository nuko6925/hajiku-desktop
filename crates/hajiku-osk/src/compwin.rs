//! 外付け入力の未確定・候補の表示。ゲームの中には文字カーソルが無いので、前面の窓の下寄りの中央に出す。
//! 1 行目に未確定 (変換中の候補は青)、2 行目に候補 (番号付き、1 ページ 9 個)

use std::cell::Cell;
use std::time::{Duration, Instant};

use hajiku::osk_ipc::OskSnapshot;
use tiny_skia::{Color, FillRule, Pixmap, Rect, Transform};
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::text::Text;
use crate::ui::Theme;

const TIMER_HIDE: usize = 1;

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_TIMER if wp.0 == TIMER_HIDE => {
            let _ = KillTimer(Some(hwnd), TIMER_HIDE);
            let _ = ShowWindow(hwnd, SW_HIDE);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

pub struct CompWindow {
    hwnd: HWND,
    /// あ / A を出している間 (空の表示で消さない)
    flash_until: Cell<Option<Instant>>,
}

fn paint(c: u32) -> tiny_skia::Paint<'static> {
    let mut p = tiny_skia::Paint::default();
    p.set_color(Color::from_rgba8((c >> 16) as u8, (c >> 8) as u8, c as u8, (c >> 24) as u8));
    p.anti_alias = true;
    p
}

fn rrect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    let mut pb = tiny_skia::PathBuilder::new();
    let k = 0.552_284_8 * r;
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

impl CompWindow {
    pub fn new() -> Option<CompWindow> {
        unsafe {
            let inst = GetModuleHandleW(None).ok()?;
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(wndproc),
                hInstance: inst.into(),
                lpszClassName: w!("HajikuExtComposition"),
                ..Default::default()
            };
            RegisterClassExW(&wc);
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
                w!("HajikuExtComposition"),
                w!(""),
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
            .ok()?;
            Some(CompWindow { hwnd, flash_until: Cell::new(None) })
        }
    }

    pub fn hide(&self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_HIDE);
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    fn scale(&self) -> f32 {
        unsafe { GetDpiForWindow(self.hwnd).max(96) as f32 / 96.0 }
    }

    /// 前面の窓の下寄りの中央 (w, h は画面ピクセル)
    fn place(&self, w: i32, h: i32) -> (i32, i32) {
        unsafe {
            let fg = GetForegroundWindow();
            let mut r = RECT::default();
            if fg.is_invalid() || GetWindowRect(fg, &mut r).is_err() {
                return (100, 100);
            }
            let x = r.left + ((r.right - r.left) - w) / 2;
            let y = r.top + ((r.bottom - r.top) as f32 * 0.72) as i32 - h / 2;
            (x, y)
        }
    }

    /// 未確定と候補。どちらも無ければ隠す
    pub fn show(&self, text: &mut Text, theme: &Theme, preedit: &str, hl: Option<(usize, usize)>, snap: &OskSnapshot) {
        let cands = if snap.composing { &snap.candidates[..] } else { &[] };
        if preedit.is_empty() && cands.is_empty() {
            if self.flash_until.get().is_some_and(|t| Instant::now() < t) {
                return;
            }
            self.hide();
            return;
        }
        self.flash_until.set(None);
        let s = self.scale();
        let size = 18.0 * s;
        let pad = 10.0 * s;
        let row_h = 34.0 * s;
        // 候補は選択中を含むページ
        let page = usize::try_from(snap.selected).unwrap_or(0) / 9;
        let page_items: Vec<(usize, &String)> = cands.iter().enumerate().skip(page * 9).take(9).collect();
        let pre_w = text.width(preedit, size);
        let mut cand_w = 0.0;
        let mut items = Vec::new();
        for (i, c) in &page_items {
            let label = format!("{} {}", i - page * 9 + 1, c);
            let w = text.width(&label, size * 0.92) + 18.0 * s;
            items.push((*i, label, cand_w, w));
            cand_w += w;
        }
        let w = (pre_w.max(cand_w) + pad * 2.0).max(120.0 * s).ceil();
        let rows = if items.is_empty() { 1.0 } else { 2.0 };
        let h = (row_h * rows + pad * 1.2).ceil();
        let Some(mut pix) = Pixmap::new(w as u32, h as u32) else { return };
        let id = Transform::identity();
        if let Some(p) = rrect(0.5, 0.5, w - 1.0, h - 1.0, 10.0 * s) {
            pix.fill_path(&p, &paint(theme.bg), FillRule::Winding, id, None);
        }
        // 1 行目: 未確定 (下線、変換中の候補は青)
        let y0 = pad * 0.6 + row_h / 2.0;
        let chars: Vec<char> = preedit.chars().collect();
        let mut x = pad;
        let segs: Vec<(String, bool)> = match hl {
            Some((a, b)) => vec![
                (chars[..a].iter().collect(), false),
                (chars[a..b].iter().collect(), true),
                (chars[b..].iter().collect(), false),
            ],
            None => vec![(preedit.to_owned(), false)],
        };
        for (seg, hi) in segs {
            if seg.is_empty() {
                continue;
            }
            let sw = text.width(&seg, size);
            if hi {
                if let Some(p) = rrect(x - 2.0 * s, y0 - row_h * 0.38, sw + 4.0 * s, row_h * 0.76, 4.0 * s) {
                    pix.fill_path(&p, &paint(theme.accent), FillRule::Winding, id, None);
                }
            }
            text.draw_left(&mut pix, &seg, x, y0, size, if hi { theme.on_accent } else { theme.text });
            if let Some(r) = Rect::from_xywh(x, y0 + row_h * 0.33, sw, (1.5 * s).max(1.0)) {
                pix.fill_rect(r, &paint(theme.text), id, None);
            }
            x += sw;
        }
        // 2 行目: 候補
        if !items.is_empty() {
            let y1 = y0 + row_h;
            for (i, label, cx, cw) in &items {
                let lx = pad + cx;
                if *i as i32 == snap.selected {
                    if let Some(p) = rrect(lx, y1 - row_h * 0.42, *cw - 4.0 * s, row_h * 0.84, 6.0 * s) {
                        pix.fill_path(&p, &paint(theme.cand_selected), FillRule::Winding, id, None);
                    }
                }
                text.draw_left(&mut pix, label, lx + 7.0 * s, y1, size * 0.92, theme.text);
            }
        }
        let (px, py) = self.place(w as i32, h as i32);
        crate::win::blit_layered(self.hwnd, &pix, px, py);
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_HIDE);
        }
    }

    /// 入力モードを切り替えた時に少しだけ「あ / A」
    pub fn flash_mode(&self, text: &mut Text, theme: &Theme, hiragana: bool) {
        let s = self.scale();
        let size = (40.0 * s).ceil();
        let Some(mut pix) = Pixmap::new(size as u32, size as u32) else { return };
        if let Some(p) = rrect(0.5, 0.5, size - 1.0, size - 1.0, 8.0 * s) {
            pix.fill_path(&p, &paint(theme.bg), FillRule::Winding, Transform::identity(), None);
        }
        text.draw_centered(&mut pix, if hiragana { "あ" } else { "A" }, size / 2.0, size / 2.0, 22.0 * s, if hiragana { theme.accent } else { theme.text });
        let (x, y) = self.place(size as i32, size as i32);
        crate::win::blit_layered(self.hwnd, &pix, x, y);
        self.flash_until.set(Some(Instant::now() + Duration::from_millis(900)));
        unsafe {
            SetTimer(Some(self.hwnd), TIMER_HIDE, 900, None);
        }
    }
}

impl Drop for CompWindow {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}
