//! Bringing over what goanime already knows: the folder the user confirmed for each AniList entry.
//!
//! goanime keeps `cache.json` with `FOLDER`, a map from AniList id to the folder (or, for a film,
//! the file) the user accepted. Each pair becomes a manual link in tana, so the shelf starts out
//! with every answer the user already gave instead of guessing them again.

use std::path::PathBuf;

use serde_json::Value;

/// The `(AniList id, path)` pairs of a goanime `cache.json`, sorted by id. Entries with an id
/// that is not a number or an empty path are left out.
pub fn goanime_folders(json: &str) -> Result<Vec<(i32, PathBuf)>, String> {
    let root: Value = serde_json::from_str(json).map_err(|e| format!("not a goanime cache: {e}"))?;
    let Some(folders) = root.get("FOLDER").and_then(Value::as_object) else {
        return Err("not a goanime cache: no FOLDER map".into());
    };
    let mut out: Vec<(i32, PathBuf)> = folders
        .iter()
        .filter_map(|(id, path)| {
            let id = id.parse::<i32>().ok()?;
            let path = path.as_str()?.trim();
            (!path.is_empty()).then(|| (id, PathBuf::from(path)))
        })
        .collect();
    out.sort();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_folder_map_and_ignores_the_rest() {
        let json = r#"{
          "ANILIST": {"entries": [{"title": "Aoashi", "anilistId": 182255}], "timestamp": 1.0},
          "FOLDER": {
            "182255": "/mnt/Media/Torrents/Seasonal/Frieren S2",
            "100643": "/mnt/Media/Torrents/Movies/[Asenshi-MTBB] Made in Abyss - Dawn of the Deep Soul [BD 1080p AAC] [211CA9DE].mkv",
            "oops": "/x",
            "5": "",
            "6": 7
          }
        }"#;
        let pairs = goanime_folders(json).unwrap();
        assert_eq!(pairs.len(), 2);
        assert_eq!(pairs[0].0, 100643);
        assert_eq!(pairs[1], (182255, PathBuf::from("/mnt/Media/Torrents/Seasonal/Frieren S2")));
    }

    #[test]
    fn a_file_that_is_not_a_goanime_cache_is_refused() {
        assert!(goanime_folders("[1, 2]").is_err());
        assert!(goanime_folders(r#"{"ANILIST": {}}"#).is_err());
        assert!(goanime_folders("not json").is_err());
    }
}
