//! Websites VoxForge can search for sounds, soundboards and music.

use crate::audio::decode::MAX_SECONDS;
use crate::boards::{clean, is_sound_file, sound_files};
use crate::links::{self, LinkError};
use crate::net::{self, As, Cancel};
use crate::settings::DATA_FOLDER;
use regex::Regex;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};

/// One sound found on a website.
#[derive(Clone, Debug, PartialEq)]
pub struct RemoteSound {
    pub name: String,
    /// The audio file, or a page (a video) whose audio yt-dlp extracts.
    pub url: String,
    pub via_page_tool: bool,
    pub seconds: Option<f64>,
    /// Second line in the list, such as the artist's channel.
    pub details: Option<String>,
}

impl RemoteSound {
    pub fn duration_text(&self) -> String {
        match self.seconds {
            Some(s) if s >= 60.0 => format!("{}:{:02}", s as u32 / 60, s as u32 % 60),
            Some(s) => format!("{} s", s.round().max(1.0)),
            None => String::new(),
        }
    }
}

/// A whole soundboard published on a website; opening it lists its sounds.
#[derive(Clone, Debug, PartialEq)]
pub struct RemoteBoard {
    pub name: String,
    pub url: String,
}

#[derive(Default, Debug)]
pub struct Results {
    pub sounds: Vec<RemoteSound>,
    pub boards: Vec<RemoteBoard>,
    pub has_more: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Site {
    MyInstants,
    Soundboards101,
    Music,
}

pub struct SiteInfo {
    pub site: Site,
    pub name: &'static str,
    pub description: &'static str,
    /// Lists shown as chips, ready without a search: (key, name).
    pub shelves: &'static [(&'static str, &'static str)],
}

pub const SITES: [SiteInfo; 3] = [
    SiteInfo {
        site: Site::MyInstants,
        name: "MyInstants",
        description: "Des milliers de petits sons de mèmes, triés par tendance et catégorie.",
        shelves: &[
            ("/fr/index/fr/", "Tendances France"),
            ("/fr/index/us/", "Tendances monde"),
            ("/fr/categories/memes/", "Mèmes"),
            ("/fr/categories/reactions/", "Réactions"),
            ("/fr/categories/tiktok%20trends/", "TikTok"),
            ("/fr/categories/games/", "Jeux vidéo"),
            ("/fr/categories/anime%20&%20manga/", "Animés"),
            ("/fr/categories/movies/", "Films"),
            ("/fr/categories/television/", "Télé"),
            ("/fr/categories/music/", "Musique"),
            ("/fr/categories/sound%20effects/", "Bruitages"),
            ("/fr/categories/pranks/", "Blagues"),
            ("/fr/categories/sports/", "Sport"),
            ("/fr/categories/viral/", "Viral"),
        ],
    },
    SiteInfo {
        site: Site::Soundboards101,
        name: "101soundboards",
        description: "Des soundboards complètes de jeux, séries et personnages, à importer d'un coup.",
        shelves: &[("/", "Soundboards populaires")],
    },
    SiteInfo {
        site: Site::Music,
        name: "Musiques",
        description: "Cherche n'importe quelle musique (via YouTube et yt-dlp) et joue-la dans ta voix.",
        // Queries aim at single tracks: mixes and compilations are longer than a pad can hold.
        shelves: &[
            ("hit 2026 clip officiel", "Hits du moment"),
            ("rap fr 2026 clip officiel", "Rap FR"),
            ("son viral tiktok 2026 audio", "Viral TikTok"),
            ("video game theme song original soundtrack", "Musiques de jeux"),
            ("anime opening full song", "Openings d'animés"),
            ("chill lofi type beat", "Lo-fi"),
            ("epic orchestral music track", "Épique"),
            ("meme song original", "Musiques de mèmes"),
        ],
    },
];

/// What the Sources page is asked to list.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    Shelf(Site, &'static str),
    Search(Site, String),
    Board(RemoteBoard),
}

const INSTANTS: &str = "https://www.myinstants.com";
const BOARDS: &str = "https://www.101soundboards.com";

