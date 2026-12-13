//! ShadowNAV engine: zero-float, i128 fixed-point accounting for PE
//! waterfalls, LBO debt and continuation-fund elections.
#![forbid(unsafe_code)]

pub mod continuation;
pub mod date;
pub mod error;
pub mod fixed;
pub mod json;
pub mod lbo;
pub mod metrics;
pub mod plan;
pub mod scenario;
pub mod waterfall;
pub mod xirr;
