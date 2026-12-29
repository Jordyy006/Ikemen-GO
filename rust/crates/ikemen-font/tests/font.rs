//! Synthetic FNT v1 fixture and real repo FNT v2 font checks.

use std::fs;

use ikemen_font::{Fnt, FontError};

fn put_u16(buf: &mut [u8], at: usize, v: u16) {
    buf[at..at + 2].copy_from_slice(&v.to_le_bytes());
}

fn put_u32(buf: &mut [u8], at: usize, v: u32) {
    buf[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

/// 4x2 PCX bitmap with 8 pixels + 256-color palette + `[Map]`/`[Def]` text.
fn fnt_v1() -> Vec<u8> {
    let text = "[Map]\nA 0 2\nB\n[Def]\nType = bitmap\nSize = 2, 2\nColors = 32\n";
    let pcx_offset = 32u32; // 12 signature + 2 + 2 + 4*4 header fields
    let pcx_length = 128 + 8 + 768u32;
    let text_offset = pcx_offset + pcx_length;
    let mut buf = vec![0u8; text_offset as usize + text.len()];
    buf[..12].copy_from_slice(b"ElecbyteFnt\0");
    put_u16(&mut buf, 12, 1);
    put_u16(&mut buf, 14, 0);
    put_u32(&mut buf, 16, pcx_offset);
    put_u32(&mut buf, 20, pcx_length);
    put_u32(&mut buf, 24, text_offset);
    put_u32(&mut buf, 28, text.len() as u32);

    let p = pcx_offset as usize;
    put_u16(&mut buf, p, 0); // PCX dummy (low byte is ps)
    buf[p + 2] = 1; // RLE encoding
    buf[p + 3] = 8; // bpp
    put_u16(&mut buf, p + 4, 0); // xmin
    put_u16(&mut buf, p + 6, 0); // ymin
    put_u16(&mut buf, p + 8, 3); // xmax -> width 4
    put_u16(&mut buf, p + 10, 1); // ymax -> height 2
    put_u16(&mut buf, p + 66, 4); // bytes per line
    let pcx_data = p + 128;
    buf[pcx_data..pcx_data + 8].copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
    let pal = pcx_data + 8;
    for i in 0..256usize {
        buf[pal + i * 3] = i as u8;
        buf[pal + i * 3 + 1] = (i * 2) as u8;
        buf[pal + i * 3 + 2] = (i * 3) as u8;
    }
    buf[text_offset as usize..].copy_from_slice(text.as_bytes());
    buf
}

#[test]
fn loads_fnt_v1_map_and_palette_banks() {
    let data = fnt_v1();
    let fnt = Fnt::load_v1(&data).unwrap();
    assert_eq!((fnt.ver, fnt.ver2), (1, 0));
    assert_eq!(fnt.def.font_type, "bitmap");
    assert_eq!(fnt.def.size, [2, 2]);
    assert_eq!(fnt.def.colors, 32);
    assert_eq!(fnt.palettes.len(), 7);

    let glyphs = fnt.images.get(&0).unwrap();
    assert_eq!(glyphs.len(), 2);
    let a = glyphs.get(&'A').unwrap();
    assert_eq!((a.ofs, a.w, a.width, a.height), (0, 2, 2, 2));
    assert_eq!(a.pixels, vec![1, 2, 5, 6]);
    let b = glyphs.get(&'B').unwrap();
    assert_eq!((b.ofs, b.w), (2, 4));
    assert_eq!(b.pixels, vec![3, 4, 0, 0, 7, 8, 0, 0]);

    assert_eq!(fnt.palettes[0][0], 0);
    assert_eq!(fnt.palettes[0][1], 0xff03_0201);
    // Bank 0 rotates the last `c` colors into the tail (index 224..256).
    assert_eq!(fnt.palettes[0][224], 0xffa0_c0e0); // i=224: r=224,g=192,b=160
}

#[test]
fn rejects_bad_fnt_header() {
    assert_eq!(
        Fnt::load_v1(&[0u8; 64]).err(),
        Some(FontError::InvalidHeader("\0\0\0\0\0\0\0\0\0\0\0\0".into()))
    );
}

#[test]
fn loads_repo_fnt_v2_with_sff_glyphs() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../font/");
    let def_text = fs::read_to_string(format!("{dir}default-3x5.def")).unwrap();
    let sff_data = fs::read(format!("{dir}default-3x5.sff")).unwrap();
    let fnt = Fnt::load_v2(&def_text, Some(&sff_data), 0).unwrap();
    assert_eq!(fnt.def.font_type, "bitmap");
    assert_eq!(fnt.def.size, [3, 6]);
    assert_eq!(fnt.def.spacing, [1, 0]);
    assert_eq!(fnt.def.offset, [0, -1]);
    assert!(!fnt.images.is_empty());
    assert!(fnt.images.get(&0).unwrap().contains_key(&'A'));
    assert!(!fnt.palettes.is_empty());
}
