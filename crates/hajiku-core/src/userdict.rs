//! ユーザ辞書 (user.db: よみ → 単語) と、その書き出し・読み込み。
//! スキーマと読み込める形式は Hajiku (Android) の UserDict.kt と同じ

use rusqlite::{params, Connection};
use std::cell::Cell;
use std::collections::HashMap;
use std::path::Path;

use crate::dict::{placeholders, prefix_end};
use crate::kana::is_hiragana;

#[derive(Clone, Debug, PartialEq)]
pub struct UserWord {
    pub id: i64,
    pub reading: String,
    pub surface: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ImportResult {
    pub added: usize,
    pub duplicate: usize,
    pub invalid: usize,
}

pub struct UserDict {
    db: Option<Connection>,
    /// 自分で変更した回数
    local: Cell<u64>,
}

impl UserDict {
    pub fn open(dir: &Path) -> UserDict {
        let db = Connection::open(dir.join("user.db")).ok().and_then(|db| {
            db.execute_batch(
                "PRAGMA journal_mode=WAL;
                 CREATE TABLE IF NOT EXISTS words(
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    reading TEXT NOT NULL, surface TEXT NOT NULL,
                    UNIQUE(reading, surface));
                 CREATE INDEX IF NOT EXISTS words_reading ON words(reading);",
            )
            .ok()?;
            let _ = db.busy_timeout(std::time::Duration::from_millis(500));
            Some(db)
        });
        UserDict {
            db,
            local: Cell::new(0),
        }
    }

    pub fn memory() -> UserDict {
        UserDict { db: Connection::open_in_memory().ok().and_then(|db| {
            db.execute_batch(
                "CREATE TABLE words(id INTEGER PRIMARY KEY AUTOINCREMENT, reading TEXT NOT NULL, surface TEXT NOT NULL, UNIQUE(reading, surface));",
            ).ok()?;
            Some(db)
        }), local: Cell::new(0) }
    }

    /// 変更のたびに変わる値。別プロセス (設定画面) の変更も PRAGMA data_version で拾う。変換側のキャッシュ破棄に使う
    pub fn version(&self) -> u64 {
        let ext = self
            .db
            .as_ref()
            .and_then(|db| {
                db.query_row("PRAGMA data_version", [], |r| r.get::<_, i64>(0))
                    .ok()
            })
            .unwrap_or(0) as u64;
        (ext << 32) ^ self.local.get()
    }

    fn bump(&self) {
        self.local.set(self.local.get() + 1);
    }

    pub fn all(&self) -> Vec<UserWord> {
        let Some(db) = &self.db else {
            return Vec::new();
        };
        let Ok(mut st) =
            db.prepare("SELECT id, reading, surface FROM words ORDER BY reading, surface")
        else {
            return Vec::new();
        };
        let Ok(rows) = st.query_map([], |r| {
            Ok(UserWord {
                id: r.get(0)?,
                reading: r.get(1)?,
                surface: r.get(2)?,
            })
        }) else {
            return Vec::new();
        };
        rows.flatten().collect()
    }

    /// 読みの完全一致
    pub fn lookup(&self, reading: &str) -> Vec<String> {
        let Some(db) = &self.db else {
            return Vec::new();
        };
        let Ok(mut st) = db.prepare_cached("SELECT surface FROM words WHERE reading=? ORDER BY id")
        else {
            return Vec::new();
        };
        let Ok(rows) = st.query_map([reading], |r| r.get::<_, String>(0)) else {
            return Vec::new();
        };
        rows.flatten().collect()
    }

    /// 複数の読みをまとめて (Lattice 用)
    pub fn lookup_many(&self, readings: &[String]) -> HashMap<String, Vec<String>> {
        let mut out: HashMap<String, Vec<String>> = HashMap::new();
        let Some(db) = &self.db else { return out };
        for chunk in readings.chunks(400) {
            let sql = format!(
                "SELECT reading, surface FROM words WHERE reading IN ({})",
                placeholders(chunk.len())
            );
            let Ok(mut st) = db.prepare(&sql) else {
                continue;
            };
            let Ok(rows) = st.query_map(rusqlite::params_from_iter(chunk.iter()), |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            }) else {
                continue;
            };
            for (r, s) in rows.flatten() {
                out.entry(r).or_default().push(s);
            }
        }
        out
    }

    /// 読みが prefix で始まる (prefix 自身は除く) 語。(読み, 単語)
    pub fn predict(&self, prefix: &str) -> Vec<(String, String)> {
        let Some(db) = &self.db else {
            return Vec::new();
        };
        let end = prefix_end(prefix);
        let Ok(mut st) = db.prepare_cached(
            "SELECT reading, surface FROM words WHERE reading>? AND reading<? ORDER BY length(reading), id LIMIT 5",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = st.query_map(params![prefix, end], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        }) else {
            return Vec::new();
        };
        rows.flatten().collect()
    }

