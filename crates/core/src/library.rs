//! Matching folders to AniList entries and joining everything into the shelf the UI draws.
//!
//! Pure functions: no network, no threads, no disk. The engine feeds in the last scan, the AniList
//! cache and the user's data, and gets back links to save (`match_locally`) or an immutable
//! `Shelf` snapshot (`build_shelf`).

use std::cell::OnceCell;
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::matcher::{CONFIDENT, Candidate, IMPLAUSIBLE_PENALTY, KeyMemo, TitleKey, best_candidate, best_match_with, is_season_only, is_tags_only, score_media, title_key};
use crate::model::{Cache, FolderLink, ListEntry, ListStatus, LocalProgress, Media, Naming, Settings, UserData};
use crate::parse::contains_ignore_case;
use crate::scan::{CandidateDir, FolderScan, VideoFile, dir_key};

/// The key links are saved under: the folder's path. On Windows paths are case-insensitive and
/// take both separators, so the key is lowercased with `\`.
pub fn link_key(path: &Path) -> String {
    key_for(&path.to_string_lossy(), cfg!(windows))
}

fn key_for(path: &str, windows: bool) -> String {
    if windows { path.replace('/', "\\").to_lowercase() } else { path.to_owned() }
}

// ---------------------------------------------------------------------------------------------
// Matching
// ---------------------------------------------------------------------------------------------

/// A folder named twice, once outside and once inside parentheses ("Kono Subarashii Sekai ni
/// Shukufuku o! (Konosuba God's Blessing on This Wonderful World!) (Season 3)"): each title on its
/// own. Empty unless a parenthesis holds a title (two words or more), not a tag, a year or a season.
fn parenthesised_names(name: &str) -> Vec<String> {
    let (mut outside, mut inside, mut depth) = (String::new(), Vec::new(), 0usize);
    for c in name.chars() {
        match c {
            '(' => {
                depth += 1;
                if depth == 1 {
                    inside.push(String::new());
                    outside.push(' ');
                    continue;
                }
            }
            ')' if depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    continue;
                }
            }
            _ => {}
        }
        match (depth, inside.last_mut()) {
            (0, _) => outside.push(c),
            (_, Some(inner)) => inner.push(c),
            _ => {}
        }
    }
    let titles: Vec<String> = inside
        .into_iter()
        .filter(|inner| {
            let key = title_key(inner);
            !is_season_only(inner) && !is_tags_only(inner) && key.base.split_whitespace().count() >= 2 && key.base.chars().any(char::is_alphabetic)
        })
        .collect();
    if titles.is_empty() {
        return titles;
    }
    let mut names = vec![outside];
    names.extend(titles);
    names
}

/// The names a folder goes by: its own, then the titles of its first one or two episodes.
/// A file title that names no season or year takes the folder's ("Frieren Season 2" holding
/// "Sousou no Frieren - 01" is season 2, not season 1).
pub fn folder_name_keys(folder: &FolderScan) -> Vec<TitleKey> {
    let folder_key = title_key(&folder.name);
    let (season, part, year) = (folder_key.season, folder_key.part, folder_key.year);
    let mut keys = vec![folder_key.clone()];
    for name in parenthesised_names(&folder.name) {
        let mut key = title_key(&name);
        key.season = key.season.or(season);
        key.part = key.part.or(part);
        key.year = key.year.or(year);
        if !keys.contains(&key) {
            keys.push(key);
        }
    }
    let from_files = folder
        .files
        .iter()
        // Season 0 files carry the show's name, not the OVA's.
        .filter(|f| !f.in_subfolder && !f.parsed.extra && f.parsed.season != Some(0) && !f.parsed.title.is_empty())
        .take(2);
    for file in from_files {
        let mut key = title_key(&file.parsed.title);
        // "Title.S02E05": the file says the season even when its title does not.
        if key.season.is_none()
            && season.is_none()
            && let Some(file_season) = file.parsed.season
        {
            key = key.with_season(file_season);
        }
        if key.season.is_none() {
            key.season = season;
            key.part = key.part.or(part);
        } else if key.season == season {
            key.part = key.part.or(part);
        }
        key.year = key.year.or(year);
        if !keys.contains(&key) {
            keys.push(key);
        }
    }
    // "Overlord 2" may be the second season of "Overlord".
    let numbered: Vec<TitleKey> = keys.iter().filter_map(TitleKey::trailing_number_as_season).collect();
    keys.extend(numbered);
    keys
}

struct Proposal {
    key: String,
    media_id: i32,
    score: f64,
    /// The episode numbers in the folder's files.
    numbers: Vec<u32>,
    /// The entries after `media_id` the folder also holds (see `FolderLink::also`).
    also: Vec<i32>,
    /// `also` is how the folder matched at all (films numbered one to n): without it the folder
    /// is not linked.
    series: bool,
}

/// Whether a folder that lost `media_id` to an earlier folder holds another part of it: the
/// folders' episode numbers do not overlap and together still fit the entry ("Monogatari Series
/// Second Season - 06" in one folder, "- 10" in the next). Two downloads of the same episodes
/// are no parts: the better one keeps the entry.
fn holds_another_part(p: &Proposal, held: &[u32], media: Option<&Media>) -> bool {
    p.score >= CONFIDENT
        && p.also.is_empty()
        && !p.series
        && !p.numbers.is_empty()
        && !held.is_empty()
        && p.numbers.iter().all(|n| !held.contains(n))
        && media.and_then(|m| m.episodes).is_none_or(|total| p.numbers.iter().chain(held).all(|&n| n <= total))
}

/// Links folders to the media on the user's list, without any request.
///
/// - Manual links are never touched.
/// - A folder with an earlier link keeps it unless the list now has a better confident match,
///   or the list is complete and does not confirm it.
/// - Two folders never auto-link to the same media (nor to one a manual link holds): the better
///   score keeps it and the other is left unmatched.
pub fn match_locally(scans: &[FolderScan], cache: &Cache, user: &mut UserData) {
    let _memo = KeyMemo::new();
    let list_media: Vec<Candidate> =
        cache.list.iter().filter_map(|e| cache.media.get(&e.media_id)).map(|m| Candidate::new(m)).collect();

    // With a username and a complete list for it, the list decides every non-manual link.
    let from_list_only = list_is_complete(cache, user);

    let on_list: HashSet<i32> = cache.list.iter().map(|e| e.media_id).collect();
    let manual_ids: HashSet<i32> = scans
        .iter()
        .filter_map(|s| user.links.get(&link_key(&s.path)))
        .filter(|l| l.manual)
        .filter_map(|l| l.media_id)
        .collect();

    let mut proposals: Vec<Proposal> = Vec::new();
    for scan in scans {
        let key = link_key(&scan.path);
        let link = user.links.get(&key);
        if link.is_some_and(|l| l.manual) {
            continue;
        }
        let names = folder_name_keys(scan);
        let numbers = episode_numbers(scan);
        let plausible = |m: &Media| episodes_fit(&numbers, m);
        let from_list = best_candidate(&names, &list_media, CONFIDENT, plausible)
            .map(|(m, score)| (m.id, score))
            .or_else(|| sequel_by_subtitle(&names, &list_media, plausible).map(|id| (id, CONFIDENT + 0.01)))
            .or_else(|| absolute_season_by_subtitle(&names, &list_media, plausible).map(|id| (id, CONFIDENT + 0.01)));
        let films = if from_list.is_none() { film_series(&names, &numbers, &list_media) } else { Vec::new() };
        let from_list = from_list.or_else(|| films.first().map(|&id| (id, CONFIDENT + 0.01)));
        // Judged by the list alone: an earlier link (an old config, an older matcher) is no evidence.
        // An earlier automatic link is scored like a candidate, so a better one replaces it at
        // the next scan (no request: the list is already in the cache).
        let existing = link.and_then(|l| l.media_id).filter(|_| !from_list_only).map(|id| {
            // A media not in the cache cannot be scored; keep it unless something beats it.
            let score = cache.media.get(&id).map_or(1.0, |m| {
                score_media(&names, m) - if plausible(m) { 0.0 } else { IMPLAUSIBLE_PENALTY }
            });
            (id, score)
        });
        let chosen = match (from_list, existing) {
            (Some(l), Some(e)) => Some(if l.1 > e.1 { l } else { e }),
            (l, e) => l.or(e),
        };
        if let Some((media_id, score)) = chosen {
            let series = films.first() == Some(&media_id);
            let by_hand = link.is_some_and(|l| l.offset.is_some());
            let also = if series {
                films[1..].to_vec()
            } else if by_hand {
                Vec::new()
            } else {
                cache.media.get(&media_id).map_or_else(Vec::new, |m| split_chain(&numbers, m, &list_media))
            };
            proposals.push(Proposal { key, media_id, score, numbers, also, series });
        }
    }

    // Best score first; ties by path so the outcome is stable.
    proposals.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| a.key.cmp(&b.key)));
    let mut taken = manual_ids;
    let mut winners: HashMap<String, (i32, Vec<i32>)> = HashMap::new();
    let mut losers: HashSet<String> = HashSet::new();
    // The episode numbers of the folders that hold each entry.
    let mut held: HashMap<i32, Vec<u32>> = HashMap::new();
    for mut p in proposals {
        if p.also.iter().any(|a| taken.contains(a)) {
            // A later entry another folder holds is not shared.
            if p.series {
                losers.insert(p.key);
                continue;
            }
            p.also.clear();
        }
        if taken.insert(p.media_id) {
            taken.extend(p.also.iter().copied());
            if p.also.is_empty() {
                held.insert(p.media_id, p.numbers.clone());
            }
            winners.insert(p.key, (p.media_id, p.also));
        } else if let Some(numbers) = held.get(&p.media_id)
            && holds_another_part(&p, numbers, cache.media.get(&p.media_id).map(Arc::as_ref))
        {
            held.entry(p.media_id).or_default().extend(&p.numbers);
            winners.insert(p.key, (p.media_id, Vec::new()));
        } else {
            losers.insert(p.key);
        }
    }

    let won: HashSet<String> = winners.keys().cloned().collect();
    let scan_paths: HashMap<String, &Path> =
        scans.iter().map(|s| (link_key(&s.path), s.path.as_path())).collect();
    for (key, (id, also)) in winners {
        let link = user.links.entry(key.clone()).or_default();
        // A link a search found stays one while this pass keeps it (the list may be incomplete).
        let found = link.found && link.media_id == Some(id) && !on_list.contains(&id);
        link.set_media(Some(id));
        link.found = found;
        link.also = also;
        if let Some(path) = scan_paths.get(&key) {
            migrate_folder_progress(user, path, id);
        }
    }
    for key in losers {
        if let Some(link) = user.links.get_mut(&key) {
            link.set_media(None);
        }
    }
    if from_list_only {
        // What the list does not hold is not linked (a manual link is never touched).
        for scan in scans {
            let key = link_key(&scan.path);
            if let Some(link) = user.links.get_mut(&key)
                && !link.manual
                && link.media_id.is_some()
                && !won.contains(&key)
                // A link a search found is judged by `match_by_search`, unless the list holds it now.
                && !(link.found && link.media_id.is_some_and(|id| !on_list.contains(&id)))
            {
                link.set_media(None);
            }
        }
    }
}

/// Whether the cache holds the whole list of the user named in the settings, with every entry's
/// media: only then does the list alone decide a folder's link (and a search may be tried).
pub fn list_is_complete(cache: &Cache, user: &UserData) -> bool {
    let user_name = user.settings.anilist_user.trim();
    !user_name.is_empty()
        && cache.list_user == user_name
        && !cache.list.is_empty()
        && cache.list.iter().all(|e| cache.media.contains_key(&e.media_id))
}

/// Query text AniList searches are cached under.
pub fn simplify_query(q: &str) -> String {
    let spaced: String = q.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect();
    spaced.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What AniList is asked about a folder, most likely first: the title its name gives, then the
/// other names it goes by (a parenthesised alternative, the first episodes' title), without
/// season, part or year (the matcher judges those on the results). At most three, each with a
/// real word in it. A later one is only asked when the earlier answers did not settle the folder.
pub fn search_queries(scan: &FolderScan) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for key in folder_name_keys(scan) {
        let query = simplify_query(&key.base);
        if query.chars().filter(|c| c.is_alphabetic()).count() >= 3 && !out.contains(&query) {
            out.push(query);
        }
    }
    out.truncate(3);
    out
}

/// The least score a search result needs for a folder that names no season or part. A season
/// ("S2") or part is only taken from a result that names it too, at the list's `CONFIDENT`.
const SEARCH_MIN: f64 = 0.72;

/// The media the cached searches of a folder confidently found, bar the ones in `exclude`.
/// Music videos are never taken, nor an entry far shorter than the folder.
fn search_found<'a>(scan: &FolderScan, cache: &'a Cache, exclude: &HashSet<i32>) -> Option<(&'a Media, f64)> {
    let mut ids: Vec<i32> = Vec::new();
    for query in search_queries(scan) {
        for &id in cache.searches.get(&query).into_iter().flatten() {
            if !ids.contains(&id) && !exclude.contains(&id) {
                ids.push(id);
            }
        }
    }
    let names = folder_name_keys(scan);
    let numbers = episode_numbers(scan);
    let found = ids
        .iter()
        .filter_map(|id| cache.media.get(id).map(Arc::as_ref))
        .filter(|m| m.format.as_deref() != Some("MUSIC"))
        .filter(|m| m.episodes.is_none_or(|total| numbers.len() as u32 <= total + 2));
    let seasoned = names.iter().any(|k| k.season.is_some_and(|s| s >= 2) || k.part.is_some());
    let threshold = if seasoned { CONFIDENT } else { SEARCH_MIN };
    best_match_with(&names, found, threshold, |m| episodes_fit(&numbers, m))
}

/// The folders a search may link: not manual, and not linked from the list (a link a search made
/// earlier is kept under review).
fn search_candidates<'a>(scans: &'a [FolderScan], user: &UserData) -> Vec<(String, &'a FolderScan)> {
    scans
        .iter()
        .filter_map(|s| {
            let key = link_key(&s.path);
            let link = user.links.get(&key);
            let open = link.is_none_or(|l| !l.manual && (l.media_id.is_none() || l.found));
            open.then_some((key, s))
        })
        .collect()
}

/// The searches still to make: for each folder the list does not explain and the searches made so
/// far do not settle, its first query that is not in `cache.searches`. Empty unless the list is
/// complete. Each query appears once.
pub fn searches_wanted(scans: &[FolderScan], cache: &Cache, user: &UserData) -> Vec<String> {
    if !list_is_complete(cache, user) {
        return Vec::new();
    }
    let on_list: HashSet<i32> = cache.list.iter().map(|e| e.media_id).collect();
    let mut out: Vec<String> = Vec::new();
    for (key, scan) in search_candidates(scans, user) {
        // A search link whose media the list holds now is the list's to judge.
        let on_list_now = user.links.get(&key).is_some_and(|l| l.media_id.is_some_and(|id| on_list.contains(&id)));
        if on_list_now || search_found(scan, cache, &on_list).is_some() {
            continue;
        }
        if let Some(query) = search_queries(scan).into_iter().find(|q| !cache.searches.contains_key(q))
            && !out.contains(&query)
        {
            out.push(query);
        }
    }
    out
}

/// Links the folders the list left unexplained to the media a cached search found for them, when
/// the match is as confident as a list match and the episodes fit. Never touches a manual link or
/// one the list made, never takes a media the list or another folder holds, and makes no
/// request: `cache.searches` is filled by the engine. Run it after `match_locally`.
pub fn match_by_search(scans: &[FolderScan], cache: &Cache, user: &mut UserData) {
    let _memo = KeyMemo::new();
    if !list_is_complete(cache, user) {
        return;
    }
    let on_list: HashSet<i32> = cache.list.iter().map(|e| e.media_id).collect();
    let candidates = search_candidates(scans, user);
    let open: HashSet<&str> = candidates.iter().map(|(k, _)| k.as_str()).collect();
    // What the other folders hold, and the list.
    let mut taken: HashSet<i32> = on_list;
    taken.extend(
        scans
            .iter()
            .map(|s| link_key(&s.path))
            .filter(|k| !open.contains(k.as_str()))
            .filter_map(|k| user.links.get(&k))
            .flat_map(FolderLink::media_ids),
    );
    let mut proposals: Vec<(f64, String, i32)> = candidates
        .iter()
        .filter_map(|(key, scan)| search_found(scan, cache, &taken).map(|(m, score)| (score, key.clone(), m.id)))
        .collect();
    proposals.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let mut won: HashMap<String, i32> = HashMap::new();
    for (_, key, id) in proposals {
        if taken.insert(id) {
            won.insert(key, id);
        }
    }
    for (key, _) in candidates {
        match won.get(&key) {
            Some(&id) => {
                let link = user.links.entry(key.clone()).or_default();
                let same = link.media_id == Some(id);
                link.set_media(Some(id));
                link.found = true;
                if !same && let Some(scan) = scans.iter().find(|s| link_key(&s.path) == key) {
                    migrate_folder_progress(user, &scan.path, id);
                }
            }
            None => {
                if let Some(link) = user.links.get_mut(&key)
                    && link.found
                {
                    link.set_media(None);
                }
            }
        }
    }
}

/// A later season that AniList names with a subtitle instead of a number ("Clannad S02" is
/// "CLANNAD: After Story"): the one list entry whose title starts with the folder's name and
/// names no season of its own. Only for a folder that names a season after the first, and only
/// when a single entry (not a film, and one the folder's episodes can fit) qualifies.
fn sequel_by_subtitle(
    names: &[TitleKey],
    list_media: &[Candidate],
    plausible: impl Fn(&Media) -> bool,
) -> Option<i32> {
    let disk = names.iter().find(|k| k.season.is_some_and(|s| s >= 2))?;
    let prefix = format!("{} ", disk.base);
    // The first season, which the folder's plain name is, must be on the list as well: a title
    // that merely extends the name ("Grand Blue Dreaming" for "Grand Blue") is that season itself.
    let named = |c: &Candidate| c.keys.iter().any(|k| k.key.base == disk.base);
    let year = |c: &Candidate| c.media.season_year.or(c.media.start_year);
    let first_season = list_media.iter().filter(|c| named(c)).filter_map(year).min()?;
    let mut found = list_media.iter().filter(|c| {
        !c.media.is_single_feature()
            && !named(c)
            && year(c) > Some(first_season)
            && plausible(c.media)
            && c.keys.iter().any(|k| {
                let k = &k.key;
                k.season.is_none() && k.part.is_none() && k.base.starts_with(&prefix)
            })
    });
    let first = found.next()?;
    found.next().is_none().then_some(first.media.id)
}

/// Absolute season numbers: a long series that AniList keeps as one entry ("BLEACH", 366
/// episodes) is split into many seasons by release groups, and its later parts are AniList
/// entries named by a subtitle with no number ("Thousand-Year Blood War"). A folder "Bleach
/// (Season 17)" whose files are titled "Bleach Thousand Year Blood War" is the entry named like
/// the files, whatever its season number says. Only when the folder's name is a long entry of
/// its own on the list (so the number can be an absolute one), the files' title adds words to
/// the folder's, and exactly one entry, with its part ("pt.2"), fits the files' title. A season
/// number of a short series ("Re Zero Season 4") never gets here.
fn absolute_season_by_subtitle(
    names: &[TitleKey],
    list_media: &[Candidate],
    plausible: impl Fn(&Media) -> bool,
) -> Option<i32> {
    /// An entry this long cannot be one season: a release group counts its seasons on.
    const LONG_SERIES: u32 = 50;
    let folder = names.first().filter(|k| k.season.is_some_and(|s| s >= 2))?;
    let prefix = format!("{} ", folder.base);
    let long_root = list_media.iter().any(|c| {
        c.media.episodes.is_some_and(|e| e >= LONG_SERIES)
            && c.keys.iter().any(|k| {
                let k = &k.key;
                k.base == folder.base && k.season.is_none() && k.part.is_none()
            })
    });
    if !long_root {
        return None;
    }
    names
        .iter()
        .filter(|k| k.base.starts_with(&prefix))
        .find_map(|k| {
            // The files' own name, without the folder's season: a part ("pt.2") stays.
            let mut own = k.clone();
            own.season = k.part.map(|_| 1);
            best_candidate(&[own], list_media, CONFIDENT, &plausible).map(|(m, _)| m.id)
        })
}

/// A folder of films numbered 1 to n ("Fate Stay Night Heaven's Feel - 01..03") that no entry is
/// named like, but exactly n single-feature entries on the list carry its name: one film each,
/// in release order. Empty when anything else is the case.
fn film_series(names: &[TitleKey], numbers: &[u32], list_media: &[Candidate]) -> Vec<i32> {
    let mut sorted = numbers.to_vec();
    sorted.sort_unstable();
    if sorted.len() < 2 || sorted.iter().enumerate().any(|(i, &n)| n as usize != i + 1) {
        return Vec::new();
    }
    let mut films: Vec<&Media> = list_media
        .iter()
        .filter(|c| c.media.is_single_feature() && c.score(names, 0.75) >= 0.75)
        .map(|c| c.media)
        .collect();
    if films.len() != sorted.len() {
        return Vec::new();
    }
    films.sort_by_key(|m| (m.season_year.or(m.start_year), m.id));
    films.dedup_by_key(|m| m.id);
    films.iter().map(|m| m.id).collect()
}

/// The seasons that follow `first` on the list under the same name, in order ("Fate/Zero" then
/// "Fate/Zero 2nd Season"): TV entries whose title has the same words and the next season number.
/// Stops at the first season that is missing or named twice.
fn sequel_chain<'a>(first: &Candidate, list_media: &[Candidate<'a>]) -> Vec<&'a Media> {
    let bases: Vec<&str> = first.keys.iter().map(|k| k.key.base.as_str()).filter(|b| b.len() >= 5).collect();
    // A title of the same name and its season; no season is the first.
    let season_of = |c: &Candidate| -> Option<(u32, bool)> {
        c.keys
            .iter()
            .filter_map(|k| {
                let k = &k.key;
                bases.contains(&k.base.as_str()).then(|| (k.season.unwrap_or(1), k.part.is_some()))
            })
            .max()
    };
    // A split cour ("Season 3 Part 2") has no chain to follow from here.
    let Some((own, false)) = season_of(first) else { return Vec::new() };
    let mut next = own + 1;
    let mut out: Vec<&Media> = Vec::new();
    loop {
        let mut found = list_media.iter().filter(|c| {
            let m = c.media;
            m.id != first.media.id
                && !m.is_single_feature()
                && m.episodes.is_some_and(|e| e > 0)
                && !matches!(m.format.as_deref(), Some("SPECIAL" | "MOVIE" | "MUSIC"))
                && season_of(c) == Some((next, false))
        });
        match (found.next(), found.next()) {
            (Some(c), None) => out.push(c.media),
            _ => return out,
        }
        next += 1;
    }
}

/// The entries after `first` that a folder's files also cover, when the numbers run on across
/// them: 25 files "1..25" for "Fate/Zero" (13 episodes) and "Fate/Zero 2nd Season" (12). The
/// first episode of each later entry must be there, and the last file inside the last entry.
/// Empty for a folder that fits `first` or starts past it (a later season numbered on).
fn split_chain(numbers: &[u32], first: &Media, list_media: &[Candidate]) -> Vec<i32> {
    let (Some(&min), Some(&max)) = (numbers.iter().min(), numbers.iter().max()) else { return Vec::new() };
    let Some(total) = first.episodes.filter(|&t| t > 0) else { return Vec::new() };
    if min > total || max <= total {
        return Vec::new();
    }
    let (mut covered, mut also) = (total, Vec::new());
    for next in sequel_chain(&Candidate::new(first), list_media) {
        if !numbers.contains(&(covered + 1)) {
            return Vec::new();
        }
        covered += next.episodes.unwrap_or(0);
        also.push(next.id);
        if max <= covered {
            return also;
        }
    }
    Vec::new()
}

