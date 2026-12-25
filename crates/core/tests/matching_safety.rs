//! What automatic matching must keep and what it must leave alone: the user's manual links,
//! offsets and progress, the AniList request budget, and the cases where two entries fit a folder
//! alike. Also the parser rows that decide whether a folder's files are seen at all.
//!
//! Everything works from canned titles and file names; nothing touches the network.

use std::path::PathBuf;

use tana_core::library::{ShowKey, build_shelf, link_key, match_locally, search_queries, searches_wanted, set_progress};
use tana_core::model::{Cache, FolderLink, ListEntry, ListStatus, Media, UserData};
use tana_core::parse::parse_file_name;
use tana_core::scan::{FolderScan, VideoFile};

fn media(id: i32, romaji: &str, english: Option<&str>, year: i32, episodes: u32) -> Media {
    Media {
        id,
        title_romaji: romaji.into(),
        title_english: english.map(Into::into),
        season_year: Some(year),
        episodes: Some(episodes),
        format: Some("TV".into()),
        ..Default::default()
    }
}

fn with_format(mut m: Media, format: &str) -> Media {
    m.format = Some(format.into());
    m
}

fn with_synonyms(mut m: Media, synonyms: &[&str]) -> Media {
    m.synonyms = synonyms.iter().map(|s| s.to_string()).collect();
    m
}

fn video(dir: &str, name: &str) -> VideoFile {
    VideoFile {
        path: PathBuf::from("/lib").join(dir).join(name),
        file_name: name.into(),
        size: 1,
        modified: 1,
        parsed: parse_file_name(name),
        in_subfolder: false,
    }
}

fn folder(name: &str, files: &[&str]) -> FolderScan {
    let mut files: Vec<std::sync::Arc<VideoFile>> = files.iter().map(|n| video(name, n).into()).collect();
    files.sort_by_key(|f| (f.parsed.episode, f.parsed.version));
    FolderScan { path: PathBuf::from("/lib").join(name), name: name.into(), files, modified: 1, category: String::new() }
}

fn cache_of(list: &[Media]) -> Cache {
    let mut cache = Cache::default();
    for m in list {
        cache.media.insert(m.id, m.clone().into());
        cache.list.push(ListEntry { media_id: m.id, status: ListStatus::Current, progress: 0, updated_at: 0 });
    }
    cache
}

fn link_of(scan: &FolderScan, list: &[Media]) -> Option<i32> {
    let mut user = UserData::default();
    match_locally(std::slice::from_ref(scan), &cache_of(list), &mut user);
    user.links.get(&link_key(&scan.path)).and_then(|l| l.media_id)
}

