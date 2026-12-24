# stego-core

The core library of StegoCode. Workspace rules: `AGENTS.md` in the workspace root.

Toolchain: Rust 1.100.1 (`rust-toolchain.toml`). On the development machine set `CARGO_HOME` and `RUSTUP_HOME` as the workspace rules say, and run heavy commands under the CORE-53 thermal limits.

Fast gates (CORE-43):

- `cargo fmt --check` and `dprint check` (the Markdown, JSON, TOML and YAML)
- `cargo clippy --all-targets -- -D warnings` (the library alone, without the `research` feature)
- `cargo clippy --workspace --all-targets -- -D warnings` (with the `stego-lab` tool, which turns `research` on)
- `cargo test` and `cargo test --workspace`
- `cargo clippy --no-default-features --lib --tests -- -D warnings` and `cargo test --no-default-features` (the core without any format)
- `cargo clippy --lib --target wasm32-unknown-unknown`, `aarch64-linux-android` and `aarch64-apple-ios` with `-- -D warnings`, and `--all-targets` for `x86_64-pc-windows-gnu` and `aarch64-apple-darwin`
- the browser build in Node: `cargo build --release --manifest-path wasm/Cargo.toml --target wasm32-unknown-unknown`, then `node wasm/run.mjs wasm/target/wasm32-unknown-unknown/release/stego_core_wasm_checks.wasm`
- the fuzz targets formatted and linted: `cargo fmt --check --manifest-path fuzz/Cargo.toml` and `cargo clippy --manifest-path fuzz/Cargo.toml --all-targets -- -D warnings`
- `RUSTDOCFLAGS="-D warnings" cargo doc --no-deps`
- `cargo xtask api --check`: docs/API.md against the code (rustdoc JSON of the nightly the xtask pins, and `stego-lab help`), and every function that returns a `Result` saying how it fails; `cargo xtask api` writes the file again after any change to the public API or the tool's commands

Layout: `src/algorithm/` holds the cost models and syndrome codes (no file I/O); `src/jpeg*` the JPEG coefficient codec (`src/jpeg/progressive.rs`: progressive scans and the tables made for them; `src/jpeg/container*`: what the file holds besides the main image, the fields that point at it, and an iPhone's table of restart places); `src/sites.rs` the site rules; `src/tuning.rs` the cost tuning; `src/coding.rs` the coders; `src/record.rs`, `src/keys.rs` the records and keys; `src/plain.rs` the owner of plaintext on its way, in protected pages; `src/strict.rs` the strict mode, from whose constructors every new `Secret` and `WorkArea` of the crate comes (`clippy.toml` refuses the others; a `research` measurement's public key is the one exception), and whose `check_given` every job that uses the bytes of a password or message it is given runs on them first (`fit` reads only a message's size); `src/parts.rs`, `src/threshold.rs` sets of several photos; `src/hide.rs` (with `src/hide/`: the shared writing path `plan.rs` and one file per mode), `src/reveal.rs` and `src/extend.rs` the public jobs; `src/research.rs` the measurements' entry points (feature `research`), used only by the `stego-lab` tool in `lab/` and the fuzz targets in `fuzz/`; `wasm/` the checks of the browser build, which Node runs. `tests/reference/` keeps the Python oracle of the J-CRFW tests. `docs/research/` keeps the working records behind the file handling (what devices and editors put into a JPEG, where the checked photos came from, the MP3 cost models); a change to the container code updates the record it concerns.

`docs/DEVIATIONS.md` is the one table of every deviation from a plain JPEG and of what each setting (`plain`, `strict`, `always`, `auto`, `free`, and the planned `cautious` and `fresh`) does with it. A change that meets a new kind of data or a new device habit, or that changes how a setting treats one, adds or corrects its row in the same change: every setting's cell, the status, the details below the table, and an open choice under its open questions.

Formats are modules. The format-independent core (records, keys, encryption, the trellis codes, sets of photos, protected memory) never names a format. A carrier format lives in its own module behind one interface and one Cargo feature (`jpeg` on by default; every other format off by default until its measurements and audit are done), and a change to one format touches no other. A build without a format has no call that takes a file; once several formats exist, a build without one says so when it meets one. Every feature alone and all of them together are built and tested, by the fast gates and in CI: with no feature, with `jpeg` and with `research` (through `stego-lab`), which today are all the combinations; once a second format makes them many, CI runs them with `cargo-hack`. The `jpeg` feature is in place; the jobs' interface for every format is still to be drawn out of the JPEG code ([ROADMAP](docs/ROADMAP.md#formats)), and until then the jobs belong to `jpeg`.

## Audits

An audit, a review of findings or a remediation follow-up of this repository follows the workspace's audit procedure in `../.github/audits/`: `FULL_AUDIT_GUIDE_V2.md` (the checks and their order; section 17 for Rust crates and every target they are built for), `AUDIT_STANDARD.md`, `AUDIT_TEMPLATE.md` and `audit-report.schema.json`. `docs/audits/TARGETS.md` lists the targets, their runners and the fuzzing budgets (section 17); the browser build runs in Node from `wasm/`, the fuzz targets live in `fuzz/`. Reports, their JSON twins and their harnesses stay in this repository's `docs/audits/`.
