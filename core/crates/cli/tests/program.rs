//! Runs the program on a synthetic recording, as the plugin does
#![allow(clippy::unwrap_used)]

#[path = "../../core/tests/common/mod.rs"]
mod common;

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use common::{sweep, write_stdata, write_stream};
use serde_json::{Value, json};

const PROGRAM: &str = env!("CARGO_BIN_EXE_shaketune");

/// Folder deleted at the end of the test
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn events(output: &Output) -> Vec<Value> {
    String::from_utf8_lossy(&output.stdout).lines().map(|line| serde_json::from_str(line).unwrap()).collect()
}

#[test]
fn a_recording_is_analyzed_into_a_result_file() {
    let folder = Folder::new("analyze");
    let (recording, result) = (folder.0.join("recording.stdata"), folder.0.join("result.json"));
    let content = write_stdata(&[sweep(&[[60.0, 0.05, 1.0]])]);
    let run = |parameters: &str| {
        Command::new(PROGRAM).args(["analyze", parameters]).args([&recording, &result]).output().unwrap()
    };

    let missing_file = run(r#"{"kind": "input_shaper"}"#);
    assert_eq!((missing_file.status.code(), &events(&missing_file)[0]["code"]), (Some(1), &json!("file_error")));

    fs::write(&recording, &content[..content.len() / 2]).unwrap();
    let corrupt_file = run(r#"{"kind": "input_shaper"}"#);
    assert_eq!((corrupt_file.status.code(), &events(&corrupt_file)[0]["code"]), (Some(1), &json!("invalid_file")));

    fs::write(&recording, &content).unwrap();
    let wrong_parameters = run(r#"{"kind": "input_shapers"}"#);
    assert_eq!(events(&wrong_parameters)[0]["code"], "invalid_parameter");
    assert!(!result.exists());

    let success = run(r#"{"kind": "input_shaper"}"#);
    assert_eq!(success.status.code(), Some(0));
    let events = events(&success);
    let stored: Value = serde_json::from_slice(&fs::read(&result).unwrap()).unwrap();
    assert_eq!(events.last().unwrap()["event"], "result");
    assert_eq!(events.last().unwrap()["summary"], stored["summary"]);
    assert_eq!(stored["data"]["kind"], "input_shaper");
    assert_eq!(fs::read_dir(&folder.0).unwrap().count(), 2, "no temporary file is left");
}

#[test]
fn a_test_is_followed_while_it_is_recorded() {
    let content = write_stream(&json!({}), &[sweep(&[[60.0, 0.05, 1.0]])]);
    let mut program =
        Command::new(PROGRAM).args(["live", "200"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut input = program.stdin.take().unwrap();
    // The recording stops in the middle, as when the test is cancelled
    let writer = std::thread::spawn(move || input.write_all(&content[..content.len() / 2]).unwrap());
    let output = program.wait_with_output().unwrap();
    writer.join().unwrap();
    assert_eq!(output.status.code(), Some(0));
    let events = events(&output);
    assert!(events.len() > 50);
    assert!(events.iter().all(|event| event["event"] == "live"));
    assert_eq!(events[0]["frame"]["subject"], json!({ "type": "axis", "value": "x" }));
}

#[test]
fn wrong_arguments_show_the_usage() {
    let output = Command::new(PROGRAM).arg("analyse").output().unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).starts_with("Usage:"));
}
