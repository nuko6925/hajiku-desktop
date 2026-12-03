//! キーボードの見た目と操作。ウィンドウシステムに依存しない (座標は論理ピクセル、描画は tiny-skia)。
//! 見た目と操作は Android 版の KeyboardView.kt / CandidateBarView.kt / EmojiPanelView.kt に合わせる

use std::time::{Duration, Instant};

use hajiku::keys::{dir, layout, Key, KeyType, Mode};
use hajiku::osk_ipc::{OskSnapshot, ToIme};
use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Mask, Paint, Path, PathBuilder, Pixmap, Rect, Stroke, Transform,
};

use crate::text::Text;

// ---- 寸法 (論理ピクセル) ----

/// 12 キーの時の幅
pub const KANA_W: f32 = 400.0;
/// QWERTY の時の幅
pub const QWERTY_W: f32 = 760.0;
const MARGIN: f32 = 7.0;
const GAP: f32 = 6.0;
const TOP_PAD: f32 = 6.0;
const BOTTOM_BAR: f32 = 46.0;
const RADIUS: f32 = 8.5;
const CAND_H: f32 = 44.0;
const PANEL_R: f32 = 14.0;
/// パネルの上の透明な余白 (上の段のフリックの吹き出しがはみ出す分)。入力は受けない
pub const TOP_EXTRA: f32 = 28.0;
const EMOJI_CELL: f32 = 44.0;

const GUIDE_DELAY: Duration = Duration::from_millis(600);
const LONG_PRESS: Duration = Duration::from_millis(500);
const REPEAT_START: Duration = Duration::from_millis(400);
const REPEAT_EVERY: Duration = Duration::from_millis(60);
/// トグルの時間切れ (IME 側 750ms) の少し後に確認を送る
const TICK_AFTER: Duration = Duration::from_millis(780);

fn key_h() -> f32 {
    let kw = (KANA_W - 2.0 * MARGIN - 4.0 * GAP) / 5.0;
    (kw * 0.645).clamp(40.0, 54.0)
}

/// パネル (余白を除く) の高さ
pub fn panel_height() -> f32 {
    CAND_H + TOP_PAD + 4.0 * key_h() + 3.0 * GAP + BOTTOM_BAR
}

pub fn surface_size(mode: Mode) -> (f32, f32) {
    (if mode.is_qwerty() { QWERTY_W } else { KANA_W }, TOP_EXTRA + panel_height())
}

// ---- 配色 (Android 版の KbTheme と同じ) ----

#[derive(Clone, Copy)]
pub struct Theme {
    pub bg: u32,
    pub popup: u32,
    pub key: u32,
    pub pressed: u32,
    pub shadow: u32,
    pub text: u32,
    pub disabled: u32,
    pub accent: u32,
    pub on_accent: u32,
    pub cand_selected: u32,
    pub separator: u32,
}

impl Theme {
    pub fn new(dark: bool) -> Theme {
        let popup = if dark { 0xFF5C5C5F } else { 0xFFFFFFFF };
        Theme {
            bg: if dark { 0xFF2B2B2D } else { 0xFFE0E1E6 },
            popup,
            key: popup,
            pressed: if dark { 0xFF3A3A3C } else { 0xFFB4B8C1 },
            shadow: if dark { 0x66000000 } else { 0x55898A8D },
            text: if dark { 0xFFFFFFFF } else { 0xFF000000 },
            disabled: if dark { 0xFF8E8E93 } else { 0xFFA5A5A5 },
            accent: 0xFF3C86F4,
            on_accent: 0xFFFFFFFF,
            cand_selected: popup,
            separator: if dark { 0xFF4A4A4D } else { 0xFFB3B6BD },
        }
    }
}

fn color(c: u32) -> Color {
    Color::from_rgba8((c >> 16) as u8, (c >> 8) as u8, c as u8, (c >> 24) as u8)
}

fn paint(c: u32) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(color(c));
    p.anti_alias = true;
    p
}

fn rrect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    let k = 0.552_284_8 * r;
    let mut pb = PathBuilder::new();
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

#[derive(Clone, Copy, Debug, Default)]
struct R {
    l: f32,
    t: f32,
    r: f32,
    b: f32,
}

impl R {
    fn new(l: f32, t: f32, w: f32, h: f32) -> R {
        R { l, t, r: l + w, b: t + h }
    }
    fn w(&self) -> f32 {
        self.r - self.l
    }
    fn h(&self) -> f32 {
        self.b - self.t
    }
    fn cx(&self) -> f32 {
        (self.l + self.r) / 2.0
    }
    fn cy(&self) -> f32 {
        (self.t + self.b) / 2.0
    }
    fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.l && x < self.r && y >= self.t && y < self.b
    }
    fn offset(&self, dx: f32, dy: f32) -> R {
        R { l: self.l + dx, t: self.t + dy, r: self.r + dx, b: self.b + dy }
    }
    fn dist(&self, x: f32, y: f32) -> f32 {
        let dx = x - x.clamp(self.l, self.r);
        let dy = y - y.clamp(self.t, self.b);
        (dx * dx + dy * dy).sqrt()
    }
}

// ---- 操作 ----

#[derive(Clone, Copy, Debug, PartialEq)]
enum Target {
    Key(usize),
    CandBar,
    /// 候補バー右端の ∨ / ∧
    CandToggle,
    CandPanel,
    Hide,
    EmojiTab(usize),
    EmojiGrid,
    EmojiClose,
    EmojiDelete,
}

struct Touch {
    id: i64,
    target: Target,
    x0: f32,
    y0: f32,
    x: f32,
    y: f32,
    /// フリック方向 (-1: その方向に文字がない)
    dir: i32,
    guide: bool,
    flicked: bool,
    long_pressed: bool,
    trackpad: bool,
    acc_x: f32,
    acc_y: f32,
    moved: bool,
    scroll0: f32,
}

/// 外 (ウィンドウ・IPC) への指示
#[derive(Debug, PartialEq)]
pub enum Action {
    Send(ToIme),
    /// 12 キー ⇔ QWERTY で大きさが変わった
    Resize,
    Quit,
}

const EMOJI_CATS: [(&str, &str); 8] = [
    ("smileys", "😀"),
    ("animals", "🐱"),
    ("food", "🍔"),
    ("activity", "⚽"),
    ("travel", "🚗"),
    ("objects", "💡"),
    ("symbols", "❤️"),
    ("flags", "🏳️"),
];

struct Emoji {
    /// タブごとの絵文字 (先頭は最近使ったもの)
    tabs: Vec<Vec<String>>,
    tab: usize,
    scroll: f32,
}

pub struct Ui {
    pub theme: Theme,
    snap: OskSnapshot,
    /// IME とつながっているか
    connected: bool,
    mode: Mode,
    rects: Vec<(usize, R)>,
    touch: Option<Touch>,
    guide_at: Option<Instant>,
    long_at: Option<Instant>,
    repeat_at: Option<Instant>,
    tick_at: Option<Instant>,
    cand_scroll: f32,
    cand_expanded: bool,
    panel_scroll: f32,
    emoji: Option<Emoji>,
    recents: Vec<String>,
    actions: Vec<Action>,
    pub dirty: bool,
    scroll_to_selected: bool,
    /// 描画の時に決まる候補の並び: 候補バー (内容の x, 幅) と展開表示 (内容の座標)
    cand_items: Vec<(f32, f32)>,
    cand_content_w: f32,
    panel_items: Vec<R>,
    panel_content_h: f32,
}

