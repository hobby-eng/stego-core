//! What an XMP container (Ultra HDR, Motion Photo) says of a photo and what a written copy makes
//! of it: true lengths follow the image, and what describes nothing in the file stays as it is
//! (DEVIATIONS.md H2, H6, H7, H20).
#![cfg(feature = "jpeg")]
#![allow(
    clippy::unwrap_used,
    reason = "the helpers fail the test on a broken fixture"
)]

#[path = "support/files.rs"]
mod files;
#[path = "support/photos.rs"]
mod photos;

use files::{item, mpf_body, packet, primary_end, with_segment, with_true_length, written_with};
use photos::{TestRandom, password, photo_bytes};
use stego_core::{
    AfterImage, Content, Cover, Length, Notice, Reading, Secret, Settings, StegoError, fit, hide,
    reveal,
};

const JPEG: &str = "image/jpeg";

/// A container's items for a length of the main image.
type Items<'a> = &'a dyn Fn(&str) -> String;

fn settings(length: Length) -> Settings {
    Settings {
        length,
        ..Settings::default()
    }
}

/// What the settings do with a photo.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Outcome {
    /// Written with the length it had.
    Same,
    /// Written with a length that follows the record.
    New,
    Refused(StegoError),
}
use Outcome::{New, Refused, Same};

/// Writes `bytes` under every length setting, in the order of [`Length::ALL`], checks each
/// against `expected`, reads every written copy back, and returns the freely written one.
fn under_every_setting(name: &str, bytes: &[u8], expected: [Outcome; 5]) -> Option<Vec<u8>> {
    let content = Content::text("a message under every setting").unwrap();
    let key = password("container test password");
    let cover = Cover::new(bytes.to_vec()).unwrap();
    let mut free = None;
    for (length, expected) in Length::ALL.into_iter().zip(expected) {
        let settings = settings(length);
        let name = format!("{name}, {}", length.name());
        let fits = fit(&[&cover], &settings, &content, None);
        let notices = cover.notices(&settings);
        let secret = Secret {
            content: &content,
            password: &key,
        };
        let result = hide(&[&cover], &settings, secret, None, &mut TestRandom(41));
        if let Refused(reason) = expected {
            assert_eq!(fits.err(), Some(reason), "{name}");
            assert_eq!(result.err(), Some(reason), "{name}");
            assert_eq!(cover.capacity(&settings).max_bytes, 0, "{name}");
            assert!(notices.is_empty(), "{name}");
            continue;
        }
        assert!(fits.is_ok(), "{name}: {fits:?}");
        assert!(cover.capacity(&settings).max_bytes > 0, "{name}");
        let told = if expected == Same {
            Notice::SameLength
        } else {
            Notice::NewLength
        };
        assert!(notices.contains(&told), "{name}: {notices:?}");
        assert!(!notices.contains(&Notice::KeptAsFound), "{name}");
        let new = result.unwrap().files()[0].clone();
        assert_eq!(primary_end(&new), new.len(), "{name}");
        if expected == Same {
            assert_eq!(new.len(), bytes.len(), "{name}");
        }
        let reread = Cover::new(new.clone()).unwrap();
        let Reading::Complete(found) = reveal(&[&reread], &key).unwrap() else {
            panic!("{name}: no message");
        };
        assert_eq!(found.content().as_text(), content.as_text(), "{name}");
        if length == Length::Free {
            free = Some(new);
        }
    }
    free
}

/// The first segment of the file: its marker, length and body.
fn first_segment(bytes: &[u8]) -> &[u8] {
    let length = usize::from(u16::from_be_bytes([bytes[4], bytes[5]]));
    &bytes[2..4 + length]
}

#[test]
fn a_container_of_the_main_image_alone_follows_it_and_is_not_plain() {
    let main = photo_bytes(320, 240, 43, 0);
    // XMP that describes no container leaves a photo as plain as it was.
    let bare = b"http://ns.adobe.com/xap/1.0/\0<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"/>";
    let none = with_segment(&main, 0xE1, bare);
    under_every_setting("no container", &none, [New, New, Same, New, New]);

    for rest in [
        "",
        "Item:Length=\"0\"",
        "Item:Length=\"0\" Item:Padding=\"0\"",
    ] {
        let bytes = with_segment(&main, 0xE1, &packet(&item(JPEG, "Primary", rest), ""));
        let expected = [Refused(StegoError::NotPlain), New, Same, New, New];
        let new = under_every_setting(rest, &bytes, expected).unwrap();
        assert_eq!(first_segment(&new), first_segment(&bytes), "{rest}");
    }

    let named = |digits: &str| item(JPEG, "Primary", &format!("Item:Length=\"{digits}\""));
    let bytes = with_true_length(&main, 5, named);
    let expected = [Refused(StegoError::NotPlain), Same, Same, New, New];
    let new = under_every_setting("a true length", &bytes, expected).unwrap();
    assert_eq!(
        first_segment(&new)[4..],
        packet(&named(&new.len().to_string()), "")
    );
}

