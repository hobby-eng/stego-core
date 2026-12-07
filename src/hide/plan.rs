//! The steps every writer shares: the sites of a rule, their model prices, the ones the rule
//! opens by price, the keyed order, the cost tuning and the coder. Hiding and the measurements
//! take this one path, so what is measured is what is written.

use crate::StegoError;
use crate::algorithm::model::{BLOCK, Costs};
use crate::algorithm::stc::STOP_CHECK;
use crate::coding::{Coder, Lane, directional};
use crate::cover::Cover;
use crate::mode::Settings;
use crate::progress::{Meter, Monitor, Step, Stopped};
use crate::sites::{SiteRule, Sites};
use crate::tuning::{Balanced, balance};

/// The highest price of a site that may move: far above any model's real prices, so that the
/// coder takes such a site only when the rest is far dearer, and far enough below the largest float
/// that tuning and balancing keep it finite.
const PRICE_CAP: f64 = 1e12;

/// One writing job: the person's settings, and what a measurement changes. Hiding takes
/// [`Run::of`] the settings; only the measurements keep what the coders did or pad a decoy to
/// another rate.
#[derive(Clone, Copy)]
pub(crate) struct Run<'a> {
    pub(crate) settings: &'a Settings,
    /// The rate in bits per non-zero AC coefficient that a decoy of the decoy mode is padded up
    /// to: the settings' planned rate, or the rate a measurement asks for.
    pub(crate) decoy_rate: f64,
    /// Whether to keep each record's lane, costs and coder results for a measurement's report.
    pub(crate) measure: bool,
    /// The host's monitor, and the photo this run writes and the photos of the job.
    pub(crate) monitor: &'a dyn Monitor,
    pub(crate) photo: (usize, usize),
}

impl<'a> Run<'a> {
    /// The job a person's `settings` describe, watched by `monitor`.
    pub(crate) const fn of(settings: &'a Settings, monitor: &'a dyn Monitor) -> Self {
        Self {
            settings,
            decoy_rate: settings.rate.bits(),
            measure: false,
            monitor,
            photo: (0, 1),
        }
    }

    /// Starts `step` of this run's photo, of `whole` units.
    pub(crate) fn meter(&self, step: Step, whole: usize) -> Result<Meter<'a>, Stopped> {
        Meter::start(self.monitor, step, self.photo, whole as u64)
    }
}

/// What a measurement keeps of one record's writing.
#[cfg_attr(
    not(feature = "research"),
    allow(dead_code, reason = "read only by the measurements (feature research)")
)]
pub(crate) struct Kept {
    pub(crate) prepared: Prepared,
    pub(crate) coder: Coder,
    /// The record's bits.
    pub(crate) bits: usize,
    /// Bits in the ternary code's second-bit layer and in its parities; the binary code's are
    /// `[0, bits]`.
    pub(crate) layer_bits: [usize; 2],
    /// The ternary coder's multiplier; the binary coder solves none.
    pub(crate) lambda: Option<f64>,
    /// Changes with a free direction: the binary coder's, which a hidden record may use.
    pub(crate) free: Option<usize>,
}

/// One record's lane, ready for the coder.
pub(crate) struct Prepared {
    /// The sites in the record's keyed order, with their values before the record.
    pub(crate) lane: Lane,
    /// Directional costs in lane order, tuned; infinite where a move is not allowed.
    pub(crate) costs: Costs,
    /// The model's cost of each lane element, kept only for a measurement's report.
    #[cfg_attr(
        not(feature = "research"),
        allow(dead_code, reason = "read only by the measurements (feature research)")
    )]
    pub(crate) base: Option<Vec<f64>>,
    /// What balancing did, when the tuning asks for rounds.
    #[cfg_attr(
        not(feature = "research"),
        allow(dead_code, reason = "read only by the measurements (feature research)")
    )]
    pub(crate) balanced: Option<Balanced>,
    /// The positions of the ones this record opened by their price.
    pub(crate) opened: Vec<u32>,
}