/// Search roots to walk for list shows that have no folder in `library_dirs`.
/// Uses `settings.search_roots` when non-empty; otherwise the unique parent directory of each
/// library folder, but never a whole drive (`D:\`, `/`) and never a folder inside the library,
/// which the library scan already reads.
pub fn effective_search_roots(settings: &Settings) -> Vec<PathBuf> {
    let raw: Vec<PathBuf> = if settings.search_roots.is_empty() {
        let library: Vec<PathBuf> =
            settings.library_dirs.iter().map(|d| PathBuf::from(dir_key(d))).collect();
        settings
            .library_dirs
            .iter()
            .filter_map(|d| d.parent())
            // A root has no parent of its own.
            .filter(|p| p.parent().is_some())
            .filter(|p| {
                let key = PathBuf::from(dir_key(p));
                !library.iter().any(|l| key.starts_with(l))
            })
            .map(Path::to_path_buf)
            .collect()
    } else {
        settings.search_roots.clone()
    };
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for root in raw {
        if root.as_os_str().is_empty() {
            continue;
        }
        if seen.insert(dir_key(&root)) {
            out.push(root);
        }
    }
    out
}

/// Watching (`CURRENT` or `REPEATING`) list media that have no folder in `scans`.
pub fn missing_watching_media<'a>(
    scans: &[FolderScan],
    cache: &'a Cache,
    user: &UserData,
) -> Vec<&'a Media> {
    let claimed: HashSet<i32> = scans
        .iter()
        .filter_map(|s| user.links.get(&link_key(&s.path)))
        .flat_map(FolderLink::media_ids)
        .collect();
    let mut seen = HashSet::new();
    cache
        .list
        .iter()
        .filter(|e| e.status.is_watching() && !claimed.contains(&e.media_id))
        .filter_map(|e| cache.media.get(&e.media_id).map(Arc::as_ref))
        .filter(|m| seen.insert(m.id))
        .collect()
}

/// Display name for a bare-season folder (`"Season 2"` -> `Some("Ao Ashi / Season 2")`).
pub fn display_name_for_path(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_string_lossy();
    if !is_season_only(&name) {
        return None;
    }
    let parent = path.parent()?.file_name()?.to_string_lossy();
    (!parent.is_empty()).then(|| format!("{parent} / {name}"))
}

fn candidate_display_name(dir: &CandidateDir) -> Option<String> {
    if is_season_only(&dir.name) {
        dir.parent_name.as_ref().map(|parent| format!("{parent} / {}", dir.name))
    } else {
        None
    }
}

/// A directory under a search root whose name confidently matches a missing list entry.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchMatch {
    pub path: PathBuf,
    pub display_name: Option<String>,
    pub media_id: i32,
    pub score: f64,
    pub depth: usize,
}

/// Scores directory names from a search-root walk against `missing_media` using `CONFIDENT`
/// matching, skipping directories with a manual link or unlink. Best matches come first.
pub fn rank_search_candidates(
    candidates: &[CandidateDir],
    missing_media: &[&Media],
    user: &UserData,
) -> Vec<SearchMatch> {
    if missing_media.is_empty() {
        return Vec::new();
    }
    let _memo = KeyMemo::new();
    let missing: Vec<Candidate> = missing_media.iter().copied().map(Candidate::new).collect();
    let mut proposals = Vec::new();
    for dir in candidates {
        if user.links.get(&link_key(&dir.path)).is_some_and(|l| l.manual) {
            continue;
        }
        let display_name = candidate_display_name(dir);
        let key_name = display_name.as_deref().unwrap_or(&dir.name);
        let names = [title_key(key_name)];
        if let Some((media, score)) = best_candidate(&names, &missing, CONFIDENT, |_| true) {
            proposals.push(SearchMatch {
                path: dir.path.clone(),
                display_name,
                media_id: media.id,
                score,
                depth: dir.depth,
            });
        }
    }
    proposals.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| a.depth.cmp(&b.depth))
            .then_with(|| a.path.cmp(&b.path))
    });
    proposals
}

/// Verifies scanned folders from a search-root candidate against `missing_media`, links the
/// winning matches in `user.links` (preserving offsets and respecting manual links/unlinks), and
/// returns the accepted `(FolderScan, media_id)` pairs.
pub fn accept_scanned_search_match(
    scanned: &[FolderScan],
    missing_media: &[&Media],
    taken: &HashSet<i32>,
    user: &mut UserData,
) -> Vec<(FolderScan, i32)> {
    let _memo = KeyMemo::new();
    let mut accepted = Vec::new();
    let mut local_taken = HashSet::new();
    let missing: Vec<Candidate> = missing_media.iter().copied().map(Candidate::new).collect();
    for scan in scanned {
        let key = link_key(&scan.path);
        if user.links.get(&key).is_some_and(|l| l.manual) {
            continue;
        }
        let names = folder_name_keys(scan);
        let numbers = episode_numbers(scan);
        let Some((media, _)) = best_candidate(&names, &missing, CONFIDENT, |m| episodes_fit(&numbers, m)) else {
            continue;
        };
        if taken.contains(&media.id) || !local_taken.insert(media.id) {
            continue;
        }
        user.links.entry(key).or_default().set_media(Some(media.id));
        migrate_folder_progress(user, &scan.path, media.id);
        accepted.push((scan.clone(), media.id));
    }
    accepted
}

// ---------------------------------------------------------------------------------------------
// Progress
// ---------------------------------------------------------------------------------------------

/// Records the last episode watched (AniList numbering) at `now`.
pub fn set_progress(user: &mut UserData, key: &ShowKey, episode: u32, now: i64) {
    user.progress.insert(key.as_store_key(), LocalProgress { episode, at: now });
}

/// Moves progress stored under `folder:<path>` to `anilist:<id>` when the folder is matched or
/// linked, keeping whichever timestamp is newer.
pub fn migrate_folder_progress(user: &mut UserData, folder: &Path, media_id: i32) {
    let from_key = ShowKey::Folder(folder.to_path_buf()).as_store_key();
    let Some(folder_prog) = user.progress.remove(&from_key) else {
        return;
    };
    let to_key = ShowKey::Media(media_id).as_store_key();
    let keep_folder = user.progress.get(&to_key).is_none_or(|existing| {
        folder_prog.at > existing.at
            || (folder_prog.at == existing.at && folder_prog.episode >= existing.episode)
    });
    if keep_folder {
        user.progress.insert(to_key, folder_prog);
    }
}

/// Picks the effective progress between local progress and AniList's list entry (newer wins).
pub fn merge_progress(
    key: &ShowKey,
    entry: Option<&ListEntry>,
    user: &UserData,
) -> (u32, ProgressSource) {
    let local = user.progress.get(&key.as_store_key()).copied();
    match (local, entry) {
        (Some(l), Some(e)) => {
            if l.at >= e.updated_at {
                (l.episode, ProgressSource::Local)
            } else {
                (e.progress, ProgressSource::AniList)
            }
        }
        (Some(l), None) => (l.episode, ProgressSource::Local),
        (None, Some(e)) => (e.progress, ProgressSource::AniList),
        (None, None) => (0, ProgressSource::None),
    }
}

// ---------------------------------------------------------------------------------------------
// The shelf
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ShowKey {
    Media(i32),
    Folder(PathBuf),
}

impl ShowKey {
    /// `anilist:<id>` or `folder:<path>`: the key progress is saved under.
    pub fn as_store_key(&self) -> String {
        match self {
            ShowKey::Media(id) => format!("anilist:{id}"),
            ShowKey::Folder(path) => format!("folder:{}", path.to_string_lossy()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProgressSource {
    Local,
    AniList,
    None,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Episode {
    /// AniList's number (the offset applied).
    pub number: u32,
    /// Best first: highest version, then newest. Empty for an aired episode not downloaded.
    pub files: Vec<Arc<VideoFile>>,
    pub aired: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Show {
    pub key: ShowKey,
    pub title: String,
    pub media: Option<Arc<Media>>,
    /// The folder holding the show's files, or the first of them.
    pub folder: Option<FolderScan>,
    /// The other folders linked to the same entry (one arc of a series per folder).
    #[serde(default)]
    pub more_folders: Vec<FolderScan>,
    /// The folder also holds other entries (a folder of two seasons), and `folder` has only the
    /// files of this one.
    #[serde(default)]
    pub shares_folder: bool,
    pub list_status: Option<ListStatus>,
    pub episodes: Vec<Episode>,
    /// Openings, endings, recaps, ranges and files in subfolders.
    pub extras: Vec<Arc<VideoFile>>,
    pub offset: i32,
    /// The user set the offset by hand (the stepper), instead of it being worked out.
    pub offset_manual: bool,
    pub progress: u32,
    pub progress_source: ProgressSource,
    pub next_episode: Option<u32>,
    pub unwatched_downloaded: u32,
    pub total_episodes: Option<u32>,
    pub last_file_at: i64,
    /// When the user last moved on in this show, epoch seconds: the newer of AniList's list entry
    /// and tana's own progress (0 when neither exists). goanime sorted its list by this, so the
    /// show being watched sat on top.
    pub last_watched_at: i64,
    /// `<posters_dir>/<id>.jpg` when downloaded. Filled by the engine.
    pub poster: Option<PathBuf>,
    /// `<banners_dir>/<id>.jpg` when downloaded. Filled by the engine.
    pub banner: Option<PathBuf>,
    /// The folder between the library root and the show ("Seasonal", "Movies", "Series"), the
    /// first level only; empty when the show sits directly in a library folder or has no folder.
    pub category: String,
}

impl Show {
    /// RGB seed for this show's colour scheme: the colours extracted from its banner or poster,
    /// else AniList's `cover_color`, else `None` (use the app seed).
    pub fn accent_seed(&self) -> Option<[u8; 3]> {
        self.media.as_ref()?.accent_seed()
    }

    /// RGB tint for the banner fade, from the extracted colours; `None` until they are read.
    pub fn tint_seed(&self) -> Option<[u8; 3]> {
        self.media.as_ref()?.tint_seed()
    }

    /// The show as saved for the boot shelf: what a card draws, without the file lists and the
    /// long texts.
    pub fn for_boot(&self) -> Show {
        let folder = |f: &FolderScan| FolderScan {
            path: f.path.clone(), name: f.name.clone(), category: f.category.clone(),
            modified: f.modified, files: Vec::new(),
        };
        Show {
            key: self.key.clone(),
            title: self.title.clone(),
            media: self.media.as_ref().map(|m| Arc::new(Media {
                id: m.id,
                title_romaji: m.title_romaji.clone(),
                title_english: m.title_english.clone(),
                title_native: m.title_native.clone(),
                format: m.format.clone(),
                status: m.status.clone(),
                episodes: m.episodes,
                duration: m.duration,
                season: m.season.clone(),
                season_year: m.season_year,
                start_year: m.start_year,
                cover_color: m.cover_color.clone(),
                average_score: m.average_score,
                next_airing: m.next_airing,
                fetched_at: m.fetched_at,
                palette: m.palette,
                ..Default::default()
            })),
            folder: self.folder.as_ref().map(folder),
            more_folders: self.more_folders.iter().map(folder).collect(),
            shares_folder: self.shares_folder,
            list_status: self.list_status,
            episodes: Vec::new(),
            extras: Vec::new(),
            offset: self.offset,
            offset_manual: self.offset_manual,
            progress: self.progress,
            progress_source: self.progress_source,
            next_episode: self.next_episode,
            unwatched_downloaded: self.unwatched_downloaded,
            total_episodes: self.total_episodes,
            last_file_at: self.last_file_at,
            last_watched_at: self.last_watched_at,
            poster: self.poster.clone(),
            banner: self.banner.clone(),
            category: self.category.clone(),
        }
    }

    /// On the AniList Watching list but with no folder.
    pub fn is_greyed(&self) -> bool {
        self.folder.is_none() && self.list_status.is_some_and(ListStatus::is_watching)
    }

    /// Something is left to watch, like goanime's `!CaughtUp()`: an aired episode past the
    /// progress (whether downloaded or not), or a downloaded one when AniList's count is unknown.
    pub fn is_behind(&self) -> bool {
        let aired = self.media.as_deref().and_then(Media::aired_episodes);
        aired.is_some_and(|aired| self.progress < aired) || self.next_episode.is_some()
    }

    /// The first aired episode after the progress when it is not downloaded: the show is behind
    /// but has nothing to play.
    pub fn next_missing(&self) -> Option<u32> {
        (self.is_behind() && self.next_episode.is_none()).then_some(self.progress + 1)
    }

    /// The file to play for an episode.
    pub fn best_file(&self, ep: u32) -> Option<&VideoFile> {
        let index = self.episodes.binary_search_by_key(&ep, |e| e.number).ok()?;
        self.episodes[index].files.first().map(Arc::as_ref)
    }
}

#[derive(Debug, Clone, Default)]
pub struct Shelf {
    pub shows: Vec<Show>,
    /// Folders with no media: matching found nothing yet.
    pub unlinked_folders: Vec<PathBuf>,
    /// Library folders that are not there (an unmounted drive): their shows are missing from the
    /// shelf, and the engine looks again when the window regains focus. Filled by the engine.
    pub missing_dirs: Vec<PathBuf>,
    pub built_at: i64,
    /// What building it showed about the numbers of each folder's files, for
    /// `remember_seen_episodes`. The engine drops it after that.
    pub learned: Vec<Learned>,
    /// Loaded from the boot file (`engine::load_boot_shelf`), not built from a scan yet: cards
    /// are complete, but `episodes`, `extras`, `folder.files` and the long texts are empty, so
    /// do not offer play or the show page until a snapshot with `provisional == false` arrives.
    pub provisional: bool,
}

/// The sections of the one shelf, in the order they are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShelfSection {
    /// An aired episode waits to be watched (downloaded or not).
    UpNext,
    /// Caught up with what is downloaded.
    UpToDate,
    /// On the Watching list, no folder.
    NotDownloaded,
    /// A folder whose entry is not being watched on the user's list, or that is not matched.
    NotOnYourList,
}

impl ShelfSection {
    pub fn title(self) -> &'static str {
        match self {
            Self::UpNext => "Up next",
            Self::UpToDate => "Up to date",
            Self::NotDownloaded => "Not downloaded",
            Self::NotOnYourList => "Not on your list",
        }
    }
}

impl Shelf {
    /// The shelf as sections of indices into `shows`; empty sections are left out.
    ///
    /// The first three sections are ordered like goanime's list (see `goanime_order`).
    ///
    /// - Up next: the show last watched first.
    /// - Up to date: the soonest next airing first, unknown last.
    /// - Not downloaded: Watching-list entries without a folder, behind-first then caught up.
    /// - Not on your list: folders that are not CURRENT or REPEATING on the list, and unmatched
    ///   ones, alphabetical.
    ///
    /// Without an AniList list at all (no username yet) every folder falls into Up next or Up to
    /// date by its own progress.
    pub fn sections(&self) -> Vec<(ShelfSection, Vec<usize>)> {
        let has_list = self.shows.iter().any(|s| s.list_status.is_some());
        let mut buckets: [Vec<usize>; 4] = Default::default();
        for (ix, show) in self.shows.iter().enumerate() {
            let bucket = if show.folder.is_none() {
                if !show.is_greyed() {
                    continue;
                }
                2
            } else if has_list && !show.list_status.is_some_and(ListStatus::is_watching) {
                3
            } else if show.is_behind() {
                0
            } else {
                1
            };
            buckets[bucket].push(ix);
        }
        let by_goanime = |a: &usize, b: &usize| goanime_order(&self.shows[*a], &self.shows[*b]);
        for bucket in &mut buckets[..3] {
            bucket.sort_by(by_goanime);
        }
        buckets[3].sort_by_key(|ix| self.shows[*ix].title.to_lowercase());
        let kinds = [
            ShelfSection::UpNext,
            ShelfSection::UpToDate,
            ShelfSection::NotDownloaded,
            ShelfSection::NotOnYourList,
        ];
        kinds.into_iter().zip(buckets).filter(|(_, ix)| !ix.is_empty()).collect()
    }
}

/// Whether there is nothing left to watch, like goanime's `CaughtUp` (progress >= next episode - 1).
/// It goes by the episodes AniList says have aired, not by the files: an aired episode that is not
/// downloaded yet is still something to watch.
fn caught_up(show: &Show) -> bool {
    !show.is_behind()
}

/// goanime's `SortEntries`, used by every bucket but "Not on your list":
/// 1. Shows with something to watch first, the most recently touched (`last_watched_at`) first.
///    When neither was ever touched, the newest file stands in.
/// 2. Then caught-up shows, the soonest next airing first and unknown airing times
///    last.
/// 3. Ties go to the more recently touched, then to the lowercased title.
fn goanime_order(a: &Show, b: &Show) -> Ordering {
    let airs = |s: &Show| s.media.as_ref().and_then(|m| m.next_airing).map(|(_, at)| at);
    let (a_done, b_done) = (caught_up(a), caught_up(b));
    let airing = match (a_done && b_done, airs(a), airs(b)) {
        (true, Some(x), Some(y)) => x.cmp(&y),
        (true, Some(_), None) => Ordering::Less,
        (true, None, Some(_)) => Ordering::Greater,
        _ => Ordering::Equal,
    };
    a_done
        .cmp(&b_done)
        .then(airing)
        .then(b.last_watched_at.cmp(&a.last_watched_at))
        .then_with(|| {
            if a.last_watched_at == 0 && b.last_watched_at == 0 {
                b.last_file_at.cmp(&a.last_file_at)
            } else {
                Ordering::Equal
            }
        })
        .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
}

/// What to store in a folder's link (`FolderLink::offset` and `FolderLink::namings`).
#[derive(Debug, Clone)]
pub struct Learned {
    /// The link's key.
    folder: String,
    offset: Option<i32>,
    namings: Vec<Naming>,
}

/// The number in the name of an episode; `None` for an extra or a file in a subfolder.
fn number_of(file: &VideoFile) -> Option<u32> {
    file.parsed.episode.filter(|_| !file.in_subfolder && !file.parsed.extra)
}

/// The numbered files of a folder that name the show and season alike.
struct Named<'a> {
    /// See `Naming::name`.
    name: String,
    /// The spellings of that name.
    titles: Vec<(&'a str, Option<u32>)>,
    /// Never empty.
    files: Vec<(u32, &'a VideoFile)>,
}

impl Named<'_> {
    /// The lowest and highest number.
    fn range(&self) -> (u32, u32) {
        self.files.iter().fold((u32::MAX, 0), |(lo, hi), &(n, _)| (lo.min(n), hi.max(n)))
    }

    fn season(&self) -> Option<u32> {
        self.titles[0].1
    }
}

fn named_alike<'a>(files: impl Iterator<Item = &'a Arc<VideoFile>>) -> Vec<Named<'a>> {
    let mut out: Vec<Named> = Vec::new();
    for file in files {
        let Some(number) = number_of(file) else { continue };
        let title = (file.parsed.title.as_str(), file.parsed.season);
        if let Some(named) = out.iter_mut().find(|n| n.titles.contains(&title)) {
            named.files.push((number, file));
            continue;
        }
        let mut name: String = title.0.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect();
        if let Some(season) = title.1 {
            name += &format!(" s{season}");
        }
        match out.iter_mut().find(|n| n.name == name) {
            Some(named) => {
                named.titles.push(title);
                named.files.push((number, file));
            }
            None => out.push(Named { name, titles: vec![title], files: vec![(number, file)] }),
        }
    }
    out
}

/// The offsets of a folder's files.
struct Numbering<'a> {
    /// For every file that `named` does not hold.
    offset: i32,
    named: Vec<(Named<'a>, i32)>,
}

impl Numbering<'_> {
    fn number(&self, file: &VideoFile) -> Option<u32> {
        let title = (file.parsed.title.as_str(), file.parsed.season);
        let offset = self.named.iter().find(|(n, _)| n.titles.contains(&title)).map_or(self.offset, |n| n.1);
        u32::try_from(i64::from(number_of(file)?) + i64::from(offset)).ok().filter(|&n| n >= 1)
    }

    /// The offset to show for the folder: that of its first episode.
    fn shown(&self) -> i32 {
        let first = |(named, offset): &&(Named, i32)| i64::from(named.range().0) + i64::from(*offset);
        self.named.iter().min_by_key(first).map_or(self.offset, |n| n.1)
    }
}

/// Works out the offsets of a folder's files, and what to remember about them.
///
/// Each way of naming is numbered by itself. A renamed file is recognised by its size: when the
/// last file of a naming has another number now, what that naming's numbers said no longer holds,
/// and the user's offset moves along so that the file stays the episode it was.
fn number_folder<'a>(
    source: &Source<'a>,
    media: Option<&Media>,
    earlier: &dyn Fn() -> &'a [Earlier],
    progress: Option<u32>,
) -> (Numbering<'a>, Option<Learned>) {
    let plain = |offset| (Numbering { offset, named: Vec::new() }, None);
    if let Some(offset) = source.offset {
        return plain(offset);
    }
    let Some(link) = source.link.filter(|l| media.is_some() || l.offset.is_some()) else { return plain(0) };
    let folder_offset = link.offset.unwrap_or(0);
    let named = named_alike(source.scan.files.iter());
    if named.is_empty() {
        return plain(folder_offset);
    }

    // The namings whose last file has another number now: where it went and its number there.
    let moved: Vec<(&Naming, usize, u32)> = link
        .namings
        .iter()
        .filter_map(|naming| {
            let (number, size) = naming.last;
            let files = named.iter().enumerate().flat_map(|(i, n)| n.files.iter().map(move |f| (i, f)));
            let mut same = files.filter(|(_, (_, file))| size > 0 && file.size == size);
            match (same.next(), same.next()) {
                (Some((at, &(now, _))), None) if now != number => Some((naming, at, now)),
                _ => None,
            }
        })
        .collect();

    let mut offsets = Vec::with_capacity(named.len());
    let mut namings = Vec::with_capacity(named.len());
    for (i, files) in named.iter().enumerate() {
        let known = link.namings.iter().find(|n| n.name == files.name);
        let evidence = known.filter(|k| !moved.iter().any(|(naming, at, _)| *at == i && std::ptr::eq(*naming, *k)));
        let range = files.range();
        // An older version kept one range for the folder, whatever the names were. With the last
        // file gone while earlier ones are left, it was about other names.
        let seen = evidence.map(|k| k.seen).or_else(|| {
            link.seen.filter(|seen| link.namings.is_empty() && named.len() == 1 && range.1 >= seen.1)
        });
        let (automatic, seen, settled) =
            automatic_offset(files, seen, evidence.and_then(|k| k.settled), media, earlier, progress);
        let by_hand = link.offset.map(|folder| match moved.iter().find(|m| m.1 == i) {
            Some((naming, _, now)) => naming.offset.unwrap_or(folder) + naming.last.0 as i32 - *now as i32,
            None => known.and_then(|k| k.offset).unwrap_or(folder),
        });
        let last = files.files.iter().max_by_key(|f| f.0).map_or((0, 0), |&(n, file)| (n, file.size));
        namings.push(Naming { name: files.name.clone(), seen, last, settled, offset: by_hand });
        offsets.push(by_hand.unwrap_or(automatic));
    }

    // One offset for all is the folder's own.
    let offset = if namings.iter().all(|n| n.offset == namings[0].offset) { namings[0].offset } else { link.offset };
    // A name no file has now can come back (the rename is undone, or its episodes were deleted).
    let gone = link.namings.iter().filter(|k| named.iter().all(|n| n.name != k.name));
    namings.extend(gone.map(|known| Naming {
        last: (0, 0),
        offset: link.offset.map(|folder| known.offset.unwrap_or(folder)),
        ..known.clone()
    }));
    for naming in &mut namings {
        naming.offset = naming.offset.filter(|o| Some(*o) != offset);
    }
    let learned = Learned { folder: link_key(&source.scan.path), offset, namings };
    (Numbering { offset: folder_offset, named: named.into_iter().zip(offsets).collect() }, Some(learned))
}

