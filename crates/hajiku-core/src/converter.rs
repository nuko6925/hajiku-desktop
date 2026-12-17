//! かな漢字変換。ラティスによる文全体の変換を先頭に、そのすぐ後ろに先頭文節の候補 (単語ごとに確定できるように)、
//! 続いて別案・予測・辞書候補の順で出す。Hajiku (Android) の Converter.kt の移植

use chrono::{Datelike, Duration, Local, NaiveDate};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::LazyLock;

use crate::dict::{placeholders, prefix_end, Dict};
use crate::kana::*;
use crate::lattice::{Lattice, Path as LPath};
use crate::learn::LearningStore;
use crate::userdict::UserDict;

/// reading_len: 確定時に未確定文字列の先頭から消費する文字数
/// learnable: 確定時に学習するか (日付など毎回変わる候補は false)
/// reading: 予測候補の本来の読み (学習時のキー)。None なら入力した読み
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub text: String,
    pub reading_len: usize,
    pub learnable: bool,
    pub reading: Option<String>,
}

impl Candidate {
    pub fn new(text: impl Into<String>, reading_len: usize) -> Candidate {
        Candidate {
            text: text.into(),
            reading_len,
            learnable: true,
            reading: None,
        }
    }
}

/// 文の後の学習で「前の語」として使う印 (。！？ をまとめる)
pub const SENTENCE_END: &str = "。";

/// 文の後の予測に出す接続詞 (話し言葉でよく使う順)
const CONJUNCTIONS: [&str; 12] = [
    "そして",
    "でも",
    "だから",
    "なので",
    "それで",
    "しかし",
    "ところで",
    "あと",
    "また",
    "それに",
    "つまり",
    "ちなみに",
];

const KAOMOJI: [&str; 13] = [
    "(^_^)",
    "(*^^*)",
    "(^^;",
    "(>_<)",
    "(T_T)",
    "(´・ω・`)",
    "(・∀・)",
    "m(_ _)m",
    "(；ω；)",
    "ヽ(・∀・)ノ",
    "(｀・ω・´)",
    "(￣▽￣)",
    "(＾ｖ＾)",
];

/// 記号の候補 (先頭は入力した記号そのもの)
static SYMBOLS: LazyLock<HashMap<&'static str, Vec<&'static str>>> = LazyLock::new(|| {
    let mut m: HashMap<&'static str, Vec<&'static str>> = HashMap::new();
    // 先に定義したグループが優先 (ー は 〜 側など)
    {
        let mut g = |v: &[&'static str]| {
            for &k in v {
                m.entry(k).or_insert_with(|| {
                    let mut l = vec![k];
                    l.extend(v.iter().copied().filter(|&x| x != k));
                    l
                });
            }
        };
        // かなモード
        g(&["、", "・", "，", ","]);
        g(&["。", "…", "．", ".", "‥"]);
        g(&["ー", "〜", "~", "～", "-", "—"]);
        g(&["…", "‥", "..."]);
        g(&["（", "(", "［", "【", "『", "「", "｛", "〔"]);
        g(&["）", ")", "］", "】", "』", "」", "｝", "〕"]);
        g(&["'", "’", "‘", "＇"]);
        g(&["\"", "”", "“", "＂"]);
        // 数字モード
        g(&["☆", "★", "✩", "✪", "✨", "⭐️", "🌟"]);
        g(&["♪", "♫", "♬", "🎵", "🎶"]);
        g(&["→", "←", "↑", "↓", "⇒", "⇔", "➡️"]);
        g(&["¥", "￥", "円"]);
        g(&["$", "＄", "ドル"]);
        g(&["€", "ユーロ"]);
        g(&["%", "％", "‰"]);
        g(&["°", "℃", "℉"]);
        g(&["#", "＃", "♯"]);
        g(&["○", "●", "◎", "◯", "⭕️"]);
        g(&["*", "＊", "※", "✳️"]);
        g(&["+", "＋", "±"]);
        g(&["×", "✕", "✖️"]);
        g(&["÷", "／"]);
        g(&["<", "＜", "≦", "≪", "〈", "«"]);
        g(&["=", "＝", "≠", "≒", "≡"]);
        g(&[">", "＞", "≧", "≫", "〉", "»"]);
        g(&[":", "：", "；", ";"]);
        g(&["々", "ヽ", "ゝ", "ゞ", "〃"]);
        g(&["^", "＾"]);
        g(&["|", "｜", "‖"]);
        g(&["\\", "＼"]);
        g(&["〜", "~", "～", "ー"]);
        g(&["(", "（", "[", "［", "{", "｛"]);
        g(&[")", "）", "]", "］", "}", "｝"]);
        g(&["-", "－", "ー", "—", "_"]);
        g(&["/", "／", "・"]);
        g(&[".", "．", "。", "…"]);
        g(&[",", "，", "、"]);
    }
    m.insert("！", vec!["！", "!", "❗️", "‼️", "⁉️", "❕"]);
    m.insert("？", vec!["？", "?", "❓", "⁉️", "❔", "⁇"]);
    m.insert("！！", vec!["！！", "‼️", "!!"]);
    m.insert("！？", vec!["！？", "⁉️", "!?"]);
    m.insert("？！", vec!["？！", "⁈", "?!"]);
    m.insert("!", vec!["!", "！", "❗️", "‼️", "⁉️", "❕"]);
    m.insert("?", vec!["?", "？", "❓", "⁉️", "❔"]);
    m
});