#[test]
fn padding_counted_after_the_main_image_is_not_plain() {
    // The padding explains every byte after the image, so nothing is left as a tail.
    let main = photo_bytes(320, 240, 43, 0);
    let padded = item(JPEG, "Primary", "Item:Length=\"0\" Item:Padding=\"24\"");
    let mut bytes = with_segment(&main, 0xE1, &packet(&padded, ""));
    bytes.extend([0; 24]);
    let cover = Cover::new(bytes).unwrap();
    assert_eq!(cover.info().after_image, AfterImage::Nothing);
    let content = Content::text("c").unwrap();
    let plain = settings(Length::Plain);
    assert_eq!(
        fit(&[&cover], &plain, &content, None).err(),
        Some(StegoError::NotPlain)
    );
    assert_eq!(cover.capacity(&plain).max_bytes, 0);
    assert!(cover.notices(&plain).is_empty());
}

/// An editor drops an HDR photo's gain map, or codes the image again, and leaves the old numbers
/// in XMP. They point at nothing, so a new length is free and they stay as they are.
#[test]
fn a_container_that_describes_what_the_file_lacks_stays_as_it_is() {
    let main = photo_bytes(320, 240, 43, 0);
    let primary = item(JPEG, "Primary", "");
    let expected = [
        Refused(StegoError::NotPlain),
        Refused(StegoError::TrailingData),
        Same,
        New,
        New,
    ];
    for (name, items) in [
        (
            "a stale length",
            item(JPEG, "Primary", "Item:Length=\"1234\""),
        ),
        (
            "a stale length padded with zeros",
            item(JPEG, "Primary", "Item:Length=\"0000001234\""),
        ),
        (
            "a map",
            primary.clone() + &item(JPEG, "GainMap", "Item:Length=\"198062\""),
        ),
        (
            "a map without a length",
            primary.clone() + &item(JPEG, "GainMap", ""),
        ),
        (
            "a map and a stale length",
            item(JPEG, "Primary", "Item:Length=\"1234\"")
                + &item(JPEG, "GainMap", "Item:Length=\"198062\""),
        ),
        (
            "another item with a length",
            primary.clone() + &item(JPEG, "Depth", "Item:Length=\"5000\""),
        ),
        (
            "padding without its bytes",
            item(JPEG, "Primary", "Item:Padding=\"24\""),
        ),
    ] {
        let bytes = with_segment(&main, 0xE1, &packet(&items, ""));
        let new = under_every_setting(name, &bytes, expected).unwrap();
        assert_eq!(first_segment(&new), first_segment(&bytes), "{name}");
        // Any byte after the image brings the doubt back.
        let followed = [&bytes[..], b"unknown data"].concat();
        let cover = Cover::new(followed).unwrap();
        assert_eq!(cover.writable(), Err(StegoError::Layout), "{name}");
    }

    // A length that is true beside such an item follows the image; the item stays.
    let items = |digits: &str| {
        item(JPEG, "Primary", &format!("Item:Length=\"{digits}\""))
            + &item(JPEG, "GainMap", "Item:Length=\"198062\"")
    };
    let bytes = with_true_length(&main, 5, items);
    let new = under_every_setting("a true length and a map", &bytes, expected).unwrap();
    assert_eq!(
        first_segment(&new)[4..],
        packet(&items(&new.len().to_string()), "")
    );
}

/// A progressive photo cannot keep its length; its XMP numbers are taken in the same way.
#[test]
fn a_progressive_photo_without_its_gain_map_takes_a_new_length() {
    let main = include_bytes!("data/progressive.jpg");
    let items = item(JPEG, "Primary", "") + &item(JPEG, "GainMap", "Item:Length=\"198062\"");
    let bytes = with_segment(main, 0xE1, &packet(&items, ""));
    let new = written_with(bytes.clone(), 4);
    assert_eq!(first_segment(&new), first_segment(&bytes));
    let cover = Cover::new(bytes).unwrap();
    let content = Content::text("c").unwrap();
    for (length, reason) in [
        (Length::Plain, StegoError::NotPlain),
        (Length::Strict, StegoError::TrailingData),
        (Length::Always, StegoError::LengthNotKept),
    ] {
        let refused = fit(&[&cover], &settings(length), &content, None).err();
        assert_eq!(refused, Some(reason), "{}", length.name());
    }
}

