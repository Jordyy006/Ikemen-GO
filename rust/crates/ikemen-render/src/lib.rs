//! Software frame rendering for the Rust Ikemen port: an RGBA canvas, sprite
//! blitting from SFF sprites and AIR animation frames, and PNG export.
//!
//! The D3D11 backend of `replay-v100` (`render_d3d11_windows.go`) is meant to
//! present the same canvas content; this crate is the CPU reference path that
//! can be tested headless in CI.

use std::fs;
use std::io::BufWriter;

use ikemen_air::{frame_at, AnimationTable};
use ikemen_sff::{Pixels, Sff, Sprite};

/// RGBA8 software framebuffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Canvas {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Canvas {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            rgba: vec![0u8; width as usize * height as usize * 4],
        }
    }

    pub fn clear(&mut self, color: [u8; 4]) {
        for px in self.rgba.chunks_exact_mut(4) {
            px.copy_from_slice(&color);
        }
    }

    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        if x >= self.width || y >= self.height {
            return [0; 4];
        }
        let i = (y as usize * self.width as usize + x as usize) * 4;
        [
            self.rgba[i],
            self.rgba[i + 1],
            self.rgba[i + 2],
            self.rgba[i + 3],
        ]
    }

    /// Alpha-blends `src` onto the canvas at `(x, y)` (source-over, opaque
    /// background model: canvas alpha stays 255).
    fn put(&mut self, x: i32, y: i32, src: [u8; 4]) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }
        if src[3] == 0 {
            return;
        }
        let idx = (y as usize * self.width as usize + x as usize) * 4;
        let dst = &mut self.rgba[idx..idx + 4];
        if src[3] == 255 {
            dst.copy_from_slice(&src);
            return;
        }
        let sa = u32::from(src[3]);
        let inv = 255 - sa;
        for i in 0..3 {
            let s = u32::from(src[i]);
            let d = u32::from(dst[i]);
            dst[i] = ((s * sa + d * inv + 127) / 255) as u8;
        }
        dst[3] = 255;
    }

    /// Draws a sprite with its axis (`axis_x`, `axis_y`) placed at `(x, y)`.
    /// Returns `true` when pixel data existed and was drawn.
    pub fn draw_sprite(
        &mut self,
        sff: &Sff,
        sprite: &Sprite,
        x: i32,
        y: i32,
        flip_x: bool,
    ) -> bool {
        let w = i32::from(sprite.width);
        let h = i32::from(sprite.height);
        if w == 0 || h == 0 {
            return false;
        }
        let axis_x = i32::from(sprite.axis_x);
        let left = if flip_x { x - (w - axis_x) } else { x - axis_x };
        let top = y - i32::from(sprite.axis_y);

        match &sprite.pixels {
            Pixels::Empty => false,
            Pixels::Indexed(px) => {
                let Ok(pi) = usize::try_from(sprite.palette_index) else {
                    return false;
                };
                let Some(pal) = sff.palettes.get(pi) else {
                    return false;
                };
                for sy in 0..h {
                    for sx in 0..w {
                        let Some(&idx) = px.get((sy * w + sx) as usize) else {
                            continue;
                        };
                        let c = pal.get(usize::from(idx)).copied().unwrap_or(0);
                        let color = [c as u8, (c >> 8) as u8, (c >> 16) as u8, (c >> 24) as u8];
                        let dx = if flip_x { w - 1 - sx } else { sx };
                        self.put(left + dx, top + sy, color);
                    }
                }
                true
            }
            Pixels::Rgba(px) => {
                for sy in 0..h {
                    for sx in 0..w {
                        let i = (sy * w + sx) as usize * 4;
                        if i + 3 >= px.len() {
                            continue;
                        }
                        let color = [px[i], px[i + 1], px[i + 2], px[i + 3]];
                        let dx = if flip_x { w - 1 - sx } else { sx };
                        self.put(left + dx, top + sy, color);
                    }
                }
                true
            }
        }
    }

    /// Draws the frame of `anim_no` active at `time` at `(x, y)`, applying the
    /// frame offsets and horizontal flip flag; `flip_x` mirrors the character.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_anim_frame(
        &mut self,
        sff: &Sff,
        anims: &AnimationTable,
        anim_no: i32,
        time: i32,
        x: i32,
        y: i32,
        flip_x: bool,
    ) -> bool {
        let Some(anim) = anims.get(anim_no) else {
            return false;
        };
        let Some(frame) = frame_at(anim, time) else {
            return false;
        };
        let Ok(group) = u16::try_from(frame.group) else {
            return false;
        };
        let Ok(number) = u16::try_from(frame.number) else {
            return false;
        };
        let Some(sprite) = sff.sprite(group, number) else {
            return false;
        };
        let flip = flip_x != (frame.hscale < 0);
        self.draw_sprite(sff, sprite, x + frame.xoffset, y + frame.yoffset, flip)
    }

    /// Writes the canvas as an 8-bit RGBA PNG.
    pub fn save_png(&self, path: &str) -> Result<(), String> {
        let file = fs::File::create(path).map_err(|e| format!("cannot create {path}: {e}"))?;
        let writer = BufWriter::new(file);
        let mut encoder = png::Encoder::new(writer, self.width, self.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut png_writer = encoder
            .write_header()
            .map_err(|e| format!("png header: {e}"))?;
        png_writer
            .write_image_data(&self.rgba)
            .map_err(|e| format!("png data: {e}"))?;
        Ok(())
    }
}
