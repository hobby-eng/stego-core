//! Any k of n photos (Krawczyk, "Secret sharing made short", CRYPTO 1993): the message is
//! encrypted once with a random key; the ciphertext is cut into n Reed–Solomon shards of which
//! any k rebuild it, so each photo carries about 1/k of it; the key is shared with Shamir's scheme
//! over GF(256) (vsss-rs's constant-time field), so fewer than k photos say nothing about it.

use crate::StegoError;
use crate::plain::{Plain, same};
use crate::random::Random;
use chacha20::ChaCha20Rng;
use chacha20::rand_core::{Rng, SeedableRng};
use chacha20poly1305::aead::inout::InOutBuf;
use chacha20poly1305::aead::{AeadInOut, KeyInit};
use chacha20poly1305::{Tag, XChaCha20Poly1305, XNonce};
use reed_solomon_core::{Buffer, Code, CodeError, Field, Redundancy};
use vsss_rs::Gf256;
use zeroize::Zeroizing;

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
    let shares = shares(&key, needed, count, random)?;
    // The ciphertext lies in protected pages too, though it holds no secret, padded with zeros to
    // `k` pieces of one size: the data shards themselves.
    let size = shard_bytes(encoded.len(), k);
    let mut sealed = Plain::zeros(size * k)?;
    let (body, rest) = sealed.split_at_mut(encoded.len());
    let buffers = InOutBuf::new(encoded, body).map_err(|_| StegoError::Crypto)?;
    let cipher = XChaCha20Poly1305::new_from_slice(&key).map_err(|_| StegoError::Crypto)?;
    let tag = cipher
        .encrypt_inout_detached(&XNonce::from(nonce), &aad(set), buffers)
        .map_err(|_| StegoError::Crypto)?;
    rest[..TAG_BYTES].copy_from_slice(&tag);
    let shards = shards(&sealed, k, count)?;
    drop(sealed);
    // Each shard is let go as soon as its payload holds it.
    shares
        .iter()
        .zip(shards)
        .map(|(share, shard)| {
            // A share of a 32-byte key is 33 bytes.
            let share_length = (share.len() as u16).to_be_bytes();
            let sealed_length = stated.to_be_bytes();
            Plain::gathered(&[
                &[needed],
                &share_length,
                share,
                &nonce,
                &sealed_length,
                &shard,
            ])
        })
        .collect()
}

/// The `k` data shards, the pieces of the padded ciphertext `sealed`, and `count - k` parity
/// shards of their size, each in protected pages of its own.
fn shards(sealed: &[u8], k: usize, count: usize) -> Result<Vec<Buffer>, StegoError> {
    let refs: Vec<&[u8]> = sealed.chunks(sealed.len() / k).collect();
    let code = Code::new(Field::Gf256, k).map_err(|_| StegoError::Threshold)?;
    let numbers = (0..count)
        .map(u16::try_from)
        .collect::<Result<Vec<u16>, _>>()
        .map_err(|_| StegoError::Threshold)?;
    let made = code.encode(&refs, &numbers).map_err(|error| match error {
        CodeError::Memory => StegoError::Memory,
        _ => StegoError::Threshold,
    })?;
    for shard in &made {
        crate::plain::note(shard.is_locked());
    }
    Ok(made)
}

/// The shards of a set's photos as the code takes them: each under its photo's number.
fn numbered<'a>(parts: &[(usize, &'a [u8], &'a [u8])]) -> Option<Vec<(u16, &'a [u8])>> {
    parts
        .iter()
        .map(|&(i, _, shard)| Some((u16::try_from(i).ok()?, shard)))
        .collect()
}

/// The numbers of the `k` data shards.
fn data_numbers(k: usize) -> Vec<u16> {
    (0..=u16::MAX).take(k).collect()
}

