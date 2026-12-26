//! docs/DEVIATIONS.md against the crate. The expected answers are the table's own cells: every row
//! of the coded image, the header, the images after it, the cameras' layouts and the trailers gets
//! a file built from its description, and every setting must do with it what its cell says. A cell
//! that names a condition gives several answers; the file's entry here says which of them holds
//! for the file, it must be one the cell names, and each answer of a cell needs a file it holds
//! for. A row without a file, or a cell whose answer is in words not known here, fails. What a cell
//! adds to its answer, such as a field that is rewritten, the tests of that field check.
#![cfg(feature = "jpeg")]
#![allow(
    clippy::unwrap_used,
    reason = "the helpers fail the test on a broken fixture"
)]

#[path = "support/blocks.rs"]
mod blocks;
#[path = "support/files.rs"]
mod files;
#[path = "support/photos.rs"]
mod photos;

use blocks::{om_photo, sony_with_hidden, sony_with_preview};
use files::{
    EOI, canon_decision, exif_body, exif_with_maker, item, mpf_body, mpf_entries, packet,
    preview_after, primary_end, restart_places, restart_table, sef_trailer, with_extra,
    with_segment, with_true_length,
};
use jpeg_encoder::{ColorType, Encoder};
use photos::{TestRandom, half_flat_bytes, password, photo_bytes};
use std::collections::BTreeMap;
use stego_core::{Content, Cover, Length, Notice, Secret, Settings, StegoError, fit, hide};

const TABLE: &str = include_str!("../docs/DEVIATIONS.md");
/// The table's columns of the settings in place, in the order of [`Length::ALL`].
const COLUMNS: [&str; 5] = ["plain", "strict", "always", "auto", "free"];

/// What a cell promises or a setting did.
#[derive(Clone, Debug, PartialEq)]
enum Answer {
    Same,
    New,
    /// Refused with the error of this name.
    Refused(String),
}
use Answer::{New, Refused, Same};

/// What the settings do with a photo that asks for nothing (J1). A cell of a bare "✓" says that
/// the row's item stays byte for byte and changes nothing of that.
const ORDINARY: [Answer; 5] = [New, New, Same, New, New];

/// A cell: every answer it names, and whether it is a bare "✓".
#[derive(Clone, Default)]
struct Cell {
    answers: Vec<Answer>,
    bare: bool,
}

fn refused(name: &str) -> Answer {
    Refused(name.into())
}

/// Every answer a cell names, in its order. A clause of C8 leaves its answer to the rows of the
/// measured rules, which have their own files.
fn named(cell: &str) -> Vec<Answer> {
    for clause in cell.split("; ") {
        let before = clause.split(['✓', '✗']).next().unwrap();
        let left = before.starts_with("measured: ") && before.ends_with("as C1 to C3");
        assert!(
            matches!(before, "" | "not measured: ") || left,
            "what does {clause:?} promise?"
        );
    }
    cell.match_indices(['✓', '✗'])
        .map(|(at, mark)| {
            let rest = cell[at + mark.len()..].trim_start();
            match rest.split([' ', ',', ';', ':']).next() {
                Some("new") if mark == "✓" => New,
                Some("same") if mark == "✓" => Same,
                Some(name) if mark == "✗" && name.len() > 2 && name.starts_with('`') => {
                    refused(name.trim_matches('`'))
                }
                _ => panic!("no answer known in {cell:?}"),
            }
        })
        .collect()
}

/// Whether `name` is a row this file covers: J, H, X, C or T and a number.
fn covered(name: &str) -> bool {
    name.strip_prefix(['J', 'H', 'X', 'C', 'T'])
        .is_some_and(|number| number.parse::<u8>().is_ok())
}

