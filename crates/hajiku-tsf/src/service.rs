//! テキストサービス本体。アプリのスレッドごとに 1 つ作られる (STA。同じスレッドからしか呼ばれない)

use std::cell::RefCell;
use std::panic::{catch_unwind, AssertUnwindSafe};

use hajiku::{InputMode, KeyInput, Session, SpecialKey};
use windows::core::{implement, ComObject, IUnknown, Interface, Ref, Result, GUID};
use windows::Win32::System::Variant::VARIANT;
use windows_core::IUnknownImpl;
use windows_core::BOOL;
use windows::Win32::Foundation::{E_INVALIDARG, LPARAM, RECT, WPARAM};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::TextServices::*;

use crate::candwin::CandWindow;
use crate::modeind::ModeIndicator;
use crate::edit::{self, Output};
use crate::osk::OskConn;
use hajiku::osk_ipc::{self, OskSnapshot, ToIme};
use crate::{attrs, keys};

#[implement(
    ITfTextInputProcessorEx,
    ITfTextInputProcessor,
    ITfKeyEventSink,
    ITfThreadMgrEventSink,
    ITfCompositionSink,
    ITfDisplayAttributeProvider,
    ITfCompartmentEventSink
)]
pub struct TextService {
    st: RefCell<State>,
}

#[derive(Default)]
struct State {
    tm: Option<ITfThreadMgr>,
    client: u32,
    session: Option<Session>,
    /// 未確定文字列 (コンポジション) とその文書
    comp: Option<ITfComposition>,
    ctx: Option<ITfContext>,
    tm_cookie: u32,
    openclose_cookie: u32,
    cand: Option<CandWindow>,
    /// 最後に分かった未確定の位置 (画面座標)
    anchor: Option<RECT>,
    attr_input: u32,
    attr_converted: u32,
    /// 自分でコンパートメントを書き換えている最中 (OnChange を無視する)
    syncing_mode: bool,
    /// オンスクリーンキーボードとのつながり
    osk: Option<OskConn>,
    /// このスレッドの窓が前面にある
    foreground: bool,
    /// 「あ / A」の表示
    modeind: Option<ModeIndicator>,
    /// 設定 (hajiku-settings が書く settings.json)
    settings: hajiku::settings::SettingsWatcher,
}

/// 設定ファイルが変わっていれば読み直して、セッションに反映する
fn apply_settings(st: &mut State) {
    st.settings.refresh();
    let set = st.settings.get().clone();
    if let Some(s) = st.session.as_mut() {
        s.fullwidth_space = set.fullwidth_space;
        s.no_learn = !set.learn;
    }
}

impl TextService {
    pub fn new() -> TextService {
        crate::object_created();
        TextService { st: RefCell::new(State::default()) }
    }
}

impl Drop for TextService {
    fn drop(&mut self) {
        crate::object_dropped();
    }
}

fn compartment(tm: &ITfThreadMgr, guid: &GUID) -> Result<ITfCompartment> {
    unsafe { tm.cast::<ITfCompartmentMgr>()?.GetCompartment(guid) }
}

fn variant_i32(v: &VARIANT) -> i32 {
    i32::try_from(v).unwrap_or(0)
}

type Svc = ComObject<TextService>;

/// 物理キーボードの入力モード → 開閉・変換モードのコンパートメント (タスクバーの「あ / A」)
fn sync_compartments(this: &Svc) {
    let (tm, client, mode) = {
        let st = this.st.borrow();
        let Some(s) = &st.session else { return };
        let Some(tm) = st.tm.clone() else { return };
        (tm, st.client, s.input_mode())
    };
    let open = mode == InputMode::Hiragana;
    this.st.borrow_mut().syncing_mode = true;
    unsafe {
        if let Ok(c) = compartment(&tm, &GUID_COMPARTMENT_KEYBOARD_OPENCLOSE) {
            let cur = c.GetValue().map(|v| variant_i32(&v)).unwrap_or(-1);
            if cur != open as i32 {
                let _ = c.SetValue(client, &VARIANT::from(open as i32));
            }
        }
        if let Ok(c) = compartment(&tm, &GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION) {
            let v = if open { TF_CONVERSIONMODE_NATIVE | TF_CONVERSIONMODE_FULLSHAPE } else { TF_CONVERSIONMODE_ALPHANUMERIC };
            let _ = c.SetValue(client, &VARIANT::from(v as i32));
        }
    }
    this.st.borrow_mut().syncing_mode = false;
}

