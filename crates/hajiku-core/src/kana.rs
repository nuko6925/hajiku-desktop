//! かな・全角半角の変換と、濁点・小書きを外した「ゆるい読み」。Hajiku (Android) の Converter.kt / Lattice.kt と同じ表

use std::collections::HashMap;
use std::sync::LazyLock;

pub fn is_hiragana(c: char) -> bool {
    ('ぁ'..='ゖ').contains(&c) || c == 'ー'
}

pub fn to_katakana(s: &str) -> String {
    s.chars()
        .map(|c| {
            if ('ぁ'..='ゖ').contains(&c) {
                char::from_u32(c as u32 + 0x60).unwrap_or(c)
            } else {
                c
            }
        })
        .collect()
}

pub fn to_hiragana(s: &str) -> String {
    s.chars()
        .map(|c| {
            if ('ァ'..='ヶ').contains(&c) {
                char::from_u32(c as u32 - 0x60).unwrap_or(c)
            } else {
                c
            }
        })
        .collect()
}

const FULL_KANA: &str = "ァアィイゥウェエォオカガキギクグケゲコゴサザシジスズセゼソゾタダチヂッツヅテデトドナニヌネノハバパヒビピフブプヘベペホボポマミムメモャヤュユョヨラリルレロヮワヰヱヲンヴヵヶー・「」、。";
const HALF_KANA: &[&str] = &[
    "ｧ", "ｱ", "ｨ", "ｲ", "ｩ", "ｳ", "ｪ", "ｴ", "ｫ", "ｵ", "ｶ", "ｶﾞ", "ｷ", "ｷﾞ", "ｸ", "ｸﾞ", "ｹ", "ｹﾞ", "ｺ",
    "ｺﾞ", "ｻ", "ｻﾞ", "ｼ", "ｼﾞ", "ｽ", "ｽﾞ", "ｾ", "ｾﾞ", "ｿ", "ｿﾞ", "ﾀ", "ﾀﾞ", "ﾁ", "ﾁﾞ", "ｯ", "ﾂ", "ﾂﾞ", "ﾃ",
    "ﾃﾞ", "ﾄ", "ﾄﾞ", "ﾅ", "ﾆ", "ﾇ", "ﾈ", "ﾉ", "ﾊ", "ﾊﾞ", "ﾊﾟ", "ﾋ", "ﾋﾞ", "ﾋﾟ", "ﾌ", "ﾌﾞ", "ﾌﾟ", "ﾍ", "ﾍﾞ",
    "ﾍﾟ", "ﾎ", "ﾎﾞ", "ﾎﾟ", "ﾏ", "ﾐ", "ﾑ", "ﾒ", "ﾓ", "ｬ", "ﾔ", "ｭ", "ﾕ", "ｮ", "ﾖ", "ﾗ", "ﾘ", "ﾙ", "ﾚ",
    "ﾛ", "ﾜ", "ﾜ", "ｲ", "ｴ", "ｦ", "ﾝ", "ｳﾞ", "ｶ", "ｹ", "ｰ", "･", "｢", "｣", "､", "｡",
];

static HALF_MAP: LazyLock<HashMap<char, &'static str>> =
    LazyLock::new(|| FULL_KANA.chars().zip(HALF_KANA.iter().copied()).collect());

/// ひらがな・カタカナ → 半角カタカナ (濁点は ﾞ ﾟ に分ける)
pub fn to_half_katakana(s: &str) -> String {
    let mut out = String::new();
    for c in to_katakana(s).chars() {
        match HALF_MAP.get(&c) {
            Some(h) => out.push_str(h),
            None => out.push(c),
        }
    }
    out
}

pub fn to_full_width(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '!'..='~' => char::from_u32(c as u32 + 0xFEE0).unwrap_or(c),
            ' ' => '　',
            _ => c,
        })
        .collect()
}

pub fn to_half_width(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '！'..='～' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
            '　' => ' ',
            _ => c,
        })
        .collect()
}

