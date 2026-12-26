//! What a photo holds besides its main image survives writing: extra images of an MPF index and
//! their offsets, known trailers, zeros after the image and a restart marker after the last
//! interval; what is not followed is kept as found, and what cannot be kept right is refused. XMP
//! containers: tests/xmp.rs. Apple's table of restart places: tests/restarts.rs.
#![cfg(feature = "jpeg")]
#![allow(
    clippy::unwrap_used,
    reason = "the helpers fail the test on a broken fixture"
)]

#[path = "container/cameras.rs"]
mod cameras;
#[path = "container/damage.rs"]
mod damage;
#[path = "support/files.rs"]
mod files;
#[path = "support/photos.rs"]
mod photos;

use files::{
    mpf_entries, primary_end, restart_places, restart_table, sef_trailer, table_in, with_extra,
    with_segment, written, written_with,
};
use jpeg_encoder::{ColorType, Encoder};
use photos::{TestRandom, password, photo_bytes};
use stego_core::{
    AfterImage, Content, Cover, Handling, Length, Notice, Secret, Settings, StegoError, fit, hide,
};

/// A photo with an MPF index and one extra image after its end.
fn with_extra_image() -> (Vec<u8>, Vec<u8>) {
    let extra = photo_bytes(64, 48, 42, 0);
    (with_extra(&photo_bytes(320, 240, 41, 0), &extra), extra)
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

/// Where the first scan's coded data starts.
fn scan_start(bytes: &[u8]) -> usize {
    let sos = bytes.windows(2).position(|w| w == [0xFF, 0xDA]).unwrap();
    sos + 2 + usize::from(u16::from_be_bytes([bytes[sos + 2], bytes[sos + 3]]))
}

/// A scan header that says Se = 0 instead of 63, as Samsung Gallery's edits write it: the scan is
/// read as a sequential one, written into, and its header kept byte for byte; Se = 1 is not.
#[test]
fn a_scan_header_with_se_zero_is_kept() {
    let mut bytes = photo_bytes(320, 240, 52, 0);
    let se = scan_start(&bytes) - 2;
    assert_eq!(bytes[se - 1..=se + 1], [0, 63, 0]);
    bytes[se] = 0;
    let new = written(bytes.clone());
    let header = scan_start(&bytes);
    assert_eq!(
        &new[..header],
        &bytes[..header],
        "the header stays as found"
    );
    bytes[se] = 1;
    assert_eq!(Cover::new(bytes).err(), Some(StegoError::JpegProfile));
}

/// A 192 × 144 photo in three sequential scans, one per component, as cjpeg codes it with a scan
/// script (DEVIATIONS.md J4).
const THREE_SCANS: &[u8] = include_bytes!("data/three-scans.jpg");

#[test]
fn a_photo_of_several_scans_is_written_and_the_strict_setting_refuses_it() {
    let new = written_with(THREE_SCANS.to_vec(), 4);
    assert_ne!(new, THREE_SCANS);
    // The headers between the scans would move.
    let cover = Cover::new(THREE_SCANS.to_vec()).unwrap();
    let content = Content::text("c").unwrap();
    assert_eq!(
        fit(&[&cover], &strict(), &content, None).err(),
        Some(StegoError::TrailingData)
    );
    assert!(cover.notices(&strict()).is_empty());
}

#[test]
fn a_table_between_the_last_scan_and_the_end_marker_keeps_its_place_under_strict() {
    // A restart interval of zero (DRI), which the parser accepts after a scan.
    let main = photo_bytes(320, 240, 54, 0);
    let end = main.len() - 2;
    let bytes = [&main[..end], &[0xFF, 0xDD, 0, 4, 0, 0][..], &main[end..]].concat();
    let cover = Cover::new(bytes.clone()).unwrap();
    assert_eq!(strictly_written(&cover).len(), bytes.len());
    let plain = Settings {
        length: Length::Plain,
        ..Settings::default()
    };
    let content = Content::text("c").unwrap();
    assert_eq!(
        fit(&[&cover], &plain, &content, None).err(),
        Some(StegoError::NotPlain)
    );
    assert_ne!(written(bytes.clone()).len(), bytes.len());
}

/// Writes into a photo kept as found under the default settings and checks that every byte but
/// the scan's stayed: the header before it and all after the image.
fn kept_as_found(bytes: Vec<u8>) {
    let cover = Cover::new(bytes.clone()).unwrap();
    assert_eq!(cover.writable(), Err(StegoError::Layout));
    let notices = cover.notices(&Settings::default());
    assert!(notices.contains(&Notice::KeptAsFound) && notices.contains(&Notice::SameLength));
    let new = written(bytes.clone());
    let (start, end) = (scan_start(&bytes), primary_end(&bytes));
    assert_eq!(new.len(), bytes.len());
    assert_eq!(new[..start], bytes[..start], "the header is kept");
    assert_eq!(new[end..], bytes[end..], "what follows the image is kept");
    assert_ne!(new[start..end], bytes[start..end]);
}

#[test]
fn a_broken_mpf_offset_is_kept_as_found() {
    let (mut bytes, _) = with_extra_image();
    let (base, _) = mpf_entries(&bytes);
    // The extra image's offset one byte too far.
    let at = base + 8 + 2 + 2 * 12 + 4 + 16 + 8;
    let offset = u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap()) + 1;
    bytes[at..at + 4].copy_from_slice(&offset.to_be_bytes());
    assert_eq!(
        Cover::new(bytes.clone()).unwrap().info().after_image,
        AfterImage::AsFound
    );
    kept_as_found(bytes);
}

