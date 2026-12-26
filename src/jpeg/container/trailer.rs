//! Known data after the last image of a photo, kept byte for byte: Samsung's SEF trailer of scalar
//! records, Photo Mechanic's soft edits, the Pixel camera's debug records, Huawei's camera trace and
//! the rest of OnePlus's camera buffer (its memory, never written into). Nothing in them points at
//! an absolute place in the file or is pointed at from the header. A SEF trailer with a record of
//! another kind is kept as well, as a suspect: it may be a digest of the image (DEVIATIONS.md T3).

use super::number32;
use crate::{RawReason, StegoError};

/// The kinds of trailer that can follow the last image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Trailer {
    /// Samsung's SEF records (ExifTool `Samsung.pm`): offsets count back from their directory.
    Samsung,
    /// A well-formed SEF trailer with a record of a kind not known to hold scalars, or a known
    /// kind with a value not of its form: it may be a digest of the image, so it stays in place.
    SamsungSuspect,
    /// Photo Mechanic's IPTC soft edits (ExifTool `PhotoMechanic.pm`): crop, rotation, rating.
    PhotoMechanic,
    /// The Pixel camera's debug records: opaque payloads named `…Debug`.
    PixelDebug,
    /// Huawei's camera trace: an opaque log, its length and `ctrace`.
    HuaweiTrace,
    /// The rest of a OnePlus camera's output buffer after the image, ending in an end marker.
    OnePlusBuffer,
}

/// A trailer that was read: its kind, and the RAW file its records say the camera saved too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Found {
    pub(crate) kind: Trailer,
    pub(crate) raw: Option<RawReason>,
}

impl From<Trailer> for Found {
    fn from(kind: Trailer) -> Self {
        Self { kind, raw: None }
    }
}

/// Which known trailer `bytes[start..]` is, checked to its last byte. `camera` is the maker and
/// model from the EXIF block and `qualcomm` whether the header holds Qualcomm's camera debug
/// records, by which a vendor's buffer is recognized.
pub(crate) fn read(
    bytes: &[u8],
    start: usize,
    camera: (Option<&[u8]>, Option<&[u8]>),
    qualcomm: bool,
) -> Result<Found, StegoError> {
    let tail = bytes.get(start..).ok_or(StegoError::Metadata)?;
    if tail.ends_with(b"SEFT") {
        let sef = samsung(bytes, start, camera.1)?;
        let kind = if sef.suspect {
            Trailer::SamsungSuspect
        } else {
            Trailer::Samsung
        };
        return Ok(Found {
            kind,
            raw: sef.expert_raw.then_some(RawReason::SamsungExpertRaw),
        });
    }
    if tail.ends_with(b"cbipcbbl") {
        photo_mechanic(bytes, start)?;
        return Ok(Trailer::PhotoMechanic.into());
    }
    if tail.starts_with(b"aecDebug") {
        pixel_debug(tail)?;
        return Ok(Trailer::PixelDebug.into());
    }
    if tail.ends_with(b"ctrace\0\0") {
        huawei_trace(tail)?;
        return Ok(Trailer::HuaweiTrace.into());
    }
    if camera.0.is_some_and(|m| m.eq_ignore_ascii_case(b"OnePlus")) {
        oneplus_buffer(tail, qualcomm)?;
        return Ok(Trailer::OnePlusBuffer.into());
    }
    Err(StegoError::TrailingData)
}

/// Huawei's trace: a log of the camera's processing, then its length (32 bits, little-endian)
/// and `ctrace` with two zeros, covering the whole tail.
fn huawei_trace(tail: &[u8]) -> Result<(), StegoError> {
    const FOOTER: usize = 12;
    let at = tail
        .len()
        .checked_sub(FOOTER)
        .ok_or(StegoError::TrailingData)?;
    if number32(tail, at, true)? as usize != at {
        return Err(StegoError::TrailingData);
    }
    Ok(())
}

