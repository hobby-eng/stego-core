# How stego-core works

This document explains each step from a photo and a password to a written file, and back. The [README](../README.md) is the short version.

## Contents

- [JPEG at the level of coefficients](#jpeg-at-the-level-of-coefficients)
  - [Data after the image](#data-after-the-image)
  - [Camera memory after the image](#camera-memory-after-the-image)
  - [Reduced copies and gain maps](#reduced-copies-and-gain-maps)
- [Sites: which coefficients may change](#sites-which-coefficients-may-change)
- [Cost tuning](#cost-tuning)
- [Cost models](#cost-models)
- [The coders](#the-coders)
- [Implementation notes](#implementation-notes)
  - [Memory](#memory)
  - [Progress and stopping](#progress-and-stopping)
- [Records and keys](#records-and-keys)
- [The decoy mode](#the-decoy-mode)
- [The nested mode](#the-nested-mode)
- [The separate mode](#the-separate-mode)
- [Measurements](#measurements)
  - [The stego-lab tool](#the-stego-lab-tool)
- [Several photos](#several-photos)
- [Room](#room)
- [Protection](#protection)
- [References](#references)

## JPEG at the level of coefficients

A JPEG photo stores, for every 8×8 block of pixels, 64 quantized DCT coefficients, compressed with Huffman codes. stego-core decodes every scan into these integers, changes some luminance AC coefficients by ±1, and encodes the scan again with the photo's own Huffman tables. Every byte outside the scans stays as it was: metadata, tables, comments and whatever follows the image. When a scan comes out longer or shorter, the data after it moves, and only the fields that point at moved data are rewritten (see [Data after the image](#data-after-the-image)).

A photo is admitted only when encoding its unchanged coefficients gives back its exact bytes. Otherwise a rewritten file would differ in ways that show. Baseline and extended sequential JPEG with 8-bit samples are supported, with any chroma subsampling, restart markers and several sequential scans. Two camera habits are written back as the camera wrote them: a restart marker after the last interval, when that interval is whole and the marker has the next number, and intervals padded with zero bits instead of the one bits the standard asks for (Samsung's phones do both). Progressive JPEG is refused for now.

### Data after the image

Most phone and camera originals carry more than the main image: of the 7,391 public originals the measurements use, 4,743 have data after it. stego-core keeps the kinds it can follow byte for byte and refuses the rest, so that nothing is dropped or guessed at:

| What                                                                                                 | Originals                                          | What writing does                                              |
| ---------------------------------------------------------------------------------------------------- | -------------------------------------------------- | -------------------------------------------------------------- |
| Extra images of an MPF index: camera previews, Apple's HDR gain map                                  | 1,433                                              | kept; every image's offset and the main image's size rewritten |
| Previews the EXIF block points at (Leica's second directory, Sony's `0x2001`, Olympus and OM System) | some cameras                                       | kept; the offset rewritten                                     |
| OM System's focus block, which its MakerNote points at twice                                         | OM System                                          | kept; both offsets rewritten                                   |
| Sony's hidden data block (MakerNote `0x2044`)                                                        | Sony A1 II, A7C II, A7R V, A6700, ZV-E1, ZV-E10 II | kept; its offset rewritten                                     |
| An Ultra HDR container in XMP (primary length, gain maps)                                            | none; every JPEG of a Galaxy S25 Ultra test set    | kept; the decimal primary length rewritten                     |
| Samsung's SEF records of known scalar kinds                                                          | 1,989                                              | kept                                                           |
| The Pixel camera's debug records (Pixel 3a, 5 and 7)                                                 | 264                                                | kept                                                           |
| Huawei's camera trace (`ctrace`)                                                                     | 428                                                | kept                                                           |
| The rest of a OnePlus camera's output buffer                                                         | 111                                                | kept; not written into (camera memory, below)                  |
| Photo Mechanic's soft edits                                                                          | none in these sets                                 | kept                                                           |
| Zeros                                                                                                | 334                                                | kept                                                           |
| The rest of the last sector after a Panasonic or Leica preview                                       | 126                                                | kept; written into only when it is blank (below)               |
| A Motion Photo video (`Video`)                                                                       | 74                                                 | refused: its frames show the same scene unchanged              |
| A content credential, C2PA or another JUMBF box (`Signed`)                                           | none in these sets                                 | refused: any change would show as tampering                    |
| Panasonic's GH6, whose preview follows a block of varying length (`TrailingData`)                    | 13                                                 | refused                                                        |

Of the 1,075 originals with data after the image from Panasonic, Leica, OM System, Olympus, Huawei, OnePlus and Google, 988 are taken; the 74 videos and the GH6's are refused. A sample of up to six originals of each of the 37 other models with MPF images (Apple, Canon, Nikon, Sony) is taken whole. A field that contradicts the file, such as an extra image that does not start where its offset says, is refused as `Metadata`; data of any other kind as `TrailingData`. `PhotoInfo` reports a photo's extra images and what follows its last image. The MPF, XMP, EXIF and Samsung layouts follow the MPF standard (CIPA DC-007), Android's Ultra HDR format and ExifTool's descriptions of the vendor formats. Huawei's trace, OnePlus's buffer, the Pixel 3a and 5 debug forms and the placements below were worked out from the public originals. In Huawei's traces, a search for 32-bit values equal to positions in the file found only chance ones (unaligned reads and round numbers); the headers of the OnePlus 3 and 3T files checked point nowhere into their buffer. A photo with nothing after its image keeps an EXIF or XMP block this crate cannot follow as it is, since no field of it can point at data that moves.

**Cameras that align their preview.** Phones put an extra image right after the main one, and it simply moves with it. Canon, Nikon, Sony, Panasonic, Leica, OM System and Olympus put it at the next place of a fixed alignment instead and fill the gap. Each maker or model follows one rule, found on all its public originals: the preview starts at the smallest position at least a minimum gap after the main image that is a given offset modulo the alignment, counted from the start of the file or, for Sony, from its first quantization table.

| Makers and models                                                                                            | Alignment, offset, minimum gap                                                                | Gap                                                                   |
| ------------------------------------------------------------------------------------------------------------ | --------------------------------------------------------------------------------------------- | --------------------------------------------------------------------- |
| Canon                                                                                                        | 512, 0, 0                                                                                     | the camera's memory                                                   |
| Nikon                                                                                                        | 512, the file's own offset (0 on most models; D7500, D780, Z 6II, Z 7II keep one per file), 0 | zeros                                                                 |
| Sony, counted from the first quantization table; the hidden block comes first and the preview right after it | 4096, 0, 0                                                                                    | zeros                                                                 |
| Panasonic G9M2, S5M2, S9; Leica Q3, SL3                                                                      | 512, 0 (Q3, SL3: 256), 0                                                                      | one-bytes to 8 bytes, zeros to the next 256, then the camera's memory |
| Panasonic G9, S5; Leica SL2                                                                                  | 512, 0, 0                                                                                     | the camera's memory                                                   |
| Leica Q2                                                                                                     | 512, 160, 160                                                                                 | the camera's memory                                                   |
| OM System OM-1, OM-3                                                                                         | 128, 0, 0                                                                                     | zeros to the next 64, then the camera's memory                        |
| OM System OM-5, Olympus E-M1 Mark III                                                                        | 64, 0, 0                                                                                      | the camera's memory                                                   |

When the scan's length changes, the preview goes where the model's rule puts it after the new end, and the gap gets the camera's one-bytes and zeros for that end. Past them the gap holds the camera's memory, which decides whether the photo can be written into at all ([Camera memory after the image](#camera-memory-after-the-image)). A photo is admitted only when its rule gives back the original preview's place and its fill the original's one-bytes and zeros. For a camera that is not in the table, only a gap that a fill gives byte for byte, for any new end, is taken: zeros, or one-bytes to 8 bytes and then zeros, all the way to a position that is a multiple of the largest power of two up to 512 (or, counted from the quantization tables, 4096) the preview's position is; at an alignment below 16 bytes a gap moves as it is if it holds only zeros. Anything else in an unknown camera's gap may be a block of its own, and the photo is refused.

### Camera memory after the image

A camera builds each file in a memory buffer that it uses again for the next photo. The main image and the preview go to their places in it, the preview at an aligned position (512 bytes, the sector of a memory card and its file system; 4096 bytes on Sony), and the buffer is then written out as it is. Clearing what lies between them would cost time and power, which counts in a burst of 20 to 40 frames a second, and the EXIF and MPF standards do not ask for it: they give only the preview's offset and leave the bytes before it undefined. These reasons are read from the files; the makers do not document them.

So the gap keeps what the memory held there: bytes of the photos taken before, at the same offsets. In the public originals, 32-byte pieces of one photo's gap turn up in another photo of the same model at the same offset (Leica Q3 and SL2, Panasonic S5, OM System OM-5, and the buffer rest of the OnePlus 8T) or, in Canon's, in the other photo's scan at a distance from the scan's start that differs by exactly 16 KiB or 640 KiB. No piece turns up elsewhere in its own photo. Placed by capture time, the photo a piece comes from is nearly always the one taken just before: 964 of the OnePlus 8T's 1,104 matches (119 more are in the photo before that, and 21 in the photo after, which keeps some of the same older bytes) and 35 of the Leica Q3's 49 (the rest two or three photos before), since each address keeps the last photo that reached it. A piece is matched only when that photo is in the set: of the 13 Panasonic S5 photos with such bytes, 2 are.

| What the camera does with the gap                        | Makers and models                                                             |
| -------------------------------------------------------- | ----------------------------------------------------------------------------- |
| Clears all of it with zeros                              | Nikon, Sony                                                                   |
| Clears part: one-bytes to 8 bytes, zeros to the next 256 | Panasonic G9M2, S5M2, S9; Leica Q3, SL3                                       |
| Clears part: zeros to the next 64                        | OM System OM-1, OM-3                                                          |
| Clears none of it                                        | Canon; Panasonic G9, S5; Leica SL2, Q2; OM System OM-5; Olympus E-M1 Mark III |
| Appends 256 KiB of its buffer after the image            | OnePlus 8T                                                                    |

The memory holds JPEG data (Canon), pixel values (Panasonic G9) or repeated bit patterns (Canon RP, Panasonic S5), and a gap's length depends on where the image ends: 4 to 511 bytes on Canon, 6 to 508 on Panasonic, 0 to 470 on Leica's Q3 and 206 to 667 on its Q2, 0 to 118 on OM System's OM-1 and OM-3, 0 to 62 on the OM-5 and the E-M1 Mark III. It is a leak of the same kind as aCropalypse (CVE-2023-21036), in which cropped screenshots of Google's Pixel and of Windows kept the rest of the original after their end; here the leak is earlier photos.

For a written photo the memory gives three things away:

1. **Moved memory.** A new length moves the preview by whole alignments. Memory moved with it is no longer where the photo taken before shows it, and a longer gap needs bytes that no file shows.
2. **The next photo.** The photo the same camera takes next keeps this one's bytes in its own gap when its image is shorter: the original's bytes, at the same offsets. After any change they no longer agree, and no way of writing can hide that from whoever holds the next photo.
3. **A share of the lengths.** Writing a photo only for the lengths that need no memory leaves gaps shorter than the camera's own.

stego-core marks every photo whose camera leaves memory (`PhotoInfo::camera_memory`): a fill that does not clear the whole gap, a rest of the last sector or a gap between later blocks that holds anything but one value, 0x00 or 0xFF, or OnePlus's buffer rest. A host then warns that the original and the photos the same camera took just before and after must not reach anyone who might examine the written one. Writing goes into such a photo only when every byte after the image is known for any new length: the camera clears the whole gap, or its memory is blank as far as the photo shows it (at least 16 bytes past the camera's own fill, every one 0x00 or every one 0xFF, counted with the rest of the last sector when the camera writes whole sectors); and, for any camera, the rest of the last sector and the gaps between later blocks, which move with the blocks, hold one value, 0x00 or 0xFF, or nothing. A OnePlus buffer rest is never written into. That memory of one value as far as the photo shows it is blank everywhere is an assumption: a new length needs memory where the original's image or preview lay, which no photo shows. Every other photo of these cameras, OnePlus's included, opens and reads, since a written file's own gap may show no memory, but writing into it is refused as `Layout` before any work: `Cover::writable` says so and its room is none. Of the 308 public originals of Canon, Panasonic (without the GH6), Leica, OM System and Olympus that carry a preview, 22 can be written into: 10 of 127 Canon (5 of the R1's 6, whose memory shows one-bytes), 2 of 71 Panasonic, 1 of 55 Leica, 8 of 42 OM System and 1 of 13 Olympus; none of the 111 OnePlus originals can. Every sampled Nikon (67) and Sony (24) original can.

Four ways to write the others are planned, each offered to the person with the difference explained ([roadmap](ROADMAP.md#formats)):

- **Keeping the length.** The changes are chosen so that the main image's compressed data keeps its exact byte length. Nothing after the image moves, so the first and third giveaways are gone.
- **The photo taken before.** The person adds the photos the camera took just before, and the gap gets their bytes at the same addresses, as the camera would have left them; the result agrees even with those photos.
- **The camera's kind of memory.** For a measured model, bytes of the kind its memory holds. They hold only against someone without the photo taken before.
- **No memory.** The gap without the camera's memory, a layout this camera never writes.

The second giveaway remains in every case.

### Reduced copies and gain maps

An EXIF thumbnail (in 6,985 of the originals) or a camera's MPF preview (562) is a smaller copy of the photo as it was before the record was written. stego-core keeps both as they are. A copy that someone can make again exactly from the main image is the dangerous case: they make it again from the written photo and compare. Beneš, Lorch and Böhme (WIFS 2023) did this for thumbnails computed after compression by a known pipeline, as a plain comparison with no trained detector: J-UNIWARD at 0.1 bits per non-zero AC coefficient was missed in 60 of 79,995 grey 512 × 512 photos at quality 75, with no false alarms. Their thumbnails were the most informative kind they tested: a quarter of the photo's width, nearest-neighbour reduction, no anti-aliasing. A copy made before compression, from the uncompressed frame, cannot be made again from the file. It still helps a trained detector a little: an EfficientNet-B0 given such a thumbnail erred 1.3 to 2.1 points less often against J-UNIWARD than one without it.

Android's camera interface asks the camera itself for the thumbnail, and its reference implementations reduce the uncompressed frame before compression. For the public originals a measurement tried to make every copy again from the main image: decoding at full size and at every DCT scale that still covers the copy (libjpeg-turbo through Pillow, and libjpeg through jpeglib with its fast and floating-point inverse DCT and without smoothed chroma upsampling); reducing with Pillow's nearest, box, bilinear, Hamming, bicubic and Lanczos filters, the whole frame or fitted between black borders as cameras lay out a thumbnail of another shape; encoding with Pillow and the copy's own quantization tables and sampling. None of 392 EXIF thumbnails (a sample of up to three per model, 138 phone and camera models) and none of 153 MPF previews (39 cameras) came out with every coefficient equal; the closest agreed in 99.2 % and 98.2 % of their coefficients. Copies made on purpose from a main JPEG by each kind of candidate came out exact, so the measurement does find such copies. It does not show that the devices compress first: a pipeline that differs from the candidates only in rounding would also agree in about 98 % and stay unfound. The planned self-check ([roadmap](ROADMAP.md#formats)) makes a copy that a candidate reproduces again from the written photo, keeping every byte of the copy outside its scan and its own Huffman tables.

A gain map is kept byte for byte as well. It is not a copy of the photo: it is a single-channel map at a lower resolution (2016 × 1512 for a 4032 × 3024 iPhone photo, in 871 of the originals) of how much brighter each area should be shown on an HDR display, computed by the camera from its HDR capture, which the file does not hold. No one can compute it from the main image, so it gives no exact reference against which a changed coefficient could be checked. It is still a rendering of the same scene made before compression, and a trained detector may draw some information from it, as from a thumbnail made before compression; no study has measured that.

## Sites: which coefficients may change

A site is a coefficient that carries the record. Only luminance AC coefficients of blocks wholly inside the image are sites; DC and chroma never change. A rule's sites never depend on what a record changes, so the reader finds the same sites in the written photo. The rules that keep zeros at zero and non-zeros away from zero take the non-zero coefficients; the rules that may make or remove a zero take every AC position:

| Rule      | Sites                         | Allowed changes                                                                                                                       |
| --------- | ----------------------------- | ------------------------------------------------------------------------------------------------------------------------------------- |
| `frozen1` | non-zero coefficients         | magnitude 2 or more moves both ways; ones never change                                                                                |
| `grow1`   | non-zero coefficients         | a 1 may only grow to 2; larger ones move both ways                                                                                    |
| `keep2`   | coefficients of magnitude ≥ 2 | a 2 may only grow; larger ones move both ways                                                                                         |
| `full`    | every AC position             | every coefficient moves both ways, zeros included: J-UNIWARD as published                                                             |
| `hfz6`    | every AC position             | as `full`, but a zero moves only at frequencies with u + v below 6 (`hfz8`, `hfz10`: below 8, 10)                                     |
| `shrink1` | every AC position             | zeros never grow; a 1 may grow to 2, and in each block the one 1 whose change costs least may also become 0                           |
| `ones10`  | every AC position             | zeros never change; in each block the cheapest tenth of its ones, rounded down, may grow to 2 or become 0; larger ones move both ways |

Under `shrink1` and `ones10` the writer picks which ones open by the cost model's price, block by block; the reader never needs to know which.

A change under the first three rules keeps the coefficient's place in the run of zeros, but may change its size category. When the photo's Huffman table has no code for the new symbol, that direction is forbidden, so the file keeps its tables. The other rules change runs of zeros, and so the symbols around each change; they need a table that codes every run of 0 to 15 zeros before every size, the end of a block and a run of sixteen zeros. The standard tables of T.81 Annex K do; a table a writer made for one photo's own symbols often does not, and then such a rule is refused for that photo.

The reader does not know the rule and tries each one.

## Cost tuning

A cost tuning (`Tuning`, text form `mul0=4,loop=8`) changes the prices the coder sees, never what a reader needs:

- `mul0`, `mul12`, `mul21`: a move that creates or removes a zero, takes a one to two, or a two to one, costs that many times more;
- `comp=K`: a move out of magnitude class c (0, 1 or 2) in a block holding n coefficients of that class costs `1 + K / max(1, n)` times more, so a class that a block holds little of is dear to leave;
- `loop=R`: R rounds that hold the count of every magnitude class (0 to 5 one by one, 6 and more together) at every frequency. Each round estimates the expected moves between neighbouring classes on an evenly spaced sample of about 250,000 sites. The binary coder picks only sites, so a class that would shrink gets dearer to leave; the ternary coder also picks the direction, so at each class boundary the direction that moves more gets dearer. A step is the fourth root of the ratio of the flows, at most ±25 % a round; a net move within half the square root of its count is left alone. The costs of the round with the lowest expected shift are kept, so the pass never makes it worse;
- `sigma=E`: J-UNIWARD's stabilizing constant 2^E in place of the published 2^-6; any other model refuses it.

Factors are kept in thousandths, so settings compare exactly.

## Cost models

A cost model gives every site the price of changing it: low where a change hides in texture or noise, high in flat areas. The coder then finds the changes of least total price.

- **J-UNIWARD** (Holub, Fridrich, Denemark 2014): the change of three directional wavelet residuals of the decoded image, relative to their size.
- **J-MiPOD** (Cogranne, Giboulot, Bas 2021): each coefficient as Gaussian noise with its own variance; prices minimize the statistical detectability (Fisher information) of the changes.
- **J-CRFW** (Pan et al. 2024): J-MiPOD with the correlation between the same frequency in neighbouring blocks.
- **UERD** (Guo et al. 2015): the quantization step over the block's energy and its neighbours'.

The model matters only to the writer; the reader never needs it, so the default can change without making older files unreadable. A site the rule lets move keeps a finite price: where a model prices it as impossible (UERD in a block with no energy around it, J-CRFW at its largest float), the price is held at 10^12, so that the site counts in the room and the coder takes it only when everything else is far dearer.

## The coders

**Syndrome-trellis codes** (STC; Filler, Judas, Fridrich 2011) embed m message bits into n ≫ m sites so that a fixed sparse matrix H gives `H · x = m` for the sites' values x, and the Viterbi algorithm finds the cheapest changes that make it hold. Here H has height 10 and the message is cut into 128-bit segments. The reader only multiplies H by what it reads; it needs no cost.

- **Ternary STC** (standard mode): ±1 changes carry log2 3 bits of choice per site. Half of the record goes into the second bit of each value, half into the parity.
- **Binary STC** (decoy mode): the parity of each site carries the decoy. A change of parity may go up or down; that free choice is used next.

**Wet-paper code** (Fridrich, Goljan, Soukal 2004): the secret behind a decoy is the keyed syndrome of the second bit of |q| over every site. Only the decoy's two-way changes may set it ("dry" sites); all others are "wet". The writer solves the linear system over GF(2) for the dry sites, choosing every free variable from the host's random source, so the directions look like coins. It is the double-layered ±1 scheme of Zhang, Zhang and Wang (2007) under a separate key.

## Implementation notes

What the code comments leave out, for whoever maintains the cost models and coders.

- **J-MiPOD.** The printed TIFS formulas have typos; the code uses: eq. 24 `P⊥ = I − H(HᵀH)⁻¹Hᵀ`; the covariance of a forward DCT matrix `D` is `D Σ Dᵀ`; eqs. 50–53 with the orthonormal JPEG DCT-II; eq. 29 `f(β) = β / log₂(1/β − 2)` (printed as `x·log₂(x − 2)`). The multiplier is found by Newton's method on `ln λ` (with a bisection fallback) over a Hermite table of the ternary entropy, then exact passes hold the payload to `1e-9` relative. A first global pass estimates the Wiener noise even when only some coefficients are selected.
- **J-CRF statistics.** Window `p = 5`, so 19 degrees of freedom; the six fitted basis functions are the 5-point DCT-II vectors with `a + b ≤ 2`. Pixel variance is the residual energy over 19, a pixel's noise is the residual at the window centre, and the block correlation is Pearson's over the 64 noises of two blocks (eq. 32). Coefficient variance is `Σ D[u,x]² ζ²ₓ / Δᵤ²` (eq. 31), floored at `1e-10`, with no smoothing across blocks.
- **J-CRFW.** Energy per coefficient `β²/σ⁴` and per edge `[βᵢ²/σᵢ⁴ + βⱼ²/σⱼ⁴ + 2ϱ²βᵢβⱼ/(σᵢ²σⱼ²)] / (1 − ϱ²)²`; the optimality condition `βᵢ·FIᵢ = λ·log₂(1/βᵢ − 2)` couples neighbours through `βⱼ/βᵢ`. The solver starts with ratio 1 (0 for a neighbour that cannot change) and updates until the `β` map moves by less than `1e-6` of its total, usually about a dozen times and at most 60 (the paper suggests three); only the last update is exact. Costs are `ρ = ln(1/β − 2)` (eq. 30). Choices the paper leaves open: pixels decoded without rounding or +128, edges only between blocks inside the image, `β = 0` for a neighbour that is not selected or is wet. An exact coordinate solver changed photos' maps by at most `5e-6` at 2–30 times the time, so it is not used.
- **J-CRFW weights.** Block weight is the sum of S-UNIWARD costs (`σ = 1`) of its 64 pixels, with convolution residuals and half-sample symmetric reflection, as the reference code and conseal (checked to `1e-9`). Mode weight is 5 for the last `n` zigzag modes: `n = 16` at quality 75 and 3 at quality 95, interpolated linearly in the IJG quality estimated from the table and clamped to `0..=16`.
- **J-UNIWARD.** `σ = 2⁻⁶`; residuals per 512-pixel tile with a 16-pixel mirrored halo; pixels decompressed without rounding or clipping.
- **UERD.** The DC step is replaced by `(q₀₁ + q₁₀)/2`; outside the image the edge blocks are repeated. Equal to conseal 2026.11 (`compute_cost_adjusted`) on four public photos, edge blocks and DC included.
- **Syndrome-trellis codes.** `m` message bits share `n` columns as evenly as possible (bit `k` owns columns `⌊kn/m⌋` to `⌊(k+1)n/m⌋ − 1`); the trellis restarts every `segment` bits, and `usize::MAX` gives one trellis over the whole cover.
- **Wet-paper layer.** Column `j` of `H` comes from the hidden key and the site's position alone; free variables come from a keyed stream. The layer on the decoy's directions is the double-layered ±1 scheme of Zhang, Zhang and Wang (IEEE SPL 14(11), 2007) under a separate key.
- **Reed–Solomon shards.** Shard `i` is the value at the point `i` of the polynomial of degree below `k` that takes the `k` data shards at the points 0 to `k − 1`, in GF(2⁸) with polynomial 0x11D: row `i` of the Vandermonde matrix `V[r][c] = rᶜ` times the inverse of its top `k` rows.

### Memory

A job holds the photo's file and coefficients, 2 bytes each, from start to end, and about two more file sizes that the re-encoding at admission leaves with the allocator. Writing peaks at the end of the trellis, at about 30 bytes per site of the rule; a tuning that prices the two moves apart takes about 38, balancing rounds about 51, J-MiPOD and J-CRFW about 40 while they price, and the separate mode's second record adds 3 bytes per luminance coefficient. Each trellis thread besides the first adds about 1 MiB, and together the segments they hold at once up to 2 bytes per site. The check then decodes the new file and reads it back. A reader holds about 6 bytes per site of the largest rule it tries, after the password stretch's 128 MiB. It tries the rules in order, so a password that opens nothing goes through all of them, the largest with every AC position. So does the check in the decoy and separate modes, where a password's record lies past the first layer, and under a rule that moves zeros; under `grow1` or `keep2` it reads through the rules that keep zeros.

`Capacity::memory_bytes` adds these up for its settings, with 16 MiB for the job's small lists and a twentieth more, since allocators keep different amounts. `Capacity::photo_bytes` is the part that stays through a set's whole job, the photo's file and coefficients and those of its new file, since the check decodes a whole set at once: a set needs about the sum of its photos' `photo_bytes` and the largest rest of one photo's job. `memory_estimate` gives from the header alone the most any settings take on one thread: every AC position a site, balancing rounds, the separate mode. The WebAssembly build cannot recover from a failed allocation, so it refuses with `Memory` to open a photo whose `memory_estimate` passes 3 GiB, about 50 megapixels, and to start a job on a set that would pass it. The figures come from native runs; a browser's allocator is not measured.

Peaks of `hide` and `reveal` as a program calls them, on Samsung phone photos with 4:2:0 chroma, at the default settings (standard mode, `frozen1`, J-UNIWARD, the recommended rate, one thread) and the default stretch, as the process's largest resident size. Times are on a laptop, and the same run took up to 28 % longer when it was warm. Writing includes its check; reading uses a password that opens nothing:

| Photo          | File   | Write and check | Read           | `memory_bytes` |
| -------------- | ------ | --------------- | -------------- | -------------- |
| 9 megapixels   | 1.1 MB | 0.21 GB, 9 s    | 0.17 GB, 9 s   | 0.23 GB        |
| 12 megapixels  | 3.1 MB | 0.23 GB, 24 s   | 0.18 GB, 13 s  | 0.26 GB        |
| 37 megapixels  | 2.8 MB | 0.38 GB, 25 s   | 0.35 GB, 46 s  | 0.41 GB        |
| 150 megapixels | 22 MB  | 1.38 GB, 211 s  | 1.31 GB, 291 s | 1.50 GB        |

Other settings, writing with the check: under `full`, a rule over every AC position, 0.31 GB and 57 s at 9 megapixels and 1.19 GB and 234 s at 37, and with four balancing rounds 0.52 GB at 9 and 0.66 GB and 88 s at 12; the decoy mode, whose check reads every rule, 0.46 GB and 68 s at 37 megapixels and 1.79 GB and 457 s at 150; the separate mode 0.48 GB and 62 s at 37. Over the 23 writing runs measured, in every mode, `memory_bytes` lies 5 to 15 % above the peak; reading takes less than it says.

### Progress and stopping

A host that runs a job in one thread and its window in another passes a `Monitor` to `hide_monitored`, `reveal_monitored`, `reveal_behind_monitored` or `extend_monitored`. The job calls it from the threads that do the work: `progress` with the step, the photo of how many, and the step's work done and whole, one call at a time per run of a step with the count never falling (the next run, such as the next photo's, starts from 0), and `stopped` at the same checkpoints. Pricing counts sites, tile by tile in J-UNIWARD, J-MiPOD and J-CRFW; the trellis counts its columns, both passes of each layer, every 4,096; a reading counts the rules it has tried, in every layer. Checks also fall every 2^20 elements in the keyed shuffles, the readers' prefixes, the hidden record's syndromes and J-CRFW's updates, and in every chunk of the change-rate search, so on one thread a stop takes effect within about a second. Some work runs to its end: a password's stretch, coding a photo into its new file and opening a new file for the check (a second or two each at 150 megapixels), J-MiPOD's search for its multiplier and the decoy mode's wet-paper solve. A stopped job returns `Stopped` as any error: no file comes back, and its secrets are wiped as they are dropped. A stop asked after the job's last checkpoint comes too late, and the job returns its result. A watched job writes the same bytes as one without a monitor.

What a monitor sees is the work, never a secret, though in a strict job it runs on the job's protected stacks; but where a reading's count stops shows the layer and rule of the record it found, as the report does. A host shows progress while the job runs and keeps it out of logs.

## Records and keys

**Password stretch.** Argon2id (RFC 9106) with one lane turns the password into a 32-byte root key. The salt is a hash of the parts of the photo no rule changes (frame header, quantization tables, luminance DC, chroma), so a guess made for one photo is worthless for another. Memory and passes come from the password's work factor:

- passes `t = 3 × (PIM + 1)`, PIM from 0 to 1,023;
- memory `m = (2 + MEM mod 2) × 2^(16 + ⌊MEM / 2⌋)` KiB, MEM from 0 to 29: 128, 192, 256, 384, 512, 768 MiB, 1 GiB, … 3 TiB.

Every memory level:

| Level | Memory  | Level | Memory  |
| ----- | ------- | ----- | ------- |
| 0     | 128 MiB | 15    | 24 GiB  |
| 1     | 192 MiB | 16    | 32 GiB  |
| 2     | 256 MiB | 17    | 48 GiB  |
| 3     | 384 MiB | 18    | 64 GiB  |
| 4     | 512 MiB | 19    | 96 GiB  |
| 5     | 768 MiB | 20    | 128 GiB |
| 6     | 1 GiB   | 21    | 192 GiB |
| 7     | 1.5 GiB | 22    | 256 GiB |
| 8     | 2 GiB   | 23    | 384 GiB |
| 9     | 3 GiB   | 24    | 512 GiB |
| 10    | 4 GiB   | 25    | 768 GiB |
| 11    | 6 GiB   | 26    | 1 TiB   |
| 12    | 8 GiB   | 27    | 1.5 TiB |
| 13    | 12 GiB  | 28    | 2 TiB   |
| 14    | 16 GiB  | 29    | 3 TiB   |

Some PIMs (any whole number from 0 to 1,023 is allowed):

| PIM   | Passes |
| ----- | ------ |
| 0     | 3      |
| 1     | 6      |
| 9     | 30     |
| 99    | 300    |
| 1,023 | 3,072  |

Time grows with both: twice the memory or twice the passes takes about twice as long.

Neither number is stored; the reader enters them. Level 0 opens on phones and in browsers; a browser cannot go past about 2 GiB (level 8).

**Key separation.** HKDF-SHA-256 derives, for each layer and site rule, the key of the site order, the seed of the coder's matrix and the record cipher's key.

**Site order.** The sites are visited in a keyed Fisher–Yates order from ChaCha20, so that changes spread over the whole photo.

**Record.** XChaCha20-Poly1305 encrypts the body: a length, the message part and random padding up to one of the sizes 64, 80, 96, 112, 128, 160 bytes and so on, four steps per doubling. The number of changes then tells only the size class. The associated data binds the record to its photo, layer, rule and size. The record is a random nonce, the encrypted body and the tag.

**Reading.** Nothing in a photo names the layer, rule or size. The reader tries each combination; only the right one passes the tag. A photo without a record gives the same answer as a wrong password.

**Format generations.** Every key label and every associated data begins with `stego-core 1`; the number is the generation of the format. A change that readers of this generation could not follow takes the next number, so its records never open under these keys and nothing has to be guessed from a byte of the body; a reader tries each generation it supports. Inside a generation, a record that opens but holds a part or a message this version does not know is reported as a form this version does not read. Drafts before the first release change without a new number and are not kept readable.

## The decoy mode

Whoever is forced to reveal a password gives the decoy's. The decoy is padded to the photo's recommended room, whatever the secret behind it, and the decoy mode also writes a lone message whose change directions are plain coins. The decoy password therefore sees the same record either way: its size and layer say nothing about a secret.

The secret behind a decoy is small: about 5 % of the decoy's bits, at most 8,192 bits per photo, because the wet-paper solve grows with the cube of its size.

## The nested mode

The decoy is a standard record (ternary STC, the chosen rule) whose body is the smallest that leaves at least a quarter of it as padding after the decoy's own message. The body depends on the decoy alone, never on a secret. With a secret, the start of that padding holds the secret's own record: its nonce, its body padded to a size class and its tag, sealed under the secret's password with its own layer byte; random bytes fill the rest. Without one, the whole padding is random. A sealed record cannot be told from random bytes without its key, so the decoy password sees the same either way; and since the decoy's record is written as any standard record, its changes are those of a standard record of its size.

What the decoy password does see is that the record is in the nested form: its padding is at least a quarter of its body, where a standard record's is under about a fifth, and the report shows the body's and the message's sizes. So the decoy password can tell that a secret may be inside, never that one is. Like the decoy mode's, this denial rests on lone messages in the nested form being common, which is why the mode writes a lone message in that form too.

Reading the secret takes the decoy password first: it opens the decoy and gives its padding, and the secret's password then tries each size class at the start of that padding. The secret's record takes the padding, a quarter to about two fifths of the decoy's body by where the decoy falls in its size class; with its own size class and the 44 bytes it adds, the secret is up to about two thirds of the decoy's size, and a decoy part under about 190 bytes, like some up to about 280, has no room for one at all. `fit` gives it exactly. The mode needs no second coder, so it works for any carrier the standard record works for.

## The separate mode

The secret is written first, as a ternary record of its own under its password's separate layer, over the first sites of its own keyed order. Under a rule over non-zero coefficients (or those of magnitude 2 and more) it takes 20 sites per bit of its record, 0.05 bits per site, the default rate per non-zero coefficient; the share stays the same whatever rate a host plans, since the reader finds the part by it. Under a rule over every AC position it takes 80, 0.0125 bits per site, which is the same 0.05 per non-zero coefficient only in a photo where a quarter of the AC coefficients are non-zero; the share varies, and the reader cannot count it since such a rule changes it. The rule's zeros and closed ones lie in the part too, so the bits per site that may change are higher; a measurement reports the part's sites that may not move. The ones a rule opens by price are chosen once, by the secret's record, and the decoy opens the same and no others, so a block's share holds for both. The decoy is then a standard record over every site, with the secret's sites left as they are. The secret's reader takes, for each size class, that many sites of its order and reads them; the decoy's reader reads a standard record. Each opens with its own password alone, and the secret may be of any size the photo holds.

The decoy password cannot tell that more is there: the decoy is an ordinary standard record. But the photo carries the changes of both records, so whoever holds the original photo counts more changes than the decoy needs. The model prices every site for both records, so a payload-aware model such as J-MiPOD solves the secret's prices as if it spread over the whole photo.

## Measurements

The detectability measurements must test this code, not a copy of it. The `research` feature adds `stego_core::research`, which writes and reads through the same functions as `hide` and `reveal`, with two differences a measurement needs: the keys come from a seed (SHA-256 of a label and the seed in place of a password's Argon2id stretch) and the random bytes from a seeded ChaCha20 stream, so that each file can be made again. It also keeps what the coders did: each record's bits, changes, distortion in the model's prices, the multiplier, the optimal simulator's expected changes, balancing, and the shift of the counts. `selection_channel` gives the steganalyst's map of change probabilities for a declared rate, by the writer's own costs.

What the feature grants: whoever turns it on can write records whose keys and coins anyone with the seed recomputes, and so can tell a lone decoy from one with a secret. A program that hides secrets never turns it on; only the `stego-lab` tool in `lab/` does, and the repository's checks build and test the library both with and without it. The tool reads only the files named on its command line, writes only the outputs named there and opens no network connection; no secret passes through it.

For a planned rate of X bits per non-zero AC coefficient, the decoy, or the only message, takes the smallest size class at or above it, so the coded rate is never below the plan's; in the separate mode the two records share it, each at or above its share. A decoy of the decoy mode is padded to that same rate. A plan above what the writer takes, 0.5 bits per site the record may change, is refused as too long, as hiding would refuse it: the tool reports it as an error and exits with 3, and a measurement counts it as a refusal for room. Under `frozen1`, `keep2` and `ones10` that limit can fall near 0.15 to 0.25 bits per non-zero coefficient, and on one 12-megapixel phone photo under `frozen1` the trellis placed records up to about 0.6 of it and failed from about 0.7, which the tool reports as an error too. A secret behind or inside a decoy takes the largest size class at or below its share of the decoy's record that the decoy can carry: the decoy's free directions or its padding bound it.

### The stego-lab tool

Its files are little-endian. It exits with 0 when done, 1 when a file cannot be read or written, 2 for a wrong command line and 3 when stego-core refuses the job or its cost tuning (such as `loop=99`), after printing `{"error":…}` with the refusal; `read` exits with 4 when the messages do not read back, and `admit` reports an unreadable or refused file in its line and still exits with 0. `stego-lab --version` prints its version.

- `stego-lab write COVER PROFILE RATE SHARE SEED OUT_JPEG OUT_CHANGES OUT_PMAP` hides synthetic messages at the planned rate, saves the new photo, its change list and its expected changes per block, and prints one JSON line: the plan (`payload`, `seed`, `profile`, `mode`, `rule`, `model`, `tuning`, `share`), the photo (`sites`, `nonzero_ac`, `full_blocks` as rows and columns), the result (`bits`, `rate_coded`, `changes`, `secret_bytes`, `decoy_bytes` or null, `read_back`, `file_bytes`, `seconds`, `version`), each record's coder statistics in `records` (`coder`, `bits`, `layer_bits` in the second-bit layer and the parities, `sites`, `one_way` sites that may move only one way, `wet` sites that may not move, `changes`, `free` changes of either direction or null, `distortion`, the multiplier `lambda`, `expected_changes`, `expected_distortion`, the balancing scores `balance` and its `kept_round`), and the shift of the coefficient counts (`flows`, `delta`, `shift`). The change list is a `u64` count, then for each change a `u32` block row, `u32` block column, `u8` natural-order position and `i8` change; the expected changes are an `f32` per full block, row by row. The earlier reference writer wrote flat indexes into the padded plane, so whatever reads these files follows this layout.
- `stego-lab read STEGO PROFILE RATE SHARE SEED SECRET_BYTES DECOY_BYTES|-` reads a saved photo back with the real reader and prints `{"recovered":…}`; SECRET_BYTES and DECOY_BYTES are `write`'s `secret_bytes` and `decoy_bytes`, `-` for none.
- `stego-lab selection COVER PROFILE RATE OUT_BETA` saves the steganalyst's selection channel, an `f32` change probability for each coefficient of the full blocks (block by block, row by row, 64 in natural order in each), and prints `profile`, `rate`, `expected_changes` and `coefficients`.
- `stego-lab admit FILE…` prints one JSON line per file: `file`, then `unreadable` with the reason, or `refused` with the error's name, or `extra_images`, `after_image`, `file_bytes`, `writable` (`yes` or the error's name) and `camera_memory` (`yes` or `no`).

PROFILE is `MODE/RULE/MODEL[,KEY=VALUE…]`: a mode (`standard`, `decoy`, `nested`, `separate`), a site rule (`frozen1`, `grow1`, `keep2`, `full`, `hfz6`, `hfz8`, `hfz10`, `shrink1`, `ones10`), a cost model (`juniward`, `jmipod`, `jcrfw`, `uerd`) and the cost tuning (`mul0`, `mul12`, `mul21`, `comp`, `loop`, `sigma`): the text `Settings::from_profile` reads, without `rate=`, since the tool takes the rate as RATE. The decoy mode writes under `grow1` alone, and its PROFILE names that rule. RATE is the coded bits per non-zero AC coefficient; SHARE the secret's share in a mode with two messages, 0 for one.

## Several photos

### All photos needed

A large message is cut into slices in proportion to each photo's room, so every photo carries the same rate. Each slice is stored with the set's random identifier, its number and the count. Reading puts them in order by number, whatever the files are called or the order they are given in. Every photo is needed.

### Any k of n photos

Four ideas are combined:

- **Shamir's secret sharing** (1979). A secret is the constant term of a random polynomial of degree k − 1; each share is one point on it. Any k points determine the polynomial and the secret; k − 1 points leave every secret equally likely. Each share is as long as the secret. stego-core shares only a 32-byte key, over GF(256) with the constant-time field arithmetic of vsss-rs, worked out in protected pages; the shares are those that vsss-rs's own `split_bytes` makes from the same generator.
- **Reed–Solomon codes** (1960). Data of k pieces is extended to n pieces, the values of a polynomial at n points over GF(2^8), so that any k pieces rebuild all of it. They are what CDs, QR codes and RAID 6 use against losses.
- **Rabin's information dispersal** (1989). Using such a code, a file is split into n pieces of size 1/k each, any k of which rebuild it. It saves space but does not hide anything: k − 1 pieces still show parts of the data.
- **Krawczyk's "secret sharing made short"** (1993) joins them. The message is encrypted once with a random key; the ciphertext is dispersed with Reed–Solomon into n pieces of about 1/k each; the key is split with Shamir. Any k photos give k pieces and k key shares, enough to rebuild and open the ciphertext. Fewer than k photos give no key, so their pieces are ciphertext only. The space is close to Rabin's; the secrecy rests on the cipher.

The Reed–Solomon code comes from the `reed-solomon-core` crate: GF(2^8) with the polynomial x^8 + x^4 + x^3 + x^2 + 1, shard i being the value at the point i of the polynomial that the k data shards fix, which is the systematic matrix made from the Vandermonde matrix V[r][c] = r^c times the inverse of its top k rows. That is the construction of Backblaze's and klauspost's codes and of the `reed-solomon-erasure` crate, whose bytes that crate's tests expect (four one-byte pieces 01 02 03 04 give the parity 45 5E); a test here pins the payloads of a set as this crate wrote them when it had a codec of its own. Shard i depends only on i and k, so one lost piece can be made again from any k others, and a set can grow later without touching its pieces. The shards the crate makes lie in protected pages, as this crate's secrets do.

Reading checks a set strictly. The same file given twice counts once. In a k-of-n set every photo's payload is held to what this version writes before any piece is used: a threshold from 2 to 16, a key share that carries the photo's own number, one nonce and one ciphertext length across the set, and a piece of exactly the length that ciphertext gives. Two different pieces under one number, payloads that disagree, more than k pieces that do not belong to one code word, and enough pieces that do not open together are reported as a conflict instead of being chosen between; too few pieces are reported with how many were found and how many are needed. A message is taken as genuine only because its tag opens under the key the shares give: with exactly k pieces nothing else can check them. A record that opens under the password but is not in a form this version writes is reported as a form it does not read, never as nothing; the tag says the record is whole, not who wrote it.

The photos may hold several sets under one password. Each set is judged on its own, so a set in conflict never hides a whole one. One set is answered for: a whole message if any set gives one, taking the set with the most photos and, among equals, the one whose first photo was given first; otherwise the state of the set with the most photos. The report names the photos of the set that was read and counts what else the password opened.

Writing refuses the same photo twice, since two records in copies of one photo would show their changes when the copies are compared; the room refuses it the same way.

**A further photo.** A set of which any k photos are enough can be given another photo later: one that takes the number of a lost photo, or one more under a new number (`extend`). The photos at hand must open, as one set and no other, to a whole message. The new photo's piece of the ciphertext is made from any k pieces, and its key share is the same polynomials at the new photo's point, worked out from any k shares by Lagrange's formula with the sharing library's field arithmetic; every further share at hand is checked against those k. The ciphertext, its nonce and its key do not change and the photos already written are not touched. The part of a number therefore depends on the set alone: a photo made twice for one number, at different times and from different photos, holds the same part, and the two count as one photo, not as two that may be lost. A new number comes after the largest count any photo at hand declares, every copy of a part counted and in whatever order the photos are given; photos added elsewhere from an older copy are not known to them, so a person who extends a set in two places should name the numbers. No record of the numbers issued exists outside the photos: the report says whether a photo with the new number was at hand and the highest count declared, and claims nothing about a number that was not at hand. With a decoy, the decoy's password writes the new photo and the secret's password, given as well, puts the secret's part behind it; without it the new photo carries the decoy alone and the secret stays in the photos that had it. The second password is tried on the photos of the decoy's own set and on no other, every copy of a part included, so a secret that sits in other photos is never tied to this decoy. Before the new photo is returned it is read back together with k − 1 of the old ones, which cannot open without it. A set that needs every photo cannot grow.

Every photo carries one piece, one key share and the set's identifier, inside its own password-encrypted record. Sets have up to 16 photos; the pieces are of equal size, so the smallest photo bounds the room.

## Room

The recommended room is the largest message at the planned rate α (`Settings::rate`), 0.05 bits per non-zero AC coefficient unless the host chooses another from 0.001 to 1, a provisional rate until the detectability measurements set it; the maximum is 0.25 bits per site that the record may change, a margin below where the trellis stops placing records (0.31 to 0.35 on a 12-megapixel phone photo under `frozen1`); writing refuses before any work only above 0.5, and between the two the trellis decides: a site that never changes under the rule, such as a one under `frozen1` or a closed zero, carries nothing. In the separate mode the movable sites of the secret's part are an expectation, since the part is keyed; writing counts the sites of each record before any model runs (under `ones10` it counts a bound, since which ones open depends on prices) and refuses at the writers' limit. `fit` answers, for the photos and messages chosen, how many bytes are left or missing at both limits, by the same rules writing uses.

## Protection

- **Where it comes from.** The pages and the isolation are the workspace's shared crate `secret-protection-core`, re-exported as `stego_core::protect`; its own documentation says what each system applies and what it does not cover.
- **Memory.** Every password, message and key lives in a `Secret`: on a native system whole pages of its own, between guard pages. So does a file's name, and so does plaintext on its way: the encoded message, the parts it is cut into for several photos, the payloads of a k-of-n set with their key shares, the record before it is encrypted and after it is opened, and the random key of a set. A password is normalized straight into its pages. On x86-64 and AArch64 Linux, where the kernel offers it (Linux 5.14 and later; before 6.5 only when started with `secretmem.enable=1`), in a process that had one thread when secret-protection-core first needed it (at its first secret, isolation or worker), they are secret memory (`memfd_secret`), which no process reads through `/proc` or `ptrace`, never swapped or dumped, and which blocks hibernation, for up to 4,096 buffers in the process and within the lock limit below. Elsewhere, and in a host that started threads before that, they are locked pages, which a process allowed to attach to the host can read unless the host isolates itself (below); they are advised out of core dumps where the system has such advice; on Windows only its error reports honour that, and a dump taken by a debugger or Task Manager holds them; on macOS and iOS only the process's core limit keeps them out of a dump. In WebAssembly a `Secret` and the Argon2id work area are the engine's heap memory, with no pages of their own, no guard pages, no lock and no say over dumps, which the browser or runtime controls; they are wiped all the same. All are wiped when dropped. The ciphertext of a k-of-n set and its Reed–Solomon shards lie in such pages too, though neither holds a secret. The shares of the key are made before them and the pages of a message before its shards, so that secrets take the lock limit first, and a set is opened in place, in the pages its ciphertext is gathered into. On a native system Argon2id's work area is pages of its own as well, wiped after each stretch, and locked only when the whole of it fits under the limit; its blocks start on a Block's alignment of 64 bytes, which WebAssembly's heap does not give by itself. Where the system refuses the pages for a message, file or password, as WebAssembly, a data limit (`protect::Options::limit_memory`), Linux with overcommit off and Windows past its commit limit do, the job is refused with `Memory` rather than ending the host's process; Linux's default overcommit maps a large buffer all the same, and a shortage shows only as it is filled, through the system's out-of-memory killer. What a reading takes from a photo already in memory, which bounds its size, gets its pages as a vector does.
- **The stack.** Key schedules and hash states, keys among them, and the password's characters while it is normalized lie on the stack. After each job (`hide`, `reveal`, `reveal_behind`, `extend` and their monitored forms), after a password's normalizing and on each thread a job starts, before it ends, the 128 KiB below the caller's frame are overwritten (`protect::with_cleared_stack`), also when the work stops or fails: a test stops a reading and a writing right after a stretch, which leaves the root key on the stack, and finds nothing of it below the caller, and finds it when the clearing is left out. A probe of every mode at four optimization levels found no job's frames deeper than that. It is best effort: the clearing stops 16 KiB above the end that Linux, Android, Apple's systems, Windows and WebAssembly name for the stack, and clears nothing where looking that end up fails, on a stack that is not the thread's own, such as a coroutine's, or on a WebAssembly thread whose stack lies in the heap; other systems name no end, and there it clears the whole 128 KiB; registers, a WebAssembly engine's own locals, what the work returns and the stacks of the host's other threads are not covered.
- **The lock limit.** Pages are locked only within the system's limit (`RLIMIT_MEMLOCK`, 8 MiB by default on Linux; secret memory counts toward it). A job holds a few copies of its message at once: the caller's, the encoded message and its parts while writing, and for a k-of-n set its ciphertext and shards; the parts, the shards and the joined message, which a set opens in place, and the content while reading. So a message of more than about 2 MiB can reach the limit, and beyond it the pages are used unlocked and can reach swap. A set of n photos, any k of which give the message, holds about 3 + n/k copies at its peak, while its shards are made: it reaches the limit at about 8 MiB / (3 + n/k), 2 MiB for k of k, 1.8 MiB for 2 of 3 and 0.7 MiB for 2 of 16. With a decoy, the other message adds about 1 + n/k copies of its own. Each job's report says what stayed locked (`Locking`): `secrets` for every buffer of a password, the message, a part, a key, a set's ciphertext or shard, the caller's own included, and `stretch` for the work area, which at the default 128 MiB is above the default limit. The counts are the process's while the job ran, so a buffer that another thread made meanwhile counts too. A host that must keep it all out of swap raises the limit for the program and runs the job in the strict mode (below), which refuses rather than go on with less, or stops when a report says no.
- **Isolation**, for the host program: the secret work in a `Worker`, a process of its own that isolates itself before it gets anything and reports what holds, with every option of `Options` turned on but two: the lock of all memory, which the usual lock limit refuses, and the data limit, whose size waits for a measurement ([roadmap](ROADMAP.md)); or `Isolation::enter` in a process that does only that work. It refuses core dumps, memory reading by other programs, new sockets, file writes, the kernel's objects that other programs could read and signals to them, and limits the processor's speculation, by what each system offers. Each protection is read back and reported, never assumed, and `Isolation::enter_requiring` or `Worker::start` stops before a secret when a required one is missing.
- **The strict mode.** `strict(|| job)` runs the job, or whatever calls of this crate the host puts in it, on a thread of its own whose stack of 1 MiB lies in pages that are locked, kept out of child processes and, except on Apple's systems, out of dumps, and wiped after (`protect::run_on_protected_stack`). Each thread such a job starts for `Settings::workers`, whose work sees the coder's seed, which comes from a key, and calls the monitor, runs on such a stack of its own too; where the system gives none, the job's own thread does that work. There every buffer the crate makes for a secret, a password, a message or its parts, a key, a key share, a record's plaintext or a stretch's work area, must have the same protections, and so must the pages of each password and message a job is given, which the host may have made outside a strict call. All of them come from one place in the crate, which checks them, and the lints refuse secret-protection-core's buffer constructors elsewhere; the one exception is the key of a measurement of the `research` feature, which is public. Pages that lack a protection go back before a byte is written in them, and the call answers `NotGuaranteed` with the first protection missing, whatever the job made of the refusal: a reading that found no record because a page was refused does not answer that it found none, a strict call inside another answers as a job does, and the job stops at its next checkpoint. Each job answers the refusals it met itself, so a host that runs several jobs in one strict call gets a true answer from each, and the call answers any. Nothing falls back to ordinary memory, and a strict job writes the same bytes as an ordinary one. On Apple's systems, which keep no single page out of a dump, only the process's core limit does, which the host sets (`protect::Isolation` sets it to 0); the strict mode does not check it. A system whose stack lacks a protection, as the BSDs', answers `NotGuaranteed`; Windows and WebAssembly give no thread a stack of the program's choosing, and there a strict call answers `StrictUnavailable` without running. A strict job locks the stretch's work area, 128 MiB at the default memory level, its stack and a page or more for each secret, so it needs a lock limit (`RLIMIT_MEMLOCK`; secret memory counts toward it) of about 130 MiB at the default level; the threads it starts lock 1 MiB of stack each while the coder runs, after the stretch's memory is let go, and one refused its stack leaves its work to the job's thread; secret-protection-core compares each work area and stack with that limit before it locks, so a process allowed to lock past the limit (`CAP_IPC_LOCK`) gains nothing. Under the usual 8 MiB a strict job is refused at its first stretch, and under 1 MiB at its stack. A test runs a strict job under the system's own limit; the unit tests, on stretches of 64 KiB, refuse each page of the reading of a set of 2 of 3 photos in turn, and a sample of the pages of writing it, of giving it a fourth photo and of writing and reading the decoy and nested modes, and find every answer refused. Not covered: the host's own memory, such as the text it gives `Password::new` and `Content::text` (`Content::file_from` takes a file's bytes from a `protect::Secret` of the host's, where `Content::file` would need a vector), the threads the host starts in the closure and what a call returns as it passes through the caller's stack; the SHA-256 of each message, which the reports carry; and the monitor, which runs on the job's stacks, 1 MiB each, and so should only pass the progress on. No thread of the process may `fork` while a strict job runs.
- **What the memory protection does not reach.** No library this crate gives a secret keeps it on the heap: the key shares are made and joined in protected pages with the sharing library's field arithmetic alone, a password is decomposed with the normalizer's functions for single characters into a wiped buffer on the stack, where its own iterator would keep the characters it is still ordering in a buffer that moves to the heap past four, and Argon2id, HKDF and the record cipher work in the crate's pages and on the stack. On the heap lie the keyed order of a photo's sites and a record's encrypted bits, which say where a record lies but not what it holds, the costs and the photos; a host that registers `protect::ZeroingAllocator` as its global allocator has every such block wiped when it is freed. Outside the strict mode the stack is only overwritten after a job, as above, and pages beyond the lock limit can reach swap; only the lock of all memory (`protect::Options::lock_all_memory`) keeps the heap out of swap, and the usual lock limit refuses it.

## References

- J. Fridrich, M. Goljan, D. Soukal, "Perturbed quantization steganography with wet paper codes", ACM MM&Sec 2004.
- T. Filler, J. Judas, J. Fridrich, "Minimizing additive distortion in steganography using syndrome-trellis codes", IEEE TIFS 6(3), 2011.
- V. Holub, J. Fridrich, T. Denemark, "Universal distortion function for steganography in an arbitrary domain", EURASIP JIS 2014.
- L. Guo et al., "Using statistical image model for JPEG steganography: uniform embedding revisited", IEEE TIFS 10(12), 2015.
- R. Cogranne, Q. Giboulot, P. Bas, "Efficient steganography in JPEG images by minimizing performance of optimal detector", IEEE TIFS 2021.
- W. Pan et al., "Efficient JPEG image steganography using pairwise conditional random field model", Signal Processing 221, 2024.
- W. Zhang, X. Zhang, S. Wang, "A double layered 'plus-minus one' data embedding scheme", IEEE SPL 14(11), 2007.
- A. Shamir, "How to share a secret", CACM 22(11), 1979.
- I. S. Reed, G. Solomon, "Polynomial codes over certain finite fields", J. SIAM 8(2), 1960.
- M. O. Rabin, "Efficient dispersal of information for security, load balancing, and fault tolerance", J. ACM 36(2), 1989.
- H. Krawczyk, "Secret sharing made short", CRYPTO 1993.
- RFC 9106, Argon2; RFC 5869, HKDF.