/// Each setting's answers by the row's name. "As" another row, "same" as the cell before and "same
/// as always" are followed.
fn rows() -> BTreeMap<String, [Cell; 5]> {
    let mut rows: BTreeMap<String, [Cell; 5]> = BTreeMap::new();
    let mut places: Vec<usize> = Vec::new();
    let mut lines = TABLE.lines().peekable();
    while let Some(line) = lines.next() {
        if !line.starts_with('|') || line.starts_with("| --") {
            continue;
        }
        let cells: Vec<&str> = line.trim_matches('|').split('|').map(str::trim).collect();
        let row = cells[0];
        // A table's head: the settings' columns, where the table's rows are the ones covered.
        if lines.peek().is_some_and(|next| next.starts_with("| --")) {
            let named = |name| cells.iter().position(|cell| *cell == name);
            places = COLUMNS.into_iter().filter_map(named).collect();
            if row != "ID" || places.len() != COLUMNS.len() {
                places.clear();
            }
            continue;
        }
        assert_eq!(covered(row), !places.is_empty(), "{row}: which row is it?");
        let mut answers: [Cell; 5] = Default::default();
        for (column, &place) in places.iter().enumerate() {
            let cell = cells[place];
            let other = cell
                .strip_prefix("as ")
                .and_then(|rest| rest.split([',', ' ']).next());
            answers[column] = match (cell, other) {
                ("same", _) => answers[column - 1].clone(),
                ("same as always", _) => answers[2].clone(),
                ("✓", _) => Cell {
                    answers: vec![ORDINARY[column].clone()],
                    bare: true,
                },
                (_, Some(other)) => rows[other][column].clone(),
                _ => Cell {
                    answers: named(cell),
                    bare: false,
                },
            };
            assert!(!answers[column].answers.is_empty(), "{row}: {cell}");
        }
        if covered(row) {
            assert!(rows.insert(row.into(), answers).is_none(), "{row} twice");
        }
    }
    rows
}

/// A refusal by the name of its error, as the table writes it, without what the error adds.
fn refusal(error: &StegoError) -> Answer {
    refused(format!("{error:?}").split('(').next().unwrap())
}

/// What `length` does with `file`, whether the file is refused as it is opened or as it is
/// written, and the new file's header where one is written.
fn done(case: &Case, length: Length) -> (Answer, Vec<u8>) {
    let file = &case.file;
    let content = Content::text("c").unwrap();
    let settings = Settings {
        length,
        ..Settings::from_profile(case.profile).unwrap()
    };
    let cover = match Cover::new(file.clone()) {
        Ok(cover) => cover,
        Err(error) => return (refusal(&error), Vec::new()),
    };
    let secret = Secret {
        content: &content,
        password: &password("a public test password"),
    };
    let room = fit(&[&cover], &settings, &content, None).err();
    match hide(&[&cover], &settings, secret, None, &mut TestRandom(17)) {
        Err(error) => {
            assert_eq!(room, Some(error), "the room and the job say the same");
            (refusal(&error), Vec::new())
        }
        Ok(done) => {
            assert_eq!(room, None, "the room and the job say the same");
            let new = &done.files()[0];
            let same = cover.notices(&settings).contains(&Notice::SameLength);
            assert!(!same || new.len() == file.len(), "{}", case.row);
            (if same { Same } else { New }, header(new).to_vec())
        }
    }
}

/// `file` up to its first scan's data.
fn header(file: &[u8]) -> &[u8] {
    let mut at = 2;
    while file[at..at + 2] != [0xFF, 0xDA] {
        // Zeros between two segments (H19) belong to neither.
        at += match file[at] {
            0 => 1,
            _ => 2 + usize::from(u16::from_be_bytes([file[at + 2], file[at + 3]])),
        };
    }
    &file[..at]
}

/// A row's file, and for the settings whose cells name several answers the one that holds.
struct Case {
    row: &'static str,
    file: Vec<u8>,
    profile: &'static str,
    holds: Vec<(&'static str, Answer)>,
    /// Whether only the settings of `holds` are tried: the file is another row's as well.
    partly: bool,
}

fn case(row: &'static str, file: Vec<u8>) -> Case {
    Case {
        row,
        file,
        profile: "standard/frozen1/uerd",
        holds: Vec::new(),
        partly: false,
    }
}

impl Case {
    fn holds(mut self, setting: &'static str, answer: Answer) -> Self {
        self.holds.push((setting, answer));
        self
    }

    /// Tries `setting` alone, which must give `answer`: a condition of the row's cell that comes
    /// from another row's item in the file.
    fn only(self, setting: &'static str, answer: Answer) -> Self {
        Self {
            partly: true,
            ..self.holds(setting, answer)
        }
    }

