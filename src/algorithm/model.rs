//! Shared types between cost models and the coder.

#[cfg(feature = "jpeg")]
use std::borrow::Cow;
use std::fmt;

/// Number of coefficients in one 8×8 block.
pub const BLOCK: usize = 64;

#[cfg(feature = "jpeg")]
/// Quantized luminance DCT coefficients of one JPEG image.
///
/// Layout: block `(by, bx)` starts at `(by * blocks_wide + bx) * 64`; inside a block the
/// coefficient for vertical frequency `u` and horizontal frequency `v` sits at `u * 8 + v`
/// (natural order, not zigzag). `quant` uses the same `u * 8 + v` order.
#[derive(Clone, Debug)]
pub struct DctPlane<'a> {
    /// Number of luminance blocks in each row.
    pub blocks_wide: usize,
    /// Number of luminance block rows.
    pub blocks_high: usize,
    /// Quantized coefficients in block-major, natural frequency order: a photo's own, read in
    /// place, or a plane of their own.
    pub coefficients: Cow<'a, [i16]>,
    /// Nonzero quantization steps in natural frequency order.
    pub quant: [u16; BLOCK],
}

#[cfg(feature = "jpeg")]
impl DctPlane<'_> {
    /// Checks the layout invariants every cost model relies on. Fails with [`CostError::Shape`]
    /// when the coefficients do not fill a non-empty block grid, and with
    /// [`CostError::Quantization`] for a zero quantization step.
    pub fn validate(&self) -> Result<(), CostError> {
        let blocks = self
            .blocks_wide
            .checked_mul(self.blocks_high)
            .ok_or(CostError::Shape)?;
        let coefficients = blocks.checked_mul(BLOCK).ok_or(CostError::Shape)?;
        if blocks == 0 || self.coefficients.len() != coefficients {
            return Err(CostError::Shape);
        }
        if self.quant.contains(&0) {
            return Err(CostError::Quantization);
        }
        Ok(())
    }
}

/// Which changes the policy layer allows for one coefficient.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Permitted {
    /// The coefficient must stay unchanged (wet).
    None,
    /// Only `+1` is allowed.
    Plus,
    /// Only `-1` is allowed.
    Minus,
    /// Both `+1` and `-1` are allowed.
    Both,
}

/// Costs of changing each selected coefficient by `+1` and by `-1`.
///
/// Indexes match the positions a cost model was asked to price. `f64::INFINITY` marks a
/// forbidden change; every other value is finite. Costs are only compared within one image
/// and one payload. Where both changes cost the same, one price is kept for the two.
#[derive(Debug, Default)]
pub struct Costs {
    /// The price of `+1`; where `minus` is `None`, of `-1` too.
    price: Vec<f64>,
    /// The changes allowed at each index.
    open: Vec<Permitted>,
    /// The price of `-1`, once the two differ.
    minus: Option<Vec<f64>>,
}

impl Clone for Costs {
    fn clone(&self) -> Self {
        Self {
            price: self.price.clone(),
            open: self.open.clone(),
            minus: self.minus.clone(),
        }
    }

    /// Copies into the lists already held, without a second allocation.
    fn clone_from(&mut self, source: &Self) {
        self.price.clone_from(&source.price);
        self.open.clone_from(&source.open);
        self.minus.clone_from(&source.minus);
    }
}

impl Costs {
    /// Separate prices of `+1` and `-1`; `None` when the lists differ in length.
    pub fn new(plus: Vec<f64>, minus: Vec<f64>) -> Option<Self> {
        (plus.len() == minus.len()).then(|| Self {
            open: vec![Permitted::Both; plus.len()],
            price: plus,
            minus: Some(minus),
        })
    }

    /// One price for both changes, of which `open` allows some; `None` when the lists differ in
    /// length.
    pub fn shared(price: Vec<f64>, open: Vec<Permitted>) -> Option<Self> {
        (price.len() == open.len()).then_some(Self {
            price,
            open,
            minus: None,
        })
    }

    /// Prices from `(plus, minus)` pairs.
    pub(crate) fn from_pairs(pairs: impl Iterator<Item = (f64, f64)>) -> Self {
        let (plus, minus): (Vec<f64>, Vec<f64>) = pairs.unzip();
        Self {
            open: vec![Permitted::Both; plus.len()],
            price: plus,
            minus: Some(minus),
        }
    }

