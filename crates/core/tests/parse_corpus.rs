//! A stress corpus of real-world anime file names, one row per name.
//!
//! Each row says what a careful person would read the name as: the show title, the season (when the
//! name gives one), the episode, and whether the file is an extra (OP/ED/PV/menu/special...). Rows
//! whose expectation the parser does not meet today are listed in [`EXPECTED_FAILURES`]: the test
//! prints them and keeps the suite green, but fails when a listed name starts passing (remove it
//! from the list) or an unlisted name starts failing (a new parser bug).
//!
//! A season marker ("Season 2", "S2", "2nd Season") stays part of the parsed title on purpose; the
//! matcher strips it later. The matcher's own folder-key parsing is covered by `folder_keys`.

use tana_core::matcher::{is_season_only, title_key};
use tana_core::parse::{ParsedName, parse_file_name};

struct Case {
    name: &'static str,
    title: &'static str,
    season: Option<u32>,
    episode: Option<u32>,
    extra: bool,
}

const fn case(
    name: &'static str,
    title: &'static str,
    season: Option<u32>,
    episode: Option<u32>,
    extra: bool,
) -> Case {
    Case {
        name,
        title,
        season,
        episode,
        extra,
    }
}

/// Names the parser still gets wrong, grouped by cause in the comments. They are reported, not
/// asserted on.
#[rustfmt::skip]
const EXPECTED_FAILURES: &[&str] = &[
    // Extras: the marker stays in the cleaned title ("Title - NCOP1" instead of "Title").
    "[Group] Title OVA - 01 [1080p].mkv",
    "[Group] Title OVA 02 (1080p).mkv",
    "[Group] Title OAD - 03 [1080p].mkv",
    "[Group] Title Special - 01 [1080p].mkv",
    "[Group] Title SP01 [1080p].mkv",
    "[Group] Title - SP 2 [1080p].mkv",
    "[Group] Title - NCOP1 [1080p].mkv",
    "[Group] Title NCED.mkv",
    "[Group] Title - NCED2 [1080p].mkv",
    "[Group] Title - NCOP 1 [1080p].mkv",
    "[Group] Title - OP1 [1080p].mkv",
    "[Group] Title - ED2 [1080p].mkv",
    "[Group] Title - Creditless OP [1080p].mkv",
    "[Group] Title - Creditless ED [1080p].mkv",
    "[Group] Title Creditless Ending.mkv",
    "[Group] Title - PV [1080p].mkv",
    "[Group] Title - PV2 [1080p].mkv",
    "[Group] Title Preview.mkv",
    "[Group] Title - Preview 2 [1080p].mkv",
    "[Group] Title - Menu [BD 1080p].mkv",
    "[Group] Title Menu 01 [1080p].mkv",
    "[Group] Title - Teaser [1080p].mkv",
    "[Group] Title - Trailer [1080p].mkv",
    "[Group] Title - CM01 [1080p].mkv",
    // "Creditless" alone is not an extra marker at all, so the file reads as an unnumbered episode.
    "[Group] Title - Creditless [BD 1080p].mkv",
    // ONA is not an extra marker, so the file is read as episode 1.
    "[Group] Title ONA - 01 [1080p].mkv",
    // Decimal recaps: the dashed number is cut from the title but " - 12." is left behind, and
    // "S01E12.5" is read as episode 12; " - 12.5v2" even becomes episode 5.
    "[Group] Title - 12.5 (1080p).mkv",
    "[Group] Title - 5.5 [1080p].mkv",
    "Title.S01E12.5.1080p.mkv",
    "[Group] Title - 1024.5 [1080p].mkv",
    "[Group] Title - 12.5v2 [1080p].mkv",
    // Season markers the parser leaves in the title without filling `season` (title_key does).
    "[Group] Attack on Titan Part 2 - 05 [1080p].mkv",
    "[Group] Title Cour 2 - 05 [1080p].mkv",
    "[Group] Mushoku Tensei II - 05 [1080p].mkv",
    "[Group] Title 2nd - 3rd STAGE - 05 [1080p].mkv",
    "Mob Psycho 100 II - 07 [1080p].mkv",
    // A file named only by its number (common inside "Season 2" folders) is read as a title.
    "01.mkv",
];

