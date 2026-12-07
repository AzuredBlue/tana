//! Folder-to-AniList matching against canned candidates: each row is a folder as people name them
//! (fansub batches, scene packs, hand-made names), the files in it, and the entry it must link to,
//! or `None` when nothing on the list is that show.
//!
//! The candidates mimic AniList's habits: romaji, English and native titles, synonyms, sequels with
//! no season marker, and a release year. Nothing here touches the network.

use std::path::PathBuf;

use tana_core::library::{folder_name_keys, link_key, match_locally};
use tana_core::matcher::{CONFIDENT, score_media};
use tana_core::model::{Cache, ListEntry, ListStatus, Media, UserData};
use tana_core::parse::parse_file_name;
use tana_core::scan::{FolderScan, VideoFile};

fn media(id: i32, romaji: &str, english: Option<&str>, native: Option<&str>, year: i32, episodes: u32) -> Media {
    Media {
        id,
        title_romaji: romaji.into(),
        title_english: english.map(Into::into),
        title_native: native.map(Into::into),
        season_year: Some(year),
        episodes: Some(episodes),
        format: Some("TV".into()),
        ..Default::default()
    }
}

fn movie(id: i32, romaji: &str, english: &str, year: i32) -> Media {
    let mut m = media(id, romaji, Some(english), None, year, 1);
    m.format = Some("MOVIE".into());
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
    let mut files: Vec<VideoFile> = files.iter().map(|n| video(name, n)).collect();
    files.sort_by_key(|f| (f.parsed.episode, f.parsed.version));
    FolderScan { path: PathBuf::from("/lib").join(name), name: name.into(), files, modified: 1, category: String::new() }
}

fn cache(list: &[Media]) -> Cache {
    let mut cache = Cache::default();
    for m in list {
        cache.media.insert(m.id, m.clone());
        cache.list.push(ListEntry { media_id: m.id, status: ListStatus::Planning, progress: 0, updated_at: 0 });
    }
    cache
}

/// The media id the folder links to when it is matched against `list`.
fn link_of(scan: &FolderScan, list: &[Media]) -> Option<i32> {
    let mut user = UserData::default();
    match_locally(std::slice::from_ref(scan), &cache(list), &mut user);
    user.links.get(&link_key(&scan.path)).and_then(|l| l.media_id)
}

fn mob_psycho() -> Vec<Media> {
    vec![
        media(1, "Mob Psycho 100", Some("Mob Psycho 100"), None, 2016, 12),
        media(2, "Mob Psycho 100 II", Some("Mob Psycho 100 II"), None, 2019, 13),
        media(3, "Mob Psycho 100 III", Some("Mob Psycho 100 III"), None, 2022, 12),
    ]
}

fn kaguya() -> Vec<Media> {
    vec![
        media(10, "Kaguya-sama wa Kokurasetai: Tensai-tachi no Renai Zunousen", Some("Kaguya-sama: Love is War"), None, 2019, 12),
        media(11, "Kaguya-sama wa Kokurasetai?: Tensai-tachi no Renai Zunousen", Some("Kaguya-sama: Love is War?"), None, 2020, 12),
        media(12, "Kaguya-sama wa Kokurasetai: Ultra Romantic", Some("Kaguya-sama: Love is War -Ultra Romantic-"), None, 2022, 13),
    ]
}

fn eighty_six() -> Vec<Media> {
    vec![
        media(20, "86: Eighty Six", Some("86 -EIGHTY SIX-"), None, 2021, 11),
        media(21, "86: Eighty Six Part 2", Some("86 -EIGHTY SIX- Part 2"), None, 2021, 12),
    ]
}

fn oshi_no_ko() -> Vec<Media> {
    vec![
        media(30, "[Oshi no Ko]", Some("Oshi no Ko"), Some("【推しの子】"), 2023, 11),
        media(31, "[Oshi no Ko] 2nd Season", Some("Oshi no Ko Season 2"), Some("【推しの子】 第2期"), 2024, 13),
    ]
}

