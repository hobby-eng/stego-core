//! Layouts of particular cameras: aligned previews and whole sectors, the memory a camera leaves in
//! its files, and its own authentication of the image.

use super::files::{
    EOI, canon_decision, exif_body, exif_with_maker, mpf_body, mpf_entries, preview_after,
    primary_end, with_segment, written, written_free,
};
use super::photos::{TestRandom, password, photo_bytes};
use stego_core::{
    Addition, AfterImage, Content, Cover, Length, Notice, Place, Secret, Settings, StegoError,
    extend, fit, hide, inspect,
};

/// `main` as Panasonic's S9 lays it out: one-bytes to 8 bytes after the image, zeros to the next
/// 256 bytes, then its memory (here blank, one-bytes), the preview at the next sector and the rest
/// of its last sector, which is memory too. Also gives where the main image ends and the preview.
fn sector_photo(main: &[u8]) -> (Vec<u8>, usize, usize) {
    sector_photo_with(main, &photo_bytes(64, 48, 48, 0))
}

/// [`sector_photo`] with `extra` as its preview.
pub(super) fn sector_photo_with(main: &[u8], extra: &[u8]) -> (Vec<u8>, usize, usize) {
    let exif = exif_body("Panasonic", "DC-S9");
    let mpf = 4 + mpf_body(0, &[(0, 0)]).len();
    let primary = main.len() + 4 + exif.len() + mpf;
    let block = primary.next_multiple_of(512);
    let base = 2 + 4 + exif.len() + 4 + 4;
    let body = mpf_body(
        primary as u32,
        &[((block - base) as u32, extra.len() as u32)],
    );
    let mut bytes = with_segment(&with_segment(main, 0xE2, &body), 0xE1, &exif);
    let pad = (8 - primary % 8) % 8;
    bytes.resize(primary + pad, 0xFF);
    bytes.resize((primary + pad).next_multiple_of(256).min(block), 0);
    bytes.resize(block, 0xFF);
    bytes.extend(extra);
    let rest = (512 - bytes.len() % 512) % 512;
    bytes.extend(std::iter::repeat_n(0xFF, rest));
    (bytes, primary, block)
}

#[test]
fn a_camera_that_writes_whole_sectors_keeps_its_layout() {
    let (bytes, primary, block) = sector_photo(&photo_bytes(320, 240, 47, 0));
    assert_eq!(
        Cover::new(bytes.clone()).unwrap().info().after_image,
        AfterImage::SectorRest
    );
    // An earlier photo's bytes in that memory would have to move with the preview: such a
    // photo is written only with its file's length kept, as the default settings do.
    let mut earlier = bytes.clone();
    *earlier.last_mut().unwrap() = 0x5A;
    assert_eq!(inspect(&earlier).usable, Ok(()));
    let cover = Cover::new(earlier.clone()).unwrap();
    assert_eq!(cover.writable(), Err(StegoError::Layout));
    let free = Settings {
        length: Length::Free,
        ..Settings::default()
    };
    let content = Content::text("c").unwrap();
    assert!(fit(&[&cover], &Settings::default(), &content, None).is_ok());
    assert!(matches!(
        fit(&[&cover], &free, &content, None).err(),
        Some(StegoError::Layout)
    ));
    let job = Secret {
        content: &content,
        password: &password("container test password"),
    };
    let refused = hide(&[&cover], &free, job, None, &mut TestRandom(31));
    assert!(matches!(refused.err(), Some(StegoError::Layout)));
    let kept = hide(
        &[&cover],
        &Settings::default(),
        job,
        None,
        &mut TestRandom(31),
    )
    .unwrap();
    let new = &kept.files()[0];
    let end = primary_end(&earlier);
    assert_eq!(new.len(), earlier.len());
    assert_eq!(primary_end(new), end);
    assert_eq!(
        &new[end..],
        &earlier[end..],
        "nothing after the image moved"
    );
    let notices = &kept.report().files[0].notices;
    assert!(notices.contains(&Notice::KeepNeighboursPrivate));
    assert!(notices.contains(&Notice::SameLength));
    // A further photo for a set, and the measurements' writer, refuse it the same way when the
    // length is free.
    let given = Cover::new(photo_bytes(64, 48, 49, 0)).unwrap();
    let addition = Addition {
        photos: &[&given],
        photo: &cover,
        password: &password("container test password"),
        behind: None,
        place: Place::Next,
    };
    let refused = extend(&addition, &free, &mut TestRandom(31));
    assert!(matches!(refused.err(), Some(StegoError::Layout)));
    #[cfg(feature = "research")]
    {
        use stego_core::research::{Plan, write};
        let plan = Plan {
            settings: free,
            rate: 0.05,
            share: 0.0,
            seed: 1,
        };
        assert!(matches!(
            write(&cover, &plan).err(),
            Some(StegoError::Layout)
        ));
    }
    // Writable or not, such a camera keeps its memory in every file.
    assert!(cover.info().camera_memory);
    assert!(Cover::new(bytes.clone()).unwrap().info().camera_memory);
    // The default setting keeps the length of an aligning camera's photo, even with blank memory;
    // the free one follows its measured rule.
    assert_eq!(written(bytes.clone()).len(), bytes.len());
    let new = written_free(bytes.clone(), 300);
    let end = primary_end(&new);
    let (base, entries) = mpf_entries(&new);
    let start = base + entries[1].1 as usize;
    assert_ne!(end, primary, "the scan changed length");
    assert_eq!(
        start,
        end.next_multiple_of(512),
        "the preview starts the next sector"
    );
    assert_eq!(new.len() % 512, 0, "the file is whole sectors");
    let pad = (8 - end % 8) % 8;
    assert!(new[end..end + pad].iter().all(|&b| b == 0xFF));
    let cleared = (end + pad).next_multiple_of(256).min(start);
    assert!(new[end + pad..cleared].iter().all(|&b| b == 0));
    // Past the cleared part, the camera's blank memory; never the image's own bytes.
    assert!(new[cleared..start].iter().all(|&b| b == 0xFF));
    assert_eq!(
        &new[start..],
        &bytes[block..],
        "the preview and the rest are kept"
    );
}

