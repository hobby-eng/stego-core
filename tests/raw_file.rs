//! A RAW file the camera saved with the photo: every written photo asks to keep one private, and a
//! photo whose camera records name a RAW mode (Samsung's Expert RAW) carries a notice of its own,
//! before writing and in the report, while what is admitted and the records stay as they were.
#![cfg(feature = "jpeg")]
#![allow(
    clippy::unwrap_used,
    reason = "the helpers fail the test on a broken fixture"
)]

#[path = "support/files.rs"]
mod files;
#[path = "support/photos.rs"]
mod photos;

use files::{exif_body, primary_end, sef_trailer, with_segment};
use photos::{TestRandom, password, photo_bytes};
use stego_core::{
    Content, Cover, Handling, Length, Notice, RawReason, Secret, Settings, StegoError, fit, hide,
};

/// Samsung's SEF record of the capture mode.
const CAPTURE_MODE: (u32, &[u8]) = (0x0c61_0000, b"Camera_Capture_Mode_Info");

/// A Samsung photo of `model` whose capture mode record holds `mode`.
fn samsung(model: &str, mode: &[u8]) -> Vec<u8> {
    let main = photo_bytes(320, 240, 61, 0);
    let mut bytes = with_segment(&main, 0xE1, &exif_body("samsung", model));
    bytes.extend(sef_trailer(CAPTURE_MODE.0, CAPTURE_MODE.1, mode));
    bytes
}

/// A message written into `bytes` under the default settings: the report's notices and the file.
fn written(bytes: Vec<u8>) -> (Vec<Notice>, Vec<u8>) {
    let cover = Cover::new(bytes).unwrap();
    let content = Content::text("raw file test").unwrap();
    let key = password("raw file test password");
    let secret = Secret {
        content: &content,
        password: &key,
    };
    let result = hide(
        &[&cover],
        &Settings::default(),
        secret,
        None,
        &mut TestRandom(61),
    )
    .unwrap();
    let notices = result.report().files[0].notices.clone();
    (notices, result.files()[0].clone())
}

fn raw_notice(notices: &[Notice]) -> Option<RawReason> {
    notices.iter().find_map(|notice| match notice {
        Notice::RawFile(reason) => Some(*reason),
        _ => None,
    })
}

#[test]
fn every_written_photo_asks_to_keep_a_raw_file_private_in_either_mode() {
    let keep = Notice::KeepOriginalPrivate;
    assert!(Handling::Simple.shows(keep) && Handling::Advanced.shows(keep));
    let (notices, _) = written(photo_bytes(320, 240, 62, 0));
    assert_eq!(notices[0], keep);
    assert_eq!(raw_notice(&notices), None);
}

#[test]
fn samsung_expert_raw_photos_carry_a_notice_of_their_own_and_keep_their_records() {
    let raw = Notice::RawFile(RawReason::SamsungExpertRaw);
    assert!(Handling::Simple.shows(raw));
    let ordinary = Cover::new(samsung("Galaxy S25 Ultra", b"1")).unwrap();
    for bytes in [
        samsung("Galaxy S25 Ultra", b"101"),
        samsung("Galaxy S24 Ultra", b"HIGHRES_EXPERT_RAW"),
    ] {
        let cover = Cover::new(bytes.clone()).unwrap();
        assert_eq!(cover.raw_reason(), Some(RawReason::SamsungExpertRaw));
        // Taken as the ordinary mode's photo is.
        assert_eq!(cover.writable(), ordinary.writable());
        assert_eq!(cover.info().after_image, ordinary.info().after_image);
        assert!(cover.notices(&Settings::default()).contains(&raw));
        let (notices, new) = written(bytes.clone());
        assert_eq!(raw_notice(&notices), Some(RawReason::SamsungExpertRaw));
        assert_eq!(
            &new[primary_end(&new)..],
            &bytes[primary_end(&bytes)..],
            "the SEF records are byte for byte"
        );
        let new = Cover::new(new).unwrap();
        assert_eq!(new.raw_reason(), Some(RawReason::SamsungExpertRaw));
        // A setting that refuses the photo shows no notices; the reason stays with the photo.
        let plain = Settings {
            length: Length::Plain,
            ..Settings::default()
        };
        let content = Content::text("c").unwrap();
        let refused = fit(&[&cover], &plain, &content, None).err();
        assert_eq!(refused, Some(StegoError::NotPlain));
        assert!(cover.notices(&plain).is_empty());
    }
}

#[test]
fn other_modes_and_models_carry_no_raw_notice() {
    for bytes in [
        samsung("Galaxy S25 Ultra", b"1"),
        samsung("Galaxy S25 Ultra", b"2"),
        samsung("SM-S928B", b"101"),
        samsung("Galaxy S25 Ultra", b"EXPERT_RAW"),
    ] {
        let cover = Cover::new(bytes.clone()).unwrap();
        assert_eq!(cover.raw_reason(), None);
        assert_eq!(raw_notice(&cover.notices(&Settings::default())), None);
        let (notices, _) = written(bytes);
        assert_eq!(raw_notice(&notices), None);
    }
}
