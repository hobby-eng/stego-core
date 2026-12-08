# Research notes

This folder keeps the working records behind stego-core's handling of photo files: what real
phones, tablets, cameras and editors put into a JPEG besides the image, and what stego-core does
with each kind. They are notes, not documentation of the code; the code's behaviour is described
in [TECHNICAL.md](../TECHNICAL.md).

Before and while the file handling was built, 8,985 original photos of 2,142 phone, tablet and
camera models (as their files name them) from 120 makers, and 900 files saved by 30 editors, were
read segment by segment and each was given to stego-core. They showed, among others:

- Apple's table of restart places (APP10 `AROT`) in iPhone and iPad JPEGs of iOS 13 to 18, which
  any change of the scan makes stale, and editors that leave it stale;
- cameras that leave bytes of earlier photos in the gap before their preview (Canon, Panasonic,
  Leica, OM System, Olympus) or after the image (OnePlus);
- vendor data after the image: Samsung's records, Huawei's camera trace, Pixel debug records,
  Honor's copy of the EXIF thumbnail and its bokeh data, OPPO and OnePlus's ColorOS trailer, an
  ASUS text trailer, Xiaomi's second image with depth-like data;
- a header field that holds the file's length (Qualcomm's debug metadata on a Xiaomi MI 8);
- MPF indexes that contradict the file, left by editors (Windows Photos) and by a camera
  (OnePlus 12);
- progressive coding from editors (GIMP, Photoshop) and some phones (Kyocera).

What came of it: stego-core follows every kind it knows, keeps everything else byte for byte with
the file's exact length ([writing-without-shift.md](writing-without-shift.md)), and refuses only
what it cannot keep right.

| File                                                 | What it holds                                                                       |
| ---------------------------------------------------- | ----------------------------------------------------------------------------------- |
| [device-files.md](device-files.md)                   | maker by maker, what the files carry and what stego-core does                       |
| [window-toolkit.md](window-toolkit.md)               | how the toolkit for StegoCode's window was chosen, and what its prototypes measured |
| [editors.md](editors.md)                             | what each of the editors leaves in a JPEG it saves                                  |
| [edited-photos.md](edited-photos.md)                 | how an edited photo is treated, case by case                                        |
| [writing-without-shift.md](writing-without-shift.md) | why the file's length is kept, and how the method was found                         |
| [sources.md](sources.md)                             | where the photos came from and how each was read                                    |
| [mp3-methods.md](mp3-methods.md)                     | the published MP3 cost models and detectors, and which fits stego-core              |

If a photo from your device is not taken, or is taken only in part, please
[open an issue](https://github.com/hobby-eng/stego-core/issues) naming the device and what
stego-core answered. A photo taken only for this, of nothing private, helps most; never send a
photo you have written into, or its original.
