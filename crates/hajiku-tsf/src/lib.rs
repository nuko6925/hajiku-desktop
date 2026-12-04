//! Hajiku の Windows 版: Text Services Framework (TSF) のテキストサービス。
//!
//! 変換・ローマ字・候補の並びは共通コア (hajiku-core) がすべて持ち、ここは
//! キーの受け渡し・未確定文字列 (コンポジション) の表示・候補ウィンドウ・登録だけを行う。
//! 各アプリのプロセスに読み込まれる (64bit アプリには x64 版、32bit アプリには x86 版)
#![cfg(windows)]
#![allow(non_snake_case, clippy::missing_safety_doc)]

mod attrs;
mod candwin;
mod edit;
mod factory;
mod keys;
mod modeind;
mod osk;
mod register;
mod service;

use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicIsize, AtomicUsize, Ordering};
use std::sync::OnceLock;

use windows::core::{GUID, HRESULT, Interface};
use windows_core::BOOL;
use windows::Win32::Foundation::{CLASS_E_CLASSNOTAVAILABLE, E_POINTER, HINSTANCE, S_FALSE, S_OK};
use windows::Win32::System::Com::IClassFactory;
use windows::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows::Win32::System::SystemServices::DLL_PROCESS_ATTACH;

/// テキストサービスの CLSID
pub const CLSID_HAJIKU: GUID = GUID::from_u128(0xEA8EC54E_5FEB_415C_9DC6_F03C30015F00);
/// 言語プロファイル (日本語)
pub const PROFILE_HAJIKU: GUID = GUID::from_u128(0x43337C18_EC4B_4075_AD07_3557898300E0);
/// 表示属性: 入力中 (点線の下線)
pub const GUID_ATTR_INPUT: GUID = GUID::from_u128(0x01F107B6_D3DA_40D8_AC2C_D918D0B5FA5C);
/// 表示属性: 変換中の候補 (太い下線)
pub const GUID_ATTR_CONVERTED: GUID = GUID::from_u128(0x0099A4E4_A7D8_4BC1_B459_39D46B337377);

pub const LANGID_JAPANESE: u16 = 0x0411;

static DLL_INSTANCE: AtomicIsize = AtomicIsize::new(0);
/// 生きている COM オブジェクトの数 (DllCanUnloadNow 用)
static OBJECTS: AtomicUsize = AtomicUsize::new(0);
static ENGINE: OnceLock<hajiku::Engine> = OnceLock::new();

pub fn dll_instance() -> HINSTANCE {
    HINSTANCE(DLL_INSTANCE.load(Ordering::Relaxed) as *mut c_void)
}

pub fn object_created() {
    OBJECTS.fetch_add(1, Ordering::SeqCst);
}

pub fn object_dropped() {
    OBJECTS.fetch_sub(1, Ordering::SeqCst);
}

/// この DLL のパス
pub fn dll_path() -> PathBuf {
    let mut buf = [0u16; 1024];
    let n = unsafe { GetModuleFileNameW(Some(dll_instance().into()), &mut buf) } as usize;
    PathBuf::from(String::from_utf16_lossy(&buf[..n]))
}

/// 辞書: DLL の隣の dict\ か、一つ上の dict\ (x86 版は x86\ に置くため)
fn dict_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("HAJIKU_DICT_DIR") {
        return PathBuf::from(d);
    }
    let p = dll_path();
    let dir = p.parent().map(|d| d.to_path_buf()).unwrap_or_default();
    for c in [dir.join("dict"), dir.join("..").join("dict")] {
        // 消しかけの古い置き場所 (dict.db だけ使用中で残ったもの) を選ばないよう、両方そろっている所
        if c.join("dict.db").exists() && c.join("conn.bin").exists() {
            return c;
        }
    }
    dir.join("dict")
}

/// プロセスで1つの変換エンジン (辞書・学習・ユーザ辞書)
pub fn engine() -> hajiku::Engine {
    ENGINE
        .get_or_init(|| {
            let (e, err) = hajiku::open_engine(dict_dir(), hajiku::paths::user_dir());
            if let Some(err) = err {
                debug_log(&format!("辞書を開けません: {err}"));
            }
            e
        })
        .clone()
}

/// %TEMP%\hajiku-tsf.log に書く (HAJIKU_TSF_LOG=1 の時だけ)
pub fn debug_log(s: &str) {
    if std::env::var_os("HAJIKU_TSF_LOG").is_none() {
        return;
    }
    use std::io::Write;
    if let Ok(mut f) =
        std::fs::OpenOptions::new().create(true).append(true).open(std::env::temp_dir().join("hajiku-tsf.log"))
    {
        let _ = writeln!(f, "[{}] {s}", std::process::id());
    }
}

#[no_mangle]
extern "system" fn DllMain(inst: HINSTANCE, reason: u32, _: *mut c_void) -> BOOL {
    if reason == DLL_PROCESS_ATTACH {
        DLL_INSTANCE.store(inst.0 as isize, Ordering::Relaxed);
    }
    true.into()
}

#[no_mangle]
unsafe extern "system" fn DllGetClassObject(rclsid: *const GUID, riid: *const GUID, ppv: *mut *mut c_void) -> HRESULT {
    if ppv.is_null() || rclsid.is_null() || riid.is_null() {
        return E_POINTER;
    }
    *ppv = std::ptr::null_mut();
    if *rclsid != CLSID_HAJIKU {
        return CLASS_E_CLASSNOTAVAILABLE;
    }
    let f: IClassFactory = factory::Factory.into();
    f.query(riid, ppv)
}

#[no_mangle]
extern "system" fn DllCanUnloadNow() -> HRESULT {
    if OBJECTS.load(Ordering::SeqCst) == 0 {
        S_OK
    } else {
        S_FALSE
    }
}

#[no_mangle]
extern "system" fn DllRegisterServer() -> HRESULT {
    match register::register() {
        Ok(()) => S_OK,
        Err(e) => e.code(),
    }
}

#[no_mangle]
extern "system" fn DllUnregisterServer() -> HRESULT {
    match register::unregister() {
        Ok(()) => S_OK,
        Err(e) => e.code(),
    }
}

/// UTF-16 (末尾の NUL なし)
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

/// UTF-16 (末尾に NUL)
pub fn wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
