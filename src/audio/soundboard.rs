//! Soundboard pads and the mixer that plays them into the outgoing voice.

use super::{decode, packs::Generator};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

pub type Samples = Arc<Vec<f32>>;

enum Source {
    Synth(Generator),
    File(PathBuf),
}

/// A pad: either a user file or a sound synthesised by the app.
pub struct Clip {
    /// Unique for the life of the app.
    pub id: u64,
    pub name: String,
    source: Source,
    cache: Mutex<Option<(u32, Samples)>>,
}

impl Clip {
    fn new(name: String, source: Source) -> Arc<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Arc::new(Self { id: NEXT.fetch_add(1, Relaxed), name, source, cache: Mutex::new(None) })
    }

    pub fn from_file(path: PathBuf) -> Arc<Self> {
        let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        Self::new(name, Source::File(path))
    }

    pub fn synth(name: &str, generator: Generator) -> Arc<Self> {
        Self::new(name.into(), Source::Synth(generator))
    }

    pub fn path(&self) -> Option<&Path> {
        match &self.source {
            Source::File(path) => Some(path),
            Source::Synth(_) => None,
        }
    }

    /// True once decoded at this rate, so playing it will not stall.
    pub fn is_ready(&self, rate: u32) -> bool {
        self.cache.try_lock().is_ok_and(|c| c.as_ref().is_some_and(|(r, _)| *r == rate))
    }

    /// Mono samples at the given rate, decoded once and cached.
    pub fn samples(&self, rate: u32) -> Result<Samples, String> {
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((r, samples)) = cache.as_ref() {
            if *r == rate {
                return Ok(samples.clone());
            }
        }
        let samples = Arc::new(match &self.source {
            Source::Synth(generate) => normalize(generate(rate)),
            Source::File(path) => decode::decode(path, rate)?,
        });
        *cache = Some((rate, samples.clone()));
        Ok(samples)
    }
}

/// Synthesised sounds all peak at the same level, so no pad is much louder than another.
fn normalize(mut samples: Vec<f32>) -> Vec<f32> {
    let peak = samples.iter().fold(0f32, |m, s| m.max(s.abs()));
    if peak > 0.0 {
        let gain = 0.75 / peak;
        samples.iter_mut().for_each(|s| *s *= gain);
    }
    samples
}

struct Playback {
    clip: u64,
    samples: Samples,
    position: usize,
    paused: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum PlayState {
    Silent,
    Playing,
    /// Every sound is on hold.
    Paused,
}

pub struct Soundboard {
    volume: AtomicU32,
    playing: Mutex<Vec<Playback>>,
}

impl Soundboard {
    const MAX_VOICES: usize = 8;

    pub fn new() -> Self {
        Self { volume: AtomicU32::new(0.8f32.to_bits()), playing: Mutex::default() }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<Playback>> {
        self.playing.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn volume(&self) -> f32 {
        f32::from_bits(self.volume.load(Relaxed))
    }

    pub fn set_volume(&self, volume: f32) {
        self.volume.store(volume.to_bits(), Relaxed);
    }

    pub fn play(&self, clip: &Clip, samples: Samples) {
        if samples.is_empty() {
            return;
        }
        let mut playing = self.lock();
        if playing.len() >= Self::MAX_VOICES {
            playing.remove(0);
        }
        playing.push(Playback { clip: clip.id, samples, position: 0, paused: false });
    }

    /// Pauses the clip, or resumes it if it was paused. Returns true when it is now paused.
    pub fn toggle_pause(&self, clip: u64) -> bool {
        Self::toggle(self.lock().iter_mut().filter(|p| p.clip == clip).collect())
    }

    /// Pauses every playing sound, or resumes them all when everything is already paused. Returns true when paused.
    pub fn toggle_pause_all(&self) -> bool {
        Self::toggle(self.lock().iter_mut().collect())
    }

    fn toggle(playing: Vec<&mut Playback>) -> bool {
        let pause = playing.iter().any(|p| !p.paused);
        for p in playing {
            p.paused = pause;
        }
        pause
    }

    pub fn state(&self) -> PlayState {
        let playing = self.lock();
        if playing.is_empty() {
            PlayState::Silent
        } else if playing.iter().all(|p| p.paused) {
            PlayState::Paused
        } else {
            PlayState::Playing
        }
    }

    /// Clips being played: (clip id, progress 0..1 of the newest playback, on hold).
    pub fn progress(&self) -> Vec<(u64, f32, bool)> {
        let mut found: Vec<(u64, f32, bool)> = Vec::new();
        for p in self.lock().iter().rev() {
            match found.iter_mut().find(|f| f.0 == p.clip) {
                Some(known) => known.2 &= p.paused,
                None => found.push((p.clip, p.position as f32 / p.samples.len() as f32, p.paused)),
            }
        }
        found
    }

    pub fn is_playing(&self, clip: u64) -> bool {
        self.lock().iter().any(|p| p.clip == clip)
    }

    pub fn stop(&self, clip: u64) {
        self.lock().retain(|p| p.clip != clip);
    }

    pub fn stop_all(&self) {
        self.lock().clear();
    }

    pub fn mix_into(&self, destination: &mut [f32]) {
        let volume = self.volume();
        self.lock().retain_mut(|p| {
            if p.paused {
                return true;
            }
            let rest = &p.samples[p.position..];
            for (out, s) in destination.iter_mut().zip(rest) {
                *out += s * volume;
            }
            p.position += rest.len().min(destination.len());
            p.position < p.samples.len()
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pause_keeps_the_place() {
        let board = Soundboard::new();
        board.set_volume(1.0);
        let clip = Clip::synth("x", |_| vec![]);
        board.play(&clip, Arc::new((0..100).map(|i| i as f32).collect()));
        let mix = |n: usize| {
            let mut out = vec![0f32; n];
            board.mix_into(&mut out);
            out
        };
        assert_eq!(mix(10)[9], 9.0);
        assert!(board.toggle_pause(clip.id));
        assert_eq!(board.state(), PlayState::Paused);
        assert!(mix(10).iter().all(|s| *s == 0.0));
        assert!(!board.toggle_pause_all());
        assert_eq!(mix(10)[0], 10.0);
        assert_eq!(mix(200)[79], 99.0);
        assert_eq!(board.state(), PlayState::Silent);
    }
}
