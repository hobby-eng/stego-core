//! Apple's table of restart places (APP10 `AROT`): a true table follows the new scan, a stale one
//! of the known form stays as found, and one of another form stops writing.
#![cfg(feature = "jpeg")]
#![allow(
    clippy::unwrap_used,
    reason = "the helpers fail the test on a broken fixture"
)]

#[path = "support/files.rs"]
mod files;
#[path = "support/photos.rs"]
mod photos;

use files::{restart_places, restart_table, table_in, with_segment, written, written_with};
use photos::{TestRandom, password, photo_bytes};
use stego_core::{Content, Cover, Notice, Reading, Secret, Settings, StegoError, hide, reveal};

#[test]
fn apple_s_table_of_restart_places_follows_the_scan() {
    let main = photo_bytes(320, 240, 46, 10);
    let places = restart_places(&main);
    assert_eq!(places.len(), 119);
    let photo = with_segment(&main, 0xEA, &restart_table(&places));
    assert_eq!(Cover::new(photo.clone()).unwrap().writable(), Ok(()));
    let new = written(photo.clone());
    let (at, entries) = table_in(&new);
    assert_eq!(entries, restart_places(&new));
    assert_ne!(entries, places, "the record moved the markers");
    // Only the entries changed in the header: the segment keeps its length.
    let entries_end = at + 10 + 4 * places.len();
    assert_eq!(&new[..at + 10], &photo[..at + 10]);
    assert_eq!(new[entries_end..entries_end + 2], [0, 0]);
    assert_eq!(
        new[entries_end + 2..entries_end + 4],
        photo[entries_end + 2..entries_end + 4]
    );
}

#[test]
fn a_stale_table_of_restart_places_stays_and_one_of_another_form_stops_writing() {
    let main = photo_bytes(320, 240, 46, 10);
    let places = restart_places(&main);
    let new = written(with_segment(&main, 0xEA, &restart_table(&places)));
    let (at, _) = table_in(&new);
    let mut stale = new;
    stale[at + 10] ^= 1;
    let key = password("container test password");
    let cover = Cover::new(stale.clone()).unwrap();
    assert!(matches!(
        reveal(&[&cover], &key).unwrap(),
        Reading::Complete(_)
    ));
    // An editor's stale table is written over as it was: as wrong as the original's.
    assert_eq!(cover.writable(), Ok(()));
    assert!(
        cover
            .notices(&Settings::default())
            .contains(&Notice::StaleRestartPlaces)
    );
    // Another message, since the same one is already there and needs no change.
    let again = written_with(stale.clone(), 500);
    assert_ne!(restart_places(&again), restart_places(&stale));
    assert_eq!(
        table_in(&again),
        table_in(&stale),
        "the table is kept as found"
    );
    // A table of the known form that leaves a marker out is stale as well, and stays.
    let left_out = with_segment(&main, 0xEA, &restart_table(&places[1..]));
    let again = written(left_out.clone());
    assert_eq!(table_in(&again), table_in(&left_out));
    // Any other form is not guessed at, even with every entry right, and writing is refused: a
    // byte after the entries, two tables, another value after the tag, and the tag alone.
    let mut extra = restart_table(&places);
    extra.push(1);
    let table = restart_table(&places);
    let mut versioned = table.clone();
    versioned[5] = 1;
    for photo in [
        with_segment(&main, 0xEA, &extra),
        with_segment(&with_segment(&main, 0xEA, &table), 0xEA, &table),
        with_segment(&main, 0xEA, &versioned),
        with_segment(&main, 0xEA, b"AROT"),
    ] {
        let cover = Cover::new(photo).unwrap();
        assert_eq!(cover.writable(), Err(StegoError::Metadata));
        let refused = hide(
            &[&cover],
            &Settings::default(),
            Secret {
                content: &Content::text("c").unwrap(),
                password: &key,
            },
            None,
            &mut TestRandom(34),
        );
        assert!(matches!(refused.err(), Some(StegoError::Metadata)));
    }
    // Another APP10 is not Apple's table and stays as it is.
    let other = with_segment(&main, 0xEA, b"AROX\0\0\0\0\0\0");
    let notices = Cover::new(other).unwrap().notices(&Settings::default());
    assert!(
        !notices.contains(&Notice::StaleRestartPlaces) && !notices.contains(&Notice::RestartPlaces)
    );
}
