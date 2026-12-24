# What phone and camera files carry besides the image

This file lists, maker by maker, what original JPEG files carry besides the compressed image: header
segments, tables that point into the image, and data after it. For each it says what stego-core
does with it today and what is still to be done. It is the working record behind the container
code (`src/jpeg/container*`) and behind [TECHNICAL.md](../TECHNICAL.md#data-after-the-image);
where TECHNICAL.md already describes a kind in full, this file only points there.

How the files were read and where they came from: [sources.md](sources.md). "Kept" means kept byte
for byte; "kept as found" means kept byte for byte without being followed, the photo written with
its length kept; "refused" means stego-core does not write into it, with the error named.

## Apple: iPhone and iPad

| What                                                         | Seen in                                                                                                                          | stego-core                                                                                                                   |
| ------------------------------------------------------------ | -------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------- |
| APP10 `AROT`: the offset of every restart marker of the scan | iPhone 16 Pro (iOS 18.6.2), 60 of 136 iPhone JPEGs on Flickr naming iOS 13–18, iPad mini 4 (iOS 15), iPad Pro 10.5 (iOS 17.7.11) | written again from the new scan; a stale one of the known form kept as found, one of another form stops writing (`Metadata`) |
| The same table left stale by an editor                       | an iPhone 11 Pro Max file resized to 2500×1875: 117 markers, 188 entries                                                         | kept as found, as stale as it was (`StaleRestartPlaces`)                                                                     |
| APP2 ISO 21496-1 gain-map metadata                           | iPhone 16 Pro                                                                                                                    | kept                                                                                                                         |
| MPF images: HDR gain map, depth map, portrait mattes         | every iPhone since the 12 with HDR; Portrait adds depth, effect, skin, hair, teeth and glasses mattes (up to 7 images)           | kept; offsets rewritten; their own `AROT` tables stay true with them                                                         |
| XMP face regions (`mwg-rs`)                                  | iPad Pro 10.5 front camera                                                                                                       | kept (it tells where a face was found)                                                                                       |
| An MPF index that contradicts the file                       | an edited iPhone 12 Pro Max file (gain map listed 2 bytes into its block)                                                        | kept as found, the length kept ([edited-photos.md](edited-photos.md))                                                        |

None of the 1,117 iPhone originals of iOS 15 and 16 in the measurement census carries `AROT`; which
encoder writes it is not known (see TECHNICAL.md).

## Huawei and Honor

| What                                                                | Seen in                                           | stego-core                                      |
| ------------------------------------------------------------------- | ------------------------------------------------- | ----------------------------------------------- |
| Camera trace (`ctrace`) after the image                             | many Huawei models (TECHNICAL.md)                 | kept                                            |
| APP7, APP8, APP9 segments starting `HUAWEI`; APP9 `0000`            | VOG-L09/L29 (P30 Pro), ELE-L04, GEM-703L, PLK-L01 | kept (no places of the scan found in them)      |
| A copy of the EXIF thumbnail after the image, pointed at by nothing | Honor ANY-LX1                                     | kept as found, the length kept                  |
| Bokeh (wide-aperture) data after the image, named `HiHonor_Bokeh`   | Honor ELI-NX9                                     | kept as found, the length kept; format to study |
| A 16-byte `best` mark after the image                               | Huawei FRD-L19 (Honor 8)                          | kept as found, the length kept                  |

## Xiaomi, Redmi, POCO

| What                                                                      | Seen in                 | stego-core                                                                                          |
| ------------------------------------------------------------------------- | ----------------------- | --------------------------------------------------------------------------------------------------- |
| APP4 `QTI Debug Metadata` (Qualcomm), one segment holding the file length | MI 8 (one of two files) | kept; the file keeps its length, so the field stays true                                            |
| APP3 `ALGO_COMMON` and `OISINFO…` (stabiliser data) with an MPF gain map  | Xiaomi 15               | kept                                                                                                |
| A second whole JPEG and raw data (depth-like) after the image             | Redmi Note 9 Pro        | refused when that JPEG is larger than half the photo each way (`SecondPicture`); container to study |
| 1,209 bytes of `d9…` and smooth values after the image                    | MI MAX 3                | kept as found, the length kept                                                                      |
| Memory-like tails (mostly 00/FF)                                          | MI 5s, Redmi Note 6 Pro | kept as found, the length kept; camera-memory candidates                                            |
| APP5 `NVDA00` (NVIDIA Tegra)                                              | MI3                     | kept                                                                                                |

## OPPO, OnePlus, realme (ColorOS family)

| What                                                                                              | Seen in                                        | stego-core                                                                    |
| ------------------------------------------------------------------------------------------------- | ---------------------------------------------- | ----------------------------------------------------------------------------- |
| A ColorOS trailer: model name, JSON (`private.emptyspace`, `watermark.device`), tag `jxrs`/`wtmk` | OPPO A40m, Find X5 Pro, OnePlus 12             | kept as found, the length kept                                                |
| An MPF size 16 bytes over the gain map, covering the start of that trailer                        | OnePlus 12                                     | kept as found, the length kept                                                |
| 16 random-looking bytes after the image                                                           | OPPO Reno5 A (and the A40m trailer's start)    | kept as found, the length kept; not a hash of the file, image, scan or header |
| `\r\n` after the image                                                                            | OnePlus Nord 2                                 | kept as found, the length kept                                                |
| APP4 `QTI Debug Metadata`                                                                         | realme GT Master Edition, OPPO                 | kept                                                                          |
| The rest of the camera's buffer after the image (camera memory)                                   | OnePlus 8T, 3; OnePlus 2 and 7T Pro look alike | the length kept (camera memory, TECHNICAL.md); others kept as found           |

## Samsung, Google, Sony phones, ASUS, Kyocera, nubia

| What                                                                  | Seen in                                       | stego-core                                                                                                                                                                                          |
| --------------------------------------------------------------------- | --------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| SEF records after the image                                           | Samsung phones (TECHNICAL.md)                 | kept; a well-formed trailer with a record of another kind or value kept in place with the length and a notice, as a possible digest, and refused under `strict` (`SuspectRecord`, DEVIATIONS.md T3) |
| SEF capture mode of Expert RAW: `101` or `HIGHRES_EXPERT_RAW`         | Galaxy S25 Ultra, S24 Ultra (below)           | kept, with the notice `RawFile` (DEVIATIONS.md T19)                                                                                                                                                 |
| A baseline scan whose header says Se = 0 instead of 63                | Galaxy S21 FE photo edited in Samsung Gallery | kept as it is (decoders ignore Se in baseline; DEVIATIONS.md J8)                                                                                                                                    |
| Debug records after the image                                         | Pixel 3a, 5, 7 (TECHNICAL.md)                 | kept                                                                                                                                                                                                |
| Empty APP3, APP4, APP5 segments                                       | Sony Xperia H8416, XQ-DQ62                    | kept                                                                                                                                                                                                |
| A text trailer `<camera>appversion=…,modeid=…,frame count=…</camera>` | ASUS Zenfone 9 (AI2202)                       | kept as found, the length kept                                                                                                                                                                      |
| Progressive JPEG                                                      | Kyocera WX04K                                 | refused (`JpegProfile`); progressive writing is planned                                                                                                                                             |
| A memory-like tail of about 171 KB                                    | nubia Z11                                     | kept as found, the length kept; camera-memory candidate                                                                                                                                             |

Samsung's Expert RAW mode, checked on 11 pairs from a Galaxy S25 Ultra (firmware S938BXXSEDZK4) and
one JPEG of a Galaxy S24 Ultra (S928BXXS3AXFC) from Wikimedia Commons:

- The JPEG's SEF record `Camera_Capture_Mode_Info` holds `101` on the S25 Ultra, whose other modes
  write 1, 2 or 3, and `HIGHRES_EXPERT_RAW` on the S24 Ultra. The EXIF
  model is `Galaxy S25 Ultra` or `Galaxy S24 Ultra`; the model number shows only in the firmware
  name of the Software tag (`S938B…`, `S928B…`). The JPEG has no MPF gain map and no `Photo_HDR_Info` record, and its APP4 segment
  is about half as long as a normal shot's; it is admitted as any Samsung photo.
- The DNG (version 1.7, linear 16-bit data compressed with JPEG XL) holds a full-size JPEG preview in
  a SubIFD, Samsung names it `fullSizeJpeg` in DNGPrivateData, and in each of the 11 pairs
  examined that preview was the separate JPEG byte for byte, but for the 184-byte SEF trailer. Whoever has the DNG can thus compare it with a
  written photo. The DNG holds no digest of its raw data (no `RawImageDigest` or
  `NewRawImageDigest`).
- Of 4,184 Samsung JPEGs surveyed, 796 hold the record: only the 11 Expert RAW shots hold `101`,
  none holds `HIGHRES_EXPERT_RAW`, and the rest hold numbers from 1 to 9. A search
  of 46,579 JPEGs for the word "raw" in their metadata found it mostly inside unrelated words and
  editors' tags, so it is no sign of a RAW file; Canon writes its RAW+JPEG modes in MakerNote
  CameraSettings (7 CR2+JPEG, 13 CR3+JPEG, 15 CR3+HEIF), and Adobe's XMP may name the RAW source
  (`crs:RawFileName`), both left for later changes.

## Cameras

| What                                                                                                   | Seen in                                                                                                                         | stego-core                                                                                          |
| ------------------------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------- |
| Exif, an XMP rating, nothing after the image                                                           | Canon EOS 5D Mark IV (16 census originals, 96 donated in L, M, S1, S2)                                                          | taken                                                                                               |
| Previews at an aligned place after the image, earlier photos' bytes in the gap                         | Canon, Panasonic, Leica, OM System, Olympus (TECHNICAL.md, camera memory)                                                       | the length kept; under `free` a new one when the memory is blank                                    |
| A preview pointed at by the maker note                                                                 | Sony, Leica, Olympus, OM System (TECHNICAL.md)                                                                                  | kept, offsets rewritten                                                                             |
| Two zero bytes after the MPF preview's Exif segment, the next one 512 bytes in                         | Leica M10-P (3 of 3); libjpeg warns of 2 extraneous bytes                                                                       | passed over and kept; the preview at a 512-byte boundary, about 600 KB after it, so the length kept |
| A whole byte of padding (0xFF, stuffed) after the scan's last block                                    | Kodak LS743                                                                                                                     | written back the same way, the length kept (DEVIATIONS.md J12)                                      |
| A log of the autofocus and white balance after the scan's last block (`DEBUGINF…ALAWBLOG`, `JONGHYUB`) | Samsung S7220, S7350, S8300, GT-B7610, GT-I8000, GT-M8910, GT-S8500, SCH-I400, SCH-M715, SCH-W880, SGH-I997, SHW-M100S, SM-C105 | written back as found, the length kept (DEVIATIONS.md J16)                                          |
| One to eight bytes after the scan's last block                                                         | Samsung with a Telechips processor (0x01), Digimax 130, Casio QV-2100, Sony Ericsson P990i                                      | the same (DEVIATIONS.md J16)                                                                        |
| A whole byte of padding after every eighth restart interval, but for some                              | single photos of a Galaxy S24, S24 FE and S23 Ultra                                                                             | each kept with its interval, the length kept (DEVIATIONS.md J12)                                    |
| Restart intervals that start at a multiple of 8 bytes, 0xFF fill bytes before the marker               | RYZE Tello (2 of 2)                                                                                                             | refused for now                                                                                     |
| Padding bits that mix one-bits and zero-bits in the scan's last byte                                   | Panasonic TS7 (2 of 2)                                                                                                          | written back as found; a new length takes the first of them or repeats them (DEVIATIONS.md J15)     |
| A ZRL right before the end of about four in ten chroma blocks with room for one                        | Polaroid iF045 (2018)                                                                                                           | each kept where it was, in a map of two bits a block (DEVIATIONS.md J14)                            |

## Action cameras and drones

| What                                                                                                                                            | Seen in                                                                                                                 | stego-core                                   |
| ----------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------- | -------------------------------------------- |
| A restart interval of 65535 (`DRI ffff`) and a restart marker with the next number after the last, partial interval, just before the end marker | Insta360 Ace Pro (8), Ace Pro 2 (4), X5 (2), OneR (1); DJI Osmo Pocket (5), DJI Pocket (3), OT110, FC7303: 25 originals | written back the same way (DEVIATIONS.md J3) |
| Chains of full-size APP2 segments without an identifier; in the Ace Pro 2 the first starts a JFIF JPEG                                          | Insta360 X5, Ace Pro, Ace Pro 2                                                                                         | kept                                         |
| An APP6 segment of GoPro's metadata                                                                                                             | GoPro HERO6, HERO7, HERO8 Black (every original), HERO12 Black (1 of 24)                                                | kept                                         |
| An MPF preview after the image                                                                                                                  | GoPro HERO4 Black (17 of 17)                                                                                            | kept as found, the length kept               |
| Chains of full-size APP2 segments                                                                                                               | GoPro HD2, HERO3, HERO4 Session                                                                                         | kept                                         |

## Damaged files

Files that the sets hold damaged, which libjpeg shows with a warning: a Canon EOS 600D file with a
code no block can have and 588 bytes left before its end marker, a Victure HC200 file and an iPad
Pro 10.5 copy cut short. stego-core refuses them as damaged (`Damaged`, DEVIATIONS.md J11).

## What is still to be done

Writing without shift ([writing-without-shift.md](writing-without-shift.md)) and the treatment of
edited photos ([edited-photos.md](edited-photos.md)) now take every case above where something
after the image or a length field must not move. Left:

- Known tails to follow rather than keep as found, so that such a photo can also take a new length:
  the Honor thumbnail copy, the ColorOS trailer, the `best` mark, the ASUS text, `\r\n`; the
  OnePlus 12 MPF size as written.
- Formats to study: Honor bokeh, Xiaomi's second image with depth data, the memory-like tails.