#[rustfmt::skip]
const CASES: &[Case] = &[
    // ---- SubsPlease, Erai-raws, HorribleSubs ---------------------------------------------------
    case("[SubsPlease] Ao Ashi S2 - 05 (1080p) [6DCF3E95].mkv", "Ao Ashi S2", Some(2), Some(5), false),
    case("[SubsPlease] Sousou no Frieren - 28 (1080p) [ABCDEF12].mkv", "Sousou no Frieren", None, Some(28), false),
    case("[SubsPlease] Grand Blue S3 - 12 (1080p) [68C3DEDA].mkv", "Grand Blue S3", Some(3), Some(12), false),
    case("[SubsPlease] Dandadan - 01 (1080p) [A1B2C3D4].mkv", "Dandadan", None, Some(1), false),
    case("[SubsPlease] Yomi no Tsugai - 03 (1080p) [C212B7B5].mkv", "Yomi no Tsugai", None, Some(3), false),
    case("[Erai-raws] Ranma 1-2 (2024) - 04 [1080p][Multiple Subtitle].mkv", "Ranma 1-2 (2024)", None, Some(4), false),
    case("[Erai-raws] Ranma 1-2 (2024) 2nd Season - 04 [1080p][Multiple Subtitle].mkv", "Ranma 1-2 (2024) 2nd Season", Some(2), Some(4), false),
    case("[Erai-raws] One Piece - 1075 [1080p][Multiple Subtitle].mkv", "One Piece", None, Some(1075), false),
    case("[HorribleSubs] One Punch Man - 01 [720p].mkv", "One Punch Man", None, Some(1), false),
    case("[HorribleSubs] Shingeki no Kyojin - 25 [720p].mkv", "Shingeki no Kyojin", None, Some(25), false),
    case("[HorribleSubs] Boku no Hero Academia - 88 [720p].mkv", "Boku no Hero Academia", None, Some(88), false),
    // ---- [Group] style, CRC tags and versions --------------------------------------------------
    case("[Group] Title - 05 [1080p][CRC32].mkv", "Title", None, Some(5), false),
    case("[Group] Title - 05 [720p][ABCD1234].mkv", "Title", None, Some(5), false),
    case("[Group] Title - 05 (1080p) [ABCD1234].mkv", "Title", None, Some(5), false),
    case("[Group] Title - 05v2 [1080p][ABCD1234].mkv", "Title", None, Some(5), false),
    case("[Group] Title - 05 [v2][1080p].mkv", "Title", None, Some(5), false),
    case("[Group] Title - 05v3 (1080p) [ABCD1234].mkv", "Title", None, Some(5), false),
    case("[Group] Title - 07 [1080p][v2].mkv", "Title", None, Some(7), false),
    case("[Group] Title - 12 END (1080p) [CRC].mkv", "Title", None, Some(12), false),
    case("[Group] Title - 05 [1080p 23.976fps].mkv", "Title", None, Some(5), false),
    // ---- Batch names and episode spans ---------------------------------------------------------
    case("[Group] Title - 01-12 [1080p].mkv", "Title", None, None, false),
    case("[Group] Title (01-12) [1080p].mkv", "Title", None, None, false),
    case("[Group] Title [01~24][1080p].mkv", "Title", None, None, false),
    case("[Group] Title S01E01-E12 [1080p].mkv", "Title", Some(1), None, false),
    case("[Group] Title - 01-24 (BD 1080p) [ABCD1234].mkv", "Title", None, None, false),
    case("Title 01-12.mkv", "Title", None, None, false),
    case("[Group] Title - 05-06 [1080p].mkv", "Title", None, Some(5), false),
    case("[Group] Title - 12 + 13 (1080p).mkv", "Title", None, Some(12), false),
    case("Title S01E01-E12 1080p.mkv", "Title", Some(1), None, false),
    case("[Group] Title EP01-EP12 [1080p].mkv", "Title", None, None, false),
    // ---- Netflix and WEB scene names -----------------------------------------------------------
    case("Title.S02E05.1080p.NF.WEB-DL.DDP5.1.H.264-VARYG.mkv", "Title", Some(2), Some(5), false),
    case("Blue.Box.S02E05.Its.Back.1080p.NF.WEB-DL.DUAL.DDP5.1.H.264-VARYG.mkv", "Blue Box", Some(2), Some(5), false),
    case("JoJos.Bizarre.Adventure.S06E04.The.Devils.Palm.1080p.NF.WEB-DL.DUAL.AAC2.0.H.264-VARYG.mkv", "JoJos Bizarre Adventure", Some(6), Some(4), false),
    case("Even.the.Student.Council.Has.Its.Holes.S01E08.1080p.UNCENSORED.ADN.WEB-DL.JPN.AAC2.0.H.264.MSubs-ToonsHub.mkv", "Even the Student Council Has Its Holes", Some(1), Some(8), false),
    case("Kaiju.No.8.S02E03.1080p.NF.WEB-DL.DDP5.1.H.264-VARYG.mkv", "Kaiju No 8", Some(2), Some(3), false),
    case("Zom.100.S01E05.1080p.CR.WEB-DL.AAC2.0.H.264-VARYG.mkv", "Zom 100", Some(1), Some(5), false),
    case("Spy.x.Family.S02E07.1080p.NF.WEB-DL.DUAL.DDP5.1.H.264-VARYG.mkv", "Spy x Family", Some(2), Some(7), false),
    case("Mob.Psycho.100.S03E01.1080p.NF.WEB-DL.DDP2.0.H.264-VARYG.mkv", "Mob Psycho 100", Some(3), Some(1), false),
    case("5-toubun.no.Hanayome.S02E05.1080p.CR.WEB-DL.AAC2.0.H.264.mkv", "5-toubun no Hanayome", Some(2), Some(5), false),
    case("Ranma.1-2.2024.S03E01.Training.Meals.1080p.NF.WEB-DL.mkv", "Ranma 1-2 2024", Some(3), Some(1), false),
    case("Sousou.no.Frieren.S01E28.1080p.CR.WEB-DL.AAC2.0.H.264-VARYG.mkv", "Sousou no Frieren", Some(1), Some(28), false),
    case("One.Piece.S21E1075.1080p.CR.WEB-DL.AAC2.0.H.264-VARYG.mkv", "One Piece", Some(21), Some(1075), false),
    case("Title.S2E5.1080p.WEB-DL.mkv", "Title", Some(2), Some(5), false),
    case("Title.S01E05.REPACK.1080p.mkv", "Title", Some(1), Some(5), false),
    case("Title.S01E05.PROPER.1080p.mkv", "Title", Some(1), Some(5), false),
    // ---- Absolute numbering above 100 ----------------------------------------------------------
    case("[SubsPlease] One Piece - 1075 (1080p) [ABCD1234].mkv", "One Piece", None, Some(1075), false),
    case("[Group] Title - 1024 [1080p].mkv", "Title", None, Some(1024), false),
    case("One Piece Episode 1000.mkv", "One Piece", None, Some(1000), false),
    case("[Group] Title 1001 1080p.mkv", "Title", None, Some(1001), false),
    case("[Group] Title - 999 (1080p).mkv", "Title", None, Some(999), false),
    case("Title.E1000.1080p.mkv", "Title", None, Some(1000), false),
    case("[Group] Title - 1500 [1080p][CRC].mkv", "Title", None, Some(1500), false),
    case("Title #1024.mkv", "Title", None, Some(1024), false),
    // ---- Decimal episodes (recaps between episodes) --------------------------------------------
    case("[Group] Title - 12.5 (1080p).mkv", "Title", None, None, true),
    case("[Group] Title - 5.5 [1080p].mkv", "Title", None, None, true),
    case("Title.S01E12.5.1080p.mkv", "Title", Some(1), None, true),
    case("[Group] Title - 1024.5 [1080p].mkv", "Title", None, None, true),
    case("[Group] Title - 12.5v2 [1080p].mkv", "Title", None, None, true),
    // ---- Season markers in file names ----------------------------------------------------------
    case("[SubsPlease] Grand Blue Season 2 - 12 (1080p).mkv", "Grand Blue Season 2", Some(2), Some(12), false),
    case("[Group] Title 2nd Season - 05 [1080p].mkv", "Title 2nd Season", Some(2), Some(5), false),
    case("[Group] Title Season 2 05 [1080p].mkv", "Title Season 2", Some(2), Some(5), false),
    case("[Group] Title Season 2 - 05 [1080p].mkv", "Title Season 2", Some(2), Some(5), false),
    case("[Group] Title S2 - 05 [1080p].mkv", "Title S2", Some(2), Some(5), false),
    case("[Group] Attack on Titan Part 2 - 05 [1080p].mkv", "Attack on Titan Part 2", Some(2), Some(5), false),
    case("[Group] Title Cour 2 - 05 [1080p].mkv", "Title Cour 2", Some(2), Some(5), false),
    case("[Group] Mushoku Tensei II - 05 [1080p].mkv", "Mushoku Tensei II", Some(2), Some(5), false),
    case("[Group] Shingeki no Kyojin The Final Season - 05 [1080p].mkv", "Shingeki no Kyojin The Final Season", None, Some(5), false),
    case("[Group] Title 2nd - 3rd STAGE - 05 [1080p].mkv", "Title 2nd - 3rd STAGE", Some(2), Some(5), false),
    case("Title 2nd Season Episode 5.mkv", "Title 2nd Season", Some(2), Some(5), false),
    // ---- Movies --------------------------------------------------------------------------------
    case("[Okay-Subs] The Boy and the Heron (2023) (UHD BD 1108p) [CC33DF8A].mkv", "The Boy and the Heron (2023)", None, None, false),
    case("[RAI] The Garden of Words (BDRip 1080p Hi10 FLAC) [19F46A7A].mkv", "The Garden of Words", None, None, false),
    case("Your Name (2016) [1080p].mkv", "Your Name (2016)", None, None, false),
    case("Kimi no Na wa. (2016).mkv", "Kimi no Na wa. (2016)", None, None, false),
    case("[Group] Title Movie [1080p].mkv", "Title Movie", None, None, false),
    case("Weathering.with.You.2019.1080p.BluRay.x264.mkv", "Weathering with You 2019", None, None, false),
    // ---- OVAs, ONAs, specials ------------------------------------------------------------------
    case("[Group] Title OVA - 01 [1080p].mkv", "Title", None, None, true),
    case("[Group] Title OVA 02 (1080p).mkv", "Title", None, None, true),
    case("[Group] Title OAD - 03 [1080p].mkv", "Title", None, None, true),
    case("[Group] Title ONA - 01 [1080p].mkv", "Title", None, None, true),
    case("[Group] Title Special - 01 [1080p].mkv", "Title", None, None, true),
    case("[Group] Title SP01 [1080p].mkv", "Title", None, None, true),
    case("[Group] Title - SP 2 [1080p].mkv", "Title", None, None, true),
    case("Title.S00E01.Special.mkv", "Title", Some(0), None, true),
    case("[Group] Title S00E02 [1080p].mkv", "Title", Some(0), None, true),
    // ---- Extras: openers, enders, galleries, promos --------------------------------------------
    case("[Group] Title - NCOP1 [1080p].mkv", "Title", None, None, true),
    case("[Group] Title NCED.mkv", "Title", None, None, true),
    case("[Group] Title - NCED2 [1080p].mkv", "Title", None, None, true),
    case("[Group] Title - NCOP 1 [1080p].mkv", "Title", None, None, true),
    case("[Group] Title - OP1 [1080p].mkv", "Title", None, None, true),
    case("[Group] Title - ED2 [1080p].mkv", "Title", None, None, true),
    case("[Group] Title - Creditless OP [1080p].mkv", "Title", None, None, true),
    case("[Group] Title - Creditless ED [1080p].mkv", "Title", None, None, true),
    case("[Group] Title Creditless Ending.mkv", "Title", None, None, true),
    case("[Group] Title - Creditless [BD 1080p].mkv", "Title", None, None, true),
    case("[Group] Title - PV [1080p].mkv", "Title", None, None, true),
    case("[Group] Title - PV2 [1080p].mkv", "Title", None, None, true),
    case("[Group] Title Preview.mkv", "Title", None, None, true),
    case("[Group] Title - Preview 2 [1080p].mkv", "Title", None, None, true),
    case("[Group] Title - Menu [BD 1080p].mkv", "Title", None, None, true),
    case("[Group] Title Menu 01 [1080p].mkv", "Title", None, None, true),
    case("[Group] Title - Teaser [1080p].mkv", "Title", None, None, true),
    case("[Group] Title - Trailer [1080p].mkv", "Title", None, None, true),
    case("[Group] Title - CM01 [1080p].mkv", "Title", None, None, true),
    // ---- Years in titles -----------------------------------------------------------------------
    case("Ranma1-2 (2024) Season 3 - 02.mkv", "Ranma1-2 (2024) Season 3", Some(3), Some(2), false),
    case("Ranma 1-2 (2024) - 04.mkv", "Ranma 1-2 (2024)", None, Some(4), false),
    case("[Group] Title (2019-2021) - 04 [1080p].mkv", "Title", None, Some(4), false),
    case("Title.2024.S01E05.1080p.mkv", "Title 2024", Some(1), Some(5), false),
    case("[Group] 2019 Title - 05 [1080p].mkv", "2019 Title", None, Some(5), false),
    case("Title (2024) - 05 [1080p].mkv", "Title (2024)", None, Some(5), false),
    case("[Group] Title (2020) S02E03 [1080p].mkv", "Title (2020)", Some(2), Some(3), false),
    case("2024.Title.01.1080p.mkv", "2024 Title", None, Some(1), false),
    // ---- Numbers inside titles -----------------------------------------------------------------
    case("[Group] 86 - 05 [1080p].mkv", "86", None, Some(5), false),
    case("86 Eighty Six - 05 [1080p].mkv", "86 Eighty Six", None, Some(5), false),
    case("Mob Psycho 100 - 07 [1080p].mkv", "Mob Psycho 100", None, Some(7), false),
    case("Mob Psycho 100 Season 2 07 1080p.mkv", "Mob Psycho 100 Season 2", Some(2), Some(7), false),
    case("Mob Psycho 100 II - 07 [1080p].mkv", "Mob Psycho 100 II", Some(2), Some(7), false),
    case("Kaiju No. 8 - 03 [1080p].mkv", "Kaiju No. 8", None, Some(3), false),
    case("Kaiju No. 8 S02E03 1080p.mkv", "Kaiju No. 8", Some(2), Some(3), false),
    case("Zom 100 - 05 [1080p].mkv", "Zom 100", None, Some(5), false),
    case("5-toubun no Hanayome - 05 [1080p].mkv", "5-toubun no Hanayome", None, Some(5), false),
    case("5-toubun no Hanayome ∬ - 05 [1080p].mkv", "5-toubun no Hanayome ∬", None, Some(5), false),
    case("Spy x Family - 05 [1080p].mkv", "Spy x Family", None, Some(5), false),
    case("Spy x Family S02E07 1080p.mkv", "Spy x Family", Some(2), Some(7), false),
    case("One Punch Man 2 - 05 [1080p].mkv", "One Punch Man 2", None, Some(5), false),
    // ---- Japanese and other non-ASCII titles ---------------------------------------------------
    case("[Group] 葬送のフリーレン - 28 [1080p].mkv", "葬送のフリーレン", None, Some(28), false),
    case("[Group] 鬼滅の刃 - 05 [1080p].mkv", "鬼滅の刃", None, Some(5), false),
    case("[Group] 推しの子 - 05 [1080p].mkv", "推しの子", None, Some(5), false),
    case("L'Attaque des Titans - 05.mkv", "L'Attaque des Titans", None, Some(5), false),
    case("Café Funiculi Funicula - 01.mkv", "Café Funiculi Funicula", None, Some(1), false),
    case("Æon Flux - 01.mkv", "Æon Flux", None, Some(1), false),
    case("[Group] 天気の子 (2019) [1080p].mkv", "天気の子 (2019)", None, None, false),
    case("[Group] 進撃の巨人 The Final Season - 05 [1080p].mkv", "進撃の巨人 The Final Season", None, Some(5), false),
    // ---- Dots and underscores used as spaces ---------------------------------------------------
    case("Blue.Box.S02E05.1080p.mkv", "Blue Box", Some(2), Some(5), false),
    case("Kaiju_No._8_-_03_[1080p].mkv", "Kaiju No 8", None, Some(3), false),
    case("Kaguya-sama_wa_Kokurasetai_-_05_[1080p].mkv", "Kaguya-sama wa Kokurasetai", None, Some(5), false),
    case("Title.Name.05.1080p.mkv", "Title Name", None, Some(5), false),
    case("Title_Name_05_1080p.mkv", "Title Name", None, Some(5), false),
    case("Title.Name.05v2.1080p.mkv", "Title Name", None, Some(5), false),
    case("Sousou.no.Frieren.-.28.1080p.mkv", "Sousou no Frieren", None, Some(28), false),
    case("Title.Name.E05.1080p.mkv", "Title Name", None, Some(5), false),
    // ---- Extensions ----------------------------------------------------------------------------
    case("[SubsPlease] Title - 05 (1080p) [CRC].mp4", "Title", None, Some(5), false),
    case("[Group] Title - 05 [1080p].avi", "Title", None, Some(5), false),
    case("Title.S01E05.1080p.webm", "Title", Some(1), Some(5), false),
    case("[Group] Title - 05 [1080p].m2ts", "Title", None, Some(5), false),
    // ---- Files inside a "Season 2" subfolder (the season comes from the folder) ----------------
    case("[SubsPlease] Frieren - 01 (1080p) [ABCD1234].mkv", "Frieren", None, Some(1), false),
    case("Frieren - 02.mkv", "Frieren", None, Some(2), false),
    case("Episode 03.mkv", "", None, Some(3), false),
    case("S02E04.mkv", "", Some(2), Some(4), false),
    case("01.mkv", "", None, Some(1), false),
    case("Title - 06.mkv", "Title", None, Some(6), false),
    // ---- Release tags that must not become episodes --------------------------------------------
    case("[Group] Title - 05 [1080p][HEVC 10bit][Dual Audio].mkv", "Title", None, Some(5), false),
    case("[Group] Title - 05 [BD 1080p][FLAC].mkv", "Title", None, Some(5), false),
    case("[Group] Title - 05 (BD 1080p) [ABCD1234].mkv", "Title", None, Some(5), false),
    case("Title 05 1080p WEB-DL AAC2.0 H.264-GRP.mkv", "Title", None, Some(5), false),
    case("Title.05.1080p.WEB-DL.DDP5.1.H.264-GRP.mkv", "Title", None, Some(5), false),
    case("[Group] Title - 05 [1080p][x265 10bit].mkv", "Title", None, Some(5), false),
    case("[Group] Title - 05 [1080p][AV1].mkv", "Title", None, Some(5), false),
    case("[Group] Title - 05 [1080p][EAC3 5.1].mkv", "Title", None, Some(5), false),
    case("[Group] Title - 05 [1080p][DTS-HD MA 5.1].mkv", "Title", None, Some(5), false),
    case("[Group] Title - 05 [1080p][23.976fps].mkv", "Title", None, Some(5), false),
    case("[Group] Title - 05 [1080p][Multi-Subs].mkv", "Title", None, Some(5), false),
    case("[Group] Title - 05 [1080p][Uncensored].mkv", "Title", None, Some(5), false),
    case("[Group] Title - 05 [1080p][Batch].mkv", "Title", None, Some(5), false),
    case("[Group] Title - 05 - 1080p.mkv", "Title", None, Some(5), false),
    case("[Group] Title 05 - 1080p.mkv", "Title", None, Some(5), false),
];

