//! Which luminance coefficients carry a record and which way each may move. A rule's sites never
//! depend on what a record changes, so the reader finds the same ones: the rules that keep zeros
//! zero and non-zeros non-zero take the non-zero coefficients (or those of magnitude 2 and more),
//! and the rules that may make or remove a zero take every AC position. A move that would need a
//! Huffman code the file lacks is forbidden, so the file keeps its tables.

use crate::StegoError;
use crate::jpeg::{COEFFICIENTS, Jpeg, ZIGZAG};

/// Largest magnitude of an AC coefficient in 8-bit baseline JPEG.
const AC_LIMIT: i32 = 1023;
/// Under [`SiteRule::Ones10`] at most this share of a block's ones may move, in percent.
const ONES_SHARE_PERCENT: usize = 10;
/// One above the highest `u + v` of a block, so that [`SiteRule::Full`] lets every zero move.
const EVERY_FREQUENCY: usize = 15;

/// Which coefficients are sites and how they may move. The detectability measurements decide
/// which one the program recommends; a reader tries every rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SiteRule {
    /// Sites are the coefficients with |q| >= 2; a 2 may only grow.
    Keep2,
    /// Sites are the non-zero coefficients; a 1 may only grow to 2, larger ones move both ways.
    Grow1,
    /// Sites are the non-zero coefficients; ones never change, larger ones move both ways.
    Frozen1,
    /// Every AC coefficient may move by one either way, zeros included: J-UNIWARD as published.
    Full,
    /// As [`SiteRule::Full`], but a zero moves only at the frequencies with `u + v` below 6.
    Hfz6,
    /// As [`SiteRule::Hfz6`], with `u + v` below 8.
    Hfz8,
    /// As [`SiteRule::Hfz6`], with `u + v` below 10.
    Hfz10,
    /// Zeros never grow; a 1 may grow to 2, and in each block the one 1 whose change costs least
    /// may also become 0; larger coefficients move both ways.
    Shrink1,
    /// Zeros never change. In each block at most a tenth of its ones, those whose change costs
    /// least, may grow to 2 or become 0; the other ones stay. Larger coefficients move both ways.
    Ones10,
}

impl SiteRule {
    /// Every rule, in the order a reader tries them.
    pub const ALL: [Self; 9] = [
        Self::Frozen1,
        Self::Grow1,
        Self::Keep2,
        Self::Full,
        Self::Hfz6,
        Self::Hfz8,
        Self::Hfz10,
        Self::Shrink1,
        Self::Ones10,
    ];

