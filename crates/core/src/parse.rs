//! Reading episode numbers and titles out of release file names.
//!
//! Handles the common naming styles seen in an anime folder:
//! - fansub: `[SubsPlease] Ao Ashi S2 - 05 (1080p) [6DCF3E95].mkv`
//! - scene/web: `Blue.Box.S02E05.Its.Back.1080p.NF.WEB-DL.mkv`
//! - plain: `Title Episode 5.mkv`, `Title E05.mkv`, `Title 05.mkv`

use std::borrow::Cow;
use std::path::Path;

use crate::pattern::Pattern;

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
    /// The number of a season-0 file ("S00E02"): an extra beside a show's episodes, but the
    /// episode itself in a folder that holds nothing else (an OVA released as "S00E01..03").
    #[serde(default)]
    pub special: Option<u32>,
}

// Running a pattern costs far more than looking at the bytes of a short name, so most patterns are
// behind one of these. Each is true for every name its pattern could match. Like the patterns,
// they take digits, spaces, word boundaries and letter case as ASCII.

/// A space as `\s` sees it.
fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t'..=b'\r')
}

/// `needle` in any letter case.
pub(crate) fn contains_ignore_case(s: &str, needle: &str) -> bool {
    let first = needle.as_bytes()[0].to_ascii_lowercase();
    // The first letter alone rules out nearly every place.
    s.as_bytes().windows(needle.len()).any(|w| w[0].to_ascii_lowercase() == first && w.eq_ignore_ascii_case(needle.as_bytes()))
}

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// The words as `\b` bounds them, each with everything from its start on.
fn words(s: &str) -> impl Iterator<Item = (&[u8], &[u8])> {
    let bytes = s.as_bytes();
    (0..bytes.len())
        .filter(move |&i| is_word_byte(bytes[i]) && (i == 0 || !is_word_byte(bytes[i - 1])))
        .map(move |i| {
            let rest = &bytes[i..];
            let len = rest.iter().position(|&b| !is_word_byte(b)).unwrap_or(rest.len());
            (&rest[..len], rest)
        })
}

fn starts_with_ignore_case(word: &[u8], prefix: &str) -> bool {
    word.get(..prefix.len()).is_some_and(|head| head.eq_ignore_ascii_case(prefix.as_bytes()))
}

/// How release tags start, in lower case.
const TAG_PREFIXES: &[&str] = &[
    "aac", "ac3", "adn", "amzn", "av1", "avc", "batch", "bd", "blu", "complete", "cr", "dd", "dsnp", "dts",
    "dual", "dvd", "eac3", "eng", "flac", "h26", "hdtv", "hevc", "hi10", "hidive", "jpn", "lpcm", "msubs",
    "multi", "nf", "opus", "proper", "remux", "repack", "truehd", "uhd", "uncensored", "uncut", "web", "x26",
];

/// For each byte that may follow a first letter, one bit per first letter: the pairs
/// [`TAG_PREFIXES`] start with. Few words of a title start with one of them.
const TAG_PAIRS: [u32; 128] = {
    let mut pairs = [0; 128];
    let mut i = 0;
    while i < TAG_PREFIXES.len() {
        let prefix = TAG_PREFIXES[i].as_bytes();
        pairs[prefix[1] as usize] |= 1 << (prefix[0] - b'a');
        i += 1;
    }
    pairs
};

fn starts_like_a_tag(word: &[u8]) -> bool {
    let &[a, b, ..] = word else { return false };
    let first = a.to_ascii_lowercase().wrapping_sub(b'a');
    first < 26
        && TAG_PAIRS.get(b.to_ascii_lowercase() as usize).is_some_and(|firsts| firsts >> first & 1 == 1)
        && TAG_PREFIXES.iter().any(|p| starts_with_ignore_case(word, p))
}

/// Whether a release tag (a resolution, codec, source or the like) may be in `s`: what the noise
/// patterns here and in the title keys need.
pub(crate) fn may_have_release_tag(s: &str) -> bool {
    let mut after_number = false;
    words(s).any(|(word, rest)| {
        // "10 bits": the number and its unit are two words.
        let unit = after_number && starts_with_ignore_case(word, "bit");
        let digits = word.iter().take_while(|b| b.is_ascii_digit()).count();
        after_number = digits > 0 && digits == word.len();
        unit || if digits > 0 {
            // "1080p", "1920x1080", "10bit", "4k".
            word.get(digits).is_some_and(|b| matches!(b.to_ascii_lowercase(), b'p' | b'x' | b'b' | b'k'))
        } else if matches!(word, [b'x' | b'X' | b'h' | b'H']) {
            rest[1..].starts_with(b".26")
        } else {
            starts_like_a_tag(word)
        }
    })
}

