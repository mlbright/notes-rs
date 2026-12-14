//! Reference-generated expectations (vectors/embeddings.json): token IDs and
//! stored float32 vectors for documents and queries.
//!
//! Needs the model and ONNX Runtime in vendor/ (bin/fetch-runtime).
//! Override with NOTES_MODELS_DIR and ORT_DYLIB_PATH; NOTES_MIN_COSINE=0.98 on
//! a CPU other than the one that computed the vectors. Fails when they are absent.

use std::path::PathBuf;

use retrieval::embedder::{self, Embedder, Kind};
use serde_json::Value;

fn project() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn paths() -> (PathBuf, PathBuf) {
    let models = std::env::var_os("NOTES_MODELS_DIR").map(PathBuf::from).unwrap_or_else(|| project().join("vendor/models"));
    let library =
        std::env::var_os("ORT_DYLIB_PATH").map(PathBuf::from).unwrap_or_else(|| project().join("vendor/onnxruntime/libonnxruntime.so"));
    assert!(embedder::model_dir(&models).is_dir(), "model not installed in {}", models.display());
    assert!(library.is_file(), "ONNX Runtime library missing at {}", library.display());
    (models, library)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
}

fn cosine(a: &[f32], b: &[f32]) -> f64 {
    let dot: f64 = a.iter().zip(b).map(|(x, y)| f64::from(*x) * f64::from(*y)).sum();
    let norm = |v: &[f32]| v.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>().sqrt();
    dot / (norm(a) * norm(b))
}

#[test]
fn embeddings_match_the_reference() {
    let envelope: Value = serde_json::from_str(include_str!("../../../vectors/embeddings.json")).unwrap();
    let cases = envelope["data"].as_array().expect("oracle cases");
    let (models, library) = paths();
    let document = Embedder::load(&models, &library, Kind::Document).unwrap();
    let query = Embedder::load(&models, &library, Kind::Query).unwrap();

    let mut token_failures = Vec::new();
    let (mut exact, mut compared, mut worst) = (0, 0, 1.0_f64);
    for case in cases {
        let input = &case["input"];
        let embedder = match input["kind"].as_str().unwrap() {
            "document" => &document,
            "query" => &query,
            "model_key" => {
                assert_eq!(case["expected"].as_str().unwrap(), embedder::model_key());
                continue;
            }
            other => panic!("unknown case kind {other}"),
        };
        let text = input["text"].as_str().unwrap();
        let expected_ids: Vec<u32> = serde_json::from_value(case["expected"]["token_ids"].clone()).unwrap();
        if embedder.token_ids(text).unwrap() != expected_ids {
            token_failures.push(format!("{input}"));
        }
        let expected_hex = case["expected"]["vector"].as_str().unwrap();
        let actual = embedder.embed(text).unwrap();
        compared += 1;
        if hex(&embedder::pack(&actual)) == expected_hex {
            exact += 1;
        }
        worst = worst.min(cosine(&actual, &embedder::unpack(&unhex(expected_hex))));
    }
    eprintln!("embeddings: {exact} of {compared} byte-identical, lowest cosine {worst:.9}");
    assert!(token_failures.is_empty(), "token IDs differ for {} inputs: {:?}", token_failures.len(), token_failures);
    // Decision 7: vectors agree with the Reference's at cosine >= 0.9999 on the
    // CPU that computed them. ONNX Runtime picks its kernels by instruction
    // set, so another CPU sets a lower bound (see parity/replay).
    let least: f64 = std::env::var("NOTES_MIN_COSINE").map_or(0.9999, |v| v.parse().expect("NOTES_MIN_COSINE is a number"));
    assert!(worst >= least, "lowest cosine similarity {worst} is below {least}");
}