/// What a OnePlus camera leaves after the image: the rest of its output buffer (an earlier image's
/// data, pixel values or zeros), ending in an end-of-image marker; 256 KiB on the 8T, any length
/// where the header holds Qualcomm's debug records (the 3 and 3T). It holds no image that could be
/// named from elsewhere: no start-of-image marker.
fn oneplus_buffer(tail: &[u8], qualcomm: bool) -> Result<(), StegoError> {
    const BUFFER_REST: usize = 256 * 1024;
    if !tail.ends_with(&[0xFF, 0xD9])
        || !(qualcomm || tail.len() == BUFFER_REST)
        || tail.windows(3).any(|w| w == [0xFF, 0xD8, 0xFF])
    {
        return Err(StegoError::TrailingData);
    }
    Ok(())
}

/// What a well-formed SEF trailer tells.
struct Sef {
    /// A record is not known to hold scalars only.
    suspect: bool,
    /// The capture mode record names Expert RAW ([`expert_raw`]).
    expert_raw: bool,
}

/// SEF records filling everything from `start` to the directory, none of them holding an absolute
/// file offset; `model` is the camera's model from the EXIF block.
fn samsung(bytes: &[u8], start: usize, model: Option<&[u8]>) -> Result<Sef, StegoError> {
    const MAX_RECORDS: usize = 64;
    let end = bytes.len();
    let at = end.checked_sub(8).ok_or(StegoError::TrailingData)?;
    let length = number32(bytes, at, true)? as usize;
    let directory = at.checked_sub(length).ok_or(StegoError::TrailingData)?;
    if directory < start || bytes.get(directory..directory + 4) != Some(b"SEFH") || length < 12 {
        return Err(StegoError::TrailingData);
    }
    let count = number32(bytes, directory + 8, true)? as usize;
    if count == 0 || count > MAX_RECORDS || length != 12 + count * 12 {
        return Err(StegoError::TrailingData);
    }
    let mut ranges = Vec::with_capacity(count);
    let mut unknown = false;
    let mut raw = false;
    for i in 0..count {
        let at = directory + 12 + i * 12;
        let kind = number32(bytes, at, true)?;
        let backwards = number32(bytes, at + 4, true)? as usize;
        let size = number32(bytes, at + 8, true)? as usize;
        let block = directory
            .checked_sub(backwards)
            .ok_or(StegoError::TrailingData)?;
        let finish = block.checked_add(size).ok_or(StegoError::TrailingData)?;
        if block < start || finish > directory || size < 8 || number32(bytes, block, true)? != kind
        {
            return Err(StegoError::TrailingData);
        }
        let name_length = number32(bytes, block + 4, true)? as usize;
        if name_length.checked_add(8).is_none_or(|n| n > size) {
            return Err(StegoError::TrailingData);
        }
        let (name, value) = bytes[block + 8..finish].split_at(name_length);
        unknown |= !scalars(kind, name, value);
        raw |= kind == CAPTURE_MODE && name == CAPTURE_MODE_NAME && expert_raw(value, model);
        ranges.push(block..finish);
    }
    // The records fill the space before the directory without a gap or an overlap.
    ranges.sort_unstable_by_key(|r| r.start);
    let mut cursor = start;
    for range in ranges {
        if range.start != cursor {
            return Err(StegoError::TrailingData);
        }
        cursor = range.end;
    }
    if cursor != directory {
        return Err(StegoError::TrailingData);
    }
    // A well-formed trailer with a record not known to be scalars may hold a digest of the image,
    // which any change would break: kept in place, and refused by the strict setting.
    Ok(Sef {
        suspect: unknown,
        expert_raw: raw,
    })
}

/// The kind and name of the SEF record of the capture mode.
const CAPTURE_MODE: u32 = 0x0c61_0000;
const CAPTURE_MODE_NAME: &[u8] = b"Camera_Capture_Mode_Info";

