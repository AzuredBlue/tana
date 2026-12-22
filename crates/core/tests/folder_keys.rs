//! The matcher's reading of folder names.

use tana_core::matcher::{is_season_only, title_key};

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
