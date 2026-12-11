//! Finding video players and opening an episode with one.

use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};

use crate::model::PlayerChoice;

/// A player found on this system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedPlayer {
    pub name: String,
    pub program: String,
    /// Arguments, where `{file}` stands for the episode.
    pub args: Vec<String>,
    /// The system's default for video files.
    pub is_default: bool,
}

/// Players installed here: the default first, then by name.
pub fn detect_players() -> Vec<DetectedPlayer> {
    let mut players = dedupe_players(detect_platform());
    players.sort_by(|a, b| {
        b.is_default.cmp(&a.is_default).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    players
}

/// Opens `file` with the chosen player. The player runs on its own: nothing waits for it.
pub fn launch(choice: &PlayerChoice, file: &Path) -> Result<()> {
    match choice {
        PlayerChoice::SystemDefault => launch_default(file),
        PlayerChoice::Command { name, program, args } => {
            let cmd = build_command(name, program, args, file)?;
            spawn_detached(cmd).with_context(|| format!("Could not start {name}"))
        }
    }
}

/// The command line for a program and its arguments, `{file}` replaced (or the file appended).
fn build_command(name: &str, program: &str, args: &[String], file: &Path) -> Result<Command> {
    if program.trim().is_empty() {
        bail!("No program is set for {name}.");
    }
    let file_str = file.to_string_lossy();
    let mut has_placeholder = false;
    let mut argv: Vec<std::ffi::OsString> = Vec::new();
    for arg in args {
        if arg.contains("{file}") {
            has_placeholder = true;
            argv.push(arg.replace("{file}", &file_str).into());
        } else {
            argv.push(arg.into());
        }
    }
    if !has_placeholder {
        argv.push(file.as_os_str().to_owned());
    }
    let mut cmd = Command::new(program);
    cmd.args(argv);
    Ok(cmd)
}

/// The system's default program for the file.
#[cfg(windows)]
fn launch_default(file: &Path) -> Result<()> {
    open_with_default(file)
}

/// The default handler's `Exec` is resolved and run directly (no `xdg-open` script in between);
/// when that fails, `xdg-open` runs.
#[cfg(not(windows))]
fn launch_default(file: &Path) -> Result<()> {
    #[cfg(unix)]
    if let Some(entry) = default_handler(file) {
        let launched = build_command(&entry.name, &entry.program, &entry.args, file).and_then(spawn_detached);
        match launched {
            Ok(()) => return Ok(()),
            Err(e) => log::warn!("default player {} did not start: {e:#}", entry.name),
        }
    }
    open_with_default(file)
}

/// Opens `file` with whatever the system uses for it: `xdg-open` on Linux, the shell's `open`
/// verb on Windows. (The UI may use GPUI's `open_with_system` instead.)
pub fn open_with_default(file: &Path) -> Result<()> {
    #[cfg(windows)]
    let cmd = {
        // `rundll32 url.dll,FileProtocolHandler <path>` takes the path as one argument with no
        // cmd.exe quoting rules, and opens it with the file's default program.
        let mut cmd = Command::new("rundll32");
        cmd.arg("url.dll,FileProtocolHandler").arg(file);
        cmd
    };
    #[cfg(not(windows))]
    let cmd = {
        let mut cmd = Command::new(if cfg!(target_os = "macos") { "open" } else { "xdg-open" });
        cmd.arg(file);
        cmd
    };
    spawn_detached(cmd).context("Could not open the file with the system's default program")
}

/// Opens a web address in the default browser (`xdg-open` on Linux, the shell's URL handler on
/// Windows). Returns once the opener has started.
pub fn open_url(url: &str) -> Result<()> {
    #[cfg(windows)]
    let cmd = {
        let mut cmd = Command::new("rundll32");
        cmd.arg("url.dll,FileProtocolHandler").arg(url);
        cmd
    };
    #[cfg(not(windows))]
    let cmd = {
        let mut cmd = Command::new(if cfg!(target_os = "macos") { "open" } else { "xdg-open" });
        cmd.arg(url);
        cmd
    };
    spawn_detached(cmd).context("Could not open the browser")
}

/// Starts the command with no console or input, independent of tana: it keeps running when
/// tana exits.
fn spawn_detached(mut cmd: Command) -> Result<()> {
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP: no console, and not tied to ours.
        cmd.creation_flags(0x0000_0008 | 0x0000_0200);
    }
    let mut child = cmd.spawn()?;
    #[cfg(target_os = "linux")]
    let program = cmd.get_program().to_owned();
    // Reap it when it exits, so no zombie remains on Unix.
    let _ = std::thread::Builder::new().name("tana-reap".into()).stack_size(64 * 1024).spawn(move || {
        #[cfg(target_os = "linux")]
        move_to_own_scope(Path::new(&program), child.id());
        let _ = child.wait();
    });
    Ok(())
}

/// Desktops add up memory and CPU per systemd unit, and a child starts in its parent's unit, so
/// a player would be reported as part of tana. This moves the process into a scope of its own.
/// Without a systemd user session nothing happens.
#[cfg(target_os = "linux")]
fn move_to_own_scope(program: &Path, pid: u32) {
    let (unit, pid) = (scope_name(program, pid), pid.to_string());
    let _ = Command::new("busctl")
        .args(["--user", "--quiet", "call", "org.freedesktop.systemd1", "/org/freedesktop/systemd1"])
        .args(["org.freedesktop.systemd1.Manager", "StartTransientUnit", "ssa(sv)a(sa(sv))"])
        .args([unit.as_str(), "fail", "3", "PIDs", "au", "1", pid.as_str()])
        .args(["Slice", "s", "app.slice", "CollectMode", "s", "inactive-or-failed", "0"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// `app-<program>-<pid>.scope`, the form desktops read the application's name from. Anything but
/// letters, digits, `_` and `.` is escaped, because `-` separates the parts.
#[cfg(target_os = "linux")]
fn scope_name(program: &Path, pid: u32) -> String {
    let name = program.file_name().unwrap_or_default().to_string_lossy();
    let escaped: String = name
        .bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_' | b'.' => (b as char).to_string(),
            _ => format!("\\x{b:02x}"),
        })
        .collect();
    format!("app-{escaped}-{pid}.scope")
}

// ---------------------------------------------------------------------------------------------
// Linux: .desktop files

/// What `[Desktop Entry]` of a .desktop file says that matters here.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(windows, allow(dead_code))]
struct DesktopEntry {
    name: String,
    program: String,
    args: Vec<String>,
}

/// Parses a .desktop file; `None` unless it is a visible application that opens `video/*`.
#[cfg_attr(windows, allow(dead_code))]
fn parse_desktop(text: &str) -> Option<DesktopEntry> {
    parse_desktop_with(text, true)
}

/// Same, but the `video/*` MIME type is only required when `require_video` is set: the system's
/// default handler for a file is trusted to open it.
#[cfg_attr(windows, allow(dead_code))]
fn parse_desktop_with(text: &str, require_video: bool) -> Option<DesktopEntry> {
    let mut in_entry = false;
    let (mut kind, mut name, mut exec, mut mime) = (None, None, None, String::new());
    let mut categories: Option<String> = None;
    let mut hidden = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let value = value.trim();
        match key.trim() {
            "Type" => kind = Some(value.to_string()),
            "Name" => name = Some(value.to_string()),
            "Exec" => exec = Some(value.to_string()),
            "MimeType" => mime = value.to_string(),
            "Categories" => categories = Some(value.to_string()),
            "NoDisplay" | "Hidden" if value.eq_ignore_ascii_case("true") => hidden = true,
            _ => {}
        }
    }
    if hidden || kind.as_deref() != Some("Application") {
        return None;
    }
    if require_video
        && (!mime.split(';').any(|m| m.trim().starts_with("video/"))
            || categories.as_deref().is_some_and(|c| !is_player_category(c)))
    {
        return None;
    }
    let mut tokens = tokenize_exec(&exec?);
    if tokens.is_empty() {
        return None;
    }
    let program = tokens.remove(0);
    Some(DesktopEntry { name: name?, program, args: tokens })
}

/// Whether a `Categories=` value describes something that plays video: it says `Player`, and it
/// is not an editor (Kdenlive and friends open video files too, in `AudioVideoEditing`).
fn is_player_category(categories: &str) -> bool {
    let has = |wanted: &str| categories.split(';').any(|c| c.trim() == wanted);
    has("Player") && !has("AudioVideoEditing") && !has("Editor")
}

/// Drops later entries that start the same program (mpv ships `mpv.desktop` and a second entry
/// for the same binary), keeping the first and the system default mark of any of them.
/// A launcher such as `flatpak run <app>` is told apart by its arguments.
fn dedupe_players(players: Vec<DetectedPlayer>) -> Vec<DetectedPlayer> {
    fn key(player: &DetectedPlayer) -> String {
        let program = Path::new(&player.program)
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_else(|| player.program.to_lowercase());
        match program.as_str() {
            "flatpak" | "snap" | "env" | "sh" | "bash" | "gtk-launch" => {
                format!("{program} {}", player.args.join(" "))
            }
            _ => program,
        }
    }
    let mut out: Vec<DetectedPlayer> = Vec::new();
    for player in players {
        match out.iter_mut().find(|p| key(p) == key(&player)) {
            Some(kept) => kept.is_default |= player.is_default,
            None => out.push(player),
        }
    }
    out
}

/// Splits an `Exec=` line into words, honouring double quotes and backslash escapes, and
/// resolves field codes: `%f %F %u %U` become `{file}`, `%%` becomes `%`, others are dropped.
#[cfg_attr(windows, allow(dead_code))]
fn tokenize_exec(exec: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut started = false;
    let mut quoted = false;
    let mut chars = exec.chars().peekable();
    let mut push = |cur: &mut String, started: &mut bool| {
        if *started {
            if !cur.is_empty() {
                words.push(std::mem::take(cur));
            }
            *started = false;
        }
    };
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            '\\' if quoted => {
                if let Some(next) = chars.next() {
                    cur.push(next);
                }
                started = true;
            }
            c if c.is_whitespace() && !quoted => push(&mut cur, &mut started),
            '%' => match chars.next() {
                Some('%') => {
                    cur.push('%');
                    started = true;
                }
                Some('f' | 'F' | 'u' | 'U') => {
                    cur.push_str("{file}");
                    started = true;
                }
                // Other codes (%i %c %k %d ...) have no value here.
                _ => {}
            },
            c => {
                cur.push(c);
                started = true;
            }
        }
    }
    push(&mut cur, &mut started);
    words
}