fn mismatches(case: &Case, parsed: &ParsedName) -> Vec<&'static str> {
    let mut out = Vec::new();
    if parsed.title != case.title {
        out.push("title");
    }
    if parsed.season != case.season {
        out.push("season");
    }
    if parsed.episode != case.episode {
        out.push("episode");
    }
    if parsed.extra != case.extra {
        out.push("extra");
    }
    out
}

fn expected_text(case: &Case) -> String {
    format!(
        "title={:?} season={:?} episode={:?} extra={}",
        case.title, case.season, case.episode, case.extra
    )
}

fn actual_text(parsed: &ParsedName) -> String {
    format!(
        "title={:?} season={:?} episode={:?} extra={}",
        parsed.title, parsed.season, parsed.episode, parsed.extra
    )
}

#[test]
fn file_names() {
    let mut passed = 0;
    let mut known = 0;
    let mut unexpected: Vec<&'static str> = Vec::new();

    for case in CASES {
        let parsed = parse_file_name(case.name);
        let wrong = mismatches(case, &parsed);
        if wrong.is_empty() {
            passed += 1;
            continue;
        }
        let is_known = EXPECTED_FAILURES.contains(&case.name);
        if is_known {
            known += 1;
        } else {
            unexpected.push(case.name);
        }
        println!(
            "\n{} {}\n  expected: {}\n  actual:   {}\n  differs:  {}",
            if is_known { "KNOWN FAILURE" } else { "FAILURE" },
            case.name,
            expected_text(case),
            actual_text(&parsed),
            wrong.join(", ")
        );
    }

    // A listed failure that now passes means the parser improved: the list must shrink.
    let mut fixed: Vec<&'static str> = Vec::new();
    for name in EXPECTED_FAILURES {
        let case = CASES
            .iter()
            .find(|c| c.name == *name)
            .unwrap_or_else(|| panic!("expected failure not in the corpus: {name}"));
        if mismatches(case, &parse_file_name(name)).is_empty() {
            fixed.push(name);
        }
    }

    println!(
        "\n{} file names: {} passed, {} failed ({} known parser bugs, {} new)",
        CASES.len(),
        passed,
        known + unexpected.len(),
        known,
        unexpected.len()
    );

    assert!(
        unexpected.is_empty(),
        "parser regressions not listed in EXPECTED_FAILURES:\n{}",
        unexpected.join("\n")
    );
    assert!(
        fixed.is_empty(),
        "these known failures now pass; remove them from EXPECTED_FAILURES:\n{}",
        fixed.join("\n")
    );
}

