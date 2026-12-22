# tana

A desktop app for Linux and Windows that shows the anime you have downloaded as a poster shelf,
with each show linked to its [AniList](https://anilist.co) entry. Click a show to play its next
episode.

## What it does

- Scans one or more library folders. Shows can sit in nested folders (`Seasonal/`, `Movies/`,
  `Season 1/`) or be loose episode files. It reads the usual release names, like
  `[Group] Title - 01 (1080p)`, `Title.S02E05.1080p.WEB-DL`, `Title 2nd Season`, `Part 2` and
  batches such as `(01-12)`, including episode numbers that keep counting past the first season.
- Matches each show against your AniList list, so sequels, second cours and specials each get the
  right entry. When it can't decide, it leaves the show for you to link by hand, and it won't
  change a link you picked.
- Plays the next episode in your default player or one you choose. mpv, mpv.net, VLC, MPC-HC,
  MPC-BE and PotPlayer are found automatically. It keeps track of what you watched and merges that
  with your AniList progress.
- The home screen shows the show you watched last first, then the rest of what you're following,
  then shows waiting for a new episode and new downloads.
- Show pages take their colours from the show's poster and banner.
- Keyboard: `/` or `Ctrl+F` to filter, arrow keys to move, `Enter` to open a show, `p` to play,
  `Backspace` or `Alt+Left` to go back, `Ctrl+,` for settings.

You only need your AniList username. There is no login, and tana caches your list so it doesn't
have to ask AniList for it every time it starts.

The first time you run a release build, tana adds itself to your application menu (the Start Menu
on Windows), and updates that entry if you later move the program. It never replaces an entry you
made yourself, and if you remove the entry it stays removed.

## Download

Get the latest build for Linux or Windows (x86-64) from the
[releases page](https://github.com/AzuredBlue/tana/releases), unpack it anywhere and run `tana`
(`tana.exe` on Windows). The Linux build needs glibc 2.35 or newer.

## Building

You need a recent stable Rust toolchain (edition 2024).

```sh
cargo build --release          # target/release/tana
```

On Linux, Wayland and X11 libraries are loaded at run time, so no development packages are needed
to build. The folder and program pickers use `kdialog`, `zenity` or `yad` if one is installed.

## Where tana keeps its data

| What | Linux | Windows |
|:--|:--|:--|
| Settings (`user.json`) | `~/.config/tana/` | `%APPDATA%\tana\` |
| AniList cache, posters, banners | `~/.cache/tana/` | `%LOCALAPPDATA%\tana\` |

You can delete the cache folder at any time; tana downloads what it needs again on the next start.

## License

MIT. The bundled Google Sans Flex fonts are under the SIL Open Font License (`crates/kit/assets/fonts/OFL.txt`). The icons are
Material Symbols, under the Apache License 2.0 (`crates/kit/assets/icons/LICENSE.txt`).