/// The `applications` folders, the user's first.
#[cfg(unix)]
pub(crate) fn desktop_dirs() -> Vec<std::path::PathBuf> {
    use std::path::PathBuf;
    let mut dirs = Vec::new();
    match std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        Some(home) => dirs.push(PathBuf::from(home).join("applications")),
        None => {
            if let Some(home) = dirs::home_dir() {
                dirs.push(home.join(".local/share/applications"));
            }
        }
    }
    let data_dirs = std::env::var("XDG_DATA_DIRS").ok().filter(|v| !v.is_empty());
    let data_dirs = data_dirs.as_deref().unwrap_or("/usr/local/share:/usr/share");
    dirs.extend(data_dirs.split(':').filter(|d| !d.is_empty()).map(|d| PathBuf::from(d).join("applications")));
    dirs
}

/// `xdg-mime query <args>`: its trimmed output, when it succeeds with any.
#[cfg(unix)]
fn xdg_mime(args: &[&str], arg: &std::ffi::OsStr) -> Option<String> {
    Command::new("xdg-mime")
        .arg("query")
        .args(args)
        .arg(arg)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
}

/// The MIME type of a video file, from its extension (no process needed for the usual ones).
#[cfg(unix)]
fn mime_from_extension(file: &Path) -> Option<&'static str> {
    Some(match file.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "mkv" => "video/x-matroska",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "avi" => "video/x-msvideo",
        "mov" => "video/quicktime",
        "ts" | "m2ts" => "video/mp2t",
        "wmv" => "video/x-ms-wmv",
        "flv" => "video/x-flv",
        "ogm" | "ogv" => "video/ogg",
        _ => return None,
    })
}