/// Whether the capture mode `value` is Expert RAW, as checked photos write it: the text
/// `HIGHRES_EXPERT_RAW` (Galaxy S24 Ultra), or `101` on the model that writes it there (Galaxy
/// S25 Ultra, whose other modes write small numbers). Other values join once photos show them
/// (docs/research/device-files.md).
fn expert_raw(value: &[u8], model: Option<&[u8]>) -> bool {
    value == b"HIGHRES_EXPERT_RAW" || (value == b"101" && model == Some(b"Galaxy S25 Ultra"))
}

/// Whether a SEF record of `kind`, named `name`, is of a kind known to hold scalars only and
/// holds the value that kind has.
fn scalars(kind: u32, name: &[u8], value: &[u8]) -> bool {
    let expected = match kind {
        0x0a01_0000 => b"Image_UTC_Data".as_slice(),
        0x0aa1_0000 => b"MCC_Data",
        0x0cc1_0000 => b"Color_Display_P3",
        0x0cd2_0000 => b"Photo_HDR_Info",
        CAPTURE_MODE => CAPTURE_MODE_NAME,
        0x0d21_0000 => b"Camera_Scene_Info",
        0x0ce1_0000 => b"Gallery_DC_Data",
        0x0910_0000 => b"Front_Cam_Selfie_Info",
        0x09f0_0000 => b"Pro_Mode_Info",
        _ => return false,
    };
    name == expected
        && match kind {
            // A decimal camera scene number.
            0x0d21_0000 => {
                !value.is_empty() && value.len() <= 10 && value.iter().all(u8::is_ascii_digit)
            }
            // Ten decimal fields and two fixed-point values.
            0x0ce1_0000 => gallery_scalars(value),
            // Flags of the front camera and of the Pro mode, whose value is their own name.
            0x0910_0000 | 0x09f0_0000 => value == name,
            _ => true,
        }
}