fn frieren() -> Vec<Media> {
    vec![
        media(40, "Sousou no Frieren", Some("Frieren: Beyond Journey's End"), Some("葬送のフリーレン"), 2023, 28),
        media(41, "Sousou no Frieren 2nd Season", Some("Frieren: Beyond Journey's End Season 2"), Some("葬送のフリーレン 第2期"), 2026, 10),
    ]
}

fn re_zero() -> Vec<Media> {
    vec![
        media(50, "Re:Zero kara Hajimeru Isekai Seikatsu", Some("Re:ZERO -Starting Life in Another World-"), None, 2016, 25),
        media(51, "Re:Zero kara Hajimeru Isekai Seikatsu 2nd Season", Some("Re:ZERO -Starting Life in Another World- Season 2"), None, 2020, 25),
        media(52, "Re:Zero kara Hajimeru Isekai Seikatsu 3rd Season", Some("Re:ZERO -Starting Life in Another World- Season 3"), None, 2024, 16),
    ]
}

fn spy_family() -> Vec<Media> {
    vec![
        media(60, "SPY×FAMILY", Some("SPY x FAMILY"), None, 2022, 12),
        media(61, "SPY×FAMILY Season 2", Some("SPY x FAMILY Season 2"), None, 2023, 12),
    ]
}

fn kaiji() -> Vec<Media> {
    vec![
        media(70, "Gyakkyou Burai Kaiji: Ultimate Survivor", Some("Kaiji"), None, 2007, 26),
        media(71, "Gyakkyou Burai Kaiji: Hakairoku-hen", Some("Kaiji: Against All Rules"), None, 2011, 26),
    ]
}

fn title_franchise() -> Vec<Media> {
    vec![
        media(80, "Title", Some("Title"), None, 2018, 12),
        media(81, "Title 2nd Season", None, None, 2019, 12),
        media(82, "Title 3rd Season", None, None, 2021, 12),
        movie(83, "Gekijouban Title", "Title the Movie", 2019),
        movie(84, "Gekijouban Title 2: Subtitle", "Title Movie 2: Subtitle", 2021),
    ]
}

fn only(list: &[Media], ids: &[i32]) -> Vec<Media> {
    list.iter().filter(|m| ids.contains(&m.id)).cloned().collect()
}

struct Row {
    folder: &'static str,
    files: &'static [&'static str],
    list: Vec<Media>,
    expect: Option<i32>,
}

