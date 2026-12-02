//! A rewritten file as a list of replaced byte ranges: the new scans, and the fields that point at
//! data the scans moved. Any original position maps to its place in the new file.

use crate::StegoError;
use std::ops::Range;

/// One replaced range of the original file.
pub(crate) struct Patch {
    pub(crate) range: Range<usize>,
    pub(crate) bytes: Vec<u8>,
}

/// Where the original position `boundary` lands after `patches`. A position strictly inside a
/// replaced range has no place and is refused.
pub(crate) fn moved(boundary: usize, patches: &[Patch]) -> Result<usize, StegoError> {
    let mut shift: i128 = 0;
    for patch in patches {
        if patch.range.start < boundary && boundary < patch.range.end {
            return Err(StegoError::Metadata);
        }
        if patch.range.end <= boundary {
            shift += patch.bytes.len() as i128 - patch.range.len() as i128;
        }
    }
    usize::try_from(boundary as i128 + shift).map_err(|_| StegoError::Metadata)
}

/// The file `bytes` with every patch applied. Patches must not overlap.
pub(crate) fn apply(bytes: &[u8], mut patches: Vec<Patch>) -> Result<Vec<u8>, StegoError> {
    patches.sort_unstable_by_key(|p| p.range.start);
    let size = moved(bytes.len(), &patches)?;
    let mut output = Vec::new();
    output
        .try_reserve_exact(size)
        .map_err(|_| StegoError::Memory)?;
    let mut previous = 0;
    for patch in patches {
        if patch.range.start < previous
            || patch.range.end > bytes.len()
            || patch.range.start > patch.range.end
        {
            return Err(StegoError::Metadata);
        }
        output.extend_from_slice(&bytes[previous..patch.range.start]);
        output.extend_from_slice(&patch.bytes);
        previous = patch.range.end;
    }
    output.extend_from_slice(&bytes[previous..]);
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_move_by_every_earlier_patch_and_none_inside_one() {
        let patches = || {
            vec![
                Patch {
                    range: 2..4,
                    bytes: vec![0],
                },
                Patch {
                    range: 7..8,
                    bytes: vec![1, 2],
                },
            ]
        };
        let list = patches();
        assert_eq!(moved(2, &list).unwrap(), 2);
        assert_eq!(moved(4, &list).unwrap(), 3);
        assert_eq!(moved(7, &list).unwrap(), 6);
        assert_eq!(moved(8, &list).unwrap(), 8);
        assert_eq!(moved(3, &list), Err(StegoError::Metadata));
        assert_eq!(
            apply(&[0, 1, 2, 3, 4, 5, 6, 7, 8], patches()).unwrap(),
            [0, 1, 0, 4, 5, 6, 1, 2, 8]
        );
    }

    #[test]
    fn overlapping_patches_are_refused() {
        let patches = vec![
            Patch {
                range: 1..4,
                bytes: vec![],
            },
            Patch {
                range: 3..5,
                bytes: vec![],
            },
        ];
        assert_eq!(apply(&[0; 6], patches), Err(StegoError::Metadata));
    }
}
