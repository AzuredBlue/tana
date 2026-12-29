//! AniList's GraphQL API behind a rate governor.
//!
//! [`AniList`] takes `&self` and keeps its governor in a `Mutex`, so it can sit in an `Arc`, but it
//! is meant to be called from ONE worker thread: a call may block in `thread::sleep` (up to 5 s)
//! for its turn. A longer wait is never slept; the call returns [`AniListError::RateLimited`] and
//! the engine decides when to try again. Every request, whatever its kind, goes through
//! [`AniList::post`], so none bypasses the governor.

mod governor;

use std::collections::HashSet;
use std::fmt;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::model::{ListEntry, ListStatus, Media, now};
use governor::{Cause, Governor, RateHeaders};

const ENDPOINT: &str = "https://graphql.anilist.co";
const TIMEOUT: Duration = Duration::from_secs(20);
const MAX_ANSWER_BYTES: u64 = 32 * 1024 * 1024;
/// Entries per chunk of a list request (AniList's maximum).
const PER_CHUNK: u32 = 500;
const MEDIA_PAGE: usize = 50;
/// Searches aliased into one request.
pub const SEARCH_BATCH: usize = 6;

#[derive(Debug, Clone, PartialEq)]
pub enum AniListError {
    UserNotFound,
    PrivateList,
    Network(String),
    /// AniList answered 429; the engine should retry after `retry_in`.
    RateLimited { retry_in: Duration },
    /// Not sent: tana's own pacing, or its pause after repeated failures. The engine waits
    /// without telling the user.
    Paced { retry_in: Duration },
    /// Not sent: AniList said little of the quota is left. The engine waits without telling the
    /// user.
    QuotaLow { retry_in: Duration },
    Api(String),
}

impl fmt::Display for AniListError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UserNotFound => f.write_str("No AniList user with that name."),
            Self::PrivateList => f.write_str("That AniList list is private."),
            Self::Network(why) => write!(f, "Could not reach AniList ({why})."),
            Self::RateLimited { retry_in } => {
                write!(f, "AniList is busy. Trying again in {} s.", whole_secs(*retry_in))
            }
            // Only seen after something the user did, such as a search.
            Self::Paced { retry_in } => {
                write!(f, "tana is waiting before it asks AniList again. Try in {} s.", whole_secs(*retry_in))
            }
            Self::QuotaLow { retry_in } => write!(
                f,
                "AniList's request limit for your connection is almost used up. Try in {} s.",
                whole_secs(*retry_in)
            ),
            Self::Api(why) => write!(f, "AniList answered with an error: {why}"),
        }
    }
}

impl std::error::Error for AniListError {}

fn whole_secs(d: Duration) -> u64 {
    d.as_secs_f64().ceil() as u64
}

pub type Result<T> = std::result::Result<T, AniListError>;

/// Media fields shared by every query that returns media.
const MEDIA_FRAGMENT: &str = "fragment MediaFields on Media {
  id
  title { romaji english native }
  synonyms
  format
  status
  episodes
  season
  seasonYear
  startDate { year }
  coverImage { extraLarge large color }
  bannerImage
  description(asHtml: false)
  averageScore
  nextAiringEpisode { episode airingAt }
}";

pub struct AniList {
    governor: Mutex<Governor>,
    start: Instant,
}

impl Default for AniList {
    fn default() -> Self {
        Self::new()
    }
}

impl AniList {
    /// Nothing is initialised here: no TLS, no connection. Each request builds its own agent and
    /// drops it with the answer, so a client that syncs every few minutes keeps no TLS state
    /// (certificate store, session buffers) in memory between requests.
    pub fn new() -> Self {
        Self {
            governor: Mutex::new(Governor::default()),
            start: Instant::now(),
        }
    }

