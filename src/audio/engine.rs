//! Microphone -> effects -> soundboard mix -> virtual cable (and optional headphone monitor).
//! Everything is processed on the capture thread, block by block, to keep latency low; each output has its
//! own thread that plays what the capture thread queued for it.

use super::devices;
use super::effects::{EffectBank, EffectChain};
use super::soundboard::{Samples, Soundboard};
use std::collections::VecDeque;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use windows::core::{w, HSTRING};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CoTaskMemFree, CLSCTX_ALL};
use windows::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW, CreateEventW, WaitForSingleObject,
};

type Result<T> = windows::core::Result<T>;

/// Units of 100 ns, as Windows counts audio buffer lengths.
const MS: i64 = 10_000;
const OUTPUT_LATENCY: i64 = 30 * MS;
/// If an output queue grows past this (clock drift between devices), it is flushed.
const MAX_QUEUED_MS: usize = 120;

pub enum EngineEvent {
    /// A device failed or disappeared: the engine is no longer running.
    Faulted(String),
    /// A block failed but the engine kept running.
    Glitched(&'static str),
}

type Listener = Arc<dyn Fn(EngineEvent) + Send + Sync>;

/// Controls and levels shared with the UI.
pub struct Live {
    input_gain: AtomicU32,
    muted: AtomicBool,
    input_peak: AtomicU32,
    output_peak: AtomicU32,
}

impl Live {
    pub fn new() -> Self {
        Self {
            input_gain: AtomicU32::new(1f32.to_bits()),
            muted: AtomicBool::new(false),
            input_peak: AtomicU32::new(0),
            output_peak: AtomicU32::new(0),
        }
    }

    pub fn input_gain(&self) -> f32 {
        f32::from_bits(self.input_gain.load(Relaxed))
    }

    pub fn set_input_gain(&self, gain: f32) {
        self.input_gain.store(gain.to_bits(), Relaxed);
    }

    pub fn muted(&self) -> bool {
        self.muted.load(Relaxed)
    }

    pub fn set_muted(&self, muted: bool) {
        self.muted.store(muted, Relaxed);
    }

    /// Microphone and output peaks since the last call, 0..1.
    pub fn take_peaks(&self) -> (f32, f32) {
        (f32::from_bits(self.input_peak.swap(0, Relaxed)), f32::from_bits(self.output_peak.swap(0, Relaxed)))
    }

