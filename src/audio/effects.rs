//! Voice effects. The knobs and switches (`EffectBank`) are atomics shared with the UI; the signal
//! processing state (`EffectChain`) belongs to the audio thread alone, so neither ever waits for the other.

use super::rng::Rng;
use std::f64::consts::PI;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::Arc;

/// One adjustable knob. `label` is UI text (French); `id` is the stable key used in settings and presets.
pub struct Param {
    pub id: &'static str,
    pub label: &'static str,
    pub min: f64,
    pub max: f64,
    pub default: f64,
    pub unit: &'static str,
    /// 0 for a continuous knob.
    pub step: f64,
    value: AtomicU64,
}

impl Param {
    pub fn get(&self) -> f64 {
        f64::from_bits(self.value.load(Relaxed))
    }

    pub fn set(&self, value: f64) {
        if !value.is_finite() {
            return;
        }
        let mut v = value.clamp(self.min, self.max);
        if self.step > 0.0 {
            v = (v / self.step).round_ties_even() * self.step;
        }
        self.value.store(v.to_bits(), Relaxed);
    }

    pub fn reset(&self) {
        self.set(self.default);
    }

    /// Value as shown next to the knob (French number format).
    pub fn display(&self) -> String {
        let v = self.get();
        let text = match self.unit {
            "%" => format!("{:.0} %", v * 100.0),
            "st" if v > 0.0 => format!("+{v:.0} dt"),
            "st" => format!("{v:.0} dt"),
            "ms" if v < 10.0 => format!("{v:.1} ms"),
            "ms" => format!("{v:.0} ms"),
            "Hz" if v >= 1000.0 => format!("{:.1} kHz", v / 1000.0),
            "Hz" => format!("{} Hz", trimmed(v, 1)),
            "dB" if v.round() > 0.0 => format!("+{v:.0} dB"),
            "dB" => format!("{:.0} dB", v.round() + 0.0),
            "x" => format!("×{}", trimmed(v, 1)),
            "bits" => format!("{v:.0} bits"),
            _ => trimmed(v, 2),
        };
        text.replace('.', ",")
    }
}

fn trimmed(v: f64, decimals: usize) -> String {
    let text = format!("{v:.decimals$}");
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        text
    }
}

pub struct Effect {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    /// Utility effects (noise gate, EQ) are left alone when a voice preset is applied.
    pub utility: bool,
    pub params: Vec<Param>,
    enabled: AtomicBool,
}

impl Effect {
    pub fn enabled(&self) -> bool {
        self.enabled.load(Relaxed)
    }

    pub fn set_enabled(&self, on: bool) {
        self.enabled.store(on, Relaxed);
    }

    pub fn param(&self, id: &str) -> Option<&Param> {
        self.params.iter().find(|p| p.id == id)
    }

    pub fn reset_all(&self) {
        self.set_enabled(false);
        self.params.iter().for_each(Param::reset);
    }
}

