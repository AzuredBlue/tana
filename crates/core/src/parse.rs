//! Reading episode numbers and titles out of release file names.
//!
//! Handles the common naming styles seen in an anime folder:
//! - fansub: `[SubsPlease] Ao Ashi S2 - 05 (1080p) [6DCF3E95].mkv`
//! - scene/web: `Blue.Box.S02E05.Its.Back.1080p.NF.WEB-DL.mkv`
//! - plain: `Title Episode 5.mkv`, `Title E05.mkv`, `Title 05.mkv`

use std::borrow::Cow;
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

/// A digit, a dot and a digit ("12.5", "5.1").
fn has_decimal(s: &str) -> bool {
    s.as_bytes().windows(3).any(|w| w[1] == b'.' && w[0].is_ascii_digit() && w[2].is_ascii_digit())
}

/// `needle` in any letter case.
pub(crate) fn contains_ignore_case(s: &str, needle: &str) -> bool {
    s.as_bytes().windows(needle.len()).any(|w| w.eq_ignore_ascii_case(needle.as_bytes()))
}

/// `letter` in either case right before a digit ("S2", "v2").
fn has_letter_digit(s: &str, letter: u8) -> bool {
    s.as_bytes().windows(2).any(|w| w[0].eq_ignore_ascii_case(&letter) && w[1].is_ascii_digit())
}