fn row(folder: &'static str, files: &'static [&'static str], list: Vec<Media>, expect: Option<i32>) -> Row {
    Row { folder, files, list, expect }
}

#[test]
fn folders_link_to_the_right_entry() {
    let ep: &'static [&'static str] = &["Show - 01.mkv", "Show - 02.mkv"];
    let rows = vec![
        // ---- Release folders: groups, tags, scene names ----
        row("[Judas] Mob Psycho 100 II [BD 1080p][HEVC x265 10bit][Dual-Audio]", &[], mob_psycho(), Some(2)),
        row("[Group] Mob Psycho 100 (BD 1080p HEVC) [Dual Audio]", &[], mob_psycho(), Some(1)),
        row("Mob Psycho 100 Season 3", &[], mob_psycho(), Some(3)),
        row("Mob Psycho 100 S3", &[], mob_psycho(), Some(3)),
        row("Mob.Psycho.100.S03.1080p.BluRay.x264-GROUP", &[], mob_psycho(), Some(3)),
        row("Mob.Psycho.100.S02.1080p.WEB-DL.DDP2.0.H.264-VARYG", &[], mob_psycho(), Some(2)),
        row("[SubsPlease] Mob Psycho 100 III (01-12) (1080p) [Batch]", &[], mob_psycho(), Some(3)),
        row("Mob Psycho 100 (2016) [1080p]", &[], mob_psycho(), Some(1)),
        row("Mob Psycho 100", &[], mob_psycho(), Some(1)),
        // A sequel is never the first season, and the first season is never a sequel.
        row("Mob Psycho 100", &[], only(&mob_psycho(), &[2, 3]), None),
        row("Mob Psycho 100 Season 2", &[], only(&mob_psycho(), &[1]), None),
        row("Mob Psycho 100 III", &[], only(&mob_psycho(), &[1, 2]), None),
        // ---- Titles AniList spells differently from the folder ----
        row("Kaguya-sama: Love Is War", &[], kaguya(), Some(10)),
        // No "?" in the name: the first season, not the one titled with a question mark.
        row("Kaguya-sama Love Is War", &[], kaguya(), Some(10)),
        row("Kaguya-sama wa Kokurasetai - Ultra Romantic", &[], kaguya(), Some(12)),
        row("Kaguya-sama: Love Is War -Ultra Romantic-", &[], kaguya(), Some(12)),
        row("Kaguya-sama: Love is War?", &[], kaguya(), Some(11)),
        row("[Group] Kaguya-sama wa Kokurasetai? Tensai-tachi no Renai Zunousen (BD 1080p)", &[], kaguya(), Some(11)),
        row("Re:Zero kara Hajimeru Isekai Seikatsu Season 3", &[], re_zero(), Some(52)),
        row("Re：Zero kara Hajimeru Isekai Seikatsu S2", &[], re_zero(), Some(51)),
        row("Re.Zero.kara.Hajimeru.Isekai.Seikatsu.S03.1080p.WEB-DL.x264-GROUP", &[], re_zero(), Some(52)),
        row("Re:ZERO -Starting Life in Another World- Season 2", &[], re_zero(), Some(51)),
        row("Re Zero kara Hajimeru Isekai Seikatsu", &[], re_zero(), Some(50)),
        row("Re:Zero kara Hajimeru Isekai Seikatsu Season 2", &[], only(&re_zero(), &[50]), None),
        row("Oshi no Ko", &[], oshi_no_ko(), Some(30)),
        row("[Oshi no Ko]", &[], oshi_no_ko(), Some(30)),
        row("【推しの子】", &[], oshi_no_ko(), Some(30)),
        row("Oshi no Ko Season 2", &[], oshi_no_ko(), Some(31)),
        row("Oshi no Ko S2", &[], oshi_no_ko(), Some(31)),
        row("[Oshi no Ko] 2nd Season", &[], oshi_no_ko(), Some(31)),
        row("Oshi.no.Ko.S02.1080p.WEB-DL.x264-GROUP", &[], oshi_no_ko(), Some(31)),
        row("Oshi no Ko Season 2", &[], only(&oshi_no_ko(), &[30]), None),
        row("Sousou no Frieren", &[], frieren(), Some(40)),
        row("Frieren Beyond Journey's End", &[], frieren(), Some(40)),
        row("Frieren: Beyond Journey's End Season 2", &[], frieren(), Some(41)),
        row("葬送のフリーレン", &[], frieren(), Some(40)),
        row("Sousou no Frieren 2nd Season", &[], only(&frieren(), &[40]), None),
        row("SPY x FAMILY", &[], spy_family(), Some(60)),
        row("Spy x Family Season 2", &[], spy_family(), Some(61)),
        row("Spy.x.Family.S02.1080p.NF.WEB-DL.DDP5.1.H.264-VARYG", &[], spy_family(), Some(61)),
        row("SPY×FAMILY", &[], spy_family(), Some(60)),
        // ---- Numbers in titles ----
        row("86 Eighty Six", &["[Group] 86 - 01 [1080p].mkv"], eighty_six(), Some(20)),
        row("86: Eighty Six Part 2", &[], eighty_six(), Some(21)),
        row("86 -EIGHTY SIX- Part 2", &[], eighty_six(), Some(21)),
        // A bare "86" is a prefix of the full title: left for the user to confirm.
        row("86", &["[Group] 86 - 05 [1080p].mkv"], eighty_six(), None),
        row("Kaiji", &[], kaiji(), Some(70)),
        row("Kaiji: Against All Rules", &[], kaiji(), Some(71)),
        // A shortened romaji title only contains the full one: found by search, not linked blindly.
        row("Kaiji Ultimate Survivor", &[], kaiji(), None),
        // ---- A franchise with plain sequels and films ----
        row("Title", ep, title_franchise(), Some(80)),
        row("Title 2nd Season", ep, title_franchise(), Some(81)),
        row("Title Season 2", ep, title_franchise(), Some(81)),
        row("Title S3", ep, title_franchise(), Some(82)),
        row("Title Season 3 (2021)", ep, title_franchise(), Some(82)),
        row("Title (2018)", ep, title_franchise(), Some(80)),
        row("Title the Movie (2019)", &["Title the Movie (2019).mkv"], title_franchise(), Some(83)),
        row("Title Movie 2 - Subtitle", &["Title Movie 2 - Subtitle.mkv"], title_franchise(), Some(84)),
        row("[Group] Title Movie 2 - Subtitle (BD 1080p) [ABCD1234]", &[], title_franchise(), Some(84)),
        row("Title.the.Movie.2019.1080p.BluRay.x264-GROUP", &[], title_franchise(), Some(83)),
        row("Gekijouban Title (2019)", &[], title_franchise(), Some(83)),
        // A film that is not on the list is not the series it follows, nor another film.
        row("Title Movie 3", &[], only(&title_franchise(), &[80, 83, 84]), None),
        row("Title Movie 3", &[], vec![movie(83, "Gekijouban Title", "Title Movie 2", 2019), movie(84, "Gekijouban Title 3", "Title Movie 4", 2021)], None),
        row("Title Season 2", ep, only(&title_franchise(), &[80, 83]), None),
        row("Title II", ep, only(&title_franchise(), &[80, 82]), None),
        // ---- Sequels written as a plain number ----
        row("Title 2", ep, title_franchise(), Some(81)),
        row("Title 3", ep, title_franchise(), Some(82)),
        // ---- The files name the season the folder does not ----
        row("Title", &["Title.S02E01.1080p.WEB-DL.mkv", "Title.S02E02.1080p.WEB-DL.mkv"], title_franchise(), Some(81)),
        row("Title", &["Title.S01E01.1080p.WEB-DL.mkv", "Title.S01E02.1080p.WEB-DL.mkv"], title_franchise(), Some(80)),
        row("Title", &["[SubsPlease] Title S2 - 01 (1080p) [ABCD1234].mkv"], title_franchise(), Some(81)),
        // ---- Names with accents and symbols ----
        row("Pokemon", &[], vec![media(90, "Pokémon", Some("Pokémon"), None, 2019, 12)], Some(90)),
        row("Cafe Funiculi Funicula", &[], vec![media(91, "Café Funiculi Funicula", None, None, 2023, 12)], Some(91)),
        row("Spy X Family", &[], vec![media(92, "SPY×FAMILY", None, None, 2022, 12)], Some(92)),
        row("Dr. Stone", &[], vec![media(93, "Dr. STONE", Some("Dr. STONE"), None, 2019, 24)], Some(93)),
        row("K-On!!", &[], vec![media(94, "K-ON!", None, None, 2009, 13), media(95, "K-ON!!", None, None, 2010, 24)], Some(95)),
        row("Love Live! Sunshine!!", &[], vec![media(96, "Love Live!", None, None, 2013, 13), media(97, "Love Live! Sunshine!!", None, None, 2016, 13)], Some(97)),
        row("Hataraku Maou-sama!", &[], vec![media(98, "Hataraku Maou-sama!", Some("The Devil is a Part-Timer!"), None, 2013, 13)], Some(98)),
        row("Yuru Camp", &[], vec![media(99, "Yuru Camp△", Some("Laid-Back Camp"), None, 2018, 12)], Some(99)),
        row("Laid-Back Camp Season 2", &[], vec![media(99, "Yuru Camp△", Some("Laid-Back Camp"), None, 2018, 12), media(100, "Yuru Camp△ SEASON 2", Some("Laid-Back Camp Season 2"), None, 2021, 13)], Some(100)),
        row("Title 2020", ep, vec![media(101, "Title", None, None, 2020, 12)], Some(101)),
        row("Title 2020", ep, vec![media(101, "Title 2020", None, None, 2020, 12), media(102, "Title", None, None, 2015, 12)], Some(101)),
        // A synonym is as good as a title.
        row("Blue Box", &[], vec![with_synonyms(media(103, "Ao no Hako", None, None, 2024, 25), &["Blue Box"])], Some(103)),
    ];

    let mut failures = 0;
    for r in &rows {
        let scan = folder(r.folder, r.files);
        let got = link_of(&scan, &r.list);
        if got != r.expect {
            failures += 1;
            let names = folder_name_keys(&scan);
            let scores: Vec<String> =
                r.list.iter().map(|m| format!("{}={:.2}", m.id, score_media(&names, m))).collect();
            println!(
                "FAILURE {:?}\n  expected {:?}, got {:?} (confident from {CONFIDENT})\n  scores {}",
                r.folder,
                r.expect,
                got,
                scores.join(" ")
            );
        }
    }
    println!("\n{} folders: {} passed, {failures} failed", rows.len(), rows.len() - failures);
    assert_eq!(failures, 0);
}