    fn under(mut self, profile: &'static str) -> Self {
        self.profile = profile;
        self
    }
}

/// Holds every case to its row, and every answer of the rows' cells to a case.
fn check(cases: &[Case]) {
    let rows = rows();
    let mut wrong = Vec::new();
    let mut met: BTreeMap<(&str, usize), Vec<&Answer>> = BTreeMap::new();
    for case in cases {
        let row = case.row;
        for (column, (setting, length)) in COLUMNS.into_iter().zip(Length::ALL).enumerate() {
            let Cell { answers, bare } = &rows[row][column];
            let seen = met.entry((row, column)).or_default();
            let chosen = case.holds.iter().find(|(name, _)| *name == setting);
            let expected = match (answers.as_slice(), chosen) {
                (_, None) if case.partly => continue,
                ([only], None) => only,
                (several, Some((_, answer))) if several.contains(answer) => answer,
                _ => panic!("{row}, {setting}: which of {answers:?} holds?"),
            };
            seen.push(expected);
            let (found, new) = done(case, length);
            if *expected != found {
                wrong.push(format!(
                    "{row}, {setting}: {expected:?} in the table, {found:?}"
                ));
            } else if *bare && new != header(&case.file) {
                wrong.push(format!("{row}, {setting}: the header changed"));
            }
        }
    }
    for ((row, column), seen) in met {
        for answer in &rows[row][column].answers {
            if !seen.contains(&answer) {
                let setting = COLUMNS[column];
                wrong.push(format!("{row}, {setting}: no file for {answer:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

fn main_image() -> Vec<u8> {
    photo_bytes(320, 240, 11, 0)
}

fn small(width: u16, height: u16) -> Vec<u8> {
    photo_bytes(width, height, 12, 0)
}

/// `main` with `tail` after its end.
fn followed_by(tail: &[u8]) -> Vec<u8> {
    [&main_image(), tail].concat()
}

/// `photo` with `extra` between its last block and its end marker.
fn before_end(photo: &[u8], extra: &[u8]) -> Vec<u8> {
    let end = primary_end(photo) - 2;
    [&photo[..end], extra, &photo[end..]].concat()
}

/// `photo` with the bytes at the first `from` replaced by `to`.
fn replaced(mut photo: Vec<u8>, from: &[u8], to: &[u8]) -> Vec<u8> {
    let at = photo.windows(from.len()).position(|w| w == from).unwrap();
    photo[at..at + to.len()].copy_from_slice(to);
    photo
}

/// `photo` with every second one of its restart intervals that is coded as `from` coded as `to`.
fn every_other(photo: &[u8], from: &[u8; 2], to: &[u8]) -> Vec<u8> {
    let interval = |at: usize| {
        let marker = |at: usize| photo[at] == 0xFF && (0xD0..=0xD7).contains(&photo[at + 1]);
        at + 6 < photo.len() && marker(at) && photo[at + 2..at + 4] == *from && marker(at + 4)
    };
    let (mut out, mut at, mut count) = (Vec::new(), 0, 0);
    while at < photo.len() {
        if interval(at) {
            count += 1;
            out.extend(&photo[at..at + 2]);
            out.extend(if count % 2 == 0 { &from[..] } else { to });
            at += 4;
        } else {
            out.push(photo[at]);
            at += 1;
        }
    }
    assert!(count > 100, "{count} flat intervals");
    out
}

fn grey(width: u16, height: u16) -> Vec<u8> {
    let count = u32::from(width) * u32::from(height);
    let pixels: Vec<u8> = (0..count).map(|i| (i * 7 % 251) as u8).collect();
    let mut bytes = Vec::new();
    Encoder::new(&mut bytes, 90)
        .encode(&pixels, width, height, ColorType::Luma)
        .unwrap();
    bytes
}

/// J1 to J16, the coded image.
#[test]
fn each_setting_does_with_a_coded_image_what_the_table_says() {
    let restarts = photo_bytes(320, 240, 13, 10);
    let scan = [0xFF, 0xDA];
    let sos = main_image().windows(2).position(|w| w == scan).unwrap();
    let mut se_zero = main_image();
    se_zero[sos + 12] = 0;
    // One flat block: DC 0 and an end of block; four runs of sixteen zeros in its place.
    let mut flat = Vec::new();
    Encoder::new(&mut flat, 90)
        .encode(&[128; 64], 8, 8, ColorType::Luma)
        .unwrap();
    let end = primary_end(&flat);
    let coded = [0x3F, 0xCF, 0xF9, 0xFF, 0x00, 0x3F, 0xE7];
    let longer = [&flat[..end - 3], &coded[..], &EOI].concat();
    // The luminance table without a code for size 10 after fifteen zeros, which no block needs:
    // the end of the standard table's symbols, with one that no photo of 8 bits has in its place.
    let lacking = replaced(main_image(), &[0xF9, 0xFA], &[0xF9, 0x0B]);
    let half = main_image().len() / 2;
    // Zeros after the image, which `strict` keeps in their place.
    let with_zeros = |photo: &[u8]| [photo, &[0; 777]].concat();
    let unknown = |photo: &[u8]| [photo, b"some private trailer"].concat();
    let progressive = include_bytes!("data/progressive.jpg");
    // Intervals of one unit, whose flat ones take 14 bits, 28 03 with two one-bits of padding:
    // the same with other padding, or with a run of sixteen zeros before the first block's end.
    let flat = half_flat_bytes(320, 240, 16, 1);
    let padded = |coded: [u8; 2]| every_other(&flat, &[0x28, 0x03], &coded);
    let zrls = every_other(&flat, &[0x28, 0x03], &[0x3F, 0xCD, 0x00, 0x7F]);
    let kept = || refused("LengthNotKept");
    check(&[
        case("J1", main_image()).holds("strict", New),
        case("J1", with_zeros(&main_image())).only("strict", Same),
        case("J2", restarts.clone()).holds("strict", New),
        case("J2", with_zeros(&restarts)).only("strict", Same),
        // 120 intervals: the marker after the last would be RST7.
        case("J3", before_end(&restarts, &[0xFF, 0xD7])),
        case("J4", include_bytes!("data/three-scans.jpg").to_vec()),
        case("J5", grey(320, 240))
            .holds("strict", New)
            .holds("auto", New),
        case("J5", with_zeros(&grey(320, 240))).only("strict", kept()),
        case("J5", unknown(&grey(320, 240))).only("auto", kept()),
        case("J6", progressive.to_vec()).holds("auto", New),
        case("J6", unknown(progressive)).only("auto", kept()),
        case("J7", replaced(main_image(), &[0xFF, 0xC0], &[0xFF, 0xC9])),
        case("J8", se_zero),
        case("J9", longer),
        case("J10", lacking).under("standard/full/uerd"),
        case("J11", main_image()[..half].to_vec()),
        case("J12", before_end(&main_image(), &[0xFF, 0x00])),
        case("J13", padded([0x28, 0x00])).holds("strict", New),
        case("J13", with_zeros(&padded([0x28, 0x00]))).only("strict", Same),
        case("J14", zrls.clone()).holds("strict", New),
        case("J14", with_zeros(&zrls)).only("strict", Same),
        case("J15", padded([0x28, 0x01])).holds("strict", New),
        case("J15", with_zeros(&padded([0x28, 0x01]))).only("strict", Same),
        case("J16", before_end(&main_image(), b"AF 0x31 log")),
    ]);
}

/// H1 to H22, the header.
#[test]
fn each_setting_does_with_a_header_what_the_table_says() {
    let main = main_image();
    let packed = |marker: u8, body: &[u8]| with_segment(&main, marker, body);
    let restarts = photo_bytes(320, 240, 13, 10);
    let places = restart_places(&restarts);
    let table = restart_table(&places);
    let followed = with_segment(&restarts, 0xEA, &table);
    let image = |length: &str| item("image/jpeg", "Primary", length);
    let of_length = |length: &str| image(&format!("Item:Length=\"{length}\""));
    let gain_map = item("image/jpeg", "GainMap", "Item:Length=\"5000\"");
    // The file's length as Qualcomm's debug metadata holds it.
    let counted = packed(0xE4, b"QTI Debug Metadata\0\0\0\0\0");
    let length = u32::try_from(counted.len()).unwrap().to_le_bytes();
    let counted = replaced(
        counted,
        b"QTI Debug Metadata\0",
        &[b"QTI Debug Metadata\0", &length[..]].concat(),
    );
    let video = "<Camera:MotionPhoto>1</Camera:MotionPhoto>";
    // The main image's length is another's, a fault before the video.
    let behind = packed(0xE1, &packet(&image("Item:Length=\"1234\""), video));
    let lens_blur =
        b"http://ns.adobe.com/xap/1.0/\0<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF \
        xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description \
        xmlns:GImage=\"http://ns.google.com/photos/1.0/image/\" GImage:Mime=\"image/jpeg\"/>\
        </rdf:RDF></x:xmpmeta>";
    let rating = b"http://ns.adobe.com/xap/1.0/\0<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF \
        xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description \
        xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" xmp:Rating=\"4\"/></rdf:RDF></x:xmpmeta>";
    let note = exif_with_maker("Acme", "A1", |_| b"ACME\0a note of unknown layout".to_vec());
    let vendor = with_segment(&packed(0xE7, b"HUAWEI\0\0some"), 0xED, b"Photoshop 3.0\0");
    let first = 4 + usize::from(u16::from_be_bytes([main[4], main[5]]));
    check(&[
        case("H1", packed(0xE1, &exif_body("Apple", "iPhone 15"))),
        case("H2", packed(0xE1, b"Exif\0\0no TIFF header")),
        case("H3", packed(0xE1, &note)),
        case("H4", packed(0xE1, &with_thumbnail(&small(64, 48)))),
        case("H5", packed(0xE1, rating)),
        // The main image alone, its length true.
        case("H6", with_true_length(&main, 6, of_length)),
        case("H6", with_gain_map(&main, &small(64, 48))),
        case("H7", packed(0xE1, &packet(&image(""), video))),
        case("H8", packed(0xE1, lens_blur)),
        case("H9", packed(0xE2, b"ICC_PROFILE\0\x01\x01a profile")),
        case("H10", followed.clone()).holds("strict", New),
        case("H10", [&followed[..], &[0; 777]].concat()).only("strict", Same),
        case(
            "H11",
            with_segment(&restarts, 0xEA, &restart_table(&places[1..])),
        ),
        case("H12", with_segment(&followed, 0xEA, &table)),
        case("H13", packed(0xEB, b"JP\0\x01\0\0\0\x01\0\0\0\x10jumb")),
        case("H14", counted),
        case("H15", vendor),
        case(
            "H16",
            with_segment(
                &with_extra(&main, &small(64, 48)),
                0xE2,
                &mpf_body(0, &[(0, 0)]),
            ),
        ),
        case("H17", before_end(&main, b"\xFF\xFE\x00\x06note")),
        case(
            "H18",
            canon_decision(&main, b"\xFF\xFF\xFF\xFF\x03\0\0\0\x14\0\0\0"),
        ),
        case("H19", [&main[..first], &[0, 0], &main[first..]].concat()),
        case(
            "H20",
            packed(0xE1, &packet(&format!("{}{gain_map}", image("")), "")),
        ),
        case("H21", packed(0xE1, &packet(&image(""), ""))),
        case("H22", behind.clone()),
        // The same where the index of images misses its image as well, or unknown data follows.
        case("H22", with_segment(&behind, 0xE2, &mpf_body(1, &[(9, 99)]))),
        case("H22", [&behind[..], b"some private trailer"].concat()),
    ]);
}

/// `main` with `map` after it, in an MPF index and in an XMP container with both true lengths.
fn with_gain_map(main: &[u8], map: &[u8]) -> Vec<u8> {
    let photo = |length: usize| {
        let items = item(
            "image/jpeg",
            "Primary",
            &format!("Item:Length=\"{length:06}\""),
        ) + &item(
            "image/jpeg",
            "GainMap",
            &format!("Item:Length=\"{}\"", map.len()),
        );
        with_extra(&with_segment(main, 0xE1, &packet(&items, "")), map)
    };
    let length = photo(0).len() - map.len();
    photo(length)
}

/// An EXIF block whose second directory holds a thumbnail.
fn with_thumbnail(thumbnail: &[u8]) -> Vec<u8> {
    let mut body = b"Exif\0\0II\x2a\0\x08\0\0\0\0\0\x0e\0\0\0\x03\0".to_vec();
    // Compression 6 (a JPEG), where it starts and its length.
    let at = 14 + 2 + 3 * 12 + 4;
    for (tag, value) in [(0x0103_u16, 6), (0x0201, at), (0x0202, thumbnail.len())] {
        body.extend(tag.to_le_bytes());
        body.extend(4_u16.to_le_bytes());
        body.extend(1_u32.to_le_bytes());
        body.extend(u32::try_from(value).unwrap().to_le_bytes());
    }
    body.extend([0; 4]);
    body.extend(thumbnail);
    body
}

/// X1 to X10, the images and previews after the main one.
#[test]
fn each_setting_does_with_images_after_the_main_one_what_the_table_says() {
    let extra = small(64, 48);
    let one = with_extra(&main_image(), &extra);
    let (base, entries) = mpf_entries(&one);
    // Where the size and the offset of entry `i` stand.
    let field = |i: usize, offset: usize| base + 8 + 2 + 2 * 12 + 4 + 16 * i + 4 + offset;
    let changed = |i: usize, offset: usize, value: u32| {
        let mut bytes = one.clone();
        bytes[field(i, offset)..][..4].copy_from_slice(&value.to_be_bytes());
        bytes
    };
    let (size, offset) = entries[1];
    let covering = [&changed(1, 0, size + 16)[..], &[0x5A; 16]].concat();
    let odd = with_extra(&photo_bytes(321, 241, 15, 0), &small(161, 121));
    check(&[
        case("X1", one.clone()),
        case("X2", with_extra(&main_image(), &small(320, 240))),
        case("X3", odd),
        case("X4", changed(0, 0, 777)),
        case("X5", changed(1, 4, offset + 1)),
        case("X6", covering),
        case("X7", sony_with_preview(4095).0),
        case("X8", om_photo(80).0),
        case("X9", sony_with_hidden(4095).0),
        case("X10", changed(1, 4, offset / 2)),
    ]);
}

/// C1 to C11, the cameras' own layouts and the memory they leave.
#[test]
fn each_setting_does_with_a_camera_s_layout_what_the_table_says() {
    let to_sector = |end: usize| end.next_multiple_of(512) - end;
    let zeros = move |end: usize| vec![0; to_sector(end)];
    // An earlier photo's bytes, no value more than twice in a row.
    let memory = move |end: usize| -> Vec<u8> {
        (0..to_sector(end)).map(|i| (i * 37 % 251) as u8).collect()
    };
    // The S9 fills up to 8 bytes with ones, clears to the next 256 and leaves the rest.
    let half_cleared = move |value: Option<u8>| {
        move |end: usize| -> Vec<u8> {
            let ones = end.next_multiple_of(8);
            let zeros = ones.next_multiple_of(256);
            (end..end + to_sector(end))
                .map(|at| match at {
                    at if at < ones => 0xFF,
                    at if at < zeros => 0,
                    at => value.unwrap_or((at * 37 % 251) as u8),
                })
                .collect()
        }
    };
    let nikon = preview_after("NIKON CORPORATION", "NIKON D7500", zeros);
    let rest = vec![0x5A; to_sector(nikon.len())];
    let canon = with_segment(&main_image(), 0xE1, &exif_body("Canon", "Canon EOS R5"));
    let contradicting = with_extra(&canon, &small(64, 48));
    let (base, entries) = mpf_entries(&contradicting);
    let offset = base + 8 + 2 + 2 * 12 + 4 + 16 + 8;
    let mut contradicting = contradicting.clone();
    contradicting[offset..offset + 4].copy_from_slice(&(entries[1].1 + 1).to_be_bytes());
    let oneplus = with_segment(&main_image(), 0xE1, &exif_body("OnePlus", "KB2003"));
    let mut buffer: Vec<u8> = (0..256 * 1024 - 2).map(|i| (i * 7 % 251) as u8).collect();
    buffer.extend(EOI);
    let tail: Vec<u8> = (0..4096_u32)
        .map(|i| [0, 0xFF, 0, 0xFF, 0x3C][(i * i % 97 % 5) as usize])
        .collect();
    check(&[
        case("C1", nikon.clone()),
        case(
            "C2",
            preview_after("Panasonic", "DC-S9", half_cleared(None)),
        )
        .holds("free", refused("Layout")),
        case(
            "C2",
            preview_after("Panasonic", "DC-S9", half_cleared(Some(0xFF))),
        )
        .holds("free", New),
        case("C3", preview_after("Canon", "Canon EOS R5", memory)).holds("free", refused("Layout")),
        case(
            "C3",
            preview_after("Canon", "Canon EOS R5", |end| vec![0xFF; to_sector(end)]),
        )
        .holds("free", New),
        case("C4", preview_after("FUJIFILM", "X-T5", zeros)).holds("strict", Same),
        case("C4", preview_after("FUJIFILM", "X-T5", memory))
            .holds("strict", refused("TrailingData")),
        case("C5", preview_after("Panasonic", "DC-GH6", zeros)),
        case("C6", [&nikon[..], &rest].concat()).holds("free", refused("Layout")),
        case("C6", [&nikon[..], &vec![0; rest.len()]].concat()).holds("free", New),
        case("C7", two_previews(b"not one value")),
        case(
            "C8",
            preview_after("Panasonic", "DC-FZ1000", |_| Vec::new()),
        ),
        case("C9", [&oneplus[..], &buffer].concat()),
        case("C10", followed_by(&tail)),
        case("C11", contradicting),
    ]);
}

/// A photo with two images after it, `gap` between them.
fn two_previews(gap: &[u8]) -> Vec<u8> {
    let (main, extra) = (main_image(), small(64, 48));
    let primary = main.len() + 4 + mpf_body(0, &[(0, 0); 2]).len();
    let size = extra.len() as u32;
    let first = (primary - 10) as u32;
    let second = first + size + gap.len() as u32;
    let body = mpf_body(primary as u32, &[(first, size), (second, size)]);
    [&with_segment(&main, 0xE2, &body)[..], &extra, gap, &extra].concat()
}

/// T1 to T18, other data after the image.
#[test]
fn each_setting_does_with_data_after_the_image_what_the_table_says() {
    let time = sef_trailer(0x0a01_0000, b"Image_UTC_Data", b"1660424921000");
    let other = sef_trailer(0x0b40_0000, b"Some_Other_Data", b"\x01\x02");
    let mut broken = time.clone();
    let directory = broken.len() - 8;
    broken[directory] ^= 0x40;
    let pixel: Vec<u8> = [&b"aecDebug"[..], b"afDebug", b"awbDebug"]
        .iter()
        .flat_map(|name| [name, &[1, 42][..]].concat())
        .collect();
    let trace = [&[0; 40][..], b"hdrdsp log\x32\0\0\0ctrace\0\0"].concat();
    let edits = b"\x1c\x02\xd1\0\x04\0\0\0\x5a\0\0\0\0\0\0\x0ccbipcbbl";
    let samsung = with_segment(
        &main_image(),
        0xE1,
        &exif_body("samsung", "Galaxy S25 Ultra"),
    );
    let expert = sef_trailer(0x0c61_0000, b"Camera_Capture_Mode_Info", b"101");
    let random: Vec<u8> = (1..=16_u8).map(|i| i.wrapping_mul(157)).collect();
    let boxes = |brand: &[u8]| [b"\0\0\0\x18ftyp", brand, b"\0\0\0\0", brand, b"isom"].concat();
    let png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\x01\x40\0\0\0\xf0\x08\x02\0\0\0";
    check(&[
        case("T1", followed_by(&[0; 777])),
        case("T2", followed_by(&time)),
        case("T3", followed_by(&other)),
        case("T4", followed_by(&broken)),
        case("T5", followed_by(&pixel)),
        case("T6", followed_by(&trace)),
        case("T7", followed_by(edits)),
        case("T8", followed_by(b"OPPO A40m{\"a\":1}jxrs\x14\0\0\0")),
        case("T9", followed_by(&random)),
        case("T10", followed_by(&small(64, 48))),
        case("T11", followed_by(b"HiHonor_Bokeh and its data")),
        case("T12", followed_by(b"<camera>a text trailer</camera>")),
        case("T13", followed_by(&[0xD9; 1209])),
        // A copy of the scene over half its size each way.
        case("T14", followed_by(&small(320, 240)))
            .holds("plain", refused("SecondPicture"))
            .holds("strict", refused("SecondPicture"))
            .holds("always", refused("SecondPicture"))
            .holds("auto", refused("SecondPicture"))
            .holds("free", refused("SecondPicture")),
        // A small one with other data after it is data like any other.
        case(
            "T14",
            followed_by(&[&small(64, 48)[..], b"raw data"].concat()),
        )
        .holds("plain", refused("NotPlain"))
        .holds("strict", refused("TrailingData"))
        .holds("always", Same)
        .holds("auto", Same)
        .holds("free", refused("Layout")),
        case("T15", followed_by(&boxes(b"heic"))),
        case("T16", followed_by(&boxes(b"mp42"))),
        case("T17", followed_by(png)),
        case("T18", followed_by(b"\x01\x02some private trailer")),
        case("T19", [&samsung[..], &expert].concat()),
    ]);
}

/// The rows are told apart by section above; one that none of them names would go unseen.
#[test]
fn every_row_of_the_table_has_a_file() {
    let own = include_str!("deviations.rs");
    for row in rows().keys() {
        let quoted = format!("\"{row}\",");
        assert!(own.contains(&quoted), "{row}: no file");
    }
}
