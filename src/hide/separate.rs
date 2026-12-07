//! The separate mode: first the secret's own ternary record over the first sites of its
//! password's keyed order, as many as its size needs (`region_sites`); then the
//! decoy, a standard record over every site, with the secret's sites left unchanged. Each opens
//! with its own password, the decoy as a standard record. The decoy password cannot tell that
//! more is there; whoever holds the original photo counts more changes than the decoy needs.

use super::plan::Run;
use super::standard::{ternary_record, ternary_request};
use super::{Written, record};
use crate::StegoError;
use crate::cover::{Cover, most_bits};
use crate::keys::Keys;
use crate::progress::Step;
use crate::random::Random;
use crate::record::{associated, body_for, record_bits, seal};
use crate::report::Layer;
use crate::sites::{SiteRule, Sites};

/// Sites per bit of the secret's part of the photo under a rule over non-zero coefficients (or
/// those of magnitude 2 and more): 0.05 bits per site, the recommended rate per non-zero AC
/// coefficient.
const SITES_PER_BIT: usize = 20;
/// Sites per bit under a rule over every AC position: 0.0125 bits per site, which is the same
/// 0.05 per non-zero coefficient in a photo where a quarter of the AC coefficients are non-zero.
/// The share varies with the photo; the reader cannot count it, since such a rule changes it.
const SITES_PER_BIT_EVERY_AC: usize = 80;

/// The sites a separate record of `bits` bits takes under `rule`: the first of its keyed order.
/// The reader finds them from the record's size class and the rule alone.
pub(crate) const fn region_sites(bits: usize, rule: SiteRule) -> usize {
    let per_bit = if rule.changes_runs() {
        SITES_PER_BIT_EVERY_AC
    } else {
        SITES_PER_BIT
    };
    bits.saturating_mul(per_bit)
}

/// Writes `secret` in its part of the photo, then `decoy` over the rest. The model prices every
/// site for both records, so a payload-aware model solves the secret's prices as if it spread
/// over the whole photo.
pub(crate) fn write_separate(
    cover: &Cover,
    run: &Run<'_>,
    (secret_keys, secret_part): (&Keys, &[u8]),
    (decoy_keys, decoy_part): (&Keys, &[u8]),
    random: &mut dyn Random,
) -> Result<Written, StegoError> {
    let (jpeg, luma, rule) = (cover.jpeg(), cover.jpeg().luma(), run.settings.rule());
    let header = crate::parts::PART_HEADER;
    let sites = Sites::find(jpeg, luma, rule);
    let n = sites.positions.len();
    let secret_body = body_for(secret_part.len())?;
    let secret_bits = record_bits(secret_body);
    let count = region_sites(secret_bits, rule);
    let decoy_body = body_for(decoy_part.len())?;
    let decoy_bits = record_bits(decoy_body);
    let secret_lane = secret_keys.layer(Layer::Separate, rule.id())?;
    // The secret's sites, and each record checked against the sites it may change before any
    // model runs: exactly, or under ones10 against a bound, since which ones open depends on
    // prices; `ternary_record` checks the exact count again.
    let mut inside = vec![false; n];
    let marking = run.meter(Step::Price, 0)?;
    for &i in secret_lane
        .order(n, &marking)?
        .get(..count)
        .ok_or(StegoError::MessageLong)?
    {
        inside[i as usize] = true;
    }
    let directions = sites.directions(jpeg, luma, rule)?;
    let [mine, rest] = sites.movable_by(luma, rule, &directions, |i| !inside[i]);
    drop(directions);
    if secret_bits > most_bits(mine) || decoy_bits > most_bits(rest) {
        return Err(StegoError::MessageLong);
    }
    let aad = associated(
        cover.context(),
        Layer::Separate.id(),
        rule.id(),
        secret_body,
    );
    let sealed = seal(secret_part, secret_body, secret_lane.cipher(), &aad, random)?;
    let request = ternary_request(cover, luma, run, rule, secret_bits);
    let first = ternary_record(&request, &sites, &secret_lane, count, &sealed)?;
    drop(sealed);
    // Every rule's sites stay the same under the changes it allows, so the decoy has the same
    // sites in the changed plane.
    let mut wet = vec![false; luma.len()];
    for (&position, &mine) in sites.positions.iter().zip(&inside) {
        wet[position as usize] = mine;
    }
    // The decoy's trellis is the peak of memory.
    drop(inside);
    let decoy_lane = decoy_keys.layer(Layer::Standard, rule.id())?;
    let aad = associated(cover.context(), Layer::Standard.id(), rule.id(), decoy_body);
    let sealed = seal(decoy_part, decoy_body, decoy_lane.cipher(), &aad, random)?;
    let mut request = ternary_request(cover, &first.luma, run, rule, decoy_bits);
    request.wet = Some(&wet);
    // The ones the secret's record opened are the photo's share; the decoy opens no others.
    request.opened = Some(&first.opened);
    let second = ternary_record(&request, &sites, &decoy_lane, n, &sealed)?;
    let save = run.meter(Step::Save, 0)?;
    Ok(Written {
        bytes: cover.encode_record(&second.luma, (run.settings, &save), random)?,
        sites: n,
        nonzero_ac: sites.nonzero_ac,
        changes: first.changes + second.changes,
        free: None,
        coded_bits: secret_bits + decoy_bits,
        secret: record(
            Layer::Separate,
            rule,
            secret_body,
            secret_part.len() - header,
        ),
        decoy: Some(record(
            Layer::Standard,
            rule,
            decoy_body,
            decoy_part.len() - header,
        )),
        kept: first.kept.into_iter().chain(second.kept).collect(),
    })
}