#[test]
fn a_block_whose_place_does_not_show_the_rule_keeps_the_length() {
    let content = Content::text("c").unwrap();
    let free = Settings {
        length: Length::Free,
        ..Settings::default()
    };
    // Right at the image's end, of a maker that aligns on its measured models (C8), or after a
    // few zeros that are not alignment, of a camera not measured (C4).
    let odd = |primary: usize| vec![0; if primary.is_multiple_of(2) { 1 } else { 2 }];
    for bytes in [
        preview_after("Panasonic", "DC-FZ1000", |_| Vec::new()),
        preview_after("Xiaomi", "2210132G", odd),
    ] {
        let cover = Cover::new(bytes.clone()).unwrap();
        assert_eq!(cover.writable(), Err(StegoError::Layout));
        assert!(
            cover
                .notices(&Settings::default())
                .contains(&Notice::SameLength)
        );
        assert_eq!(written(bytes.clone()).len(), bytes.len());
        assert_eq!(
            fit(&[&cover], &free, &content, None).err(),
            Some(StegoError::Layout)
        );
    }
    // A phone that puts its preview right after the image takes a new length.
    let phone = preview_after("Xiaomi", "2210132G", |_| Vec::new());
    assert_eq!(Cover::new(phone.clone()).unwrap().writable(), Ok(()));
    assert_ne!(written(phone.clone()).len(), phone.len());
}

