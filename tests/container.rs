//! What a photo holds besides its main image survives writing: extra images of an MPF index and
//! their offsets, an XMP container's primary length, known trailers, zeros after the image and a
//! restart marker after the last interval; what cannot be kept right is refused.

#![allow(
    clippy::unwrap_used,
    reason = "the helpers fail the test on a broken fixture"
)]

#[path = "support/photos.rs"]
mod photos;

use jpeg_encoder::{ColorType, Encoder};
use photos::{TestRandom, password, photo_bytes};
use stego_core::{
    Addition, AfterImage, Content, Cover, Place, Reading, Secret, Settings, StegoError, extend,
    fit, hide, inspect, reveal,
};

const EOI: [u8; 2] = [0xFF, 0xD9];

/// Writes a message that changes the scan's length, reads it back and returns the new file.
fn written(bytes: Vec<u8>) -> Vec<u8> {
    written_with(bytes, 300)
}

/// [`written`] with a message of `length` characters.
fn written_with(bytes: Vec<u8>, length: usize) -> Vec<u8> {
    let cover = Cover::new(bytes).unwrap();
    let key = password("container test password");
    let content = Content::text(&"c".repeat(length)).unwrap();
    let result = hide(
        &[&cover],
        &Settings::default(),
        Secret {
            content: &content,
            password: &key,
        },
        None,
        &mut TestRandom(31),
    )
    .unwrap();
    let new = result.files()[0].clone();
    let reread = Cover::new(new.clone()).unwrap();
    let found = match reveal(&[&reread], &key).unwrap() {
        Reading::Complete(found) => Some(found.content().as_text().unwrap().to_owned()),
        _ => None,
    };
    assert_eq!(found, Some("c".repeat(length)), "the record reads back");
    new
}

/// One past the main image's end marker: the first FF D9 after the last scan header.
fn primary_end(bytes: &[u8]) -> usize {
    let sos = bytes.windows(2).position(|w| w == [0xFF, 0xDA]).unwrap();
    sos + bytes[sos..].windows(2).position(|w| w == EOI).unwrap() + 2
}

/// `bytes` with `segment` (marker and body) inserted right after SOI.
fn with_segment(bytes: &[u8], marker: u8, body: &[u8]) -> Vec<u8> {
    let mut out = bytes[..2].to_vec();
    out.extend([0xFF, marker]);
    out.extend(u16::try_from(body.len() + 2).unwrap().to_be_bytes());
    out.extend(body);
    out.extend(&bytes[2..]);
    out
}

/// A big-endian MPF APP2 body for a main image of `primary` bytes and extra images at the given
/// offsets (from the MPF base) and sizes.
fn mpf_body(primary: u32, extras: &[(u32, u32)]) -> Vec<u8> {
    let count = 1 + extras.len() as u32;
    let mut tiff = b"MM\0\x2a\0\0\0\x08".to_vec();
    tiff.extend(2_u16.to_be_bytes());
    // Number of images: LONG 1.
    tiff.extend(0xb001_u16.to_be_bytes());
    tiff.extend(4_u16.to_be_bytes());
    tiff.extend(1_u32.to_be_bytes());
    tiff.extend(count.to_be_bytes());
    // The entries: UNDEFINED, 16 bytes each, right after this directory.
    let entries_at = 8 + 2 + 2 * 12 + 4;
    tiff.extend(0xb002_u16.to_be_bytes());
    tiff.extend(7_u16.to_be_bytes());
    tiff.extend((16 * count).to_be_bytes());
    tiff.extend((entries_at as u32).to_be_bytes());
    tiff.extend(0_u32.to_be_bytes());
    let mut entry = |attribute: u32, size: u32, offset: u32| {
        tiff.extend(attribute.to_be_bytes());
        tiff.extend(size.to_be_bytes());
        tiff.extend(offset.to_be_bytes());
        tiff.extend([0, 0, 0, 0]);
    };
    entry(0x2003_0000, primary, 0);
    for &(offset, size) in extras {
        entry(0x0001_0002, size, offset);
    }
    let mut body = b"MPF\0".to_vec();
    body.extend(tiff);
    body
}