    /// The rule's short name, as the measurements and reports name it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Keep2 => "keep2",
            Self::Grow1 => "grow1",
            Self::Frozen1 => "frozen1",
            Self::Full => "full",
            Self::Hfz6 => "hfz6",
            Self::Hfz8 => "hfz8",
            Self::Hfz10 => "hfz10",
            Self::Shrink1 => "shrink1",
            Self::Ones10 => "ones10",
        }
    }

    /// The rule of a short name, as [`SiteRule::name`] gives it.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|rule| rule.name() == name)
    }

    /// One sentence on the rule for the advanced view.
    #[must_use]
    pub const fn description(self) -> &'static str {
        match self {
            Self::Keep2 => "Only coefficients of magnitude 2 or more change, and a 2 only grows.",
            Self::Grow1 => "Every non-zero coefficient may change; a 1 only grows to 2.",
            Self::Frozen1 => "Coefficients of magnitude 2 or more change; ones and zeros never do.",
            Self::Full => "Every coefficient may change, zeros included, as published J-UNIWARD.",
            Self::Hfz6 => "As full, but zeros change only at the six lowest frequency bands.",
            Self::Hfz8 => "As full, but zeros change only at the eight lowest frequency bands.",
            Self::Hfz10 => "As full, but zeros change only at the ten lowest frequency bands.",
            Self::Shrink1 => "Zeros never grow; ones may grow, and one per block may become zero.",
            Self::Ones10 => {
                "Zeros never change; at most a tenth of each block's ones may change, either way."
            }
        }
    }

    /// The byte that binds the rule into a record's associated data.
    pub(crate) const fn id(self) -> u8 {
        match self {
            Self::Keep2 => 1,
            Self::Grow1 => 2,
            Self::Frozen1 => 3,
            Self::Full => 4,
            Self::Hfz6 => 5,
            Self::Hfz8 => 6,
            Self::Hfz10 => 7,
            Self::Shrink1 => 8,
            Self::Ones10 => 9,
        }
    }

    /// Whether a record may make or remove a zero, which changes the runs the Huffman symbols
    /// carry.
    pub(crate) const fn changes_runs(self) -> bool {
        !matches!(self, Self::Keep2 | Self::Grow1 | Self::Frozen1)
    }

    /// A zero may move only at frequencies `u + v` below this.
    const fn zero_band(self) -> usize {
        match self {
            Self::Full => EVERY_FREQUENCY,
            Self::Hfz6 => 6,
            Self::Hfz8 => 8,
            Self::Hfz10 => 10,
            Self::Keep2 | Self::Grow1 | Self::Frozen1 | Self::Shrink1 | Self::Ones10 => 0,
        }
    }

    fn is_site(self, q: i32) -> bool {
        match self {
            Self::Keep2 => q.abs() >= 2,
            Self::Grow1 | Self::Frozen1 => q != 0,
            Self::Full | Self::Hfz6 | Self::Hfz8 | Self::Hfz10 | Self::Shrink1 | Self::Ones10 => {
                true
            }
        }
    }

    /// Whether `q` at the natural-order position `mode` of its block may become `v`, before the
    /// ones that [`Sites::open_ones`] opens by their cost.
    fn allows(self, q: i32, v: i32, mode: usize) -> bool {
        v.abs() <= AC_LIMIT
            && match self {
                Self::Keep2 => v != 0 && (q.abs() > 2 || v.abs() > q.abs()),
                Self::Grow1 => v != 0 && (q.abs() > 1 || v.abs() > q.abs()),
                Self::Frozen1 | Self::Ones10 => v != 0 && q.abs() >= 2,
                Self::Shrink1 => q != 0 && v != 0,
                Self::Full | Self::Hfz6 | Self::Hfz8 | Self::Hfz10 => {
                    q != 0 || mode / 8 + mode % 8 < self.zero_band()
                }
            }
    }

    /// Whether the rule opens some of a block's ones by their cost.
    const fn opens_ones(self) -> bool {
        matches!(self, Self::Shrink1 | Self::Ones10)
    }

    /// How many of a block's `ones` (at most 63) the rule opens by their cost.
    const fn ones_to_open(self, ones: usize) -> usize {
        match self {
            Self::Shrink1 => 1,
            Self::Ones10 => ones * ONES_SHARE_PERCENT / 100,
            _ => 0,
        }
    }
}

/// Refuses with [`StegoError::HuffmanTable`] a photo whose luminance table cannot code what `rule`
/// does: a rule that changes runs of zeros changes the symbols around each move too, so it needs a
/// table that codes every run and size. A photo under another rule only loses the single moves
/// its table lacks.
pub(crate) fn check_table(jpeg: &Jpeg, rule: SiteRule) -> Result<(), StegoError> {
    if rule.changes_runs() && !jpeg.luma_table_complete() {
        return Err(StegoError::HuffmanTable);
    }
    Ok(())
}

/// How many sites of a photo a record may change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Moves {
    /// The sites with an allowed direction, and under [`SiteRule::Ones10`] the tenth of each
    /// block's ones it opens by price. The room of a photo and the writers' checks count these; a
    /// site that can never change carries nothing.
    pub movable: usize,
    /// Those that may go either way, the ones a rule opens by price left out.
    pub two_way: usize,
}

/// The sites of a photo under one rule, in raster order of the full luminance blocks.
pub(crate) struct Sites {
    /// Indexes into the luminance plane, which admission keeps below 2^32 coefficients.
    pub positions: Vec<u32>,
    /// Non-zero AC coefficients of the full blocks, the base of the bits-per-nonzero-AC rate.
    pub nonzero_ac: usize,
}

impl Sites {
    /// The sites of `luma` under `rule`; the reader passes the changed plane, the writer the
    /// original, and both get the same list.
    pub(crate) fn find(jpeg: &Jpeg, luma: &[i16], rule: SiteRule) -> Self {
        let (wide, high) = jpeg.frame().full_blocks();
        let stride = jpeg.frame().components[0].stride;
        let mut positions = Vec::new();
        let mut nonzero_ac = 0;
        for by in 0..high {
            for bx in 0..wide {
                let base = (by * stride + bx) * COEFFICIENTS;
                for mode in 1..COEFFICIENTS {
                    let q = i32::from(luma[base + mode]);
                    nonzero_ac += usize::from(q != 0);
                    if rule.is_site(q) {
                        // Admission keeps the luminance below 2^32 coefficients.
                        positions.push((base + mode) as u32);
                    }
                }
            }
        }
        Self {
            positions,
            nonzero_ac,
        }
    }