    fn make_agent() -> ureq::Agent {
        ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(TIMEOUT))
            .user_agent(user_agent())
            // Requests are seconds to minutes apart; do not hold idle connections.
            .max_idle_connections(0)
            .build()
            .into()
    }

    /// The user's whole list with each entry's media, over as many chunks as it takes.
    pub fn fetch_list_full(&self, user: &str) -> Result<(Vec<ListEntry>, Vec<Media>)> {
        let query = format!(
            "query($user: String, $chunk: Int, $per: Int) {{
  MediaListCollection(userName: $user, type: ANIME, chunk: $chunk, perChunk: $per) {{
    hasNextChunk
    lists {{ entries {{ mediaId status progress updatedAt media {{ ...MediaFields }} }} }}
  }}
}}
{MEDIA_FRAGMENT}"
        );
        let (entries, media) = self.list_chunks(user, &query, true)?;
        Ok((entries, media))
    }

    /// The user's list without media: one small request.
    pub fn fetch_list_light(&self, user: &str) -> Result<Vec<ListEntry>> {
        let query = "query($user: String, $chunk: Int, $per: Int) {
  MediaListCollection(userName: $user, type: ANIME, chunk: $chunk, perChunk: $per) {
    hasNextChunk
    lists { entries { mediaId status progress updatedAt } }
  }
}";
        Ok(self.list_chunks(user, query, false)?.0)
    }

    fn list_chunks(&self, user: &str, query: &str, with_media: bool) -> Result<(Vec<ListEntry>, Vec<Media>)> {
        let mut entries = Vec::new();
        let mut media = Vec::new();
        let mut seen_entries = HashSet::new();
        let mut seen_media = HashSet::new();
        for chunk in 1..=100 {
            let vars = json!({ "user": user, "chunk": chunk, "per": PER_CHUNK });
            let kind = if with_media { "list-full" } else { "list-light" };
            let data = self.post(kind, false, query, vars)?;
            let (e, m, more) = parse_list_chunk(&data, with_media)?;
            for entry in e {
                if seen_entries.insert(entry.media_id) {
                    entries.push(entry);
                }
            }
            for item in m {
                if seen_media.insert(item.id) {
                    media.push(item);
                }
            }
            if !more {
                return Ok((entries, media));
            }
        }
        Err(AniListError::Api("AniList sent too many list chunks".into()))
    }

    /// Media by id, 50 per request.
    pub fn fetch_media(&self, ids: &[i32]) -> Result<Vec<Media>> {
        let query = format!(
            "query($ids: [Int]) {{
  Page(perPage: {MEDIA_PAGE}) {{ media(id_in: $ids, type: ANIME) {{ ...MediaFields }} }}
}}
{MEDIA_FRAGMENT}"
        );
        let mut out = Vec::new();
        for chunk in ids.chunks(MEDIA_PAGE) {
            let data = self.post("media", false, &query, json!({ "ids": chunk }))?;
            out.extend(parse_media_array(&data["Page"]["media"]));
        }
        Ok(out)
    }

    /// A search the user typed: it may use the requests the governor keeps in reserve. tana's own
    /// searches go through [`Self::search_batch`].
    pub fn search_by_hand(&self, query: &str) -> Result<Vec<Media>> {
        let request = format!(
            "query($search: String) {{
  Page(perPage: 6) {{ media(search: $search, type: ANIME, sort: SEARCH_MATCH) {{ ...MediaFields }} }}
}}
{MEDIA_FRAGMENT}"
        );
        let data = self.post("search", true, &request, json!({ "search": query }))?;
        Ok(parse_media_array(&data["Page"]["media"]))
    }

    /// Several searches in one request (aliased), for folders the list does not explain. It
    /// takes a normal governor turn, never the reserve kept for the user's own searches. One
    /// answer per query, in order; at most [`SEARCH_BATCH`] queries per call.
    pub fn search_batch(&self, queries: &[String]) -> Result<Vec<Vec<Media>>> {
        let queries = &queries[..queries.len().min(SEARCH_BATCH)];
        if queries.is_empty() {
            return Ok(Vec::new());
        }
        let declared: Vec<String> = (0..queries.len()).map(|i| format!("$s{i}: String")).collect();
        let aliased: Vec<String> = (0..queries.len())
            .map(|i| {
                format!("  q{i}: Page(perPage: 6) {{ media(search: $s{i}, type: ANIME, sort: SEARCH_MATCH) {{ ...MediaFields }} }}")
            })
            .collect();
        let request = format!("query({}) {{\n{}\n}}\n{MEDIA_FRAGMENT}", declared.join(", "), aliased.join("\n"));
        let variables: serde_json::Map<String, Value> =
            queries.iter().enumerate().map(|(i, q)| (format!("s{i}"), json!(q))).collect();
        let data = self.post("search-batch", false, &request, Value::Object(variables))?;
        (0..queries.len())
            .map(|i| {
                let page = &data[format!("q{i}")];
                // A missing answer must not be taken for "nothing found" (it would be cached).
                if page["media"].is_array() {
                    Ok(parse_media_array(&page["media"]))
                } else {
                    Err(AniListError::Api("AniList left a search unanswered".into()))
                }
            })
            .collect()
    }

    fn mono(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
    }

    /// The single door to the API. Waits for a turn (at most 5 s), sends, reads the rate-limit
    /// headers, and after a 429 waits and retries once when the wait is short.
    ///
    /// `kind` only names the request in the log. The body is never logged: it holds the username.
    fn post(&self, kind: &str, by_hand: bool, query: &str, variables: Value) -> Result<Value> {
        let body = json!({ "query": query, "variables": variables }).to_string();
        let mut retried = false;
        loop {
            let turn = {
                let mut gov = self.governor.lock().unwrap();
                if by_hand { gov.acquire_by_hand(self.mono()) } else { gov.acquire(self.mono()) }
            };
            let wait = turn.map_err(|w| {
                log::info!("AniList {kind}: not sent ({:?}), waiting {:.0} s", w.cause, w.seconds.ceil());
                held_back(w)
            })?;
            if wait > 0.0 {
                std::thread::sleep(Duration::from_secs_f64(wait));
            }
            let sent = self.send(&body);
            let (status, headers, text) = match sent {
                Ok(x) => x,
                Err(why) => {
                    log::info!("AniList {kind}: no answer ({why})");
                    self.governor.lock().unwrap().note_failure(self.mono());
                    return Err(AniListError::Network(why));
                }
            };
            let mut gov = self.governor.lock().unwrap();
            let others = gov.note_response(self.mono(), &headers);
            let figure = |v: Option<f64>| v.map_or_else(|| "-".to_string(), |v| v.to_string());
            log::info!(
                "AniList {kind}: HTTP {status}, limit {}, remaining {}, retry-after {}",
                figure(headers.limit),
                figure(headers.remaining),
                figure(headers.retry_after),
            );
            if others > 0 {
                log::info!("AniList counts {others} requests that tana did not send (another program on this network?)");
            }
            if status == 429 {
                let seconds = gov.note_rate_limited(self.mono(), now() as f64, &headers);
                drop(gov);
                if !retried
                    && let Some(pause) = retry_pause(seconds)
                {
                    // The governor is blocked until the wait is over, so it must pass before the
                    // retry: without this sleep the next turn is refused at once.
                    retried = true;
                    std::thread::sleep(pause);
                    continue;
                }
                return Err(held_back(governor::Wait { seconds, cause: Cause::RateLimited }));
            }
            if status >= 500 {
                gov.note_failure(self.mono());
                return Err(AniListError::Network(format!("AniList returned HTTP {status}")));
            }
            gov.note_success();
            drop(gov);
            return parse_answer(status, &text);
        }
    }

    fn send(&self, body: &str) -> std::result::Result<(u16, RateHeaders, String), String> {
        let agent = Self::make_agent();
        let response = agent
            .post(ENDPOINT)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json")
            .send(body.as_bytes())
            .map_err(|e| e.to_string())?;
        let status = response.status().as_u16();
        let number = |name: &str| -> Option<f64> {
            response.headers().get(name)?.to_str().ok()?.trim().parse().ok()
        };
        let headers = RateHeaders {
            limit: number("x-ratelimit-limit"),
            remaining: number("x-ratelimit-remaining"),
            retry_after: number("retry-after"),
            reset: number("x-ratelimit-reset"),
        };
        let bytes = response
            .into_body()
            .with_config()
            .limit(MAX_ANSWER_BYTES)
            .read_to_vec()
            .map_err(|e| e.to_string())?;
        // No second copy when the answer is valid UTF-8 (it always is).
        let text = String::from_utf8(bytes)
            .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
        Ok((status, headers, text))
    }
}