    /// false: 同じ組み合わせが既にある / よみが不正
    pub fn add(&self, reading: &str, surface: &str) -> bool {
        let Some(db) = &self.db else { return false };
        let surface = surface.trim();
        if surface.is_empty() || !is_valid_reading(reading) {
            return false;
        }
        let ok = db
            .execute(
                "INSERT OR IGNORE INTO words(reading, surface) VALUES(?,?)",
                params![normalize(reading), surface],
            )
            .map(|n| n > 0)
            .unwrap_or(false);
        if ok {
            self.bump();
        }
        ok
    }

    pub fn update(&self, id: i64, reading: &str, surface: &str) -> bool {
        let Some(db) = &self.db else { return false };
        let ok = db
            .execute(
                "UPDATE words SET reading=?, surface=? WHERE id=?",
                params![normalize(reading), surface.trim(), id],
            )
            .map(|n| n > 0)
            .unwrap_or(false);
        if ok {
            self.bump();
        }
        ok
    }

    pub fn delete(&self, id: i64) {
        if let Some(db) = &self.db {
            let _ = db.execute("DELETE FROM words WHERE id=?", [id]);
            self.bump();
        }
    }

    /// まとめて追加 (読み込み用)。同じ よみ+単語 は飛ばす。よみが不正な行は数えて飛ばす
    pub fn add_all(&self, words: &[(String, String)]) -> ImportResult {
        let mut res = ImportResult::default();
        let Some(db) = &self.db else { return res };
        let _ = db.execute_batch("BEGIN");
        for (r, s) in words {
            let surface = s.trim();
            if surface.is_empty() || !is_valid_reading(r) {
                res.invalid += 1;
                continue;
            }
            let ok = db
                .execute(
                    "INSERT OR IGNORE INTO words(reading, surface) VALUES(?,?)",
                    params![normalize(r), surface],
                )
                .map(|n| n > 0)
                .unwrap_or(false);
            if ok {
                res.added += 1
            } else {
                res.duplicate += 1
            }
        }
        let _ = db.execute_batch("COMMIT");
        if res.added > 0 {
            self.bump();
        }
        res
    }
}

/// よみ: 前後の空白を除き、カタカナはひらがなに、英字は小文字に
pub fn normalize(r: &str) -> String {
    r.trim()
        .chars()
        .map(|c| match c {
            'ァ'..='ヶ' => char::from_u32(c as u32 - 0x60).unwrap_or(c),
            'A'..='Z' => c.to_ascii_lowercase(),
            _ => c,
        })
        .collect()
}

pub fn is_valid_reading(r: &str) -> bool {
    let n = normalize(r);
    !n.is_empty()
        && n.chars().all(|c| {
            is_hiragana(c) || c.is_ascii_lowercase() || c.is_ascii_digit() || "-_'".contains(c)
        })
}

// ---- ファイル ----

/// 書き出し: Google 日本語入力 / Mozc と同じ「よみ<TAB>単語<TAB>品詞<TAB>コメント」(UTF-8)
pub fn write_file(words: &[UserWord]) -> String {
    let clean = |s: &str| s.replace(['\t', '\r', '\n'], " ");
    let mut out = String::new();
    for w in words {
        out.push_str(&clean(&w.reading));
        out.push('\t');
        out.push_str(&clean(&w.surface));
        out.push_str("\t名詞\t\n");
    }
    out
}

/// 読み込み: Google 日本語入力 / Mozc・Microsoft IME・ATOK のテキスト (UTF-8 / UTF-16 / Shift_JIS)、
/// Mac の「テキスト置換」(.plist。iPhone のユーザ辞書と同じもの)。(よみ, 単語)
pub fn parse_file(bytes: &[u8]) -> Vec<(String, String)> {
    let text = decode(bytes);
    let head: String = text.chars().take(500).collect();
    if text.trim_start().starts_with("<?xml") || head.contains("<plist") {
        return parse_plist(&text);
    }
    parse_tsv(&text)
}

