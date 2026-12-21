//! Folder names a downloader writes, round-tripped through the matcher.
//!
//! `data/naming_corpus.json` holds AniList's 500 most popular finished anime (titles, synonyms,
//! format, year and episode count; ids are renumbered). For each entry the test builds the
//! folder a downloader would save it in (the title made safe as a directory name: `:` becomes
//! ` - `, a slash between words a hyphen, `?` and quotes disappear), with the files a release group
//! would put in it, and asks `match_locally` for the entry. Every folder is matched against the
//! whole corpus as the list, so every sequel, film and spin-off is a rival.
//!
//! Several naming schemes are tried (exact titles, romaji files, synonyms, scene and fansub
//! decorations, a release year, a title cut before its subtitle, the native title).
//!
//! Outcomes, per folder:
//! - correct: linked to the entry the name came from;
//! - wrong: linked to another entry, or to any entry when the name belongs to none of them;
//! - unresolved: not linked (left for a search or the user);
//! - ambiguous: another entry has the same folder name; linking one of them is a guess, not
//!   wrong, and leaving it unlinked is right.
//!
//! The test fails on any wrong link and on a drop in correct links; the counts are printed with
//! `--nocapture` and the entries behind them with `TANA_CORPUS_VERBOSE=1`.

use std::path::PathBuf;

use serde::Deserialize;
use tana_core::library::{link_key, match_locally};
use tana_core::model::{Cache, ListEntry, ListStatus, Media, UserData};
use tana_core::parse::parse_file_name;
use tana_core::scan::{FolderScan, VideoFile};

#[derive(Deserialize)]
struct Entry {
    id: i32,
    romaji: String,
    english: Option<String>,
    native: Option<String>,
    synonyms: Vec<String>,
    format: Option<String>,
    year: Option<i32>,
    episodes: Option<u32>,
}

fn corpus() -> Vec<Media> {
    let entries: Vec<Entry> = serde_json::from_str(include_str!("data/naming_corpus.json")).unwrap();
    entries
        .into_iter()
        .map(|e| Media {
            id: e.id,
            title_romaji: e.romaji,
            title_english: e.english,
            title_native: e.native,
            synonyms: e.synonyms,
            format: e.format,
            season_year: e.year,
            episodes: e.episodes,
            ..Default::default()
        })
        .collect()
}

fn cache_of(list: &[Media]) -> Cache {
    let mut cache = Cache::default();
    for m in list {
        cache.media.insert(m.id, m.clone().into());
        cache.list.push(ListEntry { media_id: m.id, status: ListStatus::Planning, progress: 0, updated_at: 0 });
    }
    cache
}

/// A title as a directory name, the way a downloader saves it.
fn directory_name(title: &str) -> String {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let mut joined = String::new();
    let (mut previous, mut in_joined_word) = (None::<char>, false);
    let mut chars = title.chars().peekable();
    while let Some(c) = chars.next() {
        let between_words = previous.is_some_and(is_word) && chars.peek().copied().is_some_and(is_word);
        if c == '/' && between_words && !in_joined_word {
            joined.push('-');
            in_joined_word = true;
        } else {
            in_joined_word &= is_word(c);
            joined.push(c);
        }
        previous = Some(c);
    }
    let mut s = String::new();
    let mut chars = joined.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '/' | '\\' | '|' => s.push_str(" - "),
            ':' => {
                while chars.next_if(|c| c.is_whitespace()).is_some() {}
                s.push_str(" - ");
            }
            '<' | '>' | '"' | '?' | '*' => {}
            c if c.is_control() => {}
            c => s.push(c),
        }
    }
    // "a - - b" is one separator.
    let words: Vec<&str> = s.split_whitespace().collect();
    let mut out: Vec<&str> = Vec::new();
    for w in words {
        if w == "-" && out.last() == Some(&"-") {
            continue;
        }
        out.push(w);
    }
    let name = out.join(" ");
    let name = name.trim_matches([' ', '.']);
    if name.is_empty() { "Anime".into() } else { name.into() }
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

fn folder(name: &str, files: &[String]) -> FolderScan {
    let mut files: Vec<std::sync::Arc<VideoFile>> = files.iter().map(|n| video(name, n).into()).collect();
    files.sort_by_key(|f| (f.parsed.episode, f.parsed.version));
    FolderScan { path: PathBuf::from("/lib").join(name), name: name.into(), files, modified: 1, category: String::new() }
}

