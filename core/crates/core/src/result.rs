//! The result of an analysis, as stored next to the recording and sent to the page. It has numbers and identifiers
//! only, and no sentence.

use std::collections::BTreeMap;
use std::io::Read;

use serde::Serialize;

use crate::Error;
use crate::analyses::{self, Data, Parameters};
use crate::findings::{self, Finding};
use crate::recording::{Context, Quality, Recording, Warning};

/// To increase when a field is removed or changes its meaning. Adding a field does not change it
pub const SCHEMA: u32 = 1;

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub schema: u32,
    pub core_version: &'static str,
    pub context: Context,
    /// The end of the recording is missing
    pub truncated: bool,
    pub quality: Quality,
    pub warnings: Vec<Warning>,
    pub parameters: Parameters,
    /// Main values, to follow them in the history. A name never changes its meaning
    pub summary: BTreeMap<&'static str, f64>,
    pub findings: Vec<Finding>,
    /// Identifiers of all the detectors that could check this result, so that "nothing found" has a meaning
    pub checks_run: Vec<&'static str>,
    pub data: Data,
}

/// Read a recording, run the computation chosen by the parameters, then the detectors
pub fn analyze(content: impl Read, parameters: Parameters) -> Result<Report, Error> {
    let mut recording = Recording::open(content)?;
    let data = analyses::compute(&mut recording, &parameters)?;
    let (findings, checks_run) = findings::run(&findings::Input { context: &recording.context, data: &data });
    Ok(Report {
        schema: SCHEMA,
        core_version: env!("CARGO_PKG_VERSION"),
        truncated: recording.is_truncated(),
        quality: recording.quality,
        warnings: recording.quality.warnings(),
        context: recording.context,
        parameters,
        summary: data.summary(),
        findings,
        checks_run,
        data,
    })
}
