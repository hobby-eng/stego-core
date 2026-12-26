# Security

stego-core hides a password-protected record in a JPEG photo's coefficients. The record is encrypted and authenticated (XChaCha20-Poly1305) under keys stretched from the password with Argon2id (from 128 MiB of memory up), so that without the password it reads as random. Whether a written photo can be told from an untouched one is a separate question, and the detectability measurements that answer it are still to be done ([roadmap](docs/ROADMAP.md)); until then the record format is experimental and nothing here claims that a written photo cannot be found.

## What a written photo gives away

- **The original.** Whoever holds the untouched photo sees every change. Delete it, or keep it where no one else sees it; every written photo carries that notice (`Notice::KeepOriginalPrivate`).
- **The camera's memory.** Some cameras leave bytes of earlier photos in each file, and the next photo keeps this one's original bytes the same way. For such a camera the photos taken just before and after need the same care (`Notice::KeepNeighboursPrivate`, [Camera memory after the image](docs/TECHNICAL.md#camera-memory-after-the-image)).
- **Signatures and checks.** A content credential (C2PA) or a camera's own image authentication is refused for writing, since any change breaks it; a vendor record that may be a digest of the image is kept and named (`Notice::SuspectRecord`). Unknown data is kept byte for byte, its meaning unchecked (`Notice::KeptAsFound`). [Deviations](docs/DEVIATIONS.md) lists every case and what each setting does.
- **The decoy modes.** They are designed so that whoever has only the decoy password cannot tell whether a secret exists; the proof of that is still to be written.

## Protecting secrets in memory

Passwords, messages, their parts on the way to the photos and keys live in pages of [secret-protection-core](https://github.com/hobby-eng/secret-protection-core), locked against swap where the system's limit allows, between guard pages and wiped after use. `strict(|| job)` runs a job where every such page must be locked, kept out of dumps (on Apple's systems the process must have core dumps off) and out of a continuing child process, or the job is refused; [The strict mode](docs/TECHNICAL.md#protection) gives the details and the lock limit a job needs. The browser build has no protected stack, so `strict` is refused there (`StrictUnavailable`) and its secrets lie in the allocator's memory, wiped after use. A disk export, hibernation image, privileged debugger or compromised host lies outside these protections.

## Files from others

The parser bounds its work and its memory by the file before it decodes: every walk of the header is linear in the bytes it reads, and a header that claims more blocks than its coded data can hold is refused. A header may still claim an image of gigabytes with the data to match; a system that promises memory it may not have (Linux's overcommit) can then end the process instead of refusing it. A host opens files from others in a worker with a memory limit. A file name inside a record is one every system saves as it is; a name an earlier version took comes back made safe.

## Reporting a problem

Report a suspected defect in the public issue tracker, [GitHub Issues](https://github.com/hobby-eng/stego-core/issues). Include the version or commit, enabled Cargo features, operating system, the operation and what you expected. Use synthetic photos and test passwords. Keep real photos that hold a record, real passwords and memory dumps out of public reports.

## Security reviews

An independent human security audit is still outstanding. The reviews so far were assisted by AI and followed the workspace's audit procedure. A review's report names the revision and the tests it used; reports and their index are kept in `docs/audits/`. [Targets](docs/audits/TARGETS.md) is the plan, not a report: what an audit runs on each system and what a major release's audit reads.
