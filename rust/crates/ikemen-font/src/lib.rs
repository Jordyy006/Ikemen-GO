//! M.U.G.E.N / Ikemen font reader: FNT v1 (`ElecbyteFnt`) and FNT v2
//! (`.def` + SFF), ported from `src/font.go` (`loadFntV1`, `loadFntV2`,
//! `loadDefInfo`, `LoadFntSff`) on the replay-v100 branch.

use std::collections::BTreeMap;

use ikemen_core::{atoi, section_name};
use ikemen_def::{IniDocument, IniSection};
use ikemen_sff::{decode_pcx_image, PcxImage, Pixels, Sff, SffError, SffKind};
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum FontError {
    #[error("Unrecognized FNT file: {0}")]
    InvalidHeader(String),
    #[error("unexpected EOF")]
    UnexpectedEof,
    #[error("{0}")]
    Sff(#[from] SffError),
}

/// `[Def]` section of an FNT v2 file (`loadDefInfo`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontDef {
    pub font_type: String,
    pub bank_type: String,
    pub size: [u16; 2],
    pub spacing: [i32; 2],
    pub colors: i32,
    pub offset: [i32; 2],
    pub file: String,
}

impl Default for FontDef {
    fn default() -> Self {
        Self {
            font_type: String::new(),
            bank_type: "palette".to_string(),
            size: [0, 0],
            spacing: [0, 0],
            colors: 1,
            offset: [0, 0],
            file: String::new(),
        }
    }
}

impl FontDef {
    pub fn from_section(is: &IniSection, _height: i32) -> Self {
        let font_type = is.get("type").unwrap_or("").to_lowercase();
        let bank_type = is.get("banktype").unwrap_or("palette").to_lowercase();
        let sizes = csv_values(is.get("size").unwrap_or(""), 2);
        let spacings = csv_values(is.get("spacing").unwrap_or(""), 2);
        let offsets = csv_values(is.get("offset").unwrap_or(""), 2);
        Self {
            font_type,
            bank_type,
            size: [atoi(&sizes[0]) as u16, atoi(&sizes[1]) as u16],
            spacing: [atoi(&spacings[0]), atoi(&spacings[1])],
            colors: atoi(is.get("colors").unwrap_or("")).clamp(1, 255),
            offset: [atoi(&offsets[0]), atoi(&offsets[1])],
            file: is.get("file").unwrap_or("").to_string(),
        }
    }
}

fn csv_values(s: &str, count: usize) -> Vec<String> {
    let mut v: Vec<String> = s.split(',').map(|x| x.trim().to_string()).collect();
    while v.len() < count {
        v.push(String::new());
    }
    v
}

/// Glyph bitmap for a single character (`FntCharImage`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FntCharImage {
    /// Map offset stored in `[Map]` (FNT v1) or sprite axis X (FNT v2).
    pub ofs: u16,
    /// Advance width (`fci.w`).
    pub w: u16,
    pub width: u16,
    pub height: u16,
    /// 8-bit palette indices, `width * height` bytes.
    pub pixels: Vec<u8>,
}

/// Parsed font (v1 or v2).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Fnt {
    pub ver: u16,
    pub ver2: u16,
    pub def: FontDef,
    /// Bank -> character -> glyph.
    pub images: BTreeMap<i32, BTreeMap<char, FntCharImage>>,
    /// Palette banks, each holding 256 packed `0xAARRGGBB` colors.
    pub palettes: Vec<[u32; 256]>,
    pub coldepth: Vec<u8>,
}

