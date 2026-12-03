//! 編集セッション (TSF で文書を書き換える時は必ずこの中で行う) と、未確定文字列の操作

use std::cell::RefCell;

use windows::core::{implement, Interface, Result};
use windows::Win32::System::Variant::VARIANT;
use windows_core::BOOL;
use windows::Win32::Foundation::{RECT};
use windows::Win32::UI::TextServices::*;

type Job = Box<dyn FnOnce(u32) -> Result<()>>;

/// 中身を一度だけ実行する編集セッション
#[implement(ITfEditSession)]
pub struct EditSession {
    job: RefCell<Option<Job>>,
}

impl ITfEditSession_Impl for EditSession_Impl {
    fn DoEditSession(&self, ec: u32) -> Result<()> {
        match self.job.borrow_mut().take() {
            Some(j) => j(ec),
            None => Ok(()),
        }
    }
}

/// 文書のロックを取って job を実行する (読み書き。キー処理中は同期、それ以外は非同期になりうる)
pub fn request(ctx: &ITfContext, client_id: u32, sync: bool, job: impl FnOnce(u32) -> Result<()> + 'static) -> Result<()> {
    let es: ITfEditSession = EditSession { job: RefCell::new(Some(Box::new(job))) }.into();
    let flags = if sync { TF_ES_SYNC | TF_ES_READWRITE } else { TF_ES_ASYNCDONTCARE | TF_ES_READWRITE };
    unsafe { ctx.RequestEditSession(client_id, &es, flags)?.ok() }
}

/// 未確定・確定の表示に必要なもの (コアのセッションから取り出したもの)
pub struct Output {
    /// 確定した文字列
    pub commit: String,
    /// 未確定文字列 (UTF-16)
    pub preedit: Vec<u16>,
    pub cursor: i32,
    /// 変換中の候補の範囲 (UTF-16)
    pub highlight: Option<(i32, i32)>,
}

/// range を [start, end) (range の先頭からの UTF-16 位置) に縮めた複製
fn sub_range(ec: u32, range: &ITfRange, start: i32, end: i32) -> Result<ITfRange> {
    unsafe {
        let r = range.Clone()?;
        r.Collapse(ec, TF_ANCHOR_START)?;
        let mut moved = 0;
        r.ShiftEnd(ec, end, &mut moved, std::ptr::null())?;
        r.ShiftStart(ec, start, &mut moved, std::ptr::null())?;
        Ok(r)
    }
}

fn set_selection(ec: u32, ctx: &ITfContext, range: &ITfRange) -> Result<()> {
    let sel = TF_SELECTION {
        range: std::mem::ManuallyDrop::new(Some(range.clone())),
        style: TF_SELECTIONSTYLE { ase: TF_AE_NONE, fInterimChar: BOOL(0) },
    };
    // 複製すると参照が漏れるので、そのまま渡して最後に 1 回だけ解放する
    let r = unsafe { ctx.SetSelection(ec, std::slice::from_ref(&sel)) };
    // ManuallyDrop の中身を解放
    let mut s = sel;
    unsafe { std::mem::ManuallyDrop::drop(&mut s.range) };
    r
}

/// range の末尾にカーソルを置く
fn caret_to_end(ec: u32, ctx: &ITfContext, range: &ITfRange) -> Result<()> {
    unsafe {
        let r = range.Clone()?;
        r.Collapse(ec, TF_ANCHOR_END)?;
        set_selection(ec, ctx, &r)
    }
}

fn set_attr(ec: u32, ctx: &ITfContext, range: &ITfRange, atom: u32) -> Result<()> {
    unsafe {
        let prop = ctx.GetProperty(&GUID_PROP_ATTRIBUTE)?;
        prop.SetValue(ec, range, &VARIANT::from(atom as i32))
    }
}

