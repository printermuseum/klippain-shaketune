//! JavaScript interface of the core. The parameters and the result are the same JSON texts as the ones of the program
//! of the printer. The name of a thrown error is its identifier.

use js_sys::Error;
use shaketune_core::Parameters;
use wasm_bindgen::prelude::wasm_bindgen;

/// Analyze the content of a recording, and return its result
#[wasm_bindgen]
pub fn analyze(recording: &[u8], parameters: &str) -> Result<String, Error> {
    let parameters: Parameters =
        serde_json::from_str(parameters).map_err(|error| new_error("invalid_parameter", &error.to_string()))?;
    let report =
        shaketune_core::analyze(recording, parameters).map_err(|error| new_error(error.code(), &error.to_string()))?;
    serde_json::to_string(&report).map_err(|error| new_error("output_error", &error.to_string()))
}

fn new_error(code: &str, message: &str) -> Error {
    let error = Error::new(message);
    error.set_name(code);
    error
}