/// Version detection: `v2`, `[v2]`, REPACK and PROPER.
#[test]
fn versions() {
    #[rustfmt::skip]
    let cases: &[(&str, u32)] = &[
        ("[Group] Title - 05v2 [1080p][ABCD1234].mkv", 2),
        ("[Group] Title - 05 [v2][1080p].mkv", 2),
        ("[Group] Title - 05v3 (1080p) [ABCD1234].mkv", 3),
        ("[Group] Title - 07 [1080p][v2].mkv", 2),
        ("Title.S01E05v2.1080p.mkv", 2),
        ("Title.S01E05.REPACK.1080p.mkv", 2),
        ("Title.S01E05.PROPER.1080p.mkv", 2),
        ("Title.S01E05.REPACK2.1080p.mkv", 3),
        ("[Group] Title - 05 [1080p][ver. 2].mkv", 2),
        ("[Group] Title - 05 (1080p).mkv", 1),
        ("Title.S01E05.1080p.mkv", 1),
        ("[Group] Title - 12.5v2 [1080p].mkv", 2),
    ];
    let mut failures = 0;
    for (name, expected) in cases {
        let parsed = parse_file_name(name);
        if parsed.version != *expected {
            failures += 1;
            println!(
                "VERSION FAILURE {name}\n  expected: {expected}\n  actual:   {}",
                parsed.version
            );
        }
    }
    println!(
        "\n{} version names: {} passed, {failures} failed",
        cases.len(),
        cases.len() - failures
    );
    assert_eq!(failures, 0);
}

