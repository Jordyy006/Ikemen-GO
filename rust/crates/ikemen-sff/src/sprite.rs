//! Single sprite header and pixel decoding.
//!
//! Ported from `Sprite` in `src/image.go`: `readHeader`, `readHeaderV2`,
//! `readV1Data`, `RlePcxDecode`, `readV2Data`, `decodeV2`, `Rle8Decode`,
//! `Rle5Decode`, `Lz5Decode` and `decodePngV2`.

use crate::reader::{slice_at, Reader};
use crate::SffError;

/// Decoded pixels of a sprite.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Pixels {
    /// No pixel data (blank sprite, linked sprite without source, unknown data).
    #[default]
    Empty,
    /// 8-bit palette indices, one byte per pixel.
    Indexed(Vec<u8>),
    /// Straight RGBA with fully transparent pixels zeroed (`SetRaw`).
    /// Always four bytes per pixel.
    Rgba(Vec<u8>),
}

/// One sprite of an SFF file.
#[derive(Debug, Clone)]
pub struct Sprite {
    pub group: u16,
    pub number: u16,
    pub width: u16,
    pub height: u16,
    pub axis_x: i16,
    pub axis_y: i16,
    /// Index into `Sff::palettes`, `-1` when not set.
    pub palette_index: i32,
    pub pixels: Pixels,
    /// SFFv2 format byte, `0` for SFFv1.
    pub format: u8,
    pub coldepth: u8,
    /// Internal SFFv2 `rle` value (negated format) or SFFv1 PCX bytes-per-line.
    rle: i32,
}

impl Default for Sprite {
    fn default() -> Self {
        Self {
            group: 0,
            number: 0,
            width: 0,
            height: 0,
            axis_x: 0,
            axis_y: 0,
            palette_index: -1,
            pixels: Pixels::Empty,
            format: 0,
            coldepth: 0,
            rle: 0,
        }
    }
}

impl Sprite {
    /// SFFv1 18-byte sprite header: next offset, data size, axes, key, link.
    pub(crate) fn read_header_v1(
        &mut self,
        r: &mut Reader<'_>,
    ) -> Result<(u32, u32, u16), SffError> {
        let b = r.read_exact(18)?;
        let ofs = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        let size = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
        self.axis_x = i16::from_le_bytes([b[8], b[9]]);
        self.axis_y = i16::from_le_bytes([b[10], b[11]]);
        self.group = u16::from_le_bytes([b[12], b[13]]);
        self.number = u16::from_le_bytes([b[14], b[15]]);
        let link = u16::from_le_bytes([b[16], b[17]]);
        Ok((ofs, size, link))
    }

    /// SFFv2 28-byte sprite header.
    pub(crate) fn read_header_v2(
        &mut self,
        r: &mut Reader<'_>,
        lofs: u32,
        tofs: u32,
    ) -> Result<(u32, u32, u16), SffError> {
        let b = r.read_exact(28)?;
        self.group = u16::from_le_bytes([b[0], b[1]]);
        self.number = u16::from_le_bytes([b[2], b[3]]);
        self.width = u16::from_le_bytes([b[4], b[5]]);
        self.height = u16::from_le_bytes([b[6], b[7]]);
        self.axis_x = i16::from_le_bytes([b[8], b[9]]);
        self.axis_y = i16::from_le_bytes([b[10], b[11]]);
        let link = u16::from_le_bytes([b[12], b[13]]);
        self.format = b[14];
        self.rle = -i32::from(b[14]);
        self.coldepth = b[15];
        let mut ofs = u32::from_le_bytes([b[16], b[17], b[18], b[19]]);
        let size = u32::from_le_bytes([b[20], b[21], b[22], b[23]]);
        self.palette_index = i32::from(u16::from_le_bytes([b[24], b[25]]));
        let tmp = u16::from_le_bytes([b[26], b[27]]);
        ofs = ofs.wrapping_add(if tmp & 1 == 0 { lofs } else { tofs });
        Ok((ofs, size, link))
    }