pub(crate) fn user_agent() -> String {
    format!("tana/{}", env!("CARGO_PKG_VERSION"))
}

fn held_back(w: governor::Wait) -> AniListError {
    let retry_in = Duration::from_secs_f64(w.seconds.max(1.0));
    match w.cause {
        Cause::RateLimited => AniListError::RateLimited { retry_in },
        Cause::QuotaLow => AniListError::QuotaLow { retry_in },
        Cause::Pacing | Cause::Failing => AniListError::Paced { retry_in },
    }
}

/// How long a 429 makes the one retry wait: `None` when the wait is longer than the caller sleeps
/// for (the engine then schedules the retry itself).
fn retry_pause(seconds: f64) -> Option<Duration> {
    (seconds <= governor::MAX_PACING_WAIT).then(|| Duration::from_secs_f64(seconds.max(0.0)))
}

/// Turns an HTTP answer into its `data`, or the right error.
fn parse_answer(status: u16, text: &str) -> Result<Value> {
    let parsed: Option<Value> = serde_json::from_str(text).ok();
    let message = parsed
        .as_ref()
        .and_then(|v| v["errors"].as_array())
        .and_then(|errs| errs.first())
        .and_then(|e| e["message"].as_str())
        .map(str::to_string);
    if let Some(message) = &message {
        let lower = message.to_lowercase();
        if lower.contains("user not found") || (status == 404 && lower.contains("not found")) {
            return Err(AniListError::UserNotFound);
        }
        if lower.contains("private") {
            return Err(AniListError::PrivateList);
        }
    }
    if status == 403 && message.is_none() {
        return Err(AniListError::PrivateList);
    }
    if let Some(message) = message {
        return Err(AniListError::Api(message));
    }
    if !(200..300).contains(&status) {
        return Err(AniListError::Api(format!("HTTP {status}")));
    }
    match parsed {
        Some(mut v) if v["data"].is_object() => Ok(v["data"].take()),
        _ => Err(AniListError::Api("the answer was not what AniList normally sends".into())),
    }
}

