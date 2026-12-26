# Where the checked photos came from, and how they were read

This file says which photos the notes in this folder rest on and how each was read, so that a
claim in them can be traced to the kind of file it came from. No photo is kept in this
repository.

## Sources

- **Photos given for the check**: an iPhone 16 Pro on iOS 18.6.2 (8 JPEGs at 12 and 48
  megapixels, every lens, the front camera and Portrait mode), an iPad Pro 10.5 on iOS 17.7.11
  (2), and a Canon EOS 5D Mark IV (96 in its L, M, S1 and S2 sizes).
- **Flickr**: originals under free licences, found by the camera that EXIF names, downloaded as
  the original file (the `_o` links now give reduced copies to anonymous clients, so the original
  is asked for explicitly). Files whose `Software` or `CreatorTool` names an editor were taken as
  the edited set.
- **Wikimedia Commons**: files as uploaded, from the categories of camera and phone models.
- **Public research datasets**: VISION (Shullani et al. 2017, https://doi.org/10.1186/s13635-017-0067-2),
  native files only; the census of 7,391 public originals the measurements use (TECHNICAL.md); and
  every original of the Forchheim Image Database (FODB: 3,851 photos of 27 phones), read from its
  archives file by file, each checked against the archive's CRC-32.
- **The detectability study's own collection**: 14,659 photos kept for training and testing the
  detectors: ALASKA, the CSAFE multi-camera smartphone database, FloreView's and VISION's natural
  photos, and originals gathered from Flickr, Wikimedia Commons and published samples. All of them
  were checked on 7 December 2026 with the working tree of that day.
- **Sample galleries** that camera makers and reviewers publish in full size, read only for their
  file structure. None of their files is kept, linked or used for anything else.

## How a file was read

Every file went through two readers:

1. A survey of its structure: every header segment with its tag, MPF entries and whether their
   offsets land on images, the gaps between the main image and later blocks, the bytes after the
   last image, and a search of the header for 32-bit values equal to positions in the file (to
   find fields that point into the image).
2. `stego-lab admit` from this repository: whether stego-core takes the photo, how it writes into
   it, and whether its camera leaves memory in the file. Of the study's collection, 14,365 of the
   14,659 photos are accepted (13,553 taking a new length, 812 keeping theirs); the others are
   another JPEG kind (168, mostly progressive, which stego-core reads only since 24 December
   2026; the count is of 7 December), a motion photo's video (81), a second picture (26),
   cut short (13), not parsed (3) and signed (3). Of Forchheim's,
   3,824 of 3,851 are accepted; the 27 others are the Pixel 3's motion photos.

A file that the survey or stego-core found unusual was looked at by hand, byte by byte where
needed; those findings are [device-files.md](device-files.md).
