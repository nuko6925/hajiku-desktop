//! オンスクリーンキーボード (OSK) と IME のあいだのやり取り。
//!
//! OSK がサーバ (`$XDG_RUNTIME_DIR/hajiku-osk.sock`) で、IME (fcitx5 アドオン / TSF) がクライアント。
//! 1 行 1 メッセージの JSON。
//!
//! - OSK → IME: [`ToIme`] (キーのタップ・フリック・候補の選択 …)。IME はフォーカスのある入力欄のセッションに適用する
//! - IME → OSK: [`OskSnapshot`] (面・トグル中か・候補 …)。セッションが変わるたびに送る
//!
//! IME が複数つながっている時 (Windows はアプリごと) は、最後に `active: true` を送ってきたものが入力先

use serde::{Deserialize, Serialize};
#[cfg(unix)]
use std::io::{ErrorKind, Read, Write};
use std::path::PathBuf;
#[cfg(unix)]
use std::time::Duration;

use crate::keys::Mode;
use crate::session::{InputMode, Session};

/// OSK → IME
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ToIme {
    /// キーのタップ (idx は keys::layout(mode) の添字。mode が今の面と違えば無視)
    Tap { mode: i32, idx: u32 },
    Flick { mode: i32, idx: u32, dir: u32 },
    LongPress { mode: i32, idx: u32 },
    SetMode { mode: i32 },
    Select { idx: u32 },
    /// 絵文字パネルなどから
    Insert { text: String },
    /// 空白長押しのトラックパッド
    Cursor { dx: i32, dy: i32 },
    /// トグルの時間切れの確認 (タップから少し後に送る)
    Tick,
    /// 今の状態を送ってほしい (つないだ直後)
    Hello,
    /// キーボードを表示しているか (Windows の常駐。隠している間は IME が自分で候補を出す)
    Visible { visible: bool },
}

/// IME → OSK
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct OskSnapshot {
    /// 入力欄にフォーカスがある (false なら OSK は押せない表示に)
    pub active: bool,
    pub mode: i32,
    /// 物理キーボードの入力モードが直接入力
    pub direct_input: bool,
    pub composing: bool,
    pub toggling: bool,
    pub cursor_next: bool,
    pub cycle_enabled: bool,
    pub modifiable: bool,
    pub shift: u8,
    pub candidates: Vec<String>,
    pub selected: i32,
    pub predicting: bool,
}

impl OskSnapshot {
    pub fn of(s: &Session, active: bool) -> OskSnapshot {
        let st = s.osk_state();
        OskSnapshot {
            active,
            mode: s.osk_mode() as i32,
            direct_input: s.input_mode() == InputMode::Direct,
            composing: st.composing,
            toggling: st.toggling,
            cursor_next: st.cursor_next,
            cycle_enabled: st.cycle_enabled,
            modifiable: st.modifiable,
            shift: st.shift,
            candidates: s.candidates().iter().take(200).map(|c| c.text.clone()).collect(),
            selected: s.selected().map(|i| i as i32).unwrap_or(-1),
            predicting: s.is_predicting(),
        }
    }

    pub fn inactive() -> OskSnapshot {
        OskSnapshot { active: false, selected: -1, ..Default::default() }
    }
}

/// OSK の待ち受け場所
pub fn socket_path() -> PathBuf {
    if let Some(p) = std::env::var_os("HAJIKU_OSK_SOCKET") {
        return PathBuf::from(p);
    }
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let user = std::env::var("USER").unwrap_or_default();
    if std::env::var_os("XDG_RUNTIME_DIR").is_some() {
        dir.join("hajiku-osk.sock")
    } else {
        dir.join(format!("hajiku-osk-{user}.sock"))
    }
}

/// セッションに OSK からの操作を適用する
pub fn apply(s: &mut Session, m: &ToIme) {
    let cur = s.osk_mode() as i32;
    match *m {
        ToIme::Tap { mode, idx } if mode == cur => s.osk_tap(idx as usize),
        ToIme::Flick { mode, idx, dir } if mode == cur => s.osk_flick(idx as usize, dir as usize),
        ToIme::LongPress { mode, idx } if mode == cur => {
            s.osk_long_press(idx as usize);
        }
        ToIme::SetMode { mode } => {
            if let Some(m) = Mode::from_i32(mode) {
                s.set_osk_mode(m)
            }
        }
        ToIme::Select { idx } => s.select_candidate(idx as usize),
        ToIme::Insert { ref text } => s.insert_text(text),
        ToIme::Cursor { dx, dy } => s.cursor_move(dx, dy),
        ToIme::Tick => {
            s.tick();
        }
        _ => {}
    }
}

/// 1 行ずつ取り出す受信バッファ
#[derive(Default)]
pub struct LineBuf {
    buf: Vec<u8>,
}

impl LineBuf {
    pub fn push(&mut self, data: &[u8]) {
        self.buf.extend_from_slice(data);
        // 壊れた相手で無限に溜めない
        if self.buf.len() > 4 << 20 {
            self.buf.clear();
        }
    }

