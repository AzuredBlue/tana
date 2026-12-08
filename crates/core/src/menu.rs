//! Adds tana to the application menu, so a downloaded or hand-built binary can be found again.
//! Linux: a .desktop file in the user's data folder. Windows: a Start Menu shortcut. An entry
//! tana did not create is never replaced.

use std::io;

use crate::memory;

/// The window icon for X11: 32x32 RGBA pixels.
pub const WINDOW_ICON_RGBA: &[u8] = include_bytes!("../assets/icon/tana-32.rgba");

/// The icon theme files, relative to `icons/hicolor`.
#[cfg(not(windows))]
const ICONS: [(&str, &[u8]); 6] = [
    ("scalable/apps/tana.svg", include_bytes!("../assets/icon/tana.svg")),
    ("16x16/apps/tana.png", include_bytes!("../assets/icon/tana-16.png")),
    ("24x24/apps/tana.png", include_bytes!("../assets/icon/tana-24.png")),
    ("32x32/apps/tana.png", include_bytes!("../assets/icon/tana-32.png")),
    ("48x48/apps/tana.png", include_bytes!("../assets/icon/tana-48.png")),
    ("256x256/apps/tana.png", include_bytes!("../assets/icon/tana-256.png")),
];

/// Writes or refreshes the menu entry on its own short-lived thread. Does nothing in debug
/// builds, or in runs on test folders and headless runs.
pub fn add_in_background() {
    let test_run = ["TANA_ROOT", "TANA_SCRIPT", "TANA_SCREENSHOT"].iter().any(|v| std::env::var_os(v).is_some());
    if cfg!(debug_assertions) || test_run {
        return;
    }
    let spawned = std::thread::Builder::new().name("tana-menu".into()).stack_size(memory::THREAD_STACK).spawn(|| {
        if let Err(e) = add() {
            eprintln!("tana: could not add tana to the application menu: {e}");
        }
    });
    if let Err(e) = spawned {
        eprintln!("tana: could not add tana to the application menu: {e}");
    }
}

#[cfg(not(windows))]
fn add() -> io::Result<()> {
    let dirs = crate::players::desktop_dirs();
    let Some((user, system)) = dirs.split_first() else { return Ok(()) };
    let ours = write_entry(user, system, &std::env::current_exe()?, &stamp_path())?;
    match user.parent() {
        Some(data) if ours => install_icons(&data.join("icons").join("hicolor")),
        _ => Ok(()),
    }
}

