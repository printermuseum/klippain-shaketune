//! Analysis of the accelerometer recordings made by Shake&Tune.
//!
//! This crate has no access to files, network or clock. Its layers, each one using only the ones before it:
//!
//! 1. [`dsp`]: signal processing on plain numbers; [`shapers`]: the input shapers of each host
//! 2. [`recording`]: what was measured, whatever the format of the file
//! 3. [`live`]: the spectrum during a test

pub mod compact;
pub mod dsp;
mod error;
pub mod live;
pub mod recording;
pub mod shapers;

pub use error::Error;