#[test]
fn a_camera_s_own_image_authentication_refuses_writing_but_not_reading() {
    let main = photo_bytes(320, 240, 61, 0);
    let content = Content::text("c").unwrap();
    // Opened, so that a record written before this check reads; refused for writing.
    let refused = |bytes: Vec<u8>| {
        let cover = Cover::new(bytes).unwrap();
        cover.writable() == Err(StegoError::Signed)
            && fit(&[&cover], &Settings::default(), &content, None).err()
                == Some(StegoError::Signed)
    };
    // Canon's decision data starts with four 0xFF bytes.
    assert!(refused(canon_decision(
        &main,
        b"\xFF\xFF\xFF\xFF\x03\0\0\0\x14\0\0\0"
    )));
    // An edited copy's offset that leads elsewhere is no check: the photo is taken.
    assert!(!refused(canon_decision(&main, &[0x5A; 12])));
    // Nikon's MakerNote: its header, its own TIFF header (either byte order) and 0x0020 with 1
    // for on.
    let nikon = |on: u8, little: bool| {
        move |_: usize| {
            let two = |v: u16| {
                if little {
                    v.to_le_bytes()
                } else {
                    v.to_be_bytes()
                }
            };
            let four = |v: u32| {
                if little {
                    v.to_le_bytes()
                } else {
                    v.to_be_bytes()
                }
            };
            let mut note = b"Nikon\0\x02\x10\0\0".to_vec();
            note.extend(if little { b"II" } else { b"MM" });
            note.extend(two(42));
            note.extend(four(8));
            note.extend(two(1));
            note.extend(two(0x0020));
            note.extend(two(1));
            note.extend(four(1));
            note.extend([on, 0, 0, 0]);
            note.extend(four(0));
            note
        }
    };
    for (on, little) in [(1, true), (0, true), (1, false), (0, false)] {
        let exif = exif_with_maker("NIKON CORPORATION", "NIKON D300", nikon(on, little));
        let bytes = with_segment(&main, 0xE1, &exif);
        assert_eq!(refused(bytes), on == 1, "on = {on}, little = {little}");
    }
}

#[test]
fn a_oneplus_buffer_after_the_image_is_its_memory_and_stops_writing() {
    // OnePlus's 8T appends 256 KiB of its output buffer, pieces of earlier photos, ending in an
    // end-of-image marker; it moves with every new length of the image.
    let main = with_segment(
        &photo_bytes(320, 240, 52, 0),
        0xE1,
        &exif_body("OnePlus", "KB2003"),
    );
    let mut bytes = main.clone();
    bytes.extend((0..256 * 1024 - 2).map(|i| (i * 7 % 251) as u8));
    bytes.extend(EOI);
    let cover = Cover::new(bytes).unwrap();
    assert_eq!(cover.info().after_image, AfterImage::OnePlusBuffer);
    assert!(cover.info().camera_memory);
    assert_eq!(cover.writable(), Err(StegoError::Layout));
}

#[test]
fn a_rest_of_zeros_or_one_bytes_is_blank_and_anything_else_is_memory() {
    // Nikon clears its whole gap with zeros and puts the preview at the next sector; the rest of
    // the last sector moves with the blocks, so only a blank one lets the photo be written.
    let main = photo_bytes(320, 240, 53, 0);
    let extra = photo_bytes(64, 48, 54, 0);
    let exif = exif_body("NIKON CORPORATION", "NIKON D7500");
    let mpf = 4 + mpf_body(0, &[(0, 0)]).len();
    let primary = main.len() + 4 + exif.len() + mpf;
    let block = primary.next_multiple_of(512);
    let base = 2 + 4 + exif.len() + 4 + 4;
    let body = mpf_body(
        primary as u32,
        &[((block - base) as u32, extra.len() as u32)],
    );
    let mut sectors = with_segment(&with_segment(&main, 0xE2, &body), 0xE1, &exif);
    sectors.resize(block, 0);
    sectors.extend(&extra);
    let rest = (512 - sectors.len() % 512) % 512;
    assert!(rest > 0, "the preview leaves a rest of its sector");
    for (value, blank) in [(0x00, true), (0xFF, true), (0x5A, false)] {
        let mut bytes = sectors.clone();
        bytes.extend(std::iter::repeat_n(value, rest));
        let cover = Cover::new(bytes.clone()).unwrap();
        assert_eq!(cover.info().after_image, AfterImage::SectorRest);
        assert_eq!(cover.info().camera_memory, !blank, "rest of {value:#04x}");
        assert_eq!(cover.writable().is_ok(), blank, "rest of {value:#04x}");
        if blank {
            assert_eq!(
                written(bytes.clone()).len(),
                bytes.len(),
                "the default keeps it"
            );
            let new = written_free(bytes.clone(), 300);
            assert_eq!(new.len() % 512, 0, "still whole sectors");
            assert_eq!(&new[new.len() - rest..], &bytes[bytes.len() - rest..]);
        }
    }
}