/// The offset of files that are named alike, with the range and the settled offset to remember
/// (`Naming::seen` and `Naming::settled`). The numbers ever seen count as well as the current ones,
/// so deleting watched files does not lose the offset and new files refine it. When those would
/// put a current file outside the entry (a renumbered re-download), only the current ones count.
fn automatic_offset<'a>(
    files: &Named,
    seen: Option<(u32, u32)>,
    settled: Option<i32>,
    media: Option<&Media>,
    earlier: &dyn Fn() -> &'a [Earlier],
    progress: Option<u32>,
) -> (i32, (u32, u32), Option<i32>) {
    let now = files.range();
    let wide = seen.map_or(now, |(lo, hi)| (lo.min(now.0), hi.max(now.1)));
    let Some(total) = media.and_then(|m| m.episodes).filter(|&t| t > 0) else { return (0, wide, settled) };

    let tries = [(wide, settled), (now, None)];
    for (range, settled) in tries {
        if range.1 > total
            && let Some(offset) = earlier().iter().find_map(|e| e.offset_past_the_end(range, total, files.season()))
        {
            return (offset, range, settled);
        }
    }
    for (range, settled) in tries {
        let (offset, settled) = if range.1 > total {
            guessed_offset(range.0, range.1, total, progress, now.0, settled)
        } else {
            // A lower number than any before can show that the numbers count on after all.
            let settled = settled.filter(|&o| if o == 0 { seen.is_some_and(|s| s.0 <= now.0) } else { range.0 as i32 + o >= 1 });
            match (settled, progress) {
                (Some(offset), _) => (offset, settled),
                (None, None) => (0, None),
                (None, Some(progress)) => {
                    let offset = if now.0 > progress + 1 {
                        earlier().iter().find_map(|e| e.offset_inside(files, range.0, progress)).unwrap_or(0)
                    } else {
                        0
                    };
                    (offset, Some(offset))
                }
            }
        };
        let fits = |n: u32| (1..=i64::from(total)).contains(&(i64::from(n) + i64::from(offset)));
        if range == now || (fits(now.0) && fits(now.1)) {
            return (offset, range, settled);
        }
    }
    unreachable!("the current range is always taken")
}

/// The offset that makes episode numbers `min..=max` AniList's, for an entry of `total` episodes:
/// non-zero when the numbers count on from an earlier season ("- 25" for episode 1). `progress` is
/// the episodes watched so far (`None` when nothing tracks the show yet), `first` the lowest number
/// still on disk and `settled` the offset decided before. Also returns the offset to settle on.
/// Only for numbers past the end of the entry that no earlier entries explain.
fn guessed_offset(
    min: u32,
    max: u32,
    total: u32,
    progress: Option<u32>,
    first: u32,
    settled: Option<i32>,
) -> (i32, Option<i32>) {
    let span = max - min + 1;
    // A run as long as the season is the whole season, counted on from the earlier ones
    // ("S03E49..E72" of a 24 episode third season is 1..24).
    if span >= total {
        return (1 - min as i32, None);
    }
    // Every number is past the end: land on a season boundary (49..51 of 24 is 1..3, 15..24 of
    // 12 is 3..12), never on episode 1 of a season the run is only the tail of.
    if min > total {
        return (-(((min - 1) / total * total) as i32), None);
    }
    // A season that fits except for a file or two past the end ("10".."13" of 12, where 13 is an
    // OVA) keeps its numbers.
    if span * 2 <= total {
        return (0, None);
    }
    // A long run starts inside the season and spills past its end. Either the numbering continues
    // from an earlier stage ("S06E04".."E12" of an 11 episode entry, the first numbers belonging
    // to the earlier entry: 1..9), or the watched episodes were deleted and the numbering is the
    // entry's own plus a shift. The offset is at most `total - max` (the last file is at most the
    // last episode). When the progress says the first file is the next unwatched episode, that is
    // the offset; otherwise the tail reading wins.
    let possible = 1 - min as i32..=total as i32 - max as i32;
    if let Some(offset) = settled.filter(|o| possible.contains(o)) {
        return (offset, settled);
    }
    let low = *possible.start();
    let Some(progress) = progress else { return (low, None) };
    if progress == 0 {
        return (low, Some(low));
    }
    // The first file is the next episode only until that one is watched, so what it says is
    // settled on: the numbers must not move as the progress goes on, deleting files or not. After
    // a deletion the first file left is the better clue.
    let next_is = |n: u32| Some(progress as i32 + 1 - n as i32).filter(|o| possible.contains(o));
    match next_is(first) {
        Some(offset) => (offset, Some(offset)),
        None => (next_is(min).unwrap_or(low), None),
    }
}

/// The progress, or `None` when neither the user nor the list has any for the show.
fn known_progress(progress: u32, source: ProgressSource) -> Option<u32> {
    (source != ProgressSource::None).then_some(progress)
}

/// Stores what building the shelf from `user` showed about the episode numbers of each folder in
/// its link, so later scans keep the evidence after files are deleted or renamed. Returns whether
/// anything changed (nothing to save otherwise).
pub fn remember_seen_episodes(shelf: &Shelf, user: &mut UserData) -> bool {
    let mut changed = false;
    for Learned { folder, offset, namings } in &shelf.learned {
        let Some(link) = user.links.get_mut(folder) else { continue };
        if (link.offset, &link.namings, link.seen) != (*offset, namings, None) {
            (link.offset, link.namings, link.seen) = (*offset, namings.clone(), None);
            changed = true;
        }
    }
    changed
}

/// The episode numbers of a folder's direct, non-extra files.
fn episode_numbers(scan: &FolderScan) -> Vec<u32> {
    scan.files.iter().filter_map(|f| number_of(f)).collect()
}

/// Whether a folder with these episode numbers can be this media: they fit its length, as they
/// are or shifted by an offset. An unknown length, or no numbers, never rules a media out.
fn episodes_fit(numbers: &[u32], media: &Media) -> bool {
    let Some(total) = media.episodes else { return true };
    let (Some(&min), Some(&max)) = (numbers.iter().min(), numbers.iter().max()) else { return true };
    // A film or one-episode entry holds one file whatever its number says.
    if media.is_single_feature() && numbers.len() == 1 {
        return true;
    }
    max <= total || max - min < total
}

/// One folder's contribution to a show: its files, or the part of them that belongs to the show.
struct Source<'a> {
    scan: &'a FolderScan,
    link: Option<&'a FolderLink>,
    /// The file numbers that belong to the show; every file when the folder holds only this
    /// show. Files without a number go with the folder's first entry.
    range: Option<(u32, u32)>,
    /// The offset of a part of a folder that holds several entries.
    offset: Option<i32>,
    first_part: bool,
}

impl Source<'_> {
    fn has(&self, file: &VideoFile) -> bool {
        let Some((from, to)) = self.range else { return true };
        match (file.in_subfolder || file.parsed.extra, file.parsed.episode) {
            (false, Some(n)) => (from..=to).contains(&n),
            _ => self.first_part,
        }
    }

    fn files(&self) -> impl Iterator<Item = &Arc<VideoFile>> {
        self.scan.files.iter().filter(|f| self.has(f))
    }

    /// The folder as the show sees it: the files that are its own.
    fn folder(&self) -> FolderScan {
        let mut folder = self.scan.clone();
        if self.range.is_some() {
            folder.files.retain(|f| self.has(f));
        }
        folder
    }
}

/// The entries on the list that come before one, by the names one of its titles gives them. Files
/// can be numbered on from them: "S06E02" is episode 1 of a "2nd STAGE" after a "1st STAGE" of one
/// episode, and "- 49" is episode 1 of a third season after two of 24.
struct Earlier {
    own: TitleKey,
    /// See `lengths_before`.
    lengths: Vec<u32>,
}

impl Earlier {
    /// The lengths, the likeliest first: files that name a season count from a nearby entry,
    /// plain numbers from the first.
    fn likeliest(&self, file_season: Option<u32>, mut fits: impl FnMut(u32) -> bool) -> Option<i32> {
        let mut found = self.lengths.iter().copied().filter(|&before| fits(before));
        let before = if file_season.is_some() { found.next() } else { found.next_back() };
        before.and_then(|b| i32::try_from(b).ok()).map(|b| -b)
    }

    /// The offset of numbers that go past the end of the entry. It does not depend on the
    /// progress or on which files are still there.
    fn offset_past_the_end(&self, (lo, hi): (u32, u32), total: u32, file_season: Option<u32>) -> Option<i32> {
        let ((season, part), _) = self.own.place()?;
        // Numbers that start inside the entry and carry its own season are its own ("S02E10" to
        // "S02E13" of 12, where 13 is an extra), unless the season is split in parts.
        if lo <= total && part == 1 && file_season == Some(season) {
            return None;
        }
        self.likeliest(file_season, |before| lo > before && hi - before <= total)
    }

    /// The offset of numbers that would also fit the entry as they are ("- 13" of a second season
    /// of 24 after one of 12), when only the earlier entries explain the progress: the next
    /// episode is missing before the first file, which is the first of the entry or the next one
    /// once numbered on from them. `None` for files that name the entry or its season.
    fn offset_inside(&self, files: &Named, lowest: u32, progress: u32) -> Option<i32> {
        let ((season, part), _) = self.own.place()?;
        let named = part == 1 && files.season() == Some(season);
        if named || files.titles.iter().any(|(title, _)| title_key(title).marks(&self.own)) {
            return None;
        }
        let (first, last) = files.range();
        self.likeliest(files.season(), |before| {
            lowest > before
                && first > progress + 1
                && (first - before == 1 || first - before == progress + 1)
                && progress + before <= last
        })
    }
}

/// The entries before `media`, as its romaji and its English title name them.
fn earlier_entries(media: &Media, cache: &Cache) -> Vec<Earlier> {
    if media.episodes.is_none_or(|total| total <= 1) || !is_series(media) {
        return Vec::new();
    }
    fn title(m: &Media, english: bool) -> Option<&str> {
        if english { m.title_english.as_deref() } else { Some(&m.title_romaji) }
    }
    let by_title = |english| {
        let own_title = title(media, english)?;
        let own = title_key(own_title);
        if own.base.is_empty() || own.place()?.0 <= (1, 1) {
            return None;
        }
        // Working out a key costs far more than a look for the longest word of the name.
        let word = own
            .base
            .split_whitespace()
            .filter(|w| w.is_ascii() && contains_ignore_case(own_title, w))
            .max_by_key(|w| w.len());
        let earlier: Vec<(TitleKey, &Media)> = cache
            .list
            .iter()
            .filter_map(|e| cache.media.get(&e.media_id))
            .filter(|m| m.id != media.id && is_series(m))
            .filter_map(|m| Some((title(m, english)?, m.as_ref())))
            .filter(|(title, _)| word.is_none_or(|w| contains_ignore_case(title, w)))
            .map(|(title, m)| (title_key(title), m))
            .filter(|(key, _)| key.base == own.base)
            .collect();
        let lengths = lengths_before(&own, media, &earlier);
        (!lengths.is_empty()).then_some(Earlier { own, lengths })
    };
    [false, true].into_iter().filter_map(by_title).collect()
}

/// Whether an entry's episodes count towards a series' numbering (films and extras do not).
fn is_series(media: &Media) -> bool {
    matches!(media.format.as_deref(), Some("TV" | "TV_SHORT" | "ONA"))
}

/// How many episodes come before `own` counting from the entry right before it, from the two
/// before it, and so on: 13 and 39 for a third season after seasons of 26 and 13. Stops at the
/// first entry that is missing, of unknown length or named twice.
fn lengths_before(own: &TitleKey, media: &Media, earlier: &[(TitleKey, &Media)]) -> Vec<u32> {
    let mut sums = Vec::new();
    let mut before = 0u32;
    let Some((mut start, _)) = own.place() else { return sums };
    loop {
        let ends = |key: &TitleKey| {
            let (from, to) = key.place()?;
            let precedes = if start.1 > 1 { to == (start.0, start.1 - 1) } else { to.0 + 1 == start.0 };
            (precedes && from < start).then_some((to.1, from))
        };
        // The last part of the season before; of two with the same place, the one alike in year
        // and format ("Title (2024)" follows its own first season, not that of "Title").
        let ranked = earlier.iter().filter_map(|(key, m)| {
            let (part, from) = ends(key)?;
            Some(((part, key.year == own.year, m.format == media.format), from, m.episodes))
        });
        let Some(best) = ranked.clone().map(|r| r.0).max() else { return sums };
        let mut found = ranked.filter(|r| r.0 == best);
        let (Some((_, from, Some(episodes))), None) = (found.next(), found.next()) else { return sums };
        let Some(sum) = before.checked_add(episodes).filter(|_| episodes > 0) else { return sums };
        before = sum;
        sums.push(before);
        start = from;
    }
}

/// The entries a folder holds and the files of each: one for a plain folder, several when the link
/// says the numbers run on across entries (`FolderLink::also`).
fn parts_of<'a>(scan: &'a FolderScan, link: Option<&'a FolderLink>, cache: &'a Cache) -> Vec<(&'a Arc<Media>, Source<'a>)> {
    let plain = |media: &'a Arc<Media>| vec![(media, Source { scan, link, range: None, offset: None, first_part: true })];
    let Some(first) = link.and_then(|l| l.media_id).and_then(|id| cache.media.get(&id)) else { return Vec::new() };
    let Some(link) = link.filter(|l| !l.manual && l.offset.is_none() && !l.also.is_empty()) else {
        return plain(first);
    };
    let entries: Vec<&Arc<Media>> = link.media_ids().map_while(|id| cache.media.get(&id)).collect();
    let mut out = Vec::new();
    let mut before = 0u32;
    for (i, media) in entries.iter().enumerate() {
        let end = match (entries.get(i + 1), media.episodes) {
            (None, _) => u32::MAX,
            (Some(_), Some(n)) => before + n,
            // The length of an entry in the middle is unknown: the rest cannot be told apart.
            (Some(_), None) => return plain(first),
        };
        out.push((*media, Source { scan, link: Some(link), range: Some((before + 1, end)), offset: Some(-(before as i32)), first_part: i == 0 }));
        before = end;
    }
    if out.len() < 2 { plain(first) } else { out }
}

/// Joins the scan, the AniList cache and the user's data into the shelf.
///
/// One show per linked media (every folder linked to it merged, one part of a folder that holds
/// several entries), one per folder with no media, and one per Watching list entry with no folder
/// (greyed).
pub fn build_shelf(scans: &[FolderScan], cache: &Cache, user: &UserData, now: i64) -> Shelf {
    let entries: HashMap<i32, &ListEntry> = cache.list.iter().map(|e| (e.media_id, e)).collect();
    let lang = user.settings.title_language;

    let mut sorted: Vec<&FolderScan> = scans.iter().collect();
    sorted.sort_by(|a, b| a.path.cmp(&b.path));

    /// A show in the order its first folder comes: ready, or a group of folders still filling.
    enum Slot<'a> {
        Ready(Box<Show>),
        Group(&'a Arc<Media>, Vec<Source<'a>>),
    }
    let mut slots: Vec<Slot> = Vec::new();
    let mut place: HashMap<i32, usize> = HashMap::new();
    let mut unlinked_folders = Vec::new();
    let mut learned = Vec::new();
    let mut make_show = |key, media, sources: &[Source], entry| {
        make_show(key, media, sources, entry, (cache, user, lang), &mut learned)
    };

    for scan in sorted {
        let link = user.links.get(&link_key(&scan.path));
        let parts = parts_of(scan, link, cache);
        if parts.is_empty() {
            unlinked_folders.push(scan.path.clone());
            let own = Source { scan, link, range: None, offset: None, first_part: true };
            slots.push(Slot::Ready(Box::new(make_show(ShowKey::Folder(scan.path.clone()), None, &[own], None))));
            continue;
        }
        for (media, source) in parts {
            let at = *place.entry(media.id).or_insert_with(|| {
                slots.push(Slot::Group(media, Vec::new()));
                slots.len() - 1
            });
            if let Slot::Group(_, sources) = &mut slots[at] {
                sources.push(source);
            }
        }
    }
    let mut shows: Vec<Show> = slots
        .into_iter()
        .map(|slot| match slot {
            Slot::Ready(show) => *show,
            Slot::Group(media, sources) => {
                make_show(ShowKey::Media(media.id), Some(media), &sources, entries.get(&media.id).copied())
            }
        })
        .collect();

    for entry in &cache.list {
        if !entry.status.is_watching() || place.contains_key(&entry.media_id) {
            continue;
        }
        if let Some(media) = cache.media.get(&entry.media_id) {
            shows.push(make_show(ShowKey::Media(media.id), Some(media), &[], Some(entry)));
        }
    }

    Shelf { shows, unlinked_folders, missing_dirs: Vec::new(), built_at: now, learned, provisional: false }
}