    pub fn next_line(&mut self) -> Option<String> {
        let i = self.buf.iter().position(|&b| b == b'\n')?;
        let line: Vec<u8> = self.buf.drain(..=i).collect();
        Some(String::from_utf8_lossy(&line[..line.len() - 1]).into_owned())
    }
}

/// 1 行の JSON → OSK からの操作 (読めなければ None)
pub fn decode_to_ime(line: &str) -> Option<ToIme> {
    serde_json::from_str(line).ok()
}

pub fn encode<T: Serialize>(m: &T) -> Vec<u8> {
    let mut v = serde_json::to_vec(m).unwrap_or_default();
    v.push(b'\n');
    v
}

// ---- IME 側 (クライアント) ----

#[cfg(unix)]
type Stream = std::os::unix::net::UnixStream;

/// IME から OSK へのつながり。OSK が起動していなければ何もしない
pub struct OskLink {
    #[cfg(unix)]
    stream: Option<Stream>,
    #[cfg_attr(not(unix), allow(dead_code))]
    rbuf: LineBuf,
    last: Option<Vec<u8>>,
}

impl Default for OskLink {
    fn default() -> Self {
        Self::new()
    }
}

impl OskLink {
    pub fn new() -> OskLink {
        OskLink {
            #[cfg(unix)]
            stream: None,
            rbuf: LineBuf::default(),
            last: None,
        }
    }

    pub fn is_connected(&self) -> bool {
        #[cfg(unix)]
        {
            self.stream.is_some()
        }
        #[cfg(not(unix))]
        {
            false
        }
    }

    /// つながっていなければつなぐ。true: つながっている
    pub fn connect(&mut self) -> bool {
        #[cfg(unix)]
        {
            if self.stream.is_some() {
                return true;
            }
            let Ok(s) = Stream::connect(socket_path()) else { return false };
            let _ = s.set_nonblocking(true);
            self.stream = Some(s);
            self.last = None;
            self.rbuf = LineBuf::default();
            true
        }
        #[cfg(not(unix))]
        {
            false
        }
    }

    /// 受信を待つためのファイル記述子 (-1: つながっていない)
    pub fn fd(&self) -> i32 {
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            self.stream.as_ref().map(|s| s.as_raw_fd()).unwrap_or(-1)
        }
        #[cfg(not(unix))]
        {
            -1
        }
    }

    pub fn disconnect(&mut self) {
        #[cfg(unix)]
        {
            self.stream = None;
        }
        self.last = None;
    }

    /// 届いた操作を取り出す。None: 切れた
    pub fn receive(&mut self) -> Option<Vec<ToIme>> {
        #[cfg(unix)]
        {
            let s = self.stream.as_mut()?;
            let mut buf = [0u8; 16384];
            loop {
                match s.read(&mut buf) {
                    Ok(0) => {
                        self.disconnect();
                        return None;
                    }
                    Ok(n) => self.rbuf.push(&buf[..n]),
                    Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                    Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                    Err(_) => {
                        self.disconnect();
                        return None;
                    }
                }
            }
            let mut out = Vec::new();
            while let Some(l) = self.rbuf.next_line() {
                if let Ok(m) = serde_json::from_str::<ToIme>(&l) {
                    out.push(m);
                }
            }
            Some(out)
        }
        #[cfg(not(unix))]
        {
            None
        }
    }

    /// 状態を送る (前回と同じなら送らない)
    pub fn publish(&mut self, snap: &OskSnapshot) {
        let data = encode(snap);
        if self.last.as_ref() == Some(&data) {
            return;
        }
        #[cfg(unix)]
        {
            let Some(s) = self.stream.as_mut() else { return };
            if write_all_timeout(s, &data, Duration::from_millis(100)).is_err() {
                self.disconnect();
                return;
            }
        }
        self.last = Some(data);
    }

    /// 前回送った内容を忘れる (Hello を受けたら必ず送り直す)
    pub fn forget_last(&mut self) {
        self.last = None;
    }
}

/// ノンブロッキングのソケットに、少し待ちながら全部書く
#[cfg(unix)]
pub fn write_all_timeout(s: &mut Stream, mut data: &[u8], timeout: Duration) -> std::io::Result<()> {
    let start = std::time::Instant::now();
    while !data.is_empty() {
        match s.write(data) {
            Ok(0) => return Err(ErrorKind::WriteZero.into()),
            Ok(n) => data = &data[n..],
            Err(e) if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::Interrupted => {
                if start.elapsed() > timeout {
                    return Err(ErrorKind::TimedOut.into());
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let m = ToIme::Flick { mode: 0, idx: 9, dir: 2 };
        let line = encode(&m);
        let mut b = LineBuf::default();
        b.push(&line[..5]);
        assert!(b.next_line().is_none());
        b.push(&line[5..]);
        let l = b.next_line().unwrap();
        assert_eq!(serde_json::from_str::<ToIme>(&l).unwrap(), m);
        assert_eq!(String::from_utf8(encode(&ToIme::Tick)).unwrap(), "{\"t\":\"tick\"}\n");
    }
}
