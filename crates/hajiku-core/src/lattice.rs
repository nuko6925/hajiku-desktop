//! Mozc 辞書 + 連接コスト行列による最小コスト経路探索 (Viterbi) と N-best (A*)。
//! Hajiku (Android) の Lattice.kt の移植

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};

use crate::dict::{placeholders, Dict};
use crate::kana::{fuzzy_of, fuzzy_variants};
use crate::userdict::UserDict;

/// 文節: 先頭の自立語 (head) + 付属語 (tail)。start / len は文字数
#[derive(Clone, Debug)]
pub struct Segment {
    pub start: usize,
    pub len: usize,
    pub surface: String,
    pub head_reading: String,
    pub tail: String,
}

/// last_rid: 最後の語の右ID (次単語予測に使う)
#[derive(Clone, Debug)]
pub struct Path {
    pub segments: Vec<Segment>,
    pub cost: i32,
    pub last_rid: i32,
}

impl Path {
    pub fn surface(&self) -> String {
        self.segments.iter().map(|s| s.surface.as_str()).collect()
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Word {
    pub surface: String,
    pub cost: i32,
    pub lid: i32,
    pub rid: i32,
}

/// f: 文頭からこの語の終わりまでの最小コスト。start = -1 は文頭
struct Node {
    f: i32,
    rid: i32,
    lid: i32,
    cost: i32,
    start: i32,
    reading: String,
    surface: String,
}

/// 後ろ向き探索の途中状態: node から文末までの確定済みコスト g と、その後ろの語
struct Partial {
    end: usize,
    idx: usize,
    g: i32,
    tail: Option<usize>,
}

const MAX_INPUT: usize = 48;
const MAX_POPS: usize = 4000;
const MAX_WORD: usize = 16;
const UNK_COST: i32 = 10000;
/// 名詞,一般
const UNK_ID: i32 = 1851;
const USER_COST: i32 = 2000;
const FUZZY_PENALTY: i32 = 2500;
const CACHE_MAX: usize = 8192;

pub struct Lattice {
    /// 読み → 単語 ((lid, rid) ごとに最小コストの1語)
    cache: HashMap<String, Vec<Word>>,
    user_version: u64,
}

impl Default for Lattice {
    fn default() -> Self {
        Self::new()
    }
}

impl Lattice {
    pub fn new() -> Lattice {
        Lattice {
            cache: HashMap::new(),
            user_version: u64::MAX,
        }
    }

    pub fn best(&mut self, dict: &Dict, user: &UserDict, s: &str) -> Option<Path> {
        self.nbest(dict, user, s, 1).into_iter().next()
    }

    /// 文全体の変換を上位 n 案 (表記が異なるもの)。
    /// 前向き Viterbi で各語までの最小コストを求め、文末から A* で後ろ向きに展開する
    pub fn nbest(&mut self, dict: &Dict, user: &UserDict, s: &str, n: usize) -> Vec<Path> {
        let chars: Vec<char> = s.chars().collect();
        let len = chars.len();
        if len == 0 || len > MAX_INPUT || n == 0 {
            return Vec::new();
        }
        self.fetch(dict, user, &chars);
        let mut ends: Vec<Vec<Node>> = (0..=len).map(|_| Vec::new()).collect();
        ends[0].push(Node {
            f: 0,
            rid: 0,
            lid: 0,
            cost: 0,
            start: -1,
            reading: String::new(),
            surface: String::new(),
        });
        let empty: Vec<Word> = Vec::new();
        for i in 0..len {
            if ends[i].is_empty() {
                continue;
            }
            for j in (i + 1)..=len.min(i + MAX_WORD) {
                let r: String = chars[i..j].iter().collect();
                let ws = self.cache.get(&r).unwrap_or(&empty);
                let unk;
                let extra: &[Word] = if j == i + 1 {
                    unk = [Word {
                        surface: r.clone(),
                        cost: UNK_COST,
                        lid: UNK_ID,
                        rid: UNK_ID,
                    }];
                    &unk
                } else {
                    &[]
                };
                let mut new_nodes = Vec::new();
                for w in ws.iter().chain(extra.iter()) {
                    let mut best = i32::MAX;
                    for p in &ends[i] {
                        let t = p.f.saturating_add(dict.conn_cost(p.rid, w.lid));
                        if t < best {
                            best = t;
                        }
                    }
                    new_nodes.push(Node {
                        f: best.saturating_add(w.cost),
                        rid: w.rid,
                        lid: w.lid,
                        cost: w.cost,
                        start: i as i32,
                        reading: r.clone(),
                        surface: w.surface.clone(),
                    });
                }
                ends[j].extend(new_nodes);
            }
        }

        let mut arena: Vec<Partial> = Vec::new();
        // (priority, 追加順) の小さい順
        let mut heap: BinaryHeap<Reverse<(i32, usize)>> = BinaryHeap::new();
        for (idx, p) in ends[len].iter().enumerate() {
            let g = dict.conn_cost(p.rid, 0);
            arena.push(Partial {
                end: len,
                idx,
                g,
                tail: None,
            });
            heap.push(Reverse((p.f.saturating_add(g), arena.len() - 1)));
        }
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let mut pops = 0;
        while let Some(Reverse((_, pi))) = heap.pop() {
            if out.len() >= n || pops >= MAX_POPS {
                break;
            }
            pops += 1;
            let (end, idx, g) = (arena[pi].end, arena[pi].idx, arena[pi].g);
            let node = &ends[end][idx];
            if node.start < 0 {
                // 文頭に着いた = 1案完成
                let mut words: Vec<&Node> = Vec::new();
                let mut t = arena[pi].tail;
                while let Some(ti) = t {
                    words.push(&ends[arena[ti].end][arena[ti].idx]);
                    t = arena[ti].tail;
                }
                let path = Path {
                    segments: group(dict, &words),
                    cost: g,
                    last_rid: words.last().map(|w| w.rid).unwrap_or(-1),
                };
                if seen.insert(path.surface()) {
                    out.push(path);
                }
                continue;
            }
            let st = node.start as usize;
            let (ncost, nlid) = (node.cost, node.lid);
            for (pidx, p) in ends[st].iter().enumerate() {
                let g2 = g
                    .saturating_add(ncost)
                    .saturating_add(dict.conn_cost(p.rid, nlid));
                arena.push(Partial {
                    end: st,
                    idx: pidx,
                    g: g2,
                    tail: Some(pi),
                });
                heap.push(Reverse((p.f.saturating_add(g2), arena.len() - 1)));
            }
        }
        out
    }

    /// s の全部分文字列の単語をまとめて取得 (キャッシュにないものだけ)
    fn fetch(&mut self, dict: &Dict, user: &UserDict, s: &[char]) {
        // ユーザ辞書が変わったらキャッシュを捨てる
        let v = user.version();
        if v != self.user_version {
            self.cache.clear();
            self.user_version = v;
        }
        if self.cache.len() > CACHE_MAX {
            self.cache.clear();
        }
        let mut need: Vec<String> = Vec::new();
        let mut need_set = HashSet::new();
        for i in 0..s.len() {
            for j in (i + 1)..=s.len().min(i + MAX_WORD) {
                let r: String = s[i..j].iter().collect();
                if !self.cache.contains_key(&r) && need_set.insert(r.clone()) {
                    need.push(r);
                }
            }
        }
        for chunk in need.chunks(400) {
            let found = lookup(dict, chunk);
            // ゆるい読み: 濁点・半濁点・小書きの付け忘れ (ふらくしっふ → フラグシップ)
            let fz = fuzzy_readings(dict, chunk);
            // 1文字は助詞・助動詞に限って (ひとりてかえる → 一人で帰る、ねこかすき → 猫が好き)
            let mut one: HashMap<&str, Vec<String>> = HashMap::new();
            for r in chunk {
                let mut it = r.chars();
                if let (Some(c), None) = (it.next(), it.next()) {
                    let vs: Vec<String> = fuzzy_variants(c).iter().map(|c| c.to_string()).collect();
                    if !vs.is_empty() {
                        one.insert(r.as_str(), vs);
                    }
                }
            }
            let mut fz_list: Vec<String> = fz
                .values()
                .flatten()
                .cloned()
                .chain(one.values().flatten().cloned())
                .collect();
            fz_list.sort();
            fz_list.dedup();
            let fz_words = if fz_list.is_empty() {
                HashMap::new()
            } else {
                lookup(dict, &fz_list)
            };
            // ユーザ辞書の語は 名詞,一般 として低めのコストで混ぜる
            let u = user.lookup_many(chunk);
            for r in chunk {
                let mut ws = Vec::new();
                if let Some(us) = u.get(r) {
                    for s in us {
                        ws.push(Word {
                            surface: s.clone(),
                            cost: USER_COST,
                            lid: UNK_ID,
                            rid: UNK_ID,
                        });
                    }
                }
                if let Some(m) = found.get(r) {
                    ws.extend(m.values().cloned());
                }
                if let Some(reals) = fz.get(r) {
                    for real in reals {
                        // 違う文字の数だけ割増し (正しく打った語には勝たない)
                        let diff =
                            r.chars().zip(real.chars()).filter(|(a, b)| a != b).count() as i32;
                        let pen = FUZZY_PENALTY * diff;
                        if let Some(m) = fz_words.get(real) {
                            for w in m.values() {
                                ws.push(Word {
                                    cost: w.cost + pen,
                                    ..w.clone()
                                });
                            }
                        }
                    }
                }
                if let Some(vs) = one.get(r.as_str()) {
                    for v in vs {
                        if let Some(m) = fz_words.get(v) {
                            for w in m.values() {
                                if dict.is_func(w.lid) {
                                    ws.push(Word {
                                        cost: w.cost + FUZZY_PENALTY,
                                        ..w.clone()
                                    });
                                }
                            }
                        }
                    }
                }
                self.cache.insert(r.clone(), ws);
            }
        }
    }
}

/// 付属語を前の文節にまとめる
fn group(dict: &Dict, words: &[&Node]) -> Vec<Segment> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i < words.len() {
        let head = words[i];
        let mut j = i + 1;
        while j < words.len() && dict.is_func(words[j].lid) {
            j += 1;
        }
        let part = &words[i..j];
        let l: usize = part.iter().map(|w| w.reading.chars().count()).sum();
        out.push(Segment {
            start,
            len: l,
            surface: part.iter().map(|w| w.surface.as_str()).collect(),
            head_reading: head.reading.clone(),
            tail: part[1..].iter().map(|w| w.surface.as_str()).collect(),
        });
        start += l;
        i = j;
    }
    out
}

/// 読み → ((lid, rid) ごとに最小コストの語)
fn lookup(dict: &Dict, readings: &[String]) -> HashMap<String, HashMap<(i32, i32), Word>> {
    let mut found: HashMap<String, HashMap<(i32, i32), Word>> = HashMap::new();
    for chunk in readings.chunks(400) {
        let sql = format!(
            "SELECT reading, surface, cost, lid, rid FROM dict WHERE reading IN ({})",
            placeholders(chunk.len())
        );
        let Ok(mut st) = dict.db.prepare(&sql) else {
            continue;
        };
        let Ok(rows) = st.query_map(rusqlite::params_from_iter(chunk.iter()), |r| {
            Ok((
                r.get::<_, String>(0)?,
                Word {
                    surface: r.get(1)?,
                    cost: r.get(2)?,
                    lid: r.get(3)?,
                    rid: r.get(4)?,
                },
            ))
        }) else {
            continue;
        };
        for (r, w) in rows.flatten() {
            let m = found.entry(r).or_default();
            let key = (w.lid, w.rid);
            match m.get(&key) {
                Some(old) if old.cost <= w.cost => {}
                _ => {
                    m.insert(key, w);
                }
            }
        }
    }
    found
}

/// 入力した読み → 同じゆるい読みを持つ本来の読み (2文字以上、自分自身は除く)
fn fuzzy_readings(dict: &Dict, readings: &[String]) -> HashMap<String, Vec<String>> {
    let mut by_norm: HashMap<String, Vec<&String>> = HashMap::new();
    for r in readings {
        if r.chars().count() >= 2 {
            by_norm.entry(fuzzy_of(r)).or_default().push(r);
        }
    }
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    if by_norm.is_empty() {
        return out;
    }
    let keys: Vec<String> = by_norm.keys().cloned().collect();
    for chunk in keys.chunks(400) {
        let sql = format!(
            "SELECT nreading, reading FROM fuzzy WHERE nreading IN ({})",
            placeholders(chunk.len())
        );
        let Ok(mut st) = dict.db.prepare(&sql) else {
            return out;
        };
        let Ok(rows) = st.query_map(rusqlite::params_from_iter(chunk.iter()), |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        }) else {
            return out;
        };
        for (nr, real) in rows.flatten() {
            if let Some(rs) = by_norm.get(&nr) {
                for r in rs {
                    if **r != real {
                        out.entry((*r).clone()).or_default().push(real.clone());
                    }
                }
            }
        }
    }
    out
}