impl Ui {
    pub fn new(theme: Theme) -> Ui {
        let mut ui = Ui {
            theme,
            snap: OskSnapshot::inactive(),
            connected: false,
            mode: Mode::Kana,
            rects: Vec::new(),
            touch: None,
            guide_at: None,
            long_at: None,
            repeat_at: None,
            tick_at: None,
            cand_scroll: 0.0,
            cand_expanded: false,
            panel_scroll: 0.0,
            emoji: None,
            recents: load_recents(),
            actions: Vec::new(),
            dirty: true,
            scroll_to_selected: false,
            cand_items: Vec::new(),
            cand_content_w: 0.0,
            panel_items: Vec::new(),
            panel_content_h: 0.0,
        };
        ui.layout();
        ui
    }

    pub fn size(&self) -> (f32, f32) {
        surface_size(self.mode)
    }

    /// 入力を受ける範囲 (パネル)。Windows は透明な部分がそのまま素通しになるので使わない
    #[cfg_attr(windows, allow(dead_code))]
    pub fn input_rect(&self) -> (f32, f32, f32, f32) {
        let (w, h) = self.size();
        (0.0, TOP_EXTRA, w, h - TOP_EXTRA)
    }

    pub fn take_actions(&mut self) -> Vec<Action> {
        std::mem::take(&mut self.actions)
    }

    pub fn set_connected(&mut self, c: bool) {
        if self.connected != c {
            self.connected = c;
            if !c {
                self.set_snapshot(OskSnapshot::inactive());
            }
            self.dirty = true;
        }
    }

    pub fn set_snapshot(&mut self, s: OskSnapshot) {
        if s.active {
            if let Some(m) = Mode::from_i32(s.mode) {
                self.set_mode(m);
            }
        }
        if s.candidates != self.snap.candidates {
            self.cand_scroll = 0.0;
            self.panel_scroll = 0.0;
            if s.candidates.is_empty() {
                self.cand_expanded = false;
            }
        }
        if s.selected >= 0 && s.selected != self.snap.selected {
            self.scroll_to_selected = true;
        }
        self.snap = s;
        self.dirty = true;
    }

    fn set_mode(&mut self, m: Mode) {
        if m == self.mode {
            return;
        }
        let resize = m.is_qwerty() != self.mode.is_qwerty();
        self.mode = m;
        self.layout();
        if resize {
            self.actions.push(Action::Resize);
        }
        self.dirty = true;
    }