/// コアのセッションの出力 (確定・未確定) を文書に反映し、候補ウィンドウを更新する
fn flush(this: &Svc, ctx: &ITfContext, sync: bool) {
    let (out, forward, comp, client, ai, ac) = {
        let mut st = this.st.borrow_mut();
        let Some(s) = st.session.as_mut() else { return };
        let commit = s.take_commit();
        let forward = s.take_forward();
        let (pre, cur, hl) = s.preedit();
        let u16_len = |n: usize| pre.chars().take(n).map(char::len_utf16).sum::<usize>() as i32;
        let out = Output { commit, preedit: crate::wide(&pre), cursor: u16_len(cur), highlight: hl.map(|(a, b)| (u16_len(a), u16_len(b))) };
        (out, forward, st.comp.clone(), st.client, st.attr_input, st.attr_converted)
    };
    let need_edit = !out.commit.is_empty() || !out.preedit.is_empty() || comp.is_some();
    if need_edit {
        let sink: ITfCompositionSink = this.to_interface();
        let this2 = this.clone();
        let ctx2 = ctx.clone();
        let r = edit::request(ctx, client, sync, move |ec| {
            let (c, rect) = edit::apply(ec, &ctx2, comp, &sink, &out, ai, ac)?;
            {
                let mut st = this2.st.borrow_mut();
                st.comp = c;
                st.ctx = Some(ctx2.clone());
                if rect.is_some() {
                    st.anchor = rect;
                }
            }
            update_candidates(&this2);
            Ok(())
        });
        if let Err(e) = r {
            crate::debug_log(&format!("edit session: {e:?}"));
        }
    } else {
        update_candidates(this);
    }
    send_keys(&forward);
}

/// 未確定があって候補があれば候補ウィンドウを出す (次の語の予測だけの時は出さない)。
/// オンスクリーンキーボードを出している間は候補はそちらの候補バーだけに出す
fn update_candidates(this: &Svc) {
    update_candidate_window(this);
    publish_osk(this);
}

fn update_candidate_window(this: &Svc) {
    let mut st = this.st.borrow_mut();
    let st = &mut *st;
    let Some(s) = &st.session else { return };
    let set = st.settings.get();
    let osk = set.candidates_only_on_osk && st.osk.as_ref().map(|o| o.is_shown()).unwrap_or(false);
    // 確定のあとの次の語の候補は、設定でオンの時だけ候補ウィンドウにも出す
    let wanted = if s.is_predicting() { set.predict_next } else { s.is_composing() };
    let show = !osk && wanted && !s.candidates().is_empty();
    if !show {
        if let Some(w) = &st.cand {
            w.hide();
        }
        return;
    }
    if st.cand.is_none() {
        let weak = this.clone();
        st.cand = CandWindow::new(Box::new(move |i| select_candidate(&weak, i)));
    }
    let texts: Vec<String> = s.candidates().iter().map(|c| c.text.clone()).collect();
    let sel = s.selected();
    let ps = s.page_size;
    if st.anchor.is_none() {
        st.anchor = edit::caret_rect();
    }
    if let (Some(w), Some(a)) = (st.cand.as_mut(), st.anchor) {
        w.show(&texts, sel, ps, a);
    }
}

/// 入力モードを切り替えた時: 文字カーソルのそばに「あ / A」を少しだけ出す
fn show_mode(this: &Svc) {
    let (ctx, client, hiragana) = {
        let st = this.st.borrow();
        let Some(s) = &st.session else { return };
        (st.ctx.clone(), st.client, s.input_mode() == InputMode::Hiragana)
    };
    let this2 = this.clone();
    let show = move |rect: Option<RECT>| {
        let Some(rect) = rect.or_else(edit::caret_rect) else { return };
        let mut st = this2.st.borrow_mut();
        if st.modeind.is_none() {
            st.modeind = ModeIndicator::new();
        }
        if let Some(m) = &st.modeind {
            m.show(hiragana, rect);
        }
    };
    match ctx {
        Some(ctx) => {
            let ctx2 = ctx.clone();
            let show = std::rc::Rc::new(show);
            let show2 = show.clone();
            if edit::request_read(&ctx, client, move |ec| {
                show2(edit::selection_rect(ec, &ctx2));
                Ok(())
            })
            .is_err()
            {
                show(None);
            }
        }
        None => show(None),
    }
}