const FUZZY_FROM: &str = "がぎぐげござじずぜぞだぢづでどばびぶべぼぱぴぷぺぽゔぁぃぅぇぉっゃゅょゎ";
const FUZZY_TO: &str = "かきくけこさしすせそたちつてとはひふへほはひふへほうあいうえおつやゆよわ";

static FUZZY_MAP: LazyLock<HashMap<char, char>> =
    LazyLock::new(|| FUZZY_FROM.chars().zip(FUZZY_TO.chars()).collect());

/// 同じゆるい読みになる別の文字 (て → で、か → が、は → ば・ぱ)
static FUZZY_GROUPS: LazyLock<HashMap<char, Vec<char>>> = LazyLock::new(|| {
    let all: Vec<char> = {
        let mut v: Vec<char> = FUZZY_FROM.chars().chain(FUZZY_TO.chars()).collect();
        v.sort();
        v.dedup();
        v
    };
    let norm = |c: char| *FUZZY_MAP.get(&c).unwrap_or(&c);
    all.iter()
        .map(|&c| {
            (
                c,
                all.iter()
                    .copied()
                    .filter(|&o| o != c && norm(o) == norm(c))
                    .collect(),
            )
        })
        .collect()
});

/// 濁点・半濁点・小書きを外した「ゆるい読み」。tools/build_dict.py の FUZZY と同じ表
pub fn fuzzy_of(s: &str) -> String {
    s.chars()
        .map(|c| *FUZZY_MAP.get(&c).unwrap_or(&c))
        .collect()
}

pub fn fuzzy_variants(c: char) -> &'static [char] {
    FUZZY_GROUPS.get(&c).map(|v| v.as_slice()).unwrap_or(&[])
}

/// 小゛゜キーの循環
static MODIFIER_MAP: LazyLock<HashMap<char, char>> = LazyLock::new(|| {
    let cycles = [
        "あぁ",
        "いぃ",
        "うぅゔ",
        "えぇ",
        "おぉ",
        "かが",
        "きぎ",
        "くぐ",
        "けげ",
        "こご",
        "さざ",
        "しじ",
        "すず",
        "せぜ",
        "そぞ",
        "ただ",
        "ちぢ",
        "つっづ",
        "てで",
        "とど",
        "はばぱ",
        "ひびぴ",
        "ふぶぷ",
        "へべぺ",
        "ほぼぽ",
        "やゃ",
        "ゆゅ",
        "よょ",
        "わゎ",
    ];
    let mut m = HashMap::new();
    for c in cycles {
        let v: Vec<char> = c.chars().collect();
        for i in 0..v.len() {
            m.insert(v[i], v[(i + 1) % v.len()]);
        }
    }
    m
});

pub fn kana_modifier_next(c: char) -> Option<char> {
    MODIFIER_MAP.get(&c).copied()
}

/// 文字列の先頭 n 文字 (char 単位)
pub fn take_chars(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

pub fn skip_chars(s: &str, n: usize) -> String {
    s.chars().skip(n).collect()
}

pub fn char_len(s: &str) -> usize {
    s.chars().count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversions() {
        assert_eq!(to_katakana("ひらがなー"), "ヒラガナー");
        assert_eq!(to_hiragana("カタカナ"), "かたかな");
        assert_eq!(to_half_katakana("がっこう"), "ｶﾞｯｺｳ");
        assert_eq!(to_full_width("Ab1 !"), "Ａｂ１　！");
        assert_eq!(to_half_width("Ａｂ１　！"), "Ab1 !");
        assert_eq!(fuzzy_of("ふらぐしっぷ"), "ふらくしつふ");
        assert!(fuzzy_variants('て').contains(&'で'));
        assert_eq!(kana_modifier_next('つ'), Some('っ'));
        assert_eq!(kana_modifier_next('っ'), Some('づ'));
    }
}
