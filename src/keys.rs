//! One Argon2id stretch per password and photo; separate keys for each layer's order, coder and
//! cipher.

use crate::algorithm::stc::STOP_CHECK;
use crate::progress::Meter;
use crate::protect::Secret;
use crate::report::Layer;
use crate::{Password, StegoError};
use argon2::{Algorithm, Argon2, Block, Params, Version};
use chacha20::ChaCha20;
use chacha20::cipher::{KeyIvInit, StreamCipher};
use hkdf::Hkdf;
use sha2::Sha256;
use zeroize::{Zeroize, Zeroizing};

/// Argon2id lanes; one, so that a browser without threads computes the same key.
pub const KDF_LANES: u32 = 1;
/// Argon2id passes at PIM 0.
const BASE_PASSES: u32 = 3;

/// The two settings a person may choose for a password: the PIM multiplies the
/// Argon2id passes and the memory level sets its memory. Both default to 0: 3 passes and
/// 128 MiB. Neither is stored in the photo; whoever reads must enter the same two numbers.
///
/// Level 0 opens on phones and in browsers. A browser cannot go past level 7, 1.5 GiB: the
/// stretch works in one piece of memory, and on wasm32 one piece ends a byte below the 2 GiB of
/// level 8, which is refused with [`StegoError::Memory`]. Whether level 7 opens there depends on
/// the device.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WorkFactor {
    pim: u32,
    memory_level: u32,
}

impl WorkFactor {
    /// The highest PIM. A factor of 1,024 already adds only ten bits while it turns seconds into
    /// hours.
    pub const MAX_PIM: u32 = 1023;
    /// The highest memory level: 3 TiB. Level 30 would need 2^32 KiB, one more than Argon2
    /// accepts.
    pub const MAX_MEMORY_LEVEL: u32 = 29;

    /// Accepts a PIM up to [`WorkFactor::MAX_PIM`] and a memory level up to
    /// [`WorkFactor::MAX_MEMORY_LEVEL`]; fails with [`StegoError::Pim`], then [`StegoError::MemoryLevel`].
    pub const fn new(pim: u32, memory_level: u32) -> Result<Self, StegoError> {
        if pim > Self::MAX_PIM {
            return Err(StegoError::Pim);
        }
        if memory_level > Self::MAX_MEMORY_LEVEL {
            return Err(StegoError::MemoryLevel);
        }
        Ok(Self { pim, memory_level })
    }

    /// The PIM.
    #[must_use]
    pub const fn pim(self) -> u32 {
        self.pim
    }

    /// The memory level.
    #[must_use]
    pub const fn memory_level(self) -> u32 {
        self.memory_level
    }

    /// The Argon2id passes `t(PIM) = 3 * (PIM + 1)`.
    #[must_use]
    pub const fn passes(self) -> u32 {
        BASE_PASSES * (self.pim + 1)
    }

    /// The Argon2id memory `m(MEM) = (2 + MEM mod 2) * 2^(16 + floor(MEM / 2))` in KiB: 128,
    /// 192, 256, 384, 512, 768 MiB, 1 GiB and so on, up to 3 TiB at level 29.
    #[must_use]
    pub const fn memory_kib(self) -> u32 {
        (2 + self.memory_level % 2) << (16 + self.memory_level / 2)
    }
}

/// Bytes of every key.
pub(crate) const KEY_BYTES: usize = 32;

const ROOT_LABEL: &[u8] = b"stego-core 1 root";
const ORDER_LABEL: &[u8] = b"stego-core 1 order";
const CODER_LABEL: &[u8] = b"stego-core 1 coder";
const CIPHER_LABEL: &[u8] = b"stego-core 1 cipher";

/// The root key of one password in one photo.
pub(crate) struct Keys {
    root: Secret,
}

/// The keys of one layer.
pub(crate) struct LayerKeys {
    order: Secret,
    /// Seed of the syndrome coder's matrix columns or of the wet-paper columns.
    pub coder: u64,
    cipher: Secret,
}

