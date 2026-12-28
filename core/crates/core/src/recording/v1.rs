//! Files of versions 5 to 7: a Zstandard compressed text file with one JSON object per line and per measurement. This
//! is the only place that reads information from the names of the measurements.

use std::io::{BufRead, BufReader};

use ruzstd::decoding::FrameDecoder;
use ruzstd::decoding::StreamingDecoder;
use serde::Deserialize;

use super::{Axis, Belt, Details, Measurement, Sample, Subject, invalid_file};
use crate::Error;

const BUFFER_SIZE: usize = 1 << 16;

#[derive(Deserialize)]
struct Line {
    name: String,
    samples: Vec<Sample>,
    #[serde(flatten)]
    details: Details,
}

pub(super) struct Reader<'a> {
    lines: BufReader<StreamingDecoder<Box<dyn BufRead + 'a>, FrameDecoder>>,
}

impl<'a> Reader<'a> {
    pub(super) fn open(content: Box<dyn BufRead + 'a>) -> Result<Self, Error> {
        let decoder = StreamingDecoder::new(content).map_err(invalid_file)?;
        Ok(Self { lines: BufReader::with_capacity(BUFFER_SIZE, decoder) })
    }

    pub(super) fn next_measurement(&mut self) -> Result<Option<(Measurement, Details)>, Error> {
        let mut line = Vec::new();
        while self.lines.read_until(b'\n', &mut line).map_err(invalid_file)? > 0 {
            if line.trim_ascii().is_empty() {
                line.clear();
                continue;
            }
            let Line { name, samples, mut details } = serde_json::from_slice(&line).map_err(invalid_file)?;
            let steady_periods = details.steady_periods.take();
            return Ok(Some((
                Measurement { subject: subject_from_name(&name), name, samples, steady_periods },
                details,
            )));
        }
        Ok(None)
    }
}

/// Names look like "axis_X_20261228_120000", "belt_A_20261228_120000" or "vib_an45_00sp3_50_20261228_120000"
fn subject_from_name(name: &str) -> Subject {
    let mut parts = name.split('_');
    let (kind, tested) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default().to_uppercase());
    match (kind, tested.as_str()) {
        ("belt", "A") | ("staticfreq", "A") => Subject::Belt(Belt::A),
        ("belt", "B") | ("staticfreq", "B") => Subject::Belt(Belt::B),
        ("belt", "X") => Subject::Belt(Belt::X),
        ("belt", "Z") => Subject::Belt(Belt::Z),
        ("axis" | "axesmap" | "staticfreq", "X") => Subject::Axis(Axis::X),
        ("axis" | "axesmap" | "staticfreq", "Y") => Subject::Axis(Axis::Y),
        ("axis" | "axesmap" | "staticfreq", "Z") => Subject::Axis(Axis::Z),
        _ => speed_from_name(name).unwrap_or(Subject::Unknown),
    }
}

fn speed_from_name(name: &str) -> Option<Subject> {
    let (_, text) = name.split_once("_an")?;
    let (angle, rest) = parse_decimal(text)?;
    let (speed, _) = parse_decimal(rest.strip_prefix("sp")?)?;
    Some(Subject::Speed { angle, speed })
}

/// Read a number whose decimal separator is an underscore. Return it with the rest of the text
fn parse_decimal(text: &str) -> Option<(f64, &str)> {
    let split_digits = |text: &str| text.find(|c: char| !c.is_ascii_digit()).unwrap_or(text.len());
    let (integer, rest) = text.split_at(split_digits(text));
    let rest = rest.strip_prefix('_')?;
    let (decimals, rest) = rest.split_at(split_digits(rest));
    if integer.is_empty() || decimals.is_empty() {
        return None;
    }
    let number: f64 = format!("{integer}.{decimals}").parse().ok()?;
    number.is_finite().then_some((number, rest))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subjects_are_read_from_the_names() {
        for (name, subject) in [
            ("axis_X_20261228_120000", Subject::Axis(Axis::X)),
            ("axesmap_z_20261228_120000", Subject::Axis(Axis::Z)),
            ("staticfreq_B_20261228_120000", Subject::Belt(Belt::B)),
            ("belt_Z", Subject::Belt(Belt::Z)),
            ("vib_an45_00sp3_50_20261227_170000", Subject::Speed { angle: 45.0, speed: 3.5 }),
            ("vib_an22_50sp120_25", Subject::Speed { angle: 22.5, speed: 120.25 }),
        ] {
            assert_eq!(subject_from_name(name), subject, "{name}");
        }
        for name in ["", "_an", "axis", "axis_W", "vib_an45_00", "vib_an45sp3_50", "vib_an45_00sp3", "vib_an45_é"] {
            assert_eq!(subject_from_name(name), Subject::Unknown, "{name}");
        }
    }
}