/// Copies the icon into the user's icon theme (`hicolor`), file by file. A file that is already
/// there is left alone, so nothing tana did not create is replaced.
#[cfg(not(windows))]
fn install_icons(hicolor: &std::path::Path) -> io::Result<()> {
    use std::io::Write;
    for (name, data) in ICONS {
        let path = hicolor.join(name);
        if path.symlink_metadata().is_ok() {
            continue;
        }
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => file.write_all(data)?,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Marks a .desktop file as written by tana.
#[cfg(not(windows))]
const MARK: &str = "X-Tana-Managed=true";

/// Remembers that tana made the entry once, so one the user deleted stays deleted. It lives in
/// the config folder: the cache may be cleared at any time.
fn stamp_path() -> std::path::PathBuf {
    crate::paths::config_dir().join("menu-entry")
}

/// Writes `tana.desktop` into `user` (an `applications` folder) for the program at `exe`, unless
/// a `system` folder already has one (a package) or the user's file is not ours. An entry of ours
/// only gets its `Exec=` line updated (and the old generic `Icon=` replaced), so the user's own
/// edits stay. Once `stamp` exists, a missing entry is not made again. Returns whether the user
/// folder holds an entry of ours afterwards.
#[cfg(not(windows))]
fn write_entry(
    user: &std::path::Path,
    system: &[std::path::PathBuf],
    exe: &std::path::Path,
    stamp: &std::path::Path,
) -> io::Result<bool> {
    // The name matches the window's app id, so the desktop ties the window to the entry.
    let file = format!("{}.desktop", crate::paths::APP_NAME);
    if system.iter().any(|dir| dir != user && dir.join(&file).exists()) {
        return Ok(false);
    }
    let text = entry(exe)?;
    let path = user.join(&file);
    if path.is_symlink() {
        return Ok(false);
    }
    let text = match std::fs::read(&path) {
        Ok(old) => {
            let old = String::from_utf8_lossy(&old);
            if !old.lines().any(|l| l.trim() == MARK) {
                return Ok(false);
            }
            let ours = text.lines().find(|l| l.starts_with("Exec=")).unwrap_or_default();
            let mut changed = false;
            let mut seen = false;
            let new: String = old
                .split_inclusive('\n')
                .map(|line| {
                    let body = line.trim_end_matches(['\r', '\n']);
                    if body == OLD_ICON {
                        changed = true;
                        return format!("{ICON}{}", &line[body.len()..]);
                    }
                    if seen || !body.starts_with("Exec=") {
                        return line.to_string();
                    }
                    seen = true;
                    changed |= body != ours;
                    format!("{ours}{}", &line[body.len()..])
                })
                .collect();
            if !changed {
                return Ok(true);
            }
            new
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            if stamp.exists() {
                return Ok(false);
            }
            text
        }
        Err(e) => return Err(e),
    };
    std::fs::create_dir_all(user)?;
    let tmp = user.join(format!("{file}.tmp"));
    std::fs::write(&tmp, text)?;
    crate::store::replace_file(&tmp, &path)?;
    if let Some(dir) = stamp.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(stamp, b"")?;
    Ok(true)
}

#[cfg(not(windows))]
const ICON: &str = "Icon=tana";
/// The icon earlier versions wrote.
#[cfg(not(windows))]
const OLD_ICON: &str = "Icon=applications-multimedia";

#[cfg(not(windows))]
fn entry(exe: &std::path::Path) -> io::Result<String> {
    // The Desktop Entry spec allows no `=` in the program path, and an entry is made of lines.
    let exe = exe
        .to_str()
        .filter(|p| !p.contains(|c: char| c == '=' || c.is_control()))
        .ok_or_else(|| io::Error::other(format!("a menu entry cannot name {}", exe.display())))?;
    Ok(format!(
        "[Desktop Entry]\nType=Application\nName={name}\nComment=Anime shelf\nExec={exec}\n\
         {ICON}\nTerminal=false\nCategories=AudioVideo;Video;\nStartupWMClass={name}\n{MARK}\n",
        name = crate::paths::APP_NAME,
        exec = exec_value(exe),
    ))
}

/// A program path as an `Exec=` value: a quoted argument (`"`, `` ` ``, `$` and `\` take a
/// backslash), with every backslash doubled again as in any string value, and `%` as `%%`.
#[cfg(not(windows))]
fn exec_value(path: &str) -> String {
    let mut out = String::from("\"");
    for c in path.chars() {
        match c {
            '\\' => out.push_str(r"\\\\"),
            '"' | '`' | '$' => {
                out.push_str(r"\\");
                out.push(c);
            }
            '%' => out.push_str("%%"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Creates or repoints the shortcut through the shell's own COM object. The paths come from the
/// environment, so nothing in them is read as script. A shortcut without our description is
/// somebody else's and is left alone.
#[cfg(windows)]
const SHORTCUT_SCRIPT: &str = "\
$ErrorActionPreference = 'Stop'
$link = (New-Object -ComObject WScript.Shell).CreateShortcut($env:TANA_LINK)
$mark = 'Anime shelf (added by tana)'
if ((Test-Path -LiteralPath $env:TANA_LINK) -and (($link.Description -ne $mark) -or ($link.TargetPath -eq $env:TANA_EXE))) { exit 0 }
$link.TargetPath = $env:TANA_EXE
$link.WorkingDirectory = [System.IO.Path]::GetDirectoryName($env:TANA_EXE)
$link.Description = $mark
$link.Save()
";

#[cfg(windows)]
fn add() -> io::Result<()> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};

    let Some(data) = dirs::data_dir() else { return Ok(()) };
    let programs = data.join(r"Microsoft\Windows\Start Menu\Programs");
    let link = programs.join(format!("{}.lnk", crate::paths::APP_NAME));
    let exe = std::env::current_exe()?;
    // The program path last handled: PowerShell is only started when it or the shortcut changes.
    // A stamp without a shortcut means the user removed it.
    let stamp = stamp_path();
    let seen = exe.to_string_lossy();
    let stamped = std::fs::read_to_string(&stamp);
    if (stamped.is_ok() && !link.exists()) || stamped.is_ok_and(|s| s == seen) {
        return Ok(());
    }
    std::fs::create_dir_all(&programs)?;
    let status = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", SHORTCUT_SCRIPT])
        .env("TANA_LINK", &link)
        .env("TANA_EXE", &exe)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        // CREATE_NO_WINDOW: no console flashes up.
        .creation_flags(0x0800_0000)
        .status()?;
    if !status.success() {
        return Err(io::Error::other(format!("PowerShell failed ({status})")));
    }
    std::fs::create_dir_all(crate::paths::config_dir())?;
    std::fs::write(stamp, seen.as_bytes())
}

#[cfg(all(test, not(windows)))]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::store::testutil::TempDir;

    fn read(dir: &Path) -> String {
        std::fs::read_to_string(dir.join("tana.desktop")).unwrap()
    }

    #[test]
    fn exec_paths_are_quoted_and_escaped() {
        assert_eq!(exec_value("/opt/my apps/tana"), r#""/opt/my apps/tana""#);
        assert_eq!(exec_value(r#"/a"b`c$d\e%f/tana"#), r#""/a\\"b\\`c\\$d\\\\e%%f/tana""#);
        assert!(entry(Path::new("/a=b/tana")).is_err());
        assert!(entry(Path::new("/a\nb/tana")).is_err());
    }

    #[test]
    fn writes_a_marked_entry_and_follows_the_binary() {
        let tmp = TempDir::new();
        let user = tmp.0.join("home/applications");
        write_entry(&user, &[], Path::new("/opt/tana"), &tmp.0.join("stamp")).unwrap();
        let first = read(&user);
        assert!(first.starts_with("[Desktop Entry]\nType=Application\nName=tana\n"));
        assert!(first.contains("\nExec=\"/opt/tana\"\n"));
        assert!(first.contains("\nStartupWMClass=tana\n"));
        assert!(first.contains("\nIcon=tana\n"));
        assert!(first.ends_with("\nX-Tana-Managed=true\n"));

        write_entry(&user, &[], Path::new("/new/place/tana"), &tmp.0.join("stamp")).unwrap();
        assert!(read(&user).contains("\nExec=\"/new/place/tana\"\n"));
        assert_eq!(std::fs::read_dir(&user).unwrap().count(), 1);
    }

    #[test]
    fn a_users_edits_to_our_entry_stay() {
        let tmp = TempDir::new();
        let stamp = tmp.0.join("stamp");
        let user = tmp.0.join("apps");
        write_entry(&user, &[], Path::new("/opt/tana"), &stamp).unwrap();
        let edited = read(&user).replace("Name=tana", "Name=My shelf") + "NoDisplay=true\n";
        std::fs::write(user.join("tana.desktop"), &edited).unwrap();

        write_entry(&user, &[], Path::new("/opt/tana"), &stamp).unwrap();
        assert_eq!(read(&user), edited);

        write_entry(&user, &[], Path::new("/new/tana"), &stamp).unwrap();
        let moved = read(&user);
        assert_eq!(moved, edited.replace("\"/opt/tana\"", "\"/new/tana\""));
        assert!(moved.contains("Name=My shelf\n") && moved.contains("NoDisplay=true\n"));
    }

    #[test]
    fn the_old_generic_icon_becomes_ours() {
        let tmp = TempDir::new();
        let stamp = tmp.0.join("stamp");
        let user = tmp.0.join("apps");
        write_entry(&user, &[], Path::new("/opt/tana"), &stamp).unwrap();
        let old = read(&user).replace("Icon=tana", "Icon=applications-multimedia");
        std::fs::write(user.join("tana.desktop"), &old).unwrap();
        assert!(write_entry(&user, &[], Path::new("/opt/tana"), &stamp).unwrap());
        assert_eq!(read(&user), old.replace("Icon=applications-multimedia", "Icon=tana"));

        // an icon the user chose stays
        let chosen = old.replace("Icon=applications-multimedia", "Icon=my-icon");
        std::fs::write(user.join("tana.desktop"), &chosen).unwrap();
        write_entry(&user, &[], Path::new("/opt/tana"), &stamp).unwrap();
        assert_eq!(read(&user), chosen);
    }

    #[test]
    fn icons_are_installed_once_and_never_replace_files() {
        let tmp = TempDir::new();
        let hicolor = tmp.0.join("icons/hicolor");
        install_icons(&hicolor).unwrap();
        for (name, data) in ICONS {
            assert_eq!(std::fs::read(hicolor.join(name)).unwrap(), data);
        }
        let mine = hicolor.join("48x48/apps/tana.png");
        std::fs::write(&mine, b"mine").unwrap();
        install_icons(&hicolor).unwrap();
        assert_eq!(std::fs::read(&mine).unwrap(), b"mine");
    }

    #[test]
    fn the_embedded_icons_are_valid() {
        assert!(ICONS.iter().filter(|(n, _)| n.ends_with(".png")).all(|(_, d)| d.starts_with(b"\x89PNG")));
        assert_eq!(WINDOW_ICON_RGBA.len(), 32 * 32 * 4);
    }

    #[test]
    fn a_deleted_entry_is_not_made_again() {
        let tmp = TempDir::new();
        let stamp = tmp.0.join("config/stamp");
        let user = tmp.0.join("apps");
        write_entry(&user, &[], Path::new("/opt/tana"), &stamp).unwrap();
        std::fs::remove_file(user.join("tana.desktop")).unwrap();
        write_entry(&user, &[], Path::new("/opt/tana"), &stamp).unwrap();
        assert!(!user.join("tana.desktop").exists());
    }

    #[test]
    fn an_unchanged_entry_is_not_rewritten() {
        use std::os::unix::fs::MetadataExt;
        let tmp = TempDir::new();
        write_entry(&tmp.0, &[], Path::new("/opt/tana"), &tmp.0.join("stamp")).unwrap();
        // a rewrite replaces the file, so it would get another inode
        let inode = || std::fs::metadata(tmp.0.join("tana.desktop")).unwrap().ino();
        let before = inode();
        write_entry(&tmp.0, &[], Path::new("/opt/tana"), &tmp.0.join("stamp")).unwrap();
        assert_eq!(inode(), before);
    }

    #[test]
    fn an_entry_that_is_not_ours_is_left_alone() {
        let tmp = TempDir::new();
        let theirs = "[Desktop Entry]\nName=tana\nExec=/somewhere/tana\n";
        std::fs::write(tmp.0.join("tana.desktop"), theirs).unwrap();
        write_entry(&tmp.0, &[], Path::new("/opt/tana"), &tmp.0.join("stamp")).unwrap();
        assert_eq!(read(&tmp.0), theirs);

        // nor a link to a file kept elsewhere
        let linked = tmp.0.join("linked");
        std::fs::create_dir(&linked).unwrap();
        std::os::unix::fs::symlink(tmp.0.join("gone"), linked.join("tana.desktop")).unwrap();
        write_entry(&linked, &[], Path::new("/opt/tana"), &tmp.0.join("stamp")).unwrap();
        assert!(linked.join("tana.desktop").is_symlink());
        assert!(!tmp.0.join("gone").exists());
    }

    #[test]
    fn a_packaged_entry_means_none_of_our_own() {
        let tmp = TempDir::new();
        let (user, system): (PathBuf, PathBuf) = (tmp.0.join("user"), tmp.0.join("system"));
        std::fs::create_dir(&system).unwrap();
        std::fs::write(system.join("tana.desktop"), "[Desktop Entry]\n").unwrap();
        write_entry(&user, std::slice::from_ref(&system), Path::new("/opt/tana"), &tmp.0.join("stamp")).unwrap();
        assert!(!user.exists());

        // the user's own folder listed in XDG_DATA_DIRS too is not a package
        write_entry(&user, &[], Path::new("/opt/tana"), &tmp.0.join("stamp")).unwrap();
        write_entry(&user, std::slice::from_ref(&user), Path::new("/new/tana"), &tmp.0.join("stamp")).unwrap();
        assert!(read(&user).contains("/new/tana"));
    }
}
