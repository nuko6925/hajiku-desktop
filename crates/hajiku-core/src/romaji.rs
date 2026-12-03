//! 物理キーボードのローマ字入力 (Microsoft IME / Google 日本語入力 と同じ綴りを受け付ける)

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

const TABLE: &[(&str, &str)] = &[
    ("a", "あ"),
    ("i", "い"),
    ("u", "う"),
    ("e", "え"),
    ("o", "お"),
    ("ka", "か"),
    ("ki", "き"),
    ("ku", "く"),
    ("ke", "け"),
    ("ko", "こ"),
    ("kya", "きゃ"),
    ("kyi", "きぃ"),
    ("kyu", "きゅ"),
    ("kye", "きぇ"),
    ("kyo", "きょ"),
    ("kwa", "くぁ"),
    ("qa", "くぁ"),
    ("qi", "くぃ"),
    ("qu", "く"),
    ("qe", "くぇ"),
    ("qo", "くぉ"),
    ("ca", "か"),
    ("ci", "し"),
    ("cu", "く"),
    ("ce", "せ"),
    ("co", "こ"),
    ("ga", "が"),
    ("gi", "ぎ"),
    ("gu", "ぐ"),
    ("ge", "げ"),
    ("go", "ご"),
    ("gya", "ぎゃ"),
    ("gyi", "ぎぃ"),
    ("gyu", "ぎゅ"),
    ("gye", "ぎぇ"),
    ("gyo", "ぎょ"),
    ("gwa", "ぐぁ"),
    ("sa", "さ"),
    ("si", "し"),
    ("shi", "し"),
    ("su", "す"),
    ("se", "せ"),
    ("so", "そ"),
    ("sya", "しゃ"),
    ("syi", "しぃ"),
    ("syu", "しゅ"),
    ("sye", "しぇ"),
    ("syo", "しょ"),
    ("sha", "しゃ"),
    ("shu", "しゅ"),
    ("she", "しぇ"),
    ("sho", "しょ"),
    ("swa", "すぁ"),
    ("za", "ざ"),
    ("zi", "じ"),
    ("zu", "ず"),
    ("ze", "ぜ"),
    ("zo", "ぞ"),
    ("zya", "じゃ"),
    ("zyi", "じぃ"),
    ("zyu", "じゅ"),
    ("zye", "じぇ"),
    ("zyo", "じょ"),
    ("ja", "じゃ"),
    ("ji", "じ"),
    ("ju", "じゅ"),
    ("je", "じぇ"),
    ("jo", "じょ"),
    ("jya", "じゃ"),
    ("jyi", "じぃ"),
    ("jyu", "じゅ"),
    ("jye", "じぇ"),
    ("jyo", "じょ"),
    ("ta", "た"),
    ("ti", "ち"),
    ("chi", "ち"),
    ("tu", "つ"),
    ("tsu", "つ"),
    ("te", "て"),
    ("to", "と"),
    ("tya", "ちゃ"),
    ("tyi", "ちぃ"),
    ("tyu", "ちゅ"),
    ("tye", "ちぇ"),
    ("tyo", "ちょ"),
    ("cha", "ちゃ"),
    ("chu", "ちゅ"),
    ("che", "ちぇ"),
    ("cho", "ちょ"),
    ("cya", "ちゃ"),
    ("cyi", "ちぃ"),
    ("cyu", "ちゅ"),
    ("cye", "ちぇ"),
    ("cyo", "ちょ"),
    ("tsa", "つぁ"),
    ("tsi", "つぃ"),
    ("tse", "つぇ"),
    ("tso", "つぉ"),
    ("tha", "てゃ"),
    ("thi", "てぃ"),
    ("thu", "てゅ"),
    ("the", "てぇ"),
    ("tho", "てょ"),
    ("twa", "とぁ"),
    ("twi", "とぃ"),
    ("twu", "とぅ"),
    ("twe", "とぇ"),
    ("two", "とぉ"),
    ("da", "だ"),
    ("di", "ぢ"),
    ("du", "づ"),
    ("de", "で"),
    ("do", "ど"),
    ("dya", "ぢゃ"),
    ("dyi", "ぢぃ"),
    ("dyu", "ぢゅ"),
    ("dye", "ぢぇ"),
    ("dyo", "ぢょ"),
    ("dha", "でゃ"),
    ("dhi", "でぃ"),
    ("dhu", "でゅ"),
    ("dhe", "でぇ"),
    ("dho", "でょ"),
    ("dwa", "どぁ"),
    ("dwi", "どぃ"),
    ("dwu", "どぅ"),
    ("dwe", "どぇ"),
    ("dwo", "どぉ"),
    ("na", "な"),
    ("ni", "に"),
    ("nu", "ぬ"),
    ("ne", "ね"),
    ("no", "の"),
    ("nya", "にゃ"),
    ("nyi", "にぃ"),
    ("nyu", "にゅ"),
    ("nye", "にぇ"),
    ("nyo", "にょ"),
    ("nn", "ん"),
    ("n'", "ん"),
    ("xn", "ん"),
    ("ha", "は"),
    ("hi", "ひ"),
    ("hu", "ふ"),
    ("fu", "ふ"),
    ("he", "へ"),
    ("ho", "ほ"),
    ("hya", "ひゃ"),
    ("hyi", "ひぃ"),
    ("hyu", "ひゅ"),
    ("hye", "ひぇ"),
    ("hyo", "ひょ"),
    ("fa", "ふぁ"),
    ("fi", "ふぃ"),
    ("fe", "ふぇ"),
    ("fo", "ふぉ"),
    ("fya", "ふゃ"),
    ("fyi", "ふぃ"),
    ("fyu", "ふゅ"),
    ("fye", "ふぇ"),
    ("fyo", "ふょ"),
    ("ba", "ば"),
    ("bi", "び"),
    ("bu", "ぶ"),
    ("be", "べ"),
    ("bo", "ぼ"),
    ("bya", "びゃ"),
    ("byi", "びぃ"),
    ("byu", "びゅ"),
    ("bye", "びぇ"),
    ("byo", "びょ"),
    ("va", "ゔぁ"),
    ("vi", "ゔぃ"),
    ("vu", "ゔ"),
    ("ve", "ゔぇ"),
    ("vo", "ゔぉ"),
    ("vya", "ゔゃ"),
    ("vyu", "ゔゅ"),
    ("vyo", "ゔょ"),
    ("pa", "ぱ"),
    ("pi", "ぴ"),
    ("pu", "ぷ"),
    ("pe", "ぺ"),
    ("po", "ぽ"),
    ("pya", "ぴゃ"),
    ("pyi", "ぴぃ"),
    ("pyu", "ぴゅ"),
    ("pye", "ぴぇ"),
    ("pyo", "ぴょ"),
    ("ma", "ま"),
    ("mi", "み"),
    ("mu", "む"),
    ("me", "め"),
    ("mo", "も"),
    ("mya", "みゃ"),
    ("myi", "みぃ"),
    ("myu", "みゅ"),
    ("mye", "みぇ"),
    ("myo", "みょ"),
    ("ya", "や"),
    ("yi", "い"),
    ("yu", "ゆ"),
    ("ye", "いぇ"),
    ("yo", "よ"),
    ("ra", "ら"),
    ("ri", "り"),
    ("ru", "る"),
    ("re", "れ"),
    ("ro", "ろ"),
    ("rya", "りゃ"),
    ("ryi", "りぃ"),
    ("ryu", "りゅ"),
    ("rye", "りぇ"),
    ("ryo", "りょ"),
    ("wa", "わ"),
    ("wi", "うぃ"),
    ("wu", "う"),
    ("we", "うぇ"),
    ("wo", "を"),
    ("wha", "うぁ"),
    ("whi", "うぃ"),
    ("whu", "う"),
    ("whe", "うぇ"),
    ("who", "うぉ"),
    ("wyi", "ゐ"),
    ("wye", "ゑ"),
    ("xa", "ぁ"),
    ("xi", "ぃ"),
    ("xu", "ぅ"),
    ("xe", "ぇ"),
    ("xo", "ぉ"),
    ("la", "ぁ"),
    ("li", "ぃ"),
    ("lu", "ぅ"),
    ("le", "ぇ"),
    ("lo", "ぉ"),
    ("xya", "ゃ"),
    ("xyu", "ゅ"),
    ("xyo", "ょ"),
    ("lya", "ゃ"),
    ("lyu", "ゅ"),
    ("lyo", "ょ"),
    ("xtu", "っ"),
    ("ltu", "っ"),
    ("xtsu", "っ"),
    ("ltsu", "っ"),
    ("xwa", "ゎ"),
    ("lwa", "ゎ"),
    ("xka", "ゕ"),
    ("lka", "ゕ"),
    ("xke", "ゖ"),
    ("lke", "ゖ"),
    // 記号
    ("-", "ー"),
    (",", "、"),
    (".", "。"),
    ("[", "「"),
    ("]", "」"),
    ("/", "・"),
    ("~", "〜"),
    ("!", "！"),
    ("?", "？"),
    ("(", "（"),
    (")", "）"),
    ("{", "｛"),
    ("}", "｝"),
    (":", "："),
    (";", "；"),
    ("z-", "〜"),
    ("z.", "…"),
    ("z,", "‥"),
    ("z/", "・"),
    ("z[", "『"),
    ("z]", "』"),
    ("zh", "←"),
    ("zj", "↓"),
    ("zk", "↑"),
    ("zl", "→"),
];