/// An item whose fields are not of their form says nothing sure: it stays byte for byte, and what
/// the rest of the packet says still counts.
#[test]
fn a_malformed_item_takes_no_other_item_with_it() {
    let main = photo_bytes(320, 240, 43, 0);
    let second = item(JPEG, "Primary", "");
    let png = item("image/png", "Primary", "");
    let padding = item(JPEG, "Depth", "Item:Padding=\"x\"");
    for (name, wrong) in [
        ("a second main image", &second),
        ("a second main image of another type", &png),
        ("padding that is no number", &padding),
    ] {
        let bytes = with_segment(&main, 0xE1, &packet(&(second.clone() + wrong), ""));
        let expected = [Refused(StegoError::NotPlain), New, Same, New, New];
        let new = under_every_setting(name, &bytes, expected).unwrap();
        assert_eq!(first_segment(&new), first_segment(&bytes), "{name}");

        // The main image's true length beside it follows the image.
        let items =
            |digits: &str| item(JPEG, "Primary", &format!("Item:Length=\"{digits}\"")) + wrong;
        let bytes = with_true_length(&main, 5, items);
        let expected = [Refused(StegoError::NotPlain), Same, Same, New, New];
        let new = under_every_setting(name, &bytes, expected).unwrap();
        let after = packet(&items(&new.len().to_string()), "");
        assert_eq!(first_segment(&new)[4..], after, "{name}");
    }
    // The faulty item may come first.
    let items = |digits: &str| {
        padding.clone() + &item(JPEG, "Primary", &format!("Item:Length=\"{digits}\""))
    };
    let bytes = with_true_length(&main, 5, items);
    let expected = [Refused(StegoError::NotPlain), Same, Same, New, New];
    let new = under_every_setting("a fault before the main image", &bytes, expected).unwrap();
    assert_eq!(
        first_segment(&new)[4..],
        packet(&items(&new.len().to_string()), "")
    );
}

/// Earlier versions stopped reading a packet at its first fault and wrote into such photos. They
/// still open and give up their messages; nothing new is written into them.
#[test]
fn a_video_declared_behind_a_fault_refuses_writing_and_not_reading() {
    let main = photo_bytes(320, 240, 43, 0);
    let video = item("video/mp4", "MotionPhoto", "Item:Length=\"5000\"");
    let primary = item(JPEG, "Primary", "");
    let camera = |field: &str| format!("<Camera:{field}>1</Camera:{field}>");
    let faults = [
        (
            "a stale length",
            item(JPEG, "Primary", "Item:Length=\"1234\""),
        ),
        (
            "a map without a length",
            primary.clone() + &item(JPEG, "GainMap", ""),
        ),
        (
            "another item with a length",
            primary.clone() + &item(JPEG, "Depth", "Item:Length=\"5000\""),
        ),
        ("a second main image", primary.clone() + &primary),
        (
            "padding that is no number",
            primary.clone() + &item(JPEG, "Depth", "Item:Padding=\"x\""),
        ),
        ("another type", item("image/png", "Primary", "")),
    ];
    for (name, fault) in &faults {
        for (items, beside) in [
            (fault.clone() + &video, String::new()),
            (fault.clone(), camera("MicroVideo")),
            (fault.clone(), camera("MotionPhoto")),
        ] {
            let bytes = with_segment(&main, 0xE1, &packet(&items, &beside));
            assert_eq!(
                Cover::new(bytes.clone()).unwrap().writable(),
                Err(StegoError::Video),
                "{name}"
            );
            under_every_setting(name, &bytes, [Refused(StegoError::Video); 5]);
        }
    }
    // The fault may be in an earlier packet: what follows it there was not read, and so the later
    // packet's gain map had no main image before it, a fault of its own.
    let depth = item(JPEG, "Depth", "Item:Length=\"5000\"") + &primary;
    let map = item(JPEG, "GainMap", "Item:Length=\"5\"") + &video;
    let second = with_segment(&main, 0xE1, &packet(&map, ""));
    let both = with_segment(&second, 0xE1, &packet(&depth, ""));
    under_every_setting("two packets", &both, [Refused(StegoError::Video); 5]);
    // A video that is read before any fault refuses the photo itself.
    for (items, beside) in [
        (primary.clone() + &video, String::new()),
        (video.clone() + &faults[0].1, String::new()),
        (primary, camera("MicroVideo")),
    ] {
        let bytes = with_segment(&main, 0xE1, &packet(&items, &beside));
        assert_eq!(Cover::new(bytes).err(), Some(StegoError::Video));
    }
}

