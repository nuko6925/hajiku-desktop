//! 入力欄ごとの状態 (未確定・候補・予測・トグル) と、物理キーボード / オンスクリーンキーボードの操作。
//! Hajiku (Android) の FlickImeService.kt の編集処理を、エディタに依存しない形で移したもの。
//!
//! フロントエンド (fcitx5 / TSF / OSK) は、キー操作を渡したあとに
//! `take_commit()` (確定した文字列)・`preedit()`・`candidates()`・`take_forward()` (アプリに送るキー) を読んで反映する。

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::composer::Composer;
use crate::converter::{Candidate, Converter, SENTENCE_END};
use crate::kana::*;
use crate::keys::{layout, Key, KeyType, Mode};
use crate::romaji;

pub type Engine = Arc<Mutex<Converter>>;

/// 物理キーボードの特殊キー (と、OSK からアプリへ送るキー)
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpecialKey {
    Backspace = 1,
    Delete = 2,
    Enter = 3,
    Escape = 4,
    Tab = 5,
    Space = 6,
    Left = 7,
    Right = 8,
    Up = 9,
    Down = 10,
    Home = 11,
    End = 12,
    PageUp = 13,
    PageDown = 14,
    F6 = 16,
    F7 = 17,
    F8 = 18,
    F9 = 19,
    F10 = 20,
    /// 変換
    Henkan = 30,
    /// 無変換
    Muhenkan = 31,
    /// ひらがな / カタカナ
    Kana = 32,
    /// 英数
    Eisu = 33,
    /// 半角 / 全角
    ZenkakuHankaku = 34,
}

