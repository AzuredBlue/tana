//! Reading episode numbers and titles out of release file names.
//!
//! Handles the common naming styles seen in an anime folder:
//! - fansub: `[SubsPlease] Ao Ashi S2 - 05 (1080p) [6DCF3E95].mkv`
//! - scene/web: `Blue.Box.S02E05.Its.Back.1080p.NF.WEB-DL.mkv`
//! - plain: `Title Episode 5.mkv`, `Title E05.mkv`, `Title 05.mkv`

use std::path::Path;
use std::sync::LazyLock;

use regex_lite::Regex;

pub const VIDEO_EXTENSIONS: &[&str] = &[
    "mkv", "mp4", "m4v", "avi", "webm", "mov", "ts", "m2ts", "wmv", "flv", "ogm",
];

pub fn is_video(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| VIDEO_EXTENSIONS.iter().any(|v| v.eq_ignore_ascii_case(ext)))
}

#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct ParsedName {
    /// The show's name as the file spells it, cleaned of groups, tags and separators.
    pub title: String,
    pub season: Option<u32>,
    pub episode: Option<u32>,
    /// `v2` and up: a corrected release of the same episode.
    pub version: u32,
    /// Openings, endings, previews and the like: not an episode.
    pub extra: bool,
    /// The file names a span of episodes ("01-12", "S01E01-E12", "(01~24)"). A span of more than
    /// two is not one episode (`episode` is `None`); a double episode ("01-02") keeps the first.
    pub range: Option<(u32, u32)>,
}

/// Episode ranges, as in kisetsu's batch detection: groups 1 and 2 are the first and last number.
/// A bare "1-2" is left out on purpose, since "Ranma 1-2 (2024)" is a title.
static RANGES: LazyLock<[Regex; 7]> = LazyLock::new(|| {
    [
        r"(?i)\bS\d{1,2}E(\d{1,4})\s*-\s*E?(\d{1,4})\b",
        r"(?i)[\[(]\s*(?:EP?\s*)?(\d{1,4})\s*[-~]\s*(?:EP?\s*)?(\d{1,4})\s*[\])]",
        r"\b(\d{1,4})\s*~\s*(\d{1,4})\b",
        r"(?i)(?:^|\s)EP?(\d{1,4})-(?:EP?)?(\d{1,4})(?:\s|$)",
        r"(?:^|\s)(\d{2,4})-(\d{2,4})(?:\s|$)",
        r"\s-\s+(\d{1,4})-(\d{1,4})(?:\s|$)",
        r"\s-\s+(\d{1,4})\s*[+&]\s*(\d{1,4})(?:[\s\[(]|$)",
    ]
    .map(|p| Regex::new(p).unwrap())
});
/// Which of `RANGES` is a range in brackets.
const BRACKETED_RANGE: usize = 1;

static VERSION_TAG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:E\d+|\b\d+)v(\d+)\b|[\[(]v(\d+)[\])]|\b(?:ver\.?|version)\s*(\d+)\b").unwrap()
});
static REPACK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(?:REPACK|PROPER)(\d*)\b").unwrap());
/// Audio layouts ("AAC2.0", "DDP5.1"), codecs ("H.264") and frame rates: digits that are no
/// episode, removed before dots turn into spaces.
static TECH_DIGITS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b(?:ddp|dd|eac3|ac3|aac|flac|opus|dts)\s?\d\.\d\b|\b[xh]\.?26[45]\b|\b\d+(?:\.\d+)?\s?fps\b",
    )
    .unwrap()
});
/// "- 12.5": a recap between episodes, not episode 12 or 5.
static DECIMAL_EP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s-\s#?\d{1,4}\.\d\b").unwrap());

/// A range found in a name, and the name with the range cut down to its first number.
fn find_range(name: &str) -> Option<((u32, u32), String)> {
    for (index, regex) in RANGES.iter().enumerate() {
        for caps in regex.captures_iter(name) {
            let (Some(a), Some(b)) = (caps.get(1), caps.get(2)) else { continue };
            let (Ok(first), Ok(last)) = (a.as_str().parse::<u32>(), b.as_str().parse::<u32>()) else {
                continue;
            };
            // "(2019-2021)" dates a release and is no range.
            if first == 0 || first >= last || (first >= 1900 && last <= 2100) {
                continue;
            }
            let whole = caps.get(0).unwrap();
            let rewritten = if index == BRACKETED_RANGE {
                format!("{} - {} {}", &name[..whole.start()], a.as_str(), &name[whole.end()..])
            } else {
                format!("{}{}", &name[..a.end()], &name[b.end()..])
            };
            return Some(((first, last), rewritten));
        }
    }
    None
}