/// Batch spans: the whole span is kept, and a span of more than two is not one episode.
#[test]
fn ranges() {
    #[rustfmt::skip]
    let cases: &[(&str, Option<(u32, u32)>, Option<u32>)] = &[
        ("[Group] Title - 01-12 [1080p].mkv", Some((1, 12)), None),
        ("[Group] Title (01-12) [1080p].mkv", Some((1, 12)), None),
        ("[Group] Title [01~24][1080p].mkv", Some((1, 24)), None),
        ("[Group] Title S01E01-E12 [1080p].mkv", Some((1, 12)), None),
        ("Title 01-12.mkv", Some((1, 12)), None),
        ("[Group] Title - 05-06 [1080p].mkv", Some((5, 6)), Some(5)),
        ("[Group] Title - 12 + 13 (1080p).mkv", Some((12, 13)), Some(12)),
        ("[Group] Title EP01-EP12 [1080p].mkv", Some((1, 12)), None),
        ("Ranma 1-2 (2024) - 04.mkv", None, Some(4)),
        ("[Group] Title (2019-2021) - 04 [1080p].mkv", None, Some(4)),
    ];
    let mut failures = 0;
    for (name, range, episode) in cases {
        let parsed = parse_file_name(name);
        if parsed.range != *range || parsed.episode != *episode {
            failures += 1;
            println!(
                "RANGE FAILURE {name}\n  expected: range={range:?} episode={episode:?}\n  actual:   range={:?} episode={:?}",
                parsed.range, parsed.episode
            );
        }
    }
    println!(
        "\n{} range names: {} passed, {failures} failed",
        cases.len(),
        cases.len() - failures
    );
    assert_eq!(failures, 0);
}

