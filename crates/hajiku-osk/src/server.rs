//! OSK 側の待ち受け。IME (fcitx5 アドオン) がつないでくる。
//! もう一つ OSK を起動すると "quit" を送って既にある方を閉じる (ショートカットで出し入れできるように)

use hajiku::osk_ipc::{encode, socket_path, write_all_timeout, LineBuf, OskSnapshot, ToIme};
use std::io::{ErrorKind, Read, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::time::Duration;

struct Client {
    stream: UnixStream,
    rbuf: LineBuf,
    /// この IME が最後に送ってきた状態
    snap: Option<OskSnapshot>,
    seq: u64,
}

pub struct Server {
    listener: UnixListener,
    path: PathBuf,
    clients: Vec<Client>,
    seq: u64,
    pub quit: bool,
}

pub enum Bind {
    Ok(Server),
    /// 既に起動していたので閉じさせた
    ToggledOff,
}

impl Server {
    pub fn bind() -> std::io::Result<Bind> {
        let path = socket_path();
        if path.exists() {
            match UnixStream::connect(&path) {
                Ok(mut s) => {
                    let _ = s.write_all(b"quit\n");
                    return Ok(Bind::ToggledOff);
                }
                Err(_) => {
                    let _ = std::fs::remove_file(&path);
                }
            }
        }
        if let Some(d) = path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let listener = UnixListener::bind(&path)?;
        listener.set_nonblocking(true)?;
        Ok(Bind::Ok(Server { listener, path, clients: Vec::new(), seq: 0, quit: false }))
    }

    pub fn fds(&self) -> Vec<RawFd> {
        let mut v = vec![self.listener.as_raw_fd()];
        v.extend(self.clients.iter().map(|c| c.stream.as_raw_fd()));
        v
    }

    pub fn is_connected(&self) -> bool {
        !self.clients.is_empty()
    }

    /// 受け付け・受信。true: 状態が変わった
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok((s, _)) = self.listener.accept() {
            let _ = s.set_nonblocking(true);
            let mut c = Client { stream: s, rbuf: LineBuf::default(), snap: None, seq: 0 };
            // 今の状態を送ってもらう
            let _ = write_all_timeout(&mut c.stream, &encode(&ToIme::Hello), Duration::from_millis(100));
            self.clients.push(c);
            changed = true;
        }
        let mut dead = Vec::new();
        for (i, c) in self.clients.iter_mut().enumerate() {
            let mut buf = [0u8; 65536];
            loop {
                match c.stream.read(&mut buf) {
                    Ok(0) => {
                        dead.push(i);
                        break;
                    }
                    Ok(n) => c.rbuf.push(&buf[..n]),
                    Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                    Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                    Err(_) => {
                        dead.push(i);
                        break;
                    }
                }
            }
            while let Some(line) = c.rbuf.next_line() {
                if line.trim() == "quit" {
                    self.quit = true;
                    continue;
                }
                if let Ok(s) = serde_json::from_str::<OskSnapshot>(&line) {
                    if s.active {
                        self.seq += 1;
                        c.seq = self.seq;
                    }
                    c.snap = Some(s);
                    changed = true;
                }
            }
        }
        for i in dead.into_iter().rev() {
            self.clients.remove(i);
            changed = true;
        }
        changed
    }

    /// 入力先: 最後に「入力欄あり」と言ってきた IME
    fn active(&mut self) -> Option<&mut Client> {
        self.clients.iter_mut().filter(|c| c.snap.is_some()).max_by_key(|c| c.seq)
    }

    pub fn snapshot(&mut self) -> OskSnapshot {
        self.active().and_then(|c| c.snap.clone()).unwrap_or_else(OskSnapshot::inactive)
    }

    pub fn send(&mut self, m: &ToIme) {
        let data = encode(m);
        let Some(c) = self.active() else { return };
        if write_all_timeout(&mut c.stream, &data, Duration::from_millis(100)).is_err() {
            let fd = c.stream.as_raw_fd();
            self.clients.retain(|c| c.stream.as_raw_fd() != fd);
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}