const PRED_MARGIN: i32 = 500;
const EMO_MAX: usize = 8;
/// 文全体の変換案の数
const NBEST: usize = 6;
/// 1 文節の別表記として出す別案の、1 番目の案とのコスト差の上限
const VARIANT_MARGIN: i32 = 2000;
const TYPO_MAX_COST: i32 = 7000;
/// 文全体の変換のすぐ後ろに並べる先頭文節の候補の数
const FIRST_SEG_TOP: usize = 5;

static TYPO_GROUP: LazyLock<HashMap<char, Vec<char>>> = LazyLock::new(|| {
    let mut m = HashMap::new();
    for g in [
        "あいうえおぁぃぅぇぉゔ",
        "かきくけこがぎぐげご",
        "さしすせそざじずぜぞ",
        "たちつてとっだぢづでど",
        "なにぬねの",
        "はひふへほばびぶべぼぱぴぷぺぽ",
        "まみむめも",
        "やゆよゃゅょ",
        "らりるれろ",
        "わをんゎー",
    ] {
        let v: Vec<char> = g.chars().collect();
        for &c in &v {
            m.insert(c, v.clone());
        }
    }
    m
});

struct Pred {
    reading: String,
    surface: String,
    cost: i32,
    lid: i32,
    rid: i32,
}

/// 辞書・学習・ユーザ辞書をまとめた変換エンジン。入力欄ごとの状態は Session が持つ
pub struct Converter {
    dict: Option<Dict>,
    lattice: Lattice,
    pub learn: LearningStore,
    pub user: UserDict,
}

/// 候補リストの組み立て (同じ表記は先に入れた方だけ)
struct Out {
    list: Vec<Candidate>,
    seen: HashSet<String>,
}

impl Out {
    fn new() -> Out {
        Out {
            list: Vec::new(),
            seen: HashSet::new(),
        }
    }
    fn add(&mut self, t: &str, len: usize) {
        self.add_full(t, len, true, None)
    }
    fn add_r(&mut self, t: &str, len: usize, r: &str) {
        self.add_full(t, len, true, Some(r.to_owned()))
    }
    fn add_full(&mut self, t: &str, len: usize, learnable: bool, r: Option<String>) {
        if !t.is_empty() && self.seen.insert(t.to_owned()) {
            self.list.push(Candidate {
                text: t.to_owned(),
                reading_len: len,
                learnable,
                reading: r,
            });
        }
    }
}

