//! What tana keeps about shows, the user's list and their settings.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

/// One AniList anime, with what the shelf and the show page show.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Media {
    pub id: i32,
    pub title_romaji: String,
    pub title_english: Option<String>,
    pub title_native: Option<String>,
    #[serde(default)]
    pub synonyms: Vec<String>,
    pub format: Option<String>,
    pub status: Option<String>,
    pub episodes: Option<u32>,
    /// Minutes per episode, when AniList knows.
    #[serde(default)]
    pub duration: Option<u32>,
    pub season: Option<String>,
    pub season_year: Option<i32>,
    pub start_year: Option<i32>,
    pub cover_url: Option<String>,
    /// AniList's `large` cover (about 230 px wide): enough for a 1x screen, and a fifth of the
    /// download and decode of `cover_url`.
    #[serde(default)]
    pub cover_large: Option<String>,
    /// AniList's dominant cover colour, `#rrggbb`.
    pub cover_color: Option<String>,
    pub banner_url: Option<String>,
    pub description: Option<String>,
    #[serde(default)]
    pub genres: Vec<String>,
    pub average_score: Option<u32>,
    /// The next episode to air and when (epoch seconds).
    pub next_airing: Option<(u32, i64)>,
    pub site_url: Option<String>,
    /// When this was fetched, epoch seconds.
    #[serde(default)]
    pub fetched_at: i64,
    /// Colours read from the downloaded poster and banner (see `palette`). Kept across AniList
    /// refreshes; old caches load without it.
    #[serde(default)]
    pub palette: crate::palette::Palette,
}

impl Media {
    pub fn title(&self, lang: TitleLanguage) -> &str {
        match lang {
            TitleLanguage::English => self.title_english.as_deref().unwrap_or(&self.title_romaji),
            TitleLanguage::Romaji => &self.title_romaji,
        }
    }

    /// A film, or anything AniList counts as one episode: one file holds all of it.
    pub fn is_single_feature(&self) -> bool {
        self.format.as_deref() == Some("MOVIE") || self.episodes == Some(1)
    }

    /// Episodes that have aired so far, when AniList knows.
    pub fn aired_episodes(&self) -> Option<u32> {
        match (&self.status, self.next_airing) {
            (_, Some((next, _))) => Some(next.saturating_sub(1)),
            (Some(s), None) if s == "FINISHED" => self.episodes,
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ListStatus {
    Current,
    Repeating,
    Planning,
    Completed,
    Paused,
    Dropped,
}

impl ListStatus {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "CURRENT" => Self::Current,
            "REPEATING" => Self::Repeating,
            "PLANNING" => Self::Planning,
            "COMPLETED" => Self::Completed,
            "PAUSED" => Self::Paused,
            "DROPPED" => Self::Dropped,
            _ => return None,
        })
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Current => "Watching",
            Self::Repeating => "Rewatching",
            Self::Planning => "Planning",
            Self::Completed => "Completed",
            Self::Paused => "Paused",
            Self::Dropped => "Dropped",
        }
    }

    pub fn is_watching(self) -> bool {
        matches!(self, Self::Current | Self::Repeating)
    }
}

/// One row of the user's AniList list.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ListEntry {
    pub media_id: i32,
    pub status: ListStatus,
    pub progress: u32,
    /// When the entry last changed on AniList, epoch seconds.
    pub updated_at: i64,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum TitleLanguage {
    #[default]
    English,
    Romaji,
}

/// What tana does once an episode has launched.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum AfterPlay {
    /// The window stays as it is. (`Minimize`, an option that no longer exists, reads as this.)
    #[default]
    #[serde(alias = "Minimize")]
    Stay,
    /// tana exits as soon as the player has started.
    Close,
}

/// What Play opens an episode with.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum PlayerChoice {
    /// Whatever the system opens video files with.
    #[default]
    SystemDefault,
    /// A player found on the system or picked by the user: the program and arguments, where
    /// `{file}` stands for the episode (added at the end when absent).
    Command { name: String, program: String, args: Vec<String> },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub library_dirs: Vec<PathBuf>,
    /// Extra folders walked by name only for AniList list entries that have no folder in
    /// `library_dirs`. When empty, the parent directory of each library folder is used (never a
    /// whole drive).
    pub search_roots: Vec<PathBuf>,
    pub anilist_user: String,
    pub player: PlayerChoice,
    pub after_play: AfterPlay,
    pub title_language: TitleLanguage,
    /// Minutes between list syncs while the window is in use.
    pub sync_minutes: u32,
    /// Every animation jumps to its target (UI only).
    pub reduce_motion: bool,
    /// Libraries (by name) kept off the tab bar and the home rows.
    pub hidden_libraries: Vec<String>,
    /// Library names in the user's order; libraries not listed follow in the default order.
    pub library_order: Vec<String>,
    /// Chosen sort of each library by name (the UI's own key, e.g. `recently-added`).
    pub library_sort: BTreeMap<String, String>,
    /// The seed colour (0xRRGGBB) the UI's colour scheme is generated from.
    pub theme_seed: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            library_dirs: Vec::new(),
            search_roots: Vec::new(),
            anilist_user: String::new(),
            player: PlayerChoice::SystemDefault,
            after_play: AfterPlay::Stay,
            title_language: TitleLanguage::English,
            sync_minutes: 5,
            reduce_motion: false,
            hidden_libraries: Vec::new(),
            library_order: Vec::new(),
            library_sort: BTreeMap::new(),
            theme_seed: 0x8DA2F5,
        }
    }
}

