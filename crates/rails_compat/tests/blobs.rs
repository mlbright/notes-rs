//! Reference-generated expectations (vectors/blobs.json): signed blob ids and
//! `rails_blob_path` for the views' download links.

use rails_compat::message::{ActiveStorageVerifier, blob_path};
use serde_json::Value;

const SECRET: &str = include_str!("../../../reference-tools/test-secret-key-base");

#[test]
fn blob_links_match_the_reference() {
    let envelope: Value = serde_json::from_str(include_str!("../../../vectors/blobs.json")).unwrap();
    let verifier = ActiveStorageVerifier::new(SECRET.trim());
    let mut n = 0;
    for case in envelope["data"].as_array().unwrap() {
        let (input, expected) = (&case["input"], &case["expected"]);
        match input["kind"].as_str().unwrap() {
            "verifier" => {
                assert_eq!(expected["class"], "ActiveSupport::MessageVerifier");
                assert_eq!(expected["digest"], "SHA1");
            }
            "signed_id" => {
                n += 1;
                assert_eq!(verifier.signed_blob_id(input["id"].as_i64().unwrap()), expected["value"].as_str().unwrap());
            }
            "blob_path" => {
                n += 1;
                let path = blob_path(&verifier, input["id"].as_i64().unwrap(), input["filename"].as_str().unwrap());
                assert_eq!(path, expected["value"].as_str().unwrap(), "{input}");
            }
            other => panic!("unknown kind {other}"),
        }
    }
    assert!(n >= 25);
}
