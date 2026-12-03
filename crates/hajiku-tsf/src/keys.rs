//! 仮想キー → コアのキー

use hajiku::{mods, KeyInput, SpecialKey};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

/// (キー, 修飾キー)。修飾キーだけ・対応しないキーは None
pub fn map(vk: u32, scan: u32) -> Option<(KeyInput, u32)> {
    let down = |k: VIRTUAL_KEY| unsafe { (GetKeyState(k.0 as i32) as u16 & 0x8000) != 0 };
    let mut m = 0;
    if down(VK_SHIFT) {
        m |= mods::SHIFT;
    }
    if down(VK_CONTROL) {
        m |= mods::CTRL;
    }
    // AltGr (右 Alt) は Ctrl+Alt として届くが、日本語配列では使わないので区別しない
    if down(VK_MENU) {
        m |= mods::ALT;
    }
    if down(VK_LWIN) || down(VK_RWIN) {
        m |= mods::SUPER;
    }
    let k = VIRTUAL_KEY(vk as u16);
    use SpecialKey as S;
    let sp = match k {
        VK_BACK => Some(S::Backspace),
        VK_DELETE => Some(S::Delete),
        VK_RETURN => Some(S::Enter),
        VK_ESCAPE => Some(S::Escape),
        VK_TAB => Some(S::Tab),
        VK_SPACE => Some(S::Space),
        VK_LEFT => Some(S::Left),
        VK_RIGHT => Some(S::Right),
        VK_UP => Some(S::Up),
        VK_DOWN => Some(S::Down),
        VK_HOME => Some(S::Home),
        VK_END => Some(S::End),
        VK_PRIOR => Some(S::PageUp),
        VK_NEXT => Some(S::PageDown),
        VK_F6 => Some(S::F6),
        VK_F7 => Some(S::F7),
        VK_F8 => Some(S::F8),
        VK_F9 => Some(S::F9),
        VK_F10 => Some(S::F10),
        VK_CONVERT => Some(S::Henkan),
        VK_NONCONVERT => Some(S::Muhenkan),
        // ひらがな / カタカナ キー
        VK_KANA | VK_DBE_HIRAGANA | VK_DBE_KATAKANA => Some(S::Kana),
        // 英数 キー
        VK_DBE_ALPHANUMERIC => Some(S::Eisu),
        // 半角 / 全角 キー
        VK_KANJI | VK_DBE_SBCSCHAR | VK_DBE_DBCSCHAR => Some(S::ZenkakuHankaku),
        VK_SHIFT | VK_CONTROL | VK_MENU | VK_LSHIFT | VK_RSHIFT | VK_LCONTROL | VK_RCONTROL | VK_LMENU | VK_RMENU
        | VK_LWIN | VK_RWIN | VK_CAPITAL | VK_NUMLOCK | VK_SCROLL => return None,
        _ => None,
    };
    if let Some(s) = sp {
        return Some((KeyInput::Special(s), m));
    }
    if m & (mods::CTRL | mods::ALT | mods::SUPER) != 0 {
        // ショートカット: 文字は使わない (未確定中なら飲み込むだけ)
        return Some((KeyInput::Char('\u{1}'), m));
    }
    // 配列どおりの文字 (Shift・CapsLock 込み)
    let mut state = [0u8; 256];
    unsafe {
        let _ = GetKeyboardState(&mut state);
    }
    let mut buf = [0u16; 8];
    // 0x4: キーボードの状態 (デッドキー) を変えない
    let n = unsafe { ToUnicode(vk, scan, Some(&state), &mut buf, 0x4) };
    if n == 1 {
        if let Some(c) = char::from_u32(buf[0] as u32) {
            if c >= ' ' && c != '\u{7f}' {
                return Some((KeyInput::Char(c), m));
            }
        }
    }
    None
}
