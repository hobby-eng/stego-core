//! What kind of file the first bytes say it is, so that a host can name a file the core does not
//! take yet. Only signatures are read; nothing is decoded.

/// A file's kind, by the signature it starts with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// JPEG.
    Jpeg,
    /// JPEG XL, as a bare codestream or in its container.
    JpegXl,
    /// PNG.
    Png,
    /// GIF.
    Gif,
    /// WebP.
    WebP,
    /// Windows bitmap.
    Bmp,
    /// HEIF, the form of iPhone photos (HEIC).
    Heif,
    /// AVIF.
    Avif,
    /// TIFF, and the raw formats built on it: DNG and most cameras' own (NEF, CR2, ARW, PEF).
    Tiff,
    /// Canon's raw format CR3.
    Cr3,
    /// Fujifilm's raw format RAF.
    Raf,
    /// Olympus's raw format ORF.
    Orf,
    /// Panasonic's raw format RW2.
    Rw2,
    /// MPEG audio: MP3, or its older layers I and II.
    Mp3,
    /// AAC in ADTS frames.
    Aac,
    /// Dolby Digital (AC-3) and its enhanced form E-AC-3.
    Ac3,
    /// FLAC.
    Flac,
    /// WAV.
    Wav,
    /// Ogg: Vorbis or Opus audio, or Theora video.
    Ogg,
    /// MPEG-4 audio (M4A).
    M4a,
    /// MPEG-4 video.
    Mp4,
    /// QuickTime video (MOV).
    Mov,
    /// AVI video.
    Avi,
    /// No signature this crate knows.
    Unknown,
}

impl Format {
    /// The kind of still image or image sequence an ISO media brand names (HEIF, AVIF, JPEG XL);
    /// none for a video's, an audio's or an unknown one.
    pub(crate) fn of_picture_brand(brand: &[u8]) -> Option<Self> {
        Some(match brand {
            b"heic" | b"heix" | b"heim" | b"heis" | b"hevc" | b"hevx" | b"hevm" | b"hevs"
            | b"mif1" | b"msf1" => Self::Heif,
            b"avif" | b"avis" | b"avio" => Self::Avif,
            b"jxl " | b"JXL " => Self::JpegXl,
            _ => return None,
        })
    }

    /// The name a host shows.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Jpeg => "JPEG",
            Self::JpegXl => "JPEG XL",
            Self::Png => "PNG",
            Self::Gif => "GIF",
            Self::WebP => "WebP",
            Self::Bmp => "BMP",
            Self::Heif => "HEIF",
            Self::Avif => "AVIF",
            Self::Tiff => "TIFF",
            Self::Cr3 => "CR3",
            Self::Raf => "RAF",
            Self::Orf => "ORF",
            Self::Rw2 => "RW2",
            Self::Mp3 => "MP3",
            Self::Aac => "AAC",
            Self::Ac3 => "AC-3",
            Self::Flac => "FLAC",
            Self::Wav => "WAV",
            Self::Ogg => "Ogg",
            Self::M4a => "M4A",
            Self::Mp4 => "MP4",
            Self::Mov => "MOV",
            Self::Avi => "AVI",
            Self::Unknown => "unknown",
        }
    }

    /// The kind of file `bytes` starts like.
    #[must_use]
    pub fn of(bytes: &[u8]) -> Self {
        let at = |offset: usize, signature: &[u8]| {
            bytes.get(offset..offset + signature.len()) == Some(signature)
        };
        if at(0, &[0xFF, 0xD8]) {
            Self::Jpeg
        } else if at(0, &[0xFF, 0x0A])
            || at(
                0,
                &[
                    0, 0, 0, 0x0C, b'J', b'X', b'L', b' ', 0x0D, 0x0A, 0x87, 0x0A,
                ],
            )
        {
            Self::JpegXl
        } else if at(0, b"\x89PNG\r\n\x1a\n") {
            Self::Png
        } else if at(0, b"GIF87a") || at(0, b"GIF89a") {
            Self::Gif
        } else if at(0, b"RIFF") {
            riff(bytes)
        } else if at(4, b"ftyp") {
            iso(bytes)
        } else if at(0, b"FUJIFILMCCD-RAW ") {
            Self::Raf
        } else if at(0, b"IIRO") || at(0, b"IIRS") {
            Self::Orf
        } else if at(0, b"IIU\0") {
            Self::Rw2
        } else if at(0, b"II*\0") || at(0, b"MM\0*") {
            Self::Tiff
        } else if at(0, b"BM") && at(6, &[0, 0, 0, 0]) {
            Self::Bmp
        } else if at(0, b"ID3") {
            Self::Mp3
        } else if at(0, b"fLaC") {
            Self::Flac
        } else if at(0, b"OggS") {
            Self::Ogg
        } else if at(0, &[0x0B, 0x77]) {
            Self::Ac3
        } else {
            mpeg_audio(bytes)
        }
    }
}

/// A RIFF file by its form type.
fn riff(bytes: &[u8]) -> Format {
    match bytes.get(8..12) {
        Some(b"WEBP") => Format::WebP,
        Some(b"WAVE") => Format::Wav,
        Some(b"AVI ") => Format::Avi,
        _ => Format::Unknown,
    }
}