impl Converter {
    /// dict_dir: dict.db と conn.bin の場所。user_dir: learn.db / user.db (無ければ作る)。
    /// 辞書が開けなくても (学習・ユーザ辞書・かなのままの確定で) 動く。エラーは2つ目に返す
    pub fn open(dict_dir: &Path, user_dir: &Path) -> (Converter, Option<String>) {
        let _ = std::fs::create_dir_all(user_dir);
        let (dict, err) = match Dict::open(dict_dir) {
            Ok(d) => (Some(d), None),
            Err(e) => (None, Some(e)),
        };
        (
            Converter {
                dict,
                lattice: Lattice::new(),
                learn: LearningStore::open(user_dir),
                user: UserDict::open(user_dir),
            },
            err,
        )
    }

    /// 辞書なし・保存なし (テスト用)
    pub fn empty() -> Converter {
        Converter {
            dict: None,
            lattice: Lattice::new(),
            learn: LearningStore::memory(),
            user: UserDict::memory(),
        }
    }

    pub fn has_dict(&self) -> bool {
        self.dict.is_some()
    }

    /// prev_word: 直前の英単語 (英字入力中の候補を文脈で並べ替える。"how ar" → are)
    pub fn candidates(&mut self, reading: &str, prev_word: Option<&str>) -> Vec<Candidate> {
        if reading.is_empty() {
            return Vec::new();
        }
        let mut out = Out::new();
        let full = char_len(reading);

        if reading == "^_^" {
            for k in KAOMOJI {
                out.add(k, full);
            }
        }

        // 記号1つ (、。！ー☆ など) は異体字・絵文字を候補に
        if let Some(vs) = SYMBOLS.get(reading) {
            for s in self.learn.lookup(reading) {
                out.add(&s, full);
            }
            for s in vs {
                out.add(s, full);
            }
            return out.list;
        }

        if reading.chars().any(is_hiragana) {
            for s in self.learn.lookup(reading) {
                out.add(&s, full);
            }
            for s in self.user.lookup(reading) {
                out.add(&s, full);
            }
            let paths: Vec<LPath> = match &self.dict {
                Some(d) if full >= 2 => self.lattice.nbest(d, &self.user, reading, NBEST),
                _ => Vec::new(),
            };
            let path = paths.first();
            let preds = if full >= 2 {
                self.predict(reading)
            } else {
                Vec::new()
            };
            // 濁点などの付け忘れを許した予測 (ふらくし → フラグシップ)
            let fpreds = if full >= 3 {
                self.fuzzy_predict(reading)
            } else {
                Vec::new()
            };
            let ex = self.exact(reading);
            // 予測 (ありがと → ありがとう) が文全体の変換より自然ならそちらを先に。
            // ただし変換が読みどおりの辞書の語 (きゃっか → 却下、しょうひ → 消費) の時は、
            // よく使う別の語 (客観・商品) が先に来ないよう、変換のすぐ後ろにする
            let path_is_word = path.is_some_and(|p| {
                let t = p.surface();
                // 全部漢字の語だけ (読みをカタカナにしただけのもの・新シ のような形は除く)
                let kanji = |c: char| matches!(c, '\u{3400}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}' | '々');
                p.segments.len() == 1 && t.chars().all(kanji) && ex.contains(&t)
            });
            let mut pred_after_path = None;
            if let (Some(d), Some(path), Some(p0)) = (&self.dict, path, preds.first()) {
                if d.single_cost(p0.cost, p0.lid, p0.rid) + PRED_MARGIN < path.cost {
                    if path_is_word {
                        pred_after_path = Some(p0);
                    } else {
                        out.add_r(&p0.surface, full, &p0.reading);
                    }
                }
            }
            // 文全体の変換 (今日はいい天気)。複数文節の文は学習しない
            if let Some(p) = path {
                out.add_full(&p.surface(), full, p.segments.len() == 1, None);
                if let Some(p0) = pred_after_path {
                    out.add_r(&p0.surface, full, &p0.reading);
                }
                // 1 文節の活用形の別表記 (こない → 来ない、でない → 出ない、きた → 来た・着た)
                if p.segments.len() == 1 {
                    for v in self.same_tail_variants(p, &paths) {
                        out.add(&v, full);
                    }
                }
            }
            // 先頭文節の候補 (確定すると残りは未確定のまま続く)。
            // iOS と同じく長い文は単語ごとに確かめて確定できるよう、文全体の変換のすぐ後ろに上位を並べる
            let segs: &[crate::lattice::Segment] =
                path.map(|p| p.segments.as_slice()).unwrap_or(&[]);
            let mut first_seg: Vec<(String, usize)> = Vec::new();
            if segs.len() >= 2 {
                let s0 = &segs[0];
                let mut v = vec![s0.surface.clone()];
                for e in self.exact(&s0.head_reading).into_iter().take(12) {
                    v.push(e + &s0.tail);
                }
                v.extend(self.exact(&take_chars(reading, s0.len)));
                let mut seen = HashSet::new();
                for t in v {
                    if seen.insert(t.clone()) {
                        first_seg.push((t, s0.len));
                    }
                }
            }
            for (t, l) in first_seg.iter().take(FIRST_SEG_TOP) {
                out.add(t, *l);
            }
            // 文全体の別案 (一人で変える → 一人で帰る / 一人て変える …)。単語1つの時は辞書候補に任せる
            if path.map(|p| p.segments.len() >= 2).unwrap_or(false) {
                for p in paths.iter().skip(1) {
                    out.add_full(&p.surface(), full, false, None);
                }
            }
            // 普通の予測が無い時は、ゆるい予測を上の方に
            if preds.is_empty() {
                for p in fpreds.iter().take(3) {
                    out.add_r(&p.surface, full, &p.reading);
                }
            }
            if let Some(e) = ex.first() {
                out.add(e, full);
            }
            // 絵文字・顔文字 (すやぁ → ( ˘ω˘)ｽﾔｧ、ねこ → 🐱)。変換の上位の直後に
            let emo = self.emoji(reading);
            if !emo.is_empty() {
                for e in ex.iter().skip(1).take(2) {
                    out.add(e, full);
                }
                for e in &emo {
                    out.add(e, full);
                }
            }
            // 学習済みの予測 (例: きょう → 共有)
            for (r, s) in self.learn.predict(reading) {
                out.add_r(&s, full, &r);
            }
            for (r, s) in self.user.predict(reading) {
                out.add_r(&s, full, &r);
            }
            // 今日/昨日/明日: 先頭の変換候補の直後に日付 (iOS と同じ並び)
            let days = match reading {
                "きょう" => Some(0),
                "きのう" => Some(-1),
                "あした" | "あす" => Some(1),
                _ => None,
            };
            if let Some(d) = days {
                let date = Local::now().date_naive() + Duration::days(d);
                for t in date_candidates(date) {
                    out.add_full(&t, full, false, None);
                }
            }
            // Typo 補正: 辞書に該当も前方一致もない時だけ
            if full >= 3 && ex.is_empty() && preds.is_empty() {
                for (r, s) in self.typo(reading) {
                    out.add_r(&s, full, &r);
                }
            }
            // 先頭文節の残りの候補
            for (t, l) in first_seg.iter().skip(FIRST_SEG_TOP) {
                out.add(t, *l);
            }
            for e in &ex {
                out.add(e, full);
            }
            out.add(reading, full);
            out.add(&to_katakana(reading), full);
            if segs.len() < 2 {
                // 連接データが無い時の代替: 先頭からの最長一致
                for len in (1..full).rev() {
                    let seg = take_chars(reading, len);
                    let mut r = self.learn.lookup(&seg);
                    r.extend(self.exact(&seg));
                    if !r.is_empty() {
                        for t in r {
                            out.add(&t, len);
                        }
                        break;
                    }
                }
            }
            for p in &preds {
                out.add_r(&p.surface, full, &p.reading);
            }
            for p in &fpreds {
                out.add_r(&p.surface, full, &p.reading);
            }
            // 末尾に半角カタカナ (ｶﾀｶﾅ)
            out.add(&to_half_katakana(reading), full);
        } else {
            out.add(reading, full);
            if reading.chars().any(|c| c.is_ascii_alphabetic()) && reading.is_ascii() {
                // 入力の大文字小文字に合わせる: "Hel" → "Hello", "HEL" → "HELLO"
                let upper_all = full > 1 && !reading.chars().any(|c| c.is_ascii_lowercase());
                let cap = reading
                    .chars()
                    .next()
                    .map(|c| c.is_ascii_uppercase())
                    .unwrap_or(false);
                let case = |s: &str| -> String {
                    if upper_all {
                        s.to_uppercase()
                    } else if cap {
                        capitalize(s)
                    } else {
                        s.to_owned()
                    }
                };
                let lower = reading.to_lowercase();
                for s in self.learn.lookup(reading) {
                    out.add(&s, full);
                }
                for s in self.user.lookup(&lower) {
                    out.add(&s, full);
                }
                // 直前の単語に続きやすい語 (学習 → 例文の頻度)
                if let Some(prev) = prev_word {
                    let prev = prev.to_lowercase();
                    let mut v = self.learn.next_words(&prev, &lower);
                    v.extend(self.english_next(&prev, &lower, 3));
                    for w in v {
                        out.add_r(&case(&fix_i(&w)), full, &w);
                    }
                }
                // 先頭付近に 先頭大文字 / 全部大文字 / 全角
                out.add(&capitalize(reading), full);
                out.add(&reading.to_uppercase(), full);
                out.add(&to_full_width(reading), full);
                for (r, s) in self.learn.predict(&lower) {
                    out.add_r(&s, full, &r);
                }
                for (r, s) in self.user.predict(&lower) {
                    out.add_r(&s, full, &r);
                }
                for w in self.english(&lower) {
                    out.add_r(&case(&fix_i(&w)), full, &w);
                }
            }
            out.add(&to_full_width(reading), full);
        }
        out.list
    }

