//! 未確定文字列・カーソル位置・トグル状態。Hajiku (Android) の Composer.kt の移植。
//! デスクトップ版では、物理キーボードの F9/F10 (英数へ戻す) 用に1文字ごとの元の打鍵も持つ

use crate::keys::Key;

pub struct Composer {
    text: Vec<char>,
    /// text と同じ長さ。その文字を入力した打鍵 (ローマ字 "kya" は き に、ゃ は空)
    raw: Vec<String>,
    /// 未確定文字列内のカーソル位置 (0..=len)。入力・削除はここで行う
    cursor: usize,
    /// 同じキーの連打で循環中のキー
    toggle_key: Option<&'static Key>,
    /// 最後に入力した文字の元キー (↺/↻ で循環させる対象)。キー以外の入力・編集で消える
    cycle_key: Option<&'static Key>,
    cycle_index: usize,
    last_len: usize,
    /// ↺/↻ で循環させた直後 (次に同じキーを押すと新しい文字になる)
    stepped_by_arrow: bool,
}

impl Default for Composer {
    fn default() -> Self {
        Self::new()
    }
}

fn same(a: Option<&'static Key>, b: &'static Key) -> bool {
    a.map(|a| std::ptr::eq(a, b)).unwrap_or(false)
}

impl Composer {
    pub fn new() -> Composer {
        Composer {
            text: Vec::new(),
            raw: Vec::new(),
            cursor: 0,
            toggle_key: None,
            cycle_key: None,
            cycle_index: 0,
            last_len: 0,
            stepped_by_arrow: false,
        }
    }

