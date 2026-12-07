//! The nested mode: the decoy is a standard ternary record whose body keeps at least a quarter as
//! padding. With a secret, the secret's own record, sealed under its own password, fills the
//! start of that padding; without one, the padding is random. A record and random bytes look the
//! same, so the decoy password shows the same either way.

use super::plan::Run;
use super::standard::{ternary_record, ternary_request};
use super::{Written, limit_bits, record};
use crate::StegoError;
use crate::cover::Cover;
use crate::keys::Keys;
use crate::progress::Step;
use crate::random::Random;
use crate::record::{
    LENGTH_BYTES, associated, bodies, body_for, largest_body_bits, largest_body_bytes, record_bits,
    seal, seal_with,
};
use crate::report::Layer;
use crate::sites::Sites;

/// The decoy's body: the smallest whose padding is at least a quarter of it. It depends on the
/// decoy alone, never on a secret, so the decoy password sees the same size either way.
pub(crate) fn outer_body(part: usize) -> Result<usize, StegoError> {
    let needed = LENGTH_BYTES + part;
    bodies()
        .find(|&body| 4 * needed <= 3 * body)
        .ok_or(StegoError::MessageLong)
}

/// The largest decoy part a nested record of at most `bits` bits takes: a quarter of its body
/// stays free.
pub(crate) fn largest_outer_part(bits: usize) -> usize {
    largest_body_bits(bits).map_or(0, |body| (3 * body / 4).saturating_sub(LENGTH_BYTES))
}

/// The padding a nested decoy part of `part` bytes leaves, where its secret's record goes: from
/// a quarter of the body up to about two fifths, by where the part falls in its size class.
pub(crate) fn slot_of(part: usize) -> usize {
    outer_body(part).map_or(0, |body| body.saturating_sub(LENGTH_BYTES + part))
}

/// The largest secret part whose record fits a padding of `slot` bytes.
pub(crate) fn largest_inner_part(slot: usize) -> usize {
    largest_body_bytes(slot).map_or(0, |body| body - LENGTH_BYTES)
}

/// Writes the decoy `outer` with the secret `inner`, when given, in its padding.
pub(crate) fn write_nested(
    cover: &Cover,
    run: &Run<'_>,
    (outer_keys, outer_part): (&Keys, &[u8]),
    inner: Option<(&Keys, &[u8])>,
    random: &mut dyn Random,
) -> Result<Written, StegoError> {
    let (jpeg, luma, rule) = (cover.jpeg(), cover.jpeg().luma(), run.settings.rule());
    let header = crate::parts::PART_HEADER;
    let sites = Sites::find(jpeg, luma, rule);
    let body = outer_body(outer_part.len())?;
    let bits = record_bits(body);
    if bits > limit_bits(cover, luma, &sites, rule)? {
        return Err(StegoError::MessageLong);
    }
    let (inner_record, inner_report) = match inner {
        Some((keys, part)) => {
            let inner_body = body_for(part.len())?;
            let lane_keys = keys.layer(Layer::Inner, rule.id())?;
            let aad = associated(cover.context(), Layer::Inner.id(), rule.id(), inner_body);
            (
                Some(seal(part, inner_body, lane_keys.cipher(), &aad, random)?),
                Some(record(Layer::Inner, rule, inner_body, part.len() - header)),
            )
        }
        None => (None, None),
    };
    let outer_lane = outer_keys.layer(Layer::Standard, rule.id())?;
    let aad = associated(cover.context(), Layer::Standard.id(), rule.id(), body);
    let sealed = seal_with(
        outer_part,
        inner_record.as_deref().unwrap_or_default(),
        body,
        outer_lane.cipher(),
        &aad,
        random,
    )?;
    drop(inner_record);
    let request = ternary_request(cover, luma, run, rule, bits);
    let coded = ternary_record(
        &request,
        &sites,
        &outer_lane,
        sites.positions.len(),
        &sealed,
    )?;
    let outer_report = record(Layer::Standard, rule, body, outer_part.len() - header);
    let save = run.meter(Step::Save, 0)?;
    Ok(Written {
        bytes: cover.encode_record(&coded.luma, (run.settings, &save), random)?,
        sites: sites.positions.len(),
        nonzero_ac: sites.nonzero_ac,
        changes: coded.changes,
        free: None,
        coded_bits: bits,
        secret: inner_report.unwrap_or(outer_report),
        decoy: inner_report.map(|_| outer_report),
        kept: coded.kept.into_iter().collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_decoy_keeps_a_quarter_of_its_body_free_whatever_its_size() {
        for part in [0, 1, 40, 44, 45, 1000, 70_000] {
            let body = outer_body(part).unwrap();
            assert!(4 * (LENGTH_BYTES + part) <= 3 * body, "{part}");
            // The next smaller body would leave less than a quarter.
            if let Some(smaller) = bodies().take_while(|&b| b < body).last() {
                assert!(4 * (LENGTH_BYTES + part) > 3 * smaller, "{part}");
            }
        }
    }
}