type ParamSpec = (&'static str, &'static str, f64, f64, f64, &'static str, f64);

fn effect(id: &'static str, name: &'static str, description: &'static str, utility: bool, params: &[ParamSpec]) -> Effect {
    let params = params
        .iter()
        .map(|&(id, label, min, max, default, unit, step)| Param {
            id,
            label,
            min,
            max,
            default,
            unit,
            step,
            value: AtomicU64::new(default.to_bits()),
        })
        .collect();
    Effect { id, name, description, utility, params, enabled: AtomicBool::new(false) }
}

/// Every effect's switch and knobs, in processing order.
pub struct EffectBank {
    pub all: Vec<Effect>,
    enabled: AtomicBool,
}

impl EffectBank {
    pub fn new() -> Self {
        let all = vec![
            effect("gate", "Porte de bruit", "Coupe le souffle et les bruits de fond quand tu ne parles pas", true, &[
                ("threshold", "Seuil", -80.0, -20.0, -50.0, "dB", 0.0),
                ("release", "Relâchement", 20.0, 500.0, 150.0, "ms", 0.0),
            ]),
            effect("pitch", "Hauteur", "Voix plus grave ou plus aiguë", false, &[
                ("semitones", "Demi-tons", -12.0, 12.0, -5.0, "st", 1.0),
                ("window", "Fenêtre", 20.0, 100.0, 45.0, "ms", 0.0),
                ("mix", "Dosage", 0.0, 1.0, 1.0, "%", 0.0),
            ]),
            effect("whisper", "Chuchotement", "Remplace le timbre par un souffle qui suit ta voix", false, &[
                ("mix", "Dosage", 0.0, 1.0, 0.85, "%", 0.0),
            ]),
            effect("robot", "Robot", "Voix métallique de machine", false, &[
                ("frequency", "Fréquence", 20.0, 400.0, 95.0, "Hz", 0.0),
                ("mix", "Dosage", 0.0, 1.0, 1.0, "%", 0.0),
            ]),
            effect("distortion", "Distorsion", "Saturation agressive, façon ampli", false, &[
                ("drive", "Gain", 1.0, 40.0, 8.0, "x", 0.0),
                ("tone", "Tonalité", 800.0, 12000.0, 4500.0, "Hz", 0.0),
                ("level", "Volume", 0.0, 1.0, 0.5, "%", 0.0),
                ("mix", "Dosage", 0.0, 1.0, 1.0, "%", 0.0),
            ]),
            effect("bitcrusher", "8-bit", "Son rétro de vieille console", false, &[
                ("bits", "Résolution", 2.0, 16.0, 6.0, "bits", 1.0),
                ("downsample", "Réduction", 1.0, 30.0, 6.0, "x", 1.0),
                ("mix", "Dosage", 0.0, 1.0, 1.0, "%", 0.0),
            ]),
            effect("radio", "Radio", "Talkie-walkie, téléphone ou mégaphone", false, &[
                ("low", "Coupe-bas", 100.0, 1500.0, 400.0, "Hz", 0.0),
                ("high", "Coupe-haut", 1500.0, 8000.0, 3000.0, "Hz", 0.0),
                ("drive", "Saturation", 1.0, 20.0, 3.0, "x", 0.0),
                ("noise", "Grésillement", 0.0, 0.3, 0.04, "%", 0.0),
            ]),
            effect("muffle", "Étouffé", "Comme derrière un mur ou sous l'eau", false, &[
                ("cutoff", "Coupure", 150.0, 5000.0, 700.0, "Hz", 0.0),
                ("resonance", "Résonance", 0.5, 8.0, 1.2, "", 0.0),
            ]),
            effect("eq", "Égaliseur", "Plus de graves ou d'aigus, et volume de sortie", true, &[
                ("bass", "Graves", -12.0, 12.0, 4.0, "dB", 0.0),
                ("treble", "Aigus", -12.0, 12.0, 2.0, "dB", 0.0),
                ("gain", "Volume", -12.0, 12.0, 0.0, "dB", 0.0),
            ]),
            effect("chorus", "Chorus", "Plusieurs voix qui chantent ensemble", false, &[
                ("rate", "Vitesse", 0.1, 5.0, 1.2, "Hz", 0.0),
                ("depth", "Profondeur", 1.0, 10.0, 4.0, "ms", 0.0),
                ("mix", "Dosage", 0.0, 1.0, 0.5, "%", 0.0),
            ]),
            effect("flanger", "Flanger", "Balayage spatial, effet avion à réaction", false, &[
                ("rate", "Vitesse", 0.05, 2.0, 0.3, "Hz", 0.0),
                ("depth", "Profondeur", 0.5, 5.0, 2.5, "ms", 0.0),
                ("feedback", "Réinjection", 0.0, 0.9, 0.6, "%", 0.0),
                ("mix", "Dosage", 0.0, 1.0, 0.5, "%", 0.0),
            ]),
            effect("vibrato", "Vibrato", "La voix tremble en hauteur", false, &[
                ("rate", "Vitesse", 1.0, 12.0, 5.5, "Hz", 0.0),
                ("depth", "Profondeur", 0.2, 5.0, 1.5, "ms", 0.0),
            ]),
            effect("tremolo", "Trémolo", "Le volume pulse en rythme", false, &[
                ("rate", "Vitesse", 1.0, 20.0, 6.0, "Hz", 0.0),
                ("depth", "Profondeur", 0.0, 1.0, 0.7, "%", 0.0),
            ]),
            effect("echo", "Écho", "Des répétitions de ta voix", false, &[
                ("delay", "Délai", 40.0, 1000.0, 300.0, "ms", 0.0),
                ("feedback", "Répétitions", 0.0, 0.85, 0.4, "%", 0.0),
                ("mix", "Volume de l'écho", 0.0, 1.0, 0.4, "%", 0.0),
            ]),
            effect("reverb", "Réverb", "L'acoustique d'une pièce, d'une salle ou d'une cathédrale", false, &[
                ("room", "Taille de la pièce", 0.0, 1.0, 0.7, "%", 0.0),
                ("damping", "Amortissement", 0.0, 1.0, 0.5, "%", 0.0),
                ("mix", "Volume de la réverb", 0.0, 1.0, 0.35, "%", 0.0),
            ]),
        ];
        Self { all, enabled: AtomicBool::new(true) }
    }

    pub fn enabled(&self) -> bool {
        self.enabled.load(Relaxed)
    }

    pub fn set_enabled(&self, on: bool) {
        self.enabled.store(on, Relaxed);
    }

    pub fn find(&self, id: &str) -> Option<&Effect> {
        self.all.iter().find(|e| e.id == id)
    }
}

/// Runs every enabled effect in a fixed, musically sensible order.
pub struct EffectChain {
    bank: Arc<EffectBank>,
    stages: Vec<Box<dyn Stage>>,
    rate: u32,
}

impl EffectChain {
    pub fn new(bank: Arc<EffectBank>, rate: u32) -> Self {
        // Same order as `EffectBank::new`.
        let stages: Vec<Box<dyn Stage>> = vec![
            Box::new(NoiseGate::default()),
            Box::new(PitchShift { line: DelayLine::new(rate as usize / 4), phase: 0.0 }),
            Box::new(Whisper::new(rate)),
            Box::new(Robot(Lfo(0.0))),
            Box::new(Distortion(Biquad::default())),
            Box::new(Bitcrusher::default()),
            Box::new(Radio { filters: Default::default(), rng: Rng::new(3) }),
            Box::new(Muffle(Biquad::default())),
            Box::new(Equalizer::default()),
            Box::new(Chorus { line: DelayLine::new(rate as usize / 10), lfos: [Lfo(0.0), Lfo(1.0 / 3.0), Lfo(2.0 / 3.0)] }),
            Box::new(Flanger { line: DelayLine::new(rate as usize / 50), lfo: Lfo(0.0) }),
            Box::new(Vibrato { line: DelayLine::new(rate as usize / 50), lfo: Lfo(0.0) }),
            Box::new(Tremolo(Lfo(0.0))),
            Box::new(Echo { line: vec![0.0; rate as usize * 2 + 1], position: 0 }),
            Box::new(Reverb::new(rate)),
        ];
        debug_assert_eq!(stages.len(), bank.all.len());
        Self { bank, stages, rate }
    }

    /// Back to a clean state, keeping the knobs.
    pub fn reset(&mut self) {
        *self = Self::new(self.bank.clone(), self.rate);
    }

    pub fn process(&mut self, buffer: &mut [f32]) {
        if !self.bank.enabled() {
            return;
        }
        for (effect, stage) in self.bank.all.iter().zip(&mut self.stages) {
            if effect.enabled() {
                stage.process(&Knobs(&effect.params), buffer, self.rate);
            }
        }
    }
}

/// Knob values by position, in the order they are declared in `EffectBank::new`.
struct Knobs<'a>(&'a [Param]);