/// The strict setting.
fn strict() -> Settings {
    Settings {
        length: Length::Strict,
        ..Settings::default()
    }
}

/// A short message hidden in `cover` under the strict setting.
fn strictly_written(cover: &Cover) -> Vec<u8> {
    let content = Content::text("strict").unwrap();
    let key = password("container test password");
    let secret = Secret {
        content: &content,
        password: &key,
    };
    let result = hide(&[cover], &strict(), secret, None, &mut TestRandom(36)).unwrap();
    result.files()[0].clone()
}

#[test]
fn a_samsung_record_that_may_check_the_image_stays_in_place() {
    // A record of a kind not known to hold plain values: perhaps a digest of the image.
    let tail = sef_trailer(0x0b40_0000, b"Some_Other_Data", b"\x01\x02");
    let mut bytes = photo_bytes(320, 240, 55, 0);
    bytes.extend(&tail);
    let cover = Cover::new(bytes.clone()).unwrap();
    assert_eq!(cover.info().after_image, AfterImage::SamsungRecords);
    assert_eq!(cover.writable(), Err(StegoError::Layout));
    let notices = cover.notices(&Settings::default());
    assert!(notices.contains(&Notice::SuspectRecord) && notices.contains(&Notice::SameLength));
    assert!(Handling::Simple.shows(Notice::SuspectRecord));
    let new = written(bytes.clone());
    assert_eq!(new.len(), bytes.len());
    assert_eq!(
        &new[primary_end(&new)..],
        &tail[..],
        "byte for byte, in place"
    );
    let content = Content::text("c").unwrap();
    for (length, error) in [
        (Length::Strict, StegoError::SuspectRecord),
        (Length::Plain, StegoError::NotPlain),
        (Length::Free, StegoError::Layout),
    ] {
        let settings = Settings {
            length,
            ..Settings::default()
        };
        assert_eq!(fit(&[&cover], &settings, &content, None).err(), Some(error));
    }
    // Such a record is searched as data kept as found: a video in it (a Motion Photo of an older
    // Galaxy) or a full-size copy of the scene is refused as one.
    let mut video = b"\0\0\0\x18ftypmp42\0\0\0\0mp42isom".to_vec();
    video.extend([0; 64]);
    let mut with_video = photo_bytes(320, 240, 56, 0);
    with_video.extend(sef_trailer(0x0b40_0000, b"MotionPhoto_Data", &video));
    assert_eq!(Cover::new(with_video).err(), Some(StegoError::Video));
    let mut with_copy = photo_bytes(320, 240, 57, 0);
    let copy = photo_bytes(320, 240, 58, 0);
    with_copy.extend(sef_trailer(0x0b40_0000, b"Some_Other_Data", &copy));
    assert_eq!(Cover::new(with_copy).err(), Some(StegoError::SecondPicture));
    // In a greyscale photo the length cannot be kept, so it is refused.
    let pixels: Vec<u8> = (0..320 * 240).map(|i: u32| (i * 5 % 251) as u8).collect();
    let mut grey = Vec::new();
    Encoder::new(&mut grey, 90)
        .encode(&pixels, 320, 240, ColorType::Luma)
        .unwrap();
    grey.extend(&tail);
    let grey = Cover::new(grey).unwrap();
    assert_eq!(
        fit(&[&grey], &Settings::default(), &content, None).err(),
        Some(StegoError::LengthNotKept)
    );
}

