//! Windows: OSK と IME (TSF) をつなぐ名前付きパイプ。
//! 読み込み (別スレッドで待つ) と書き込み (UI スレッド) を同時に行えるよう、重ねあわせ I/O (overlapped) で開く

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::Pipes::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::System::IO::*;

/// \\.\pipe\hajiku-osk-<ユーザ名>
pub fn pipe_name() -> Vec<u16> {
    let user = std::env::var("USERNAME").unwrap_or_default();
    format!("\\\\.\\pipe\\hajiku-osk-{user}").encode_utf16().chain(std::iter::once(0)).collect()
}

struct Event(HANDLE);

impl Event {
    fn new() -> io::Result<Event> {
        let h = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
        if h.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Event(h))
        }
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

/// 1 本のつながり (サーバ側・クライアント側どちらも)
pub struct Pipe {
    h: HANDLE,
    closed: AtomicBool,
}

// ハンドルは別スレッドから使ってよい (読み込みと書き込みはそれぞれ自分の OVERLAPPED を使う)
unsafe impl Send for Pipe {}
unsafe impl Sync for Pipe {}

impl Pipe {
    /// クライアントとしてつなぐ (OSK が起動していなければエラー)
    pub fn connect() -> io::Result<Pipe> {
        let name = pipe_name();
        let h = unsafe {
            CreateFileW(
                name.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                std::ptr::null_mut(),
            )
        };
        if h == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        Ok(Pipe { h, closed: AtomicBool::new(false) })
    }

    /// 重ねあわせ I/O の完了を待つ。timeout を過ぎたら取り消す
    fn wait(&self, ov: &mut OVERLAPPED, ok: i32, timeout: Option<Duration>) -> io::Result<usize> {
        if ok == 0 {
            let e = unsafe { GetLastError() };
            if e != ERROR_IO_PENDING {
                return Err(io::Error::from_raw_os_error(e as i32));
            }
            if let Some(t) = timeout {
                let r = unsafe { WaitForSingleObject(ov.hEvent, t.as_millis() as u32) };
                if r != WAIT_OBJECT_0 {
                    unsafe { CancelIoEx(self.h, ov) };
                }
            }
        }
        let mut n = 0u32;
        if unsafe { GetOverlappedResult(self.h, ov, &mut n, 1) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(n as usize)
    }

    /// 届くまで待って読む。0 = 切れた
    pub fn read(&self, buf: &mut [u8]) -> io::Result<usize> {
        if self.closed.load(Ordering::Relaxed) {
            return Ok(0);
        }
        let ev = Event::new()?;
        let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
        ov.hEvent = ev.0;
        let ok = unsafe { ReadFile(self.h, buf.as_mut_ptr(), buf.len() as u32, std::ptr::null_mut(), &mut ov) };
        match self.wait(&mut ov, ok, None) {
            Ok(n) => Ok(n),
            // 相手が閉じた・取り消した
            Err(e) if matches!(e.raw_os_error().map(|c| c as u32), Some(ERROR_BROKEN_PIPE | ERROR_OPERATION_ABORTED)) => Ok(0),
            Err(e) => Err(e),
        }
    }

    /// 全部書く (詰まっていたら 200ms であきらめる)
    pub fn write_all(&self, mut data: &[u8]) -> io::Result<()> {
        let ev = Event::new()?;
        while !data.is_empty() {
            let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
            ov.hEvent = ev.0;
            let ok = unsafe { WriteFile(self.h, data.as_ptr(), data.len() as u32, std::ptr::null_mut(), &mut ov) };
            let n = self.wait(&mut ov, ok, Some(Duration::from_millis(200)))?;
            if n == 0 {
                return Err(io::ErrorKind::WriteZero.into());
            }
            data = &data[n..];
        }
        Ok(())
    }

    /// 待っている読み込みを止める (別スレッドの read が 0 を返す)
    pub fn close(&self) {
        self.closed.store(true, Ordering::Relaxed);
        unsafe { CancelIoEx(self.h, std::ptr::null()) };
    }
}

impl Drop for Pipe {
    fn drop(&mut self) {
        unsafe {
            CancelIoEx(self.h, std::ptr::null());
            CloseHandle(self.h);
        }
    }
}

/// サーバ (OSK): つながってくるのを待つ
pub struct PipeListener {
    name: Vec<u16>,
    sd: Option<OwnedSd>,
}

// 記述子は作ったあと読むだけ
unsafe impl Send for PipeListener {}

/// このユーザの SID (文字列)
fn user_sid() -> Option<String> {
    use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows_sys::Win32::Security::{GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER};
    unsafe {
        let mut tok: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok) == 0 {
            return None;
        }
        let mut buf = vec![0u64; 64];
        let mut n = 0u32;
        let ok = GetTokenInformation(tok, TokenUser, buf.as_mut_ptr() as *mut _, (buf.len() * 8) as u32, &mut n);
        CloseHandle(tok);
        if ok == 0 {
            return None;
        }
        let tu = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut s: *mut u16 = std::ptr::null_mut();
        if ConvertSidToStringSidW(tu.User.Sid, &mut s) == 0 {
            return None;
        }
        let mut len = 0;
        while *s.add(len) != 0 {
            len += 1;
        }
        let r = String::from_utf16_lossy(std::slice::from_raw_parts(s, len));
        LocalFree(s as _);
        Some(r)
    }
}

/// OSK を管理者権限で動かしても、同じユーザの普通の権限のアプリ (IME) からつなげるように:
/// このユーザ・SYSTEM・Administrators だけに許し、整合性レベルの制限は低 (Low) まで下げる
fn security_descriptor() -> Option<OwnedSd> {
    use windows_sys::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
    let sid = user_sid()?;
    let sddl: Vec<u16> = format!("D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;{sid})S:(ML;;NW;;;LW)")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut sd = std::ptr::null_mut();
    let ok = unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), SDDL_REVISION_1, &mut sd, std::ptr::null_mut()) };
    (ok != 0).then_some(OwnedSd(sd))
}

struct OwnedSd(windows_sys::Win32::Security::PSECURITY_DESCRIPTOR);

impl Drop for OwnedSd {
    fn drop(&mut self) {
        unsafe {
            LocalFree(self.0 as _);
        }
    }
}

impl PipeListener {
    pub fn new() -> PipeListener {
        PipeListener { name: pipe_name(), sd: security_descriptor() }
    }

    /// 1 つ受け付ける (つながるまで待つ)
    pub fn accept(&self) -> io::Result<Pipe> {
        let sa = self.sd.as_ref().map(|sd| windows_sys::Win32::Security::SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<windows_sys::Win32::Security::SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.0,
            bInheritHandle: 0,
        });
        let h = unsafe {
            CreateNamedPipeW(
                self.name.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                65536,
                65536,
                0,
                sa.as_ref().map_or(std::ptr::null(), |s| s as *const _),
            )
        };
        if h == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let p = Pipe { h, closed: AtomicBool::new(false) };
        let ev = Event::new()?;
        let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
        ov.hEvent = ev.0;
        let ok = unsafe { ConnectNamedPipe(h, &mut ov) };
        if ok == 0 && unsafe { GetLastError() } == ERROR_PIPE_CONNECTED {
            return Ok(p);
        }
        p.wait(&mut ov, ok, None)?;
        Ok(p)
    }
}

impl Default for PipeListener {
    fn default() -> Self {
        Self::new()
    }
}