/// Rows of (folder, files, entry it must link to, or `None` when it must stay unlinked).
fn check(list: &[Media], rows: &[(&str, &[&str], Option<i32>)]) {
    let mut failures = Vec::new();
    for &(name, files, want) in rows {
        let got = link_of(&folder(name, files), list);
        if got != want {
            failures.push(format!("{name:?}: wanted {want:?}, got {got:?}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

// ---------------------------------------------------------------------------------------------
// The parser: files that must be seen
// ---------------------------------------------------------------------------------------------

#[test]
fn a_title_that_opens_with_a_decimal_keeps_its_episodes() {
    for name in [
        "[Group] 2.5 Jigen no Ririsa - 05 (1080p) [ABCD1234].mkv",
        "2.5 Jigen no Ririsa - 05.mkv",
        "[Group] 2.5 Jigen no Ririsa - 05 [1080p CR WEB-DL AVC AAC][MultiSub][ABCD1234].mkv",
    ] {
        let p = parse_file_name(name);
        assert_eq!((p.episode, p.extra), (Some(5), false), "{name}");
        assert_eq!(p.title, "2.5 Jigen no Ririsa", "{name}");
    }
    let p = parse_file_name("2.5.Jigen.no.Ririsa.S01E05.1080p.WEB-DL.DUAL.AAC2.0.H.264-GROUP.mkv");
    assert_eq!((p.season, p.episode, p.extra), (Some(1), Some(5), false));
    // A decimal after the title is still a recap, and a film's own numbering stays in its title.
    let recap = parse_file_name("[Group] Show - 12.5 (1080p).mkv");
    assert!(recap.extra);
    assert_eq!(parse_file_name("[Group] Evangelion 3.33 (1080p).mkv").title, "Evangelion 3.33");
}

#[test]
fn names_made_only_of_bracket_tags_are_read() {
    for (name, title, episode, version) in [
        ("[Group][Sample Show][02][BIG][X264_AAC][720P].mp4", "Sample Show", 2, 1),
        ("[Group][Sample Show][2026][1080p][05].mkv", "Sample Show", 5, 1),
    ] {
        let p = parse_file_name(name);
        assert_eq!((p.title.as_str(), p.episode, p.version, p.extra), (title, Some(episode), version, false), "{name}");
    }
    // No number tag, or only a resolution and a year: nothing is guessed.
    for name in ["[Group][Sample Show][1080p][BDRip].mkv", "[Group][Sample Show][2026][1080].mkv", "[Group][Sample Show].mkv"] {
        assert_eq!(parse_file_name(name).episode, None, "{name}");
    }
}

// ---------------------------------------------------------------------------------------------
// Names the list must read
// ---------------------------------------------------------------------------------------------

fn franchise() -> Vec<Media> {
    vec![
        media(1, "Night Owl", Some("Night Owl"), 2018, 12),
        media(2, "Night Owl 2nd Season", Some("Night Owl Season 2"), 2019, 12),
        media(3, "Night Owl 3rd Season", Some("Night Owl Season 3"), 2021, 13),
        with_synonyms(media(4, "Night Owl 3rd Season Part 2", Some("Night Owl Season 3 Part 2"), 2022, 12), &["Night Owl 4th Season"]),
    ]
}

#[test]
fn dotted_release_names_read_their_season_and_part() {
    check(
        &franchise(),
        &[
            ("Night.Owl.2018.1080p.BluRay.x264-GROUP", &[], Some(1)),
            ("Night.Owl.Season.2.2019.1080p.BluRay.x264-GROUP", &[], Some(2)),
            ("Night.Owl.2nd.Season.1080p.WEB-DL.AAC2.0.H.264-GROUP", &[], Some(2)),
            ("Night.Owl.II.2019.1080p.BluRay.x264-GROUP", &[], Some(2)),
            ("Night_Owl_Season_3_(BD_1080p)", &[], Some(3)),
            ("Night.Owl.Season.3.Part.2.2022.1080p.WEB-DL.x264-GROUP", &[], Some(4)),
            // A season the list does not hold is no other season.
            ("Night.Owl.Season.5.1080p.WEB-DL.x264-GROUP", &[], None),
        ],
    );
}

#[test]
fn a_group_tag_before_a_bracketed_title_is_not_the_title() {
    let list = [
        media(30, "[Oshi no Ko]", Some("Oshi no Ko"), 2023, 11),
        media(31, "[Oshi no Ko] 2nd Season", Some("Oshi no Ko Season 2"), 2024, 13),
    ];
    check(
        &list,
        &[
            ("[Group] [Oshi no Ko] (BD 1080p HEVC) [Dual Audio]", &[], Some(30)),
            ("[Group] [Oshi no Ko] 2nd Season (BD 1080p HEVC) [Dual Audio]", &[], Some(31)),
        ],
    );
}

#[test]
fn a_film_and_a_series_of_one_name_are_told_apart() {
    let list = [
        with_format(media(40, "Ginga Densetsu", Some("Legend of Stars"), 1988, 110), "OVA"),
        with_synonyms(with_format(media(41, "Ginga Densetsu: Hoshi no Umi", Some("Legend of Stars: Sea of Stars"), 1988, 1), "MOVIE"), &["Legend of Stars MOVIE (1988)"]),
        media(42, "Nanatsu", Some("The Seven Sins"), 2015, 24),
        with_format(media(43, "Nanatsu Movie: Sora", Some("The Seven Sins the Movie: Sky"), 2018, 1), "MOVIE"),
        with_synonyms(media(44, "Nanatsu: Fukkatsu", Some("The Seven Sins: Revival"), 2018, 24), &["The Seven Sins"]),
    ];
    check(
        &list,
        &[
            // The film's synonym spells "MOVIE (1988)": a folder that does not say so is the series.
            ("Legend of Stars (1988)", &[], Some(40)),
            ("Legend.of.Stars.1988.1080p.BluRay.x264-GROUP", &[], Some(40)),
            ("Legend of Stars MOVIE (1988)", &[], Some(41)),
            // A folder that says "Movie" is never a television series, even one titled the same.
            ("The Seven Sins the Movie", &[], None),
            ("The Seven Sins the Movie: Sky", &[], Some(43)),
        ],
    );
}

#[test]
fn a_film_listed_as_a_series_still_matches_a_folder_that_says_movie() {
    let list = [
        media(45, "Koi wa Sensou", Some("Love Is Battle"), 2019, 12),
        with_synonyms(media(46, "Koi wa Sensou: Kiss", Some("Love Is Battle: The Kiss"), 2023, 4), &["Love Is Battle Movie"]),
    ];
    check(&list, &[("Love Is Battle Movie", &[], Some(46)), ("Love Is Battle", &[], Some(45))]);
}

#[test]
fn a_subtitle_in_brackets_is_not_dropped_from_a_title() {
    let sky = with_synonyms(media(47, "Night/train: Endless Sky", None, 2014, 12), &["Night/train [Endless Sky]"]);
    let list = [media(48, "Night/train", None, 2006, 24), sky.clone()];
    check(&list, &[("Night-train", &[], Some(48)), ("Night-train - Endless Sky", &[], Some(47))]);
    check(&[sky], &[("Night-train", &[], None)]);
}

#[test]
fn a_double_integral_sign_is_a_second_season() {
    let list = [
        media(49, "Go-toubun no Hanayome", Some("The Quintuplets"), 2019, 12),
        media(50, "Go-toubun no Hanayome ∬", Some("The Quintuplets 2"), 2021, 12),
    ];
    check(
        &list,
        &[
            ("The Quintuplets", &["[Group] Go-toubun no Hanayome - 01 (1080p).mkv"], Some(49)),
            ("Go-toubun no Hanayome ∬", &[], Some(50)),
            ("Go-toubun no Hanayome Season 2", &[], Some(50)),
        ],
    );
}

#[test]
fn the_folder_name_settles_a_tie_the_files_cannot() {
    let list = [
        media(50, "Dragon Girl", Some("Dragon Girl"), 2017, 12),
        with_format(media(51, "Dragon Girl OVA", None, 2017, 2), "OVA"),
        media(52, "Night Train", None, 2020, 12),
        media(53, "Evening Sky", None, 2020, 12),
    ];
    check(
        &list,
        &[
            // The files are titled like the series; the folder names the OVA.
            ("Dragon Girl OVA", &["[Group] Dragon Girl - 01 (1080p).mkv", "[Group] Dragon Girl - 02 (1080p).mkv"], Some(51)),
            ("Dragon Girl", &["[Group] Dragon Girl - 01 (1080p).mkv", "[Group] Dragon Girl - 02 (1080p).mkv"], Some(50)),
            // A folder and files that name two unrelated shows are for the user to settle.
            ("Night Train", &["Evening Sky - 01.mkv", "Evening Sky - 02.mkv"], None),
        ],
    );
}

#[test]
fn entries_with_one_folder_name_are_not_told_apart_by_guessing() {
    // A file system drops the "?" that tells these two titles apart.
    let list = [
        media(60, "Moon Wars: Genius Battle", Some("Moon Wars"), 2019, 12),
        media(61, "Moon Wars?: Genius Battle", Some("Moon Wars?"), 2020, 12),
    ];
    // The punctuation tells them apart when it survives ...
    assert_eq!(link_of(&folder("Moon Wars?", &[]), &list), Some(61));
    assert_eq!(link_of(&folder("Moon Wars", &[]), &list), Some(60));
    // ... and a year tells them apart when it does not.
    assert_eq!(link_of(&folder("Moon Wars (2020)", &[]), &list), Some(61));
    // Never the second season by chance: the same name is the first season, or nothing.
    let got = link_of(&folder("Moon Wars", &["Moon Wars - 01.mkv"]), &list);
    assert!(got.is_none() || got == Some(60), "{got:?}");
}

// ---------------------------------------------------------------------------------------------
// What the user decided
// ---------------------------------------------------------------------------------------------

#[test]
fn a_manual_link_keeps_its_entry_offset_and_progress_whatever_the_name_says() {
    let list = franchise();
    let cache = cache_of(&list);
    let scan = folder("Night.Owl.Season.2.2019.1080p.BluRay.x264-GROUP", &["Night.Owl.S02E05.1080p.BluRay.x264-GROUP.mkv"]);
    let key = link_key(&scan.path);
    let mut user = UserData::default();
    // The name says season 2; the user linked it to season 3, set the offset and marked progress.
    user.links.insert(key.clone(), FolderLink { media_id: Some(3), manual: true, offset: Some(-2), ..Default::default() });
    set_progress(&mut user, &ShowKey::Media(3), 4, 1_000);
    let before = (user.links.clone(), user.progress.clone());

    for _ in 0..2 {
        match_locally(std::slice::from_ref(&scan), &cache, &mut user);
    }
    assert_eq!((user.links.clone(), user.progress.clone()), before);

    let shelf = build_shelf(std::slice::from_ref(&scan), &cache, &user, 2_000);
    let show = shelf.shows.iter().find(|s| s.key == ShowKey::Media(3)).expect("the manually linked show");
    assert!(show.offset_manual);
    assert_eq!((show.offset, show.progress), (-2, 4));
    // Season 2 has no folder: the name did not take it.
    assert!(shelf.shows.iter().all(|s| s.key != ShowKey::Media(2) || s.folder.is_none()));
}

#[test]
fn a_manual_unlink_stays_unlinked() {
    let list = franchise();
    let scan = folder("Night Owl Season 2", &["[Group] Night Owl S2 - 01.mkv"]);
    let mut user = UserData::default();
    user.links.insert(link_key(&scan.path), FolderLink { media_id: None, manual: true, ..Default::default() });
    match_locally(std::slice::from_ref(&scan), &cache_of(&list), &mut user);
    let link = &user.links[&link_key(&scan.path)];
    assert_eq!((link.media_id, link.manual), (None, true));
}

#[test]
fn a_better_name_replaces_a_wrong_automatic_link_but_keeps_the_progress_of_the_entry() {
    let list = franchise();
    let cache = cache_of(&list);
    let scan = folder("Night.Owl.Season.2.2019.1080p.BluRay.x264-GROUP", &["Night.Owl.S02E01.1080p.BluRay.x264-GROUP.mkv"]);
    let key = link_key(&scan.path);
    let mut user = UserData::default();
    // An older matcher linked it to the first season; progress was marked on that entry.
    user.links.insert(key.clone(), FolderLink { media_id: Some(1), ..Default::default() });
    set_progress(&mut user, &ShowKey::Media(1), 7, 500);
    match_locally(std::slice::from_ref(&scan), &cache, &mut user);
    assert_eq!(user.links[&key].media_id, Some(2));
    assert!(!user.links[&key].manual);
    // The first season's own progress is not moved onto another entry.
    assert_eq!(user.progress[&ShowKey::Media(1).as_store_key()].episode, 7);
    assert!(!user.progress.contains_key(&ShowKey::Media(2).as_store_key()));
}

// ---------------------------------------------------------------------------------------------
// Episode numbering and the next file
// ---------------------------------------------------------------------------------------------

// ---------------------------------------------------------------------------------------------
// The AniList request budget
// ---------------------------------------------------------------------------------------------

#[test]
fn folders_the_list_explains_ask_no_search_and_each_query_is_asked_once() {
    let list = franchise();
    let mut cache = cache_of(&list);
    cache.list_user = "tester".into();
    let mut user = UserData::default();
    user.settings.anilist_user = "tester".into();

    let known = folder("Night.Owl.Season.2.2019.1080p.BluRay.x264-GROUP", &[]);
    let first = folder("Night.Owl.2018.1080p.BluRay.x264-GROUP", &[]);
    let off_list = folder("Unlisted Show Season 2 (BD 1080p)", &["[Group] Unlisted Show - 01.mkv"]);
    let scans = [known, first, off_list];
    match_locally(&scans, &cache, &mut user);
    assert_eq!(user.links[&link_key(&scans[0].path)].media_id, Some(2));
    assert_eq!(user.links[&link_key(&scans[1].path)].media_id, Some(1));

    // Only the folder no entry explains is searched, with one query (its title, no season).
    let wanted = searches_wanted(&scans, &cache, &user);
    assert_eq!(wanted, vec!["unlisted show".to_string()], "{wanted:?}");

    // Answered once (even with nothing found), it is never asked again.
    cache.searches.insert("unlisted show".into(), Vec::new());
    let again = searches_wanted(&scans, &cache, &user);
    assert!(again.is_empty(), "{again:?} {:?}", search_queries(&scans[2]));
    // A second matching pass changes nothing and asks nothing.
    let links = user.links.clone();
    match_locally(&scans, &cache, &mut user);
    assert_eq!(user.links, links);
    assert!(searches_wanted(&scans, &cache, &user).is_empty());
}
