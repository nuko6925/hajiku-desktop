//! regsvr32 での登録・解除 (COM サーバ・言語プロファイル・カテゴリ)

use windows::core::{Result, GUID, PCWSTR};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Registry::{
    RegCreateKeyExW, RegDeleteTreeW, RegSetValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ,
};
use windows::Win32::UI::Input::KeyboardAndMouse::HKL;
use windows::Win32::UI::TextServices::*;

use crate::{dll_path, wide, wide_z, CLSID_HAJIKU, LANGID_JAPANESE, PROFILE_HAJIKU};

const DESCRIPTION: &str = "Hajiku";

/// 登録するカテゴリ
const CATEGORIES: [GUID; 7] = [
    GUID_TFCAT_TIP_KEYBOARD,
    GUID_TFCAT_DISPLAYATTRIBUTEPROVIDER,
    GUID_TFCAT_TIPCAP_SECUREMODE,
    GUID_TFCAT_TIPCAP_COMLESS,
    GUID_TFCAT_TIPCAP_INPUTMODECOMPARTMENT,
    // ストアアプリ (UWP) でも使えるように
    GUID_TFCAT_TIPCAP_IMMERSIVESUPPORT,
    GUID_TFCAT_TIPCAP_SYSTRAYSUPPORT,
];

fn clsid_key() -> String {
    format!("SOFTWARE\\Classes\\CLSID\\{{{:?}}}", CLSID_HAJIKU)
}

fn set_string(key: HKEY, name: Option<&str>, value: &str) -> Result<()> {
    let v = wide_z(value);
    let bytes = unsafe { std::slice::from_raw_parts(v.as_ptr() as *const u8, v.len() * 2) };
    let name_w = name.map(wide_z);
    let pname = name_w.as_ref().map(|n| PCWSTR(n.as_ptr())).unwrap_or(PCWSTR::null());
    unsafe { RegSetValueExW(key, pname, None, REG_SZ, Some(bytes)).ok() }
}

fn create_key(path: &str) -> Result<HKEY> {
    let p = wide_z(path);
    let mut key = HKEY::default();
    unsafe {
        RegCreateKeyExW(HKEY_LOCAL_MACHINE, PCWSTR(p.as_ptr()), None, PCWSTR::null(), REG_OPTION_NON_VOLATILE, KEY_WRITE, None, &mut key, None)
            .ok()?;
    }
    Ok(key)
}

pub fn register() -> Result<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    // COM サーバ
    let key = create_key(&clsid_key())?;
    set_string(key, None, DESCRIPTION)?;
    let inproc = create_key(&format!("{}\\InprocServer32", clsid_key()))?;
    set_string(inproc, None, &dll_path().to_string_lossy())?;
    set_string(inproc, Some("ThreadingModel"), "Apartment")?;
    unsafe {
        let _ = windows::Win32::System::Registry::RegCloseKey(inproc);
        let _ = windows::Win32::System::Registry::RegCloseKey(key);
    }

    unsafe {
        // 言語プロファイル (日本語)
        let mgr: ITfInputProcessorProfileMgr = CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER)?;
        let icon = wide(&dll_path().to_string_lossy());
        mgr.RegisterProfile(&CLSID_HAJIKU, LANGID_JAPANESE, &PROFILE_HAJIKU, &wide(DESCRIPTION), &icon, 0, HKL::default(), 0, true, 0)?;

        let cat: ITfCategoryMgr = CoCreateInstance(&CLSID_TF_CategoryMgr, None, CLSCTX_INPROC_SERVER)?;
        for c in CATEGORIES {
            cat.RegisterCategory(&CLSID_HAJIKU, &c, &CLSID_HAJIKU)?;
        }
    }
    Ok(())
}

pub fn unregister() -> Result<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if let Ok(cat) = CoCreateInstance::<_, ITfCategoryMgr>(&CLSID_TF_CategoryMgr, None, CLSCTX_INPROC_SERVER) {
            for c in CATEGORIES {
                let _ = cat.UnregisterCategory(&CLSID_HAJIKU, &c, &CLSID_HAJIKU);
            }
        }
        if let Ok(mgr) =
            CoCreateInstance::<_, ITfInputProcessorProfileMgr>(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER)
        {
            let _ = mgr.UnregisterProfile(&CLSID_HAJIKU, LANGID_JAPANESE, &PROFILE_HAJIKU, 0);
        }
        let p = wide_z(&clsid_key());
        let _ = RegDeleteTreeW(HKEY_LOCAL_MACHINE, PCWSTR(p.as_ptr()));
    }
    Ok(())
}