/// OSK に今の状態を送る
fn publish_osk(this: &Svc) {
    let st = this.st.borrow();
    let (Some(o), Some(s)) = (&st.osk, &st.session) else { return };
    if !o.is_connected() {
        return;
    }
    let active = st.foreground && st.ctx.is_some();
    let snap = if active { OskSnapshot::of(s, true) } else { OskSnapshot::inactive() };
    o.publish(&snap);
}

/// OSK から操作が届いた・つながった・切れた (UI スレッド)
fn on_osk(this: &Svc, hwnd: isize) {
    // 別の処理の途中 (メッセージが入れ子で配られた) なら、後でもう一度
    if this.st.try_borrow_mut().is_err() {
        crate::osk::repost(hwnd);
        return;
    }
    let (ctx, applied) = {
        let mut st = this.st.borrow_mut();
        let st = &mut *st;
        let msgs = st.osk.as_ref().map(|o| o.drain()).unwrap_or_default();
        let ctx = st.ctx.clone().filter(|_| st.foreground);
        let mut applied = false;
        for m in &msgs {
            if let ToIme::Visible { visible } = *m {
                if let Some(o) = &st.osk {
                    o.set_visible(visible);
                }
                continue;
            }
            if *m == ToIme::Hello {
                if let Some(o) = &st.osk {
                    o.forget_last();
                }
                continue;
            }
            // 入力欄が無い (前面でない) 時の操作は捨てる
            if let (Some(s), Some(_)) = (st.session.as_mut(), ctx.as_ref()) {
                osk_ipc::apply(s, m);
                applied = true;
            }
        }
        (ctx, applied)
    };
    match ctx {
        Some(ctx) if applied => flush(this, &ctx, false),
        _ => update_candidates(this),
    }
}

/// 入力欄 (文書) のいちばん上の文脈
fn top_context(dim: Option<&ITfDocumentMgr>) -> Option<ITfContext> {
    unsafe { dim?.GetTop().ok() }
}

fn select_candidate(this: &Svc, i: usize) {
    let ctx = {
        let mut st = this.st.borrow_mut();
        let Some(s) = st.session.as_mut() else { return };
        s.select_candidate(i);
        st.ctx.clone()
    };
    if let Some(ctx) = ctx {
        flush(this, &ctx, false);
    }
}

/// 未確定を (表示どおりに) 確定してコンポジションを終える。フォーカスが移る時など
fn finish(this: &Svc) {
    let (comp, ctx, client) = {
        let mut st = this.st.borrow_mut();
        if let Some(s) = st.session.as_mut() {
            s.focus_out();
            let _ = s.take_commit(); // 文書には表示どおりの文字が既にある
            let _ = s.take_forward();
        }
        if let Some(w) = &st.cand {
            w.hide();
        }
        (st.comp.take(), st.ctx.clone(), st.client)
    };
    if let (Some(comp), Some(ctx)) = (comp, ctx) {
        let ctx2 = ctx.clone();
        let _ = edit::request(&ctx, client, false, move |ec| edit::end(ec, &ctx2, &comp));
    }
}

