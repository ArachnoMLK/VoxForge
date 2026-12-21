//! Downloads a sound from a link. Direct links to audio files are fetched over HTTP. Links to pages (video
//! sites) are handed to yt-dlp when the user has installed it.

use crate::boards::{clean, is_sound_file, sound_files};
use crate::net::{self, As, Cancel};
use crate::settings::{local_app_data, DATA_FOLDER};
use regex::Regex;
use std::io::{BufRead, BufReader, Read};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::LazyLock;
use std::time::Duration;
use ureq::http::Uri;
use ureq::ResponseExt;

const MAX_BYTES: u64 = 150 << 20;
const CREATE_NEW_CONSOLE: u32 = 0x10;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone)]
pub enum LinkError {
    /// The link is a web page (YouTube, SoundCloud…) and yt-dlp is not installed.
    NeedsPageTool,
    /// yt-dlp ran but could not get the sound (often fixed by updating yt-dlp).
    PageToolFailed(String),
    Cancelled,
    Other(String),
}

impl From<String> for LinkError {
    fn from(message: String) -> Self {
        if message == net::CANCELLED {
            Self::Cancelled
        } else {
            Self::Other(message)
        }
    }
}

impl std::fmt::Display for LinkError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(match self {
            Self::NeedsPageTool => "yt-dlp n'est pas installé",
            Self::Cancelled => net::CANCELLED,
            Self::PageToolFailed(m) | Self::Other(m) => m,
        })
    }
}

/// Downloads the sound behind `url` into `folder` and returns the file.
pub fn download(url: &str, folder: &Path, cancel: &Cancel, progress: &(dyn Fn(f32) + Sync)) -> Result<PathBuf, LinkError> {
    std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    let uri = net::parse(url).ok_or_else(|| "ce lien n'est pas valide".to_string())?;

    // Known video and music sites never serve the file directly.
    if !is_known_page_site(uri.host().unwrap_or_default()) {
        let mut response = net::open(url.trim(), As::App)?;
        net::check_status(&response)?;
        let header = |name| response.headers().get(name).and_then(|v| v.to_str().ok()).map(str::to_string);
        let media = header("content-type").map(|t| t.split(';').next().unwrap_or("").trim().to_lowercase());
        let given = header("content-disposition").and_then(|d| disposition_name(&d));
        if let Some(extension) = extension_for(media.as_deref(), given.as_deref(), response.get_uri()) {
            let last = net::unescape(uri.path().rsplit('/').next().unwrap_or(""));
            let name = given.unwrap_or(last);
            let stem = Path::new(&name).file_stem().unwrap_or_default().to_string_lossy();
            let path = folder.join(format!("{}.{extension}", clean(&stem, 80, "Son")));
            net::save(&mut response, &path, MAX_BYTES, cancel, progress)?;
            return Ok(path);
        }
        if let Some(media) = media.filter(|m| !m.contains("html")) {
            return Err(LinkError::Other(format!("ce lien ne mène pas à un son ({media})")));
        }
    }
    let tool = find_page_tool().ok_or(LinkError::NeedsPageTool)?;
    run_page_tool(&tool, url.trim(), folder, cancel, progress)
}

fn is_known_page_site(host: &str) -> bool {
    const SITES: [&str; 11] = [
        "youtube.com", "youtu.be", "soundcloud.com", "tiktok.com", "twitch.tv", "x.com", "twitter.com", "instagram.com",
        "dailymotion.com", "vimeo.com", "bandcamp.com",
    ];
    let host = host.to_lowercase();
    SITES.iter().any(|s| host.strip_suffix(s).is_some_and(|rest| rest.is_empty() || rest.ends_with('.')))
}

fn extension_for(media: Option<&str>, name: Option<&str>, uri: &Uri) -> Option<String> {
    let known = match media.unwrap_or("") {
        "audio/mpeg" | "audio/mp3" => Some("mp3"),
        "audio/wav" | "audio/x-wav" | "audio/wave" | "audio/vnd.wave" => Some("wav"),
        "audio/mp4" | "audio/x-m4a" | "audio/m4a" => Some("m4a"),
        "audio/aac" | "audio/aacp" => Some("aac"),
        "audio/flac" | "audio/x-flac" => Some("flac"),
        "audio/x-ms-wma" => Some("wma"),
        "audio/aiff" | "audio/x-aiff" => Some("aiff"),
        _ => None,
    };
    known.map(str::to_string).or_else(|| {
        let names = [name, Some(uri.path())];
        let sound = names.into_iter().flatten().map(Path::new).find(|p| is_sound_file(p))?;
        Some(sound.extension()?.to_string_lossy().to_lowercase())
    })
}

/// File name from a Content-Disposition header; the international form wins.
fn disposition_name(header: &str) -> Option<String> {
    static STAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)filename\*\s*=\s*UTF-8'[^']*'([^;]+)").unwrap());
    static PLAIN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)filename\s*=\s*(?:"([^"]*)"|([^;]+))"#).unwrap());
    if let Some(m) = STAR.captures(header) {
        return Some(net::unescape(m[1].trim()));
    }
    let m = PLAIN.captures(header)?;
    m.get(1).or(m.get(2)).map(|name| name.as_str().trim().to_string())
}

// ---------------------------------------------------------------- yt-dlp

/// Path of yt-dlp.exe if the user installed it (PATH, WinGet links or VoxForge\Tools).
pub fn find_page_tool() -> Option<PathBuf> {
    let extra = [local_app_data().join(r"Microsoft\WinGet\Links"), DATA_FOLDER.join("Tools")];
    find_program("yt-dlp.exe", extra)
}

