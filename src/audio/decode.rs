//! Decodes sound files to mono samples: Media Foundation for what Windows can read (WAV, MP3, M4A, WMA, FLAC,
//! AAC), and a small reader of our own for AIFF, which Windows cannot.

use std::path::Path;
use std::ptr::{null_mut, slice_from_raw_parts};
use windows::core::{Interface, HSTRING};
use windows::Win32::Media::MediaFoundation::*;

/// Long enough for a whole song; longer files are cut.
pub const MAX_SECONDS: usize = 600;

pub fn decode(path: &Path, rate: u32) -> Result<Vec<f32>, String> {
    let extension = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    let mut samples = if extension == "aiff" || extension == "aif" {
        let (samples, source_rate) = read_aiff(&std::fs::read(path).map_err(|e| e.to_string())?)?;
        resample(&samples, source_rate, rate)
    } else {
        super::init_com();
        unsafe { read_with_windows(path, rate) }.map_err(|e| e.message())?
    };
    samples.truncate(rate as usize * MAX_SECONDS);
    if samples.is_empty() {
        return Err("le fichier ne contient aucun son".into());
    }
    Ok(samples)
}

unsafe fn read_with_windows(path: &Path, rate: u32) -> windows::core::Result<Vec<f32>> {
    const STREAM: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
    MFStartup(MF_VERSION, MFSTARTUP_LITE)?;
    let reader = MFCreateSourceReaderFromURL(&HSTRING::from(path), None)?;
    reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
    reader.SetStreamSelection(STREAM, true)?;

    let wanted = MFCreateMediaType()?;
    wanted.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
    wanted.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_Float)?;
    reader.SetCurrentMediaType(STREAM, None, &wanted)?;
    let decoded: IMFAttributes = reader.GetCurrentMediaType(STREAM)?.cast()?;
    let channels = decoded.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)?.max(1) as usize;
    let source_rate = decoded.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)?.max(1);

    let limit = source_rate as usize * MAX_SECONDS;
    let mut samples: Vec<f32> = Vec::with_capacity(source_rate as usize * 4);
    while samples.len() < limit {
        let (mut flags, mut sample) = (0u32, None);
        reader.ReadSample(STREAM, 0, None, Some(&mut flags), None, Some(&mut sample))?;
        if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
            break;
        }
        let Some(sample) = sample else { continue };
        let buffer = sample.ConvertToContiguousBuffer()?;
        let (mut data, mut length) = (null_mut(), 0u32);
        buffer.Lock(&mut data, None, Some(&mut length))?;
        let bytes = &*slice_from_raw_parts(data, length as usize);
        samples.extend(bytes.chunks_exact(4 * channels).map(|frame| {
            let sum: f32 = frame.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).sum();
            sum / channels as f32
        }));
        buffer.Unlock()?;
    }
    Ok(resample(&samples, source_rate, rate))
}

/// Windowed-sinc rate conversion, with a lowered cutoff when going down so nothing folds back.
fn resample(input: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || input.is_empty() {
        return input.to_vec();
    }
    const HALF: isize = 16;
    const STEPS: usize = 512;
    let cutoff = (to as f64 / from as f64).min(1.0) * 0.96;
    // One row of filter weights for each of 512 fractional positions between two samples.
    let width = 2 * HALF as usize;
    let mut table = vec![0f32; (STEPS + 1) * width];
    for (step, row) in table.chunks_exact_mut(width).enumerate() {
        let frac = step as f64 / STEPS as f64;
        for (k, weight) in row.iter_mut().enumerate() {
            let x = k as f64 - (HALF - 1) as f64 - frac;
            let angle = std::f64::consts::PI * x;
            let sinc = if x.abs() < 1e-9 { cutoff } else { (angle * cutoff).sin() / angle };
            let window = (angle / (2 * HALF) as f64).cos().max(0.0).powi(2);
            *weight = (sinc * window) as f32;
        }
        let sum: f32 = row.iter().sum();
        row.iter_mut().for_each(|w| *w /= sum);
    }
    let ratio = from as f64 / to as f64;
    let count = (input.len() as f64 / ratio) as usize;
    (0..count)
        .map(|i| {
            let position = i as f64 * ratio;
            let base = position.floor();
            let step = ((position - base) * STEPS as f64).round() as usize;
            let first = base as isize - (HALF - 1);
            let row = &table[step * width..][..width];
            if first >= 0 && first as usize + width <= input.len() {
                input[first as usize..][..width].iter().zip(row).map(|(s, w)| s * w).sum()
            } else {
                row.iter()
                    .enumerate()
                    .filter_map(|(k, w)| input.get(usize::try_from(first + k as isize).ok()?).map(|s| s * w))
                    .sum()
            }
        })
        .collect()
}

