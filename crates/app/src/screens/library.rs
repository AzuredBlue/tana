//! Library grid: the shows of one library as a justified poster grid, in
//! sections when the library has subfolders, sorted, narrowed by the top bar's filter. Only the
//! cards near the visible area are drawn (and their posters decoded).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use tana_core::library::{Shelf, Show};
use tana_core::parse::parse_file_name;
use tana_kit::ui::id;
use tana_kit::{Align, Button, ButtonSize, ButtonVariant, HScroll, Icon, MenuItem, MenuResult, Rect, Scroll, Ui};

use super::card;
use crate::action::Action;
use crate::state::{AppState, Route};
use crate::theme::*;

/// Name of the section that holds the shows AniList has no entry for.
pub const NOT_MATCHED: &str = "Not matched";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sort {
    #[default]
    Title,
    RecentlyAdded,
    RecentlyWatched,
    UnwatchedFirst,
}

impl Sort {
    pub const ALL: [Sort; 4] = [Sort::Title, Sort::RecentlyAdded, Sort::RecentlyWatched, Sort::UnwatchedFirst];

    /// The name the sort is saved under (`Settings::library_sort`).
    pub fn key(self) -> &'static str {
        match self {
            Sort::Title => "title",
            Sort::RecentlyAdded => "recently-added",
            Sort::RecentlyWatched => "recently-watched",
            Sort::UnwatchedFirst => "unwatched-first",
        }
    }

    pub fn from_key(k: &str) -> Option<Sort> {
        Sort::ALL.into_iter().find(|s| s.key() == k)
    }

    pub fn label(self) -> &'static str {
        match self {
            Sort::Title => "Title",
            Sort::RecentlyAdded => "Recently added",
            Sort::RecentlyWatched => "Recently watched",
            Sort::UnwatchedFirst => "Unwatched first",
        }
    }
}

/// A heading and the shows under it (indices into `shelf.shows`).
#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    pub name: String,
    /// What the chips and headings call it: `name` without the release noise.
    pub label: String,
    pub shows: Vec<usize>,
}

type CacheKey = (u64, String, String, Sort, usize);

struct Cached {
    key: CacheKey,
    sections: Vec<Section>,
    total: usize,
    shown: usize,
}

#[derive(Default)]
pub struct State {
    /// Scroll position per library, kept while the app runs (Back from a show returns to it).
    scroll: HashMap<String, Scroll>,
    menu: bool,
    /// The section a library is narrowed to by its filter chips (absent: "All").
    chip: HashMap<String, String>,
    /// How far each library's line of chips is scrolled.
    chip_scroll: HashMap<String, HScroll>,
    cache: Option<Cached>,
    last_filter: String,
}

// ---- sorting and sections (pure) -------------------------------------------------------------

/// The folders between the library and the show's own folder ("Fall 2025" for
/// `Seasonal/Fall 2025/<show>`), joined with `/`; empty when the show sits right in the library.
pub fn section_name(show: &Show, roots: &[PathBuf]) -> String {
    if show.media.is_none() {
        return NOT_MATCHED.into();
    }
    let Some(folder) = &show.folder else { return String::new() };
    let root = roots.iter().filter(|r| folder.path.starts_with(r)).max_by_key(|r| r.as_os_str().len());
    let Some(rel) = root.and_then(|r| folder.path.strip_prefix(r).ok()) else { return String::new() };
    let parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    // `Seasonal/Fall 2025/Show`: the first folder names the library, the last is the show.
    let skip = usize::from(!show.category.is_empty());
    if parts.len() <= skip + 1 {
        return String::new();
    }
    parts[skip..parts.len() - 1].join("/")
}

