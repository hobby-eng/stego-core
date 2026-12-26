# Derived inputs and trace tables

The snapshot supplies a [target matrix](../../../TARGETS.md) and no major-release plan. These derived inputs describe the actual scope. Missing parameters remain gaps. They do not establish a new release policy. The [command ledger](../../../0.1.0.md#commands) identifies the runs. The [public API inventory](public-api.tsv) and [file inventory](inventory.tsv) bind the tables to the reviewed bytes.

## Major-release analysis

| Checks | Inputs and evidence boundary |
| --- | --- |
| SEC-011–013 | Host-owned content, passwords and callbacks pass through the ordinary and monitored jobs, strict dispatch, page owners and dependency calls. Source contracts only. Compiled secret paths, timing cases and measurements outside this review. No downstream production application in this tree. |
| FUN-008 | JPEG coefficient preservation in the technical guide, T.81 sequential coding and progressive scans. Independent libjpeg-turbo decode and Python coefficient comparison on ten files. J-CRFW has a Python arithmetic reference. J-MiPOD has Rust comparison code. No independent end-to-end reference identified for the keyed record, split recovery, profile grammar or all metadata layouts. No differential campaign. |
| FUN-009–010 | README, API, TECHNICAL, DEVIATIONS, JPEG guides, synthetic fixtures and the tables below. Wire fields reviewed for serialization compatibility only. |
| API-006–008 | Native public roots include construction, inspection, sizing, writing, reading, extension, algorithms and self-tests. Browser roots are the four exports in wasm/src/lib.rs. Also consider the separate lab and xtask programs. The 3 GiB browser estimate is a job budget, not a stack bound. No measured per-root stack requirement, allocation sweep or release-abort trace. |
| API-009 | API signatures, direct settings and profile construction, optional fields, error semantics and the two observers described in the harness guide. |
| ARC-005–006 | Scope includes the JPEG and container modules, sizing, coding, record, part and threshold modules, measurement exports and their callers. No mutation run or accepted mutations. Unit traces below. |
| BLD-008 | cover reaches inspection and admission, reading uses the public research interface, profile exercises profile parsing and formatting. See fuzz/examples/seeds.rs and fuzz/fuzz_targets. Reach floors are unspecified. Only formatting and linting ran. No instrumentation. |
| BLD-009 | No registered proof harnesses. Candidate functional properties include the size-class iterator, proportional slice totals and distinct-part accounting. |
| BLD-010 | All three lockfiles. Critical direct dependencies include secret-protection-core, reed-solomon-core, argon2, chacha20, chacha20poly1305, hkdf, sha2, zeroize, unicode-normalization and roxmltree. [Versions and archive checksums](dependencies.tsv). No prior release tag in the local inventory for an API comparison. Archive checks do not cover every build script, macro or implementation. |

## Forward trace from specification to code and tests

| Promised operation or property | Implementation in src | Evidence and limit |
| --- | --- | --- |
| README and TECHNICAL, JPEG admission and reproduction | jpeg.rs, jpeg/syntax.rs, bits.rs and huffman.rs, cover.rs | tests/container.rs and as_found.rs. Original scans are checked before writing. Sampling and metadata discrepancies are in the register. |
| DEVIATIONS J6, progression, table construction and restart boundaries | jpeg/progressive.rs, jpeg.rs, jpeg/edit.rs | tests/progressive.rs and jpeg_reference.py. Fixed-length refusal, partial edge blocks, 6–12 scans. Only a subset of table families. |
| Layout decisions for five current length settings | cover.rs, mode.rs, notice.rs, jpeg/container.rs | tests/as_found.rs, length.rs, raw_file.rs and behavior.rs. Cautious and fresh are plans. |
| Gain maps, trailers, previews and placements | jpeg/container.rs and container/{placement,preview,trailer,refusals}.rs | tests/container.rs and observer. No external HDR viewer or vendor device replay. |
| Restart positions, fill and kept-length writing | jpeg/container/restarts.rs, jpeg/kept.rs, jpeg/length.rs, length.rs | tests/restarts.rs, length.rs and container.rs. Final length checks and estimates are different contracts. |
| API inspection and format display | inspect.rs, inspect/format.rs and cover.rs | Module tests and observer. Layout admission does not ensure positive capacity. |
| TECHNICAL, price and site selection | sites.rs, tuning.rs, algorithm/{juniward,uerd,jmipod,jcrfw,model,policy}.rs | Module tests and reference submodules. Original device survey and external numerical benchmarks not replayed. |
| Record rates and modes | profile.rs, mode.rs, cover.rs, fit.rs, coding.rs, hide/plan.rs, hide/{standard,nested,separate,decoy}.rs | tests/modes.rs, round_trip.rs and arithmetic examples. The size estimates have different precision by mode. |
| Reading and writing under a password | password.rs, strict.rs, keys.rs, content.rs, plain.rs, record.rs, hide.rs and reveal.rs | Embedded known answers, tests/strict.rs and round_trip.rs. Normal library interoperability only. |
| Several photos, loss, replacement, growth | parts.rs, threshold.rs and extend.rs | tests/round_trip.rs, including duplicate and reordered parts, extensions, mixed set sizes and replacement. No exhaustive end-to-end subset claim. |
| Progress, cancellation and reports | progress.rs, random.rs, report.rs, error.rs and monitored jobs | tests/progress.rs and API reference. Monitor calls are synchronous, cancellation is cooperative. |
| Algorithm entry points and sizing of measurements | algorithm/stc.rs, algorithm/wetpaper.rs, research.rs, research/code_loss.rs and lab/src | tests/research.rs, unit tests and observers. Product parameters are 10 and 1024. |
| Self-tests and browser support | self_test.rs, self_test/sample.rs, memory.rs, wasm/src/lib.rs | Native suite and wasm/run.mjs. Node checks the compiled module without a browser UI. |
| Build, feature boundaries and documentation generation | Cargo manifests, .cargo, xtask/src, wasm, fuzz, .github/workflows | CI, Clippy, offline inventory and API check. No release package. |

## Reverse trace and units at module boundaries

Partial evidence for FUN-009 and ARC-006. These rows do not enumerate every internal caller.

| Code or boundary | Caller establishes or supplies | Consumer assumes and evidence |
| --- | --- | --- |
| jpeg/syntax → jpeg and cover | Frame dimensions in pixels, sampling factors, 8 × 8 blocks, integer ceiling of MCU counts | Full blocks and padded stride differ. The measurement coordinates refer to full blocks. TECHNICAL, JPEG. |
| jpeg/progressive → Huffman tables | Scan selects components, band and successive approximation bits. Restart resets scan state. | Per-definition tallies and code order determine whether tables can be regenerated. J6. The completeness predicate tests a full symbol family regardless of scan limits. |
| container → relocation | Main EOI and offset bases are byte positions. XMP primary length is decimal. MPF entries and maker fields have their own offset bases. | Relocation uses physical ranges and field widths. DEVIATIONS H20 and the following rows need explicit interaction tests. |
| sites → cover and fit | Movable sites differ from nonzero AC count and from sites with two free directions. | A rate is bits per nonzero AC, stored as thousandths in Rate. Distinct quantities cannot be substituted without checking the caller's mode. |
| content → parts → record | Text contributes two framing bytes. Ordinary part header 21 bytes. Length field four bytes. | Body classes start at 64 bytes, with four classes per base. Each record adds 24 nonce and 16 tag bytes before conversion to bits. See record.rs tests. |
| parts → fit | Proportional split uses differences of cumulative integer floors. | Independent ceilings bound each slice but can reduce the reported maximum. A local one-byte difference can affect many total bytes. |
| threshold → Reed–Solomon and sharing | For k of n, 2 ≤ k ≤ n ≤ 16. Shard length is ceil((encoded length + 16) / k) bytes, plus 64 bytes of framing per shard before the ordinary header. | Shard index starts at zero, share number at one. Membership counts distinct numbers. A replacement contributes once. See threshold.rs and round_trip.rs. |
| extend → reveal | The new part and k − 1 distinct other indices form a verification set. | A previously complete quorum alone cannot meet that check. A declared part count can change when a set grows. |
| password → keys | NFKD, 12–1024 UTF-8 bytes after normalization, validated work factor, 3 × (PIM + 1) passes. | KiB become bytes at 1,024 per block. keys.rs uses a size assertion and aligned view for Argon2 blocks. Tests use a reduced cost on selected paths. |
| strict → plain and jobs | Supplied page owners checked on byte-consuming paths. Fit needs sizes. Native strict dispatch depends on platform support. | Refusal under limited resources is distinct from successful protected execution. tests/strict.rs selects a branch from the process limit. |
| memory → browser admission | estimates in bytes, photo subtotal plus peak work and stretch. | Browser limit 3 × 2³⁰ bytes. Extension currently passes the caller mode before deriving the set mode. |
| coding → algorithm/stc | Production height 10, segment 1,024 message bits. Sites, message bits and segments have separate counts. | Direct and prefix readers agree in the tested product domain. Outside it see the height-17 example. |
| lab → research | Rate and share are floating-point values. Sizes of saved messages are byte counts. | The changes file gives row, column, natural AC index and signed delta. The reader relies on the supplied size tuple. |

## Wire representation inventory

| Source | Representation observed | Compatibility evidence |
| --- | --- | --- |
| cover.rs, photo context | Photo label, raw frame header, u16 little-endian quantizers and signed 16-bit little-endian DC values and chroma signs | Reopening after permitted changes and the known-answer tests |
| keys.rs, layer derivation | Labeled calls with layer and rule identifiers, 32-byte key outputs and 8 coder bytes | self_test.rs and ordinary round trips |
| record.rs, associated data | Record label, 32-byte photo context, single-byte layer and rule, four-byte big-endian body length | Body classes, embedded tests and reveal.rs |
| parts.rs and threshold.rs | 16-byte set, one-byte scheme and big-endian u16 zero-based index and count. Threshold payload adds one-byte k, big-endian u16 share length, 33-byte share (one-based number), 24-byte nonce and big-endian u32 sealed length before the shard. Threshold association uses a label and set identity. | Existing shares and growth tests in both modules |
| content.rs | One-byte kind, one-byte name length, name and content bytes | Text and file content tests |
| research.rs and lab/src | Measurement-only public u64 input in little-endian form, labeled synthetic contents, counted binary changes and floating-point maps | Observer and CLI write and read checks |

These tables support functional compatibility review. They provide neither a proof over all internal callers nor cryptographic assurance.
