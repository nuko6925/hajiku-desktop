//! C ABI (include/hajiku.h)。fcitx5 アドオン (C++) と Windows TSF から使う。
//!
//! - 文字列は UTF-8。`hajiku_session_take_commit` の戻り値だけは呼び出し側が `hajiku_string_free` で解放する
//! - それ以外の `const char*` の戻り値はセッションが持っていて、次にそのセッションを変更する呼び出しまで有効
//! - Rust 側の panic はここで止めて (fcitx5 / アプリのプロセスを落とさない) 既定値を返す
//! - ポインタ引数は NULL か、このライブラリが返した生きているものであること (各関数共通の Safety)
#![allow(clippy::missing_safety_doc)]

use std::ffi::{c_char, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use crate::converter::Converter;
use crate::keys::Mode;
use crate::session::{Engine, InputMode, KeyInput, Session, SpecialKey};

pub struct HajikuEngine {
    engine: Engine,
    error: Option<CString>,
}

pub struct HajikuSession {
    s: Session,
    preedit: CString,
    cands: Vec<CString>,
    cands_dirty: bool,
}

#[repr(C)]
#[derive(Default)]
pub struct HajikuPreedit {
    /// カーソル位置 (UTF-8 バイト / UTF-16 単位)
    pub cursor_bytes: u32,
    pub cursor_utf16: u32,
    /// 変換中の候補の範囲 (has_highlight = 0 なら無し)
    pub has_highlight: u32,
    pub hl_start_bytes: u32,
    pub hl_end_bytes: u32,
    pub hl_start_utf16: u32,
    pub hl_end_utf16: u32,
}

#[repr(C)]
#[derive(Default)]
pub struct HajikuOskState {
    pub mode: i32,
    pub input_mode: i32,
    pub composing: u32,
    pub toggling: u32,
    pub cursor_next: u32,
    pub cycle_enabled: u32,
    pub modifiable: u32,
    pub shift: u32,
}

fn guard<T>(default: T, f: impl FnOnce() -> T) -> T {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or(default)
}

unsafe fn str_arg<'a>(p: *const c_char) -> Option<&'a str> {
    if p.is_null() {
        None
    } else {
        CStr::from_ptr(p).to_str().ok()
    }
}

fn cstring(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap_or_default()
}

/// 辞書 (dict.db, conn.bin) のディレクトリと、学習・ユーザ辞書を置くディレクトリ。
/// 辞書が開けなくても NULL にはならない (hajiku_engine_error で理由を見られる)
#[no_mangle]
pub unsafe extern "C" fn hajiku_engine_new(
    dict_dir: *const c_char,
    user_dir: *const c_char,
) -> *mut HajikuEngine {
    guard(std::ptr::null_mut(), || {
        let (Some(d), Some(u)) = (str_arg(dict_dir), str_arg(user_dir)) else {
            return std::ptr::null_mut();
        };
        let (conv, err) = Converter::open(&PathBuf::from(d), &PathBuf::from(u));
        Box::into_raw(Box::new(HajikuEngine {
            engine: Arc::new(Mutex::new(conv)),
            error: err.map(|e| cstring(&e)),
        }))
    })
}

/// 辞書を開けなかった理由。問題なければ NULL
#[no_mangle]
pub unsafe extern "C" fn hajiku_engine_error(e: *const HajikuEngine) -> *const c_char {
    match e.as_ref().and_then(|e| e.error.as_ref()) {
        Some(c) => c.as_ptr(),
        None => std::ptr::null(),
    }
}

/// セッションが残っていても呼んでよい (エンジン本体は最後のセッションと一緒に解放される)
#[no_mangle]
pub unsafe extern "C" fn hajiku_engine_free(e: *mut HajikuEngine) {
    if !e.is_null() {
        drop(Box::from_raw(e));
    }
}

/// ユーザ辞書に追加。1: 追加した / 0: 既にある・よみが不正
#[no_mangle]
pub unsafe extern "C" fn hajiku_engine_user_dict_add(
    e: *mut HajikuEngine,
    reading: *const c_char,
    surface: *const c_char,
) -> i32 {
    guard(0, || {
        let (Some(e), Some(r), Some(s)) = (e.as_ref(), str_arg(reading), str_arg(surface)) else {
            return 0;
        };
        let c = e.engine.lock().unwrap_or_else(|x| x.into_inner());
        c.user.add(r, s) as i32
    })
}

/// ユーザ辞書のファイル (Google 日本語入力 / MS-IME / ATOK のテキスト、Mac の .plist) を読み込む。追加した数
#[no_mangle]
pub unsafe extern "C" fn hajiku_engine_user_dict_import(
    e: *mut HajikuEngine,
    data: *const u8,
    len: usize,
) -> i32 {
    guard(-1, || {
        let Some(e) = e.as_ref() else { return -1 };
        if data.is_null() {
            return -1;
        }
        let bytes = std::slice::from_raw_parts(data, len);
        let words = crate::userdict::parse_file(bytes);
        let c = e.engine.lock().unwrap_or_else(|x| x.into_inner());
        c.user.add_all(&words).added as i32
    })
}

/// 学習をすべて消す
#[no_mangle]
pub unsafe extern "C" fn hajiku_engine_clear_learning(e: *mut HajikuEngine) {
    guard((), || {
        if let Some(e) = e.as_ref() {
            e.engine
                .lock()
                .unwrap_or_else(|x| x.into_inner())
                .learn
                .clear();
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn hajiku_session_new(e: *mut HajikuEngine) -> *mut HajikuSession {
    guard(std::ptr::null_mut(), || {
        let Some(e) = e.as_ref() else {
            return std::ptr::null_mut();
        };
        Box::into_raw(Box::new(HajikuSession {
            s: Session::new(e.engine.clone()),
            preedit: CString::default(),
            cands: Vec::new(),
            cands_dirty: true,
        }))
    })
}

#[no_mangle]
pub unsafe extern "C" fn hajiku_session_free(s: *mut HajikuSession) {
    if !s.is_null() {
        drop(Box::from_raw(s));
    }
}

/// セッションを変更する操作
unsafe fn with<T>(s: *mut HajikuSession, default: T, f: impl FnOnce(&mut Session) -> T) -> T {
    let Some(h) = s.as_mut() else { return default };
    h.cands_dirty = true;
    guard(default, || f(&mut h.s))
}

/// 印字できる文字のキー (Shift 適用済みの文字)。1: 処理した / 0: アプリへ送る
#[no_mangle]
pub unsafe extern "C" fn hajiku_session_key_char(
    s: *mut HajikuSession,
    codepoint: u32,
    mods: u32,
) -> i32 {
    with(s, 0, |s| match char::from_u32(codepoint) {
        Some(c) => s.process_key(KeyInput::Char(c), mods) as i32,
        None => 0,
    })
}

/// 特殊キー (HAJIKU_KEY_*)。1: 処理した / 0: アプリへ送る
#[no_mangle]
pub unsafe extern "C" fn hajiku_session_key_special(
    s: *mut HajikuSession,
    key: u32,
    mods: u32,
) -> i32 {
    with(s, 0, |s| match SpecialKey::from_u32(key) {
        Some(k) => s.process_key(KeyInput::Special(k), mods) as i32,
        None => 0,
    })
}

#[no_mangle]
pub unsafe extern "C" fn hajiku_session_osk_tap(s: *mut HajikuSession, idx: u32) {
    with(s, (), |s| s.osk_tap(idx as usize))
}

#[no_mangle]
pub unsafe extern "C" fn hajiku_session_osk_flick(s: *mut HajikuSession, idx: u32, dir: u32) {
    with(s, (), |s| s.osk_flick(idx as usize, dir as usize))
}

#[no_mangle]
pub unsafe extern "C" fn hajiku_session_osk_long_press(s: *mut HajikuSession, idx: u32) -> i32 {
    with(s, 0, |s| s.osk_long_press(idx as usize) as i32)
}

#[no_mangle]
pub unsafe extern "C" fn hajiku_session_osk_set_mode(s: *mut HajikuSession, mode: i32) {
    with(s, (), |s| {
        if let Some(m) = Mode::from_i32(mode) {
            s.set_osk_mode(m)
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn hajiku_session_osk_state(
    s: *const HajikuSession,
    out: *mut HajikuOskState,
) {
    let (Some(h), Some(out)) = (s.as_ref(), out.as_mut()) else {
        return;
    };
    let st = h.s.osk_state();
    *out = HajikuOskState {
        mode: h.s.osk_mode() as i32,
        input_mode: h.s.input_mode() as i32,
        composing: st.composing as u32,
        toggling: st.toggling as u32,
        cursor_next: st.cursor_next as u32,
        cycle_enabled: st.cycle_enabled as u32,
        modifiable: st.modifiable as u32,
        shift: st.shift as u32,
    };
}

/// トグル入力の時間切れ。1: 表示を更新すべき
#[no_mangle]
pub unsafe extern "C" fn hajiku_session_tick(s: *mut HajikuSession) -> i32 {
    with(s, 0, |s| s.tick() as i32)
}

#[no_mangle]
pub unsafe extern "C" fn hajiku_session_select_candidate(s: *mut HajikuSession, idx: u32) {
    with(s, (), |s| s.select_candidate(idx as usize))
}

#[no_mangle]
pub unsafe extern "C" fn hajiku_session_insert_text(s: *mut HajikuSession, text: *const c_char) {
    let Some(t) = str_arg(text) else { return };
    with(s, (), |s| s.insert_text(t))
}

#[no_mangle]
pub unsafe extern "C" fn hajiku_session_commit_all(s: *mut HajikuSession) {
    with(s, (), |s| s.commit_all())
}

#[no_mangle]
pub unsafe extern "C" fn hajiku_session_focus_out(s: *mut HajikuSession) {
    with(s, (), |s| s.focus_out())
}

#[no_mangle]
pub unsafe extern "C" fn hajiku_session_reset(s: *mut HajikuSession) {
    with(s, (), |s| s.reset())
}

#[no_mangle]
pub unsafe extern "C" fn hajiku_session_set_context(
    s: *mut HajikuSession,
    before_cursor: *const c_char,
) {
    let Some(t) = str_arg(before_cursor) else {
        return;
    };
    with(s, (), |s| s.set_context(t))
}

/// direct: 変換しない (パスワード欄など) / no_learn: 学習しない / fullwidth_space: 空白を全角に / predict_next: 次単語予測
#[no_mangle]
pub unsafe extern "C" fn hajiku_session_set_options(
    s: *mut HajikuSession,
    direct: i32,
    no_learn: i32,
    fullwidth_space: i32,
    predict_next: i32,
) {
    with(s, (), |s| {
        if s.direct != (direct != 0) && s.is_composing() {
            s.commit_all();
        }
        s.direct = direct != 0;
        s.no_learn = no_learn != 0;
        s.fullwidth_space = fullwidth_space != 0;
        s.predict_next = predict_next != 0;
    })
}

/// 0: ひらがな / 1: 直接入力
#[no_mangle]
pub unsafe extern "C" fn hajiku_session_input_mode(s: *const HajikuSession) -> i32 {
    s.as_ref().map(|h| h.s.input_mode() as i32).unwrap_or(0)
}

#[no_mangle]
pub unsafe extern "C" fn hajiku_session_set_input_mode(s: *mut HajikuSession, mode: i32) {
    with(s, (), |s| {
        s.set_input_mode(if mode == 1 {
            InputMode::Direct
        } else {
            InputMode::Hiragana
        })
    })
}

#[no_mangle]
pub unsafe extern "C" fn hajiku_session_is_composing(s: *const HajikuSession) -> i32 {
    s.as_ref().map(|h| h.s.is_composing() as i32).unwrap_or(0)
}

/// 確定した文字列 (前回から)。無ければ NULL。hajiku_string_free で解放
#[no_mangle]
pub unsafe extern "C" fn hajiku_session_take_commit(s: *mut HajikuSession) -> *mut c_char {
    let Some(h) = s.as_mut() else {
        return std::ptr::null_mut();
    };
    let t = h.s.take_commit();
    if t.is_empty() {
        std::ptr::null_mut()
    } else {
        cstring(&t).into_raw()
    }
}

#[no_mangle]
pub unsafe extern "C" fn hajiku_string_free(p: *mut c_char) {
    if !p.is_null() {
        drop(CString::from_raw(p));
    }
}

/// アプリへ送るキー (HAJIKU_KEY_*) を buf に取り出す。戻り値は個数 (cap を超えた分は捨てる)
#[no_mangle]
pub unsafe extern "C" fn hajiku_session_take_forward(
    s: *mut HajikuSession,
    buf: *mut u32,
    cap: u32,
) -> u32 {
    let Some(h) = s.as_mut() else { return 0 };
    let keys = h.s.take_forward();
    let n = keys.len().min(cap as usize);
    if !buf.is_null() {
        for (i, k) in keys.iter().take(n).enumerate() {
            *buf.add(i) = *k as u32;
        }
    }
    n as u32
}

/// 未確定文字列 (空なら "")。info にカーソルと強調範囲
#[no_mangle]
pub unsafe extern "C" fn hajiku_session_preedit(
    s: *mut HajikuSession,
    info: *mut HajikuPreedit,
) -> *const c_char {
    let Some(h) = s.as_mut() else {
        return c"".as_ptr();
    };
    let (text, cur, hl) = h.s.preedit();
    if let Some(info) = info.as_mut() {
        let b = |n: usize| text.chars().take(n).map(char::len_utf8).sum::<usize>() as u32;
        let w = |n: usize| text.chars().take(n).map(char::len_utf16).sum::<usize>() as u32;
        *info = HajikuPreedit {
            cursor_bytes: b(cur),
            cursor_utf16: w(cur),
            has_highlight: hl.is_some() as u32,
            hl_start_bytes: hl.map(|x| b(x.0)).unwrap_or(0),
            hl_end_bytes: hl.map(|x| b(x.1)).unwrap_or(0),
            hl_start_utf16: hl.map(|x| w(x.0)).unwrap_or(0),
            hl_end_utf16: hl.map(|x| w(x.1)).unwrap_or(0),
        };
    }
    h.preedit = cstring(&text);
    h.preedit.as_ptr()
}

#[no_mangle]
pub unsafe extern "C" fn hajiku_session_candidate_count(s: *const HajikuSession) -> u32 {
    s.as_ref()
        .map(|h| h.s.candidates().len() as u32)
        .unwrap_or(0)
}

#[no_mangle]
pub unsafe extern "C" fn hajiku_session_candidate(
    s: *mut HajikuSession,
    idx: u32,
) -> *const c_char {
    let Some(h) = s.as_mut() else {
        return std::ptr::null();
    };
    if h.cands_dirty {
        h.cands = h.s.candidates().iter().map(|c| cstring(&c.text)).collect();
        h.cands_dirty = false;
    }
    h.cands
        .get(idx as usize)
        .map(|c| c.as_ptr())
        .unwrap_or(std::ptr::null())
}

/// 選択中の候補 (-1: なし)
#[no_mangle]
pub unsafe extern "C" fn hajiku_session_selected(s: *const HajikuSession) -> i32 {
    s.as_ref()
        .and_then(|h| h.s.selected())
        .map(|i| i as i32)
        .unwrap_or(-1)
}

/// 候補が次単語予測か (未確定なし。選ぶとそのまま確定)
#[no_mangle]
pub unsafe extern "C" fn hajiku_session_is_predicting(s: *const HajikuSession) -> i32 {
    s.as_ref().map(|h| h.s.is_predicting() as i32).unwrap_or(0)
}

#[no_mangle]
pub unsafe extern "C" fn hajiku_session_page_size(s: *const HajikuSession) -> u32 {
    s.as_ref().map(|h| h.s.page_size as u32).unwrap_or(9)
}

/// 既定の辞書ディレクトリ ($HAJIKU_DICT_DIR → ユーザのディレクトリ → /usr/share/hajiku)。hajiku_string_free で解放
#[no_mangle]
pub extern "C" fn hajiku_default_dict_dir() -> *mut c_char {
    cstring(&crate::paths::dict_dir().to_string_lossy()).into_raw()
}

/// 既定の学習・ユーザ辞書のディレクトリ。hajiku_string_free で解放
#[no_mangle]
pub extern "C" fn hajiku_default_user_dir() -> *mut c_char {
    cstring(&crate::paths::user_dir().to_string_lossy()).into_raw()
}

#[no_mangle]
pub extern "C" fn hajiku_version() -> *const c_char {
    concat!(env!("CARGO_PKG_VERSION"), "\0").as_ptr() as *const c_char
}

// ---- オンスクリーンキーボードとのつながり (osk_ipc) ----

pub struct HajikuOskLink {
    link: crate::osk_ipc::OskLink,
}

#[no_mangle]
pub extern "C" fn hajiku_osk_link_new() -> *mut HajikuOskLink {
    Box::into_raw(Box::new(HajikuOskLink { link: crate::osk_ipc::OskLink::new() }))
}

#[no_mangle]
pub unsafe extern "C" fn hajiku_osk_link_free(l: *mut HajikuOskLink) {
    if !l.is_null() {
        drop(Box::from_raw(l));
    }
}

/// OSK が起動していればつなぐ。戻り値は受信を待つファイル記述子 (-1: OSK が起動していない)
#[no_mangle]
pub unsafe extern "C" fn hajiku_osk_link_connect(l: *mut HajikuOskLink) -> i32 {
    let Some(l) = l.as_mut() else { return -1 };
    guard(-1, || if l.link.connect() { l.link.fd() } else { -1 })
}

#[no_mangle]
pub unsafe extern "C" fn hajiku_osk_link_fd(l: *const HajikuOskLink) -> i32 {
    l.as_ref().map(|l| l.link.fd()).unwrap_or(-1)
}

/// 届いた操作を session に適用する (session が NULL なら捨てる)。
/// 戻り値: 適用した数 / -1: 切れた (fd の監視をやめる)。0 より大きければ呼び出し側で表示を更新する
#[no_mangle]
pub unsafe extern "C" fn hajiku_osk_link_dispatch(l: *mut HajikuOskLink, s: *mut HajikuSession) -> i32 {
    let Some(l) = l.as_mut() else { return -1 };
    let Some(msgs) = guard(None, || l.link.receive()) else { return -1 };
    let mut n = 0;
    for m in &msgs {
        if *m == crate::osk_ipc::ToIme::Hello {
            l.link.forget_last();
            n += 1;
            continue;
        }
        if let Some(h) = s.as_mut() {
            h.cands_dirty = true;
            guard((), || crate::osk_ipc::apply(&mut h.s, m));
            n += 1;
        }
    }
    n
}

/// セッションの状態を OSK に送る。active = 0 なら「入力欄なし」(s は NULL でよい)
#[no_mangle]
pub unsafe extern "C" fn hajiku_osk_link_publish(l: *mut HajikuOskLink, s: *const HajikuSession, active: i32) {
    let Some(l) = l.as_mut() else { return };
    guard((), || {
        let snap = match s.as_ref() {
            Some(h) if active != 0 => crate::osk_ipc::OskSnapshot::of(&h.s, true),
            _ => crate::osk_ipc::OskSnapshot::inactive(),
        };
        l.link.publish(&snap);
    })
}