#[test]
fn known_trailers_and_zeros_after_the_image_are_kept() {
    let main = photo_bytes(320, 240, 44, 0);
    // A Samsung SEF trailer with one record of capture time.
    let sef = sef_trailer(0x0a01_0000, b"Image_UTC_Data", b"1660424921000");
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
fn a_header_field_that_holds_the_file_s_length_keeps_it() {
    // Qualcomm's debug metadata on some Xiaomi phones holds the file's length.
    let mut body = b"QTI Debug Metadata\0".to_vec();
    body.extend([0; 4]);
    let mut bytes = with_segment(&photo_bytes(320, 240, 53, 0), 0xE4, &body);
    let at = bytes
        .windows(18)
        .position(|w| w == b"QTI Debug Metadata")
        .unwrap()
        + 19;
    let length = u32::try_from(bytes.len()).unwrap().to_le_bytes();
    bytes[at..at + 4].copy_from_slice(&length);
    let cover = Cover::new(bytes.clone()).unwrap();
    assert_eq!(cover.writable(), Err(StegoError::Layout));
    let new = written(bytes.clone());
    assert_eq!(new.len(), bytes.len());
    assert_eq!(new[at..at + 4], length, "the field stays true");
    assert_eq!(
        strictly_written(&cover).len(),
        bytes.len(),
        "strict keeps it too"
    );
}

#[test]
fn unknown_data_is_kept_as_found_and_a_video_a_second_picture_or_a_credential_refused() {
    let main = photo_bytes(320, 240, 45, 0);
    let mut unknown = main.clone();
    unknown.extend(b"\x01\x02some private trailer");
    kept_as_found(unknown.clone());
    let free = Settings {
        length: Length::Free,
        ..Settings::default()
    };
    let content = Content::text("c").unwrap();
    let refused = hide(
        &[&Cover::new(unknown).unwrap()],
        &free,
        Secret {
            content: &content,
            password: &password("container test password"),
        },
        None,
        &mut TestRandom(33),
    );
    assert!(matches!(refused.err(), Some(StegoError::Layout)));
    let motion = with_segment(
        &main,
        0xE1,
        b"http://ns.adobe.com/xap/1.0/\0<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF \
          xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description \
          xmlns:GCamera=\"http://ns.google.com/photos/1.0/camera/\" GCamera:MotionPhoto=\"1\"/>\
          </rdf:RDF></x:xmpmeta>",
    );
    assert_eq!(Cover::new(motion.clone()).err(), Some(StegoError::Video));
    // Kept data is searched for what a declaration would name: a video box, a second picture
    // larger than half the photo each way. A small preview stays as found.
    let mut boxed = main.clone();
    boxed.extend(b"\0\0\0\x18ftypmp42\0\0\0\0mp42isom");
    assert_eq!(Cover::new(boxed).err(), Some(StegoError::Video));
    let mut copy = main.clone();
    copy.extend(photo_bytes(320, 240, 54, 0));
    assert_eq!(Cover::new(copy).err(), Some(StegoError::SecondPicture));
    let mut preview = main.clone();
    preview.extend(photo_bytes(160, 120, 55, 0));
    kept_as_found(preview);
    let signed = with_segment(&main, 0xEB, b"JP\0\x01\0\0\0\x01\0\0\0\x10jumb");
    assert_eq!(Cover::new(signed).err(), Some(StegoError::Signed));
    // A credential stops the photo even where something else is not followed.
    let mut both = with_segment(&motion, 0xEB, b"JP\0\x01\0\0\0\x01\0\0\0\x10jumb");
    both.extend(b"\x01\x02some private trailer");
    assert_eq!(Cover::new(both).err(), Some(StegoError::Signed));
}

/// Checks that `photo`, whose scan ends in `rest` after its last block, is written with its length
/// and those bytes kept, says so, and is refused where nothing may be kept as found.
fn rest_kept(photo: &[u8], rest: &[u8]) {
    let cover = Cover::new(photo.to_vec()).unwrap();
    assert_eq!(cover.writable(), Err(StegoError::Layout));
    let notices = cover.notices(&Settings::default());
    assert!(notices.contains(&Notice::KeptAsFound) && notices.contains(&Notice::SameLength));
    assert_eq!(
        fit(&[&cover], &strict(), &Content::text("c").unwrap(), None).err(),
        Some(StegoError::TrailingData)
    );
    let new = written(photo.to_vec());
    assert_eq!(new.len(), photo.len());
    assert!(new != photo);
    let end = photo.len() - 2;
    assert_eq!(&new[end - rest.len()..end], rest);
}

#[test]
fn a_restart_marker_after_the_last_interval_is_kept_whole_or_short() {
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
    rest_kept(&with_marker(0), &[0xFF, 0xD0]);
    // Intervals of 7 leave the last one short, as DJI's and Insta360's interval of 65535 does:
    // the marker after it is kept too. One of the wrong number is no habit seen: as found.
    let short = photo_bytes(320, 240, 46, 7);
    let end = primary_end(&short);
    let short_with = |n: u8| {
        let mut bytes = short[..end - 2].to_vec();
        bytes.extend([0xFF, 0xD0 + n]);
        bytes.extend(&short[end - 2..]);
        bytes
    };
    // 1,200 MCUs in intervals of 7: 171 markers, the next RST3.
    let new = written(short_with(3));
    let end = primary_end(&new);
    assert_eq!(&new[end - 4..end], &[0xFF, 0xD3, 0xFF, 0xD9]);
    rest_kept(&short_with(4), &[0xFF, 0xD4]);
}

/// `bytes` with `filler` after its first segment: two zero bytes are what a Leica M10-P pads its
/// preview's with.
fn after_first_segment(bytes: &[u8], filler: &[u8]) -> Vec<u8> {
    let after = 4 + usize::from(u16::from_be_bytes([bytes[4], bytes[5]]));
    let mut padded = bytes[..after].to_vec();
    padded.extend(filler);
    padded.extend(&bytes[after..]);
    padded
}

#[test]
fn zero_and_fill_bytes_between_segments_are_passed_over_and_kept() {
    // Any number of zero bytes, any number of 0xFF fill bytes before a marker (which the JPEG
    // standard allows), or both.
    let fillers = [
        vec![0; 2],
        vec![0],
        vec![0; 3],
        vec![0; 10],
        vec![0; 1000],
        vec![0xFF; 5],
        [vec![0; 4], vec![0xFF; 3]].concat(),
    ];
    for (seed, filler) in (60..).zip(&fillers) {
        // In an extra image of the MPF index, the preview a Leica M10-P writes.
        let extra = after_first_segment(&photo_bytes(64, 48, seed, 0), filler);
        let bytes = with_extra(&photo_bytes(320, 240, 49, 0), &extra);
        let new = written(bytes);
        assert_eq!(
            &new[primary_end(&new)..],
            &extra[..],
            "the preview stays byte for byte"
        );
        // In the main image's own header they stay too, before the scan that changes.
        let main = after_first_segment(&photo_bytes(320, 240, seed, 0), filler);
        let new = written(main.clone());
        let header = scan_start(&main);
        assert_eq!(&new[..header], &main[..header]);
    }
    // A second picture larger than half the photo is still found through them.
    for filler in [&fillers[0], &fillers[4], &fillers[6]] {
        let large = after_first_segment(&photo_bytes(320, 240, 51, 0), filler);
        assert_eq!(
            Cover::new(with_extra(&photo_bytes(320, 240, 49, 0), &large)).err(),
            Some(StegoError::SecondPicture)
        );
    }
}

#[test]
fn an_iphone_s_layout_keeps_its_tables_true() {
    // As an iPhone writes it: an MPF index, an extra image after the main one, a table in each.
    let main = photo_bytes(320, 240, 41, 10);
    let main = with_segment(&main, 0xEA, &restart_table(&restart_places(&main)));
    let extra = photo_bytes(64, 48, 42, 2);
    let extra = with_segment(&extra, 0xEA, &restart_table(&restart_places(&extra)));
    let bytes = with_extra(&main, &extra);
    let new = written(bytes.clone());
    assert_ne!(new.len(), bytes.len(), "the scan changed length");
    let (_, entries) = table_in(&new);
    assert_eq!(entries, restart_places(&new));
    let end = primary_end(&new);
    assert_eq!(
        &new[end..],
        &extra[..],
        "the extra image and its table are byte for byte"
    );
    let (base, mpf) = mpf_entries(&new);
    assert_eq!(mpf[1], (extra.len() as u32, (end - base) as u32));
}

#[test]
fn a_credential_behind_a_pointer_met_twice_is_found() {
    // IFD0 points at the EXIF directory, which holds a JUMBF box (tag 0xcd41), and its GPS
    // pointer points back at IFD0: a walk that stopped at the repeated pointer missed the box.
    let entry = |tag: u16, kind: u16, count: u32, value: u32| {
        let mut bytes = tag.to_le_bytes().to_vec();
        bytes.extend(kind.to_le_bytes());
        bytes.extend(count.to_le_bytes());
        bytes.extend(value.to_le_bytes());
        bytes
    };
    let mut tiff = b"II\x2a\0\x08\0\0\0".to_vec();
    tiff.extend(2_u16.to_le_bytes());
    tiff.extend(entry(0x8769, 4, 1, 38));
    tiff.extend(entry(0x8825, 4, 1, 8));
    tiff.extend(0_u32.to_le_bytes());
    tiff.extend(1_u16.to_le_bytes());
    tiff.extend(entry(0xcd41, 7, 4, 0));
    tiff.extend(0_u32.to_le_bytes());
    let mut body = b"Exif\0\0".to_vec();
    body.extend(tiff);
    let bytes = with_segment(&photo_bytes(320, 240, 63, 0), 0xE1, &body);
    assert_eq!(Cover::new(bytes).err(), Some(StegoError::Signed));
}