/// Fetches a page (from 1) of results.
pub fn fetch(request: &Request, page: usize, cancel: &Cancel) -> Result<Results, LinkError> {
    Ok(match request {
        Request::Shelf(Site::MyInstants, key) => {
            let suffix = if page > 1 { format!("?page={page}") } else { String::new() };
            parse_instants(&net::page(&format!("{INSTANTS}{key}{suffix}"), As::Browser)?)
        }
        Request::Search(Site::MyInstants, query) => {
            let suffix = if page > 1 { format!("&page={page}") } else { String::new() };
            parse_instants(&net::page(&format!("{INSTANTS}/fr/search/?name={}{suffix}", net::escape(query)), As::Browser)?)
        }
        Request::Shelf(Site::Soundboards101, key) => {
            Results { boards: parse_boards(&net::page(&format!("{BOARDS}{key}"), As::Browser)?), ..Default::default() }
        }
        Request::Search(Site::Soundboards101, query) => {
            let html = net::page(&format!("{BOARDS}/search/{}", net::escape(query)), As::Browser)?;
            Results { sounds: parse_audio_objects(&html, false), boards: parse_boards(&html), has_more: false }
        }
        Request::Board(board) => {
            Results { sounds: parse_audio_objects(&net::page(&board.url, As::Browser)?, true), ..Default::default() }
        }
        Request::Shelf(Site::Music, query) => search_music(query, page, cancel)?,
        Request::Search(Site::Music, query) => search_music(query, page, cancel)?,
    })
}

/// myinstants.com result page: every button carries its sound and is followed by its link.
fn parse_instants(html: &str) -> Results {
    static INSTANT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"onclick="play\('(/media/sounds/[^']+)'[^"]*"[\s\S]{0,600}?<a href="/[^"]+"[^>]*class="instant-link[^"]*">([^<]*)</a>"#)
            .unwrap()
    });
    let mut seen = HashSet::new();
    let sounds: Vec<RemoteSound> = INSTANT
        .captures_iter(html)
        .filter(|m| seen.insert(m[1].to_string()))
        .map(|m| RemoteSound {
            name: or(tidy(&m[2]), "Son"),
            url: format!("{INSTANTS}{}", &m[1]),
            via_page_tool: false,
            seconds: None,
            details: None,
        })
        .collect();
    // A full page holds a few dozen instants; a short one is the last.
    Results { has_more: sounds.len() >= 20, sounds, boards: Vec::new() }
}

/// Board links on a 101soundboards page, without duplicates.
fn parse_boards(html: &str) -> Vec<RemoteBoard> {
    static LINK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r##"<a[^>]+href="(?:https://www\.101soundboards\.com)?(/boards/\d+-[^"#?]*)"[^>]*>([\s\S]*?)</a>"##).unwrap()
    });
    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new("<[^>]+>").unwrap());
    // Link text is "Name 1,077 15,423": the trailing numbers are counters.
    static COUNTERS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(.*?)\s+[\d,.]+\s+[\d,.]+$").unwrap());
    let mut seen = HashSet::new();
    LINK.captures_iter(html)
        .filter(|m| seen.insert(m[1].to_string()))
        .map(|m| {
            let text = tidy(&TAG.replace_all(&m[2], " "));
            let name = COUNTERS.captures(&text).map_or(text.clone(), |c| c[1].to_string());
            let from_link = || m[1].split_once('-').map_or(String::new(), |(_, rest)| rest.replace('-', " "));
            RemoteBoard { name: if name.is_empty() { from_link() } else { name }, url: format!("{BOARDS}{}", &m[1]) }
        })
        .collect()
}

/// Reads the schema.org AudioObject entries of a page.
fn parse_audio_objects(html: &str, on_board_page: bool) -> Vec<RemoteSound> {
    static LD_JSON: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"<script type="application/ld\+json">([\s\S]*?)</script>"#).unwrap());

    fn collect(value: &Value, on_board_page: bool, seen: &mut HashSet<String>, sounds: &mut Vec<RemoteSound>) {
        match value {
            Value::Array(items) => items.iter().for_each(|v| collect(v, on_board_page, seen, sounds)),
            Value::Object(fields) => {
                let text = |key: &str| fields.get(key).and_then(Value::as_str);
                match (text("@type"), text("contentUrl").filter(|u| !u.is_empty())) {
                    (Some("AudioObject"), Some(url)) => {
                        if seen.insert(url.to_string()) {
                            sounds.push(RemoteSound {
                                name: tidy_board_sound(text("name").unwrap_or(""), on_board_page),
                                url: url.to_string(),
                                via_page_tool: false,
                                seconds: text("duration").and_then(iso_seconds),
                                details: None,
                            });
                        }
                    }
                    _ => fields.values().for_each(|v| collect(v, on_board_page, seen, sounds)),
                }
            }
            _ => {}
        }
    }

    let (mut seen, mut sounds) = (HashSet::new(), Vec::new());
    for block in LD_JSON.captures_iter(html) {
        if let Ok(value) = serde_json::from_str::<Value>(&block[1]) {
            collect(&value, on_board_page, &mut seen, &mut sounds);
        }
    }
    sounds
}

