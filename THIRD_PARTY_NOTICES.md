# Third-party notices

Runtime dependencies, pinned exactly in `Cargo.toml`:

| Crate                  | Why                                                                                                                                                                                                                        | License                             |
| ---------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------- |
| argon2                 | Password stretching (Argon2id, RFC 9106)                                                                                                                                                                                   | MIT OR Apache-2.0                   |
| chacha20               | Keyed order of the sites                                                                                                                                                                                                   | MIT OR Apache-2.0                   |
| chacha20poly1305       | Record and threshold-set encryption                                                                                                                                                                                        | MIT OR Apache-2.0                   |
| hkdf, sha2             | Key separation and hashes                                                                                                                                                                                                  | MIT OR Apache-2.0                   |
| roxmltree              | Reading the Ultra HDR and Motion Photo items of a photo's XMP; it brings memchr (Unlicense OR MIT)                                                                                                                         | MIT OR Apache-2.0                   |
| unicode-normalization  | Decompositions and combining classes for the NFKD of passwords, which secret-protection-core's `Nfkd` writes; pinned here (0.1.26; its tables are Unicode data, whose licence text the crate carries as `LICENSE-UNICODE`) | (MIT OR Apache-2.0) AND Unicode-3.0 |
| zeroize                | Wiping secrets                                                                                                                                                                                                             | MIT OR Apache-2.0                   |
| secret-protection-core | Pages for secrets and the isolation of the process; the workspace's own crate, which brings libc, windows-sys and landlock                                                                                                 | MIT OR Apache-2.0                   |
| reed-solomon-core      | The Reed–Solomon shards of a k-of-n set, which are ciphertext, and Shamir's sharing of its key; the workspace's own crate, in protected pages of the same secret-protection-core                                           | MIT OR Apache-2.0                   |

Development dependency: jpeg-encoder (synthetic test photos), (MIT OR Apache-2.0) AND IJG.

Repository tool `xtask`, no part of the library: serde_json reads the rustdoc JSON that
docs/API.md is built from, MIT OR Apache-2.0.

Published algorithms implemented from their papers: J-UNIWARD (Holub, Fridrich, Denemark 2014), J-MiPOD (Cogranne, Giboulot, Bas 2021), J-CRFW (Pan et al. 2024), UERD (Guo et al. 2015), syndrome-trellis codes (Filler, Judas, Fridrich 2011), wet-paper codes (Fridrich, Goljan, Soukal 2004).
