//! Starting with Windows: an entry in the signed-in user's own list, the one Task Manager shows too.

use std::ffi::c_void;
use std::path::Path;

use windows::Win32::Foundation::ERROR_FILE_NOT_FOUND;
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_BINARY, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW,
    RegSetKeyValueW,
};
use windows::core::{HSTRING, Result};

const NAME: &str = "Kiosk Browser";

pub struct Startup {
    /// What Windows runs at sign-in.
    list: HSTRING,
    /// Where Task Manager notes what the user switched off there.
    switched: HSTRING,
    command: String,
}

impl Startup {
    /// `trial`: the name of a test copy, which gets a list of its own that Windows does not read.
    pub fn new(exe: &Path, args: &[String], trial: Option<&str>) -> Self {
        let line = command(exe, args);
        if let Some(name) = trial {
            let root = format!(r"Software\kioskbrowser-test\{name}");
            return Self::at(&format!(r"{root}\Run"), &format!(r"{root}\Approved"), line);
        }
        Self::at(
            r"Software\Microsoft\Windows\CurrentVersion\Run",
            r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run",
            line,
        )
    }

    fn at(list: &str, switched: &str, command: String) -> Self {
        Self {
            list: list.into(),
            switched: switched.into(),
            command,
        }
    }

    /// Whether this very program, started this way, is on the list. Another copy's entry does not count.
    pub fn is_on(&self) -> bool {
        self.entry()
            .is_some_and(|entry| entry.eq_ignore_ascii_case(&self.command))
            && !self.switched_off()
    }

    pub fn set(&self, on: bool) -> Result<()> {
        let name = HSTRING::from(NAME);
        // Else an old "off" in Task Manager would win over the new entry.
        let forgotten = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, &self.switched, &name) };
        if forgotten != ERROR_FILE_NOT_FOUND {
            forgotten.ok()?;
        }
        if on {
            let text: Vec<u16> = self.command.encode_utf16().chain([0]).collect();
            return unsafe {
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    &self.list,
                    &name,
                    REG_SZ.0,
                    Some(text.as_ptr().cast::<c_void>()),
                    size_of_val(text.as_slice()) as u32,
                )
            }
            .ok();
        }
        let gone = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, &self.list, &name) };
        if gone == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        gone.ok()
    }

    /// Before this program is removed: its entry goes, whatever it is started with. Another copy's entry stays.
    pub fn forget(&self) -> Result<()> {
        let ours = self.entry().is_some_and(|entry| {
            entry
                .get(..self.command.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(&self.command))
        });
        if ours { self.set(false) } else { Ok(()) }
    }

    fn entry(&self) -> Option<String> {
        let mut text = vec![0_u16; 4096];
        let mut size = size_of_val(text.as_slice()) as u32;
        unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                &self.list,
                &HSTRING::from(NAME),
                RRF_RT_REG_SZ,
                None,
                Some(text.as_mut_ptr().cast()),
                Some(&mut size),
            )
        }
        .ok()
        .ok()?;
        let end = text.iter().position(|unit| *unit == 0)?;
        Some(String::from_utf16_lossy(&text[..end]))
    }

    fn switched_off(&self) -> bool {
        let mut state = [0_u8; 64];
        let mut size = state.len() as u32;
        let read = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                &self.switched,
                &HSTRING::from(NAME),
                RRF_RT_REG_BINARY,
                None,
                Some(state.as_mut_ptr().cast()),
                Some(&mut size),
            )
        };
        read.is_ok() && state[0] & 1 == 1
    }
}

/// The line that starts the program the way it was started now.
fn command(exe: &Path, args: &[String]) -> String {
    let mut line = quoted(&exe.to_string_lossy());
    let mut path_next = false;
    for arg in args {
        line.push(' ');
        // Windows starts it in another folder: a path from here would not be found.
        let full = std::path::absolute(arg).ok().filter(|_| path_next);
        line.push_str(&match full {
            Some(path) => quoted(&path.to_string_lossy()),
            None => quoted(arg),
        });
        path_next = arg == "--config";
    }
    line
}

fn quoted(arg: &str) -> String {
    let safe = arg.replace('"', "\\\"");
    // A backslash before the closing quote would undo it.
    let tail = safe.len() - safe.trim_end_matches('\\').len();
    format!("\"{safe}{}\"", "\\".repeat(tail))
}

#[cfg(test)]
mod tests {
    use windows::Win32::System::Registry::{REG_BINARY, RegDeleteTreeW};

    use super::*;

    #[test]
    fn the_line_starts_it_the_same_way() {
        let line = command(
            Path::new(r"C:\Kiosk Browser\kioskbrowser.exe"),
            &["--config".into(), "lobby.toml".into(), "--windowed".into()],
        );
        let config = std::env::current_dir().unwrap().join("lobby.toml");
        assert_eq!(
            line,
            format!(
                r#""C:\Kiosk Browser\kioskbrowser.exe" "--config" "{}" "--windowed""#,
                config.display()
            )
        );
        assert_eq!(quoted(r"D:\"), r#""D:\\""#);
    }

    #[test]
    fn a_test_copy_leaves_the_real_list_alone() {
        let list = |trial| {
            Startup::new(Path::new("a.exe"), &[], trial)
                .list
                .to_string()
        };
        assert!(list(None).ends_with(r"CurrentVersion\Run"));
        assert_eq!(list(Some("x")), r"Software\kioskbrowser-test\x\Run");
    }

    /// In keys of its own: the real list is left alone.
    #[test]
    fn on_and_off() {
        let root = format!(r"Software\kioskbrowser-test-{}", std::process::id());
        let (list, switched) = (format!(r"{root}\Run"), format!(r"{root}\Approved"));
        let startup = Startup::at(&list, &switched, r#""C:\a.exe""#.into());
        assert!(!startup.is_on());
        startup.set(false).unwrap();
        startup.set(true).unwrap();
        assert!(startup.is_on());
        let copy = Startup::at(&list, &switched, r#""D:\b.exe""#.into());
        assert!(!copy.is_on(), "another copy's entry");
        copy.forget().unwrap();
        assert!(startup.is_on(), "not its own to remove");
        Startup::at(&list, &switched, r#""C:\a.exe" "--config" "b.toml""#.into())
            .set(true)
            .unwrap();
        startup.forget().unwrap();
        assert_eq!(startup.entry(), None);
        startup.forget().unwrap();
        startup.set(true).unwrap();

        // Switched off in Task Manager.
        let off = [3_u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                &HSTRING::from(&switched),
                &HSTRING::from(NAME),
                REG_BINARY.0,
                Some(off.as_ptr().cast()),
                12,
            )
        }
        .ok()
        .unwrap();
        assert!(!startup.is_on());
        startup.set(true).unwrap();
        assert!(startup.is_on(), "asked for again");
        startup.set(false).unwrap();
        assert!(!startup.is_on());
        let _ = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(root)) };
    }
}
