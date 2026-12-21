//! Small HTTP layer: pages as text, and files with progress, a size limit and cancellation.

use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, LazyLock};
use std::time::Duration;
use ureq::http::{Response, Uri};
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use ureq::{Agent, Body};

/// Shared flag that asks a background task to stop.
pub type Cancel = Arc<AtomicBool>;

/// Error text of a task stopped by the user.
pub const CANCELLED: &str = "annulé";

/// How VoxForge presents itself to websites.
#[derive(Clone, Copy)]
pub enum As {
    App,
    /// Some sites answer plain clients with a block page.
    Browser,
}

static APP: LazyLock<Agent> = LazyLock::new(|| agent(concat!("VoxForge/", env!("CARGO_PKG_VERSION"))));
static BROWSER: LazyLock<Agent> = LazyLock::new(|| {
    agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0 Safari/537.36 VoxForge")
});

fn agent(name: &str) -> Agent {
    // The TLS library and root certificates of Windows itself.
    let tls = TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build();
    Agent::config_builder()
        .tls_config(tls)
        .http_status_as_error(false)
        .user_agent(name)
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_recv_body(Some(Duration::from_secs(600)))
        .build()
        .new_agent()
}

/// Any status is returned as is; only an unreachable site is an error.
pub fn open(url: &str, who: As) -> Result<Response<Body>, String> {
    let agent = match who {
        As::App => &*APP,
        As::Browser => &*BROWSER,
    };
    agent
        .get(&ascii(url))
        .header("Accept-Language", "fr-FR,fr;q=0.9,en;q=0.8")
        .call()
        .map_err(|e| format!("site injoignable ({e})"))
}

pub fn check_status(response: &Response<Body>) -> Result<(), String> {
    let status = response.status();
    if status.is_success() {
        return Ok(());
    }
    if response.headers().contains_key("cf-mitigated") {
        return Err("il n'accepte plus que les navigateurs (protection anti-robots). Ouvre-le dans ton navigateur, télécharge les sons, puis glisse-les dans une soundboard.".into());
    }
    Err(format!("le site a répondu « {} {} »", status.as_u16(), status.canonical_reason().unwrap_or("")))
}

/// Text of a page; empty when the page does not exist.
pub fn page(url: &str, who: As) -> Result<String, String> {
    let mut response = open(url, who)?;
    if response.status().as_u16() == 404 {
        return Ok(String::new());
    }
    check_status(&response)?;
    response.body_mut().with_config().limit(40 << 20).lossy_utf8(true).read_to_string().map_err(|e| e.to_string())
}

/// Saves a response to a file, reporting progress 0..1 when the size is known.
pub fn save(response: &mut Response<Body>, path: &Path, max: u64, cancel: &Cancel, progress: &dyn Fn(f32)) -> Result<(), String> {
    let too_big = || format!("fichier trop gros (plus de {} Mo)", max >> 20);
    let length = response.body().content_length();
    if length.is_some_and(|l| l > max) {
        return Err(too_big());
    }
    let mut source = response.body_mut().as_reader();
    let mut target = File::create(path).map_err(|e| e.to_string())?;
    let mut buffer = vec![0u8; 64 << 10];
    let mut total = 0u64;
    loop {
        if cancel.load(Relaxed) {
            return Err(CANCELLED.into());
        }
        let read = source.read(&mut buffer).map_err(|e| format!("téléchargement interrompu ({e})"))?;
        if read == 0 {
            break;
        }
        total += read as u64;
        if total > max {
            return Err(too_big());
        }
        target.write_all(&buffer[..read]).map_err(|e| e.to_string())?;
        if let Some(length) = length.filter(|l| *l > 0) {
            progress(total as f32 / length as f32);
        }
    }
    if length.is_some_and(|l| total < l) {
        return Err("téléchargement incomplet".into());
    }
    Ok(())
}

pub fn parse(url: &str) -> Option<Uri> {
    let uri: Uri = ascii(url.trim()).parse().ok()?;
    let web = matches!(uri.scheme_str(), Some("http" | "https")) && uri.host().is_some_and(|h| !h.is_empty());
    web.then_some(uri)
}

/// Escapes spaces and non-ASCII characters of an otherwise complete link.
fn ascii(url: &str) -> String {
    url.bytes().map(|b| if b > 0x20 && b < 0x7F { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// Escapes a text for use inside a link.
pub fn escape(text: &str) -> String {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"-_.~".contains(&b);
    text.bytes().map(|b| if plain(b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

pub fn unescape(text: &str) -> String {
    let bytes = text.as_bytes();
    let (mut out, mut i) = (Vec::with_capacity(bytes.len()), 0);
    while i < bytes.len() {
        let hex = (bytes[i] == b'%').then(|| bytes.get(i + 1..i + 3)).flatten();
        match hex.and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok()) {
            Some(b) => {
                out.push(b);
                i += 3;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_links() {
        assert_eq!(escape("vine boom é&"), "vine%20boom%20%C3%A9%26");
        assert_eq!(unescape("a%20%C3%A9%zz%"), "a é%zz%");
        assert!(parse("https://x.com/é a.mp3").is_some() && parse("ftp://x").is_none() && parse("bonjour").is_none());
    }
}