    /// Allowed directions `(plus, minus)` of every site of the original `luma`, before the ones
    /// that [`Sites::open_ones`] opens. Fails as [`check_table`] does.
    pub(crate) fn directions(
        &self,
        jpeg: &Jpeg,
        luma: &[i16],
        rule: SiteRule,
    ) -> Result<Vec<(bool, bool)>, StegoError> {
        check_table(jpeg, rule)?;
        if rule.changes_runs() {
            return Ok(self
                .positions
                .iter()
                .map(|&position| {
                    let (q, mode) = (
                        i32::from(luma[position as usize]),
                        position as usize % COEFFICIENTS,
                    );
                    (rule.allows(q, q + 1, mode), rule.allows(q, q - 1, mode))
                })
                .collect());
        }
        let runs = zero_runs(luma);
        Ok(self
            .positions
            .iter()
            .map(|&position| {
                let (q, mode) = (
                    i32::from(luma[position as usize]),
                    position as usize % COEFFICIENTS,
                );
                let run = usize::from(runs[position as usize]);
                let ok = |v: i32| rule.allows(q, v, mode) && jpeg.luma_codes(run, v);
                (ok(q + 1), ok(q - 1))
            })
            .collect())
    }

    /// The sites a record may change in `luma`.
    pub(crate) fn moves(
        &self,
        jpeg: &Jpeg,
        luma: &[i16],
        rule: SiteRule,
    ) -> Result<Moves, StegoError> {
        let directions = self.directions(jpeg, luma, rule)?;
        let [movable, _] = self.movable_by(luma, rule, &directions, |_| false);
        Ok(Moves {
            movable,
            two_way: directions.iter().filter(|&&(up, down)| up && down).count(),
        })
    }

    /// [`Moves::movable`] of `luma`.
    pub(crate) fn movable(
        &self,
        jpeg: &Jpeg,
        luma: &[i16],
        rule: SiteRule,
    ) -> Result<usize, StegoError> {
        self.moves(jpeg, luma, rule).map(|moves| moves.movable)
    }

    /// [`Sites::movable`] counted apart for the rest of the sites and those `outside` marks:
    /// `[rest, outside]`. Which ones [`SiteRule::Ones10`] opens depends on prices, so each side
    /// counts its ones up to the block's whole share: a bound before any model runs, exact for
    /// every other rule.
    pub(crate) fn movable_by(
        &self,
        luma: &[i16],
        rule: SiteRule,
        directions: &[(bool, bool)],
        outside: impl Fn(usize) -> bool,
    ) -> [usize; 2] {
        let mut counts = [0_usize; 2];
        // Sites come block by block; the ones of each block are one stretch.
        let mut start = 0;
        while start < self.positions.len() {
            let block = self.positions[start] as usize / COEFFICIENTS;
            let end = start
                + self.positions[start..]
                    .iter()
                    .take_while(|&&p| p as usize / COEFFICIENTS == block)
                    .count();
            let mut ones = [0_usize; 2];
            for (i, &(up, down)) in directions.iter().enumerate().take(end).skip(start) {
                let side = usize::from(outside(i));
                counts[side] += usize::from(up || down);
                ones[side] += usize::from(luma[self.positions[i] as usize].abs() == 1);
            }
            if rule == SiteRule::Ones10 {
                let share = rule.ones_to_open(ones[0] + ones[1]);
                counts[0] += ones[0].min(share);
                counts[1] += ones[1].min(share);
            }
            start = end;
        }
        counts
    }

    /// The sites a cost model prices: those that may move, and under a rule that opens ones by
    /// their cost every one, so that the cheapest can be found.
    pub(crate) fn priced(
        &self,
        luma: &[i16],
        rule: SiteRule,
        directions: &[(bool, bool)],
    ) -> Vec<bool> {
        self.positions
            .iter()
            .zip(directions)
            .map(|(&position, &(up, down))| {
                up || down || (rule.opens_ones() && luma[position as usize].abs() == 1)
            })
            .collect()
    }

