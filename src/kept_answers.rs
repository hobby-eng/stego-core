//! The answers of `tests/reference/records.py`, a reader written from the description of the format
//! (docs/TECHNICAL.md, "The record byte by byte") that shares nothing with this crate, against the
//! crate's own steps: keys, order, coders, one record and every way a set of photos can be given.
//! The script printed `tests/reference/records.txt`; the crate never writes it.

use crate::algorithm::wetpaper;
use crate::coding::{BinaryReader, TernaryReader, low_bits, syndrome_bits};
use crate::keys::Keys;
use crate::parts::{Assembly, Part, assemble};
use crate::progress::Meter;
use crate::random::Random;
use crate::record::{associated, from_bits, open_padded, seal};
use crate::report::Layer;
use crate::sites::SiteRule;
use crate::{Cover, Kind, Password, StegoError, WorkFactor, threshold};

const ANSWERS: &str = include_str!("../tests/reference/records.txt");
/// Both hold the same coefficients, the second in progressive scans.
const PHOTOS: [&[u8]; 2] = [
    include_bytes!("../tests/data/three-scans.jpg"),
    include_bytes!("../tests/data/progressive.jpg"),
];
const LAYER: Layer = Layer::Separate;
const RULE: SiteRule = SiteRule::Ones10;

/// The answer called `name`.
fn answer(name: &str) -> &'static str {
    ANSWERS
        .lines()
        .find_map(|line| line.strip_prefix(name)?.strip_prefix(" = "))
        .unwrap_or_else(|| panic!("no answer {name}"))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Vec<u8> {
    text.as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

#[test]
fn keys_order_coders_and_a_record_are_the_independent_reader_s() {
    let covers = PHOTOS.map(|photo| Cover::new(photo.to_vec()).unwrap());
    for cover in &covers {
        assert_eq!(hex(cover.context()), answer("context"));
    }
    let context = covers[0].context();
    let password = Password::new("Ёлка № 1")
        .unwrap()
        .with_work(WorkFactor::new(0, 1).unwrap());
    let keys = Keys::derive(&password, context).unwrap();
    assert_eq!(hex(keys.root_bytes()), answer("root"));
    let lane = keys.layer(LAYER, RULE.id()).unwrap();
    assert_eq!(hex(lane.order_bytes()), answer("order-key"));
    assert_eq!(format!("{:016x}", lane.coder), answer("seed"));
    assert_eq!(hex(lane.cipher()), answer("cipher"));
    let order = lane.order(20, &Meter::idle()).unwrap();
    let shown: Vec<String> = order.iter().map(u32::to_string).collect();
    assert_eq!(shown.join(" "), answer("order"));
    // The values the script makes: 30,000 of -11 to 11.
    let values: Vec<i32> = (0..30_000_i64)
        .map(|i| ((i * i + 3 * i) % 23 - 11) as i32)
        .collect();
    let bits: Vec<u8> = values.iter().map(|&v| low_bits(v)).collect();
    let ternary = TernaryReader::new(&bits, lane.coder, &Meter::idle()).unwrap();
    let binary = BinaryReader::new(&bits, lane.coder, &Meter::idle()).unwrap();
    assert_eq!(hex(&from_bits(&ternary.read(832))), answer("ternary"));
    // Two whole segments of 1,024 bits and a rest in each layer.
    let long = from_bits(&ternary.read(4416));
    assert_eq!(hex(&long), answer("ternary-long"));
    assert_eq!(hex(&from_bits(&binary.read(832))), answer("binary"));
    let sites = (0_u64..)
        .zip(&values)
        .map(|(i, &v)| (3 * i + 1, wetpaper::magnitude_bit(v)));
    let words = wetpaper::syndrome(sites, lane.coder, 832);
    assert_eq!(
        hex(&from_bits(&syndrome_bits(&words, 832))),
        answer("hidden")
    );
    // The record the script sealed: a lone photo's part and its padding.
    let aad = associated(context, LAYER.id(), RULE.id(), 64);
    let (part, padding) = open_padded(&unhex(answer("record")), lane.cipher(), &aad).unwrap();
    assert!(!padding.is_empty() && padding.iter().all(|&b| b == 0x5A));
    let sealed = seal(&part, 64, lane.cipher(), &aad, &mut Scripted).unwrap();
    assert_eq!(hex(&sealed), answer("record"));
    let whole = assemble(vec![Part::parse(&part).unwrap()]).unwrap().outcome;
    assert_eq!(shown_as(&whole), answer("message"));
}

/// The script's nonce, 0 to 23, and its padding, every byte 0x5A.
struct Scripted;

impl Random for Scripted {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), StegoError> {
        out.fill(0x5A);
        out.iter_mut().zip(0..24).for_each(|(byte, i)| *byte = i);
        Ok(())
    }
}

/// An answer the file holds and no test reads would only seem to be checked. The parts are read
/// through the sets that name them, and every set is.
#[test]
fn every_kept_answer_is_compared() {
    let source = include_str!("kept_answers.rs");
    let sets: Vec<&str> = ANSWERS.lines().filter(|l| l.starts_with("set ")).collect();
    for line in ANSWERS.lines().filter(|line| !line.starts_with("set ")) {
        let (name, _) = line.split_once(" = ").unwrap();
        let compared = match name.strip_prefix("part ") {
            Some(part) => sets.iter().any(|set| {
                let (names, _) = set.split_once(" = ").unwrap();
                names.split(' ').any(|name| name == part)
            }),
            None => source.contains(&format!("answer(\"{name}\")")),
        };
        assert!(compared, "{name}");
    }
}

/// An assembly in the script's words.
fn shown_as(outcome: &Assembly) -> String {
    match outcome {
        Assembly::Complete(content) => {
            let data = hex(content.bytes());
            match content.kind() {
                Kind::Text => format!("text:{data}"),
                Kind::File => format!("file:{}:{data}", content.name()),
            }
        }
        Assembly::Incomplete { found, needed } => format!("incomplete:{found}/{needed}"),
        Assembly::Conflict(_) => "conflict".into(),
        Assembly::Unsupported => "unsupported".into(),
        Assembly::Memory => "memory".into(),
    }
}

/// Shortage, repeats, another order, a piece, a share or a nonce changed, two parts under one
/// number: for each choice of photos the script gives the message or the refusal.
#[test]
fn every_choice_of_a_set_s_photos_answers_as_the_independent_reader() {
    let mut choices = 0;
    for line in ANSWERS.lines().filter(|line| line.starts_with("set ")) {
        let (name, expected) = line.split_once(" = ").unwrap();
        let parts = name[4..].split(' ').enumerate().map(|(photo, part)| {
            Part::parse(&unhex(answer(&format!("part {part}"))))
                .unwrap()
                .at(photo)
        });
        let found = assemble(parts.collect()).unwrap().outcome;
        assert_eq!(shown_as(&found), expected, "{name}");
        choices += 1;
    }
    assert_eq!(choices, 19);
}

#[test]
fn a_further_photo_of_a_set_gets_the_part_the_independent_writer_gave_it() {
    let payload = |i: usize| unhex(&answer(&format!("part k{i}"))[2 * 21..]);
    let have: Vec<(usize, Vec<u8>)> = [4, 0, 2].map(|i| (i, payload(i))).to_vec();
    let have: Vec<(usize, &[u8])> = have.iter().map(|(i, p)| (*i, p.as_slice())).collect();
    for new in [1, 3, 5] {
        let made = threshold::issue(&have, new).unwrap();
        assert_eq!(made[..], payload(new)[..], "{new}");
    }
}