/// OSK から来たキー (BS・改行など) をアプリへ送る
fn send_keys(keys: &[SpecialKey]) {
    if keys.is_empty() {
        return;
    }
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

fn key_of(wparam: WPARAM, lparam: LPARAM) -> Option<(KeyInput, u32)> {
    let scan = ((lparam.0 >> 16) & 0xFF) as u32;
    keys::map(wparam.0 as u32, scan)
}

impl ITfTextInputProcessor_Impl for TextService_Impl {
    fn Activate(&self, ptim: Ref<'_, ITfThreadMgr>, tid: u32) -> Result<()> {
        self.ActivateEx(ptim, tid, 0)
    }

    fn Deactivate(&self) -> Result<()> {
        let this = self.to_object();
        finish(&this);
        {
            let mut st = self.st.borrow_mut();
            st.foreground = false;
        }
        publish_osk(&this);
        let mut st = self.st.borrow_mut();
        if let Some(tm) = st.tm.take() {
            unsafe {
                if let Ok(src) = tm.cast::<ITfSource>() {
                    let _ = src.UnadviseSink(st.tm_cookie);
                }
                if let Ok(km) = tm.cast::<ITfKeystrokeMgr>() {
                    let _ = km.UnadviseKeyEventSink(st.client);
                }
                if let Ok(c) = compartment(&tm, &GUID_COMPARTMENT_KEYBOARD_OPENCLOSE) {
                    if let Ok(src) = c.cast::<ITfSource>() {
                        let _ = src.UnadviseSink(st.openclose_cookie);
                    }
                }
            }
        }
        st.cand = None; // 候補ウィンドウ (と、この service への参照) を消す
        st.osk = None;
        st.modeind = None;
        st.session = None;
        st.ctx = None;
        st.comp = None;
        Ok(())
    }
}

impl ITfTextInputProcessorEx_Impl for TextService_Impl {
    fn ActivateEx(&self, ptim: Ref<'_, ITfThreadMgr>, tid: u32, _flags: u32) -> Result<()> {
        let tm = ptim.ok()?.clone();
        crate::debug_log("activate");
        {
            let mut st = self.st.borrow_mut();
            st.tm = Some(tm.clone());
            st.client = tid;
            let mut s = Session::new(crate::engine());
            st.settings.refresh();
            // 最初は直接入力 (半角/全角・変換・ひらがなキーで日本語に)。設定で最初からひらがなにもできる
            s.set_input_mode(if st.settings.get().start_direct { InputMode::Direct } else { InputMode::Hiragana });
            st.session = Some(s);
            apply_settings(&mut st);
        }
        unsafe {
            let unk: IUnknown = self.to_interface();
            let cookie = tm.cast::<ITfSource>()?.AdviseSink(&ITfThreadMgrEventSink::IID, &unk)?;
            let ks: ITfKeyEventSink = self.to_interface();
            tm.cast::<ITfKeystrokeMgr>()?.AdviseKeyEventSink(tid, &ks, true)?;
            let oc = compartment(&tm, &GUID_COMPARTMENT_KEYBOARD_OPENCLOSE)?;
            let oc_cookie = oc.cast::<ITfSource>()?.AdviseSink(&ITfCompartmentEventSink::IID, &unk)?;
            // 表示属性の番号
            let (mut ai, mut ac) = (0, 0);
            if let Ok(cat) = CoCreateInstance::<_, ITfCategoryMgr>(&CLSID_TF_CategoryMgr, None, CLSCTX_INPROC_SERVER) {
                ai = cat.RegisterGUID(&crate::GUID_ATTR_INPUT).unwrap_or(0);
                ac = cat.RegisterGUID(&crate::GUID_ATTR_CONVERTED).unwrap_or(0);
            }
            let focus_ctx = top_context(tm.GetFocus().ok().as_ref());
            let this = self.to_object();
            let osk = OskConn::new(Box::new(move |h| on_osk(&this, h)));
            let mut st = self.st.borrow_mut();
            st.tm_cookie = cookie;
            st.openclose_cookie = oc_cookie;
            st.attr_input = ai;
            st.attr_converted = ac;
            st.ctx = focus_ctx;
            st.foreground = true;
            st.osk = osk;
        }
        sync_compartments(&self.to_object());
        Ok(())
    }
}

impl ITfKeyEventSink_Impl for TextService_Impl {
    fn OnSetFocus(&self, foreground: BOOL) -> Result<()> {
        let fg = foreground.as_bool();
        {
            let mut st = self.st.borrow_mut();
            st.foreground = fg;
            if fg {
                apply_settings(&mut st);
            }
            if let Some(o) = &st.osk {
                o.set_want(fg);
            }
            // ほかのアプリに切り替わった: 候補ウィンドウを隠す (戻ったら次のキーで出し直す)
            if !fg {
                if let Some(w) = &st.cand {
                    w.hide();
                }
            }
        }
        publish_osk(&self.to_object());
        Ok(())
    }

    fn OnTestKeyDown(&self, pic: Ref<'_, ITfContext>, wparam: WPARAM, lparam: LPARAM) -> Result<BOOL> {
        if pic.is_none() {
            return Ok(false.into());
        }
        let Some((k, m)) = key_of(wparam, lparam) else { return Ok(false.into()) };
        let st = self.st.borrow();
        Ok(st.session.as_ref().map(|s| s.would_handle(k, m)).unwrap_or(false).into())
    }

    fn OnKeyDown(&self, pic: Ref<'_, ITfContext>, wparam: WPARAM, lparam: LPARAM) -> Result<BOOL> {
        let Some(ctx) = pic.as_ref().cloned() else { return Ok(false.into()) };
        let Some((k, m)) = key_of(wparam, lparam) else { return Ok(false.into()) };
        let this = self.to_object();
        let r = catch_unwind(AssertUnwindSafe(|| {
            let (handled, mode_before, mode_after) = {
                let mut st = self.st.borrow_mut();
                let Some(s) = st.session.as_mut() else { return false };
                let before = s.input_mode();
                let h = s.process_key(k, m);
                (h, before, s.input_mode())
            };
            if handled {
                flush(&this, &ctx, true);
            }
            if mode_before != mode_after {
                sync_compartments(&this);
                show_mode(&this);
            }
            handled
        }));
        Ok(r.unwrap_or(false).into())
    }

    fn OnTestKeyUp(&self, _: Ref<'_, ITfContext>, _: WPARAM, _: LPARAM) -> Result<BOOL> {
        Ok(false.into())
    }

    fn OnKeyUp(&self, _: Ref<'_, ITfContext>, _: WPARAM, _: LPARAM) -> Result<BOOL> {
        Ok(false.into())
    }

    fn OnPreservedKey(&self, _: Ref<'_, ITfContext>, _: *const GUID) -> Result<BOOL> {
        Ok(false.into())
    }
}

impl ITfThreadMgrEventSink_Impl for TextService_Impl {
    fn OnInitDocumentMgr(&self, _: Ref<'_, ITfDocumentMgr>) -> Result<()> {
        Ok(())
    }
    fn OnUninitDocumentMgr(&self, _: Ref<'_, ITfDocumentMgr>) -> Result<()> {
        Ok(())
    }
    fn OnSetFocus(&self, focus: Ref<'_, ITfDocumentMgr>, _prev: Ref<'_, ITfDocumentMgr>) -> Result<()> {
        // 別の入力欄へ: 未確定は表示どおり確定して終える
        let this = self.to_object();
        finish(&this);
        {
            let mut st = self.st.borrow_mut();
            st.ctx = top_context(focus.as_ref());
            st.anchor = None;
        }
        publish_osk(&this);
        Ok(())
    }
    fn OnPushContext(&self, _: Ref<'_, ITfContext>) -> Result<()> {
        Ok(())
    }
    fn OnPopContext(&self, _: Ref<'_, ITfContext>) -> Result<()> {
        Ok(())
    }
}

impl ITfCompositionSink_Impl for TextService_Impl {
    fn OnCompositionTerminated(&self, _ec: u32, _comp: Ref<'_, ITfComposition>) -> Result<()> {
        // アプリが未確定を終わらせた (よそをクリック等)。文字はそのまま残る
        let mut st = self.st.borrow_mut();
        st.comp = None;
        if let Some(s) = st.session.as_mut() {
            s.reset();
        }
        if let Some(w) = &st.cand {
            w.hide();
        }
        Ok(())
    }
}

impl ITfDisplayAttributeProvider_Impl for TextService_Impl {
    fn EnumDisplayAttributeInfo(&self) -> Result<IEnumTfDisplayAttributeInfo> {
        Ok(attrs::AttrEnum::new().into())
    }
    fn GetDisplayAttributeInfo(&self, guid: *const GUID) -> Result<ITfDisplayAttributeInfo> {
        if guid.is_null() {
            return Err(E_INVALIDARG.into());
        }
        attrs::info(unsafe { &*guid }).ok_or_else(|| E_INVALIDARG.into())
    }
}

impl ITfCompartmentEventSink_Impl for TextService_Impl {
    fn OnChange(&self, guid: *const GUID) -> Result<()> {
        if guid.is_null() || unsafe { *guid } != GUID_COMPARTMENT_KEYBOARD_OPENCLOSE {
            return Ok(());
        }
        let (tm, syncing) = {
            let st = self.st.borrow();
            (st.tm.clone(), st.syncing_mode)
        };
        if syncing {
            return Ok(());
        }
        let Some(tm) = tm else { return Ok(()) };
        // 半角/全角 キーやタスクバーの「あ / A」で開閉された
        let open = unsafe { compartment(&tm, &GUID_COMPARTMENT_KEYBOARD_OPENCLOSE)?.GetValue() }.map(|v| variant_i32(&v) != 0)?;
        let ctx = {
            let mut st = self.st.borrow_mut();
            if let Some(s) = st.session.as_mut() {
                s.set_input_mode(if open { InputMode::Hiragana } else { InputMode::Direct });
            }
            st.ctx.clone()
        };
        let this = self.to_object();
        if let Some(ctx) = ctx {
            flush(&this, &ctx, false);
        }
        sync_compartments(&this);
        show_mode(&this);
        Ok(())
    }
}