    /// Opens the ones that `rule` lets move by their model `costs` (one per site): under
    /// [`SiteRule::Shrink1`] the cheapest one of each block may also become 0, under
    /// [`SiteRule::Ones10`] the cheapest tenth of each block's ones, rounded down, may move either
    /// way. Equal costs go to the earlier site. Other rules open nothing.
    /// Returns the positions it opened, so that a second record of the same photo can open the
    /// same ones and no others ([`Sites::open_listed`]).
    pub(crate) fn open_ones(
        &self,
        luma: &[i16],
        rule: SiteRule,
        costs: &[f64],
        directions: &mut [(bool, bool)],
    ) -> Vec<u32> {
        let mut opened = Vec::new();
        if !rule.opens_ones() {
            return opened;
        }
        let is_one = |i: usize| luma[self.positions[i] as usize].abs() == 1;
        // Sites come block by block, so the ones of a block are one stretch of the list.
        let mut start = 0;
        while start < self.positions.len() {
            let block = self.positions[start] as usize / COEFFICIENTS;
            let end = start
                + self.positions[start..]
                    .iter()
                    .take_while(|&&p| p as usize / COEFFICIENTS == block)
                    .count();
            let ones = (start..end).filter(|&i| is_one(i)).count();
            let mut open: Vec<usize> = (start..end)
                .filter(|&i| is_one(i) && costs[i].is_finite())
                .collect();
            open.sort_by(|&a, &b| costs[a].total_cmp(&costs[b]).then(a.cmp(&b)));
            open.truncate(rule.ones_to_open(ones));
            for i in open {
                open_one(luma[self.positions[i] as usize], rule, &mut directions[i]);
                opened.push(self.positions[i]);
            }
            start = end;
        }
        opened
    }

    /// Opens the ones at `positions` that are still ones in `luma`, as [`Sites::open_ones`]
    /// chose them for an earlier record of the photo: the rule's share of each block holds for
    /// both records together.
    pub(crate) fn open_listed(
        &self,
        luma: &[i16],
        rule: SiteRule,
        positions: &[u32],
        directions: &mut [(bool, bool)],
    ) {
        for &position in positions {
            if luma[position as usize].abs() == 1
                && let Ok(i) = self.positions.binary_search(&position)
            {
                open_one(luma[position as usize], rule, &mut directions[i]);
            }
        }
    }
}

/// Opens one `q` of ±1 toward zero, and under [`SiteRule::Ones10`] away from it too.
fn open_one(q: i16, rule: SiteRule, (up, down): &mut (bool, bool)) {
    // Toward zero is −1 for a +1 and +1 for a −1; away from it the other way.
    let (toward, away) = if q > 0 { (down, up) } else { (up, down) };
    *toward = true;
    if rule == SiteRule::Ones10 {
        *away = true;
    }
}