    pub fn learn(&self, reading: &str, surface: &str) {
        self.learn.record(reading, surface)
    }

    /// 次単語予測の学習 (prev → next)
    pub fn learn_next(&self, prev: &str, next: &str) {
        self.learn
            .record_next(&prev.to_lowercase(), &next.to_lowercase())
    }

    /// 読みに対応する絵文字と顔文字
    fn emoji(&self, r: &str) -> Vec<String> {
        let Some(d) = &self.dict else {
            return Vec::new();
        };
        let Ok(mut st) =
            d.db.prepare_cached("SELECT surface, kind FROM emo WHERE reading=? ORDER BY kind, ord")
        else {
            return Vec::new(); // 古い dict.db (emo テーブル無し) でも落ちない
        };
        let Ok(rows) = st.query_map([r], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        }) else {
            return Vec::new();
        };
        let (mut e, mut k) = (Vec::new(), Vec::new());
        for (s, kind) in rows.flatten() {
            if kind == 0 {
                if e.len() < EMO_MAX {
                    e.push(s)
                }
            } else if k.len() < EMO_MAX {
                k.push(s)
            }
        }
        e.extend(k);
        e
    }

    /// 表記ごとに最小コストで (同じ表記が品詞違いで複数行あるため)
    fn exact(&self, r: &str) -> Vec<String> {
        let Some(d) = &self.dict else {
            return Vec::new();
        };
        d.strings(
            "SELECT surface FROM dict WHERE reading=? AND surface<>reading GROUP BY surface ORDER BY MIN(cost) LIMIT 40",
            &[&r],
        )
    }

    /// 1 文節の別案のうち、付属語 (ない・た …) が同じで、先頭の語だけが同じ読みの別の語のもの
    fn same_tail_variants(&self, best: &LPath, paths: &[LPath]) -> Vec<String> {
        let b = &best.segments[0];
        if b.tail.is_empty() {
            return Vec::new();
        }
        let mut heads: Option<HashSet<String>> = None;
        let mut out = Vec::new();
        for p in paths.iter().skip(1) {
            if p.cost > best.cost + VARIANT_MARGIN || p.segments.len() != 1 {
                continue;
            }
            let s = &p.segments[0];
            if s.tail != b.tail || s.head_reading != b.head_reading {
                continue;
            }
            let hl = char_len(&s.surface).saturating_sub(char_len(&s.tail));
            let h = take_chars(&s.surface, hl);
            let ok = h == b.head_reading
                || heads
                    .get_or_insert_with(|| self.exact(&b.head_reading).into_iter().collect())
                    .contains(&h);
            if ok {
                out.push(p.surface());
            }
        }
        out
    }

    fn preds(&self, sql: &str, args: &[&dyn rusqlite::ToSql], limit: usize) -> Vec<Pred> {
        let Some(d) = &self.dict else {
            return Vec::new();
        };
        let Ok(mut st) = d.db.prepare(sql) else {
            return Vec::new();
        };
        let Ok(rows) = st.query_map(args, |r| {
            Ok(Pred {
                reading: r.get(0)?,
                surface: r.get(1)?,
                cost: r.get(2)?,
                lid: r.get(3)?,
                rid: r.get(4)?,
            })
        }) else {
            return Vec::new();
        };
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for p in rows.flatten() {
            if out.len() >= limit {
                break;
            }
            if seen.insert(p.surface.clone()) {
                out.push(p);
            }
        }
        out
    }

    fn predict(&self, r: &str) -> Vec<Pred> {
        let end = prefix_end(r);
        self.preds(
            "SELECT reading, surface, cost, lid, rid FROM dict WHERE reading>? AND reading<? ORDER BY cost LIMIT 30",
            &[&r, &end],
            15,
        )
    }

    /// ゆるい読みの前方一致 (読みが入力そのものから始まる語は通常の予測に任せる)
    fn fuzzy_predict(&self, r: &str) -> Vec<Pred> {
        let Some(d) = &self.dict else {
            return Vec::new();
        };
        let n = fuzzy_of(r);
        let end = prefix_end(&n);
        let reals: Vec<String> = d
            .strings(
                "SELECT reading FROM fuzzy WHERE nreading>=? AND nreading<? LIMIT 200",
                &[&n, &end],
            )
            .into_iter()
            .filter(|x| !x.starts_with(r))
            .collect();
        if reals.is_empty() {
            return Vec::new();
        }
        let sql = format!(
            "SELECT reading, surface, MIN(cost), lid, rid FROM dict WHERE reading IN ({}) GROUP BY surface ORDER BY 3 LIMIT 5",
            placeholders(reals.len())
        );
        let args: Vec<&dyn rusqlite::ToSql> =
            reals.iter().map(|s| s as &dyn rusqlite::ToSql).collect();
        self.preds(&sql, &args, 5)
    }

    /// フリックの打ち間違い補正: 同じキーの別の字・濁点/小文字の付け忘れを1文字だけ置換して
    /// 完全一致 / 前方一致を探す。(読み, 表記) を最大3件
    fn typo(&self, r: &str) -> Vec<(String, String)> {
        let Some(d) = &self.dict else {
            return Vec::new();
        };
        let chars: Vec<char> = r.chars().collect();
        let mut variants: Vec<String> = Vec::new();
        let mut vset = HashSet::new();
        for i in 0..chars.len() {
            let Some(g) = TYPO_GROUP.get(&chars[i]) else {
                continue;
            };
            for &c in g {
                if c != chars[i] {
                    let mut v = chars.clone();
                    v[i] = c;
                    let s: String = v.into_iter().collect();
                    if vset.insert(s.clone()) {
                        variants.push(s);
                    }
                }
            }
        }
        if variants.is_empty() {
            return Vec::new();
        }
        let mut hits: Vec<(String, String, i32)> = Vec::new();
        for chunk in variants.chunks(400) {
            let sql = format!(
                "SELECT reading, surface, MIN(cost) FROM dict WHERE reading IN ({}) GROUP BY reading, surface ORDER BY 3 LIMIT 3",
                placeholders(chunk.len())
            );
            if let Ok(mut st) = d.db.prepare(&sql) {
                if let Ok(rows) = st.query_map(rusqlite::params_from_iter(chunk.iter()), |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i32>(2)?,
                    ))
                }) {
                    hits.extend(rows.flatten());
                }
            }
        }
        if let Ok(mut st) = d
            .db
            .prepare_cached("SELECT reading, surface, cost FROM dict WHERE reading>? AND reading<? ORDER BY cost LIMIT 1")
        {
            for v in &variants {
                let end = prefix_end(v);
                if let Ok(h) = st.query_row(rusqlite::params![v, end], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, i32>(2)?))
                }) {
                    hits.push(h);
                }
            }
        }
        hits.retain(|h| h.2 <= TYPO_MAX_COST);
        hits.sort_by_key(|h| h.2);
        let mut seen = HashSet::new();
        hits.into_iter()
            .filter(|h| seen.insert(h.1.clone()))
            .take(3)
            .map(|h| (h.0, h.1))
            .collect()
    }

    /// 英語の次単語予測: prev の次に来やすい語。学習した組 (新しい順) → 例文の頻度順。表示用 (i → I)
    pub fn next_words(&self, prev: &str, limit: usize) -> Vec<String> {
        let p = prev.to_lowercase();
        let mut v = self.learn.next_words(&p, "");
        v.extend(self.english_next(&p, "", limit));
        let mut seen = HashSet::new();
        v.into_iter()
            .filter(|w| seen.insert(w.clone()))
            .take(limit)
            .map(|w| fix_i(&w))
            .collect()
    }

    /// 日本語の次単語予測: 確定した語 (よみ, 表記) の後に続きやすい語。
    /// 学習した組 (新しい順) → その語の品詞に続きやすい付属語 (「今日」→ は・の・も)
    pub fn next_japanese(
        &mut self,
        reading: Option<&str>,
        surface: &str,
        limit: usize,
    ) -> Vec<Candidate> {
        let mut out = Out::new();
        for w in self.learn.next_words(surface, "") {
            out.add_full(&w, 0, false, None);
        }
        let rid = self.rid_of(reading, surface);
        if let Some(d) = &self.dict {
            if rid >= 0 && !d.is_func(rid) {
                if let Ok(mut st) = d.db.prepare_cached(
                    "SELECT surface, reading FROM jnext WHERE rid=? ORDER BY score LIMIT ?",
                ) {
                    if let Ok(rows) = st.query_map(rusqlite::params![rid, limit as i64], |r| {
                        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                    }) {
                        for (s, r) in rows.flatten() {
                            out.add_full(&s, 0, false, Some(r));
                        }
                    }
                }
            }
        }
        out.list.truncate(limit);
        out.list
    }

    /// 文の後 (。！？) の予測: 学習した語 → 接続詞
    pub fn after_sentence(&self, limit: usize) -> Vec<Candidate> {
        let mut out = Out::new();
        for w in self.learn.next_words(SENTENCE_END, "") {
            out.add_full(&w, 0, false, None);
        }
        for w in CONJUNCTIONS {
            out.add_full(w, 0, false, None);
        }
        out.list.truncate(limit);
        out.list
    }

    /// 確定した語の右ID。辞書にそのままあれば自立語の項目を優先、なければ文変換の最後の語
    fn rid_of(&mut self, reading: Option<&str>, surface: &str) -> i32 {
        let Some(d) = &self.dict else { return -1 };
        let Some(reading) = reading.filter(|r| !r.is_empty() && char_len(r) <= 32) else {
            return -1;
        };
        let mut rids = Vec::new();
        if let Ok(mut st) = d.db.prepare_cached(
            "SELECT rid FROM dict WHERE reading=? AND surface=? ORDER BY cost LIMIT 8",
        ) {
            if let Ok(rows) = st.query_map([reading, surface], |r| r.get::<_, i32>(0)) {
                rids.extend(rows.flatten());
            }
        }
        if !rids.is_empty() {
            return rids
                .iter()
                .copied()
                .find(|&r| !d.is_func(r))
                .unwrap_or(rids[0]);
        }
        match self.lattice.best(d, &self.user, reading) {
            Some(p) if p.surface() == surface => p.last_rid,
            _ => -1,
        }
    }

    /// 例文の頻度表 (dict.db の en2) から prev の次に来る語。prefix で絞る
    fn english_next(&self, prev: &str, prefix: &str, limit: usize) -> Vec<String> {
        let Some(d) = &self.dict else {
            return Vec::new();
        };
        let end = prefix_end(prefix);
        let lim = limit as i64;
        d.strings(
            "SELECT next FROM en2 WHERE prev=? AND next>=? AND next<? ORDER BY cnt DESC LIMIT ?",
            &[&prev, &prefix, &end, &lim],
        )
    }

    fn english(&self, prefix: &str) -> Vec<String> {
        let Some(d) = &self.dict else {
            return Vec::new();
        };
        let end = prefix_end(prefix);
        d.strings(
            "SELECT word FROM en WHERE word>=? AND word<? ORDER BY freq DESC LIMIT 20",
            &[&prefix, &end],
        )
    }
}

