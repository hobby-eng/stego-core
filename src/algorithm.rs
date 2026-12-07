//! The coding algorithms: cost models and syndrome codes. They work on quantized coefficients
//! only and never read or write a file; the detectability measurements use them directly.

#[cfg(feature = "jpeg")]
pub mod jcrfw;
#[cfg(feature = "jpeg")]
pub mod jmipod;
#[cfg(feature = "jpeg")]
pub mod juniward;
pub mod model;
#[cfg(feature = "jpeg")]
pub mod policy;
pub mod stc;
#[cfg(feature = "jpeg")]
pub mod uerd;
pub mod wetpaper;