/// For every coefficient, the zeros before it in zigzag order since the previous non-zero
/// coefficient of its block: the run its Huffman symbol carries.
fn zero_runs(luma: &[i16]) -> Vec<u8> {
    let mut runs = vec![0_u8; luma.len()];
    for (block, out) in luma
        .as_chunks::<COEFFICIENTS>()
        .0
        .iter()
        .zip(runs.as_chunks_mut::<COEFFICIENTS>().0)
    {
        let mut run = 0_u8;
        for &index in &ZIGZAG[1..] {
            out[index] = run;
            run = if block[index] == 0 { run + 1 } else { 0 };
        }
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_allowed_move_keeps_the_site_set_so_the_reader_finds_it() {
        for rule in SiteRule::ALL {
            for mode in 1..COEFFICIENTS {
                for q in -5..=5 {
                    for v in [q - 1, q + 1] {
                        if rule.is_site(q) && rule.allows(q, v, mode) {
                            assert!(rule.is_site(v), "{} {q} -> {v}", rule.name());
                        }
                    }
                }
            }
            // A rule that keeps zeros and non-zeros apart never takes a zero as a site.
            assert_eq!(rule.is_site(0), rule.changes_runs(), "{}", rule.name());
        }
    }

    #[test]
    fn the_rules_move_zeros_ones_and_twos_as_named() {
        use SiteRule::{Frozen1, Full, Grow1, Hfz6, Keep2, Ones10, Shrink1};
        assert!(!Frozen1.allows(1, 2, 1));
        assert!(Frozen1.allows(2, 1, 1));
        assert!(Grow1.allows(-1, -2, 1));
        assert!(!Grow1.allows(1, 0, 1));
        assert!(!Keep2.allows(2, 1, 1));
        assert!(Keep2.allows(-2, -3, 1));
        assert!(!Keep2.allows(1023, 1024, 1));
        // Natural position 1 is (u, v) = (0, 1); 63 is (7, 7).
        assert!(Full.allows(0, 1, 63) && Full.allows(1, 0, 63));
        assert!(Hfz6.allows(0, -1, 1) && !Hfz6.allows(0, 1, 63));
        assert!(Hfz6.allows(1, 0, 63));
        assert!(Shrink1.allows(1, 2, 1) && !Shrink1.allows(1, 0, 1) && !Shrink1.allows(0, 1, 1));
        assert!(!Ones10.allows(1, 2, 1) && !Ones10.allows(1, 0, 1) && Ones10.allows(2, 1, 1));
    }

    #[test]
    fn every_rule_has_its_own_name_and_byte() {
        for rule in SiteRule::ALL {
            assert_eq!(SiteRule::named(rule.name()), Some(rule));
            let same_byte = SiteRule::ALL.iter().filter(|r| r.id() == rule.id()).count();
            assert_eq!(same_byte, 1, "{}", rule.name());
        }
        assert_eq!(SiteRule::named("hfz7"), None);
    }

    #[test]
    fn movable_by_splits_the_count_and_bounds_each_side_under_ones10() {
        // Two blocks: 25 ones and five threes, then 12 minus ones.
        let mut luma = vec![0_i16; 2 * COEFFICIENTS];
        luma[1..=25].fill(1);
        luma[26..=30].fill(3);
        luma[COEFFICIENTS + 1..=COEFFICIENTS + 12].fill(-1);
        let sites = Sites {
            positions: (1..COEFFICIENTS)
                .chain(COEFFICIENTS + 1..2 * COEFFICIENTS)
                .map(|p| p as u32)
                .collect(),
            nonzero_ac: 42,
        };
        let directions_of = |rule: SiteRule| -> Vec<(bool, bool)> {
            sites
                .positions
                .iter()
                .map(|&p| {
                    let p = p as usize;
                    let (q, mode) = (i32::from(luma[p]), p % COEFFICIENTS);
                    (rule.allows(q, q + 1, mode), rule.allows(q, q - 1, mode))
                })
                .collect()
        };
        for rule in SiteRule::ALL {
            let directions = directions_of(rule);
            let directional = directions.iter().filter(|&&(up, down)| up || down).count();
            // A tenth of 25 ones and of 12, rounded down.
            let opened = if rule == SiteRule::Ones10 { 2 + 1 } else { 0 };
            let whole = sites.movable_by(&luma, rule, &directions, |_| false);
            assert_eq!(whole, [directional + opened, 0], "{}", rule.name());
            let [a, b] = sites.movable_by(&luma, rule, &directions, |i| i.is_multiple_of(3));
            assert!(a + b >= whole[0], "{}", rule.name());
        }
        // Whatever the prices, the ones ones10 opens on each side stay within that side's bound.
        let rule = SiteRule::Ones10;
        let outside = |i: usize| i.is_multiple_of(2);
        let directions = directions_of(rule);
        let bound = sites.movable_by(&luma, rule, &directions, outside);
        for seed in 0..20_usize {
            let costs: Vec<f64> = (0..sites.positions.len())
                .map(|i| ((i * 7919 + seed * 104_729) % 1000) as f64)
                .collect();
            let mut open = directions.clone();
            sites.open_ones(&luma, rule, &costs, &mut open);
            let mut actual = [0_usize; 2];
            for (i, &(up, down)) in open.iter().enumerate() {
                actual[usize::from(outside(i))] += usize::from(up || down);
            }
            assert!(
                actual[0] <= bound[0] && actual[1] <= bound[1],
                "{actual:?} {bound:?}"
            );
        }
    }

    /// One block of sites at every AC position with the given values.
    fn one_block(values: &[(usize, i16)]) -> (Sites, Vec<i16>) {
        let mut luma = vec![0_i16; COEFFICIENTS];
        for &(position, value) in values {
            luma[position] = value;
        }
        let sites = Sites {
            positions: (1..COEFFICIENTS).map(|p| p as u32).collect(),
            nonzero_ac: values.len(),
        };
        (sites, luma)
    }

    #[test]
    fn shrink1_opens_the_cheapest_one_of_a_block_toward_zero() {
        let (sites, luma) = one_block(&[(1, 1), (2, -1), (3, 1), (4, 5)]);
        let mut directions: Vec<(bool, bool)> = sites
            .positions
            .iter()
            .map(|&p| {
                let p = p as usize;
                let q = i32::from(luma[p]);
                (
                    SiteRule::Shrink1.allows(q, q + 1, p),
                    SiteRule::Shrink1.allows(q, q - 1, p),
                )
            })
            .collect();
        let mut costs = vec![9.0; sites.positions.len()];
        // Position 2 (the −1) is the cheapest one; site index = position − 1.
        costs[1] = 1.0;
        sites.open_ones(&luma, SiteRule::Shrink1, &costs, &mut directions);
        assert_eq!(directions[1], (true, true));
        assert_eq!(directions[0], (true, false));
        assert_eq!(directions[2], (true, false));
    }

    #[test]
    fn ones10_opens_a_tenth_of_a_block_s_ones_and_no_more() {
        // Twenty-five ones: two of them, the cheapest, open both ways.
        let values: Vec<(usize, i16)> = (1..=25).map(|p| (p, 1)).collect();
        let (sites, luma) = one_block(&values);
        let mut directions = vec![(false, false); sites.positions.len()];
        let costs: Vec<f64> = (0..sites.positions.len())
            .map(|i| 100.0 - i as f64)
            .collect();
        sites.open_ones(&luma, SiteRule::Ones10, &costs, &mut directions);
        let open: Vec<usize> = (0..directions.len())
            .filter(|&i| directions[i] != (false, false))
            .collect();
        assert_eq!(open, [23, 24]);
        assert!(open.iter().all(|&i| directions[i] == (true, true)));
        // Nine ones are fewer than ten: none opens.
        let (sites, luma) = one_block(&(1..=9).map(|p| (p, -1)).collect::<Vec<_>>());
        let mut directions = vec![(false, false); sites.positions.len()];
        sites.open_ones(&luma, SiteRule::Ones10, &[1.0; 63], &mut directions);
        assert!(directions.iter().all(|&d| d == (false, false)));
    }

    #[test]
    fn a_second_record_opens_only_the_ones_the_first_chose() {
        let (sites, mut luma) = one_block(&[(1, 1), (2, -1), (3, 1)]);
        let base = |luma: &[i16]| -> Vec<(bool, bool)> {
            sites
                .positions
                .iter()
                .map(|&p| {
                    let p = p as usize;
                    let q = i32::from(luma[p]);
                    (
                        SiteRule::Shrink1.allows(q, q + 1, p),
                        SiteRule::Shrink1.allows(q, q - 1, p),
                    )
                })
                .collect()
        };
        let mut costs = vec![9.0; sites.positions.len()];
        costs[0] = 1.0;
        let mut first = base(&luma);
        let opened = sites.open_ones(&luma, SiteRule::Shrink1, &costs, &mut first);
        assert_eq!(opened, [1]);
        // The first record took that one to zero: the second opens no other one of the block.
        luma[1] = 0;
        let mut second = base(&luma);
        let before = second.clone();
        sites.open_listed(&luma, SiteRule::Shrink1, &opened, &mut second);
        assert_eq!(second, before);
        // Had the first record left it, the second could take it.
        luma[1] = 1;
        let mut third = base(&luma);
        sites.open_listed(&luma, SiteRule::Shrink1, &opened, &mut third);
        assert_eq!(third[0], (true, true));
        assert_eq!(third[1], (false, true));
    }

    #[test]
    fn runs_count_zeros_since_the_last_nonzero_in_zigzag_order() {
        let mut block = vec![0_i16; COEFFICIENTS];
        // Zigzag positions 1, 2 and 5 hold natural indexes 1, 8 and 2.
        block[1] = 3;
        block[2] = -1;
        let runs = zero_runs(&block);
        assert_eq!(runs[1], 0);
        assert_eq!(runs[2], 3);
    }
}
