# What a photo carries besides a plain JPEG, and how each setting treats it

This file lists every deviation from a plain JPEG that stego-core has met or planned for: in the
coded image, in the header, in extra images and previews, in the gap a camera leaves, after the
image, and in edited files. For each it says how sure the core is of what the data is, what every
setting and profile does with it, how, and whether that is done, decided, or still open. It is
the single place to check a decision against the others; the reasons and measurements behind a
row are in [TECHNICAL.md](TECHNICAL.md) and in [research/](research/).

A new kind of data, a new device habit or a change in how a setting treats one goes into this
file in the same change ([AGENTS.md](../AGENTS.md)).

## Contents

- [How to read the tables](#how-to-read-the-tables)
- [The pipeline](#the-pipeline)
- [The settings and profiles](#the-settings-and-profiles)
- [The coded image](#the-coded-image)
- [Header segments](#header-segments)
- [Extra images and previews](#extra-images-and-previews)
- [Aligned blocks and camera memory](#aligned-blocks-and-camera-memory)
- [Data after the image](#data-after-the-image)
- [Edited photos](#edited-photos)
- [How the length is kept](#how-the-length-is-kept)
- [Checks after writing](#checks-after-writing)
- [Notices](#notices)
- [Planned outputs](#planned-outputs)
- [Measurements this file depends on](#measurements-this-file-depends-on)
- [Decisions and open questions](#decisions-and-open-questions)

## How to read the tables

Each row has an identifier (J for the coded image, H for the header, X for extra images, C for
camera layouts and memory, T for data after the image, W for the writing, V for the checks after
it) that the details, the pipeline and the questions use.

The cells give the behaviour decided after the review of this file. Where the code does not do it
yet, the status says `decided` and the details say what the code does today.

| Mark       | Meaning                                                                                                                                                                                |
| ---------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| ✓ new      | Admitted to writing; the file takes the length the record gives it, and every field that points at data that moved is rewritten                                                        |
| ✓ same     | Admitted to writing with the file's exact length kept ([How the length is kept](#how-the-length-is-kept)); nothing after the image moves, no field is rewritten but a true Apple table |
| ✓          | Admitted; the item itself stays byte for byte whatever the length                                                                                                                      |
| ✗ `Error`  | Writing refused with that `StegoError`; reading is never refused for it (see [The pipeline](#the-pipeline))                                                                            |
| offered    | In the `fresh` column: after a refusal, the program offers a new JPEG; what it loses is named                                                                                          |
| drop, redo | In the `fresh` column: the item is not carried into the new file, or is made again for it                                                                                              |

"Admitted" is not "written": the exact fix of a kept length can still give up (`LengthNotKept`,
W2), and the check after writing can still fail (`Verification`, V1 to V4).

| Class       | What the core knows about the data                                                                 |
| ----------- | -------------------------------------------------------------------------------------------------- |
| `followed`  | A known format, its fields checked against the file and rewritten when what they point at moves    |
| `source`    | A known format with a known fault the camera itself writes (a stale first MPF size): kept as it is |
| `stale`     | A known format left wrong by an editor (a stale Apple table): kept as found, never corrected       |
| `opaque`    | Data or a field whose meaning is not known, or a field that contradicts the file: kept as found    |
| `suspect`   | A known format with a record that may bind to the image's content, such as a digest                |
| `bound`     | A recognised binding to the content: a content credential, a known digest                          |
| `duplicate` | A near-duplicate of the scene: a video, a second large picture, an unblurred original              |
| `memory`    | Bytes of earlier photos that a measured camera is known to leave in the file                       |
| `ambiguous` | A placement or gap whose rule is not known: it may be alignment, and its bytes may be memory       |

| Status  | Meaning                                                                                                 |
| ------- | ------------------------------------------------------------------------------------------------------- |
| 3dea566 | Done at or before 3dea566, on `main`                                                                    |
| tree    | Done after 3dea566, in the commits that follow it on `main`                                             |
| decided | Decided after the review of this file, not built; the details say what the code does today              |
| plan    | Planned ([ROADMAP.md](ROADMAP.md)), not built                                                           |
| open    | Waiting for a measurement or a decision ([Decisions and open questions](#decisions-and-open-questions)) |

## The pipeline

**Today** the core parses the file in steps and the first step that fails decides
(`Jpeg::read`, then `Container::read`: credential, XMP picture, the known layout, and only when
that fails, the fallback that keeps everything as found). Two faults follow from that, both found
in the review:

- A refusal found while opening a photo also stops reading it, although reading needs only the
  coefficients. A photo written by 3dea566 with an unknown Samsung record kept as found no longer
  opened in the working tree, where that record was refused (T3); the tree now keeps the record in
  place, and such a photo opens again.
- A check placed after a step that fails is never made. A broken MPF index (X5) sends the photo to
  the fallback before the Samsung trailer (T3) is looked at; the fallback searches what follows the
  image for a video box and a large JPEG, and XMP for a declared video (H7), but not for that. On the known path the search for a video or a second picture never runs over the
  XMP container's padding or the gaps between blocks.

**Decided:** three stages.

1. **Inventory.** The whole file is read into regions. Each region keeps several independent
   facts: its purpose (main image, preview, gain map, vendor record, gap), how far it is verified
   (its bounds, its fields, its meaning) and its risks (a copy of the scene, a possible binding,
   camera memory); a preview can be verified and a copy of the scene at once, a well-formed Samsung
   trailer can hold a suspect record, an unknown tail can be memory. The eight classes above are
   the tables' shorthand for these facts. A parse error makes its block `opaque` and the inventory
   goes on with the next region it can trust, such as the tail after a broken MPF index.
   - Each check has a scope, the regions where its finding can be real: a video box, an embedded
     image or a credential is looked for wherever such data can sit (after the image, in XMP
     padding, in the gaps between blocks, in data after a parse error), and a match counts only
     once its structure is confirmed (a box whose size fits, a frame header that parses), so that a
     chance match inside a scan, an ICC profile or camera memory refuses nothing.
   - The inventory has one budget of work. When it is spent, the person stops the job, or memory
     runs out, writing stops with the outcome "inventory not complete"; nothing is written on a
     partial inventory. Reading a record never depends on it.
2. **Every constraint at once, then the reason shown.** Each region gives its constraints:
   refusals, a need for the kept length, limits (no chroma in a greyscale photo, the payload cap of
   `cautious`) and notices. All of them apply together; a permission in one row never lifts a
   constraint of another (an unknown maker note does not lift a camera memory's kept length, a true
   Apple table does not lift `strict`'s refusal of several scans, nothing lifts `cautious`'s cap).
   The writing method is one that meets them all. If none does, writing is refused, and the
   priority below only chooses the main reason shown; the advanced mode lists the others.
3. **Checks after writing**, against the plan of changes the method made (V1 to V4).

| Reason priority | Rule                                                                                                                                             | Reading | plain      | strict                                                                       | always         | auto                            | free                           | cautious              | fresh offered                     |
| --------------- | ------------------------------------------------------------------------------------------------------------------------------------------------ | ------- | ---------- | ---------------------------------------------------------------------------- | -------------- | ------------------------------- | ------------------------------ | --------------------- | --------------------------------- |
| 1               | The coefficients cannot be parsed (J7, J11, a broken file)                                                                                       | ✗       | ✗          | ✗                                                                            | ✗              | ✗                               | ✗                              | ✗                     | where a decoder exists            |
| 2               | The scans do not code back to their bytes (J9, a progressive photo with other tables: J6), or a field points into them in a form not known (H12) | ✓       | ✗          | ✗                                                                            | ✗              | ✗                               | ✗                              | ✗                     | yes                               |
| 3               | `bound` (H13, H18)                                                                                                                               | ✓       | ✗          | ✗                                                                            | ✗              | ✗                               | ✗                              | ✗                     | yes, without the credential       |
| 4               | `duplicate` (H7, H8, H22, X2, T14 over the size rule, T15, T16)                                                                                  | ✓       | ✗          | ✗                                                                            | ✗              | ✗                               | ✗                              | ✗                     | yes, without the video or picture |
| 5               | `suspect` (T3)                                                                                                                                   | ✓       | ✗          | ✗                                                                            | ✓ same, warned | ✓ same, warned                  | ✗                              | ✗                     | yes                               |
| 6               | `opaque` data after the image or field (X5, X6, X10, C5, C10, T4, T8 to T13, T14 within the size rule, T17, T18)                                 | ✓       | ✗          | ✗                                                                            | ✓ same         | ✓ same                          | ✗                              | ✗                     | yes                               |
| 7               | `stale` (H11, H20)                                                                                                                               | ✓       | ✗          | ✗                                                                            | ✓ kept stale   | ✓ kept stale                    | ✓ kept stale                   | ✗                     | yes                               |
| 8               | `opaque` header content (H2, H3, H15, H17, X9)                                                                                                   | ✓       | ✓          | ✓                                                                            | ✓              | ✓                               | ✓                              | ✗ (Q10)               | —                                 |
| 9               | `memory`, `ambiguous` (C2 to C9)                                                                                                                 | ✓       | ✗          | ✓ same                                                                       | ✓ same         | ✓ same                          | ✗ (✓ new if blank: C2, C3, C6) | ✗ (Q13; ambiguous)    | yes                               |
| 10              | `followed` fields (H6, H10, H14, H21, X1, X3, X4, X7 to X9, C1, T1, T2, T5 to T7, T19)                                                           | ✓       | ✗          | ✓ same where a region must keep its place, else ✓ new (H10: table rewritten) | ✓ same         | ✓ new (H14, X7 to X9, C1: same) | ✓ new (H14: ✗)                 | ✓                     | —                                 |
| 11              | The setting's own limits (J4, J5, plain files)                                                                                                   | ✓       | only plain | ✗ J4; ✗ J5 where a region must keep its place                                | ✗ J5           | ✗ J5 if same                    | ✓                              | ✓ (J5 by measurement) | J5: yes                           |
| 12              | The payload: actual bits after padding, tag and parts; chroma moves                                                                              | ✓       | —          | —                                                                            | —              | —                               | —                              | capped (Q15)          | —                                 |

- **Reading** (decided): the rules of writing never stop the extraction of a record, which needs
  only the coefficients. Only a file that cannot be parsed into coefficients refuses reading; a
  record may still not be read for its own reasons (a wrong password, an incomplete set, a memory
  limit, a stop). In the tree a suspect record (T3), the camera's own image authentication (H18)
  and an Apple table of a form not known (H12) stop writing only, and so does a video that XMP
  declares behind a fault (H22) or in a photo kept as found (H7); a content credential (H13), any other video and a
  second picture still refuse the photo when it is opened, and so stop reading too. A progressive
  photo whose tables this crate could not make again (J6) is refused when it is opened as well.
- **Compatibility** (decided): 3dea566 is the reference version of this rework, which leaves the
  record format alone. The trellis segments have since grown from 128 to 1,024 bits, so the set is
  written by 3dea566 built with today's `SEGMENT_BITS` and the answer its self-test then expects,
  and nothing else changed. A fixed set of files it could write (MPF images, Apple tables, camera
  memory, data kept as found, Samsung records of unknown kind) must read back whole after every
  change; combinations it already refused are tested by synthetic admission tests. In `extend`, the
  old photos are read as sources of parts, and a new photo passes the current admission.
- **Reasons** (decided): `Signed` only for a recognised binding (rule 3). A detected credential or a
  pointer to a remote manifest is enough to refuse writing; the reason says that the photo carries
  a credential, not that its signature was checked, and the core recognises a pointer locally and
  fetches nothing. A suspect record gets a reason and a notice of its own, not `Signed`: in the
  tree both are named `SuspectRecord` (the names stay open under Q14).
- **The tests the pipeline must pass** (decided): every refusal in combination with a layout fault,
  first H7 with X5, T3 with X5, a video or a large JPEG inside XMP padding or a gap between blocks;
  constraints that must hold together: T3 with J5 (a suspect record in a greyscale photo, whose
  length must be kept and cannot be: `LengthNotKept`), J4 with X1 or H10 under `strict`, C2 with
  H3, a header `cautious` takes with a payload over its cap, H17 with H14 (a segment after the
  scan holding the file's length: `auto` keeps the length, `free` refuses) and H17 with H13 (a
  credential there: refused); and each of them, where 3dea566 could write it, in files written by
  it as the compatibility set is.

## The settings and profiles

The values of `Settings::length` (`Length`) are technical settings about the file's layout:

- **`plain`**: only a file that holds nothing but its image and a basic header (EXIF, XMP, ICC,
  comments, other APPn segments): no MPF index, preview the EXIF block points at, XMP container
  item of any kind, aligned block, Apple table, data after the image, field kept as found, or field that holds
  the file's length. The length may change and no chroma moves. Anything else: `NotPlain`.
- **`strict`**: nothing after the image moves, and nothing is kept as found. One condition decides
  its length (in the tree): a new length unless some region
  or field must keep its place or size, the length kept if one must, and the photo refused if it
  must and cannot. Regions that must: data after the end marker (extra images, previews, trailers,
  camera memory), a field that holds the file's length (H14) or the main image's (H6), a segment
  between the last scan and the end marker (H17), bytes after a block's padding (J12, J16). A true Apple table alone does not: it is written again from the new scan
  either way. Where nothing must keep its place, a kept length moves nothing a file shows, while
  the steering and the chroma moves would change the coefficients' statistics for nothing. No
  field is rewritten but a true Apple table. Refused: data or fields kept as found, a stale Apple
  table, an XMP container that describes what the file does not have (H20), a photo of several
  scans (the headers between scans would move), a photo whose length must be kept and cannot be. What the header holds without pointing anywhere
  stays byte for byte and is taken.
- **`always`**: every photo keeps its length; data and fields kept as found are taken, with their
  notices. Its own case is a threat where the original size itself may be known outside the
  file: a cloud service's metadata, a backup's catalogue, a file overwritten in place.
- **`auto`** (default): the length is kept where a new one would give the change away or break the
  file, or where the placement is ambiguous; every other photo takes a new length with its fields
  rewritten.
- **`free`**: never kept; a photo that needs it is refused (`Layout`). For measurements.

The program offers profiles by goal (decided); the settings stay as technical choices under them:

- **Least detectable** (column `cautious`, plan): a strict choice of photo, a hard cap on the
  payload and a budget of chroma moves (Q15), and a plain refusal for any photo whose container is
  ambiguous, that holds a copy of the scene of unclear role, data whose dependence on the image is
  not known (unknown maker notes included, Q10) or the memory of a camera that leaves it (Q13); the
  ways out are another photo, then a stripped copy (below), then a new JPEG. The writing method
  (new length or kept length) is the one the measurements find less detectable for that kind of
  file; a kept length is not by itself less detectable. Standard mode first; the decoy modes only
  after their own measurements. Its payload contract is open (Q15). For a kind of file and payload
  that no measurement covers yet, it says that it cannot choose a verified method, and never falls
  back to `auto` without saying so.
- **Keep the photo as it is** (`auto`): HDR, previews and layout kept where they are verified; data
  kept as found named as kept, its meaning unknown. Samsung, iPhone and camera originals are
  written here.
- **New JPEG** (`fresh`, plan): an export of its own ([Planned outputs](#planned-outputs)).
- **Through a messenger** (plan): first, sending the JPEG as a file, which keeps every byte, and a
  check that the received file reads back; a mode that survives a messenger's recompression is
  separate work ([Planned outputs](#planned-outputs)).

The profiles answer different cover stories rather than ranking one scale. A photo that must look
like an untouched frame among a phone's or camera's own (`IMG_4821.JPG` among a thousand others)
is written in place (`auto`, `cautious`); a photo whose story allows a re-saved file (an export
from an editor, a forwarded photo, a wallpaper) may be better served by a new JPEG, which the
measurements may find the least detectable per bit, since it carries no copies of the scene and
can use side information.

**Simple and advanced modes** (decided for the program; the core's part planned):

- One recommendation, made by the core for every photo and job: which profile and setting this
  photo gets. The simple mode applies it without asking; the advanced mode shows it already chosen
  and lets the person change it.
- Before any writing, the core answers for every choice whether the photo is admitted, or refused
  and why (inside the core `Cover::writable_with` does this for the settings today; a public answer
  for every choice is planned). The advanced mode shows a refused choice as unavailable, with its
  reason ("least detectable: this photo holds a maker note whose meaning is not known"), so that a
  choice the photo does not support cannot be made. For a job of several photos a choice is
  unavailable when any photo refuses it, and that photo is named.
- Neither mode turns to a new JPEG on its own: it is a button with its preview, its room and its
  list of losses. When no choice admits a photo, the simple mode gives the reason and offers
  another photo, a stripped copy or a new JPEG.
- **A stripped copy** (StegoCode, plan; [ROADMAP.md](ROADMAP.md)): where everything a photo was
  refused for can be removed without recompression (unknown maker notes and segments, previews,
  gain maps, a vendor's trailer, the gap and blocks after the image), the program removes it in
  the exact form of one real metadata-removal tool, keeps the coded image byte for byte, and opens
  the copy at once under the profile that refused the original. The result is a photo stripped of
  its metadata, not a camera original; the copy before the record stays in memory or, saved on
  request, is kept private like the original. Not for a camera that leaves its memory, whose next
  photo still holds pieces of the original scan.
- What the simple mode recommends follows the measurements; until they exist it is `auto` (keep
  the photo as it is) for originals, and `cautious` is recommended only where the measurements show
  it less detectable for that kind of file.

The settings from `plain` to `free` are a scale of what may change in the file, not of how hard a
record is to find: `plain` may carry a thumbnail, `strict` takes unknown maker notes, `always` adds
chroma moves, `free` may give truer coefficient statistics with a layout the camera never writes,
and a new JPEG changes the whole cover. `strict` in particular is a promise about the layout (every
byte outside the scans in its place, nothing kept as found after the image), not about meaning: it
does not show that no field holds a signature or digest of the image, and its one-line
description in `Length::describe` says what it keeps and refuses (tree). Which of them, and
which profile, a host's simple mode uses is decided by the measurements, not by which looks
neater.

Under every setting the person is told to keep the original private (`KeepOriginalPrivate`):
whoever has it sees every change.

## The coded image

| ID  | What                                                                                                                    | Seen in                                                                                                                              | Class | plain                          | strict                                                            | always               | auto                                                 | free                | cautious | fresh   | Status                |
| --- | ----------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------ | ----- | ------------------------------ | ----------------------------------------------------------------- | -------------------- | ---------------------------------------------------- | ------------------- | -------- | ------- | --------------------- |
| J1  | Baseline or extended sequential JPEG, 8-bit, one scan, brightness at full sampling, at most ten blocks in a coding unit | nearly every original                                                                                                                | —     | ✓ new                          | ✓ new unless a region must keep its place, else ✓ same            | ✓ same               | ✓ new                                                | ✓ new               | ✓        | redo    | 3dea566; strict: tree |
| J2  | Restart markers, any interval                                                                                           | iPhone, iPad, Samsung, Lightroom, Snapseed                                                                                           | —     | ✓ new                          | as J1                                                             | ✓ same               | ✓ new                                                | ✓ new               | ✓        | redo    | 3dea566               |
| J3  | A restart marker after the last interval, whole or partial; intervals padded with zero bits                             | Samsung phones; DJI and Insta360 cameras (an interval of 65535)                                                                      | —     | ✓                              | ✓                                                                 | ✓                    | ✓                                                    | ✓                   | ✓        | redo    | tree                  |
| J4  | Several sequential scans, one per component                                                                             | rare                                                                                                                                 | —     | ✓ new                          | ✗ `TrailingData`                                                  | ✓ same, headers move | ✓ new                                                | ✓ new               | ✓        | redo    | tree                  |
| J5  | Greyscale (one component)                                                                                               | black-and-white exports                                                                                                              | —     | ✓ new                          | ✓ new unless a region must keep its place, else ✗ `LengthNotKept` | ✗ `LengthNotKept`    | ✓ new; ✗ `LengthNotKept` if it needs the length kept | ✓ new               | ✓        | offered | 3dea566; strict: tree |
| J6  | Progressive, its Huffman tables the best ones for their scans or complete ones                                          | GIMP 47 % of its files, Photoshop 17 %, Kyocera WX04K                                                                                | —     | ✓ new                          | ✗ `TrailingData`                                                  | ✗ `LengthNotKept`    | ✓ new; ✗ `LengthNotKept` if it needs the length kept | ✓ new               | ✓        | redo    | tree                  |
| J7  | Arithmetic coding, lossless, hierarchical, 12-bit samples                                                               | arithmetic coding: a Sharp SH-M04 (2 files)                                                                                          | —     | ✗ `JpegProfile`                | ✗ `JpegProfile`                                                   | ✗ `JpegProfile`      | ✗ `JpegProfile`                                      | ✗ `JpegProfile`     | ✗        | open    | 3dea566               |
| J8  | A baseline scan whose header says Se = 0 instead of 63                                                                  | photos edited in Samsung Gallery (11 of about 10,000, Galaxy S5 to S22+, Tab A8)                                                     | —     | ✓                              | ✓                                                                 | ✓                    | ✓                                                    | ✓                   | ✓        | redo    | tree                  |
| J9  | A scan that does not code back to its own bytes                                                                         | some encoders and edited files                                                                                                       | —     | ✗ `NotReproducible`            | ✗ `NotReproducible`                                               | ✗ `NotReproducible`  | ✗ `NotReproducible`                                  | ✗ `NotReproducible` | ✗        | offered | 3dea566               |
| J10 | Huffman tables made for the photo, lacking codes a site rule's moves need                                               | Photoshop, Lightroom, GIMP (own tables in 92 to 94 %)                                                                                | —     | ✗ `HuffmanTable` for that rule | same                                                              | same                 | same                                                 | same                | same     | redo    | 3dea566               |
| J11 | A damaged coded image: cut short, a code no block can have, other bytes inside the scan                                 | files cut or damaged on the way (a Canon EOS 600D, a Victure HC200, an iPad Pro 10.5 copy)                                           | —     | ✗ `Damaged`                    | ✗ `Damaged`                                                       | ✗ `Damaged`          | ✗ `Damaged`                                          | ✗ `Damaged`         | ✗        | ✗       | tree                  |
| J12 | Whole bytes of padding after the scan's last block, or after some restart intervals                                     | a Kodak LS743; Galaxy S24, S24 FE and S23 Ultra (single photos)                                                                      | —     | ✗ `Layout`                     | ✓ same                                                            | ✓ same               | ✓ same                                               | ✗ `Layout`          | ✓        | redo    | tree                  |
| J13 | Restart intervals padded unlike: each interval's padding all one-bits or all zero-bits                                  | phones of Xiaomi, Redmi, realme, OPPO, Motorola, vivo, Sony, OnePlus, Infinix, Nothing                                               | —     | ✓ new                          | ✓ new unless a region must keep its place, else ✓ same            | ✓ same               | ✓ new                                                | ✓ new               | ✓        | redo    | tree                  |
| J14 | A ZRL symbol right before a block's end, in a few blocks of a photo or in many                                          | old Samsung phones (GT-I8150, GT-S5220 and others of that series), a Polaroid iF045                                                  | —     | ✓ new                          | ✓ new unless a region must keep its place, else ✓ same            | ✓ same               | ✓ new                                                | ✓ new               | ✓        | redo    | tree                  |
| J15 | Padding bits that mix one-bits and zero-bits within a byte                                                              | a Panasonic TS7                                                                                                                      | —     | ✓ new                          | ✓ new unless a region must keep its place, else ✓ same            | ✓ same               | ✓ new                                                | ✓ new               | ✓        | redo    | tree                  |
| J16 | Other bytes after the scan's last block, any number and any kind                                                        | old Samsung phones (a log of the autofocus and white balance), Sony Ericsson P990i, Casio QV-2100, Samsung Digimax 130, Sharp V801SH | —     | ✗ `Layout`                     | ✗ `TrailingData`                                                  | ✓ same               | ✓ same                                               | ✗ `Layout`          | ✓        | redo    | tree                  |

- **J1.** Under `always` even a file with nothing after its image keeps its length: the steering
  and the chroma fix run although nothing in the file would show a new length; that pays only
  where the original size may be known from outside. `strict` gives such a file a new length unless
  some region or field must keep its place (the condition under The settings and profiles; tree),
  so that its coefficients' statistics are the record's alone.
- **J2.** With markers, a chroma move changes only its own interval, by about a byte, so the fix
  needs more moves (up to 20 measured on a 24-megapixel iPhone photo, against 1 to 5 without
  markers). This is why the steering's square term exists (W1) and why the decoy mode is the hard
  case (W3).
- **J3.** Every one of these habits is written back as the camera wrote it; the reproduction check
  (J9) proves it per photo. A marker after the last interval has the next number and nothing
  after it; DJI's and Insta360's cameras write it after the partial interval their interval of
  65535 leaves (25 originals of 8 models in the sets).
- **J4.** Only the chroma scans can make up the luminance scan's difference, so the file keeps its
  total length but the headers of later scans move by a few bytes. `strict` promises every byte
  outside the scans at its place, so it refuses such a photo (`TrailingData`, tree). The other
  settings take it.
- **J5.** No chroma, so no fix: refused before any work wherever the length must be kept (the room
  is reported as none, so `fit` and `inspect` agree with writing). With `strict` giving a file whose
  regions need no place kept a new length (J1), such a greyscale file is taken there too. A new JPEG
  takes it with a new length.
- **J6.** Written back as progressive, with the same scans in the same order. Its encoder makes
  every Huffman table for the symbols its scans hold, so a change needs new tables: with the old
  ones a code can be missing, and a table that is no longer the best one for its scans shows that
  something changed after it was made. Two orders of settling equal counts were met and are told
  apart by the photo's own tables: libjpeg's (T.81 K.2) and Photoshop's, which takes the symbols
  by size and then by run and keeps a joined pair at the place of its second. A table that is not
  the best one but codes the whole family of symbols of its band (every run with every size the bit
  position allows, those included that a scan of this length or these parameters never uses) stays
  byte for byte: one encoder writes the same six into every photo. Any other table, one that would
  do for the photo's own scans among them, is `NotReproducible`. Of 312 progressive files
  of the public sets 303 come back byte for byte; of the 262 of them told apart, 227 have
  libjpeg's tables, 27 Photoshop's and 8 fixed ones. Six files have tables of other kinds (two of
  a SIGMA dp1 Quattro, one each of a GT-S8600, a MOTORIZR Z8, an iQOO Z9s and a OnePlus Nord CE3),
  two are J7, and one (a Meizu PRO 6s) lacks its last scan. A photo that lacks some bits is
  `JpegProfile`, since a change could not be coded. The length is not kept: the tables' sizes
  change with the scans, and chroma moves cannot steer them. Nearly all these files were saved
  again by a program or a site, while the detectability measurements, still to be made, are planned
  on camera originals: how well a record hides in these files needs a group of its own.
- **J8.** A sequential scan's spectral selection is always 0..63, so decoders ignore the Se byte;
  libjpeg reads such a scan with a warning ("Invalid SOS parameters for sequential JPEG"). The
  scan is read as 0..63 and its header kept as written; Se = 0 is the one form taken, as the only
  one seen, in 11 photos of Samsung phones and a tablet edited in Samsung Gallery.
- **J9 (decided).** Writing into a photo in place either gives back the original's scans exactly
  or refuses; every re-encoding belongs to the new JPEG, which is offered. Writing such a scan in
  this crate's own coding, planned before, is dropped: it would change far more bytes than the
  record, everywhere the photo's encoder differs from this crate's.
- **J10.** A site rule whose moves the photo's own tables cannot code refuses the photo
  (`HuffmanTable`); another rule may take it. The chroma fix skips candidates its tables cannot
  code.
- **J11.** `Damaged` names what is wrong (`Damage::CutShort`, `Corrupt`, `LeftOver`). libjpeg
  shows such a photo, filling in what is missing or skipping what is wrong, and warns ("premature
  end", "extraneous bytes"); it could not be written back as it is. A new JPEG would need a decoder
  as forgiving as libjpeg's. An interval before the last that runs out of bits is `Corrupt`; coded
  data too short for the blocks the header claims is `CutShort`; bytes other than padding before a
  marker inside the scan are `LeftOver`. Restart markers out of turn, or fewer intervals than the
  image needs, stay `Jpeg`: damage or a habit not known. What follows the last block is J16.
- **J12.** After the last block it is seen in one camera's file, so whether the number of whole
  bytes follows where that block ends is not known: such a photo keeps its length (`Layout`), and a
  new length waits for more samples. Four photos (two of a Galaxy S24, an S24 FE, an S23 Ultra; hundreds of
  others of these models have none) have one such byte after every eighth restart interval, but for
  some, and after the last: the place goes by the interval's number, not by its bits, so each stays with
  its interval. The padding bit of an interval whose last block ends on a byte comes from the whole
  bytes alone.
- **J13 (tree).** Many phones' hardware encoders pad each restart interval with whatever bit it
  comes to: in one photo about half the intervals end in one-bits and half in zero-bits, with no
  rule found (not the last data bit, not the interval's number). Before, a scan had to be padded
  alike and such photos were refused as `NotReproducible`: all six checked of the 81 photos
  refused so among 1,307 asked again. Each interval now keeps its own bit, written back as
  found; a changed interval keeps it too, an interval that ends on a byte taking the one before.
  Asked again with J13 and J14, 61 of the 63 photos last refused as `NotReproducible` in the
  surveys are taken; with J15 and J14 without its limit, all 63 are.
- **J14 (tree).** Some encoders write a ZRL (sixteen zeros) right before the end of a block, which
  a reader skips: in a GT-S5220 photo, 5 chroma blocks of about 74,000, with no rule found (tens of
  thousands of blocks of the same shape have none). Before, such photos were refused as
  `NotReproducible`. The blocks and their counts are kept as found and written back; a changed
  block keeps its ZRLs as long as a zero is left for the end symbol. A Polaroid iF045 writes one
  in about four of ten chroma blocks with room for it (84,349 blocks in one photo), again with no
  rule found; a limit of one block in 256 refused it before. The counts are kept in a map of two
  bits a block, a quarter byte, which the memory estimates count.
- **J15 (tree).** A Panasonic TS7 leaves the padding of its scan's last byte neither all one-bits
  nor all zero-bits (`11110` and `110101` in the two photos of the sets), bits that repeat
  nothing earlier in the stream. Each interval's padding bits are kept as found and written back;
  a new length that needs fewer takes the first of them, one that needs more repeats them. The
  camera's rule for these bits is not known from two photos, so where the last byte holds more or
  fewer padding bits than before (a new length, or a kept one, which keeps bytes, not bits), the
  bits written may be ones the camera never writes; more samples would show the rule. Whole bytes
  after mixed bits are data (J16).
- **J16 (tree).** Decoders stop at the last block and pass over what follows it up to the end
  marker; libjpeg warns of them only where its read-ahead has not passed them. Old phones leave bytes there:
  Samsung's of 2009 to 2011 a log of the autofocus and the white balance (it starts with
  `DEBUGINF`, `ALAWBLOG` or `JONGHYUB`; 111 to 1,020 bytes, 20 KB on an SM-C105, 160 to 220 KB on
  an SCH-I400), those with a Telechips processor the byte 0x01, a Digimax 130 and a Casio QV-2100
  two bytes, a Sony Ericsson P990i seven or eight; a Sharp V801SH and a Sony Ericsson T637 what
  looks like more coded data. Whatever stands there, of any length and with any markers a scan may
  hold, is kept byte for byte after the scan's last block. Its meaning is not checked, and it may
  tell of the image or its length, so the file keeps its length and the notice is `KeptAsFound`;
  the strict setting refuses the photo. Before a marker inside the scan such bytes stay damage
  (J11): there they mean the blocks were not read as they were written.
- **0xFF fill bytes before restart markers (not taken).** T.81 allows them. A RYZE Tello writes
  0 to 7 so that every interval starts at a multiple of 8 bytes in the file (all 724 of two photos). Kept
  as found, they would leave a changed interval off that grid, so such a photo is refused (`Jpeg`)
  until the writer places them by the rule.

## Header segments

| ID  | What                                                                                                                                                              | Seen in                                                                      | Class       | plain             | strict                     | always                  | auto                    | free                    | cautious  | fresh                      | Status                          |
| --- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------- | ----------- | ----------------- | -------------------------- | ----------------------- | ----------------------- | ----------------------- | --------- | -------------------------- | ------------------------------- |
| H1  | EXIF block that this crate follows                                                                                                                                | nearly every original                                                        | `followed`  | ✓                 | ✓                          | ✓                       | ✓                       | ✓                       | ✓         | redo (small set)           | 3dea566                         |
| H2  | EXIF block or XMP packet that cannot be followed, or a faulty part of a packet, nothing after the image                                                           | edited files                                                                 | `opaque`    | ✓                 | ✓                          | ✓                       | ✓                       | ✓                       | ✗ (Q10)   | drop                       | 3dea566; part of a packet: tree |
| H3  | Maker notes of unknown layout                                                                                                                                     | most cameras and phones                                                      | `opaque`    | ✓                 | ✓                          | ✓                       | ✓                       | ✓                       | ✗ (Q10)   | drop                       | 3dea566                         |
| H4  | EXIF thumbnail (IFD1, inside the segment)                                                                                                                         | 6,985 of 7,391 originals                                                     | `followed`  | ✓                 | ✓                          | ✓                       | ✓                       | ✓                       | open (Q7) | redo or drop               | 3dea566                         |
| H5  | XMP: ratings, face regions, editing history                                                                                                                       | cameras, iPad, editors                                                       | `followed`  | ✓                 | ✓                          | ✓                       | ✓                       | ✓                       | ✓         | drop history               | 3dea566                         |
| H6  | XMP container (Ultra HDR) that is true: the main image's decimal length, with the gain maps it describes or alone                                                 | Galaxy S25 Ultra                                                             | `followed`  | ✗ `NotPlain`      | ✓ same                     | ✓ same                  | ✓ new, length rewritten | ✓ new, length rewritten | open (Q7) | dropped with SDR base (Q6) | 3dea566; alone: tree            |
| H7  | XMP Motion Photo or MicroVideo                                                                                                                                    | 74 originals (Samsung, Google)                                               | `duplicate` | ✗ `Video`         | ✗ `Video`                  | ✗ `Video`               | ✗ `Video`               | ✗ `Video`               | ✗         | offered, a still frame     | 3dea566; kept as found: tree    |
| H8  | XMP naming an unblurred original (`GImage:Data`, `GImage:Mime`), under any prefix                                                                                 | Google Camera's Lens Blur                                                    | `duplicate` | ✗ `SecondPicture` | ✗ `SecondPicture`          | ✗ `SecondPicture`       | ✗ `SecondPicture`       | ✗ `SecondPicture`       | ✗         | offered                    | 3dea566; any prefix: tree       |
| H9  | APP2 ICC profile; APP2 ISO 21496-1 gain-map metadata                                                                                                              | many; iPhone 16 Pro (iOS 18)                                                 | `followed`  | ✓                 | ✓                          | ✓                       | ✓                       | ✓                       | ✓         | ICC kept or converted      | 3dea566                         |
| H10 | APP10 `AROT`, Apple's table of restart places, true                                                                                                               | iPhone and iPad JPEGs of some encoders                                       | `followed`  | ✗ `NotPlain`      | as J1, the table rewritten | ✓ same, table rewritten | ✓ new, table rewritten  | ✓ new, table rewritten  | ✓         | drop                       | 3dea566                         |
| H11 | `AROT` of the known form whose entries miss the markers (stale)                                                                                                   | an iPhone 11 Pro Max file resized by an editor                               | `stale`     | ✗ `NotPlain`      | ✗ `TrailingData`           | ✓ same, kept stale      | ✓ new, kept stale       | ✓ new, kept stale       | ✗         | offered                    | tree                            |
| H12 | `AROT` of another form, two tables, or every entry off by one amount                                                                                              | none met                                                                     | `opaque`    | ✗ `NotPlain`      | ✗ `Metadata`               | ✗ `Metadata`            | ✗ `Metadata`            | ✗ `Metadata`            | ✗         | offered                    | 3dea566; offset: tree           |
| H13 | Content credential: APP11 JUMBF or a JUMBF field of the EXIF block (C2PA); planned: a pointer to a remote manifest                                                | phones that sign (Honor, OPPO, vivo: 38 of the sets)                         | `bound`     | ✗ `Signed`        | ✗ `Signed`                 | ✗ `Signed`              | ✗ `Signed`              | ✗ `Signed`              | ✗         | offered, unsigned          | 3dea566; remote: plan           |
| H14 | An APPn segment or comment that holds the file's length as a 32-bit number                                                                                        | Qualcomm debug metadata on a Xiaomi MI 8                                     | `followed`  | ✗ `NotPlain`      | ✓ same                     | ✓ same                  | ✓ same                  | ✗ `Layout`              | ✓         | drop                       | 3dea566                         |
| H15 | Vendor segments: Huawei APP7–APP9, Honor APP6–APP9, Xiaomi APP3, NVIDIA APP5, Sony empty APP3–APP5, Qualcomm APP4, Photoshop APP13, Adobe APP14, comments         | phones and editors                                                           | `opaque`    | ✓                 | ✓                          | ✓                       | ✓                       | ✓                       | ✗ (Q10)   | drop                       | 3dea566                         |
| H16 | Two MPF segments                                                                                                                                                  | none met                                                                     | `opaque`    | ✗ `NotPlain`      | ✗ `TrailingData`           | ✓ same, as found        | ✓ same, as found        | ✗ `Layout`              | ✗         | offered                    | 3dea566                         |
| H17 | A segment (APPn, comment, table) between the last scan and the end marker, which the parser accepts                                                               | not searched for in the sets yet                                             | `opaque`    | ✗ `NotPlain`      | ✓ same                     | ✓ same                  | ✓ new, moved as it is   | ✓ new, moved as it is   | ✗ (Q10)   | drop                       | tree                            |
| H18 | A camera's own image authentication in its maker note, turned on: Canon's original decision data, Nikon's image authentication                                    | 16 Nikon (D200 to D3X) and 7 Canon photos of the sets                        | `bound`     | ✗ `Signed`        | ✗ `Signed`                 | ✗ `Signed`              | ✗ `Signed`              | ✗ `Signed`              | ✗         | offered, without it        | tree                            |
| H19 | Zero bytes before a header segment, which libjpeg passes over                                                                                                     | a Leica M10-P's preview (its first segment padded to 512 bytes)              | `opaque`    | ✓                 | ✓                          | ✓                       | ✓                       | ✓                       | ✓         | drop                       | tree                            |
| H20 | XMP container describing what the file does not have, nothing after the image: a gain map, other data with a length, padding, or another length of the main image | HDR photos of an Insta360 X6 (Photoshop) and a motorola razr 60, saved again | `stale`     | ✗ `NotPlain`      | ✗ `TrailingData`           | ✓ same, kept stale      | ✓ new, kept stale       | ✓ new, kept stale       | ✗         | offered                    | tree                            |
| H21 | XMP container that names only the main image, its length absent or 0, nothing after the image                                                                     | none met                                                                     | `followed`  | ✗ `NotPlain`      | ✓ new                      | ✓ same                  | ✓ new                   | ✓ new                   | ✓         | drop                       | tree                            |
| H22 | A video that XMP declares behind a fault (H7)                                                                                                                     | none met                                                                     | `duplicate` | ✗ `Video`         | ✗ `Video`                  | ✗ `Video`               | ✗ `Video`               | ✗ `Video`               | ✗         | offered, a still frame     | tree                            |

- **H1.** Followed means: the previews it points at are known (X7 to X9), and its fields are
  rewritten when what they point at moves. In a new JPEG a small set of fields is written anew
  (Q6).
- **H2.** With nothing after the image, no field can point at data that moves, so a block this
  crate cannot read is kept as it is. That says nothing about fields that point into the image or
  are computed from it, which is why it is `opaque`. With data after the image the same block makes
  the photo kept as found (rule 6).
- **H3.** Unknown maker notes are kept byte for byte; no offset inside them is rewritten. A known
  maker note that points outside its segment is H1 or X7 to X9. `cautious` refuses a photo with
  an unknown maker note (decided, Q10): whether something in it depends on the image is not known.
  Nearly every camera and phone original has one, so `cautious` takes mostly files without one
  (exports, forwarded photos) and offers another photo first, then a stripped copy, then a new
  JPEG.
- **H4.** A smaller copy of the photo as it was before the record. None of 392 thumbnails and 153
  MPF previews was made again exactly from the main image by the pipelines tried (the closest
  agreed in 99.2 % and 98.2 % of coefficients): those pipelines do not reproduce them, which does
  not show that no pipeline does. Kept as it is in a camera JPEG; its effect on a detector is
  measured before `cautious` decides (Q7). An IFD whose JPEG is declared with compression 7 (as
  Leica's IFD2) counts as a preview the EXIF block points at, so `plain` refuses such a photo; the
  usual IFD1 thumbnail (compression 6) does not.
- **H6.** The decimal length is rewritten for a new length (its own width may change; up to 16
  rounds settle it). A number written with zeros before it keeps its width, and only a longer one
  widens it. An XMP container that counts padding or names a gain map contradicts an aligned
  block beside it and makes the photo kept as found. An item that is not of its form, with nothing
  after the image (H2), stays as it is and takes nothing from the rest of the packet: each true
  length of the main image, before it, after it or in the faulty item itself, still follows a new
  one. A length is followed as an attribute of at most ten plain digits; one written in another way
  is not of its form and stays as it is, true or not. `plain` refuses any container item, whatever it says: such a photo holds, or says it
  holds, more than its image (H6, H20, H21).
- **H7, H8.** Near-duplicates of the scene help a detector more than a record could hide from it.
  A Motion Photo declaration counts in a photo kept as found too, one whose MPF index is broken or
  whose data after the image is not followed. Earlier versions passed over it there and wrote into
  such photos, so the photo opens and reads as before, and no setting writes into it.
- **H22.** Earlier versions stopped reading a packet at its first fault (an old length of the main
  image, a gain map without a length, other data with one, a second main image, padding that is no
  number) and never saw a video declared after it, and what it left out could hide one in a later packet, so
  such a photo may hold a record: it opens and reads, and no setting writes into it. The reason comes before `NotPlain`.
- **H10.** The only field `strict` rewrites: a table left as it was would no longer name the new
  markers (after one record 1 of 188 entries still did), which shows an edit. Notice:
  `RestartPlaces`. A gain map's own table stays true with its unchanged image. Under `strict`, a
  photo of one scan with a true table and no region that must keep its place (H14, H17, data after
  the end marker) takes a new length like J1, the table written again from the new scan (tree).
- **H11.** Kept as found under `always`, `auto` and `free`, as wrong as it was: a stale table that
  suddenly became right would show that something else touched the file. Notice:
  `StaleRestartPlaces`. `strict` refuses it with `TrailingData` (tree), and `cautious` will.
- **H12.** A later form might be one this crate would leave stale, so it is not guessed at. A table
  whose every entry is off by one amount (two or more entries) reads as counted from another base
  (tree).
- **H13.** Any change breaks the signature, which anyone can check. Planned: a pointer in XMP to a
  manifest kept elsewhere counts too. In a new JPEG the credential is absent; the program says the
  original keeps its signature and the new file has none.
- **H14.** A new length would leave the field stale, so the length is kept. A chance match costs
  only that. Today only the file's length as a 32-bit number is searched in any APP segment or
  comment. Planned, field by field: the main image's length and decimal forms only in fields whose
  meaning is recognised, since a chance match of a decimal number in free text would keep the
  length, add chroma moves or end in `LengthNotKept` for nothing.
- **H15.** Kept byte for byte. They were searched for 32-bit values equal to positions in the file,
  and none was found; a negative search is not proof, and their contents were not checked for
  anything computed from the image (Q10). No general scan for hash-like bytes is planned: it gives
  no reliable answer; specific known binding formats are checked instead.
- **H17.** A place, not a kind: the parser accepts application segments, comments and tables
  after a scan, before the end marker; the sets were not searched for it after the last scan yet. A plain
  one (a comment) has nothing pointing at it, so a new length moves it as it is; but it lies inside
  what a camera or editor wrote as the image, so `strict` and `always` keep its place (the length
  kept), and `plain` refuses it as more than a plain file (tree). What it holds adds its own row's constraints: a field holding the length (H14) keeps the
  length under `auto` and is refused under `free`; a credential (H13) refuses writing.
- **H18 (tree).** Some bodies can sign their images inside the maker note: Canon's original
  decision data (added with Canon's data verification kit) and Nikon's image authentication, by
  ExifTool's descriptions of their tags. Turned on, any change of the image breaks the check,
  exactly as with a content credential, so every setting refuses it with `Signed`, not `cautious`
  alone. The maker notes of the collected sets were searched first (2,411 Canon and Nikon photos
  with a MakerNote): Nikon's `0x0020` is 1 in 16 photos (D200, D300, D300S, D700, D3X) and 0 in
  54; Canon's `0x0083` is non-zero in 13 and 0 in 402. Canon's offset counts from the file's start,
  where 7 of the 13 hold the data's own start, four 0xFF bytes; the other 6 are edited or reduced
  copies whose offset leads elsewhere, a check already broken, and are taken. Nikon's flag alone
  refuses the photo, as where Nikon keeps the signature is not known here.
- **H19.** In a Leica M10-P's MPF preview two zero bytes follow the Exif segment, so that the next
  one starts 512 bytes into the preview; libjpeg passes over them with a warning. Every walk of a
  header passes over zero bytes before a segment too, any number of them (right after the start
  marker included): the parser, the container's list of segments, the search for a second picture
  and the file inspection, in a preview and in the main image's header alike. The same walks pass
  over any number of 0xFF fill bytes before a marker, which the standard allows, and zeros
  followed by such fill bytes. They stay as found with the rest of the header; the tests cover 1
  to 1000 zeros, fill bytes and both.
- **H20.** An editor or a site drops the gain map and leaves its entry, with its length, in XMP, or
  leaves the length the main image had before. With nothing after the image such numbers point at
  nothing: they stay as they are, as wrong as they were, and the photo takes a new length, a true
  length of the main image beside them following it (H6). Any byte after the image brings the doubt
  back, and the photo is kept as found. `strict` and `plain` refuse it, as they do a stale table
  (H11). A container that is both stale and faulty (H2) counts as stale.
- **H21.** A length of 0, or none, says nothing of the file, so nothing is rewritten and any length
  may follow.

## Extra images and previews

| ID  | What                                                                                                                                   | Seen in                                                          | Class       | plain             | strict            | always            | auto                                       | free                     | cautious  | fresh                                                       | Status                   |
| --- | -------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------- | ----------- | ----------------- | ----------------- | ----------------- | ------------------------------------------ | ------------------------ | --------- | ----------------------------------------------------------- | ------------------------ |
| X1  | MPF images right after the main one: HDR gain map, depth map, portrait mattes                                                          | iPhone 12 and later, other phones (1,433 originals)              | `followed`  | ✗ `NotPlain`      | ✓ same            | ✓ same            | ✓ new, offsets and main size rewritten     | ✓ new, offsets rewritten | open (Q7) | drop; gain map dropped with SDR base, HDR base not yet (Q6) | 3dea566                  |
| X2  | An MPF image or preview larger than half the photo each way (the half rounded up), turned or not                                       | none met as an MPF image; after the image see T14                | `duplicate` | ✗ `SecondPicture` | ✗ `SecondPicture` | ✗ `SecondPicture` | ✗ `SecondPicture`                          | ✗ `SecondPicture`        | ✗         | offered                                                     | 3dea566; turned: tree    |
| X3  | A gain map of half the size of a photo with odd sides (2735×2051 with 1368×1026)                                                       | iPhone 12 Pro Max, 17 Pro Max cropped in an editor               | `followed`  | ✗ `NotPlain`      | ✓ same            | ✓ same            | ✓ new                                      | ✓ new                    | open (Q7) | as X1                                                       | tree                     |
| X4  | The first MPF entry's size left stale by the camera                                                                                    | some cameras                                                     | `source`    | ✗ `NotPlain`      | ✓ same            | ✓ same            | ✓ new, kept stale                          | ✓ new, kept stale        | ✓         | drop                                                        | 3dea566                  |
| X5  | An MPF index or preview offset that contradicts the file                                                                               | an edited iPhone 12 Pro Max; Windows Photos keeps a camera's MPF | `opaque`    | ✗ `NotPlain`      | ✗ `TrailingData`  | ✓ same, as found  | ✓ same, as found                           | ✗ `Layout`               | ✗         | offered                                                     | 3dea566                  |
| X6  | OnePlus 12: the gain map's MPF size 16 bytes over, covering the trailer after it                                                       | OnePlus 12                                                       | `opaque`    | ✗ `NotPlain`      | ✗ `TrailingData`  | ✓ same, as found  | ✓ same, as found                           | ✗ `Layout`               | ✗         | offered                                                     | 3dea566; follow it: plan |
| X7  | Previews the EXIF block points at, after the image (Leica IFD2, Sony `0x2001`, Olympus, OM System)                                     | Leica, Sony, Olympus, OM System                                  | `followed`  | ✗ `NotPlain`      | ✓ same            | ✓ same            | ✓ same, as its camera aligns it (C1 to C4) | ✓ new, offset rewritten  | open (Q7) | drop                                                        | 3dea566                  |
| X8  | OM System's focus block, pointed at twice by the maker note (one extra block to a host)                                                | OM System                                                        | `followed`  | ✗ `NotPlain`      | ✓ same            | ✓ same            | ✓ same, as its camera aligns it (C1 to C4) | ✓ new                    | ✓         | drop                                                        | 3dea566                  |
| X9  | Sony's hidden data block (maker note `0x2044`)                                                                                         | Sony A1 II, A7C II, A7R V, A6700, ZV-E1, ZV-E10 II               | `followed`  | ✗ `NotPlain`      | ✓ same            | ✓ same            | ✓ same, as its camera aligns it (C1 to C4) | ✓ new                    | ✗ (Q10)   | drop                                                        | 3dea566                  |
| X10 | A preview that starts inside the image, more than 32 images or previews, or a vendor preview layout this crate knows but cannot follow | none met in originals                                            | `opaque`    | ✗ `NotPlain`      | ✗ `TrailingData`  | ✓ same, as found  | ✓ same, as found                           | ✗ `Layout`               | ✗         | offered                                                     | 3dea566                  |

- **Roles** (decided): an extra image is classed by its role, its size only as the fallback. A copy
  of the scene (a preview, a thumbnail) is a reference a detector may use; a derived map (an HDR
  gain map, a depth map, a matte) is made from the capture and is not a copy; an embedding of
  unknown role is `opaque`. For an embedded image whose role is not recognised, the size rule is the
  fallback for refusing a second picture: larger than half the photo each way, the sides compared
  longer with longer, so turned or not (tree; the area rule decided first was not chosen, X2). It is
  no boundary of
  safety: above it a copy is almost certainly a near-duplicate; below it the copy is side
  information of unknown weight (one at 49 % each way still holds about a quarter of the pixels),
  which the measurement of copies decides (Q7). A recognised HDR gain map is judged by its role,
  not by this rule, since its format allows it another size. A new JPEG leaves out every copy of
  the scene besides the main image by default.
- **X1.** Phones put the extra images right after the main one, so they move with it and their
  offsets are rewritten; `auto` gives them a new length.
- **X2.** A JPEG over the size rule (Roles), wherever it sits (MPF image, preview, or in data kept
  as found), is a second picture of the scene. The search walks each embedded JPEG's
  segments to its frame header; a walk that reaches a place an earlier walk passed stops, so a
  crafted file can no longer make it take hours (tree; before, a 16 MiB tail took about three
  hours). The half is rounded up (tree), so X3 passes. The sides are compared longer with
  longer and shorter with shorter, so a copy turned on its side (1800×2800 in a 4000×3000 photo)
  is caught and a turned half-size gain map passes (tree). The area with a quarter of the photo's,
  decided first, was tried on the 3,413 surveyed photos with data after the image and not chosen:
  it would refuse a Xiaomi 17 Pro Max gain map of 2048×1366 in a 4096×2730 photo, one row over the
  half, and chance bytes in an OM-1 Mark II's trailer read as a frame of 1280×14848. A frame
  header counts only when its length fits its components (8 + 3 per component) and its precision
  is 2 to 16 bits (tree): before, chance bytes after an iQOO 13 image, read as 13826×57088 with
  127 components, refused the photo. Smaller copies are common: 24 to 45 megapixel cameras carry previews of about 1616×1080
  or 1920×1280, about 2 megapixels of the scene before the record (Q7).
- **X5, X6.** Keeping a wrong field as found, rather than correcting it, matters: an editor's stale
  field that suddenly became right would show another touch. With the length kept nothing after
  the image moves, so no field has to be followed. Notice: `KeptAsFound`. X6 is how the camera
  writes; planned: follow it as a known layout (size kept, offset moved).
- **X7 to X9.** Planned: make a preview again from the written photo where a pipeline reproduces
  it exactly (ROADMAP, Formats); today every preview is kept as it is.
- **X7.** Sony puts 32 bytes before the JPEG that `0x2001` points at. The block, prefix and JPEG
  together, is what an aligned place, a gap and a move are counted from; the JPEG inside it is what
  is read as an image. An MPF entry names the JPEG; one that
  names the prefix points at no image, and the photo is kept as found.
- **X7, X8.** Each block counts once in `PhotoInfo::extra_images`, however many fields name it; in
  a photo kept as found nothing was followed, and the number is what its MPF index declares.
- **X9.** Its offset is followed, its contents are not known (up to about 1 MB). Newer Sony models
  offer an in-camera authenticity feature (C2PA, refused as H13); whether anything in this block
  depends on the image is to be checked on frames of one series (a field that changes chaotically
  from frame to frame, in step with the image, would be one). Until then `cautious` treats its
  contents as `opaque`.

## Aligned blocks and camera memory

Cameras put the preview at the next place of a fixed alignment after the main image and fill the
gap before it; most leave bytes of earlier photos there ([TECHNICAL.md, Camera memory after the
image](TECHNICAL.md#camera-memory-after-the-image)).

| ID  | What                                                                                                                          | Seen in                                                            | Class                               | plain        | strict                                               | always           | auto                                                     | free                                            | cautious    | fresh                   | Status                           |
| --- | ----------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------ | ----------------------------------- | ------------ | ---------------------------------------------------- | ---------------- | -------------------------------------------------------- | ----------------------------------------------- | ----------- | ----------------------- | -------------------------------- |
| C1  | Measured rule, the camera clears the whole gap                                                                                | Nikon, Sony                                                        | `followed`                          | ✗ `NotPlain` | ✓ same                                               | ✓ same           | ✓ same until Q4 is measured                              | ✓ new by the rule                               | ✓           | drop                    | tree; Q4: open                   |
| C2  | Measured rule, the camera clears part of the gap                                                                              | Panasonic G9M2, S5M2, S9; Leica Q3, SL3; OM System OM-1, OM-3      | `memory`                            | ✗ `NotPlain` | ✓ same                                               | ✓ same           | ✓ same                                                   | ✗ `Layout`; ✓ new if blank                      | ✗ (Q13)     | offered, memory dropped | tree                             |
| C3  | Measured rule, the camera clears none of the gap                                                                              | Canon; Panasonic G9, S5; Leica SL2, Q2; OM-5; Olympus E-M1 III     | `memory`                            | ✗ `NotPlain` | ✓ same                                               | ✓ same           | ✓ same                                                   | ✗ `Layout`; ✓ new if blank                      | ✗ (Q13)     | offered, memory dropped | tree                             |
| C4  | An aligning camera whose rule is not measured                                                                                 | Fujifilm, Ricoh, Sigma, other Panasonic, Leica, OM, Olympus models | `ambiguous`                         | ✗ `NotPlain` | ✓ same; ✗ `TrailingData` if its gap is no known fill | ✓ same           | ✓ same                                                   | ✗ `Layout`                                      | ✗ ambiguous | offered                 | 3dea566; zero gap below 16: tree |
| C5  | Panasonic GH6: its preview follows a block of 0 to 384 bytes the file does not explain                                        | Panasonic GH6 (13 originals)                                       | `opaque`                            | ✗ `NotPlain` | ✗ `TrailingData`                                     | ✓ same, as found | ✓ same, as found                                         | ✗ `Layout`                                      | ✗           | offered                 | 3dea566                          |
| C6  | The rest of the last sector after the preview                                                                                 | Panasonic, Leica (126 originals)                                   | `memory`                            | ✗ `NotPlain` | ✓ same                                               | ✓ same           | ✓ same                                                   | ✓ new if blank, else ✗ `Layout`                 | ✗ (Q13)     | drop                    | tree                             |
| C7  | Gaps between later blocks that hold anything but one value                                                                    | some cameras                                                       | `ambiguous`                         | ✗ `NotPlain` | ✓ same                                               | ✓ same           | ✓ same                                                   | ✗ `Layout`                                      | ✗ ambiguous | drop                    | 3dea566                          |
| C8  | A block right at the image's end, of a camera that aligns: measured model, or a maker that aligns with its model not measured | about 1 in 64 frames of such a camera                              | `followed`, `memory` or `ambiguous` | ✗ `NotPlain` | ✓ same                                               | ✓ same           | measured: by its rule, as C1 to C3; not measured: ✓ same | measured: as C1 to C3; not measured: ✗ `Layout` | as C1 to C4 | drop                    | tree                             |
| C9  | The rest of a OnePlus camera's output buffer after the image                                                                  | OnePlus 8T (256 KiB), 3 and 3T (111 originals)                     | `memory`                            | ✗ `NotPlain` | ✓ same                                               | ✓ same           | ✓ same                                                   | ✗ `Layout`                                      | ✗ (Q13)     | offered, buffer dropped | 3dea566                          |
| C10 | Memory-like tails of phones (mostly 00 and FF with other bytes)                                                               | OnePlus 2, 7T Pro; Xiaomi MI 5s, Redmi Note 6 Pro; nubia Z11       | `opaque`                            | ✗ `NotPlain` | ✗ `TrailingData`                                     | ✓ same, as found | ✓ same, as found                                         | ✗ `Layout`                                      | ✗           | offered                 | 3dea566                          |
| C11 | A photo of a camera measured to leave memory, kept as found for a contradicting field                                         | an edited Canon or Panasonic original with a stale MPF index       | `opaque`                            | ✗ `NotPlain` | ✗ `TrailingData`                                     | ✓ same, as found | ✓ same, as found                                         | ✗ `Layout`                                      | ✗           | offered                 | tree                             |

- **What the memory gives away.** A new length moves the memory with the preview (no longer where
  the photo before shows it), and a longer gap needs bytes no file shows; the next photo of the
  same camera keeps this one's original bytes in its own gap, which no way of writing can hide;
  writing only the lengths that need no memory leaves gaps shorter than the camera's own. Notice
  for every photo whose camera leaves memory: `KeepNeighboursPrivate` (keep the photos taken just
  before and after private too), shown in the simple mode.
- **Memory and ambiguity (decided, Q13).** `memory` means a measured camera known to leave bytes of
  earlier frames (C2, C3, C6, C9); `ambiguous` means only that a placement or gap is not
  understood (C4, C7, C8 of a model not measured), which alone does not show that a neighbouring
  photo holds the original's bytes. `cautious` refuses both: `memory` because its threat model
  includes an observer with the whole library, who finds the change in the next photo's gap
  whatever the payload and however the length is kept; `ambiguous` because the container is not
  understood. The advanced mode can let a `memory` photo through after the person confirms that
  the photos taken just before and after are gone or will never be seen. The first way out offered
  is another photo; a new JPEG is the second, where an export suits the person's story. A stripped
  copy does not help a `memory` photo: the next photo of the series still holds pieces of the
  original scan.
- **C2, C3, C6 (tree).** `auto` keeps the length even when the memory looks blank: 16 equal
  bytes past the camera's fill confirm only the part the photo shows, not the memory a new length
  would need. Before, `auto` gave a new length when the memory was blank (22 of 308 public
  originals of these makers). `free` keeps the new length there, for measurements.
- **C1 (Q4, tree for now).** Until the measurement, `auto` keeps the length here too: a wrong
  placement is a deterministic giveaway, chroma moves a statistical one. The measured rules of
  Nikon and Sony, which clear the whole gap, stay under `free` and as the candidate the measurement
  compares with the kept length, by structure errors and by the detectability of the chroma moves.
  Before, `auto` moved the block by the rule.
- **C4, C8 (tree).** A rule read from one file stays a guess (a model may write otherwise in
  another firmware, mode or encoder), so the block is never moved by it. A block right at the
  image's end does not prove there is no alignment: for a model not measured, of a maker that
  aligns, it is ambiguous and keeps the length; before, such a photo read as unaligned and took a
  new length. Likewise any gap of a camera not measured keeps the length (tree), unless an XMP
  container's padding counts it: before, a gap of zeros to a place aligned to less than 16 bytes
  moved with the block as it is, which is wrong for a camera that aligns to 4 or 8 bytes. A measured model whose block happens to sit right at the
  image's end follows its own rule: a zero gap does not make a camera that leaves memory (C2, C3)
  one that clears it (C1).
- **C10, C11.** Data after the image that is not followed may be a camera's memory:
  `camera_memory` is set when the fallback was for unfollowed data and something non-zero is kept,
  or (tree) when the camera is one measured to leave memory.
- **Removed (decided):** filling the gap with the bytes of the photos taken just before, an
  imitation of the camera's memory, and a gap without memory. The first puts pieces of other
  photos into the file and needs those photos from the person; none of them hides the original's
  bytes that the next photo keeps. A camera JPEG keeps its own bytes at their places; a new JPEG
  drops the buffer with the vendor's container.

## Data after the image

| ID  | What                                                                                   | Seen in                                        | Class                   | plain                                                   | strict                                | always                                | auto              | free                            | cautious | fresh   | Status                     |
| --- | -------------------------------------------------------------------------------------- | ---------------------------------------------- | ----------------------- | ------------------------------------------------------- | ------------------------------------- | ------------------------------------- | ----------------- | ------------------------------- | -------- | ------- | -------------------------- |
| T1  | Zeros                                                                                  | 334 originals                                  | `followed`              | ✗ `NotPlain`                                            | ✓ same                                | ✓ same                                | ✓ new             | ✓ new                           | ✓        | drop    | 3dea566                    |
| T2  | Samsung SEF records of kinds known to hold scalars only                                | Samsung phones (1,989 originals)               | `followed`              | ✗ `NotPlain`                                            | ✓ same                                | ✓ same                                | ✓ new             | ✓ new                           | ✓        | drop    | 3dea566                    |
| T3  | A well-formed Samsung SEF trailer with a record of another kind or an unexpected value | about 85 of some 800 Samsung photos checked    | `suspect`               | ✗ `NotPlain`                                            | ✗ `SuspectRecord`                     | ✓ same, warned                        | ✓ same, warned    | ✗ `Layout`                      | ✗        | offered | tree                       |
| T4  | A Samsung SEF trailer whose structure does not add up                                  | none met                                       | `opaque`                | ✗ `NotPlain`                                            | ✗ `TrailingData`                      | ✓ same, as found                      | ✓ same, as found  | ✗ `Layout`                      | ✗        | offered | 3dea566                    |
| T5  | The Pixel camera's debug records                                                       | Pixel 3a, 5, 7 (264 originals)                 | `followed`              | ✗ `NotPlain`                                            | ✓ same                                | ✓ same                                | ✓ new             | ✓ new                           | ✓        | drop    | 3dea566                    |
| T6  | Huawei's camera trace (`ctrace`)                                                       | Huawei (428 originals)                         | `followed`              | ✗ `NotPlain`                                            | ✓ same                                | ✓ same                                | ✓ new             | ✓ new                           | ✓        | drop    | 3dea566                    |
| T7  | Photo Mechanic's soft edits                                                            | none in the sets                               | `followed`              | ✗ `NotPlain`                                            | ✓ same                                | ✓ same                                | ✓ new             | ✓ new                           | ✓        | drop    | 3dea566                    |
| T8  | ColorOS trailer: model name, JSON, tag `jxrs` or `wtmk`, length                        | OPPO A40m, Find X5 Pro, OnePlus 12             | `opaque`                | ✗ `NotPlain`                                            | ✗ `TrailingData`                      | ✓ same, as found                      | ✓ same, as found  | ✗ `Layout`                      | ✗        | offered | 3dea566; known tail: plan  |
| T9  | 16 random-looking bytes                                                                | OPPO Reno5 A (and the A40m trailer's start)    | `opaque`                | ✗ `NotPlain`                                            | ✗ `TrailingData`                      | ✓ same, as found                      | ✓ same, as found  | ✗ `Layout`                      | ✗        | offered | 3dea566                    |
| T10 | A copy of the EXIF thumbnail, pointed at by nothing                                    | Honor ANY-LX1                                  | `opaque`                | ✗ `NotPlain`                                            | ✗ `TrailingData`                      | ✓ same, as found                      | ✓ same, as found  | ✗ `Layout`                      | ✗        | offered | 3dea566; known tail: plan  |
| T11 | Bokeh data named `HiHonor_Bokeh`                                                       | Honor ELI-NX9                                  | `opaque`                | ✗ `NotPlain`                                            | ✗ `TrailingData`                      | ✓ same, as found                      | ✓ same, as found  | ✗ `Layout`                      | ✗        | offered | 3dea566; to study          |
| T12 | A 16-byte `best` mark; a text trailer `<camera>…</camera>`; `\r\n`                     | Huawei FRD-L19; ASUS Zenfone 9; OnePlus Nord 2 | `opaque`                | ✗ `NotPlain`                                            | ✗ `TrailingData`                      | ✓ same, as found                      | ✓ same, as found  | ✗ `Layout`                      | ✗        | offered | 3dea566; known tails: plan |
| T13 | 1,209 bytes of `d9` and smooth values                                                  | Xiaomi MI MAX 3                                | `opaque`                | ✗ `NotPlain`                                            | ✗ `TrailingData`                      | ✓ same, as found                      | ✓ same, as found  | ✗ `Layout`                      | ✗        | offered | 3dea566                    |
| T14 | A whole second JPEG and raw data after it                                              | Redmi Note 9 Pro                               | `duplicate` or `opaque` | ✗ `SecondPicture` over the size rule, else ✗ `NotPlain` | ✗ `SecondPicture` or ✗ `TrailingData` | ✗ `SecondPicture` or ✓ same, as found | same as always    | ✗ `SecondPicture` or ✗ `Layout` | ✗        | offered | 3dea566                    |
| T15 | HEIF, AVIF or JPEG XL boxes, image sequences included                                  | none met in originals                          | `duplicate`             | ✗ `SecondPicture`                                       | ✗ `SecondPicture`                     | ✗ `SecondPicture`                     | ✗ `SecondPicture` | ✗ `SecondPicture`               | ✗        | offered | 3dea566; sequences: tree   |
| T16 | An MP4 or QuickTime video                                                              | edited motion photos                           | `duplicate`             | ✗ `Video`                                               | ✗ `Video`                             | ✗ `Video`                             | ✗ `Video`         | ✗ `Video`                       | ✗        | offered | 3dea566                    |
| T17 | A second picture in another form (PNG, raw YUV)                                        | notes on Honor and Xiaomi                      | `opaque`                | ✗ `NotPlain`                                            | ✗ `TrailingData`                      | ✓ same, as found                      | ✓ same, as found  | ✗ `Layout`                      | ✗        | offered | 3dea566                    |
| T18 | Any other data                                                                         | —                                              | `opaque`                | ✗ `NotPlain`                                            | ✗ `TrailingData`                      | ✓ same, as found                      | ✓ same, as found  | ✗ `Layout`                      | ✗        | offered | 3dea566                    |
| T19 | Samsung's Expert RAW capture mode in SEF: a DNG saved, maybe with a copy of the JPEG   | Galaxy S25 Ultra (11 photos), S24 Ultra (1)    | `followed`              | ✗ `NotPlain`                                            | ✓ same, warned                        | ✓ same, warned                        | ✓ new, warned     | ✓ new, warned                   | ✓ warned | drop    | tree                       |

- **T1, T2, T5, T6, T7, T19.** Known kinds, checked to their last byte; nothing in them points at an
  absolute place or is pointed at from the header, so they move with the image under a new length.
- **T5.** Each record is its name, which ends at the first `Debug`, then the length of its data and
  the data. The length's first byte may look like a letter (0x41 is a length of 65), so the name is
  told by its ending and not by the letters after it.
- **T3 (tree).** A Samsung record of a kind not on the list of scalar kinds, or of one of the four
  known kinds whose value has a form (the scene number, the gallery data, the two flags) with a
  value not of it, may be a digest of the image; the other five known kinds take any value. Such a
  trailer's bytes are searched for a video and a second picture, since older Galaxy phones put a
  Motion Photo's video in a record of their own. Samsung phones are among the most common,
  so such a photo stays writable where the person keeps the photo as it is (`always`, `auto`): the
  record is kept at its place with the length kept, and a notice of its own says that it may check
  the image, so that whoever checks it would see the change. `strict` and `cautious` refuse it, with
  a reason of its own, not `Signed`. 3dea566 keeps it as found with `KeptAsFound`; the tree keeps
  it in place with the notice `SuspectRecord`, shown in the simple mode too, and `strict` refuses it
  with the error `SuspectRecord`; the photo opens and reads whatever the settings. In a greyscale
  photo the length cannot be kept, so it is refused (`LengthNotKept`). First step (plan): the about 85 Samsung photos with such records are
  sorted by the records' names (SEF records carry one) and sizes, so that short records of high
  entropy, which may be digests, are told from large blocks of known purpose (depth, shot data),
  which may join the known kinds. Name and size only sort them for study: a block joins the known
  kinds only once what it holds is confirmed.
- **T4, T8 to T13, T17, T18, and T14 within the size rule.** Kept as found under `always` and
  `auto`: everything but the scans and Apple's table
  is kept byte for byte, the photo written with its length kept. Notice: `KeptAsFound`, shown in
  the simple mode too, with a request for a sample photo of the same camera (planned in the
  program). Kept as found means the layout is kept, not that the data's meaning was checked. A
  non-zero tail kept as found also sets `camera_memory` (C10).
- **T19 (tree).** Expert RAW saves a DNG with each JPEG, and the DNG may hold a full-size preview
  of it: in each of the 11 pairs examined the preview was the JPEG's bytes but for the SEF records.
  Whoever has such a DNG can compare it with a written photo; only the pair itself shows whether a
  DNG exists and matches.
  The JPEG alone cannot show that the DNG exists, only that the mode was on, so the photo is
  written as any T2 photo and carries the notice `RawFile(SamsungExpertRaw)` under every setting
  that writes it, shown in the simple mode too; the record and its value are kept as found. The
  mode is told by the checked values only: the text `HIGHRES_EXPERT_RAW` (Galaxy S24 Ultra), or
  `101` when the EXIF model is `Galaxy S25 Ultra`, whose other modes write small numbers; other
  values join once photos show them. Every written photo's `KeepOriginalPrivate` also asks to keep
  a RAW file private, whatever the camera, since one may exist without any record of it. Canon's
  RAW+JPEG modes (MakerNote CameraSettings) and Adobe's XMP name of the RAW source are later
  changes, each checked on public files first.
- **T9.** The bytes were compared with hashes of the file, the image, the scan and the header and
  matched none; that does not prove they bind nothing, so they stay `opaque`, not `suspect`.
- **T11, T17.** A second picture in a form the search does not know stays `opaque`: refused under
  `cautious` and `strict`, kept as found with its notice under `always` and `auto`.
- **T14 over the size rule, T15.** A second picture of the scene: `SecondPicture` when the photo is
  opened.
- **T16.** A video of it: `Video` when the photo is opened.
- **T14 to T16.** Every region is searched for a JPEG over the size rule (Roles), a HEIF, AVIF or
  JPEG XL box and a video box, wherever it sits (decided for the regions the search misses today:
  XMP padding and the gaps between blocks).
- **Planned known tails** (so that such photos can also take a new length): the Honor thumbnail
  copy, the ColorOS trailer, the `best` mark, the ASUS text, `\r\n`, the OnePlus 12 MPF size as
  written. To study: Honor bokeh, Xiaomi's second image with depth data, the memory-like tails.

## Edited photos

What editors leave is covered by the rows above; this table only points to them. What each editor
writes is in [research/editors.md](research/editors.md).

| What an edited file may hold                                      | Row        |
| ----------------------------------------------------------------- | ---------- |
| Apple's table left stale by a resize                              | H11        |
| An MPF index or preview offset that misses its image              | X5         |
| Data after the image of a kind not known                          | T18        |
| A video or a second picture in data not followed                  | T14 to T16 |
| A content credential added by the editor                          | H13        |
| Progressive coding                                                | J6         |
| A scan that does not code back to its bytes                       | J9         |
| A baseline scan header with Se = 0                                | J8         |
| An EXIF or XMP block that cannot be read, nothing after the image | H2         |
| An XMP container left from a photo that had a gain map            | H20        |

## How the length is kept

| ID | Step                                                | Status                  |
| -- | --------------------------------------------------- | ----------------------- |
| W1 | Steering the ternary coder: prices × e^(κ·Δb + Δb²) | 3dea566; Q2: open       |
| W2 | The exact fix with chroma moves                     | 3dea566; tree; Q1: tree |
| W3 | The decoy mode's binary code, not steered           | 3dea566; Q3: open       |
| W4 | The keys' salt, which the fix must not change       | 3dea566                 |
| W5 | Giving up early, and the host's view of the fix     | tree                    |

- **W1.** Δb is the exact change in coded bits of a change's block under the photo's own Huffman
  tables; κ is found by bisection so that the expected change in coded bits is zero, and the square
  term prefers changes that keep their block's length. On 12-megapixel photos the scan then ends
  within about ±11 bytes of the original's (±130 with κ alone, −90 to −480 without steering). The
  square term makes 2↔3 cheaper than 1↔2 and 3↔4, a skew of neighbouring histogram bins. Open
  (Q2): measured with several weights of the square term, zero included, at the same payload and
  for several restart intervals; whether markers are present is too coarse a switch.
- **W2.** Chroma coefficients, which no record reads, move by one until the scans code to their old
  length. Every move is counted exactly: windows of 64 coding units, each with a table of what the
  rest of its restart interval codes to for each of the eight numbers of bits that may then wait
  for their byte. A move never makes or unmakes a zero, so every sign stays. At most one in a
  hundred of the photo's non-zero chroma AC coefficients move, or 16 when that is fewer.
  - In 3dea566: windows in an order drawn from the file's length (public, so anyone with the code
    could find where the moves are); in each block the highest-frequency non-zero AC coefficient
    and the highest-frequency one of magnitude two or more; no cost model; the first blocks of each
    window only.
  - In the tree: the order drawn from the writing's own randomness (no reader needs it); every
    non-zero AC coefficient of a window's blocks a candidate, priced by UERD (the quantization step
    over the block's energy plus a quarter of its neighbours'); blocks with fewer than two non-zero
    AC coefficients (flat ones) never moved; per window the cheapest third of the moves that
    shorten the code, of those that lengthen it, and of those that keep its bits; of two moves as
    near the goal, the cheaper. Single moves left the decoy mode in an 800×600 photo without
    restart markers 8 bytes short, none of the candidates bringing the difference nearer; the
    sets of moves below close it.
  - Why single moves stall, as a hypothesis that the sets closing the case support (the fact is
    only that none of the candidates helped). Without restart markers a move whose change in bits is not a
    multiple of 8 shifts the phase of the bits waiting for their byte through the rest of the scan,
    and the rest's length jumps between its eight measured values. The unsteered decoy starts tens
    of bytes off; the greedy search reaches in two or three moves the phase whose stuffing suits the
    goal best and stops a few bytes short: every move that shifts the phase leaves that phase and
    loses tens of bytes (in the failing test none of the 7,552 candidates tried at 8 bytes left
    less, the commonest results being 31 to 58), no single move changes the bits by exactly 8, and
    in the last window a few more bits are absorbed by the padding of the last byte, so the count
    does not change and the strict comparison rejects the move.
  - Decided (Q1) and in the tree: when no single move of any window brings the difference
    nearer, sets of two to four moves of one window, each in a block of its own, whose changes in
    bits add up to one byte the way the difference asks, which keep the waiting phase: up to 64
    sets a window, the cheapest first, from 96 candidates (every pair; triples of the cheapest 40,
    fours of the cheapest 20); the bits only choose the sets to try, since a byte 0xFF made or
    unmade inside the changed stretch adds or removes a stuffed zero, so every set is counted by
    coding it whole, as every single move is; under the same budget of measurements, with an
    honest `LengthNotKept` when it is spent. Moves classed by their real change in coded bits (the
    Huffman code of the run and size with the amplitude bits), not by the amplitude's bit count
    alone: with a photo's own tables a change of size may lengthen a code by several bits or
    shorten it. Flat blocks stay closed; every position moves at most once, so that no coefficient
    ends more than 1 from the original; and at most one in a hundred of the photo's non-zero chroma
    AC coefficients moves, or 16 when that is fewer, not a fixed 256, so that a small photo gets no
    step in its histogram of magnitudes 1 and 2; a set is tried only when it fits in the moves
    left, as it is taken whole. Left of Q1: a search that may step back (such as a beam
    search) and, in the last window, a tie broken by the exact number of bits, should a photo show
    the sets falling short.
  - For the lab, compared before any is chosen: a chroma price that counts the energy of the
    luminance blocks at its place too (a move in smooth luminance may break the correlation between
    the channels).
- **W3.** The decoy mode's directions carry the hidden record, so its binary code cannot be steered
  by direction, and its whole difference (about ±130 bytes on 12 megapixels) goes to the chroma
  moves. With restart markers a move closes about a byte, so the most moves may not be enough on a
  12-megapixel iPhone photo; how often is a question for the distribution of results, not for the
  mean bytes per move. Done in the tree: the early refusal (W5). Open (Q3): steering the binary
  code's prices by the mean Δb of the two directions, which does not touch the hidden bits. Its
  test is fixed before it runs: the decoy with a hidden secret against the decoy without one, the
  same outer message and outer payload, at a fixed low false-alarm rate; accepted if the detection
  rises by no more than a bound set beforehand, within its confidence interval, and both records
  read back whole as often as before; refused photos counted as well as written ones.
- **W4.** The keys' salt is a hash of what no rule changes: the frame header, the quantization
  tables, the luminance DC and, of the chroma, the DC and the AC signs. The fix moves chroma AC
  magnitudes only, so a written photo has the original's salt and reads back.
- **W5 (tree).** The fix measures an interval again only while a difference is left, gives up with
  `LengthNotKept` after measuring again 16 times the coding units of all intervals (16 moves
  without restart markers), and reports its work in coded units under `Step::Save` (its whole
  unknown, 0), so that a minute-long fix on a 45-megapixel photo is not taken for a hang. Measured
  before: 16 to 33 s at 24 megapixels and 75 to 199 s at 45 megapixels without markers; 3.5 to 10
  s on a 24-megapixel iPhone photo with markers.

## Checks after writing

Every new file is opened again and every record read back with its password (`hide::open_new`
and the report). Decided: the writing method makes a plan of changes, and the check compares the
new file with that plan, not only that it reads. The plan names, for every region of the
inventory, one of three operations: keep its bytes in place; move the same bytes to a computed
place (a preview after a new length, the headers between scans under a kept total length); or
rewrite a field, with the check that it now points at the same object as before. A new JPEG has
its own plan: what it drops and what it writes anew.

| ID | Check                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         | Status                                       |
| -- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------- |
| V1 | Apple's table: present in the new file if it was in the original; true if it was true; if it was stale, its bytes unchanged (an old entry that happens to match a new marker is allowed: those are still the original's bytes)                                                                                                                                                                                                                                                                                                | decided (today a vanished table passes)      |
| V2 | Every region the plan keeps or moves: in its planned place, byte for byte                                                                                                                                                                                                                                                                                                                                                                                                                                                     | decided                                      |
| V3 | Every rewritten field points at the same object as before (the same preview or MPF image, compared by its bytes), not merely at some valid image                                                                                                                                                                                                                                                                                                                                                                              | decided (today through reading the new file) |
| V4 | Every record reads back whole: today the whole message of a set; decided: every expected part and layer authenticated on every photo of a new set, then the message assembled, since reading a k-of-n set passes over a photo whose part does not open (a useful property of reading, kept with a test of its own). With planned tests, the new file decodes in libjpeg-turbo, and an HDR photo decodes as HDR in libultrahdr (a viewer shows SDR when a gain map's data is wrong, so a plain decode proves nothing about it) | 3dea566; every part: decided; decoders: plan |

## Notices

| Notice                  | When                                                                                                                  | Simple mode | Advanced mode |
| ----------------------- | --------------------------------------------------------------------------------------------------------------------- | ----------- | ------------- |
| `KeepOriginalPrivate`   | every written photo; a RAW file the camera may have saved with it is kept private too (tree)                          | shown       | shown         |
| `KeepNeighboursPrivate` | a camera that leaves, or may leave, its memory (C2, C3, C5 to C7, C9 to C11; C4 when its gap is no known fill)        | shown       | shown         |
| `RawFile` (tree)        | the camera's records name a mode that saves a RAW file with the photo, with the reason (T19)                          | shown       | shown         |
| `KeptAsFound`           | data or a field kept as found (H16, J16, X5, X6, X10, C5, C10, C11, T4, T8 to T18), with a request for a sample photo | shown       | shown         |
| `SuspectRecord` (tree)  | a suspect record kept (T3): it may check the image, and whoever checks it would see the change                        | shown       | shown         |
| `SameLength`            | the file kept its length                                                                                              | —           | shown         |
| `NewLength`             | the file took a new length                                                                                            | —           | shown         |
| `RestartPlaces`         | Apple's table written again (H10)                                                                                     | —           | shown         |
| `StaleRestartPlaces`    | a stale table kept (H11)                                                                                              | —           | shown         |
| (new, plan)             | every written photo: do not use a series of near-identical shots, and keep the other frames of a burst private        | shown       | shown         |
| (new, plan)             | every written photo: one original gives one published result; two results of the same original can be compared        | shown       | shown         |

`Cover::notices` gives the list before writing (none for a photo the setting refuses, tree);
`FileReport::notices` and `FileReport::chroma_changes` after it.

- **Near-identical frames.** A frame of the same burst is a rough reference even from a camera that
  leaves no memory: same scene, same noise. Several written frames of one series also let a
  detector pool them. `KeepNeighboursPrivate` names the sharper risk of camera memory; the notice
  about series applies to every camera.
- **One original, one result.** The core refuses the same photo twice within one job; it cannot
  know about other jobs, and a list of used photos kept by a host would itself be a trace. The
  notice asks the person not to write into the same original twice.

## Planned outputs

- **A new JPEG (`fresh`).** An export of its own, decided after the review:
  - Offered after a refusal that comes from the photo's properties and that an export removes
    (the `fresh` column says which, and what is lost): the button can show at once, the conversion
    starts only when the person chooses it. Not offered after an error of the program itself
    (memory, a stop, a failed check after writing): the program says what went wrong and ends.
  - Before any secret goes in: one prepared export, from which the preview, the new room and the
    list of what this file loses all come (a content credential, a Motion Photo's video, HDR,
    previews, the vendor's data and the camera's memory with its container). Known losses are named
    as such; data the core could not recognise is named only as "unrecognised data not carried". A
    signed photo is told that the original keeps its signature and the new file has none. The
    result is saved as a separate file.
  - The photo decoded and encoded again with libjpeg-turbo's exact arithmetic and tables, as common
    software writes them. The orientation applied to the pixels and its field dropped; the colours
    converted, usually to sRGB, with only the profile they need; a fixed rule for HDR (Q6).
    Proposed default metadata (Q6): a minimal generic export, without maker notes, editing history,
    old thumbnails or previews, location, old timestamps, unique document identifiers or an
    invented `Software` name. A thumbnail only where the whole pipeline that makes it is reproduced
    exactly; otherwise none, which is more natural for a generic export than a stale copy.
  - The record embedded with side information from each coefficient's rounding (side-informed
    embedding, such as SI-UNIWARD). The values before rounding are those of the encoder actually
    used, not of an approximate DCT. The photo here is a decompressed JPEG, not a raw capture, so
    its rounding errors are not a raw capture's: published work on side information for
    decompressed JPEGs models this, and a gain published for another pipeline does not carry over
    by itself. Measured on the same fresh JPEG with and without side information at the same
    payload, and against a clean export through the same pipeline.
  - The clean JPEG made before the record never leaves memory. Whoever has the original can make it
    again with the same encoder, so the notice to keep the original private covers it and every
    other reproducible equivalent.
  - Geometry kept by default; variants to measure, not rules: a crop that moves the 8×8 grid without
    scaling, a scaling, other qualities and subsamplings. A shifted double compression is detected
    too, scaling leaves correlations of its own and changes the room, and a crop changes the
    picture.
  - It names no editor; an editor's form only where all of its handwriting (quantization and Huffman
    tables, subsampling, segment order, progressive or not, its rounding) is reproduced exactly,
    never a mix. It names no camera either: a camera's make and model next to tables that camera
    never writes is what tools that match tables against cameras flag first. Where a set's photos
    are scaled, their sizes follow common export sizes, not one odd size for all. Such a file fits
    among exports and forwarded photos but stands out among hundreds of camera originals; the
    advanced mode says so.
- **Through a messenger.** First, the JPEG sent as a file, which keeps every byte, with a check
  that the received file reads back. Then a separate mode for a channel that compresses again: the
  record made to survive that channel, with a measured chance of reading back whole, its own room
  and its own detectability measurements; published error-free schemes depend on access to the
  channel's encoder.

## Measurements this file depends on

The protocol is in [ROADMAP.md](ROADMAP.md) ("How detectability is measured"); the review added:

- **Observers.** One JPEG without its original; a whole series or library, where weak signals of
  many photos add up and a camera's next photo keeps this one's original bytes; a photo with its
  thumbnail or a neighbouring frame; the decoy with its outer password given. A JPEG of quality 100
  is checked for blocks that its original pipeline could not have made.
- **Equal payload, refusals counted.** Every compared variant at the same actual payload, after
  padding, tags and parts; a variant that refuses hard photos or writes less must not look better
  for it. stego-lab's decoy measurements today make a smaller hidden record, up to eight times,
  when the first is too long, and keep only the last result. Two runs instead: a comparison at a
  fixed payload with no shrinking, and a separate run with the retries in which every attempt is
  recorded. Success is counted at the requested size over all chosen photos; detectability is
  compared on pairs of outputs of the same actual size, and the photos that fell out of the pairs
  are reported.
- **The chroma fix.** Per photo: moves in Cb and Cr, their positions and magnitudes, the largest
  change from the original, and the whole search's cost.
- **Decisions by false alarms.** Detection at a fixed low false-alarm rate with confidence
  intervals; the share of photos admitted and of records read back; training and test split by
  series, device and export pipeline. A small set of a rare model can confirm a layout, but not
  statistical undetectability.
- **Baselines.** A set without thumbnails and previews, to weigh what the copies add (Q7); for the
  new JPEG, the same fresh JPEG with and without side information, and a clean export through the
  same pipeline.
- **Order of work.** These measurements come before new formats (MP3, AAC, HEIC): they answer how
  hard the JPEG records are to find, which the simple mode, `cautious` and the defaults depend on.

## Decisions and open questions

Decided after the review (built as the statuses say):

- **Q1 (W2).** A bounded wider search when the fix stalls (sets of moves that keep the waiting
  phase, each counted by coding it whole; more candidates; a search that may step back), moves
  classed by their real change in coded bits, every position moved at most once, flat blocks
  closed, the most moves a share of the chroma, an honest refusal when the budget is spent. The
  luminance in the chroma price is for the lab.
- **`strict`'s length (J1, J5, H10, H17).** One condition: a new length unless some region or field
  must keep its place or size; then the length is kept, or the photo refused if it cannot be.
- **X2.** A turned copy of the scene caught: sides compared longer with longer (built; the area
  rule decided first refused a real gain map, see X2 above).
- **C4.** Any gap of a camera not measured keeps the length.
- **Q5 (H11).** `strict` and `cautious` refuse a stale Apple table: `strict` refuses whatever is
  kept as found, and a stale table is a field kept as found. The other reading, `strict` as
  "keep everything in its place" taking the stale table unchanged, was weighed and not chosen.
- **Q6 (`fresh`).** Offered after refusals from the photo's properties, by the person's choice, with
  a preview and the list of losses; not after the program's own errors; geometry kept by default;
  the minimal generic metadata of [Planned outputs](#planned-outputs). HDR in the first version: a
  photo whose base image is SDR is exported as SDR, its gain map dropped with its MPF entry, its
  ISO 21496-1 metadata and its XMP container declarations; a photo whose base image is HDR (the ISO
  format allows it) waits for a verified rendering to SDR and is not exported until then. Keeping
  HDR in a new JPEG is a study of its own.
- **Q8 (T11, T17, roles).** Extra images classed by role, size as the fallback; data of unknown role
  `opaque`.
- **Q9 (T9).** No general search for hash-like bytes; specific binding formats only; unexplained
  bytes stay `opaque`.
- **Q10 (H2, H3, H15, H17, X9).** `cautious` refuses `opaque` header content whose dependence on the
  image could not be established, unknown maker notes included; the first way out is another
  photo, a new JPEG the second. A camera's own image authentication (H18) is refused everywhere.
- **Q11 (C2, C3, C6).** Memory that looks blank does not let `auto` take a new length.
- **Q13 (C2 to C9).** `cautious` refuses `memory` (its observer has the whole library) and
  `ambiguous` (the container is not understood); the advanced mode may let a `memory` photo through
  after the person confirms the neighbouring photos are gone.
- **J9.** In place the scans come back exactly or the photo is refused; re-encoding is the new
  JPEG's.
- **Q12 (J4).** `strict` refuses a photo of several scans.
- **The pipeline.** Reading apart from writing, with 3dea566 as the compatibility reference; an
  inventory with scoped checks and the outcome "inventory not complete"; every constraint at
  once, the priority choosing only the reason shown; checks after writing against the plan of
  changes (V1 to V4). In the code, first two boundaries without new public types: reading gets
  the parsed coefficients whatever admission to writing decides, and writing gets a plan only
  after a complete inventory and every constraint.
- **Removed:** the gap filled from neighbouring photos, an imitation of the memory, a gap without
  memory.

Still open:

- **Q2 (W1).** The weight of the steering's square term, by measurement.
- **Q3 (W3).** Steering the decoy's binary code by the mean Δb, in the lab until its test accepts
  it. The mean of both directions, p·(Δb₊ + Δb₋)/2 for a change of probability p, holds only at
  positions where both directions are allowed and the hidden record makes them equally likely; a
  position with one allowed direction changes by its own Δb (the coder already tells the two kinds
  apart). The test, fixed before it runs: a non-inferiority test, the one-sided upper confidence
  bound of the rise in detection at a fixed low false-alarm rate within a margin chosen
  beforehand, with a sample size chosen for it; the same for the share of refusals and of photos
  whose both records read back whole; and a measurable gain over today's code (fewer refusals to
  keep the length), without which the more complex coder is not taken. A difference found not
  significant proves nothing by itself.
- **Q4 (C1, C8).** Until measured `auto` keeps the length (decided for now); the measurement decides
  whether it moves Nikon's and Sony's blocks by their measured rules or keeps the length, by
  structure errors and detectability.
- **Q7 (H4, H6, X1, X3, X7).** What thumbnails, previews and gain maps give a detector, and so
  whether `cautious` takes them; whether a reproducible copy is made again from the written photo.
  Proposed until then: the advanced mode shows each copy's size, and the rate offered for a photo
  carrying a large copy (such as a camera's 2-megapixel preview) is lower, by an amount the
  measurement sets.
- **Q14.** Names. The suspect record's reason and notice (T3; `SuspectRecord` in the tree); `Settings::length` renamed to a
  layout policy (`LayoutPolicy`), in a change of its own before the interface is frozen; and user
  texts that tell apart the three meanings of "strict" (the layout setting, the least detectable
  profile, the crate's protected-memory mode).
- **Q15 (`cautious`, rule 12).** The payload contract, its values from the measurements: a density,
  the actual bits written into each photo (with tags, padding and the parts of a set) over the
  original photo's non-zero luminance AC coefficients, which the check after writing can count
  again although the record changed some of them; a separate budget of chroma moves; an absolute
  cap only as a technical limit. One calculation that `fit`, `hide`, `extend` and the check after
  writing all use. This is apart from `Settings::rate`, which for ordinary writing only recommends
  a room. Until the values exist, `cautious` says it has none.

Weighed and not chosen:

- **`plain` refusing every thumbnail, XMP block and unknown APPn segment.** `plain` is about the
  simplest layout, not about detectability; 94 % of originals carry a thumbnail, and what it gives a
  detector is measured (Q7).
- **`auto` keeping the length of a photo with a stale Apple table.** A new length moves nothing that
  points at the image's end, and the table stays as stale as it was either way.
- **Short records of high entropy refused like digests by their look.** Sixteen random-looking bytes
  prove nothing; they stay `opaque` (Q9), and the Samsung records are sorted by name and size first
  (T3).
- **Every refusal routed to the new JPEG automatically.** It is offered, by the person's choice.

Outside the file handling, the review also found: the report holds an unsalted SHA-256 of each
message, by which a short message can be guessed. Decided: the report no longer carries it (the
check that every message read back the same stays inside the job), and a host does not save or
export a job's diagnostics by default ([ROADMAP.md](ROADMAP.md), Protection).