/// i, i'm などは大文字 I
fn fix_i(w: &str) -> String {
    if w == "i" || w.starts_with("i'") {
        format!("I{}", &w[1..])
    } else {
        w.to_owned()
    }
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

const WEEK: [&str; 7] = ["月", "火", "水", "木", "金", "土", "日"];

pub fn date_candidates(d: NaiveDate) -> Vec<String> {
    let (y, m, day) = (d.year(), d.month(), d.day());
    let w = WEEK[d.weekday().num_days_from_monday() as usize];
    let mut list = vec![
        format!("{m}/{day}"),
        format!("{y:04}/{m:02}/{day:02}"),
        format!("{m}月{day}日 ({w})"),
        format!("{y}年{m}月{day}日"),
    ];
    // 和暦 (令和以降のみ)
    if d >= NaiveDate::from_ymd_opt(2019, 5, 1).unwrap() {
        let ry = y - 2018;
        list.push(format!("令和{ry}年{m}月{day}日"));
        list.push(format!("R{ry:02}/{m:02}/{day:02}"));
    }
    list.push(format!("{w}曜日"));
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        let d = NaiveDate::from_ymd_opt(2026, 12, 3).unwrap();
        assert_eq!(
            date_candidates(d),
            vec![
                "12/3",
                "2026/12/03",
                "12月3日 (木)",
                "2026年12月3日",
                "令和8年12月3日",
                "R08/12/03",
                "木曜日"
            ]
        );
    }

    #[test]
    fn no_dict() {
        let mut c = Converter::empty();
        let v = c.candidates("かな", None);
        assert!(v.iter().any(|x| x.text == "かな"));
        assert!(v.iter().any(|x| x.text == "カナ"));
        assert!(v.iter().any(|x| x.text == "ｶﾅ"));
        let v = c.candidates("。", None);
        assert_eq!(v[0].text, "。");
        assert_eq!(c.candidates("Hel", None)[0].text, "Hel");
    }
}