    fn raise_peaks(&self, input: f32, output: f32) {
        // The bits of positive floats sort like the floats themselves.
        self.input_peak.fetch_max(input.to_bits(), Relaxed);
        self.output_peak.fetch_max(output.to_bits(), Relaxed);
    }
}

/// A running engine; dropping it stops the sound and closes the devices.
pub struct Engine {
    pub rate: u32,
    stop: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
}

impl Engine {
    pub fn start(
        mic: &str,
        outputs: &[&str],
        bank: Arc<EffectBank>,
        board: Arc<Soundboard>,
        live: Arc<Live>,
        listener: Listener,
    ) -> std::result::Result<Self, String> {
        let stop = Arc::new(AtomicBool::new(false));
        // Only the first failure is reported, and none once the engine is being stopped.
        let fault = {
            let (stop, listener) = (stop.clone(), listener.clone());
            Arc::new(move |error: windows::core::Error| {
                if !stop.swap(true, Relaxed) {
                    listener(EngineEvent::Faulted(error.message()));
                }
            })
        };
        let queues: Vec<Arc<Queue>> = outputs.iter().map(|_| Arc::default()).collect();

        let (ready, wait) = channel();
        let mut engine = Self { rate: 0, stop: stop.clone(), threads: Vec::new() };
        {
            let (mic, queues, stop, fault) = (mic.to_string(), queues.clone(), stop.clone(), fault.clone());
            engine.threads.push(std::thread::spawn(move || {
                let process = |rate| Processor {
                    chain: EffectChain::new(bank, rate),
                    board,
                    live,
                    queues,
                    listener,
                    mix: Vec::new(),
                    max_queued: rate as usize * MAX_QUEUED_MS / 1000,
                };
                if let Err(e) = unsafe { capture(&mic, &stop, &ready, process) } {
                    if ready.send(Err(e.clone())).is_err() {
                        fault(e);
                    }
                }
            }));
        }
        engine.rate = wait.recv().map_err(|e| e.to_string())?.map_err(|e| e.message())?;
        drop(wait);

        for (id, queue) in outputs.iter().zip(queues) {
            let (id, stop, fault, rate) = (id.to_string(), stop.clone(), fault.clone(), engine.rate);
            let (ready, wait) = channel();
            engine.threads.push(std::thread::spawn(move || {
                let fill = move |out: &mut [f32]| {
                    queue.take(out);
                    true
                };
                if let Err(e) = unsafe { render(Some(&id), rate, &stop, &ready, fill) } {
                    if ready.send(Err(e.clone())).is_err() {
                        fault(e);
                    }
                }
            }));
            wait.recv().map_err(|e| e.to_string())?.map_err(|e| e.message())?;
        }
        Ok(engine)
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

/// Mono samples waiting to be played by one output.
#[derive(Default)]
struct Queue(Mutex<VecDeque<f32>>);

impl Queue {
    fn push(&self, samples: &[f32], max: usize) {
        let mut queue = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if queue.len() > max {
            queue.clear();
        }
        queue.extend(samples);
    }

    /// Fills `out`, with silence where nothing is queued yet.
    fn take(&self, out: &mut [f32]) {
        let mut queue = self.0.lock().unwrap_or_else(|e| e.into_inner());
        for s in out {
            *s = queue.pop_front().unwrap_or(0.0);
        }
    }
}

struct Processor {
    chain: EffectChain,
    board: Arc<Soundboard>,
    live: Arc<Live>,
    queues: Vec<Arc<Queue>>,
    listener: Listener,
    mix: Vec<f32>,
    max_queued: usize,
}

impl Processor {
    /// Turns a block of microphone samples into the outgoing voice and queues it for every output.
    fn run(&mut self, voice: &mut [f32]) {
        let gain = if self.live.muted() { 0.0 } else { self.live.input_gain() };
        let mut input_peak = 0f32;
        for s in voice.iter_mut() {
            *s *= gain;
            input_peak = input_peak.max(s.abs());
        }

        // A panic here would end the capture thread and silence the user: the effects start over instead.
        if catch_unwind(AssertUnwindSafe(|| self.chain.process(voice))).is_err() {
            self.chain.reset();
            (self.listener)(EngineEvent::Glitched("effets réinitialisés"));
        }
        self.mix.clear();
        self.mix.resize(voice.len(), 0.0);
        if catch_unwind(AssertUnwindSafe(|| self.board.mix_into(&mut self.mix))).is_err() {
            self.mix.fill(0.0);
            self.board.stop_all();
            (self.listener)(EngineEvent::Glitched("sons arrêtés"));
        }

        let mut output_peak = 0f32;
        for (s, sound) in voice.iter_mut().zip(&self.mix) {
            *s = soft_limit(*s + sound);
            output_peak = output_peak.max(s.abs());
        }
        for queue in &self.queues {
            queue.push(voice, self.max_queued);
        }
        self.live.raise_peaks(input_peak, output_peak);
    }
}

/// Transparent below 0.8, then bends smoothly towards 1 instead of hard clipping.
fn soft_limit(x: f32) -> f32 {
    const KNEE: f32 = 0.8;
    let magnitude = x.abs();
    if magnitude <= KNEE {
        return x;
    }
    (KNEE + (1.0 - KNEE) * ((magnitude - KNEE) / (1.0 - KNEE)).tanh()).copysign(x)
}

// ---------------------------------------------------------------- Windows audio

/// An event Windows signals when a device wants service, closed on drop.
struct Signal(HANDLE);

impl Signal {
    fn new() -> Result<Self> {
        Ok(Self(unsafe { CreateEventW(None, false, false, None)? }))
    }

    /// False after a second without a signal.
    fn wait(&self) -> bool {
        unsafe { WaitForSingleObject(self.0, 1000) == WAIT_OBJECT_0 }
    }
}

impl Drop for Signal {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Asks Windows to schedule this thread ahead of ordinary work while it handles sound.
struct ProAudio(Option<HANDLE>);

impl ProAudio {
    fn new() -> Self {
        Self(unsafe { AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut 0) }.ok())
    }
}

impl Drop for ProAudio {
    fn drop(&mut self) {
        if let Some(handle) = self.0 {
            let _ = unsafe { AvRevertMmThreadCharacteristics(handle) };
        }
    }
}

#[derive(Clone, Copy)]
enum SampleKind {
    Float32,
    Pcm16,
    Pcm24,
    Pcm32,
}

impl SampleKind {
    unsafe fn of(format: *const WAVEFORMATEX) -> Option<Self> {
        let basic = format.read_unaligned();
        let tag = match basic.wFormatTag as u32 {
            // "Extensible": the real tag is the first field of the sub-format id.
            0xFFFE => (format as *const WAVEFORMATEXTENSIBLE).read_unaligned().SubFormat.data1,
            tag => tag,
        };
        match (tag, basic.wBitsPerSample) {
            (3, 32) => Some(Self::Float32),
            (1, 16) => Some(Self::Pcm16),
            (1, 24) => Some(Self::Pcm24),
            (1, 32) => Some(Self::Pcm32),
            _ => None,
        }
    }

    fn read(self, b: &[u8]) -> f32 {
        match self {
            Self::Float32 => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
            Self::Pcm16 => i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0,
            Self::Pcm24 => i32::from_le_bytes([0, b[0], b[1], b[2]]) as f32 / 2_147_483_648.0,
            Self::Pcm32 => i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32 / 2_147_483_648.0,
        }
    }
}

/// Records from a microphone until `stop`. Sends the device's sample rate through `ready` once it runs.
unsafe fn capture(
    mic: &str,
    stop: &AtomicBool,
    ready: &Sender<Result<u32>>,
    processor: impl FnOnce(u32) -> Processor,
) -> Result<()> {
    let client: IAudioClient = devices::enumerator()?.GetDevice(&HSTRING::from(mic))?.Activate(CLSCTX_ALL, None)?;
    let format = client.GetMixFormat()?;
    let basic = format.read_unaligned();
    let kind = SampleKind::of(format);
    let (rate, channels, frame_size) = (basic.nSamplesPerSec, basic.nChannels as usize, basic.nBlockAlign as usize);
    let opened = client.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, 100 * MS, 0, format, None);
    CoTaskMemFree(Some(format as _));
    opened?;
    let kind = kind.ok_or_else(|| windows::core::Error::from(AUDCLNT_E_UNSUPPORTED_FORMAT))?;
    let sample_size = frame_size / channels;

    let signal = Signal::new()?;
    client.SetEventHandle(signal.0)?;
    let source: IAudioCaptureClient = client.GetService()?;
    let mut processor = processor(rate);
    let mut voice: Vec<f32> = Vec::new();
    let _priority = ProAudio::new();
    client.Start()?;
    let _ = ready.send(Ok(rate));

    while !stop.load(Relaxed) {
        signal.wait();
        // Fails once the device is unplugged, which ends the loop with the reason.
        while source.GetNextPacketSize()? > 0 {
            let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0u32, 0u32);
            source.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
            voice.clear();
            if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
                voice.resize(frames as usize, 0.0);
            } else {
                let bytes = std::slice::from_raw_parts(data, frames as usize * frame_size);
                voice.extend(
                    bytes
                        .chunks_exact(frame_size)
                        .map(|f| f.chunks_exact(sample_size).map(|s| kind.read(s)).sum::<f32>() / channels as f32),
                );
            }
            source.ReleaseBuffer(frames)?;
            processor.run(&mut voice);
        }
    }
    client.Stop()
}