/// The .desktop file with this id (`mpv.desktop`, or `kde-mpv.desktop` for `kde/mpv.desktop`) in
/// the first of `dirs` that has it.
#[cfg(unix)]
fn find_desktop_file(id: &str, dirs: &[std::path::PathBuf]) -> Option<std::path::PathBuf> {
    dirs.iter().find_map(|dir| {
        let direct = dir.join(id);
        if direct.is_file() {
            return Some(direct);
        }
        // `a-b.desktop` may live at `a/b.desktop`: try each dash as a folder separator.
        id.match_indices('-').find_map(|(i, _)| {
            let nested = dir.join(&id[..i]).join(&id[i + 1..]);
            nested.is_file().then_some(nested).or_else(|| {
                find_desktop_file(&id[i + 1..], std::slice::from_ref(&dir.join(&id[..i])))
            })
        })
    })
}

/// What the system opens this video file with, from its default `.desktop` entry.
#[cfg(unix)]
fn default_handler(file: &Path) -> Option<DesktopEntry> {
    let mime = mime_from_extension(file)
        .map(str::to_string)
        .or_else(|| xdg_mime(&["filetype"], file.as_os_str()))?;
    let id = xdg_mime(&["default"], mime.as_ref())?;
    let path = find_desktop_file(&id, &desktop_dirs())?;
    parse_desktop_with(&std::fs::read_to_string(path).ok()?, false)
}