/// `(year, season)` of a heading such as "Fall 2025" or "2019", when it holds a year.
fn period(name: &str) -> Option<(i32, u8)> {
    let year = name
        .split(|c: char| !c.is_ascii_digit())
        .filter(|t| t.len() == 4)
        .filter_map(|t| t.parse::<i32>().ok())
        .find(|y| (1900..=2100).contains(y))?;
    let lower = name.to_lowercase();
    let season = [("winter", 0), ("spring", 1), ("summer", 2), ("fall", 3), ("autumn", 3)]
        .iter()
        .find(|(w, _)| lower.contains(w))
        .map_or(0, |(_, r)| *r);
    Some((year, season))
}

/// Section order: shows without a deeper path first, "Not matched" last, the rest newest first
/// when every heading holds a year, else alphabetical.
fn order_sections(names: &mut [String]) {
    let all_years = names.iter().filter(|n| !n.is_empty() && *n != NOT_MATCHED).all(|n| period(n).is_some());
    names.sort_by(|a, b| {
        let rank = |n: &str| if n.is_empty() { 0 } else if n == NOT_MATCHED { 2 } else { 1 };
        rank(a).cmp(&rank(b)).then_with(|| {
            if rank(a) != 1 {
                std::cmp::Ordering::Equal
            } else if all_years {
                period(b).cmp(&period(a)).then_with(|| a.to_lowercase().cmp(&b.to_lowercase()))
            } else {
                a.to_lowercase().cmp(&b.to_lowercase())
            }
        })
    });
}

pub fn sort_shows(shelf: &Shelf, v: &mut [usize], sort: Sort) {
    let shows = &shelf.shows;
    v.sort_by_cached_key(|&i| {
        let s = &shows[i];
        let title = s.title.to_lowercase();
        match sort {
            Sort::Title => (0i64, title),
            Sort::RecentlyAdded => (-s.last_file_at, title),
            Sort::RecentlyWatched => (-s.last_watched_at, title),
            Sort::UnwatchedFirst => (i64::from(s.unwatched_downloaded == 0), title),
        }
    });
}

/// The members of one library (indices into `shelf.shows`) as sorted sections, keeping only the
/// shows `filter` matches.
pub fn build_sections(shelf: &Shelf, members: &[usize], roots: &[PathBuf], sort: Sort, filter: &str) -> Vec<Section> {
    let mut by_name: HashMap<String, Vec<usize>> = HashMap::new();
    let matches = AppState::title_filter(filter);
    for &i in members {
        if filter.is_empty() || matches(&shelf.shows[i]) {
            by_name.entry(section_name(&shelf.shows[i], roots)).or_default().push(i);
        }
    }
    let mut names: Vec<String> = by_name.keys().cloned().collect();
    order_sections(&mut names);
    let labels = section_labels(&names);
    names
        .into_iter()
        .zip(labels)
        .map(|(name, label)| {
            let mut shows = by_name.remove(&name).unwrap_or_default();
            sort_shows(shelf, &mut shows, sort);
            Section { name, label, shows }
        })
        .collect()
}

/// The title in the name of the last folder of a section, and its season. The name as it is when
/// the title is nothing, or all that was left out of it is a number ("Quiet Orbit 100").
fn readable(name: &str) -> (String, Option<u32>) {
    let folder = name.rsplit('/').next().unwrap_or(name);
    let parsed = parse_file_name(folder);
    let title = parsed.title.trim();
    let number_only = folder.strip_prefix(title).is_some_and(|rest| rest.trim().chars().all(|c| c.is_ascii_digit()));
    let title = if title.is_empty() || number_only { folder } else { title };
    (title.to_string(), parsed.season)
}

