//! Checks that a recording is always read or refused, without any panic
#![allow(clippy::unwrap_used, clippy::panic)]

mod common;

use common::{cases, compress, create_samples, sweep, write_stdata, write_stream};
use serde_json::json;
use shaketune_core::live::{Frame, Live};
use shaketune_core::recording::{Axis, Belt, ChunkReader, Measurement, Recording, Subject};
use shaketune_core::{Error, Parameters, analyze};

const CURRENT_FILE: &[u8] = include_bytes!("references/v7.1.stdata");
const OLD_FILE: &[u8] = include_bytes!("references/v6.stdata");

fn read(content: &[u8]) -> Result<Vec<Measurement>, Error> {
    let mut recording = Recording::open(content)?;
    let mut measurements = Vec::new();
    while let Some(measurement) = recording.next_measurement()? {
        measurements.push(measurement);
    }
    Ok(measurements)
}

fn parameters(kind: &str) -> Parameters {
    serde_json::from_value(json!({ "kind": kind })).unwrap()
}

fn error_code(content: &[u8], kind: &str) -> &'static str {
    analyze(content, parameters(kind)).unwrap_err().code()
}

/// A recording of the current version, made of one measurement with these samples
fn with_samples(samples: &[[f64; 4]]) -> Vec<u8> {
    compress(&json!({ "name": "axis_X_20261228_120000", "samples": samples }).to_string())
}

/// Vibrations of 50 Hz during this number of samples
fn vibration(count: usize) -> Vec<[f64; 4]> {
    let sample = |i: usize| {
        let time = i as f64 / 3200.0;
        [100.0 + time, 1000.0 * (std::f64::consts::TAU * 50.0 * time).sin(), 0.0, 9800.0]
    };
    (0..count).map(sample).collect()
}

#[test]
fn all_the_details_are_read() {
    let mut recording = Recording::open(CURRENT_FILE).unwrap();
    let measurement = recording.next_measurement().unwrap().unwrap();
    assert_eq!(measurement.subject, Subject::Belt(Belt::A));
    assert_eq!(measurement.samples, [[100.0, 1.5, -2.25, 9806.65], [100.0003125, 0.1, 1e-3, -4.0]]);
    assert_eq!(measurement.steady_periods, Some(vec![[100.0, 100.1], [100.2, 100.3]]));
    assert_eq!(recording.context.shaketune_version.as_deref(), Some("v7.1.0"));
    assert_eq!(recording.context.printer["limits"]["max_velocity"], 300.0);
    assert_eq!(recording.context.test["mode"], "SWEEPING");
    assert_eq!(recording.next_measurement().unwrap().unwrap().subject, Subject::Belt(Belt::B));
    assert_eq!(recording.next_measurement(), Ok(None));
    assert_eq!((recording.quality.total, recording.quality.overflows), (4, 4));
}

#[test]
fn files_of_previous_versions_are_read() {
    let measurements = read(OLD_FILE).unwrap();
    assert_eq!(measurements.len(), 2);
    assert_eq!(measurements[0].samples.len(), 2);
    assert_eq!(measurements[0].steady_periods, None);
}

#[test]
fn both_formats_give_the_same_measurements() {
    let case = cases().into_iter().find(|case| case.name.starts_with("vibrations_profile")).unwrap();
    let descriptions = &case.recordings[..3];
    let old = read(&write_stdata(descriptions)).unwrap();
    assert_eq!(old, read(&write_stream(&json!({}), descriptions)).unwrap());
    assert_eq!(old.len(), 3);
    assert!(old[0].steady_periods.is_some());
}

#[test]
fn truncated_or_corrupt_old_files_are_refused() {
    for file in [CURRENT_FILE, OLD_FILE] {
        for length in 0..file.len() {
            assert!(matches!(read(&file[..length]), Err(Error::InvalidFile(_))), "{length} bytes");
        }
        for position in 0..file.len() * 8 {
            let mut corrupt = file.to_vec();
            corrupt[position / 8] ^= 1 << (position % 8);
            let _ = read(&corrupt);
        }
    }
}