fn find_program(name: &str, extra: impl IntoIterator<Item = PathBuf>) -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    // Not `exists()`: programs from the Microsoft Store are special links it cannot follow.
    std::env::split_paths(&path).chain(extra).map(|f| f.join(name)).find(|p| p.symlink_metadata().is_ok())
}

/// Installs (or updates) yt-dlp with winget, in a visible console so the user sees and answers winget's prompts.
/// Only called when the user clicks the install button. Returns whether yt-dlp is there afterwards.
pub fn install_page_tool(update: bool) -> Result<bool, String> {
    let winget = find_program("winget.exe", [local_app_data().join(r"Microsoft\WindowsApps")])
        .ok_or("winget (App Installer) est introuvable sur ce PC")?;
    Command::new(winget)
        .args([if update { "upgrade" } else { "install" }, "--id", "yt-dlp.yt-dlp", "--exact", "--source", "winget"])
        .creation_flags(CREATE_NEW_CONSOLE)
        .status()
        .map_err(|e| format!("winget n'a pas démarré ({e})"))?;
    Ok(find_page_tool().is_some())
}

/// Runs a yt-dlp search and returns its output.
pub fn search_with_page_tool(query: &str, cancel: &Cancel) -> Result<String, LinkError> {
    let tool = find_page_tool().ok_or(LinkError::NeedsPageTool)?;
    let args = ["--flat-playlist", "--dump-single-json", "--no-warnings", "--encoding", "utf-8", "--", query];
    let mut child = start(&tool, &args)?;
    let (mut out, mut err) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let mut text = Vec::new();
    let mut errors = Vec::new();
    let status = std::thread::scope(|s| {
        s.spawn(|| out.read_to_end(&mut text));
        s.spawn(|| err.read_to_end(&mut errors));
        wait(&mut child, cancel)
    })?;
    if !status.success() && text.is_empty() {
        return Err(LinkError::PageToolFailed(last_error(String::from_utf8_lossy(&errors).lines())));
    }
    Ok(String::from_utf8_lossy(&text).into_owned())
}

fn run_page_tool(tool: &Path, url: &str, folder: &Path, cancel: &Cancel, progress: &(dyn Fn(f32) + Sync)) -> Result<PathBuf, LinkError> {
    static PERCENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\[download\].*?(\d+(?:\.\d+)?)%").unwrap());
    let output = folder.join("%(title).80B.%(ext)s").to_string_lossy().into_owned();
    // Audio-only formats Windows can decode without ffmpeg (AAC in m4a, or mp3).
    let format = "bestaudio[ext=m4a]/bestaudio[ext=mp3]/bestaudio[acodec^=mp4a]";
    let args = [
        "-f", format, "--no-playlist", "--max-filesize", "150M", "--restrict-filenames", "--progress", "--newline", "-o", &output, "--", url,
    ];
    let mut child = start(tool, &args)?;
    let (out, err) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let mut errors = Vec::new();
    let status = std::thread::scope(|s| {
        s.spawn(|| {
            for line in BufReader::new(out).split(b'\n').map_while(Result::ok) {
                let line = String::from_utf8_lossy(&line);
                if let Some(percent) = PERCENT.captures(&line).and_then(|m| m[1].parse::<f32>().ok()) {
                    progress(percent / 100.0);
                }
            }
        });
        s.spawn(|| BufReader::new(err).read_to_end(&mut errors));
        wait(&mut child, cancel)
    })?;
    match sound_files(folder).into_iter().next() {
        Some(file) if status.success() => Ok(file),
        _ => Err(LinkError::PageToolFailed(last_error(String::from_utf8_lossy(&errors).lines()))),
    }
}

fn last_error<'a>(lines: impl DoubleEndedIterator<Item = &'a str>) -> String {
    lines
        .rev()
        .find_map(|l| l.trim().strip_prefix("ERROR:"))
        .map_or("yt-dlp n'a pas pu récupérer le son".into(), |l| l.trim().into())
}

fn start(tool: &Path, args: &[&str]) -> Result<Child, LinkError> {
    Command::new(tool)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| LinkError::Other(format!("yt-dlp n'a pas démarré ({e})")))
}

fn wait(child: &mut Child, cancel: &Cancel) -> Result<ExitStatus, LinkError> {
    loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            return Ok(status);
        }
        if cancel.load(Relaxed) {
            // yt-dlp runs as a small starter and a child of it: stop both.
            let pid = child.id().to_string();
            let _ = Command::new("taskkill").args(["/T", "/F", "/PID", &pid]).creation_flags(CREATE_NO_WINDOW).output();
            let _ = child.kill();
            let _ = child.wait();
            return Err(LinkError::Cancelled);
        }
        std::thread::sleep(Duration::from_millis(40));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_links() {
        assert!(is_known_page_site("www.youtube.com") && is_known_page_site("youtu.be") && !is_known_page_site("notx.com"));
        assert_eq!(disposition_name("attachment; filename=\"a b.mp3\"").unwrap(), "a b.mp3");
        assert_eq!(disposition_name("attachment; filename=x.mp3; filename*=UTF-8''%C3%A9.mp3").unwrap(), "é.mp3");
        let uri: Uri = "https://a.com/b/Son.MP3".parse().unwrap();
        assert_eq!(extension_for(Some("application/octet-stream"), None, &uri).unwrap(), "mp3");
        assert_eq!(extension_for(Some("text/html"), None, &"https://a.com/".parse().unwrap()), None);
    }
}
