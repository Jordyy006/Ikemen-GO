//! Reader for M.U.G.E.N / Ikemen `.snd` sound banks.
//!
//! Ported from `LoadSndFiltered` / `readSound` in `src/sound.go`
//! (replay-v100 branch). Sound payloads are kept as raw WAV bytes; decoding
//! and playback belong to the audio backend crate.

use std::collections::HashMap;

use thiserror::Error;

/// Errors raised while walking an SND container.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SndError {
    #[error("Unrecognized SND file, invalid header")]
    InvalidHeader,
    #[error("unexpected EOF")]
    UnexpectedEof,
    #[error("wav size is too small")]
    WavTooSmall,
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn read_exact(&mut self, len: usize) -> Result<&'a [u8], SndError> {
        let end = self.pos.checked_add(len).ok_or(SndError::UnexpectedEof)?;
        if end > self.data.len() {
            return Err(SndError::UnexpectedEof);
        }
        let slice = &self.data[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn u16(&mut self) -> Result<u16, SndError> {
        let b = self.read_exact(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> Result<u32, SndError> {
        let b = self.read_exact(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
}

/// One sound stored in the bank.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SoundEntry {
    pub group: i32,
    pub number: i32,
    /// Raw WAV bytes as stored in the SND container.
    pub data: Vec<u8>,
}

/// Parsed `.snd` bank (`Snd`).
#[derive(Debug, Clone, Default)]
pub struct Snd {
    pub version: u16,
    pub version2: u16,
    pub sounds: Vec<SoundEntry>,
    /// `(group, number)` -> index into `sounds`.
    pub table: HashMap<(i32, i32), usize>,
}

impl Snd {
    /// Parses a `.snd` file held in memory.
    pub fn open(data: &[u8]) -> Result<Snd, SndError> {
        if data.len() < 12 || &data[..12] != b"ElecbyteSnd\0" {
            return Err(SndError::InvalidHeader);
        }
        let mut r = Reader { data, pos: 12 };
        let version = r.u16()?;
        let version2 = r.u16()?;
        let number_of_sounds = r.u32()?;
        let mut sub_header_offset = r.u32()?;
        let mut snd = Snd {
            version,
            version2,
            ..Snd::default()
        };

        for _ in 0..number_of_sounds {
            r.pos = sub_header_offset as usize;
            let next_sub_header_offset = r.u32()?;
            let sub_file_length = r.u32()?;
            let group = r.u32()? as i32;
            let number = r.u32()? as i32;

            // LoadSnd keeps only non-negative keys and ignores duplicates.
            if group < 0 || number < 0 || snd.table.contains_key(&(group, number)) {
                sub_header_offset = next_sub_header_offset;
                continue;
            }
            // readSound: a size below 128 is rejected, a failed read is logged
            // and the entry skipped (never fatal for LoadSnd).
            if sub_file_length < 128 {
                sub_header_offset = next_sub_header_offset;
                continue;
            }
            if let Ok(bytes) = r.read_exact(sub_file_length as usize) {
                snd.table.insert((group, number), snd.sounds.len());
                snd.sounds.push(SoundEntry {
                    group,
                    number,
                    data: bytes.to_vec(),
                });
            }
            sub_header_offset = next_sub_header_offset;
        }
        Ok(snd)
    }

    /// Returns the sound stored under `(group, number)`.
    pub fn get(&self, group: i32, number: i32) -> Option<&SoundEntry> {
        self.table
            .get(&(group, number))
            .and_then(|&i| self.sounds.get(i))
    }
}
