//! What is kept as found and what is refused: data this crate does not follow may be a camera's
//! memory, a second large picture of the scene or a video stops writing wherever it sits, a
//! credential in the EXIF block stops it too, and the strictest setting takes only what is
//! followed in full.
#![cfg(feature = "jpeg")]
#![allow(
    clippy::unwrap_used,
    reason = "the helpers fail the test on a broken fixture"
)]

#[path = "support/files.rs"]
mod files;
#[path = "support/photos.rs"]
mod photos;

use files::{mpf_entries, restart_places, restart_table, with_extra, with_segment};
use jpeg_encoder::{ColorType, Encoder};
use photos::{TestRandom, password, photo_bytes};
use stego_core::{
    AfterImage, Content, Cover, Handling, Length, Notice, Secret, Settings, StegoError, fit, hide,
};

/// Hides a short message in `cover` under `settings`.
fn hidden(cover: &Cover, settings: &Settings) -> Result<Vec<u8>, StegoError> {
    let content = Content::text("as found test").unwrap();
    let key = password("as found test password");
    let secret = Secret {
        content: &content,
        password: &key,
    };
    hide(&[cover], settings, secret, None, &mut TestRandom(35)).map(|r| r.files()[0].clone())
}

#[test]
fn an_extra_image_the_parser_cannot_read_is_kept_as_found() {
    // An arithmetic-coded preview (SOF9) after a baseline photo is not the main image's fault.
    let mut preview = photo_bytes(64, 48, 65, 0);
    let frame = preview.windows(2).position(|w| w == [0xFF, 0xC0]).unwrap();
    preview[frame + 1] = 0xC9;
    let bytes = with_extra(&photo_bytes(320, 240, 64, 0), &preview);
    let cover = Cover::new(bytes).unwrap();
    assert!(
        cover
            .notices(&Settings::default())
            .contains(&Notice::KeptAsFound)
    );
}

#[test]
fn data_after_the_image_that_is_not_followed_may_be_a_camera_s_memory() {
    let mut bytes = photo_bytes(320, 240, 60, 0);
    bytes.extend(b"\x01\x02bytes of a kind not known, maybe an earlier photo's");
    let cover = Cover::new(bytes).unwrap();
    assert!(cover.info().camera_memory);
    let notices = cover.notices(&Settings::default());
    for notice in [
        Notice::KeepOriginalPrivate,
        Notice::KeepNeighboursPrivate,
        Notice::KeptAsFound,
    ] {
        assert!(notices.contains(&notice) && Handling::Simple.shows(notice));
    }
    // A field that contradicts the file is no memory.
    let extra = photo_bytes(64, 48, 61, 0);
    let mut stale = with_extra(&photo_bytes(320, 240, 62, 0), &extra);
    let (base, _) = mpf_entries(&stale);
    // The extra image's offset one byte too far.
    let at = base + 8 + 2 + 2 * 12 + 4 + 16 + 8;
    let offset = u32::from_be_bytes(stale[at..at + 4].try_into().unwrap()) + 1;
    stale[at..at + 4].copy_from_slice(&offset.to_be_bytes());
    let cover = Cover::new(stale).unwrap();
    assert_eq!(cover.info().after_image, AfterImage::AsFound);
    assert!(!cover.info().camera_memory);
}

#[test]
fn a_second_large_picture_of_the_scene_is_refused_wherever_it_sits() {
    let main = photo_bytes(320, 240, 63, 0);
    // An MPF image the size of the photo, fully followed otherwise.
    let full = with_extra(&main, &photo_bytes(320, 240, 64, 0));
    assert_eq!(Cover::new(full).err(), Some(StegoError::SecondPicture));
    // Half the size each way, rounded up for odd sides, is a preview or a gain map, and stays.
    let half = with_extra(&main, &photo_bytes(160, 120, 65, 0));
    assert!(Cover::new(half).is_ok());
    let odd = photo_bytes(321, 241, 63, 0);
    assert!(Cover::new(with_extra(&odd, &photo_bytes(161, 121, 65, 0))).is_ok());
    // The unblurred original of a Lens Blur photo, declared in XMP.
    let blur = with_segment(
        &main,
        0xE1,
        b"http://ns.adobe.com/xap/1.0/\0<x:xmpmeta><rdf:Description GImage:Mime=\"image/jpeg\"/>\
          </x:xmpmeta>",
    );
    assert_eq!(Cover::new(blur).err(), Some(StegoError::SecondPicture));
    // A HEIF image or a QuickTime video in data that is not followed.
    let mut heif = main.clone();
    heif.extend(b"\0\0\0\x18ftypheic\0\0\0\0mif1heic");
    assert_eq!(Cover::new(heif).err(), Some(StegoError::SecondPicture));
    let mut movie = main.clone();
    movie.extend(b"\0\0\0\x6cmoov\0\0\0\x64mvhd\0\0\0\0");
    assert_eq!(Cover::new(movie).err(), Some(StegoError::Video));
}

