//! Deciding which AniList entry a folder holds.
//!
//! Titles are reduced to a comparable key: lower case, punctuation gone, and the season pulled out
//! into its own number ("Blue Box Season 2", "Ao no Hako 2nd Season" and "Blue Box S2" all become
//! `blue box` + season 2). Two titles then match when their keys are close and their seasons agree.

use std::sync::LazyLock;

use regex_lite::Regex;

use crate::model::Media;

#[derive(Debug, Clone, PartialEq)]
pub struct TitleKey {
    pub base: String,
    /// The season (or stage, part, cour) named; for a span ("2nd - 3rd STAGE") its first number.
    pub season: Option<u32>,
    /// The last number of a span of seasons ("2nd & 3rd STAGE" is 2 to 3).
    pub season_end: Option<u32>,
    pub year: Option<i32>,
}

static YEAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\((\d{4})\)|\b((?:19|20)\d{2})\b").unwrap());
static SEASON: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?ix)
        \b(?:season|saison|temporada|staffel)\s*(\d{1,2})\b
      | \b(\d{1,2})(?:st|nd|rd|th)\s+(?:season|stage|part|cour)\b
      | \bstage\s*(\d{1,2})\b
      | \bs(\d{1,2})\b
      | \b(?:part|cour)\s*(\d{1,2})\b
      | \b(ii|iii|iv|v|vi)\s*$
      | \b(second|third|fourth|fifth)\s+season\b",
    )
    .unwrap()
});

/// "2nd - 3rd STAGE", "2nd & 3rd Stage": the seasons a title (or a folder) covers.
static SEASON_RANGE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b(\d{1,2})(?:st|nd|rd|th)\s*(?:[-–&+]|and|to)\s*(\d{1,2})(?:st|nd|rd|th)\s+(?:season|stage|part|cour)s?\b",
    )
    .unwrap()
});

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

/// Lower case, letters and digits only, words separated by single spaces.
pub fn simplify(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut space = true;
    for c in s.chars() {
        // "Ranma½" and "Ranma 1/2" should meet.
        let c = if c == '½' { ' ' } else { c };
        if c.is_alphanumeric() {
            for lower in c.to_lowercase() {
                out.push(lower);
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
    year: Option<i32>,
}

fn strip_title(title: &str) -> Stripped {
    let mut year = None;
    let without_year = YEAR
        .replace_all(title, |caps: &regex_lite::Captures| {
            year = caps
                .get(1)
                .or(caps.get(2))
                .and_then(|m| m.as_str().parse().ok());
            " "
        })
        .into_owned();

    let mut span: Option<(u32, u32)> = None;
    let without_range = SEASON_RANGE
        .replace_all(&without_year, |caps: &regex_lite::Captures| {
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
        .into_owned();
    let mut season = None;
    let without_season = SEASON
        .replace_all(&without_range, |caps: &regex_lite::Captures| {
            let found = (1..=5)
                .find_map(|i| caps.get(i).and_then(|m| m.as_str().parse().ok()))
                .or_else(|| caps.get(6).and_then(|m| roman(m.as_str())))
                .or_else(|| caps.get(7).and_then(|m| roman(m.as_str())));
            if season.is_none() {
                season = found;
            }
            " "
        })
        .into_owned();

    let (season, season_end) = match span {
        Some((a, b)) => (Some(a), Some(b)),
        None => (season.filter(|&s| s > 0), None),
    };
    Stripped { base: simplify(&without_season), season, season_end, year }
}

pub fn title_key(title: &str) -> TitleKey {
    let Stripped { mut base, season, season_end, year } = strip_title(title);
    if base.is_empty() {
        base = simplify(title);
    }
    TitleKey { base, season, season_end, year }
}

/// Whether `title` carries no show name of its own once season and year markers are removed
/// (for example `"Season 2"`, `"2nd Season"`, `"Part 2"`).
pub fn is_season_only(title: &str) -> bool {
    let s = strip_title(title);
    s.base.is_empty() && s.season.is_some()
}

/// Sørensen–Dice over character bigrams, ignoring spaces; 1.0 for identical strings.
fn similarity(a: &str, b: &str) -> f64 {
    if a == b {
        return 1.0;
    }
    let a: String = a.chars().filter(|c| !c.is_whitespace()).collect();
    let b: String = b.chars().filter(|c| !c.is_whitespace()).collect();
    if a == b {
        return 0.99;
    }
    strsim::sorensen_dice(&a, &b)
}

/// The seasons a key covers; no marker means the first.
fn span_of(key: &TitleKey) -> (u32, u32) {
    let first = key.season.unwrap_or(1);
    (first, key.season_end.unwrap_or(first).max(first))
}

/// How well a name found on disk fits one AniList title, from 0 to about 1.1.
pub fn score_keys(disk: &TitleKey, title: &TitleKey) -> f64 {
    let mut score = similarity(&disk.base, &title.base);
    // A short title fully contained in a longer one ("Frieren" in "Sousou no Frieren") is close.
    if score < 0.9 && disk.base.len() >= 5 && title.base.len() >= 5 {
        let (short, long) = if disk.base.len() < title.base.len() {
            (&disk.base, &title.base)
        } else {
            (&title.base, &disk.base)
        };
        if long.split(' ').collect::<Vec<_>>().windows(short.split(' ').count()).any(|w| w.join(" ") == *short) {
            score = score.max(0.86);
        }
    }
    // Sequel markers tell titles apart: "2nd - 3rd STAGE" is not "1st STAGE", an exact span wins.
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
    match (disk.year, title.year) {
        (Some(a), Some(b)) if a == b => score += 0.05,
        (Some(_), Some(_)) => score -= 0.15,
        _ => {}
    }
    score
}

/// Every title AniList knows the show by.
pub fn media_titles(media: &Media) -> Vec<&str> {
    let mut titles: Vec<&str> = Vec::with_capacity(4 + media.synonyms.len());
    titles.push(&media.title_romaji);
    if let Some(t) = &media.title_english {
        titles.push(t);
    }
    titles.extend(media.synonyms.iter().map(String::as_str));
    titles
}

/// The best score of any of the names found on disk against any of the media's titles.
pub fn score_media(disk_names: &[TitleKey], media: &Media) -> f64 {
    let year = media.season_year.or(media.start_year);
    let mut best = f64::MIN;
    for title in media_titles(media) {
        let key = title_key(title);
        for disk in disk_names {
            let mut s = score_keys(disk, &key);
            // The folder names a year the title does not: compare with the show's own year.
            if disk.year.is_some() && key.year.is_none() {
                if disk.year == year {
                    s += 0.03;
                } else if year.is_some() {
                    s -= 0.1;
                }
            }
            best = best.max(s);
        }
    }
    best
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
    // (media, raw score, score used for ranking)
    let mut scored: Vec<(&Media, f64, f64)> = candidates
        .into_iter()
        .map(|m| {
            let raw = score_media(disk_names, m);
            (m, raw, if plausible(m) { raw } else { raw - IMPLAUSIBLE_PENALTY })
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
        && second.id != best.id
        && ranked - second_ranked < 0.02
    {
        return None;
    }
    Some((best, raw))
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(score_keys(&disk, &title_key("Sousou no Frieren")) >= 0.86);
    }
}