    fn keys(&self) -> &'static [Key] {
        layout(self.mode)
    }

    fn panel_top(&self) -> f32 {
        TOP_EXTRA
    }

    fn keys_top(&self) -> f32 {
        TOP_EXTRA + CAND_H + TOP_PAD
    }

    fn bar_cy(&self) -> f32 {
        let (_, h) = self.size();
        h - BOTTOM_BAR / 2.0
    }

    fn layout(&mut self) {
        let (w, _) = self.size();
        let cols = self.mode.cols() as f32;
        let kh = key_h();
        let cw = (w - 2.0 * MARGIN - (cols - 1.0) * GAP) / cols;
        let top = self.keys_top();
        self.rects.clear();
        for (i, k) in self.keys().iter().enumerate() {
            if k.row >= 4 {
                // 下の帯 (絵文字・配列の切り替え): 5 列のマスの中央に 44px の当たり
                let kcw = (KANA_W - 2.0 * MARGIN - 4.0 * GAP) / 5.0;
                let cx = MARGIN + kcw / 2.0 + k.col as f32 * (kcw + GAP);
                let s = 22.0;
                let cy = self.bar_cy();
                self.rects.push((i, R { l: cx - s, t: cy - s, r: cx + s, b: cy + s }));
                continue;
            }
            let l = MARGIN + k.col as f32 * (cw + GAP);
            let t = top + k.row as f32 * (kh + GAP);
            self.rects.push((
                i,
                R::new(l, t, k.col_span as f32 * cw + (k.col_span - 1) as f32 * GAP, k.row_span as f32 * kh + (k.row_span - 1) as f32 * GAP),
            ));
        }
    }

    fn rect_of(&self, idx: usize) -> Option<R> {
        self.rects.iter().find(|(i, _)| *i == idx).map(|(_, r)| *r)
    }

    fn hide_rect(&self) -> R {
        let (w, _) = self.size();
        let cy = self.bar_cy();
        R { l: w - MARGIN - 44.0, t: cy - 22.0, r: w - MARGIN, b: cy + 22.0 }
    }

    fn cand_rect(&self) -> R {
        let (w, _) = self.size();
        R::new(0.0, self.panel_top(), w, CAND_H)
    }

    fn toggle_rect(&self) -> R {
        let (w, _) = self.size();
        R::new(w - 48.0, self.panel_top(), 48.0, CAND_H)
    }

    /// 候補バーの下 〜 下の帯の上 (候補の展開・絵文字の一覧)
    fn body_rect(&self) -> R {
        let (w, h) = self.size();
        let t = self.panel_top() + CAND_H;
        R { l: 0.0, t, r: w, b: h - BOTTOM_BAR }
    }

    fn active(&self) -> bool {
        self.connected && self.snap.active
    }

    // ---- 入力 ----

    fn hit(&self, x: f32, y: f32) -> Option<Target> {
        if self.emoji.is_some() {
            let (w, _) = self.size();
            if self.cand_rect().contains(x, y) {
                let n = EMOJI_CATS.len() + 1;
                let tw = w / n as f32;
                return Some(Target::EmojiTab(((x / tw) as usize).min(n - 1)));
            }
            if self.body_rect().contains(x, y) {
                return Some(Target::EmojiGrid);
            }
            let cy = self.bar_cy();
            if (cy - 22.0..cy + 22.0).contains(&y) {
                if x < MARGIN + 80.0 {
                    return Some(Target::EmojiClose);
                }
                if x > w - MARGIN - 60.0 {
                    return Some(Target::EmojiDelete);
                }
            }
            return None;
        }
        if self.cand_rect().contains(x, y) {
            if self.cand_overflow() && self.toggle_rect().contains(x, y) {
                return Some(Target::CandToggle);
            }
            return Some(Target::CandBar);
        }
        if self.cand_expanded && self.body_rect().contains(x, y) {
            return Some(Target::CandPanel);
        }
        if self.hide_rect().contains(x, y) {
            return Some(Target::Hide);
        }
        if let Some((i, _)) = self.rects.iter().find(|(_, r)| r.contains(x, y)) {
            return Some(Target::Key(*i));
        }
        // 隙間は最寄りのキーへ
        let best = self
            .rects
            .iter()
            .map(|(i, r)| (*i, r.dist(x, y)))
            .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
        match best {
            Some((i, d)) if d < GAP * 2.0 => Some(Target::Key(i)),
            _ => None,
        }
    }

    pub fn pointer_down(&mut self, id: i64, x: f32, y: f32) {
        // 前の指が残っていれば先に確定 (高速入力のロールオーバー)
        if self.touch.is_some() {
            self.release();
        }
        let Some(target) = self.hit(x, y) else { return };
        let now = Instant::now();
        let scroll0 = match target {
            Target::CandBar => self.cand_scroll,
            Target::CandPanel => self.panel_scroll,
            Target::EmojiGrid => self.emoji.as_ref().map(|e| e.scroll).unwrap_or(0.0),
            _ => 0.0,
        };
        self.touch = Some(Touch {
            id,
            target,
            x0: x,
            y0: y,
            x,
            y,
            dir: dir::C as i32,
            guide: false,
            flicked: false,
            long_pressed: false,
            trackpad: false,
            acc_x: 0.0,
            acc_y: 0.0,
            moved: false,
            scroll0,
        });
        if let Target::Key(i) = target {
            let k = &self.keys()[i];
            match k.ty {
                KeyType::Delete => {
                    self.tap_key(i);
                    self.repeat_at = Some(now + REPEAT_START);
                }
                KeyType::Char => self.guide_at = Some(now + GUIDE_DELAY),
                _ => self.long_at = Some(now + LONG_PRESS),
            }
        }
        if target == Target::EmojiDelete {
            self.send_delete();
            self.repeat_at = Some(now + REPEAT_START);
        }
        self.dirty = true;
    }

    pub fn pointer_move(&mut self, id: i64, x: f32, y: f32) {
        let kh = key_h();
        let emoji_max = self.emoji_max_scroll();
        let key_rect = match self.touch.as_ref().map(|t| t.target) {
            Some(Target::Key(i)) => self.rect_of(i).unwrap_or_default(),
            _ => R::default(),
        };
        let Some(t) = self.touch.as_mut() else { return };
        if t.id != id {
            return;
        }
        let (px, py) = (t.x, t.y);
        t.x = x;
        t.y = y;
        if (x - t.x0).abs() > 6.0 || (y - t.y0).abs() > 6.0 {
            t.moved = true;
        }
        match t.target {
            Target::CandBar => {
                let s = (t.scroll0 - (x - t.x0)).max(0.0);
                self.cand_scroll = s.min(self.cand_max_scroll());
                self.dirty = true;
            }
            Target::CandPanel => {
                self.panel_scroll = (t.scroll0 - (y - t.y0)).clamp(0.0, self.panel_max_scroll());
                self.dirty = true;
            }
            Target::EmojiGrid => {
                let s = (t.scroll0 - (y - t.y0)).clamp(0.0, emoji_max);
                let tab = self.emoji_tab_at(s);
                if let Some(e) = self.emoji.as_mut() {
                    e.scroll = s;
                    e.tab = tab;
                }
                self.dirty = true;
            }
            Target::Key(i) => {
                let k = &layout(self.mode)[i];
                if t.trackpad {
                    t.acc_x += x - px;
                    t.acc_y += y - py;
                    let (sx, sy) = (9.0, kh * 0.8);
                    let mut dx = 0;
                    let mut dy = 0;
                    while t.acc_x >= sx {
                        dx += 1;
                        t.acc_x -= sx;
                    }
                    while t.acc_x <= -sx {
                        dx -= 1;
                        t.acc_x += sx;
                    }
                    while t.acc_y >= sy {
                        dy += 1;
                        t.acc_y -= sy;
                    }
                    while t.acc_y <= -sy {
                        dy -= 1;
                        t.acc_y += sy;
                    }
                    if dx != 0 || dy != 0 {
                        self.actions.push(Action::Send(ToIme::Cursor { dx, dy }));
                    }
                    return;
                }
                if k.ty != KeyType::Char {
                    return;
                }
                let r = key_rect;
                let d = direction(k, t.x0, t.y0, x, y, r.w().min(r.h()));
                if d != t.dir {
                    t.dir = d;
                    if d != dir::C as i32 && !t.guide {
                        t.flicked = true;
                    }
                    self.dirty = true;
                }
            }
            _ => {}
        }
    }

    pub fn pointer_up(&mut self, id: i64) {
        if self.touch.as_ref().map(|t| t.id == id).unwrap_or(false) {
            self.release();
        }
    }

    pub fn pointer_cancel(&mut self) {
        self.touch = None;
        self.clear_timers();
        self.dirty = true;
    }

    /// ホイール (候補バー・一覧のスクロール)
    pub fn scroll(&mut self, x: f32, y: f32, dx: f32, dy: f32) {
        match self.hit(x, y) {
            Some(Target::CandBar) => {
                let d = if dx.abs() > 0.0 { dx } else { dy };
                self.cand_scroll = (self.cand_scroll + d).clamp(0.0, self.cand_max_scroll());
            }
            Some(Target::CandPanel) => {
                self.panel_scroll = (self.panel_scroll + dy).clamp(0.0, self.panel_max_scroll());
            }
            Some(Target::EmojiGrid) => {
                let max = self.emoji_max_scroll();
                let cur = self.emoji.as_ref().map(|e| e.scroll).unwrap_or(0.0);
                let s = (cur + dy).clamp(0.0, max);
                let tab = self.emoji_tab_at(s);
                if let Some(e) = self.emoji.as_mut() {
                    e.scroll = s;
                    e.tab = tab;
                }
            }
            _ => return,
        }
        self.dirty = true;
    }

    fn clear_timers(&mut self) {
        self.guide_at = None;
        self.long_at = None;
        self.repeat_at = None;
    }

    fn release(&mut self) {
        self.clear_timers();
        let Some(t) = self.touch.take() else { return };
        self.dirty = true;
        match t.target {
            Target::Key(i) => {
                let k = &self.keys()[i];
                match k.ty {
                    KeyType::Char => {
                        if t.dir == dir::C as i32 {
                            self.tap_key(i);
                        } else if t.dir > 0
                            && self.active() {
                                self.actions.push(Action::Send(ToIme::Flick {
                                    mode: self.mode as i32,
                                    idx: i as u32,
                                    dir: t.dir as u32,
                                }));
                            }
                    }
                    KeyType::Delete => {}
                    _ if t.long_pressed => {}
                    _ => self.tap_key(i),
                }
            }
            Target::CandBar if !t.moved => {
                if let Some(i) = self.cand_at(t.x) {
                    self.actions.push(Action::Send(ToIme::Select { idx: i as u32 }));
                    self.cand_expanded = false;
                }
            }
            Target::CandToggle => self.cand_expanded = !self.cand_expanded,
            Target::CandPanel if !t.moved => {
                if let Some(i) = self.panel_cand_at(t.x, t.y) {
                    self.actions.push(Action::Send(ToIme::Select { idx: i as u32 }));
                    self.cand_expanded = false;
                }
            }
            Target::Hide => self.actions.push(Action::Quit),
            Target::EmojiTab(n) => {
                if let Some(e) = self.emoji.as_mut() {
                    e.tab = n;
                }
                let s = self.emoji_tab_offset(n).min(self.emoji_max_scroll());
                if let Some(e) = self.emoji.as_mut() {
                    e.scroll = s;
                }
            }
            Target::EmojiGrid if !t.moved => {
                if let Some(s) = self.emoji_at(t.x, t.y) {
                    if self.active() {
                        self.actions.push(Action::Send(ToIme::Insert { text: s.clone() }));
                    }
                    self.add_recent(s);
                }
            }
            Target::EmojiClose => self.emoji = None,
            _ => {}
        }
    }

    /// キーのタップ (IME に送る。面の切り替えはこちらでも先に反映する)
    fn tap_key(&mut self, i: usize) {
        let k = &self.keys()[i];
        match k.ty {
            KeyType::Emoji => {
                self.open_emoji();
                return;
            }
            KeyType::Mode => {
                if let Some(m) = k.target_mode {
                    self.actions.push(Action::Send(ToIme::Tap { mode: self.mode as i32, idx: i as u32 }));
                    self.set_mode(m);
                    return;
                }
            }
            KeyType::Layout => {
                self.actions.push(Action::Send(ToIme::Tap { mode: self.mode as i32, idx: i as u32 }));
                self.set_mode(if self.mode.is_qwerty() { Mode::Kana } else { Mode::Qwerty });
                return;
            }
            _ => {}
        }
        if !self.active() {
            return;
        }
        self.actions.push(Action::Send(ToIme::Tap { mode: self.mode as i32, idx: i as u32 }));
        if k.ty == KeyType::Char && k.toggle && !self.mode.is_qwerty() {
            self.tick_at = Some(Instant::now() + TICK_AFTER);
        }
    }

    fn send_delete(&mut self) {
        if !self.active() {
            return;
        }
        if let Some(i) = self.keys().iter().position(|k| k.ty == KeyType::Delete) {
            self.actions.push(Action::Send(ToIme::Tap { mode: self.mode as i32, idx: i as u32 }));
        }
    }

    /// 次にタイマーで呼んでほしい時刻
    pub fn next_deadline(&self) -> Option<Instant> {
        [self.guide_at, self.long_at, self.repeat_at, self.tick_at].into_iter().flatten().min()
    }

    pub fn on_timer(&mut self, now: Instant) {
        if self.guide_at.is_some_and(|t| t <= now) {
            self.guide_at = None;
            if let Some(t) = self.touch.as_mut() {
                if let Target::Key(i) = t.target {
                    let k = &layout(self.mode)[i];
                    // 吹き出しが出た後は十字ガイドに切り替えない (iOS と同じ)
                    if !t.flicked && k.flick[1..].iter().any(|f| f.is_some()) {
                        t.guide = true;
                        self.dirty = true;
                    }
                }
            }
        }
        if self.long_at.is_some_and(|t| t <= now) {
            self.long_at = None;
            let mode = self.mode;
            if let Some(t) = self.touch.as_mut() {
                if let Target::Key(i) = t.target {
                    if layout(mode)[i].ty == KeyType::Space {
                        // 空白の長押し: トラックパッド (候補選択中なら読みに戻す)
                        t.long_pressed = true;
                        t.trackpad = true;
                        self.actions.push(Action::Send(ToIme::LongPress { mode: mode as i32, idx: i as u32 }));
                        self.dirty = true;
                    }
                }
            }
        }
        if self.repeat_at.is_some_and(|t| t <= now) {
            self.repeat_at = Some(now + REPEAT_EVERY);
            match self.touch.as_ref().map(|t| t.target) {
                Some(Target::Key(i)) => self.tap_key(i),
                Some(Target::EmojiDelete) => self.send_delete(),
                _ => self.repeat_at = None,
            }
        }
        if self.tick_at.is_some_and(|t| t <= now) {
            self.tick_at = None;
            if self.active() {
                self.actions.push(Action::Send(ToIme::Tick));
            }
        }
    }

}

