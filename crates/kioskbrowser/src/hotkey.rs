//! Keys that work whatever has the focus, also while the page hangs.

use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey,
    UnregisterHotKey,
};
use windows::Win32::UI::WindowsAndMessaging::{MSG, WM_HOTKEY};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Keys {
    modifiers: HOT_KEY_MODIFIERS,
    key: u32,
}

/// `Ctrl+Alt+Shift+Q`, `F11`. Empty: none.
pub fn parse(text: &str) -> Result<Option<Keys>, String> {
    if text.trim().is_empty() {
        return Ok(None);
    }
    let wrong = |why: &str| format!("hotkey \"{text}\": {why}");
    let mut modifiers = HOT_KEY_MODIFIERS::default();
    let mut key = None;
    for part in text.split('+').map(|part| part.trim().to_ascii_uppercase()) {
        match part.as_str() {
            "CTRL" => modifiers |= MOD_CONTROL,
            "ALT" => modifiers |= MOD_ALT,
            "SHIFT" => modifiers |= MOD_SHIFT,
            "WIN" => modifiers |= MOD_WIN,
            _ if key.is_some() => {
                return Err(wrong("only one key besides Ctrl, Alt, Shift and Win"));
            }
            name => {
                let number = name
                    .strip_prefix('F')
                    .and_then(|number| number.parse::<u32>().ok());
                key = Some(match (name.as_bytes(), number) {
                    (_, Some(number @ 1..=24)) => 0x6F + number,
                    ([one], _) if one.is_ascii_alphanumeric() => u32::from(*one),
                    _ => return Err(wrong("use a letter, a digit or F1 to F24")),
                });
            }
        }
    }
    let key = key.ok_or_else(|| wrong("no key"))?;
    if modifiers == HOT_KEY_MODIFIERS::default() && key < 0x70 {
        return Err(wrong(
            "a letter or digit needs Ctrl, Alt or Win, or nobody could type it",
        ));
    }
    Ok(Some(Keys { modifiers, key }))
}

/// For the calling thread. Fails when another program has taken the keys.
pub fn register(id: i32, keys: Keys) -> windows::core::Result<()> {
    unsafe { RegisterHotKey(None, id, keys.modifiers | MOD_NOREPEAT, keys.key) }
}

pub fn unregister(id: i32) {
    let _ = unsafe { UnregisterHotKey(None, id) };
}

/// The number of the pressed hotkey, if that is what this message is.
///
/// # Safety
/// `message` must point to a Windows message.
pub unsafe fn pressed(message: *const std::ffi::c_void) -> Option<i32> {
    let message = unsafe { &*message.cast::<MSG>() };
    (message.message == WM_HOTKEY).then_some(message.wParam.0 as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_read() {
        let keys = |text| parse(text).unwrap();
        assert_eq!(keys(" "), None);
        assert_eq!(
            keys("ctrl + Alt+Shift+q"),
            Some(Keys {
                modifiers: MOD_CONTROL | MOD_ALT | MOD_SHIFT,
                key: 0x51
            })
        );
        assert_eq!(
            keys("F11"),
            Some(Keys {
                modifiers: HOT_KEY_MODIFIERS::default(),
                key: 0x7A
            })
        );
        assert_eq!(
            keys("Ctrl+F"),
            Some(Keys {
                modifiers: MOD_CONTROL,
                key: 0x46
            })
        );
        for wrong in ["Q", "Ctrl", "Ctrl+A+B", "Ctrl+Esc", "F25", "Ctrl+é"] {
            assert!(parse(wrong).unwrap_err().contains(wrong), "{wrong}");
        }
    }
}
