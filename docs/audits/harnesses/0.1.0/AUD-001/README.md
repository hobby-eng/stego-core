# AUD-001 reproducibility notes

Run from the repository root at `22579eb50b0b66d8b9f137f1b57ac306ef3f2e09` with the audit files present. The [report](../../../0.1.0.md#aud-001) describes the build, check results and limits. Use a fresh, empty output directory, Python 3.11 or later, GNU find, Bash, the pinned Rust toolchain, Cargo's populated offline cache and libjpeg-turbo command-line tools (tested with 2.1.5). The JPEG and message data are synthetic.

```sh
export H=docs/audits/harnesses/0.1.0/AUD-001
export E=docs/audits/AUD-001-evidence/replay
mkdir -p "$E"
python3 -I "$H/inputs.py" "$E"
CARGO_TARGET_DIR="$E/build" cargo build --locked --offline --release -p stego-lab
python3 -I "$H/jpeg_reference.py" "$E/build/release/stego-lab" "$E"
python3 -I "$H/commands.py" "$E/build/release/stego-lab" "$E"
python3 -I "$H/boundaries.py" "$E/build/release/stego-lab" "$E"
bash "$H/behavior.sh" "$E/build/release" "$E"
```

The [file inventory](inventory.tsv) assigns one primary area and SHA-256 to each path in the original tree. The [API inventory](public-api.tsv) follows each generated item or member heading and the five command signatures in the reference that `cargo xtask api --check` verified. The [additional operation inventory](other-operations.tsv) covers help, version, xtask and the Node module exports. Trait signatures, enum variants and fields belong to their enclosing item. The protection crate has one re-export entry. Helpers in that independent dependency fall outside this count. Membership in an inventory gives no execution credit. The [dependency inventory](dependencies.tsv) records the archive digest and presence in each lock. A verified archive matched its locked hash locally. This check does not compare unpacked sources to archives or establish publisher identity.

## JPEG reference

The Python check takes the two committed progressive fixtures and generates eight more with cjpeg. A deterministic 239 × 173 image exercises partial edge blocks, grayscale and three color sampling patterns, with no restarts or a three-block interval. The experiment fixes the standard mode, frozen1 rule, J-UNIWARD, planned rate 0.05, one message and public measurement identifier 7. The tool writes and checks the result, then a second process reads the saved file. djpeg must decode it without warnings.

jpegtran translates each side independently of the Rust codec to a single optimized sequential scan. The Python reader constructs canonical Huffman codes, accumulates DC differences and maps AC runs back into natural order. It reads the exported little-endian count (u64), then each block row and column (two u32), natural AC index (u8) and signed change (i8). Applying these changes to the first channel must give the decoded output in **all** channels. The marker comparison includes restart identifiers and scan headers. It skips the contents of Huffman definitions, entropy bytes and offsets. It concerns these cjpeg fixtures only. jpegtran may normalize invisible padding. A row gives the input name, scan count, decoded blocks, changes and output SHA-256. A failed comparison or tool invocation fails the check.

## Public operations

The CLI observer compares both forms of help, prints the version and two admission rows, validates the selection output size and range, and checks the product trellis against the writer.

The boundary check evaluates record classes and memory estimates with integer counts. For extension each pair gives the addition alone, then the set total. Both individual estimates fall below the browser limit. Only the Separate-mode set total exceeds it. The calculation models two Full-rule source photos and a new photo with balancing enabled. It allocates no large image. Two further 48 × 32 cjpeg controls use three noninterleaved scans each. djpeg must accept both before their admission results are compared.

The Bash driver links the small Rust observer against the exact release library built with the tool. It creates a flat grayscale control with cjpeg. The observer also uses the three-scan fixture and a reproducible 480 × 360 single-scan grayscale photo, synthetic XMP items, Pixel-style trailer records and numeric examples. It prints observations for comparison with the report. Successful process exit means that the observer ran. The observed disagreements are failures of the relevant contracts. The observer uses the optional research interface enabled by the lab build.

See [derived inputs and trace tables](INPUTS.md). These files are separate from the reviewed source. The local run logs, registry cache and binaries are excluded from the published record.
