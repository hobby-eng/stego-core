# stego-core

The core library of StegoCode. Workspace rules: `AGENTS.md` in the workspace root.

Toolchain: Rust 1.100.1 (`rust-toolchain.toml`). On the development machine set `CARGO_HOME` and `RUSTUP_HOME` as the workspace rules say, and run heavy commands under the CORE-53 thermal limits.

Fast gates (CORE-43):

- `cargo fmt --check`
- `cargo clippy --all-targets -- -D warnings` (the library alone, without the `research` feature)
- `cargo clippy --workspace --all-targets -- -D warnings` (with the `stego-lab` tool, which turns `research` on)
- `cargo test` and `cargo test --workspace`

Layout: `src/algorithm/` holds the cost models and syndrome codes (no file I/O); `src/jpeg*` the baseline JPEG coefficient codec (`src/jpeg/container*`: what the file holds besides the main image, the fields that point at it, and an iPhone's table of restart places); `src/sites.rs` the site rules; `src/tuning.rs` the cost tuning; `src/coding.rs` the coders; `src/record.rs`, `src/keys.rs` the records and keys; `src/plain.rs` the owner of plaintext on its way, in protected pages; `src/strict.rs` the strict mode, from whose constructors every new `Secret` and `WorkArea` of the crate comes (`clippy.toml` refuses the others; a `research` measurement's public key is the one exception), and whose `check_given` every job that uses the bytes of a password or message it is given runs on them first (`fit` reads only a message's size); `src/parts.rs`, `src/threshold.rs` sets of several photos; `src/hide.rs` (with `src/hide/`: the shared writing path `plan.rs` and one file per mode), `src/reveal.rs` and `src/extend.rs` the public jobs; `src/research.rs` the measurements' entry points (feature `research`), used only by the `stego-lab` tool in `lab/`. `tests/reference/` keeps the Python oracle of the J-CRFW tests. `research/` keeps the working records behind the file handling (what devices and editors put into a JPEG, where the checked photos came from, the MP3 cost models); a change to the container code updates the record it concerns.

## Audits

An audit, a review of findings or a remediation follow-up of this repository follows the workspace's audit procedure in `../.github/audits/`: `FULL_AUDIT_GUIDE_V2.md` (the checks and their order; section 17 for Rust crates and every target they are built for), `AUDIT_STANDARD.md`, `AUDIT_TEMPLATE.md` and `audit-report.schema.json`. Section 17 asks for `docs/audits/TARGETS.md` with the targets, their runners and the fuzzing budgets; until this repository has one, the audit derives the targets as section 17.3 says and records the missing file. Reports, their JSON twins and their harnesses stay in this repository's `docs/audits/`.
