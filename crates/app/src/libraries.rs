//! Libraries and the home rows, derived once per shelf.

use std::collections::HashMap;
use std::path::Path;

use tana_core::library::Shelf;
use tana_core::model::{ListStatus, Settings};

const MAX_PER_ROW: usize = 20;

#[derive(Debug, Clone, PartialEq)]
pub struct Library {
    pub name: String,
    pub count: usize,
    pub movies: bool,
    /// Kept off the tab bar and the home rows (app settings).
    pub hidden: bool,
}

pub struct HomeRow {
    /// Stable per row kind, so a row keeps its scroll position across shelf updates.
    pub key: u32,
    pub title: String,
    pub shows: Vec<usize>,
    /// The library the "See all" link opens.
    pub see_all: Option<String>,
}

/// The library each show belongs to (index into the list), for shows with a folder.
pub fn libraries(shelf: &Shelf, settings: &Settings) -> (Vec<Library>, Vec<Option<usize>>) {
    let roots = &settings.library_dirs;
    // Root names that more than one root shares get their parent folder added.
    let mut by_name: HashMap<String, usize> = HashMap::new();
    for r in roots {
        *by_name.entry(root_name(r)).or_default() += 1;
    }
    // (name, lowercase key, root index of the first show, movie-ish counters)
    let mut libs: Vec<(String, usize, usize, usize)> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut assign = vec![None; shelf.shows.len()];
    for (si, show) in shelf.shows.iter().enumerate() {
        let Some(folder) = &show.folder else { continue };
        let root = roots.iter().position(|r| folder.path.starts_with(r));
        let name = if !show.category.is_empty() {
            show.category.clone()
        } else if let Some(ri) = root {
            let n = root_name(&roots[ri]);
            if by_name[&n] > 1 { format!("{n} ({})", parent_name(&roots[ri])) } else { n }
        } else {
            "Library".to_string()
        };
        let li = *index.entry(name.to_lowercase()).or_insert_with(|| {
            libs.push((name, root.unwrap_or(usize::MAX), 0, 0));
            libs.len() - 1
        });
        let l = &mut libs[li];
        l.1 = l.1.min(root.unwrap_or(usize::MAX));
        l.2 += 1;
        if show.media.as_ref().is_some_and(|m| m.format.as_deref() == Some("MOVIE")) {
            l.3 += 1;
        }
        assign[si] = Some(li);
    }
    let is_movie_name = |n: &str| matches!(n.to_lowercase().as_str(), "movies" | "movie" | "films" | "peliculas" | "filme");
    let mut order: Vec<usize> = (0..libs.len()).collect();
    // the user's order first (case-insensitive names), the rest in the default order after it
    let custom = |n: &str| settings.library_order.iter().position(|o| o.eq_ignore_ascii_case(n)).unwrap_or(usize::MAX);
    order.sort_by_key(|&i| {
        let (n, root, count, movies) = &libs[i];
        (custom(n), is_movie_name(n) || (*count > 0 && count == movies), *root, n.to_lowercase())
    });
    let hidden = |n: &str| settings.hidden_libraries.iter().any(|h| h.eq_ignore_ascii_case(n));
    let mut new_index = vec![0; libs.len()];
    let out = order
        .iter()
        .enumerate()
        .map(|(pos, &i)| {
            new_index[i] = pos;
            let (n, _, count, movies) = &libs[i];
            Library { name: n.clone(), count: *count, movies: is_movie_name(n) || (*count > 0 && count == movies), hidden: hidden(n) }
        })
        .collect();
    for a in assign.iter_mut().flatten() {
        *a = new_index[*a];
    }
    (out, assign)
}

fn root_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.to_string_lossy().into_owned())
}

fn parent_name(p: &Path) -> String {
    p.parent().map(root_name).unwrap_or_default()
}

/// The row key of the continue slot (one show, drawn as the hero).
pub const CONTINUE: u32 = 10;
/// The row key of "Not on your list".
pub const NOT_ON_LIST: u32 = 6;