impl SpecialKey {
    pub fn from_u32(v: u32) -> Option<SpecialKey> {
        use SpecialKey::*;
        Some(match v {
            1 => Backspace,
            2 => Delete,
            3 => Enter,
            4 => Escape,
            5 => Tab,
            6 => Space,
            7 => Left,
            8 => Right,
            9 => Up,
            10 => Down,
            11 => Home,
            12 => End,
            13 => PageUp,
            14 => PageDown,
            16 => F6,
            17 => F7,
            18 => F8,
            19 => F9,
            20 => F10,
            30 => Henkan,
            31 => Muhenkan,
            32 => Kana,
            33 => Eisu,
            34 => ZenkakuHankaku,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyInput {
    /// 印字できる文字 (Shift 適用済み)
    Char(char),
    Special(SpecialKey),
}

pub mod mods {
    pub const SHIFT: u32 = 1;
    pub const CTRL: u32 = 2;
    pub const ALT: u32 = 4;
    pub const SUPER: u32 = 8;
}

/// 物理キーボードの入力モード
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputMode {
    /// ローマ字 → ひらがな、変換あり
    Hiragana = 0,
    /// 素通し (半角英数)
    Direct = 1,
}

/// オンスクリーンキーボードの表示用の状態
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OskState {
    pub composing: bool,
    pub toggling: bool,
    /// → キーを「確定 / カーソル右」として光らせるか
    pub cursor_next: bool,
    pub cycle_enabled: bool,
    /// 小゛゜ が効くか (効かない時は ^_^)
    pub modifiable: bool,
    /// QWERTY のシフト: 0 = なし, 1 = 1文字, 2 = ロック
    pub shift: u8,
}

/// iOS と同じく、かな・英字は一定時間内の連打だけ循環
const TOGGLE_TIMEOUT: Duration = Duration::from_millis(750);
const SHIFT_DOUBLE_TAP: Duration = Duration::from_millis(350);
const HISTORY_MAX: usize = 64;
/// この文字の後は「文の後」の予測 (接続詞)
const SENTENCE_ENDS: &str = "。．！？!?";

pub struct Session {
    engine: Engine,
    composer: Composer,
    /// ローマ字の綴りの途中 (k, ky …)。カーソル位置に表示する
    pending: String,
    cands: Vec<Candidate>,
    selected: Option<usize>,
    /// 候補が次単語予測 (未確定なし) か
    predicting: bool,
    pred_ja: bool,
    pred_prev: Option<String>,
    pred_need_space: bool,
    /// 未確定を始めた時の文脈 (直前の語)
    ctx_word: Option<String>,
    ctx_valid: bool,
    /// 最後に確定した (よみ, 表記)
    last_commit: Option<(Option<String>, String)>,
    /// カーソル直前の文字列の推定 (自分で確定したもの)。周辺テキストが取れるフロントエンドは set_context で上書き
    history: String,
    commit_buf: String,
    forward: Vec<SpecialKey>,
    input_mode: InputMode,
    osk_mode: Mode,
    shift: u8,
    last_shift_tap: Option<Instant>,
    last_tap: Option<Instant>,
    /// パスワード欄など: 変換せずすぐ確定
    pub direct: bool,
    /// パスワード欄・プライベートモード: 学習しない
    pub no_learn: bool,
    /// かなモードの空白を全角に
    pub fullwidth_space: bool,
    /// 未確定がない時に次単語予測を出すか
    pub predict_next: bool,
    pub page_size: usize,
}

impl Session {
    pub fn new(engine: Engine) -> Session {
        Session {
            engine,
            composer: Composer::new(),
            pending: String::new(),
            cands: Vec::new(),
            selected: None,
            predicting: false,
            pred_ja: false,
            pred_prev: None,
            pred_need_space: false,
            ctx_word: None,
            ctx_valid: false,
            last_commit: None,
            history: String::new(),
            commit_buf: String::new(),
            forward: Vec::new(),
            input_mode: InputMode::Hiragana,
            osk_mode: Mode::Kana,
            shift: 0,
            last_shift_tap: None,
            last_tap: None,
            direct: false,
            no_learn: false,
            fullwidth_space: false,
            predict_next: true,
            page_size: 9,
        }
    }

    fn conv(&self) -> MutexGuard<'_, Converter> {
        self.engine.lock().unwrap_or_else(|e| e.into_inner())
    }

    // ---- 出力 ----

    /// 確定した文字列 (前回から)。取り出すと空になる
    pub fn take_commit(&mut self) -> String {
        std::mem::take(&mut self.commit_buf)
    }

    /// アプリへそのまま送るキー (OSK の BS・改行・→ など)。取り出すと空になる
    pub fn take_forward(&mut self) -> Vec<SpecialKey> {
        std::mem::take(&mut self.forward)
    }

    pub fn is_composing(&self) -> bool {
        !self.composer.is_empty() || !self.pending.is_empty()
    }

    /// 未確定表示: (文字列, カーソル (文字数), 強調する範囲 (変換中の候補))
    pub fn preedit(&self) -> (String, usize, Option<(usize, usize)>) {
        if let Some(c) = self
            .selected
            .and_then(|i| self.cands.get(i))
            .filter(|_| !self.predicting)
        {
            let rest: String = self.composer.chars().iter().skip(c.reading_len).collect();
            let n = char_len(&c.text);
            return (format!("{}{}", c.text, rest), n, Some((0, n)));
        }
        let ch = self.composer.chars();
        let cur = self.composer.cursor();
        let mut s: String = ch[..cur].iter().collect();
        // 綴りの途中は全角で見せる (Microsoft IME と同じ。半角英字だけフォントが変わって行の高さが揺れないように)
        s.push_str(&to_full_width(&self.pending));
        s.extend(ch[cur..].iter());
        (s, cur + char_len(&self.pending), None)
    }

    pub fn candidates(&self) -> &[Candidate] {
        &self.cands
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    pub fn is_predicting(&self) -> bool {
        self.predicting
    }

    pub fn input_mode(&self) -> InputMode {
        self.input_mode
    }

    pub fn osk_mode(&self) -> Mode {
        self.osk_mode
    }

    pub fn osk_keys(&self) -> &'static [Key] {
        layout(self.osk_mode)
    }

    pub fn osk_state(&self) -> OskState {
        OskState {
            composing: self.is_composing() && !self.direct,
            toggling: self.composer.is_toggling(),
            cursor_next: self.composer.is_toggling()
                || (!self.composer.is_empty()
                    && self.selected.is_none()
                    && !self.composer.cursor_at_end()),
            cycle_enabled: self.cycle_enabled(),
            modifiable: self.osk_mode == Mode::Kana
                && self.selected.is_none()
                && self
                    .composer
                    .last_char()
                    .and_then(kana_modifier_next)
                    .is_some(),
            shift: self.shift,
        }
    }

    // ---- 設定・状態 ----

    pub fn set_input_mode(&mut self, m: InputMode) {
        if m != self.input_mode {
            self.commit_all();
            self.input_mode = m;
        }
    }

    pub fn set_osk_mode(&mut self, m: Mode) {
        self.composer.end_toggle();
        if self.direct {
            self.flush_direct();
        }
        self.osk_mode = m;
        // 予測は配列ではなくカーソル直前の文脈で決まるので、切り替えても残す (iOS と同じ)
        if !self.is_composing() {
            self.update_predictions();
        }
    }

    /// カーソル直前の文字列 (周辺テキスト) を教える。フォーカスが移った時など
    pub fn set_context(&mut self, before_cursor: &str) {
        let n = char_len(before_cursor);
        self.history = skip_chars(before_cursor, n.saturating_sub(HISTORY_MAX));
        if !self.history.is_empty()
            && self
                .last_commit
                .as_ref()
                .map(|c| !self.history.ends_with(&c.1))
                .unwrap_or(false)
        {
            self.last_commit = None;
        }
    }

    /// フォーカスが外れた / 入力欄が変わった: 未確定は確定して状態を捨てる
    pub fn focus_out(&mut self) {
        self.commit_all();
        self.reset_state();
    }

    /// 未確定を捨てて初期状態に (確定済みの文字列は残す)
    pub fn reset(&mut self) {
        self.composer.clear();
        self.pending.clear();
        self.reset_state();
    }

    fn reset_state(&mut self) {
        self.cands.clear();
        self.selected = None;
        self.predicting = false;
        self.ctx_valid = false;
        self.last_commit = None;
        self.history.clear();
        self.shift = 0;
    }

    // ---- 物理キーボード ----

    /// true: 処理した (アプリには送らない) / false: アプリへそのまま送る
    pub fn process_key(&mut self, key: KeyInput, mods: u32) -> bool {
        let handled = self.process_key_inner(key, mods);
        if !handled {
            // アプリ側で文字列・カーソルが動く
            match key {
                KeyInput::Special(SpecialKey::Backspace) => {
                    self.history.pop();
                }
                _ => self.history.clear(),
            }
            self.clear_predictions();
        }
        handled
    }

    /// process_key が処理するか (状態を変えない)。Windows の OnTestKeyDown 用
    pub fn would_handle(&self, key: KeyInput, mods: u32) -> bool {
        use SpecialKey as K;
        let key = match key {
            KeyInput::Char(' ') => KeyInput::Special(K::Space),
            k => k,
        };
        if self.input_mode == InputMode::Direct {
            return matches!(key, KeyInput::Special(K::Henkan | K::Kana) if mods == 0)
                || key == KeyInput::Special(K::ZenkakuHankaku);
        }
        let composing = self.is_composing();
        if mods & (mods::CTRL | mods::ALT | mods::SUPER) != 0 {
            return composing;
        }
        if self.direct {
            return false;
        }
        match key {
            KeyInput::Char(_) => true,
            KeyInput::Special(k) => match k {
                K::Space => true,
                K::Muhenkan | K::Eisu | K::Kana | K::ZenkakuHankaku => true,
                K::Henkan | K::Down | K::Tab | K::Up | K::PageDown | K::PageUp | K::Enter | K::Escape
                | K::Backspace | K::Delete | K::Left | K::Right | K::Home | K::End | K::F6 | K::F7 | K::F8
                | K::F9 | K::F10 => composing,
            },
        }
    }

    fn process_key_inner(&mut self, key: KeyInput, mods: u32) -> bool {
        use SpecialKey as K;
        let key = match key {
            KeyInput::Char(' ') => KeyInput::Special(K::Space),
            k => k,
        };
        let shift = mods & mods::SHIFT != 0;
        if self.input_mode == InputMode::Direct {
            return match key {
                KeyInput::Special(K::Henkan | K::Kana) if mods == 0 => {
                    self.input_mode = InputMode::Hiragana;
                    true
                }
                KeyInput::Special(K::ZenkakuHankaku) => {
                    self.input_mode = InputMode::Hiragana;
                    true
                }
                _ => false,
            };
        }
        let composing = self.is_composing();
        if mods & (mods::CTRL | mods::ALT | mods::SUPER) != 0 {
            // 未確定中のショートカットは飲み込む (Microsoft IME と同じ)
            return composing;
        }
        if self.direct {
            // パスワード欄: 文字はアプリへ素通し
            if !composing {
                return false;
            }
            self.flush_direct();
            return false;
        }
        match key {
            KeyInput::Char(c) => {
                // 候補選択中の数字 = 候補番号
                if let (Some(sel), '1'..='9') = (self.selected, c) {
                    let i = sel / self.page_size * self.page_size + (c as usize - '1' as usize);
                    if i < self.cands.len() {
                        self.commit_candidate(i);
                    }
                    return true;
                }
                if self.selected.is_some() {
                    self.commit_selected();
                }
                self.type_char(c);
                self.after_input();
                true
            }
            KeyInput::Special(k) => match k {
                K::Space | K::Henkan => {
                    if composing {
                        self.convert_step(if shift { -1 } else { 1 });
                        true
                    } else if k == K::Space {
                        self.clear_predictions();
                        let sp = if self.fullwidth_space && !shift {
                            "　"
                        } else {
                            " "
                        };
                        self.commit(sp);
                        true
                    } else {
                        false
                    }
                }
                K::Down | K::Tab if composing => {
                    self.convert_step(if shift { -1 } else { 1 });
                    true
                }
                K::Up if composing => {
                    self.convert_step(-1);
                    true
                }
                K::PageDown | K::PageUp if composing => {
                    if self.cands.is_empty() {
                        self.convert_step(1);
                    }
                    let n = self.cands.len();
                    if n > 0 {
                        let sel = self.selected.unwrap_or(0);
                        let ps = self.page_size;
                        self.selected = Some(if k == K::PageDown {
                            ((sel / ps + 1) * ps).min(n - 1)
                        } else {
                            (sel / ps).saturating_sub(1) * ps
                        });
                    }
                    true
                }
                K::Enter if composing => {
                    self.enter_composing();
                    true
                }
                K::Escape if composing => {
                    if self.selected.is_some() {
                        self.selected = None;
                    } else {
                        self.composer.clear();
                        self.pending.clear();
                        self.after_input();
                    }
                    true
                }
                K::Backspace if composing => {
                    if self.selected.is_some() {
                        self.selected = None;
                    } else if !self.pending.is_empty() {
                        self.pending.pop();
                        // 綴りにならずに英字のまま出た文字 ("tr" の t) を綴りの途中に戻す。
                        // 打ち間違いの r を消したあと、母音を打てば「た」になるように
                        if self.pending.is_empty() {
                            if let Some(c) = self.composer.take_romaji_letter() {
                                self.pending.push(c);
                            }
                        }
                        self.after_input();
                    } else {
                        self.composer.backspace();
                        self.after_input();
                    }
                    true
                }
                K::Delete if composing => {
                    if self.selected.is_some() {
                        self.selected = None;
                    } else {
                        self.flush_pending();
                        self.composer.delete_forward();
                        self.after_input();
                    }
                    true
                }
                K::Left | K::Right if composing => {
                    self.flush_pending_keep();
                    self.selected = None;
                    self.composer.move_cursor(if k == K::Left { -1 } else { 1 });
                    true
                }
                K::Home | K::End if composing => {
                    self.flush_pending_keep();
                    self.selected = None;
                    self.composer
                        .set_cursor(if k == K::Home { 0 } else { self.composer.len() });
                    true
                }
                K::F6 | K::F7 | K::F8 | K::F9 | K::F10 if composing => {
                    self.transform(k);
                    true
                }
                K::Muhenkan | K::Eisu => {
                    self.set_input_mode(InputMode::Direct);
                    true
                }
                K::Kana => true,
                K::ZenkakuHankaku => {
                    self.set_input_mode(InputMode::Direct);
                    true
                }
                _ => false,
            },
        }
    }

    /// 未確定ありの改行: 選んでいる候補を確定、無ければ読みのまま確定
    fn enter_composing(&mut self) {
        if let Some(sel) = self.selected.filter(|_| !self.predicting) {
            self.commit_candidate(sel);
        } else {
            self.flush_pending();
            let t = self.composer.text();
            self.learn_next_word(&t);
            self.flush_direct();
            self.last_commit = Some((Some(t.clone()), t));
            self.update_predictions();
        }
    }

    /// ローマ字・記号・英数字を未確定に入れる
    fn type_char(&mut self, c: char) {
        if c.is_ascii_uppercase() || c.is_ascii_digit() {
            self.flush_pending();
            self.composer.insert_raw(&c.to_string(), &c.to_string());
        } else if c.is_ascii() && romaji::accepts(&self.pending, c) {
            let emits = romaji::feed(&mut self.pending, c);
            for (k, raw) in emits {
                self.composer.insert_raw(&k, &raw);
            }
        } else {
            self.flush_pending();
            let s = if c.is_ascii() {
                to_full_width(&c.to_string())
            } else {
                c.to_string()
            };
            self.composer.insert_raw(&s, &c.to_string());
        }
    }

    /// 綴りの途中を確定して候補を出し直す
    fn flush_pending(&mut self) {
        if self.pending.is_empty() {
            return;
        }
        self.flush_pending_keep();
        self.after_input();
    }

    /// 綴りの途中を確定 (候補はそのまま)
    fn flush_pending_keep(&mut self) {
        for (k, raw) in romaji::flush(&mut self.pending) {
            self.composer.insert_raw(&k, &raw);
        }
    }

    /// 変換 (スペース): 次 / 前の候補へ
    fn convert_step(&mut self, delta: i32) {
        self.flush_pending();
        if self.cands.is_empty() && !self.composer.is_empty() {
            self.after_input();
        }
        let n = self.cands.len();
        if n == 0 || self.predicting {
            return;
        }
        self.selected = Some(match self.selected {
            None if delta > 0 => 0,
            None => n - 1,
            Some(s) => (s as i64 + delta as i64).rem_euclid(n as i64) as usize,
        });
    }

    /// F6〜F10: ひらがな / カタカナ / 半角カタカナ / 全角英数 / 半角英数
    fn transform(&mut self, k: SpecialKey) {
        self.flush_pending_keep();
        let t = self.composer.text();
        let raw = self.composer.raw_text();
        let s = match k {
            SpecialKey::F6 => to_hiragana(&t),
            SpecialKey::F7 => to_katakana(&t),
            SpecialKey::F8 => to_half_katakana(&t),
            SpecialKey::F9 => to_full_width(&raw),
            _ => to_half_width(&raw),
        };
        // 同じキーをもう一度: 小文字 → 大文字 → 先頭だけ大文字 (Microsoft IME と同じ)
        let s = match (k, self.selected.and_then(|i| self.cands.get(i))) {
            (SpecialKey::F9 | SpecialKey::F10, Some(cur))
                if cur.text.to_lowercase() == s.to_lowercase() =>
            {
                if cur.text == s.to_lowercase() {
                    s.to_uppercase()
                } else if cur.text == s.to_uppercase() {
                    let mut c = s.chars();
                    c.next()
                        .map(|f| {
                            f.to_uppercase()
                                .chain(c.flat_map(|x| x.to_lowercase()))
                                .collect()
                        })
                        .unwrap_or_default()
                } else {
                    s.to_lowercase()
                }
            }
            (SpecialKey::F9 | SpecialKey::F10, _) => s.to_lowercase(),
            _ => s,
        };
        self.predicting = false;
        self.cands.retain(|c| c.text != s);
        self.cands.insert(
            0,
            Candidate {
                text: s,
                reading_len: self.composer.len(),
                learnable: false,
                reading: None,
            },
        );
        self.selected = Some(0);
    }

    // ---- オンスクリーンキーボード ----

    /// キーのタップ (idx は osk_keys() の添字)
    pub fn osk_tap(&mut self, idx: usize) {
        let Some(key) = self.osk_keys().get(idx) else {
            return;
        };
        if key.ty == KeyType::Char {
            self.on_char_tap(key);
        } else {
            self.on_function(key);
        }
    }

    /// キーのフリック (dir: keys::dir)。その方向に文字が無ければタップ扱い
    pub fn osk_flick(&mut self, idx: usize, dir: usize) {
        let Some(key) = self.osk_keys().get(idx) else {
            return;
        };
        match key.flick.get(dir).and_then(|s| s.as_deref()) {
            Some(s) if key.ty == KeyType::Char && dir != 0 => self.on_char_flick(key, s),
            _ => self.osk_tap(idx),
        }
    }

    /// 長押し。true: 処理した
    pub fn osk_long_press(&mut self, idx: usize) -> bool {
        let Some(key) = self.osk_keys().get(idx) else {
            return false;
        };
        // 空白の長押し: 候補選択中なら読みに戻す
        if key.ty == KeyType::Space && self.selected.is_some() && !self.predicting {
            self.selected = None;
            return true;
        }
        false
    }

    /// 候補をクリック / タップで選んで確定
    pub fn select_candidate(&mut self, i: usize) {
        if i < self.cands.len() {
            self.commit_candidate(i);
        }
    }

    /// 絵文字パネル等から文字列をそのまま入れる
    pub fn insert_text(&mut self, s: &str) {
        self.commit_all();
        self.commit(s);
        self.update_predictions();
    }

    /// 空白長押しのトラックパッド: 未確定があればその中、なければアプリのカーソルを動かす
    pub fn cursor_move(&mut self, dx: i32, dy: i32) {
        if self.is_composing() && !self.direct {
            self.flush_pending_keep();
            if self.selected.is_some() && !self.predicting {
                self.selected = None;
            }
            self.composer.move_cursor(dx);
            return;
        }
        let (h, v) = (dx.unsigned_abs().min(64), dy.unsigned_abs().min(64));
        for _ in 0..h {
            self.send_forward(if dx < 0 { SpecialKey::Left } else { SpecialKey::Right });
        }
        for _ in 0..v {
            self.send_forward(if dy < 0 { SpecialKey::Up } else { SpecialKey::Down });
        }
    }

    /// トグル入力の時間切れ (表示の更新用。OSK がタイマーで呼ぶ)。true: 状態が変わった
    pub fn tick(&mut self) -> bool {
        if self.composer.is_toggling() && self.osk_mode != Mode::Num {
            if let Some(t) = self.last_tap {
                if t.elapsed() >= TOGGLE_TIMEOUT {
                    self.composer.end_toggle();
                    return true;
                }
            }
        }
        false
    }

    fn on_char_tap(&mut self, key: &'static Key) {
        if self.osk_mode.is_qwerty() {
            // QWERTY: iOS の「日本語ローマ字」と同じく常にローマ字かな入力 (物理キーボードの直接入力とは別)。
            // シフトは1文字だけ (ロック中は継続)。パスワード欄はそのまま確定
            let s = if self.shift > 0 { key.cycle[0].to_uppercase() } else { key.cycle[0].clone() };
            if self.shift == 1 {
                self.shift = 0;
            }
            if self.direct {
                self.commit_all();
                self.commit(&s);
            } else {
                for c in s.chars() {
                    if self.selected.is_some() && !self.predicting {
                        self.commit_selected();
                    }
                    self.type_char(c);
                }
                self.after_input();
            }
            return;
        }
        // かな・英字は一定時間内の連打だけ循環 (iOS: 1.5秒)。過ぎたら同じキーで次の文字
        if self.osk_mode != Mode::Num && key.toggle {
            if let (Some(tk), Some(t)) = (self.composer.toggle_key(), self.last_tap) {
                if std::ptr::eq(tk, key) && t.elapsed() >= TOGGLE_TIMEOUT {
                    self.composer.end_toggle();
                }
            }
        }
        self.last_tap = Some(Instant::now());
        if self.selected.is_some() {
            self.commit_selected();
        }
        self.flush_pending_keep();
        if self.direct
            && !self
                .composer
                .toggle_key()
                .map(|k| std::ptr::eq(k, key))
                .unwrap_or(false)
        {
            self.flush_direct();
        }
        self.composer.tap(key);
        self.after_input();
    }

    fn on_char_flick(&mut self, key: &'static Key, s: &str) {
        if self.selected.is_some() {
            self.commit_selected();
        }
        self.flush_pending_keep();
        if self.direct {
            self.flush_direct();
        }
        // 直接入力でも最後の1文字は未確定に残す (↺/↻ で変えられるように)。次の入力で確定
        self.composer.flick(key, s);
        self.after_input();
    }

    fn on_function(&mut self, key: &'static Key) {
        match key.ty {
            KeyType::CursorNext => {
                if self.composer.is_toggling() {
                    self.composer.end_toggle();
                    if self.direct {
                        self.flush_direct();
                    }
                } else if !self.is_composing() {
                    self.send_forward(SpecialKey::Right);
                } else if self.selected.is_none() && !self.composer.cursor_at_end() {
                    self.composer.move_cursor(1);
                }
            }
            KeyType::ToggleBack | KeyType::ToggleFwd => {
                if self.cycle_enabled() {
                    self.composer
                        .step_by_arrow(if key.ty == KeyType::ToggleBack { -1 } else { 1 });
                    self.after_input();
                }
            }
            KeyType::Mode => {
                if let Some(m) = key.target_mode {
                    self.set_osk_mode(m);
                }
            }
            KeyType::Layout => {
                self.composer.end_toggle();
                let m = if self.osk_mode.is_qwerty() {
                    Mode::Kana
                } else {
                    Mode::Qwerty
                };
                self.shift = 0;
                self.set_osk_mode(m);
            }
            KeyType::Delete => {
                if self.selected.is_some() && !self.predicting {
                    self.selected = None;
                } else if self.is_composing() {
                    if !self.pending.is_empty() {
                        self.pending.pop();
                    } else {
                        self.composer.backspace();
                    }
                    self.after_input();
                } else {
                    self.send_forward(SpecialKey::Backspace);
                }
            }
            KeyType::Space => {
                if self.is_composing() && !self.direct {
                    self.convert_step(1);
                } else {
                    self.flush_direct();
                    self.clear_predictions();
                    let sp = if self.osk_mode == Mode::Kana && self.fullwidth_space && !self.direct
                    {
                        "　"
                    } else {
                        " "
                    };
                    self.commit(sp);
                }
            }
            KeyType::Enter => {
                if self.is_composing() {
                    self.enter_composing();
                } else {
                    self.send_forward(SpecialKey::Enter);
                }
            }
            KeyType::Modifier => {
                let n = self.composer.last_char().and_then(kana_modifier_next);
                match n {
                    Some(n) if self.selected.is_none() => self.composer.replace_last_char(n),
                    _ => {
                        if self.selected.is_some() {
                            self.commit_selected();
                        }
                        if self.direct {
                            self.flush_direct();
                        }
                        self.composer.insert("^_^");
                    }
                }
                self.after_input();
            }
            KeyType::Case => {
                if let Some(c) = self.composer.last_char() {
                    if c.is_alphabetic() && self.selected.is_none() {
                        let n = if c.is_uppercase() {
                            c.to_lowercase().next().unwrap_or(c)
                        } else {
                            c.to_uppercase().next().unwrap_or(c)
                        };
                        self.composer.replace_last_char(n);
                        self.after_input();
                    }
                }
            }
            KeyType::Shift => {
                let now = Instant::now();
                let quick = self
                    .last_shift_tap
                    .map(|t| now - t < SHIFT_DOUBLE_TAP)
                    .unwrap_or(false);
                self.shift = match (self.shift, quick) {
                    (0, true) | (1, true) => 2, // ダブルタップでロック
                    (0, false) => 1,
                    _ => 0,
                };
                self.last_shift_tap = Some(now);
            }
            KeyType::Emoji | KeyType::Char => {}
        }
    }

    fn send_forward(&mut self, k: SpecialKey) {
        self.forward.push(k);
        match k {
            SpecialKey::Backspace => {
                self.history.pop();
            }
            _ => self.history.clear(),
        }
        self.clear_predictions();
    }

    /// 数字モードは最後の1文字に常に効く。かな/英字はトグル中のみ
    fn cycle_enabled(&self) -> bool {
        self.selected.is_none()
            && if self.osk_mode == Mode::Num {
                self.composer.can_cycle()
            } else {
                self.composer.can_arrow_cycle()
            }
    }

    // ---- 編集処理 ----

    fn commit(&mut self, s: &str) {
        self.commit_buf.push_str(s);
        self.history.push_str(s);
        let n = char_len(&self.history);
        if n > HISTORY_MAX {
            self.history = skip_chars(&self.history, n - HISTORY_MAX);
        }
    }

    /// 未確定を全部確定 (選択中の候補があればそれ、なければ読みのまま)
    pub fn commit_all(&mut self) {
        self.flush_pending_keep();
        if let Some(sel) = self.selected.filter(|_| !self.predicting) {
            self.commit_candidate(sel);
        }
        self.flush_direct();
        self.clear_predictions();
    }

    fn kana_ctx(&self) -> bool {
        !matches!(self.osk_mode, Mode::Alpha)
    }

    fn after_input(&mut self) {
        self.selected = None;
        self.predicting = false;
        if self.composer.is_empty() {
            self.ctx_valid = false;
        } else if !self.ctx_valid {
            // 未確定の 1 文字目: カーソル直前がそのまま文脈
            self.ctx_word = if self.direct {
                None
            } else if self.kana_ctx() {
                self.japanese_context()
            } else {
                self.english_word_before_cursor()
                    .filter(|w| w.1)
                    .map(|w| w.0)
            };
            self.ctx_valid = true;
        }
        self.cands = if self.direct || self.composer.is_empty() {
            Vec::new()
        } else {
            let t = self.composer.text();
            let ctx = self.ctx_word.clone();
            self.conv().candidates(&t, ctx.as_deref())
        };
        if !self.is_composing() {
            self.update_predictions();
        }
    }

    /// 未確定文字列をそのまま確定
    fn flush_direct(&mut self) {
        self.flush_pending_keep();
        if self.composer.is_empty() {
            return;
        }
        let t = self.composer.text();
        self.commit(&t);
        self.composer.clear();
        self.cands.clear();
        self.selected = None;
        self.ctx_valid = false;
    }

    fn commit_selected(&mut self) {
        if let Some(s) = self.selected {
            self.commit_candidate(s);
        }
    }

    fn commit_candidate(&mut self, i: usize) {
        let Some(c) = self.cands.get(i).cloned() else {
            return;
        };
        if self.predicting {
            // 英語は iOS と同じく後ろに空白を付ける。どちらも続けて次の予測が出る
            let t = if self.pred_ja {
                c.text.clone()
            } else {
                format!("{}{} ", if self.pred_need_space { " " } else { "" }, c.text)
            };
            self.commit(&t);
            if let Some(p) = self.pred_prev.clone() {
                if !self.no_learn {
                    self.conv().learn_next(&p, &c.text);
                }
            }
            self.last_commit = Some((c.reading.clone(), c.text.clone()));
            self.predicting = false;
            self.cands.clear();
            self.selected = None;
            self.update_predictions();
            return;
        }
        let typed: String = self.composer.chars().iter().take(c.reading_len).collect();
        if c.reading_len == self.composer.len() {
            self.learn_next_word(&c.text);
        }
        self.commit(&c.text);
        let reading = c.reading.clone().unwrap_or_else(|| typed.clone());
        self.last_commit = Some((Some(reading.clone()), c.text.clone()));
        // 予測候補は本来の読みで学習 (きょう で選んだ 共有 → きょうゆう)
        if !self.no_learn && c.learnable && c.text != typed {
            self.conv().learn(&reading, &c.text);
        }
        self.composer.consume(c.reading_len);
        self.after_input();
    }

    // ---- 次単語予測 (英語・日本語) ----

    /// カーソル直前の英単語と、その後ろに空白が 1 つあるか。("how " → how, true / "how" → how, false)
    fn english_word_before_cursor(&self) -> Option<(String, bool)> {
        let h: Vec<char> = self.history.chars().collect();
        let mut end = h.len();
        let space = end > 0 && h[end - 1] == ' ';
        if space {
            end -= 1;
        }
        let mut start = end;
        while start > 0 && (h[start - 1].is_ascii_alphabetic() || h[start - 1] == '\'') {
            start -= 1;
        }
        let w: String = h[start..end].iter().collect();
        if w.is_empty() || !is_english_word(&w) {
            return None;
        }
        if start > 0 && (h[start - 1].is_ascii_alphanumeric()) {
            return None;
        }
        Some((w, space))
    }

    /// 日本語の文脈: 文末 (。！？) の直後なら印、最後に確定した語の直後ならその語
    fn japanese_context(&self) -> Option<String> {
        let last = self.history.chars().last()?;
        if SENTENCE_ENDS.contains(last) {
            return Some(SENTENCE_END.to_owned());
        }
        self.last_commit
            .as_ref()
            .map(|c| c.1.clone())
            .filter(|s| !s.is_empty() && self.history.ends_with(s.as_str()))
    }

    fn update_predictions(&mut self) {
        let ok = !self.direct && self.predict_next && !self.is_composing();
        let mut prev: Option<String> = None;
        let mut list: Vec<Candidate> = Vec::new();
        let mut need_space = false;
        let mut ja = false;
        if ok {
            // 英単語の直後なら英語 (ABC では最優先)、確定した日本語の語・文末の直後なら日本語
            let ew = self.english_word_before_cursor();
            let jc = if ew.is_some() && self.osk_mode == Mode::Alpha {
                None
            } else {
                self.japanese_context()
            };
            if let Some(jc) = jc {
                ja = true;
                list = if jc == SENTENCE_END {
                    self.conv().after_sentence(10)
                } else {
                    let r = self.last_commit.as_ref().and_then(|c| c.0.clone());
                    self.conv().next_japanese(r.as_deref(), &jc, 8)
                };
                prev = Some(jc);
            }
            if list.is_empty() {
                if let Some((w, sp)) = ew {
                    ja = false;
                    need_space = !sp;
                    list = self
                        .conv()
                        .next_words(&w, 8)
                        .into_iter()
                        .map(|t| Candidate {
                            text: t,
                            reading_len: 0,
                            learnable: false,
                            reading: None,
                        })
                        .collect();
                    prev = Some(w);
                }
            }
        }
        if prev.is_none() || list.is_empty() {
            self.clear_predictions();
            return;
        }
        self.predicting = true;
        self.pred_ja = ja;
        self.pred_prev = prev;
        self.pred_need_space = need_space;
        self.cands = list;
        self.selected = None;
    }

    fn clear_predictions(&mut self) {
        if !self.predicting {
            return;
        }
        self.predicting = false;
        self.cands.clear();
        self.selected = None;
    }

    /// 語を確定する時: 直前の語 (文脈) → この語 を学習
    fn learn_next_word(&self, word: &str) {
        let Some(prev) = &self.ctx_word else { return };
        if self.no_learn {
            return;
        }
        let ok = if self.kana_ctx() {
            !word.trim().is_empty() && char_len(word) <= 24 && !word.contains('\n')
        } else {
            is_english_word(word)
        };
        if ok {
            self.conv().learn_next(prev, word);
        }
    }
}

/// [A-Za-z]+('[A-Za-z]+)?
fn is_english_word(w: &str) -> bool {
    let mut parts = w.split('\'');
    let a = parts.next().unwrap_or("");
    let b = parts.next();
    if parts.next().is_some() || a.is_empty() || !a.chars().all(|c| c.is_ascii_alphabetic()) {
        return false;
    }
    match b {
        None => true,
        Some(b) => !b.is_empty() && b.chars().all(|c| c.is_ascii_alphabetic()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> Session {
        Session::new(Arc::new(Mutex::new(Converter::empty())))
    }

    fn typ(s: &mut Session, t: &str) {
        for c in t.chars() {
            s.process_key(KeyInput::Char(c), 0);
        }
    }

    #[test]
    fn backspace_returns_stray_letter_to_romaji() {
        let bs = |s: &mut Session| s.process_key(KeyInput::Special(SpecialKey::Backspace), 0);
        // tr (打ち間違い) → r を消す → a で「た」
        let mut s = session();
        typ(&mut s, "kotr");
        assert_eq!(s.preedit().0, "こtｒ");
        bs(&mut s);
        assert_eq!(s.preedit().0, "こｔ");
        typ(&mut s, "a");
        assert_eq!(s.preedit().0, "こた");
        // 続けて消すと、その前の英字も綴りに戻る
        let mut s = session();
        typ(&mut s, "ktr");
        bs(&mut s);
        bs(&mut s);
        assert_eq!(s.preedit().0, "ｋ");
        typ(&mut s, "a");
        assert_eq!(s.preedit().0, "か");
        // 大文字・ひらがなは戻さない
        let mut s = session();
        typ(&mut s, "Tk");
        bs(&mut s);
        assert_eq!(s.preedit().0, "T");
        typ(&mut s, "a");
        assert_eq!(s.preedit().0, "Tあ");
    }

    #[test]
    fn romaji_preedit_and_commit() {
        let mut s = session();
        typ(&mut s, "kanak");
        assert_eq!(s.preedit().0, "かなｋ");
        assert_eq!(s.preedit().1, 3);
        s.process_key(KeyInput::Special(SpecialKey::Backspace), 0);
        assert_eq!(s.preedit().0, "かな");
        assert!(s.process_key(KeyInput::Special(SpecialKey::Space), 0));
        assert_eq!(s.selected(), Some(0));
        assert!(s.process_key(KeyInput::Special(SpecialKey::Enter), 0));
        assert_eq!(s.take_commit(), "かな");
        assert!(!s.is_composing());
        assert!(!s.process_key(KeyInput::Special(SpecialKey::Enter), 0));
    }

    #[test]
    fn f_keys() {
        let mut s = session();
        typ(&mut s, "tesuto");
        s.process_key(KeyInput::Special(SpecialKey::F7), 0);
        assert_eq!(s.preedit().0, "テスト");
        s.process_key(KeyInput::Special(SpecialKey::F10), 0);
        assert_eq!(s.preedit().0, "tesuto");
        s.process_key(KeyInput::Special(SpecialKey::F10), 0);
        assert_eq!(s.preedit().0, "TESUTO");
        s.process_key(KeyInput::Special(SpecialKey::F10), 0);
        assert_eq!(s.preedit().0, "Tesuto");
        s.process_key(KeyInput::Special(SpecialKey::Enter), 0);
        assert_eq!(s.take_commit(), "Tesuto");
    }

    #[test]
    fn flick_toggle() {
        let mut s = session();
        // あ キー (かな配列の 8 番目)
        s.osk_tap(8);
        s.osk_tap(8);
        assert_eq!(s.preedit().0, "い");
        s.osk_flick(9, crate::keys::dir::U); // か行の上 = く
        assert_eq!(s.preedit().0, "いく");
        // 小゛゜
        let m = s
            .osk_keys()
            .iter()
            .position(|k| k.ty == KeyType::Modifier)
            .unwrap();
        s.osk_tap(m);
        assert_eq!(s.preedit().0, "いぐ");
        // 未確定なしの削除はアプリへ
        let del = s
            .osk_keys()
            .iter()
            .position(|k| k.ty == KeyType::Delete)
            .unwrap();
        let enter = s
            .osk_keys()
            .iter()
            .position(|k| k.ty == KeyType::Enter)
            .unwrap();
        s.osk_tap(enter);
        assert_eq!(s.take_commit(), "いぐ");
        s.osk_tap(del);
        assert_eq!(s.take_forward(), vec![SpecialKey::Backspace]);
    }

    #[test]
    fn osk_in_direct_mode() {
        let mut s = session();
        s.set_input_mode(InputMode::Direct);
        s.osk_tap(8);
        let enter = s.osk_keys().iter().position(|k| k.ty == KeyType::Enter).unwrap();
        s.osk_tap(enter);
        assert_eq!(s.take_commit(), "あ");
    }

    #[test]
    fn osk_qwerty_romaji() {
        let mut s = session();
        s.set_input_mode(InputMode::Direct);
        s.set_osk_mode(Mode::Qwerty);
        let k = |s: &Session, c: &str| s.osk_keys().iter().position(|k| k.label == c).unwrap();
        for c in ["k", "a", "n", "a"] {
            let i = k(&s, c);
            s.osk_tap(i);
        }
        assert_eq!(s.preedit().0, "かな");
    }

    /// would_handle と process_key の結果が一致する (いろいろな状態で)
    #[test]
    fn would_handle_matches() {
        use SpecialKey as K;
        let keys: Vec<KeyInput> = "ak1A ,-"
            .chars()
            .map(KeyInput::Char)
            .chain(
                [
                    K::Backspace, K::Delete, K::Enter, K::Escape, K::Tab, K::Space, K::Left, K::Right, K::Up, K::Down,
                    K::Home, K::End, K::PageUp, K::PageDown, K::F6, K::F7, K::F8, K::F9, K::F10, K::Henkan,
                    K::Muhenkan, K::Kana, K::Eisu, K::ZenkakuHankaku,
                ]
                .map(KeyInput::Special),
            )
            .collect();
        let setups: Vec<(&str, fn(&mut Session))> = vec![
            ("empty", |_| {}),
            ("composing", |s| typ(s, "kana")),
            ("pending", |s| typ(s, "k")),
            ("converting", |s| {
                typ(s, "kana");
                s.process_key(KeyInput::Special(SpecialKey::Space), 0);
            }),
            ("direct", |s| s.set_input_mode(InputMode::Direct)),
            ("password", |s| s.direct = true),
        ];
        for (name, setup) in &setups {
            for k in &keys {
                for m in [0, mods::SHIFT, mods::CTRL] {
                    let mut s = session();
                    setup(&mut s);
                    let w = s.would_handle(*k, m);
                    let h = s.process_key(*k, m);
                    assert_eq!(w, h, "{name} {k:?} mods={m}");
                }
            }
        }
    }

    #[test]
    fn ctrl_passthrough() {
        let mut s = session();
        assert!(!s.process_key(KeyInput::Char('c'), mods::CTRL));
        typ(&mut s, "a");
        assert!(s.process_key(KeyInput::Char('c'), mods::CTRL));
        s.process_key(KeyInput::Special(SpecialKey::ZenkakuHankaku), 0);
        assert_eq!(s.take_commit(), "あ");
        assert_eq!(s.input_mode(), InputMode::Direct);
        assert!(!s.process_key(KeyInput::Char('a'), 0));
    }

    #[test]
    fn english_word() {
        assert!(is_english_word("don't"));
        assert!(!is_english_word("a'b'c"));
        let mut s = session();
        s.history = "say hello ".into();
        assert_eq!(s.english_word_before_cursor(), Some(("hello".into(), true)));
    }
}