/// What a fansub group's release of `m` holds: the first episodes (at most three, never more than
/// the entry has), or the one film file.
fn release_files(m: &Media, group_title: &str) -> Vec<String> {
    if m.is_single_feature() {
        return vec![format!("[SubsPlease] {group_title} (1080p) [ABCD1234].mkv")];
    }
    let n = m.episodes.map_or(3, |e| e.min(3));
    (1..=n).map(|e| format!("[SubsPlease] {group_title} - {e:02} (1080p) [ABCD1234].mkv")).collect()
}

/// Lower case words only: two names that differ in punctuation or case are the same name.
fn words(s: &str) -> String {
    tana_core::matcher::simplify(&directory_name(s))
}

/// One folder to match: its name, its files, and the name an entry must carry to be its owner.
struct Case {
    folder: String,
    files: Vec<String>,
    /// The entry the case came from.
    from: i32,
    /// Owners are the entries with a title or synonym equal to this (or, for a `prefix` case,
    /// starting with it).
    key: String,
    prefix: bool,
    /// A release year in the folder name: only entries of that year own it.
    year: Option<i32>,
}

type Scheme = (&'static str, fn(&Media) -> Option<Case>);

fn case(m: &Media, folder: String, files: Vec<String>, key: &str, prefix: bool) -> Option<Case> {
    Some(Case { folder, files, from: m.id, key: words(key), prefix, year: None })
}

fn english(m: &Media) -> &str {
    m.title_english.as_deref().unwrap_or(&m.title_romaji)
}

fn latin_words(s: &str) -> bool {
    s.is_ascii() && s.split_whitespace().count() >= 2 && s.chars().filter(|c| c.is_alphabetic()).count() >= 6
}

/// A title as scene releases spell it: dots for spaces.
fn dotted(title: &str) -> String {
    directory_name(title).replace(' ', ".")
}

fn s_english(m: &Media) -> Option<Case> {
    case(m, directory_name(english(m)), vec![], english(m), false)
}
fn s_romaji(m: &Media) -> Option<Case> {
    case(m, directory_name(&m.title_romaji), vec![], &m.title_romaji, false)
}
fn s_english_romaji_files(m: &Media) -> Option<Case> {
    case(m, directory_name(english(m)), release_files(m, &directory_name(&m.title_romaji)), english(m), false)
}
fn s_english_english_files(m: &Media) -> Option<Case> {
    case(m, directory_name(english(m)), release_files(m, &directory_name(english(m))), english(m), false)
}
fn s_native(m: &Media) -> Option<Case> {
    let native = m.title_native.as_deref()?;
    case(m, directory_name(native), vec![], native, false)
}
fn s_synonym(m: &Media) -> Option<Case> {
    let synonym = m.synonyms.iter().find(|s| latin_words(s))?;
    case(m, directory_name(synonym), vec![], synonym, false)
}
fn s_scene(m: &Media) -> Option<Case> {
    let name = format!("{}.{}.1080p.BluRay.x264-GROUP", dotted(english(m)), m.season_year?);
    Some(Case { year: m.season_year, ..case(m, name, vec![], english(m), false)? })
}
fn s_fansub(m: &Media) -> Option<Case> {
    let name = format!("[Group] {} (BD 1080p HEVC) [Dual Audio]", directory_name(&m.title_romaji));
    case(m, name, vec![], &m.title_romaji, false)
}
fn s_year(m: &Media) -> Option<Case> {
    let name = format!("{} ({})", directory_name(english(m)), m.season_year?);
    Some(Case { year: m.season_year, ..case(m, name, vec![], english(m), false)? })
}
/// "Kaguya-sama: Love is War" saved as "Kaguya-sama": a title cut before its subtitle.
fn s_cut(m: &Media) -> Option<Case> {
    let title = english(m);
    let (head, tail) = title.split_once(": ")?;
    if head.split_whitespace().count() < 2 || tail.split_whitespace().count() < 2 {
        return None;
    }
    case(m, directory_name(head), vec![], head, true)
}

const SCHEMES: &[Scheme] = &[
    ("english name", s_english),
    ("romaji name", s_romaji),
    ("english name, romaji files", s_english_romaji_files),
    ("english name, english files", s_english_english_files),
    ("native name", s_native),
    ("synonym name", s_synonym),
    ("scene release", s_scene),
    ("fansub batch", s_fansub),
    ("english name (year)", s_year),
    ("title cut before subtitle", s_cut),
];

#[derive(Default)]
struct Tally {
    correct: Vec<String>,
    wrong: Vec<String>,
    unresolved: Vec<String>,
    ambiguous_linked: Vec<String>,
    ambiguous_unresolved: Vec<String>,
}

impl Tally {
    fn total(&self) -> usize {
        self.correct.len() + self.wrong.len() + self.unresolved.len() + self.ambiguous_linked.len() + self.ambiguous_unresolved.len()
    }

    fn line(&self, scheme: &str) -> String {
        format!(
            "{scheme:<28} {:>3} folders: correct {:>3}  wrong {:>3}  unresolved {:>3}  ambiguous (linked {:>2}, left {:>2})",
            self.total(),
            self.correct.len(),
            self.wrong.len(),
            self.unresolved.len(),
            self.ambiguous_linked.len(),
            self.ambiguous_unresolved.len(),
        )
    }
}

fn run_scheme(list: &[Media], cache: &Cache, make: fn(&Media) -> Option<Case>) -> Tally {
    // Every name an entry goes by, for the owners of a case.
    let names: Vec<(i32, Option<i32>, Vec<String>)> = list
        .iter()
        .map(|m| {
            let titles = [Some(m.title_romaji.as_str()), m.title_english.as_deref(), m.title_native.as_deref()];
            let all = titles.into_iter().flatten().chain(m.synonyms.iter().map(String::as_str));
            (m.id, m.season_year, all.map(words).collect())
        })
        .collect();
    let mut tally = Tally::default();
    for m in list {
        let Some(c) = make(m) else { continue };
        let owners: Vec<i32> = names
            .iter()
            .filter(|(_, year, all)| {
                (c.year.is_none() || c.year == *year)
                    && all.iter().any(|n| *n == c.key || (c.prefix && n.starts_with(&c.key) && n[c.key.len()..].starts_with(' ')))
            })
            .map(|(id, _, _)| *id)
            .collect();
        assert!(owners.contains(&c.from), "{:?} is not named like its own entry", c.folder);
        let scan = folder(&c.folder, &c.files);
        let mut user = UserData::default();
        match_locally(std::slice::from_ref(&scan), cache, &mut user);
        let got = user.links.get(&link_key(&scan.path)).and_then(|l| l.media_id);
        let line = format!("{:?} (entry {}, owners {owners:?}) -> {got:?}", c.folder, c.from);
        match (got, owners.as_slice()) {
            (Some(id), [only]) if id == *only => tally.correct.push(line),
            (Some(id), owners) if owners.len() > 1 && owners.contains(&id) => tally.ambiguous_linked.push(line),
            (Some(_), _) => tally.wrong.push(line),
            (None, [_]) => tally.unresolved.push(line),
            (None, _) => tally.ambiguous_unresolved.push(line),
        }
    }
    tally
}

#[test]
fn downloader_folder_names_find_their_entry() {
    let list = corpus();
    let cache = cache_of(&list);
    let verbose = std::env::var_os("TANA_CORPUS_VERBOSE").is_some();
    let tallies: Vec<(&str, Tally)> = std::thread::scope(|s| {
        let handles: Vec<_> = SCHEMES.iter().map(|&(name, make)| (name, { let (list, cache) = (&list, &cache); s.spawn(move || run_scheme(list, cache, make)) })).collect();
        handles.into_iter().map(|(name, h)| (name, h.join().unwrap())).collect()
    });
    let (mut correct, mut wrong, mut unresolved) = (0, 0, 0);
    for (name, t) in &tallies {
        println!("{}", t.line(name));
        if verbose {
            for (label, lines) in [("WRONG", &t.wrong), ("UNRESOLVED", &t.unresolved), ("AMBIGUOUS LINKED", &t.ambiguous_linked)] {
                for l in lines {
                    println!("    {label} {l}");
                }
            }
        }
        correct += t.correct.len();
        wrong += t.wrong.len();
        unresolved += t.unresolved.len();
    }
    println!("{:<28} correct {correct}  wrong {wrong}  unresolved {unresolved}", "ALL SCHEMES");

    // A wrong link shows a show under the wrong poster and its progress: never acceptable.
    let wrongs: Vec<&String> = tallies.iter().flat_map(|(_, t)| &t.wrong).collect();
    assert!(wrongs.is_empty(), "wrong links:\n{}", wrongs.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("\n"));
    // The counts reached so far; move them only when matching improves. The unresolved left are
    // titles cut before their subtitle, since a partial name is never linked without a search, and
    // two names whose brackets could hold a tag or a part of the title.
    assert!(correct >= CORRECT_FLOOR, "only {correct} correct links, expected at least {CORRECT_FLOOR}");
    assert!(unresolved <= UNRESOLVED_CEILING, "{unresolved} unresolved, expected at most {UNRESOLVED_CEILING}");
}

const CORRECT_FLOOR: usize = 4265;
const UNRESOLVED_CEILING: usize = 14;
