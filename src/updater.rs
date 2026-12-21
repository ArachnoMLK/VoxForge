//! Automatic updates from the GitHub releases of the VoxForge repository.
//! A release ships "VoxForge-win-x64.zip" and "VoxForge-win-x64.zip.sha256". The update is downloaded and
//! checked in the background, then put in place when VoxForge quits: Windows lets a running program be
//! renamed, so the new one takes its place right away and the old one is deleted at the next start.

use crate::net::{self, As, Cancel};
use crate::settings::local_app_data;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use windows::core::{w, HSTRING};
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW, VS_FIXEDFILEINFO};

const REPOSITORY: &str = "ArachnoMLK/VoxForge";
const ASSET: &str = "VoxForge-win-x64.zip";
const EXE: &str = "VoxForge.exe";

#[derive(Clone, Copy, PartialEq, PartialOrd, Debug)]
pub struct Version(u16, u16, u16);

impl Version {
    pub fn current() -> Self {
        Self::parse(env!("CARGO_PKG_VERSION")).unwrap()
    }

    fn parse(text: &str) -> Option<Self> {
        let mut parts = text.trim_start_matches(['v', 'V']).split('.').map(|p| p.parse().ok());
        Some(Self(parts.next()??, parts.next()??, parts.next().unwrap_or(Some(0))?))
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

/// A newer release found on GitHub.
#[derive(Clone, Debug)]
pub struct Update {
    pub version: Version,
    zip_url: String,
    hash_url: Option<String>,
}

/// Returns the latest release when it is newer than this build.
pub fn check() -> Result<Option<Update>, String> {
    let text = net::page(&format!("https://api.github.com/repos/{REPOSITORY}/releases/latest"), As::App)?;
    Ok(newer_release(&text, Version::current()))
}

fn newer_release(json: &str, current: Version) -> Option<Update> {
    let release: Value = serde_json::from_str(json).ok()?;
    if release["draft"] == true || release["prerelease"] == true {
        return None;
    }
    let version = Version::parse(release["tag_name"].as_str()?).filter(|v| *v > current)?;
    let asset = |name: &str| {
        let url = release["assets"].as_array()?.iter().find(|a| a["name"] == name)?["browser_download_url"].as_str()?;
        url.starts_with("https://github.com/").then(|| url.to_string())
    };
    Some(Update { version, zip_url: asset(ASSET)?, hash_url: asset(&format!("{ASSET}.sha256")) })
}

/// Downloads, checks and unpacks the update. Returns the folder holding the new files.
pub fn download(update: &Update, progress: &dyn Fn(f32)) -> Result<PathBuf, String> {
    let folder = local_app_data().join("VoxForge").join("Updates").join(update.version.to_string());
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let result = download_into(update, &folder, progress);
    if result.is_err() {
        let _ = fs::remove_dir_all(&folder);
    }
    result
}

fn download_into(update: &Update, folder: &Path, progress: &dyn Fn(f32)) -> Result<PathBuf, String> {
    let zip = folder.join(ASSET);
    let mut response = net::open(&update.zip_url, As::App)?;
    net::check_status(&response)?;
    net::save(&mut response, &zip, 300 << 20, &Cancel::default(), progress)?;

    if let Some(url) = &update.hash_url {
        let expected = net::page(url, As::App)?;
        let expected = expected.trim_start_matches('\u{feff}').split_whitespace().next().unwrap_or("").to_lowercase();
        let actual: String = Sha256::digest(fs::read(&zip).map_err(|e| e.to_string())?).iter().map(|b| format!("{b:02x}")).collect();
        if actual != expected {
            return Err("le fichier de mise à jour est abîmé (empreinte différente)".into());
        }
    }
    let staging = folder.join("app");
    unzip(&zip, &staging)?;
    let _ = fs::remove_file(&zip);
    match file_version(&staging.join(EXE)) {
        None => Err("la mise à jour ne contient pas VoxForge".into()),
        Some(version) if version != update.version => Err("la version téléchargée ne correspond pas à la release".into()),
        Some(_) => Ok(staging),
    }
}

pub fn unzip(zip: &Path, target: &Path) -> Result<(), String> {
    let file = File::open(zip).map_err(|e| e.to_string())?;
    zip::ZipArchive::new(file).and_then(|mut archive| archive.extract(target)).map_err(|e| format!("archive illisible ({e})"))
}

/// Version written in a program's properties.
fn file_version(exe: &Path) -> Option<Version> {
    let path = HSTRING::from(exe);
    unsafe {
        let size = GetFileVersionInfoSizeW(&path, None);
        if size == 0 {
            return None;
        }
        // u64 elements keep the block aligned.
        let mut data = vec![0u64; size as usize / 8 + 1];
        GetFileVersionInfoW(&path, None, size, data.as_mut_ptr() as _).ok()?;
        let (mut info, mut length) = (std::ptr::null_mut(), 0);
        if !VerQueryValueW(data.as_ptr() as _, w!("\\"), &mut info, &mut length).as_bool() || info.is_null() {
            return None;
        }
        let info = (info as *const VS_FIXEDFILEINFO).read_unaligned();
        Some(Version((info.dwFileVersionMS >> 16) as u16, info.dwFileVersionMS as u16, (info.dwFileVersionLS >> 16) as u16))
    }
}

/// Puts the new files in the app folder, over the running program. Returns the program to start again.
pub fn install(staging: &Path) -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    install_over(staging, &exe).map_err(|e| e.to_string())?;
    if let Some(folder) = staging.parent() {
        let _ = fs::remove_dir_all(folder);
    }
    Ok(exe)
}

fn install_over(staging: &Path, exe: &Path) -> std::io::Result<()> {
    let folder = exe.parent().unwrap_or(Path::new("."));
    for entry in fs::read_dir(staging)?.flatten() {
        // Everything but the program itself is optional: only the program decides whether the update worked.
        // "VoxForge.dll" is there for the updater of the .NET versions only.
        if entry.path().is_file() && entry.file_name() != EXE && entry.file_name() != "VoxForge.dll" {
            let _ = fs::copy(entry.path(), folder.join(entry.file_name()));
        }
    }
    let fresh = folder.join("VoxForge.exe.new");
    fs::copy(staging.join(EXE), &fresh)?;
    let old = old_exe(folder);
    let _ = fs::remove_file(&old);
    fs::rename(exe, &old)?;
    fs::rename(&fresh, exe).inspect_err(|_| {
        let _ = fs::rename(&old, exe);
    })
}

fn old_exe(folder: &Path) -> PathBuf {
    folder.join("VoxForge.exe.old")
}

/// Removes what an update left behind: the previous program, and the files of the .NET versions.
pub fn clean_up() {
    let Some(folder) = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.to_path_buf())) else { return };
    let _ = fs::remove_file(old_exe(&folder));
    if folder.join("VoxForge.runtimeconfig.json").exists() {
        for name in [
            "NAudio.dll", "NAudio.Asio.dll", "NAudio.Core.dll", "NAudio.Midi.dll", "NAudio.Wasapi.dll", "NAudio.WinForms.dll",
            "NAudio.WinMM.dll", "VoxForge.deps.json", "VoxForge.pdb", "VoxForge.dll", "VoxForge.runtimeconfig.json",
        ] {
            let _ = fs::remove_file(folder.join(name));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_only_newer_complete_releases() {
        let release = |tag: &str, host: &str| {
            format!(r#"{{"tag_name":"{tag}","draft":false,"prerelease":false,"assets":[{{"name":"{ASSET}","browser_download_url":"https://{host}/z"}}]}}"#)
        };
        let now = Version(0, 7, 0);
        assert_eq!(newer_release(&release("v0.10.0", "github.com"), now).unwrap().version, Version(0, 10, 0));
        assert!(newer_release(&release("v0.7.0", "github.com"), now).is_none());
        assert!(newer_release(&release("v0.8", "evil.com"), now).is_none());
        assert!(newer_release(r#"{"tag_name":"v9.0.0","assets":[]}"#, now).is_none());
        assert!(newer_release("", now).is_none());
    }

    #[test]
    fn replaces_the_program() {
        let root = std::env::temp_dir().join(format!("voxforge-test-{}", std::process::id()));
        let (staging, app) = (root.join("new"), root.join("app"));
        fs::create_dir_all(&staging).unwrap();
        fs::create_dir_all(&app).unwrap();
        fs::write(staging.join(EXE), "new").unwrap();
        fs::write(staging.join("VoxForge.dll"), "marker").unwrap();
        fs::write(app.join(EXE), "old").unwrap();
        install_over(&staging, &app.join(EXE)).unwrap();
        assert_eq!(fs::read_to_string(app.join(EXE)).unwrap(), "new");
        assert_eq!(fs::read_to_string(old_exe(&app)).unwrap(), "old");
        assert!(!app.join("VoxForge.dll").exists());
        fs::remove_dir_all(root).unwrap();
    }
}
