//! Any k of n photos (Krawczyk, "Secret sharing made short", CRYPTO 1993): the message is
//! encrypted once with a random key; the ciphertext is cut into n Reed–Solomon shards of which
//! any k rebuild it, so each photo carries about 1/k of it; the key is shared with Shamir's scheme
//! over the field of AES, so fewer than k photos say nothing about it. Both come from
//! reed-solomon-core, in its protected pages.

use crate::StegoError;
use crate::plain::Plain;
use crate::random::Random;
use chacha20poly1305::aead::inout::InOutBuf;
use chacha20poly1305::aead::{AeadInOut, KeyInit};
use chacha20poly1305::{Tag, XChaCha20Poly1305, XNonce};
use reed_solomon_core::{
    Buffer, Code, CodeError, Field, Plan, Redundancy, ShareCheck, ShareReport, Sharing,
};

const KEY_BYTES: usize = 32;
const NONCE_BYTES: usize = 24;
pub(crate) const TAG_BYTES: usize = 16;
const LENGTH_BYTES: usize = 4;
const AAD_LABEL: &[u8] = b"stego-core 1 threshold";
/// Bytes of a share of a 32-byte key: the share's number and the value.
const SHARE_BYTES: usize = 1 + KEY_BYTES;
/// Bytes a threshold payload adds to its shard: the threshold, the share's length, the share,
/// the nonce and the ciphertext's length.
pub(crate) const PAYLOAD_OVERHEAD: usize = 1 + 2 + SHARE_BYTES + NONCE_BYTES + LENGTH_BYTES;
/// Most photos of a threshold set: kept at 16 so that every choice of pieces can be tested.
pub const THRESHOLD_MAX: usize = 16;

/// Refuses a threshold `needed` that a set of `count` photos cannot have, before any work.
pub(crate) fn check_needed(needed: Option<u8>, count: usize) -> Result<(), StegoError> {
    match needed {
        Some(k) if k < 2 || usize::from(k) > count || count > THRESHOLD_MAX => {
            Err(StegoError::Threshold)
        }
        _ => Ok(()),
    }
}

/// Bytes of each shard of an encoded message of `length` bytes split for `needed` photos.
pub(crate) const fn shard_bytes(length: usize, needed: usize) -> usize {
    (length + TAG_BYTES).div_ceil(needed)
}

/// The payloads of a k-of-n set, photo `i` getting shard `i`: the threshold, the share's
/// length, the share, the nonce, the ciphertext's length and the shard. `set` binds the
/// ciphertext to its set.
pub(crate) fn split(
    encoded: &[u8],
    needed: u8,
    count: usize,
    set: &[u8],
    random: &mut dyn Random,
) -> Result<Vec<Plain>, StegoError> {
    let k = usize::from(needed);
    if k < 2 || k > count || count > THRESHOLD_MAX {
        return Err(StegoError::Threshold);
    }
    let sealed_length = encoded.len() + TAG_BYTES;
    let stated = u32::try_from(sealed_length).map_err(|_| StegoError::MessageLong)?;
    let mut key = Plain::zeros(KEY_BYTES)?;
    random.fill(&mut key)?;
    let mut nonce = [0; NONCE_BYTES];
    random.fill(&mut nonce)?;
    // The shares before the ciphertext, so that secrets take the lock limit first; randomness
    // is drawn in the same order either way.
    let shares = shares(&key, k, count, random)?;
    // The ciphertext lies in protected pages too, though it holds no secret, padded with zeros to
    // `k` pieces of one size: the data shards themselves, as `Code::split` would cut them, coded
    // in place rather than from a copy of its own.
    let code = code(k)?;
    let size = code
        .shard_len(sealed_length)
        .ok_or(StegoError::MessageLong)?;
    let mut sealed = Plain::zeros(size * k)?;
    let (body, rest) = sealed.split_at_mut(encoded.len());
    let buffers = InOutBuf::new(encoded, body).map_err(|_| StegoError::Crypto)?;
    let cipher = XChaCha20Poly1305::new_from_slice(&key).map_err(|_| StegoError::Crypto)?;
    let tag = cipher
        .encrypt_inout_detached(&XNonce::from(nonce), &aad(set), buffers)
        .map_err(|_| StegoError::Crypto)?;
    rest[..TAG_BYTES].copy_from_slice(&tag);
    let pieces: Vec<&[u8]> = sealed.chunks(size).collect();
    let shards = code
        .encode(&pieces, &photo_numbers(count)?)
        .map_err(code_error)?;
    drop(sealed);
    // Each shard is let go as soon as its payload holds it.
    shares
        .iter()
        .zip(shards)
        .zip(1_u8..)
        .map(|((share, shard), number)| {
            let share_length = (SHARE_BYTES as u16).to_be_bytes();
            let sealed_length = stated.to_be_bytes();
            Plain::gathered(&[
                &[needed],
                &share_length,
                &[number],
                share,
                &nonce,
                &sealed_length,
                &shard,
            ])
        })
        .collect()
}

