# stego-core

[![CI](https://github.com/hobby-eng/stego-core/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/hobby-eng/stego-core/actions/workflows/ci.yml)
[![RustSec audit](https://github.com/hobby-eng/stego-core/actions/workflows/audit.yml/badge.svg)](https://github.com/hobby-eng/stego-core/actions/workflows/audit.yml)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue)](#license)
[![Version](https://img.shields.io/badge/dynamic/toml?url=https%3A%2F%2Fraw.githubusercontent.com%2Fhobby-eng%2Fstego-core%2Fmain%2FCargo.toml&query=%24.package.version&label=version)](CHANGELOG.md)

> [!WARNING]
> **Research prototype, not ready for production.** This version holds every mode, site rule, cost model and cost tuning that the detectability measurements compare, so that the measurements test this code itself; which of them hides well is not known yet. The release after the measurements keeps only those that pass. The code, the API, the defaults and the record format will still change, files written now may not open in later versions, and no independent cryptographer has reviewed it. Do not rely on it for anything you cannot afford to lose, and keep the originals.

stego-core hides a text or a file in ordinary JPEG photos, protected by a password. Only someone with the password finds the message; to everyone else the photo is meant to look and open as before, which the detectability measurements are still to show. It is the core library of the StegoCode program and works offline: it opens no file, network connection or clock of its own.

It is not tied to one method. It holds four modes (standard, decoy, nested, separate), nine site rules, four cost models and their tuning, each selectable on its own or together as a profile, and it can spread one message over several photos, needing all of them or any k of n. It also follows how each camera and phone builds its files: a photo is taken only if the core writes it back to the very same bytes, with its own tables, its metadata, the previews and gain maps after the image and its encoder's habits, such as padding bits and restart markers. So a written photo stays as close to the original as the format allows: it keeps all of that, changes only what the message needs and, on request, keeps the original's exact length.

Start with [the example below](#use-from-rust), then [How it works](docs/TECHNICAL.md), which explains every algorithm; the [documentation index](docs/README.md) lists the other guides. [Checked devices](docs/DEVICES.md) lists the 5,973 phone, tablet, camera, action camera and drone models whose photos were checked, 5,651 of them accepted in full.

## Contents

| What it is                                            | Using it                        |
| ----------------------------------------------------- | ------------------------------- |
| [What it does](#what-it-does)                         | [Use from Rust](#use-from-rust) |
| [Several photos](#several-photos)                     | [Limits](#limits)               |
| [Passwords](#passwords)                               | [Platforms](#platforms)         |
| [Protection while it runs](#protection-while-it-runs) | [Reviews](#reviews)             |
|                                                       | [License](#license)             |

## What it does

- **Standard mode.** One message per photo, written with ±1 changes of the photo's own JPEG coefficients. A syndrome-trellis code (STC) chooses the fewest and least visible changes.
- **Decoy mode.** A decoy message with its own password, and the real secret hidden in the directions of the decoy's changes (a wet-paper code). Whoever has only the decoy password sees the decoy, and the design is that they cannot tell whether a secret exists: a decoy written alone looks the same (its proof is still to be written, see the roadmap).
- **Nested mode.** The decoy is a standard record that always keeps a quarter of its body as padding; the secret, sealed under its own password, sits in that padding. Opening the secret takes the decoy password first, then the secret's. The secret is up to about two thirds of the decoy's size, and a short decoy has no room for one; `fit` gives a size that every shorter secret fits too. Whoever has only the decoy password sees random padding either way: it can tell the nested form, never whether a secret is inside.
- **Separate mode.** The secret is a record of its own in a part of the photo that its password chooses, and the decoy is a standard record over the rest; each opens with its own password alone, and the secret may be of any size. Whoever holds the original photo can count more changes than the decoy needs.
- **Site rules**, which decide which coefficients may change and how: three that keep zeros and ones apart (`frozen1`, `grow1`, `keep2`), four that let zeros change at some or all frequencies (`hfz6`, `hfz8`, `hfz10`, `full`), and two that let a few ones of each block reach zero (`shrink1`: one per block; `ones10`: at most a tenth of a block's ones, either way).
- **Cost models**, which decide where a change is least visible: J-UNIWARD (image texture), J-MiPOD (a statistical model of the noise), J-CRFW (J-MiPOD plus neighbouring blocks), UERD (block energy; fast and older).
- **Cost tuning** (`Tuning`): prices of the moves that make or remove a zero or cross between one and two, a price for leaving a magnitude class that a block holds little of, rounds that hold the count of each magnitude at each frequency, and J-UNIWARD's constant σ. A reader needs none of it.
- **Writing without shift.** A written photo can keep its file's exact length, so that nothing after the image moves: previews, gain maps, vendor data and the memory some cameras leave in the file stay byte for byte. By default only the photos that need it are written so; the strict setting changes nothing outside the image but a true table of restart places, keeps the length only where something must stay in place, and refuses any photo with data or a field kept as found, a stale table of restart places or several scans, or whose length must be kept and cannot be (a promise about the layout, not about what unknown header data means); see [How it works](docs/TECHNICAL.md#writing-without-shift).
- **Read-back check.** Before any file is returned, every new photo is opened again, and the new photos together must give each message back under its password with the same SHA-256. For a set of which any k photos are enough that shows that the message comes back from the set; a check of every photo's own part is [planned](docs/DEVIATIONS.md). A photo added to a set later is read back with k − 1 of the others, which cannot open without it.
- **Self-test.** `startup_self_test` runs in milliseconds; a host runs it at every start and keeps its controls closed if a check fails. Its 12 checks, and two more with JPEG, are of three kinds: published answers (SHA-256, HKDF, XChaCha20-Poly1305, Argon2id) and ones worked out by hand or by another program (Reed–Solomon, Shamir, libjpeg's coefficients); this project's own fixed answers, which show that the format has not changed, not that it is right (the trellis code's vector); and round trips, which show that writing and reading agree. `full_self_test` adds the default password stretch and, with JPEG, a whole hiding job.
- **Reports** with every technical detail of a job: mode, model, changes, rate, key derivation, cipher.
- **Measurements.** The `research` feature and the `stego-lab` tool in [`lab/`](lab/src/main.rs) write the measured files through this same code, with keys and random bytes from a seed so that each file can be made again; a program that hides secrets never turns the feature on. See [How it works](docs/TECHNICAL.md#measurements).

## Several photos

A message can be spread over up to 256 photos in two ways:

- **All photos needed.** A large message is cut into parts in proportion to each photo's room. Reading needs every photo, in any order: each part knows its place. No secret sharing is involved.
- **Any k of n photos.** The message is encrypted once with a random key. Its ciphertext is cut into n Reed–Solomon pieces, any k of which rebuild it (Rabin's information dispersal), so each photo carries about 1/k of it. The key is split with Shamir's secret sharing, so fewer than k photos say nothing about it. Together these form Krawczyk's "secret sharing made short". Up to 16 photos.

Both ways work in the decoy mode too, for the decoy and the secret alike.

A set of which any k photos are enough can be given another photo later, in place of a lost one or as one more, from any k of its photos; the others are not touched. That holds for k = n as well, a set of two photos that needs both, say, which then becomes two of three. A message cut in proportion to the photos' room (the first way) has nothing to spare and cannot grow, and neither can the secret of the nested and separate modes yet.

## Passwords

Each password is stretched with Argon2id. The person may raise two numbers: the **PIM**, from 0 to 1,023, multiplies the passes (3 × (PIM + 1)), and the **memory level**, from 0 to 29, chooses the memory: 128, 192, 256, 384, 512, 768 MiB, 1 GiB and so on, up to 3 TiB at level 29. Neither number is stored in the photo: whoever reads must enter the same ones. Level 0 with PIM 0 is the default, and phones and browsers can open it; a browser cannot go past level 7 (1.5 GiB), and whether it reaches that depends on the device.

## Protection while it runs

Passwords, messages, their parts on the way to the photos and keys live in pages of their own, locked against swap or in Linux's secret memory, between guard pages, left out of crash dumps as far as each system allows (on Windows, of its error reports only) and wiped when dropped; in the browser build they are the engine's ordinary memory, wiped when dropped. Locking stops at the system's limit, 8 MiB by default on Linux; beyond it the pages are used unlocked, and the reports of hiding and reading say whether everything stayed locked and whether a crash could have written a core dump (`Locking`); the report of a photo added to a set has no such field. The stack below each job is overwritten after it, where keys and hash states stay. The protection comes from the workspace's shared crate `secret-protection-core`, re-exported as `stego_core::protect`: a host program runs the secret work in an isolated worker process, or isolates its own process, and refuses to read a secret when a protection it requires is missing; a host that registers `protect::ZeroingAllocator` as its global allocator has the copies its libraries free on the heap wiped too. A job run as `strict(|| hide(…))` goes further: on a stack of its own in protected pages, it refuses with `NotGuaranteed`, before a secret byte goes in, any page the system does not lock and keep out of dumps and child processes, the pages of the password and message it is given included, rather than run with less; such a job locks the stretch's memory, its 1 MiB stack and a page for each secret, so it needs a lock limit of about 130 MiB at the default memory level; browsers give no such stack, the BSDs' stacks lack protections, and on Apple's systems, where only the process's core limits keep pages out of a dump, a strict job is refused unless both are 0. See [How it works](docs/TECHNICAL.md#protection).

## Limits

- JPEG with Huffman coding and 8-bit samples: baseline, extended sequential and progressive. A progressive photo takes a new length, and one that must keep its length is refused; one whose Huffman tables come from an encoder not known yet is refused too. How well a record hides in progressive photos, nearly all of them saved again by a program, is not measured ([Progressive photos](docs/TECHNICAL.md#progressive-photos)).
- Data after the image is kept when its kind is known: extra MPF images such as camera previews and Apple's HDR gain map, Samsung's records, the debug data of Pixel, Huawei and OnePlus cameras, OM System's focus block, Sony's hidden block, zeros; the previews of Canon, Nikon, Sony, Panasonic, Leica, OM System and Olympus cameras go where the camera itself would put them. Panasonic's GH6, vendor data of an unknown kind and a field that contradicts the file are kept as found, and such a photo is written with its length kept; a photo with a Motion Photo video, another picture of the scene larger than half its size, a content credential (C2PA) or the camera's own image authentication (Canon's original decision data, Nikon's image authentication) is refused for writing ([Data after the image](docs/TECHNICAL.md#data-after-the-image)). The table of restart places (APP10 `AROT`) that iPhone and iPad JPEGs may carry is written again for the new scan, and a table of the known form that does not describe its scan, as an editor leaves it, is kept as found, and a photo whose table has another form is not written into ([JPEG at the level of coefficients](docs/TECHNICAL.md#jpeg-at-the-level-of-coefficients)). Canon, Panasonic, Leica, OM System, Olympus and OnePlus cameras leave bytes of earlier photos in their files, at places of their memory that a change of the image's length could not keep. Such a photo, and every other photo of a camera that aligns its preview, is written with its length kept by default; under `Length::Free` it takes a new length only where that memory is blank (of the 308 public originals with a preview from Canon, Panasonic other than the GH6, Leica, OM System and Olympus, 22 can, none of OnePlus's 111, and every Nikon and Sony one sampled), and is refused otherwise (`Layout`). The photo the camera takes next keeps this one's original bytes the same way, so `PhotoInfo::camera_memory` tells a host to warn that the original and the photos taken just before and after must stay private ([Camera memory after the image](docs/TECHNICAL.md#camera-memory-after-the-image)).
- EXIF thumbnails and MPF previews are kept as they are. A thumbnail that someone could make again exactly from the photo would show the change; none of a sample of 392 thumbnails and 153 previews from public phone and camera originals could be made again by the steps tried. A thumbnail made before compression still gives a trained detector a little help, and so may a gain map; neither is measured on whole phone photos yet ([Reduced copies and gain maps](docs/TECHNICAL.md#reduced-copies-and-gain-maps)).
- The rules that move zeros or make them (`full`, `hfz6`, `hfz8`, `hfz10`, `shrink1`, `ones10`) need a Huffman table that codes every run and size, as the standard tables do; a photo whose table was made for its own symbols refuses them.
- In the nested and separate modes only the decoy of a set of several photos can be given a further photo; the secret's part cannot yet.
- Photos work up to about 4 gigapixels, and in a browser up to about 50 megapixels, since a browser module cannot recover when memory runs out. As orientation, writing with its check under the default settings took about 0.23 GB of memory for a 12-megapixel photo, 0.38 GB for 37 megapixels and 1.4 GB for 150 megapixels in a version of early December 2026, reading a little less, and a rule over every AC position with balancing rounds about 0.66 GB at 12 megapixels. `Capacity::memory_bytes` gives a host this version's estimate for each photo, so that it can warn when the device has less free memory ([Memory](docs/TECHNICAL.md#memory)).
- Keep the written files byte for byte. Recompression, resizing, editing and most messengers destroy the records.
- Statistical undetectability is not established yet. The recommended room uses the planned rate α, 0.05 bits per non-zero coefficient unless the host chooses another, until the measurements set it.

## Use from Rust

Each carrier format is a Cargo feature, so that a program builds in only the formats it needs and none of the others' parsers. `jpeg` is on by default; without any format only the format-free core is built (records, keys, encryption, the trellis codes, sets of photos, protected memory). A program that needs JPEG alone depends on `stego-core` as it is; one that names its formats sets `default-features = false` and lists them.

```rust
use stego_core::{hide, reveal, Content, Cover, Password, Random, Reading, Secret, Settings, StegoError};

fn example(photo: Vec<u8>, random: &mut dyn Random) -> Result<(), StegoError> {
    let cover = Cover::new(photo)?;
    let secret = Content::text("abandon ability able")?;
    let key = Password::new("correct horse battery")?;
    let job = Secret { content: &secret, password: &key };
    let result = hide(&[&cover], &Settings::default(), job, None, random)?;
    let written = Cover::new(result.files()[0].clone())?;
    if let Reading::Complete(found) = reveal(&[&written], &key)? {
        assert_eq!(found.content().bytes(), secret.bytes());
    }
    Ok(())
}
```

The host supplies the photo bytes and a cryptographic random source, and saves the results. What else a program's window needs comes from the core as well:

- **Files.** `inspect` describes any file for a details window and names the format of one the core does not take yet (`Format`: HEIF, JPEG XL, the raw formats, MP3, AC-3 and others). `Cover::capacity` gives a photo's room and its job's memory, and `fit` tells whether a message fits a set and by how much it is short.
- **Methods.** `Settings` holds the mode, site rule, cost model, cost tuning and the planned rate α (`Rate`). `Settings::profile` writes the whole choice as one line, such as `standard/ones10/jmipod,loop=8,rate=0.02`, and `Settings::from_profile` reads it back. `Settings::PROFILES` lists the profiles the measurements test. `Mode::ALL`, `SiteRule::ALL`, `CostModel::ALL` and `Tuning::KEYS` name and describe every choice. `Settings::length` (`Length`, with `Length::ALL` and `describe`) says how a written file is treated, from the plainest (plain JPEG files only) and the strictest (nothing outside the image changes but a true table of restart places, anything it does not follow refused) to the freest.
- **Two modes and notices.** `Handling::Simple` leaves every choice to the core and shows the person only what they must do, such as keeping the original private; `Handling::Advanced` lets them choose the settings and shows every notice. Each written photo's report carries its notices (`FileReport::notices`, `Notice`), and `Cover::notices` gives them before writing.
- **Long jobs.** `hide_monitored`, `reveal_monitored`, `reveal_behind_monitored` and `extend_monitored` tell a `Monitor` the step (`Step`), the photo and the work done and whole (`Progress`). They return `StegoError::Stopped` at their next checkpoint after the monitor asks, keeping nothing ([Progress and stopping](docs/TECHNICAL.md#progress-and-stopping)).

## Platforms

What CI does on each system with every push; [the target plan](docs/audits/TARGETS.md) has the details and what an audit runs besides. A lint reads the code as that system would build it and runs nothing.

| System                              | Depth                                                          |
| ----------------------------------- | -------------------------------------------------------------- |
| Linux on x86-64                     | Tested: the library, the tools and the core without any format |
| Linux on ARM64, Windows (MSVC)      | Tested: the library                                            |
| macOS on Apple silicon              | Tested: the library, with core dumps off                       |
| WebAssembly                         | Built and run in Node; in no browser                           |
| Android, iOS, Windows (GNU)         | Linted only, never run                                         |
| Intel macOS, 32-bit systems, others | Not checked                                                    |

## Reviews

No independent person has audited this crate or its cryptography; that audit is still outstanding. The reviews so far were assisted by AI, under the workspace's audit procedure ([Security reviews](SECURITY.md#security-reviews)).

## License

Either the [MIT license](LICENSE-MIT) or the [Apache License, Version 2.0](LICENSE-APACHE), at your option. The [third-party notices](THIRD_PARTY_NOTICES.md) list the dependencies.
