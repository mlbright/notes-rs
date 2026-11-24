//! Reference-generated expectations (vectors/zip.json): rubyzip 3.4.0's
//! zips from NotesController#generate_zip, at a fixed DOS time.

use notes::zip::{DosTime, EntryNameError, write};
use serde_json::Value;

#[test]
fn zips_match_the_reference() {
    let envelope: Value = serde_json::from_str(include_str!("../../../vectors/zip.json")).unwrap();
    let at = DosTime::new(2026, 1, 5, 12, 34, 56);
    let mut checked = 0;
    for case in envelope["data"].as_array().unwrap() {
        let input = &case["input"];
        let Some(files) = input["files"].as_array() else { continue };
        let files: Vec<(String, Vec<u8>)> = files
            .iter()
            .map(|f| (f["filename"].as_str().unwrap().to_string(), f["content"].as_str().unwrap().as_bytes().to_vec()))
            .collect();
        let got = write(&files, || at);
        match case["expected"]["error"].as_str() {
            Some("Zip::EntryNameError") => assert_eq!(got, Err(EntryNameError), "{}", input["label"]),
            Some(other) => panic!("unexpected error {other}"),
            None => {
                let hex: String = got.unwrap().iter().map(|b| format!("{b:02x}")).collect();
                assert_eq!(hex, case["expected"]["value"].as_str().unwrap(), "{}", input["label"]);
            }
        }
        checked += 1;
    }
    assert_eq!(checked, 11);
}
