//! The matcher's reading of folder names.

use tana_core::matcher::{is_season_only, title_key};

/// The matcher's folder-key parsing: the season markers a show folder can carry, which the file
/// name parser does not all understand (Part, Cour, roman numerals, season spans).
#[test]
fn folder_keys() {
    type Row = (&'static str, &'static str, Option<u32>, Option<u32>, Option<i32>);
    #[rustfmt::skip]
    let cases: &[Row] = &[
        ("Ao Ashi Season 2", "ao ashi", Some(2), None, None),
        ("Ao no Hako 2nd Season", "ao no hako", Some(2), None, None),
        ("Blue Box S2", "blue box", Some(2), None, None),
        ("Grand Blue Dreaming 3rd Season", "grand blue dreaming", Some(3), None, None),
        ("Attack on Titan Part 2", "attack on titan", Some(2), None, None),
        ("Title Cour 2", "title", Some(2), None, None),
        ("Mushoku Tensei II", "mushoku tensei", Some(2), None, None),
        ("Mushoku Tensei III", "mushoku tensei", Some(3), None, None),
        ("Shingeki no Kyojin: The Final Season", "shingeki no kyojin the final season", None, None, None),
        ("Shingeki no Kyojin: The Final Season Part 2", "shingeki no kyojin the final season", Some(2), None, None),
        ("Dandadan 2nd - 3rd STAGE", "dandadan", Some(2), Some(3), None),
        ("Uma Musume Pretty Derby 2nd & 3rd Stage", "uma musume pretty derby", Some(2), Some(3), None),
        ("Ranma1-2 (2024)", "ranma1 2", None, None, Some(2024)),
        ("86 - Eighty Six", "86 eighty six", None, None, None),
        ("Kaiju No. 8", "kaiju no 8", None, None, None),
        ("5-toubun no Hanayome", "5 toubun no hanayome", None, None, None),
        ("Spy x Family", "spy x family", None, None, None),
        ("The 100", "the 100", None, None, None),
        ("Title S02", "title", Some(2), None, None),
        ("Title Second Season", "title", Some(2), None, None),
        ("Title VI", "title", Some(6), None, None),
        ("Blue Box Season 2 Part 2", "blue box", Some(2), None, None),
    ];
    for &(name, base, season, season_end, year) in cases {
        let k = title_key(name);
        assert_eq!((k.base.as_str(), k.season, k.season_end, k.year), (base, season, season_end, year), "{name}");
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
    for &(name, expected) in season_only {
        assert_eq!(is_season_only(name), expected, "{name}");
    }
}