/// What a writer asks of [`prepare`].
pub(crate) struct Request<'a> {
    /// The photo, for its tables and frame.
    pub(crate) cover: &'a Cover,
    /// The luminance the record goes into: the photo's own, or with an earlier record in it.
    pub(crate) luma: &'a [i16],
    pub(crate) run: &'a Run<'a>,
    pub(crate) rule: SiteRule,
    pub(crate) coder: Coder,
    /// The record's size in bits, which the payload-aware models and balancing solve for.
    pub(crate) bits: usize,
    /// Positions of `luma` that must not change, such as an earlier record's.
    pub(crate) wet: Option<&'a [bool]>,
    /// The ones an earlier record of the photo opened, to open the same and no others.
    pub(crate) opened: Option<&'a [u32]>,
    /// Whether the record must keep the scan's coded length ([`crate::Settings::keeps_length`]).
    pub(crate) keep_length: bool,
}

/// Prices the `sites` of the request and puts them in the keyed `order` (indexes into `sites`;
/// a prefix of a full order takes only those sites). A photo whose Huffman table cannot code the
/// rule's moves fails with [`StegoError::HuffmanTable`]; a model that refuses the photo or the
/// tuning fails as it does. The model counts its sites on `meter`, the pricing step.
pub(crate) fn prepare(
    request: &Request<'_>,
    sites: &Sites,
    order: &[u32],
    meter: &Meter<'_>,
) -> Result<Prepared, StegoError> {
    let (jpeg, luma, rule) = (request.cover.jpeg(), request.luma, request.rule);
    let mut directions = sites.directions(jpeg, luma, rule)?;
    meter.check()?;
    let priced = sites.priced(luma, rule, &directions);
    let tuning = &request.run.settings.tuning;
    let mut base = request.run.settings.cost_model.costs(
        &request.cover.plane_of(luma)?,
        &sites.positions,
        &priced,
        (request.bits, tuning.sigma()),
        meter,
    )?;
    // A site the rule lets move keeps a finite price: UERD makes a flat block's infinite, and
    // J-CRFW may give the largest float, which tuning would push to infinity. Such a site
    // counts in the room as any other, and the coder takes it only when the rest is far dearer.
    for (cost, &open) in base.iter_mut().zip(&priced) {
        if open && (cost.is_nan() || *cost > PRICE_CAP) {
            *cost = PRICE_CAP;
        }
    }
    drop(priced);
    let opened = match request.opened {
        Some(listed) => {
            sites.open_listed(luma, rule, listed, &mut directions);
            Vec::new()
        }
        None => sites.open_ones(luma, rule, &base, &mut directions),
    };
    meter.check()?;
    let mut costs = directional(&base, &directions, order, meter)?;
    drop(directions);
    // Only a measurement keeps the model's prices, in lane order; the plane-order list goes
    // before the lane is built.
    let kept_base = request
        .run
        .measure
        .then(|| order.iter().map(|&i| base[i as usize]).collect());
    drop(base);
    let lane = Lane::new(&sites.positions, luma, order, meter)?;
    if let Some(wet) = request.wet {
        // Read in keyed order over the whole photo: a long pass, checked for a stop.
        for (j, &position) in lane.positions.iter().enumerate() {
            if j % STOP_CHECK == 0 {
                meter.check()?;
            }
            if wet[position as usize] {
                costs.forbid(j);
            }
        }
    }
    meter.check()?;
    tuning.adjust(&mut costs, &lane.values, &lane.positions, luma);
    let balanced = if tuning.rounds() > 0 {
        // A frequency is below 64.
        let modes: Vec<u8> = lane
            .positions
            .iter()
            .map(|&p| (p as usize % BLOCK) as u8)
            .collect();
        Some(balance(
            &mut costs,
            &lane.values,
            &modes,
            request.coder,
            (request.bits as f64, tuning.rounds()),
            meter,
        )?)
    } else {
        None
    };
    // The ternary coder picks each direction, so its prices can favour changes that keep the
    // length; the binary coder leaves directions to the record behind it.
    if request.keep_length && request.coder == Coder::Ternary {
        let bits = jpeg.site_bits(luma, &lane.positions, meter)?;
        crate::length::steer(
            &mut costs,
            &bits,
            request.bits,
            (request.run.settings.workers, meter),
        )?;
    }
    Ok(Prepared {
        lane,
        costs,
        base: kept_base,
        balanced,
        opened,
    })
}
