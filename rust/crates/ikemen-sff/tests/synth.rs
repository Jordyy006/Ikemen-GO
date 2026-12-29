//! Synthetic SFF files built from the byte layout documented in `src/image.go`.

use ikemen_sff::{Pixels, Sff, SffError, SffKind};

fn put_u16(buf: &mut [u8], at: usize, v: u16) {
    buf[at..at + 2].copy_from_slice(&v.to_le_bytes());
}

fn put_u32(buf: &mut [u8], at: usize, v: u32) {
    buf[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

fn put_i16(buf: &mut [u8], at: usize, v: i16) {
    buf[at..at + 2].copy_from_slice(&v.to_le_bytes());
}

/// A 2x2 SFFv1 sprite with a solid PCX-RLE stream and an inline palette.
fn sff_v1(ps: u8, group: u16, number: u16, pixels: [u8; 4], next_header: u32) -> Vec<u8> {
    let datasize: u32 = 128 + 4 + 1 + 768;
    let mut buf = vec![0u8; 32 + 32 + datasize as usize];
    buf[..12].copy_from_slice(b"ElecbyteSpr\0");
    // File order: verlo3, verlo2, verlo1, verhi -> Version = [1, 1, 0, 0].
    buf[12..16].copy_from_slice(&[0, 0, 1, 1]);
    put_u32(&mut buf, 20, 1); // number of sprites
    put_u32(&mut buf, 24, 32); // first sprite header

    let sh = 32usize;
    put_u32(&mut buf, sh, next_header);
    put_u32(&mut buf, sh + 4, datasize);
    put_i16(&mut buf, sh + 8, -5);
    put_i16(&mut buf, sh + 10, 7);
    put_u16(&mut buf, sh + 12, group);
    put_u16(&mut buf, sh + 14, number);

    let off = sh + 32;
    put_u16(&mut buf, off, u16::from(ps)); // ps is the low byte of the PCX dummy u16
    buf[off + 2] = 1; // encoding = RLE
    buf[off + 3] = 8; // bpp
    put_u16(&mut buf, off + 4, 0); // xmin
    put_u16(&mut buf, off + 6, 0); // ymin
    put_u16(&mut buf, off + 8, 1); // xmax
    put_u16(&mut buf, off + 10, 1); // ymax
    let pcx_start = off + 128;
    put_u16(&mut buf, off + 66, 2); // bytes per line
    buf[pcx_start..pcx_start + 4].copy_from_slice(&pixels);
    // 0x0C marker + 768-byte palette at the end of the block.
    let marker = pcx_start + 4;
    buf[marker] = 0x0c;
    for i in 0..256usize {
        buf[marker + 1 + i * 3] = i as u8;
        buf[marker + 1 + i * 3 + 1] = (i * 2) as u8;
        buf[marker + 1 + i * 3 + 2] = (i * 3) as u8;
    }
    buf
}

#[test]
fn sff_v1_reads_header_axes_and_pixels() {
    let data = sff_v1(0, 1, 2, [1, 2, 3, 4], 0);
    let sff = Sff::open(&data, SffKind::Other).unwrap();
    assert_eq!(sff.header.version, [1, 1, 0, 0]);
    assert_eq!(sff.header.number_of_sprites, 1);
    let spr = sff.sprite(1, 2).unwrap();
    assert_eq!((spr.width, spr.height), (2, 2));
    assert_eq!((spr.axis_x, spr.axis_y), (-5, 7));
    assert_eq!(spr.pixels, Pixels::Indexed(vec![1, 2, 3, 4]));
    assert_eq!(spr.palette_index, 0);
    assert_eq!(sff.palettes.len(), 1);
    assert_eq!(sff.palettes[0][0], 0x0000_0000);
    assert_eq!(sff.palettes[0][1], 0xff03_0201);
}

#[test]
fn sff_v1_char_legacy_palette_path_matches() {
    let data = sff_v1(0, 0, 0, [4, 3, 2, 1], 0);
    let sff = Sff::open(&data, SffKind::Char).unwrap();
    let spr = sff.sprite(0, 0).unwrap();
    assert_eq!(spr.pixels, Pixels::Indexed(vec![4, 3, 2, 1]));
    assert_eq!(sff.palettes[0][1], 0xff03_0201);
}

#[test]
fn sff_v1_shared_palette_reuses_previous_index() {
    // Two sprites: the second sets ps != 0 and reuses the first palette.
    let first = sff_v1(0, 1, 1, [1, 1, 1, 1], 0);
    let first_len = first.len() as u32;
    // next header offset points at shofs + 32 + 128 + 4 + 1 + 768 = 64 + 901 = 965
    // Layout: sprite0 header at 32, data at 64; sprite1 header right after, so
    // hand-build both blocks.
    let mut buf = vec![0u8; first_len as usize];
    buf.copy_from_slice(&first);
    let datasize: u32 = 128 + 4 + 1 + 768;
    let sh0 = 32usize;
    let data0 = 64usize;
    let sh1 = data0 + datasize as usize;
    // Patch sprite0's next offset so the loader finds sprite1.
    put_u32(&mut buf, sh0, sh1 as u32);
    put_u32(&mut buf, 20, 2); // two sprites
                              // Append sprite1: shared palette (ps = 1), 2x2 black pixels, no own palette.
    let block: Vec<u8> = {
        let mut b = vec![0u8; 32 + datasize as usize];
        put_u32(&mut b, 0, 0); // next
        put_u32(&mut b, 4, datasize);
        put_i16(&mut b, 8, 0);
        put_i16(&mut b, 10, 0);
        put_u16(&mut b, 12, 2);
        put_u16(&mut b, 14, 2);
        let off = 32;
        put_u16(&mut b, off, 1); // ps != 0 as the low byte of the PCX dummy
        b[off + 2] = 1;
        b[off + 3] = 8;
        put_u16(&mut b, off + 8, 1);
        put_u16(&mut b, off + 10, 1);
        put_u16(&mut b, off + 66, 2);
        let pcx_start = off + 128;
        b[pcx_start..pcx_start + 4].copy_from_slice(&[9, 8, 7, 6]);
        b
    };
    buf.extend_from_slice(&block);
    let sff = Sff::open(&buf, SffKind::Other).unwrap();
    assert_eq!(sff.sprites.len(), 2);
    assert_eq!(sff.sprites[1].palette_index, sff.sprites[0].palette_index);
    assert_eq!(sff.palettes.len(), 1);
    assert_eq!(sff.sprites[1].pixels, Pixels::Indexed(vec![9, 8, 7, 6]));
}

/// 2x2 SFFv2 file: 1 palette (4 RGBA colors) and one raw 8-bit sprite.
fn sff_v2(
    format: u8,
    coldepth: u8,
    pixel_data: &[u8],
    sprite_ofs: u32,
    sprite_size: u32,
) -> Vec<u8> {
    let mut buf = vec![0u8; 0];
    let palette_ofs = 108usize;
    let sprite_data_ofs = palette_ofs + 16;
    let total = sprite_data_ofs + pixel_data.len() + 64;
    buf.resize(total, 0);
    buf[..12].copy_from_slice(b"ElecbyteSpr\0");
    // verlo3, verlo2, verlo1, verhi -> Version = [2, 0, 0, 0]; verlo2 == 0.
    buf[12..16].copy_from_slice(&[0, 0, 0, 2]);
    put_u32(&mut buf, 36, 64); // first sprite header
    put_u32(&mut buf, 40, 1); // number of sprites
    put_u32(&mut buf, 44, 92); // first palette header
    put_u32(&mut buf, 48, 1); // number of palettes

    let sh = 64usize;
    put_u16(&mut buf, sh, 0); // group
    put_u16(&mut buf, sh + 2, 0); // number
    put_u16(&mut buf, sh + 4, 2); // width
    put_u16(&mut buf, sh + 6, 2); // height
    put_i16(&mut buf, sh + 8, 3);
    put_i16(&mut buf, sh + 10, -4);
    put_u16(&mut buf, sh + 12, 0); // link
    buf[sh + 14] = format;
    buf[sh + 15] = coldepth;
    put_u32(&mut buf, sh + 16, sprite_ofs);
    put_u32(&mut buf, sh + 20, sprite_size);
    put_u16(&mut buf, sh + 24, 0); // palette index
    put_u16(&mut buf, sh + 26, 0); // flags

    let ph = 92usize;
    put_u16(&mut buf, ph, 1);
    put_u16(&mut buf, ph + 2, 1);
    put_u16(&mut buf, ph + 4, 256); // numcols
    put_u16(&mut buf, ph + 6, 0);
    put_u32(&mut buf, ph + 8, 108);
    put_u32(&mut buf, ph + 12, 16); // 4 colors

    let cols: [[u8; 4]; 4] = [
        [10, 20, 30, 255],
        [100, 50, 25, 255],
        [1, 2, 3, 4],
        [9, 8, 7, 6],
    ];
    for (i, c) in cols.iter().enumerate() {
        buf[palette_ofs + i * 4..palette_ofs + i * 4 + 4].copy_from_slice(c);
    }

    let _ = sprite_data_ofs;
    let data_at = sprite_ofs as usize;
    if data_at + pixel_data.len() <= buf.len() {
        buf[data_at..data_at + pixel_data.len()].copy_from_slice(pixel_data);
    }
    buf
}

#[test]
fn sff_v2_reads_palette_and_raw_indexed_sprite() {
    let data = sff_v2(0, 8, &[0, 1, 2, 3], 124, 4);
    let sff = Sff::open(&data, SffKind::Other).unwrap();
    assert_eq!(sff.header.version, [2, 0, 0, 0]);
    assert_eq!(sff.palettes.len(), 1);
    assert_eq!(sff.palettes[0].len(), 16);
    assert_eq!(sff.palette_table.get(&(1, 1)), Some(&0));
    assert_eq!(sff.palette_numcols.get(&(1, 1)), Some(&256));
    // verlo2 == 0 forces alpha: index 0 transparent, the rest opaque.
    assert_eq!(sff.palettes[0][0], 0x001e_140a);
    assert_eq!(sff.palettes[0][1], 0xff19_3264);
    let spr = sff.sprite(0, 0).unwrap();
    assert_eq!(spr.pixels, Pixels::Indexed(vec![0, 1, 2, 3]));
    assert_eq!((spr.axis_x, spr.axis_y), (3, -4));
    let rgba = sff.sprite_rgba(spr).unwrap();
    assert_eq!(
        rgba,
        vec![
            10, 20, 30, 0, // index 0 -> alpha 0
            100, 50, 25, 255, 1, 2, 3, 255, 9, 8, 7, 255,
        ]
    );
}

#[test]
fn sff_v2_rle8_decodes_repeated_runs() {
    // Format 2 payload: 4 bytes prefix + RLE8 stream [0x44, 0x07] = four 0x07.
    let data = sff_v2(2, 8, &[0, 0, 0, 0, 0x44, 0x07], 124, 6);
    let sff = Sff::open(&data, SffKind::Other).unwrap();
    let spr = sff.sprite(0, 0).unwrap();
    assert_eq!(spr.pixels, Pixels::Indexed(vec![7, 7, 7, 7]));
}

#[test]
fn sff_v2_link_sprite_shares_source_pixels() {
    // Two sprites: header table starts at 64, second header at 92, palette at 120,
    // palette data at 136, first sprite data at 152.
    let mut buf = vec![0u8; 160];
    buf[..12].copy_from_slice(b"ElecbyteSpr\0");
    buf[12..16].copy_from_slice(&[0, 0, 0, 2]);
    put_u32(&mut buf, 36, 64);
    put_u32(&mut buf, 40, 2);
    put_u32(&mut buf, 44, 120);
    put_u32(&mut buf, 48, 1);

    // sprite 0
    let sh = 64usize;
    put_u16(&mut buf, sh + 2, 5); // number 5
    put_u16(&mut buf, sh + 4, 2);
    put_u16(&mut buf, sh + 6, 2);
    buf[sh + 15] = 8; // coldepth 8, format 0 (raw indexed)
    put_u32(&mut buf, sh + 16, 152);
    put_u32(&mut buf, sh + 20, 4);
    // sprite 1 (linked to 0, size 0)
    let sh2 = 92usize;
    put_u16(&mut buf, sh2 + 2, 6);
    put_u16(&mut buf, sh2 + 12, 0); // link index 0
    put_u16(&mut buf, sh2 + 24, 0);

    let ph = 120usize;
    put_u16(&mut buf, ph, 1);
    put_u16(&mut buf, ph + 2, 1);
    put_u16(&mut buf, ph + 4, 16);
    put_u32(&mut buf, ph + 8, 136);
    put_u32(&mut buf, ph + 12, 16);
    for i in 0..4usize {
        buf[136 + i * 4] = i as u8;
        buf[136 + i * 4 + 3] = 255;
    }
    buf[152..156].copy_from_slice(&[3, 2, 1, 0]);

    let sff = Sff::open(&buf, SffKind::Other).unwrap();
    let linked = sff.sprite(0, 6).unwrap();
    assert_eq!(linked.pixels, Pixels::Indexed(vec![3, 2, 1, 0]));
    assert_eq!((linked.width, linked.height), (2, 2));
}

#[test]
fn rejects_bad_signature_and_version() {
    let mut data = vec![0u8; 64];
    assert_eq!(
        Sff::open(&data, SffKind::Other).err(),
        Some(SffError::InvalidHeader)
    );
    data[..12].copy_from_slice(b"ElecbyteSpr\0");
    data[15] = 9; // verhi = 9
    assert_eq!(
        Sff::open(&data, SffKind::Other).err(),
        Some(SffError::UnrecognizedVersion)
    );
}