/// The code of a set of threshold `k`: the shards are bytes, elements of GF(256).
fn code(k: usize) -> Result<Code, StegoError> {
    Code::new(Field::Gf256, k).map_err(|_| StegoError::Threshold)
}

/// The sharing of a set's key: Shamir's scheme over the field of AES (GF(2^8), polynomial 0x11B),
/// shares without a digest of the key, as the sets written before with vsss-rs, which still open.
pub(crate) fn sharing(k: usize) -> Result<Sharing, StegoError> {
    let field = Field::binary(8, Some(0x11B)).map_err(|_| StegoError::Threshold)?;
    Sharing::new(field, k, ShareCheck::None).map_err(|_| StegoError::Threshold)
}

/// The numbers `0..count` of a set's photos, as the code numbers its shards.
fn photo_numbers(count: usize) -> Result<Vec<u16>, StegoError> {
    (0..count)
        .map(|number| u16::try_from(number).map_err(|_| StegoError::Threshold))
        .collect()
}

/// What a refusal of reed-solomon-core means here: no memory, pages the strict mode refused, or
/// a shape this crate never asks for.
fn code_error(error: CodeError) -> StegoError {
    match error {
        CodeError::Memory => StegoError::Memory,
        CodeError::Unprotected => {
            crate::protect::strict_refused().map_or(StegoError::Memory, StegoError::NotGuaranteed)
        }
        _ => StegoError::Threshold,
    }
}

/// The shards of a set's photos as the code takes them: each under its photo's number.
fn numbered<'a>(parts: &[(usize, &'a [u8], &'a [u8])]) -> Option<Vec<(u16, &'a [u8])>> {
    parts
        .iter()
        .map(|&(i, _, shard)| Some((u16::try_from(i).ok()?, shard)))
        .collect()
}

/// The key shares of a set's photos as the sharing takes them: each under its number, its value
/// after the number byte.
fn numbered_shares<'a>(parts: &[(usize, &'a [u8], &'a [u8])]) -> Vec<(u16, &'a [u8])> {
    parts
        .iter()
        .map(|&(_, share, _)| (u16::from(share[0]), &share[1..]))
        .collect()
}

/// One share of `key` per photo, any `k` of which restore it; photo `i` gets the share numbered
/// `i + 1`, its value per key byte. The random bytes go straight from the host's generator into
/// a protected buffer of reed-solomon-core, wiped after.
fn shares(
    key: &[u8],
    k: usize,
    count: usize,
    random: &mut dyn Random,
) -> Result<Vec<Buffer>, StegoError> {
    let numbers: Vec<u16> = photo_numbers(count)?.iter().map(|n| n + 1).collect();
    // Until the generator has filled the random bytes the shares are refused: shares made from
    // none would give the key away with a single photo.
    let mut drawn = Err(StegoError::Random);
    let shares = sharing(k)?
        .share(key, |bytes| drawn = random.fill(bytes), &numbers)
        .map_err(code_error)?;
    // Shares made from no randomness are dropped, wiped, before anyone sees them.
    drawn?;
    Ok(shares)
}

/// A payload's fields.
struct Fields<'a> {
    needed: u8,
    share: &'a [u8],
    nonce: &'a [u8],
    sealed_length: usize,
    shard: &'a [u8],
}

/// The fields of the payload of photo `index`, each held to what this version writes: a
/// threshold from 2 to [`THRESHOLD_MAX`], a share of a 32-byte key that carries this photo's
/// number (`index + 1`: shares are numbered from 1, the point 0 being the key), a ciphertext long
/// enough for its tag
/// and a shard of exactly the length that ciphertext gives. `None` for anything else.
fn fields(index: usize, payload: &[u8]) -> Option<Fields<'_>> {
    let needed = *payload.first()?;
    let k = usize::from(needed);
    if !(2..=THRESHOLD_MAX).contains(&k) {
        return None;
    }
    let share_length = usize::from(u16::from_be_bytes([*payload.get(1)?, *payload.get(2)?]));
    if share_length != SHARE_BYTES {
        return None;
    }
    let share = payload.get(3..3 + SHARE_BYTES)?;
    if usize::from(share[0]) != index + 1 {
        return None;
    }
    let at = 3 + SHARE_BYTES;
    let nonce = payload.get(at..at + NONCE_BYTES)?;
    let at = at + NONCE_BYTES;
    let length: [u8; LENGTH_BYTES] = payload.get(at..at + LENGTH_BYTES)?.try_into().ok()?;
    let sealed_length = usize::try_from(u32::from_be_bytes(length)).ok()?;
    let shard = payload.get(at + LENGTH_BYTES..)?;
    if sealed_length < TAG_BYTES || shard.len() != sealed_length.div_ceil(k) {
        return None;
    }
    Some(Fields {
        needed,
        share,
        nonce,
        sealed_length,
        shard,
    })
}