/// A readable label for each section name. Sections that would read the same are told apart by
/// their season, else keep their full names.
fn section_labels(names: &[String]) -> Vec<String> {
    let read: Vec<(String, Option<u32>)> =
        names.iter().map(|n| if n.is_empty() || n == NOT_MATCHED { (n.clone(), None) } else { readable(n) }).collect();
    let mut labels: Vec<String> = read.iter().map(|(t, _)| t.clone()).collect();
    let twice = |labels: &[String], i: usize| labels.iter().filter(|l| l.to_lowercase() == labels[i].to_lowercase()).count() > 1;
    let shared: Vec<bool> = (0..labels.len()).map(|i| twice(&labels, i)).collect();
    for (i, (title, season)) in read.iter().enumerate() {
        if let (true, Some(n)) = (shared[i], season) {
            labels[i] = format!("{title}, season {n}");
        }
    }
    let shared: Vec<bool> = (0..labels.len()).map(|i| twice(&labels, i)).collect();
    for (i, name) in names.iter().enumerate() {
        if shared[i] {
            labels[i] = name.clone();
        }
    }
    labels
}

/// Headings are drawn when the library has more than one section, or its one section is named.
fn show_headings(sections: &[Section]) -> bool {
    sections.len() > 1 || sections.first().is_some_and(|s| !s.name.is_empty() && s.name != NOT_MATCHED)
}

// ---- drawing ---------------------------------------------------------------------------------

const SECTION_GAP: f32 = 28.0;