impl Knobs<'_> {
    fn d(&self, i: usize) -> f64 {
        self.0[i].get()
    }
    fn f(&self, i: usize) -> f32 {
        self.0[i].get() as f32
    }
}

trait Stage: Send {
    fn process(&mut self, knobs: &Knobs, buffer: &mut [f32], rate: u32);
}

fn mix(dry: f32, wet: f32, amount: f32) -> f32 {
    dry + (wet - dry) * amount
}

// ---------------------------------------------------------------- building blocks

/// Circular buffer read at fractional delays (linear interpolation).
struct DelayLine {
    buffer: Vec<f32>,
    position: usize,
}

impl DelayLine {
    fn new(size: usize) -> Self {
        Self { buffer: vec![0.0; size.max(4)], position: 0 }
    }

    fn write(&mut self, sample: f32) {
        self.buffer[self.position] = sample;
        self.position += 1;
        if self.position == self.buffer.len() {
            self.position = 0;
        }
    }

    /// Delay in samples; 1 is the most recently written sample.
    fn read(&self, delay: f32) -> f32 {
        let length = self.buffer.len();
        let d = if delay.is_finite() { (delay as f64).clamp(1.0, (length - 2) as f64) } else { 1.0 };
        // Whole and fractional parts are split before wrapping, so rounding can never step outside the buffer.
        let whole = d as usize;
        let frac = d - whole as f64;
        let newer = if self.position >= whole { self.position - whole } else { self.position + length - whole };
        let older = if newer == 0 { length - 1 } else { newer - 1 };
        (self.buffer[newer] as f64 + (self.buffer[older] - self.buffer[newer]) as f64 * frac) as f32
    }
}