#[cfg(unix)]
fn detect_platform() -> Vec<DetectedPlayer> {
    let default_id = xdg_mime(&["default"], "video/x-matroska".as_ref());

    let mut seen = std::collections::HashSet::new();
    let mut players = Vec::new();
    // User dir first: its entry wins over a system one with the same id.
    for dir in desktop_dirs() {
        scan_desktop_dir(&dir, &dir, &mut seen, &mut players, default_id.as_deref());
    }
    players
}

#[cfg(unix)]
fn scan_desktop_dir(
    root: &Path,
    dir: &Path,
    seen: &mut std::collections::HashSet<String>,
    players: &mut Vec<DetectedPlayer>,
    default_id: Option<&str>,
) {
    let Ok(read) = std::fs::read_dir(dir) else { return };
    let mut paths: Vec<_> = read.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            scan_desktop_dir(root, &path, seen, players, default_id);
            continue;
        }
        if path.extension().and_then(|e| e.to_str()) != Some("desktop") {
            continue;
        }
        // The desktop-file id: the path under `applications/` with `/` as `-`.
        let Ok(rel) = path.strip_prefix(root) else { continue };
        let id = rel.to_string_lossy().replace('/', "-");
        if !seen.insert(id.clone()) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        let Some(entry) = parse_desktop(&text) else { continue };
        players.push(DetectedPlayer {
            name: entry.name,
            program: entry.program,
            args: entry.args,
            is_default: default_id == Some(id.as_str()),
        });
    }
}

// ---------------------------------------------------------------------------------------------
// Windows: known install paths