/// 指の移動からフリック方向。中央以外に文字の無いキー (QWERTY) はずれても中央
fn direction(k: &Key, x0: f32, y0: f32, x: f32, y: f32, size: f32) -> i32 {
    if k.flick[1..].iter().all(|f| f.is_none()) {
        return dir::C as i32;
    }
    let (dx, dy) = (x - x0, y - y0);
    let th = size * 0.33;
    let d = if (dx * dx + dy * dy).sqrt() < th {
        dir::C
    } else if dx.abs() > dy.abs() {
        if dx < 0.0 {
            dir::L
        } else {
            dir::R
        }
    } else if dy < 0.0 {
        dir::U
    } else {
        dir::D
    };
    if k.flick[d].is_none() {
        -1
    } else {
        d as i32
    }
}

static EMOJI_DATA: std::sync::LazyLock<Vec<Vec<String>>> = std::sync::LazyLock::new(|| {
    let mut tabs: Vec<Vec<String>> = vec![Vec::new(); EMOJI_CATS.len()];
    for line in include_str!("emoji.tsv").lines() {
        let mut p = line.split('\t');
        let (Some(cat), Some(e)) = (p.next(), p.next()) else { continue };
        if let Some(i) = EMOJI_CATS.iter().position(|c| c.0 == cat) {
            tabs[i].push(e.to_owned());
        }
    }
    tabs
});

fn recents_path() -> std::path::PathBuf {
    hajiku::paths::user_dir().join("emoji_recents.txt")
}

fn load_recents() -> Vec<String> {
    std::fs::read_to_string(recents_path())
        .map(|s| s.lines().filter(|l| !l.is_empty()).take(40).map(String::from).collect())
        .unwrap_or_default()
}

impl Ui {
    // ---- 候補 ----

    fn cand_overflow(&self) -> bool {
        let (w, _) = self.size();
        self.cand_content_w > w || self.cand_expanded
    }

    fn cand_view_w(&self) -> f32 {
        let (w, _) = self.size();
        if self.cand_overflow() {
            w - 48.0
        } else {
            w
        }
    }

    fn cand_max_scroll(&self) -> f32 {
        (self.cand_content_w - self.cand_view_w()).max(0.0)
    }

    fn cand_at(&self, x: f32) -> Option<usize> {
        let cx = x + self.cand_scroll;
        self.cand_items.iter().position(|(ix, iw)| cx >= *ix && cx < ix + iw)
    }

    fn panel_max_scroll(&self) -> f32 {
        (self.panel_content_h - self.body_rect().h()).max(0.0)
    }

    fn panel_cand_at(&self, x: f32, y: f32) -> Option<usize> {
        let b = self.body_rect();
        let (cx, cy) = (x - b.l, y - b.t + self.panel_scroll);
        self.panel_items.iter().position(|r| r.contains(cx, cy))
    }

    // ---- 絵文字 ----

    fn open_emoji(&mut self) {
        let mut tabs = vec![self.recents.clone()];
        tabs.extend(EMOJI_DATA.iter().cloned());
        let tab = if self.recents.is_empty() { 1 } else { 0 };
        self.emoji = Some(Emoji { tabs, tab, scroll: 0.0 });
        let s = self.emoji_tab_offset(tab);
        if let Some(e) = self.emoji.as_mut() {
            e.scroll = s;
        }
        self.cand_expanded = false;
    }