impl Keys {
    /// Stretches `password` with the photo's `context` as salt, so that a guess made for one
    /// photo is worthless for another.
    pub(crate) fn derive(
        password: &Password,
        context: &[u8; KEY_BYTES],
    ) -> Result<Self, StegoError> {
        let work = password.work();
        let mut root = crate::strict::zeroed(KEY_BYTES)?;
        stretch(
            password.bytes(),
            context,
            (work.memory_kib(), work.passes()),
            root.as_mut_bytes(),
        )?;
        Ok(Self { root })
    }

    /// The root key of a measurement: SHA-256 of `label` and `seed` in place of a password's
    /// stretch, so that the measurements can make the same file again. Anyone with the seed has
    /// the keys, so only the `research` feature has this.
    #[cfg(feature = "research")]
    #[allow(
        clippy::disallowed_methods,
        reason = "a measurement's key is public: nothing for the strict mode to protect"
    )]
    pub(crate) fn from_seed(seed: u64, label: &[u8]) -> Self {
        use sha2::Digest as _;
        let mut root = Secret::zeroed(KEY_BYTES);
        let digest = Sha256::new()
            .chain_update(b"stego-core 1 measurement root")
            .chain_update(label)
            .chain_update(seed.to_le_bytes())
            .finalize();
        root.as_mut_bytes().copy_from_slice(&digest);
        Self { root }
    }

    /// The keys of `layer` with site rule byte `rule`.
    pub(crate) fn layer(&self, layer: Layer, rule: u8) -> Result<LayerKeys, StegoError> {
        let hkdf = Hkdf::<Sha256>::new(Some(ROOT_LABEL), self.root.as_bytes());
        let info = [layer.id(), rule];
        let mut order = crate::strict::zeroed(KEY_BYTES)?;
        let mut coder = Zeroizing::new([0; 8]);
        let mut cipher = crate::strict::zeroed(KEY_BYTES)?;
        hkdf.expand_multi_info(&[ORDER_LABEL, &info], order.as_mut_bytes())
            .map_err(|_| StegoError::Crypto)?;
        hkdf.expand_multi_info(&[CODER_LABEL, &info], coder.as_mut())
            .map_err(|_| StegoError::Crypto)?;
        hkdf.expand_multi_info(&[CIPHER_LABEL, &info], cipher.as_mut_bytes())
            .map_err(|_| StegoError::Crypto)?;
        Ok(LayerKeys {
            order,
            coder: u64::from_le_bytes(*coder),
            cipher,
        })
    }

    /// The root key, for the self-test's known answer.
    pub(crate) fn root_bytes(&self) -> &[u8] {
        self.root.as_bytes()
    }
}

impl LayerKeys {
    /// The record cipher's key.
    pub(crate) fn cipher(&self) -> &[u8] {
        self.cipher.as_bytes()
    }

    /// The order's key, for the kept answers.
    #[cfg(test)]
    pub(crate) fn order_bytes(&self) -> &[u8] {
        self.order.as_bytes()
    }

    /// A keyed shuffle of `0..count`: the order in which the coder visits the sites, so that
    /// the changes spread over the whole photo.
    pub(crate) fn order(&self, count: usize, meter: &Meter<'_>) -> Result<Vec<u32>, StegoError> {
        let count32 = u32::try_from(count).map_err(|_| StegoError::ImageLarge)?;
        let mut order: Vec<u32> = (0..count32).collect();
        self.shuffle(&mut order, meter)?;
        Ok(order)
    }

