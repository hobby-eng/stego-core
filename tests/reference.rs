//! Photos this crate writes, read by `tests/reference/records.py`: a reader written from the
//! description of the format that shares nothing with the crate, down to the libraries under it.
//! The expected answers come from what was hidden, never from the crate's own reader. Left out of
//! the ordinary runs, which check the kept answers of the same script instead:
//! `cargo test --test reference -- --ignored`, with `tests/reference/requirements-records.txt`
//! installed for `python3`.
#![cfg(feature = "jpeg")]
#![allow(
    clippy::unwrap_used,
    reason = "the helpers fail the test on a broken fixture"
)]
#![allow(
    clippy::disallowed_methods,
    reason = "the independent reader takes its photos from files"
)]

#[path = "support/photos.rs"]
mod photos;

use jpeg_encoder::{ColorType, Encoder, SamplingFactor};
use photos::{TestRandom, photo, styled};
use std::fmt::Write as _;
use std::path::PathBuf;
use std::process::Command;
use stego_core::{
    Addition, Content, Cover, Kind, Password, Place, Secret, Settings, SiteRule, WorkFactor,
    extend, hide,
};

/// A password as the script takes it: the text, `*PIM*MEMORY` after it where they are not 0.
const FRONT: &str = "Ёлка № 1 public";
const BEHIND: &str = "public test password two*1*1";

fn password(text: &str) -> Password {
    let mut fields = text.split('*');
    let password = Password::new(fields.next().unwrap()).unwrap();
    let mut number = || fields.next().map_or(0, |n| n.parse().unwrap());
    let (pim, memory) = (number(), number());
    password.with_work(WorkFactor::new(pim, memory).unwrap())
}

/// The answer the script must give for `content`.
fn shown(content: &Content) -> String {
    let data: String = content.bytes().iter().map(|b| format!("{b:02x}")).collect();
    match content.kind() {
        Kind::Text => format!("text:{data}"),
        Kind::File => format!("file:{}:{data}", content.name()),
    }
}

/// The photos and the script's list of what to read in them.
struct Cases {
    folder: PathBuf,
    list: String,
}

impl Cases {
    /// Notes that `password` must get `expected` from `files`.
    fn expect(&mut self, name: &str, files: &[&str], password: &str, expected: &str) {
        let files = files.join(",");
        writeln!(self.list, "{name}|{files}|{password}|{expected}").unwrap();
    }

    /// Writes `secret` into `covers` under `profile`, a decoy in front of it where one is given,
    /// and gives the names of the new files: `NAME-0.jpg` and so on.
    fn write(
        &self,
        name: &str,
        (covers, needed): (&[&Cover], Option<u8>),
        profile: &str,
        (secret, decoy): (&Content, Option<&Content>),
    ) -> Vec<String> {
        let settings = Settings {
            needed,
            workers: 4,
            ..Settings::from_profile(profile).unwrap()
        };
        let (front, behind) = (password(FRONT), password(BEHIND));
        let secret = Secret {
            content: secret,
            password: if decoy.is_some() { &behind } else { &front },
        };
        let decoy = decoy.map(|content| Secret {
            content,
            password: &front,
        });
        let done = hide(covers, &settings, secret, decoy, &mut TestRandom(91)).unwrap();
        (0..)
            .zip(done.files())
            .map(|(i, file)| self.save(&format!("{name}-{i}.jpg"), file))
            .collect()
    }

    fn save(&self, name: &str, file: &[u8]) -> String {
        std::fs::write(self.folder.join(name), file).unwrap();
        name.to_owned()
    }

    fn load(&self, name: &str) -> Cover {
        Cover::new(std::fs::read(self.folder.join(name)).unwrap()).unwrap()
    }

    /// A message alone in one photo.
    fn alone(&mut self, name: &str, cover: &Cover, profile: &str, content: &Content) {
        let files = self.write(name, (&[cover], None), profile, (content, None));
        self.expect(name, &[&files[0]], FRONT, &shown(content));
    }

    /// A secret and a decoy in one photo, each under its password; the nested mode's secret opens
    /// through its decoy.
    fn pair(&mut self, name: &str, cover: &Cover, profile: &str) {
        // Long enough for the nested mode, whose secret takes the padding of its decoy.
        let decoy = Content::text(&"a decoy with nothing to say. ".repeat(12)).unwrap();
        let secret = Content::text("the secret").unwrap();
        let files = self.write(name, (&[cover], None), profile, (&secret, Some(&decoy)));
        self.expect(name, &[&files[0]], FRONT, &shown(&decoy));
        let nested = profile.starts_with("nested");
        let key = if nested {
            format!("{FRONT}>{BEHIND}")
        } else {
            BEHIND.to_owned()
        };
        let name = format!("{name}-secret");
        self.expect(&name, &[&files[0]], &key, &shown(&secret));
    }
}