    fn emoji_cols(&self) -> usize {
        let (w, _) = self.size();
        (((w - 2.0 * MARGIN) / EMOJI_CELL) as usize).max(1)
    }

    /// 一覧のマスの幅 (横いっぱいに広げる)
    fn emoji_cell_w(&self) -> f32 {
        let (w, _) = self.size();
        (w - 2.0 * MARGIN) / self.emoji_cols() as f32
    }

    fn emoji_tab_offset(&self, n: usize) -> f32 {
        let Some(e) = &self.emoji else { return 0.0 };
        let cols = self.emoji_cols();
        e.tabs[..n].iter().map(|t| t.len().div_ceil(cols) as f32 * EMOJI_CELL).sum()
    }

    fn emoji_tab_at(&self, scroll: f32) -> usize {
        let Some(e) = &self.emoji else { return 0 };
        let mut n = 0;
        for i in 0..e.tabs.len() {
            if self.emoji_tab_offset(i) <= scroll + 1.0 && !e.tabs[i].is_empty() {
                n = i;
            }
        }
        n
    }

    fn emoji_max_scroll(&self) -> f32 {
        let Some(e) = &self.emoji else { return 0.0 };
        (self.emoji_tab_offset(e.tabs.len()) - self.body_rect().h()).max(0.0)
    }

    fn emoji_at(&self, x: f32, y: f32) -> Option<String> {
        let e = self.emoji.as_ref()?;
        let b = self.body_rect();
        let cols = self.emoji_cols();
        let col = ((x - MARGIN) / self.emoji_cell_w()).floor();
        if col < 0.0 || col as usize >= cols {
            return None;
        }
        let cy = y - b.t + e.scroll;
        let mut top = 0.0;
        for t in &e.tabs {
            let h = t.len().div_ceil(cols) as f32 * EMOJI_CELL;
            if cy >= top && cy < top + h {
                let row = ((cy - top) / EMOJI_CELL) as usize;
                return t.get(row * cols + col as usize).cloned();
            }
            top += h;
        }
        None
    }

    fn add_recent(&mut self, s: String) {
        self.recents.retain(|x| *x != s);
        self.recents.insert(0, s);
        self.recents.truncate(40);
        let p = recents_path();
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(p, self.recents.join("\n"));
    }

    // ---- 描画 ----

    /// scale: 論理ピクセル → デバイスピクセル
    pub fn render(&mut self, pix: &mut Pixmap, text: &mut Text, scale: f32) {
        self.dirty = false;
        pix.fill(Color::TRANSPARENT);
        let ts = Transform::from_scale(scale, scale);
        let (w, h) = self.size();
        if let Some(p) = rrect(0.0, TOP_EXTRA, w, h - TOP_EXTRA, PANEL_R) {
            pix.fill_path(&p, &paint(self.theme.bg), FillRule::Winding, ts, None);
        }
        if self.emoji.is_some() {
            self.draw_emoji(pix, text, scale);
            return;
        }
        self.draw_cand_bar(pix, text, scale);
        if self.cand_expanded {
            self.draw_cand_panel(pix, text, scale);
        } else {
            for (i, r) in self.rects.clone() {
                self.draw_key(pix, text, scale, i, r);
            }
        }
        // 下の帯の右端: キーボードを閉じる
        let hr = self.hide_rect();
        let pressed = matches!(self.touch.as_ref().map(|t| t.target), Some(Target::Hide));
        self.chevron(pix, ts, hr.cx(), hr.cy(), false, if pressed { self.theme.disabled } else { self.theme.text });
        if !self.cand_expanded {
            self.draw_guide(pix, text, scale);
        }
    }

    fn draw_cand_bar(&mut self, pix: &mut Pixmap, text: &mut Text, scale: f32) {
        let th = self.theme;
        let bar = self.cand_rect();
        let size = 18.0;
        if !self.connected {
            let msg = if cfg!(windows) { "Hajiku の IME とつながっていません" } else { "Hajiku (fcitx5) とつながっていません" };
            text.draw_centered(pix, msg, bar.cx() * scale, bar.cy() * scale, 13.0 * scale, th.disabled);
            return;
        }
        // 並びを決める
        self.cand_items.clear();
        let mut x = 4.0;
        for c in &self.snap.candidates {
            let tw = text.width(c, size * scale) / scale;
            let iw = (tw + 28.0).max(44.0);
            self.cand_items.push((x, iw));
            x += iw;
        }
        self.cand_content_w = x + 4.0;
        let view_w = self.cand_view_w();
        if self.scroll_to_selected {
            self.scroll_to_selected = false;
            if let Some(&(ix, iw)) = usize::try_from(self.snap.selected).ok().and_then(|i| self.cand_items.get(i)) {
                if ix < self.cand_scroll || ix + iw > self.cand_scroll + view_w {
                    self.cand_scroll = (ix - 8.0).max(0.0);
                }
            }
        }
        self.cand_scroll = self.cand_scroll.min(self.cand_max_scroll());
        // 候補バーだけの画像に描いてから貼る (はみ出しを切るため)
        let (pw, ph) = ((view_w * scale).ceil() as u32, (CAND_H * scale).ceil() as u32);
        if let Some(mut sub) = Pixmap::new(pw.max(1), ph.max(1)) {
            let ts = Transform::from_scale(scale, scale);
            for (i, c) in self.snap.candidates.iter().enumerate() {
                let (ix, iw) = self.cand_items[i];
                let x = ix - self.cand_scroll;
                if x + iw < 0.0 || x > view_w {
                    continue;
                }
                if i as i32 == self.snap.selected {
                    if let Some(p) = rrect(x, 4.0, iw, CAND_H - 8.0, 8.0) {
                        sub.fill_path(&p, &paint(th.cand_selected), FillRule::Winding, ts, None);
                    }
                }
                text.draw_centered(&mut sub, c, (x + iw / 2.0) * scale, CAND_H / 2.0 * scale, size * scale, th.text);
            }
            pix.draw_pixmap(0, (bar.t * scale).round() as i32, sub.as_ref(), &Default::default(), Transform::identity(), None);
        }
        if self.cand_overflow() {
            let ts = Transform::from_scale(scale, scale);
            let tr = self.toggle_rect();
            let r = Rect::from_xywh(tr.l, tr.t + 8.0, 1.0, CAND_H - 16.0);
            if let Some(r) = r {
                pix.fill_rect(r, &paint(th.separator), ts, None);
            }
            self.chevron(pix, ts, tr.cx(), tr.cy(), self.cand_expanded, th.text);
        }
    }