/// RBJ cookbook biquad filter.
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl Default for Biquad {
    fn default() -> Self {
        Self { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0, z1: 0.0, z2: 0.0 }
    }
}

impl Biquad {
    fn run(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }

    fn low_pass(&mut self, rate: u32, freq: f64, q: f64) {
        let (cs, alpha) = Self::prep(rate, freq, q);
        self.set([(1.0 - cs) / 2.0, 1.0 - cs, (1.0 - cs) / 2.0], [1.0 + alpha, -2.0 * cs, 1.0 - alpha]);
    }

    fn high_pass(&mut self, rate: u32, freq: f64, q: f64) {
        let (cs, alpha) = Self::prep(rate, freq, q);
        self.set([(1.0 + cs) / 2.0, -(1.0 + cs), (1.0 + cs) / 2.0], [1.0 + alpha, -2.0 * cs, 1.0 - alpha]);
    }

    fn low_shelf(&mut self, rate: u32, freq: f64, gain_db: f64) {
        let a = 10f64.powf(gain_db / 40.0);
        let (cs, alpha) = Self::prep(rate, freq, 0.5f64.sqrt());
        let s = 2.0 * a.sqrt() * alpha;
        self.set(
            [a * ((a + 1.0) - (a - 1.0) * cs + s), 2.0 * a * ((a - 1.0) - (a + 1.0) * cs), a * ((a + 1.0) - (a - 1.0) * cs - s)],
            [(a + 1.0) + (a - 1.0) * cs + s, -2.0 * ((a - 1.0) + (a + 1.0) * cs), (a + 1.0) + (a - 1.0) * cs - s],
        );
    }

    fn high_shelf(&mut self, rate: u32, freq: f64, gain_db: f64) {
        let a = 10f64.powf(gain_db / 40.0);
        let (cs, alpha) = Self::prep(rate, freq, 0.5f64.sqrt());
        let s = 2.0 * a.sqrt() * alpha;
        self.set(
            [a * ((a + 1.0) + (a - 1.0) * cs + s), -2.0 * a * ((a - 1.0) + (a + 1.0) * cs), a * ((a + 1.0) + (a - 1.0) * cs - s)],
            [(a + 1.0) - (a - 1.0) * cs + s, 2.0 * ((a - 1.0) - (a + 1.0) * cs), (a + 1.0) - (a - 1.0) * cs - s],
        );
    }

    fn prep(rate: u32, freq: f64, q: f64) -> (f64, f64) {
        let w = 2.0 * PI * freq.clamp(10.0, rate as f64 * 0.45) / rate as f64;
        (w.cos(), w.sin() / (2.0 * q.max(0.1)))
    }

    fn set(&mut self, b: [f64; 3], a: [f64; 3]) {
        self.b0 = (b[0] / a[0]) as f32;
        self.b1 = (b[1] / a[0]) as f32;
        self.b2 = (b[2] / a[0]) as f32;
        self.a1 = (a[1] / a[0]) as f32;
        self.a2 = (a[2] / a[0]) as f32;
    }
}

/// Sine oscillator holding its phase in [0, 1).
struct Lfo(f64);