/// The Gallery record's text: ten unsigned decimal fields, then two fixed-point values.
fn gallery_scalars(bytes: &[u8]) -> bool {
    const MAX_BYTES: usize = 192;
    if bytes.len() > MAX_BYTES {
        return false;
    }
    let digits =
        |part: &[u8]| !part.is_empty() && part.len() <= 16 && part.iter().all(u8::is_ascii_digit);
    let fixed = |part: &[u8]| {
        let mut pieces = part.split(|b| *b == b'.');
        matches!(
            (pieces.next(), pieces.next(), pieces.next()),
            (Some(a), Some(b), None) if digits(a) && digits(b)
        )
    };
    let mut parts = bytes.split(|b| *b == b';');
    let (Some(integers), Some(a), Some(b), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    let mut fields = integers.split(|b| *b == b',');
    fields.clone().count() == 10
        && fields.all(|part| part.len() <= 10 && digits(part))
        && fixed(a)
        && fixed(b)
}

/// Photo Mechanic's footer: a big-endian length and `cbipcbbl`, after IPTC record-2 entries of
/// one signed 32-bit value each, then zeros.
fn photo_mechanic(bytes: &[u8], start: usize) -> Result<(), StegoError> {
    const FOOTER: usize = 12;
    // IPTC marker, record, dataset, big-endian size, the value.
    const RECORD: usize = 9;
    let end = bytes
        .len()
        .checked_sub(FOOTER)
        .ok_or(StegoError::TrailingData)?;
    let length = number32(bytes, end, false)?;
    if length & 0x8000_0000 != 0 || start.checked_add(length as usize) != Some(end) {
        return Err(StegoError::TrailingData);
    }
    let mut at = start;
    let mut seen = 0_u32;
    while at < end && bytes[at] != 0 {
        let finish = at
            .checked_add(RECORD)
            .filter(|n| *n <= end)
            .ok_or(StegoError::TrailingData)?;
        let record = &bytes[at..finish];
        if record[0] != 0x1c || record[1] != 2 || record[3..5] != [0, 4] {
            return Err(StegoError::TrailingData);
        }
        let slot = match record[2] {
            209..=223 => record[2] - 209,
            236..=239 => 15 + record[2] - 236,
            _ => return Err(StegoError::TrailingData),
        };
        let flag = 1_u32 << slot;
        if seen & flag != 0 {
            return Err(StegoError::TrailingData);
        }
        seen |= flag;
        at = finish;
    }
    if bytes[at..end].iter().any(|byte| *byte != 0) {
        return Err(StegoError::TrailingData);
    }
    Ok(())
}

/// The Pixel camera's debug records, covering the whole tail in one of two forms: each a name
/// ending in `Debug`, a base-128 length and that many opaque bytes (`aecDebug`, `gatmDebug`,
/// `afDebug`, `awbDebug`), or, as the Pixel 3a writes them, exactly `aecDebug`, `afDebug` and
/// `awbDebug` in this order with no lengths, each payload running to the next name.
fn pixel_debug(tail: &[u8]) -> Result<(), StegoError> {
    const MAX_RECORDS: usize = 16;
    const MAX_NAME: usize = 24;
    const NAME_END: &[u8] = b"Debug";
    let mut at = 0;
    let mut records = 0;
    let lengths = loop {
        if at == tail.len() {
            break records >= 3;
        }
        // The length after a name may start with the byte of a letter, so the name ends where
        // `Debug` does and not where the letters do.
        let letters = tail[at..]
            .iter()
            .take(MAX_NAME)
            .take_while(|b| b.is_ascii_alphabetic())
            .count();
        let name = tail[at..at + letters]
            .windows(NAME_END.len())
            .position(|w| w == NAME_END);
        let Some(name) = name.filter(|_| records < MAX_RECORDS) else {
            break false;
        };
        at += name + NAME_END.len();
        let Ok(length) = varint(tail, &mut at) else {
            break false;
        };
        let Some(next) = at.checked_add(length).filter(|n| *n <= tail.len()) else {
            break false;
        };
        at = next;
        records += 1;
    };
    if lengths {
        return Ok(());
    }
    // The form without lengths: each name once, in order, each payload starting with the same
    // two bytes (`09 90` in every Pixel 3a file seen).
    let found = |name: &[u8]| -> Vec<usize> {
        tail.windows(name.len())
            .enumerate()
            .filter(|(_, w)| *w == name)
            .map(|(i, _)| i)
            .collect()
    };
    let (aec, af, awb) = (found(b"aecDebug"), found(b"afDebug"), found(b"awbDebug"));
    let payload = |at: usize, name: &[u8]| tail.get(at + name.len()..at + name.len() + 2);
    if aec == [0]
        && af.len() == 1
        && awb.len() == 1
        && af[0] < awb[0]
        && [
            payload(0, b"aecDebug"),
            payload(af[0], b"afDebug"),
            payload(awb[0], b"awbDebug"),
        ]
        .iter()
        .all(|start| *start == Some(&[0x09, 0x90][..]))
    {
        return Ok(());
    }
    Err(StegoError::TrailingData)
}

/// A canonical base-128 length of at most 64 bits.
fn varint(bytes: &[u8], at: &mut usize) -> Result<usize, StegoError> {
    let mut value = 0_u64;
    for index in 0..10 {
        let byte = *bytes.get(*at).ok_or(StegoError::TrailingData)?;
        *at += 1;
        if index == 9 && byte > 1 {
            return Err(StegoError::TrailingData);
        }
        value |= u64::from(byte & 127) << (index * 7);
        if byte & 128 == 0 {
            if index != 0 && byte == 0 {
                return Err(StegoError::TrailingData);
            }
            return usize::try_from(value).map_err(|_| StegoError::TrailingData);
        }
    }
    Err(StegoError::TrailingData)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_any(bytes: &[u8], start: usize) -> Result<Trailer, StegoError> {
        read(bytes, start, (None, None), false).map(|found| found.kind)
    }

    fn debug_records() -> Vec<u8> {
        let mut out = Vec::new();
        for name in [b"aecDebug".as_slice(), b"afDebug", b"awbDebug"] {
            out.extend_from_slice(name);
            out.extend_from_slice(&[1, 42]);
        }
        out
    }

    fn sef(records: &[(u32, &[u8], &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut entries = Vec::new();
        for &(kind, name, value) in records {
            let block = out.len();
            out.extend_from_slice(&kind.to_le_bytes());
            out.extend_from_slice(&(name.len() as u32).to_le_bytes());
            out.extend_from_slice(name);
            out.extend_from_slice(value);
            entries.push((kind, block, out.len() - block));
        }
        let directory = out.len();
        out.extend_from_slice(b"SEFH");
        out.extend_from_slice(&106_u32.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u32).to_le_bytes());
        for (kind, block, size) in entries {
            out.extend_from_slice(&kind.to_le_bytes());
            out.extend_from_slice(&((directory - block) as u32).to_le_bytes());
            out.extend_from_slice(&(size as u32).to_le_bytes());
        }
        let length = out.len() - directory;
        out.extend_from_slice(&(length as u32).to_le_bytes());
        out.extend_from_slice(b"SEFT");
        out
    }

    #[test]
    fn pixel_debug_lengths_cover_every_byte() {
        let records = debug_records();
        assert_eq!(read_any(&records, 0), Ok(Trailer::PixelDebug));
        for index in [8, 17, 27] {
            let mut bad = records.clone();
            bad[index] = 127;
            assert_eq!(read_any(&bad, 0), Err(StegoError::TrailingData));
        }
        let mut extra = records;
        extra.push(0);
        assert_eq!(read_any(&extra, 0), Err(StegoError::TrailingData));
        for bytes in [vec![0x80, 0], vec![0x80; 10], vec![0xff; 10]] {
            assert!(varint(&bytes, &mut 0).is_err());
        }
    }

    #[test]
    fn samsung_records_of_known_scalar_kinds_are_kept_and_others_kept_as_suspects() {
        let good = sef(&[
            (0x0a01_0000, b"Image_UTC_Data", b"1660424921000"),
            (0x0d21_0000, b"Camera_Scene_Info", b"12"),
        ]);
        assert_eq!(read_any(&good, 0), Ok(Trailer::Samsung));
        let selfie = sef(&[(
            0x0910_0000,
            b"Front_Cam_Selfie_Info",
            b"Front_Cam_Selfie_Info",
        )]);
        assert_eq!(read_any(&selfie, 0), Ok(Trailer::Samsung));
        let binary = sef(&[(0x0910_0000, b"Front_Cam_Selfie_Info", b"\x00\x01")]);
        assert_eq!(read_any(&binary, 0), Ok(Trailer::SamsungSuspect));
        // The Pro mode of a Galaxy S25 Ultra writes the same kind of flag.
        let pro = sef(&[(0x09f0_0000, b"Pro_Mode_Info", b"Pro_Mode_Info")]);
        assert_eq!(read_any(&pro, 0), Ok(Trailer::Samsung));
        // Any other value may be a digest: none, binary, the name with more, or other text.
        let digest = [b'a'; 64];
        for value in [
            &b""[..],
            b"\x00",
            b"Pro_Mode_Info\x00",
            b"Pro_Mode_Inf",
            &digest,
        ] {
            let other = sef(&[(0x09f0_0000, b"Pro_Mode_Info", value)]);
            assert_eq!(read_any(&other, 0), Ok(Trailer::SamsungSuspect));
        }
        let unknown = sef(&[(0x0b40_0000, b"Some_Other_Data", b"\x01\x02")]);
        assert_eq!(read_any(&unknown, 0), Ok(Trailer::SamsungSuspect));
        let scene = sef(&[(0x0d21_0000, b"Camera_Scene_Info", b"1x")]);
        assert_eq!(read_any(&scene, 0), Ok(Trailer::SamsungSuspect));
        // A gap before the first record is not accounted for: a broken trailer, kept as found.
        let mut gap = vec![0];
        gap.extend_from_slice(&good);
        assert_eq!(read_any(&gap, 0), Err(StegoError::TrailingData));
        assert!(gallery_scalars(b"1,2,3,4,5,6,7,8,9,10;1.5;0.25"));
        assert!(!gallery_scalars(b"1,2,3;1.5;0.25"));
    }

    #[test]
    fn the_expert_raw_mode_is_told_only_by_its_checked_values() {
        let s25: &[u8] = b"Galaxy S25 Ultra";
        let read_mode = |value: &[u8], model: Option<&[u8]>| {
            let bytes = sef(&[
                (0x0a01_0000, b"Image_UTC_Data", b"1761757475754"),
                (CAPTURE_MODE, CAPTURE_MODE_NAME, value),
            ]);
            read(&bytes, 0, (Some(b"samsung"), model), false)
        };
        let raw = Ok(Found {
            kind: Trailer::Samsung,
            raw: Some(RawReason::SamsungExpertRaw),
        });
        assert_eq!(read_mode(b"101", Some(s25)), raw);
        assert_eq!(
            read_mode(b"HIGHRES_EXPERT_RAW", Some(b"Galaxy S24 Ultra")),
            raw
        );
        assert_eq!(read_mode(b"HIGHRES_EXPERT_RAW", None), raw);
        let plain = Ok(Trailer::Samsung.into());
        let others: [(&[u8], Option<&[u8]>); 7] = [
            (b"1", Some(s25)),
            (b"2", Some(s25)),
            (b"101", Some(b"SM-S928B")),
            (b"101", None),
            (b"101\0", Some(s25)),
            (b"HIGHRES_EXPERT_RAW\0", Some(s25)),
            (b"EXPERT_RAW", Some(s25)),
        ];
        for (value, model) in others {
            assert_eq!(read_mode(value, model), plain, "{value:?} {model:?}");
        }
        // The value under another record's name or kind, or with a record cut short, is not it.
        let named = sef(&[(CAPTURE_MODE, b"Camera_Scene_Info", b"HIGHRES_EXPERT_RAW")]);
        let found = read(&named, 0, (None, Some(s25)), false).unwrap();
        assert_eq!((found.kind, found.raw), (Trailer::SamsungSuspect, None));
        let kind = sef(&[(0x0d21_0000, CAPTURE_MODE_NAME, b"101")]);
        assert_eq!(read(&kind, 0, (None, Some(s25)), false).unwrap().raw, None);
        let mut cut = sef(&[(CAPTURE_MODE, CAPTURE_MODE_NAME, b"101")]);
        cut.remove(10);
        assert_eq!(
            read(&cut, 0, (None, Some(s25)), false),
            Err(StegoError::TrailingData)
        );
    }

    #[test]
    fn photo_mechanic_soft_edits_are_scalars_padded_with_zeros() {
        let mut bytes = vec![0x1c, 2, 209, 0, 4, 0, 0, 0, 90, 0, 0, 0];
        let length = bytes.len() as u32;
        bytes.extend_from_slice(&length.to_be_bytes());
        bytes.extend_from_slice(b"cbipcbbl");
        assert_eq!(read_any(&bytes, 0), Ok(Trailer::PhotoMechanic));
        let mut twice = vec![0x1c, 2, 209, 0, 4, 0, 0, 0, 90];
        twice.extend_from_slice(&[0x1c, 2, 209, 0, 4, 0, 0, 0, 91]);
        let length = twice.len() as u32;
        twice.extend_from_slice(&length.to_be_bytes());
        twice.extend_from_slice(b"cbipcbbl");
        assert_eq!(read_any(&twice, 0), Err(StegoError::TrailingData));
    }

    #[test]
    fn huawei_traces_and_oneplus_buffers_are_known_by_their_framing() {
        let mut trace = vec![0_u8; 40];
        trace.extend_from_slice(b"hdrdsp log");
        let length = trace.len() as u32;
        trace.extend_from_slice(&length.to_le_bytes());
        trace.extend_from_slice(b"ctrace\0\0");
        assert_eq!(read_any(&trace, 0), Ok(Trailer::HuaweiTrace));
        let mut wrong = trace.clone();
        wrong[50] ^= 1;
        assert_eq!(read_any(&wrong, 0), Err(StegoError::TrailingData));
        let mut buffer = vec![0xD9, 0x7D, 0x7B, 0x7C];
        buffer.extend_from_slice(&[0; 64]);
        buffer.extend_from_slice(&[0xFF, 0xD9]);
        assert_eq!(
            read(&buffer, 0, (Some(b"OnePlus"), None), true),
            Ok(Trailer::OnePlusBuffer.into())
        );
        // Without Qualcomm's records, only the 8T's 256 KiB rest.
        assert_eq!(
            read(&buffer, 0, (Some(b"OnePlus"), None), false),
            Err(StegoError::TrailingData)
        );
        let mut rest = vec![0; 256 * 1024 - 2];
        rest.extend_from_slice(&[0xFF, 0xD9]);
        assert_eq!(
            read(&rest, 0, (Some(b"OnePlus"), None), false),
            Ok(Trailer::OnePlusBuffer.into())
        );
        // Another maker, or a whole image inside, is not a leftover buffer.
        assert_eq!(read_any(&buffer, 0), Err(StegoError::TrailingData));
        let mut image = buffer.clone();
        image.splice(4..4, [0xFF, 0xD8, 0xFF, 0xE0]);
        assert_eq!(
            read(&image, 0, (Some(b"OnePlus"), None), true),
            Err(StegoError::TrailingData)
        );
    }

    /// The first byte of a length may be the code of a letter: 65 is `A`, 97 is `a`.
    #[test]
    fn a_pixel_debug_length_that_looks_like_a_letter_is_no_part_of_the_name() {
        for length in [64_usize, 65, 66, 90, 91, 96, 97, 98, 122, 123, 127, 128] {
            let mut records = Vec::new();
            for name in [&b"aecDebug"[..], b"gatmDebug", b"afDebug", b"awbDebug"] {
                records.extend_from_slice(name);
                match u8::try_from(length).unwrap() {
                    low @ 0..128 => records.push(low),
                    high => records.extend([high, 1]),
                }
                records.extend(std::iter::repeat_n(7, length));
            }
            assert_eq!(read_any(&records, 0), Ok(Trailer::PixelDebug), "{length}");
            // A byte more or less, or another name, and nothing is known.
            let unknown = Err(StegoError::TrailingData);
            assert_eq!(read_any(&records[..records.len() - 1], 0), unknown);
            records.push(7);
            assert_eq!(read_any(&records, 0), unknown);
            records.pop();
            let at = records.len() - length - 9 - usize::from(length > 127);
            assert_eq!(&records[at..at + 8], b"awbDebug");
            records[at + 7] = b'h';
            assert_eq!(read_any(&records, 0), unknown);
        }
    }

    #[test]
    fn pixel_debug_records_with_a_fourth_name_or_without_lengths() {
        let mut records = Vec::new();
        for name in [
            b"aecDebug".as_slice(),
            b"gatmDebug",
            b"afDebug",
            b"awbDebug",
        ] {
            records.extend_from_slice(name);
            records.extend_from_slice(&[2, 7, 7]);
        }
        assert_eq!(read_any(&records, 0), Ok(Trailer::PixelDebug));
        // The Pixel 3a form: names in order, payloads from `09 90`, no lengths.
        let mut bare = Vec::new();
        for name in [b"aecDebug".as_slice(), b"afDebug", b"awbDebug"] {
            bare.extend_from_slice(name);
            bare.extend_from_slice(&[0x09, 0x90, 1, 2, 3, 0, 0]);
        }
        assert_eq!(read_any(&bare, 0), Ok(Trailer::PixelDebug));
        let mut twice = bare.clone();
        twice.extend_from_slice(b"afDebug");
        assert_eq!(read_any(&twice, 0), Err(StegoError::TrailingData));
    }

    #[test]
    fn unknown_trailers_are_refused() {
        assert_eq!(
            read_any(b"something else", 0),
            Err(StegoError::TrailingData)
        );
    }
}