/// What the payloads of one set say before any piece is used.
pub(crate) enum Form {
    /// A payload is not in the form this version writes.
    Malformed,
    /// The payloads name different thresholds, nonces or ciphertext lengths: they are not parts
    /// of one message.
    Inconsistent,
    /// Every payload is well formed and they agree: the set needs this many photos.
    Agreed {
        /// Photos needed to read the set.
        needed: usize,
    },
}

/// Checks `(photo number, payload)` pairs of one set without opening anything.
pub(crate) fn form(payloads: &[(usize, &[u8])]) -> Form {
    match parse(payloads) {
        Ok(parsed) => Form::Agreed {
            needed: usize::from(parsed.needed),
        },
        Err(Flaw::Malformed) => Form::Malformed,
        Err(Flaw::Inconsistent) => Form::Inconsistent,
    }
}

/// Why payloads cannot be parts of one set.
enum Flaw {
    Malformed,
    Inconsistent,
}

/// The payloads of one set, all well formed and in agreement.
struct Parsed<'a> {
    needed: u8,
    nonce: &'a [u8],
    sealed_length: usize,
    /// Per photo: its number, its share and its shard.
    parts: Vec<(usize, &'a [u8], &'a [u8])>,
}

fn parse<'a>(payloads: &[(usize, &'a [u8])]) -> Result<Parsed<'a>, Flaw> {
    let all: Vec<(usize, Fields<'a>)> = payloads
        .iter()
        .map(|&(i, p)| fields(i, p).map(|f| (i, f)))
        .collect::<Option<_>>()
        .ok_or(Flaw::Malformed)?;
    let (_, first) = all.first().ok_or(Flaw::Malformed)?;
    let (needed, nonce, sealed_length) = (first.needed, first.nonce, first.sealed_length);
    if all
        .iter()
        .any(|(_, f)| (f.needed, f.nonce, f.sealed_length) != (needed, nonce, sealed_length))
    {
        return Err(Flaw::Inconsistent);
    }
    Ok(Parsed {
        needed,
        nonce,
        sealed_length,
        parts: all.iter().map(|(i, f)| (*i, f.share, f.shard)).collect(),
    })
}

/// What the parts of a k-of-n set give.
pub(crate) enum Joined {
    /// The encoded message.
    Message(Plain),
    /// A payload is not in the form this version writes.
    Malformed,
    /// The parts are not of one message: their fields differ, or more than k pieces or key
    /// shares were given and they do not all belong together. `wrong` names the photos, by their
    /// numbers, whose pieces or shares disagree with the others, where the spare ones tell: two
    /// spares for each wrong one; empty where they do not.
    Inconsistent {
        /// The numbers of the photos that disagree.
        wrong: Vec<usize>,
    },
    /// The parts agree in form but do not rebuild a ciphertext that opens. With exactly k parts
    /// nothing but the final tag can tell: the pieces have no spare to check each other.
    Unreadable,
    /// The system gave no memory for the pieces.
    Memory,
}

/// Restores the encoded message from `(photo number, payload)` pairs of one set. How many
/// photos were issued is not needed, so a set that was given more photos later reads the same.
/// The message is taken as genuine only because its tag opens under the key the shares give;
/// the agreement of the pieces alone proves nothing.
pub(crate) fn join(payloads: &[(usize, &[u8])], set: &[u8]) -> Joined {
    match parse(payloads) {
        Ok(parsed) => open(&parsed, set).unwrap_or(Joined::Unreadable),
        Err(Flaw::Malformed) => Joined::Malformed,
        Err(Flaw::Inconsistent) => Joined::Inconsistent { wrong: Vec::new() },
    }
}

fn open(parsed: &Parsed<'_>, set: &[u8]) -> Option<Joined> {
    let k = usize::from(parsed.needed);
    let pieces = numbered(&parsed.parts)?;
    let shares = numbered_shares(&parsed.parts);
    let (code, sharing) = (code(k).ok()?, sharing(k).ok()?);
    // Every piece and key share beyond k must agree with the others, or the set is mixed. With
    // exactly k there is nothing to compare them with.
    match disagreeing(&code, &sharing, parsed) {
        Ok(None) => {}
        Ok(Some(wrong)) => return Some(Joined::Inconsistent { wrong }),
        Err(StegoError::Memory) => return Some(Joined::Memory),
        Err(_) => return None,
    }
    // The pages of the message come before the shards', so that the lock limit goes to them
    // first. The ciphertext is gathered into them and opened in place.
    let Ok(mut plain) = Plain::zeros(parsed.sealed_length) else {
        return Some(Joined::Memory);
    };
    let data = match code.join(&pieces, parsed.sealed_length) {
        Ok(data) => data,
        Err(CodeError::Memory) => return Some(Joined::Memory),
        Err(_) => return None,
    };
    // reed-solomon-core gives back the length asked for; any other would not be a set's.
    if data.as_slice().len() != plain.len() {
        return None;
    }
    plain.copy_from_slice(data.as_slice());
    drop(data);
    let body_length = plain.len().checked_sub(TAG_BYTES)?;
    let tag = Tag::try_from(&plain[body_length..]).ok()?;
    plain.truncate(body_length);
    let nonce = XNonce::try_from(parsed.nonce).ok()?;
    // The key is the shares' secret, in protected pages.
    let key = match sharing.secret(&shares) {
        Ok(key) => key,
        Err(CodeError::Memory) => return Some(Joined::Memory),
        Err(_) => return None,
    };
    let cipher = XChaCha20Poly1305::new_from_slice(key.as_slice()).ok()?;
    cipher
        .decrypt_inout_detached(&nonce, &aad(set), plain.as_mut_slice().into(), &tag)
        .ok()?;
    Some(Joined::Message(plain))
}