/// " - 5" or " - #5".
fn has_dash_number(s: &str) -> bool {
    s.as_bytes().windows(4).any(|w| is_space(w[0]) && w[1] == b'-' && is_space(w[2]) && (w[3] == b'#' || w[3].is_ascii_digit()))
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

fn has_word_starting(s: &str, prefixes: &[&str]) -> bool {
    words(s).any(|(word, _)| prefixes.iter().any(|p| starts_with_ignore_case(word, p)))
}

/// Whether a release tag (a resolution, codec, source or the like) may be in `s`: what the noise
/// patterns here and in the title keys need.
pub(crate) fn may_have_release_tag(s: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "aac", "ac3", "adn", "amzn", "av1", "avc", "batch", "bd", "blu", "complete", "cr", "dd", "dsnp", "dts",
        "dual", "dvd", "eac3", "eng", "flac", "h26", "hdtv", "hevc", "hi10", "hidive", "jpn", "lpcm", "msubs",
        "multi", "nf", "opus", "proper", "remux", "repack", "truehd", "uhd", "uncensored", "uncut", "web", "x26",
    ];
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
            PREFIXES.iter().any(|p| starts_with_ignore_case(word, p))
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

/// Two digit runs joined by one of `separators`, with or without spaces and an "E" or "EP" before
/// the second ("01-12", "E01 - E12").
fn has_span(s: &str, separators: &[u8]) -> bool {
    let bytes = s.as_bytes();
    let skip = |from: usize, skipped: fn(u8) -> bool| from + bytes[from..].iter().take_while(|&&b| skipped(b)).count();
    (0..bytes.len()).filter(|&i| separators.contains(&bytes[i])).any(|i| {
        let after = skip(skip(skip(i + 1, is_space), |b| matches!(b, b'e' | b'E' | b'p' | b'P')), is_space);
        bytes.get(after).is_some_and(u8::is_ascii_digit)
            && bytes[..i].iter().rfind(|&&b| !is_space(b)).is_some_and(u8::is_ascii_digit)
    })
}

/// What the pattern `RANGES[index]` needs.
fn may_hold_range(index: usize, name: &str) -> bool {
    match index {
        1 => name.contains(['[', '(']) && has_span(name, b"-~"),
        2 => has_span(name, b"~"),
        6 => has_span(name, b"+&"),
        7 => episode_letters(name) >= 2,
        _ => has_span(name, b"-"),
    }
}

fn may_have_version(name: &str) -> bool {
    has_letter_digit(name, b'v') || contains_ignore_case(name, "ver")
}

fn may_be_repack(name: &str) -> bool {
    contains_ignore_case(name, "repack") || contains_ignore_case(name, "proper")
}

fn may_have_tech_digits(s: &str) -> bool {
    has_decimal(s) || s.contains("26") || contains_ignore_case(s, "fps") || contains_ignore_case(s, "bit")
}

/// A digit, "x", digit ("1x05").
fn has_cross(s: &str) -> bool {
    s.as_bytes().windows(3).any(|w| w[1].eq_ignore_ascii_case(&b'x') && w[0].is_ascii_digit() && w[2].is_ascii_digit())
}

/// Whether a number follows the end of "episode", "ep", "e" or "episodio", with at most a space, a
/// dot and a space between.
fn may_mark_episode(s: &str) -> bool {
    let bytes = s.as_bytes();
    (1..bytes.len()).filter(|&i| bytes[i].is_ascii_digit()).any(|i| {
        let mut head = &bytes[..i];
        for skipped in [is_space as fn(u8) -> bool, |b| b == b'.', is_space] {
            if let Some((_, rest)) = head.split_last().filter(|&(&b, _)| skipped(b)) {
                head = rest;
            }
        }
        head.last().is_some_and(|b| matches!(b.to_ascii_lowercase(), b'e' | b'p' | b'o'))
    })
}

const EXTRA_WORDS: &[&str] = &["nc", "op", "ed", "creditless", "pv", "preview", "trailer", "teaser", "menu", "cm", "sp", "oad", "recap"];
const OVA_WORDS: &[&str] = &["ova", "oad", "ona"];

/// How many times an "E" stands between two digits ("S01E01E02" has two).
fn episode_letters(s: &str) -> usize {
    s.as_bytes().windows(3).filter(|w| w[1].eq_ignore_ascii_case(&b'e') && w[0].is_ascii_digit() && w[2].is_ascii_digit()).count()
}

/// An ordinal such as "2nd".
pub(crate) fn has_ordinal(s: &str) -> bool {
    s.as_bytes().windows(3).any(|w| w[0].is_ascii_digit() && ["st", "nd", "rd", "th"].iter().any(|o| w[1..].eq_ignore_ascii_case(o.as_bytes())))
}

/// Whether a season number may be in `s`: a digit after the last letter of "S", "Season",
/// "Stage", "Part", "Pt." and the like, an ordinal ("2nd"), or a roman number at the end.
pub(crate) fn may_name_season(s: &str) -> bool {
    let bytes = s.as_bytes();
    has_roman_tail(s)
        || has_ordinal(s)
        || (0..bytes.len()).filter(|&i| bytes[i].is_ascii_digit()).any(|i| {
            let marker = bytes[..i].iter().rfind(|&&b| !is_space(b));
            marker.is_some_and(|b| matches!(b.to_ascii_lowercase(), b's' | b'n' | b'a' | b'l' | b'e' | b't' | b'r' | b'.'))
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

/// Episode ranges, as in kisetsu's batch detection: groups 1 and 2 are the first and last number.
/// A bare "1-2" is left out on purpose, since "Ranma 1-2 (2024)" is a title.
static RANGES: LazyLock<[Regex; 8]> = LazyLock::new(|| {
    [
        // "S01E01-E12" and "S01E01-12", but not "S01E05 - 100 Years Later" (an episode title).
        r"(?i)\bS\d{1,2}E(\d{1,4})(?:\s*-\s*E|-)(\d{1,4})\b",
        r"(?i)[\[(]\s*(?:EP?\s*)?(\d{1,4})\s*[-~]\s*(?:EP?\s*)?(\d{1,4})\s*[\])]",
        r"\b(\d{1,4})\s*~\s*(\d{1,4})\b",
        r"(?i)(?:^|\s)EP?(\d{1,4})-(?:EP?)?(\d{1,4})(?:\s|$)",
        r"(?i)(?:^|\s)(\d{2,4})-(\d{2,4})(?:v\d)?(?:\s|$)",
        r"(?i)\s-\s+(\d{1,4})-(\d{1,4})(?:v\d)?(?:\s|$)",
        r"\s-\s+(\d{1,4})\s*[+&]\s*(\d{1,4})(?:[\s\[(]|$)",
        // "S01E01E02": two episodes in one file, no separator.
        r"(?i)\bS\d{1,2}E(\d{1,4})E(\d{1,4})\b",
    ]
    .map(|p| Regex::new(p).unwrap())
});
/// Which of `RANGES` is a range in brackets.
const BRACKETED_RANGE: usize = 1;
/// The " - 05-06" forms, where another number after the span means the span is part of the title
/// ("Ranma - 1-2 - 05").
const DASH_RANGES: [usize; 2] = [4, 5];

static VERSION_TAG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?:E\d+|\b\d+)[ ._-]?v(\d+)\b|[\[(]v(\d+)[\])]|\b(?:ver\.?|version)\s*(\d+)\b",
    )
    .unwrap()
});
static REPACK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(?:REPACK|PROPER)(\d*)\b").unwrap());
/// Audio layouts ("AAC2.0", "DD+ 5.1", "DTS-HD MA 5.1") codecs ("H.264") and frame rates: digits
/// that are no episode, removed before dots turn into spaces.
static TECH_DIGITS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?ix)\b(?:
            (?:ddp?|dd\+|eac3|ac3|aac|flac|opus|truehd|lpcm|pcm|dts(?:-hd)?(?:\s*ma)?|audio)\s*\d\.\d
          | [xh]\.?26[45]
          | \d+(?:\.\d+)?\s?fps
          | \d{1,2}\s?-?bits?
        )\b",
    )
    .unwrap()
});
/// "12.5": a recap between episodes (one decimal), kept as 12 so the title is read normally and
/// the file is marked an extra later. "2.22" (a film's numbering) has two decimals and is a title.
static DECIMAL_RECAP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(\d{1,4})\.(\d)(?:v\d+)?\b").unwrap());
/// A title that opens with a decimal ("2.5 Jigen no Ririsa"), after any `[group]` tags.
static LEADING_DECIMAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:\s*\[[^\]]*\])*\s*\d{1,4}\.\d(?:[\s._]+[A-Za-z])").unwrap()
});
/// " - 1000 Years Later": a dash segment that opens a subtitle with a number.
static NUMBERED_SUBTITLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\s-\s\d{1,4}(?:v\d)?\s+[a-z]").unwrap());