fn make_show(
    key: ShowKey,
    media: Option<&Arc<Media>>,
    sources: &[Source],
    entry: Option<&ListEntry>,
    (cache, user, lang): (&Cache, &UserData, crate::model::TitleLanguage),
    learned: &mut Vec<Learned>,
) -> Show {
    let shared = media;
    let media = media.map(Arc::as_ref);
    let (progress, progress_source) = merge_progress(&key, entry, user);
    let known = known_progress(progress, progress_source);
    // Each folder has its own offsets: arcs of one series may count on from each other or restart.
    let earlier = OnceCell::new();
    let earlier = || earlier.get_or_init(|| media.map_or_else(Vec::new, |m| earlier_entries(m, cache))).as_slice();
    let numberings: Vec<Numbering> = sources
        .iter()
        .map(|source| {
            let (numbering, found) = number_folder(source, media, &earlier, known);
            learned.extend(found);
            numbering
        })
        .collect();
    let offset = numberings.first().map_or(0, Numbering::shown);
    let link = sources.first().and_then(|s| s.link);

    // A film, one-episode entry, or unmatched single-feature folder has its lone video file as
    // episode 1, unless that file is explicitly an OP/ED/PV/trailer/menu.
    let lone_feature = match sources {
        [only] => {
            let mut direct = only.files().filter(|v| !v.in_subfolder && !crate::parse::is_promo_or_menu(&v.file_name));
            match (direct.next(), direct.next()) {
                (Some(only), None) => Some(only),
                _ => None,
            }
        }
        _ => None,
    };
    let feature = lone_feature
        .filter(|only| {
            media.is_some_and(Media::is_single_feature)
                || (media.is_none()
                    && only.parsed.episode.is_none()
                    && only.parsed.range.is_none())
        })
        .map(|only| only.path.as_path());

    let mut by_number: BTreeMap<u32, Vec<Arc<VideoFile>>> = BTreeMap::new();
    let mut extras = Vec::new();
    for (source, numbering) in sources.iter().zip(&numberings) {
        for file in source.files() {
            let number = if feature == Some(file.path.as_path()) { Some(1) } else { numbering.number(file) };
            match number {
                Some(n) => by_number.entry(n).or_insert_with(|| Vec::with_capacity(1)).push(file.clone()),
                None => extras.push(file.clone()),
            }
        }
    }
    // Fill gaps in the same map before consuming it in episode order.
    if !sources.is_empty() {
        for number in 1..=media.and_then(Media::aired_episodes).unwrap_or(0) {
            by_number.entry(number).or_default();
        }
    }
    let episodes: Vec<Episode> = by_number
        .into_iter()
        .map(|(number, mut files)| {
            files.sort_by(|a, b| {
                b.parsed
                    .version
                    .cmp(&a.parsed.version)
                    .then(b.modified.cmp(&a.modified))
                    .then_with(|| a.file_name.cmp(&b.file_name))
            });
            Episode { number, files, aired: true }
        })
        .collect();

    let local = user.progress.get(&key.as_store_key()).copied();

    // The episode after the last one watched, or, when that one isn't on disk (a folder that
    // starts mid-season, or older episodes deleted), the first downloaded episode after it.
    let mut unwatched = episodes
        .iter()
        .filter(|e| e.number > progress && !e.files.is_empty())
        .map(|e| e.number);
    let next_episode = unwatched.next();
    let unwatched_downloaded = u32::from(next_episode.is_some()) + unwatched.count() as u32;

    let mut folders = sources.iter().map(Source::folder);
    let folder = folders.next();
    let more_folders: Vec<FolderScan> = folders.collect();

    let title = match (media, &folder) {
        (Some(m), _) => m.title(lang).to_string(),
        (None, Some(f)) => f.name.clone(),
        (None, None) => String::new(),
    };

    // AniList has no count while a show airs: use the last aired episode, then the highest on disk.
    let total_episodes = media.and_then(|m| m.episodes.or_else(|| m.aired_episodes())).or_else(|| {
        episodes.iter().rfind(|e| !e.files.is_empty()).map(|e| e.number)
    });

    Show {
        key,
        title,
        media: shared.cloned(),
        last_file_at: folder.iter().chain(&more_folders).map(|f| f.modified).max().unwrap_or(0),
        category: folder.as_ref().map(|f| f.category.clone()).unwrap_or_default(),
        folder,
        more_folders,
        shares_folder: sources.iter().any(|s| s.range.is_some()),
        list_status: entry.map(|e| e.status),
        episodes,
        extras,
        offset,
        offset_manual: link.is_some_and(|l| l.offset.is_some()),
        progress,
        progress_source,
        next_episode,
        unwatched_downloaded,
        total_episodes,
        last_watched_at: local.map_or(0, |l| l.at).max(entry.map_or(0, |e| e.updated_at)),
        poster: None,
        banner: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::parse_file_name;

    #[test]
    fn link_keys_ignore_case_and_slashes_on_windows_only() {
        assert_eq!(key_for("D:/Anime/Ao Ashi", true), key_for(r"d:\anime\AO ASHI", true));
        assert_ne!(key_for("/a/Show", false), key_for("/a/show", false));
    }

    fn media(id: i32, romaji: &str, english: Option<&str>) -> Media {
        Media {
            id,
            title_romaji: romaji.into(),
            title_english: english.map(Into::into),
            ..Default::default()
        }
    }

    fn file(name: &str, modified: i64) -> VideoFile {
        let parsed = parse_file_name(name);
        VideoFile {
            path: PathBuf::from("/lib").join(name),
            file_name: name.into(),
            // No two episodes are the same size.
            size: 1_000 + u64::from(parsed.episode.unwrap_or(0)),
            modified,
            parsed,
            in_subfolder: false,
        }
    }

    fn folder(name: &str, files: &[(&str, i64)]) -> FolderScan {
        let mut files: Vec<Arc<VideoFile>> = files.iter().map(|(n, m)| Arc::new(file(n, *m))).collect();
        files.sort_by_key(|f| (f.parsed.episode, f.parsed.version));
        FolderScan {
            path: PathBuf::from("/lib").join(name),
            name: name.into(),
            modified: files.iter().map(|f| f.modified).max().unwrap_or(0),
            files,
            category: String::new(),
        }
    }

    fn ao_ashi_files() -> Vec<(&'static str, i64)> {
        vec![
            ("[SubsPlease] Ao Ashi S2 - 01 (1080p) [6DCF3E95].mkv", 100),
            ("[SubsPlease] Ao Ashi S2 - 02 (1080p) [2D7BF5AF].mkv", 200),
        ]
    }

    fn entry(id: i32, status: ListStatus, progress: u32, updated_at: i64) -> ListEntry {
        ListEntry { media_id: id, status, progress, updated_at }
    }

    fn cache_with(media: Vec<Media>, list: Vec<ListEntry>) -> Cache {
        let mut cache = Cache::default();
        for m in media {
            cache.media.insert(m.id, m.into());
        }
        cache.list = list;
        cache
    }

    fn all_listed(media: Vec<Media>) -> Cache {
        let list = media.iter().map(|m| entry(m.id, ListStatus::Planning, 0, 0)).collect();
        cache_with(media, list)
    }

    fn linked(user: &UserData, f: &FolderScan) -> Option<i32> {
        user.links.get(&link_key(&f.path)).and_then(|l| l.media_id)
    }

    // ---- folders the list does not explain: cached searches ----

    /// The cache of a user whose list holds one show (id 1), plus what a search answered.
    fn searched(list: Vec<Media>, answers: &[(&str, Vec<Media>)]) -> (Cache, UserData) {
        let mut cache = all_listed(list);
        cache.list_user = "someone".into();
        for (query, found) in answers {
            cache.searches.insert((*query).into(), found.iter().map(|m| m.id).collect());
            for m in found {
                cache.media.insert(m.id, m.clone().into());
            }
        }
        let mut user = UserData::default();
        user.settings.anilist_user = "someone".into();
        (cache, user)
    }

    fn shimoneta_files() -> Vec<(&'static str, i64)> {
        vec![("[Group] Shimoneta - 01 (1080p).mkv", 1), ("[Group] Shimoneta - 02 (1080p).mkv", 2)]
    }

    #[test]
    fn a_confident_search_result_links_a_folder_off_the_list() {
        let f = folder("Shimoneta", &shimoneta_files());
        let found = Media { episodes: Some(12), ..media(10, "Shimoneta to Iu Gainen ga Sonzai Shinai Taikutsu na Sekai", Some("Shimoneta")) };
        let (cache, mut user) = searched(vec![media(1, "Other Show", None)], &[("shimoneta", vec![found])]);
        assert_eq!(searches_wanted(&[f.clone()], &cache, &user), Vec::<String>::new(), "cached: nothing to ask");
        match_locally(&[f.clone()], &cache, &mut user);
        match_by_search(&[f.clone()], &cache, &mut user);
        assert_eq!(linked(&user, &f), Some(10));
        let link = &user.links[&link_key(&f.path)];
        assert!(link.found && !link.manual);
        // Stable: matching again changes nothing.
        let before = user.links.clone();
        match_locally(&[f.clone()], &cache, &mut user);
        match_by_search(&[f.clone()], &cache, &mut user);
        assert_eq!(user.links, before);
        let shelf = build_shelf(&[f.clone()], &cache, &user, 0);
        assert!(shelf.shows[0].media.as_ref().is_some_and(|m| m.id == 10) && shelf.shows[0].list_status.is_none());
    }

    #[test]
    fn an_unwanted_search_is_asked_once_and_only_with_a_complete_list() {
        let f = folder("Shimoneta", &shimoneta_files());
        let (mut cache, user) = searched(vec![media(1, "Other Show", None)], &[]);
        assert_eq!(searches_wanted(&[f.clone()], &cache, &user), ["shimoneta"]);
        cache.searches.insert("shimoneta".into(), Vec::new());
        assert!(searches_wanted(&[f.clone()], &cache, &user).is_empty(), "an empty answer is cached too");
        let (mut cache, mut user) = searched(vec![media(1, "Other Show", None)], &[]);
        user.settings.anilist_user = String::new();
        assert!(searches_wanted(&[f.clone()], &cache, &user).is_empty(), "no username, no search");
        user.settings.anilist_user = "someone".into();
        cache.list.clear();
        assert!(searches_wanted(&[f], &cache, &user).is_empty(), "no list yet");
    }

    #[test]
    fn a_low_score_or_a_non_anime_result_is_not_linked() {
        let f = folder("The Lord of the Rings The Fellowship of the Ring (2001)", &[("The.Lord.of.the.Rings.The.Fellowship.of.the.Ring.2001.mkv", 1)]);
        let wrong = Media { format: Some("MOVIE".into()), episodes: Some(1), ..media(20, "The Lord of the Rings: The War of the Rohirrim", None) };
        let vague = media(21, "Ring ni Kakero", None);
        let (cache, mut user) = searched(vec![media(1, "Other Show", None)], &[("the lord of the rings the fellowship of the ring", vec![wrong, vague])]);
        match_locally(&[f.clone()], &cache, &mut user);
        match_by_search(&[f.clone()], &cache, &mut user);
        assert_eq!(linked(&user, &f), None);
    }

    #[test]
    fn a_season_the_search_lacks_is_not_taken_for_another() {
        let f = folder("Shimoneta S2", &[("[Group] Shimoneta S2 - 01.mkv", 1)]);
        let (cache, mut user) = searched(vec![media(1, "Other Show", None)], &[("shimoneta", vec![media(10, "Shimoneta", None)])]);
        match_by_search(&[f.clone()], &cache, &mut user);
        assert_eq!(linked(&user, &f), None);
    }

    #[test]
    fn the_list_and_manual_links_win_over_a_search() {
        // The list matches the folder: no search link.
        let f = folder("Shimoneta", &shimoneta_files());
        let list_show = media(5, "Shimoneta", None);
        let found = media(10, "Shimoneta", None);
        let (cache, mut user) = searched(vec![list_show], &[("shimoneta", vec![found.clone()])]);
        match_locally(&[f.clone()], &cache, &mut user);
        match_by_search(&[f.clone()], &cache, &mut user);
        assert_eq!(linked(&user, &f), Some(5));
        assert!(!user.links[&link_key(&f.path)].found);
        // A manual link (even an unlink) is never replaced.
        let (cache, mut user) = searched(vec![media(1, "Other Show", None)], &[("shimoneta", vec![found.clone()])]);
        user.links.insert(link_key(&f.path), FolderLink { media_id: Some(99), manual: true, ..Default::default() });
        match_by_search(&[f.clone()], &cache, &mut user);
        assert_eq!(linked(&user, &f), Some(99));
        user.links.insert(link_key(&f.path), FolderLink { media_id: None, manual: true, ..Default::default() });
        match_by_search(&[f.clone()], &cache, &mut user);
        assert_eq!(linked(&user, &f), None);
        // A media the list holds is never a search result for a folder the list rejected.
        let (cache, mut user) = searched(vec![media(10, "Shimoneta", None)], &[("shimoneta", vec![found])]);
        match_by_search(&[f.clone()], &cache, &mut user);
        assert_eq!(linked(&user, &f), None);
    }

    #[test]
    fn a_show_added_to_the_list_later_is_taken_over_by_the_list() {
        let f = folder("Shimoneta", &shimoneta_files());
        let found = media(10, "Shimoneta", None);
        let (mut cache, mut user) = searched(vec![media(1, "Other Show", None)], &[("shimoneta", vec![found.clone()])]);
        match_locally(&[f.clone()], &cache, &mut user);
        match_by_search(&[f.clone()], &cache, &mut user);
        assert!(user.links[&link_key(&f.path)].found);
        cache.list.push(entry(10, ListStatus::Current, 1, 5));
        match_locally(&[f.clone()], &cache, &mut user);
        match_by_search(&[f.clone()], &cache, &mut user);
        assert_eq!(linked(&user, &f), Some(10));
        assert!(!user.links[&link_key(&f.path)].found, "now a list link");
    }

    #[test]
    fn two_folders_never_share_a_search_result() {
        let a = folder("Shimoneta", &shimoneta_files());
        let b = folder("Shimoneta (BD)", &[("Shimoneta - 01.mkv", 1)]);
        let found = media(10, "Shimoneta", None);
        let (cache, mut user) = searched(
            vec![media(1, "Other Show", None)],
            &[("shimoneta", vec![found])],
        );
        match_by_search(&[a.clone(), b.clone()], &cache, &mut user);
        let linked_count = [&a, &b].iter().filter(|f| linked(&user, f) == Some(10)).count();
        assert_eq!(linked_count, 1);
    }

    #[test]
    fn a_music_video_never_ties_with_the_film() {
        let f = folder("[Trix] Paprika (BD 1080p AV1)", &[("[Trix] Paprika (BD 1080p AV1).mkv", 1)]);
        let film = Media { format: Some("MOVIE".into()), episodes: Some(1), ..media(1943, "Paprika", None) };
        let clip = Media { format: Some("MUSIC".into()), episodes: Some(1), ..media(111362, "Paprika", None) };
        let (cache, mut user) = searched(vec![media(1, "Other Show", None)], &[("paprika", vec![film, clip])]);
        match_by_search(&[f.clone()], &cache, &mut user);
        assert_eq!(linked(&user, &f), Some(1943));
    }

    #[test]
    fn a_folder_named_by_the_start_of_a_long_title_is_found() {
        let f = folder("[YURI] Shimoneta (Dual Audio) [BD 1080p]", &[("[YURI] SHIMONETA S01E01 [BD 1080p].mkv", 1), ("[YURI] SHIMONETA S01E02 [BD 1080p].mkv", 2)]);
        let long = Media { episodes: Some(12), ..media(20910, "Shimoneta to Iu Gainen ga Sonzai Shinai Taikutsu na Sekai", None) };
        let (cache, mut user) = searched(vec![media(1, "Other Show", None)], &[("shimoneta", vec![long])]);
        match_by_search(&[f.clone()], &cache, &mut user);
        assert_eq!(linked(&user, &f), Some(20910));
    }

    #[test]
    fn a_second_query_is_asked_only_when_the_first_found_nothing() {
        let f = folder(
            "[Judas] Jigokuraku (Hell's Paradise) (Season 02) [1080p]",
            &[("[Judas] Jigokuraku - S02E01v2.mkv", 1), ("[Judas] Jigokuraku - S02E02v2.mkv", 2)],
        );
        let queries = search_queries(&f);
        assert_eq!(queries[..2], ["jigokuraku hells paradise", "jigokuraku"]);
        let season_two = Media { episodes: Some(12), ..media(30, "Jigokuraku 2nd Season", None) };
        let (mut cache, mut user) = searched(vec![media(1, "Jigokuraku", None)], &[("jigokuraku hells paradise", vec![])]);
        assert_eq!(searches_wanted(&[f.clone()], &cache, &user), ["jigokuraku"]);
        cache.searches.insert("jigokuraku".into(), vec![1, 30]);
        cache.media.insert(30, season_two.into());
        assert!(searches_wanted(&[f.clone()], &cache, &user).is_empty(), "settled: no third query");
        match_locally(&[f.clone()], &cache, &mut user);
        match_by_search(&[f.clone()], &cache, &mut user);
        assert_eq!(linked(&user, &f), Some(30), "season 2 is not the listed season 1");
    }

    #[test]
    fn a_group_after_the_audio_tag_is_not_part_of_the_title() {
        let k = title_key("Nausicaa.of.the.Valley.of.the.Wind.1984.BluRay.1080p.AV1.Opus-nAV1gator");
        assert_eq!(k.base, "nausicaa of the valley of the wind");
    }

    // ---- matching ----

    #[test]
    fn aoashi_season_2_matches_season_2_not_season_1() {
        let f = folder("Aoashi Season 2", &ao_ashi_files());
        let cache = all_listed(vec![
            media(1, "Ao Ashi", Some("Aoashi")),
            media(2, "Ao Ashi Season 2", Some("Aoashi Season 2")),
        ]);
        let mut user = UserData::default();
        match_locally(&[f.clone()], &cache, &mut user);
        assert_eq!(linked(&user, &f), Some(2));
    }

    #[test]
    fn season_2_folder_does_not_match_a_season_1_entry() {
        let f = folder("Aoashi Season 2", &ao_ashi_files());
        let cache = all_listed(vec![media(1, "Ao Ashi", Some("Aoashi"))]);
        let mut user = UserData::default();
        match_locally(&[f.clone()], &cache, &mut user);
        assert_eq!(linked(&user, &f), None);
    }

    #[test]
    fn folder_season_applies_to_file_titles_without_one() {
        // The files carry no season, so on their own they fit season 1 exactly.
        let f = folder(
            "Frieren Season 2",
            &[("[SubsPlease] Sousou no Frieren - 01 (1080p) [ABCDEF12].mkv", 1)],
        );
        let cache = all_listed(vec![
            media(1, "Sousou no Frieren", Some("Frieren: Beyond Journey's End")),
            media(2, "Sousou no Frieren 2nd Season", Some("Frieren: Beyond Journey's End Season 2")),
        ]);
        let mut user = UserData::default();
        match_locally(&[f.clone()], &cache, &mut user);
        assert_eq!(linked(&user, &f), Some(2));
    }

    #[test]
    fn blue_box_season_2_matches_by_english_title() {
        let f = folder(
            "Blue Box Season 2",
            &[("Blue.Box.S02E05.Its.Back.1080p.NF.WEB-DL.DUAL.DDP5.1.H.264-VARYG.mkv", 1)],
        );
        let cache = all_listed(vec![
            media(10, "Ao no Hako", Some("Blue Box")),
            media(11, "Ao no Hako 2nd Season", Some("Blue Box Season 2")),
        ]);
        let mut user = UserData::default();
        match_locally(&[f.clone()], &cache, &mut user);
        assert_eq!(linked(&user, &f), Some(11));
    }

    #[test]
    fn blue_box_season_2_matches_by_synonym() {
        let f = folder("Blue Box Season 2", &[]);
        let mut m = media(11, "Ao no Hako 2nd Season", None);
        m.synonyms = vec!["Blue Box 2nd Season".into()];
        let cache = all_listed(vec![media(10, "Ao no Hako", Some("Blue Box")), m]);
        let mut user = UserData::default();
        match_locally(&[f.clone()], &cache, &mut user);
        assert_eq!(linked(&user, &f), Some(11));
    }

    #[test]
    fn ranma_season_3_with_year() {
        let f = folder(
            "Ranma1-2 (2024) Season 3",
            &[("Ranma.1-2.2024.S03E01.Training.Meals.1080p.NF.WEB-DL.DUAL.AAC2.0.H.264-VARYG.mkv", 1)],
        );
        let mut s3 = media(30, "Ranma 1/2 (2024) 3rd Season", Some("Ranma1/2 (2024) Season 3"));
        s3.season_year = Some(2025);
        let mut s1 = media(28, "Ranma 1/2 (2024)", Some("Ranma1/2 (2024)"));
        s1.season_year = Some(2024);
        let old = media(5, "Ranma 1/2", Some("Ranma 1/2"));
        let cache = all_listed(vec![s1, s3, old]);
        let mut user = UserData::default();
        match_locally(&[f.clone()], &cache, &mut user);
        assert_eq!(linked(&user, &f), Some(30));
    }

    #[test]
    fn manual_links_are_never_touched_and_block_auto_links() {
        let a = folder("Aoashi Season 2", &ao_ashi_files());
        let b = folder("Elsewhere", &[]);
        let cache = all_listed(vec![media(2, "Ao Ashi Season 2", Some("Aoashi Season 2"))]);
        let mut user = UserData::default();
        user.links.insert(
            link_key(&b.path),
            FolderLink { media_id: Some(2), manual: true, offset: Some(3), ..Default::default() },
        );
        match_locally(&[a.clone(), b.clone()], &cache, &mut user);
        // The manual link keeps the media, so the better-named folder does not get it.
        assert_eq!(linked(&user, &b), Some(2));
        assert_eq!(linked(&user, &a), None);
        assert_eq!(user.links[&link_key(&b.path)].offset, Some(3));
    }

    #[test]
    fn two_folders_do_not_share_a_media() {
        let a = folder("Aoashi Season 2", &ao_ashi_files());
        let b = folder("Aoashi Season 2 (1)", &[]);
        let cache = all_listed(vec![media(2, "Ao Ashi Season 2", Some("Aoashi Season 2"))]);
        let mut user = UserData::default();
        match_locally(&[a.clone(), b.clone()], &cache, &mut user);
        assert_eq!(linked(&user, &a), Some(2));
        assert_eq!(linked(&user, &b), None);
        // Stable on a second run.
        match_locally(&[a.clone(), b.clone()], &cache, &mut user);
        assert_eq!(linked(&user, &a), Some(2));
        assert_eq!(linked(&user, &b), None);
    }

    #[test]
    fn existing_links_keep_offset_and_search_link_stays() {
        let f = folder("Some Folder", &[]);
        let cache = all_listed(vec![media(1, "Something Else", None)]);
        let mut user = UserData::default();
        user.links.insert(
            link_key(&f.path),
            FolderLink { media_id: Some(99), manual: false, offset: Some(-24), ..Default::default() },
        );
        match_locally(&[f.clone()], &cache, &mut user);
        let link = &user.links[&link_key(&f.path)];
        assert_eq!((link.media_id, link.offset), (Some(99), Some(-24)));
    }

    #[test]
    fn list_match_replaces_a_link_and_keeps_the_offset() {
        let f = folder("Aoashi Season 2", &ao_ashi_files());
        let cache = all_listed(vec![media(2, "Ao Ashi Season 2", Some("Aoashi Season 2"))]);
        let mut user = UserData::default();
        user.links.insert(
            link_key(&f.path),
            FolderLink { media_id: Some(77), manual: false, offset: Some(5), ..Default::default() },
        );
        match_locally(&[f.clone()], &cache, &mut user);
        let link = &user.links[&link_key(&f.path)];
        assert_eq!((link.media_id, link.offset), (Some(2), Some(5)));
    }

    #[test]
    fn default_search_roots_never_cover_a_drive_or_what_a_library_already_holds() {
        let mut settings = Settings::default();
        let drive = if cfg!(windows) { "D:\\" } else { "/" };
        settings.library_dirs = vec![PathBuf::from(drive).join("Torrents")];
        assert_eq!(effective_search_roots(&settings), Vec::<PathBuf>::new());
        settings.library_dirs = vec![PathBuf::from(drive)];
        assert_eq!(effective_search_roots(&settings), Vec::<PathBuf>::new());
        settings.library_dirs = vec![PathBuf::from("lib")];
        assert_eq!(effective_search_roots(&settings), Vec::<PathBuf>::new());
        // The parent of a library folder nested in another one is already scanned.
        let torrents = PathBuf::from(drive).join("Media").join("Torrents");
        settings.library_dirs = vec![torrents.clone(), torrents.join("Series").join("Old")];
        assert_eq!(effective_search_roots(&settings), vec![PathBuf::from(drive).join("Media")]);
        // A root the user chose is theirs, drive or not.
        settings.search_roots = vec![PathBuf::from(drive)];
        assert_eq!(effective_search_roots(&settings), vec![PathBuf::from(drive)]);
    }

    #[test]
    fn name_keys_include_file_titles_without_duplicates() {
        let f = folder("Aoashi Season 2", &ao_ashi_files());
        let keys = folder_name_keys(&f);
        // Folder "aoashi" and the files' "ao ashi", both season 2; the two files agree.
        assert_eq!(keys.len(), 2, "{keys:?}");
        let f = folder("Blue Box Season 2", &[("Blue.Box.S02E05.Its.Back.1080p.mkv", 1)]);
        let keys = folder_name_keys(&f);
        assert!(keys.iter().any(|k| k.base == "blue box"));
    }

    #[test]
    fn a_split_cour_folder_is_not_its_plain_season() {
        // The file names only the season ("Mushoku Tensei S2"); the folder's "Part 2" rides along.
        let files = [("[SubsPlease] Mushoku Tensei S2 - 01 (1080p) [AAAAAAAA].mkv", 1)];
        let part2 = folder("Mushoku Tensei: Jobless Reincarnation Season 2 Part 2", &files);
        let keys = folder_name_keys(&part2);
        assert!(keys.iter().all(|k| (k.season, k.part) == (Some(2), Some(2))), "{keys:?}");

        let plain = folder("Mushoku Tensei: Jobless Reincarnation Season 2", &files);
        let list = vec![
            media(1, "Mushoku Tensei II: Isekai Ittara Honki Dasu", Some("Mushoku Tensei: Jobless Reincarnation Season 2")),
            media(
                2,
                "Mushoku Tensei II: Isekai Ittara Honki Dasu Part 2",
                Some("Mushoku Tensei: Jobless Reincarnation Season 2 Part 2"),
            ),
        ];
        let cache = list_cache(list, "me");
        let mut user = user_with_list("me");
        match_locally(&[plain.clone(), part2.clone()], &cache, &mut user);
        assert_eq!(linked(&user, &plain), Some(1));
        assert_eq!(linked(&user, &part2), Some(2));
    }

    // ---- offset ----

    #[test]
    fn offset_is_detected_when_numbers_run_on_from_an_earlier_season() {
        let names: Vec<(String, i64)> = (49..=51)
            .map(|n| (format!("[SubsPlease] Kusuriya no Hitorigoto - {n} (1080p) [AAAAAAAA].mkv"), n as i64))
            .collect();
        let refs: Vec<(&str, i64)> = names.iter().map(|(n, m)| (n.as_str(), *m)).collect();
        let f = folder("The Apothecary Diaries Season 3", &refs);
        let mut m = media(3, "Kusuriya no Hitorigoto 3", Some("The Apothecary Diaries Season 3"));
        m.episodes = Some(24);
        let cache = all_listed(vec![m]);
        let mut user = UserData::default();
        user.links.insert(link_key(&f.path), FolderLink { media_id: Some(3), ..Default::default() });
        let shelf = build_shelf(&[f.clone()], &cache, &user, 0);
        let show = &shelf.shows[0];
        assert_eq!(show.offset, -48);
        assert_eq!(show.episodes.iter().map(|e| e.number).collect::<Vec<_>>(), [1, 2, 3]);

        // A manual offset wins.
        user.links.get_mut(&link_key(&f.path)).unwrap().offset = Some(-47);
        let shelf = build_shelf(&[f], &cache, &user, 0);
        assert_eq!(shelf.shows[0].episodes[0].number, 2);
    }

    #[test]
    fn no_offset_when_numbers_fit_or_length_is_unknown() {
        let f = folder("Aoashi Season 2", &ao_ashi_files());
        let mut m = media(2, "Ao Ashi Season 2", None);
        let mut user = UserData::default();
        user.links.insert(link_key(&f.path), FolderLink { media_id: Some(2), ..Default::default() });
        let cache = all_listed(vec![m.clone()]);
        assert_eq!(build_shelf(&[f.clone()], &cache, &user, 0).shows[0].offset, 0);
        m.episodes = Some(12);
        let cache = all_listed(vec![m]);
        assert_eq!(build_shelf(&[f], &cache, &user, 0).shows[0].offset, 0);
    }

    #[test]
    fn a_partial_season_keeps_its_own_numbers() {
        let shelf_of = |numbers: std::ops::RangeInclusive<u32>, total: u32| {
            let names: Vec<(String, i64)> = numbers
                .map(|n| (format!("[Group] Show - {n:02} [1080p].mkv"), n as i64))
                .collect();
            let refs: Vec<(&str, i64)> = names.iter().map(|(n, at)| (n.as_str(), *at)).collect();
            let f = folder("Show", &refs);
            let mut m = media(7, "Show", None);
            m.episodes = Some(total);
            let cache = all_listed(vec![m]);
            let mut user = UserData::default();
            user.links.insert(link_key(&f.path), FolderLink { media_id: Some(7), ..Default::default() });
            build_shelf(&[f], &cache, &user, 0).shows.remove(0)
        };
        let numbers = |show: &Show| -> Vec<u32> {
            show.episodes.iter().filter(|e| !e.files.is_empty()).map(|e| e.number).collect()
        };

        // 15..24 count on from earlier seasons of 12: they are this season's 3..12, not 1..10.
        let show = shelf_of(15..=24, 12);
        assert_eq!(show.offset, -12);
        assert_eq!(numbers(&show), (3..=12).collect::<Vec<_>>());

        // A whole season's worth of numbers is that season, whatever its length.
        let show = shelf_of(15..=26, 12);
        assert_eq!(show.offset, -14);
        assert_eq!(numbers(&show), (1..=12).collect::<Vec<_>>());

        // 10..13 of a 12 episode show: only 13 is past the end (an OVA), so nothing is renumbered.
        let show = shelf_of(10..=13, 12);
        assert_eq!(show.offset, 0);
        assert_eq!(numbers(&show), vec![10, 11, 12, 13]);
    }

    // ---- shelf and progress ----

    fn simple_show_setup() -> (FolderScan, Cache, UserData) {
        let f = folder(
            "Aoashi Season 2",
            &[
                ("[SubsPlease] Ao Ashi S2 - 01 (1080p) [6DCF3E95].mkv", 100),
                ("[SubsPlease] Ao Ashi S2 - 02 (1080p) [2D7BF5AF].mkv", 200),
                ("[SubsPlease] Ao Ashi S2 - 03 (1080p) [81A40CFE].mkv", 300),
                ("[SubsPlease] Ao Ashi S2 - 03v2 (1080p) [81A40CFF].mkv", 250),
                ("[SubsPlease] Ao Ashi S2 - NCOP1 (1080p) [81A40CFE].mkv", 50),
            ],
        );
        let mut m = media(2, "Ao Ashi Season 2", Some("Aoashi Season 2"));
        m.episodes = Some(24);
        m.status = Some("RELEASING".into());
        m.next_airing = Some((5, 1_000_000));
        let cache = cache_with(vec![m], vec![entry(2, ListStatus::Current, 1, 1000)]);
        let mut user = UserData::default();
        user.links.insert(link_key(&f.path), FolderLink { media_id: Some(2), ..Default::default() });
        (f, cache, user)
    }

    #[test]
    fn show_has_numbered_episodes_extras_and_missing_aired_ones() {
        let (f, cache, user) = simple_show_setup();
        let shelf = build_shelf(&[f], &cache, &user, 42);
        assert_eq!(shelf.built_at, 42);
        assert_eq!(shelf.shows.len(), 1);
        let show = &shelf.shows[0];
        assert_eq!(show.key, ShowKey::Media(2));
        assert_eq!(show.title, "Aoashi Season 2");
        assert_eq!(show.extras.len(), 1);
        // Episodes 1-4 aired (next is 5): 4 has no file.
        let numbers: Vec<_> = show.episodes.iter().map(|e| (e.number, e.files.len())).collect();
        assert_eq!(numbers, [(1, 1), (2, 1), (3, 2), (4, 0)]);
        // Highest version first.
        assert_eq!(show.best_file(3).unwrap().parsed.version, 2);
        assert!(show.best_file(4).is_none());
        assert_eq!(show.total_episodes, Some(24));
        assert_eq!(show.last_file_at, 300);
        assert!(!show.is_greyed());
    }

    fn heron_setup(format: &str) -> (FolderScan, Cache, UserData) {
        let name = "[Okay-Subs] The Boy and the Heron (2023) (UHD BD 1108p) [CC33DF8A]";
        let f = folder(name, &[("[Okay-Subs] The Boy and the Heron (2023) (UHD BD 1108p) [CC33DF8A].mkv", 100)]);
        let mut m = media(9, "Kimitachi wa Dou Ikiru ka", Some("The Boy and the Heron"));
        m.format = Some(format.into());
        m.episodes = Some(1);
        m.status = Some("FINISHED".into());
        let cache = cache_with(vec![m], vec![entry(9, ListStatus::Planning, 0, 10)]);
        let mut user = UserData::default();
        user.links.insert(link_key(&f.path), FolderLink { media_id: Some(9), ..Default::default() });
        (f, cache, user)
    }

    #[test]
    fn a_film_file_with_no_number_is_its_episode_one() {
        let (f, cache, user) = heron_setup("MOVIE");
        let shelf = build_shelf(&[f], &cache, &user, 1);
        let show = &shelf.shows[0];
        assert_eq!(show.episodes.len(), 1);
        assert_eq!(show.next_episode, Some(1));
        assert!(show.best_file(1).is_some());
        assert!(show.extras.is_empty());
        assert_eq!(show.total_episodes, Some(1));
    }

    #[test]
    fn a_film_file_that_parses_a_stray_number_is_still_episode_one() {
        let name = "Sing.a.Bit.of.Harmony.Movie.1080p.Dual.Audio.BDRip.10.bits.DD.x265-EMBER";
        let f = folder(name, &[("Sing.a.Bit.of.Harmony.Movie.1080p.Dual.Audio.BDRip.10.bits.DD.x265-EMBER.mkv", 1)]);
        let mut m = media(11, "Sing a Bit of Harmony", None);
        m.format = Some("MOVIE".into());
        let cache = cache_with(vec![m], vec![entry(11, ListStatus::Current, 0, 10)]);
        let mut user = UserData::default();
        user.links.insert(link_key(&f.path), FolderLink { media_id: Some(11), ..Default::default() });
        let show = &build_shelf(&[f], &cache, &user, 1).shows[0];
        assert_eq!(show.next_episode, Some(1));
    }

    #[test]
    fn an_unnumbered_file_of_a_series_stays_an_extra() {
        let (f, mut cache, user) = heron_setup("TV");
        Arc::make_mut(cache.media.get_mut(&9).unwrap()).episodes = Some(12);
        let show = &build_shelf(&[f], &cache, &user, 1).shows[0];
        assert!(show.episodes.iter().all(|e| e.files.is_empty()));
        assert_eq!(show.extras.len(), 1);
        assert_eq!(show.next_episode, None);
    }

    #[test]
    fn a_film_folder_with_extras_plays_the_feature() {
        let (mut f, cache, user) = heron_setup("MOVIE");
        let mut nced = file("Heron NCED.mkv", 5);
        nced.in_subfolder = true;
        f.files.push(nced.into());
        let show = &build_shelf(&[f], &cache, &user, 1).shows[0];
        assert_eq!(show.next_episode, Some(1));
        assert_eq!(show.extras.len(), 1);
    }

    #[test]
    fn ova_series_and_single_ova_or_unmatched_film_play() {
        // 1. OVA series episodes ("Slime OVA - 01") are episodes, not extras.
        let ova_series = folder(
            "Slime OVA",
            &[("[Group] Slime OVA - 01 [1080p].mkv", 1), ("[Group] Slime OVA - 02 [1080p].mkv", 2)],
        );
        let mut m_ova = media(100, "Tensei shitara Slime Datta Ken OVA", None);
        m_ova.format = Some("OVA".into());
        m_ova.episodes = Some(5);
        let cache = cache_with(vec![m_ova], vec![]);
        let mut user = UserData::default();
        user.links.insert(link_key(&ova_series.path), FolderLink { media_id: Some(100), ..Default::default() });
        let show = &build_shelf(&[ova_series], &cache, &user, 1).shows[0];
        assert_eq!(show.episodes.len(), 2);
        assert_eq!(show.next_episode, Some(1));
        assert!(show.extras.is_empty());

        // 2. Single-episode OVA ("Re:Zero - Memory Snow OVA.mkv") and film ("Happy Ending.mkv")
        //    play as episode 1 even alongside promo/menu files.
        let memory_snow = folder(
            "ReZero Memory Snow",
            &[("Re:Zero - Memory Snow OVA.mkv", 1), ("Re:Zero - Memory Snow PV.mkv", 2)],
        );
        let mut m_snow = media(101, "Re:Zero: Memory Snow", None);
        m_snow.format = Some("OVA".into());
        m_snow.episodes = Some(1);
        let happy = folder("Happy Ending", &[("Happy Ending.mkv", 1), ("Happy Ending - Menu.mkv", 2)]);
        let mut m_happy = media(102, "Happy Ending", None);
        m_happy.format = Some("MOVIE".into());
        let cache2 = cache_with(vec![m_snow, m_happy], vec![]);
        let mut user2 = UserData::default();
        user2.links.insert(link_key(&memory_snow.path), FolderLink { media_id: Some(101), ..Default::default() });
        user2.links.insert(link_key(&happy.path), FolderLink { media_id: Some(102), ..Default::default() });
        let shelf2 = build_shelf(&[memory_snow, happy], &cache2, &user2, 1);
        for show in &shelf2.shows {
            assert_eq!(show.next_episode, Some(1), "{}", show.title);
            assert_eq!(show.extras.len(), 1, "{}", show.title);
        }

        // 3. Unmatched movie folder with no list entry and no episode number plays its feature.
        let unmatched_movie = folder("Your Name (2016)", &[("Your Name (2016).mkv", 1)]);
        let unmatched_promo_only = folder("Trailer Only", &[("Trailer Only - NCOP1.mkv", 1)]);
        let shelf3 = build_shelf(&[unmatched_movie, unmatched_promo_only], &Cache::default(), &UserData::default(), 1);
        let movie_show = shelf3.shows.iter().find(|s| s.title == "Your Name (2016)").unwrap();
        assert_eq!(movie_show.next_episode, Some(1));
        assert!(movie_show.extras.is_empty());
        let promo_show = shelf3.shows.iter().find(|s| s.title == "Trailer Only").unwrap();
        assert_eq!(promo_show.next_episode, None);
        assert_eq!(promo_show.extras.len(), 1);
    }

    #[test]
    fn a_pack_folder_is_matched_by_its_own_name_not_its_parents() {
        let f = folder(
            "Series / [Judas] Mob Psycho 100 (Season 3)",
            &[("[Judas] Mob Psycho 100 - S03E01.mkv", 1), ("[Judas] Mob Psycho 100 - S03E02.mkv", 1)],
        );
        let mob3 = media(30, "Mob Psycho 100 III", Some("Mob Psycho 100 Season 3"));
        let mob1 = media(31, "Mob Psycho 100", None);
        let cache = all_listed(vec![mob3, mob1]);
        let mut user = UserData::default();
        match_locally(&[f.clone()], &cache, &mut user);
        assert_eq!(linked(&user, &f), Some(30));
    }

    fn ranma_total(next_airing: Option<(u32, i64)>, files: &[(&str, i64)]) -> Option<u32> {
        let f = folder("Ranma 1-2 (2024) 2nd Season", files);
        let mut m = media(9, "Ranma 1/2 (2024) 2nd Season", None);
        m.status = Some("RELEASING".into());
        m.next_airing = next_airing;
        let cache = cache_with(vec![m], vec![]);
        let mut user = UserData::default();
        user.links.insert(link_key(&f.path), FolderLink { media_id: Some(9), ..Default::default() });
        build_shelf(&[f], &cache, &user, 0).shows[0].total_episodes
    }

    const RANMA: [(&str, i64); 2] = [
        ("[Erai-raws] Ranma 1-2 (2024) 2nd Season 03 [1080p].mkv", 1),
        ("[Erai-raws] Ranma 1-2 (2024) 2nd Season 04 [1080p].mkv", 2),
    ];

    #[test]
    fn unknown_episode_count_falls_back_to_the_last_aired_episode() {
        assert_eq!(ranma_total(Some((6, 1_000_000)), &RANMA), Some(5));
    }

    #[test]
    fn unknown_episode_count_without_schedule_falls_back_to_the_highest_file() {
        assert_eq!(ranma_total(None, &RANMA), Some(4));
    }

    #[test]
    fn unknown_episode_count_with_nothing_to_go_on_stays_none() {
        assert_eq!(ranma_total(None, &[]), None);
    }

    #[test]
    fn title_language_is_respected() {
        let (f, cache, mut user) = simple_show_setup();
        user.settings.title_language = crate::model::TitleLanguage::Romaji;
        let shelf = build_shelf(&[f], &cache, &user, 0);
        assert_eq!(shelf.shows[0].title, "Ao Ashi Season 2");
    }

    #[test]
    fn anilist_progress_wins_when_newer_and_local_when_newer() {
        let (f, cache, mut user) = simple_show_setup();
        // AniList: progress 1 at t=1000. No local progress yet.
        let show = build_shelf(&[f.clone()], &cache, &user, 0).shows.remove(0);
        assert_eq!((show.progress, show.progress_source), (1, ProgressSource::AniList));
        assert_eq!(show.next_episode, Some(2));
        assert_eq!(show.unwatched_downloaded, 2);

        assert_eq!(show.last_watched_at, 1000);

        // Local progress older than AniList's loses.
        set_progress(&mut user, &ShowKey::Media(2), 3, 500);
        let show = build_shelf(&[f.clone()], &cache, &user, 0).shows.remove(0);
        assert_eq!((show.progress, show.progress_source), (1, ProgressSource::AniList));
        assert_eq!(show.last_watched_at, 1000);

        // Newer local wins, even when lower (a reset in tana).
        set_progress(&mut user, &ShowKey::Media(2), 0, 2000);
        let show = build_shelf(&[f.clone()], &cache, &user, 0).shows.remove(0);
        assert_eq!((show.progress, show.progress_source), (0, ProgressSource::Local));
        assert_eq!(show.last_watched_at, 2000);
        assert_eq!(show.next_episode, Some(1));

        // Watched everything downloaded; episode 4 is missing: nothing to play next.
        set_progress(&mut user, &ShowKey::Media(2), 3, 3000);
        let show = build_shelf(&[f], &cache, &user, 0).shows.remove(0);
        assert_eq!((show.next_episode, show.unwatched_downloaded), (None, 0));
    }

    #[test]
    fn next_episode_skips_to_the_first_downloaded_one() {
        // A folder that starts mid-season (episode 1 not on disk), nothing watched yet.
        let (mut f, cache, mut user) = simple_show_setup();
        f.files.retain(|v| v.parsed.episode != Some(1));
        set_progress(&mut user, &ShowKey::Media(2), 0, 2000);
        let show = build_shelf(&[f], &cache, &user, 0).shows.remove(0);
        assert_eq!(show.next_episode, Some(2));
    }

    #[test]
    fn store_keys() {
        assert_eq!(ShowKey::Media(5).as_store_key(), "anilist:5");
        assert_eq!(ShowKey::Folder(PathBuf::from("/a/b")).as_store_key(), "folder:/a/b");
    }

    #[test]
    fn unmatched_folder_and_greyed_entry() {
        let (f, cache, user) = simple_show_setup();
        let stray = folder("Mystery", &[("Mystery - 01.mkv", 5)]);
        let mut cache = cache;
        cache.media.insert(9, media(9, "Waiting Show", None).into());
        cache.list.push(entry(9, ListStatus::Current, 4, 10));
        cache.media.insert(8, media(8, "Planned Show", None).into());
        cache.list.push(entry(8, ListStatus::Planning, 0, 10));

        let shelf = build_shelf(&[f, stray.clone()], &cache, &user, 0);
        assert_eq!(shelf.unlinked_folders, vec![stray.path.clone()]);
        let mystery = shelf.shows.iter().find(|s| s.key == ShowKey::Folder(stray.path.clone())).unwrap();
        assert_eq!(mystery.title, "Mystery");
        assert_eq!(mystery.list_status, None);
        assert_eq!(mystery.progress_source, ProgressSource::None);
        assert_eq!(mystery.next_episode, Some(1));

        let waiting = shelf.shows.iter().find(|s| s.key == ShowKey::Media(9)).unwrap();
        assert!(waiting.is_greyed());
        assert_eq!((waiting.progress, waiting.progress_source), (4, ProgressSource::AniList));
        // Planning entries without a folder are not shown.
        assert!(shelf.shows.iter().all(|s| s.key != ShowKey::Media(8)));
    }

    #[test]
    fn linked_media_off_the_list_still_appears() {
        let f = folder("Blue Box Season 2", &[("Blue.Box.S02E05.mkv", 1)]);
        let cache = cache_with(vec![media(11, "Ao no Hako 2nd Season", Some("Blue Box Season 2"))], vec![]);
        let mut user = UserData::default();
        user.links.insert(link_key(&f.path), FolderLink { media_id: Some(11), ..Default::default() });
        let shelf = build_shelf(&[f], &cache, &user, 0);
        assert_eq!(shelf.shows[0].list_status, None);
        assert_eq!(shelf.shows[0].key, ShowKey::Media(11));
        assert!(shelf.unlinked_folders.is_empty());
    }

    // ---- list-only matching, with the real library's folders ----

    fn titled(id: i32, romaji: &str, english: &str, year: i32) -> Media {
        let mut m = media(id, romaji, Some(english));
        m.season_year = Some(year);
        m
    }

    /// The user's list as AniList names it: every show of the library, its earlier seasons and
    /// look-alikes that must not be taken.
    fn real_list() -> Vec<Media> {
        vec![
            titled(1, "Ao Ashi", "Aoashi", 2022),
            titled(2, "Ao Ashi 2nd Season", "Aoashi Season 2", 2026),
            titled(10, "Ao no Hako", "Blue Box", 2024),
            titled(11, "Ao no Hako 2nd Season", "Blue Box Season 2", 2026),
            titled(20, "Grand Blue", "Grand Blue Dreaming", 2018),
            titled(21, "Grand Blue Season 3", "Grand Blue Dreaming Season 3", 2026),
            titled(28, "Ranma 1/2 (2024)", "Ranma1/2 (2024)", 2024),
            titled(29, "Ranma 1/2 (2024) 2nd Season", "Ranma1/2 (2024) Season 2", 2025),
            titled(30, "Ranma 1/2 (2024) 3rd Season", "Ranma1/2 (2024) Season 3", 2026),
            titled(40, "Seitokai ni mo Ana wa Aru!", "Even the Student Council Has Its Holes!", 2026),
            // Listed before its sequel on purpose: list order must not decide.
            Media { episodes: Some(1), ..titled(52, "JoJo no Kimyou na Bouken: Steel Ball Run - 1st STAGE", "STEEL BALL RUN JoJo's Bizarre Adventure 1st STAGE", 2026) },
            Media { episodes: Some(11), ..titled(50, "JoJo no Kimyou na Bouken: Steel Ball Run - 2nd & 3rd STAGE", "STEEL BALL RUN JoJo's Bizarre Adventure 2nd - 3rd STAGE", 2026) },
            titled(51, "JoJo no Kimyou na Bouken: Stone Ocean", "JoJo's Bizarre Adventure: Stone Ocean", 2021),
            titled(60, "Kusuriya no Hitorigoto", "The Apothecary Diaries", 2023),
            titled(61, "Kusuriya no Hitorigoto 3rd Season", "The Apothecary Diaries Season 3", 2026),
            titled(70, "Hyouheki", "The Ramparts of Ice", 2024),
            titled(71, "Hyouheki 2nd Season", "The Ramparts of Ice Season 2", 2026),
            titled(80, "Yomi no Tsugai", "Daemons of the Shadow Realm", 2025),
        ]
    }

    /// (folder, first file, expected media id)
    const REAL_FOLDERS: [(&str, &str, i32); 9] = [
        ("Aoashi 2nd Season", "[SubsPlease] Ao Ashi S2 - 01 (1080p) [6DCF3E95].mkv", 2),
        ("Blue Box Season 2", "Blue.Box.S02E01.Deja.Vu.1080p.NF.WEB-DL.DUAL.DDP5.1.H.264-VARYG.mkv", 11),
        ("Grand Blue Season 3", "[SubsPlease] Grand Blue S3 - 01 (1080p) [A13D691B].mkv", 21),
        (
            "Ranma1-2 (2024) Season 3",
            "Ranma.1-2.2024.S03E01.Training.Meals.1080p.NF.WEB-DL.DUAL.AAC2.0.H.264-VARYG.mkv",
            30,
        ),
        (
            "Seitokai ni mo Ana wa Aru!",
            "Even.the.Student.Council.Has.Its.Holes.S01E01.REPACK.1080p.UNCENSORED.ADN.WEB-DL.JPN.AAC2.0.H.264.MSubs-ToonsHub.mkv",
            40,
        ),
        (
            "STEEL BALL RUN JoJo's Bizarre Adventure 2nd - 3rd STAGE",
            "JoJos.Bizarre.Adventure.S06E02.The.Sheriffs.Request.to.Mountain.Tim.1080p.NF.WEB-DL.DUAL.AAC2.0.H.264-VARYG.mkv",
            50,
        ),
        ("The Apothecary Diaries Season 3", "[SubsPlease] Kusuriya no Hitorigoto - 50 (1080p) [FC5C91AA].mkv", 61),
        (
            "The Ramparts of Ice Season 2",
            "The.Ramparts.of.Ice.S02E01.Clouds.and.Rain.1080p.NF.WEB-DL.DUAL.AAC2.0.H.264-VARYG.mkv",
            71,
        ),
        ("Yomi no Tsugai", "[SubsPlease] Yomi no Tsugai - 03 (1080p) [C212B7B5].mkv", 80),
    ];

    fn user_with_list(name: &str) -> UserData {
        let mut user = UserData::default();
        user.settings.anilist_user = name.into();
        user
    }

    fn list_cache(list: Vec<Media>, user: &str) -> Cache {
        let mut cache = all_listed(list);
        cache.list_user = user.into();
        cache
    }

    #[test]
    fn every_real_folder_matches_its_entry_on_the_list() {
        let scans: Vec<FolderScan> = REAL_FOLDERS.iter().map(|(n, f, _)| folder(n, &[(f, 1)])).collect();
        let cache = list_cache(real_list(), "me");
        let mut user = user_with_list("me");
        match_locally(&scans, &cache, &mut user);
        for (scan, (name, _, id)) in scans.iter().zip(REAL_FOLDERS) {
            assert_eq!(linked(&user, scan), Some(id), "{name}");
        }
    }

    const SBR_FOLDER: &str = "STEEL BALL RUN JoJo's Bizarre Adventure 2nd - 3rd STAGE";

    fn sbr_files() -> Vec<(&'static str, i64)> {
        vec![
            ("JoJos.Bizarre.Adventure.S06E04.The.Devils.Palm.1080p.NF.WEB-DL.DUAL.AAC2.0.H.264-VARYG.mkv", 1),
            ("JoJos.Bizarre.Adventure.S06E05.The.Terrorist.from.a.Faraway.Country.1080p.NF.WEB-DL.DUAL.AAC2.0.H.264-VARYG.mkv", 2),
            ("JoJos.Bizarre.Adventure.S06E08.Tusk.Part.2.1080p.NF.WEB-DL.DUAL.AAC2.0.H.264-VARYG.mkv", 3),
            ("JoJos.Bizarre.Adventure.S06E12.Third.Stage.Finish.Line.Canon.City.1080p.NF.WEB-DL.DUAL.AAC2.0.H.264-VARYG.mkv", 4),
        ]
    }

    #[test]
    fn a_sequel_folder_beats_its_first_season_whatever_the_list_order() {
        let scan = folder(SBR_FOLDER, &sbr_files());
        for reversed in [false, true] {
            let mut list = real_list();
            if reversed {
                list.reverse();
            }
            let mut user = user_with_list("me");
            match_locally(std::slice::from_ref(&scan), &list_cache(list, "me"), &mut user);
            assert_eq!(linked(&user, &scan), Some(50), "reversed: {reversed}");
        }
    }

    #[test]
    fn a_wrong_automatic_link_is_replaced_but_a_manual_one_stays() {
        let scan = folder(SBR_FOLDER, &sbr_files());
        let key = link_key(&scan.path);
        // The user has no username set, so the old link counts as evidence: it still loses.
        let mut cache = list_cache(real_list(), "");
        cache.list_user = String::new();
        let mut user = UserData::default();
        user.links.insert(key.clone(), FolderLink { media_id: Some(52), manual: false, offset: None, ..Default::default() });
        match_locally(std::slice::from_ref(&scan), &cache, &mut user);
        assert_eq!(linked(&user, &scan), Some(50));
        // With a username too.
        let cache = list_cache(real_list(), "me");
        let mut user = user_with_list("me");
        user.links.insert(key.clone(), FolderLink { media_id: Some(52), manual: false, offset: None, ..Default::default() });
        match_locally(std::slice::from_ref(&scan), &cache, &mut user);
        assert_eq!(linked(&user, &scan), Some(50));
        // A manual link is never touched.
        user.links.insert(key, FolderLink { media_id: Some(52), manual: true, offset: None, ..Default::default() });
        match_locally(std::slice::from_ref(&scan), &cache, &mut user);
        assert_eq!(linked(&user, &scan), Some(52));
    }

    #[test]
    fn episode_count_breaks_a_tie_between_two_look_alikes() {
        // The same title twice (a recap entry and the series): files 4..12 only fit the long one.
        let mut short = media(1, "Steel Ball Run", None);
        short.episodes = Some(1);
        let mut long = media(2, "Steel Ball Run", None);
        long.episodes = Some(11);
        let scan = folder("Steel Ball Run", &sbr_files());
        for list in [vec![short.clone(), long.clone()], vec![long, short]] {
            let mut user = user_with_list("me");
            match_locally(std::slice::from_ref(&scan), &list_cache(list, "me"), &mut user);
            assert_eq!(linked(&user, &scan), Some(2));
        }
    }

    #[test]
    fn netflix_season_numbering_gets_its_offset() {
        // With no progress to go by, a run over half the season that spills past its end is taken
        // as the tail of a continued numbering: S06E04..S06E12 become 1..9 of the 11 episode entry.
        let scan = folder(SBR_FOLDER, &sbr_files());
        let cache = list_cache(real_list(), "me");
        let mut user = user_with_list("me");
        match_locally(std::slice::from_ref(&scan), &cache, &mut user);
        let shelf = build_shelf(&[scan], &cache, &user, 0);
        let show = &shelf.shows[0];
        assert_eq!(show.key, ShowKey::Media(50));
        assert_eq!(show.offset, -3);
        assert_eq!(show.episodes.iter().filter(|e| !e.files.is_empty()).map(|e| e.number).collect::<Vec<_>>(), [1, 2, 5, 9]);
    }

    /// The Steel Ball Run folder with episodes `numbers`, linked to an 11 episode entry.
    fn sbr_shelf(numbers: &[u32], progress: u32, link: FolderLink) -> (Show, UserData, FolderScan, Cache) {
        let names: Vec<(String, i64)> = numbers
            .iter()
            .map(|n| (format!("JoJos.Bizarre.Adventure.S06E{n:02}.Title.1080p.NF.WEB-DL.DUAL.AAC2.0.H.264-VARYG.mkv"), *n as i64))
            .collect();
        let refs: Vec<(&str, i64)> = names.iter().map(|(n, m)| (n.as_str(), *m)).collect();
        let scan = folder(SBR_FOLDER, &refs);
        let mut m = media(210482, "JoJo no Kimyou na Bouken: Steel Ball Run 2nd & 3rd STAGE", None);
        m.episodes = Some(11);
        let cache = all_listed(vec![m]);
        let mut user = UserData::default();
        user.links.insert(link_key(&scan.path), FolderLink { media_id: Some(210482), ..link });
        if progress > 0 {
            set_progress(&mut user, &ShowKey::Media(210482), progress, 1);
        }
        let show = build_shelf(std::slice::from_ref(&scan), &cache, &user, 0).shows.remove(0);
        (show, user, scan, cache)
    }

    #[test]
    fn steel_ball_run_offset_follows_the_progress_after_deleting_watched_files() {
        let all: Vec<u32> = (2..=12).collect();
        // E02..E12 is the whole entry: 1..11.
        assert_eq!(sbr_shelf(&all, 0, FolderLink::default()).0.offset, -1);
        // E04..E12 with 2 watched: the first file is episode 3.
        let run: Vec<u32> = (4..=12).collect();
        let (show, ..) = sbr_shelf(&run, 2, FolderLink::default());
        assert_eq!(show.offset, -1);
        assert_eq!(show.next_episode, Some(3));
        assert!(show.episodes.iter().find(|e| e.number == 3).unwrap().files[0].file_name.contains("S06E04"));
        // No progress to go by keeps the continued-numbering reading.
        assert_eq!(sbr_shelf(&run, 0, FolderLink::default()).0.offset, -3);
    }

    /// One scan of a folder named `name` holding `files` (`{n}` in the pattern is the number),
    /// linked to an entry of `total` episodes, with `progress` watched (0: not on the list, so the
    /// progress is unknown). What is remembered is kept in `user` between calls, like the engine does.
    fn scan_step(user: &mut UserData, pattern: &str, id: i32, total: u32, numbers: &[u32], progress: u32) -> Show {
        let names: Vec<(String, i64)> =
            numbers.iter().map(|n| (pattern.replace("{n}", &format!("{n:02}")), *n as i64)).collect();
        let refs: Vec<(&str, i64)> = names.iter().map(|(n, m)| (n.as_str(), *m)).collect();
        let scan = folder("Show", &refs);
        let mut m = media(id, "Show", None);
        m.episodes = Some(total);
        let mut cache = all_listed(vec![m]);
        if progress == 0 {
            cache.list.clear();
        }
        user.links.entry(link_key(&scan.path)).or_default().set_media(Some(id));
        if progress > 0 {
            set_progress(user, &ShowKey::Media(id), progress, 1);
        }
        let shelf = build_shelf(std::slice::from_ref(&scan), &cache, user, 0);
        remember_seen_episodes(&shelf, user);
        shelf.shows.into_iter().next().unwrap()
    }

    const SBR_PATTERN: &str = "JoJos.Bizarre.Adventure.S06E{n}.Title.1080p.NF.WEB-DL.DUAL.AAC2.0.H.264-VARYG.mkv";

    #[test]
    fn deleting_watched_files_keeps_the_offset_and_the_next_episode() {
        let mut user = UserData::default();
        let all: Vec<u32> = (2..=12).collect();
        assert_eq!(scan_step(&mut user, SBR_PATTERN, 1, 11, &all, 0).offset, -1);
        // E02 and E03 watched and deleted.
        let rest: Vec<u32> = (4..=12).collect();
        let show = scan_step(&mut user, SBR_PATTERN, 1, 11, &rest, 2);
        assert_eq!(show.offset, -1);
        assert_eq!(show.next_episode, Some(3));
        assert!(show.episodes.iter().find(|e| e.number == 3).unwrap().files[0].file_name.contains("S06E04"));
        // Without progress the evidence alone keeps it.
        let mut user = UserData::default();
        scan_step(&mut user, SBR_PATTERN, 1, 11, &all, 0);
        assert_eq!(scan_step(&mut user, SBR_PATTERN, 1, 11, &rest, 0).offset, -1);
    }

    #[test]
    fn the_first_guess_is_not_locked_in() {
        let mut user = UserData::default();
        let run: Vec<u32> = (4..=12).collect();
        assert_eq!(scan_step(&mut user, SBR_PATTERN, 1, 11, &run, 0).offset, -3);
        // The evidence is the same; the progress now breaks the tie.
        assert_eq!(scan_step(&mut user, SBR_PATTERN, 1, 11, &run, 2).offset, -1);
    }

    #[test]
    fn the_first_file_left_after_deleting_watched_ones_is_the_next_episode() {
        let next_file = |show: &Show| {
            let next = show.next_episode?;
            let file = &show.episodes.iter().find(|e| e.number == next)?.files[0];
            Some((next, file.parsed.episode?))
        };
        // E04..E12 were seen before, 8 episodes are watched and E10..E12 are left.
        let mut user = UserData::default();
        let run: Vec<u32> = (4..=12).collect();
        scan_step(&mut user, SBR_PATTERN, 1, 11, &run, 0);
        let left = [10, 11, 12];
        let show = scan_step(&mut user, SBR_PATTERN, 1, 11, &left, 8);
        assert_eq!((show.offset, next_file(&show)), (-1, Some((9, 10))));
        // Watching on, with or without deleting, does not move the numbers.
        let show = scan_step(&mut user, SBR_PATTERN, 1, 11, &left, 9);
        assert_eq!((show.offset, next_file(&show)), (-1, Some((10, 11))));
        let show = scan_step(&mut user, SBR_PATTERN, 1, 11, &[12], 10);
        assert_eq!((show.offset, next_file(&show)), (-1, Some((11, 12))));
        let show = scan_step(&mut user, SBR_PATTERN, 1, 11, &[12], 11);
        assert_eq!((show.offset, next_file(&show)), (-1, None));

        // Numbers that do count on from an earlier entry settle the same way.
        let mut user = UserData::default();
        scan_step(&mut user, SBR_PATTERN, 1, 11, &run, 0);
        let rest: Vec<u32> = (6..=12).collect();
        let show = scan_step(&mut user, SBR_PATTERN, 1, 11, &rest, 2);
        assert_eq!((show.offset, next_file(&show)), (-3, Some((3, 6))));
        let show = scan_step(&mut user, SBR_PATTERN, 1, 11, &rest, 3);
        assert_eq!((show.offset, next_file(&show)), (-3, Some((4, 7))));
    }

    #[test]
    fn a_settled_offset_does_not_move_when_nothing_is_deleted() {
        let run: Vec<u32> = (4..=12).collect();
        // The first file is episode 3 when the folder is first seen, or episode 1.
        for (start, offset) in [(2, -1), (0, -3)] {
            let mut user = UserData::default();
            set_progress(&mut user, &ShowKey::Media(1), start, 1);
            for progress in start..=9 {
                let show = scan_step(&mut user, SBR_PATTERN, 1, 11, &run, progress);
                assert_eq!((show.offset, show.progress), (offset, progress));
            }
        }
    }

    /// An entry of a series: title, format, episodes.
    type Entry<'a> = (&'a str, &'a str, u32);

    /// A folder linked to the last of the entries on a list, scanned again and again.
    struct Rescans {
        cache: Cache,
        user: UserData,
        id: i32,
    }

    impl Rescans {
        fn new(entries: &[Entry], progress: u32) -> Self {
            let all: Vec<Media> = (1..)
                .zip(entries)
                .map(|(id, (title, format, episodes))| {
                    let mut m = media(id, title, None);
                    (m.format, m.episodes) = (Some(format.to_string()), Some(*episodes));
                    m
                })
                .collect();
            let id = entries.len() as i32;
            let mut user = UserData::default();
            user.links.insert(Self::key(), FolderLink { media_id: Some(id), ..Default::default() });
            let mut rescans = Rescans { cache: all_listed(all), user, id };
            rescans.watched(progress);
            rescans
        }

        fn key() -> String {
            link_key(Path::new("/lib/Show"))
        }

        fn link(&mut self) -> &mut FolderLink {
            self.user.links.get_mut(&Self::key()).unwrap()
        }

        fn watched(&mut self, progress: u32) {
            set_progress(&mut self.user, &ShowKey::Media(self.id), progress, 1);
        }

        /// Scans files given as (naming, number, size), `{n}` in the naming being the number.
        fn scan(&mut self, files: &[(&str, u32, u64)]) -> Show {
            let mut scan = folder("Show", &[]);
            for (naming, number, size) in files {
                let name = naming.replace("{n}", &format!("{number:02}"));
                scan.files.push(Arc::new(VideoFile { size: *size, ..file(&name, 1) }));
            }
            let shelf = build_shelf(&[scan], &self.cache, &self.user, 0);
            remember_seen_episodes(&shelf, &mut self.user);
            shelf.shows.into_iter().find(|s| s.key == ShowKey::Media(self.id)).unwrap()
        }

        /// The same, for one naming and files that keep their size.
        fn scan_numbers(&mut self, naming: &str, numbers: impl IntoIterator<Item = u32>) -> Show {
            let files: Vec<_> = numbers.into_iter().map(|n| (naming, n, 1_000 + u64::from(n))).collect();
            self.scan(&files)
        }
    }

    /// The episode every file plays as, by its size.
    fn episodes_by_size(show: &Show) -> BTreeMap<u64, u32> {
        show.episodes.iter().flat_map(|e| e.files.iter().map(|f| (f.size, e.number))).collect()
    }

    /// The offset of a folder of `files` for the last of `entries`, at every progress, after a
    /// scan that found `before` (nothing: the folder is new).
    fn chain_offset(entries: &[Entry], pattern: &str, files: &[u32], before: &[u32]) -> i32 {
        let offsets: HashSet<i32> = (0..=entries[entries.len() - 1].2)
            .map(|progress| {
                let mut rescans = Rescans::new(entries, progress);
                rescans.scan_numbers(pattern, before.iter().copied());
                rescans.scan_numbers(pattern, files.iter().copied()).offset
            })
            .collect();
        assert_eq!(offsets.len(), 1, "the progress moved the offset: {offsets:?}");
        offsets.into_iter().next().unwrap()
    }

    const SBR_ENTRIES: [Entry; 3] = [
        ("JoJo no Kimyou na Bouken: Stone Ocean", "ONA", 12),
        ("JoJo no Kimyou na Bouken: Steel Ball Run - 1st STAGE", "ONA", 1),
        ("JoJo no Kimyou na Bouken: Steel Ball Run - 2nd & 3rd STAGE", "ONA", 11),
    ];
    /// The same episodes renamed after the entry, with the entry's own numbers.
    const SBR_RENAMED: &str = "STEEL BALL RUN JoJo's Bizarre Adventure 2nd - 3rd STAGE - S06E{n}.mkv";

    #[test]
    fn earlier_entries_give_the_offset_whatever_is_watched_or_deleted() {
        let run: Vec<u32> = (4..=12).collect();
        for first in 2..=12 {
            let files: Vec<u32> = (first..=12).collect();
            assert_eq!(chain_offset(&SBR_ENTRIES, SBR_PATTERN, &files, &[]), -1);
            assert_eq!(chain_offset(&SBR_ENTRIES, SBR_PATTERN, &files, &run), -1);
        }
        // Only a file from the middle is left.
        assert_eq!(chain_offset(&SBR_ENTRIES, SBR_PATTERN, &[7], &run), -1);
    }

    #[test]
    fn a_split_season_counts_on_from_its_first_part_or_from_the_start() {
        let show = [("Show", "TV", 26), ("Show Season 2", "TV", 13), ("Show Season 2 Part 2", "TV", 12)];
        assert_eq!(chain_offset(&show, "Show.S02E{n}.1080p.WEB-DL-GRP.mkv", &[20, 21, 25], &[]), -13);
        assert_eq!(chain_offset(&show, "[Group] Show - {n} [1080p].mkv", &[45, 46], &[]), -39);
    }

    #[test]
    fn a_season_with_an_extra_past_its_end_keeps_its_own_numbers() {
        let show = [("Show", "TV", 9), ("Show Season 2", "TV", 12)];
        assert_eq!(chain_offset(&show, "Show.S02E{n}.1080p.WEB-DL-GRP.mkv", &[10, 11, 12, 13], &[]), 0);
    }

    #[test]
    fn a_remake_counts_on_from_its_own_first_season() {
        let show = [("Show", "TV", 161), ("Show (2024)", "TV", 13), ("Show (2024) 2nd Season", "TV", 12)];
        assert_eq!(chain_offset(&show, "[Group] Show (2024) - {n} [1080p].mkv", &[20, 21], &[]), -13);
    }

    #[test]
    fn renamed_files_are_read_by_their_new_numbers() {
        // What an older version remembered for the whole folder was about the old names.
        for progress in 0..=11 {
            let mut rescans = Rescans::new(&SBR_ENTRIES, progress);
            rescans.link().seen = Some((4, 12));
            let show = rescans.scan_numbers(SBR_RENAMED, 9..=11);
            assert_eq!(show.offset, 0);
            assert_eq!(show.next_episode, (progress < 11).then_some((progress + 1).max(9)));
            assert_eq!(rescans.link().seen, None);
        }
        // With the old names still there it holds.
        let mut rescans = Rescans::new(&SBR_ENTRIES[2..], 8);
        rescans.link().seen = Some((2, 12));
        assert_eq!(rescans.scan_numbers(SBR_PATTERN, 10..=12).offset, -1);
    }

    #[test]
    fn renaming_files_one_by_one_and_back_never_moves_an_episode() {
        // The files by size: number before and after, on or off the list of earlier entries.
        let files = [(1u64, 10, 9), (2, 11, 10), (3, 12, 11)];
        let expected = BTreeMap::from([(1, 9), (2, 10), (3, 11)]);
        let named = |renamed: &[u64]| -> Vec<(&str, u32, u64)> {
            files.iter().map(|&(size, old, new)| if renamed.contains(&size) { (SBR_RENAMED, new, size) } else { (SBR_PATTERN, old, size) }).collect()
        };
        for by_hand in [false, true] {
            for order in [[1, 2, 3], [3, 2, 1], [2, 1, 3]] {
                for progress in 0..=11 {
                    let entries = if by_hand { &SBR_ENTRIES[2..] } else { &SBR_ENTRIES };
                    let mut rescans = Rescans::new(entries, progress);
                    if by_hand {
                        rescans.link().set_offset(Some(-1));
                    }
                    // Skipping the first scan: tana was not running.
                    for step in [0, 1, 2, 3, 2, 1, 0] {
                        let show = rescans.scan(&named(&order[..step]));
                        let last_first = !by_hand || order[0] == 3;
                        if last_first || step == 0 || step == 3 {
                            assert_eq!(episodes_by_size(&show), expected, "{order:?} step {step} at {progress}");
                        }
                    }
                    if by_hand {
                        assert_eq!(rescans.link().offset, Some(-1));
                        rescans.scan(&named(&order));
                        assert_eq!(rescans.link().offset, Some(0));
                    }
                }
            }
        }
    }

    #[test]
    fn a_new_number_under_the_same_name_replaces_the_old_one() {
        // The same name with the release's number, then with the entry's.
        let release = [(SBR_RENAMED, 10, 1), (SBR_RENAMED, 11, 2), (SBR_RENAMED, 12, 3)];
        let entry = [(SBR_RENAMED, 9, 1), (SBR_RENAMED, 10, 2), (SBR_RENAMED, 11, 3)];
        for progress in 0..=11 {
            let mut rescans = Rescans::new(&SBR_ENTRIES, progress);
            for (files, offset) in [(&release, -1), (&entry, 0), (&release, -1)] {
                assert_eq!(rescans.scan(files).offset, offset, "at {progress}");
            }
            // The user's offset follows the files.
            let mut rescans = Rescans::new(&SBR_ENTRIES[2..], progress);
            rescans.link().set_offset(Some(-1));
            for (files, offset) in [(&release, -1), (&entry, 0), (&release, -1)] {
                assert_eq!(rescans.scan(files).offset, offset, "at {progress}");
                assert_eq!(rescans.link().offset, Some(offset));
            }
        }
    }

    #[test]
    fn a_folder_can_mix_renamed_and_original_files() {
        // Only new downloads are renamed.
        let mut rescans = Rescans::new(&SBR_ENTRIES, 8);
        rescans.scan(&[(SBR_PATTERN, 10, 1), (SBR_PATTERN, 11, 2), (SBR_PATTERN, 12, 3)]);
        let show = rescans.scan(&[(SBR_PATTERN, 10, 1), (SBR_PATTERN, 11, 2), (SBR_RENAMED, 11, 3)]);
        assert_eq!(episodes_by_size(&show), BTreeMap::from([(1, 9), (2, 10), (3, 11)]));
        assert_eq!(show.next_episode, Some(9));
        // An offset set by hand is for all of them, until the user goes back to the automatic one.
        rescans.link().set_offset(Some(-2));
        let files = [(SBR_PATTERN, 10, 1), (SBR_RENAMED, 11, 3)];
        assert_eq!(episodes_by_size(&rescans.scan(&files)), BTreeMap::from([(1, 8), (3, 9)]));
        rescans.link().set_offset(None);
        assert_eq!(episodes_by_size(&rescans.scan(&files)), BTreeMap::from([(1, 9), (3, 11)]));
    }

    #[test]
    fn numbers_that_would_fit_count_on_when_only_that_explains_the_progress() {
        // An airing stage before its last episode: S06E02 is episode 1.
        let mut rescans = Rescans::new(&SBR_ENTRIES, 0);
        for last in 2..=12 {
            assert_eq!(rescans.scan_numbers(SBR_PATTERN, 2..=last).offset, -1);
        }
        // Watched on, with and without deleting.
        for progress in 1..=8 {
            let mut rescans = Rescans::new(&SBR_ENTRIES, 0);
            rescans.scan_numbers(SBR_PATTERN, 2..=9);
            rescans.watched(progress);
            assert_eq!(rescans.scan_numbers(SBR_PATTERN, 2..=9).offset, -1);
            assert_eq!(rescans.scan_numbers(SBR_PATTERN, progress + 1..=9).offset, -1);
        }
        // A second season longer than the first, numbered on from it.
        let show = [("Show", "TV", 12), ("Show Season 2", "TV", 24)];
        let absolute = "[Group] Show - {n} [1080p].mkv";
        for (progress, first) in [(0, 13), (3, 13), (3, 16)] {
            assert_eq!(Rescans::new(&show, progress).scan_numbers(absolute, first..=17).offset, -12);
        }
    }

    #[test]
    fn numbers_that_fit_stay_when_the_files_or_the_progress_say_so() {
        let show = [("Show", "TV", 12), ("Show Season 2", "TV", 24)];
        let absolute = "[Group] Show - {n} [1080p].mkv";
        // The next episode is there, or right after the last one.
        for progress in [12, 13, 16, 17] {
            assert_eq!(Rescans::new(&show, progress).scan_numbers(absolute, 13..=17).offset, 0);
        }
        // The files name the season or the entry.
        for naming in ["Show - S02E{n}.mkv", "[Group] Show S2 - {n} [1080p].mkv"] {
            assert_eq!(Rescans::new(&show, 0).scan_numbers(naming, 13..=17).offset, 0);
        }
        for progress in 0..=11 {
            assert_eq!(Rescans::new(&SBR_ENTRIES, progress).scan_numbers(SBR_RENAMED, 9..=11).offset, 0);
        }
        // Watched and deleted before the list says so.
        let mut rescans = Rescans::new(&show, 12);
        rescans.scan_numbers(absolute, 13..=17);
        assert_eq!(rescans.scan_numbers(absolute, 16..=17).offset, 0);
    }

    #[test]
    fn absolute_numbering_of_an_airing_season_stays_put() {
        let mut user = UserData::default();
        let pattern = "[Group] Show - {n} [1080p].mkv";
        assert_eq!(scan_step(&mut user, pattern, 7, 12, &[13, 14], 0).offset, -12);
        let more: Vec<u32> = (13..=20).collect();
        assert_eq!(scan_step(&mut user, pattern, 7, 12, &more, 0).offset, -12);
        let rest: Vec<u32> = (17..=20).collect();
        assert_eq!(scan_step(&mut user, pattern, 7, 12, &rest, 4).offset, -12);
    }

    #[test]
    fn a_short_spill_keeps_its_numbers_whatever_the_progress() {
        let mut user = UserData::default();
        let show = scan_step(&mut user, "[Group] Show - {n} [1080p].mkv", 7, 12, &[10, 11, 12, 13], 8);
        assert_eq!(show.offset, 0);
    }

    #[test]
    fn a_renumbered_redownload_forgets_the_old_range() {
        let mut user = UserData::default();
        let pattern = "[Group] Show - {n} [1080p].mkv";
        let old: Vec<u32> = (13..=24).collect();
        assert_eq!(scan_step(&mut user, pattern, 7, 12, &old, 0).offset, -12);
        let new: Vec<u32> = (1..=12).collect();
        assert_eq!(scan_step(&mut user, pattern, 7, 12, &new, 0).offset, 0);
        // Watching the first half and deleting it does not bring the old numbers back.
        let rest: Vec<u32> = (7..=12).collect();
        assert_eq!(scan_step(&mut user, pattern, 7, 12, &rest, 6).offset, 0);
    }

    #[test]
    fn a_manual_offset_wins_and_the_seen_range_is_reported_once() {
        let mut user = UserData::default();
        let run: Vec<u32> = (4..=12).collect();
        scan_step(&mut user, SBR_PATTERN, 1, 11, &run, 0);
        let key = user.links.keys().next().unwrap().clone();
        assert_eq!(user.links[&key].namings[0].seen, (4, 12));
        // Same files again: nothing new to save.
        let names: Vec<(String, i64)> =
            run.iter().map(|n| (SBR_PATTERN.replace("{n}", &format!("{n:02}")), *n as i64)).collect();
        let refs: Vec<(&str, i64)> = names.iter().map(|(n, m)| (n.as_str(), *m)).collect();
        let scan = folder("Show", &refs);
        let mut m = media(1, "Show", None);
        m.episodes = Some(11);
        let mut cache = all_listed(vec![m]);
        cache.list.clear();
        let shelf = build_shelf(std::slice::from_ref(&scan), &cache, &user, 0);
        assert!(!remember_seen_episodes(&shelf, &mut user));
        // Fewer files do not shrink it, more widen it (and are reported).
        scan_step(&mut user, SBR_PATTERN, 1, 11, &[8, 9], 0);
        assert_eq!(user.links[&key].namings[0].seen, (4, 12));
        let wider = [3u32, 4];
        let more: Vec<(String, i64)> =
            wider.iter().map(|n| (SBR_PATTERN.replace("{n}", &format!("{n:02}")), *n as i64)).collect();
        let refs: Vec<(&str, i64)> = more.iter().map(|(n, m)| (n.as_str(), *m)).collect();
        let shelf = build_shelf(&[folder("Show", &refs)], &cache, &user, 0);
        assert!(remember_seen_episodes(&shelf, &mut user));
        assert_eq!(user.links[&key].namings[0].seen, (3, 12));
        // A manual offset wins, and relinking clears the range.
        user.links.get_mut(&key).unwrap().offset = Some(-2);
        assert_eq!(scan_step(&mut user, SBR_PATTERN, 1, 11, &[4, 5], 0).offset, -2);
        user.links.get_mut(&key).unwrap().set_media(Some(5));
        assert!(user.links[&key].namings.is_empty());
    }

    #[test]
    fn plain_numbering_with_the_first_files_deleted_keeps_offset_zero() {
        let names: Vec<(String, i64)> =
            (4..=12).map(|n| (format!("[Group] Show - {n:02} [1080p].mkv"), n as i64)).collect();
        let refs: Vec<(&str, i64)> = names.iter().map(|(n, m)| (n.as_str(), *m)).collect();
        let f = folder("Show", &refs);
        let mut m = media(7, "Show", None);
        m.episodes = Some(12);
        let cache = all_listed(vec![m]);
        let mut user = UserData::default();
        user.links.insert(link_key(&f.path), FolderLink { media_id: Some(7), ..Default::default() });
        set_progress(&mut user, &ShowKey::Media(7), 3, 1);
        assert_eq!(build_shelf(&[f], &cache, &user, 0).shows[0].offset, 0);
    }

    #[test]
    fn real_folders_do_not_match_when_their_season_is_not_on_the_list() {
        // Only the earlier seasons and look-alikes are listed.
        let list: Vec<Media> = real_list().into_iter().filter(|m| ![2, 11, 21, 30, 50, 61, 71].contains(&m.id)).collect();
        let scans: Vec<FolderScan> = REAL_FOLDERS.iter().map(|(n, f, _)| folder(n, &[(f, 1)])).collect();
        let mut user = user_with_list("me");
        match_locally(&scans, &list_cache(list, "me"), &mut user);
        for (scan, (name, _, id)) in scans.iter().zip(REAL_FOLDERS) {
            // An earlier season (or a look-alike) is not an answer either: "Not matched".
            let got = linked(&user, scan);
            // (Steel Ball Run's files are titled just "JoJo's Bizarre Adventure", which contains
            // the listed Stone Ocean's title: a known false positive, fixed by the user by hand.)
            if ![40, 50, 80].contains(&id) {
                assert_eq!(got, None, "{name}");
            }
        }
        // Yomi no Tsugai and Seitokai are single-season: still found.
        assert_eq!(linked(&user, &scans[8]), Some(80));
        assert_eq!(linked(&user, &scans[4]), Some(40));
    }

    #[test]
    fn stale_search_links_are_dropped_when_the_list_does_not_hold_them() {
        let scans: Vec<FolderScan> = REAL_FOLDERS.iter().map(|(n, f, _)| folder(n, &[(f, 1)])).collect();
        let cache = list_cache(real_list(), "me");
        let mut user = user_with_list("me");
        // Yomi: linked by an old search to the wrong media (99, not on the list).
        let yomi = &scans[8];
        user.links.insert(link_key(&yomi.path), FolderLink { media_id: Some(99), ..Default::default() });
        // Blue Box: a manual link to anything stays.
        let blue = &scans[1];
        user.links.insert(
            link_key(&blue.path),
            FolderLink { media_id: Some(98), manual: true, ..Default::default() },
        );
        // A folder the list does not explain, with a search link to a media off the list.
        let mystery = folder("Mystery Show", &[("[G] Mystery Show - 01 [1080p].mkv", 1)]);
        user.links.insert(link_key(&mystery.path), FolderLink { media_id: Some(97), ..Default::default() });
        let mut all = scans.clone();
        all.push(mystery.clone());
        match_locally(&all, &cache, &mut user);
        assert_eq!(linked(&user, yomi), Some(80));
        assert_eq!(linked(&user, blue), Some(98));
        assert_eq!(linked(&user, &mystery), None);
    }

    #[test]
    fn links_survive_while_the_list_cannot_judge_them() {
        let f = folder("Mystery Show", &[("[G] Mystery Show - 01 [1080p].mkv", 1)]);
        let link = FolderLink { media_id: Some(97), ..Default::default() };
        // No username: there is no list to judge by.
        let mut user = UserData::default();
        user.links.insert(link_key(&f.path), link.clone());
        match_locally(&[f.clone()], &list_cache(real_list(), ""), &mut user);
        assert_eq!(linked(&user, &f), Some(97));
        // The list is empty or belongs to someone else (not synced yet).
        for (cache_user, list) in [("me", vec![]), ("someone else", real_list())] {
            let mut user = user_with_list("me");
            user.links.insert(link_key(&f.path), link.clone());
            match_locally(&[f.clone()], &list_cache(list, cache_user), &mut user);
            assert_eq!(linked(&user, &f), Some(97));
        }
        // Some list entry's media is not fetched yet: the list is incomplete, so nothing is dropped.
        let mut cache = list_cache(real_list(), "me");
        cache.list.push(entry(555, ListStatus::Planning, 0, 0));
        let mut user = user_with_list("me");
        user.links.insert(link_key(&f.path), link);
        match_locally(&[f.clone()], &cache, &mut user);
        assert_eq!(linked(&user, &f), Some(97));
    }

    #[test]
    fn watching_and_library_ordering() {
        let ep = |n: u32, t: i64| (format!("[G] Show - {n:02} [1080p].mkv"), t);
        let mk = |name: &str, files: Vec<(String, i64)>| {
            let refs: Vec<(&str, i64)> = files.iter().map(|(n, m)| (n.as_str(), *m)).collect();
            folder(name, &refs)
        };
        // 1: unwatched, older file. 2: unwatched, newer file. 3: up to date. 4: no folder.
        let f1 = mk("Bravo", vec![ep(1, 100)]);
        let f2 = mk("alpha", vec![ep(1, 900)]);
        let f3 = mk("Charlie", vec![ep(1, 950)]);
        let mut cache = cache_with(
            vec![
                media(1, "Bravo", None),
                media(2, "alpha", None),
                media(3, "Charlie", None),
                media(4, "Delta", None),
                media(5, "Echo done", None),
            ],
            vec![
                entry(1, ListStatus::Current, 0, 1),
                entry(2, ListStatus::Repeating, 0, 1),
                entry(3, ListStatus::Current, 1, 1),
                entry(4, ListStatus::Current, 0, 1),
                entry(5, ListStatus::Completed, 12, 1),
            ],
        );
        Arc::make_mut(cache.media.get_mut(&5).unwrap()).episodes = Some(12);
        let f5 = mk("Echo done", vec![ep(1, 10)]);
        let mut user = UserData::default();
        for (f, id) in [(&f1, 1), (&f2, 2), (&f3, 3), (&f5, 5)] {
            user.links.insert(link_key(&f.path), FolderLink { media_id: Some(id), ..Default::default() });
        }
        let shelf = build_shelf(&[f1, f2, f3, f5], &cache, &user, 0);

        let titles = |section: ShelfSection| -> Vec<String> {
            shelf
                .sections()
                .into_iter()
                .find(|(s, _)| *s == section)
                .map(|(_, ix)| ix.iter().map(|i| shelf.shows[*i].title.clone()).collect())
                .unwrap_or_default()
        };
        // Equal watch times: the title.
        assert_eq!(titles(ShelfSection::UpNext), ["alpha", "Bravo"]);
        assert_eq!(titles(ShelfSection::UpToDate), ["Charlie"]);
        assert_eq!(titles(ShelfSection::NotDownloaded), ["Delta"]);
        assert_eq!(titles(ShelfSection::NotOnYourList), ["Echo done"]);
    }

    #[test]
    fn up_next_puts_the_last_watched_show_first() {
        let f1 = folder("Bravo", &[("[G] Show - 01 [1080p].mkv", 100)]);
        let f2 = folder("alpha", &[("[G] Show - 01 [1080p].mkv", 900)]);
        let cache = cache_with(
            vec![media(1, "Bravo", None), media(2, "alpha", None)],
            vec![entry(1, ListStatus::Current, 0, 5000), entry(2, ListStatus::Current, 0, 10)],
        );
        let mut user = UserData::default();
        for (f, id) in [(&f1, 1), (&f2, 2)] {
            user.links.insert(link_key(&f.path), FolderLink { media_id: Some(id), ..Default::default() });
        }
        let shelf = build_shelf(&[f1, f2], &cache, &user, 0);
        let (_, up_next) = &shelf.sections()[0];
        let titles: Vec<_> = up_next.iter().map(|i| shelf.shows[*i].title.as_str()).collect();
        assert_eq!(titles, ["Bravo", "alpha"]);
    }

    // ---- goanime's ordering ----

    /// Far in the future, so the airing times are never stale.
    const SOON: i64 = 32_000_000_000;

    fn airing(mut m: Media, next: Option<(u32, i64)>) -> Media {
        m.next_airing = next;
        m
    }

    /// Builds a shelf of linked folders (`(folder name, media, entry)`) plus list-only entries.
    fn shelf_of(folders: Vec<(&str, Media, ListEntry)>, listed_only: Vec<(Media, ListEntry)>) -> Shelf {
        let mut cache = Cache::default();
        let mut user = UserData::default();
        let mut scans = Vec::new();
        for (name, m, e) in folders {
            let f = folder(name, &[("[G] Show - 01 [1080p].mkv", 100), ("[G] Show - 02 [1080p].mkv", 100)]);
            user.links.insert(link_key(&f.path), FolderLink { media_id: Some(m.id), ..Default::default() });
            scans.push(f);
            cache.list.push(e);
            cache.media.insert(m.id, m.into());
        }
        for (m, e) in listed_only {
            cache.list.push(e);
            cache.media.insert(m.id, m.into());
        }
        build_shelf(&scans, &cache, &user, 0)
    }

    fn titles_in(shelf: &Shelf, section: ShelfSection) -> Vec<String> {
        shelf
            .sections()
            .into_iter()
            .find(|(s, _)| *s == section)
            .map(|(_, ix)| ix.iter().map(|i| shelf.shows[*i].title.clone()).collect())
            .unwrap_or_default()
    }

    #[test]
    fn up_next_orders_by_last_watched_then_title() {
        let shelf = shelf_of(
            vec![
                ("Yomi no Tsugai", media(1, "Yomi no Tsugai", None), entry(1, ListStatus::Current, 0, 300)),
                ("Aoashi 2nd Season", media(2, "Aoashi 2nd Season", None), entry(2, ListStatus::Current, 0, 900)),
                ("Blue Box Season 2", media(3, "Blue Box Season 2", None), entry(3, ListStatus::Current, 0, 300)),
            ],
            vec![],
        );
        assert_eq!(
            titles_in(&shelf, ShelfSection::UpNext),
            ["Aoashi 2nd Season", "Blue Box Season 2", "Yomi no Tsugai"]
        );
    }

    #[test]
    fn up_to_date_orders_by_airing_with_unknown_last() {
        // Everything is watched (progress 2 of the 2 files). Yomi has no airing time.
        let shelf = shelf_of(
            vec![
                ("Aoashi 2nd Season", airing(media(1, "Aoashi 2nd Season", None), None), entry(1, ListStatus::Current, 2, 900)),
                ("Blue Box Season 2", airing(media(2, "Blue Box Season 2", None), Some((3, SOON + 500))), entry(2, ListStatus::Current, 2, 100)),
                ("Yomi no Tsugai", airing(media(3, "Yomi no Tsugai", None), Some((3, SOON))), entry(3, ListStatus::Current, 2, 500)),
            ],
            vec![],
        );
        assert_eq!(
            titles_in(&shelf, ShelfSection::UpToDate),
            ["Yomi no Tsugai", "Blue Box Season 2", "Aoashi 2nd Season"]
        );
    }

    #[test]
    fn up_to_date_ties_break_by_last_watched_then_title() {
        let shelf = shelf_of(
            vec![
                ("Yomi no Tsugai", airing(media(1, "Yomi no Tsugai", None), Some((3, SOON))), entry(1, ListStatus::Current, 2, 100)),
                ("Blue Box Season 2", airing(media(2, "Blue Box Season 2", None), Some((3, SOON))), entry(2, ListStatus::Current, 2, 100)),
                ("Aoashi 2nd Season", airing(media(3, "Aoashi 2nd Season", None), Some((3, SOON))), entry(3, ListStatus::Current, 2, 100)),
                ("Frieren", airing(media(4, "Frieren", None), Some((3, SOON))), entry(4, ListStatus::Current, 2, 700)),
                ("Zeta", media(5, "Zeta", None), entry(5, ListStatus::Current, 2, 100)),
                ("Beta", media(6, "Beta", None), entry(6, ListStatus::Current, 2, 400)),
            ],
            vec![],
        );
        assert_eq!(
            titles_in(&shelf, ShelfSection::UpToDate),
            ["Frieren", "Aoashi 2nd Season", "Blue Box Season 2", "Yomi no Tsugai", "Beta", "Zeta"]
        );
    }

    #[test]
    fn not_downloaded_has_two_tiers() {
        // Aired so far: 4 episodes (next is 5).
        let aired = |id, name: &str, at| airing(media(id, name, None), Some((5, at)));
        let shelf = shelf_of(
            vec![],
            vec![
                // Caught up, airs later.
                (aired(1, "Yomi no Tsugai", SOON + 100), entry(1, ListStatus::Current, 4, 999)),
                // Caught up, airs sooner.
                (aired(2, "Blue Box Season 2", SOON), entry(2, ListStatus::Current, 4, 1)),
                // Caught up, no airing time known.
                (media(3, "Aoashi 2nd Season", None), entry(3, ListStatus::Current, 0, 500)),
                // Behind: by last watched, newest first.
                (aired(4, "Zeta", SOON), entry(4, ListStatus::Current, 2, 200)),
                (aired(5, "Beta", SOON), entry(5, ListStatus::Current, 3, 800)),
            ],
        );
        assert_eq!(
            titles_in(&shelf, ShelfSection::NotDownloaded),
            ["Beta", "Zeta", "Blue Box Season 2", "Yomi no Tsugai", "Aoashi 2nd Season"]
        );
    }

    #[test]
    fn an_aired_episode_not_downloaded_yet_counts_as_something_to_watch() {
        // Seitokai ni mo Ana wa Aru!: 8 episodes aired; only 01 and 02 are on disk and watched,
        // so episode 3 is aired and missing. goanime lists it with the shows that are behind.
        let shelf = shelf_of(
            vec![
                (
                    "Seitokai ni mo Ana wa Aru!",
                    airing(media(1, "Seitokai ni mo Ana wa Aru!", None), Some((9, SOON))),
                    entry(1, ListStatus::Current, 2, 100),
                ),
                (
                    "Yomi no Tsugai",
                    airing(media(2, "Yomi no Tsugai", None), Some((3, SOON))),
                    entry(2, ListStatus::Current, 2, 900),
                ),
            ],
            vec![],
        );
        assert_eq!(titles_in(&shelf, ShelfSection::UpNext), ["Seitokai ni mo Ana wa Aru!"]);
        assert_eq!(titles_in(&shelf, ShelfSection::UpToDate), ["Yomi no Tsugai"]);
        let seitokai = &shelf.shows[0];
        assert_eq!(seitokai.next_episode, None);
        assert_eq!(seitokai.next_missing(), Some(3));
        assert_eq!(shelf.shows[1].next_missing(), None);
    }

    #[test]
    fn a_show_behind_on_aired_episodes_sorts_before_a_caught_up_one_updated_later() {
        let shelf = shelf_of(
            vec![
                (
                    "Blue Box Season 2",
                    airing(media(1, "Blue Box Season 2", None), Some((5, SOON))),
                    entry(1, ListStatus::Current, 2, 100),
                ),
                (
                    "Aoashi 2nd Season",
                    airing(media(2, "Aoashi 2nd Season", None), Some((3, SOON))),
                    entry(2, ListStatus::Current, 2, 900),
                ),
            ],
            vec![],
        );
        assert_eq!(titles_in(&shelf, ShelfSection::UpNext), ["Blue Box Season 2"]);
        assert_eq!(titles_in(&shelf, ShelfSection::UpToDate), ["Aoashi 2nd Season"]);
    }

    /// Prints what the scan and the list-only matcher make of a real library, one line per
    /// folder, with no network: `TANA_TEST_LIBRARY=<dir> TANA_TEST_CACHE=<cache.json>
    /// TANA_TEST_USER=<list owner> cargo test -p tana-core -- --ignored --nocapture
    /// library_dump`. (Not named `real_`, so the `real_` runs do not need these variables.)
    #[test]
    #[ignore]
    fn library_dump() {
        let var = |name: &str| std::env::var_os(name).unwrap_or_else(|| panic!("set {name}"));
        let root = PathBuf::from(var("TANA_TEST_LIBRARY"));
        let cache = crate::store::load_cache_from(Path::new(&var("TANA_TEST_CACHE")));
        let mut user = user_with_list(var("TANA_TEST_USER").to_str().unwrap());
        let scans = crate::scan::scan_library(&[root.clone()]);
        match_locally(&scans, &cache, &mut user);
        let shelf = build_shelf(&scans, &cache, &user, 0);
        for show in shelf.shows.iter().filter(|s| s.folder.is_some()) {
            let folder = show.folder.as_ref().unwrap();
            let mut rel = folder.path.strip_prefix(&root).unwrap_or(&folder.path).display().to_string();
            for more in &show.more_folders {
                rel += &format!(" + {}", more.path.strip_prefix(&root).unwrap_or(&more.path).display());
            }
            let id = match &show.key {
                ShowKey::Media(id) => id.to_string(),
                ShowKey::Folder(_) => "-".into(),
            };
            let have: Vec<u32> =
                show.episodes.iter().filter(|e| !e.files.is_empty()).map(|e| e.number).collect();
            println!(
                "{rel}\t{id}\t{}\toffset {}\tfiles {}\textras {}\teps {:?}..{:?} ({} on disk)\ttotal {:?}",
                show.title,
                show.offset,
                folder.files.len(),
                show.extras.len(),
                have.first(),
                have.last(),
                have.len(),
                show.total_episodes,
            );
            if id == "-" {
                // What the folder came closest to, to see why it was not taken.
                let names = folder_name_keys(folder);
                let mut near: Vec<(f64, &Media)> = cache
                    .list
                    .iter()
                    .filter_map(|e| cache.media.get(&e.media_id))
                    .map(|m| (score_media(&names, m), &**m))
                    .collect();
                near.sort_by(|a, b| b.0.total_cmp(&a.0));
                for (score, m) in near.iter().take(3) {
                    println!("    near {score:.2} {} {} ({:?} eps)", m.id, m.title_romaji, m.episodes);
                }
            }
        }
    }

    /// Shelf order against goanime's, on real data, with no network.
    ///
    /// `TANA_GOANIME_CACHE` is goanime's cache.json (its `ANILIST` snapshot becomes tana's cache),
    /// `TANA_TEST_LIBRARY` the library folder. With `TANA_GOANIME_ORDER` (a file whose lines are
    /// `position<TAB>media id<TAB>title`, goanime's `Filter(entries, false)`), the relative order
    /// of the folder shows and of the Not downloaded ones must equal goanime's. Run:
    /// `TANA_GOANIME_CACHE=.. TANA_TEST_LIBRARY=.. [TANA_GOANIME_ORDER=..] cargo test -p tana-core
    /// -- --ignored --nocapture shelf_order_matches_goanime`. (Not named `real_`, so the
    /// `real_` runs do not need these variables.)
    #[test]
    #[ignore]
    fn shelf_order_matches_goanime_cache() {
        let var = |name: &str| std::env::var_os(name).unwrap_or_else(|| panic!("set {name}"));
        let snapshot: serde_json::Value =
            serde_json::from_slice(&std::fs::read(var("TANA_GOANIME_CACHE")).unwrap()).unwrap();
        let mut cache = Cache::default();
        for e in snapshot["ANILIST"]["entries"].as_array().unwrap() {
            let id = e["anilistId"].as_i64().unwrap() as i32;
            let text = |k: &str| e[k].as_str().filter(|s| !s.is_empty()).map(String::from);
            let num = |k: &str| e[k].as_i64().unwrap_or(0);
            let (next, at) = (num("nextEpisode") as u32, num("airingAt"));
            let mut m = media(id, e["title"].as_str().unwrap(), e["english"].as_str());
            m.title_native = text("native");
            m.synonyms = e["synonyms"]
                .as_array()
                .map(|a| a.iter().filter_map(|s| s.as_str().map(String::from)).collect())
                .unwrap_or_default();
            m.format = text("format");
            m.status = text("status");
            m.season = text("season");
            m.season_year = Some(num("seasonYear") as i32).filter(|y| *y > 0);
            m.episodes = Some(num("episodes") as u32).filter(|n| *n > 0);
            // goanime keeps the next episode and its air time; a finished show has neither.
            m.next_airing = (next > 0 && at > 0).then_some((next, at));
            cache.media.insert(id, m.into());
            cache.list.push(ListEntry {
                media_id: id,
                // goanime says WATCHING where AniList says CURRENT.
                status: match e["listStatus"].as_str().unwrap() {
                    "WATCHING" => ListStatus::Current,
                    other => ListStatus::parse(other).unwrap(),
                },
                progress: num("progress") as u32,
                updated_at: num("updatedAt"),
            });
        }
        cache.list_user = "me".into();
        let mut user = user_with_list("me");
        let scans = crate::scan::scan_library(&[PathBuf::from(var("TANA_TEST_LIBRARY"))]);
        match_locally(&scans, &cache, &mut user);
        let shelf = build_shelf(&scans, &cache, &user, 0);

        // (section, media id, title, has a folder), for the Watching and Repeating entries.
        let mut tana = Vec::new();
        for (section, ix) in shelf.sections() {
            for i in ix {
                let show = &shelf.shows[i];
                if let (ShowKey::Media(id), Some(s)) = (&show.key, show.list_status) {
                    if s.is_watching() {
                        tana.push((section, *id, show.title.clone(), show.folder.is_some()));
                    }
                }
            }
        }
        for (pos, (section, id, title, _)) in tana.iter().enumerate() {
            println!("{:>2}  {:<14} {id:>7}  {title}", pos + 1, section.title());
        }

        let Some(path) = std::env::var_os("TANA_GOANIME_ORDER") else { return };
        let goanime: Vec<i32> = std::fs::read_to_string(path)
            .unwrap()
            .lines()
            .map(|l| l.split('\t').nth(1).unwrap().parse().unwrap())
            .collect();
        assert_eq!(goanime.len(), tana.len(), "every Watching entry is on the shelf");
        for with_folder in [true, false] {
            let tana_ids: Vec<i32> = tana.iter().filter(|t| t.3 == with_folder).map(|t| t.1).collect();
            let goanime_ids: Vec<i32> = goanime.iter().copied().filter(|id| tana_ids.contains(id)).collect();
            assert_eq!(tana_ids, goanime_ids, "relative order (with a folder: {with_folder})");
        }
    }

    #[test]
    fn without_a_list_folders_sort_by_their_own_progress() {
        let f1 = folder("Bravo", &[("[G] Show - 01 [1080p].mkv", 100)]);
        let shelf = build_shelf(&[f1], &Cache::default(), &UserData::default(), 0);
        let sections = shelf.sections();
        assert_eq!(sections.len(), 1);
        assert_ne!(sections[0].0, ShelfSection::NotOnYourList);
    }

    #[test]
    fn effective_search_roots_default_to_library_parents_and_dedup() {
        let mut settings = Settings::default();
        settings.library_dirs = vec![
            PathBuf::from("/torrents/Seasonal"),
            PathBuf::from("/torrents/Movies"),
        ];
        assert_eq!(effective_search_roots(&settings), vec![PathBuf::from("/torrents")]);

        settings.search_roots = vec![
            PathBuf::from("/torrents/Series"),
            PathBuf::from("/torrents/Series/"),
        ];
        assert_eq!(effective_search_roots(&settings), vec![PathBuf::from("/torrents/Series")]);
    }

    #[test]
    fn search_roots_find_missing_watching_show_and_ignore_unrelated_folders() {
        let tmp = crate::store::testutil::TempDir::new();
        let seasonal = tmp.0.join("Seasonal");
        let series = tmp.0.join("Series");

        let frieren_dir = seasonal.join("Frieren");
        std::fs::create_dir_all(&frieren_dir).unwrap();
        std::fs::write(frieren_dir.join("[SubsPlease] Frieren - 01 (1080p).mkv"), b"x").unwrap();

        let nichijou_dir = series.join("Nichijou (2011) [BD 1080p]");
        std::fs::create_dir_all(&nichijou_dir).unwrap();
        std::fs::write(nichijou_dir.join("[Commie] Nichijou - 01 [BD 1080p].mkv"), b"x").unwrap();
        std::fs::write(nichijou_dir.join("[Commie] Nichijou - 02 [BD 1080p].mkv"), b"x").unwrap();

        let steins_dir = series.join("Steins;Gate (2011) [BD 1080p]");
        std::fs::create_dir_all(&steins_dir).unwrap();
        std::fs::write(steins_dir.join("Steins;Gate - 01.mkv"), b"x").unwrap();

        let unrelated_dir = series.join("Cowboy Bebop (1998) [BD 1080p]");
        std::fs::create_dir_all(&unrelated_dir).unwrap();
        std::fs::write(unrelated_dir.join("Cowboy Bebop - 01.mkv"), b"x").unwrap();

        let mut frieren = media(10, "Sousou no Frieren", Some("Frieren"));
        frieren.season_year = Some(2023);
        let mut nichijou = media(20, "Nichijou", Some("Nichijou - My Ordinary Life"));
        nichijou.season_year = Some(2011);
        let mut steins = media(30, "Steins;Gate", Some("Steins;Gate"));
        steins.season_year = Some(2011);

        let mut cache = cache_with(
            vec![frieren, nichijou, steins],
            vec![
                entry(10, ListStatus::Current, 0, 100),
                entry(20, ListStatus::Current, 0, 200),
                // Completed entries are NOT missing watching shows and must not go to NotOnYourList.
                entry(30, ListStatus::Completed, 24, 50),
            ],
        );
        cache.list_user = "me".into();

        let mut user = user_with_list("me");
        user.settings.library_dirs = vec![seasonal.clone()];

        let mut scans = crate::scan::scan_library(&user.settings.library_dirs);
        match_locally(&scans, &cache, &mut user);

        let missing = missing_watching_media(&scans, &cache, &user);
        assert_eq!(missing.iter().map(|m| m.id).collect::<Vec<_>>(), vec![20]);

        let roots = effective_search_roots(&user.settings);
        let candidates = crate::scan::list_candidate_dirs(&roots, &user.settings.library_dirs);
        let proposals = rank_search_candidates(&candidates, &missing, &user);
        assert_eq!(proposals.len(), 1);
        assert_eq!(proposals[0].media_id, 20);
        assert_eq!(proposals[0].path, nichijou_dir);

        let mut taken = HashSet::new();
        for p in proposals {
            let scanned = crate::scan::scan_folder(&p.path, p.display_name.as_deref());
            for (scan, id) in accept_scanned_search_match(&scanned, &missing, &taken, &mut user) {
                taken.insert(id);
                scans.push(scan);
            }
        }

        let shelf = build_shelf(&scans, &cache, &user, 0);
        assert!(shelf.unlinked_folders.is_empty());
        assert!(titles_in(&shelf, ShelfSection::NotDownloaded).is_empty());
        assert!(titles_in(&shelf, ShelfSection::NotOnYourList).is_empty());

        let found_nichijou = shelf.shows.iter().find(|s| s.key == ShowKey::Media(20)).unwrap();
        assert_eq!(found_nichijou.folder.as_ref().unwrap().path, nichijou_dir);
        assert_eq!(found_nichijou.episodes.len(), 2);
    }

    #[test]
    fn search_roots_respect_seasons_and_manual_unlinks() {
        let tmp = crate::store::testutil::TempDir::new();
        let seasonal = tmp.0.join("Seasonal");
        let series = tmp.0.join("Series");
        std::fs::create_dir_all(&seasonal).unwrap();

        let ao_s1 = series.join("Ao Ashi").join("Season 1");
        let ao_s2 = series.join("Ao Ashi").join("Season 2");
        std::fs::create_dir_all(&ao_s1).unwrap();
        std::fs::create_dir_all(&ao_s2).unwrap();
        std::fs::write(ao_s1.join("Ao Ashi - 01.mkv"), b"x").unwrap();
        std::fs::write(ao_s2.join("Ao Ashi S2 - 01.mkv"), b"x").unwrap();

        let cache = cache_with(
            vec![
                media(1, "Ao Ashi", Some("Aoashi")),
                media(2, "Ao Ashi Season 2", Some("Aoashi Season 2")),
            ],
            vec![entry(2, ListStatus::Current, 0, 100)],
        );
        let mut user = user_with_list("me");
        user.settings.library_dirs = vec![seasonal.clone()];

        let candidates = crate::scan::list_candidate_dirs(&[tmp.0.clone()], &[seasonal]);
        let missing = missing_watching_media(&[], &cache, &user);
        let proposals = rank_search_candidates(&candidates, &missing, &user);
        assert_eq!(proposals.len(), 1);
        assert_eq!(proposals[0].path, ao_s2);
        assert_eq!(proposals[0].display_name.as_deref(), Some("Ao Ashi / Season 2"));

        // Manual unlink blocks search-root matching.
        user.links.insert(link_key(&ao_s2), FolderLink { manual: true, ..Default::default() });
        assert!(rank_search_candidates(&candidates, &missing, &user).is_empty());
    }

    #[test]
    fn unmatched_folder_progress_migrates_on_match_keeping_newer_timestamp() {
        let f1 = folder("Ao Ashi Season 2", &[("Ao Ashi S2 - 01.mkv", 1), ("Ao Ashi S2 - 02.mkv", 2)]);
        let f2 = folder("Frieren", &[("Frieren - 01.mkv", 1)]);
        let cache = cache_with(
            vec![
                media(2, "Ao Ashi 2nd Season", Some("Aoashi Season 2")),
                media(10, "Sousou no Frieren", Some("Frieren")),
            ],
            vec![
                entry(2, ListStatus::Current, 1, 500),
                entry(10, ListStatus::Current, 1, 500),
            ],
        );
        let mut user = user_with_list("me");
        // f1: folder progress is newer than anilist:2 -> should win on migration.
        set_progress(&mut user, &ShowKey::Folder(f1.path.clone()), 4, 2000);
        set_progress(&mut user, &ShowKey::Media(2), 2, 1000);
        // f2: existing anilist:10 progress is newer than folder progress -> anilist:10 stays.
        set_progress(&mut user, &ShowKey::Folder(f2.path.clone()), 1, 1000);
        set_progress(&mut user, &ShowKey::Media(10), 5, 3000);

        match_locally(&[f1.clone(), f2.clone()], &cache, &mut user);

        assert!(!user.progress.contains_key(&ShowKey::Folder(f1.path.clone()).as_store_key()));
        assert!(!user.progress.contains_key(&ShowKey::Folder(f2.path.clone()).as_store_key()));
        assert_eq!(user.progress[&ShowKey::Media(2).as_store_key()], LocalProgress { episode: 4, at: 2000 });
        assert_eq!(user.progress[&ShowKey::Media(10).as_store_key()], LocalProgress { episode: 5, at: 3000 });

        let shelf = build_shelf(&[f1, f2], &cache, &user, 0);
        let ao = shelf.shows.iter().find(|s| s.key == ShowKey::Media(2)).unwrap();
        let fr = shelf.shows.iter().find(|s| s.key == ShowKey::Media(10)).unwrap();
        assert_eq!(ao.progress, 4);
        assert_eq!(fr.progress, 5);
    }

    // ---- several folders for one entry, several entries for one folder ----

    fn entry_of(id: i32, romaji: &str, english: &str, format: &str, episodes: u32, year: i32, synonyms: &[&str]) -> Media {
        Media {
            id,
            title_romaji: romaji.into(),
            title_english: Some(english.into()),
            synonyms: synonyms.iter().map(|s| s.to_string()).collect(),
            format: Some(format.into()),
            episodes: Some(episodes),
            season_year: Some(year),
            start_year: Some(year),
            ..Default::default()
        }
    }

    /// Files "<prefix> - NN" for the numbers in `range`.
    fn numbered(prefix: &str, range: std::ops::RangeInclusive<u32>) -> Vec<(String, i64)> {
        range.map(|n| (format!("{prefix} - {n:02} [ABCDEF01].mkv"), 1)).collect()
    }

    fn scan_of(name: &str, files: &[(String, i64)]) -> FolderScan {
        let files: Vec<(&str, i64)> = files.iter().map(|(n, m)| (n.as_str(), *m)).collect();
        folder(name, &files)
    }

    fn second_season() -> Media {
        entry_of(
            17074,
            "Monogatari Series: Second Season",
            "Monogatari Series Second Season",
            "TV",
            26,
            2013,
            &["Nekomonogatari White", "Kabukimonogatari", "Otorimonogatari", "Onimonogatari", "Koimonogatari"],
        )
    }

    fn monogatari_arcs() -> Vec<FolderScan> {
        let arc = |name: &str, range| scan_of(name, &numbered("[MTBB] Monogatari Series Second Season", range));
        vec![
            arc("05 - Nekomonogatari (White)", 1..=5),
            arc("06 - Kabukimonogatari", 6..=9),
            arc("08 - Otorimonogatari", 10..=13),
            arc("09 - Onimonogatari", 14..=17),
            arc("10 - Koimonogatari", 18..=23),
        ]
    }

    #[test]
    fn arcs_of_one_entry_in_several_folders_are_one_show() {
        let cache = list_cache(vec![second_season()], "me");
        let scans = monogatari_arcs();
        let mut user = user_with_list("me");
        match_locally(&scans, &cache, &mut user);
        assert!(scans.iter().all(|s| linked(&user, s) == Some(17074)));
        let shelf = build_shelf(&scans, &cache, &user, 0);
        let shows: Vec<_> = shelf.shows.iter().filter(|s| s.key == ShowKey::Media(17074)).collect();
        assert_eq!(shows.len(), 1);
        let show = shows[0];
        assert_eq!(show.more_folders.len(), 4);
        let have: Vec<u32> = show.episodes.iter().filter(|e| !e.files.is_empty()).map(|e| e.number).collect();
        assert_eq!(have, (1..=23).collect::<Vec<_>>());
        // Progress and the next episode run across the folders.
        assert_eq!(show.next_episode, Some(1));
        set_progress(&mut user, &ShowKey::Media(17074), 5, 10);
        let show = &build_shelf(&scans, &cache, &user, 0).shows[0];
        assert_eq!(show.next_episode, Some(6));
        assert!(show.best_file(6).unwrap().file_name.contains("Second Season - 06 "));
    }

    #[test]
    fn two_downloads_of_the_same_episodes_are_not_parts() {
        let cache = list_cache(vec![second_season()], "me");
        let a = scan_of("Monogatari Series Second Season (BD 1080p)", &numbered("[A] Monogatari Series Second Season", 1..=13));
        let b = scan_of("Monogatari Series Second Season (WEB)", &numbered("[B] Monogatari Series Second Season", 1..=13));
        let mut user = user_with_list("me");
        match_locally(&[a.clone(), b.clone()], &cache, &mut user);
        assert_eq!([linked(&user, &a), linked(&user, &b)].iter().flatten().count(), 1);
    }

    #[test]
    fn a_folder_of_films_is_not_merged_with_another() {
        let film = entry_of(9260, "Kizumonogatari I: Tekketsu-hen", "Kizumonogatari Part 1: Tekketsu", "MOVIE", 1, 2016, &[]);
        let cache = list_cache(vec![film], "me");
        let a = folder("Kizumonogatari Part I", &[("[MTBB] Kizumonogatari Part I [1AA860BA].mkv", 1)]);
        let b = folder("Kizumonogatari Part I (copy)", &[("[MTBB] Kizumonogatari Part I [1AA860BA].mkv", 1)]);
        let mut user = user_with_list("me");
        match_locally(&[a.clone(), b.clone()], &cache, &mut user);
        assert_eq!([linked(&user, &a), linked(&user, &b)].iter().flatten().count(), 1);
    }

    fn fate_zero_cache() -> Cache {
        list_cache(
            vec![
                entry_of(10087, "Fate/Zero", "Fate/Zero", "TV", 13, 2011, &["F/Z"]),
                entry_of(11741, "Fate/Zero 2nd Season", "Fate/Zero Season 2", "TV", 12, 2012, &["F/Z"]),
            ],
            "me",
        )
    }

    #[test]
    fn a_folder_of_two_seasons_gives_each_its_own_files() {
        let cache = fate_zero_cache();
        let scan = scan_of("[MiniMTBB] Fate Zero (BD 1080p)", &numbered("[MiniMTBB] Fate Zero", 1..=25));
        let mut user = user_with_list("me");
        match_locally(std::slice::from_ref(&scan), &cache, &mut user);
        let link = &user.links[&link_key(&scan.path)];
        assert_eq!((link.media_id, link.also.clone()), (Some(10087), vec![11741]));
        set_progress(&mut user, &ShowKey::Media(10087), 13, 5);
        let shelf = build_shelf(&[scan], &cache, &user, 0);
        let (first, second) = (&shelf.shows[0], &shelf.shows[1]);
        assert_eq!((first.key.clone(), second.key.clone()), (ShowKey::Media(10087), ShowKey::Media(11741)));
        assert!(first.shares_folder && second.shares_folder);
        assert_eq!(first.episodes.iter().filter(|e| !e.files.is_empty()).count(), 13);
        assert_eq!(second.episodes.iter().filter(|e| !e.files.is_empty()).count(), 12);
        assert_eq!(first.folder.as_ref().unwrap().files.len(), 13);
        // Finished the first season: nothing is left in it, the second starts at its own episode 1.
        assert_eq!(first.next_episode, None);
        assert_eq!(second.progress, 0);
        assert_eq!(second.next_episode, Some(1));
        assert!(second.best_file(1).unwrap().file_name.contains("- 14 "));
        assert!(second.best_file(12).unwrap().file_name.contains("- 25 "));
        assert_eq!(second.offset, -13);
    }

    #[test]
    fn a_season_that_fits_or_a_missing_sequel_is_not_split() {
        let cache = fate_zero_cache();
        let fits = scan_of("Fate Zero", &numbered("Fate Zero", 1..=13));
        let mut user = user_with_list("me");
        match_locally(std::slice::from_ref(&fits), &cache, &mut user);
        assert!(user.links[&link_key(&fits.path)].also.is_empty());
        // 24 files but the sequel is not on the list: nothing to hand the rest to.
        let cache = list_cache(vec![entry_of(10087, "Fate/Zero", "Fate/Zero", "TV", 13, 2011, &[])], "me");
        let long = scan_of("Fate Zero", &numbered("Fate Zero", 1..=25));
        let mut user = user_with_list("me");
        match_locally(std::slice::from_ref(&long), &cache, &mut user);
        assert!(user.links[&link_key(&long.path)].also.is_empty());
        let shelf = build_shelf(&[long], &cache, &user, 0);
        assert_eq!(shelf.shows.len(), 1);
        assert!(!shelf.shows[0].shares_folder);
    }

    #[test]
    fn a_gap_before_the_sequel_is_not_split() {
        // Files 1..13 and 16..25: the second season's first episode (14) is missing.
        let cache = fate_zero_cache();
        let mut files = numbered("Fate Zero", 1..=13);
        files.extend(numbered("Fate Zero", 16..=25));
        let scan = scan_of("Fate Zero", &files);
        let mut user = user_with_list("me");
        match_locally(std::slice::from_ref(&scan), &cache, &mut user);
        assert!(user.links[&link_key(&scan.path)].also.is_empty());
    }

    #[test]
    fn a_later_season_numbered_on_is_not_split() {
        // "Fire Force Season 3 Part 2" numbered 13..25 is one entry with an offset, not a chain.
        let part1 = entry_of(149118, "Enen no Shouboutai: San no Shou", "Fire Force Season 3", "TV", 12, 2025, &["Enen no Shouboutai 3rd Season"]);
        let part2 = entry_of(179062, "Enen no Shouboutai: San no Shou Part 2", "Fire Force Season 3 Part 2", "TV", 13, 2025, &["Enen no Shouboutai 3rd Season Part 2"]);
        let cache = list_cache(vec![part1, part2], "me");
        let scan = scan_of("[Judas] Enen no Shouboutai (Fire Force) (Season 03 pt.2)", &numbered("[Judas] Fire Force", 13..=25));
        let mut user = user_with_list("me");
        match_locally(std::slice::from_ref(&scan), &cache, &mut user);
        let link = &user.links[&link_key(&scan.path)];
        assert_eq!((link.media_id, link.also.is_empty()), (Some(179062), true));
        let shelf = build_shelf(&[scan], &cache, &user, 0);
        assert_eq!((shelf.shows.len(), shelf.shows[0].offset), (1, -12));
    }

    fn heavens_feel() -> Vec<Media> {
        vec![
            entry_of(20791, "Fate/stay night [Heaven's Feel] I. presage flower", "Fate/stay night [Heaven's Feel] I. presage flower", "MOVIE", 1, 2017, &["Fate/HF"]),
            entry_of(21718, "Fate/stay night [Heaven's Feel] II. lost butterfly", "Fate/stay night [Heaven's Feel] II. lost butterfly", "MOVIE", 1, 2019, &["Fate/HF II"]),
            entry_of(21719, "Fate/stay night [Heaven's Feel] III. spring song", "Fate/stay night [Heaven\u{2019}s Feel] III. spring song", "MOVIE", 1, 2020, &["Fate/HF III"]),
        ]
    }

    #[test]
    fn a_folder_of_three_films_gives_one_show_per_film() {
        let cache = list_cache(heavens_feel(), "me");
        let scan = scan_of("[MiniMTBB] Fate Stay Night Heaven's Feel (BD 1080p)", &numbered("[MiniMTBB] Fate Stay Night Heaven's Feel", 1..=3));
        let mut user = user_with_list("me");
        match_locally(std::slice::from_ref(&scan), &cache, &mut user);
        let shelf = build_shelf(&[scan], &cache, &user, 0);
        let keys: Vec<_> = shelf.shows.iter().map(|s| s.key.clone()).collect();
        assert_eq!(keys, [ShowKey::Media(20791), ShowKey::Media(21718), ShowKey::Media(21719)]);
        for (show, n) in shelf.shows.iter().zip(1..) {
            assert_eq!(show.episodes.len(), 1);
            assert!(show.best_file(1).unwrap().file_name.contains(&format!("- 0{n} ")), "{}", show.title);
            assert_eq!(show.next_episode, Some(1));
        }
    }

    #[test]
    fn films_are_not_split_when_the_count_does_not_match() {
        // Two files for three films: unclear which, so nothing is linked.
        let cache = list_cache(heavens_feel(), "me");
        let scan = scan_of("[MiniMTBB] Fate Stay Night Heaven's Feel (BD 1080p)", &numbered("[MiniMTBB] Fate Stay Night Heaven's Feel", 1..=2));
        let mut user = user_with_list("me");
        match_locally(std::slice::from_ref(&scan), &cache, &mut user);
        assert_eq!(linked(&user, &scan), None);
    }

    #[test]
    fn a_split_link_is_dropped_with_its_entry_and_old_links_load() {
        let mut link = FolderLink { media_id: Some(1), also: vec![2], ..Default::default() };
        link.set_media(Some(3));
        assert!(link.also.is_empty());
        let old: FolderLink = serde_json::from_str(r#"{"media_id":7,"manual":false,"offset":null}"#).unwrap();
        assert!(old.also.is_empty());
        assert!(!serde_json::to_string(&old).unwrap().contains("also"));
    }

    fn bleach_cache() -> Cache {
        list_cache(
            vec![
                entry_of(269, "BLEACH", "Bleach", "TV", 366, 2004, &[]),
                entry_of(116674, "BLEACH: Sennen Kessen-hen", "BLEACH: Thousand-Year Blood War", "TV", 13, 2022, &["BLEACH TYBW"]),
                entry_of(159322, "BLEACH: Sennen Kessen-hen - Ketsubetsu-tan", "BLEACH: Thousand-Year Blood War - The Separation", "TV", 13, 2023, &["BLEACH: Thousand Year Blood War Part 2"]),
                entry_of(169755, "BLEACH: Sennen Kessen-hen - Soukoku-tan", "BLEACH: Thousand-Year Blood War - The Conflict", "TV", 14, 2024, &["BLEACH: Thousand Year Blood War Part 3"]),
            ],
            "me",
        )
    }

    fn judas(range: std::ops::RangeInclusive<u32>) -> Vec<(String, i64)> {
        range.map(|n| (format!("[Judas] Bleach Thousand Year Blood War E{n:02}.mkv"), 1)).collect()
    }

    #[test]
    fn absolute_franchise_seasons_find_the_entry_the_files_name() {
        let cache = bleach_cache();
        let one = scan_of("[Judas] Bleach (Season 17) [1080p]", &judas(1..=13));
        let two = scan_of("[Judas] Bleach (Season 17 pt.2) [1080p]", &judas(14..=26));
        let mut user = user_with_list("me");
        match_locally(&[one.clone(), two.clone()], &cache, &mut user);
        assert_eq!(linked(&user, &one), Some(116674));
        assert_eq!(linked(&user, &two), Some(159322));
        let shelf = build_shelf(&[one, two], &cache, &user, 0);
        assert_eq!(shelf.shows.iter().find(|s| s.key == ShowKey::Media(159322)).unwrap().offset, -13);
    }

    #[test]
    fn a_short_series_season_number_is_never_taken_as_absolute() {
        // Season 4 of a 25 episode series, not on the list, must not become its first season.
        let cache = list_cache(
            vec![
                entry_of(21355, "Re:Zero kara Hajimeru Isekai Seikatsu", "Re:ZERO -Starting Life in Another World-", "TV", 25, 2016, &["Re Zero"]),
                entry_of(108632, "Re:Zero kara Hajimeru Isekai Seikatsu 2nd Season", "Re:ZERO -Starting Life in Another World- Season 2", "TV", 25, 2020, &["Re Zero"]),
            ],
            "me",
        );
        let scan = scan_of("Re Zero (Season 4)", &numbered("Re Zero kara Hajimeru Isekai Seikatsu", 1..=16));
        let mut user = user_with_list("me");
        match_locally(std::slice::from_ref(&scan), &cache, &mut user);
        assert_eq!(linked(&user, &scan), None);
    }

    #[test]
    fn a_long_series_season_with_no_subtitle_entry_stays_unlinked() {
        // One Piece "Season 21": the files name the series itself, no entry has that subtitle.
        let cache = list_cache(vec![entry_of(21, "ONE PIECE", "ONE PIECE", "TV", 1100, 1999, &[])], "me");
        let scan = scan_of("One Piece (Season 21)", &numbered("One Piece Wano Kuni", 892..=900));
        let mut user = user_with_list("me");
        match_locally(std::slice::from_ref(&scan), &cache, &mut user);
        assert_eq!(linked(&user, &scan), None);
    }
}