/// "♪ Flap - Flappy Bird Sounds" becomes "Flap" when read from that board's page.
fn tidy_board_sound(name: &str, on_board_page: bool) -> String {
    let name = tidy(name);
    let mut name = name.trim_start_matches(|c: char| !c.is_alphanumeric());
    if on_board_page {
        if let Some((start, _)) = name.rsplit_once(" - ").filter(|(start, _)| !start.is_empty()) {
            name = start;
        }
    }
    or(name.to_string(), "Son")
}

/// Seconds of an ISO 8601 duration such as "PT1M5S".
fn iso_seconds(text: &str) -> Option<f64> {
    static ISO: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^P(?:(\d+)D)?(?:T(?:(\d+)H)?(?:(\d+)M)?(?:([\d.]+)S)?)?$").unwrap());
    let m = ISO.captures(text)?;
    let part = |i| m.get(i).and_then(|v| v.as_str().parse::<f64>().ok()).unwrap_or(0.0);
    Some(part(1) * 86400.0 + part(2) * 3600.0 + part(3) * 60.0 + part(4))
}

/// Music from YouTube, found through yt-dlp. Only tracks a pad can hold are listed.
fn search_music(query: &str, page: usize, cancel: &Cancel) -> Result<Results, LinkError> {
    const PAGE: usize = 20;
    // yt-dlp search has no offset: ask for every page up to this one and keep the last.
    let wanted = PAGE * page;
    let all = parse_music(&links::search_with_page_tool(&format!("ytsearch{wanted}:{query}"), cancel)?);
    let has_more = all.len() >= wanted && page < 5;
    let fits = |s: &RemoteSound| s.seconds.is_none_or(|d| d <= MAX_SECONDS as f64);
    Ok(Results { sounds: all.into_iter().skip(wanted - PAGE).filter(fits).collect(), boards: Vec::new(), has_more })
}

fn parse_music(json: &str) -> Vec<RemoteSound> {
    let root: Value = serde_json::from_str(json).unwrap_or_default();
    let entries = root["entries"].as_array().cloned().unwrap_or_default();
    entries
        .iter()
        .filter_map(|e| {
            let text = |key: &str| e[key].as_str().filter(|t| !t.is_empty());
            let url = text("url").map(str::to_string).or_else(|| Some(format!("https://www.youtube.com/watch?v={}", text("id")?)))?;
            // Channels and playlists have other kinds of links.
            url.contains("watch?v=").then(|| RemoteSound {
                name: or(tidy(text("title").unwrap_or("")), "Musique"),
                url,
                via_page_tool: true,
                seconds: e["duration"].as_f64(),
                details: text("channel").or(text("uploader")).map(str::to_string),
            })
        })
        .collect()
}

/// Decodes HTML entities and collapses white space.
fn tidy(text: &str) -> String {
    html_escape::decode_html_entities(text).split_whitespace().collect::<Vec<_>>().join(" ")
}

fn or(text: String, fallback: &str) -> String {
    if text.is_empty() {
        fallback.into()
    } else {
        text
    }
}

// ---------------------------------------------------------------- downloads

/// The name a sound gets once added to a board.
pub fn pad_name(name: &str) -> String {
    clean(name, 60, "Son")
}