#[test]
fn a_credential_named_in_the_exif_block_is_refused() {
    // A little-endian TIFF block whose first directory holds one JUMBF field (0xCD41).
    let mut exif = b"Exif\0\0II*\0\x08\0\0\0".to_vec();
    exif.extend(1_u16.to_le_bytes());
    exif.extend(0xCD41_u16.to_le_bytes());
    exif.extend(7_u16.to_le_bytes());
    exif.extend(4_u32.to_le_bytes());
    exif.extend(b"jumb");
    exif.extend(0_u32.to_le_bytes());
    let signed = with_segment(&photo_bytes(320, 240, 66, 0), 0xE1, &exif);
    assert_eq!(Cover::new(signed).err(), Some(StegoError::Signed));
}

/// The strict setting takes a new length unless something must keep its place: what follows the
/// image, or a segment between the last scan and the end marker; then the length is kept, or
/// the photo refused where it cannot be, as a greyscale one. It refuses what it does not follow:
/// data kept as found and a stale table of restart places.
#[test]
fn the_strict_setting_writes_only_what_it_follows_and_keeps_a_length_that_must_stay() {
    let strict = Settings {
        length: Length::Strict,
        ..Settings::default()
    };
    let plain = Cover::new(photo_bytes(320, 240, 67, 0)).unwrap();
    let new = hidden(&plain, &strict).unwrap();
    assert_ne!(
        new.len(),
        plain.bytes().len(),
        "nothing must keep its place"
    );
    assert!(plain.notices(&strict).contains(&Notice::NewLength));
    let extra = photo_bytes(64, 48, 71, 0);
    let followed = Cover::new(with_extra(&photo_bytes(320, 240, 72, 0), &extra)).unwrap();
    let new = hidden(&followed, &strict).unwrap();
    assert_eq!(
        new.len(),
        followed.bytes().len(),
        "the extra image keeps its place"
    );
    assert!(followed.notices(&strict).contains(&Notice::SameLength));
    // A comment between the last scan and the end marker keeps its place under `strict`, moves
    // as it is under the default, and is more than a plain file.
    let main = photo_bytes(320, 240, 73, 0);
    let end = main.len() - 2;
    let commented = [&main[..end], b"\xFF\xFE\x00\x06note", &main[end..]].concat();
    let cover = Cover::new(commented.clone()).unwrap();
    assert_eq!(hidden(&cover, &strict).unwrap().len(), commented.len());
    let moved = hidden(&cover, &Settings::default()).unwrap();
    assert_ne!(moved.len(), commented.len());
    assert!(moved.ends_with(b"\xFF\xFE\x00\x06note\xFF\xD9"));
    let plainest = Settings {
        length: Length::Plain,
        ..Settings::default()
    };
    assert_eq!(hidden(&cover, &plainest).err(), Some(StegoError::NotPlain));
    // A greyscale photo with nothing to keep takes a new length; with an extra image it is
    // refused, as only chroma can make up a kept length.
    let pixels: Vec<u8> = (0..320 * 240).map(|i: u32| (i * 7 % 251) as u8).collect();
    let mut grey = Vec::new();
    Encoder::new(&mut grey, 90)
        .encode(&pixels, 320, 240, ColorType::Luma)
        .unwrap();
    let alone = Cover::new(grey.clone()).unwrap();
    assert_ne!(hidden(&alone, &strict).unwrap().len(), grey.len());
    let grey_extra = Cover::new(with_extra(&grey, &extra)).unwrap();
    assert_eq!(
        hidden(&grey_extra, &strict).err(),
        Some(StegoError::LengthNotKept)
    );
    // A stale table of restart places, which leaves a marker out, is refused.
    let restarted = photo_bytes(320, 240, 74, 10);
    let places = restart_places(&restarted);
    let stale = with_segment(&restarted, 0xEA, &restart_table(&places[1..]));
    let cover = Cover::new(stale).unwrap();
    assert!(hidden(&cover, &Settings::default()).is_ok());
    assert_eq!(
        hidden(&cover, &strict).err(),
        Some(StegoError::TrailingData)
    );
    // The room, the fit and the notices say the same before writing, under either setting.
    let content = Content::text("a").unwrap();
    assert!(cover.capacity(&Settings::default()).max_bytes > 0);
    assert!(fit(&[&cover], &Settings::default(), &content, None).is_ok());
    assert!(
        cover
            .notices(&Settings::default())
            .contains(&Notice::StaleRestartPlaces)
    );
    assert_eq!(cover.capacity(&strict).max_bytes, 0);
    assert_eq!(
        fit(&[&cover], &strict, &content, None).err(),
        Some(StegoError::TrailingData)
    );
    assert!(cover.notices(&strict).is_empty());
    let mut unknown = photo_bytes(320, 240, 68, 0);
    unknown.extend(b"\x01\x02vendor data of a kind not known");
    let cover = Cover::new(unknown).unwrap();
    assert!(hidden(&cover, &Settings::default()).is_ok());
    let content = Content::text("c").unwrap();
    assert_eq!(
        fit(&[&cover], &strict, &content, None).err(),
        Some(StegoError::TrailingData)
    );
    assert_eq!(
        hidden(&cover, &strict).err(),
        Some(StegoError::TrailingData)
    );
    // A refused photo carries no notices: its error is what the person sees.
    assert!(cover.notices(&strict).is_empty());
    assert!(
        cover
            .notices(&Settings::default())
            .contains(&Notice::KeptAsFound)
    );
}