impl Lfo {
    fn next(&mut self, hz: f64, rate: u32) -> f32 {
        let value = (2.0 * PI * self.0).sin() as f32;
        self.0 += hz / rate as f64;
        if self.0 >= 1.0 {
            self.0 -= 1.0;
        }
        value
    }
}

// ---------------------------------------------------------------- effects

#[derive(Default)]
struct NoiseGate {
    envelope: f32,
    gain: f32,
}

impl Stage for NoiseGate {
    fn process(&mut self, k: &Knobs, buffer: &mut [f32], rate: u32) {
        let rate = rate as f64;
        let open = 10f64.powf(k.d(0) / 20.0) as f32;
        let env_fall = (-1.0 / (0.01 * rate)).exp() as f32;
        let attack = 1.0 - (-1.0 / (0.002 * rate)).exp() as f32;
        let fall = 1.0 - (-1.0 / (k.d(1) / 1000.0 * rate)).exp() as f32;
        for s in buffer {
            let x = s.abs();
            self.envelope = if x > self.envelope { x } else { self.envelope * env_fall };
            let target = if self.envelope > open { 1.0 } else { 0.0 };
            self.gain += (target - self.gain) * if target > self.gain { attack } else { fall };
            *s *= self.gain;
        }
    }
}

/// Pitch shifter with two crossfaded read heads sweeping a short delay line.
struct PitchShift {
    line: DelayLine,
    phase: f64,
}

impl Stage for PitchShift {
    fn process(&mut self, k: &Knobs, buffer: &mut [f32], rate: u32) {
        let ratio = 2f64.powf(k.d(0) / 12.0);
        let width = k.d(1) / 1000.0 * rate as f64;
        let step = (1.0 - ratio) / width;
        let wet = k.f(2);
        for s in buffer {
            let x = *s;
            self.line.write(x);
            self.phase += step;
            if self.phase >= 1.0 {
                self.phase -= 1.0;
            } else if self.phase < 0.0 {
                self.phase += 1.0;
            }
            let mut phase2 = self.phase + 0.5;
            if phase2 >= 1.0 {
                phase2 -= 1.0;
            }
            let g1 = (PI * self.phase).sin();
            let g2 = (PI * phase2).sin();
            let y = (self.line.read((self.phase * width + 1.0) as f32) as f64 * g1 * g1
                + self.line.read((phase2 * width + 1.0) as f32) as f64 * g2 * g2) as f32;
            *s = mix(x, y, wet);
        }
    }
}

struct Whisper {
    filter: Biquad,
    rng: Rng,
    envelope: f32,
}

impl Whisper {
    fn new(rate: u32) -> Self {
        let mut filter = Biquad::default();
        filter.high_pass(rate, 1200.0, 0.7);
        Self { filter, rng: Rng::new(11), envelope: 0.0 }
    }
}

impl Stage for Whisper {
    fn process(&mut self, k: &Knobs, buffer: &mut [f32], rate: u32) {
        let wet = k.f(0);
        let fall = (-1.0 / (0.015 * rate as f64)).exp() as f32;
        for s in buffer {
            let x = *s;
            let magnitude = x.abs();
            self.envelope = if magnitude > self.envelope { magnitude } else { self.envelope * fall };
            let noise = self.filter.run(self.rng.noise() as f32);
            *s = mix(x, noise * self.envelope * 1.6, wet);
        }
    }
}

/// Ring modulation: the classic metallic robot voice.
struct Robot(Lfo);

impl Stage for Robot {
    fn process(&mut self, k: &Knobs, buffer: &mut [f32], rate: u32) {
        let (f, wet) = (k.d(0), k.f(1));
        for s in buffer {
            *s = mix(*s, *s * self.0.next(f, rate) * 1.4, wet);
        }
    }
}

struct Distortion(Biquad);

impl Stage for Distortion {
    fn process(&mut self, k: &Knobs, buffer: &mut [f32], rate: u32) {
        self.0.low_pass(rate, k.d(1), 0.7);
        let (drive, level, wet) = (k.f(0), k.f(2), k.f(3));
        for s in buffer {
            let y = self.0.run((*s * drive).tanh()) * level;
            *s = mix(*s, y, wet);
        }
    }
}