/// Downloads a sound once into the cache, shared by preview and add: a second request for a sound already on
/// its way waits for it.
pub fn cached_file(sound: &RemoteSound) -> Result<PathBuf, LinkError> {
    static RUNNING: LazyLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> = LazyLock::new(Mutex::default);
    let hash = Sha256::digest(sound.url.as_bytes());
    let key: String = hash.iter().take(10).map(|b| format!("{b:02X}")).collect();
    let folder = DATA_FOLDER.join("Cache").join("Sources").join(&key);
    let gate = RUNNING.lock().unwrap_or_else(|e| e.into_inner()).entry(key).or_default().clone();
    let _turn = gate.lock();

    // Only a finished sound file counts: downloads in progress have other names.
    if let Some(file) = sound_files(&folder).into_iter().next() {
        return Ok(file);
    }
    let _ = fs::remove_dir_all(&folder);
    let cancel = Cancel::default();
    let result = if sound.via_page_tool {
        links::download(&sound.url, &folder, &cancel, &|_| {})
    } else {
        download_direct(sound, &folder, &cancel).map_err(LinkError::from)
    };
    if result.is_err() {
        let _ = fs::remove_dir_all(&folder);
    }
    result
}

fn download_direct(sound: &RemoteSound, folder: &Path, cancel: &Cancel) -> Result<PathBuf, String> {
    fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    let mut response = net::open(&sound.url, As::Browser)?;
    net::check_status(&response)?;
    let media = response.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("");
    if media.contains("html") {
        return Err("le site n'a pas renvoyé de son".into());
    }
    let path = net::parse(&sound.url).map(|u| PathBuf::from(u.path())).filter(|p| is_sound_file(p));
    let extension = path.map_or("mp3".into(), |p| p.extension().unwrap().to_string_lossy().to_lowercase());
    let part = folder.join("download.part");
    net::save(&mut response, &part, 60 << 20, cancel, &|_| {})?;
    let file = folder.join(format!("{}.{extension}", pad_name(&sound.name)));
    fs::rename(&part, &file).map_err(|e| e.to_string())?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_myinstants() {
        let html = r#"<button class="small-button" onclick="play('/media/sounds/bruh.mp3', 'loader-1', 'bruh')" title="x"></button>
            <div></div><a href="/fr/instant/bruh-1/" class="instant-link link-secondary">Bruh &amp; co  </a>"#;
        let results = parse_instants(&format!("{html}{html}"));
        assert_eq!(results.sounds.len(), 1);
        assert_eq!(results.sounds[0].name, "Bruh & co");
        assert_eq!(results.sounds[0].url, "https://www.myinstants.com/media/sounds/bruh.mp3");
        assert!(!results.has_more);
    }

    #[test]
    fn reads_101soundboards() {
        let html = r#"<a class="c" href="/boards/12-flappy-bird"><b>Flappy Bird</b> 1,077 <i>15,423</i></a>
            <a href="https://www.101soundboards.com/boards/13-no-text"><img></a><a href="/boards/create">+</a>
            <script type="application/ld+json">{"@graph":[{"@type":"AudioObject","name":"♪ Flap - Flappy Bird Sounds",
            "contentUrl":"https://x/1.mp3","duration":"PT1M5S"},{"@type":"AudioObject","contentUrl":"https://x/1.mp3"}]}</script>"#;
        let boards = parse_boards(html);
        assert_eq!(boards.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["Flappy Bird", "no text"]);
        let sounds = parse_audio_objects(html, true);
        assert_eq!((sounds.len(), sounds[0].name.as_str(), sounds[0].duration_text().as_str()), (1, "Flap", "1:05"));
        assert_eq!(parse_audio_objects(html, false)[0].name, "Flap - Flappy Bird Sounds");
    }

    #[test]
    fn reads_music() {
        let json = r#"{"entries":[{"id":"a","url":"https://www.youtube.com/watch?v=a","title":"One More Time","channel":"Daft Punk","duration":320.0},
            {"id":"UC","url":"https://www.youtube.com/channel/UC","title":"chaîne"},{"id":"b","title":"B","duration":null}]}"#;
        let sounds = parse_music(json);
        assert_eq!(sounds.len(), 2);
        assert_eq!((sounds[0].duration_text().as_str(), sounds[0].details.as_deref()), ("5:20", Some("Daft Punk")));
        assert_eq!(sounds[1].url, "https://www.youtube.com/watch?v=b");
        assert!(parse_music("oops").is_empty());
    }
}