/// Whether the pieces and key shares of a set beyond its first k agree with those k: `None`
/// where they do, or where exactly k leave nothing to compare, else the numbers of the photos
/// whose piece or share the spare ones show wrong, which may be none where they do not tell.
fn disagreeing(
    code: &Code,
    sharing: &Sharing,
    parsed: &Parsed<'_>,
) -> Result<Option<Vec<usize>>, StegoError> {
    let pieces = numbered(&parsed.parts).ok_or(StegoError::Threshold)?;
    let shares = numbered_shares(&parsed.parts);
    let pieces_differ = code.redundancy(&pieces).map_err(code_error)? == Redundancy::Differs;
    let report = sharing.report(&shares).map_err(code_error)?;
    if !pieces_differ && matches!(report, ShareReport::Agree | ShareReport::Unchecked) {
        return Ok(None);
    }
    let mut places = match report {
        ShareReport::Wrong(places) => places,
        _ => Vec::new(),
    };
    if pieces_differ && let Plan::Changes(changes) = code.plan(&pieces, &[]).map_err(code_error)? {
        places.extend(changes.iter().map(|change| change.shard));
    }
    let mut wrong: Vec<usize> = places.iter().map(|&place| parsed.parts[place].0).collect();
    wrong.sort_unstable();
    wrong.dedup();
    Ok(Some(wrong))
}

/// Why a set cannot be given the photo asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    /// A payload is not in the form this version writes.
    Malformed,
    /// The payloads are not parts of one message: their fields differ, or a piece or a key
    /// share beyond the first k does not lie with those k.
    Inconsistent,
    /// Fewer payloads than the set needs.
    TooFew,
    /// The number is not one a photo of a set can have.
    Number,
    /// The system gave no memory for the piece.
    Memory,
}

/// The payload of photo `index` of a set: its ciphertext piece, made from any k pieces, and its key
/// share. Nothing is re-encrypted, so the same number always gets the same bytes. The caller must
/// open the set first; payloads are not checked here.
pub(crate) fn issue(payloads: &[(usize, &[u8])], index: usize) -> Result<Plain, Refused> {
    let parsed = parse(payloads).map_err(|flaw| match flaw {
        Flaw::Malformed => Refused::Malformed,
        Flaw::Inconsistent => Refused::Inconsistent,
    })?;
    let k = usize::from(parsed.needed);
    if parsed.parts.len() < k {
        return Err(Refused::TooFew);
    }
    // A set has at most `THRESHOLD_MAX` numbers, so the share's number fits its byte.
    let number = u8::try_from(index + 1)
        .ok()
        .filter(|_| index < THRESHOLD_MAX)
        .ok_or(Refused::Number)?;
    let pieces = numbered(&parsed.parts).ok_or(Refused::Malformed)?;
    let (code, sharing) = (
        code(k).map_err(|_| Refused::Malformed)?,
        sharing(k).map_err(|_| Refused::Malformed)?,
    );
    // Every piece and key share beyond the first k must lie with those k. Opening the message
    // shows only that the first k open it, which does not prove it of the others.
    match disagreeing(&code, &sharing, &parsed) {
        Ok(None) => {}
        Ok(Some(_)) => return Err(Refused::Inconsistent),
        Err(StegoError::Memory) => return Err(Refused::Memory),
        Err(_) => return Err(Refused::Inconsistent),
    }
    if let Some(&(_, payload)) = payloads.iter().find(|&&(i, _)| i == index) {
        return Plain::gathered(&[payload]).map_err(|_| Refused::Memory);
    }
    let refused = |error| match error {
        CodeError::Memory => Refused::Memory,
        _ => Refused::Inconsistent,
    };
    let target = u16::try_from(index).map_err(|_| Refused::Number)?;
    let shard = code
        .rebuild(&pieces, &[target])
        .map_err(refused)?
        .pop()
        .ok_or(Refused::Inconsistent)?;
    let share = sharing
        .more_shares(&numbered_shares(&parsed.parts), &[u16::from(number)])
        .map_err(refused)?
        .pop()
        .ok_or(Refused::Inconsistent)?;
    let length = u32::try_from(parsed.sealed_length).map_err(|_| Refused::Malformed)?;
    let (share_length, length) = ((SHARE_BYTES as u16).to_be_bytes(), length.to_be_bytes());
    Plain::gathered(&[
        &[parsed.needed],
        &share_length,
        &[number],
        &share,
        parsed.nonce,
        &length,
        &shard,
    ])
    .map_err(|_| Refused::Memory)
}