/// Every mode, every rule and the photos whose coefficients are laid out differently: blocks that
/// pad the image, restart markers, chroma of a quarter, no chroma, several scans, progressive.
fn single_photos(cases: &mut Cases) {
    let text = Content::text("a public test message, §1").unwrap();
    let file = Content::file("заметка.bin", (0..=255).collect()).unwrap();
    let padded = styled(333, 251, 71, SamplingFactor::F_2_2, 9);
    cases.alone("padded", &padded, "standard/frozen1/uerd", &file);
    let wide = styled(410, 251, 72, SamplingFactor::F_2_1, 0);
    cases.alone("wide", &wide, "decoy/grow1/uerd", &text);
    cases.alone("nested-alone", &wide, "nested/keep2/uerd", &text);
    let pixels: Vec<u8> = (0..330 * 250).map(|i: u32| (i * 7 % 251) as u8).collect();
    let mut grey = Vec::new();
    Encoder::new(&mut grey, 90)
        .encode(&pixels, 330, 250, ColorType::Luma)
        .unwrap();
    let grey = Cover::new(grey).unwrap();
    cases.alone("grey", &grey, "standard/grow1/uerd", &text);
    let short = Content::text("c").unwrap();
    let scans = Cover::new(include_bytes!("data/three-scans.jpg").to_vec()).unwrap();
    cases.alone("three-scans", &scans, "standard/frozen1/uerd", &short);
    let progressive = Cover::new(include_bytes!("data/progressive.jpg").to_vec()).unwrap();
    cases.alone("progressive", &progressive, "standard/frozen1/uerd", &short);
    let large = photo(480, 360, 73);
    // A secret behind a decoy takes a twentieth of the bits its photo's rate gives.
    cases.pair("decoy", &large, "decoy/grow1/uerd,rate=0.15");
    cases.pair("nested", &large, "nested/frozen1/uerd");
    // The separate mode writes a standard record and one of its own layer, so nine photos hold
    // both layers under every rule.
    for rule in SiteRule::ALL {
        let name = format!("separate-{}", rule.name());
        cases.pair(&name, &large, &format!("separate/{}/uerd", rule.name()));
    }
    let nothing = "another public password";
    cases.expect("wrong-password", &["decoy-0.jpg"], nothing, "nothing");
}

/// Sets read whole, in another order, with a photo twice or missing, after a photo was added and
/// after one was made again.
fn sets(cases: &mut Cases) {
    let covers: Vec<Cover> = (0_u16..4)
        .map(|i| photo(320 + 16 * i, 240, 80 + u64::from(i)))
        .collect();
    let first: Vec<&Cover> = covers[..3].iter().collect();
    let profile = "standard/frozen1/uerd";
    let long = Content::text(&"a message cut over three photos. ".repeat(20)).unwrap();
    let whole = shown(&long);
    let split = cases.write("split", (&first, None), profile, (&long, None));
    let [a, b, c] = [0, 1, 2].map(|i| split[i].as_str());
    cases.expect("split", &[a, b, c], FRONT, &whole);
    cases.expect("split-turned", &[c, a, b], FRONT, &whole);
    cases.expect("split-twice", &[b, a, b, c], FRONT, &whole);
    cases.expect("split-short", &[c, a], FRONT, "incomplete:2/3");
    cases.expect("split-same", &[a, a], FRONT, "incomplete:1/3");
    let some = cases.write("some", (&first, Some(2)), profile, (&long, None));
    let [a, b, c] = [0, 1, 2].map(|i| some[i].as_str());
    cases.expect("some", &[a, b, c], FRONT, &whole);
    cases.expect("some-pair", &[c, a], FRONT, &whole);
    cases.expect("some-short", &[b, b], FRONT, "incomplete:1/2");
    // A fourth photo, then the first one's part written again into another photo.
    let old = [cases.load(b), cases.load(c)];
    let front = password(FRONT);
    for (name, place) in [("added", Place::Next), ("again", Place::Number(1))] {
        let addition = Addition {
            photos: &[&old[0], &old[1]],
            photo: &covers[3],
            password: &front,
            behind: None,
            place,
        };
        let settings = Settings::from_profile(profile).unwrap();
        let grown = extend(&addition, &settings, &mut TestRandom(92)).unwrap();
        cases.save(&format!("{name}.jpg"), grown.file());
    }
    cases.expect("added", &["added.jpg", a], FRONT, &whole);
    cases.expect("added-spare", &[c, "added.jpg", a, b], FRONT, &whole);
    cases.expect("again", &["again.jpg", b], FRONT, &whole);
    cases.expect("again-old", &["again.jpg", a], FRONT, "incomplete:1/2");
}

#[test]
#[ignore = "needs python3 with tests/reference/requirements-records.txt"]
fn an_independent_reader_opens_what_every_mode_and_set_wrote() {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("reference");
    std::fs::create_dir_all(&folder).unwrap();
    let mut cases = Cases {
        folder,
        list: String::new(),
    };
    single_photos(&mut cases);
    sets(&mut cases);
    std::fs::write(cases.folder.join("cases.txt"), &cases.list).unwrap();
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/reference/records.py");
    let run = Command::new("python3")
        .args(["-P", script, "read"])
        .arg(&cases.folder)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&run.stdout);
    let failed = String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "{said}{failed}");
    let count = cases.list.lines().count();
    assert_eq!(
        said.trim_end(),
        format!("{count} of {count} cases as expected")
    );
}