/// What was learned about the numbers of the files that are named alike in a folder. Two releases,
/// or a release and its renamed files, can number the same episodes differently, so what one name
/// says is never applied to another.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Naming {
    /// The show's name and season as the files give them, reduced to letters and digits.
    pub name: String,
    /// The lowest and highest episode numbers ever seen. The automatic offset is worked out from
    /// this range plus the current files, so deleting watched episodes does not change it.
    pub seen: (u32, u32),
    /// The number and size of the last file. A file of that size with another number was renamed.
    pub last: (u32, u64),
    /// The automatic offset, once the progress decided between several that fit the files. Kept so
    /// that it does not move as the progress goes on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub settled: Option<i32>,
    /// The user's offset for these files, when renaming made it differ from `FolderLink::offset`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offset: Option<i32>,
}

/// How a folder on disk is tied to AniList.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct FolderLink {
    /// The AniList entry, or none when nothing fits (or the user unlinked it).
    pub media_id: Option<i32>,
    /// Set by the user: never re-matched automatically.
    pub manual: bool,
    /// Added to the episode number in a file name to get AniList's number. A second season that
    /// counts on from the first ("- 25" for its episode 1) needs -24. `None`: worked out from the
    /// files.
    pub offset: Option<i32>,
    /// What was learned about the numbers of the folder's files, one for each way they are named.
    /// Cleared when the folder is linked to another entry. Files written by older versions may
    /// carry `auto_offset` and `settled` fields; they are ignored.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub namings: Vec<Naming>,
    /// `Naming::seen` for the whole folder, as older versions wrote it. Taken over by `namings`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seen: Option<(u32, u32)>,
    /// The entries after `media_id` that the same folder holds, in order: a folder of 25 files for
    /// two seasons of 13 and 12 episodes, or three films numbered 1 to 3. File numbers run on
    /// across the entries (the second starts after the last episode of the first). Worked out
    /// from the files and the user's list; empty for a plain folder, and ignored when the link is
    /// manual. Files written by older versions do not have it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub also: Vec<i32>,
    /// `media_id` came from an AniList search because the user's list does not hold the show.
    /// Never set together with `manual`; the list takes over once it holds the show.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub found: bool,
}

impl FolderLink {
    /// Links the folder to `media_id`, forgetting what was worked out for the old entry.
    pub fn set_media(&mut self, media_id: Option<i32>) {
        if self.media_id != media_id {
            self.seen = None;
            self.namings.clear();
            self.also.clear();
        }
        self.found = false;
        self.media_id = media_id;
    }

    /// Sets the user's offset for every file of the folder, or goes back to the automatic one.
    pub fn set_offset(&mut self, offset: Option<i32>) {
        self.offset = offset;
        for naming in &mut self.namings {
            naming.offset = None;
        }
    }

    /// Every entry the folder is linked to: `media_id` and then `also`.
    pub fn media_ids(&self) -> impl Iterator<Item = i32> + '_ {
        self.media_id.into_iter().chain(self.also.iter().copied())
    }
}

/// How far the user is in a show, as tracked by tana.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct LocalProgress {
    /// The last episode watched (AniList's numbering).
    pub episode: u32,
    /// When it was set, epoch seconds. Compared with AniList's `updated_at` to pick the newer.
    pub at: i64,
}

/// Everything tana saves about the user's choices.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct UserData {
    pub settings: Settings,
    /// By folder path.
    pub links: BTreeMap<String, FolderLink>,
    /// By show key (`anilist:<id>` or `folder:<path>`).
    pub progress: BTreeMap<String, LocalProgress>,
}

/// What tana remembers from AniList between runs.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Cache {
    /// Shared with the shelves that show them; change one through `Arc::make_mut`.
    pub media: HashMap<i32, Arc<Media>>,
    pub list: Vec<ListEntry>,
    /// Whose list `list` is.
    pub list_user: String,
    pub list_synced_at: i64,
    /// When the list last came from a full sync (with media).
    pub list_full_at: i64,
    pub media_refreshed_at: i64,
    /// Search results by simplified query: the media ids AniList returned, best first.
    pub searches: HashMap<String, Vec<i32>>,
}

pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
