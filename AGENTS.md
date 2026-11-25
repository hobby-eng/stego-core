# stego-core

The core library of StegoCode. Workspace rules: `AGENTS.md` in the workspace root.

Toolchain: Rust 1.99.1 (`rust-toolchain.toml`). On the development machine set `CARGO_HOME` and `RUSTUP_HOME` as the workspace rules say, and run heavy commands under the CORE-53 thermal limits.

Fast gates (CORE-43):

- `cargo fmt --check`
- `cargo clippy --all-targets -- -D warnings`
- `cargo test`

Layout: `src/algorithm/` holds the cost models and syndrome codes (no file I/O); `src/jpeg*` the baseline JPEG coefficient codec; `src/sites.rs` the site rules; `src/coding.rs` the three layers; `src/record.rs`, `src/keys.rs` the records and keys; `src/plain.rs` the owner of plaintext on its way, in protected pages; `src/parts.rs`, `src/threshold.rs` sets of several photos; `src/hide.rs`, `src/reveal.rs` the public jobs. `tests/reference/` keeps the Python oracle of the J-CRFW tests.

## Audits

An audit, a review of findings or a remediation follow-up of this repository follows the workspace's audit procedure in `../.github/audits/`: `FULL_AUDIT_GUIDE_V2.md` (the checks and their order; section 17 for Rust crates and every target they are built for), `AUDIT_STANDARD.md`, `AUDIT_TEMPLATE.md` and `audit-report.schema.json`. Section 17 asks for `docs/audits/TARGETS.md` with the targets, their runners and the fuzzing budgets; until this repository has one, the audit derives the targets as section 17.3 says and records the missing file. Reports, their JSON twins and their harnesses stay in this repository's `docs/audits/`.