/// An ISO base media file by its brands: the major one, and for HEIF's general brands the
/// compatible ones, among which an AVIF file names `avif`.
fn iso(bytes: &[u8]) -> Format {
    let size = bytes
        .get(0..4)
        .map_or(0, |b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let compatible = bytes.get(16..size.min(bytes.len())).unwrap_or(&[]);
    let names_avif = compatible
        .as_chunks::<4>()
        .0
        .iter()
        .any(|brand| Format::of_picture_brand(brand) == Some(Format::Avif));
    let major = bytes.get(8..12);
    if let Some(picture) = major.and_then(Format::of_picture_brand) {
        let general = matches!(major, Some(b"mif1" | b"msf1"));
        return if general && names_avif {
            Format::Avif
        } else {
            picture
        };
    }
    match major {
        Some(b"crx ") => Format::Cr3,
        Some(b"M4A " | b"M4B " | b"M4P ") => Format::M4a,
        Some(b"qt  ") => Format::Mov,
        Some(_) => Format::Mp4,
        None => Format::Unknown,
    }
}

/// An MPEG audio frame header: an 11-bit sync, then a layer (none is ADTS, AAC's framing), a
/// bit rate and a sample rate that exist.
fn mpeg_audio(bytes: &[u8]) -> Format {
    let &[0xFF, second, third, ..] = bytes else {
        return Format::Unknown;
    };
    let sync = second & 0xE0 == 0xE0;
    let layer = (second >> 1) & 3;
    if sync && layer == 0 && second & 0xF0 == 0xF0 && (third >> 2) & 0x0F < 13 {
        Format::Aac
    } else if sync && layer != 0 && third >> 4 != 0x0F && (third >> 2) & 3 != 3 {
        Format::Mp3
    } else {
        Format::Unknown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn box_of(brands: &[&[u8; 4]]) -> Vec<u8> {
        let size = 8 + 4 * brands.len() + 4;
        let mut file = (size as u32).to_be_bytes().to_vec();
        file.extend_from_slice(b"ftyp");
        file.extend_from_slice(brands[0]);
        file.extend_from_slice(&[0, 0, 0, 0]);
        for brand in &brands[1..] {
            file.extend_from_slice(*brand);
        }
        file
    }

    #[test]
    fn every_kind_is_named_by_its_signature() {
        let cases: [(&[u8], Format); 19] = [
            (&[0xFF, 0xD8, 0xFF, 0xE1], Format::Jpeg),
            (&[0xFF, 0x0A, 0xFA], Format::JpegXl),
            (
                b"\0\0\0\x0cJXL \r\n\x87\n\0\0\0\x14ftypjxl ",
                Format::JpegXl,
            ),
            (b"\x89PNG\r\n\x1a\n\0\0", Format::Png),
            (b"GIF89a\x01\0", Format::Gif),
            (b"RIFF\x24\0\0\0WEBPVP8 ", Format::WebP),
            (b"RIFF\x24\0\0\0WAVEfmt ", Format::Wav),
            (b"RIFF\x24\0\0\0AVI LIST", Format::Avi),
            (b"BM\x36\0\0\0\0\0\0\0\x36\0", Format::Bmp),
            (b"II*\0\x08\0\0\0", Format::Tiff),
            (b"MM\0*\0\0\0\x08", Format::Tiff),
            (b"IIRO\x08\0\0\0", Format::Orf),
            (b"IIU\0\x08\0\0\0", Format::Rw2),
            (b"FUJIFILMCCD-RAW 0201", Format::Raf),
            (b"ID3\x04\0\0", Format::Mp3),
            (&[0xFF, 0xFB, 0x90, 0x64], Format::Mp3),
            (&[0xFF, 0xF1, 0x50, 0x80], Format::Aac),
            (&[0x0B, 0x77, 0x01, 0x02], Format::Ac3),
            (b"fLaC\0\0\0\x22", Format::Flac),
        ];
        for (bytes, format) in cases {
            assert_eq!(Format::of(bytes), format, "{bytes:02x?}");
        }
        assert_eq!(Format::of(b"OggS\0\x02"), Format::Ogg);
        assert_eq!(
            Format::of(&box_of(&[b"heic", b"mif1", b"heic"])),
            Format::Heif
        );
        assert_eq!(Format::of(&box_of(&[b"avif", b"mif1"])), Format::Avif);
        assert_eq!(
            Format::of(&box_of(&[b"mif1", b"avif", b"miaf"])),
            Format::Avif
        );
        assert_eq!(Format::of(&box_of(&[b"mif1", b"heic"])), Format::Heif);
        assert_eq!(Format::of(&box_of(&[b"msf1", b"avio"])), Format::Avif);
        assert_eq!(Format::of(&box_of(&[b"crx ", b"isom"])), Format::Cr3);
        assert_eq!(Format::of(&box_of(&[b"M4A ", b"isom"])), Format::M4a);
        assert_eq!(Format::of(&box_of(&[b"qt  "])), Format::Mov);
        assert_eq!(Format::of(&box_of(&[b"isom", b"mp41"])), Format::Mp4);
    }

    #[test]
    fn text_short_files_and_lookalikes_are_unknown() {
        for bytes in [
            &b""[..],
            b"\xFF",
            b"plain text that starts with nothing known",
            b"BMW is not a bitmap",
            b"RIFF\x24\0\0\0CDXA",
            // A sync with a bit rate or sample rate that does not exist.
            &[0xFF, 0xFB, 0xF0, 0x00],
            &[0xFF, 0xFB, 0x0C, 0x00],
            // Truncated: four bytes of a box size, nothing more.
            b"\0\0\0\x18",
        ] {
            assert_eq!(Format::of(bytes), Format::Unknown, "{bytes:02x?}");
        }
        assert_eq!(Format::Unknown.name(), "unknown");
        assert_eq!(Format::Ac3.name(), "AC-3");
    }
}
