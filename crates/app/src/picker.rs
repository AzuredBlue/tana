//! Folder and program pickers without a toolkit: the desktop's own dialog is a child process
//! (Linux: kdialog, zenity or yad) or the system dialog (Windows, through `rfd`, built without
//! its default features). Nothing is loaded until the user presses a button. The result comes
//! back on the kit proxy as `Msg::Picked`. Without any tool the UI falls back to a text field
//! for typing a path.

use std::path::PathBuf;

use tana_core::library::ShowKey;
use tana_kit::{Proxy, TextField};

use crate::engine_link::Msg;

/// What the chosen path is for.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    /// Another library folder (app settings, onboarding).
    Library,
    /// The folder of this show (show settings).
    ShowFolder(ShowKey),
    /// The player program (app settings).
    Program,
}

impl Target {
    /// Folders for everything but the player.
    pub fn is_folder(&self) -> bool {
        !matches!(self, Target::Program)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Chosen(PathBuf),
    Cancelled,
    /// No dialog tool on this system: type the path instead.
    Unavailable,
}

/// What the screens keep about the pickers.
#[derive(Default)]
pub struct State {
    /// A dialog is open right now (its button waits).
    pub busy: Option<Target>,
    /// No dialog tool was found: this target is asked for with a text field.
    pub manual: Option<Target>,
    pub field: Option<TextField>,
}

impl State {
    pub fn manual_field(&mut self) -> &mut TextField {
        self.field.get_or_insert_with(|| TextField::new("Type a path"))
    }
}

/// One command line to try: program and arguments.
#[derive(Debug, Clone, PartialEq)]
pub struct Cmd {
    pub program: &'static str,
    pub args: Vec<String>,
}

/// The tools to try, best first: kdialog first on KDE, zenity first elsewhere.
pub fn candidates(folder: bool, kde: bool, start: Option<&str>) -> Vec<Cmd> {
    let start = start.map(str::to_string);
    let kdialog = {
        let mut args = vec![if folder { "--getexistingdirectory" } else { "--getopenfilename" }.to_string()];
        if let Some(s) = &start {
            args.push(s.clone());
        }
        Cmd { program: "kdialog", args }
    };
    let zenity = {
        let mut args = vec!["--file-selection".to_string()];
        if folder {
            args.push("--directory".into());
        }
        if let Some(s) = &start {
            args.push(format!("--filename={s}/"));
        }
        Cmd { program: "zenity", args }
    };
    let yad = {
        let mut args = vec!["--file".to_string()];
        if folder {
            args.push("--directory".into());
        }
        if let Some(s) = &start {
            args.push(format!("--filename={s}/"));
        }
        Cmd { program: "yad", args }
    };
    if kde { vec![kdialog, zenity, yad] } else { vec![zenity, yad, kdialog] }
}

/// What a dialog printed: the first line, when there is one.
pub fn parse_output(stdout: &[u8]) -> Option<PathBuf> {
    let text = String::from_utf8_lossy(stdout);
    let line = text.lines().next()?.trim_end_matches(['\r', '\n']);
    let line = line.trim();
    if line.is_empty() { None } else { Some(PathBuf::from(line)) }
}

#[cfg(not(windows))]
fn run_dialog(target: &Target) -> Outcome {
    use std::process::{Command, Stdio};
    let kde = std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.to_ascii_uppercase().contains("KDE"));
    let start = std::env::var("HOME").ok();
    for cmd in candidates(target.is_folder(), kde, start.as_deref()) {
        let out = Command::new(cmd.program).args(&cmd.args).stdin(Stdio::null()).stderr(Stdio::null()).output();
        match out {
            Ok(o) if o.status.success() => {
                return parse_output(&o.stdout).map(Outcome::Chosen).unwrap_or(Outcome::Cancelled);
            }
            // Exit 1 is the user closing the dialog; no other tool is tried.
            Ok(o) if o.status.code() == Some(1) => return Outcome::Cancelled,
            // Not installed, or it could not start (no display for it): try the next one.
            _ => continue,
        }
    }
    Outcome::Unavailable
}

