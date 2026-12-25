//! Deciding which AniList entry a folder holds.
//!
//! Titles are reduced to a comparable key: lower case, punctuation gone, and the season pulled out
//! into its own number ("Blue Box Season 2", "Ao no Hako 2nd Season" and "Blue Box S2" all become
//! `blue box` + season 2). Two titles then match when their keys are close and their seasons agree.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use crate::model::Media;
use crate::parse::{self, contains_ignore_case, may_have_release_tag, may_have_scene_group, may_name_season, ordinals};
use crate::pattern::Pattern;

#[derive(Debug, Clone, PartialEq)]
pub struct TitleKey {
    pub base: String,
    /// The season (or stage) named; for a span ("2nd - 3rd STAGE") its first number.
    pub season: Option<u32>,
    /// The last number of a span of seasons ("2nd & 3rd STAGE" is 2 to 3).
    pub season_end: Option<u32>,
    /// The split cour / part when a season is also named ("Season 2 Part 2").
    pub part: Option<u32>,
    pub year: Option<i32>,
    /// The name as written, lower case with single spaces: told apart from titles that differ only
    /// in punctuation ("Love is War" and "Love is War?", "K-ON!" and "K-ON!!").
    exact: String,
    /// A downloader may have replaced a colon and stripped question marks.
    sanitized: bool,
    /// True when the only marker was a bare "Part N" / "Cour N" (stored in `season` so
    /// standalone "Part 2" entries match both "Season 2" and "Season 1 Part 2").
    bare_part: bool,
    /// The name ended in "Movie" (dropped from `base`): the folder or title is a film.
    movie: bool,
    /// The name as given has bracketed text, which may be a tag or a part of the title.
    brackets: bool,
    /// Computed from `base` when the key is made, so comparing two keys does not redo it.
    grams: Grams,
}

/// What [`similarity`] needs of a name: its character bigrams (spaces ignored), sorted, and its
/// length in bytes without spaces. The two signatures let [`may_reach`] rule a pair out early.
#[derive(Clone, PartialEq)]
struct Grams {
    bytes: usize,
    sorted: Box<[u64]>,
    /// One bit per bigram, by hash.
    bigram_bits: u128,
    /// One bit per word, by hash.
    word_bits: u64,
}

/// The signatures only repeat what the other fields say, so they are left out.
impl std::fmt::Debug for Grams {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Grams").field("bytes", &self.bytes).field("sorted", &self.sorted).finish()
    }
}

/// Which bit of a signature of `1 << bits` bits a value sets: the top of a multiplicative hash.
fn hash_bit(value: u64, bits: u32) -> u32 {
    (value.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> (64 - bits)) as u32
}

impl Grams {
    fn of(base: &str) -> Grams {
        let mut bytes = 0;
        let mut previous = None;
        let mut sorted: Vec<u64> = Vec::with_capacity(base.len());
        for c in base.chars().filter(|c| !c.is_whitespace()) {
            bytes += c.len_utf8();
            if let Some(p) = previous.replace(c) {
                sorted.push((u64::from(p) << 32) | u64::from(c));
            }
        }
        sorted.sort_unstable();
        let bigram_bits = sorted.iter().fold(0u128, |bits, &g| bits | 1 << hash_bit(g, 7));
        let word_bits = base.split_whitespace().fold(0u64, |bits, word| {
            let hash = word.bytes().fold(0u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
            bits | 1 << hash_bit(hash, 6)
        });
        Grams { bytes, sorted: sorted.into_boxed_slice(), bigram_bits, word_bits }
    }
}

static RELEASE_NOISE: Pattern = Pattern::new(
    r"(?ix)
        \b(?:ddp?|dd|eac3|ac3|aac|flac|opus|dts(?:-hd)?(?:\s*ma)?)\s*\d\.\d\b
      | \b\d{1,2}[\s.]?bits?[\s.]+ddp?\b
      | \b(?:
            \d{3,4}p | 4k | \d{3,4}x\d{3,4} | [xh]\.?26[45] | hevc | avc | av1 |
            hi10p? | 10\s?bits? | 8\s?bits? |
            web(?:[\s.-]?dl|[\s.-]?rip)? | bd(?:rip)? | blu[\s.-]?ray | uhd | dvd(?:rip)? | hdtv | remux |
            aac | ddp | flac | opus | ac3 | eac3 | dts(?:-hd)? | truehd | lpcm |
            dual[\s.-]audio | dual | multi[\s.-]?subs? | msubs | uncensored | uncut | batch | complete |
            repack\d* | proper\d* | nf | amzn | dsnp | hidive | adn | cr | jpn
        )\b",
);
/// The scene group that closes a dotted release name ("x264-GROUP", "WEB-DL-GROUP").
static SCENE_GROUP: Pattern = Pattern::new(
    r"(?i)\b([xh]\.?26[45]|hevc|avc|av1|web[ .-]?dl|webrip|blu[ .-]?ray|bdrip|remux|aac|flac|opus|ddp?)-[a-z0-9]+\s*$",
);
/// "(01-12)", "(S01-S03)", "(1~24)": the episodes or seasons a batch folder holds.
static BATCH_SPAN: Pattern = Pattern::new(
    r"(?i)\(\s*(?:s|e|ep|season\s*)?\d{1,4}\s*[-~–]\s*(?:s|e|ep|season\s*)?\d{1,4}\s*\)",
);
static EMPTY_PARENS: Pattern = Pattern::new(r"\(\s*\)");
static YEAR: Pattern = Pattern::new(r"\((\d{4})\)|\b((?:19|20)\d{2})\b");
static PART: Pattern = Pattern::new(
    r"(?i)\b(?:part|cour|pt\.?)\s*(\d{1,2})\b|\b(\d{1,2})(?:st|nd|rd|th)\s+(?:part|cour)\b|\bpart\s+(i{1,3}|iv|v|vi)\b",
);
static SEASON: Pattern = Pattern::new(
    r"(?ix)
        \b(?:season|saison|temporada|staffel)\s*(\d{1,2})\b
      | \b(\d{1,2})(?:st|nd|rd|th)\s+(?:season|stage)\b
      | \bstage\s*(\d{1,2})\b
      | \bs(\d{1,2})\b
      | \b(ii|iii|iv|v|vi)[\s\-]*$
      | \b(second|third|fourth|fifth)\s+season\b
      | 第\s*(\d{1,2})\s*(?:期|シーズン|季)",
);

/// "2nd - 3rd STAGE", "2nd & 3rd Stage": the seasons a title (or a folder) covers.
static SEASON_RANGE: Pattern = Pattern::new(
    r"(?i)\b(\d{1,2})(?:st|nd|rd|th)\s*(?:[-–&+]|and|to)\s*(\d{1,2})(?:st|nd|rd|th)\s+(?:season|stage|part|cour)s?\b",
);

fn roman(s: &str) -> Option<u32> {
    Some(match s.to_ascii_lowercase().as_str() {
        "ii" | "second" => 2,
        "iii" | "third" => 3,
        "iv" | "fourth" => 4,
        "v" | "fifth" => 5,
        "vi" => 6,
        _ => return None,
    })
}

/// "I" to "VI" after "Part": films split in parts number them in roman ("Kizumonogatari Part II").
fn roman_part(s: &str) -> Option<u32> {
    match s.to_ascii_lowercase().as_str() {
        "i" => Some(1),
        other => roman(other),
    }
}

/// The plain letter of an accented Latin one ("Pokémon" is "Pokemon", "Ōoku" is "Ooku").
fn fold_accent(c: char) -> char {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' => 'a',
        'ç' => 'c',
        'è' | 'é' | 'ê' | 'ë' | 'ē' => 'e',
        'ì' | 'í' | 'î' | 'ï' | 'ī' => 'i',
        'ñ' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ō' => 'o',
        'ù' | 'ú' | 'û' | 'ü' | 'ū' => 'u',
        'ý' | 'ÿ' => 'y',
        c => c,
    }
}