/// Lowers bit depth and sample rate: retro console sound.
#[derive(Default)]
struct Bitcrusher {
    held: f32,
    counter: i32,
}

impl Stage for Bitcrusher {
    fn process(&mut self, k: &Knobs, buffer: &mut [f32], _rate: u32) {
        let levels = 2f32.powf(k.f(0) - 1.0);
        let hold = (k.d(1) as i32).max(1);
        let wet = k.f(2);
        for s in buffer {
            self.counter += 1;
            if self.counter >= hold {
                self.counter = 0;
                self.held = (*s * levels).round_ties_even() / levels;
            }
            *s = mix(*s, self.held, wet);
        }
    }
}

/// Band-limited, slightly driven voice with a little static: radio, phone, megaphone.
struct Radio {
    /// Two high-passes then two low-passes.
    filters: [Biquad; 4],
    rng: Rng,
}

impl Stage for Radio {
    fn process(&mut self, k: &Knobs, buffer: &mut [f32], rate: u32) {
        let (low, high) = (k.d(0), k.d(1));
        self.filters[0].high_pass(rate, low, 0.7);
        self.filters[1].high_pass(rate, low, 0.7);
        self.filters[2].low_pass(rate, high, 0.7);
        self.filters[3].low_pass(rate, high, 0.7);
        let (drive, noise) = (k.f(2), k.f(3));
        let makeup = 1.0 / (drive * 0.3).tanh() * 0.3;
        for s in buffer {
            let mut x = *s + self.rng.noise() as f32 * noise * 0.05;
            for filter in &mut self.filters {
                x = filter.run(x);
            }
            *s = (x * drive).tanh() * makeup * 1.6;
        }
    }
}

/// Resonant low-pass: behind a wall or under water.
struct Muffle(Biquad);

impl Stage for Muffle {
    fn process(&mut self, k: &Knobs, buffer: &mut [f32], rate: u32) {
        self.0.low_pass(rate, k.d(0), k.d(1));
        for s in buffer {
            *s = self.0.run(*s);
        }
    }
}

#[derive(Default)]
struct Equalizer {
    low: Biquad,
    high: Biquad,
}

impl Stage for Equalizer {
    fn process(&mut self, k: &Knobs, buffer: &mut [f32], rate: u32) {
        self.low.low_shelf(rate, 200.0, k.d(0));
        self.high.high_shelf(rate, 4000.0, k.d(1));
        let gain = 10f64.powf(k.d(2) / 20.0) as f32;
        for s in buffer {
            *s = self.high.run(self.low.run(*s)) * gain;
        }
    }
}

/// Three slightly detuned copies: a choir of you.
struct Chorus {
    line: DelayLine,
    lfos: [Lfo; 3],
}

impl Stage for Chorus {
    fn process(&mut self, k: &Knobs, buffer: &mut [f32], rate: u32) {
        let base = 0.02 * rate as f32;
        let swing = k.f(1) / 1000.0 * rate as f32;
        let r = k.d(0);
        let speeds = [r, r * 1.1, r * 0.9];
        let wet = k.f(2);
        for s in buffer {
            let x = *s;
            self.line.write(x);
            let mut y = 0.0;
            for (lfo, speed) in self.lfos.iter_mut().zip(speeds) {
                y += self.line.read(base + swing * lfo.next(speed, rate));
            }
            *s = x * (1.0 - wet * 0.5) + y / 3.0 * wet;
        }
    }
}

struct Flanger {
    line: DelayLine,
    lfo: Lfo,
}

impl Stage for Flanger {
    fn process(&mut self, k: &Knobs, buffer: &mut [f32], rate: u32) {
        let base = 0.001 * rate as f32;
        let swing = k.f(1) / 1000.0 * rate as f32 / 2.0;
        let (r, feedback, wet) = (k.d(0), k.f(2), k.f(3));
        for s in buffer {
            let x = *s;
            let y = self.line.read(base + swing * (1.0 + self.lfo.next(r, rate)));
            self.line.write(x + y * feedback);
            *s = x * (1.0 - wet * 0.5) + y * wet;
        }
    }
}

struct Vibrato {
    line: DelayLine,
    lfo: Lfo,
}