#[cfg(windows)]
fn run_dialog(target: &Target) -> Outcome {
    let dialog = rfd::FileDialog::new();
    let picked = if target.is_folder() {
        dialog.pick_folder()
    } else {
        dialog.add_filter("Programs", &["exe", "bat", "cmd"]).pick_file()
    };
    picked.map(Outcome::Chosen).unwrap_or(Outcome::Cancelled)
}

/// Opens the dialog on its own thread; the answer arrives as `Msg::Picked`.
///
/// `TANA_PICK=<path>|cancel|unavailable` answers at once instead (tests); a scripted run without
/// it answers `Unavailable`, so a test can never open a real dialog on the user's desktop.
pub fn spawn(target: Target, proxy: Proxy<Msg>, scripted: bool) {
    let canned = match std::env::var("TANA_PICK") {
        Ok(v) if v == "cancel" => Some(Outcome::Cancelled),
        Ok(v) if v == "unavailable" => Some(Outcome::Unavailable),
        Ok(v) if !v.is_empty() => Some(Outcome::Chosen(PathBuf::from(v))),
        _ => scripted.then_some(Outcome::Unavailable),
    };
    if let Some(outcome) = canned {
        proxy.send(Msg::Picked(target, outcome));
        return;
    }
    let spawned = std::thread::Builder::new().name("picker".into()).spawn({
        let (target, proxy) = (target.clone(), proxy.clone());
        move || {
            let outcome = run_dialog(&target);
            proxy.send(Msg::Picked(target, outcome));
        }
    });
    if spawned.is_err() {
        proxy.send(Msg::Picked(target, Outcome::Unavailable));
    }
}

/// A typed path made absolute-looking and checked: `~` is the home folder, quotes are dropped.
pub fn clean_typed(text: &str) -> Option<PathBuf> {
    let t = text.trim().trim_matches(['"', '\'']).trim();
    if t.is_empty() {
        return None;
    }
    if let Some(rest) = t.strip_prefix('~')
        && (rest.is_empty() || rest.starts_with(['/', '\\']))
        && let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))
    {
        return Some(PathBuf::from(home).join(rest.trim_start_matches(['/', '\\'])));
    }
    Some(PathBuf::from(tana_core::scan::strip_verbatim(t).into_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kde_prefers_kdialog_others_zenity() {
        let kde = candidates(true, true, None);
        assert_eq!(kde[0].program, "kdialog");
        assert_eq!(kde[0].args, ["--getexistingdirectory"]);
        let other = candidates(true, false, None);
        assert_eq!(other.iter().map(|c| c.program).collect::<Vec<_>>(), ["zenity", "yad", "kdialog"]);
        assert_eq!(other[0].args, ["--file-selection", "--directory"]);
    }

    #[test]
    fn file_mode_has_no_directory_flag() {
        let c = candidates(false, true, Some("/home/x"));
        assert_eq!(c[0].args, ["--getopenfilename", "/home/x"]);
        assert_eq!(c[1].args, ["--file-selection", "--filename=/home/x/"]);
        assert!(!c[2].args.contains(&"--directory".to_string()));
    }

    #[test]
    fn output_is_the_first_line() {
        assert_eq!(parse_output(b"/mnt/anime\n"), Some(PathBuf::from("/mnt/anime")));
        assert_eq!(parse_output(b"\n"), None);
        assert_eq!(parse_output(b""), None);
        assert_eq!(parse_output(b"  /a b/c \r\n"), Some(PathBuf::from("/a b/c")));
    }

    #[test]
    fn typed_paths_are_cleaned() {
        assert_eq!(clean_typed("  \"/mnt/anime\" "), Some(PathBuf::from("/mnt/anime")));
        assert_eq!(clean_typed("   "), None);
        assert_eq!(clean_typed("'D:\\Anime'"), Some(PathBuf::from("D:\\Anime")));
        assert_eq!(clean_typed(r"\\?\D:\Anime"), Some(PathBuf::from(r"D:\Anime")));
    }
}
