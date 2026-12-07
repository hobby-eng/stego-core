//! Apple's table of where each restart interval of the main scan starts (APP10 `AROT`, found in
//! iPhone and iPad JPEGs). A rewritten scan moves its markers, so the table is written again from
//! the new scan. A table of the known form whose entries miss the markers, as an editor leaves
//! it, is kept as found; one of another form, or counted from another base, is never guessed at,
//! and writing is refused.

use super::super::bits::{MARKER, RESTART_CYCLE, RST0};
use super::super::edit::Patch;
use crate::StegoError;
use std::ops::Range;

/// The segment's tag. Any APP10 with it is taken as the table, so that one of a form not known
/// is refused rather than taken for true or for stale.
pub(super) const TAG: &[u8] = b"AROT";
/// The tag, two zero bytes, then the number of entries, big-endian.
const HEADER: usize = TAG.len() + 2 + 4;
/// Each entry: a marker's offset from the scan's first coded byte, little-endian.
const ENTRY: usize = 4;

/// What the table is to the photo it came with.
pub(super) enum RestartTable {
    /// It names every restart marker of the photo's only scan; its entries are at this range.
    True(Range<usize>),
    /// Of the known form, its entries missing the markers: kept as found, as wrong as it was.
    Stale,
    /// Of another form, or one of two tables: whether its entries name the markers is not known,
    /// so writing is refused.
    Unknown,
}

impl RestartTable {
    /// The table in the APP10 body `body`, checked against the coded data of the photo's scans:
    /// two zero bytes, a count, that many entries, then only zero bytes.
    pub(super) fn read(bytes: &[u8], body: Range<usize>, scans: &[Range<usize>]) -> Self {
        let data = &bytes[body.clone()];
        let count = data
            .get(TAG.len()..HEADER)
            .filter(|head| head[..2] == [0, 0])
            .map(|head| u32::from_be_bytes([head[2], head[3], head[4], head[5]]) as usize);
        let end = count
            .and_then(|n| n.checked_mul(ENTRY))
            .and_then(|n| n.checked_add(HEADER))
            .filter(|&end| end <= data.len());
        let ([scan], Some(end)) = (scans, end) else {
            return Self::Unknown;
        };
        if !data[end..].iter().all(|&b| b == 0) {
            return Self::Unknown;
        }
        let Some(found) = places(&bytes[scan.clone()]) else {
            return Self::Stale;
        };
        let table = &data[HEADER..end];
        if found == table {
            return Self::True(body.start + HEADER..body.start + end);
        }
        // Every entry off by one amount is a table counted from another base, not a stale one.
        let offsets = |entries: &[u8]| {
            entries
                .as_chunks::<ENTRY>()
                .0
                .iter()
                .map(|e| i64::from(u32::from_le_bytes(*e)))
                .collect::<Vec<_>>()
        };
        let (found, table) = (offsets(&found), offsets(table));
        let shifted = found.len() == table.len()
            && found.len() >= 2
            && found
                .first()
                .zip(table.first())
                .is_some_and(|(f, t)| found.iter().zip(&table).all(|(a, b)| b - a == t - f));
        if shifted { Self::Unknown } else { Self::Stale }
    }

    /// The table's new entries for the rewritten scans `scans`, or nothing when they are the same
    /// or the table is stale. A table of unknown form allows only the unchanged scan, the photo's
    /// own check.
    pub(super) fn rewrite(
        &self,
        bytes: &[u8],
        scans: &[Patch],
    ) -> Result<Option<Patch>, StegoError> {
        match (self, scans) {
            (Self::True(entries), [scan]) => {
                let new = places(&scan.bytes).ok_or(StegoError::Metadata)?;
                if new.len() != entries.len() {
                    return Err(StegoError::Metadata);
                }
                Ok((bytes[entries.clone()] != new[..]).then(|| Patch {
                    range: entries.clone(),
                    bytes: new,
                }))
            }
            (Self::Stale, _) => Ok(None),
            (Self::Unknown, _) if scans.iter().all(|s| bytes[s.range.clone()] == s.bytes[..]) => {
                Ok(None)
            }
            _ => Err(StegoError::Metadata),
        }
    }
}