/// "v2", "[v2]", "ver. 2", REPACK and PROPER (2, or one more than REPACK's number); 1 if none.
fn find_version(name: &str) -> u32 {
    if let Some(v) = VERSION_TAG
        .captures(name)
        .and_then(|c| (1..=3).find_map(|i| c.get(i)))
        .and_then(|m| m.as_str().parse::<u32>().ok())
    {
        return v.max(1);
    }
    if let Some(c) = REPACK.captures(name) {
        return c[1].parse::<u32>().map_or(2, |n| n + 1);
    }
    1
}

static BRACKETS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[[^\]]*\]|\{[^}]*\}").unwrap());
static PARENS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(([^)]*)\)").unwrap());
static SXXEYY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bS(\d{1,2})[ ._-]?E(\d{1,4})(?:v(\d))?\b").unwrap()
});
static NXNN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(\d{1,2})x(\d{2,3})\b").unwrap());
static DASH_EP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\s-\s#?(\d{1,4})(?:v(\d))?(?:\s|$)").unwrap());
static WORD_EP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:\b(?:episode|episodio|ep|e)\s?\.?\s?|#)(\d{1,4})(?:v(\d))?\b").unwrap()
});
static BARE_NUM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(\d{1,4})(?:v(\d))?\b").unwrap());
static NOISE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?ix)\b(
            \d{3,4}p | \d{3,4}x\d{3,4} | [xh]\.?26[45] | hevc | avc | av1 | 10\s?bits? | 8\s?bits? |
            web(?:[ .-]?dl|[ .-]?rip)? | bd(?:rip)? | blu[ .-]?ray | dvd(?:rip)? | hdtv | remux |
            aac(?:\d\.\d)? | ddp?\s?\d\.\d | ddp | flac | opus | ac3 | eac3 | dts | dual(?:[ .-]audio)? | multi[ .-]?subs? | msubs |
            nf | amzn | cr | dsnp | hidive | adn | jpn | eng | uncensored | uncut | batch | complete
        )\b",
    )
    .unwrap()
});
static EXTRA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(nc(?:op|ed)\d*|op\d*|ed\d*|creditless|pv\d*|preview|trailer|teaser|menu\d*|cm\d*|sp\d*|special|oad|recap)\b")
        .unwrap()
});
static PROMO_OR_MENU: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?:\b(?:nc(?:op|ed)\d*|pv\d*|preview\d*|trailer\d*|teaser\d*|menu\d*|cm\d*|op\d+|ed\d+|creditless)\b|(?:^|[\s._-])(?:op|ed)\b)",
    )
    .unwrap()
});

/// Whether a file name explicitly marks itself as an opening, ending, promo, trailer or menu
/// (and therefore cannot be the main feature of a single-feature folder).
pub fn is_promo_or_menu(name: &str) -> bool {
    let stem = Path::new(name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(name);
    let stripped = BRACKETS.replace_all(stem, " ");
    PROMO_OR_MENU.is_match(&stripped)
}
static ORDINAL_END: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b\d{1,2}(?:st|nd|rd|th)\s*$").unwrap());
static SEASON_IN_TITLE:LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:S(\d{1,2})|season\s?(\d{1,2})|(\d{1,2})(?:st|nd|rd|th)\s+season)\b").unwrap()
});