/// Letters outside ASCII that are their own lower case, by ranges: Cyrillic, Hebrew, Arabic, Thai,
/// kana, kanji and Hangul. Half of all titles are written in them, and the standard library looks
/// each one up in compressed tables. `false` says nothing about a character.
fn is_plain_letter(c: char) -> bool {
    matches!(c,
        'а'..='я' | '\u{5D0}'..='\u{5EA}' | '\u{620}'..='\u{64A}' | '\u{E01}'..='\u{E3A}' | '\u{E40}'..='\u{E46}'
        | '\u{3041}'..='\u{3096}' | '\u{30A1}'..='\u{30FA}' | '\u{4E00}'..='\u{9FFF}' | '\u{AC00}'..='\u{D7A3}')
}

/// Lower case, letters and digits only, words separated by single spaces.
pub fn simplify(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut space = true;
    for c in s.chars() {
        // "Ranma½" and "Ranma 1/2" should meet.
        let c = if c == '½' { ' ' } else { c };
        if c == '∬' {
            // "Go-toubun no Hanayome ∬" is the second season.
            if !space {
                out.push(' ');
            }
            out.push_str("2 ");
            space = true;
        } else if c == '×' {
            // "SPY×FAMILY" is "Spy x Family".
            if !space {
                out.push(' ');
            }
            out.push_str("x ");
            space = true;
        } else if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
            space = false;
        } else if is_plain_letter(c) {
            out.push(c);
            space = false;
        } else if c.is_alphanumeric() {
            for lower in c.to_lowercase() {
                out.push(fold_accent(lower));
            }
            space = false;
        } else if c == '\'' || c == '\u{2019}' {
            // "JoJo's" -> "jojos"
        } else if !space {
            out.push(' ');
            space = true;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

struct Stripped {
    base: String,
    season: Option<u32>,
    season_end: Option<u32>,
    part: Option<u32>,
    year: Option<i32>,
    exact: String,
    bare_part: bool,
    movie: bool,
}

fn strip_title(title: &str) -> Stripped {
    let stripped = strip_title_with(title, true);
    // "[Oshi no Ko] 2nd Season": the brackets are the show's name, not a group tag.
    if stripped.base.is_empty() && title.contains(['[', '{']) {
        // "[Group] [Oshi no Ko] (BD 1080p)": the first brackets are the group, the next the name.
        if let Some(rest) = after_leading_group(title) {
            let named = strip_title_with(rest, false);
            if !named.base.is_empty() {
                return named;
            }
        }
        let unwrapped = strip_title_with(title, false);
        if !unwrapped.base.is_empty() {
            return unwrapped;
        }
    }
    stripped
}

/// What follows a leading `[group]` tag, when another bracket follows it.
fn after_leading_group(title: &str) -> Option<&str> {
    let rest = title.trim_start().strip_prefix('[')?;
    let (_, rest) = rest.split_once(']')?;
    rest.contains(['[', '{']).then_some(rest)
}

/// Whether `s` has `n` ASCII digits in a row.
fn has_digit_run(s: &str, n: usize) -> bool {
    let mut run = 0;
    for b in s.bytes() {
        run = if b.is_ascii_digit() { run + 1 } else { 0 };
        if run >= n {
            return true;
        }
    }
    false
}

/// Every form of a part has one of these words.
fn may_name_part(s: &str) -> bool {
    ["part", "cour", "pt"].iter().any(|word| contains_ignore_case(s, word))
}

/// [`may_name_season`], and what it does not cover: "Second Season" and "第2期".
fn may_have_season_marker(s: &str) -> bool {
    may_name_season(s)
        || (contains_ignore_case(s, "season") && ["second", "third", "fourth", "fifth"].iter().any(|n| contains_ignore_case(s, n)))
        || (s.contains('第') && s.bytes().any(|b| b.is_ascii_digit()))
}

fn strip_title_with(title: &str, drop_brackets: bool) -> Stripped {
    // Each pattern only runs on a name holding a literal it cannot match without (a bracket, a
    // dash, a digit...): most titles skip most of them, with the same result.
    // Groups, release tags and resolution noise are no part of the show's name, and must go before
    // the season is read: "Mob Psycho 100 II [BD 1080p]" is season 2, "[Judas] Nana" is "Nana".
    let without_brackets = if !drop_brackets {
        title.replace(['[', ']', '{', '}'], " ").into()
    } else {
        parse::without_brackets(title)
    };
    let without_group = if may_have_scene_group(&without_brackets) {
        SCENE_GROUP.replace(&without_brackets, "$1")
    } else {
        Cow::Borrowed(&*without_brackets)
    };
    let without_span = if without_group.contains('(') {
        BATCH_SPAN.replace_all(&without_group, " ")
    } else {
        Cow::Borrowed(&*without_group)
    };
    let cleaned = if may_have_release_tag(&without_span) {
        RELEASE_NOISE.replace_all(&without_span, " ")
    } else {
        Cow::Borrowed(&*without_span)
    };
    // "(1080p)" leaves "()" behind, which would hide a roman numeral at the end.
    let cleaned = if cleaned.contains('(') {
        EMPTY_PARENS.replace_all(&cleaned, " ")
    } else {
        Cow::Borrowed(&*cleaned)
    };
    let exact = exact_form(&cleaned);
    // "Title.Season.2.2019.1080p": dots (or underscores) between words are spaces, so the markers
    // below ("Season 2", "2nd Cour", a trailing "II") read as they do in a spaced name.
    let cleaned = if title.trim().matches(['.', '_']).count() >= 2 && !title.trim().contains(char::is_whitespace) {
        Cow::Owned(cleaned.replace(['.', '_'], " "))
    } else {
        cleaned
    };

    let mut year = None;
    let without_year = if has_digit_run(&cleaned, 4) {
        YEAR.replace_all(&cleaned, |caps: &regex_lite::Captures| {
            year = caps
                .get(1)
                .or(caps.get(2))
                .and_then(|m| m.as_str().parse().ok());
            " "
        })
    } else {
        Cow::Borrowed(&*cleaned)
    };

    let mut span: Option<(u32, u32)> = None;
    let without_range = if ordinals(&without_year) < 2 {
        Cow::Borrowed(&*without_year)
    } else {
        SEASON_RANGE.replace_all(&without_year, |caps: &regex_lite::Captures| {
            let n = |i: usize| caps.get(i).and_then(|m| m.as_str().parse::<u32>().ok());
            if span.is_none()
                && let (Some(a), Some(b)) = (n(1), n(2))
                && a >= 1
                && b > a
            {
                span = Some((a, b));
            }
            " "
        })
    };

    let mut part: Option<u32> = None;
    let without_part = if !may_name_part(&without_range) {
        Cow::Borrowed(&*without_range)
    } else {
        PART.replace_all(&without_range, |caps: &regex_lite::Captures| {
            let found = (1..=2)
                .find_map(|i| caps.get(i).and_then(|m| m.as_str().parse().ok()))
                .or_else(|| caps.get(3).and_then(|m| roman_part(m.as_str())));
            if part.is_none() {
                part = found;
            }
            " "
        })
    };

    let mut season = None;
    let without_season = if !may_have_season_marker(&without_part) {
        Cow::Borrowed(&*without_part)
    } else {
        SEASON.replace_all(&without_part, |caps: &regex_lite::Captures| {
            let found = [1, 2, 3, 4, 7]
                .into_iter()
                .find_map(|i| caps.get(i).and_then(|m| m.as_str().parse().ok()))
                .or_else(|| caps.get(5).and_then(|m| roman(m.as_str())))
                .or_else(|| caps.get(6).and_then(|m| roman(m.as_str())));
            if season.is_none() {
                season = found;
            }
            " "
        })
    };

    let part = part.filter(|&p| p > 0);
    let (season, season_end, part, bare_part) = match span {
        Some((a, b)) => (Some(a), Some(b), part, false),
        None => match (season.filter(|&s| s > 0), part) {
            (None, Some(p)) => (Some(p), None, None, true),
            (s, p) => (s, None, p, false),
        },
    };
    let mut base = simplify(&without_season);
    // "Sing a Bit of Harmony Movie" and "Sing a Bit of Harmony" are one title.
    let mut movie = false;
    if let Some(head) = base.strip_suffix(" movie")
        && head.split_whitespace().count() >= 2
    {
        base = head.to_string();
        // A batch labelled "01 ~ 26 + Movie" still contains the series.
        movie = !title.to_ascii_lowercase().contains("+ movie");
    }
    Stripped { base, season, season_end, part, year, exact, bare_part, movie }
}

pub fn title_key(title: &str) -> TitleKey {
    let Stripped { mut base, season, season_end, part, year, exact, bare_part, movie } = strip_title(title);
    if base.is_empty() {
        base = simplify(title);
    }
    let grams = Grams::of(&base);
    TitleKey { base, season, season_end, part, year, exact, sanitized: title.contains(" - "), bare_part, movie, brackets: title.contains(['[', '{']), grams }
}

/// The key of an AniList title whose brackets are part of the name ("Fate/stay night [Heaven's
/// Feel] I. presage flower"), not a release group's tag; `None` when it has no brackets.
fn bracketed_title_key(title: &str) -> Option<TitleKey> {
    if !title.contains(['[', '{']) {
        return None;
    }
    let Stripped { base, season, season_end, part, year, exact, bare_part, movie } = strip_title_with(title, false);
    (!base.is_empty()).then(|| {
        let grams = Grams::of(&base);
        TitleKey { base, season, season_end, part, year, exact, sanitized: false, bare_part, movie, brackets: true, grams }
    })
}

impl TitleKey {
    /// Where the entry starts and ends in its series, as (season, part): (2, 1) to (3, 1) for "2nd
    /// & 3rd STAGE", (2, 2) for "Season 2 Part 2", (1, 1) for a plain name. `None` for a film.
    pub(crate) fn place(&self) -> Option<((u32, u32), (u32, u32))> {
        let (from, part) = (self.season.unwrap_or(1), self.part.unwrap_or(1));
        (!self.movie).then_some(((from, part), (self.season_end.unwrap_or(from), part)))
    }

    /// Whether this name carries the marker of the entry `entry` ("2nd - 3rd STAGE", "Season 2"),
    /// the part alone being enough for a split season.
    pub(crate) fn marks(&self, entry: &TitleKey) -> bool {
        self.season.is_some()
            && (self.place() == entry.place() || (self.bare_part && entry.part.is_some() && self.season == entry.part))
    }

    /// "Overlord 2": a sequel number written as a plain digit, read as season 2 of "Overlord".
    /// Only a last word of 2 to 9 after at least one more word; the key as written stays the
    /// primary reading, since "Kaiju No. 8" and "Steins;Gate 0" really end in a number.
    pub fn trailing_number_as_season(&self) -> Option<TitleKey> {
        if self.season.is_some() || self.part.is_some() {
            return None;
        }
        let (head, last) = self.base.rsplit_once(' ')?;
        let n: u32 = last.parse().ok().filter(|n| (2..=9).contains(n))?;
        Some(TitleKey {
            base: head.to_string(),
            season: Some(n),
            exact: String::new(),
            grams: Grams::of(head),
            ..self.clone()
        })
    }

    /// The same name for a file marked "S02E05": its season, when the name itself has none.
    pub fn with_season(mut self, season: u32) -> TitleKey {
        if self.season.is_none() && season >= 1 {
            self.season = Some(season);
        }
        self
    }
}

/// Whether `title` carries no show name of its own once season and year markers are removed
/// (for example `"Season 2"`, `"2nd Season"`, `"Part 2"`).
pub fn is_season_only(title: &str) -> bool {
    let s = strip_title(title);
    s.base.is_empty() && s.season.is_some()
}

/// Whether `title` is only release tags and markers ("BD 1080p", "Dual Audio", "Season 2"): once
/// those are stripped no word of a show's name is left.
pub fn is_tags_only(title: &str) -> bool {
    strip_title(title).base.is_empty()
}

/// Sørensen–Dice over character bigrams of two bases, ignoring spaces; 1.0 for identical strings.
/// Same result as `strsim::sorensen_dice` (including its byte-length denominator).
fn similarity(a: &TitleKey, b: &TitleKey) -> f64 {
    if a.base == b.base {
        return 1.0;
    }
    let (ga, gb) = (&a.grams, &b.grams);
    let squeeze = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<Vec<char>>();
    if ga.bytes == gb.bytes && ga.sorted == gb.sorted && squeeze(&a.base) == squeeze(&b.base) {
        return 0.99;
    }
    if ga.bytes < 2 || gb.bytes < 2 {
        return 0.0;
    }
    // Size of the multiset intersection of the two sorted lists.
    let (mut i, mut j, mut shared) = (0, 0, 0usize);
    while i < ga.sorted.len() && j < gb.sorted.len() {
        match ga.sorted[i].cmp(&gb.sorted[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                shared += 1;
                i += 1;
                j += 1;
            }
        }
    }
    (2 * shared) as f64 / (ga.bytes + gb.bytes - 2) as f64
}

/// The name with only the punctuation that can tell two titles apart left in ("?" and "!"), as
/// "Love is War?" and "K-ON!!" show; colons and dashes may be lost to a file system.
fn exact_form(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut space = false;
    // Whether only ASCII letters can change in lower case.
    let mut ascii_case = true;
    for c in s.chars() {
        let plain = c.is_ascii() || is_plain_letter(c);
        if is_plain_letter(c) || c.is_alphanumeric() || c == '?' || c == '!' {
            if space && !out.is_empty() {
                out.push(' ');
            }
            out.push(c);
            ascii_case &= plain;
            space = false;
        } else {
            space = true;
        }
    }
    if ascii_case {
        out.make_ascii_lowercase();
        out
    } else {
        out.to_lowercase()
    }
}

/// Whether two titles have the same words except for some that are numbers on both sides.
fn differs_only_in_numbers(a: &str, b: &str) -> bool {
    let number = |w: &str| w.chars().all(|c| c.is_ascii_digit());
    let (mut a, mut b) = (a.split_whitespace(), b.split_whitespace());
    loop {
        match (a.next(), b.next()) {
            (None, None) => return true,
            (Some(x), Some(y)) if x == y || (number(x) && number(y)) => {}
            _ => return false,
        }
    }
}

/// The seasons a key covers; no marker means the first.
fn span_of(key: &TitleKey) -> (u32, u32) {
    let first = key.season.unwrap_or(1);
    (first, key.season_end.unwrap_or(first).max(first))
}

/// Whether every word of `short` appears unbroken and in order inside `long`
/// ("Frieren" in "Sousou no Frieren", "Steins gate" in "Steins gate 0").
pub(crate) fn contained_words(short: &str, long: &str) -> bool {
    // Without its first word anywhere in `long` (a plain substring search) it cannot be there.
    match short.split_whitespace().next() {
        Some(first) if long.contains(first) => {}
        _ => return false,
    }
    let mut start = long.split_whitespace();
    loop {
        let mut words = start.clone();
        if short.split_whitespace().all(|w| words.next() == Some(w)) {
            return true;
        }
        if start.next().is_none() {
            return false;
        }
    }
}

/// Whether the words of `short` (at least three) appear in order in `long`, not necessarily next
/// to each other, and make up most of it.
fn ordered_cover(short: &str, long: &str) -> bool {
    // Every word of `short` must be in `long`, the first one as a plain substring at least.
    if !short.split_whitespace().next().is_some_and(|first| long.contains(first)) {
        return false;
    }
    let (short_len, long_len) = (short.split_whitespace().count(), long.split_whitespace().count());
    if short_len < 3 || short_len * 10 < long_len * 6 {
        return false;
    }
    let mut rest = long.split_whitespace();
    short.split_whitespace().all(|w| rest.any(|l| l == w))
}

/// How well a name found on disk fits one AniList title, from 0 to about 1.1.
pub fn score_keys(disk: &TitleKey, title: &TitleKey) -> f64 {
    let mut score = similarity(disk, title);
    // "Title 2" and "Title 3" are close in letters, and different shows.
    if disk.base != title.base && differs_only_in_numbers(&disk.base, &title.base) {
        score = score.min(0.7);
    }
    // A name that is only part of the other ("Frieren" in "Sousou no Frieren", "Love Live!" in
    // "Love Live! Sunshine!!", "Steins;Gate" in "Steins;Gate 0") cannot say which entry it is: it
    // stays below CONFIDENT, so a spinoff is never linked on its own and the user picks in search.
    if disk.base != title.base {
        let (short, long) = if disk.base.len() < title.base.len() {
            (&disk.base, &title.base)
        } else {
            (&title.base, &disk.base)
        };
        if contained_words(short, long) {
            // Close enough to find in search, never close enough to be taken without asking.
            score = score.clamp(0.78, 0.8);
            // "Kizumonogatari Part 2" in "Kizumonogatari Part 2: Nekketsu": both name the same part.
            if disk.bare_part && title.bare_part && disk.season == title.season {
                score += 0.05;
            }
        } else if ordered_cover(short, long) {
            // A folder that adds the franchise to the title ("Uma Musume Pretty Derby - BNW no
            // Chikai" for "Uma Musume: BNW no Chikai"): most of the longer name, in order.
            score = score.max(0.88);
        }
    }
    // Sequel markers tell titles apart: "2nd - 3rd STAGE" is not "1st STAGE", an exact span wins.
    let part_matches_bare_season = (disk.season == Some(1)
        && disk.part.is_some()
        && title.bare_part
        && title.season == disk.part)
        || (title.season == Some(1)
            && title.part.is_some()
            && disk.bare_part
            && disk.season == title.part);
    if part_matches_bare_season {
        score += 0.05;
    } else {
        let (disk_span, title_span) = (span_of(disk), span_of(title));
        if disk_span == title_span {
            if disk.season.is_some() && title.season.is_some() {
                score += 0.05;
            }
        } else if disk_span.0 <= title_span.1 && title_span.0 <= disk_span.1 {
            // "Stage 2" against "2nd & 3rd Stage": a part of it, not the same entry.
            score -= 0.12;
        } else {
            score -= 0.35;
        }
        let disk_part = disk.part.unwrap_or(1);
        let title_part = title.part.unwrap_or(1);
        if disk_part != title_part {
            score -= 0.25;
        } else if disk.part.is_some() && title.part.is_some() {
            score += 0.03;
        }
    }
    // "Name: Subtitle?" and "Name: Subtitle" can both become "Name - Subtitle".
    // In that case the missing question mark gives neither entry an advantage.
    if !disk.exact.is_empty() && (disk.exact == title.exact
        || (disk.sanitized && disk.base == title.base && title.exact.contains('?') && !disk.exact.contains('?')
            && disk.exact == exact_form(&title.exact.replace('?', ""))))
    {
        score += 0.03;
    }
    match (disk.year, title.year) {
        (Some(a), Some(b)) if a == b => score += 0.05,
        (Some(_), Some(_)) => score -= 0.15,
        _ => {}
    }
    score
}

/// The most that [`score_keys`] and [`score_one`] can add to the similarity of two names: the
/// same seasons (0.05), the same part (0.03), the name as written (0.03) and the year (0.05).
const MAX_BONUS: f64 = 0.16;

/// Whether the two keys could score `floor` or more; `false` only when they certainly cannot.
fn may_reach(a: &TitleKey, b: &TitleKey, floor: f64) -> bool {
    let (ga, gb) = (&a.grams, &b.grams);
    // All the words of one name among the other's: [`score_keys`] may raise the score whatever the
    // letters say. This covers equal bases too.
    if ga.word_bits & !gb.word_bits == 0 || gb.word_bits & !ga.word_bits == 0 {
        return true;
    }
    if ga.bytes == gb.bytes && ga.sorted == gb.sorted {
        return true;
    }
    // The margin keeps rounding from ruling out a score that lands on the floor.
    let needed = floor - MAX_BONUS - 1e-9;
    if ga.bytes < 2 || gb.bytes < 2 {
        return needed <= 0.0;
    }
    // The similarity is `2 * shared / total`, and `shared` is at most what either name has, less
    // one for each bit only it sets (each stands for a bigram the other does not have). The
    // cheapest of those bounds goes first.
    let total = needed * (ga.bytes + gb.bytes - 2) as f64;
    let enough = |shared: usize| (2 * shared) as f64 >= total;
    let without = |mine: &Grams, other: &Grams| mine.sorted.len() - (mine.bigram_bits & !other.bigram_bits).count_ones() as usize;
    enough(ga.sorted.len().min(gb.sorted.len())) && enough(without(ga, gb)) && enough(without(gb, ga))
}

/// Every title AniList knows the show by.
pub fn media_titles(media: &Media) -> Vec<&str> {
    let mut titles: Vec<&str> = Vec::with_capacity(4 + media.synonyms.len());
    titles.push(&media.title_romaji);
    if let Some(t) = &media.title_english {
        titles.push(t);
    }
    if let Some(t) = &media.title_native {
        titles.push(t);
    }
    titles.extend(media.synonyms.iter().map(String::as_str));
    titles
}

/// Every reading of one media title that scoring compares a folder name with.
pub struct TitleKeys {
    pub key: TitleKey,
    /// "Konosuba 3": the sequel number may be the season a folder names.
    pub numbered: Option<Box<TitleKey>>,
    pub bracketed: Option<Box<TitleKey>>,
}

/// A fast non-cryptographic hasher (the rustc "Fx" mix) for the memo: a pass looks titles up
/// hundreds of thousands of times, and SipHash's per-byte cost showed up in profiles.
#[derive(Default)]
struct FxHasher(u64);

impl std::hash::Hasher for FxHasher {
    fn write(&mut self, bytes: &[u8]) {
        let (words, rest) = bytes.as_chunks::<8>();
        for w in words {
            self.add(u64::from_le_bytes(*w));
        }
        for &b in rest {
            self.add(u64::from(b));
        }
    }
    fn write_u8(&mut self, b: u8) {
        self.add(u64::from(b));
    }
    fn finish(&self) -> u64 {
        self.0
    }
}

impl FxHasher {
    fn add(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
}

type Memo = HashMap<String, Rc<TitleKeys>, std::hash::BuildHasherDefault<FxHasher>>;

thread_local! {
    static KEY_MEMO: RefCell<(usize, Memo)> = RefCell::new((0, Memo::default()));
}

/// While one of these lives, [`title_keys`] remembers the keys it computes on this thread, so a
/// matching pass over a whole library works out each media title once. Dropping the last one
/// frees the memory.
pub struct KeyMemo(());

impl KeyMemo {
    pub fn new() -> KeyMemo {
        KEY_MEMO.with(|m| m.borrow_mut().0 += 1);
        KeyMemo(())
    }
}

impl Default for KeyMemo {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for KeyMemo {
    fn drop(&mut self) {
        KEY_MEMO.with(|m| {
            let mut m = m.borrow_mut();
            m.0 -= 1;
            if m.0 == 0 {
                let mut entries: Vec<(String, Rc<TitleKeys>)> = std::mem::take(&mut m.1).into_iter().collect();
                entries.sort_by_key(|(_, keys)| Rc::as_ptr(keys));
                drop(entries);
            }
        });
    }
}

/// The keys of a media title, from the memo of the live [`KeyMemo`] when there is one.
pub fn title_keys(title: &str) -> Rc<TitleKeys> {
    let compute = || {
        let key = title_key(title);
        let numbered = key.trailing_number_as_season().map(Box::new);
        Rc::new(TitleKeys { key, numbered, bracketed: bracketed_title_key(title).map(Box::new) })
    };
    KEY_MEMO.with(|m| {
        if m.borrow().0 == 0 {
            return compute();
        }
        if let Some(k) = m.borrow().1.get(title) {
            return k.clone();
        }
        let k = compute();
        m.borrow_mut().1.insert(title.to_string(), k.clone());
        k
    })
}

/// A media with the keys of its titles, worked out once and scored against many folders.
pub(crate) struct Candidate<'a> {
    pub media: &'a Media,
    pub keys: Vec<Rc<TitleKeys>>,
}

impl<'a> Candidate<'a> {
    pub(crate) fn new(media: &'a Media) -> Self {
        Candidate { media, keys: media_titles(media).into_iter().map(title_keys).collect() }
    }

    /// [`score_media`], skipping the pairs of names that cannot reach `floor`: the result is exact
    /// when it is `floor` or more, and below `floor` otherwise (`f64::MIN` when all were skipped).
    pub(crate) fn score(&self, disk_names: &[TitleKey], floor: f64) -> f64 {
        let media = self.media;
        let year = media.season_year.or(media.start_year);
        // AniList lists some films cut into episodes as series ("Love is War Movie", 4 episodes).
        let film = is_film_like(media)
            || (disk_names.iter().any(|k| k.movie) && self.keys.iter().any(|k| k.key.movie));
        // A series title in the file cannot override an explicit film folder,
        // even at the lower confidence threshold used for cached searches.
        if !film && disk_names.first().is_some_and(|k| k.movie) {
            return 0.0;
        }
        let one = |disk: &TitleKey, key: &TitleKey| {
            if may_reach(disk, key, floor) { score_one(disk, key, year, film) } else { f64::MIN }
        };
        let mut best = f64::MIN;
        for keys in &self.keys {
            for disk in disk_names {
                let mut score = one(disk, &keys.key);
                if let Some(key) = &keys.numbered {
                    score = score.max(one(disk, key));
                }
                if let Some(key) = &keys.bracketed {
                    // "Fate/stay night" is only part of "Fate/stay night [Unlimited Blade Works]".
                    if !disk.brackets && key.base != keys.key.base {
                        score = score.min(0.8);
                    }
                    score = score.max(one(disk, key));
                }
                best = best.max(score);
            }
        }
        best
    }
}

/// The best score of any of the names found on disk against any of the media's titles.
pub fn score_media(disk_names: &[TitleKey], media: &Media) -> f64 {
    Candidate::new(media).score(disk_names, f64::MIN)
}

/// Whether an entry is one feature (a film, a one-episode special, an OVA) rather than a series.
fn is_film_like(media: &Media) -> bool {
    media.is_single_feature() || matches!(media.format.as_deref(), Some("SPECIAL" | "OVA"))
}

/// One name found on disk against one title of a media (`year`: the media's own year; `film`:
/// see [`is_film_like`]).
fn score_one(disk: &TitleKey, key: &TitleKey, year: Option<i32>, film: bool) -> f64 {
    let mut s = score_keys(disk, key);
    // "Title the Movie" is never a television series (low enough that a search does not take it
    // either), and a folder that does not say "Movie" is a little less likely to be the entry
    // whose title does ("Title" and "Title Movie (1988)").
    if disk.movie && !film {
        s -= 0.3;
    } else if key.movie && !disk.movie {
        s -= 0.05;
    }
    // The folder names a year the title does not: compare with the show's own year.
    if disk.year.is_some() && key.year.is_none() {
        if disk.year == year {
            s += 0.03;
        } else if year.is_some() {
            s -= 0.1;
        }
    }
    s
}

/// A score this high is taken without asking.
pub const CONFIDENT: f64 = 0.86;

/// Picks the media that best fits the names on disk, if any fits well enough.
pub fn best_match<'a>(
    disk_names: &[TitleKey],
    candidates: impl IntoIterator<Item = &'a Media>,
    threshold: f64,
) -> Option<(&'a Media, f64)> {
    best_match_with(disk_names, candidates, threshold, |_| true)
}

/// What an implausible candidate loses: enough to break a tie, never enough to beat a better name.
pub const IMPLAUSIBLE_PENALTY: f64 = 0.03;

/// [`best_match`] with a tie-breaker: `plausible` says whether the folder's contents can be that
/// media (for example its episode numbers fit the media's episode count). An implausible media
/// loses [`IMPLAUSIBLE_PENALTY`], so it only loses ties and near ties.
pub fn best_match_with<'a>(
    disk_names: &[TitleKey],
    candidates: impl IntoIterator<Item = &'a Media>,
    threshold: f64,
    plausible: impl Fn(&Media) -> bool,
) -> Option<(&'a Media, f64)> {
    let candidates: Vec<Candidate<'a>> = candidates.into_iter().map(Candidate::new).collect();
    best_candidate(disk_names, &candidates, threshold, plausible)
}

/// [`best_match_with`] over candidates whose keys are already worked out.
pub(crate) fn best_candidate<'a>(
    disk_names: &[TitleKey],
    candidates: &[Candidate<'a>],
    threshold: f64,
    plausible: impl Fn(&Media) -> bool,
) -> Option<(&'a Media, f64)> {
    // Only entries scoring `threshold - 0.05` or more can change the result: the winner needs
    // `threshold`, it ranks at most IMPLAUSIBLE_PENALTY (0.03) below that, and its rivals are
    // those ranked within 0.02 of it. Lower scores need not be exact.
    let floor = threshold - 0.06;
    // (candidate, raw score, score used for ranking)
    let mut scored: Vec<(&Candidate<'a>, f64, f64)> = candidates
        .iter()
        .filter_map(|c| {
            let raw = c.score(disk_names, floor);
            (raw > f64::MIN).then(|| (c, raw, if plausible(c.media) { raw } else { raw - IMPLAUSIBLE_PENALTY }))
        })
        .collect();
    scored.sort_by(|a, b| b.2.total_cmp(&a.2));
    let &(best, raw, ranked) = scored.first()?;
    if raw < threshold {
        return None;
    }
    // Two different shows that fit equally well: let the user decide. (An exact tie is a tie too:
    // taking the first one in list order is how a sequel got linked to its first season.)
    if let Some(&(second, _, second_ranked)) = scored.get(1)
        && second.media.id != best.media.id
        && ranked - second_ranked < 0.02
    {
        return decided_by_folder_name(disk_names, &scored, ranked, threshold);
    }
    Some((best.media, raw))
}

/// How much better the folder's own name must fit one of the tied entries than the others for
/// the name to settle a tie the files' titles could not.
const FOLDER_LEAD: f64 = 0.1;

/// A tie between entries the files' titles fit alike (a folder "Show OVA" holds "Show - 01", the
/// files' title being the series') settled by the folder's own name, the first of `disk_names`: the
/// entry it fits clearly better, if it is also a confident match.
fn decided_by_folder_name<'a>(
    disk_names: &[TitleKey],
    scored: &[(&Candidate<'a>, f64, f64)],
    best_ranked: f64,
    threshold: f64,
) -> Option<(&'a Media, f64)> {
    // Only when every title the files give is part of the folder's name ("Show" in "Show OVA"): a
    // folder and files that name two unrelated shows are for the user to settle.
    let own_base = &disk_names.first()?.base;
    if disk_names.len() < 2 || !disk_names[1..].iter().all(|k| k.base == *own_base || contained_words(&k.base, own_base)) {
        return None;
    }
    let mut tied: Vec<(&Media, f64, f64)> = scored
        .iter()
        .take_while(|(_, _, ranked)| best_ranked - ranked < 0.02)
        .map(|&(c, raw, _)| (c.media, raw, c.score(&disk_names[..1], f64::MIN)))
        .collect();
    tied.sort_by(|a, b| b.2.total_cmp(&a.2));
    let (m, raw, own) = tied[0];
    let runner_up = tied.get(1).map_or(f64::MIN, |t| t.2);
    (own - runner_up >= FOLDER_LEAD && own >= threshold && raw >= threshold).then_some((m, raw))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn similarity_matches_the_reference_implementation() {
        let names = ["", "a", "ab", "aoashi", "ao ashi", "sousou no frieren", "frieren", "86 eighty six", "ひとり", "ぼっち ざ ろっく", "aaaa", "aaab"];
        for a in names {
            for b in names {
                let squeezed = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>();
                let want = if a == b {
                    1.0
                } else if squeezed(a) == squeezed(b) {
                    0.99
                } else {
                    strsim::sorensen_dice(a, b)
                };
                let key = |base: &str| TitleKey {
                    base: base.to_string(),
                    season: None,
                    season_end: None,
                    part: None,
                    year: None,
                    exact: String::new(),
                    sanitized: false,
                    bare_part: false,
                    movie: false,
                    brackets: false,
                    grams: Grams::of(base),
                };
                assert_eq!(similarity(&key(a), &key(b)), want, "{a:?} vs {b:?}");
            }
        }
    }

    #[test]
    fn skipping_hopeless_pairs_does_not_change_the_best_match() {
        let titles = [
            "Sousou no Frieren", "Frieren: Beyond Journey's End", "葬送のフリーレン", "Sousou no Frieren 2nd Season",
            "Aoashi", "Aoashi Season 2", "Ao Ashi", "Blue Box", "Ao no Hako", "アオのハコ",
            "Mob Psycho 100", "Mob Psycho 100 II", "Steins;Gate", "Steins;Gate 0", "Love Live!", "Love Live! Sunshine!!",
            "K-ON!", "K-ON!!", "Nana", "86", "86 Eighty Six", "Kaiju No. 8", "Zom 100", "Overlord", "Overlord II", "Overlord 3",
            "[Oshi no Ko]", "[Oshi no Ko] 2nd Season", "Fate/stay night [Unlimited Blade Works]", "Fate/stay night",
            "SPY×FAMILY", "SPY×FAMILY Part 2", "Spy x Family Season 1 Part 2", "Mushoku Tensei Season 2 Part 2",
            "STEEL BALL RUN JoJo's Bizarre Adventure 2nd - 3rd STAGE", "JoJo's Bizarre Adventure", "Uma Musume: BNW no Chikai",
            "Uma Musume Pretty Derby - BNW no Chikai", "Ranma 1/2 (2024)", "Ranma½", "Paprika", "Paprika Movie",
            "Grand Blue", "Grand Blue Dreaming", "Ya", "A", "Girls Band Cry", "ぼっち・ざ・ろっく！", "Bocchi the Rock!",
            "Kizumonogatari Part 2: Nekketsu", "Kizumonogatari Part 2", "Title - Subtitle?", "Title: Subtitle",
        ];
        let media: Vec<Media> = titles
            .iter()
            .enumerate()
            .map(|(i, &t)| Media {
                id: i as i32,
                title_romaji: t.to_string(),
                synonyms: if i % 5 == 0 { vec![titles[(i * 7 + 3) % titles.len()].to_string()] } else { Vec::new() },
                format: (i % 11 == 0).then(|| "MOVIE".to_string()),
                season_year: (i % 3 == 0).then_some(2024),
                ..Media::default()
            })
            .collect();
        let all: Vec<Candidate> = media.iter().map(Candidate::new).collect();
        let plausible = |m: &Media| m.id % 4 != 0;
        let (mut found, mut skipped) = (0, 0);
        for (i, name) in titles.iter().enumerate() {
            let dotted = title_key(&titles[(i + 1) % titles.len()].replace(' ', "."));
            for suffix in ["", " Season 2", " (2024)", " Movie", " Part 2", " OVA"] {
                let disks = [title_key(&format!("{name}{suffix}")), dotted.clone()];
                for names in [&disks[..1], &disks[..]] {
                    for threshold in [0.72, CONFIDENT] {
                        let floor = threshold - 0.06;
                        // The same choice made from exact scores.
                        let mut scored: Vec<(&Candidate, f64, f64)> = all
                            .iter()
                            .map(|c| {
                                let raw = c.score(names, f64::MIN);
                                let floored = c.score(names, floor);
                                assert!(floored == raw || (floored < floor && raw < floor), "{name}{suffix}");
                                skipped += usize::from(floored != raw);
                                (c, raw, if plausible(c.media) { raw } else { raw - IMPLAUSIBLE_PENALTY })
                            })
                            .collect();
                        scored.sort_by(|a, b| b.2.total_cmp(&a.2));
                        let (best, raw, ranked) = scored[0];
                        let want = if raw < threshold {
                            None
                        } else if ranked - scored[1].2 < 0.02 {
                            decided_by_folder_name(names, &scored, ranked, threshold)
                        } else {
                            Some((best.media, raw))
                        };
                        let got = best_match_with(names, &media, threshold, plausible);
                        assert_eq!(got.map(|(m, s)| (m.id, s)), want.map(|(m, s)| (m.id, s)), "{name}{suffix} {threshold}");
                        found += usize::from(got.is_some());
                    }
                }
            }
        }
        assert!(found > 100 && skipped > 1000, "{found} {skipped}");
    }

    #[test]
    fn plain_letters_are_letters_that_never_change() {
        for c in (char::MIN..=char::MAX).filter(|&c| is_plain_letter(c)) {
            assert!(c.is_alphanumeric() && !c.is_ascii(), "{c:?}");
            assert!(c.to_lowercase().eq([c]) && fold_accent(c) == c, "{c:?}");
        }
    }

    #[test]
    fn a_gate_never_hides_a_title_marker() {
        type Gate = fn(&str) -> bool;
        let gates: [(&Pattern, Gate); 6] = [
            (&SCENE_GROUP, may_have_scene_group),
            (&RELEASE_NOISE, may_have_release_tag),
            (&YEAR, |s| has_digit_run(s, 4)),
            (&SEASON_RANGE, |s| parse::ordinals(s) >= 2),
            (&PART, may_name_part),
            (&SEASON, may_have_season_marker),
        ];
        let mut matched = [0; 6];
        for name in parse::random_names() {
            for (i, (pattern, gate)) in gates.iter().enumerate() {
                if pattern.is_match(&name) {
                    assert!(gate(&name), "{} in {name:?}", pattern.get().as_str());
                    matched[i] += 1;
                }
            }
        }
        assert!(matched.iter().all(|&n| n > 0), "{matched:?}");
    }

    #[test]
    fn keys() {
        let k = title_key("Blue Box Season 2");
        assert_eq!((k.base.as_str(), k.season), ("blue box", Some(2)));
        let k = title_key("Ao no Hako 2nd Season");
        assert_eq!((k.base.as_str(), k.season), ("ao no hako", Some(2)));
        let k = title_key("Ao Ashi S2");
        assert_eq!((k.base.as_str(), k.season), ("ao ashi", Some(2)));
        let k = title_key("Ranma1-2 (2024) Season 3");
        assert_eq!((k.base.as_str(), k.season, k.year), ("ranma1 2", Some(3), Some(2024)));
        let k = title_key("Ranma1/2 (2024) Season 3");
        assert_eq!((k.base.as_str(), k.season, k.year), ("ranma1 2", Some(3), Some(2024)));
        let k = title_key("Overlord II");
        assert_eq!((k.base.as_str(), k.season), ("overlord", Some(2)));
        let k = title_key("STEEL BALL RUN JoJo's Bizarre Adventure 2nd - 3rd STAGE");
        assert_eq!((k.base.as_str(), k.season, k.season_end), ("steel ball run jojos bizarre adventure", Some(2), Some(3)));
        let k = title_key("JoJo no Kimyou na Bouken: Steel Ball Run - 2nd & 3rd STAGE");
        assert_eq!((k.season, k.season_end), (Some(2), Some(3)));
        let k = title_key("STEEL BALL RUN JoJo's Bizarre Adventure 1st STAGE");
        assert_eq!((k.season, k.season_end), (Some(1), None));
        let k = title_key("Mushoku Tensei Part 2");
        assert_eq!((k.base.as_str(), k.season), ("mushoku tensei", Some(2)));
        let k = title_key("Title 2nd Cour");
        assert_eq!((k.base.as_str(), k.season), ("title", Some(2)));
        let k = title_key("JoJo's Bizarre Adventure 3rd Stage");
        assert_eq!((k.base.as_str(), k.season), ("jojos bizarre adventure", Some(3)));
    }

    #[test]
    fn seasons_must_agree() {
        let disk = title_key("Aoashi Season 2");
        assert!(score_keys(&disk, &title_key("Aoashi Season 2")) > CONFIDENT);
        assert!(score_keys(&disk, &title_key("Aoashi")) < 0.72);
        let disk = title_key("Frieren");
        let frieren_score = score_keys(&disk, &title_key("Sousou no Frieren"));
        // An abbreviation is close enough to find in search, never close enough to auto-link.
        assert!(frieren_score >= 0.72 && frieren_score < CONFIDENT);
    }

    #[test]
    fn a_partial_name_does_not_auto_link_a_spinoff() {
        for (disk, entry) in [
            ("Love Live! Sunshine!!", "Love Live!"),
            ("Steins;Gate 0", "Steins;Gate"),
            ("Sword Art Online Alternative: Gun Gale Online", "Sword Art Online"),
            ("Frieren", "Sousou no Frieren"),
        ] {
            let score = score_keys(&title_key(disk), &title_key(entry));
            assert!(score < CONFIDENT, "{disk} -> {entry}: {score}");
        }
        // The same name still matches itself, and an exact entry beats the partial one.
        assert!(score_keys(&title_key("Steins;Gate 0"), &title_key("Steins;Gate 0")) >= CONFIDENT);
    }

    #[test]
    fn split_cour_does_not_collide_with_plain_season() {
        let s2 = title_key("Mushoku Tensei Season 2");
        let s2p2 = title_key("Mushoku Tensei Season 2 Part 2");
        assert_eq!((s2.season, s2.part), (Some(2), None));
        assert_eq!((s2p2.season, s2p2.part), (Some(2), Some(2)));
        assert!(score_keys(&s2, &s2) >= CONFIDENT);
        assert!(score_keys(&s2, &s2p2) < CONFIDENT);
        assert!(score_keys(&s2p2, &s2p2) >= CONFIDENT);
        assert!(score_keys(&s2p2, &s2) < CONFIDENT);

        let spyx_s1p2 = title_key("Spy x Family Season 1 Part 2");
        let spyx_p1 = title_key("SPY×FAMILY");
        let spyx_p2 = title_key("SPY×FAMILY Part 2");
        assert_eq!((spyx_s1p2.season, spyx_s1p2.part), (Some(1), Some(2)));
        assert!(score_keys(&spyx_s1p2, &spyx_p1) < CONFIDENT);
        assert!(score_keys(&spyx_s1p2, &spyx_p2) >= CONFIDENT);
        // The entry spelled "Part 2" alone knows no season: it is the second part of season 1.
        assert!(score_keys(&spyx_p2, &spyx_s1p2) >= CONFIDENT);
    }

    #[test]
    fn release_tags_are_stripped_before_season_and_short_titles_match() {
        let mob = title_key("Mob Psycho 100 II [BD 1080p]");
        assert_eq!((mob.base.as_str(), mob.season), ("mob psycho 100", Some(2)));
        assert!(score_keys(&mob, &title_key("Mob Psycho 100 II")) >= CONFIDENT);

        let nana = title_key("[Judas] Nana [BD 1080p]");
        assert_eq!(nana.base, "nana");
        assert!(score_keys(&nana, &title_key("Nana")) >= CONFIDENT);

        let kon = title_key("K-On! [1080p]");
        assert_eq!(kon.base, "k on");
        assert!(score_keys(&kon, &title_key("K-ON!")) >= CONFIDENT);
    }

    #[test]
    fn numbers_inside_titles_stay_titles() {
        for title in ["86", "Mob Psycho 100", "Kaiju No. 8", "Zom 100"] {
            let key = title_key(title);
            assert_eq!(key.season, None, "{title}");
            assert_eq!(key.base, simplify(title), "{title}");
        }
        assert_eq!(title_key("86 Eighty Six").base, "86 eighty six");
    }
}