static MAP: LazyLock<HashMap<&'static str, &'static str>> =
    LazyLock::new(|| TABLE.iter().copied().collect());

/// 表の綴りの途中 (完全一致は含まない)
static PREFIXES: LazyLock<HashSet<String>> = LazyLock::new(|| {
    let mut s = HashSet::new();
    for (k, _) in TABLE {
        let v: Vec<char> = k.chars().collect();
        for i in 1..v.len() {
            s.insert(v[..i].iter().collect::<String>());
        }
    }
    s
});

/// 出力1つ: (確定したかな/文字, 元の打鍵)
pub type Emit = (String, String);

/// 未確定の打鍵 (pending) に1文字足す。確定した分を返す
pub fn feed(pending: &mut String, c: char) -> Vec<Emit> {
    let mut out = Vec::new();
    pending.push(c.to_ascii_lowercase());
    // 大文字は綴りの一部として扱う (Shift を押しっぱなしで打った時など)。元の打鍵は大文字のまま残す
    resolve(pending, &mut out, false);
    out
}

/// 綴りの途中のまま確定する時 (変換・カーソル移動)。n → ん、それ以外は英字のまま
pub fn flush(pending: &mut String) -> Vec<Emit> {
    let mut out = Vec::new();
    resolve(pending, &mut out, true);
    out
}