#[cfg(windows)]
fn detect_platform() -> Vec<DetectedPlayer> {
    use std::path::PathBuf;

    let env_dir = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let mut bases: Vec<PathBuf> = Vec::new();
    bases.extend(env_dir("ProgramFiles"));
    bases.extend(env_dir("ProgramFiles(x86)"));
    bases.extend(env_dir("LOCALAPPDATA").map(|p| p.join("Programs")));

    // (name, paths relative to each base)
    let known: [(&str, &[&str]); 5] = [
        ("mpv", &["mpv\\mpv.exe"]),
        ("mpv.net", &["mpv.net\\mpvnet.exe"]),
        ("VLC", &["VideoLAN\\VLC\\vlc.exe"]),
        ("MPC-HC", &["MPC-HC\\mpc-hc64.exe", "MPC-HC\\mpc-hc.exe"]),
        ("PotPlayer", &["DAUM\\PotPlayer\\PotPlayerMini64.exe", "DAUM\\PotPlayer\\PotPlayerMini.exe"]),
    ];
    let mut players = Vec::new();
    let add = |name: &str, path: PathBuf, players: &mut Vec<DetectedPlayer>| {
        players.push(DetectedPlayer {
            name: name.to_string(),
            program: path.to_string_lossy().into_owned(),
            args: vec!["{file}".to_string()],
            is_default: false,
        });
    };
    for (name, rels) in known {
        if let Some(path) = bases.iter().flat_map(|b| rels.iter().map(move |r| b.join(r))).find(|p| p.is_file()) {
            add(name, path, &mut players);
        }
    }
    if let Some(path) = bases
        .iter()
        .flat_map(|b| ["MPC-BE x64\\mpc-be64.exe", "MPC-BE\\mpc-be.exe"].map(|r| b.join(r)))
        .find(|p| p.is_file())
    {
        add("MPC-BE", path, &mut players);
    }
    // Scoop installs mpv under the user profile.
    if !players.iter().any(|p| p.name == "mpv") {
        if let Some(path) = env_dir("USERPROFILE").map(|p| p.join("scoop\\apps\\mpv\\current\\mpv.exe")).filter(|p| p.is_file()) {
            add("mpv", path, &mut players);
        }
    }
    // Anywhere on PATH.
    if !players.iter().any(|p| p.name == "mpv") {
        if let Some(path) = std::env::var_os("PATH")
            .into_iter()
            .flat_map(|paths| std::env::split_paths(&paths).collect::<Vec<_>>())
            .map(|d| d.join("mpv.exe"))
            .find(|p| p.is_file())
        {
            add("mpv", path, &mut players);
        }
    }
    players
}

