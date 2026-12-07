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
  native files only; the census of 7,391 public originals the measurements use (TECHNICAL.md).
- **Sample galleries** that camera makers and reviewers publish in full size, read only for their
  file structure. None of their files is kept, linked or used for anything else.

## How a file was read

Every file went through two readers:

1. A survey of its structure: every header segment with its tag, MPF entries and whether their
   offsets land on images, the gaps between the main image and later blocks, the bytes after the
   last image, and a search of the header for 32-bit values equal to positions in the file (to
   find fields that point into the image).
2. `stego-lab admit` from this repository: whether stego-core takes the photo, how it writes into
   it, and whether its camera leaves memory in the file.

A file that the survey or stego-core found unusual was looked at by hand, byte by byte where
needed; those findings are [device-files.md](device-files.md).
