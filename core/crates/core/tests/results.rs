//! Checks what is stored: format of the result, hosts, findings
#![allow(clippy::unwrap_used, clippy::panic, clippy::print_stdout)]

mod common;

use common::{cases, sweep, write_stream};
use serde_json::{Value, json};
use shaketune_core::shapers::{KLIPPER, PROBE_DAMPING_RATIO, PROBE_FREQ};
use shaketune_core::{Report, analyze};

fn analyze_sweep(context: Value, resonance: f64, parameters: Value) -> Report {
    let content = write_stream(&context, &[sweep(&[[resonance, 0.05, 1.0]])]);
    analyze(&content[..], serde_json::from_value(parameters).unwrap()).unwrap()
}

fn klipper_probe() -> Value {
    let probe = |shaper: &shaketune_core::shapers::ShaperDef| {
        let pulses = (shaper.pulses)(PROBE_FREQ, PROBE_DAMPING_RATIO);
        json!({ "name": shaper.name, "amplitudes": pulses.amplitudes, "times": pulses.times })
    };
    KLIPPER.shapers.iter().map(probe).collect()
}

#[test]
fn results_have_a_stable_format_and_a_small_size() {
    for (kind, max_size) in [
        ("input_shaper", 180_000),
        ("belts", 20_000),
        ("static_frequency", 20_000),
        ("vibrations_profile", 200_000),
        ("axes_map", 150_000),
    ] {
        let case = cases().into_iter().find(|case| case.name.starts_with(kind)).unwrap();
        let content = write_stream(&json!({ "host": "kalico" }), &case.recordings);
        let report = analyze(&content[..], serde_json::from_value(case.parameters.clone()).unwrap()).unwrap();
        let text = serde_json::to_string(&report).unwrap();
        println!("{kind}: {} bytes", text.len());
        assert!(text.len() < max_size, "{kind}: {} bytes", text.len());

        let result: Value = serde_json::from_str(&text).unwrap();
        assert_eq!((&result["schema"], &result["data"]["kind"]), (&json!(1), &json!(kind)));
        for (name, value) in case.parameters.as_object().unwrap() {
            assert_eq!(&result["parameters"][name], value, "{name}");
        }
        assert!(result["summary"].as_object().unwrap().values().all(Value::is_number));
    }
}

#[test]
fn the_host_comes_from_the_parameters_or_the_recording() {
    let host = |context: Value, parameters: Value| {
        let data = serde_json::to_value(analyze_sweep(context, 60.0, parameters).data).unwrap();
        (data["host"].as_str().unwrap().to_string(), data["host_verified"] == true)
    };
    let default = json!({ "kind": "input_shaper" });
    assert_eq!(host(json!({}), default.clone()), ("klipper".to_string(), false));
    assert_eq!(host(json!({ "host": "kalico" }), default.clone()), ("kalico".to_string(), false));
    let with_probe = json!({ "host": "klipper", "shapers_probe": klipper_probe() });
    assert_eq!(host(with_probe.clone(), default), ("klipper".to_string(), true));
    let kalico = json!({ "kind": "input_shaper", "host": "kalico" });
    assert_eq!(host(with_probe, kalico), ("kalico".to_string(), false));
}

#[test]
fn a_resonance_at_the_end_of_the_test_is_found() {
    let context = json!({ "test": { "max_freq": 133.0 } });
    let parameters = json!({ "kind": "input_shaper" });

    let report = analyze_sweep(context.clone(), 60.0, parameters.clone());
    assert!(report.checks_run.contains(&"resonance_at_range_end"));
    assert!(report.findings.iter().all(|finding| finding.id != "resonance_at_range_end"));

    let report = analyze_sweep(context, 131.0, parameters.clone());
    let finding = report.findings.iter().find(|finding| finding.id == "resonance_at_range_end").unwrap();
    let sentence = finding.sentence();
    assert!(sentence.starts_with("The strongest vibration was measured at 1"), "{sentence}");
    assert!(sentence.ends_with(" Hz, at the end of the tested range (133 Hz)."), "{sentence}");

    let report = analyze_sweep(json!({}), 131.0, parameters);
    assert!(!report.checks_run.contains(&"resonance_at_range_end"), "the tested range is not known");
}