/// Reads AIFF and AIFC (uncompressed) into mono samples and their rate.
fn read_aiff(data: &[u8]) -> Result<(Vec<f32>, u32), String> {
    let bad = || "fichier AIFF illisible".to_string();
    let be32 = |at: usize| data.get(at..at + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize);
    if data.get(0..4) != Some(b"FORM") || !matches!(data.get(8..12), Some(b"AIFF" | b"AIFC")) {
        return Err(bad());
    }
    let (mut format, mut sound) = (None, None);
    let mut at = 12;
    while let (Some(id), Some(size)) = (data.get(at..at + 4), be32(at + 4)) {
        let body = &data[(at + 8).min(data.len())..(at + 8).saturating_add(size).min(data.len())];
        match id {
            b"COMM" if body.len() >= 18 => format = Some(body),
            b"SSND" if body.len() > 8 => {
                let offset = u32::from_be_bytes([body[0], body[1], body[2], body[3]]) as usize;
                sound = body.get(8 + offset..);
            }
            _ => {}
        }
        at = at.saturating_add(8 + size + size % 2);
    }
    let (format, sound) = (format.ok_or_else(bad)?, sound.ok_or_else(bad)?);
    let channels = u16::from_be_bytes([format[0], format[1]]).max(1) as usize;
    let bits = u16::from_be_bytes([format[6], format[7]]) as usize;
    // The rate is an 80-bit float: 15-bit exponent, then a 64-bit mantissa.
    let exponent = i32::from(u16::from_be_bytes([format[8], format[9]]) & 0x7fff) - 16383;
    let mantissa = u64::from_be_bytes(format[10..18].try_into().unwrap());
    let rate = (mantissa as f64 * 2f64.powi(exponent - 63)).round() as u32;
    if !(1000..=768_000).contains(&rate) {
        return Err(bad());
    }
    let (little, float) = match format.get(18..22) {
        None | Some(b"NONE" | b"twos") => (false, false),
        Some(b"sowt") => (true, false),
        Some(b"fl32" | b"FL32") => (false, true),
        Some(_) => return Err("ce fichier AIFF est compressé, convertis-le en WAV ou MP3".into()),
    };
    let width = bits.div_ceil(8);
    if !(1..=4).contains(&width) {
        return Err(bad());
    }
    let read = |b: &[u8]| {
        let mut four = [0u8; 4];
        for (i, slot) in four.iter_mut().take(width).enumerate() {
            *slot = if little { b[width - 1 - i] } else { b[i] };
        }
        if float {
            f32::from_be_bytes(four)
        } else {
            i32::from_be_bytes(four) as f32 / 2_147_483_648.0
        }
    };
    let samples =
        sound.chunks_exact(width * channels).map(|f| f.chunks_exact(width).map(read).sum::<f32>() / channels as f32).collect();
    Ok((samples, rate))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(rate: u32, hz: f64, count: usize) -> Vec<f32> {
        (0..count).map(|i| (0.5 * (std::f64::consts::TAU * hz * i as f64 / rate as f64).sin()) as f32).collect()
    }

    #[test]
    fn resampling_keeps_the_tone() {
        for (from, to) in [(44100, 48000), (48000, 44100), (22050, 48000)] {
            let out = resample(&sine(from, 1000.0, from as usize), from, to);
            let want = sine(to, 1000.0, out.len());
            let worst = out.iter().zip(&want).skip(100).take(out.len() - 200).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
            assert!(worst < 0.005, "{from} -> {to}: {worst}");
        }
    }

    #[test]
    fn reads_aiff() {
        let pcm = sine(44100, 440.0, 1000);
        let mut comm = vec![0, 1, 0, 0, 3, 232, 0, 16, 0x40, 0x0e, 0xac, 0x44];
        comm.resize(18, 0);
        let sound: Vec<u8> = pcm.iter().flat_map(|s| ((s * 32768.0) as i16).to_be_bytes()).collect();
        let mut file = b"FORM\0\0\0\0AIFFCOMM\0\0\0\x12".to_vec();
        file.extend(&comm);
        file.extend(b"SSND");
        file.extend((sound.len() as u32 + 8).to_be_bytes());
        file.extend([0; 8]);
        file.extend(&sound);
        let (samples, rate) = read_aiff(&file).unwrap();
        assert_eq!((samples.len(), rate), (1000, 44100));
        assert!(samples.iter().zip(&pcm).all(|(a, b)| (a - b).abs() < 1e-4));
        assert!(read_aiff(&file[..30]).is_err());
    }
}
