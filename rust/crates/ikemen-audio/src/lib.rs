//! Audio decoding and mixing for the Rust port (M6).
//!
//! Decodes the WAV payloads stored in `.snd` banks (`ikemen-snd`) and mixes
//! them into a stereo `f32` stream. Ported in reduced form from the
//! `beep/wav` usage in `src/sound.go`.

use ikemen_snd::Snd;
use thiserror::Error;

/// Decoded audio samples, interleaved by channel, in `[-1, 1]`.
#[derive(Debug, Clone, PartialEq)]
pub struct Wav {
    pub sample_rate: u32,
    pub channels: u16,
    pub samples: Vec<f32>,
}

impl Wav {
    /// Number of sample frames (samples / channels).
    pub fn frames(&self) -> usize {
        self.samples.len() / usize::from(self.channels.max(1))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum AudioError {
    #[error("not a RIFF/WAVE file")]
    NotRiff,
    #[error("missing WAV chunk: {0}")]
    MissingChunk(&'static str),
    #[error("unsupported WAV: {0}")]
    Unsupported(&'static str),
    #[error("truncated WAV")]
    Truncated,
    #[error("snd: {0}")]
    Snd(String),
}

/// Decodes a PCM (8/16-bit) or IEEE float 32-bit WAV buffer.
pub fn decode_wav(data: &[u8]) -> Result<Wav, AudioError> {
    if data.len() < 12 || &data[0..4] != b"RIFF" || &data[8..12] != b"WAVE" {
        return Err(AudioError::NotRiff);
    }
    let mut pos = 12usize;
    let mut fmt: Option<(u16, u16, u32, u16)> = None; // format, channels, rate, bits
    let mut samples: Vec<f32> = Vec::new();
    while pos + 8 <= data.len() {
        let id = &data[pos..pos + 4];
        let size = u32::from_le_bytes([data[pos + 4], data[pos + 5], data[pos + 6], data[pos + 7]])
            as usize;
        let body_start = pos + 8;
        let body_end = body_start.saturating_add(size).min(data.len());
        let body = &data[body_start..body_end];
        if id == b"fmt " {
            if body.len() < 16 {
                return Err(AudioError::Truncated);
            }
            let format = u16::from_le_bytes([body[0], body[1]]);
            let channels = u16::from_le_bytes([body[2], body[3]]);
            let rate = u32::from_le_bytes([body[4], body[5], body[6], body[7]]);
            let bits = u16::from_le_bytes([body[14], body[15]]);
            fmt = Some((format, channels, rate, bits));
        } else if id == b"data" {
            let Some((format, channels, _rate, bits)) = fmt else {
                return Err(AudioError::MissingChunk("fmt "));
            };
            if channels == 0 {
                return Err(AudioError::Unsupported("zero channels"));
            }
            match (format, bits) {
                (1, 8) => {
                    samples = body
                        .iter()
                        .map(|&b| (f32::from(b) - 128.0) / 128.0)
                        .collect()
                }
                (1, 16) => {
                    for c in body.chunks_exact(2) {
                        let v = i16::from_le_bytes([c[0], c[1]]);
                        samples.push(f32::from(v) / 32768.0);
                    }
                }
                (3, 32) => {
                    for c in body.chunks_exact(4) {
                        samples.push(f32::from_le_bytes([c[0], c[1], c[2], c[3]]));
                    }
                }
                _ => return Err(AudioError::Unsupported("WAV format")),
            }
        }
        pos = body_start + size + (size & 1);
    }
    let Some((_, channels, rate, _)) = fmt else {
        return Err(AudioError::MissingChunk("fmt "));
    };
    if samples.is_empty() {
        return Err(AudioError::MissingChunk("data"));
    }
    Ok(Wav {
        sample_rate: rate,
        channels,
        samples,
    })
}

/// One decoded sound from a `.snd` bank.
#[derive(Debug, Clone, PartialEq)]
pub struct SoundEffect {
    pub group: i32,
    pub number: i32,
    pub wav: Wav,
}

/// All decoded sounds of a `.snd` file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SoundBank {
    pub entries: Vec<SoundEffect>,
}

impl SoundBank {
    /// Parses a `.snd` container and decodes every WAV it holds.
    pub fn from_snd(data: &[u8]) -> Result<Self, AudioError> {
        let snd = Snd::open(data).map_err(|e| AudioError::Snd(e.to_string()))?;
        let mut entries = Vec::new();
        for sound in &snd.sounds {
            let wav = decode_wav(&sound.data)?;
            entries.push(SoundEffect {
                group: sound.group,
                number: sound.number,
                wav,
            });
        }
        Ok(Self { entries })
    }

    pub fn get(&self, group: i32, number: i32) -> Option<&SoundEffect> {
        self.entries
            .iter()
            .find(|e| e.group == group && e.number == number)
    }
}

/// Mixes `src` into a stereo `f32` buffer starting at `start_frame`.
///
/// `gain` is linear (1.0 = full scale) and `pan` goes from -1.0 (left) to
/// 1.0 (right); mono sources are duplicated to both channels.
pub fn mix_stereo(out: &mut [f32], src: &Wav, start_frame: usize, gain: f32, pan: f32) {
    let channels = usize::from(src.channels.max(1));
    let left_gain = gain * (1.0 - pan.max(0.0));
    let right_gain = gain * (1.0 + pan.min(0.0));
    let frames = src.frames();
    for f in 0..frames {
        let o = (start_frame + f) * 2;
        if o + 1 >= out.len() {
            break;
        }
        let i = f * channels;
        let (l, r) = if channels == 1 {
            (src.samples[i], src.samples[i])
        } else if i + 1 < src.samples.len() {
            (src.samples[i], src.samples[i + 1])
        } else {
            break;
        };
        out[o] += l * left_gain;
        out[o + 1] += r * right_gain;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put_u16(buf: &mut [u8], at: usize, v: u16) {
        buf[at..at + 2].copy_from_slice(&v.to_le_bytes());
    }

    fn put_u32(buf: &mut [u8], at: usize, v: u32) {
        buf[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }

    /// 16-bit mono WAV with 4 samples: 0, 16384, -16384, 32767.
    fn wav_16() -> Vec<u8> {
        let mut b = vec![0u8; 44 + 8];
        b[0..4].copy_from_slice(b"RIFF");
        let riff_len = (b.len() - 8) as u32;
        put_u32(&mut b, 4, riff_len);
        b[8..12].copy_from_slice(b"WAVE");
        b[12..16].copy_from_slice(b"fmt ");
        put_u32(&mut b, 16, 16);
        put_u16(&mut b, 20, 1); // PCM
        put_u16(&mut b, 22, 1); // mono
        put_u32(&mut b, 24, 44100);
        put_u32(&mut b, 28, 88200);
        put_u16(&mut b, 32, 2);
        put_u16(&mut b, 34, 16);
        b[36..40].copy_from_slice(b"data");
        put_u32(&mut b, 40, 8);
        let samples = [0i16, 16384, -16384, 32767];
        for (i, s) in samples.iter().enumerate() {
            b[44 + i * 2..46 + i * 2].copy_from_slice(&s.to_le_bytes());
        }
        b
    }

    #[test]
    fn decodes_pcm16_wav() {
        let wav = decode_wav(&wav_16()).unwrap();
        assert_eq!(wav.sample_rate, 44100);
        assert_eq!(wav.channels, 1);
        assert_eq!(wav.frames(), 4);
        assert_eq!(wav.samples[0], 0.0);
        assert_eq!(wav.samples[1], 0.5);
        assert_eq!(wav.samples[2], -0.5);
        assert!((wav.samples[3] - 0.99997).abs() < 1e-4);
    }

    #[test]
    fn rejects_non_wav() {
        assert_eq!(decode_wav(b"not a wav").unwrap_err(), AudioError::NotRiff);
    }

    #[test]
    fn mixes_two_sounds_into_stereo() {
        let wav = decode_wav(&wav_16()).unwrap();
        let mut out = vec![0.0f32; 16]; // 8 frames stereo
        mix_stereo(&mut out, &wav, 0, 1.0, 0.0);
        mix_stereo(&mut out, &wav, 2, 0.5, 0.0);
        assert_eq!(out[2], 0.5); // frame 1 left from the first mix only
                                 // Frame 3 left = first mix sample 3 (0.99997) + second mix sample 1 (0.5 * 0.5).
        assert!((out[6] - (0.99997 + 0.25)).abs() < 1e-4);
    }

    #[test]
    fn decodes_a_wav_inside_an_snd_bank() {
        // SND container with one 128-byte-padded sound payload.
        let wav = wav_16();
        let len = 128usize.max(wav.len());
        let mut payload = vec![0u8; len];
        payload[..wav.len()].copy_from_slice(&wav);
        let mut snd = vec![0u8; 24 + 16 + len];
        snd[..12].copy_from_slice(b"ElecbyteSnd\0");
        put_u16(&mut snd, 12, 1);
        put_u32(&mut snd, 16, 1);
        put_u32(&mut snd, 20, 24);
        put_u32(&mut snd, 24, 0);
        put_u32(&mut snd, 28, len as u32);
        put_u32(&mut snd, 32, 0);
        put_u32(&mut snd, 36, 7);
        snd[40..].copy_from_slice(&payload);
        let bank = SoundBank::from_snd(&snd).unwrap();
        assert_eq!(bank.entries.len(), 1);
        let sfx = bank.get(0, 7).unwrap();
        assert_eq!(sfx.wav.frames(), 4);
    }
}
