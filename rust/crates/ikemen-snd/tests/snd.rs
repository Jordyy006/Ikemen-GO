use ikemen_snd::{Snd, SndError};

fn put_u32(buf: &mut [u8], at: usize, v: u32) {
    buf[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

fn put_u16(buf: &mut [u8], at: usize, v: u16) {
    buf[at..at + 2].copy_from_slice(&v.to_le_bytes());
}

#[test]
fn rejects_bad_header() {
    assert_eq!(Snd::open(&[0u8; 64]).err(), Some(SndError::InvalidHeader));
}

#[test]
fn reads_one_sound_entry() {
    // 24-byte header, 16-byte sub-header, 128 bytes of sound payload.
    let mut buf = vec![0u8; 24 + 16 + 128];
    buf[..12].copy_from_slice(b"ElecbyteSnd\0");
    put_u16(&mut buf, 12, 1);
    put_u16(&mut buf, 14, 0);
    put_u32(&mut buf, 16, 1); // number of sounds
    put_u32(&mut buf, 20, 24); // first sub-header
    put_u32(&mut buf, 24, 0); // next
    put_u32(&mut buf, 28, 128); // sub-file length
    put_u32(&mut buf, 32, 0); // group
    put_u32(&mut buf, 36, 1); // number
    for (i, b) in buf[40..].iter_mut().enumerate() {
        *b = i as u8;
    }
    let snd = Snd::open(&buf).unwrap();
    assert_eq!((snd.version, snd.version2), (1, 0));
    assert_eq!(snd.sounds.len(), 1);
    let s = snd.get(0, 1).unwrap();
    assert_eq!(s.data.len(), 128);
    assert_eq!(s.data[0], 0);
    assert!(snd.get(0, 2).is_none());
}

#[test]
fn skips_short_and_negative_key_entries() {
    let mut buf = vec![0u8; 24 + 16 + 128];
    buf[..12].copy_from_slice(b"ElecbyteSnd\0");
    put_u16(&mut buf, 12, 1);
    put_u32(&mut buf, 16, 2);
    put_u32(&mut buf, 20, 24);
    // Entry 0: key (-1, 0) is filtered by LoadSnd's keepItem.
    put_u32(&mut buf, 24, 24 + 16);
    put_u32(&mut buf, 28, 128);
    put_u32(&mut buf, 32, 0xffff_ffff);
    put_u32(&mut buf, 36, 0);
    // Entry 1: too small (127 bytes) -> skipped by readSound.
    put_u32(&mut buf, 40, 0);
    put_u32(&mut buf, 44, 127);
    put_u32(&mut buf, 48, 0);
    put_u32(&mut buf, 52, 2);
    let snd = Snd::open(&buf).unwrap();
    assert!(snd.sounds.is_empty());
}