#[inline(never)]
pub fn ui(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>) {
    let Route::Library(name) = st.route.clone() else { return };
    let view = st.content;
    let shelf = st.shelf.clone();
    let Some(li) = st.libs.iter().position(|l| l.name == name) else {
        if shelf.provisional {
            card::skeleton_rows(ui, view, 1);
        } else {
            ui.text(view, &format!("Nothing in {name} yet."), &BODY.s, on_surface_variant(), Align::Center);
        }
        return;
    };

    let sort = st.settings.library_sort.get(&name).and_then(|k| Sort::from_key(k)).unwrap_or_default();
    let filter = st.filter.text().trim().to_string();
    let key: CacheKey = (st.shelf_gen, name.clone(), filter.clone(), sort, st.libs[li].count);
    let mut scroll = st.library.scroll.remove(&name).unwrap_or_default();
    let cache = match st.library.cache.take() {
        Some(c) if c.key == key => c,
        _ => {
            let members: Vec<usize> = (0..shelf.shows.len()).filter(|&i| st.assign.get(i) == Some(&Some(li))).collect();
            let sections = build_sections(&shelf, &members, &st.settings.library_dirs, sort, &filter);
            if filter != st.library.last_filter {
                scroll.offset = 0.0;
                st.library.last_filter = filter.clone();
            }
            let shown = sections.iter().map(|s| s.shows.len()).sum();
            Cached { key, sections, total: members.len(), shown }
        }
    };

    let chip = st.library.chip.get(&name).filter(|c| cache.sections.iter().any(|s| s.name == **c)).cloned();
    let mut sort_anchor = None;
    ui.vscroll_inset(id("library-scroll", 0), view, PANE_RADIUS, &mut scroll, |ui, y0| {
        let w = view.w;
        let mut y = y0 + 20.0;

        // the first line: filter chips when the library has named sections, else its name, and
        // the sort button at the right
        let label = format!("Sort: {}", sort.label());
        let button = Button::new(id("sort", 0), &label).trailing_icon(Icon::Drop).variant(ButtonVariant::Tonal).size(ButtonSize::S);
        let bw = button.width(ui);
        let sort_r = Rect::new(w - GUTTER - bw, y, bw, 40.0);
        if button.show(ui, sort_r).clicked {
            st.library.menu = !st.library.menu;
        }
        sort_anchor = Some(sort_r);

        // All and one chip per named section (only when there are several to choose from), on
        // one line that scrolls sideways
        let named: Vec<&Section> = cache.sections.iter().filter(|s| !s.name.is_empty()).collect();
        if named.len() > 1 || (named.len() == 1 && cache.sections.len() > 1) {
            let active = chip.as_deref().filter(|c| named.iter().any(|s| s.name == *c));
            let chips: Vec<_> = std::iter::once((id("chip-all", 0), "All", None))
                .chain(named.iter().enumerate().map(|(i, s)| (id("chip", i as u32), s.label.as_str(), Some(*s))))
                .map(|(key, label, sec)| {
                    let selected = active == sec.map(|s| s.name.as_str());
                    let c = tana_kit::Chip::new(key, label, tana_kit::ChipKind::Filter).selected(selected);
                    let w = c.width(ui);
                    (c, w, sec)
                })
                .collect();
            // the view has room around the chips for their focus rings
            const AIR: f32 = 6.0;
            let view = Rect::new(GUTTER - AIR, y - 2.0, sort_r.x - 8.0 - (GUTTER - AIR), 44.0);
            let content = chips.iter().map(|c| c.1 + 8.0).sum::<f32>() - 8.0 + 2.0 * AIR;
            let strip = st.library.chip_scroll.entry(name.clone()).or_default();
            let mut picked = None;
            ui.hscroll(id("chips", 0), view, strip, content, |ui, r| {
                let mut x = r.x + AIR;
                for (c, cw, sec) in chips {
                    let resp = c.show(ui, Rect::new(x, y + 4.0, cw, 32.0)).chip;
                    if let Some(s) = sec.filter(|s| s.name != s.label) {
                        ui.tooltip(&resp, &s.name);
                    }
                    if resp.clicked {
                        picked = Some(sec.map(|s| s.name.clone()));
                    }
                    x += cw + 8.0;
                }
            });
            // the grid below was still to be drawn from the choice before
            if picked.is_some() {
                ui.request_redraw();
            }
            match picked {
                Some(Some(section)) => {
                    st.library.chip.insert(name.clone(), section);
                }
                Some(None) => {
                    st.library.chip.remove(&name);
                }
                None => {}
            }
        } else {
            let right = sort_r.x - 16.0;
            let b = ui.tx.baseline_in(y, 40.0, &ROW_HEADING.s);
            let tw = ui.tx.draw_ellipsis(ui.p, &name, GUTTER, b, right - GUTTER - 80.0, &ROW_HEADING.s, primary());
            let count = if cache.shown == cache.total { cache.total.to_string() } else { format!("{} of {}", cache.shown, cache.total) };
            ui.tx.draw(ui.p, &count, GUTTER + tw + 10.0, b, &ROW_COUNT.s, on_surface_variant());
        }
        y += 40.0 + 16.0;

        if cache.shown == 0 {
            let top = y + 80.0;
            if filter.is_empty() {
                ui.text(Rect::new(0.0, top, w, 24.0), &format!("Nothing in {name} yet."), &BODY.s, on_surface_variant(), Align::Center);
                let root = st.settings.library_dirs.iter().find(|r| r.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(&name))).cloned();
                if let Some(root) = root {
                    open_folder_button(ui, out, root, Rect::new(0.0, top + 44.0, w, 40.0));
                }
            } else {
                ui.text(Rect::new(0.0, top, w, 24.0), &format!("No shows match \u{201c}{filter}\u{201d}."), &BODY.s, on_surface_variant(), Align::Center);
                let btn = Button::new(id("clear-filter", 0), "Clear filter").variant(ButtonVariant::Filled).size(ButtonSize::S);
                let bw = btn.width(ui);
                if btn.show(ui, Rect::new((w - bw) / 2.0, top + 44.0, bw, 40.0)).clicked {
                    st.filter.clear();
                }
            }
            return top + 120.0 - y0;
        }

        let headings = chip.is_none() && show_headings(&cache.sections);
        let shown: Vec<&Section> = cache.sections.iter().filter(|s| chip.as_ref().is_none_or(|c| s.name == *c)).collect();
        for (si, sec) in shown.into_iter().enumerate() {
            if si > 0 {
                y += SECTION_GAP;
            }
            if headings && !sec.name.is_empty() {
                let b = ui.tx.baseline_in(y, ROW_HEADING.lh, &ROW_HEADING.s);
                let tw = ui.tx.draw_ellipsis(ui.p, &sec.label, GUTTER, b, w - 2.0 * GUTTER - 80.0, &ROW_HEADING.s, primary());
                ui.tx.draw(ui.p, &sec.shows.len().to_string(), GUTTER + tw + 10.0, b, &ROW_COUNT.s, on_surface_variant());
                y += ROW_HEADING.lh + 12.0;
            }
            y += card::grid(ui, st, out, &shelf, &sec.shows, 0, (y, w));
        }
        y + SECTION_GAP - y0
    });

    // the sort menu goes over everything else, so it is registered after the page
    if st.library.menu
        && let Some(anchor) = sort_anchor
    {
        let items: Vec<MenuItem> = Sort::ALL.iter().map(|s| MenuItem::new(s.label()).selected(*s == sort)).collect();
        match ui.menu_aligned("sort-menu", anchor, 224.0, &items, false) {
            MenuResult::Open => {}
            MenuResult::Dismissed => st.library.menu = false,
            MenuResult::Chosen(i) => {
                st.library.menu = false;
                let mut s = st.settings.clone();
                s.library_sort.insert(name.clone(), Sort::ALL[i].key().to_string());
                out.push(Action::SetSettings(Box::new(s)));
            }
        }
    }
    st.library.scroll.insert(name, scroll);
    st.library.cache = Some(cache);
}