/// Plays mono samples from `fill` on a device (the Windows default when `None`) until `stop`, or until `fill` returns false.
unsafe fn render(
    device: Option<&str>,
    rate: u32,
    stop: &AtomicBool,
    ready: &Sender<Result<()>>,
    mut fill: impl FnMut(&mut [f32]) -> bool,
) -> Result<()> {
    let devices = devices::enumerator()?;
    let device = match device {
        Some(id) => devices.GetDevice(&HSTRING::from(id))?,
        None => devices.GetDefaultAudioEndpoint(eRender, eConsole)?,
    };
    let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
    let format = WAVEFORMATEX {
        wFormatTag: 3, // 32-bit float
        nChannels: 2,
        nSamplesPerSec: rate,
        nAvgBytesPerSec: rate * 8,
        nBlockAlign: 8,
        wBitsPerSample: 32,
        cbSize: 0,
    };
    // Windows converts to whatever rate and channel count the device runs at.
    let flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
    client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, OUTPUT_LATENCY, 0, &format, None)?;
    let signal = Signal::new()?;
    client.SetEventHandle(signal.0)?;
    let target: IAudioRenderClient = client.GetService()?;
    let size = client.GetBufferSize()?;
    let mut mono = vec![0f32; size as usize];
    target.GetBuffer(size)?;
    target.ReleaseBuffer(size, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)?;
    let _priority = ProAudio::new();
    client.Start()?;
    let _ = ready.send(Ok(()));

    let mut more = true;
    while more && !stop.load(Relaxed) {
        signal.wait();
        let frames = size - client.GetCurrentPadding()?;
        if frames == 0 {
            continue;
        }
        let block = &mut mono[..frames as usize];
        more = fill(block);
        let out = std::slice::from_raw_parts_mut(target.GetBuffer(frames)? as *mut f32, frames as usize * 2);
        for (pair, s) in out.chunks_exact_mut(2).zip(block) {
            pair.fill(*s);
        }
        target.ReleaseBuffer(frames, 0)?;
    }
    if !more {
        // Let the last block be heard.
        while !stop.load(Relaxed) && client.GetCurrentPadding()? > 0 && signal.wait() {}
    }
    client.Stop()
}

// ---------------------------------------------------------------- preview

/// Plays a sound on the default Windows output (the user's headphones), outside the voice engine,
/// so sounds found online can be heard before they are added to a board. Dropping it stops the sound.
pub struct Preview {
    stop: Arc<AtomicBool>,
}

impl Preview {
    /// `finished` runs on the playback thread, with the error if the device failed; not when stopped early.
    pub fn play(samples: Samples, rate: u32, volume: f32, finished: impl FnOnce(Option<String>) + Send + 'static) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        std::thread::spawn(move || {
            let mut position = 0;
            let fill = |out: &mut [f32]| {
                for s in out {
                    *s = samples.get(position).map_or(0.0, |s| s * volume);
                    position += 1;
                }
                position < samples.len()
            };
            let result = unsafe { render(None, rate, &stopped, &channel().0, fill) };
            if !stopped.load(Relaxed) {
                finished(result.err().map(|e| e.message()));
            }
        });
        Self { stop }
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}
