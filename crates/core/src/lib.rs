//! Everything tana does that is not drawing: scanning folders, reading file names, talking to
//! AniList, matching, and keeping the user's progress.

pub mod anilist;
pub mod boot;
pub mod engine;
pub mod images;
pub mod memory;
pub mod menu;
pub mod players;
pub mod watch;
pub mod matcher;
pub mod model;
pub mod parse;
pub mod palette;
mod pattern;
pub mod paths;
pub mod store;
pub mod scan;
pub mod library;
