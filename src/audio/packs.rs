//! Ready-made soundboards of well-known kinds of sound effects (air horn, sad trombone, drum sting, retro blips…).
//! Every sound is synthesised here from scratch: no recordings from other apps, games or shows are shipped.

use super::rng::Rng;
use std::f64::consts::PI;

/// Renders a sound at the given sample rate.
pub type Generator = fn(u32) -> Vec<f32>;

pub struct Pack {
    pub name: &'static str,
    pub sounds: &'static [(&'static str, Generator)],
}

pub const PACKS: &[Pack] = &[
    Pack {
        name: "Classiques",
        sounds: &[("Bip", beep), ("Fanfare", fanfare), ("Laser", laser), ("Boum", boom), ("Ding", bell)],
    },
    Pack {
        name: "Mèmes",
        sounds: &[
            ("Klaxon de stade", air_horn),
            ("Ba-dum-tss", rimshot),
            ("Trombone triste", sad_trombone),
            ("Mauvaise réponse", buzzer),
            ("Bonne réponse", correct),
            ("Bip de censure", censor),
            ("Boum dramatique", dramatic_boom),
            ("Suspense", suspense),
            ("Criquets", crickets),
            ("Disque rayé", record_scratch),
            ("Roulement de tambour", drum_roll),
            ("Applaudissements", applause),
        ],
    },
    Pack {
        name: "Rétro jeux",
        sounds: &[
            ("Pièce", coin),
            ("Saut", jump),
            ("Bonus", power_up),
            ("Dégâts", hurt),
            ("Explosion 8-bit", chip_explosion),
            ("Victoire", victory),
            ("Game over", game_over),
            ("Alarme", siren),
            ("Menu", menu_tick),
        ],
    },
];

// ---------- Building blocks ----------

fn tone(frequency: f64, t: f64) -> f64 {
    (2.0 * PI * frequency * t).sin()
}

fn saw(phase: f64) -> f64 {
    2.0 * (phase - (phase + 0.5).floor())
}

fn square(phase: f64, duty: f64) -> f64 {
    if phase - phase.floor() < duty {
        1.0
    } else {
        -1.0
    }
}

/// Like `f64::signum`, but 0 for 0.
fn sign(x: f64) -> f64 {
    if x == 0.0 {
        0.0
    } else {
        x.signum()
    }
}

/// Linear attack then a smooth fade to zero at `length`.
fn envelope(t: f64, attack: f64, length: f64) -> f64 {
    if t < 0.0 || t > length {
        0.0
    } else if t < attack {
        t / attack
    } else {
        let x = (t - attack) / (length - attack);
        (1.0 - x) * (1.0 - x)
    }
}

fn gate(local: f64, length: f64, attack: f64, release: f64) -> f64 {
    if local < attack {
        local / attack
    } else if local > length - release {
        ((length - local) / release).max(0.0)
    } else {
        1.0
    }
}

/// Finds the note playing at `t` in a list of (start, length, frequency): (frequency, local time, length), or zeros.
fn note_at(t: f64, notes: &[(f64, f64, f64)]) -> (f64, f64, f64) {
    notes
        .iter()
        .find(|&&(start, length, _)| t >= start && t < start + length)
        .map_or((0.0, 0.0, 0.0), |&(start, length, frequency)| (frequency, t - start, length))
}

fn render(rate: u32, seconds: f64, mut signal: impl FnMut(f64) -> f64) -> Vec<f32> {
    (0..(rate as f64 * seconds) as usize).map(|i| (signal(i as f64 / rate as f64) * 0.7) as f32).collect()
}

// ---------- Classics ----------

fn beep(rate: u32) -> Vec<f32> {
    render(rate, 0.25, |t| tone(880.0, t) * envelope(t, 0.005, 0.25))
}

fn fanfare(rate: u32) -> Vec<f32> {
    let notes = [523.25, 659.25, 783.99, 1046.5];
    render(rate, 1.1, |t| {
        let n = ((t / 0.15) as usize).min(notes.len() - 1);
        let length = if n == notes.len() - 1 { 0.65 } else { 0.15 };
        let f = notes[n];
        let voice = tone(f, t) * 0.6 + tone(f * 2.0, t) * 0.25 + tone(f * 3.0, t) * 0.1;
        voice * envelope(t - n as f64 * 0.15, 0.01, length)
    })
}

fn laser(rate: u32) -> Vec<f32> {
    let (mut phase, step) = (0.0f64, 1.0 / rate as f64);
    render(rate, 0.4, |t| {
        let f = 1800.0 * (200.0f64 / 1800.0).powf(t / 0.4);
        phase += 2.0 * PI * f * step;
        (phase.sin() * 0.7 + sign(phase.sin()) * 0.15) * envelope(t, 0.003, 0.4)
    })
}