    pub fn text(&self) -> String {
        self.text.iter().collect()
    }
    pub fn chars(&self) -> &[char] {
        &self.text
    }
    /// 元の打鍵を並べたもの (F9/F10 用)
    pub fn raw_text(&self) -> String {
        self.raw.concat()
    }
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }
    pub fn len(&self) -> usize {
        self.text.len()
    }
    pub fn cursor(&self) -> usize {
        self.cursor
    }
    pub fn cursor_at_end(&self) -> bool {
        self.cursor == self.text.len()
    }
    pub fn is_toggling(&self) -> bool {
        self.toggle_key.is_some()
    }
    pub fn toggle_key(&self) -> Option<&'static Key> {
        self.toggle_key
    }
    pub fn can_cycle(&self) -> bool {
        self.cycle_key.is_some()
    }
    /// かな・英字で ↺/↻ が効くか: 連打中か、↺/↻ で循環させた直後
    pub fn can_arrow_cycle(&self) -> bool {
        self.cycle_key.is_some() && (self.toggle_key.is_some() || self.stepped_by_arrow)
    }

    pub fn tap(&mut self, key: &'static Key) {
        if !key.toggle {
            // 数字キー: 連打でも毎回新しい文字
            self.end_toggle();
            self.append(&key.cycle[0]);
            self.cycle_key = Some(key);
            self.cycle_index = 0;
            return;
        }
        if same(self.toggle_key, key)
            && same(self.cycle_key, key)
            && (1..=self.cursor).contains(&self.last_len)
        {
            self.step_cycle(1);
        } else {
            self.toggle_key = Some(key);
            self.cycle_key = Some(key);
            self.cycle_index = 0;
            self.append(&key.cycle[0]);
        }
    }

    pub fn flick(&mut self, key: &'static Key, s: &str) {
        self.end_toggle();
        self.append(s);
        match key.cycle.iter().position(|c| c == s) {
            Some(i) => {
                self.cycle_index = i;
                self.cycle_key = Some(key);
            }
            None => self.cycle_key = None,
        }
    }

    /// ^_^ 等、キーの循環に属さない追加
    pub fn insert(&mut self, s: &str) {
        self.end_toggle();
        self.append(s);
        self.cycle_key = None;
    }

    /// 物理キーボードから: 表示する文字と元の打鍵
    pub fn insert_raw(&mut self, s: &str, raw: &str) {
        self.insert(s);
        let n = s.chars().count();
        if n > 0 {
            let start = self.cursor - n;
            self.raw[start] = raw.to_owned();
        }
    }

    /// ↺/↻ キー: 最後の1文字を循環させる。iOS と同じく、この後に同じキーを押すと
    /// 循環の続きではなく新しい文字になる (↺/↻ 自体は続けて使える)
    pub fn step_by_arrow(&mut self, delta: i32) {
        if self.cycle_key.is_none() {
            return;
        }
        self.step_cycle(delta);
        self.toggle_key = None;
        self.stepped_by_arrow = true;
    }

    /// 最後の1文字を元キーの循環で前後に送る
    pub fn step_cycle(&mut self, delta: i32) {
        let Some(k) = self.cycle_key else { return };
        let n = k.cycle.len() as i32;
        self.cycle_index = (self.cycle_index as i32 + delta).rem_euclid(n) as usize;
        let s = k.cycle[self.cycle_index].clone();
        self.replace_last(&s);
    }

    pub fn end_toggle(&mut self) {
        self.toggle_key = None;
    }

    fn drop_cycle(&mut self) {
        self.end_toggle();
        self.stepped_by_arrow = false;
        self.cycle_key = None;
    }

    /// カーソルの前の1文字を削除
    pub fn backspace(&mut self) {
        self.drop_cycle();
        if self.cursor > 0 {
            self.cursor -= 1;
            self.text.remove(self.cursor);
            self.raw.remove(self.cursor);
        }
    }

    /// カーソルの直前が、ローマ字の綴りにならずに英字のまま入った 1 文字 (表示も打鍵も同じ小文字) なら、
    /// 取り除いて返す (Backspace で綴りの途中に戻すため。"tr" の r を消したら t を綴りに戻す)
    pub fn take_romaji_letter(&mut self) -> Option<char> {
        let i = self.cursor.checked_sub(1)?;
        let c = self.text[i];
        if !c.is_ascii_lowercase() || self.raw[i] != c.to_string() {
            return None;
        }
        self.backspace();
        Some(c)
    }

    /// カーソルの後ろの1文字を削除 (物理キーボードの Delete)
    pub fn delete_forward(&mut self) {
        self.drop_cycle();
        if self.cursor < self.text.len() {
            self.text.remove(self.cursor);
            self.raw.remove(self.cursor);
        }
    }

    /// カーソルの直前の文字 (小゛゜ や a/A の対象)
    pub fn last_char(&self) -> Option<char> {
        if self.cursor > 0 {
            Some(self.text[self.cursor - 1])
        } else {
            None
        }
    }

    pub fn replace_last_char(&mut self, c: char) {
        self.drop_cycle();
        if self.cursor > 0 {
            self.text[self.cursor - 1] = c;
        }
    }

    /// カーソルを動かす。トグルは終了
    pub fn move_cursor(&mut self, delta: i32) {
        self.drop_cycle();
        let c = self.cursor as i64 + delta as i64;
        self.cursor = c.clamp(0, self.text.len() as i64) as usize;
    }

    pub fn set_cursor(&mut self, pos: usize) {
        if pos == self.cursor {
            return;
        }
        self.drop_cycle();
        self.cursor = pos.min(self.text.len());
    }

    /// 先頭 n 文字を消費 (文節確定)
    pub fn consume(&mut self, n: usize) {
        self.drop_cycle();
        let k = n.min(self.text.len());
        self.text.drain(..k);
        self.raw.drain(..k);
        self.cursor = self.cursor.saturating_sub(k);
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.raw.clear();
        self.cursor = 0;
        self.drop_cycle();
    }

    fn append(&mut self, s: &str) {
        self.stepped_by_arrow = false;
        let mut n = 0;
        for c in s.chars() {
            self.text.insert(self.cursor + n, c);
            self.raw.insert(self.cursor + n, c.to_string());
            n += 1;
        }
        self.cursor += n;
        self.last_len = n;
    }

    fn replace_last(&mut self, s: &str) {
        let start = self.cursor - self.last_len;
        self.text.drain(start..self.cursor);
        self.raw.drain(start..self.cursor);
        let mut n = 0;
        for c in s.chars() {
            self.text.insert(start + n, c);
            self.raw.insert(start + n, c.to_string());
            n += 1;
        }
        self.cursor = start + n;
        self.last_len = n;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::{layout, Mode};

    #[test]
    fn toggle_and_flick() {
        let a = &layout(Mode::Kana)[8]; // あ
        let mut c = Composer::new();
        c.tap(a);
        c.tap(a);
        c.tap(a);
        assert_eq!(c.text(), "う");
        c.end_toggle();
        c.tap(a);
        assert_eq!(c.text(), "うあ");
        c.step_by_arrow(-1);
        assert_eq!(c.text(), "うぉ");
        c.flick(a, "え");
        assert_eq!(c.text(), "うぉえ");
        c.move_cursor(-1);
        c.backspace();
        assert_eq!(c.text(), "うえ");
        assert_eq!(c.cursor(), 1);
        c.consume(1);
        assert_eq!(c.text(), "え");
        assert_eq!(c.cursor(), 0);
    }
}