/// A range found in a name, and the name with the range cut down to its first number.
fn find_range(name: &str) -> Option<((u32, u32), String)> {
    for (index, regex) in RANGES.iter().enumerate() {
        // Most names have no two numbers joined, and skip all eight.
        if !may_hold_range(index, name) {
            continue;
        }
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
            // "Ranma - 1-2 - 05": a number after the span is the episode, and "1-2" a title.
            // Parenthesised tags hold digits too (" - 01-24 (BD 1080p)").
            if DASH_RANGES.contains(&index) {
                let after = without_brackets(&name[whole.end()..]);
                let after = PARENS.replace_all(&after, " ");
                if after.chars().any(|c| c.is_ascii_digit()) {
                    continue;
                }
            }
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
    if may_have_version(name) && let Some(v) = VERSION_TAG
        .captures(name)
        .and_then(|c| (1..=3).find_map(|i| c.get(i)))
        .and_then(|m| m.as_str().parse::<u32>().ok())
    {
        return v.max(1);
    }
    if may_be_repack(name) && let Some(c) = REPACK.captures(name) {
        return c[1].parse::<u32>().map_or(2, |n| n + 1);
    }
    1
}

static BRACKETS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[[^\]]*\]|\{[^}]*\}").unwrap());
/// A bracket tag that is an episode number: "05", "05v2", "Ep.5", "EP 05".
static BRACKET_EPISODE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(?:ep?\.?\s*)?(\d{1,4})(?:v(\d))?$").unwrap());
static PARENS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(([^)]*)\)").unwrap());
static SXXEYY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bS(\d{1,2})[ ._-]?E(\d{1,4})(?:v(\d))?\b").unwrap()
});
static NXNN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(\d{1,2})x(\d{2,3})\b").unwrap());
static DASH_EP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\s-\s#?(\d{1,4})(?:v(\d))?(?:\s|$)").unwrap());
static WORD_EP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:episode|episodio|ep|e)\s?\.?\s?(\d{1,4})(?:v(\d))?\b").unwrap()
});
/// "01 - The Beginning", "12. The Last Day": a file named by its number and the episode's title,
/// with no show name. The number must be followed by a dash or a dot, so "86 Eighty Six" stays a
/// title.
static LEADING_EP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\d{1,3})(?:v(\d))?(?:\s+-\s+|\.\s+)\S").unwrap());
/// "x264-GROUP", "BluRay-GROUP": the scene group that closes a dotted release name.
static SCENE_GROUP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b([xh]\.?26[45]|hevc|avc|av1|web[ .-]?dl|webrip|blu[ .-]?ray|bdrip|remux|aac|flac|ddp?)-[a-z0-9]+\s*$")
        .unwrap()
});
static BARE_NUM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(\d{1,4})(?:v(\d))?\b").unwrap());
static NOISE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?ix)\b(
            \d{3,4}p | \d{3,4}x\d{3,4} | [xh]\.?26[45] | hevc | avc | av1 | 10\s?bits? | 8\s?bits? |
            web(?:[\s.-]?dl|[\s.-]?rip)? | bd(?:rip)? | blu[\s.-]?ray | dvd(?:rip)? | hdtv | remux |
            aac(?:\d\.\d)? | ddp?\s?\d\.\d | ddp | flac | opus | ac3 | eac3 | dts | dual(?:[\s.-]audio)? | multi[\s.-]?subs? | msubs |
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
/// The season a show folder or file name names, on top of "S2" and "Season 2": "2nd - 3rd STAGE",
/// "Part 2", "Cour 2", "Mushoku Tensei II".
static SEASON_IN_TITLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?ix)
        \b(?:s|season\s?|temporada\s?|staffel\s?)(\d{1,2})\b
      | \b(\d{1,2})(?:st|nd|rd|th)\s*(?:[-–&+]|and|to)\s*(\d{1,2})(?:st|nd|rd|th)\s+(?:season|stage|part|cour)s?\b
      | \b(?:part|cour|pt\.?)\s*(\d{1,2})\b
      | \b(\d{1,2})(?:st|nd|rd|th)\s+(?:season|stage|part|cour)\b
      | \b(ii|iii|iv|v|vi)[\s\-]*$",
    )
    .unwrap()
});
/// A year in parentheses, which marks a film title and is kept there.
static PAREN_YEAR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\(\s*(?:19|20)\d{2}\s*\)").unwrap());
/// A number followed by "OVA" ("Episode 24 OVA Another World", "- 03 OAD").
static OVA_AFTER_NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^\s*(?:-\s*)?(?:episode|episodio|ep|e)?\s?\.?\s?#?\d{1,4}(?:v\d)?\s+(?:ova|oad)\d?\b").unwrap()
});
/// "OVA", "OAD", "ONA": a kind of release, not part of the show's name.
static OVA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(?:ova|oad|ona)\b").unwrap());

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