/// Whether `s` can end in a scene group: "-GROUP" after the last dash.
pub(crate) fn may_have_scene_group(s: &str) -> bool {
    let end = s.trim_end_matches(|c: char| c.is_ascii() && is_space(c as u8));
    let head = end.trim_end_matches(|c: char| c.is_ascii_alphanumeric());
    head.len() < end.len() && head.ends_with('-')
}

/// Whether `s` ends in a roman season number ("II" to "VI"), bar spaces and dashes.
fn has_roman_tail(s: &str) -> bool {
    let end = s.trim_end_matches(|c: char| c.is_ascii() && (c == '-' || is_space(c as u8)));
    let tail = end.bytes().rev().take_while(|&b| is_word_byte(b)).count();
    let word = &end.as_bytes()[end.len() - tail..];
    ["ii", "iii", "iv", "v", "vi"].iter().any(|r| word.eq_ignore_ascii_case(r.as_bytes()))
}

/// How many ordinals such as "2nd" are in `s`.
pub(crate) fn ordinals(s: &str) -> usize {
    let ordinal = |w: &&[u8]| w[0].is_ascii_digit() && ["st", "nd", "rd", "th"].iter().any(|o| w[1..].eq_ignore_ascii_case(o.as_bytes()));
    s.as_bytes().windows(3).filter(ordinal).count()
}

/// Whether a season number may be in `s`: a digit after "S", "Season", "Stage", "Part", "Pt." and
/// the like, an ordinal ("2nd"), or a roman number at the end.
pub(crate) fn may_name_season(s: &str) -> bool {
    let bytes = s.as_bytes();
    has_roman_tail(s)
        || ordinals(s) > 0
        || (0..bytes.len()).filter(|&i| bytes[i].is_ascii_digit()).any(|i| {
            let end = bytes[..i].iter().rposition(|&b| !is_space(b)).map_or(0, |at| at + 1);
            let before = bytes[..end].strip_suffix(b".").unwrap_or(&bytes[..end]);
            let start = before.iter().rposition(|&b| !is_word_byte(b)).map_or(0, |at| at + 1);
            ["s", "season", "saison", "temporada", "staffel", "stage", "part", "cour", "pt"]
                .iter()
                .any(|marker| before[start..].eq_ignore_ascii_case(marker.as_bytes()))
        })
}

/// Every "[...]" and "{...}" turned into a space.
pub(crate) fn without_brackets(s: &str) -> Cow<'_, str> {
    let mut out = String::new();
    let (mut copied, mut from) = (0, 0);
    while let Some(at) = s[from..].find(['[', '{']).map(|at| from + at) {
        let close = if s.as_bytes()[at] == b'[' { ']' } else { '}' };
        match s[at + 1..].find(close) {
            Some(len) => {
                out.push_str(&s[copied..at]);
                out.push(' ');
                copied = at + len + 2;
                from = copied;
            }
            None => from = at + 1,
        }
    }
    if copied == 0 {
        return Cow::Borrowed(s);
    }
    out.push_str(&s[copied..]);
    Cow::Owned(out)
}

static BRACKETS: Pattern = Pattern::new(r"\[[^\]]*\]|\{[^}]*\}");

static PROMO_OR_MENU: Pattern = Pattern::new(
    r"(?i)(?:\b(?:nc(?:op|ed)\d*|pv\d*|preview\d*|trailer\d*|teaser\d*|menu\d*|cm\d*|op\d+|ed\d+|creditless)\b|(?:^|[\s._-])(?:op|ed)\b)",
);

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

/// The season a show folder or file name names, on top of "S2" and "Season 2": "2nd - 3rd STAGE",
/// "Part 2", "Cour 2", "Mushoku Tensei II".
static SEASON_IN_TITLE: Pattern = Pattern::new(
    r"(?ix)
        \b(?:s|season\s?|temporada\s?|staffel\s?)(\d{1,2})\b
      | \b(\d{1,2})(?:st|nd|rd|th)\s*(?:[-–&+]|and|to)\s*(\d{1,2})(?:st|nd|rd|th)\s+(?:season|stage|part|cour)s?\b
      | \b(?:part|cour|pt\.?)\s*(\d{1,2})\b
      | \b(\d{1,2})(?:st|nd|rd|th)\s+(?:season|stage|part|cour)\b
      | \b(ii|iii|iv|v|vi)[\s\-]*$",
);

