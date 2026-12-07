//! The standard record: a ternary syndrome-trellis code over the rule's sites in a keyed order.
//! The nested and separate modes write their records through [`ternary_record`] as well.

use super::plan::{Kept, Request, Run, prepare};
use super::{Written, limit_bits, record};
use crate::StegoError;
use crate::algorithm::model::Costs;
use crate::coding::{Coder, write_ternary};
use crate::cover::{Cover, most_bits};
use crate::keys::{Keys, LayerKeys};
use crate::progress::Step;
use crate::random::Random;
use crate::record::{associated, body_for, record_bits, seal, to_bits};
use crate::report::Layer;
use crate::sites::{SiteRule, Sites};

/// A ternary record written into a luminance plane.
pub(crate) struct Coded {
    /// The plane with the record.
    pub(crate) luma: Vec<i16>,
    pub(crate) changes: usize,
    /// The ones the record opened by their price, for a second record of the photo.
    pub(crate) opened: Vec<u32>,
    /// What a measurement keeps.
    pub(crate) kept: Option<Kept>,
}

/// Writes the record `sealed` with `lane_keys` over the first `count` sites of the keyed order
/// of `sites`, into the request's plane: the pricing step over every site, then the trellis over
/// `count`, both layers and both passes.
pub(crate) fn ternary_record(
    request: &Request<'_>,
    sites: &Sites,
    lane_keys: &LayerKeys,
    count: usize,
    sealed: &[u8],
) -> Result<Coded, StegoError> {
    let price = request.run.meter(Step::Price, sites.positions.len())?;
    let order = lane_keys.order(sites.positions.len(), &price)?;
    let mut prepared = prepare(
        request,
        sites,
        order.get(..count).ok_or(StegoError::MessageLong)?,
        &price,
    )?;
    // Each list goes as soon as it is done with, so that the next one takes its place.
    drop(order);
    // Only sites that may move carry bits: a lane of mostly zeros or closed ones holds less than
    // its length says, and the trellis would fail without saying why.
    let movable = prepared
        .costs
        .iter()
        .filter(|(up, down)| up.is_finite() || down.is_finite())
        .count();
    if request.bits > most_bits(movable) {
        return Err(StegoError::MessageLong);
    }
    let code = request.run.meter(Step::Code, 4 * count)?;
    let result = write_ternary(
        &prepared.lane,
        &prepared.costs,
        &to_bits(sealed),
        lane_keys.coder,
        (request.run.settings.workers, &code),
    )?;
    if !request.run.measure {
        prepared.costs = Costs::default();
    }
    let mut luma = request.luma.to_vec();
    let changes = prepared.lane.apply(&result.stego, &mut luma)?;
    let opened = std::mem::take(&mut prepared.opened);
    let kept = request.run.measure.then_some(Kept {
        prepared,
        coder: Coder::Ternary,
        bits: request.bits,
        layer_bits: result.layer_bits,
        lambda: Some(result.lambda),
        free: None,
    });
    Ok(Coded {
        luma,
        changes,
        opened,
        kept,
    })
}

/// The request of a ternary record of `bits` bits under `rule` into `luma`.
pub(crate) fn ternary_request<'a>(
    cover: &'a Cover,
    luma: &'a [i16],
    run: &'a Run<'a>,
    rule: SiteRule,
    bits: usize,
) -> Request<'a> {
    Request {
        cover,
        luma,
        run,
        rule,
        coder: Coder::Ternary,
        bits,
        wet: None,
        opened: None,
        keep_length: run.settings.keeps_length(cover),
    }
}

pub(crate) fn write_standard(
    cover: &Cover,
    keys: &Keys,
    run: &Run<'_>,
    plain: &[u8],
    random: &mut dyn Random,
) -> Result<Written, StegoError> {
    let (jpeg, luma, rule) = (cover.jpeg(), cover.jpeg().luma(), run.settings.rule());
    let sites = Sites::find(jpeg, luma, rule);
    let body = body_for(plain.len())?;
    let bits = record_bits(body);
    if bits > limit_bits(cover, luma, &sites, rule)? {
        return Err(StegoError::MessageLong);
    }
    let lane_keys = keys.layer(Layer::Standard, rule.id())?;
    let aad = associated(cover.context(), Layer::Standard.id(), rule.id(), body);
    let sealed = seal(plain, body, lane_keys.cipher(), &aad, random)?;
    let request = ternary_request(cover, luma, run, rule, bits);
    let coded = ternary_record(&request, &sites, &lane_keys, sites.positions.len(), &sealed)?;
    let save = run.meter(Step::Save, 0)?;
    Ok(Written {
        bytes: cover.encode_record(&coded.luma, (run.settings, &save), random)?,
        sites: sites.positions.len(),
        nonzero_ac: sites.nonzero_ac,
        changes: coded.changes,
        free: None,
        coded_bits: bits,
        secret: record(
            Layer::Standard,
            rule,
            body,
            plain.len() - crate::parts::PART_HEADER,
        ),
        decoy: None,
        kept: coded.kept.into_iter().collect(),
    })
}