/// 確定・未確定を文書に反映する。戻り値: 新しいコンポジション (未確定が残っていれば) と、未確定の位置 (画面座標)
pub fn apply(
    ec: u32,
    ctx: &ITfContext,
    mut comp: Option<ITfComposition>,
    sink: &ITfCompositionSink,
    out: &Output,
    attr_input: u32,
    attr_converted: u32,
) -> Result<(Option<ITfComposition>, Option<RECT>)> {
    unsafe {
        // 1. 確定
        if !out.commit.is_empty() {
            let text = crate::wide(&out.commit);
            match comp.take() {
                Some(c) => {
                    let r = c.GetRange()?;
                    r.SetText(ec, 0, &text)?;
                    clear_attr(ec, ctx, &r);
                    caret_to_end(ec, ctx, &r)?;
                    c.EndComposition(ec)?;
                }
                None => {
                    let ins: ITfInsertAtSelection = ctx.cast()?;
                    let r = ins.InsertTextAtSelection(ec, INSERT_TEXT_AT_SELECTION_FLAGS(0), &text)?;
                    caret_to_end(ec, ctx, &r)?;
                }
            }
        }
        // 2. 未確定
        if out.preedit.is_empty() {
            if let Some(c) = comp.take() {
                let r = c.GetRange()?;
                r.SetText(ec, 0, &[])?;
                c.EndComposition(ec)?;
            }
            return Ok((None, None));
        }
        let c = match comp {
            Some(c) => c,
            None => {
                let ins: ITfInsertAtSelection = ctx.cast()?;
                let r = ins.InsertTextAtSelection(ec, TF_IAS_QUERYONLY, &[])?;
                let cc: ITfContextComposition = ctx.cast()?;
                cc.StartComposition(ec, &r, sink)?
            }
        };
        let range = c.GetRange()?;
        range.SetText(ec, 0, &out.preedit)?;
        let _ = set_attr(ec, ctx, &range, attr_input);
        if let Some((s, e)) = out.highlight {
            if let Ok(h) = sub_range(ec, &range, s, e) {
                let _ = set_attr(ec, ctx, &h, attr_converted);
            }
        }
        if let Ok(cur) = sub_range(ec, &range, out.cursor, out.cursor) {
            let _ = set_selection(ec, ctx, &cur);
        }
        // 候補ウィンドウの位置: 未確定の先頭。レイアウトがまだ無いアプリでは文字カーソルの位置
        let rect = ctx
            .GetActiveView()
            .ok()
            .and_then(|view| {
                let head = sub_range(ec, &range, 0, 1.min(out.preedit.len() as i32)).ok()?;
                let mut rc = RECT::default();
                let mut clipped = BOOL(0);
                view.GetTextExt(ec, &head, &mut rc, &mut clipped).ok()?;
                (rc.bottom > rc.top || rc.right > rc.left || rc.left != 0 || rc.top != 0).then_some(rc)
            })
            .or_else(caret_rect);
        Ok((Some(c), rect))
    }
}

fn clear_attr(ec: u32, ctx: &ITfContext, range: &ITfRange) {
    unsafe {
        if let Ok(prop) = ctx.GetProperty(&GUID_PROP_ATTRIBUTE) {
            let _ = prop.Clear(ec, range);
        }
    }
}

/// コンポジションを (文字列はそのまま) 終える
pub fn end(ec: u32, ctx: &ITfContext, comp: &ITfComposition) -> Result<()> {
    unsafe {
        let r = comp.GetRange()?;
        clear_attr(ec, ctx, &r);
        caret_to_end(ec, ctx, &r)?;
        comp.EndComposition(ec)
    }
}

/// フォーカスのある窓の文字カーソル (画面座標)
pub fn caret_rect() -> Option<RECT> {
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::UI::WindowsAndMessaging::{GetGUIThreadInfo, GUITHREADINFO};
    unsafe {
        let mut gi = GUITHREADINFO { cbSize: std::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        GetGUIThreadInfo(windows::Win32::System::Threading::GetCurrentThreadId(), &mut gi).ok()?;
        if gi.hwndCaret.is_invalid() {
            return None;
        }
        let mut tl = windows::Win32::Foundation::POINT { x: gi.rcCaret.left, y: gi.rcCaret.top };
        let mut br = windows::Win32::Foundation::POINT { x: gi.rcCaret.right, y: gi.rcCaret.bottom };
        let _ = ClientToScreen(gi.hwndCaret, &mut tl);
        let _ = ClientToScreen(gi.hwndCaret, &mut br);
        Some(RECT { left: tl.x, top: tl.y, right: br.x, bottom: br.y })
    }
}

/// 選択範囲 (文字カーソル) の位置 (画面座標)。読み取りだけの編集セッションの中で
pub fn selection_rect(ec: u32, ctx: &ITfContext) -> Option<RECT> {
    unsafe {
        let mut sel = [TF_SELECTION::default()];
        let mut fetched = 0u32;
        ctx.GetSelection(ec, TF_DEFAULT_SELECTION, &mut sel, &mut fetched).ok()?;
        let range = std::mem::ManuallyDrop::take(&mut sel[0].range)?;
        if fetched == 0 {
            return None;
        }
        let view = ctx.GetActiveView().ok()?;
        let mut rc = RECT::default();
        let mut clipped = BOOL(0);
        view.GetTextExt(ec, &range, &mut rc, &mut clipped).ok()?;
        (rc.bottom > rc.top).then_some(rc)
    }
}

/// 読み取りだけの編集セッション (非同期になりうる)
pub fn request_read(ctx: &ITfContext, client_id: u32, job: impl FnOnce(u32) -> Result<()> + 'static) -> Result<()> {
    let es: ITfEditSession = EditSession { job: RefCell::new(Some(Box::new(job))) }.into();
    unsafe { ctx.RequestEditSession(client_id, &es, TF_ES_ASYNCDONTCARE | TF_ES_READ)?.ok() }
}