fn aad(set: &[u8]) -> Vec<u8> {
    [AAD_LABEL, set].concat()
}

#[cfg(test)]
mod tests {
    /// Bytes of every length up to `most` from a SplitMix64 stream, `count` of them.
    fn noise(count: usize, most: usize) -> Vec<Vec<u8>> {
        let mut state = 0x1234_5678_9abc_def0_u64;
        let mut next = move || {
            state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        };
        (0..count)
            .map(|_| {
                let length = (next() % (most as u64 + 1)) as usize;
                (0..length).map(|_| next() as u8).collect()
            })
            .collect()
    }

    #[test]
    fn any_payloads_are_judged_without_a_fault() {
        let pieces = noise(3_000, 160);
        for set in pieces.chunks(3) {
            let payloads: Vec<(usize, &[u8])> = set
                .iter()
                .enumerate()
                .map(|(i, p)| (i + 1, p.as_slice()))
                .collect();
            let _ = form(&payloads);
            let _ = join(&payloads, b"set");
        }
    }

    use super::*;
    use crate::record::tests::Counter;

    const MESSAGE: &[u8] = b"abandon ability able about above absent absorb abstract";

    fn pairs<'a>(parts: &'a [Plain], pick: &[usize]) -> Vec<(usize, &'a [u8])> {
        pick.iter().map(|&i| (i, parts[i].as_slice())).collect()
    }

    /// For every shape of a set, any k shares give the key and k − 1 do not; a host whose
    /// generator fails gets its error and no shares. That the field is the one the sets written
    /// with vsss-rs use is the self-test's, on shares computed by hand.
    #[test]
    fn any_k_shares_give_the_key() {
        for count in 2..=THRESHOLD_MAX {
            for k in 2..=count {
                let key: Vec<u8> = (0..KEY_BYTES as u8)
                    .map(|b| b.wrapping_mul(29) ^ k as u8)
                    .collect();
                let mut random = Counter((count * 17 + k) as u8);
                let made = shares(&key, k, count, &mut random).unwrap();
                let numbered: Vec<(u16, &[u8])> =
                    (1_u16..).zip(made.iter().map(Buffer::as_slice)).collect();
                let sharing = sharing(k).unwrap();
                let last = &numbered[count - k..];
                assert_eq!(
                    sharing.secret(last).unwrap().as_slice(),
                    key,
                    "{k} of {count}"
                );
                assert!(sharing.secret(&last[1..]).is_err(), "{k} of {count}");
            }
        }
        struct Broken;
        impl Random for Broken {
            fn fill(&mut self, _: &mut [u8]) -> Result<(), StegoError> {
                Err(StegoError::Random)
            }
        }
        assert_eq!(
            shares(&[1; KEY_BYTES], 2, 3, &mut Broken).err(),
            Some(StegoError::Random)
        );
    }

    /// The payloads of a set written before reed-solomon-core shared the key: the same key, nonce
    /// and shards, the shares made by the earlier algorithm (vsss-rs 6: per key byte, coefficients
    /// the low byte of a ChaCha20 generator's 32-bit words, seeded with the host's next 32 bytes),
    /// the photos given later made by this version. They are the bytes the earlier version pinned,
    /// so only the shares changed, and such a set opens.
    #[test]
    fn sets_written_with_the_earlier_shares_open_and_grow_as_before() {
        use chacha20::ChaCha20Rng;
        use chacha20::rand_core::{Rng, SeedableRng};
        use sha2::{Digest, Sha256};
        /// Multiplication in the field of AES.
        fn times(mut a: u8, mut b: u8) -> u8 {
            let mut product = 0;
            while b != 0 {
                if b & 1 != 0 {
                    product ^= a;
                }
                a = (a << 1) ^ if a & 0x80 != 0 { 0x1b } else { 0 };
                b >>= 1;
            }
            product
        }
        // Threshold, photos, the photos a later one is made from, the later ones, the length of
        // all payloads and the SHA-256 the earlier version pinned.
        type Shape = (
            u8,
            usize,
            &'static [usize],
            &'static [usize],
            usize,
            &'static str,
        );
        let shapes: [Shape; 5] = [
            (
                3,
                5,
                &[4, 0, 2],
                &[5, 6],
                616,
                "5015f781164d9bc8e8f34746448e76f7caf18e7fdac3756ce6c57e81ad5d80e9",
            ),
            (
                2,
                2,
                &[1, 0],
                &[15],
                300,
                "474aab31e288209cbed5ad1b92ec607f725a06ce4a4e73788c1e0d6ebf048db6",
            ),
            (
                2,
                16,
                &[],
                &[],
                1600,
                "3a1924a5132319a0754a733c24f6cfa44027460c5b838e635995d4fff3c23c92",
            ),
            (
                16,
                16,
                &[],
                &[],
                1104,
                "98087a18e3c4a3879e588aa7876c98474a00ea50f0482ecb611abbe7005325dd",
            ),
            (
                7,
                11,
                &[10, 3, 5, 0, 9, 1, 2],
                &[14],
                900,
                "2300db5def3eb973da0fedb6608a47572f8bed8cd8a8a5b9651e762d9d82e2be",
            ),
        ];
        for (needed, count, from, later, length, pinned) in shapes {
            let set = [7; 16];
            let mut parts = split(MESSAGE, needed, count, &set, &mut Counter(9)).unwrap();
            // The earlier shares from the same stream: the key, the nonce, then the seed.
            let mut stream = Counter(9);
            let (mut key, mut nonce, mut seed) = ([0; KEY_BYTES], [0; NONCE_BYTES], [0; KEY_BYTES]);
            for bytes in [&mut key[..], &mut nonce[..], &mut seed[..]] {
                stream.fill(bytes).unwrap();
            }
            let mut generator = ChaCha20Rng::from_seed(seed);
            let mut coefficients = vec![0_u8; usize::from(needed)];
            for (place, &byte) in key.iter().enumerate() {
                coefficients[0] = byte;
                for coefficient in &mut coefficients[1..] {
                    *coefficient = generator.next_u32() as u8;
                }
                for (part, x) in parts.iter_mut().zip(1_u8..) {
                    let value = coefficients
                        .iter()
                        .rev()
                        .fold(0, |sum, &c| times(sum, x) ^ c);
                    part[SHARE.start + 1 + place] = value;
                }
            }
            let mut all: Vec<u8> = parts.iter().flat_map(|part| part.iter().copied()).collect();
            for &index in later {
                all.extend_from_slice(&issue(&pairs(&parts, from), index).unwrap());
            }
            let digest: String = Sha256::digest(&all)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            assert_eq!(
                (all.len(), digest.as_str()),
                (length, pinned),
                "{needed} of {count}"
            );
            let first: Vec<usize> = (0..usize::from(needed)).rev().collect();
            let Joined::Message(joined) = join(&pairs(&parts, &first), &set) else {
                panic!("{needed} of {count} did not open");
            };
            assert_eq!(&joined[..], MESSAGE);
        }
    }

    /// The payloads of a set are bytes of the record format. For five shapes, the smallest and
    /// largest included, the payloads of a set and those it is given later from the photos named
    /// are pinned as this crate writes them since reed-solomon-core 0.4.0 shares the key, from the
    /// random bytes the shares take: their length and SHA-256, in order. The shards are the bytes
    /// written before; the shares differ, as the random bytes go to other places of the scheme.
    #[test]
    fn the_payloads_of_a_set_are_the_pinned_bytes() {
        use sha2::{Digest, Sha256};
        // Threshold, photos, the photos a later one is made from, the later ones, the length of
        // all payloads and their SHA-256.
        type Shape = (
            u8,
            usize,
            &'static [usize],
            &'static [usize],
            usize,
            &'static str,
        );
        let shapes: [Shape; 5] = [
            (
                3,
                5,
                &[4, 0, 2],
                &[5, 6],
                616,
                "e25bea51cd79d9bced5e20275a8ae7d6dc1cd3605e16c1323f08d8bd0e1115cf",
            ),
            (
                2,
                2,
                &[1, 0],
                &[15],
                300,
                "6e03ada8181c5c48939a975148667a657c1f7f0f02fe0fc417ba55fbad72655d",
            ),
            (
                2,
                16,
                &[],
                &[],
                1600,
                "0cafcc8ec9dd52222df940ec63d93e932547f84eb0e6e8f232954e6d87b89c9d",
            ),
            (
                16,
                16,
                &[],
                &[],
                1104,
                "0ed486a07552a45ad26637ef6e5e3cbd7bd0afc5c5a8775ccd8ed2b3e9daaa3a",
            ),
            (
                7,
                11,
                &[10, 3, 5, 0, 9, 1, 2],
                &[14],
                900,
                "1bbdd652449089a99d3b8eb6483c4936c12db981a0c592d4538459b863da1d3d",
            ),
        ];
        let written: Vec<(usize, String)> = shapes
            .iter()
            .map(|&(needed, count, from, later, _, _)| {
                let parts = split(MESSAGE, needed, count, &[7; 16], &mut Counter(9)).unwrap();
                let mut all: Vec<u8> = parts.iter().flat_map(|part| part.iter().copied()).collect();
                for &index in later {
                    all.extend_from_slice(&issue(&pairs(&parts, from), index).unwrap());
                }
                let digest = Sha256::digest(&all)
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect();
                (all.len(), digest)
            })
            .collect();
        let pinned: Vec<(usize, String)> = shapes
            .iter()
            .map(|&(.., length, digest)| (length, digest.to_owned()))
            .collect();
        assert_eq!(written, pinned);
    }

    #[test]
    fn any_two_of_three_restore_and_each_carries_half() {
        let set = [5; 16];
        let parts = split(MESSAGE, 2, 3, &set, &mut Counter(3)).unwrap();
        assert_eq!(
            parts[0].len(),
            PAYLOAD_OVERHEAD + shard_bytes(MESSAGE.len(), 2)
        );
        for pick in [[0, 1], [0, 2], [2, 1]] {
            let Joined::Message(joined) = join(&pairs(&parts, &pick), &set) else {
                panic!("{pick:?} did not join");
            };
            assert_eq!(&joined[..], MESSAGE);
        }
        assert!(matches!(
            join(&pairs(&parts, &[1]), &set),
            Joined::Unreadable
        ));
        assert!(matches!(
            join(&pairs(&parts, &[0, 1]), &[6; 16]),
            Joined::Unreadable
        ));
    }

    #[test]
    fn three_of_five_need_three() {
        let set = [7; 16];
        let parts = split(MESSAGE, 3, 5, &set, &mut Counter(9)).unwrap();
        let Joined::Message(joined) = join(&pairs(&parts, &[4, 1, 3]), &set) else {
            panic!("three of five did not join");
        };
        assert_eq!(&joined[..], MESSAGE);
        assert!(matches!(
            join(&pairs(&parts, &[4, 1]), &set),
            Joined::Unreadable
        ));
        let mut forged = parts[2].to_vec();
        if let Some(last) = forged.last_mut() {
            *last ^= 1;
        }
        let mixed = [
            (4, parts[4].as_slice()),
            (1, parts[1].as_slice()),
            (3, parts[3].as_slice()),
            (2, forged.as_slice()),
        ];
        // One spare piece tells that they differ, not which.
        assert!(matches!(
            join(&mixed, &set),
            Joined::Inconsistent { wrong } if wrong.is_empty()
        ));
        // Two spare pieces name the wrong one, wherever it lies; so do two spare key shares.
        let mut all = mixed.to_vec();
        all.push((0, parts[0].as_slice()));
        assert!(matches!(
            join(&all, &set),
            Joined::Inconsistent { wrong } if wrong == [2]
        ));
        let mut share = parts[1].to_vec();
        share[SHARE.start + 5] ^= 1;
        let shares = [
            (0, parts[0].as_slice()),
            (1, share.as_slice()),
            (2, parts[2].as_slice()),
            (3, parts[3].as_slice()),
            (4, parts[4].as_slice()),
        ];
        assert!(matches!(
            join(&shares, &set),
            Joined::Inconsistent { wrong } if wrong == [1]
        ));
    }

    /// Where a payload keeps its share and its nonce.
    const SHARE: std::ops::Range<usize> = 3..3 + SHARE_BYTES;
    const NONCE: std::ops::Range<usize> = 3 + SHARE_BYTES..3 + SHARE_BYTES + NONCE_BYTES;

    #[test]
    fn a_share_under_another_photos_number_is_refused() {
        let set = [8; 16];
        let parts = split(MESSAGE, 2, 3, &set, &mut Counter(11)).unwrap();
        // Photos 0 and 1 with each other's whole shares: the same two points and so the same key,
        // which the tag alone would accept.
        let mut first = parts[0].to_vec();
        let mut second = parts[1].to_vec();
        first[SHARE].copy_from_slice(&parts[1][SHARE]);
        second[SHARE].copy_from_slice(&parts[0][SHARE]);
        let swapped = [(0, first.as_slice()), (1, second.as_slice())];
        assert!(matches!(form(&swapped), Form::Malformed));
        assert!(matches!(join(&swapped, &set), Joined::Malformed));
    }

    #[test]
    fn parts_of_two_messages_under_one_set_number_do_not_join() {
        let set = [9; 16];
        let one = split(MESSAGE, 2, 3, &set, &mut Counter(12)).unwrap();
        let other = split(MESSAGE, 2, 3, &set, &mut Counter(13)).unwrap();
        // Exactly k parts, one of each message: their nonces differ, so they are told apart
        // before any piece is used.
        let mixed = [(0, one[0].as_slice()), (1, other[1].as_slice())];
        assert!(matches!(form(&mixed), Form::Inconsistent));
        assert!(matches!(join(&mixed, &set), Joined::Inconsistent { .. }));
        // With the nonce copied over, the fields agree and only the tag can tell.
        let mut forged = other[1].to_vec();
        forged[NONCE].copy_from_slice(&one[1][NONCE]);
        let mixed = [(0, one[0].as_slice()), (1, forged.as_slice())];
        assert!(matches!(form(&mixed), Form::Agreed { needed: 2 }));
        assert!(matches!(join(&mixed, &set), Joined::Unreadable));
    }

    #[test]
    fn payloads_this_version_does_not_write_are_malformed() {
        let set = [10; 16];
        let parts = split(MESSAGE, 2, 3, &set, &mut Counter(14)).unwrap();
        let malformed = |change: &dyn Fn(&mut Vec<u8>)| {
            let mut payload = parts[0].to_vec();
            change(&mut payload);
            let pair = [(0, payload.as_slice()), (1, parts[1].as_slice())];
            matches!(form(&pair), Form::Malformed) && matches!(join(&pair, &set), Joined::Malformed)
        };
        // A threshold of 1, or above the most photos of a set.
        assert!(malformed(&|p| p[0] = 1));
        assert!(malformed(&|p| p[0] = 17));
        // A share of another length: the drafts that shared the key with SSKR wrote 37 bytes.
        assert!(malformed(&|p| {
            p[2] = 37;
            p.splice(3..3, [0; 4]);
        }));
        // A shard one byte short or long for its ciphertext.
        assert!(malformed(&|p| {
            p.pop();
        }));
        assert!(malformed(&|p| p.push(0)));
        // A ciphertext too short to hold its tag.
        let length = NONCE.end..NONCE.end + LENGTH_BYTES;
        assert!(malformed(
            &|p| p[length.clone()].copy_from_slice(&15_u32.to_be_bytes())
        ));
        // Unchanged, the same payloads agree.
        assert!(matches!(
            form(&pairs(&parts, &[0, 1])),
            Form::Agreed { needed: 2 }
        ));
    }

    #[test]
    fn a_set_of_three_of_five_grows_to_seven() {
        let set = [11; 16];
        let mut parts = split(MESSAGE, 3, 5, &set, &mut Counter(15)).unwrap();
        // Photo 5 from the first three photos; photo 6 from three others, the new one among them.
        let fifth = issue(&pairs(&parts, &[0, 1, 2]), 5).unwrap();
        parts.push(fifth);
        let sixth = issue(&pairs(&parts, &[5, 3, 1]), 6).unwrap();
        parts.push(sixth);
        // Every three of the seven open the message and no two do.
        for a in 0..7 {
            for b in a + 1..7 {
                assert!(matches!(
                    join(&pairs(&parts, &[a, b]), &set),
                    Joined::Unreadable
                ));
                for c in b + 1..7 {
                    let Joined::Message(joined) = join(&pairs(&parts, &[c, a, b]), &set) else {
                        panic!("{a} {b} {c} did not join");
                    };
                    assert_eq!(&joined[..], MESSAGE);
                }
            }
        }
        // All seven together agree, pieces and shares.
        assert!(matches!(
            join(&pairs(&parts, &[0, 1, 2, 3, 4, 5, 6]), &set),
            Joined::Message(_)
        ));
        assert!(issue(&pairs(&parts, &[6, 5, 4, 3, 2, 1, 0]), 7).is_ok());
    }

    #[test]
    fn the_payload_of_a_number_depends_on_the_set_alone() {
        let set = [12; 16];
        let parts = split(MESSAGE, 3, 5, &set, &mut Counter(16)).unwrap();
        // A lost photo made again from the other four: the bytes it had.
        assert_eq!(issue(&pairs(&parts, &[4, 0, 3, 1]), 2).unwrap(), parts[2]);
        // Two additions made apart, from different photos, give one and the same payload.
        assert_eq!(
            issue(&pairs(&parts, &[0, 1, 2]), 5).unwrap(),
            issue(&pairs(&parts, &[4, 3, 2]), 5).unwrap()
        );
        // A number that is among the payloads is given back as it is.
        assert_eq!(issue(&pairs(&parts, &[0, 1, 2]), 1).unwrap(), parts[1]);
    }

    #[test]
    fn a_set_gets_no_photo_from_parts_that_do_not_belong_together() {
        let set = [13; 16];
        let parts = split(MESSAGE, 3, 5, &set, &mut Counter(17)).unwrap();
        assert_eq!(issue(&pairs(&parts, &[0, 1]), 5), Err(Refused::TooFew));
        assert_eq!(issue(&pairs(&parts, &[0, 1, 2]), 16), Err(Refused::Number));
        // A fourth photo whose key share was changed in one byte: the pieces still agree and
        // the first three alone would open the message, but the share is off its polynomial.
        let mut forged = parts[3].to_vec();
        forged[SHARE.start + 9] ^= 1;
        let given = [
            (0, parts[0].as_slice()),
            (1, parts[1].as_slice()),
            (2, parts[2].as_slice()),
            (3, forged.as_slice()),
        ];
        assert_eq!(issue(&given, 5), Err(Refused::Inconsistent));
        // The same with a changed piece.
        let mut forged = parts[3].to_vec();
        if let Some(last) = forged.last_mut() {
            *last ^= 1;
        }
        let given = [
            (0, parts[0].as_slice()),
            (1, parts[1].as_slice()),
            (2, parts[2].as_slice()),
            (3, forged.as_slice()),
        ];
        assert_eq!(issue(&given, 5), Err(Refused::Inconsistent));
    }

    #[test]
    fn thresholds_outside_two_to_the_count_are_refused() {
        let error = split(b"x", 1, 3, &[0; 16], &mut Counter(1)).unwrap_err();
        assert_eq!(error, StegoError::Threshold);
        let error = split(b"x", 4, 3, &[0; 16], &mut Counter(1)).unwrap_err();
        assert_eq!(error, StegoError::Threshold);
    }
}
