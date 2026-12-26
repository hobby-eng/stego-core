//! Files cut short, with bits flipped or with bytes where none belong: each gets an answer, and a
//! refusal names what is wrong.

use super::cameras::sector_photo_with;
use super::files::{EOI, exif_body, primary_end, restart_table, with_segment, written};
use super::photos::{TestRandom, photo_bytes};
use super::{rest_kept, scan_start, strict, strictly_written, with_extra_image};
use jpeg_encoder::{ColorType, Encoder};
use stego_core::{Cover, Damage, Notice, StegoError};

#[test]
fn bytes_after_the_padding_are_kept_and_a_damaged_image_is_named() {
    let main = photo_bytes(320, 240, 47, 0);
    let end = primary_end(&main);
    let before_end = |extra: &[u8]| {
        let mut bytes = main[..end - 2].to_vec();
        bytes.extend(extra);
        bytes.extend(&main[end - 2..]);
        bytes
    };
    // A whole byte of one-bits after the last block, stuffed, as a Kodak LS743 writes it: written
    // back with the length kept, since one file cannot show whether its count follows the end.
    let kodak = before_end(&[0xFF, 0x00]);
    assert_eq!(
        Cover::new(kodak.clone()).unwrap().writable(),
        Err(StegoError::Layout)
    );
    let new = written(kodak.clone());
    assert_eq!(new.len(), kodak.len());
    let new_end = primary_end(&new);
    assert_eq!(&new[new_end - 4..new_end], &[0xFF, 0x00, 0xFF, 0xD9]);
    let cover = Cover::new(kodak.clone()).unwrap();
    assert!(cover.notices(&strict()).contains(&Notice::SameLength));
    assert_eq!(strictly_written(&cover).len(), kodak.len());
    // With restart intervals the pad byte comes before the marker after the short last interval,
    // through the exact-length fix too.
    let short = photo_bytes(320, 240, 46, 7);
    let short_end = primary_end(&short);
    let mut both = short[..short_end - 2].to_vec();
    both.extend([0xFF, 0x00, 0xFF, 0xD3]);
    both.extend(&short[short_end - 2..]);
    let new = written(both.clone());
    assert_eq!(new.len(), both.len());
    let new_end = primary_end(&new);
    assert_eq!(
        &new[new_end - 6..new_end],
        &[0xFF, 0x00, 0xFF, 0xD3, 0xFF, 0xD9]
    );
    // Before a marker in the middle too, as a Galaxy S24 writes it after every eighth interval;
    // there any other byte is left over.
    let first_marker = (scan_start(&short)..)
        .find(|&at| short[at] == 0xFF && short[at + 1] == 0xD0)
        .unwrap();
    let middle = |extra: &[u8]| {
        let mut bytes = short[..first_marker].to_vec();
        bytes.extend(extra);
        bytes.extend(&short[first_marker..]);
        bytes
    };
    let galaxy = middle(&[0xFF, 0x00]);
    let new = written(galaxy.clone());
    assert_eq!(new.len(), galaxy.len());
    let marker = (scan_start(&new)..)
        .find(|&at| new[at] == 0xFF && new[at + 1] == 0xD0)
        .unwrap();
    assert_eq!(&new[marker - 2..marker], &[0xFF, 0x00]);
    assert!(
        !Cover::new(galaxy)
            .unwrap()
            .notices(&strict())
            .contains(&Notice::KeptAsFound)
    );
    assert_eq!(
        Cover::new(middle(&[0x12])).err(),
        Some(StegoError::Damaged(Damage::LeftOver))
    );
    // Anything else after the last block is kept as found, whatever its length: one byte (old
    // Samsung phones with a Telechips processor), a log of the camera's (those of 2009 to 2011),
    // bytes that look like restart markers, whole intervals too many.
    let mut log = b"DEBUGINFALAWBLOG".to_vec();
    log.extend((0..200_000_u32).flat_map(|i| [(i % 251) as u8, 0]));
    log.extend([0xFF, 0x00, 0xFF, 0xD5, 0x12, 0xFF, 0xD5]);
    for rest in [&[0x01][..], &[0, 0], &[0x12, 0xFF, 0x00], &log] {
        rest_kept(&before_end(rest), rest);
    }
    let mut more = short[..short_end - 2].to_vec();
    more.extend([0xFF, 0xD3, 0x12, 0x34, 0xFF, 0xD4, 0x56]);
    more.extend(&short[short_end - 2..]);
    rest_kept(&more, &[0xFF, 0xD3, 0x12, 0x34, 0xFF, 0xD4, 0x56]);
    // Coded data cut short before the end marker, and a file cut inside its coded data.
    let mut cut = main[..end - 66].to_vec();
    if cut.last() == Some(&0xFF) {
        cut.pop();
    }
    cut.extend(EOI);
    assert_eq!(
        Cover::new(cut).err(),
        Some(StegoError::Damaged(Damage::CutShort))
    );
    assert_eq!(
        Cover::new(main[..end - 66].to_vec()).err(),
        Some(StegoError::Damaged(Damage::CutShort))
    );
}

