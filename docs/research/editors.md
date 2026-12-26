# What editors write into a JPEG they save

This file records the "handwriting" of the editors whose output stego-core meets: the tables and
choices each writes into a JPEG it saves. It serves two things: knowing what an edited photo holds
([edited-photos.md](edited-photos.md)), and choosing which encoder a later output mode may follow
when it saves the record into a fresh file (see "Saving a fresh file" in
[ROADMAP.md](../ROADMAP.md#formats)).

The files are 900 public photos whose EXIF `Software` or XMP `CreatorTool` names an editor,
downloaded as their authors uploaded them ([sources.md](sources.md)). Only the headers were read:
the quantization tables (whether they are libjpeg's tables of Annex K scaled to an IJG quality),
the Huffman tables (Annex K's standard ones, or the editor's own), the chroma subsampling, whether
the file is progressive, whether it has restart markers, and the order of its segments.

## The handwriting by editor

| Editor         | Files | Quantization tables                  | Huffman tables        | Subsampling          | Progressive | Restart markers |
| -------------- | ----- | ------------------------------------ | --------------------- | -------------------- | ----------- | --------------- |
| photoshop      | 126   | IJG 11% (q75 ×5, q97 ×2, q94 ×2)     | standard 7%, own 92%  | 4:4:4 80%, 4:2:0 16% | 17%         | 69%             |
| lightroom      | 119   | IJG 5% (q90 ×2, q100 ×2, q94 ×1)     | standard 5%, own 94%  | 4:4:4 91%, 4:2:0 8%  | 0%          | 94%             |
| windows-photos | 88    | IJG 61% (q90 ×31, q89 ×8, q100 ×7)   | standard 98%, own 1%  | 4:2:0 67%, 4:4:0 28% | 0%          | 1%              |
| picasa         | 66    | IJG 83% (q85 ×15, q98 ×7, q97 ×5)    | standard 15%, own 84% | 4:2:0 48%, 4:2:2 33% | 0%          | 1%              |
| apple-photos   | 59    | IJG 11% (q100 ×7)                    | standard 100%, own 0% | 4:2:0 81%, 4:4:4 15% | 0%          | 37%             |
| gimp           | 53    | IJG 75% (q100 ×11, q90 ×8, q95 ×4)   | standard 5%, own 94%  | 4:2:0 37%, 4:4:4 32% | 47%         | 0%              |
| snapseed       | 43    | IJG 55% (q95 ×19, q85 ×4, q100 ×1)   | standard 97%, own 2%  | 4:2:0 100%           | 0%          | 41%             |
| photoscape     | 41    | IJG 100% (q100 ×19, q95 ×11, q94 ×5) | standard 95%, own 4%  | 4:2:0 100%           | 0%          | 0%              |
| acdsee         | 25    | IJG 24% (q100 ×4, q85 ×2)            | standard 8%, own 92%  | 4:2:2 80%, 4:2:0 8%  | 0%          | 0%              |
| vsco           | 25    | IJG 40% (q98 ×7, q100 ×2, q85 ×1)    | standard 96%, own 4%  | 4:2:0 68%, 4:2:2 28% | 0%          | 60%             |
| capture-one    | 25    | IJG 32% (q98 ×4, q97 ×1, q80 ×1)     | standard 28%, own 72% | 4:4:4 88%, 4:2:0 12% | 8%          | 4%              |
| darktable      | 24    | IJG 100% (q95 ×8, q85 ×4, q90 ×3)    | standard 8%, own 91%  | 4:4:4 62%, 4:2:0 33% | 0%          | 0%              |
| paint.net      | 23    | IJG 100% (q100 ×13, q95 ×4, q94 ×2)  | standard 100%, own 0% | 4:2:0 91%, 4:2:2 4%  | 0%          | 0%              |
| silkypix       | 22    | IJG 95% (q97 ×11, q100 ×7, q94 ×1)   | standard 95%, own 4%  | 4:2:2 72%, 4:4:4 27% | 0%          | 0%              |
| dxo            | 22    | IJG 95% (q100 ×10, q90 ×3, q95 ×2)   | standard 81%, own 18% | 4:4:4 81%, 4:2:0 18% | 0%          | 0%              |
| digikam        | 19    | IJG 57% (q100 ×5, q85 ×3, q92 ×2)    | standard 94%, own 5%  | 4:2:2 52%, 4:2:0 26% | 0%          | 10%             |
| shotwell       | 19    | IJG 84% (q90 ×13, q95 ×2, q100 ×1)   | standard 89%, own 10% | 4:2:0 84%, 4:2:2 15% | 0%          | 0%              |
| luminar        | 17    | IJG 88% (q100 ×11, q96 ×2, q92 ×1)   | standard 35%, own 64% | 4:4:4 88%, 4:2:0 11% | 0%          | 35%             |
| rawtherapee    | 16    | IJG 100% (q100 ×4, q95 ×3, q98 ×3)   | standard 12%, own 87% | 4:2:2 68%, 4:2:0 25% | 6%          | 0%              |
| nikon-nx       | 14    | IJG 50% (q100 ×3, q99 ×2, q90 ×1)    | standard 35%, own 64% | 4:4:4 71%, 4:2:2 14% | 0%          | 0%              |
| instagram      | 9     | IJG 0%                               | standard 100%, own 0% | 4:2:0 100%           | 0%          | 100%            |
| picsart        | 8     | IJG 50% (q90 ×2, q94 ×1, q85 ×1)     | standard 75%, own 25% | 4:2:0 87%, 4:4:4 12% | 0%          | 62%             |
| beautyplus     | 8     | IJG 87% (q100 ×7)                    | standard 87%, own 12% | 4:4:4 87%, 4:2:0 12% | 0%          | 0%              |
| canon-dpp      | 7     | IJG 100% (q100 ×6, q96 ×1)           | standard 100%, own 0% | 4:2:2 100%           | 0%          | 0%              |
| pixelmator     | 6     | IJG 16% (q100 ×1)                    | standard 83%, own 16% | 4:2:0 66%, 4:4:4 33% | 0%          | 66%             |
| polarr         | 6     | IJG 66% (q95 ×4)                     | standard 100%, own 0% | 4:4:4 83%, 4:2:0 16% | 0%          | 33%             |
| camera360      | 4     | IJG 100% (q95 ×4)                    | standard 50%, own 50% | 4:2:0 100%           | 0%          | 0%              |
| photopea       | 3     | IJG 100% (q100 ×2, q95 ×1)           | standard 33%, own 66% | 4:4:4 100%           | 0%          | 0%              |
| pixlr          | 2     | IJG 100% (q85 ×1, q100 ×1)           | standard 100%, own 0% | 4:2:0 100%           | 0%          | 0%              |
| canva          | 1     | IJG 100% (q95 ×1)                    | standard 100%, own 0% | 4:2:0 100%           | 0%          | 0%              |

"IJG 61% (q90 ×31 …)" means that 61 % of the editor's files carry libjpeg's standard tables scaled
to some quality, most often 90. "Own" Huffman tables are made for the image (libjpeg's
`optimize_coding`, or another encoder's own).

## What it shows

- **Adobe's encoder is its own.** Photoshop and Lightroom write tables of their own in about 90 %
  of their files, their own Huffman tables in over 90 %, mostly 4:4:4, and Lightroom restart
  markers in 94 %. No public encoder reproduces it, so a file that claims Adobe but was written by
  another encoder would stand out.
- **Several editors write libjpeg's tables in nearly every file:** darktable, RawTherapee,
  paint.net, PhotoScape, Canon DPP (all 100 %), SILKYPIX and DxO (95 %). Their files are the
  natural output of libjpeg or libjpeg-turbo, the encoder most software and Android's image library
  (Skia) use. They are the first candidates for an encoder that can be reproduced exactly.
- **Apple Photos and Instagram** keep the standard Huffman tables but use quantization tables of
  their own (11 % and 0 % IJG), and Instagram writes restart markers in every file.
- **Progressive output** comes mainly from GIMP (47 %) and Photoshop (17 %). Both make their Huffman
  tables for each scan, GIMP by libjpeg's method and Photoshop by its own order of equal counts;
  stego-core makes both again since 24 December 2026 ([DEVIATIONS.md](../DEVIATIONS.md), J6).
- **Mobile editors** (Snapseed, VSCO, PicsArt, BeautyPlus, Polarr, Camera360) often write IJG
  tables with standard Huffman tables, as Android's image library writes them, though not in most
  files of each: VSCO in 40 %, PicsArt in 50 %, Camera360's standard Huffman tables in 50 % (the
  table above).

## Still to check

- Whether an editor's own Huffman tables are the ones libjpeg's `optimize_coding` makes from the
  file's own symbols: a strong test that libjpeg wrote it. It needs the scan decoded, so it goes
  into `stego-lab`.
- Which DCT the encoder used: re-encoding a file's decoded pixels with its own tables changes few
  coefficients when the transform and rounding match libjpeg's, many when they do not.
- The rest of each handwriting: EXIF and XMP fields, thumbnails, colour profiles, segment order
  with its variants. A named editor's form is followed only when every part is reproduced.
