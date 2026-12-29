//! SFF container: header, palette table and sprite list.
//!
//! Ported from `SffHeader`, `Sff`, `loadPalettes`, `ReadPalette` and `readSff`
//! in `src/image.go`.

use std::collections::HashMap;

use crate::reader::{slice_at, Reader};
use crate::sprite::{Pixels, Sprite};
use crate::SffError;

/// Role of an SFF file. Character files take the legacy SFFv1 path for their
/// 0,0 sprite, exactly like the Go loader's `sffType == SffTypeChar` check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SffKind {
    Char,
    LifeBar,
    Font,
    Stage,
    Other,
}

/// Parsed SFF header (`SffHeader.Read`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SffHeader {
    /// `[verhi, verlo1, verlo2, verlo3]`, as stored in the Go struct.
    pub version: [u8; 4],
    pub first_sprite_header_offset: u32,
    pub first_palette_header_offset: u32,
    pub number_of_sprites: u32,
    pub number_of_palettes: u32,
}

/// A fully parsed SFF file.
pub struct Sff {
    pub header: SffHeader,
    /// Palette colors in the engine's packed layout (`0xAARRGGBB`).
    pub palettes: Vec<Vec<u32>>,
    /// `PalTable`: palette key -> original palette index.
    pub palette_table: HashMap<(u16, u16), usize>,
    /// `numcols`: palette key -> declared color count.
    pub palette_numcols: HashMap<(u16, u16), usize>,
    /// Sprites in file order (indices match `sprite_table` values).
    pub sprites: Vec<Sprite>,
    /// First sprite for each `(group, number)` key (duplicates are ignored).
    pub sprite_table: HashMap<(u16, u16), usize>,
}

impl Sff {
    /// Parses a complete SFF file held in memory.
    pub fn open(data: &[u8], kind: SffKind) -> Result<Sff, SffError> {
        let mut r = Reader::new(data);
        let signature = r.read_exact(12)?;
        if signature != b"ElecbyteSpr\0" {
            return Err(SffError::InvalidHeader);
        }
        // Go reads Version[3], Version[2], Version[1], Version[0] in this order.
        let v = r.read_exact(4)?;
        let version = [v[3], v[2], v[1], v[0]];
        let _unused = r.u32()?;

        let mut header = SffHeader {
            version,
            ..SffHeader::default()
        };
        let mut lofs: u32 = 0;
        let mut tofs: u32 = 0;
        match version[0] {
            1 => {
                header.number_of_sprites = r.u32()?;
                header.first_sprite_header_offset = r.u32()?;
                let _ = r.u32()?;
            }
            2 => {
                for _ in 0..4 {
                    let _ = r.u32()?;
                }
                header.first_sprite_header_offset = r.u32()?;
                header.number_of_sprites = r.u32()?;
                header.first_palette_header_offset = r.u32()?;
                header.number_of_palettes = r.u32()?;
                lofs = r.u32()?;
                let _ = r.u32()?;
                tofs = r.u32()?;
            }
            _ => return Err(SffError::UnrecognizedVersion),
        }

        let mut sff = Sff {
            header,
            palettes: Vec::new(),
            palette_table: HashMap::new(),
            palette_numcols: HashMap::new(),
            sprites: Vec::new(),
            sprite_table: HashMap::new(),
        };
        if sff.header.version[0] == 2 {
            sff.load_palettes(data, lofs)?;
        }

        let num_sprites = sff.header.number_of_sprites as usize;
        let mut shofs = sff.header.first_sprite_header_offset as usize;
        let mut prev: Option<usize> = None;
        let mut links: Vec<(usize, usize)> = Vec::new();

        for i in 0..num_sprites {
            let mut spr = Sprite::default();
            let mut hr = Reader::new(data);
            hr.seek(shofs);
            let (xofs, size, link) = if sff.header.version[0] == 1 {
                spr.read_header_v1(&mut hr)?
            } else {
                spr.read_header_v2(&mut hr, lofs, tofs)?
            };

            if size == 0 {
                if usize::from(link) < i {
                    links.push((i, usize::from(link)));
                } else {
                    spr.palette_index = 0;
                }
            } else {
                if sff.header.version[0] == 1 {
                    let is_char_first = kind == SffKind::Char
                        && (prev.is_none() || spr.group == 0 && spr.number == 0);
                    let prev_palette = prev.map(|p| sff.sprites[p].palette_index);
                    let px = spr.read_v1_data(
                        data,
                        shofs + 32,
                        size,
                        xofs,
                        prev_palette,
                        is_char_first,
                        &mut sff.palettes,
                    )?;
                    let decoded = spr.rle_pcx_decode(&px)?;
                    spr.pixels = Pixels::Indexed(decoded);
                } else {
                    let raw = spr.read_v2_data(data, xofs, size)?;
                    spr.decode_v2(raw)?;
                }
                prev = Some(i);
            }

            let key = (spr.group, spr.number);
            sff.sprite_table.entry(key).or_insert(i);
            sff.sprites.push(spr);

            if sff.header.version[0] == 1 {
                shofs = xofs as usize;
            } else {
                shofs = shofs.wrapping_add(28);
            }
        }

        for (dst, src) in links {
            let source = sff.sprites[src].clone();
            sff.sprites[dst].share_copy(&source);
        }

        Ok(sff)
    }