/// The shelf's episode list for a folder linked to `list[0]`'s entry: (number, file count) per
/// episode with a file, and how many files are extras.
fn shelf_of(scan: &FolderScan, entry: &Media) -> (Vec<(u32, usize)>, usize, i32) {
    let cache = cache(std::slice::from_ref(entry));
    let mut user = UserData::default();
    match_locally(std::slice::from_ref(scan), &cache, &mut user);
    let shelf = tana_core::library::build_shelf(std::slice::from_ref(scan), &cache, &user, 1);
    let show = &shelf.shows[0];
    let numbers = show.episodes.iter().filter(|e| !e.files.is_empty()).map(|e| (e.number, e.files.len())).collect();
    (numbers, show.extras.len(), show.offset)
}

fn numbered(prefix: &str, range: std::ops::RangeInclusive<u32>) -> Vec<String> {
    range.map(|n| format!("{prefix} - {n:02} [1080p].mkv")).collect()
}

fn folder_of(name: &str, files: &[String]) -> FolderScan {
    let refs: Vec<&str> = files.iter().map(String::as_str).collect();
    folder(name, &refs)
}

#[test]
fn episode_numbers_follow_the_entry() {
    let second = media(2, "Title 2nd Season", Some("Title Season 2"), None, 2024, 12);
    let third = media(3, "Title 3rd Season", None, None, 2025, 13);

    // Numbering that goes on from the first season ("- 13" is episode 1 of the second).
    let f = folder_of("Title Season 2", &numbered("[Group] Title", 13..=24));
    assert_eq!(shelf_of(&f, &second), ((1..=12).map(|n| (n, 1)).collect(), 0, -12));

    // The same, ending in the middle of the run, and with a 13 episode entry after a 25 episode one.
    let f = folder_of("Title Season 3", &numbered("[Group] Title", 26..=38));
    let (episodes, _, offset) = shelf_of(&f, &third);
    assert_eq!((episodes.first(), episodes.last(), offset), (Some(&(1, 1)), Some(&(13, 1)), -25));

    // A season that starts at 1 keeps its numbers.
    let f = folder_of("Title Season 2", &numbered("[Group] Title S2", 1..=12));
    assert_eq!(shelf_of(&f, &second), ((1..=12).map(|n| (n, 1)).collect(), 0, 0));

    // Openings, endings, previews, menus and a recap are extras, a corrected release is the same
    // episode (and the newer one plays).
    let mut files = numbered("[Group] Title S2", 1..=3);
    files.extend(
        ["[Group] Title S2 - NCOP1.mkv", "[Group] Title S2 - NCED1.mkv", "[Group] Title S2 - PV 2.mkv", "[Group] Title S2 - Menu.mkv", "[Group] Title S2 - 02.5.mkv", "[Group] Title S2 - 02v2 [1080p].mkv"]
            .map(String::from),
    );
    let f = folder_of("Title Season 2", &files);
    let (episodes, extras, _) = shelf_of(&f, &second);
    assert_eq!(episodes, [(1, 1), (2, 2), (3, 1)]);
    assert_eq!(extras, 5);
}

#[test]
fn a_film_folder_with_credits_and_menus_plays_the_feature() {
    let film = movie(5, "Gekijouban Title", "Title the Movie", 2019);
    let f = folder("Title the Movie (2019)", &["Title the Movie (2019) [BD 1080p].mkv", "Title - NCOP.mkv", "Title - Menu.mkv", "Title - PV 1.mkv"]);
    let (episodes, extras, _) = shelf_of(&f, &film);
    assert_eq!(episodes, [(1, 1)]);
    assert_eq!(extras, 3);
}