    fn draw_cand_panel(&mut self, pix: &mut Pixmap, text: &mut Text, scale: f32) {
        let th = self.theme;
        let b = self.body_rect();
        let size = 18.0;
        let row_h = 44.0;
        // 流し込み
        self.panel_items.clear();
        let (mut x, mut y) = (MARGIN, 0.0);
        let maxw = b.w() - MARGIN;
        for c in &self.snap.candidates {
            let tw = text.width(c, size * scale) / scale;
            let iw = (tw + 28.0).max(52.0).min(b.w() - 2.0 * MARGIN);
            if x + iw > maxw && x > MARGIN {
                x = MARGIN;
                y += row_h;
            }
            self.panel_items.push(R::new(x, y, iw, row_h));
            x += iw;
        }
        self.panel_content_h = y + row_h;
        self.panel_scroll = self.panel_scroll.min(self.panel_max_scroll());
        let (pw, ph) = ((b.w() * scale).ceil() as u32, (b.h() * scale).ceil() as u32);
        let Some(mut sub) = Pixmap::new(pw.max(1), ph.max(1)) else { return };
        let ts = Transform::from_scale(scale, scale);
        let mut last_row = -1.0;
        for (i, c) in self.snap.candidates.iter().enumerate() {
            let r = self.panel_items[i].offset(0.0, -self.panel_scroll);
            if r.b < 0.0 || r.t > b.h() {
                continue;
            }
            if r.t != last_row && r.t > 0.0 {
                last_row = r.t;
                if let Some(line) = Rect::from_xywh(MARGIN, r.t, b.w() - 2.0 * MARGIN, 0.5) {
                    sub.fill_rect(line, &paint(th.separator), ts, None);
                }
            }
            if i as i32 == self.snap.selected {
                if let Some(p) = rrect(r.l, r.t + 4.0, r.w(), r.h() - 8.0, 8.0) {
                    sub.fill_path(&p, &paint(th.cand_selected), FillRule::Winding, ts, None);
                }
            }
            text.draw_centered(&mut sub, c, r.cx() * scale, r.cy() * scale, size * scale, th.text);
        }
        pix.draw_pixmap(0, (b.t * scale).round() as i32, sub.as_ref(), &Default::default(), Transform::identity(), None);
    }

    fn draw_key(&self, pix: &mut Pixmap, text: &mut Text, scale: f32, i: usize, r: R) {
        let th = self.theme;
        let ts = Transform::from_scale(scale, scale);
        let k = &self.keys()[i];
        let t = self.touch.as_ref();
        let pressed = matches!(t.map(|t| t.target), Some(Target::Key(j)) if j == i);
        let cross = t.map(|t| t.guide && !t.trackpad).unwrap_or(false);
        let dim = cross && !pressed;
        let flicking = pressed && k.ty == KeyType::Char && !cross && t.map(|t| t.dir != dir::C as i32).unwrap_or(false);
        let blue = pressed && k.ty == KeyType::Char && !cross && !flicking;
        let active = self.active();
        let s = key_h();
        let (cx, cy) = (r.cx(), r.cy());

        // 下の帯 (絵文字・配列の切り替え) はキーの形なし
        if k.row >= 4 {
            let fg = if pressed { th.disabled } else { th.text };
            match k.ty {
                KeyType::Emoji => self.emoji_icon(pix, ts, cx, cy, 13.0, fg),
                _ => text.draw_centered(pix, &k.label, cx * scale, cy * scale, 13.0 * scale, fg),
            }
            return;
        }
        // 影 → キー面
        if let Some(p) = rrect(r.l, r.t + 1.0, r.w(), r.h(), RADIUS) {
            pix.fill_path(&p, &paint(th.shadow), FillRule::Winding, ts, None);
        }
        let face = if blue {
            th.accent
        } else if flicking || (pressed && k.ty != KeyType::Char) {
            th.pressed
        } else {
            th.key
        };
        if let Some(p) = rrect(r.l, r.t, r.w(), r.h(), RADIUS) {
            pix.fill_path(&p, &paint(face), FillRule::Winding, ts, None);
        }
        if t.map(|t| t.trackpad).unwrap_or(false) {
            return; // トラックパッド中はラベルを消す (iOS と同じ)
        }
        let fg = if blue {
            th.on_accent
        } else if dim || (!active && k.ty == KeyType::Char) {
            th.disabled
        } else {
            th.text
        };
        let st = &self.snap;
        macro_rules! tx {
            ($text:expr, $s:expr, $y:expr, $sz:expr, $c:expr) => {
                $text.draw_centered(pix, $s, cx * scale, $y * scale, $sz * scale, $c)
            };
        }
        match k.ty {
            KeyType::Char => {
                if let Some(sub) = &k.sub {
                    tx!(text, &k.label, cy - s * 0.12, s * 0.44, fg);
                    tx!(text, sub, cy + s * 0.25, s * 0.24, fg);
                } else if self.mode.is_qwerty() {
                    let l = if st.shift > 0 { k.label.to_uppercase() } else { k.label.clone() };
                    tx!(text, &l, cy, s * 0.46, fg);
                } else {
                    let latin = k.label.chars().next().map(|c| (c as u32) < 0x3000).unwrap_or(true);
                    tx!(text, &k.label, cy, if latin { s * 0.36 } else { s * 0.47 }, fg);
                }
            }
            KeyType::CursorNext => self.arrow(pix, ts, cx, cy, s * 0.42, if st.cursor_next { fg } else { th.disabled }),
            KeyType::ToggleBack | KeyType::ToggleFwd => self.undo(
                pix,
                ts,
                cx,
                cy,
                s * 0.36,
                if st.cycle_enabled { fg } else { th.disabled },
                k.ty == KeyType::ToggleFwd,
            ),
            KeyType::Mode | KeyType::Case | KeyType::Layout => tx!(text, &k.label, cy, s * 0.36, fg),
            KeyType::Delete => self.backspace(pix, ts, cx, cy, s * 0.5, fg),
            KeyType::Space => tx!(text, if st.composing { "次候補" } else { "空白" }, cy, s * 0.34, fg),
            KeyType::Enter => {
                if st.composing {
                    tx!(text, "確定", cy, s * 0.34, fg)
                } else {
                    self.enter(pix, ts, cx, cy, s * 0.6, fg)
                }
            }
            KeyType::Modifier => tx!(text, if st.modifiable { "小゛゜" } else { "^_^" }, cy, s * 0.36, fg),
            KeyType::Shift => self.shift_icon(pix, ts, cx, cy, s * 0.42, fg, st.shift),
            KeyType::Emoji => {}
        }
    }