/// The (size, offset) pairs of the MPF index in `bytes`, built by [`mpf_body`].
fn mpf_entries(bytes: &[u8]) -> (usize, Vec<(u32, u32)>) {
    let base = bytes.windows(4).position(|w| w == b"MPF\0").unwrap() + 4;
    let count = u32::from_be_bytes(bytes[base + 18..base + 22].try_into().unwrap()) as usize;
    let entries = base + 8 + 2 + 2 * 12 + 4;
    let pairs = (0..count)
        .map(|i| {
            let at = entries + 16 * i;
            let size = u32::from_be_bytes(bytes[at + 4..at + 8].try_into().unwrap());
            let offset = u32::from_be_bytes(bytes[at + 8..at + 12].try_into().unwrap());
            (size, offset)
        })
        .collect();
    (base, pairs)
}

/// A photo with an MPF index and one extra image after its end.
fn with_extra_image() -> (Vec<u8>, Vec<u8>) {
    let main = photo_bytes(320, 240, 41, 0);
    let extra = photo_bytes(64, 48, 42, 0);
    // The segment's own size is fixed, so the offsets can be computed before inserting it.
    let segment = 4 + mpf_body(0, &[(0, 0)]).len();
    let primary = (main.len() + segment) as u32;
    let base = 2 + 4 + 4;
    let body = mpf_body(primary, &[(primary - base as u32, extra.len() as u32)]);
    let mut bytes = with_segment(&main, 0xE2, &body);
    bytes.extend(&extra);
    (bytes, extra)
}

#[test]
fn an_extra_image_of_an_mpf_index_is_kept_and_its_offset_follows_the_scan() {
    let (bytes, extra) = with_extra_image();
    let cover = Cover::new(bytes.clone()).unwrap();
    assert_eq!(cover.info().extra_images, 1);
    assert!(!cover.info().camera_memory);
    let new = written(bytes.clone());
    assert_ne!(new.len(), bytes.len(), "the scan changed length");
    let end = primary_end(&new);
    assert_eq!(&new[end..], &extra[..], "the extra image is byte for byte");
    let (base, entries) = mpf_entries(&new);
    assert_eq!(
        entries[0],
        (end as u32, 0),
        "the main image's size follows its end"
    );
    assert_eq!(entries[1], (extra.len() as u32, (end - base) as u32));
}

#[test]
fn a_broken_mpf_offset_is_refused() {
    let (mut bytes, _) = with_extra_image();
    let (base, _) = mpf_entries(&bytes);
    // The extra image's offset one byte too far.
    let at = base + 8 + 2 + 2 * 12 + 4 + 16 + 8;
    let offset = u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap()) + 1;
    bytes[at..at + 4].copy_from_slice(&offset.to_be_bytes());
    assert_eq!(Cover::new(bytes).err(), Some(StegoError::Metadata));
}

#[test]
fn the_primary_length_of_an_xmp_container_follows_the_scan() {
    let main = photo_bytes(320, 240, 43, 0);
    let packet = |length: usize| {
        format!(
            "http://ns.adobe.com/xap/1.0/\0<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF \
             xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description \
             xmlns:Container=\"http://ns.google.com/photos/1.0/container/\" \
             xmlns:Item=\"http://ns.google.com/photos/1.0/container/item/\"><Container:Directory>\
             <rdf:Seq><rdf:li rdf:parseType=\"Resource\"><Container:Item Item:Semantic=\"Primary\" \
             Item:Mime=\"image/jpeg\" Item:Length=\"{length}\"/></rdf:li></rdf:Seq>\
             </Container:Directory></rdf:Description></rdf:RDF></x:xmpmeta>"
        )
        .into_bytes()
    };
    // The length's width does not change between the guess and the real value here.
    let guess = packet(main.len() + 1000);
    let real = packet(main.len() + 4 + guess.len());
    assert_eq!(guess.len(), real.len());
    let bytes = with_segment(&main, 0xE1, &real);
    let new = written(bytes);
    let end = primary_end(&new);
    let text = String::from_utf8_lossy(&new[..3000]);
    assert!(
        text.contains(&format!("Item:Length=\"{end}\"")),
        "the length names the new end {end}"
    );
}

