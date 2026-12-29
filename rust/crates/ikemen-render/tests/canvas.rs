use ikemen_air::AnimationTable;
use ikemen_render::Canvas;
use ikemen_sff::{Sff, SffKind};

fn put_u16(buf: &mut [u8], at: usize, v: u16) {
    buf[at..at + 2].copy_from_slice(&v.to_le_bytes());
}

fn put_u32(buf: &mut [u8], at: usize, v: u32) {
    buf[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

/// 2x2 indexed SFF v2 sprite: pixel indices [0, 1, 1, 0], palette[1] = [100,50,25,255].
fn tiny_sff() -> Vec<u8> {
    let mut buf = vec![0u8; 128];
    buf[..12].copy_from_slice(b"ElecbyteSpr\0");
    buf[12..16].copy_from_slice(&[0, 0, 0, 2]);
    put_u32(&mut buf, 36, 64); // first sprite header
    put_u32(&mut buf, 40, 1); // number of sprites
    put_u32(&mut buf, 44, 92); // first palette header
    put_u32(&mut buf, 48, 1); // number of palettes

    let sh = 64usize;
    put_u16(&mut buf, sh + 4, 2);
    put_u16(&mut buf, sh + 6, 2);
    buf[sh + 15] = 8; // coldepth, format 0
    put_u32(&mut buf, sh + 16, 124);
    put_u32(&mut buf, sh + 20, 4);

    let ph = 92usize;
    put_u16(&mut buf, ph, 1);
    put_u16(&mut buf, ph + 2, 1);
    put_u16(&mut buf, ph + 4, 16);
    put_u32(&mut buf, ph + 8, 108);
    put_u32(&mut buf, ph + 12, 16);
    // color 0 transparent, color 1 opaque (verlo2 == 0 forces alpha)
    buf[108 + 4..108 + 8].copy_from_slice(&[100, 50, 25, 255]);
    buf[124..128].copy_from_slice(&[0, 1, 1, 0]);
    buf
}

fn air() -> AnimationTable {
    let text = "[Begin Action 1]\n0,0, 2, 3, 4\n";
    let (table, warnings) = AnimationTable::from_text("t.air", text, false);
    assert!(warnings.is_empty());
    table
}

#[test]
fn draw_sprite_places_pixels_around_the_axis() {
    let sff = Sff::open(&tiny_sff(), SffKind::Other).unwrap();
    let spr = sff.sprite(0, 0).unwrap();
    let mut canvas = Canvas::new(32, 32);
    canvas.clear([255, 255, 255, 255]);
    assert!(canvas.draw_sprite(&sff, spr, 10, 10, false));
    assert_eq!(canvas.pixel(10, 10), [255, 255, 255, 255]); // alpha 0 pixel skipped
    assert_eq!(canvas.pixel(11, 10), [100, 50, 25, 255]);
    assert_eq!(canvas.pixel(10, 11), [100, 50, 25, 255]);
    assert_eq!(canvas.pixel(11, 11), [255, 255, 255, 255]);
}

#[test]
fn flip_mirrors_the_sprite() {
    let sff = Sff::open(&tiny_sff(), SffKind::Other).unwrap();
    let spr = sff.sprite(0, 0).unwrap();
    let mut canvas = Canvas::new(32, 32);
    canvas.clear([0, 0, 0, 255]);
    assert!(canvas.draw_sprite(&sff, spr, 10, 10, true));
    assert_eq!(canvas.pixel(8, 10), [100, 50, 25, 255]);
    assert_eq!(canvas.pixel(9, 10), [0, 0, 0, 255]);
}

#[test]
fn draw_anim_frame_applies_frame_offsets() {
    let sff = Sff::open(&tiny_sff(), SffKind::Other).unwrap();
    let anims = air();
    let mut canvas = Canvas::new(64, 64);
    canvas.clear([0, 0, 0, 255]);
    // Axis at (20+2, 20+3) = (22, 23) -> colored pixels at (23,23) and (22,24).
    assert!(canvas.draw_anim_frame(&sff, &anims, 1, 0, 20, 20, false));
    assert_eq!(canvas.pixel(23, 23), [100, 50, 25, 255]);
    assert_eq!(canvas.pixel(22, 24), [100, 50, 25, 255]);
    // Frame ends at time 4: the animation loops on itself here, still drawn.
    assert!(canvas.draw_anim_frame(&sff, &anims, 1, 4, 20, 20, false));
}