/// The offset of every restart marker in a scan's coded data, as the table's entries; `None`
/// when one lies beyond 32 bits.
fn places(coded: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut at = 0;
    while at + 1 < coded.len() {
        if coded[at] != MARKER {
            at += 1;
            continue;
        }
        // Inside coded data, FF is followed by a stuffed zero or a restart marker.
        if (RST0..RST0 + RESTART_CYCLE).contains(&coded[at + 1]) {
            out.extend(u32::try_from(at).ok()?.to_le_bytes());
        }
        at += 2;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A body with `entries` as the table's offsets, `count` declared and `rest` after them.
    fn body(count: u32, entries: &[u32], rest: &[u8]) -> Vec<u8> {
        let mut out = b"AROT\0\0".to_vec();
        out.extend(count.to_be_bytes());
        for entry in entries {
            out.extend(entry.to_le_bytes());
        }
        out.extend(rest);
        out
    }

    /// A file of the table's body followed by the coded data `coded`.
    fn file(table: &[u8], coded: &[u8]) -> (Vec<u8>, Range<usize>, Range<usize>) {
        let mut bytes = table.to_vec();
        bytes.extend(coded);
        (
            bytes,
            0..table.len(),
            table.len()..table.len() + coded.len(),
        )
    }

    #[test]
    fn markers_are_found_past_stuffed_bytes() {
        let coded = [1, 0xFF, 0, 2, 0xFF, 0xD0, 3, 0xFF, 0, 0xFF, 0xD1, 4];
        let expected: Vec<u8> = [4_u32, 9].iter().flat_map(|v| v.to_le_bytes()).collect();
        assert_eq!(places(&coded), Some(expected));
        assert_eq!(places(&[]), Some(Vec::new()));
    }

    /// What a table reads as against `coded`: its entries' range, "stale" or "unknown".
    fn verdict(table: &[u8], coded: &[u8]) -> Result<Range<usize>, &'static str> {
        let (bytes, body, scan) = file(table, coded);
        match RestartTable::read(&bytes, body, &[scan]) {
            RestartTable::True(range) => Ok(range),
            RestartTable::Stale => Err("stale"),
            RestartTable::Unknown => Err("unknown"),
        }
    }

    #[test]
    fn a_table_of_the_known_form_is_true_or_stale_and_any_other_form_unknown() {
        let coded = [1, 0xFF, 0xD0, 2, 0xFF, 0xD1, 3];
        let check = |table: Vec<u8>| verdict(&table, &coded);
        assert_eq!(check(body(2, &[1, 4], &[0, 0])), Ok(10..18));
        assert_eq!(check(body(2, &[1, 4], &[])), Ok(10..18));
        // The known form with entries that miss the markers, as an editor leaves it.
        assert_eq!(
            check(body(2, &[1, 5], &[0, 0])),
            Err("stale"),
            "a wrong place"
        );
        assert_eq!(check(body(1, &[1], &[])), Err("stale"), "a marker left out");
        // Every entry off by one amount: a table counted from another base, not guessed at.
        assert_eq!(
            check(body(2, &[11, 14], &[])),
            Err("unknown"),
            "another base"
        );
        assert_eq!(check(body(2, &[0, 3], &[])), Err("unknown"), "another base");
        // Any other form is not guessed at, even when its entries are right.
        assert_eq!(
            check(body(2, &[1, 4], &[0, 1])),
            Err("unknown"),
            "something after the entries"
        );
        assert_eq!(
            check(body(3, &[1, 4], &[])),
            Err("unknown"),
            "more entries declared than held"
        );
        assert_eq!(check(body(u32::MAX, &[], &[])), Err("unknown"));
        assert_eq!(check(b"AROT\0\0".to_vec()), Err("unknown"), "no count");
        for at in [4, 5] {
            let mut versioned = body(2, &[1, 4], &[0, 0]);
            versioned[at] = 1;
            assert_eq!(
                check(versioned),
                Err("unknown"),
                "another form after the tag"
            );
        }
        assert_eq!(check(TAG.to_vec()), Err("unknown"), "the tag alone");
        // Two scans: the table could describe either.
        let (bytes, body_range, scan) = file(&body(2, &[1, 4], &[]), &coded);
        assert!(matches!(
            RestartTable::read(&bytes, body_range, &[scan.clone(), scan]),
            RestartTable::Unknown
        ));
    }

    #[test]
    fn a_true_table_follows_the_new_scan_a_stale_one_stays_and_an_unknown_one_allows_no_change() {
        let coded = vec![1, 0xFF, 0xD0, 2, 0xFF, 0xD1, 3];
        let (bytes, body_range, scan) = file(&body(2, &[1, 4], &[0, 0]), &coded);
        let table = RestartTable::read(&bytes, body_range, std::slice::from_ref(&scan));
        let patch = |coded: Vec<u8>| Patch {
            range: scan.clone(),
            bytes: coded,
        };
        assert!(
            table
                .rewrite(&bytes, &[patch(coded.clone())])
                .unwrap()
                .is_none()
        );
        let moved = table
            .rewrite(&bytes, &[patch(vec![1, 7, 0xFF, 0xD0, 2, 0xFF, 0xD1, 3])])
            .unwrap()
            .unwrap();
        assert_eq!(
            (moved.range, moved.bytes),
            (10..18, vec![2, 0, 0, 0, 5, 0, 0, 0])
        );
        // A scan with another number of markers cannot be described by a table of this size.
        assert_eq!(
            table
                .rewrite(&bytes, &[patch(vec![1, 0xFF, 0xD0, 2])])
                .err(),
            Some(StegoError::Metadata)
        );
        for state in [RestartTable::Stale, RestartTable::Unknown] {
            assert!(
                state
                    .rewrite(&bytes, &[patch(coded.clone())])
                    .unwrap()
                    .is_none()
            );
        }
        assert!(
            RestartTable::Stale
                .rewrite(&bytes, &[patch(vec![9])])
                .unwrap()
                .is_none()
        );
        assert_eq!(
            RestartTable::Unknown
                .rewrite(&bytes, &[patch(vec![9])])
                .err(),
            Some(StegoError::Metadata)
        );
    }
}