#[test]
fn invalid_contents_are_refused() {
    for text in [
        "not json",
        "{}",
        r#"{"name": "a"}"#,
        r#"{"name": "a", "samples": null}"#,
        r#"{"name": "a", "samples": [[1, 2, 3]]}"#,
        r#"{"name": "a", "samples": [[1, 2, 3, NaN]]}"#,
        r#"{"name": "a", "samples": [[1, 2, 3, 1e999]]}"#,
        r#"{"name": "a", "samples": [[1, 2, 3, 4]"#,
        r#"{"name": "a", "samples": [], "steady_periods": [[1]]}"#,
    ] {
        assert!(matches!(read(&compress(text)), Err(Error::InvalidFile(_))), "{text}");
    }
    let start = "{\"chunk\":\"start\",\"format\":2}\n";
    for text in [
        "",
        "text",
        "{}\n",
        "{\"chunk\":\"end\"}\n",
        "{\"chunk\":\"start\",\"format\":3}\n",
        &format!("{start}{{\"chunk\":\"samples\",\"count\":0}}\n"),
        &format!("{start}{{\"chunk\":\"future\"}}\n"),
    ] {
        assert!(matches!(read(text.as_bytes()), Err(Error::InvalidFile(_))), "{text}");
    }
}

#[test]
fn the_host_is_known_from_the_details_of_the_printer() {
    for (content, host) in [(CURRENT_FILE, Some("kalico")), (OLD_FILE, None)] {
        let mut recording = Recording::open(content).unwrap();
        recording.next_measurement().unwrap();
        assert_eq!(recording.context.host.as_deref(), host);
    }
}

#[test]
fn empty_lines_and_unknown_details_are_ignored() {
    let text = "\n{\"name\": \"a\", \"samples\": [[1, 2, 3, 4]], \"future\": {\"b\": 1}}\n \n";
    let measurements = read(&compress(text)).unwrap();
    assert_eq!(measurements.len(), 1);
    assert_eq!(measurements[0].subject, Subject::Unknown);
    assert_eq!(read(&compress("")), Ok(vec![]));
}

#[test]
fn a_stream_cut_anywhere_keeps_its_complete_samples() {
    let case = cases().into_iter().find(|case| case.name.starts_with("axes_map")).unwrap();
    let content = write_stream(&json!({}), &case.recordings[..2]);
    let complete = read(&content).unwrap();
    let first_line = content.iter().position(|&byte| byte == b'\n').unwrap() + 1;
    for length in (first_line..content.len()).step_by(4999) {
        let mut recording = Recording::open(&content[..length]).unwrap();
        for expected in &complete {
            let Some(found) = recording.next_measurement().unwrap() else { break };
            assert_eq!(found.samples, expected.samples[..found.samples.len()]);
        }
        assert!(recording.next_measurement().unwrap().is_none() && recording.is_truncated(), "{length} bytes");
    }
}

#[test]
fn a_huge_number_of_samples_is_not_allocated() {
    let header = "{\"chunk\":\"start\",\"format\":2}\n{\"chunk\":\"measurement\",\"name\":\"a\",\
                  \"subject\":{\"type\":\"unknown\"},\"nominal_rate\":3200}\n";
    let content = format!("{header}{{\"chunk\":\"samples\",\"count\":{}}}\n12345678", usize::MAX);
    assert_eq!(read(content.as_bytes()).unwrap()[0].samples, Vec::<[f64; 4]>::new());
}

#[test]
fn unusable_samples_are_refused() {
    let normal = vibration(5000);
    let with = |change: fn(&mut Vec<[f64; 4]>)| {
        let mut samples = normal.clone();
        change(&mut samples);
        with_samples(&samples)
    };
    for (content, code) in [
        (with(|samples| samples[1234][2] = 1e200), "invalid_samples"),
        (with(|samples| samples.iter_mut().for_each(|sample| sample[0] = 1.0)), "invalid_sample_rate"),
        (with(|samples| samples.reverse()), "invalid_sample_rate"),
        (with(|samples| samples.truncate(2048)), "too_short"),
        (with(|samples| samples.truncate(1)), "invalid_sample_rate"),
        (with(Vec::clear), "no_samples"),
        (with(|samples| drop(samples.drain(200..2900))), "too_many_lost_samples"),
        (with(|samples| samples[4999][0] = 1e18), "stuck_sensor"), // a hole of more than one second
        (with(|samples| samples.iter_mut().for_each(|sample| sample[1] = 0.1)), "stuck_sensor"),
        (compress(""), "wrong_measurement_count"),
    ] {
        assert_eq!(error_code(&content, "input_shaper"), code);
        assert_eq!(error_code(&content, "static_frequency"), code);
    }
    // Constant during less than one second
    let short = with(|samples| {
        samples.truncate(3000);
        samples.iter_mut().for_each(|sample| sample[1] = 0.1);
    });
    assert_eq!(error_code(&short, "input_shaper"), "no_vibration");
}