    /// Puts `items` in the keyed order by the same swaps: afterwards item `k` is the one that was
    /// at `order(items.len())[k]`, and no list of indexes is needed. Fails when the host asks
    /// `meter` to stop.
    pub(crate) fn shuffle<T>(&self, items: &mut [T], meter: &Meter<'_>) -> Result<(), StegoError> {
        u32::try_from(items.len()).map_err(|_| StegoError::ImageLarge)?;
        let mut stream = ChaCha20::new_from_slices(self.order.as_bytes(), &[0; 12])
            .map_err(|_| StegoError::Crypto)?;
        let mut buffer = [0_u8; 8];
        for i in (1..items.len()).rev() {
            if i % STOP_CHECK == 0 {
                meter.check()?;
            }
            // Rejection sampling keeps every permutation equally likely.
            let bound = i as u64 + 1;
            let zone = u64::MAX - u64::MAX % bound;
            let j = loop {
                buffer.fill(0);
                stream.apply_keystream(&mut buffer);
                let value = u64::from_le_bytes(buffer);
                if value < zone {
                    break value % bound;
                }
            };
            // `j <= i < count`, which fits `usize`.
            items.swap(i, j as usize);
        }
        Ok(())
    }
}

/// Argon2id of `password` with `salt` at `(memory KiB, passes)` and [`KDF_LANES`] lanes into
/// `out`. The work area holds every intermediate block of the stretch: on a native system pages
/// of its own, locked where the limit allows, and wiped before they are given back. The self-test
/// runs this same path at a small memory.
pub(crate) fn stretch(
    password: &[u8],
    salt: &[u8],
    (memory_kib, passes): (u32, u32),
    out: &mut [u8],
) -> Result<(), StegoError> {
    // The strict mode's tests run each job many times, on 64 KiB and one pass.
    #[cfg(test)]
    let (memory_kib, passes) = if crate::strict::tests::light_stretch() {
        (64, 1)
    } else {
        (memory_kib, passes)
    };
    let parameters = Params::new(memory_kib, passes, KDF_LANES, Some(out.len()))
        .map_err(|_| StegoError::Crypto)?;
    let area_bytes = parameters
        .block_count()
        .checked_mul(Block::SIZE)
        .ok_or(StegoError::Memory)?;
    let mut area = crate::strict::work_area(area_bytes)?;
    let stretched = Argon2::new(Algorithm::Argon2id, Version::V0x13, parameters)
        .hash_password_into_with_memory(password, salt, out, blocks(area.as_mut_slice()));
    area.as_mut_slice().zeroize();
    stretched.map_err(|_| StegoError::Crypto)
}

/// The area as Argon2 blocks, from its first byte where a Block may start: a work area starts on
/// a 4 KiB boundary on every system, WebAssembly's heap included, so that is its first byte; were
/// it not, fewer Blocks would fit and Argon2 would refuse. A deliberate copy of `blocks` in
/// mhfe_core's `src/engine/native.rs`, which runs on pages only (CORE-10).
#[allow(
    unsafe_code,
    reason = "RustCrypto takes its memory as Blocks, and bytes become Blocks through a raw pointer"
)]
fn blocks(area: &mut [u8]) -> &mut [Block] {
    let skip = area
        .as_ptr()
        .align_offset(align_of::<Block>())
        .min(area.len());
    let room = &mut area[skip..];
    let count = room.len() / Block::SIZE;
    // An area too short for one Block may end before the boundary; Argon2 then refuses.
    if count == 0 {
        return &mut [];
    }
    // SAFETY: `room` starts at a Block's alignment; `count` Blocks fit in it, a Block being
    // exactly `Block::SIZE` bytes (asserted below); a Block is 128 u64, of which every bit
    // pattern is valid; and the result borrows `room` exclusively.
    unsafe { std::slice::from_raw_parts_mut(room.as_mut_ptr().cast::<Block>(), count) }
}