#[test]
fn a_greyscale_photo_that_must_keep_its_length_is_refused_before_any_work() {
    let pixels: Vec<u8> = (0..320 * 240).map(|i: u32| (i * 7 % 251) as u8).collect();
    let mut grey = Vec::new();
    Encoder::new(&mut grey, 90)
        .encode(&pixels, 320, 240, ColorType::Luma)
        .unwrap();
    let cover = Cover::new(grey).unwrap();
    assert!(hidden(&cover, &Settings::default()).is_ok());
    let always = Settings {
        length: Length::Always,
        ..Settings::default()
    };
    let content = Content::text("c").unwrap();
    assert_eq!(
        fit(&[&cover], &always, &content, None).err(),
        Some(StegoError::LengthNotKept)
    );
    assert_eq!(
        hidden(&cover, &always).err(),
        Some(StegoError::LengthNotKept)
    );
}

#[test]
fn the_plainest_setting_takes_only_a_plain_file_and_lets_its_length_change() {
    let plain = Settings {
        length: Length::Plain,
        ..Settings::default()
    };
    let simple = Cover::new(photo_bytes(320, 240, 69, 0)).unwrap();
    let new = hidden(&simple, &plain).unwrap();
    assert_ne!(
        new.len(),
        simple.bytes().len(),
        "nothing follows the image to keep"
    );
    assert_eq!(
        Cover::new(new).unwrap().info().after_image,
        AfterImage::Nothing
    );
    let content = Content::text("c").unwrap();
    let main = photo_bytes(320, 240, 70, 0);
    let mut zeros = main.clone();
    zeros.extend([0; 16]);
    let mut table = files::restart_table(&[0]);
    table.truncate(10);
    for refused in [
        with_extra(&main, &photo_bytes(64, 48, 71, 0)),
        zeros,
        with_segment(&main, 0xEA, &table),
    ] {
        let cover = Cover::new(refused).unwrap();
        assert_eq!(
            fit(&[&cover], &plain, &content, None).err(),
            Some(StegoError::NotPlain)
        );
        assert_eq!(hidden(&cover, &plain).err(), Some(StegoError::NotPlain));
    }
}