/// Home is built around what someone opening it wants: to go on with the show they were
/// watching, or to switch to another one. So, in order:
/// 1. Continue (`CONTINUE`): the most recently watched show (the newer of tana's own progress
///    time and AniList's `updatedAt`, see `Show::last_watched_at`) whose next episode is on disk.
///    A caught-up show never takes it: the slot goes to the next show that has something to play.
/// 2. Continue watching: the other started shows with their next episode on disk, same order, and
///    the unstarted ones the list marks as watching (Current or Repeating).
/// 3. Ready to start: unstarted shows, and planned ones whatever their progress.
/// 4. Waiting for episodes: started shows with nothing to play yet, because the next episode
///    has not aired or is not downloaded (finished shows are not waiting for anything).
///    Rows 1, 2 and 4 only hold shows being watched (AniList Current or Repeating, or no list
///    status). Then Recently added per library.
/// 5. Paused and dropped: started shows with a folder whose AniList status is Paused or Dropped,
///    most recently watched first. They are in none of the rows above.
/// 6. Not on your list (`NOT_ON_LIST`): downloaded shows the user's list does not hold (found by a
///    search), not started, most recently added file first. A started one goes by the rows above.
/// 7. On your list, not downloaded.
pub fn home_rows(shelf: &Shelf, libs: &[Library], assign: &[Option<usize>]) -> Vec<HomeRow> {
    let shows = &shelf.shows;
    // shows of a hidden library are off the home page (greyed ones belong to none)
    let visible = |i: usize| assign[i].is_none_or(|l| !libs[l].hidden);
    let with_folder = |i: usize| shows[i].folder.is_some() && visible(i);
    let cap = |mut v: Vec<usize>| {
        v.truncate(MAX_PER_ROW);
        v
    };
    let mut rows = Vec::new();
    let recent = |v: &mut Vec<usize>| v.sort_by_key(|&i| std::cmp::Reverse(shows[i].last_watched_at));

    // With a list, a show linked to an entry the list lacks is not on it. Until the user starts
    // it, it lives in its own row instead of "Ready to start".
    let has_list = shows.iter().any(|s| s.list_status.is_some());
    let unlisted = |i: usize| has_list && shows[i].media.is_some() && shows[i].list_status.is_none() && shows[i].progress == 0;

    let shelved = |i: usize| matches!(shows[i].list_status, Some(ListStatus::Paused | ListStatus::Dropped));
    // Only shows being watched go on: planned, finished, paused and dropped ones do not.
    let active = |i: usize| matches!(shows[i].list_status, None | Some(ListStatus::Current | ListStatus::Repeating));
    // A show the list marks as watching is meant to be watched even before its first episode.
    let on_watching = |i: usize| matches!(shows[i].list_status, Some(ListStatus::Current | ListStatus::Repeating));
    let mut next: Vec<usize> = (0..shows.len())
        .filter(|&i| with_folder(i) && active(i) && (shows[i].progress > 0 || on_watching(i)) && shows[i].next_episode.is_some())
        .collect();
    recent(&mut next);
    if let Some(pos) = next.iter().position(|&i| shows[i].progress > 0) {
        let first = next.remove(pos);
        rows.push(HomeRow { key: CONTINUE, title: "Continue watching".into(), shows: vec![first], see_all: None });
    }
    rows.push(HomeRow { key: 1, title: "Continue watching".into(), shows: cap(next), see_all: None });

    let mut ready: Vec<usize> = (0..shows.len())
        .filter(|&i| {
            let s = &shows[i];
            with_folder(i)
                && !unlisted(i)
                && (s.progress == 0 || s.list_status == Some(ListStatus::Planning))
                && (s.next_episode.is_some() || s.unwatched_downloaded > 0)
                && !(on_watching(i) && s.next_episode.is_some())
                && !matches!(s.list_status, Some(ListStatus::Completed | ListStatus::Dropped | ListStatus::Paused))
        })
        .collect();
    ready.sort_by_key(|&i| std::cmp::Reverse(shows[i].last_file_at));
    rows.push(HomeRow { key: 2, title: "Ready to start".into(), shows: cap(ready), see_all: None });

    let mut waiting: Vec<usize> = (0..shows.len())
        .filter(|&i| {
            let s = &shows[i];
            let airing = s.media.as_ref().is_some_and(|m| m.next_airing.is_some());
            with_folder(i)
                && s.progress > 0
                && s.next_episode.is_none()
                && (s.is_behind() || airing)
                && active(i)
        })
        .collect();
    recent(&mut waiting);
    rows.push(HomeRow { key: 4, title: "Waiting for episodes".into(), shows: cap(waiting), see_all: None });

    for (li, lib) in libs.iter().enumerate().filter(|(_, l)| !l.hidden) {
        let mut v: Vec<usize> = (0..shows.len()).filter(|&i| assign[i] == Some(li)).collect();
        v.sort_by_key(|&i| std::cmp::Reverse(shows[i].last_file_at));
        let title = if libs.iter().filter(|l| !l.hidden).count() > 1 { format!("Recently added in {}", lib.name) } else { "Recently added".to_string() };
        rows.push(HomeRow { key: 100 + li as u32, title, shows: cap(v), see_all: Some(lib.name.clone()) });
    }

    let mut shelved_rows: Vec<usize> = (0..shows.len()).filter(|&i| with_folder(i) && shows[i].progress > 0 && shelved(i)).collect();
    recent(&mut shelved_rows);
    rows.push(HomeRow { key: 5, title: "Paused and dropped".into(), shows: cap(shelved_rows), see_all: None });

    let mut off_list: Vec<usize> = (0..shows.len()).filter(|&i| with_folder(i) && unlisted(i)).collect();
    off_list.sort_by_key(|&i| std::cmp::Reverse(shows[i].last_file_at));
    rows.push(HomeRow { key: NOT_ON_LIST, title: "Not on your list".into(), shows: cap(off_list), see_all: None });

    let greyed: Vec<usize> = (0..shows.len()).filter(|&i| shows[i].is_greyed()).collect();
    rows.push(HomeRow { key: 3, title: "On your list, not downloaded".into(), shows: cap(greyed), see_all: None });

    rows.retain(|r| !r.shows.is_empty());
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use tana_core::library::{ProgressSource, Show, ShowKey};
    use tana_core::model::Media;
    use tana_core::scan::FolderScan;

    fn show(root: &str, category: &str, name: &str, movie: bool) -> Show {
        Show {
            key: ShowKey::Folder(format!("{root}/{category}/{name}").into()),
            title: name.into(),
            media: movie.then(|| Media { format: Some("MOVIE".into()), ..Default::default() }.into()),
            folder: Some(FolderScan {
                path: format!("{root}/{category}/{name}").into(),
                name: name.into(),
                files: Vec::new(),
                modified: 0,
                category: category.into(),
            }),
            list_status: None,
            episodes: Vec::new(),
            extras: Vec::new(),
            offset: 0,
            offset_manual: false,
            progress: 0,
            progress_source: ProgressSource::None,
            next_episode: Some(1),
            unwatched_downloaded: 1,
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

    #[test]
    fn libraries_follow_categories_roots_and_movies_last() {
        let settings = Settings { library_dirs: vec!["/a/Anime".into(), "/b/Anime".into()], ..Default::default() };
        let shelf = Shelf {
            shows: vec![
                show("/a/Anime", "movies", "X", true),
                show("/a/Anime", "Seasonal", "S1", false),
                show("/b/Anime", "Movies", "Y", true),
                show("/a/Anime", "", "Loose", false),
                show("/b/Anime", "", "Loose2", false),
            ],
            ..Default::default()
        };
        let (libs, assign) = libraries(&shelf, &settings);
        let names: Vec<_> = libs.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["Anime (a)", "Seasonal", "Anime (b)", "movies"]);
        assert_eq!(libs[3].count, 2);
        assert_eq!(assign, [Some(3), Some(1), Some(3), Some(0), Some(2)]);
        assert!(libs[3].movies && !libs[0].movies);
        let rows = home_rows(&shelf, &libs, &assign);
        assert_eq!(rows[0].title, "Ready to start");
        assert_eq!(rows.len(), 1 + 4);
        assert_eq!(rows[4].title, "Recently added in movies");
    }

    #[test]
    fn a_caught_up_show_never_takes_the_continue_slot() {
        let settings = Settings { library_dirs: vec!["/a/Anime".into()], ..Default::default() };
        let mut caught_up = show("/a/Anime", "", "Caught up", false);
        caught_up.media = Some(Media { next_airing: Some((4, 9_999)), ..Default::default() }.into());
        (caught_up.progress, caught_up.next_episode, caught_up.unwatched_downloaded, caught_up.last_watched_at) = (3, None, 0, 300);
        let mut older = show("/a/Anime", "", "Older", false);
        (older.progress, older.next_episode, older.last_watched_at) = (1, Some(2), 200);
        let mut oldest = show("/a/Anime", "", "Oldest", false);
        (oldest.progress, oldest.next_episode, oldest.last_watched_at) = (2, Some(3), 100);
        let shelf = Shelf { shows: vec![oldest, caught_up, older], ..Default::default() };
        let (libs, assign) = libraries(&shelf, &settings);
        let rows = home_rows(&shelf, &libs, &assign);
        let row = |k: u32| rows.iter().find(|r| r.key == k).map(|r| r.shows.clone()).unwrap_or_default();
        assert_eq!(row(CONTINUE), [2], "the newest show with a next episode on disk");
        assert_eq!(row(1), [0]);
        assert_eq!(row(4), [1], "the caught-up show waits for its next episode");
    }

    #[test]
    fn paused_and_dropped_shows_have_their_own_row() {
        let settings = Settings { library_dirs: vec!["/a/Anime".into()], ..Default::default() };
        let mut watching = show("/a/Anime", "", "Watching", false);
        (watching.progress, watching.next_episode, watching.last_watched_at) = (1, Some(2), 400);
        let mut paused = show("/a/Anime", "", "Paused", false);
        (paused.progress, paused.next_episode, paused.last_watched_at, paused.list_status) = (1, Some(2), 300, Some(ListStatus::Paused));
        let mut dropped = show("/a/Anime", "", "Dropped", false);
        (dropped.progress, dropped.next_episode, dropped.last_watched_at, dropped.list_status) = (1, Some(2), 500, Some(ListStatus::Dropped));
        let mut waiting_paused = show("/a/Anime", "", "Waiting paused", false);
        waiting_paused.media = Some(Media { next_airing: Some((4, 9_999)), ..Default::default() }.into());
        (waiting_paused.progress, waiting_paused.next_episode, waiting_paused.last_watched_at, waiting_paused.list_status) =
            (3, None, 100, Some(ListStatus::Paused));
        let mut unstarted = show("/a/Anime", "", "Unstarted", false);
        unstarted.list_status = Some(ListStatus::Dropped);
        let shelf = Shelf { shows: vec![watching, paused, dropped, waiting_paused, unstarted], ..Default::default() };
        let (libs, assign) = libraries(&shelf, &settings);
        let rows = home_rows(&shelf, &libs, &assign);
        let row = |k: u32| rows.iter().find(|r| r.key == k).map(|r| r.shows.clone()).unwrap_or_default();
        assert_eq!(row(CONTINUE), [0]);
        assert!(row(1).is_empty(), "paused and dropped shows are not in Continue watching");
        assert!(row(4).is_empty(), "nor in Waiting for episodes");
        assert_eq!(row(5), [2, 1, 3], "most recently watched first, started shows only");
        let keys: Vec<u32> = rows.iter().map(|r| r.key).collect();
        let pos = |k: u32| keys.iter().position(|&x| x == k).unwrap();
        assert!(pos(100) < pos(5), "after Recently added");
    }

    #[test]
    fn planned_and_completed_shows_are_not_continued() {
        let settings = Settings { library_dirs: vec!["/a/Anime".into()], ..Default::default() };
        let mut watching = show("/a/Anime", "", "Watching", false);
        (watching.progress, watching.next_episode, watching.last_watched_at, watching.list_status) =
            (1, Some(2), 100, Some(ListStatus::Current));
        let mut planned = show("/a/Anime", "", "Planned", false);
        (planned.progress, planned.next_episode, planned.last_watched_at, planned.list_status) =
            (10, Some(11), 500, Some(ListStatus::Planning));
        let mut completed = show("/a/Anime", "", "Completed", false);
        (completed.progress, completed.next_episode, completed.last_watched_at, completed.list_status) =
            (3, Some(4), 400, Some(ListStatus::Completed));
        let shelf = Shelf { shows: vec![watching, planned, completed], ..Default::default() };
        let (libs, assign) = libraries(&shelf, &settings);
        let rows = home_rows(&shelf, &libs, &assign);
        let row = |k: u32| rows.iter().find(|r| r.key == k).map(|r| r.shows.clone()).unwrap_or_default();
        assert_eq!(row(CONTINUE), [0]);
        assert!(row(1).is_empty(), "planned and completed shows are not in Continue watching");
        assert_eq!(row(2), [1], "a planned show is ready to start, whatever its progress");
    }

    #[test]
    fn what_can_be_played_comes_before_what_is_waited_for() {
        let settings = Settings { library_dirs: vec!["/a/Anime".into()], ..Default::default() };
        let mut waiting = show("/a/Anime", "", "Waiting", false);
        waiting.media = Some(Media { next_airing: Some((4, 9_999)), ..Default::default() }.into());
        (waiting.progress, waiting.next_episode, waiting.unwatched_downloaded) = (3, None, 0);
        let ready = show("/a/Anime", "", "Ready", false);
        let shelf = Shelf { shows: vec![waiting, ready], ..Default::default() };
        let (libs, assign) = libraries(&shelf, &settings);
        let keys: Vec<u32> = home_rows(&shelf, &libs, &assign).iter().map(|r| r.key).collect();
        assert_eq!(keys, [2, 4, 100]);
    }

    #[test]
    fn shows_the_list_does_not_hold_have_their_own_row() {
        let settings = Settings { library_dirs: vec!["/a/Anime".into()], ..Default::default() };
        let on_list = |mut s: Show| {
            s.list_status = Some(ListStatus::Planning);
            s
        };
        let off = |name: &str, at: i64| {
            let mut s = show("/a/Anime", "", name, false);
            s.media = Some(Default::default());
            s.last_file_at = at;
            s
        };
        let mut started = off("Started", 400);
        (started.progress, started.last_watched_at) = (1, 50);
        let shelf = Shelf {
            shows: vec![on_list(show("/a/Anime", "", "Listed", false)), off("Old", 100), off("New", 300), started, show("/a/Anime", "", "Unmatched", false)],
            ..Default::default()
        };
        let (libs, assign) = libraries(&shelf, &settings);
        let rows = home_rows(&shelf, &libs, &assign);
        let row = |k: u32| rows.iter().find(|r| r.key == k).map(|r| r.shows.clone()).unwrap_or_default();
        assert_eq!(row(NOT_ON_LIST), [2, 1], "most recently added first; started and unmatched ones are not in it");
        assert_eq!(rows.iter().find(|r| r.key == NOT_ON_LIST).unwrap().title, "Not on your list");
        assert!(row(2).iter().all(|i| ![1, 2].contains(i)), "not also in Ready to start");
        assert_eq!(row(CONTINUE), [3], "a started one goes on like any show");
        let keys: Vec<u32> = rows.iter().map(|r| r.key).collect();
        let pos = |k: u32| keys.iter().position(|&x| x == k).unwrap();
        assert!(pos(100) < pos(NOT_ON_LIST));
        // Without a list at all nothing is "off" it.
        let shelf = Shelf { shows: vec![off("Old", 100)], ..Default::default() };
        let (libs, assign) = libraries(&shelf, &settings);
        assert!(home_rows(&shelf, &libs, &assign).iter().all(|r| r.key != NOT_ON_LIST));
    }

    #[test]
    fn user_order_and_hidden_libraries() {
        let settings = Settings {
            library_dirs: vec!["/a/Anime".into()],
            library_order: vec!["movies".into(), "Seasonal".into()],
            hidden_libraries: vec!["seasonal".into()],
            ..Default::default()
        };
        let shelf = Shelf { shows: vec![show("/a/Anime", "Seasonal", "S1", false), show("/a/Anime", "Movies", "M", true)], ..Default::default() };
        let (libs, assign) = libraries(&shelf, &settings);
        assert_eq!(libs.iter().map(|l| (l.name.as_str(), l.hidden)).collect::<Vec<_>>(), [("Movies", false), ("Seasonal", true)]);
        let rows = home_rows(&shelf, &libs, &assign);
        assert!(rows.iter().all(|r| !r.title.contains("Seasonal")), "hidden library has no row");
        assert!(rows.iter().find(|r| r.key == 2).is_some_and(|r| r.shows == [1]), "nor ready-to-start entries");
    }
}