#[test]
fn known_trailers_and_zeros_after_the_image_are_kept() {
    let main = photo_bytes(320, 240, 44, 0);
    // A Samsung SEF trailer with one record of capture time.
    let mut sef = Vec::new();
    let (kind, name, value) = (0x0a01_0000_u32, b"Image_UTC_Data", b"1660424921000");
    sef.extend(kind.to_le_bytes());
    sef.extend((name.len() as u32).to_le_bytes());
    sef.extend(name);
    sef.extend(value);
    let size = sef.len() as u32;
    let directory = sef.len();
    sef.extend(b"SEFH");
    sef.extend(106_u32.to_le_bytes());
    sef.extend(1_u32.to_le_bytes());
    sef.extend(kind.to_le_bytes());
    sef.extend((directory as u32).to_le_bytes());
    sef.extend(size.to_le_bytes());
    sef.extend(24_u32.to_le_bytes());
    sef.extend(b"SEFT");
    for (tail, kind) in [
        (sef, AfterImage::SamsungRecords),
        (vec![0; 777], AfterImage::Zeros),
    ] {
        let mut bytes = main.clone();
        bytes.extend(&tail);
        assert_eq!(Cover::new(bytes.clone()).unwrap().info().after_image, kind);
        let new = written(bytes);
        assert_eq!(
            &new[primary_end(&new)..],
            &tail[..],
            "{kind:?} is byte for byte"
        );
    }
}

#[test]
fn unknown_data_a_video_and_a_content_credential_are_refused() {
    let main = photo_bytes(320, 240, 45, 0);
    let mut unknown = main.clone();
    unknown.extend(b"\x01\x02some private trailer");
    assert_eq!(Cover::new(unknown).err(), Some(StegoError::TrailingData));
    let motion = with_segment(
        &main,
        0xE1,
        b"http://ns.adobe.com/xap/1.0/\0<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF \
          xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description \
          xmlns:GCamera=\"http://ns.google.com/photos/1.0/camera/\" GCamera:MotionPhoto=\"1\"/>\
          </rdf:RDF></x:xmpmeta>",
    );
    assert_eq!(Cover::new(motion).err(), Some(StegoError::Video));
    let signed = with_segment(&main, 0xEB, b"JP\0\x01\0\0\0\x01\0\0\0\x10jumb");
    assert_eq!(Cover::new(signed).err(), Some(StegoError::Signed));
}

#[test]
fn a_restart_marker_after_the_last_interval_is_kept_when_the_interval_is_whole() {
    // 320 × 240 at 4:4:4 is 1,200 MCUs: 120 intervals of 10, so 119 markers between them and
    // the next would be RST7.
    let main = photo_bytes(320, 240, 46, 10);
    let end = primary_end(&main);
    let with_marker = |n: u8| {
        let mut bytes = main[..end - 2].to_vec();
        bytes.extend([0xFF, 0xD0 + n]);
        bytes.extend(&main[end - 2..]);
        bytes
    };
    let new = written(with_marker(7));
    let end = primary_end(&new);
    assert_eq!(&new[end - 4..end], &[0xFF, 0xD7, 0xFF, 0xD9]);
    assert_eq!(Cover::new(with_marker(0)).err(), Some(StegoError::Jpeg));
    // Intervals of 7 leave the last one short: a marker after it is refused.
    let short = photo_bytes(320, 240, 46, 7);
    let end = primary_end(&short);
    let mut bytes = short[..end - 2].to_vec();
    // 1,200 MCUs in intervals of 7: 171 markers, the next RST3.
    bytes.extend([0xFF, 0xD3]);
    bytes.extend(&short[end - 2..]);
    assert_eq!(Cover::new(bytes).err(), Some(StegoError::Jpeg));
}

/// An EXIF block naming the camera's maker and model, and nothing else.
fn exif_body(make: &str, model: &str) -> Vec<u8> {
    let mut tiff = b"II\x2a\0\x08\0\0\0".to_vec();
    tiff.extend(2_u16.to_le_bytes());
    let data = 8 + 2 + 2 * 12 + 4;
    let (make, model) = (format!("{make}\0"), format!("{model}\0"));
    for (tag, text, at) in [
        (0x010f_u16, &make, data),
        (0x0110, &model, data + make.len()),
    ] {
        tiff.extend(tag.to_le_bytes());
        tiff.extend(2_u16.to_le_bytes());
        tiff.extend((text.len() as u32).to_le_bytes());
        tiff.extend((at as u32).to_le_bytes());
    }
    tiff.extend(0_u32.to_le_bytes());
    tiff.extend(make.as_bytes());
    tiff.extend(model.as_bytes());
    let mut body = b"Exif\0\0".to_vec();
    body.extend(tiff);
    body
}