#[test]
fn every_97th_cut_and_400_flipped_bits_of_a_file_get_an_answer() {
    // EXIF, an MPF index with an extra image and a Samsung trailer. Only that the reader ends
    // without a panic is checked here, not what it answers.
    let (with_extra, _) = with_extra_image();
    let mut bytes = with_segment(&with_extra, 0xE1, &exif_body("samsung", "SM-S948B"));
    bytes.extend(b"\x01\x0a\0\0\x0e\0\0\0Image_UTC_Data1660424921000SEFH\x6a\0\0\0");
    let lengths: Vec<usize> = (0..bytes.len())
        .step_by(97)
        .chain([bytes.len() - 1])
        .collect();
    for length in lengths {
        let _ = Cover::new(bytes[..length].to_vec());
    }
    let mut noise = TestRandom(51);
    for _ in 0..400 {
        let mut damaged = bytes.clone();
        let mut pick = [0_u8; 8];
        stego_core::Random::fill(&mut noise, &mut pick).unwrap();
        let at = (u64::from_le_bytes(pick) % damaged.len() as u64) as usize;
        damaged[at] ^= 1 << (pick[0] % 8);
        let _ = Cover::new(damaged);
    }
}

/// What each kind of damage is called, at places chosen in a file of known layout.
#[test]
fn a_damaged_file_is_refused_by_what_is_wrong_with_it() {
    let main = photo_bytes(320, 240, 54, 0);
    let scan = main.windows(2).position(|two| two == [0xFF, 0xDA]).unwrap();
    let data = scan + 2 + usize::from(u16::from_be_bytes([main[scan + 2], main[scan + 3]]));
    let error = |bytes: Vec<u8>| Cover::new(bytes).err();
    assert_eq!(error(main.clone()), None);
    // No JPEG at all, and one that ends inside its header.
    for bytes in [
        &[][..],
        b"GIF89a",
        &main[..1],
        &main[..scan],
        &main[..scan + 4],
    ] {
        assert_eq!(
            error(bytes.to_vec()),
            Some(StegoError::Jpeg),
            "{}",
            bytes.len()
        );
    }
    // One that ends inside its image.
    for length in [data + 1, main.len() / 2, main.len() - 40] {
        let cut = error(main[..length].to_vec());
        assert_eq!(cut, Some(StegoError::Damaged(Damage::CutShort)), "{length}");
    }
    // A run of set bits, which T.81 leaves to no code (C.2), in the middle of the image.
    let mut corrupt = main.clone();
    let middle = usize::midpoint(data, main.len());
    corrupt.splice(middle..middle + 8, [0xFF, 0, 0xFF, 0, 0xFF, 0, 0xFF, 0]);
    assert_eq!(error(corrupt), Some(StegoError::Damaged(Damage::Corrupt)));
    // A byte that is no padding between an interval's last block and the marker after it. After
    // the image's last block any bytes are kept as found.
    let intervals = photo_bytes(320, 240, 54, 10);
    let marker = intervals
        .windows(2)
        .position(|two| two == [0xFF, 0xD0])
        .unwrap();
    let stray = [&intervals[..marker], &[0x12], &intervals[marker..]].concat();
    assert_eq!(error(stray), Some(StegoError::Damaged(Damage::LeftOver)));
    let end = main.len() - 2;
    let after = [&main[..end], &[0x12], &main[end..]].concat();
    assert_eq!(error(after), None);
}

#[test]
fn a_scan_that_does_not_code_back_is_reported_so_even_where_writing_stops() {
    // A flat 8 × 8 grey photo codes its one block as DC 0 and an end of block. The same block
    // with a run of sixteen zeros before the end, as old Samsung phones write a few blocks
    // (J14), comes back, and so does padding of a one-bit and a zero-bit, as a Panasonic TS7
    // leaves it (J15). Four runs of sixteen zeros and no end of block decode alike, but no
    // encoder seen writes them, so they cannot come back byte for byte.
    let mut grey = Vec::new();
    Encoder::new(&mut grey, 90)
        .encode(&[128; 64], 8, 8, ColorType::Luma)
        .unwrap();
    let end = primary_end(&grey);
    assert_eq!(
        grey[end - 3],
        0x2B,
        "DC 0 (00), end of block (1010), one-bits"
    );
    let zrl = [&grey[..end - 3], &[0x3F, 0xCD, 0x7F][..], &grey[end - 2..]].concat();
    assert!(Cover::new(zrl).is_ok());
    let mut mixed = grey.clone();
    mixed[end - 3] = 0x2A;
    assert!(Cover::new(mixed).is_ok());
    // DC 0, four ZRLs (11111111001), one-bits; the fourth byte stuffed.
    let coded = [0x3F, 0xCF, 0xF9, 0xFF, 0x00, 0x3F, 0xE7];
    let longer = [&grey[..end - 3], &coded[..], &grey[end - 2..]].concat();
    assert!(Cover::new(longer.clone()).is_err_and(|e| e == StegoError::NotReproducible));
    // In a layout that stops writing, the scan is still what is reported (the preview smaller
    // than half the photo, as a camera's is).
    let (mut bytes, _, _) = sector_photo_with(&longer, &photo_bytes(4, 4, 48, 0));
    *bytes.last_mut().unwrap() = 0x5A;
    assert!(Cover::new(bytes).is_err_and(|e| e == StegoError::NotReproducible));
    // So it is beside an untrue table of restart places.
    let untrue = with_segment(&longer, 0xEA, &restart_table(&[1]));
    assert!(Cover::new(untrue).is_err_and(|e| e == StegoError::NotReproducible));
}