    /// 十字ガイド (長押し) / フリックの吹き出し
    fn draw_guide(&self, pix: &mut Pixmap, text: &mut Text, scale: f32) {
        let Some(t) = &self.touch else { return };
        let Target::Key(i) = t.target else { return };
        let k = &self.keys()[i];
        if k.ty != KeyType::Char || t.trackpad {
            return;
        }
        let Some(r) = self.rect_of(i) else { return };
        let th = self.theme;
        let ts = Transform::from_scale(scale, scale);
        let s = key_h();
        let (cw, ch) = (r.w() + GAP, r.h() + GAP);
        let (cl, ct) = (r.l - GAP / 2.0, r.t - GAP / 2.0);
        let cell = |d: usize| {
            let c = R::new(cl, ct, cw, ch);
            match d {
                dir::L => c.offset(-cw, 0.0),
                dir::R => c.offset(cw, 0.0),
                dir::U => c.offset(0.0, -ch),
                dir::D => c.offset(0.0, ch),
                _ => c,
            }
        };
        let rad = RADIUS * 1.4;
        if !t.guide {
            // フリック方向の白い吹き出し (押したキーへ向かうしっぽ付き)
            if t.dir <= 0 {
                return;
            }
            let d = t.dir as usize;
            let Some(label) = &k.flick[d] else { return };
            let mut body = cell(d);
            let pull = GAP * 2.5;
            match d {
                dir::U => {
                    body.t -= GAP * 2.0;
                    body.b -= pull
                }
                dir::D => {
                    body.b += GAP * 2.0;
                    body.t += pull
                }
                dir::L => body.r -= pull,
                _ => body.l += pull,
            }
            let inset = rad * 0.6;
            let tip = GAP * 1.5;
            let mut pb = PathBuilder::new();
            match d {
                dir::U => {
                    pb.move_to(body.l, body.b - inset);
                    pb.line_to(body.r, body.b - inset);
                    pb.line_to(r.cx(), r.t + tip);
                }
                dir::D => {
                    pb.move_to(body.l, body.t + inset);
                    pb.line_to(body.r, body.t + inset);
                    pb.line_to(r.cx(), r.b - tip);
                }
                dir::L => {
                    pb.move_to(body.r - inset, body.t);
                    pb.line_to(body.r - inset, body.b);
                    pb.line_to(r.l + tip, r.cy());
                }
                _ => {
                    pb.move_to(body.l + inset, body.t);
                    pb.line_to(body.l + inset, body.b);
                    pb.line_to(r.r - tip, r.cy());
                }
            }
            pb.close();
            let tail = pb.finish();
            let bp = rrect(body.l, body.t, body.w(), body.h(), rad);
            let sh = ts.pre_translate(0.0, 1.5);
            for (p, c, tr) in [(&bp, th.shadow, sh), (&tail.clone(), th.shadow, sh), (&bp, th.popup, ts), (&tail, th.popup, ts)] {
                if let Some(p) = p {
                    pix.fill_path(p, &paint(c), FillRule::Winding, tr, None);
                }
            }
            text.draw_centered(pix, label, body.cx() * scale, body.cy() * scale, s * 0.6 * scale, th.text);
            return;
        }
        // 十字ガイド: 白い十字に、選択中のマスだけ青
        let left = if k.flick[dir::L].is_some() { cl - cw } else { cl };
        let right = if k.flick[dir::R].is_some() { cl + 2.0 * cw } else { cl + cw };
        let top = if k.flick[dir::U].is_some() { ct - ch } else { ct };
        let bottom = if k.flick[dir::D].is_some() { ct + 2.0 * ch } else { ct + ch };
        let h_bar = rrect(left, ct, right - left, ch, rad);
        let v_bar = rrect(cl, top, cw, bottom - top, rad);
        let sh = ts.pre_translate(0.0, 1.5);
        for (p, c, tr) in [(&h_bar, th.shadow, sh), (&v_bar, th.shadow, sh), (&h_bar, th.popup, ts), (&v_bar, th.popup, ts)] {
            if let Some(p) = p {
                pix.fill_path(p, &paint(c), FillRule::Winding, tr, None);
            }
        }
        if t.dir >= 0 {
            let c = cell(t.dir as usize);
            if let Some(mut mask) = Mask::new(pix.width(), pix.height()) {
                for p in [&h_bar, &v_bar].into_iter().flatten() {
                    mask.fill_path(p, FillRule::Winding, true, ts);
                }
                if let Some(rc) = Rect::from_ltrb(c.l, c.t, c.r, c.b) {
                    pix.fill_rect(rc, &paint(th.accent), ts, Some(&mask));
                }
            }
        }
        for d in 0..5 {
            if let Some(l) = &k.flick[d] {
                let c = cell(d);
                let fg = if d as i32 == t.dir { th.on_accent } else { th.text };
                text.draw_centered(pix, l, c.cx() * scale, c.cy() * scale, s * 0.5 * scale, fg);
            }
        }
    }

    fn draw_emoji(&mut self, pix: &mut Pixmap, text: &mut Text, scale: f32) {
        let th = self.theme;
        let ts = Transform::from_scale(scale, scale);
        let (w, _) = self.size();
        let Some(e) = &self.emoji else { return };
        // タブ (最近 + 8 分類)
        let n = EMOJI_CATS.len() + 1;
        let tw = w / n as f32;
        let bar = self.cand_rect();
        for i in 0..n {
            let cx = tw * (i as f32 + 0.5);
            if i == e.tab {
                if let Some(p) = rrect(cx - 18.0, bar.t + 5.0, 36.0, CAND_H - 10.0, 8.0) {
                    pix.fill_path(&p, &paint(th.cand_selected), FillRule::Winding, ts, None);
                }
            }
            if i == 0 {
                self.clock_icon(pix, ts, cx, bar.cy(), 9.0, if e.tabs[0].is_empty() { th.disabled } else { th.text });
            } else {
                text.draw_centered(pix, EMOJI_CATS[i - 1].1, cx * scale, bar.cy() * scale, 20.0 * scale, th.text);
            }
        }
        // 一覧
        let b = self.body_rect();
        let cols = self.emoji_cols();
        let cell_w = self.emoji_cell_w();
        let (pw, ph) = ((b.w() * scale).ceil() as u32, (b.h() * scale).ceil() as u32);
        if let Some(mut sub) = Pixmap::new(pw.max(1), ph.max(1)) {
            let mut top = -e.scroll;
            for tab in &e.tabs {
                let rows = tab.len().div_ceil(cols);
                if top + rows as f32 * EMOJI_CELL >= 0.0 && top <= b.h() {
                    for (j, em) in tab.iter().enumerate() {
                        let y = top + (j / cols) as f32 * EMOJI_CELL;
                        if y + EMOJI_CELL < 0.0 || y > b.h() {
                            continue;
                        }
                        let x = MARGIN + (j % cols) as f32 * cell_w;
                        text.draw_centered(&mut sub, em, (x + cell_w / 2.0) * scale, (y + EMOJI_CELL / 2.0) * scale, 28.0 * scale, th.text);
                    }
                }
                top += rows as f32 * EMOJI_CELL;
            }
            pix.draw_pixmap(0, (b.t * scale).round() as i32, sub.as_ref(), &Default::default(), Transform::identity(), None);
        }
        // 下の帯: あいう (戻る) / 削除
        let cy = self.bar_cy();
        text.draw_centered(pix, "あいう", (MARGIN + 40.0) * scale, cy * scale, 15.0 * scale, th.text);
        self.backspace(pix, ts, w - MARGIN - 30.0, cy, 24.0, th.text);
    }

    // ---- アイコン (Android 版と同じ形) ----

    fn stroke(&self, pix: &mut Pixmap, ts: Transform, p: Option<Path>, c: u32, w: f32) {
        if let Some(p) = p {
            let st = Stroke { width: w, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() };
            pix.stroke_path(&p, &paint(c), &st, ts, None);
        }
    }