/// `main` as Panasonic's S9 lays it out: one-bytes to 8 bytes after the image, zeros to the next
/// 256 bytes, then its memory (here blank, one-bytes), the preview at the next sector and the rest
/// of its last sector, which is memory too. Also gives where the main image ends and the preview.
fn sector_photo(main: &[u8]) -> (Vec<u8>, usize, usize) {
    let extra = photo_bytes(64, 48, 48, 0);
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
    bytes.extend(&extra);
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
    // photo opens, but nothing is written into it.
    let mut earlier = bytes.clone();
    *earlier.last_mut().unwrap() = 0x5A;
    assert_eq!(inspect(&earlier).usable, Err(StegoError::Layout));
    let cover = Cover::new(earlier).unwrap();
    assert_eq!(cover.writable(), Err(StegoError::Layout));
    let content = Content::text("c").unwrap();
    assert!(matches!(
        fit(&[&cover], &Settings::default(), &content, None).err(),
        Some(StegoError::Layout)
    ));
    let job = Secret {
        content: &content,
        password: &password("container test password"),
    };
    let refused = hide(
        &[&cover],
        &Settings::default(),
        job,
        None,
        &mut TestRandom(31),
    );
    assert!(matches!(refused.err(), Some(StegoError::Layout)));
    // A further photo for a set, and the measurements' writer, refuse it the same way.
    let given = Cover::new(photo_bytes(64, 48, 49, 0)).unwrap();
    let addition = Addition {
        photos: &[&given],
        photo: &cover,
        password: &password("container test password"),
        behind: None,
        place: Place::Next,
    };
    let refused = extend(&addition, &Settings::default(), &mut TestRandom(31));
    assert!(matches!(refused.err(), Some(StegoError::Layout)));
    #[cfg(feature = "research")]
    {
        use stego_core::research::{Plan, write};
        let plan = Plan {
            settings: Settings::default(),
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
    let new = written(bytes.clone());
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
fn a_damaged_file_is_refused_and_never_breaks_the_reader() {
    // EXIF, an MPF index with an extra image and a Samsung trailer, then every cut and a spread
    // of flipped bits: each must give an answer, never a panic.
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

/// An EXIF block (little-endian) naming the camera and holding a MakerNote that `maker` builds
/// from its own position in the block.
fn exif_with_maker(make: &str, model: &str, maker: impl Fn(usize) -> Vec<u8>) -> Vec<u8> {
    let (make, model) = (format!("{make}\0"), format!("{model}\0"));
    let strings = 8 + 2 + 3 * 12 + 4;
    let exif = (strings + make.len() + model.len()).next_multiple_of(2);
    let maker_at = exif + 2 + 12 + 4;
    let note = maker(maker_at);
    let entry = |tiff: &mut Vec<u8>, tag: u16, kind: u16, count: usize, value: usize| {
        tiff.extend(tag.to_le_bytes());
        tiff.extend(kind.to_le_bytes());
        tiff.extend((count as u32).to_le_bytes());
        tiff.extend((value as u32).to_le_bytes());
    };
    let mut tiff = b"II\x2a\0\x08\0\0\0".to_vec();
    tiff.extend(3_u16.to_le_bytes());
    entry(&mut tiff, 0x010f, 2, make.len(), strings);
    entry(&mut tiff, 0x0110, 2, model.len(), strings + make.len());
    entry(&mut tiff, 0x8769, 4, 1, exif);
    tiff.extend(0_u32.to_le_bytes());
    tiff.extend(make.as_bytes());
    tiff.extend(model.as_bytes());
    tiff.resize(exif, 0);
    tiff.extend(1_u16.to_le_bytes());
    entry(&mut tiff, 0x927c, 7, note.len(), maker_at);
    tiff.extend(0_u32.to_le_bytes());
    tiff.extend(note);
    let mut body = b"Exif\0\0".to_vec();
    body.extend(tiff);
    body
}

/// One little-endian 32-bit value of `bytes` at `at`.
fn long(bytes: &[u8], at: usize) -> usize {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize
}

/// The first quantization table segment of the main image.
fn tables(bytes: &[u8]) -> usize {
    let mut at = 2;
    while bytes[at + 1] != 0xDB {
        at += 2 + usize::from(u16::from_be_bytes([bytes[at + 2], bytes[at + 3]]));
    }
    at
}

#[test]
fn sony_s_hidden_block_moves_with_its_pointer_and_keeps_its_place_from_the_tables() {
    // MakerNote: Sony's header, one entry 0x2044 (two longs: the block's start counted from the
    // EXIF block, and its length), then the two longs.
    let sony = |hidden: usize| {
        move |maker_at: usize| {
            let mut note = b"SONY DSC \0\0\0".to_vec();
            note.extend(1_u16.to_le_bytes());
            note.extend(0x2044_u16.to_le_bytes());
            note.extend(4_u16.to_le_bytes());
            note.extend(2_u32.to_le_bytes());
            note.extend(((maker_at + 12 + 2 + 12 + 4) as u32).to_le_bytes());
            note.extend(0_u32.to_le_bytes());
            note.extend((hidden as u32).to_le_bytes());
            note.extend(100_u32.to_le_bytes());
            note
        }
    };
    // A comment after the tables puts the image's end just past or just before a 4096 boundary,
    // so that a shorter or longer scan moves the block by 4096.
    let main = photo_bytes(320, 240, 49, 0);
    let with_comment = |bytes: &[u8], length: usize| {
        let at = tables(bytes);
        let after = at + 2 + usize::from(u16::from_be_bytes([bytes[at + 2], bytes[at + 3]]));
        let mut out = bytes[..after].to_vec();
        out.extend([0xFF, 0xFE]);
        out.extend(u16::try_from(length + 2).unwrap().to_be_bytes());
        out.extend(std::iter::repeat_n(b' ', length));
        out.extend(&bytes[after..]);
        out
    };
    let tiff = 12;
    let mut moved = 0;
    for gap in [1, 4095] {
        // The EXIF block's length does not depend on the values in it: place the block, then fill.
        let draft = with_segment(&main, 0xE1, &exif_with_maker("SONY", "ILCE-7M5", sony(0)));
        let (end, dqt) = (draft.len() + 4, tables(&draft));
        let comment = (dqt + (end - dqt).next_multiple_of(4096) - end + 4096 - gap) % 4096;
        let main = with_comment(&main, comment);
        let draft = with_segment(&main, 0xE1, &exif_with_maker("SONY", "ILCE-7M5", sony(0)));
        let (end, dqt) = (draft.len(), tables(&draft));
        let block = dqt + (end - dqt).next_multiple_of(4096);
        assert_eq!(block - end, gap);
        let exif = exif_with_maker("SONY", "ILCE-7M5", sony(block - tiff));
        let mut bytes = with_segment(&main, 0xE1, &exif);
        bytes.resize(block, 0);
        let hidden: Vec<u8> = (0..100).map(|i| (i * 7 + 3) as u8).collect();
        bytes.extend(&hidden);
        assert_eq!(Cover::new(bytes.clone()).unwrap().info().extra_images, 1);
        for length in [300, 700, 1100] {
            let new = written_with(bytes.clone(), length);
            let end = primary_end(&new);
            // The pair sits right after the MakerNote's directory, which does not move.
            let pair = new
                .windows(12)
                .position(|w| w == b"SONY DSC \0\0\0")
                .unwrap()
                + 12
                + 2
                + 12
                + 4;
            let start = tiff + long(&new, pair);
            moved += usize::from(start != block);
            assert_eq!(
                start,
                tables(&new) + (end - tables(&new)).next_multiple_of(4096)
            );
            assert!(new[end..start].iter().all(|&b| b == 0), "zeros before it");
            assert_eq!(&new[start..], &hidden[..], "the block is kept");
        }
    }
    assert!(moved > 0, "some write moved the block");
}

#[test]
fn om_system_s_focus_block_keeps_both_its_offsets_right() {
    // MakerNote: OM System's header, FocusInfo (0x2050) with the block's start counted from the
    // MakerNote (0x0331), its length (0x0332), its flag (0x0333) and, after the 768 bytes of
    // 0x0330, a second start counted from the EXIF block, the length and 1.
    let om = |block: usize| {
        move |maker_at: usize| {
            let mut note = b"OM SYSTEM\0\0\0II\x04\0".to_vec();
            let entry = |note: &mut Vec<u8>, tag: u16, kind: u16, count: usize, value: usize| {
                note.extend(tag.to_le_bytes());
                note.extend(kind.to_le_bytes());
                note.extend((count as u32).to_le_bytes());
                note.extend((value as u32).to_le_bytes());
            };
            let focus = 16 + 2 + 12 + 4;
            let anchor = focus + 2 + 4 * 12 + 4;
            note.extend(1_u16.to_le_bytes());
            entry(&mut note, 0x2050, 4, 1, focus);
            note.extend(0_u32.to_le_bytes());
            note.extend(4_u16.to_le_bytes());
            entry(&mut note, 0x0330, 7, 768, anchor);
            entry(&mut note, 0x0331, 4, 1, block.saturating_sub(12 + maker_at));
            entry(&mut note, 0x0332, 4, 1, 200);
            entry(&mut note, 0x0333, 3, 1, 1);
            note.extend(0_u32.to_le_bytes());
            note.resize(anchor + 768, 0);
            note.extend((block.saturating_sub(12) as u32).to_le_bytes());
            note.extend(200_u32.to_le_bytes());
            note.extend(1_u32.to_le_bytes());
            note
        }
    };
    // A comment puts the image's end just past a 128-byte boundary, or 80 bytes before one, so
    // that a shorter or longer scan moves the block. Zeros clear the gap to 64 bytes and then show
    // the camera's memory: a gap of one byte shows none, and nothing is written into the photo.
    let photo = photo_bytes(320, 240, 50, 0);
    let mut moved = 0;
    for gap in [1, 80, 127] {
        let draft = with_segment(
            &photo,
            0xE1,
            &exif_with_maker("OM Digital Solutions", "OM-1", om(0)),
        );
        let comment = (draft.len() + 4).next_multiple_of(128) + 128 - gap - draft.len() - 4;
        let main = with_segment(&photo, 0xFE, &vec![b' '; comment % 128]);
        let draft = with_segment(
            &main,
            0xE1,
            &exif_with_maker("OM Digital Solutions", "OM-1", om(0)),
        );
        let block = draft.len().next_multiple_of(128);
        assert_eq!(block - draft.len(), gap);
        let exif = exif_with_maker("OM Digital Solutions", "OM-1", om(block));
        let mut bytes = with_segment(&main, 0xE1, &exif);
        bytes.resize(block, 0);
        let focus: Vec<u8> = (0..200).map(|i| (i * 5 + 1) as u8).collect();
        bytes.extend(&focus);
        bytes.extend([0; 300]);
        if gap == 1 {
            let cover = Cover::new(bytes).unwrap();
            assert_eq!(cover.writable(), Err(StegoError::Layout));
            assert_eq!(cover.capacity(&Settings::default()).max_bytes, 0);
            assert!(cover.info().camera_memory);
            continue;
        }
        assert_eq!(Cover::new(bytes.clone()).unwrap().info().extra_images, 2);
        for length in [300, 700, 1100] {
            let new = written_with(bytes.clone(), length);
            let end = primary_end(&new);
            let maker = new
                .windows(16)
                .position(|w| w == b"OM SYSTEM\0\0\0II\x04\0")
                .unwrap();
            let focus_ifd = maker + 16 + 2 + 12 + 4;
            let from_maker = maker + long(&new, focus_ifd + 2 + 12 + 8);
            let alias = focus_ifd + 2 + 4 * 12 + 4 + 768;
            let from_exif = 12 + long(&new, alias);
            moved += usize::from(from_maker != block);
            assert_eq!(from_maker, from_exif, "both offsets name one place");
            assert_eq!(from_maker, end.next_multiple_of(128), "the next 128 bytes");
            assert!(
                new[end..from_maker].iter().all(|&b| b == 0),
                "a gap of zeros"
            );
            assert_eq!(
                &new[from_maker..from_maker + 200],
                &focus[..],
                "the block is kept"
            );
            assert!(new[from_maker + 200..].iter().all(|&b| b == 0));
        }
    }
    assert!(moved > 0, "some write moved the block");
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
fn a_scan_that_does_not_code_back_is_reported_so_even_where_writing_stops() {
    // A flat 8 × 8 grey photo codes its one block as DC 0 and an end of block. The same block
    // with a run of sixteen zeros before the end (legal, never written by this crate) decodes
    // alike but cannot come back byte for byte.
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
    let longer = [&grey[..end - 3], &[0x3F, 0xCD, 0x7F][..], &grey[end - 2..]].concat();
    assert!(Cover::new(longer.clone()).is_err_and(|e| e == StegoError::NotReproducible));
    // In a layout that stops writing, the scan is still what is reported.
    let (mut bytes, _, _) = sector_photo(&longer);
    *bytes.last_mut().unwrap() = 0x5A;
    assert!(Cover::new(bytes).is_err_and(|e| e == StegoError::NotReproducible));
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
            let new = written(bytes.clone());
            assert_eq!(new.len() % 512, 0, "still whole sectors");
            assert_eq!(&new[new.len() - rest..], &bytes[bytes.len() - rest..]);
        }
    }
}