#[cfg(not(any(unix, windows)))]
fn detect_platform() -> Vec<DetectedPlayer> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    const MPV: &str = "[Desktop Entry]
Type=Application
Name=mpv Media Player
Name[es]=Reproductor mpv
Exec=mpv --player-operation-mode=pseudo-gui -- %U
MimeType=video/mp4;video/x-matroska;audio/mpeg;
";

    #[test]
    fn parses_a_player() {
        let e = parse_desktop(MPV).unwrap();
        assert_eq!(e.name, "mpv Media Player");
        assert_eq!(e.program, "mpv");
        assert_eq!(e.args, ["--player-operation-mode=pseudo-gui", "--", "{file}"]);
    }

    #[test]
    fn skips_hidden_non_video_and_non_apps() {
        assert!(parse_desktop(&format!("{MPV}NoDisplay=true\n")).is_none());
        assert!(parse_desktop(&format!("{MPV}Hidden=true\n")).is_none());
        assert!(parse_desktop(&MPV.replace("Application", "Link")).is_none());
        assert!(parse_desktop(&MPV.replace("video/mp4;video/x-matroska;", "audio/flac;")).is_none());
        assert!(parse_desktop(&MPV.replace("MimeType", "X-Other")).is_none());
    }

    #[test]
    fn video_editors_and_non_players_are_not_listed() {
        let with = |categories: &str| format!("{MPV}Categories={categories}\n");
        assert!(parse_desktop(&with("AudioVideo;Player;Video;")).is_some());
        assert!(parse_desktop(&with("GTK;AudioVideo;Video;Player;TV;")).is_some());
        // Kdenlive: video mime types, but an editor.
        assert!(parse_desktop(&with("Qt;KDE;AudioVideo;Video;AudioVideoEditing;")).is_none());
        assert!(parse_desktop(&with("AudioVideo;Player;AudioVideoEditing;")).is_none());
        // A browser claims video types too.
        assert!(parse_desktop(&with("Network;WebBrowser;")).is_none());
        // No Categories at all: nothing to judge by, so it stays.
        assert!(parse_desktop(MPV).is_some());
        // The system's default handler is trusted whatever it says.
        assert!(parse_desktop_with(&with("Network;WebBrowser;"), false).is_some());
    }

    #[test]
    fn the_same_program_is_listed_once() {
        let player = |name: &str, program: &str, args: &[&str], is_default: bool| DetectedPlayer {
            name: name.into(),
            program: program.into(),
            args: args.iter().map(|a| a.to_string()).collect(),
            is_default,
        };
        let found = dedupe_players(vec![
            player("mpv Media Player", "mpv", &["--player-operation-mode=pseudo-gui", "--", "{file}"], false),
            player("Haruna", "haruna", &["{file}"], false),
            player("mpv", "/usr/bin/mpv", &["--profile=builtin-pseudo-gui", "{file}"], true),
            player("Celluloid", "flatpak", &["run", "io.celluloid", "{file}"], false),
            player("VLC", "flatpak", &["run", "org.videolan.VLC", "{file}"], false),
        ]);
        let names: Vec<_> = found.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["mpv Media Player", "Haruna", "Celluloid", "VLC"]);
        assert!(found[0].is_default, "the default mark moves to the kept entry");
    }

    #[test]
    fn only_the_main_group_counts() {
        let text = "[Desktop Entry]
Type=Application
Name=VLC media player
Exec=/usr/bin/vlc --started-from-file %U
MimeType=video/mp4;

[Desktop Action Play]
Name=Other
Exec=vlc --play
NoDisplay=true
";
        let e = parse_desktop(text).unwrap();
        assert_eq!(e.name, "VLC media player");
        assert_eq!(e.program, "/usr/bin/vlc");
    }

    #[test]
    fn flatpak_exec_works_as_is() {
        let text = "[Desktop Entry]
Type=Application
Name=Celluloid
Exec=flatpak run --branch=stable --arch=x86_64 --command=celluloid io.github.celluloid_player.Celluloid @@u %U @@
MimeType=video/x-matroska;
";
        let e = parse_desktop(text).unwrap();
        assert_eq!(e.program, "flatpak");
        assert!(e.args.contains(&"{file}".to_string()));
    }

    #[test]
    fn tokenizes_quotes_and_field_codes() {
        assert_eq!(
            tokenize_exec(r#""/opt/My Player/play" --title "A \"B\"" %f"#),
            ["/opt/My Player/play", "--title", "A \"B\"", "{file}"]
        );
        assert_eq!(tokenize_exec("p %i %c %k --x=100%% %F"), ["p", "--x=100%", "{file}"]);
        assert_eq!(tokenize_exec("p --name=\"a b\"%u"), ["p", "--name=a b{file}"]);
        assert_eq!(tokenize_exec("  p   \"\"  q "), ["p", "q"]);
    }

    #[cfg(unix)]
    #[test]
    fn user_entry_overrides_system_one_and_default_is_first() {
        let base = std::env::temp_dir().join(format!("tana-players-test-{}", std::process::id()));
        let user = base.join("user/applications");
        let sys = base.join("sys/applications");
        std::fs::create_dir_all(&user).unwrap();
        std::fs::create_dir_all(&sys).unwrap();
        std::fs::write(user.join("mpv.desktop"), MPV.replace("mpv Media Player", "Mine")).unwrap();
        std::fs::write(sys.join("mpv.desktop"), MPV).unwrap();
        std::fs::write(sys.join("vlc.desktop"), MPV.replace("mpv Media Player", "VLC").replace("mpv", "vlc")).unwrap();
        let mut seen = std::collections::HashSet::new();
        let mut players = Vec::new();
        for d in [&user, &sys] {
            scan_desktop_dir(d, d, &mut seen, &mut players, Some("vlc.desktop"));
        }
        std::fs::remove_dir_all(&base).unwrap();
        assert_eq!(players.len(), 2);
        assert!(players.iter().any(|p| p.name == "Mine" && !p.is_default));
        assert!(players.iter().any(|p| p.name == "VLC" && p.is_default));
    }

    #[cfg(unix)]
    #[test]
    fn launch_appends_the_file_when_there_is_no_placeholder() {
        let out = std::env::temp_dir().join(format!("tana-launch-test-{}", std::process::id()));
        let choice = PlayerChoice::Command {
            name: "sh".into(),
            program: "sh".into(),
            // Written aside and renamed, so a half-written file is never read.
            args: vec!["-c".into(), "printf %s \"$1\" > \"$0.part\" && mv \"$0.part\" \"$0\"".into(), out.to_string_lossy().into_owned()],
        };
        // `$0` is the out path; the file is appended after it as `$1`.
        launch(&choice, Path::new("/x/ep 1.mkv")).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !out.exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let text = std::fs::read_to_string(&out).unwrap_or_default();
        let _ = std::fs::remove_file(&out);
        assert_eq!(text, "/x/ep 1.mkv");
    }

    #[cfg(unix)]
    #[test]
    fn launch_does_not_wait_for_the_player() {
        let choice = PlayerChoice::Command {
            name: "sh".into(),
            program: "sh".into(),
            args: vec!["-c".into(), "sleep 2".into()],
        };
        let t = std::time::Instant::now();
        launch(&choice, Path::new("/x/ep 1.mkv")).unwrap();
        assert!(t.elapsed() < std::time::Duration::from_secs(1), "{:?}", t.elapsed());
    }

    #[test]
    fn a_missing_program_is_an_error_not_a_panic() {
        let choice = PlayerChoice::Command { name: "x".into(), program: "  ".into(), args: vec![] };
        assert!(launch(&choice, Path::new("/x/ep.mkv")).is_err());
        let choice = PlayerChoice::Command { name: "x".into(), program: "/no/such/player".into(), args: vec![] };
        assert!(launch(&choice, Path::new("/x/ep.mkv")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn finds_mimes_and_the_default_handlers_desktop_file() {
        assert_eq!(
            mime_from_extension(Path::new("[SubsPlease] Yomi no Tsugai - 03 (1080p) [C212B7B5].mkv")),
            Some("video/x-matroska")
        );
        assert_eq!(
            mime_from_extension(Path::new("Blue.Box.S02E01.Deja.Vu.1080p.NF.WEB-DL.DUAL.DDP5.1.H.264-VARYG.MP4")),
            Some("video/mp4")
        );
        assert_eq!(mime_from_extension(Path::new("notes.txt")), None);

        let base = std::env::temp_dir().join(format!("tana-default-test-{}", std::process::id()));
        let apps = base.join("applications");
        std::fs::create_dir_all(apps.join("kde")).unwrap();
        std::fs::write(apps.join("mpv.desktop"), MPV).unwrap();
        std::fs::write(apps.join("kde/haruna.desktop"), MPV).unwrap();
        let dirs = [base.join("missing"), apps.clone()];
        assert_eq!(find_desktop_file("mpv.desktop", &dirs), Some(apps.join("mpv.desktop")));
        assert_eq!(find_desktop_file("kde-haruna.desktop", &dirs), Some(apps.join("kde/haruna.desktop")));
        assert_eq!(find_desktop_file("vlc.desktop", &dirs), None);
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn scope_names_escape_the_separator() {
        assert_eq!(scope_name(Path::new("/usr/bin/mpv"), 42), "app-mpv-42.scope");
        assert_eq!(scope_name(Path::new("xdg-open"), 7), "app-xdg\\x2dopen-7.scope");
    }

    #[test]
    fn the_default_handler_need_not_list_video_mime_types() {
        let text = "[Desktop Entry]\nType=Application\nName=Haruna\nExec=haruna %U\n";
        assert!(parse_desktop(text).is_none());
        let e = parse_desktop_with(text, false).unwrap();
        assert_eq!((e.program.as_str(), e.args.as_slice()), ("haruna", ["{file}".to_string()].as_slice()));
    }
}