/// この文字はローマ字の綴り (または記号の表) に関わるか
pub fn accepts(pending: &str, c: char) -> bool {
    let c = c.to_ascii_lowercase();
    if c.is_ascii_lowercase() {
        return true;
    }
    let mut p = pending.to_owned();
    p.push(c);
    MAP.contains_key(p.as_str())
        || PREFIXES.contains(&p)
        || MAP.contains_key(c.to_string().as_str())
}

fn resolve(p: &mut String, out: &mut Vec<Emit>, finish: bool) {
    loop {
        if p.is_empty() {
            return;
        }
        if let Some(k) = MAP.get(p.as_str()) {
            if !PREFIXES.contains(p.as_str()) || finish {
                out.push((k.to_string(), std::mem::take(p)));
                return;
            }
        }
        if PREFIXES.contains(p.as_str()) && !finish {
            return; // 続きを待つ
        }
        let chars: Vec<char> = p.chars().collect();
        if chars.len() == 1 {
            // 表に無い1文字 (finish の n は ん)
            if chars[0] == 'n' {
                out.push(("ん".into(), std::mem::take(p)));
            } else {
                let s = std::mem::take(p);
                out.push((s.clone(), s));
            }
            return;
        }
        let (a, b) = (chars[0], chars[1]);
        if (a == b && a.is_ascii_lowercase() && !"aiueon".contains(a)) || (a == 't' && b == 'c') {
            // 子音の重ね → っ
            out.push(("っ".into(), a.to_string()));
        } else if a == 'n' && !"aiueoyn'".contains(b) {
            out.push(("ん".into(), "n".into()));
        } else {
            // 綴りにならない文字はそのまま
            out.push((a.to_string(), a.to_string()));
        }
        *p = chars[1..].iter().collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(s: &str) -> String {
        let mut p = String::new();
        let mut out = String::new();
        for c in s.chars() {
            for (k, _) in feed(&mut p, c) {
                out.push_str(&k);
            }
        }
        for (k, _) in flush(&mut p) {
            out.push_str(&k);
        }
        out
    }

    #[test]
    fn basic() {
        assert_eq!(run("konnnichiha"), "こんにちは");
        assert_eq!(run("kyouhaiitenkidesune."), "きょうはいいてんきですね。");
        assert_eq!(run("gakkou"), "がっこう");
        assert_eq!(run("shinbun"), "しんぶん");
        assert_eq!(run("kanji"), "かんじ");
        assert_eq!(run("hon'ya"), "ほんや");
        assert_eq!(run("ltsu"), "っ");
        assert_eq!(run("matcha"), "まっちゃ");
        assert_eq!(run("tyotto"), "ちょっと");
        assert_eq!(run("pa-thi-"), "ぱーてぃー");
        assert_eq!(run("z/"), "・");
        assert_eq!(run("k"), "k");
        assert_eq!(run("n"), "ん");
        assert_eq!(run("Tokyo"), "ときょ");
        assert_eq!(run("www"), "っっw");
    }
}
