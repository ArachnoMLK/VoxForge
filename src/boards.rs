//! Soundboards: the built-in ones, and the user's, each a folder under %AppData%\VoxForge\Boards.

use crate::audio::packs::PACKS;
use crate::audio::soundboard::Clip;
use crate::settings::DATA_FOLDER;
use std::cmp::Ordering;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, LazyLock};
use windows::core::HSTRING;
use windows::Win32::UI::Shell::StrCmpLogicalW;

pub const EXTENSIONS: [&str; 8] = ["wav", "mp3", "m4a", "wma", "flac", "aiff", "aif", "aac"];

pub static ROOT: LazyLock<PathBuf> = LazyLock::new(|| DATA_FOLDER.join("Boards"));

/// A named page of soundboard pads.
#[derive(Clone)]
pub struct Board {
    /// Unique for the life of the app; survives renaming.
    pub id: u64,
    pub name: String,
    /// `None` for a built-in board, whose sounds are synthesised in code.
    pub folder: Option<PathBuf>,
    pub clips: Vec<Arc<Clip>>,
}

impl Board {
    fn new(name: String, folder: Option<PathBuf>, clips: Vec<Arc<Clip>>) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self { id: NEXT.fetch_add(1, Relaxed), name, folder, clips }
    }

    fn from_folder(folder: PathBuf) -> Self {
        let clips = sound_files(&folder).into_iter().map(Clip::from_file).collect();
        Self::new(file_name(&folder), Some(folder), clips)
    }

    pub fn is_built_in(&self) -> bool {
        self.folder.is_none()
    }

    pub fn has_sound_named(&self, name: &str) -> bool {
        self.clips.iter().any(|c| c.name.to_lowercase() == name.to_lowercase())
    }
}

pub fn load_all() -> io::Result<Vec<Board>> {
    move_first_version_sounds();
    let mut boards: Vec<Board> = PACKS
        .iter()
        .map(|p| Board::new(p.name.into(), None, p.sounds.iter().map(|(name, make)| Clip::synth(name, *make)).collect()))
        .collect();
    fs::create_dir_all(&*ROOT)?;
    let mut folders: Vec<PathBuf> = fs::read_dir(&*ROOT)?.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    folders.sort_by(|a, b| by_name(a, b));
    boards.extend(folders.into_iter().map(Board::from_folder));
    Ok(boards)
}

pub fn create(name: &str) -> io::Result<Board> {
    let folder = unique(&*ROOT, &clean(name, 100, "Soundboard"), "");
    fs::create_dir_all(&folder)?;
    Ok(Board::from_folder(folder))
}

/// The board as it is once renamed. Its pads are new ones, read from the moved folder.
pub fn rename(board: &Board, new_name: &str) -> io::Result<Board> {
    let name = clean(new_name, 100, "Soundboard");
    let Some(folder) = board.folder.as_ref().filter(|_| name != board.name) else { return Ok(board.clone()) };
    // Only the case changes: Windows sees the same folder, so it is not "already taken".
    let same = name.to_lowercase() == board.name.to_lowercase();
    let target = if same { ROOT.join(&name) } else { unique(&*ROOT, &name, "") };
    fs::rename(folder, &target)?;
    Ok(Board { id: board.id, ..Board::from_folder(target) })
}

pub fn delete(board: &Board) -> io::Result<()> {
    match &board.folder {
        Some(folder) if folder.exists() => fs::remove_dir_all(folder),
        _ => Ok(()),
    }
}

/// Copies a sound into a board folder under `name` and decodes it, which proves it can be played.
/// The caller adds the returned pad to the board.
pub fn import(folder: &Path, source: &Path, name: &str, rate: u32) -> Result<Arc<Clip>, String> {
    static NAMING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let extension = source.extension().unwrap_or_default().to_string_lossy();
    let target = {
        // One at a time, so two sounds of the same name never get the same file.
        let _naming = NAMING.lock();
        let target = unique(folder, name, &format!(".{extension}"));
        fs::copy(source, &target).map_err(|e| e.to_string())?;
        target
    };
    let clip = Clip::from_file(target.clone());
    match clip.samples(rate) {
        Ok(_) => Ok(clip),
        Err(e) => {
            let _ = fs::remove_file(target);
            Err(e)
        }
    }
}

pub fn is_sound_file(path: &Path) -> bool {
    path.extension().is_some_and(|e| EXTENSIONS.contains(&e.to_string_lossy().to_lowercase().as_str()))
}

pub fn sound_files(folder: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(folder) else { return Vec::new() };
    let mut files: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| is_sound_file(p) && p.is_file()).collect();
    files.sort_by(|a, b| by_name(a, b));
    files
}

pub fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// A name Windows accepts for a file or folder.
pub fn clean(name: &str, max: usize, fallback: &str) -> String {
    let allowed: String = name.chars().filter(|c| !c.is_control() && !r#"<>:"/\|?*"#.contains(*c)).collect();
    let trim = |s: &str| s.trim_matches(|c: char| c == '.' || c.is_whitespace()).to_string();
    let cut: String = trim(&allowed).chars().take(max).collect();
    Some(trim(&cut)).filter(|s| !s.is_empty()).unwrap_or_else(|| fallback.into())
}

/// The order Windows Explorer uses.
fn by_name(a: &Path, b: &Path) -> Ordering {
    unsafe { StrCmpLogicalW(&HSTRING::from(file_name(a)), &HSTRING::from(file_name(b))) }.cmp(&0)
}

fn unique(folder: &Path, name: &str, extension: &str) -> PathBuf {
    let first = folder.join(format!("{name}{extension}"));
    if !first.exists() {
        return first;
    }
    (2..).map(|i| folder.join(format!("{name} ({i}){extension}"))).find(|p| !p.exists()).unwrap()
}

/// v0.1 kept user sounds in %AppData%\VoxForge\Sounds; they become a "Mes sons" board.
fn move_first_version_sounds() {
    let (old, new) = (DATA_FOLDER.join("Sounds"), ROOT.join("Mes sons"));
    if old.is_dir() && !new.exists() {
        // On failure the old folder stays in place and nothing is lost.
        let _ = fs::create_dir_all(&*ROOT).and_then(|()| fs::rename(old, new));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_names() {
        assert_eq!(clean("  a/b:c?.  ", 60, "Son"), "abc");
        assert_eq!(clean("...", 60, "Son"), "Son");
        assert_eq!(clean("éèà 12", 3, "Son"), "éèà");
        assert!(is_sound_file(Path::new("x.MP3")) && !is_sound_file(Path::new("x.mp3.part")));
    }
}