/// An OVA numbered on from the series ("Episode 24 OVA Another World", "- 03 OAD"), or an OAD: no
/// episode of the show it sits beside.
static OVA_BESIDE_SERIES: Pattern = Pattern::new(
    r"(?i)(?:\b(?:episode|episodio|ep|e)|\s-)[\s._]*#?\d{1,4}(?:v\d)?[\s._]+(?:ova|oad)\d?\b|\boad\b",
);

fn roman_num(s: &str) -> Option<u32> {
    Some(match s.to_ascii_lowercase().as_str() {
        "ii" | "second" => 2,
        "iii" | "third" => 3,
        "iv" | "fourth" => 4,
        "v" | "fifth" => 5,
        "vi" | "sixth" => 6,
        _ => return None,
    })
}

fn season_in(text: &str) -> Option<u32> {
    if !may_name_season(text) {
        return None;
    }
    let caps = SEASON_IN_TITLE.captures(text)?;
    (1..=5)
        .find_map(|i| caps.get(i).and_then(|m| m.as_str().parse().ok()))
        .or_else(|| caps.get(6).and_then(|m| roman_num(m.as_str())))
}

/// Parses a file name (with or without extension) into title, season and episode.
///
/// [`nafuda`] reads the name; this says what it means for a folder of episodes.
pub fn parse_file_name(name: &str) -> ParsedName {
    let read = nafuda::parse_release(name);
    let title = read.name.unwrap_or_default();
    // Parts, cours and stages count as seasons here.
    let season = read.season.or(read.part).or_else(|| season_in(&title));
    let extra = read.skip.is_some()
        || read.format == Some(nafuda::Format::Special)
        || (read.format == Some(nafuda::Format::Ova) && OVA_BESIDE_SERIES.is_match(name));
    let range = read.first_episode.zip(read.episode);
    let episode = match range {
        _ if extra => None,
        Some((first, last)) => (last == first + 1).then_some(first),
        None => read.episode,
    };
    ParsedName {
        title,
        season,
        episode,
        version: read.version.unwrap_or(u32::from(episode.is_some())),
        extra,
        range,
        special: read.episode.filter(|_| season == Some(0)),
    }
}

/// Names strung together at random from the pieces the patterns look for, to check their gates.
#[cfg(test)]
pub(crate) fn random_names() -> impl Iterator<Item = String> {
    const PIECES: &[&str] = &[
        " ", " ", " ", " ", "-", "-", ".", ".", "_", "[", "]", "{", "}", "(", ")", "~", "+", "&", "#", "\t", "0", "1", "2", "5", "9",
        "10", "26", "264", "05", "1080", "2024", "E", "e", "S", "s", "v", "V", "x", "h", "p", "P", "k", "ep", "EP", "Episode",
        "episodio", "Season", "saison", "Temporada", "Staffel", "stage", "Part", "cour", "pt", "st", "nd", "rd", "th", "and",
        "to", "bit", "bits", "fps", "ver", "version", "repack", "PROPER", "ii", "III", "iv", "v", "vi", "second", "第", "期",
        "a", "b", "é", "web", "dl", "BD", "Blu", "ray", "hevc", "av1", "AAC", "DDP", "dd", "dts", "hd", "ma", "flac", "opus",
        "hi10", "dual", "audio", "multi", "subs", "jpn", "cr", "nf", "uhd", "remux", "OVA", "oad", "ona", "NC", "op", "ed",
        "pv", "menu", "cm", "sp", "special", "recap", "preview", "trailer", "teaser", "creditless", "GRP",
        // Whole markers, which single pieces seldom line up into.
        " - ", " - 05", " - 1-2 ", " 01~12 ", "(01-12)", " [2024] ", "(2024)", "2019", "S01E05", "S01E01E02", "1x05", "12.5",
        "2.0", " 5 + 6 ", "AAC2.0", "H.264", "x264-GRP", "23.976fps", "10-bit", "1080p", " 2nd Season", " 05v2 ", " 01-12 ", " E01-E12 ", "-E12 ", "S01E05-E12", " 2nd & 3rd STAGE",
    ];
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let mut next = move |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % below as u64) as usize
    };
    (0..60_000).map(move |_| (0..1 + next(12)).map(|_| PIECES[next(PIECES.len())]).collect())
}

#[cfg(test)]
mod tests {
    use super::*;


    #[test]
    fn a_gate_never_hides_a_match() {
        type Gate = fn(&str) -> bool;
        let gates: [(&Pattern, Gate); 1] = [(&SEASON_IN_TITLE, may_name_season)];
        let mut matched = 0;
        for name in random_names() {
            for (pattern, gate) in gates {
                if pattern.is_match(&name) {
                    assert!(gate(&name), "{} in {name:?}", pattern.get().as_str());
                    matched += 1;
                }
            }
            assert_eq!(without_brackets(&name), BRACKETS.replace_all(&name, " "), "{name:?}");
        }
        assert!(matched > 0);
    }