    fn arrow(&self, pix: &mut Pixmap, ts: Transform, cx: f32, cy: f32, s: f32, c: u32) {
        let mut pb = PathBuilder::new();
        pb.move_to(cx - s / 2.0, cy);
        pb.line_to(cx + s / 2.0, cy);
        pb.move_to(cx + s / 2.0 - s * 0.22, cy - s * 0.15);
        pb.line_to(cx + s / 2.0, cy);
        pb.line_to(cx + s / 2.0 - s * 0.22, cy + s * 0.15);
        self.stroke(pix, ts, pb.finish(), c, 1.6);
    }

    #[allow(clippy::too_many_arguments)]
    fn undo(&self, pix: &mut Pixmap, ts: Transform, cx: f32, cy: f32, s: f32, c: u32, mirror: bool) {
        let rad = s / 2.0;
        let m = if mirror { -1.0 } else { 1.0 };
        // 真上から時計回りに 300°、矢じりは真上で左向き
        let mut pb = PathBuilder::new();
        for i in 0..=40 {
            let a = (-90.0 + 300.0 * i as f32 / 40.0).to_radians();
            let (x, y) = (cx + m * rad * a.cos(), cy + rad * a.sin());
            if i == 0 {
                pb.move_to(x, y)
            } else {
                pb.line_to(x, y)
            }
        }
        let w = rad * 0.42;
        pb.move_to(cx + m * w, cy - rad - w);
        pb.line_to(cx, cy - rad);
        pb.line_to(cx + m * w, cy - rad + w);
        self.stroke(pix, ts, pb.finish(), c, 1.8);
    }

    fn backspace(&self, pix: &mut Pixmap, ts: Transform, cx: f32, cy: f32, s: f32, c: u32) {
        let h = s * 0.36;
        let mut pb = PathBuilder::new();
        pb.move_to(cx - s / 2.0, cy);
        pb.line_to(cx - s * 0.18, cy - h);
        pb.line_to(cx + s / 2.0, cy - h);
        pb.line_to(cx + s / 2.0, cy + h);
        pb.line_to(cx - s * 0.18, cy + h);
        pb.close();
        let (xc, x) = (cx + s * 0.14, s * 0.13);
        pb.move_to(xc - x, cy - x);
        pb.line_to(xc + x, cy + x);
        pb.move_to(xc + x, cy - x);
        pb.line_to(xc - x, cy + x);
        self.stroke(pix, ts, pb.finish(), c, 1.7);
    }

    fn enter(&self, pix: &mut Pixmap, ts: Transform, cx: f32, cy: f32, s: f32, c: u32) {
        let (l, r) = (cx - s / 2.0, cx + s / 2.0);
        let (by, ty) = (cy + s * 0.12, cy - s * 0.22);
        let mut pb = PathBuilder::new();
        pb.move_to(cx + s * 0.05, ty);
        pb.line_to(r, ty);
        pb.line_to(r, by);
        pb.line_to(l, by);
        pb.move_to(l + s * 0.2, by - s * 0.18);
        pb.line_to(l, by);
        pb.line_to(l + s * 0.2, by + s * 0.18);
        self.stroke(pix, ts, pb.finish(), c, 1.7);
    }

    #[allow(clippy::too_many_arguments)]
    fn shift_icon(&self, pix: &mut Pixmap, ts: Transform, cx: f32, cy: f32, s: f32, c: u32, st: u8) {
        let h = s / 2.0;
        let mut pb = PathBuilder::new();
        pb.move_to(cx, cy - h);
        pb.line_to(cx + h, cy);
        pb.line_to(cx + h * 0.45, cy);
        pb.line_to(cx + h * 0.45, cy + h * 0.6);
        pb.line_to(cx - h * 0.45, cy + h * 0.6);
        pb.line_to(cx - h * 0.45, cy);
        pb.line_to(cx - h, cy);
        pb.close();
        let p = pb.finish();
        if st > 0 {
            if let Some(p) = &p {
                pix.fill_path(p, &paint(c), FillRule::Winding, ts, None);
            }
        } else {
            self.stroke(pix, ts, p, c, 1.6);
        }
        if st == 2 {
            let mut pb = PathBuilder::new();
            pb.move_to(cx - h * 0.45, cy + h * 0.95);
            pb.line_to(cx + h * 0.45, cy + h * 0.95);
            self.stroke(pix, ts, pb.finish(), c, 1.6);
        }
    }

    fn emoji_icon(&self, pix: &mut Pixmap, ts: Transform, cx: f32, cy: f32, r: f32, c: u32) {
        self.stroke(pix, ts, PathBuilder::from_circle(cx, cy, r), c, 2.4);
        for ex in [cx - r * 0.3, cx + r * 0.3] {
            if let Some(p) = PathBuilder::from_oval(Rect::from_ltrb(ex - r * 0.12, cy - r * 0.48, ex + r * 0.12, cy - r * 0.08).unwrap()) {
                pix.fill_path(&p, &paint(c), FillRule::Winding, ts, None);
            }
        }
        // 口 (下半分の半円)
        let mut pb = PathBuilder::new();
        let (mr, mcy) = (r * 0.6, cy + r * 0.13);
        pb.move_to(cx - mr, mcy);
        for i in 0..=20 {
            let a = (180.0 * i as f32 / 20.0).to_radians();
            pb.line_to(cx - mr * a.cos(), mcy + mr * 0.82 * a.sin());
        }
        pb.close();
        if let Some(p) = pb.finish() {
            pix.fill_path(&p, &paint(c), FillRule::Winding, ts, None);
        }
    }

    fn clock_icon(&self, pix: &mut Pixmap, ts: Transform, cx: f32, cy: f32, r: f32, c: u32) {
        self.stroke(pix, ts, PathBuilder::from_circle(cx, cy, r), c, 1.8);
        let mut pb = PathBuilder::new();
        pb.move_to(cx, cy - r * 0.6);
        pb.line_to(cx, cy);
        pb.line_to(cx + r * 0.45, cy + r * 0.3);
        self.stroke(pix, ts, pb.finish(), c, 1.8);
    }

    /// ∨ (up = ∧)
    fn chevron(&self, pix: &mut Pixmap, ts: Transform, cx: f32, cy: f32, up: bool, c: u32) {
        let (w, h) = (8.0, 4.5 * if up { -1.0 } else { 1.0 });
        let mut pb = PathBuilder::new();
        pb.move_to(cx - w, cy - h);
        pb.line_to(cx, cy + h);
        pb.line_to(cx + w, cy - h);
        self.stroke(pix, ts, pb.finish(), c, 2.0);
    }
}

impl Ui {
    /// 確認用 (--render): キー idx を押して上へフリックした状態 (guide: 十字ガイド)
    pub fn debug_press(&mut self, idx: usize, guide: bool) {
        let Some(r) = self.rect_of(idx) else { return };
        self.pointer_down(1, r.cx(), r.cy());
        if guide {
            if let Some(t) = self.touch.as_mut() {
                t.guide = true;
            }
        }
        self.pointer_move(1, r.cx(), r.cy() - r.h());
    }
}

impl Ui {
    /// 確認用 (--render): 絵文字パネルを開く
    pub fn debug_open_emoji(&mut self) {
        self.open_emoji();
    }
}