fn parse_list_chunk(data: &Value, with_media: bool) -> Result<(Vec<ListEntry>, Vec<Media>, bool)> {
    let coll = &data["MediaListCollection"];
    let incomplete = || AniListError::Api("AniList sent an incomplete list".into());
    let more = coll["hasNextChunk"].as_bool().ok_or_else(incomplete)?;
    let mut entries = Vec::new();
    let mut media = Vec::new();
    let mut had_rows = false;
    for list in coll["lists"].as_array().ok_or_else(incomplete)? {
        for e in list["entries"].as_array().ok_or_else(incomplete)? {
            had_rows = true;
            let Some(media_id) = e["mediaId"].as_i64().and_then(|n| i32::try_from(n).ok()) else { continue };
            let Some(status) = e["status"].as_str().and_then(ListStatus::parse) else { continue };
            // Without both, the show stays on the list, but 0 never replaces a newer local mark.
            let progress = e["progress"].as_u64().and_then(|n| u32::try_from(n).ok());
            let (progress, updated_at) = match (progress, e["updatedAt"].as_i64()) {
                (Some(progress), at) => (progress, at.unwrap_or(0)),
                (None, _) => (0, 0),
            };
            entries.push(ListEntry { media_id, status, progress, updated_at });
            if with_media && let Some(m) = parse_media(&e["media"]) {
                media.push(m);
            }
        }
    }
    if had_rows && entries.is_empty() {
        return Err(incomplete());
    }
    Ok((entries, media, more))
}

fn parse_media_array(v: &Value) -> Vec<Media> {
    v.as_array().into_iter().flatten().filter_map(parse_media).collect()
}