fn open_folder_button(ui: &mut Ui, out: &mut Vec<Action>, path: impl AsRef<Path>, r: Rect) {
    let btn = Button::new(id("open-folder", 0), "Open folder").icon(Icon::Folder).variant(ButtonVariant::Tonal).size(ButtonSize::S);
    let w = btn.width(ui);
    if btn.show(ui, Rect::new(r.x + (r.w - w) / 2.0, r.y, w, r.h)).clicked {
        out.push(Action::OpenFolder(path.as_ref().to_path_buf()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tana_core::library::{ProgressSource, ShowKey};
    use tana_core::model::Media;
    use tana_core::scan::FolderScan;

    fn show(path: &str, category: &str, title: &str, matched: bool) -> Show {
        Show {
            key: ShowKey::Folder(path.into()),
            title: title.into(),
            media: matched.then(|| Media { id: 1, ..Default::default() }.into()),
            folder: Some(FolderScan { path: path.into(), name: title.into(), files: Vec::new(), modified: 0, category: category.into() }),
            list_status: None,
            episodes: Vec::new(),
            extras: Vec::new(),
            offset: 0,
            offset_manual: false,
            progress: 0,
            progress_source: ProgressSource::None,
            next_episode: None,
            unwatched_downloaded: 0,
            total_episodes: None,
            last_file_at: 0,
            last_watched_at: 0,
            poster: None,
            banner: None,
            category: category.into(),
            more_folders: Vec::new(),
            shares_folder: false,
        }
    }

    fn roots() -> Vec<PathBuf> {
        vec!["/a/Anime".into()]
    }

    #[test]
    fn section_is_the_path_between_library_and_show() {
        let r = roots();
        assert_eq!(section_name(&show("/a/Anime/Seasonal/Fall 2025/X", "Seasonal", "X", true), &r), "Fall 2025");
        assert_eq!(section_name(&show("/a/Anime/Seasonal/X", "Seasonal", "X", true), &r), "");
        assert_eq!(section_name(&show("/a/Anime/X", "", "X", true), &r), "");
        assert_eq!(section_name(&show("/a/Anime/Series/Pack/Season 2", "Series", "X", true), &r), "Pack");
        assert_eq!(section_name(&show("/a/Anime/Seasonal/X", "Seasonal", "X", false), &r), NOT_MATCHED);
    }

    #[test]
    fn sections_newest_first_with_years_unmatched_last() {
        let r = roots();
        let shelf = Shelf {
            shows: vec![
                show("/a/Anime/Seasonal/Fall 2025/B", "Seasonal", "B", true),
                show("/a/Anime/Seasonal/Summer 2025/A", "Seasonal", "A", true),
                show("/a/Anime/Seasonal/C", "Seasonal", "c", true),
                show("/a/Anime/Seasonal/Winter 2026/D", "Seasonal", "D", true),
                show("/a/Anime/Seasonal/E", "Seasonal", "E", false),
                show("/a/Anime/Seasonal/Fall 2025/Aa", "Seasonal", "Aa", true),
            ],
            ..Default::default()
        };
        let all: Vec<usize> = (0..6).collect();
        let s = build_sections(&shelf, &all, &r, Sort::Title, "");
        let names: Vec<_> = s.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["", "Winter 2026", "Fall 2025", "Summer 2025", NOT_MATCHED]);
        assert_eq!(s[2].shows, [5, 0], "sorted by title inside a section");
        assert!(show_headings(&s));
        assert!(!show_headings(&s[..1]));
    }

    #[test]
    fn section_labels_drop_the_release_noise() {
        let label = |names: &[&str]| section_labels(&names.iter().map(|n| n.to_string()).collect::<Vec<_>>());
        let got = label(&[
            "[Grp] Lantern Series (BD 1080p)",
            "Paper Moon S01-S02 1080p Dual Audio BDRip 10 bits DD x265-GRP",
            "Packs/[Grp] Glass Harbor [1080p]",
            "Fall 2025",
            "Quiet Orbit 100",
            "Season 2",
            "(BD 1080p)",
            "",
            NOT_MATCHED,
        ]);
        assert_eq!(got, ["Lantern Series", "Paper Moon S01-S02", "Glass Harbor", "Fall 2025", "Quiet Orbit 100", "Season 2", "(BD 1080p)", "", NOT_MATCHED]);
    }

    #[test]
    fn sections_that_would_read_the_same_are_told_apart() {
        let names: Vec<String> = ["[A] Lantern [1080p]", "[B] Lantern [720p]", "One/Extras", "Two/Extras"].map(String::from).into();
        assert_eq!(section_labels(&names), names);
        let names: Vec<String> = ["Lantern (Season 2) [1080p]", "Lantern (Season 3) [1080p]"].map(String::from).into();
        let got = section_labels(&names);
        assert_ne!(got[0], got[1]);
        assert!(got.iter().all(|l| l.starts_with("Lantern") && !l.contains('[')), "{got:?}");
    }

    #[test]
    fn named_sections_without_years_are_alphabetical() {
        let mut n = vec!["Zeta".to_string(), "alpha".into(), String::new()];
        order_sections(&mut n);
        assert_eq!(n, ["", "alpha", "Zeta"]);
        assert_eq!(period("Fall 2025"), Some((2025, 3)));
        assert_eq!(period("2019"), Some((2019, 0)));
        assert_eq!(period("Misc"), None);
    }

    #[test]
    fn filter_and_sorts() {
        let r = roots();
        let mut a = show("/a/Anime/Seasonal/A", "Seasonal", "Alpha", true);
        let mut b = show("/a/Anime/Seasonal/B", "Seasonal", "beta", true);
        let c = show("/a/Anime/Seasonal/C", "Seasonal", "Gamma", true);
        (a.last_file_at, b.last_file_at) = (5, 9);
        (a.last_watched_at, b.last_watched_at) = (9, 5);
        b.unwatched_downloaded = 2;
        let shelf = Shelf { shows: vec![a, b, c], ..Default::default() };
        let all = [0, 1, 2];
        let order = |sort| build_sections(&shelf, &all, &r, sort, "")[0].shows.clone();
        assert_eq!(order(Sort::Title), [0, 1, 2]);
        assert_eq!(order(Sort::RecentlyAdded), [1, 0, 2]);
        assert_eq!(order(Sort::RecentlyWatched), [0, 1, 2]);
        assert_eq!(order(Sort::UnwatchedFirst), [1, 0, 2]);
        let hits = build_sections(&shelf, &all, &r, Sort::Title, "ALP");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].shows, [0]);
        assert!(build_sections(&shelf, &all, &r, Sort::Title, "zzz").is_empty());
    }
}
