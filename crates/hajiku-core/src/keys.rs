//! オンスクリーンキーボードの配列 (iOS と同じ 12 キーフリック 3 面 + QWERTY 3 面)。Hajiku (Android) の Keys.kt の移植

use std::sync::LazyLock;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mode {
    Kana = 0,
    Alpha = 1,
    Num = 2,
    /// QWERTY (iOS と同じく英字 / 数字 / 記号の3面)
    Qwerty = 3,
    QwertyNum = 4,
    QwertySym = 5,
}

impl Mode {
    pub fn is_qwerty(self) -> bool {
        matches!(self, Mode::Qwerty | Mode::QwertyNum | Mode::QwertySym)
    }
    pub fn from_i32(v: i32) -> Option<Mode> {
        Some(match v {
            0 => Mode::Kana,
            1 => Mode::Alpha,
            2 => Mode::Num,
            3 => Mode::Qwerty,
            4 => Mode::QwertyNum,
            5 => Mode::QwertySym,
            _ => return None,
        })
    }
    /// 横方向のマス数
    pub fn cols(self) -> u32 {
        if self.is_qwerty() {
            20
        } else {
            5
        }
    }
    pub fn rows(self) -> u32 {
        if self.is_qwerty() {
            4
        } else {
            5
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyType {
    Char = 0,
    CursorNext = 1,
    ToggleBack = 2,
    ToggleFwd = 3,
    Mode = 4,
    Delete = 5,
    Space = 6,
    Enter = 7,
    Modifier = 8,
    Case = 9,
    Emoji = 10,
    Shift = 11,
    /// デスクトップ版だけ: 12 キー ⇔ QWERTY の切り替え (iOS の地球儀キーの位置)
    Layout = 12,
}

/// フリック方向。flick 配列の添字に対応
pub mod dir {
    pub const C: usize = 0;
    pub const L: usize = 1;
    pub const U: usize = 2;
    pub const R: usize = 3;
    pub const D: usize = 4;
}

#[derive(Debug)]
pub struct Key {
    pub ty: KeyType,
    pub col: u32,
    pub row: u32,
    pub col_span: u32,
    pub row_span: u32,
    pub label: String,
    /// 数字モードのサブラベル (☆♪→ など)
    pub sub: Option<String>,
    /// [中央, 左, 上, 右, 下]
    pub flick: [Option<String>; 5],
    /// トグル入力の循環
    pub cycle: Vec<String>,
    pub target_mode: Option<Mode>,
    /// false: 連打しても循環せず毎回 cycle[0] を入力 (数字キー)
    pub toggle: bool,
}

impl Key {
    fn func(ty: KeyType, col: u32, row: u32) -> Key {
        Key {
            ty,
            col,
            row,
            col_span: 1,
            row_span: 1,
            label: String::new(),
            sub: None,
            flick: Default::default(),
            cycle: Vec::new(),
            target_mode: None,
            toggle: true,
        }
    }
    fn span(mut self, c: u32, r: u32) -> Key {
        self.col_span = c;
        self.row_span = r;
        self
    }
    fn label(mut self, l: &str) -> Key {
        self.label = l.into();
        self
    }
    fn target(mut self, m: Mode) -> Key {
        self.target_mode = Some(m);
        self
    }
    pub fn is_function(&self) -> bool {
        self.ty != KeyType::Char
    }
}

fn chars(s: &str) -> Vec<String> {
    s.chars().map(|c| c.to_string()).collect()
}

fn ch(
    col: u32,
    row: u32,
    label: &str,
    flick: &[Option<&str>],
    cycle: Option<Vec<String>>,
    sub: Option<&str>,
    toggle: bool,
) -> Key {
    let mut f: [Option<String>; 5] = Default::default();
    for (i, v) in flick.iter().enumerate().take(5) {
        f[i] = v.map(|s| s.to_owned());
    }
    let cycle = cycle.unwrap_or_else(|| flick.iter().flatten().map(|s| s.to_string()).collect());
    Key {
        ty: KeyType::Char,
        col,
        row,
        col_span: 1,
        row_span: 1,
        label: label.into(),
        sub: sub.map(Into::into),
        flick: f,
        cycle,
        target_mode: None,
        toggle,
    }
}

fn some(s: &str) -> Vec<Option<&str>> {
    // 1文字ずつ (char 境界で切る)
    s.char_indices()
        .map(|(i, c)| Some(&s[i..i + c.len_utf8()]))
        .collect()
}

/// 5方向すべて埋まるかな行
fn kana(col: u32, row: u32, five: &str, extra: &str) -> Key {
    let label: String = five.chars().take(1).collect();
    ch(
        col,
        row,
        &label,
        &some(five),
        Some(chars(&format!("{five}{extra}"))),
        None,
        true,
    )
}

fn common(left0: KeyType, mode_label: &str, target: Mode) -> Vec<Key> {
    vec![
        Key::func(left0, 0, 0),
        Key::func(KeyType::ToggleBack, 0, 1),
        Key::func(KeyType::Mode, 0, 2)
            .span(1, 2)
            .label(mode_label)
            .target(target),
        Key::func(KeyType::Delete, 4, 0),
        Key::func(KeyType::Space, 4, 1),
        Key::func(KeyType::Enter, 4, 2).span(1, 2),
        Key::func(KeyType::Emoji, 0, 4),
        Key::func(KeyType::Layout, 1, 4).label("QWERTY"),
    ]
}

static KANA: LazyLock<Vec<Key>> = LazyLock::new(|| {
    let mut v = common(KeyType::CursorNext, "ABC", Mode::Alpha);
    v.extend([
        kana(1, 0, "あいうえお", "ぁぃぅぇぉ"),
        kana(2, 0, "かきくけこ", ""),
        kana(3, 0, "さしすせそ", ""),
        kana(1, 1, "たちつてと", "っ"),
        kana(2, 1, "なにぬねの", ""),
        kana(3, 1, "はひふへほ", ""),
        kana(1, 2, "まみむめも", ""),
        ch(
            2,
            2,
            "や",
            &[Some("や"), Some("（"), Some("ゆ"), Some("）"), Some("よ")],
            Some(chars("やゆよゃゅょ")),
            None,
            true,
        ),
        kana(3, 2, "らりるれろ", ""),
        Key::func(KeyType::Modifier, 1, 3),
        ch(
            2,
            3,
            "わ_",
            &[Some("わ"), Some("を"), Some("ん"), Some("ー"), None],
            Some(chars("わをんゎー")),
            None,
            true,
        ),
        ch(
            3,
            3,
            "、。?!",
            &[Some("、"), Some("。"), Some("？"), Some("！"), None],
            Some(chars("、。？！…")),
            None,
            true,
        ),
    ]);
    v
});

static ALPHA: LazyLock<Vec<Key>> = LazyLock::new(|| {
    let mut v = common(KeyType::CursorNext, "☆123", Mode::Num);
    let a = |c, r, l: &str, s: &str| ch(c, r, l, &some(s), None, None, true);
    v.extend([
        a(1, 0, "@#/&_", "@#/&_"),
        a(2, 0, "ABC", "abc"),
        a(3, 0, "DEF", "def"),
        a(1, 1, "GHI", "ghi"),
        a(2, 1, "JKL", "jkl"),
        a(3, 1, "MNO", "mno"),
        a(1, 2, "PQRS", "pqrs"),
        a(2, 2, "TUV", "tuv"),
        a(3, 2, "WXYZ", "wxyz"),
        Key::func(KeyType::Case, 1, 3).label("a/A"),
        a(2, 3, "’”()", "'\"()"),
        a(3, 3, ".,?!", ".,?!"),
    ]);
    v
});

/// 数字キー: 連打で同じ数字が続く (iOS と同じ)。記号はフリックで
fn num(col: u32, row: u32, s: &str) -> Key {
    let first: String = s.chars().take(1).collect();
    let sub: String = s.chars().skip(1).collect();
    ch(col, row, &first, &some(s), None, Some(&sub), false)
}

static NUM: LazyLock<Vec<Key>> = LazyLock::new(|| {
    let mut v = common(KeyType::ToggleFwd, "あいう", Mode::Kana);
    v.extend([
        num(1, 0, "1☆♪→"),
        num(2, 0, "2¥$€"),
        num(3, 0, "3%°#"),
        num(1, 1, "4○*・"),
        num(2, 1, "5+×÷"),
        num(3, 1, "6<=>"),
        num(1, 2, "7「」:"),
        num(2, 2, "8〒々〆"),
        num(3, 2, "9^|\\"),
        ch(1, 3, "()[]", &some("()[]"), None, None, true),
        num(2, 3, "0〜…"),
        ch(3, 3, ".,-/", &some(".,-/"), None, None, true),
    ]);
    v
});

// ---- QWERTY (20 の半マス格子。文字キーは2マス幅、2段目は1マスずらす) ----

fn qkey(col: u32, row: u32, s: &str, span: u32) -> Key {
    let mut k = ch(
        col,
        row,
        s,
        &[Some(s)],
        Some(vec![s.to_owned()]),
        None,
        false,
    );
    k.col_span = span;
    k
}

fn qrow(row: u32, start: u32, cs: &str) -> Vec<Key> {
    cs.chars()
        .enumerate()
        .map(|(i, c)| qkey(start + i as u32 * 2, row, &c.to_string(), 2))
        .collect()
}

fn qbottom(mode_label: &str, target: Mode) -> Vec<Key> {
    vec![
        Key::func(KeyType::Mode, 0, 3)
            .span(3, 1)
            .label(mode_label)
            .target(target),
        Key::func(KeyType::Layout, 3, 3).span(2, 1).label("あ"),
        Key::func(KeyType::Space, 5, 3).span(10, 1),
        Key::func(KeyType::Enter, 15, 3).span(5, 1),
    ]
}

static QWERTY: LazyLock<Vec<Key>> = LazyLock::new(|| {
    let mut v = qrow(0, 0, "qwertyuiop");
    v.extend(qrow(1, 1, "asdfghjkl"));
    v.push(Key::func(KeyType::Shift, 0, 2).span(3, 1));
    v.push(Key::func(KeyType::Delete, 17, 2).span(3, 1));
    v.extend(qrow(2, 3, "zxcvbnm"));
    v.extend(qbottom("123", Mode::QwertyNum));
    v
});

/// 3段目の記号5つは中央寄せ
fn qpunct() -> Vec<Key> {
    qrow(2, 5, ".,?!'")
}

static QWERTY_NUM: LazyLock<Vec<Key>> = LazyLock::new(|| {
    let mut v = qrow(0, 0, "1234567890");
    v.extend(qrow(1, 0, "-/:;()¥&@\""));
    v.push(
        Key::func(KeyType::Mode, 0, 2)
            .span(3, 1)
            .label("#+=")
            .target(Mode::QwertySym),
    );
    v.push(Key::func(KeyType::Delete, 17, 2).span(3, 1));
    v.extend(qpunct());
    v.extend(qbottom("ABC", Mode::Qwerty));
    v
});

static QWERTY_SYM: LazyLock<Vec<Key>> = LazyLock::new(|| {
    let mut v = qrow(0, 0, "[]{}#%^*+=");
    v.extend(qrow(1, 0, "_\\|~<>$€£•"));
    v.push(
        Key::func(KeyType::Mode, 0, 2)
            .span(3, 1)
            .label("123")
            .target(Mode::QwertyNum),
    );
    v.push(Key::func(KeyType::Delete, 17, 2).span(3, 1));
    v.extend(qpunct());
    v.extend(qbottom("ABC", Mode::Qwerty));
    v
});

pub fn layout(mode: Mode) -> &'static [Key] {
    match mode {
        Mode::Kana => &KANA,
        Mode::Alpha => &ALPHA,
        Mode::Num => &NUM,
        Mode::Qwerty => &QWERTY,
        Mode::QwertyNum => &QWERTY_NUM,
        Mode::QwertySym => &QWERTY_SYM,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts() {
        let k = &layout(Mode::Kana)[8];
        assert_eq!(k.label, "あ");
        assert_eq!(k.flick[dir::U].as_deref(), Some("う"));
        assert_eq!(k.cycle.len(), 10);
        let n = layout(Mode::Num).iter().find(|k| k.label == "2").unwrap();
        assert!(!n.toggle);
        assert_eq!(n.sub.as_deref(), Some("¥$€"));
        assert_eq!(
            layout(Mode::Qwerty)
                .iter()
                .filter(|k| k.ty == KeyType::Char)
                .count(),
            26
        );
    }
}
