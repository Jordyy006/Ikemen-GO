//! 8-bit PCX + palette decoder, shared with the FNT v1 font reader.
//!
//! Ported from `readPcxHeader`, `RlePcxDecode` and the palette loop of
//! `loadFntV1` in `src/font.go`.

use crate::reader::{slice_at, Reader};
use crate::SffError;

/// Decoded 8-bit PCX image with its packed `0xAARRGGBB` palette.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PcxImage {
    pub width: u16,
    pub height: u16,
    pub palette: [u32; 256],
    pub pixels: Vec<u8>,
}

/// Decodes the PCX sprite at `offset` with total data length `data_length`
/// (PCX header + 128-byte reserved area + RLE data + 768-byte palette).
pub fn decode_pcx_image(file: &[u8], offset: i64, data_length: u32) -> Result<PcxImage, SffError> {
    let start = usize::try_from(offset).map_err(|_| SffError::UnexpectedEof)?;
    let mut r = Reader::new(file);
    r.seek(start);
    let _dummy = r.u16()?;
    let encoding = r.u8()?;
    let bpp = r.u8()?;
    let mut rect = [0u16; 4];
    for slot in &mut rect {
        *slot = r.u16()?;
    }
    if bpp != 8 {
        return Err(SffError::InvalidPcxDepth(bpp));
    }
    r.seek(start + 66);
    let bpl = r.u16()?;
    let width = rect[2].wrapping_sub(rect[0]).wrapping_add(1);
    let height = rect[3].wrapping_sub(rect[1]).wrapping_add(1);
    let stride = if encoding == 1 { i32::from(bpl) } else { 0 };

    let data_start = start + 128;
    let rle_len = (i64::from(data_length) - 128 - 768)
        .try_into()
        .map_err(|_| SffError::UnexpectedEof)?;
    let rle = slice_at(file, data_start as i64, rle_len)?;
    let pal_start = data_start as i64 + i64::from(data_length) - 128 - 768;
    let raw_pal = slice_at(file, pal_start, 768)?;
    let mut palette = [0u32; 256];
    for (i, color) in palette.iter_mut().enumerate() {
        let r = u32::from(raw_pal[i * 3]);
        let g = u32::from(raw_pal[i * 3 + 1]);
        let b = u32::from(raw_pal[i * 3 + 2]);
        let a = if i == 0 { 0 } else { 255 };
        *color = a << 24 | b << 16 | g << 8 | r;
    }

    let pixels = rle_pcx_decode(rle, width, height, stride)?;
    Ok(PcxImage {
        width,
        height,
        palette,
        pixels,
    })
}

fn rle_pcx_decode(rle: &[u8], width: u16, height: u16, stride: i32) -> Result<Vec<u8>, SffError> {
    if rle.is_empty() || stride <= 0 {
        return Ok(rle.to_vec());
    }
    let total = usize::from(width) * usize::from(height);
    let mut p = vec![0u8; total];
    let stride = stride as usize;
    let w = usize::from(width);
    let (mut i, mut j, mut k) = (0usize, 0usize, 0usize);
    while j < p.len() {
        if i >= rle.len() {
            return Err(SffError::IndexOutOfRange);
        }
        let mut n: i32 = 1;
        let mut d = rle[i];
        if i < rle.len() - 1 {
            i += 1;
        }
        if d >= 0xc0 {
            n = i32::from(d & 0x3f);
            if i >= rle.len() {
                return Err(SffError::IndexOutOfRange);
            }
            d = rle[i];
            if i < rle.len() - 1 {
                i += 1;
            }
        }
        while n > 0 {
            if k < w && j < p.len() {
                p[j] = d;
                j += 1;
            }
            k += 1;
            if k == stride {
                k = 0;
                n = 1;
            }
            n -= 1;
        }
    }
    Ok(p)
}