struct KeyCase {
    name: &'static str,
    base: &'static str,
    season: Option<u32>,
    season_end: Option<u32>,
    year: Option<i32>,
}

const fn key(
    name: &'static str,
    base: &'static str,
    season: Option<u32>,
    season_end: Option<u32>,
    year: Option<i32>,
) -> KeyCase {
    KeyCase {
        name,
        base,
        season,
        season_end,
        year,
    }
}

/// The matcher's folder-key parsing: the season markers a show folder can carry, which the file
/// name parser does not all understand (Part, Cour, roman numerals, season spans).
#[test]
fn folder_keys() {
    #[rustfmt::skip]
    let cases: &[KeyCase] = &[
        key("Ao Ashi Season 2", "ao ashi", Some(2), None, None),
        key("Ao no Hako 2nd Season", "ao no hako", Some(2), None, None),
        key("Blue Box S2", "blue box", Some(2), None, None),
        key("Grand Blue Dreaming 3rd Season", "grand blue dreaming", Some(3), None, None),
        key("Attack on Titan Part 2", "attack on titan", Some(2), None, None),
        key("Title Cour 2", "title", Some(2), None, None),
        key("Mushoku Tensei II", "mushoku tensei", Some(2), None, None),
        key("Mushoku Tensei III", "mushoku tensei", Some(3), None, None),
        key("Shingeki no Kyojin: The Final Season", "shingeki no kyojin the final season", None, None, None),
        key("Shingeki no Kyojin: The Final Season Part 2", "shingeki no kyojin the final season", Some(2), None, None),
        key("Dandadan 2nd - 3rd STAGE", "dandadan", Some(2), Some(3), None),
        key("Uma Musume Pretty Derby 2nd & 3rd Stage", "uma musume pretty derby", Some(2), Some(3), None),
        key("Ranma1-2 (2024)", "ranma1 2", None, None, Some(2024)),
        key("86 - Eighty Six", "86 eighty six", None, None, None),
        key("Kaiju No. 8", "kaiju no 8", None, None, None),
        key("5-toubun no Hanayome", "5 toubun no hanayome", None, None, None),
        key("Spy x Family", "spy x family", None, None, None),
        key("The 100", "the 100", None, None, None),
        key("Title S02", "title", Some(2), None, None),
        key("Title Second Season", "title", Some(2), None, None),
        key("Title VI", "title", Some(6), None, None),
        key("Blue Box Season 2 Part 2", "blue box", Some(2), None, None),
    ];
    let mut failures = 0;
    for case in cases {
        let parsed = title_key(case.name);
        if parsed.base != case.base
            || parsed.season != case.season
            || parsed.season_end != case.season_end
            || parsed.year != case.year
        {
            failures += 1;
            println!(
                "KEY FAILURE {}\n  expected: base={:?} season={:?} end={:?} year={:?}\n  actual:   base={:?} season={:?} end={:?} year={:?}",
                case.name,
                case.base,
                case.season,
                case.season_end,
                case.year,
                parsed.base,
                parsed.season,
                parsed.season_end,
                parsed.year
            );
        }
    }
    // Bare season folders get a display name from their parent show.
    #[rustfmt::skip]
    let season_only: &[(&str, bool)] = &[
        ("Season 2", true),
        ("2nd Season", true),
        ("Part 2", true),
        ("II", true),
        ("Final Season", false),
        ("Ao Ashi Season 2", false),
    ];
    for (name, expected) in season_only {
        let actual = is_season_only(name);
        if actual != *expected {
            failures += 1;
            println!("SEASON-ONLY FAILURE {name}\n  expected: {expected}\n  actual:   {actual}");
        }
    }
    println!(
        "\n{} folder keys: {} passed, {failures} failed",
        cases.len() + season_only.len(),
        cases.len() + season_only.len() - failures
    );
    assert_eq!(failures, 0);
}