    /// The number of coefficients.
    pub fn len(&self) -> usize {
        self.price.len()
    }

    /// Whether there are no coefficients.
    pub fn is_empty(&self) -> bool {
        self.price.is_empty()
    }

    /// The costs of `+1` and `-1` at index `i`.
    #[inline]
    pub fn get(&self, i: usize) -> (f64, f64) {
        let plus = self.price[i];
        let minus = self.minus.as_ref().map_or(plus, |minus| minus[i]);
        match self.open[i] {
            Permitted::None => (f64::INFINITY, f64::INFINITY),
            Permitted::Plus => (plus, f64::INFINITY),
            Permitted::Minus => (f64::INFINITY, minus),
            Permitted::Both => (plus, minus),
        }
    }

    /// The cost of `+1` at index `i`.
    #[inline]
    pub fn plus(&self, i: usize) -> f64 {
        self.get(i).0
    }

    /// The cost of `-1` at index `i`.
    #[inline]
    pub fn minus(&self, i: usize) -> f64 {
        self.get(i).1
    }

    /// The costs of `+1` and `-1` in index order.
    pub fn iter(&self) -> impl ExactSizeIterator<Item = (f64, f64)> + '_ {
        (0..self.len()).map(|i| self.get(i))
    }

    /// Forbids both changes at index `i`.
    pub(crate) fn forbid(&mut self, i: usize) {
        self.open[i] = Permitted::None;
    }

    /// Multiplies both prices at index `i` by `factor`; one price for both stays one.
    pub(crate) fn scale(&mut self, i: usize, factor: f64) {
        self.price[i] *= factor;
        if let Some(minus) = &mut self.minus {
            minus[i] *= factor;
        }
    }

    /// The prices of `+1` and `-1`, to change them; from here on they are kept apart. A forbidden
    /// change stays forbidden whatever its price becomes.
    pub(crate) fn prices_mut(&mut self) -> (&mut [f64], &mut [f64]) {
        let minus = self.minus.get_or_insert_with(|| self.price.clone());
        (&mut self.price, minus)
    }

    /// The costs of `+1`, infinite where it is forbidden.
    pub(crate) fn into_plus(mut self) -> Vec<f64> {
        for (price, open) in self.price.iter_mut().zip(&self.open) {
            if matches!(open, Permitted::None | Permitted::Minus) {
                *price = f64::INFINITY;
            }
        }
        self.price
    }
}

#[cfg(feature = "jpeg")]
/// A source of embedding costs.
pub trait CostModel {
    /// Costs for the coefficients the coder will use. `positions` index the plane's coefficients and
    /// `permitted` has one entry each; a forbidden direction must cost infinity. `payload_bits` (framing
    /// included) matters only to model-based costs such as J-MiPOD and J-CRFW. Fails with a
    /// [`CostError`] naming what in the input it refused: the plane's shape or quantization, the
    /// positions and permissions, a payload too large, a coefficient the model does not support,
    /// costs it could not compute, or a stop the host asked for.
    fn costs(
        &self,
        plane: &DctPlane,
        positions: &[u32],
        permitted: &[Permitted],
        payload_bits: f64,
    ) -> Result<Costs, CostError>;
}

/// Why a cost model refused its input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CostError {
    /// Coefficient count does not match the block grid, or the grid is empty.
    Shape,
    /// A quantization step is zero.
    Quantization,
    /// `permitted` does not have one entry per position, or a position is out of range or
    /// repeated.
    Permission,
    /// The payload cannot be carried by the permitted coefficients.
    Payload,
    /// The model got a coefficient it does not support, such as one permitted direction
    /// where the model needs both.
    Unsupported,
    /// The model could not compute finite costs with its required accuracy.
    Computation,
    /// The host asked the job to stop.
    Stopped,
}

impl fmt::Display for CostError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Shape => "the coefficient count does not match the block grid",
            Self::Quantization => "a quantization step is zero",
            Self::Permission => "the permission list does not match the coefficients",
            Self::Payload => "the permitted coefficients cannot carry the payload",
            Self::Unsupported => "the cost model does not support this coefficient policy",
            Self::Computation => "the cost model could not compute accurate finite costs",
            Self::Stopped => "the job was stopped",
        })
    }
}

impl std::error::Error for CostError {}