/// " - 1000 Years Later": a dash segment that opens a subtitle with a number. When the part before
/// it already names an episode ("Frieren 05 - 1000 Years Later"), the subtitle is cut off.
fn cut_numbered_subtitle(name: &str) -> &str {
    if !has_dash_number(name) {
        return name;
    }
    for m in NUMBERED_SUBTITLE.find_iter(name) {
        if name[..m.start()].chars().any(|c| c.is_ascii_digit()) {
            return &name[..m.start()];
        }
    }
    name
}

/// Part of a decimal that is not a recap ("Evangelion 2.22", "Title 05.1080p").
fn is_decimal_part(s: &str, start: usize, end: usize) -> bool {
    let bytes = s.as_bytes();
    let digits_at = |from: isize, step: isize| {
        let mut n = 0;
        let mut i = from;
        while i >= 0 && (i as usize) < bytes.len() && bytes[i as usize].is_ascii_digit() {
            n += 1;
            i += step;
        }
        n
    };
    let fractional_before = start > 0 && bytes[start - 1] == b'.' && digits_at(start as isize - 2, -1) > 0;
    let fractional_after =
        end < bytes.len() && bytes[end] == b'.' && (1..=2).contains(&digits_at(end as isize + 1, 1));
    fractional_before || fractional_after
}

/// "Episode 7", "Ep. 7", "E07": a word marker. "Class 3-E 05": the E belongs to "3-E".
fn word_episode(name: &str) -> Option<(u32, u32, usize)> {
    if !may_mark_episode(name) {
        return None;
    }
    for caps in WORD_EP.captures_iter(name) {
        let whole = caps.get(0).unwrap();
        if whole.as_str().trim_start().starts_with(['e', 'E']) {
            let before: Vec<char> = name[..whole.start()].chars().collect();
            let glued = match before.as_slice() {
                [.., prev] if prev.is_alphanumeric() => true,
                [.., digit, dash] if digit.is_ascii_digit() && *dash == '-' => true,
                _ => false,
            };
            if glued {
                continue;
            }
        }
        let value = caps[1].parse().ok()?;
        let version = caps.get(2).and_then(|m| m.as_str().parse().ok()).unwrap_or(1);
        return Some((value, version, whole.start()));
    }
    None
}