/// One share of `key` per photo, any `needed` of which restore it; photo `i` gets the share
/// numbered `i + 1`: its number, then per key byte the value at that number of a polynomial whose
/// constant is the byte. The other coefficients come from a ChaCha20 generator seeded with the
/// host's fresh randomness, the low byte of a 32-bit word each, as vsss-rs 6 draws them, so the
/// shares are those of its `split_bytes`; they are worked out here, in protected pages, where
/// vsss-rs would use the allocator's memory. The generator wipes its state when dropped.
fn shares(
    key: &[u8],
    needed: u8,
    count: usize,
    random: &mut dyn Random,
) -> Result<Vec<Plain>, StegoError> {
    let k = usize::from(needed);
    if k < 2 || k > count || count > THRESHOLD_MAX {
        return Err(StegoError::Threshold);
    }
    let mut seed = Zeroizing::new([0; KEY_BYTES]);
    random.fill(seed.as_mut())?;
    let mut generator = ChaCha20Rng::from_seed(*seed);
    let mut shares = (1..=count as u8)
        .map(|number| Plain::gathered(&[&[number], &[0; KEY_BYTES]]))
        .collect::<Result<Vec<Plain>, StegoError>>()?;
    let mut coefficients = Zeroizing::new([0_u8; THRESHOLD_MAX]);
    for (place, &byte) in key.iter().enumerate() {
        coefficients[0] = byte;
        for coefficient in &mut coefficients[1..k] {
            *coefficient = generator.next_u32() as u8;
        }
        for share in &mut shares {
            let x = Gf256(share[0]);
            // Horner's rule, from the highest coefficient down.
            let value = coefficients[..k]
                .iter()
                .rev()
                .fold(Gf256(0), |sum, &c| sum * x + Gf256(c));
            share[1 + place] = value.0;
        }
    }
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
/// number (`index + 1`: vsss-rs numbers the shares from 1), a ciphertext long enough for its tag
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
    /// The parts are not of one message: their fields differ, or more than k pieces were given
    /// and they do not all belong to one code word.
    Inconsistent,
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
        Err(Flaw::Inconsistent) => Joined::Inconsistent,
    }
}

fn open(parsed: &Parsed<'_>, set: &[u8]) -> Option<Joined> {
    let k = usize::from(parsed.needed);
    let pieces = numbered(&parsed.parts)?;
    let code = Code::new(Field::Gf256, k).ok()?;
    // Every piece beyond k must agree with the others, or the set is mixed. With exactly k there
    // is nothing to compare them with.
    match code.redundancy(&pieces) {
        Ok(Redundancy::Differs) => return Some(Joined::Inconsistent),
        Ok(_) => {}
        Err(CodeError::Memory) => return Some(Joined::Memory),
        Err(_) => return None,
    }
    // `fields` held every shard to the ciphertext's length over k, so the k data pieces hold it.
    // The pages of the message come before the shards', so that the lock limit goes to them
    // first. The ciphertext is gathered into them and opened in place.
    let size = pieces.first()?.1.len();
    let Ok(mut plain) = Plain::zeros(size * k) else {
        return Some(Joined::Memory);
    };
    let data = match code.rebuild(&pieces, &data_numbers(k)) {
        Ok(data) => data,
        Err(CodeError::Memory) => return Some(Joined::Memory),
        Err(_) => return None,
    };
    for (shard, out) in data.iter().zip(plain.chunks_mut(size)) {
        crate::plain::note(shard.is_locked());
        out.copy_from_slice(shard);
    }
    drop(data);
    plain.truncate(parsed.sealed_length);
    let body_length = plain.len().checked_sub(TAG_BYTES)?;
    let tag = Tag::try_from(&plain[body_length..]).ok()?;
    plain.truncate(body_length);
    let nonce = XNonce::try_from(parsed.nonce).ok()?;
    // The key is the shares' value at the point 0, in protected pages.
    let shares: Vec<&[u8]> = parsed.parts.iter().map(|&(_, share, _)| share).collect();
    let Ok(key) = share_at(&shares, 0) else {
        return Some(Joined::Memory);
    };
    let cipher = XChaCha20Poly1305::new_from_slice(&key[1..]).ok()?;
    cipher
        .decrypt_inout_detached(&nonce, &aad(set), plain.as_mut_slice().into(), &tag)
        .ok()?;
    Some(Joined::Message(plain))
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
    let code = Code::new(Field::Gf256, k).map_err(|_| Refused::Malformed)?;
    let agree = code.redundancy(&pieces).map_err(|error| match error {
        CodeError::Memory => Refused::Memory,
        _ => Refused::Inconsistent,
    })?;
    if agree == Redundancy::Differs {
        return Err(Refused::Inconsistent);
    }
    // The key shares beyond the first k must lie on the polynomials those k fix. Opening the
    // message shows only that all the shares agree at the point 0, which does not prove it.
    let (first, further) = parsed.parts.split_at(k);
    let sources: Vec<&[u8]> = first.iter().map(|&(_, share, _)| share).collect();
    for &(_, share, _) in further {
        let point = share.first().copied().unwrap_or(0);
        let at = share_at(&sources, point).map_err(|_| Refused::Memory)?;
        if !same(&at, share) {
            return Err(Refused::Inconsistent);
        }
    }
    if let Some(&(_, payload)) = payloads.iter().find(|&&(i, _)| i == index) {
        return Plain::gathered(&[payload]).map_err(|_| Refused::Memory);
    }
    let target = u16::try_from(index).map_err(|_| Refused::Number)?;
    let mut made = code
        .rebuild(&pieces, &[target])
        .map_err(|error| match error {
            CodeError::Memory => Refused::Memory,
            _ => Refused::Inconsistent,
        })?;
    let shard = made.pop().ok_or(Refused::Inconsistent)?;
    crate::plain::note(shard.is_locked());
    let share = share_at(&sources, number).map_err(|_| Refused::Memory)?;
    let length = u32::try_from(parsed.sealed_length).map_err(|_| Refused::Malformed)?;
    let (share_length, length) = ((SHARE_BYTES as u16).to_be_bytes(), length.to_be_bytes());
    Plain::gathered(&[
        &[parsed.needed],
        &share_length,
        &share,
        parsed.nonce,
        &length,
        &shard,
    ])
    .map_err(|_| Refused::Memory)
}