    // How names are read is tested in nafuda; these are tana's own rules on top.

    fn read(name: &str) -> (String, Option<u32>, Option<u32>, bool) {
        let p = parse_file_name(name);
        (p.title, p.season, p.episode, p.extra)
    }

    #[test]
    fn the_title_keeps_its_season() {
        assert_eq!(read("[SubsPlease] Ao Ashi S2 - 05v2 (1080p).mkv"), ("Ao Ashi S2".into(), Some(2), Some(5), false));
        assert_eq!(read("Ranma 1-2 (2024) 2nd Season 04.mkv"), ("Ranma 1-2 (2024) 2nd Season".into(), Some(2), Some(4), false));
        assert_eq!(read("Blue.Box.S02E05.1080p.NF.WEB-DL.mkv"), ("Blue Box".into(), Some(2), Some(5), false));
    }

    #[test]
    fn parts_cours_and_stages_are_seasons() {
        for name in ["Title Part 2 - 05.mkv", "Title Cour 2 - 05.mkv", "Title 2nd - 3rd STAGE - 05.mkv", "Title II - 05.mkv"] {
            assert_eq!((read(name).1, read(name).2), (Some(2), Some(5)), "{name}");
        }
        assert_eq!(read("Title Season 3 Part 2 - 05.mkv").1, Some(3));
    }

    #[test]
    fn a_range_is_no_episode_and_a_double_one_is_its_first() {
        let p = parse_file_name("[Group] Title - 01-12v2 [1080p].mkv");
        assert_eq!((p.range, p.episode, p.version), (Some((1, 12)), None, 2));
        let p = parse_file_name("[Group] Title - 05-06 [1080p].mkv");
        assert_eq!((p.range, p.episode, p.version), (Some((5, 6)), Some(5), 1));
    }

    #[test]
    fn extras_have_no_episode() {
        for name in ["Title - NCOP1.mkv", "Title - 12.5.mkv", "Title Special - 01.mkv", "Title OAD - 03.mkv", "Clannad.Episode.24.OVA.Another.World.1080p.mkv"] {
            assert_eq!((read(name).2, read(name).3), (None, true), "{name}");
        }
        // A folder can hold nothing but OVAs, so theirs count.
        assert_eq!(read("Title OVA - 01.mkv"), ("Title".into(), None, Some(1), false));
        assert_eq!(read("Title - Memory Snow OVA.mkv"), ("Title - Memory Snow".into(), None, None, false));
    }

    #[test]
    fn season_zero_keeps_its_number_for_folders_of_specials() {
        let p = parse_file_name("[Group] Title - S00E02 (BD 1080p).mkv");
        assert_eq!((p.extra, p.episode, p.special), (true, None, Some(2)));
    }

    /// Every real file in a real library is a numbered episode, in order within its folder, or a
    /// film: a folder with numbered episodes has at most two unnumbered videos (a film and
    /// an extra), and a folder of films (the library root, `Movies`) any number. Season 0 specials are skipped. Run with
    /// `TANA_TEST_LIBRARY=<anime dir> cargo test -p tana-core -- --ignored real_files`.
    #[test]
    #[ignore]
    fn real_files() {
        fn check(dir: &Path, seen: &mut usize, depth: usize) {
            let (mut last, mut unnumbered) = (0, 0);
            let mut names = Vec::new();
            let mut subdirs = Vec::new();
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if entry.path().is_dir() {
                    subdirs.push(entry.path());
                } else if is_video(Path::new(&name)) {
                    names.push(name);
                }
            }
            names.sort();
            // A folder of films (nothing numbered) may hold any number of them.
            let any_numbered = names.iter().any(|n| parse_file_name(n).episode.is_some());
            for name in names {
                let p = parse_file_name(&name);
                *seen += 1;
                if p.special.is_some() {
                    continue;
                }
                let Some(e) = p.episode else {
                    unnumbered += 1;
                    assert!(!any_numbered || unnumbered <= 2, "{}: no episode in {name}", dir.display());
                    continue;
                };
                assert!(!p.extra && p.range.is_none(), "{name}");
                assert!(e > last, "{name}: {e} after {last}");
                last = e;
            }
            if depth < 3 {
                for sub in subdirs {
                    check(&sub, seen, depth + 1);
                }
            }
        }
        let root = std::path::PathBuf::from(
            std::env::var_os("TANA_TEST_LIBRARY").expect("set TANA_TEST_LIBRARY to an anime folder"),
        );
        let mut seen = 0;
        check(&root, &mut seen, 0);
        assert!(seen > 0);
    }

}