fn boom(rate: u32) -> Vec<f32> {
    let mut rng = Rng::new(7);
    let (mut phase, step) = (0.0f64, 1.0 / rate as f64);
    render(rate, 0.8, |t| {
        let f = 40.0 + 80.0 * (-t * 18.0).exp();
        phase += 2.0 * PI * f * step;
        phase.sin() * (-t * 5.0).exp() + rng.noise() * (-t * 30.0).exp() * 0.5
    })
}

fn bell(rate: u32) -> Vec<f32> {
    render(rate, 1.6, |t| {
        (tone(1320.0, t) * 0.5
            + tone(1320.0 * 2.76, t) * 0.25 * (-t * 3.0).exp()
            + tone(1320.0 * 5.4, t) * 0.12 * (-t * 6.0).exp())
            * (-t * 2.4).exp()
            * (t / 0.002).min(1.0)
    })
}

// ---------- Memes ----------

fn air_horn(rate: u32) -> Vec<f32> {
    let bursts = [(0.0, 0.16), (0.22, 0.16), (0.44, 0.75)];
    let mut lp = 0.0;
    render(rate, 1.25, |t| {
        let mut env = 0.0;
        for (start, length) in bursts {
            if t >= start && t < start + length {
                env = gate(t - start, length, 0.01, 0.05);
            }
        }
        let mut x = 0.0f64;
        for f in [349.0, 352.0, 440.0, 446.0, 523.0] {
            x += saw(f * t * (1.0 + 0.004 * (2.0 * PI * 5.0 * t).sin()));
        }
        x = (x * 0.6).tanh();
        lp += (x - lp) * 0.35;
        lp * env * 0.9
    })
}

fn rimshot(rate: u32) -> Vec<f32> {
    let mut rng = Rng::new(11);
    let (mut hp, mut last) = (0.0, 0.0);
    render(rate, 1.6, |t| {
        let tom1 = if t < 0.25 { tone(190.0 - 30.0 * t, t) * (-t * 18.0).exp() } else { 0.0 };
        let t2 = t - 0.18;
        let tom2 = if t2 > 0.0 && t2 < 0.3 { tone(140.0 - 30.0 * t2, t2) * (-t2 * 16.0).exp() } else { 0.0 };
        let t3 = t - 0.4;
        let mut cymbal = 0.0;
        if t3 > 0.0 {
            let n = rng.noise();
            hp = 0.92 * (hp + n - last); // high-pass: shimmering noise
            last = n;
            cymbal = hp * (-t3 * 3.2).exp() * 0.55 * (t3 / 0.002).min(1.0);
        }
        tom1 * 0.9 + tom2 * 0.9 + cymbal
    })
}

fn sad_trombone(rate: u32) -> Vec<f32> {
    let notes = [(0.0, 0.42, 293.66), (0.45, 0.42, 277.18), (0.9, 0.42, 261.63), (1.35, 1.25, 246.94)];
    let (mut phase, mut lp, step) = (0.0, 0.0, 1.0 / rate as f64);
    render(rate, 2.65, |t| {
        let (f, local, length) = note_at(t, &notes);
        if f == 0.0 {
            lp *= 0.95;
            return lp;
        }
        let vibrato = if length > 1.0 { 1.0 + 0.012 * (2.0 * PI * 5.5 * local).sin() * (local / 0.3).min(1.0) } else { 1.0 };
        phase += f * vibrato * step;
        let x = saw(phase) * 0.7 + square(phase, 0.5) * 0.2;
        lp += (x - lp) * (0.08 + 0.06 * (local / 0.08).min(1.0)); // "wah" opening
        lp * gate(local, length, 0.03, 0.12) * 1.4
    })
}

fn buzzer(rate: u32) -> Vec<f32> {
    render(rate, 0.85, |t| (square(110.0 * t, 0.5) * 0.5 + square(117.0 * t, 0.5) * 0.5) * gate(t, 0.85, 0.005, 0.06) * 0.55)
}

fn correct(rate: u32) -> Vec<f32> {
    render(rate, 0.85, |t| {
        let mut sum = 0.0;
        for (start, fall, f) in [(0.0, 9.0, 880.0), (0.14, 3.5, 1318.5)] {
            let local = t - start;
            if local > 0.0 && local < 0.85 {
                sum += (tone(f, local) + 0.3 * tone(f * 2.0, local)) * f64::exp(-local * fall);
            }
        }
        sum * (t / 0.003).min(1.0) * 0.7
    })
}