    /// Reads an SFFv1 sprite: `ps` byte, embedded PCX header, RLE stream and palette.
    ///
    /// Returns the still-encoded PCX RLE bytes; call [`Sprite::rle_pcx_decode`] on them.
    #[expect(
        clippy::too_many_arguments,
        reason = "mirrors the Go readV1Data signature"
    )]
    pub(crate) fn read_v1_data(
        &mut self,
        file: &[u8],
        offset: usize,
        mut datasize: u32,
        next_subheader: u32,
        prev_palette: Option<i32>,
        is_char_first: bool,
        palettes: &mut Vec<Vec<u32>>,
    ) -> Result<Vec<u8>, SffError> {
        let mut fr = Reader::new(file);
        fr.seek(offset);
        let ps = fr.u8()?;
        let palette_same = ps != 0 && prev_palette.is_some();

        // readPcxHeader: seek(offset), skip u16, encoding, bpp, rect, bpl at offset+66.
        let mut pr = Reader::new(file);
        pr.seek(offset);
        let _dummy = pr.u16()?;
        let encoding = pr.u8()?;
        let bpp = pr.u8()?;
        let mut rect = [0u16; 4];
        for slot in &mut rect {
            *slot = pr.u16()?;
        }
        if bpp != 8 {
            return Err(SffError::InvalidPcxDepth(bpp));
        }
        pr.seek(offset + 66);
        let bpl = pr.u16()?;
        self.width = rect[2].wrapping_sub(rect[0]).wrapping_add(1);
        self.height = rect[3].wrapping_sub(rect[1]).wrapping_add(1);
        self.rle = if encoding == 1 { i32::from(bpl) } else { 0 };

        let pcx_data_start = offset as i64 + 128;
        let palette_offset: i64;
        let px: Vec<u8>;

        if is_char_first {
            // Legacy path used for the character's 0,0 sprite and ACT palettes.
            if i64::from(next_subheader) > offset as i64 {
                datasize = next_subheader.wrapping_sub(offset as u32);
            }
            let mut rle_size = i64::from(datasize) - 128;
            if rle_size < 0 {
                rle_size = 0;
            }
            px = slice_at(file, pcx_data_start, rle_size as usize)?.to_vec();
            palette_offset = offset as i64 + i64::from(datasize) - 768;
        } else {
            let block_end = if i64::from(next_subheader) > offset as i64 {
                i64::from(next_subheader)
            } else {
                offset as i64 + i64::from(datasize)
            };
            if palette_same {
                palette_offset = block_end;
            } else {
                let mut found = -1i64;
                let mut pos = block_end - 769;
                while pos >= pcx_data_start {
                    let b = slice_at(file, pos, 1)?;
                    if b[0] == 0x0c {
                        found = pos;
                        break;
                    }
                    pos -= 1;
                }
                palette_offset = if found >= 0 { found } else { block_end - 769 };
            }
            let mut rle_size = palette_offset - pcx_data_start;
            if rle_size < 0 {
                rle_size = 0;
            }
            px = slice_at(file, pcx_data_start, rle_size as usize)?.to_vec();
        }

        if palette_same {
            self.palette_index = prev_palette.unwrap_or(-1);
            if self.palette_index < 0 {
                self.palette_index = palettes.len() as i32;
                palettes.push(vec![0u32; 256]);
            }
        } else {
            self.palette_index = palettes.len() as i32;
            palettes.push(vec![0u32; 256]);
            // Regular path skips the 0x0C marker byte; the legacy path points at the palette.
            let read_at = palette_offset + if is_char_first { 0 } else { 1 };
            let raw = slice_at(file, read_at, 768)?;
            let pal = &mut palettes[self.palette_index as usize];
            for i in 0..256 {
                let r = u32::from(raw[i * 3]);
                let g = u32::from(raw[i * 3 + 1]);
                let b = u32::from(raw[i * 3 + 2]);
                pal[i] = 0xff00_0000 | (b << 16) | (g << 8) | r;
            }
            pal[0] &= 0x00ff_ffff;
        }

        Ok(px)
    }

    /// Row-wise PCX RLE decoder (`RlePcxDecode`).
    pub(crate) fn rle_pcx_decode(&mut self, rle: &[u8]) -> Result<Vec<u8>, SffError> {
        if rle.is_empty() || self.rle <= 0 {
            return Ok(rle.to_vec());
        }
        let total = usize::from(self.width) * usize::from(self.height);
        let mut p = vec![0u8; total];
        let stride = self.rle as usize;
        let w = usize::from(self.width);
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
        self.rle = 0;
        Ok(p)
    }

    /// Reads the raw (still encoded) SFFv2 pixel payload.
    pub(crate) fn read_v2_data(
        &mut self,
        file: &[u8],
        offset: u32,
        size: u32,
    ) -> Result<Option<Vec<u8>>, SffError> {
        if self.rle > 0 {
            return Ok(None);
        }
        if self.rle == 0 {
            let len = size as usize;
            // Truncated raw sprites stay blank, like the Go loader.
            return match slice_at(file, i64::from(offset), len) {
                Ok(src) => Ok(Some(src.to_vec())),
                Err(_) => {
                    if len > (1 << 26) {
                        return Err(SffError::UnexpectedEof);
                    }
                    Ok(Some(vec![0u8; len]))
                }
            };
        }
        let mut datasize = i64::from(size);
        if datasize < 4 {
            datasize = 4;
        }
        let len = (datasize - 4) as usize;
        let data = slice_at(file, i64::from(offset) + 4, len)?;
        Ok(Some(data.to_vec()))
    }

    /// Decodes the data returned by [`Sprite::read_v2_data`] into [`Sprite::pixels`].
    pub(crate) fn decode_v2(&mut self, data: Option<Vec<u8>>) -> Result<(), SffError> {
        let Some(data) = data else {
            return Ok(());
        };
        if self.rle > 0 {
            return Ok(());
        }
        if self.rle == 0 {
            match self.coldepth {
                8 => self.set_pixels(data),
                24 => self.set_raw(&data, 24),
                32 => self.set_raw(&data, 32),
                _ => return Err(SffError::UnknownColorDepth),
            }
            return Ok(());
        }
        match -self.rle {
            2 => {
                let px = self.rle8_decode(&data)?;
                self.set_pixels(px);
            }
            3 => {
                let px = self.rle5_decode(&data)?;
                self.set_pixels(px);
            }
            4 => {
                let px = self.lz5_decode(&data)?;
                self.set_pixels(px);
            }
            10..=12 => self.decode_png_v2(&data)?,
            _ => return Err(SffError::UnknownFormat),
        }
        Ok(())
    }

    /// `SetPxl`: accepts only pixel buffers whose length matches the sprite size.
    fn set_pixels(&mut self, px: Vec<u8>) {
        if px.is_empty() {
            return;
        }
        if px.len() as u64 != u64::from(self.width) * u64::from(self.height) {
            return;
        }
        self.pixels = Pixels::Indexed(px);
    }

    /// `SetRaw`: expands 24-bit data to RGBA and zeroes RGB of fully transparent pixels.
    fn set_raw(&mut self, data: &[u8], depth: u8) {
        let rgba: Vec<u8> = match depth {
            32 => {
                let mut v = data.to_vec();
                let mut i = 0usize;
                while i + 3 < v.len() {
                    if v[i + 3] == 0 {
                        v[i] = 0;
                        v[i + 1] = 0;
                        v[i + 2] = 0;
                    }
                    i += 4;
                }
                v
            }
            24 => {
                let mut v = Vec::with_capacity(data.len() / 3 * 4);
                for c in data.chunks_exact(3) {
                    v.extend_from_slice(&[c[0], c[1], c[2], 255]);
                }
                v
            }
            _ => Vec::new(),
        };
        if !rgba.is_empty() {
            self.pixels = Pixels::Rgba(rgba);
        }
    }

    fn rle8_decode(&mut self, rle: &[u8]) -> Result<Vec<u8>, SffError> {
        if rle.is_empty() {
            return Ok(Vec::new());
        }
        let total = usize::from(self.width) * usize::from(self.height);
        let mut p = vec![0u8; total];
        let (mut i, mut j) = (0usize, 0usize);
        while j < p.len() {
            if i >= rle.len() {
                return Err(SffError::IndexOutOfRange);
            }
            let mut n: i32 = 1;
            let mut d = rle[i];
            if i < rle.len() - 1 {
                i += 1;
            }
            if d & 0xc0 == 0x40 {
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
                if j < p.len() {
                    p[j] = d;
                    j += 1;
                }
                n -= 1;
            }
        }
        Ok(p)
    }

    fn rle5_decode(&mut self, rle: &[u8]) -> Result<Vec<u8>, SffError> {
        if rle.is_empty() {
            return Ok(Vec::new());
        }
        let total = usize::from(self.width) * usize::from(self.height);
        let mut p = vec![0u8; total];
        let (mut i, mut j) = (0usize, 0usize);
        while j < p.len() {
            if i >= rle.len() {
                return Err(SffError::IndexOutOfRange);
            }
            let mut rl = i32::from(rle[i]);
            if i < rle.len() - 1 {
                i += 1;
            }
            if i >= rle.len() {
                return Err(SffError::IndexOutOfRange);
            }
            let mut dl = i32::from(rle[i] & 0x7f);
            let mut c: u8 = 0;
            if rle[i] >> 7 != 0 {
                if i < rle.len() - 1 {
                    i += 1;
                }
                if i >= rle.len() {
                    return Err(SffError::IndexOutOfRange);
                }
                c = rle[i];
            }
            if i < rle.len() - 1 {
                i += 1;
            }
            loop {
                if j < p.len() {
                    p[j] = c;
                    j += 1;
                }
                rl -= 1;
                if rl < 0 {
                    dl -= 1;
                    if dl < 0 {
                        break;
                    }
                    if i >= rle.len() {
                        return Err(SffError::IndexOutOfRange);
                    }
                    c = rle[i] & 0x1f;
                    rl = i32::from(rle[i] >> 5);
                    if i < rle.len() - 1 {
                        i += 1;
                    }
                }
            }
        }
        Ok(p)
    }

    fn lz5_decode(&mut self, rle: &[u8]) -> Result<Vec<u8>, SffError> {
        if rle.is_empty() {
            return Ok(Vec::new());
        }
        let total = usize::from(self.width) * usize::from(self.height);
        let mut p = vec![0u8; total];
        let (mut i, mut j) = (0usize, 0usize);
        let mut n: i32;
        let mut ct = rle[0];
        let mut cts: u32 = 0;
        let mut rb: u8 = 0;
        let mut rbc: u32 = 0;
        if i < rle.len() - 1 {
            i += 1;
        }
        while j < p.len() {
            if i >= rle.len() {
                return Err(SffError::IndexOutOfRange);
            }
            let mut d = i32::from(rle[i]);
            if i < rle.len() - 1 {
                i += 1;
            }
            if ct & (1u8 << cts) != 0 {
                if d & 0x3f == 0 {
                    if i >= rle.len() {
                        return Err(SffError::IndexOutOfRange);
                    }
                    d = ((d << 2) | i32::from(rle[i])) + 1;
                    if i < rle.len() - 1 {
                        i += 1;
                    }
                    if i >= rle.len() {
                        return Err(SffError::IndexOutOfRange);
                    }
                    n = i32::from(rle[i]) + 2;
                    if i < rle.len() - 1 {
                        i += 1;
                    }
                } else {
                    // Go precedence: `d & 0xc0 >> rbc` == `(d & 0xc0) >> rbc`.
                    rb |= ((d as u8) & 0xc0) >> rbc;
                    rbc += 2;
                    n = d & 0x3f;
                    if rbc < 8 {
                        if i >= rle.len() {
                            return Err(SffError::IndexOutOfRange);
                        }
                        d = i32::from(rle[i]) + 1;
                        if i < rle.len() - 1 {
                            i += 1;
                        }
                    } else {
                        d = i32::from(rb) + 1;
                        rb = 0;
                        rbc = 0;
                    }
                }
                loop {
                    if j < p.len() {
                        let src = j as isize - d as isize;
                        if src < 0 {
                            return Err(SffError::IndexOutOfRange);
                        }
                        p[j] = p[src as usize];
                        j += 1;
                    }
                    n -= 1;
                    if n < 0 {
                        break;
                    }
                }
            } else {
                if d & 0xe0 == 0 {
                    if i >= rle.len() {
                        return Err(SffError::IndexOutOfRange);
                    }
                    n = i32::from(rle[i]) + 8;
                    if i < rle.len() - 1 {
                        i += 1;
                    }
                } else {
                    n = d >> 5;
                    d &= 0x1f;
                }
                while n > 0 {
                    if j < p.len() {
                        p[j] = d as u8;
                        j += 1;
                    }
                    n -= 1;
                }
            }
            cts += 1;
            if cts >= 8 {
                if i >= rle.len() {
                    return Err(SffError::IndexOutOfRange);
                }
                ct = rle[i];
                cts = 0;
                if i < rle.len() - 1 {
                    i += 1;
                }
            }
        }
        Ok(p)
    }

    fn decode_png_v2(&mut self, data: &[u8]) -> Result<(), SffError> {
        let fmt = -self.rle;
        let mut decoder = png::Decoder::new(std::io::Cursor::new(data));
        if fmt == 10 {
            decoder.set_transformations(png::Transformations::IDENTITY);
            let mut reader = decoder.read_info().map_err(png_error)?;
            let (color, depth) = {
                let info = reader.info();
                (info.color_type, info.bit_depth)
            };
            let mut buf = vec![0u8; reader.output_buffer_size()];
            let frame = reader.next_frame(&mut buf).map_err(png_error)?;
            if color != png::ColorType::Indexed {
                return Ok(());
            }
            let count = frame.width as usize * frame.height as usize;
            let raw = &buf[..frame.buffer_size()];
            let px = match depth {
                png::BitDepth::Eight => raw.to_vec(),
                png::BitDepth::Four => unpack_indices(raw, 4, count),
                png::BitDepth::Two => unpack_indices(raw, 2, count),
                png::BitDepth::One => unpack_indices(raw, 1, count),
                png::BitDepth::Sixteen => {
                    return Err(SffError::Png("unsupported indexed bit depth".into()))
                }
            };
            self.set_pixels(px);
            return Ok(());
        }

        decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = decoder.read_info().map_err(png_error)?;
        let mut buf = vec![0u8; reader.output_buffer_size()];
        let frame = reader.next_frame(&mut buf).map_err(png_error)?;
        let raw = &buf[..frame.buffer_size()];
        let rgba: Vec<u8> = match frame.color_type {
            png::ColorType::Rgb => {
                let mut v = Vec::with_capacity(raw.len() / 3 * 4);
                for c in raw.chunks_exact(3) {
                    v.extend_from_slice(&[c[0], c[1], c[2], 255]);
                }
                v
            }
            png::ColorType::Rgba => raw.to_vec(),
            png::ColorType::Grayscale => {
                let mut v = Vec::with_capacity(raw.len() * 4);
                for &g in raw {
                    v.extend_from_slice(&[g, g, g, 255]);
                }
                v
            }
            png::ColorType::GrayscaleAlpha => {
                let mut v = Vec::with_capacity(raw.len() / 2 * 4);
                for c in raw.chunks_exact(2) {
                    v.extend_from_slice(&[c[0], c[0], c[0], c[1]]);
                }
                v
            }
            png::ColorType::Indexed => {
                return Err(SffError::Png(
                    "unexpected indexed PNG after expansion".into(),
                ))
            }
        };
        self.set_raw(&rgba, 32);
        Ok(())
    }

    /// `shareCopy`: linked sprites inherit pixels, size and palette from an earlier sprite.
    pub(crate) fn share_copy(&mut self, src: &Sprite) {
        self.width = src.width;
        self.height = src.height;
        if self.palette_index < 0 {
            self.palette_index = src.palette_index;
        }
        self.coldepth = src.coldepth;
        self.pixels = src.pixels.clone();
    }
}

fn png_error(e: png::DecodingError) -> SffError {
    SffError::Png(e.to_string())
}

/// Expands packed PNG palette indices (MSB first) to one byte per pixel.
fn unpack_indices(raw: &[u8], bits: usize, count: usize) -> Vec<u8> {
    let per_byte = 8 / bits;
    let mask = (1u16 << bits) - 1;
    let mut out = Vec::with_capacity(count);
    for &byte in raw {
        for k in 0..per_byte {
            if out.len() >= count {
                return out;
            }
            let shift = 8 - bits * (k + 1);
            out.push(((u16::from(byte) >> shift) & mask) as u8);
        }
    }
    out
}