    /// Looks up the first sprite with the given `(group, number)` key.
    pub fn sprite(&self, group: u16, number: u16) -> Option<&Sprite> {
        self.sprite_table
            .get(&(group, number))
            .and_then(|&i| self.sprites.get(i))
    }

    /// Converts a sprite to 8-bit RGBA (`R, G, B, A` per pixel).
    ///
    /// Indexed sprites are resolved through the palette list. RGBA sprites are
    /// returned as stored by `SetRaw`. Returns `None` for sprites without pixels.
    pub fn sprite_rgba(&self, sprite: &Sprite) -> Option<Vec<u8>> {
        match &sprite.pixels {
            Pixels::Rgba(v) => Some(v.clone()),
            Pixels::Indexed(px) => {
                let idx = usize::try_from(sprite.palette_index).ok()?;
                let pal = self.palettes.get(idx)?;
                let mut out = Vec::with_capacity(px.len() * 4);
                for &i in px {
                    let c = pal.get(usize::from(i)).copied().unwrap_or(0);
                    out.push(c as u8);
                    out.push((c >> 8) as u8);
                    out.push((c >> 16) as u8);
                    out.push((c >> 24) as u8);
                }
                Some(out)
            }
            Pixels::Empty => None,
        }
    }

    fn load_palettes(&mut self, data: &[u8], lofs: u32) -> Result<(), SffError> {
        if self.header.version[0] == 1 {
            return Ok(());
        }
        let num = self.header.number_of_palettes as usize;
        if num == 0 {
            return Ok(());
        }
        let hdr_len = num.checked_mul(16).ok_or(SffError::UnexpectedEof)?;
        let hdrs = slice_at(
            data,
            i64::from(self.header.first_palette_header_offset),
            hdr_len,
        )?;

        for i in 0..num {
            let h = &hdrs[i * 16..i * 16 + 16];
            let g0 = u16::from_le_bytes([h[0], h[1]]);
            let g1 = u16::from_le_bytes([h[2], h[3]]);
            let g2 = u16::from_le_bytes([h[4], h[5]]);
            let link = u16::from_le_bytes([h[6], h[7]]);
            let ofs = u32::from_le_bytes([h[8], h[9], h[10], h[11]]);
            let pl_size = u32::from_le_bytes([h[12], h[13], h[14], h[15]]);
            let key = (g0, g1);

            let (idx, pal): (usize, Vec<u32>) = if let Some(&old) = self.palette_table.get(&key) {
                // Duplicate key: reuse the first palette.
                (old, self.palettes.get(old).cloned().unwrap_or_default())
            } else if pl_size == 0 {
                // Linked palette: PaletteList.Get clamps out-of-range indices to 0.
                let linked = usize::from(link);
                let pal = self
                    .palettes
                    .get(linked)
                    .or_else(|| self.palettes.first())
                    .cloned()
                    .unwrap_or_default();
                (linked, pal)
            } else {
                let off = i64::from(lofs) + i64::from(ofs);
                let pal = read_palette(data, off, pl_size, self.header.version[2])?;
                (i, pal)
            };

            if self.palettes.len() <= i {
                self.palettes.resize(i + 1, Vec::new());
            }
            self.palettes[i] = pal;
            self.palette_table.insert(key, idx);
            self.palette_numcols.insert(key, usize::from(g2));
        }
        Ok(())
    }
}

/// `ReadPalette`: RGBA palette data padded to a power of two (16..256 colors).
fn read_palette(data: &[u8], offset: i64, size: u32, verlo2: u8) -> Result<Vec<u32>, SffError> {
    let raw_count = size as usize / 4;
    let mut depth = 1usize;
    while depth < raw_count {
        depth *= 2;
    }
    depth = depth.clamp(16, 256);
    let mut pal = vec![0u32; depth];
    let n_read = raw_count.min(depth);
    let raw = slice_at(data, offset, n_read * 4)?;
    for (i, slot) in pal.iter_mut().enumerate() {
        let mut rgba = [0u8; 4];
        if i < n_read {
            rgba.copy_from_slice(&raw[i * 4..i * 4 + 4]);
        }
        // SFF v2.0.0.0 forces the alpha values: index 0 transparent, rest opaque.
        if verlo2 == 0 {
            rgba[3] = if i == 0 { 0 } else { 255 };
        }
        *slot = (u32::from(rgba[3]) << 24)
            | (u32::from(rgba[2]) << 16)
            | (u32::from(rgba[1]) << 8)
            | u32::from(rgba[0]);
    }
    Ok(pal)
}
