//! システム辞書 (dict.db: Mozc OSS 由来) と連接コスト行列 (conn.bin)。
//! どちらも Hajiku (Android) の tools/build_dict.py が生成するものをそのまま使う

use memmap2::Mmap;
use rusqlite::{Connection, OpenFlags};
use std::fs::File;
use std::path::Path;

pub struct Dict {
    pub db: Connection,
    conn: Mmap,
    n: usize,
    func: Vec<bool>,
}

impl Dict {
    pub fn open(dir: &Path) -> Result<Dict, String> {
        let db_path = dir.join("dict.db");
        let db = Connection::open_with_flags(
            &db_path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|e| format!("{}: {e}", db_path.display()))?;
        let conn_path = dir.join("conn.bin");
        let f = File::open(&conn_path).map_err(|e| format!("{}: {e}", conn_path.display()))?;
        // SAFETY: 読み取り専用。辞書の更新はファイルの置き換え (rename) で行う前提
        let conn = unsafe { Mmap::map(&f) }.map_err(|e| format!("{}: {e}", conn_path.display()))?;
        if conn.len() < 4 {
            return Err("conn.bin が壊れています".into());
        }
        let n = u32::from_le_bytes([conn[0], conn[1], conn[2], conn[3]]) as usize;
        if conn.len() < 4 + n * n * 2 {
            return Err(format!("conn.bin の大きさが合いません (N={n})"));
        }
        let mut func = vec![false; n];
        {
            let mut st = db
                .prepare("SELECT id, func FROM pos")
                .map_err(|e| e.to_string())?;
            let rows = st
                .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))
                .map_err(|e| e.to_string())?;
            for (id, f) in rows.flatten() {
                if id >= 0 && (id as usize) < n {
                    func[id as usize] = f != 0;
                }
            }
        }
        Ok(Dict { db, conn, n, func })
    }

    /// 連接コスト: 前の語の右ID → 後ろの語の左ID
    #[inline]
    pub fn conn_cost(&self, rid: i32, lid: i32) -> i32 {
        let (r, l) = (rid as usize, lid as usize);
        if r >= self.n || l >= self.n {
            return 0;
        }
        let i = 4 + (r * self.n + l) * 2;
        i16::from_le_bytes([self.conn[i], self.conn[i + 1]]) as i32
    }

    /// 付属語 (助詞・助動詞など) の品詞か
    #[inline]
    pub fn is_func(&self, id: i32) -> bool {
        id >= 0 && (id as usize) < self.func.len() && self.func[id as usize]
    }

    /// 単語1つだけの経路としてのコスト (予測候補との比較用)
    pub fn single_cost(&self, cost: i32, lid: i32, rid: i32) -> i32 {
        self.conn_cost(0, lid) + cost + self.conn_cost(rid, 0)
    }

    /// 1 列目の文字列を返すクエリ。失敗 (古い dict.db でテーブルが無い等) は空
    pub fn strings(&self, sql: &str, args: &[&dyn rusqlite::ToSql]) -> Vec<String> {
        let Ok(mut st) = self.db.prepare_cached(sql) else {
            return Vec::new();
        };
        let Ok(rows) = st.query_map(args, |r| r.get::<_, String>(0)) else {
            return Vec::new();
        };
        rows.flatten().collect()
    }
}

/// `reading > prefix AND reading < prefix + U+FFFF` の上限
pub fn prefix_end(prefix: &str) -> String {
    let mut s = String::with_capacity(prefix.len() + 3);
    s.push_str(prefix);
    s.push('\u{FFFF}');
    s
}

/// `?,?,?` (n 個)
pub fn placeholders(n: usize) -> String {
    let mut s = String::with_capacity(n * 2);
    for i in 0..n {
        if i > 0 {
            s.push(',');
        }
        s.push('?');
    }
    s
}
