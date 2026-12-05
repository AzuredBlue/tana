//! Lazy clipboard access: external tools on Linux, the Win32 API on Windows. Nothing is
//! touched until the first copy or paste.

#[cfg(target_os = "linux")]
mod imp {
    use std::io::Write;
    use std::process::{Command, Stdio};

    fn out(cmd: &str, args: &[&str]) -> Option<String> {
        let o = Command::new(cmd).args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
        o.status.success().then(|| String::from_utf8_lossy(&o.stdout).into_owned())
    }

    pub fn get() -> Option<String> {
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            if let Some(s) = out("wl-paste", &["--no-newline"]) {
                return Some(s);
            }
        }
        out("xclip", &["-selection", "clipboard", "-o"]).or_else(|| out("xsel", &["--clipboard", "--output"]))
    }

    fn feed(cmd: &str, args: &[&str], s: &str) -> bool {
        let Ok(mut c) = Command::new(cmd).args(args).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() else {
            return false;
        };
        if let Some(mut i) = c.stdin.take() {
            let _ = i.write_all(s.as_bytes());
        }
        // wl-copy forks away by itself; xclip/xsel stay alive to serve the selection.
        std::thread::spawn(move || {
            let _ = c.wait();
        });
        true
    }

    pub fn set(s: &str) -> bool {
        if std::env::var_os("WAYLAND_DISPLAY").is_some() && feed("wl-copy", &[], s) {
            return true;
        }
        feed("xclip", &["-selection", "clipboard", "-i"], s) || feed("xsel", &["--clipboard", "--input"], s)
    }
}

#[cfg(windows)]
mod imp {
    pub fn get() -> Option<String> {
        clipboard_win::get_clipboard_string().ok()
    }
    pub fn set(s: &str) -> bool {
        clipboard_win::set_clipboard_string(s).is_ok()
    }
}

pub fn get() -> Option<String> {
    imp::get()
}

pub fn set(s: &str) -> bool {
    imp::set(s)
}