fn text(v: &Value) -> Option<String> {
    v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

fn parse_media(v: &Value) -> Option<Media> {
    let id = v["id"].as_i64()? as i32;
    let title = &v["title"];
    let romaji = text(&title["romaji"])
        .or_else(|| text(&title["english"]))
        .or_else(|| text(&title["native"]))?;
    Some(Media {
        id,
        title_romaji: romaji,
        title_english: text(&title["english"]),
        title_native: text(&title["native"]),
        synonyms: v["synonyms"].as_array().into_iter().flatten().filter_map(text).collect(),
        format: text(&v["format"]),
        status: text(&v["status"]),
        episodes: v["episodes"].as_u64().map(|n| n as u32),
        season: text(&v["season"]),
        season_year: v["seasonYear"].as_i64().map(|n| n as i32),
        start_year: v["startDate"]["year"].as_i64().map(|n| n as i32),
        cover_url: text(&v["coverImage"]["extraLarge"]).or_else(|| text(&v["coverImage"]["large"])),
        cover_large: text(&v["coverImage"]["large"]),
        cover_color: text(&v["coverImage"]["color"]),
        banner_url: text(&v["bannerImage"]),
        description: v["description"].as_str().map(clean_description).filter(|s| !s.is_empty()),
        average_score: v["averageScore"].as_u64().map(|n| n as u32),
        next_airing: match (v["nextAiringEpisode"]["episode"].as_u64(), v["nextAiringEpisode"]["airingAt"].as_i64()) {
            (Some(ep), Some(at)) => Some((ep as u32, at)),
            _ => None,
        },
        palette: Default::default(),
    })
}

/// Plain text from AniList's description: tags dropped, `<br>` as newlines, basic entities
/// decoded, runs of blank lines collapsed.
pub fn clean_description(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut chars = html.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '<' {
            out.push(c);
            continue;
        }
        let mut tag = String::new();
        let mut closed = false;
        for t in chars.by_ref() {
            if t == '>' {
                closed = true;
                break;
            }
            tag.push(t);
        }
        if !closed {
            out.push('<');
            out.push_str(&tag);
            break;
        }
        let name = tag.trim_start_matches('/').split(|c: char| c.is_whitespace() || c == '/').next().unwrap_or("");
        if matches!(name.to_ascii_lowercase().as_str(), "br" | "p") {
            out.push('\n');
        }
    }
    let decoded = out
        .replace("&quot;", "\"")
        .replace("&#039;", "'")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&");
    let mut result = String::with_capacity(decoded.len());
    let mut newlines = 0;
    for c in decoded.replace("\r\n", "\n").chars() {
        if c == '\n' {
            newlines += 1;
            if newlines <= 2 {
                result.push(c);
            }
        } else {
            newlines = 0;
            result.push(c);
        }
    }
    result.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const MEDIA_JSON: &str = r##"{
      "id": 154587,
      "title": {"romaji": "Sousou no Frieren", "english": "Frieren: Beyond Journey's End", "native": "葬送のフリーレン"},
      "synonyms": ["Frieren at the Funeral"],
      "format": "TV", "status": "FINISHED", "episodes": 28, "duration": 24,
      "season": "FALL", "seasonYear": 2023, "startDate": {"year": 2023},
      "coverImage": {"extraLarge": "https://s4.anilist.co/x.jpg", "large": "https://s4.anilist.co/l.jpg", "color": "#e4a15d"},
      "bannerImage": null,
      "description": "The mage &quot;Frieren&quot;<br><br><br><br>Tom &amp; Jerry<i>!</i> It&#039;s ok.",
      "genres": ["Adventure", "Fantasy"], "averageScore": 91,
      "nextAiringEpisode": {"episode": 29, "airingAt": 1700000000},
      "siteUrl": "https://anilist.co/anime/154587"
    }"##;

    #[test]
    fn parses_media() {
        let v: Value = serde_json::from_str(MEDIA_JSON).unwrap();
        let m = parse_media(&v).unwrap();
        assert_eq!(m.id, 154587);
        assert_eq!(m.title_romaji, "Sousou no Frieren");
        assert_eq!(m.title_english.as_deref(), Some("Frieren: Beyond Journey's End"));
        assert_eq!(m.episodes, Some(28));
        assert_eq!(m.start_year, Some(2023));
        assert_eq!(m.cover_url.as_deref(), Some("https://s4.anilist.co/x.jpg"));
        assert_eq!(m.cover_large.as_deref(), Some("https://s4.anilist.co/l.jpg"));
        assert_eq!(m.cover_color.as_deref(), Some("#e4a15d"));
        assert_eq!(m.banner_url, None);
        assert_eq!(m.next_airing, Some((29, 1700000000)));
        assert_eq!(m.average_score, Some(91));
        assert_eq!(m.description.as_deref(), Some("The mage \"Frieren\"\n\nTom & Jerry! It's ok."));
    }

    #[test]
    fn cleans_descriptions() {
        assert_eq!(clean_description("a<br>b<br><br><br><br>c"), "a\nb\n\nc");
        assert_eq!(clean_description("<i>x</i> &amp;&amp; &lt;y&gt;"), "x && <y>");
        assert_eq!(clean_description("  hi \n"), "hi");
    }

    #[test]
    fn an_incomplete_list_is_not_an_empty_list() {
        for collection in [
            json!({"hasNextChunk": false, "lists": null}),
            json!({"hasNextChunk": false, "lists": [{"entries": null}]}),
            json!({"lists": []}),
            json!({"hasNextChunk": false, "lists": [{"entries": [null]}]}),
        ] {
            assert!(parse_list_chunk(&json!({"MediaListCollection": collection}), false).is_err(), "{collection}");
        }
        let empty = json!({"MediaListCollection": {"hasNextChunk": false, "lists": []}});
        assert!(parse_list_chunk(&empty, false).unwrap().0.is_empty());
    }

    #[test]
    fn a_missing_progress_is_not_an_episode_reset() {
        let data = json!({"MediaListCollection": {"hasNextChunk": false, "lists": [{"entries": [
            {"mediaId": 1, "status": "CURRENT", "updatedAt": 100},
            {"mediaId": 2, "status": "CURRENT", "updatedAt": 100, "progress": 3}
        ]}]}});
        let entries = parse_list_chunk(&data, false).unwrap().0;
        assert_eq!(entries.len(), 2, "the show stays on the list");
        assert_eq!((entries[0].progress, entries[0].updated_at), (0, 0));
        assert_eq!((entries[1].progress, entries[1].updated_at), (3, 100));
    }

    #[test]
    fn parses_a_list_chunk() {
        let data: Value = serde_json::from_str(&format!(
            r#"{{"MediaListCollection": {{"hasNextChunk": true, "lists": [
              {{"entries": [{{"mediaId": 154587, "status": "CURRENT", "progress": 5, "updatedAt": 1700000001, "media": {MEDIA_JSON}}}]}},
              {{"entries": [{{"mediaId": 1, "status": "COMPLETED", "progress": 26, "updatedAt": 3, "media": null}}]}}
            ]}}}}"#
        ))
        .unwrap();
        let (entries, media, more) = parse_list_chunk(&data, true).unwrap();
        assert!(more);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].status, ListStatus::Current);
        assert_eq!(entries[0].progress, 5);
        assert_eq!(media.len(), 1);
        let (_, media, _) = parse_list_chunk(&data, false).unwrap();
        assert!(media.is_empty());
    }

    #[test]
    fn errors_are_told_apart() {
        let not_found = r#"{"errors":[{"message":"User not found","status":404}],"data":{"MediaListCollection":null}}"#;
        assert_eq!(parse_answer(404, not_found), Err(AniListError::UserNotFound));
        let private = r#"{"errors":[{"message":"Private User","status":403}],"data":null}"#;
        assert_eq!(parse_answer(403, private), Err(AniListError::PrivateList));
        let other = r#"{"errors":[{"message":"Validation error","status":400}]}"#;
        assert_eq!(parse_answer(400, other), Err(AniListError::Api("Validation error".into())));
        assert!(parse_answer(200, r#"{"data":{"Page":{"media":[]}}}"#).is_ok());
        assert!(matches!(parse_answer(502, "<html>"), Err(AniListError::Api(_))));
    }

    #[test]
    fn a_short_rate_limit_is_waited_out_before_the_retry() {
        assert_eq!(retry_pause(0.0), Some(Duration::ZERO));
        assert_eq!(retry_pause(2.5), Some(Duration::from_secs_f64(2.5)));
        assert_eq!(
            retry_pause(governor::MAX_PACING_WAIT),
            Some(Duration::from_secs_f64(governor::MAX_PACING_WAIT))
        );
        // Longer than the caller sleeps for: the engine schedules the retry instead.
        assert_eq!(retry_pause(5.5), None);
        assert_eq!(retry_pause(60.0), None);
    }

    #[test]
    fn messages_are_plain() {
        let e = AniListError::RateLimited { retry_in: Duration::from_millis(39_400) };
        assert_eq!(e.to_string(), "AniList is busy. Trying again in 40 s.");
    }

    #[test]
    #[ignore = "live network: cargo test -p tana-core live_search -- --ignored --nocapture"]
    fn live_search() {
        let client = AniList::new();
        let results = client.search_by_hand("Frieren").unwrap();
        assert!(!results.is_empty());
        let titles: Vec<_> = results.iter().take(3).map(|m| m.title_romaji.as_str()).collect();
        println!("{titles:?}");
    }
}