/// BOM → UTF-8 として正しいか → 改行・タブが 2 バイトなら UTF-16 → それ以外は Shift_JIS (古い IME の書き出し)
fn decode(b: &[u8]) -> String {
    if b.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(&b[3..]).into_owned();
    }
    if b.starts_with(&[0xFF, 0xFE]) {
        return encoding_rs::UTF_16LE
            .decode_without_bom_handling(&b[2..])
            .0
            .into_owned();
    }
    if b.starts_with(&[0xFE, 0xFF]) {
        return encoding_rs::UTF_16BE
            .decode_without_bom_handling(&b[2..])
            .0
            .into_owned();
    }
    if let Ok(s) = std::str::from_utf8(b) {
        return s.to_owned();
    }
    let ctl = [0x09u8, 0x0A, 0x0D];
    let n = b.len().min(4096) & !1;
    let le = (0..n)
        .step_by(2)
        .filter(|&i| ctl.contains(&b[i]) && b[i + 1] == 0)
        .count();
    let be = (0..n)
        .step_by(2)
        .filter(|&i| b[i] == 0 && ctl.contains(&b[i + 1]))
        .count();
    if le > 0 && le >= be {
        encoding_rs::UTF_16LE
            .decode_without_bom_handling(b)
            .0
            .into_owned()
    } else if be > 0 {
        encoding_rs::UTF_16BE
            .decode_without_bom_handling(b)
            .0
            .into_owned()
    } else {
        encoding_rs::SHIFT_JIS.decode(b).0.into_owned()
    }
}

fn parse_tsv(text: &str) -> Vec<(String, String)> {
    text.lines()
        .map(|l| l.trim_end_matches('\r'))
        .filter(|l| !l.trim().is_empty() && !l.starts_with('!') && !l.starts_with('#'))
        .filter_map(|l| {
            let mut p = l.split('\t');
            let r = p.next()?.trim();
            let s = p.next()?.trim();
            Some((r.to_owned(), s.to_owned()))
        })
        .collect()
}

/// Mac の「テキスト置換」: [{phrase: 単語, shortcut: よみ}, …]
fn parse_plist(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(a) = rest.find("<dict>") {
        let after = &rest[a + 6..];
        let Some(b) = after.find("</dict>") else {
            break;
        };
        let body = &after[..b];
        let mut kv = HashMap::new();
        let mut s = body;
        while let Some(k0) = s.find("<key>") {
            let t = &s[k0 + 5..];
            let Some(k1) = t.find("</key>") else { break };
            let key = t[..k1].trim().to_owned();
            let t2 = &t[k1 + 6..];
            let Some(v0) = t2.find("<string>") else { break };
            // key と string の間に別の key があれば対応しない
            if t2[..v0].contains("<key>") {
                s = t2;
                continue;
            }
            let t3 = &t2[v0 + 8..];
            let Some(v1) = t3.find("</string>") else {
                break;
            };
            kv.insert(key, unescape(&t3[..v1]));
            s = &t3[v1 + 9..];
        }
        if let (Some(p), Some(sc)) = (kv.get("phrase"), kv.get("shortcut")) {
            out.push((sc.clone(), p.clone()));
        }
        rest = &after[b + 7..];
    }
    out
}

fn unescape(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let t = &rest[i + 1..];
        match t.find(';') {
            Some(j) if j <= 10 => {
                let e = &t[..j];
                let rep = match e {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    _ if e.starts_with("#x") => u32::from_str_radix(&e[2..], 16)
                        .ok()
                        .and_then(char::from_u32),
                    _ if e.starts_with('#') => e[1..].parse().ok().and_then(char::from_u32),
                    _ => None,
                };
                match rep {
                    Some(c) => {
                        out.push(c);
                        rest = &t[j + 1..];
                    }
                    None => {
                        out.push('&');
                        rest = t;
                    }
                }
            }
            _ => {
                out.push('&');
                rest = t;
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tsv_and_plist() {
        let t = "!Microsoft IME\nはじく\tHajiku\t名詞\n# c\nてすと\tテスト\n";
        assert_eq!(
            parse_file(t.as_bytes()),
            vec![
                ("はじく".into(), "Hajiku".into()),
                ("てすと".into(), "テスト".into())
            ]
        );
        let p = r#"<?xml version="1.0"?><plist><array><dict><key>phrase</key><string>A&amp;B</string><key>shortcut</key><string>えーびー</string></dict></array></plist>"#;
        assert_eq!(
            parse_file(p.as_bytes()),
            vec![("えーびー".into(), "A&B".into())]
        );
        let sjis = encoding_rs::SHIFT_JIS.encode("かな\t仮名\n").0;
        assert_eq!(parse_file(&sjis), vec![("かな".into(), "仮名".into())]);
    }

    #[test]
    fn normalize_reading() {
        assert_eq!(normalize(" カナABC "), "かなabc");
        assert!(is_valid_reading("はじく"));
        assert!(!is_valid_reading("漢字"));
    }

    #[test]
    fn memory_db() {
        let u = UserDict::memory();
        assert!(u.add("はじく", "Hajiku"));
        assert!(!u.add("はじく", "Hajiku"));
        assert_eq!(u.lookup("はじく"), vec!["Hajiku"]);
        assert_eq!(
            u.predict("はじ"),
            vec![("はじく".to_string(), "Hajiku".to_string())]
        );
    }
}
