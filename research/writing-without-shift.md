# Writing without shift: how the measurements led to it

This file records why stego-core keeps a written file's exact length and how the method was
found, with the measurements along the way. The method as it now stands is described in
[TECHNICAL.md](../docs/TECHNICAL.md#writing-without-shift); this is the working record behind it.

## Why the length moves at all

A record changes luminance AC coefficients by ±1. Each change can alter the Huffman symbol (run,
size) and the amplitude bits: |c| going 1→2, 3→4 or 7→8 adds a size bit, the reverse removes one,
and 1→0 removes a symbol and joins two runs of zeros. On a Nikon D7500 photo at rate 0.05 under
the default rule, the codes became 720 to 780 bytes shorter, and the zero bytes stuffed after
every 0xFF added between −25 and +96 bytes more. The codes' part is a steady bias (changes toward
zero shorten them); the stuffing part is noise.

Everything after the image then moves: previews, gain maps, vendor data, and the memory some
cameras leave in the file ([camera memory](../docs/TECHNICAL.md#camera-memory-after-the-image)).
Fields that point there can be written again when their meaning is known; memory cannot be moved
without showing it, and data of an unknown kind cannot be followed at all.

## Step 1: steering the coder

For every site and direction, `src/jpeg/length.rs` counts the exact change in coded bits Δb under
the photo's own Huffman tables, including changes that make or remove a zero (checked against an
independent count of symbols on 20,000 random blocks). The coder's prices are then multiplied by
e^(κ·Δb), κ found by bisection so that the expected change in coded bits, under the coder's own
change probabilities, is zero.

| Prices           | Length after writing, 12-megapixel photos |
| ---------------- | ----------------------------------------- |
| unchanged        | −90 to −480 bytes                         |
| × e^(κ·Δb)       | about ±130 bytes                          |
| × e^(κ·Δb + Δb²) | about ±11 bytes                           |

The square term prefers changes that keep their block's length, so fewer changes alter the
length in either direction and the sum scatters less.

## Step 2: closing the rest exactly

What steering leaves is closed with chroma coefficients, which no record reads. The first attempt
estimated each chroma move by its bits; it diverged, since byte stuffing makes the bytes after any
bit shift change in ways no bit count predicts. The second attempt counted each move exactly
over its restart interval and took one move per interval. It closed the difference on photos with
restart markers (iPhone, iPad), but camera photos have none: the whole scan is one interval, and
one move per interval was not enough.

In a scan without restart markers a bit shift early on changes the alignment of all the rest, and
with it which bytes come out as 0xFF and get a stuffed zero: one ±1 move changes the length by
dozens of bytes either way, at random. The method that works uses this instead of fighting it.
The scan is cut into windows of 64 coding units; for each window a table holds what the rest of
the interval codes to for each of the eight numbers of bits that may wait for their byte at the
window's end. A move is then counted exactly by coding its window alone, so thousands of moves
can be tried, and one of them is likely to close the difference to the byte. On the one photo
whose moves were counted (the OnePlus 3 below), a single move closed it.

The moves never take a coefficient to or from zero, so every sign stays. The salt of the keys is
made from what no rule changes; it used to include every chroma value, so the first files written
this way did not read back. It now takes the chroma DC and the AC signs only.

## The photos it was tried on

| Photo                                         | Restart markers | Setting          | Result                                  |
| --------------------------------------------- | --------------- | ---------------- | --------------------------------------- |
| iPhone 16 Pro, iOS 18.6.2 (two)               | yes             | `always`         | same length, reads back, rest identical |
| iPad Pro 10.5, iOS 17.7.11                    | yes             | `always`         | same length, reads back, rest identical |
| Canon EOS 5D Mark IV                          | no              | `always`         | same length, reads back, rest identical |
| Canon EOS R5 and R5 Mark II (camera memory)   | no              | default (`auto`) | same length, reads back, rest identical |
| Leica Q2 and SL3 (camera memory)              | no              | default          | same length, reads back, rest identical |
| Panasonic Lumix G9 (camera memory)            | no              | default          | same length, reads back, rest identical |
| OnePlus 3 (its buffer's rest after the image) | no              | default          | same length, reads back, rest identical |

"Rest identical" means every byte after the main image equals the original's.

## Open

- What the steered prices and the chroma moves cost in detectability is not measured yet.
- The decoy mode's binary code is not steered, so its whole difference goes to the chroma moves.
- A greyscale photo has no chroma; it is refused when its length must be kept.
