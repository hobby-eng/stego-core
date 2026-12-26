# JPEG

This guide explains, for a reader new to the format, how a JPEG file stores a photo, every place in
it where data could hide, which of them stego-core writes into, and what a written photo still gives
away. The exact behaviour, with its measurements, is in [How it works](../../TECHNICAL.md#jpeg-at-the-level-of-coefficients);
what each setting does with every kind of data a photo carries is in [Deviations](../../DEVIATIONS.md);
the phones, cameras and drones checked are in [Checked devices](../../DEVICES.md).

stego-core reads baseline, extended sequential and progressive JPEG with 8-bit samples and Huffman
coding, in greyscale or in three channels, with restart markers and several scans. Brightness has
the largest sampling factors in each direction, and the blocks of all channels in one coding unit
are at most ten: the standard's limit for one scan, which stego-core asks of the whole photo, one
channel a scan or not. So 4:4:4, 4:2:2, 4:4:0, 4:2:0 and 4:1:1 are read; a photo with 4 × 4 blocks
of brightness, or with all three channels at factors of 2 × 2, is not. That one and the rarer kinds
(arithmetic coding, lossless, hierarchical, 12-bit samples, four-channel CMYK) are refused with
`JpegProfile`. JPEG XL is planned ([roadmap](../../ROADMAP.md#formats)).

## How a JPEG stores a photo

**Brightness and colour.** The camera turns each pixel's red, green and blue into a brightness
channel Y and two colour-difference channels, Cb and Cr. The eye sees colour in less detail than
brightness, so most cameras keep the colour channels at half the width, or half the width and
height (chroma subsampling 4:2:2 or 4:2:0); 4:4:4 keeps them whole.

**Blocks of 8×8 and the DCT.** Each channel is cut into blocks of 8×8 pixels. The discrete cosine
transform turns a block's 64 pixel values into 64 coefficients: the first, DC, is the block's
average; the other 63, AC, say how strongly each pattern of stripes and checks, from coarse to fine,
is present in it.

**Quantization.** Each coefficient is divided by a step from a quantization table and rounded to a
whole number. This is where JPEG loses detail: fine patterns get large steps, and most of their
coefficients round to zero. A file holds up to four tables (DQT segments), usually one for
brightness and one for colour; a program's quality setting usually scales a standard pair, while
cameras often have tables of their own. These whole
numbers, the quantized coefficients, are what stego-core reads and writes.

**Entropy coding.** The coefficients of a block are read in a zigzag order from coarse to fine. The
DC is coded as its difference from the previous block's DC. Each non-zero AC is coded as one symbol
(how many zeros come before it, and how many bits its value needs) under a Huffman code, followed
by those bits; one symbol ends the block when only zeros are left. The Huffman tables (DHT segments)
come from the writer: the standard's example tables, or tables made for one photo's own symbols.

**Scans, restart markers and padding.** The coded blocks of the channels, in groups of a few
blocks (MCUs), form a scan. A sequential JPEG codes every block once, with all its coefficients; a
progressive one sends several scans, from a coarse picture to the fine detail. A restart interval
(DRI) cuts the scan into pieces of a fixed number of MCUs, each ending in a marker RST0 to RST7 in
turn, so that a reader can resume after damage. A piece's last byte is filled with padding bits.
A 0xFF byte in the coded data is followed by a 0x00 byte (byte stuffing), so that it is not read
as a marker.

**Segments.** A file starts with the marker SOI and ends with EOI. Between them come header
segments: APP0 to APP15 (JFIF, the EXIF block with the camera's settings and a thumbnail, XMP, the
colour profile, the MPF index of extra images, vendor data), comments (COM), the tables, the frame
header (SOF: size, channels, subsampling, which kind of JPEG), then each scan header (SOS) with its
coded data.

**After the image.** Many files go on after the main image's EOI: extra images that the MPF index
names (camera previews, the gain map of an HDR photo), vendor records such as Samsung's SEF records,
and on some cameras bytes of earlier photos left in their memory.

## Where data could hide, and what stego-core takes

| Place                                                   | Taken                                                                                                                                   | What would show                                                                                                                                                                                                            |
| ------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Brightness AC coefficients                              | yes: changes by ±1 at the sites a rule allows, priced by a cost model                                                                   | each change moves the coefficients' statistics a little; the cost model prices changes low where texture hides them and the coder finds the cheapest set ([sites](../../TECHNICAL.md#sites-which-coefficients-may-change)) |
| Brightness DC coefficients                              | no                                                                                                                                      | a change brightens or darkens a whole 8×8 block by a fixed amount, a step at its edges; the keys' salt is made from them as well                                                                                           |
| Colour (Cb, Cr) coefficients                            | no record; AC magnitudes moved by one only to keep the exact length                                                                     | the reader never reads them; the moves keep every sign and never reach zero, and DC stays ([writing without shift](../../TECHNICAL.md#writing-without-shift))                                                              |
| Quantization tables                                     | no                                                                                                                                      | a table names its encoder, and cameras' and programs' tables are known; a changed table names none, and changes what every coefficient means                                                                               |
| Huffman tables                                          | no; a sequential scan is coded again with the photo's own tables, a progressive photo's tables are made again as its encoder makes them | a set of tables is its writer's handwriting; a change whose new symbol the tables cannot code is not made                                                                                                                  |
| Padding bits at the end of a scan or a restart interval | no; kept as the camera writes them                                                                                                      | the encoder sets them (one-bits by the standard, zero-bits on Samsung's phones, either on many hardware encoders), so other bits differ from the camera's own files                                                        |
| Fill bytes and zero bytes between segments              | no; kept                                                                                                                                | a parser counts them, and more or fewer than the camera writes differ from its files                                                                                                                                       |
| Restart markers: their interval, number and order       | no; kept                                                                                                                                | they follow from the image size and the interval; another count or order reads as damage (`Jpeg`)                                                                                                                          |
| EXIF, XMP, colour profile, maker notes, comments        | no; byte for byte                                                                                                                       | every metadata viewer lists them, and a camera's own fields are known model by model                                                                                                                                       |
| Thumbnails, previews, MPF images, gain maps             | no; byte for byte, their offsets rewritten when they move                                                                               | they are copies or renderings of the scene made before writing; a copy someone can make again from the main image compares with it ([reduced copies](../../TECHNICAL.md#reduced-copies-and-gain-maps))                     |
| Data after the image                                    | no; only what the camera wrote, kept                                                                                                    | bytes after the end marker that no camera writes are the first thing a check of the file finds                                                                                                                             |
| The file's length                                       | kept wherever a new length would show                                                                                                   | a camera's memory, a preview at an aligned place, or a field that holds the length would no longer match ([writing without shift](../../TECHNICAL.md#writing-without-shift))                                               |

The published methods, the detectors measured against them and the questions still open are kept
apart from this guide: the cost models and their sources in
[How it works](../../TECHNICAL.md#cost-models) and its [references](../../TECHNICAL.md#references),
the checked files in the [research records](../../research/README.md).

## What stego-core does with a camera's file

1. **Admission.** It decodes every scan into its quantized coefficients and encodes them again with
   the photo's own tables; a progressive photo's tables it also makes again, to learn how its
   encoder made them ([progressive photos](../../TECHNICAL.md#progressive-photos)). The photo is
   admitted only when this gives back its exact bytes, camera habits included: padding bits, a restart marker after the last interval, a zero-run symbol
   before a block's end, extra padding bytes, a scan header that says Se = 0 as Samsung Gallery
   writes it. A file it cannot write back exactly is refused, so a written file does not differ from
   the camera's in ways that show.
2. **Writing.** It changes brightness AC coefficients by ±1 at the sites the rule allows, codes the
   scan again with the photo's own Huffman tables, and keeps every byte outside the scans. In a
   progressive photo the scans keep their number and order, and the tables between them are made
   again for the changed ones. When the scan's length changes, what follows moves and every field
   that points at it is written again; or the file keeps its exact length, as the settings decide
   ([Deviations](../../DEVIATIONS.md#how-the-length-is-kept)).
   A greyscale or progressive photo cannot keep it and is refused where it must (`LengthNotKept`).
3. **What it does not follow** (data or fields of unknown meaning) is kept byte for byte, the file
   written with its length kept; the strict setting refuses such a photo.
4. **Refusals.** The rarer kinds of JPEG (`JpegProfile`); a progressive photo whose Huffman tables
   neither libjpeg's nor Photoshop's method makes and that do not code every symbol
   (`NotReproducible`); a content credential or the camera's own image authentication (`Signed`),
   since any change would show as tampering; a video (`Video`) or a second large picture of the
   scene (`SecondPicture`), which would help a detector more than the record could hide from it; a
   damaged scan (`Damaged`).

## What a written photo does not forgive

Whoever holds an earlier version of the photo can tell that it was changed. stego-core cannot hide
that from them, so a host tells the person what to keep private, through the notices
([Deviations](../../DEVIATIONS.md#notices)):

- **The original.** Compared with the written photo, it shows every changed coefficient. Delete it
  or keep it where no one else sees it.
- **A RAW file saved with the photo.** A camera set to RAW+JPEG keeps both, and the RAW file shows
  the same scene. Samsung's Expert RAW mode may go further: in every pair examined its DNG held a
  copy of the JPEG, the same bytes but for Samsung's records. stego-core names that mode when it
  finds it.
- **The photos taken just before and after**, on a camera that leaves pieces of each photo in the
  next ones' files ([camera memory](../../TECHNICAL.md#camera-memory-after-the-image)).

A copy of the original counts as the original: a photo sent or uploaded before it was written, or
an edit of it saved elsewhere, compares with the written one in the same way.