/// Parses a file name (with or without extension) into title, season and episode.
pub fn parse_file_name(name: &str) -> ParsedName {
    let stem = Path::new(name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(name);

    // "[Group][Title][05][1080p]": a name made only of bracket tags is read as "Title - 05".
    let version = find_version(stem);
    let bracketed = bracket_only_name(stem);
    let stem = bracketed.as_deref().unwrap_or(stem);

    // A range is cut down to its first number, parsed like one episode, then reported as a range.
    if let Some(((first, last), cut)) = find_range(stem) {
        let mut parsed = parse_stem(&cut, version);
        parsed.range = Some((first, last));
        if last > first + 1 {
            parsed.episode = None;
        } else if parsed.episode.is_none() && !parsed.extra {
            parsed.episode = Some(first);
        }
        return parsed;
    }
    parse_stem(stem, version)
}

/// "[Group][Title][05][1080p]" as "Title - 05": a name with nothing outside its bracket tags (the
/// group, the title, an episode number, then the encode), as some fansub groups name files.
/// `None` when text stands outside the tags, or the tags have no title and number.
fn bracket_only_name(stem: &str) -> Option<String> {
    // Most releases have a group followed by an unbracketed title. Reject
    // those without allocating a second copy of the file name.
    let trim = |c: char| matches!(c, ' ' | '-' | '_' | '.');
    let mut rest = stem.trim_start_matches(trim);
    if !rest.starts_with(['[', '{']) {
        return None;
    }
    while let Some(close) = match rest.as_bytes().first() {
        Some(b'[') => Some(']'),
        Some(b'{') => Some('}'),
        _ => None,
    } {
        rest = rest.split_once(close)?.1.trim_start_matches(trim);
    }
    if !rest.is_empty() {
        return None;
    }
    let tags: Vec<&str> = BRACKETS.find_iter(stem).map(|m| m.as_str().trim_matches(['[', ']', '{', '}']).trim()).collect();
    let [_group, title, rest @ ..] = tags.as_slice() else { return None };
    let has_letters = title.chars().filter(|c| c.is_alphabetic()).count() >= 2;
    let number_tag = |tag: &str| -> Option<(u32, Option<String>)> {
        let caps = BRACKET_EPISODE.captures(tag)?;
        let n: u32 = caps[1].parse().ok()?;
        // Resolutions and years are no episode numbers.
        (![480, 576, 720, 1080, 2160].contains(&n) && !(1900..=2199).contains(&n))
            .then(|| (n, caps.get(2).map(|m| m.as_str().to_string())))
    };
    if !has_letters || number_tag(title).is_some() {
        return None;
    }
    let (n, version) = rest.iter().find_map(|tag| number_tag(tag))?;
    Some(format!("{title} - {n:02}{}", version.map(|v| format!("v{v}")).unwrap_or_default()))
}

fn parse_stem(stem: &str, version: u32) -> ParsedName {
    // Brackets hold the group, CRC and tags. Parentheses can hold a year that is part of the
    // title ("Ranma 1/2 (2024)"), so only those are kept. Digits of audio layouts, codecs and
    // bit depths go first: once dots become spaces, "AAC2.0", "H.264" and "10-bit" would look
    // like episode numbers.
    let bare = without_brackets(stem);
    let had_spaces = bare.trim().contains(' ') && !bare.contains('_');
    let stem = if may_have_scene_group(stem) { SCENE_GROUP.replace(stem, "$1") } else { Cow::Borrowed(stem) };
    let stem = if may_have_tech_digits(&stem) { TECH_DIGITS.replace_all(&stem, " ") } else { Cow::Borrowed(&*stem) };
    // "12.5": a recap between episodes. Kept as 12 so the title is read normally, then marked an
    // extra. "2.22" (a film's numbering) has two decimals and stays a title.
    // Tags in brackets hold decimals too ("[Dual Audio 5.1]"): only the name itself counts.
    // A decimal that opens the title is part of it ("2.5 Jigen no Ririsa - 05"), when an episode
    // marker follows.
    let mut recap = false;
    let mut stem = stem;
    if has_decimal(&stem) {
        let lead = LEADING_DECIMAL
            .find(&stem)
            .map(|m| m.end() - 1)
            .filter(|&end| SXXEYY.is_match(&stem[end..]) || DASH_EP.is_match(&stem[end..]))
            .unwrap_or(0);
        let (head, tail) = stem.split_at(lead);
        recap = DECIMAL_RECAP.is_match(&without_brackets(tail));
        stem = Cow::Owned(format!("{head}{}", DECIMAL_RECAP.replace_all(tail, |caps: &regex_lite::Captures| caps[1].to_string())));
    }
    let mut text = without_brackets(&stem);
    let mut paren_season = None;
    if text.contains('(') {
        let replaced = PARENS.replace_all(&text, |caps: &regex_lite::Captures| {
            let inner = caps[1].trim();
            if inner.len() == 4 && inner.chars().all(|c| c.is_ascii_digit()) {
                format!(" ({inner}) ")
            } else {
                paren_season = paren_season.or_else(|| season_in(inner));
                " ".to_string()
            }
        });
        text = Cow::Owned(replaced.into_owned());
    }

    // Scene names separate words with dots or underscores. Spaces in the name itself keep the
    // dots ("Kaiju No. 8", "Ranma 1-2 (2024)"), spaces that only a removed [group] tag carried
    // do not ("[VARYG] Blue.Box.S02E05").
    let spaced: Cow<str> = if had_spaces || !text.contains(['.', '_']) {
        text
    } else {
        Cow::Owned(text.replace(['.', '_'], " "))
    };
    let spaced = collapse_spaces(&spaced);
    let spaced = cut_numbered_subtitle(&spaced);

    let mut parsed = ParsedName::default();

    // Where the episode marker starts: everything before it is the title.
    let mut title_end: Option<usize> = None;

    // The last " - 05": "Title - 2024 - 05" is episode 5, its year part of the title.
    let mut dash: Option<(usize, u32, u32)> = None;
    let mut from = 0;
    while has_dash_number(&spaced[from..])
        && let Some(caps) = DASH_EP.captures(&spaced[from..])
    {
        let whole = caps.get(0).unwrap();
        let at = from + whole.start();
        let number = caps.get(1).unwrap().as_str();
        let value = number.parse().unwrap_or(0);
        if !(number.len() == 4 && (1900..=2199).contains(&value)) {
            let version = caps.get(2).and_then(|m| m.as_str().parse().ok()).unwrap_or(1);
            dash = Some((at, value, version));
        }
        from = at + 1;
    }

    let season_marker = if has_letter_digit(spaced, b's') { SXXEYY.captures(spaced) } else { None };
    let has_season_marker = season_marker.is_some();
    if let Some(caps) = season_marker {
        parsed.season = caps[1].parse().ok();
        parsed.episode = caps[2].parse().ok();
        parsed.version = caps.get(3).and_then(|m| m.as_str().parse().ok()).unwrap_or(1);
        title_end = Some(caps.get(0).unwrap().start());
    } else if let Some(caps) = has_cross(spaced).then(|| NXNN.captures(spaced)).flatten() {
        parsed.season = caps[1].parse().ok();
        parsed.episode = caps[2].parse().ok();
        parsed.version = 1;
        title_end = Some(caps.get(0).unwrap().start());
    } else if let Some((at, value, version)) = dash {
        parsed.episode = Some(value);
        parsed.version = version;
        title_end = Some(at);
    } else if let Some((value, version, at)) = word_episode(spaced) {
        parsed.episode = Some(value);
        parsed.version = version;
        title_end = Some(at);
    } else if let Some(caps) = LEADING_EP.captures(spaced) {
        parsed.episode = caps[1].parse().ok().filter(|&n| n > 0);
        parsed.version = caps.get(2).and_then(|m| m.as_str().parse().ok()).unwrap_or(1);
        title_end = Some(0);
    } else {
        // A bare number: the last one that is not a resolution, codec, year, season or part of a
        // numbered title ("Steins;Gate 0", "Yamato 2199").
        let cleaned = if may_have_release_tag(spaced) {
            NOISE.replace_all(spaced, |caps: &regex_lite::Captures| " ".repeat(caps[0].len()))
        } else {
            Cow::Borrowed(spaced)
        };
        let year_at = if spaced.contains('(') { PAREN_YEAR.find(spaced).map(|m| m.start()) } else { None };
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
                || ["part", "cour", "vol", "vol.", "volume", "movie", "film"]
                    .iter()
                    .any(|word| lower.ends_with(word))
            {
                continue;
            }
            // A file named only by its number ("01.mkv") holds an episode, not a show.
            if before.trim().is_empty() && cleaned.trim() != m.as_str() {
                continue;
            }
            let value: u32 = match m.as_str().parse() {
                Ok(v) => v,
                Err(_) => continue,
            };
            // Episodes start at 1 ("Steins;Gate 0").
            if value == 0 {
                continue;
            }
            // A four-digit year is the show's ("Yamato 2199"), and "0079" a title number too.
            if m.as_str().len() == 4
                && (m.as_str().starts_with('0') || (1900..=2199).contains(&value))
            {
                continue;
            }
            if is_decimal_part(&cleaned, m.start(), m.end()) {
                continue;
            }
            // "Mob Psycho 100 (2016)": the number before a film's year is its title.
            if year_at.is_some_and(|at| m.start() < at) {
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

    // An extra names itself right before its number ("Title NCOP 1", "Title - Special 2") or has no
    // number at all ("Title NCED"). A title that merely contains such a word ("Happy Ending - 05")
    // stays an episode.
    let head = match title_end {
        Some(end) => &spaced[..end],
        None => spaced,
    };
    let last_word = head
        .split(|c: char| c.is_whitespace() || c == '-')
        .rfind(|w| !w.is_empty())
        .unwrap_or("");
    // "Clannad Episode 24 OVA Another World": an OVA numbered on from the series is no episode of it.
    let ova_numbered = parsed.episode.is_some()
        && title_end.is_some_and(|end| OVA_AFTER_NUMBER.is_match(&spaced[end..]));
    let is_extra_word = |s: &str| has_word_starting(s, EXTRA_WORDS) && EXTRA.is_match(s);
    let named_extra = !has_season_marker && is_extra_word(last_word) && head.trim() != last_word;
    if named_extra
        || ova_numbered
        || (parsed.episode.is_none() && is_extra_word(spaced))
        || recap
        || parsed.season == Some(0)
    {
        if parsed.season == Some(0) {
            parsed.special = parsed.episode;
        }
        parsed.extra = true;
        parsed.episode = None;
    }

    let raw_title = match title_end {
        Some(end) => &spaced[..end],
        None => spaced,
    };
    let raw_title = if may_have_release_tag(raw_title) { NOISE.replace_all(raw_title, " ") } else { Cow::Borrowed(raw_title) };
    let mut title = collapse_spaces(raw_title.trim_matches(|c: char| c == '-' || c.is_whitespace()));

    if parsed.season.is_none() {
        parsed.season = season_in(&title);
    }
    parsed.season = parsed.season.or(paren_season);
    // Markers name what the file is, not the show ("Title OVA - 01", "Title - NCOP2").
    let marker = if parsed.extra { EXTRA.find(&title) } else { None };
    let ova = || has_word_starting(&title, OVA_WORDS).then(|| OVA.find(&title)).flatten();
    if let Some(marker) = marker.or_else(ova) {
        title.truncate(marker.start());
        title = title.trim_end().to_string();
    }
    // Drop a trailing " -" left behind.
    while title.ends_with('-') || title.ends_with('#') {
        title.pop();
        title = title.trim_end().to_string();
    }
    parsed.title = title;

    // Extras keep version 0 unless a "v2" tag names them; episodes always take the file's version.
    if parsed.episode.is_some() || version > 1 {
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
        let gates: [(&Regex, Gate); 16] = [
            (&VERSION_TAG, may_have_version),
            (&REPACK, may_be_repack),
            (&TECH_DIGITS, may_have_tech_digits),
            (&DECIMAL_RECAP, has_decimal),
            (&LEADING_DECIMAL, has_decimal),
            (&NUMBERED_SUBTITLE, has_dash_number),
            (&DASH_EP, has_dash_number),
            (&SXXEYY, |s| has_letter_digit(s, b's')),
            (&NXNN, has_cross),
            (&WORD_EP, may_mark_episode),
            (&SCENE_GROUP, may_have_scene_group),
            (&NOISE, may_have_release_tag),
            (&SEASON_IN_TITLE, may_name_season),
            (&EXTRA, |s| has_word_starting(s, EXTRA_WORDS)),
            (&OVA, |s| has_word_starting(s, OVA_WORDS)),
            (&PAREN_YEAR, |s| s.contains('(')),
        ];
        let mut matched = [0; 24];
        for name in random_names() {
            for (i, (regex, gate)) in gates.iter().enumerate() {
                if regex.is_match(&name) {
                    assert!(gate(&name), "{} in {name:?}", regex.as_str());
                    matched[i] += 1;
                }
            }
            for (index, regex) in RANGES.iter().enumerate() {
                if regex.is_match(&name) {
                    assert!(may_hold_range(index, &name), "range {index} in {name:?}");
                    matched[16 + index] += 1;
                }
            }
            assert_eq!(without_brackets(&name), BRACKETS.replace_all(&name, " "), "{name:?}");
        }
        assert!(matched.iter().all(|&n| n > 0), "{matched:?}");
    }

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
        // Bit depths, audio layouts and codecs are no episodes even without a real number.
        assert_eq!(ep("Show 05 10-bit x265.mkv"), (None, Some(5), "Show".into()));
        for name in [
            "Show - DTS-HD MA 5.1.mkv",
            "Show - DD+ 5.1.mkv",
            "Show - TrueHD 7.1.mkv",
            "Show - LPCM 2.0.mkv",
        ] {
            assert_eq!(ep(name), (None, None, "Show".into()), "{name}");
        }
    }

    #[test]
    fn a_numbered_subtitle_does_not_hide_the_episode() {
        // "Frieren 05 - 1000 Years Later" is episode 5 of Frieren, not episode 1000.
        assert_eq!(
            ep("[Group] Frieren 05 - 1000 Years Later.mkv"),
            (None, Some(5), "Frieren".into())
        );
    }

    #[test]
    fn markers_and_hyphenated_numbers_do_not_hide_the_episode() {
        // "#1" and "3-E" are part of the title; the number after them is the episode.
        assert_eq!(ep("Show #1 05.mkv"), (None, Some(5), "Show #1".into()));
        assert_eq!(ep("Class 3-E 05.mkv"), (None, Some(5), "Class 3-E".into()));
    }

    #[test]
    fn decimal_recaps_are_extras() {
        for name in [
            "Title 12.5.mkv",
            "Title.12.5.1080p.mkv",
            "Title Episode 12.5.mkv",
            "Title.S01E12.5.1080p.mkv",
            "[Group] Title - 12.5v2 [1080p].mkv",
        ] {
            let p = parse_file_name(name);
            assert!(p.extra, "{name}");
            assert_eq!(p.episode, None, "{name}");
            assert_eq!(p.title, "Title", "{name}");
        }
        // Two decimals are a film's numbering, not a recap.
        assert_eq!(ep("Evangelion 2.22.mkv").1, None);
    }

    #[test]
    fn version_tags_are_versions() {
        let p = parse_file_name("Show - 05 v2.mkv");
        assert_eq!((p.episode, p.version), (Some(5), 2));
        let p = parse_file_name("Title.S01E05.v2.mkv");
        assert_eq!((p.season, p.episode, p.version), (Some(1), Some(5), 2));
    }

    #[test]
    fn numbered_titles_stay_titles() {
        for name in [
            "Mob Psycho 100 (2016).mkv",
            "Steins;Gate 0.mkv",
            "Evangelion 2.22.mkv",
            "Madoka Magica Movie 3.mkv",
            "Gundam 0079.mkv",
            "Yamato 2199.mkv",
        ] {
            let p = parse_file_name(name);
            assert_eq!(p.episode, None, "{name}");
            assert_eq!(p.title, name.trim_end_matches(".mkv"), "{name}");
        }
    }

    #[test]
    fn a_leading_group_tag_does_not_keep_scene_dots() {
        assert_eq!(
            ep("[VARYG] Blue.Box.S02E05.1080p.mkv"),
            (Some(2), Some(5), "Blue Box".into())
        );
    }

    #[test]
    fn parenthesised_seasons_are_seasons() {
        assert_eq!(
            ep("Show (Season 2) - 01.mkv"),
            (Some(2), Some(1), "Show".into())
        );
    }

    #[test]
    fn the_last_dash_segment_is_the_episode() {
        assert_eq!(
            ep("Title - 2024 - 05.mkv"),
            (None, Some(5), "Title - 2024".into())
        );
        assert_eq!(
            ep("Ranma - 1-2 - 05.mkv"),
            (None, Some(5), "Ranma - 1-2".into())
        );
    }

    #[test]
    fn ranges_keep_their_version_and_double_episodes_their_span() {
        let p = parse_file_name("Show - 01-12v2.mkv");
        assert_eq!((p.range, p.episode, p.version), (Some((1, 12)), None, 2));
        let p = parse_file_name("Title.S01E01E02.1080p.mkv");
        assert_eq!((p.range, p.episode), (Some((1, 2)), Some(1)));
        // A parenthesised tag after the span holds digits but is not the episode.
        let p = parse_file_name("[Group] Title - 01-24 (BD 1080p) [ABCD1234].mkv");
        assert_eq!((p.range, p.episode, p.title.as_str()), (Some((1, 24)), None, "Title"));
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

    #[test]
    fn audio_layouts_in_tags_are_no_recaps() {
        // "5.1" in the tags read as a decimal recap number and made every episode an extra.
        let p = parse_file_name("[YakuboEncodes] Cowboy Bebop - 01 [BD 1080p 10bit][x265 HEVC][Dual Audio 5.1].mkv");
        assert_eq!((p.title.as_str(), p.episode, p.extra), ("Cowboy Bebop", Some(1), false));
        let p = parse_file_name("Cowboy Bebop - 12 Dual Audio 5.1.mkv");
        assert_eq!((p.episode, p.extra), (Some(12), false));
    }

    #[test]
    fn season_zero_keeps_its_number_for_folders_of_specials() {
        let p = parse_file_name("[Okay-Subs] Uma Musume Pretty Derby - S00E02 (BD 1080p) [875DA935].mkv");
        assert!(p.extra);
        assert_eq!((p.episode, p.special), (None, Some(2)));
    }

    #[test]
    fn an_ova_numbered_on_from_the_series_is_an_extra() {
        let p = parse_file_name("Clannad.Episode.24.OVA.Another.World.Tomoyo.Chapter.1080p.BluRay.Opus2.0.H.265-ChucksMux.mkv");
        assert!(p.extra && p.episode.is_none());
        let p = parse_file_name("Clannad.2007.S01E23.1080p.BluRay.Opus2.0.H.265-ChucksMux.mkv");
        assert_eq!(p.episode, Some(23));
    }

    #[test]
    fn pt_is_a_part() {
        let p = parse_file_name("[Judas] Fire Force (Season 03 pt.2) - 13.mkv");
        assert_eq!(p.episode, Some(13));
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