/// Parses a file name (with or without extension) into title, season and episode.
pub fn parse_file_name(name: &str) -> ParsedName {
    let stem = Path::new(name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(name);

    // A range is cut down to its first number, parsed like one episode, then reported as a range.
    if let Some(((first, last), cut)) = find_range(stem) {
        let mut parsed = parse_stem(&cut, find_version(stem));
        parsed.range = Some((first, last));
        if last > first + 1 {
            parsed.episode = None;
        } else if parsed.episode.is_none() && !parsed.extra {
            parsed.episode = Some(first);
        }
        return parsed;
    }
    parse_stem(stem, find_version(stem))
}

fn parse_stem(stem: &str, version: u32) -> ParsedName {
    // Brackets hold the group, CRC and tags. Parentheses can hold a year that is part of the
    // title ("Ranma 1/2 (2024)"), so only those are kept. Digits of audio layouts and codecs go
    // first: once dots become spaces, "AAC2.0" and "H.264" would look like episode numbers.
    let had_spaces = stem.contains(' ');
    let stem = TECH_DIGITS.replace_all(stem, " ");
    let mut text = BRACKETS.replace_all(&stem, " ").into_owned();
    text = PARENS
        .replace_all(&text, |caps: &regex_lite::Captures| {
            let inner = caps[1].trim();
            if inner.len() == 4 && inner.chars().all(|c| c.is_ascii_digit()) {
                format!(" ({inner}) ")
            } else {
                " ".to_string()
            }
        })
        .into_owned();

    // Scene names separate words with dots or underscores. Dashes are kept: " - 05" matters.
    let spaced: String = if had_spaces && !text.contains('_') {
        text.clone()
    } else {
        text.replace(['.', '_'], " ")
    };
    let spaced = collapse_spaces(&spaced);

    let mut parsed = ParsedName::default();

    // Where the episode marker starts: everything before it is the title.
    let mut title_end: Option<usize> = None;

    if let Some(caps) = SXXEYY.captures(&spaced) {
        parsed.season = caps[1].parse().ok();
        parsed.episode = caps[2].parse().ok();
        parsed.version = caps.get(3).and_then(|m| m.as_str().parse().ok()).unwrap_or(1);
        title_end = Some(caps.get(0).unwrap().start());
    } else if let Some(caps) = NXNN.captures(&spaced) {
        parsed.season = caps[1].parse().ok();
        parsed.episode = caps[2].parse().ok();
        parsed.version = 1;
        title_end = Some(caps.get(0).unwrap().start());
    } else if let Some(caps) = DASH_EP.captures(&spaced) {
        parsed.episode = caps[1].parse().ok();
        parsed.version = caps.get(2).and_then(|m| m.as_str().parse().ok()).unwrap_or(1);
        title_end = Some(caps.get(0).unwrap().start());
    } else if let Some(caps) = WORD_EP.captures(&spaced) {
        parsed.episode = caps[1].parse().ok();
        parsed.version = caps.get(2).and_then(|m| m.as_str().parse().ok()).unwrap_or(1);
        title_end = Some(caps.get(0).unwrap().start());
    } else {
        // A bare number: the last one that is not a resolution, codec, year or season.
        let cleaned = NOISE.replace_all(&spaced, |caps: &regex_lite::Captures| " ".repeat(caps[0].len()));
        let mut best: Option<(usize, u32, u32)> = None;
        for caps in BARE_NUM.captures_iter(&cleaned) {
            let m = caps.get(1).unwrap();
            let before = &cleaned[..m.start()];
            // "(2024)" and "Season 2" are not episodes.
            if before.ends_with('(') {
                continue;
            }
            let lower = before.to_lowercase();
            let lower = lower.trim_end();
            // "Season 2" names the season, but in "2nd Season 04" the season is already named
            // and the number is the episode.
            let after_ordinal_season = lower
                .strip_suffix("season")
                .is_some_and(|head| ORDINAL_END.is_match(head));
            if (lower.ends_with("season") && !after_ordinal_season)
                || lower.ends_with("part")
                || lower.ends_with("cour")
                || lower.ends_with("vol")
                || lower.ends_with("vol.")
                || lower.ends_with("volume")
            {
                continue;
            }
            // A title that is only a number ("86") with nothing before it is a title.
            if before.trim().is_empty() {
                continue;
            }
            let value: u32 = match m.as_str().parse() {
                Ok(v) => v,
                Err(_) => continue,
            };
            if m.as_str().len() == 4 && (1950..=2100).contains(&value) {
                continue;
            }
            let version = caps.get(2).and_then(|v| v.as_str().parse().ok()).unwrap_or(1);
            best = Some((m.start(), value, version));
        }
        if let Some((start, value, version)) = best {
            parsed.episode = Some(value);
            parsed.version = version;
            title_end = Some(start);
        }
    }

    let raw_title = match title_end {
        Some(end) => &spaced[..end],
        None => spaced.as_str(),
    };
    let raw_title = NOISE.replace_all(raw_title, " ");
    let mut title = collapse_spaces(raw_title.trim_matches(|c: char| c == '-' || c.is_whitespace()));

    if parsed.season.is_none()
        && let Some(caps) = SEASON_IN_TITLE.captures(&title)
    {
        parsed.season = caps
            .get(1)
            .or(caps.get(2))
            .or(caps.get(3))
            .and_then(|m| m.as_str().parse().ok());
    }
    // Drop a trailing " -" left behind.
    while title.ends_with(" -") || title.ends_with('-') {
        title.pop();
        title = title.trim_end().to_string();
    }
    parsed.title = title;

    // An extra names itself right before its number ("Title NCOP 1", "Title - OVA 2") or has no
    // number at all ("Title NCED"). A title that merely contains such a word ("Happy Ending - 05")
    // stays an episode.
    let head = match title_end {
        Some(end) => &spaced[..end],
        None => spaced.as_str(),
    };
    let last_word = head
        .split(|c: char| c.is_whitespace() || c == '-')
        .rfind(|w| !w.is_empty())
        .unwrap_or("");
    let named_extra = !SXXEYY.is_match(&spaced) && EXTRA.is_match(last_word) && head.trim() != last_word;
    if named_extra || (parsed.episode.is_none() && EXTRA.is_match(&spaced)) {
        parsed.extra = true;
        parsed.episode = None;
    }
    // "- 12.5" is a recap, "S00E01" a special.
    if DECIMAL_EP.is_match(&spaced) || parsed.season == Some(0) {
        parsed.extra = true;
        parsed.episode = None;
    }
    if parsed.episode.is_some() {
        parsed.version = version;
    }
    parsed
}

fn collapse_spaces(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut last_space = true;
    for c in s.chars() {
        if c.is_whitespace() {
            if !last_space {
                out.push(' ');
            }
            last_space = true;
        } else {
            out.push(c);
            last_space = false;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ep(name: &str) -> (Option<u32>, Option<u32>, String) {
        let p = parse_file_name(name);
        (p.season, p.episode, p.title)
    }

    #[test]
    fn subsplease() {
        assert_eq!(
            ep("[SubsPlease] Ao Ashi S2 - 05 (1080p) [464C6F98].mkv"),
            (Some(2), Some(5), "Ao Ashi S2".into())
        );
        assert_eq!(
            ep("[SubsPlease] Grand Blue S3 - 12 (1080p) [68C3DEDA].mkv"),
            (Some(3), Some(12), "Grand Blue S3".into())
        );
        assert_eq!(
            ep("[SubsPlease] Sousou no Frieren - 28 (1080p) [ABCDEF12].mkv"),
            (None, Some(28), "Sousou no Frieren".into())
        );
    }

    #[test]
    fn scene() {
        assert_eq!(
            ep("Blue.Box.S02E05.Its.Back.1080p.NF.WEB-DL.DUAL.DDP5.1.H.264-VARYG.mkv"),
            (Some(2), Some(5), "Blue Box".into())
        );
        assert_eq!(
            ep("Even.the.Student.Council.Has.Its.Holes.S01E08.1080p.UNCENSORED.ADN.WEB-DL.JPN.AAC2.0.H.264.MSubs-ToonsHub.mkv"),
            (Some(1), Some(8), "Even the Student Council Has Its Holes".into())
        );
    }

    #[test]
    fn versions_and_words() {
        let p = parse_file_name("[Group] Title - 03v2 [1080p].mkv");
        assert_eq!((p.episode, p.version), (Some(3), 2));
        assert_eq!(ep("Title Episode 7.mp4").1, Some(7));
        assert_eq!(ep("Title E07 [720p].mkv").1, Some(7));
    }

    #[test]
    fn bare_numbers_skip_years_and_resolutions() {
        assert_eq!(ep("[Erai-raws] Ranma 1-2 (2024) 2nd Season 04 [1080p].mkv").1, Some(4));
        assert_eq!(ep("Ranma1-2 (2024) Season 3 - 02.mkv"), (Some(3), Some(2), "Ranma1-2 (2024) Season 3".into()));
        assert_eq!(ep("[Group] 86 - 05 [1080p].mkv"), (None, Some(5), "86".into()));
        assert_eq!(ep("Mob Psycho 100 Season 2 07 1080p.mkv").1, Some(7));
    }

    #[test]
    fn ranges_are_not_episodes() {
        for name in [
            "[Group] Title (01-12) [1080p].mkv",
            "[Group] Title - 01-12 [1080p].mkv",
            "Title 01-12.mkv",
            "Title.S01E01-E12.1080p.mkv",
            "[Group] Title [01~24].mkv",
        ] {
            let p = parse_file_name(name);
            assert_eq!(p.episode, None, "{name}");
            assert!(p.range.is_some(), "{name}");
        }
        assert_eq!(parse_file_name("[Group] Title (01-12) [1080p].mkv").title, "Title");
        assert_eq!(parse_file_name("Title.S01E01-E12.mkv").range, Some((1, 12)));
    }

    #[test]
    fn double_episode_keeps_the_first() {
        let p = parse_file_name("[Group] Title - 05-06 [1080p].mkv");
        assert_eq!((p.episode, p.range), (Some(5), Some((5, 6))));
        let p = parse_file_name("[Group] Title - 12 + 13 (1080p).mkv");
        assert_eq!((p.episode, p.range), (Some(12), Some((12, 13))));
    }

    #[test]
    fn titles_with_numbers_are_not_ranges() {
        // "1-2" is part of the title, and a year pair dates the release.
        let p = parse_file_name("Ranma 1-2 (2024) - 04.mkv");
        assert_eq!((p.episode, p.range), (Some(4), None));
        let p = parse_file_name("[Group] Title (2019-2021) - 04 [1080p].mkv");
        assert_eq!((p.episode, p.range), (Some(4), None));
        let p = parse_file_name("Ranma.1-2.2024.S03E01.Training.Meals.1080p.mkv");
        assert_eq!((p.season, p.episode, p.range), (Some(3), Some(1), None));
    }

    #[test]
    fn versions() {
        let v = |n: &str| parse_file_name(n).version;
        assert_eq!(v("[Group] Title - 05v3 [1080p].mkv"), 3);
        assert_eq!(v("[Group] Title - 05 [v2][1080p].mkv"), 2);
        assert_eq!(v("Title.S01E05.REPACK.1080p.mkv"), 2);
        assert_eq!(v("Title.S01E05.PROPER.1080p.mkv"), 2);
        assert_eq!(v("Title.S01E05.REPACK2.1080p.mkv"), 3);
        assert_eq!(v("Title.S01E05v2.1080p.mkv"), 2);
        assert_eq!(v("[Group] Title - 05 (1080p).mkv"), 1);
    }

    #[test]
    fn tech_digits_are_not_episodes() {
        // Dots become spaces, so "H.264" and "AAC2.0" must go first.
        assert_eq!(ep("Title 05 1080p WEB-DL AAC2.0 H.264-GRP.mkv").1, Some(5));
        assert_eq!(ep("Title.05.1080p.WEB-DL.DDP5.1.H.264-GRP.mkv").1, Some(5));
        assert_eq!(ep("[Group] Title 05 [1080p 23.976fps].mkv").1, Some(5));
    }

    #[test]
    fn other_numbers() {
        // Season, part, cour and volume name something bigger than an episode.
        assert_eq!(ep("Title Part 2 1080p.mkv").1, None);
        assert_eq!(ep("Title Vol. 3 1080p.mkv").1, None);
        assert_eq!(ep("Title Volume 3.mkv").1, None);
        assert_eq!(ep("Title Cour 2 - 05.mkv").1, Some(5));
        // A marker makes it an episode.
        assert_eq!(ep("Title #05.mkv").1, Some(5));
        assert_eq!(ep("[Group] Title - 12 END (1080p).mkv").1, Some(12));
        // Recaps between episodes and season 0 are extras.
        let p = parse_file_name("[Group] Title - 12.5 (1080p).mkv");
        assert!(p.extra && p.episode.is_none());
        assert!(parse_file_name("Title.S00E01.Special.mkv").extra);
    }

    /// Every real file in a real library is one numbered episode, in order within a folder.
    /// Run with `TANA_TEST_LIBRARY=<anime dir> cargo test -p tana-core -- --ignored real_files`.
    #[test]
    #[ignore]
    fn real_files() {
        let root = std::path::PathBuf::from(
            std::env::var_os("TANA_TEST_LIBRARY").expect("set TANA_TEST_LIBRARY to an anime folder"),
        );
        let mut seen = 0;
        // Skip loose files at the top (Windows leaves a desktop.ini there).
        for dir in std::fs::read_dir(root).unwrap().flatten().filter(|d| d.path().is_dir()) {
            let mut last = 0;
            let mut names: Vec<_> = std::fs::read_dir(dir.path())
                .unwrap()
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| is_video(Path::new(n)))
                .collect();
            names.sort();
            for name in names {
                let p = parse_file_name(&name);
                let e = p.episode.unwrap_or_else(|| panic!("no episode in {name}"));
                assert!(!p.extra && p.range.is_none(), "{name}");
                assert!(e > last, "{name}: {e} after {last}");
                last = e;
                seen += 1;
            }
        }
        assert!(seen > 0);
    }

    #[test]
    fn extras() {
        assert!(parse_file_name("[Group] Title - NCOP1 [1080p].mkv").extra);
        assert!(parse_file_name("[Group] Title NCED.mkv").extra);
        assert!(!parse_file_name("[SubsPlease] Title - 05 (1080p).mkv").extra);

        let ova_ep = parse_file_name("[Group] Slime OVA - 01 [1080p].mkv");
        assert!(!ova_ep.extra);
        assert_eq!(ova_ep.episode, Some(1));

        assert!(!parse_file_name("Re:Zero - Memory Snow OVA.mkv").extra);
        assert!(!parse_file_name("Happy Ending.mkv").extra);
        let happy_ep = parse_file_name("Happy Ending - 05.mkv");
        assert!(!happy_ep.extra);
        assert_eq!(happy_ep.episode, Some(5));
    }
}
