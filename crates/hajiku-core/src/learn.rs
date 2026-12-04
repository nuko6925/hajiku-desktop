//! 確定履歴による簡易学習 (learn.db)。スキーマは Hajiku (Android) の LearningStore と同じ

use rusqlite::{params, Connection};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::dict::prefix_end;

/// 学習した語 (設定画面の一覧)
#[derive(Clone, Debug, PartialEq)]
pub struct LearnEntry {
    pub reading: String,
    pub surface: String,
    /// 使った回数
    pub count: i64,
    /// 最後に使った時 (ミリ秒)
    pub last: i64,
}

pub struct LearningStore {
    db: Option<Connection>,
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

impl LearningStore {
    /// 開けなければ学習なしで動く (読み取り専用の環境など)
    pub fn open(dir: &Path) -> LearningStore {
        let db = Connection::open(dir.join("learn.db")).ok().and_then(|db| {
            db.execute_batch(
                "PRAGMA journal_mode=WAL;
                 CREATE TABLE IF NOT EXISTS learn(reading TEXT, surface TEXT, cnt INTEGER, last INTEGER, PRIMARY KEY(reading, surface));
                 CREATE TABLE IF NOT EXISTS bigram(prev TEXT, next TEXT, cnt INTEGER, last INTEGER, PRIMARY KEY(prev, next));",
            )
            .ok()?;
            let _ = db.busy_timeout(std::time::Duration::from_millis(500));
            Some(db)
        });
        LearningStore { db }
    }

    pub fn memory() -> LearningStore {
        LearningStore { db: None }
    }

    fn strings(&self, sql: &str, args: &[&dyn rusqlite::ToSql]) -> Vec<String> {
        let Some(db) = &self.db else {
            return Vec::new();
        };
        let Ok(mut st) = db.prepare_cached(sql) else {
            return Vec::new();
        };
        let Ok(rows) = st.query_map(args, |r| r.get::<_, String>(0)) else {
            return Vec::new();
        };
        rows.flatten().collect()
    }

    fn pairs(&self, sql: &str, args: &[&dyn rusqlite::ToSql]) -> Vec<(String, String)> {
        let Some(db) = &self.db else {
            return Vec::new();
        };
        let Ok(mut st) = db.prepare_cached(sql) else {
            return Vec::new();
        };
        let Ok(rows) = st.query_map(args, |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        }) else {
            return Vec::new();
        };
        rows.flatten().collect()
    }

    /// prev の次に使った語 (prefix で始まるもの)。新しい順
    pub fn next_words(&self, prev: &str, prefix: &str) -> Vec<String> {
        let end = prefix_end(prefix);
        self.strings(
            "SELECT next FROM bigram WHERE prev=? AND next>=? AND next<? ORDER BY last DESC LIMIT 3",
            &[&prev, &prefix, &end],
        )
    }

    pub fn record_next(&self, prev: &str, next: &str) {
        let Some(db) = &self.db else { return };
        let now = now_ms();
        let _ = db.execute(
            "INSERT INTO bigram VALUES(?1,?2,1,?3) ON CONFLICT(prev, next) DO UPDATE SET cnt=cnt+1, last=?3",
            params![prev, next, now],
        );
    }

    pub fn lookup(&self, reading: &str) -> Vec<String> {
        self.strings(
            "SELECT surface FROM learn WHERE reading=? ORDER BY last DESC LIMIT 5",
            &[&reading],
        )
    }

    /// 読みが prefix で始まる (prefix 自身は除く) 学習語。新しい順
    pub fn predict(&self, prefix: &str) -> Vec<(String, String)> {
        let end = prefix_end(prefix);
        self.pairs(
            "SELECT reading, surface FROM learn WHERE reading>? AND reading<? ORDER BY last DESC LIMIT 3",
            &[&prefix, &end],
        )
    }

    pub fn record(&self, reading: &str, surface: &str) {
        let Some(db) = &self.db else { return };
        let now = now_ms();
        let _ = db.execute(
            "INSERT INTO learn VALUES(?1,?2,1,?3) ON CONFLICT(reading, surface) DO UPDATE SET cnt=cnt+1, last=?3",
            params![reading, surface, now],
        );
    }

    /// 学習の消去 (設定画面の「学習をリセット」)
    pub fn clear(&self) {
        if let Some(db) = &self.db {
            let _ = db.execute_batch("DELETE FROM learn; DELETE FROM bigram;");
        }
    }

    /// 一覧: 読みか単語に query を含むもの (空なら全部)。新しい順に limit 個
    pub fn entries(&self, query: &str, limit: usize) -> Vec<LearnEntry> {
        let Some(db) = &self.db else { return Vec::new() };
        let pat = format!("%{}%", query.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
        let Ok(mut st) = db.prepare(
            "SELECT reading, surface, cnt, last FROM learn WHERE reading LIKE ?1 ESCAPE '\\' OR surface LIKE ?1 ESCAPE '\\' ORDER BY last DESC LIMIT ?2",
        ) else {
            return Vec::new();
        };
        let rows = st.query_map(params![pat, limit as i64], |r| {
            Ok(LearnEntry { reading: r.get(0)?, surface: r.get(1)?, count: r.get(2)?, last: r.get(3)? })
        });
        rows.map(|r| r.flatten().collect()).unwrap_or_default()
    }

    /// 覚えている語の数と、次の語のつながりの数
    pub fn counts(&self) -> (i64, i64) {
        let Some(db) = &self.db else { return (0, 0) };
        let n = |sql: &str| db.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap_or(0);
        (n("SELECT COUNT(*) FROM learn"), n("SELECT COUNT(*) FROM bigram"))
    }

    /// 候補から 1 語だけ忘れる
    pub fn forget(&self, reading: &str, surface: &str) {
        if let Some(db) = &self.db {
            let _ = db.execute(
                "DELETE FROM learn WHERE reading=? AND surface=?",
                params![reading, surface],
            );
            // 次の語のつながりからも
            let _ = db.execute("DELETE FROM bigram WHERE prev=?1 OR next=?1", params![surface]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_search_and_forget() {
        let dir = std::env::temp_dir().join(format!("hajiku-learn-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let l = LearningStore::open(&dir);
        l.record("へんかん", "変換");
        l.record("きょう", "今日");
        l.record("きょう", "今日");
        l.record("ぱーせんと", "100%");
        l.record_next("今日", "は");
        assert_eq!(l.counts(), (3, 1));
        assert_eq!(l.entries("", 10).len(), 3);
        let e = l.entries("きょ", 10);
        assert_eq!(e.len(), 1);
        assert_eq!((e[0].surface.as_str(), e[0].count), ("今日", 2));
        // % は文字として探す
        assert_eq!(l.entries("%", 10).len(), 1);
        l.forget("きょう", "今日");
        assert_eq!(l.counts(), (2, 0));
        l.clear();
        assert_eq!(l.counts(), (0, 0));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