fn censor(rate: u32) -> Vec<f32> {
    render(rate, 0.75, |t| tone(1000.0, t) * gate(t, 0.75, 0.004, 0.01) * 0.8)
}

fn dramatic_boom(rate: u32) -> Vec<f32> {
    let mut rng = Rng::new(3);
    let (mut phase, step) = (0.0f64, 1.0 / rate as f64);
    render(rate, 1.8, |t| {
        phase += (42.0 + 110.0 * (-t * 9.0).exp()) * step;
        let body = ((2.0 * PI * phase).sin() * 3.2).tanh() * (-t * 2.2).exp();
        let click = rng.noise() * (-t * 60.0).exp() * 0.6;
        (body + click) * (t / 0.002).min(1.0) * 0.95
    })
}

fn suspense(rate: u32) -> Vec<f32> {
    let notes = [(0.0, 0.28, 146.83), (0.36, 0.28, 155.56), (0.75, 1.8, 130.81)];
    let mut lp = 0.0;
    render(rate, 2.6, |t| {
        let (f, local, length) = note_at(t, &notes);
        let x = if f == 0.0 { 0.0 } else { (saw(f * local) + saw(f * 1.005 * local) + 0.6 * saw(f / 2.0 * local)) / 2.6 };
        lp += (x - lp) * 0.12;
        let tremolo = if length > 1.0 { 1.0 - 0.25 * (1.0 - (2.0 * PI * 6.0 * local).cos()) / 2.0 } else { 1.0 };
        lp * gate(local, length, 0.01, 0.25) * tremolo * 1.6
    })
}

fn crickets(rate: u32) -> Vec<f32> {
    // Chirps of four quick pulses, twice a second, with a second cricket offset in time and pitch.
    fn cricket(t: f64, offset: f64, pitch: f64) -> f64 {
        let local = (t + offset) % 0.55;
        if local > 0.12 {
            return 0.0;
        }
        let pulse = (2.0 * PI * 33.0 * local).sin().max(0.0);
        (2.0 * PI * pitch * t).sin() * pulse * pulse
    }
    render(rate, 3.0, |t| {
        (cricket(t, 0.0, 4400.0) * 0.35 + cricket(t, 0.27, 4950.0) * 0.22) * (t / 0.2).min(1.0) * ((3.0 - t) / 0.3).min(1.0)
    })
}

fn record_scratch(rate: u32) -> Vec<f32> {
    let mut rng = Rng::new(5);
    let (mut phase, mut lp, step) = (0.0, 0.0, 1.0 / rate as f64);
    render(rate, 0.6, |t| {
        let speed = (PI * t / 0.6 * 2.5).sin().abs(); // forward, back, forward
        phase += (180.0 + 520.0 * speed) * step;
        let grain = rng.noise() * speed;
        lp += (grain - lp) * 0.25;
        (saw(phase) * 0.35 + lp * 0.9) * speed * gate(t, 0.6, 0.005, 0.05)
    })
}

fn drum_roll(rate: u32) -> Vec<f32> {
    let mut rng = Rng::new(9);
    let (mut hp, mut last) = (0.0, 0.0);
    render(rate, 2.8, |t| {
        let n = rng.noise();
        if t < 2.0 {
            let local = t % 0.045;
            let crescendo = 0.25 + 0.75 * (t / 2.0);
            return (n * 0.6 + tone(200.0, local) * 0.4) * (-local * 70.0).exp() * crescendo;
        }
        let crash = t - 2.0;
        hp = 0.9 * (hp + n - last);
        last = n;
        (hp * 0.8 + tone(110.0, crash) * (-crash * 12.0).exp()) * (-crash * 3.5).exp() * (crash / 0.002).min(1.0)
    })
}

fn applause(rate: u32) -> Vec<f32> {
    let mut rng = Rng::new(21);
    let seconds = 3.2;
    let mut samples = vec![0f32; (rate as f64 * seconds) as usize];
    // Hundreds of short band-limited claps scattered in time.
    for _ in 0..520 {
        let start = rng.unit() * (seconds - 0.1);
        let density = (start / 0.4).min(1.0) * (seconds - start).min(1.0);
        if rng.unit() > density {
            continue;
        }
        let at = (start * rate as f64) as usize;
        let length = (rate as f64 * (0.012 + rng.unit() * 0.01)) as usize;
        let gain = 0.12 + rng.unit() * 0.12;
        let smooth = 0.3 + rng.unit() * 0.4;
        let mut lp = 0.0;
        for (i, sample) in samples.iter_mut().skip(at).take(length).enumerate() {
            lp += (rng.noise() - lp) * smooth;
            *sample += (lp * gain * (-(i as f64) / (length as f64 * 0.3)).exp()) as f32;
        }
    }
    for s in &mut samples {
        *s = (*s as f64 * 1.6).tanh() as f32 * 0.7;
    }
    samples
}