#[test]
fn recordings_of_another_test_are_refused() {
    let content = with_samples(&vibration(5000));
    assert_eq!(error_code(&content, "belts"), "unexpected_measurement");
    assert_eq!(error_code(&content, "vibrations_profile"), "unexpected_measurement");
    assert_eq!(error_code(&content, "axes_map"), "wrong_measurement_count");

    let find = |kind: &str| cases().into_iter().find(|case| case.name.starts_with(kind)).unwrap().recordings;
    let analyze_part = |kind: &str, count: usize| error_code(&write_stream(&json!({}), &find(kind)[..count]), kind);
    assert_eq!(analyze_part("belts", 1), "wrong_measurement_count");
    assert_eq!(analyze_part("axes_map", 2), "wrong_measurement_count");
    assert_eq!(analyze_part("vibrations_profile", 3), "invalid_parameter");

    let vibrations = |count: usize, kinematics: &str| {
        let content = write_stream(&json!({ "printer": { "kinematics": kinematics } }), &find("vibrations")[..count]);
        error_code(&content, "vibrations_profile")
    };
    assert_eq!(vibrations(3, "delta"), "unsupported_kinematics");
    assert_eq!(vibrations(3, "corexy"), "missing_measurement");
    assert_eq!(vibrations(0, "corexy"), "not_enough_speeds");
}

#[test]
fn a_missing_axis_is_reported() {
    let mut recordings = cases().into_iter().find(|case| case.name.starts_with("axes_map")).unwrap().recordings;
    recordings[2].subject = Subject::Axis(Axis::X);
    assert_eq!(error_code(&write_stream(&json!({}), &recordings), "axes_map"), "missing_measurement");
}

#[test]
fn invalid_parameters_are_refused() {
    for parameters in [
        json!({ "kind": "unknown" }),
        json!({ "kind": "belts", "max_fre": 200 }),
        json!({ "kind": "input_shaper", "max_freq": "200" }),
        json!({}),
    ] {
        assert!(serde_json::from_value::<Parameters>(parameters.clone()).is_err(), "{parameters}");
    }
    let content = with_samples(&vibration(5000));
    for max_freq in [0.0, -1.0, 1e12] {
        let parameters = serde_json::from_value(json!({ "kind": "input_shaper", "max_freq": max_freq })).unwrap();
        assert_eq!(analyze(&content[..], parameters).unwrap_err().code(), "invalid_parameter");
    }
}

#[test]
fn the_last_live_frame_is_the_spectrum_of_the_result() {
    let description = sweep(&[[60.0, 0.05, 1.0]]);
    let content = write_stream(&json!({}), std::slice::from_ref(&description));
    let mut live = Live::new(200.0);
    let frames: Vec<Frame> = ChunkReader::new(&content[..]).filter_map(|chunk| live.feed(chunk.unwrap())).collect();
    let batches = create_samples(&description).len().div_ceil(800);
    assert_eq!(frames.len(), batches - 2, "one frame per batch, once there is a complete window");
    let last = frames.last().unwrap();
    assert_eq!(last.subject, Subject::Axis(Axis::X));
    assert!((last.peak_freq - 60.0).abs() < 2.0, "{}", last.peak_freq);

    let report = analyze(&content[..], parameters("static_frequency")).unwrap();
    let data = serde_json::to_value(&report.data).unwrap();
    assert_eq!(serde_json::to_value(last.freqs).unwrap(), data["freqs"]);

    // The input shaper analysis then normalizes the spectrum to the frequencies
    let report = analyze(&content[..], parameters("input_shaper")).unwrap();
    let data = serde_json::to_value(&report.data).unwrap();
    for (index, power) in last.psd.iter().enumerate().skip(20) {
        let normalized = data["psd_sum"][index].as_f64().unwrap();
        assert!((power / (last.freqs.value(index) + 0.1) / normalized - 1.0).abs() < 1e-6);
    }
}
