//! The decoy mode: a binary record picks which sites change, and the secret, when there is one,
//! picks the direction of each change that may go either way.

use super::plan::{Kept, Request, Run, prepare};
use super::{Written, record};
use crate::StegoError;
use crate::algorithm::model::Costs;
use crate::coding::{Coder, write_binary, write_coins, write_hidden};
use crate::cover::{Cover, most_bits, room_bits};
use crate::keys::Keys;
use crate::progress::Step;
use crate::random::Random;
use crate::record::{associated, body_for, largest_body_bits, record_bits, seal, to_bits};
use crate::report::Layer;
use crate::sites::{SiteRule, Sites};

/// The keys and parts of one photo in the decoy mode.
pub(crate) struct Pair<'a> {
    pub(crate) decoy_keys: &'a Keys,
    pub(crate) decoy_part: &'a [u8],
    /// The secret's keys and part, when one hides behind the decoy.
    pub(crate) behind: Option<(&'a Keys, &'a [u8])>,
}

/// The decoy's body: its own size, padded up to `padded_bits`, the photo's room at the rate a
/// decoy is padded to. The padding depends on the photo alone, never on a secret behind the
/// decoy, so the decoy password shows the same size whether or not a secret exists.
pub(crate) fn decoy_body(part: usize, padded_bits: usize) -> Result<usize, StegoError> {
    let own = body_for(part)?;
    Ok(own.max(largest_body_bits(padded_bits).unwrap_or(own)))
}

pub(crate) fn write_decoy(
    cover: &Cover,
    run: &Run<'_>,
    pair: &Pair<'_>,
    random: &mut dyn Random,
) -> Result<Written, StegoError> {
    let (jpeg, luma, rule) = (cover.jpeg(), cover.jpeg().luma(), SiteRule::Grow1);
    let sites = Sites::find(jpeg, luma, rule);
    let movable = sites.movable(jpeg, luma, rule)?;
    let limit = most_bits(movable);
    // Padded within the room that fit and capacity promise; the writers' limit only refuses.
    let planned = run
        .decoy_bits
        .unwrap_or_else(|| run.settings.rate.record_bits(sites.nonzero_ac));
    let body = decoy_body(pair.decoy_part.len(), planned.min(room_bits(movable)))?;
    let bits = record_bits(body);
    if bits > limit {
        return Err(StegoError::MessageLong);
    }
    let decoy_keys = pair.decoy_keys.layer(Layer::Decoy, rule.id())?;
    let price = run.meter(Step::Price, sites.positions.len())?;
    let order = decoy_keys.order(sites.positions.len(), &price)?;
    let request = Request {
        cover,
        luma,
        run,
        rule,
        coder: Coder::Binary,
        bits,
        wet: None,
        opened: None,
        // The binary coder leaves each direction to the record behind it.
        keep_length: false,
    };
    let mut prepared = prepare(&request, &sites, &order, &price)?;
    drop(order);
    let aad = associated(cover.context(), Layer::Decoy.id(), rule.id(), body);
    let sealed = seal(pair.decoy_part, body, decoy_keys.cipher(), &aad, random)?;
    let code = run.meter(Step::Code, 2 * sites.positions.len())?;
    let mut write = write_binary(
        &prepared.lane,
        &prepared.costs,
        &to_bits(&sealed),
        decoy_keys.coder,
        (run.settings.workers, &code),
    )?;
    if !run.measure {
        // The prices are done with; the copy of the plane below takes their place.
        prepared.costs = Costs::default();
    }
    let free = write.free.len();
    let header = crate::parts::PART_HEADER;
    let secret = match pair.behind {
        Some((secret_keys, secret_part)) => {
            // The wet-paper solve takes a few seconds at most; the host may stop before it.
            code.check()?;
            let hidden_body = body_for(secret_part.len())?;
            let hidden_keys = secret_keys.layer(Layer::Hidden, rule.id())?;
            let hidden_aad =
                associated(cover.context(), Layer::Hidden.id(), rule.id(), hidden_body);
            let hidden = seal(
                secret_part,
                hidden_body,
                hidden_keys.cipher(),
                &hidden_aad,
                random,
            )?;
            write_hidden(
                &prepared.lane,
                &mut write,
                (&to_bits(&hidden), hidden_keys.coder),
                random,
                &code,
            )?;
            record(Layer::Hidden, rule, hidden_body, secret_part.len() - header)
        }
        None => {
            write_coins(&mut write, random)?;
            record(Layer::Decoy, rule, body, pair.decoy_part.len() - header)
        }
    };
    let save = run.meter(Step::Save, 0)?;
    let mut out = luma.to_vec();
    let changes = prepared.lane.apply(&write.stego, &mut out)?;
    let kept = run.measure.then_some(Kept {
        prepared,
        coder: Coder::Binary,
        bits,
        layer_bits: [0, bits],
        lambda: None,
        free: Some(free),
    });
    Ok(Written {
        bytes: cover.encode_record(&out, (run.settings, &save), random)?,
        sites: sites.positions.len(),
        nonzero_ac: sites.nonzero_ac,
        changes,
        free: Some(free),
        coded_bits: bits,
        secret,
        decoy: pair
            .behind
            .map(|_| record(Layer::Decoy, rule, body, pair.decoy_part.len() - header)),
        kept: kept.into_iter().collect(),
    })
}