// ---------- Retro game ----------

fn coin(rate: u32) -> Vec<f32> {
    let notes = [(0.0, 0.07, 1046.5), (0.07, 0.38, 1567.98)];
    render(rate, 0.45, |t| {
        let (f, local, length) = note_at(t, &notes);
        if f == 0.0 {
            return 0.0;
        }
        square(f * local, 0.25) * 0.35 * if length < 0.1 { 1.0 } else { (-local * 6.0).exp() }
    })
}

fn jump(rate: u32) -> Vec<f32> {
    let (mut phase, step) = (0.0, 1.0 / rate as f64);
    render(rate, 0.24, |t| {
        phase += (280.0 + 900.0 * t / 0.24) * step;
        square(phase, 0.3) * 0.32 * gate(t, 0.24, 0.002, 0.04)
    })
}

fn power_up(rate: u32) -> Vec<f32> {
    let steps = [523.25, 659.25, 783.99, 1046.5, 659.25, 783.99, 1046.5, 1318.5, 783.99, 1046.5, 1318.5, 1568.0];
    render(rate, 0.72, |t| {
        let i = ((t / 0.06) as usize).min(steps.len() - 1);
        square(steps[i] * t, 0.5) * 0.3 * gate(t, 0.72, 0.002, 0.08)
    })
}

fn hurt(rate: u32) -> Vec<f32> {
    let mut rng = Rng::new(13);
    let (mut phase, step) = (0.0, 1.0 / rate as f64);
    render(rate, 0.3, |t| {
        phase += (420.0 * (-t * 6.0).exp()) * step;
        (square(phase, 0.5) * 0.3 + rng.noise() * 0.25 * (-t * 14.0).exp()) * gate(t, 0.3, 0.002, 0.05)
    })
}

fn chip_explosion(rate: u32) -> Vec<f32> {
    let mut rng = Rng::new(17);
    let (mut held, mut counter) = (0.0f64, 0);
    render(rate, 1.1, |t| {
        let hold = 2 + (t * 60.0) as i32; // coarser noise as it fades, like old sound chips
        if counter % hold == 0 {
            held = rng.noise();
        }
        counter += 1;
        (held * 4.0).round_ties_even() / 4.0 * (-t * 3.4).exp() * 0.6
    })
}

fn victory(rate: u32) -> Vec<f32> {
    let notes = [
        (0.0, 0.12, 523.25),
        (0.13, 0.12, 659.25),
        (0.26, 0.12, 783.99),
        (0.39, 0.22, 1046.5),
        (0.64, 0.12, 783.99),
        (0.77, 0.75, 1046.5),
    ];
    render(rate, 1.55, |t| {
        let (f, local, length) = note_at(t, &notes);
        if f == 0.0 {
            return 0.0;
        }
        let voice = square(f * local, 0.5) * 0.25 + square(f / 2.0 * local, 0.25) * 0.12;
        voice * gate(local, length, 0.003, 0.04) * if length > 0.5 { (-local * 1.5).exp() } else { 1.0 }
    })
}

fn game_over(rate: u32) -> Vec<f32> {
    let notes = [(0.0, 0.3, 392.0), (0.32, 0.3, 349.23), (0.64, 0.3, 311.13), (0.96, 0.9, 261.63)];
    render(rate, 1.9, |t| {
        let (f, local, length) = note_at(t, &notes);
        if f == 0.0 {
            return 0.0;
        }
        let bend = if length > 0.5 { 1.0 - 0.03 * local } else { 1.0 };
        square(f * bend * local, 0.5) * 0.28 * gate(local, length, 0.004, 0.08)
    })
}

fn siren(rate: u32) -> Vec<f32> {
    let (mut phase, step) = (0.0, 1.0 / rate as f64);
    render(rate, 2.4, |t| {
        phase += (750.0 + 450.0 * (2.0 * PI * t / 1.2 - PI / 2.0).sin()) * step;
        ((2.0 * PI * phase).sin() * 0.6 + square(phase, 0.5) * 0.12) * gate(t, 2.4, 0.02, 0.1)
    })
}

fn menu_tick(rate: u32) -> Vec<f32> {
    render(rate, 0.06, |t| square(1250.0 * t, 0.5) * 0.3 * gate(t, 0.06, 0.001, 0.02))
}