/// The share at point `x` of the polynomials that `shares` lie on, each share a point and then
/// one value per key byte: Lagrange's formula byte by byte, with the field arithmetic of
/// vsss-rs, which shared the key. The points of `shares` are different; at one of them the
/// result is that share.
pub(crate) fn share_at(shares: &[&[u8]], x: u8) -> Result<Plain, StegoError> {
    let point = |share: &[u8]| Gf256(share.first().copied().unwrap_or(0));
    let target = Gf256(x);
    let mut out = Plain::zeros(SHARE_BYTES)?;
    if let Some(first) = out.first_mut() {
        *first = x;
    }
    for (position, share) in shares.iter().enumerate() {
        // This share's weight, Π (x − x_m) / (x_j − x_m) over the other shares; the points are
        // public.
        let own = point(share);
        let (mut numerator, mut denominator) = (Gf256(1), Gf256(1));
        for (other, share) in shares.iter().enumerate() {
            if other != position {
                numerator *= target - point(share);
                denominator *= own - point(share);
            }
        }
        let weight = numerator * inverse(denominator);
        for (sum, &value) in out.iter_mut().zip(share.iter()).skip(1) {
            *sum ^= (Gf256(value) * weight).0;
        }
    }
    Ok(out)
}

/// The inverse of a nonzero element: its 254th power, by the chain of squarings and
/// multiplications vsss-rs's own inversion takes, with its constant-time multiplication. Its
/// division panics on zero and `Gf256::pow` of version 6.0.1 multiplies as integers, so neither
/// is used; zero gives zero here.
fn inverse(element: Gf256) -> Gf256 {
    let mut power = element;
    for _ in 0..6 {
        power = power * power * element;
    }
    power * power
}

fn aad(set: &[u8]) -> Vec<u8> {
    [AAD_LABEL, set].concat()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::tests::Counter;

    const MESSAGE: &[u8] = b"abandon ability able about above absent absorb abstract";

    fn pairs<'a>(parts: &'a [Plain], pick: &[usize]) -> Vec<(usize, &'a [u8])> {
        pick.iter().map(|&i| (i, parts[i].as_slice())).collect()
    }

    /// The shares are those vsss-rs's `split_bytes` makes from the same generator, for every
    /// shape of a set, and their value at the point 0 is the key, as its `combine_bytes` gives.
    #[test]
    fn the_shares_are_those_of_vsss_rs() {
        for count in 2..=THRESHOLD_MAX {
            for k in 2..=count {
                let mut random = Counter((count * 17 + k) as u8);
                let key: Vec<u8> = (0..KEY_BYTES as u8)
                    .map(|b| b.wrapping_mul(29) ^ k as u8)
                    .collect();
                let mut seed = [0; KEY_BYTES];
                Counter(random.0).fill(&mut seed).unwrap();
                let ours = shares(&key, k as u8, count, &mut random).unwrap();
                let theirs =
                    Gf256::split_bytes(k, count, &key, ChaCha20Rng::from_seed(seed)).unwrap();
                for (mine, other) in ours.iter().zip(&theirs) {
                    assert_eq!(mine.as_slice(), other.as_slice(), "{k} of {count}");
                }
                let some: Vec<&[u8]> = ours.iter().skip(count - k).map(Plain::as_slice).collect();
                assert_eq!(share_at(&some, 0).unwrap()[1..], key[..], "{k} of {count}");
                let combined = Gf256::combine_bytes(&theirs[count - k..]).unwrap();
                assert_eq!(combined, key);
            }
        }
    }

    /// The payloads of a set are bytes of the record format, whichever code makes the
    /// Reed–Solomon shards. For five shapes, the smallest and largest included, the payloads of
    /// a set and those it is given later from the photos named are pinned as this crate wrote
    /// them when it coded the shards itself: their length and SHA-256, in order.
    #[test]
    fn the_payloads_of_a_set_are_the_bytes_written_before() {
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
        for (needed, count, from, later, length, expected) in shapes {
            let parts = split(MESSAGE, needed, count, &[7; 16], &mut Counter(9)).unwrap();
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
                (length, expected),
                "{needed} of {count}"
            );
        }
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
        assert!(matches!(join(&mixed, &set), Joined::Inconsistent));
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
        assert!(matches!(join(&mixed, &set), Joined::Inconsistent));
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