impl Fnt {
    /// Loads an FNT v1 (`ElecbyteFnt`) binary.
    pub fn load_v1(data: &[u8]) -> Result<Self, FontError> {
        if data.len() < 12 || &data[..12] != b"ElecbyteFnt\0" {
            let head: String = data.iter().take(12).map(|&b| char::from(b)).collect();
            return Err(FontError::InvalidHeader(head));
        }
        let mut r = Reader { data, pos: 12 };
        let ver = r.u16()?;
        let ver2 = r.u16()?;
        let pcx_data_offset = r.u32()?;
        let pcx_data_length = r.u32()?;
        let txt_data_offset = r.u32()?;
        let txt_data_length = r.u32()?;

        let pcx = decode_pcx_image(data, i64::from(pcx_data_offset), pcx_data_length)?;
        let txt_bytes = r.slice(i64::from(txt_data_offset), txt_data_length as usize)?;
        // Latin-1 preserves single-byte M.U.G.E.N characters as codepoints,
        // matching Go's `rune(cap[1][0])`.
        let text: String = txt_bytes.iter().map(|&b| char::from(b)).collect();
        let lines: Vec<String> = text.split('\n').map(|s| s.trim().to_string()).collect();

        let mut fnt = Fnt {
            ver,
            ver2,
            ..Fnt::default()
        };
        let mut glyphs: BTreeMap<char, FntCharImage> = BTreeMap::new();
        let mut mapflg = true;
        let mut defflg = true;
        let mut i = 0usize;

        loop {
            let mut found: Option<String> = None;
            while i < lines.len() {
                let (name, _) = section_name(&lines[i]);
                i += 1;
                if !name.is_empty() {
                    found = Some(name);
                    break;
                }
            }
            let Some(name) = found else { break };
            match name.as_str() {
                "map" if mapflg => {
                    mapflg = false;
                    parse_map(&lines, &mut i, &pcx, &mut glyphs);
                }
                "def" if defflg => {
                    defflg = false;
                    let mut is = IniSection::new();
                    is.parse(&lines, &mut i);
                    fnt.def = FontDef::from_section(&is, 0);
                }
                _ => {}
            }
        }

        // Build the rotated color banks (`f.palettes`).
        let c = (fnt.def.colors.clamp(1, 255) + 15) / 16 * 16;
        let c = c.min(255);
        let banks = 255 / c;
        for bank in 0..banks {
            let mut pal = [0u32; 256];
            let tail = 256 - c;
            pal[..tail as usize].copy_from_slice(&pcx.palette[..tail as usize]);
            let src_start = 256 - c * (bank + 1);
            let src_end = 256 - c * bank;
            pal[tail as usize..]
                .copy_from_slice(&pcx.palette[src_start as usize..src_end as usize]);
            fnt.palettes.push(pal);
        }

        // Crop each glyph out of the PCX bitmap (`copyCharRect`).
        for fci in glyphs.values_mut() {
            let x = usize::from(fci.ofs);
            let sprite_w = usize::from(pcx.width);
            let dw = usize::from(fci.w);
            let h = usize::from(pcx.height);
            let mut px = vec![0u8; dw * h];
            let dw2 = if x + dw > sprite_w {
                sprite_w.saturating_sub(x)
            } else {
                dw
            };
            if dw2 > 0 {
                for row in 0..h {
                    let src = sprite_w * row + x;
                    if src + dw2 <= pcx.pixels.len() {
                        px[dw * row..dw * row + dw2].copy_from_slice(&pcx.pixels[src..src + dw2]);
                    }
                }
            }
            fci.width = fci.w;
            fci.height = pcx.height;
            fci.pixels = px;
        }
        fnt.images.insert(0, glyphs);
        Ok(fnt)
    }