// `blocks` counts a Block as exactly its 1 KiB of words.
const _: () = assert!(size_of::<Block>() == Block::SIZE);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_root_key_matches_an_independent_argon2id() {
        // RFC 9106 reference implementation (phc-winner-argon2, argon2 -id -m 17 -t 3 -p 1 -l 32)
        // with password "public-test-password" and salt 32 × 0x2a: the module this crate grew
        // from recorded the same value for the same parameters.
        let password = Password::new("public-test-password").unwrap();
        let keys = Keys::derive(&password, &[42; KEY_BYTES]).unwrap();
        assert_eq!(
            keys.root_bytes()[..],
            [
                0xab, 0x8b, 0x46, 0xa3, 0x6a, 0x02, 0x35, 0x9e, 0xbd, 0xb2, 0xaa, 0xdc, 0xf6, 0x0c,
                0x6d, 0xf1, 0x46, 0x41, 0xda, 0x5d, 0x69, 0xf7, 0x81, 0xdc, 0x64, 0xa6, 0x30, 0x79,
                0x63, 0xc7, 0xc7, 0x1d
            ]
        );
    }

    #[test]
    fn layers_and_rules_get_different_keys_and_orders() {
        let keys = Keys {
            root: {
                let mut root = crate::strict::with_capacity(KEY_BYTES).unwrap();
                root.push(&[7; KEY_BYTES]).unwrap();
                root
            },
        };
        let a = keys.layer(Layer::Standard, 1).unwrap();
        let b = keys.layer(Layer::Standard, 2).unwrap();
        let c = keys.layer(Layer::Hidden, 1).unwrap();
        assert_ne!(a.coder, b.coder);
        assert_ne!(a.cipher(), c.cipher());
        let order = a.order(1000, &Meter::idle()).unwrap();
        let mut sorted = order.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, (0..1000).collect::<Vec<u32>>());
        assert_ne!(order, b.order(1000, &Meter::idle()).unwrap());
        // Shuffled in place, any list ends in the keyed order: what a reader takes for the lane.
        let items: Vec<i32> = (0..1000).map(|i| i * 7 - 300).collect();
        let mut shuffled = items.clone();
        a.shuffle(&mut shuffled, &Meter::idle()).unwrap();
        let by_order: Vec<i32> = order.iter().map(|&i| items[i as usize]).collect();
        assert_eq!(shuffled, by_order);
    }

    #[test]
    fn a_32_bit_module_can_name_the_work_area_of_level_7_and_not_of_level_8() {
        // One allocation holds at most `isize::MAX` bytes, 2^31 - 1 on wasm32.
        const LONGEST: u64 = i32::MAX as u64;
        let area = |level| {
            let work = WorkFactor::new(0, level).unwrap();
            let parameters =
                Params::new(work.memory_kib(), work.passes(), KDF_LANES, Some(KEY_BYTES)).unwrap();
            parameters.block_count() as u64 * Block::SIZE as u64
        };
        assert_eq!(area(7), 1_536 << 20);
        assert_eq!(area(8), 1 << 31);
        assert!(area(7) <= LONGEST && LONGEST < area(8));
    }

    #[test]
    fn blocks_start_on_a_block_boundary_wherever_the_area_starts() {
        let mut bytes = vec![0_u8; 3 * Block::SIZE + 2 * align_of::<Block>()];
        for start in 0..align_of::<Block>() {
            let blocks = blocks(&mut bytes[start..]);
            assert_eq!(blocks.as_ptr().addr() % align_of::<Block>(), 0);
            assert_eq!(blocks.len(), 3);
        }
        // Shorter than one Block, wherever it starts: no Blocks.
        let aligned = bytes.as_ptr().align_offset(align_of::<Block>());
        assert!(blocks(&mut bytes[aligned + 1..aligned + 11]).is_empty());
        assert!(blocks(&mut bytes[..0]).is_empty());
    }

    #[test]
    fn memory_levels_follow_the_series_from_128_mib() {
        let mib = [128, 192, 256, 384, 512, 768, 1024, 1536, 2048, 3072];
        for (level, expected) in (0..).zip(mib) {
            assert_eq!(
                WorkFactor::new(0, level).unwrap().memory_kib(),
                expected * 1024
            );
        }
        let top = WorkFactor::new(WorkFactor::MAX_PIM, WorkFactor::MAX_MEMORY_LEVEL).unwrap();
        assert_eq!(u64::from(top.memory_kib()), 3 << 30);
        assert_eq!(top.passes(), 3 * 1024);
        assert_eq!(WorkFactor::new(1024, 0).unwrap_err(), StegoError::Pim);
        assert_eq!(WorkFactor::new(0, 30).unwrap_err(), StegoError::MemoryLevel);
    }
}