/// An index of images that misses its image, or unknown data after the main one, leaves the photo
/// kept as found, whose lengths no one follows. What XMP says of a video still counts there.
#[test]
fn a_declared_video_stops_writing_into_a_photo_kept_as_found() {
    let main = photo_bytes(320, 240, 43, 0);
    let video = item("video/mp4", "MotionPhoto", "Item:Length=\"5000\"");
    let primary = item(JPEG, "Primary", "");
    let fault = item(JPEG, "Primary", "Item:Length=\"1234\"");
    for (name, items) in [
        ("a video", primary + &video),
        ("a video behind a fault", fault + &video),
    ] {
        let photo = with_segment(&main, 0xE1, &packet(&items, ""));
        let index = with_segment(&photo, 0xE2, &mpf_body(1, &[(9, 99)]));
        assert_eq!(
            Cover::new(index.clone()).unwrap().writable(),
            Err(StegoError::Video),
            "{name}"
        );
        under_every_setting(name, &index, [Refused(StegoError::Video); 5]);
    }
    let behind = item(JPEG, "Primary", "Item:Length=\"1234\"") + &video;
    let photo = with_segment(&main, 0xE1, &packet(&behind, ""));
    let followed = [&photo[..], b"unknown data"].concat();
    let cover = Cover::new(followed.clone()).unwrap();
    assert_eq!(cover.info().after_image, AfterImage::AsFound);
    under_every_setting("unknown data", &followed, [Refused(StegoError::Video); 5]);
}

/// Whatever else is wrong with an item, a true length of the main image in it follows the image,
/// and another image's is noticed.
#[test]
fn a_fault_beside_a_length_does_not_hide_what_the_length_says() {
    let main = photo_bytes(320, 240, 43, 0);
    let bare = |digits: &str| {
        item(JPEG, "Primary", &format!("Item:Length=\"{digits}\""))
            .replace("Item:Mime=\"image/jpeg\" ", "")
    };
    let padded = |digits: &str| {
        let fields = format!("Item:Length=\"{digits}\" Item:Padding=\"x\"");
        item(JPEG, "Primary", &fields)
    };
    let png = |digits: &str| item("image/png", "Primary", &format!("Item:Length=\"{digits}\""));
    let whole = |digits: &str| item(JPEG, "Primary", &format!("Item:Length=\"{digits}\""));
    let stale = [
        Refused(StegoError::NotPlain),
        Refused(StegoError::TrailingData),
        Same,
        New,
        New,
    ];
    let followed = [Refused(StegoError::NotPlain), Same, Same, New, New];
    let true_length = |name: &str, items: Items<'_>, expected| {
        let bytes = with_true_length(&main, 5, items);
        let new = under_every_setting(name, &bytes, expected).unwrap();
        let after = packet(&items(&new.len().to_string()), "");
        assert_eq!(first_segment(&new)[4..], after, "{name}");
    };
    let faulty: [(&str, Items<'_>); 3] = [
        ("no type", &bare),
        ("padding that is no number", &padded),
        ("another type", &png),
    ];
    for (name, faulty) in faulty {
        let bytes = with_segment(&main, 0xE1, &packet(&faulty("1234"), ""));
        let new = under_every_setting(name, &bytes, stale).unwrap();
        assert_eq!(first_segment(&new), first_segment(&bytes), "{name}");
        true_length(name, faulty, followed);
    }
    // Beside an item that is whole, each true number follows and a stale one stays.
    true_length(
        "both true",
        &|digits| png(digits) + &whole(digits),
        followed,
    );
    true_length(
        "the first stale",
        &|digits| png("1234") + &whole(digits),
        stale,
    );
    true_length(
        "the second stale",
        &|digits| whole(digits) + &png("1234"),
        stale,
    );
}

/// The width of a number with zeros before it is its writer's: a shorter or longer image keeps it.
#[test]
fn a_length_written_with_zeros_before_it_keeps_its_width() {
    let main = photo_bytes(320, 240, 43, 0);
    let named = |digits: &str| item(JPEG, "Primary", &format!("Item:Length=\"{digits}\""));
    let bytes = with_true_length(&main, 10, named);
    let expected = [Refused(StegoError::NotPlain), Same, Same, New, New];
    let new = under_every_setting("zeros before a length", &bytes, expected).unwrap();
    assert_ne!(new.len(), bytes.len(), "the image changed its length");
    let after = packet(&named(&format!("{:010}", new.len())), "");
    assert_eq!(first_segment(&new)[4..], after);
}