    /// Loads an FNT v2 `.def` text. When `sff_data` is supplied, glyphs and
    /// palettes are loaded from the SFF referenced by `file = ...`.
    pub fn load_v2(text: &str, sff_data: Option<&[u8]>, height: i32) -> Result<Self, FontError> {
        let doc = IniDocument::parse(text);
        let mut fnt = Fnt::default();
        let Some(def_section) = doc.section("def") else {
            return Ok(fnt);
        };
        fnt.def = FontDef::from_section(def_section, height);
        if fnt.def.file.is_empty() || fnt.def.font_type == "truetype" {
            return Ok(fnt);
        }
        let Some(sff_bytes) = sff_data else {
            return Ok(fnt);
        };
        let sff = Sff::open(sff_bytes, SffKind::Font)?;
        let mut pal_default: Option<Vec<u32>> = None;
        for (&(g, n), &idx) in &sff.sprite_table {
            let sprite = &sff.sprites[idx];
            if g != 0 && fnt.def.bank_type != "sprite" {
                continue;
            }
            if pal_default.is_none() && sff.header.version[0] == 1 {
                pal_default = sff
                    .palettes
                    .get(usize::try_from(sprite.palette_index).unwrap_or(0))
                    .cloned();
            }
            let pixels = match &sprite.pixels {
                Pixels::Indexed(px) => px.clone(),
                _ => Vec::new(),
            };
            let glyph = FntCharImage {
                ofs: sprite.axis_x as u16,
                w: sprite.width,
                width: sprite.width,
                height: sprite.height,
                pixels,
            };
            fnt.images
                .entry(i32::from(g))
                .or_default()
                .insert(char::from(n as u8), glyph);
        }

        let num_pals = sff.header.number_of_palettes as usize;
        let mut idef = 0usize;
        for i in 0..num_pals {
            let mut pal = [0u32; 256];
            let colors: Option<&Vec<u32>> = match sff.palette_table.get(&(0, i as u16)) {
                Some(&si) => {
                    if i == 0 {
                        idef = si;
                    }
                    sff.palettes.get(si)
                }
                None => sff.palettes.get(idef),
            };
            if let Some(colors) = colors {
                let len = colors.len().min(256);
                pal[..len].copy_from_slice(&colors[..len]);
                fnt.coldepth
                    .push(match sff.palette_numcols.get(&(0, i as u16)) {
                        Some(256) => 8,
                        Some(32) => 5,
                        _ => 0,
                    });
            } else {
                fnt.coldepth.push(0);
            }
            fnt.palettes.push(pal);
        }
        if fnt.palettes.is_empty() {
            if let Some(default) = pal_default {
                let mut pal = [0u32; 256];
                let len = default.len().min(256);
                pal[..len].copy_from_slice(&default[..len]);
                fnt.palettes.push(pal);
                fnt.coldepth.push(8);
            }
        }
        Ok(fnt)
    }
}

/// Parses the `[Map]` block of an FNT v1 file.
fn parse_map(
    lines: &[String],
    i: &mut usize,
    pcx: &PcxImage,
    glyphs: &mut BTreeMap<char, FntCharImage>,
) {
    let mut ofs: u16 = 0;
    while *i < lines.len() {
        if lines[*i].starts_with('[') {
            break;
        }
        let line = lines[*i].split(';').next().unwrap_or("");
        let toks: Vec<&str> = line.split_whitespace().collect();
        if let Some(first) = toks.first().and_then(|t| parse_char_spec(t)) {
            if let Some(second) = toks.get(1) {
                ofs = atoi(second) as u16;
            }
            let mut fci = FntCharImage {
                ofs,
                w: pcx.width,
                width: pcx.width,
                height: pcx.height,
                pixels: Vec::new(),
            };
            if let Some(third) = toks.get(2) {
                let mut w = atoi(third);
                if w < 0 {
                    ofs = ofs.wrapping_add((i32::from(ofs) - w) as u16);
                    w = -w;
                }
                fci.w = w as u16;
                ofs = ofs.wrapping_add(fci.w.wrapping_sub(pcx.width));
            }
            glyphs.insert(first, fci);
            ofs = ofs.wrapping_add(pcx.width);
        }
        *i += 1;
    }
}

/// Character spec: `0xNN..` hex codepoint or the first byte of the token.
fn parse_char_spec(token: &str) -> Option<char> {
    let b = token.as_bytes();
    if b.len() >= 2 && b[0] == b'0' && (b[1] == b'X' || b[1] == b'x') {
        let mut c: u32 = 0;
        for ch in token[2..].to_lowercase().chars() {
            let digit = match ch {
                '0'..='9' => ch as u32 - '0' as u32,
                'a'..='f' => ch as u32 - 'a' as u32 + 10,
                _ => break,
            };
            c = (c << 4) | digit;
        }
        return char::from_u32(c);
    }
    b.first().copied().map(char::from)
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn slice(&mut self, offset: i64, len: usize) -> Result<&'a [u8], FontError> {
        let start = usize::try_from(offset).map_err(|_| FontError::UnexpectedEof)?;
        let end = start.checked_add(len).ok_or(FontError::UnexpectedEof)?;
        if end > self.data.len() {
            return Err(FontError::UnexpectedEof);
        }
        self.pos = end;
        Ok(&self.data[start..end])
    }

    fn u16(&mut self) -> Result<u16, FontError> {
        let b = self.slice(self.pos as i64, 2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> Result<u32, FontError> {
        let b = self.slice(self.pos as i64, 4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
}