impl Stage for Vibrato {
    fn process(&mut self, k: &Knobs, buffer: &mut [f32], rate: u32) {
        let swing = k.f(1) / 1000.0 * rate as f32 / 2.0;
        let r = k.d(0);
        for s in buffer {
            self.line.write(*s);
            *s = self.line.read(1.0 + swing * (1.0 + self.lfo.next(r, rate)));
        }
    }
}

struct Tremolo(Lfo);

impl Stage for Tremolo {
    fn process(&mut self, k: &Knobs, buffer: &mut [f32], rate: u32) {
        let (r, depth) = (k.d(0), k.f(1));
        for s in buffer {
            *s *= 1.0 - depth * 0.5 * (1.0 + self.0.next(r, rate));
        }
    }
}

/// Feedback delay line (repeating echo).
struct Echo {
    line: Vec<f32>,
    position: usize,
}

impl Stage for Echo {
    fn process(&mut self, k: &Knobs, buffer: &mut [f32], rate: u32) {
        let length = self.line.len();
        let delay = ((k.d(0) * rate as f64 / 1000.0) as usize).clamp(1, length - 1);
        let (feedback, wet) = (k.f(1), k.f(2));
        for s in buffer {
            let read = if self.position >= delay { self.position - delay } else { self.position + length - delay };
            let delayed = self.line[read];
            let dry = *s;
            self.line[self.position] = dry + delayed * feedback;
            self.position += 1;
            if self.position == length {
                self.position = 0;
            }
            *s = dry + delayed * wet;
        }
    }
}

/// Mono Freeverb layout: 8 damped combs into 4 all-pass filters.
struct Reverb {
    combs: Vec<Comb>,
    all_passes: Vec<Ring>,
}

impl Reverb {
    fn new(rate: u32) -> Self {
        let scale = rate as f32 / 44100.0;
        let ring = |size: i32| Ring { buffer: vec![0.0; ((size as f32 * scale) as usize).max(1)], index: 0 };
        Self {
            combs: [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617].map(|t| Comb { ring: ring(t), store: 0.0 }).into(),
            all_passes: [556, 441, 341, 225].map(ring).into(),
        }
    }
}

impl Stage for Reverb {
    fn process(&mut self, k: &Knobs, buffer: &mut [f32], _rate: u32) {
        let feedback = k.f(0) * 0.28 + 0.7;
        let damp = k.f(1) * 0.4;
        let wet = k.f(2);
        let (dry_level, wet_level) = (1.0 - 0.5 * wet, 3.0 * wet);
        for s in buffer {
            let dry = *s;
            let input = dry * 0.015;
            let mut y = 0.0;
            for comb in &mut self.combs {
                let output = comb.ring.buffer[comb.ring.index];
                comb.store = output * (1.0 - damp) + comb.store * damp;
                comb.ring.push(input + comb.store * feedback);
                y += output;
            }
            for ring in &mut self.all_passes {
                let buffered = ring.buffer[ring.index];
                ring.push(y + buffered * 0.5);
                y = buffered - y;
            }
            *s = dry * dry_level + y * wet_level;
        }
    }
}

struct Ring {
    buffer: Vec<f32>,
    index: usize,
}

impl Ring {
    fn push(&mut self, value: f32) {
        self.buffer[self.index] = value;
        self.index += 1;
        if self.index == self.buffer.len() {
            self.index = 0;
        }
    }
}

struct Comb {
    ring: Ring,
    store: f32,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Extreme knobs on every effect at once must never panic nor produce invalid numbers.
    #[test]
    fn survives_extreme_settings() {
        for pick_max in [false, true] {
            let bank = Arc::new(EffectBank::new());
            for effect in &bank.all {
                effect.set_enabled(true);
                for p in &effect.params {
                    p.set(if pick_max { p.max } else { p.min });
                }
            }
            let mut chain = EffectChain::new(bank, 48000);
            let mut rng = Rng::new(1);
            for _ in 0..3000 {
                let mut block: Vec<f32> = (0..480).map(|_| rng.noise() as f32).collect();
                chain.process(&mut block);
                assert!(block.iter().all(|s| s.is_finite()));
            }
        }
    }
}
