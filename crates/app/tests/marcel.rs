//! Reference-generated expectations (vectors/marcel.json): Marcel's tables
//! and Marcel::MimeType.for over a corpus that satisfies every magic rule.

use serde_json::Value;

#[test]
fn marcel_matches_the_reference() {
    let envelope: Value = serde_json::from_str(include_str!("../../../vectors/marcel.json")).unwrap();
    let cases = envelope["data"].as_array().unwrap();
    let tables = &cases[0]["expected"];
    assert_eq!(tables["extensions"].as_object().unwrap().len(), notes::marcel_tables::EXTENSIONS.len());
    assert_eq!(tables["parents"].as_object().unwrap().len(), notes::marcel_tables::PARENTS.len());
    assert_eq!(tables["magic"].as_array().unwrap().len(), notes::marcel_tables::MAGIC.len());
    let mut failures = Vec::new();
    for case in &cases[1..] {
        let input = &case["input"];
        let data = input["data_hex"]
            .as_str()
            .map(|h| (0..h.len()).step_by(2).map(|i| u8::from_str_radix(&h[i..i + 2], 16).unwrap()).collect::<Vec<u8>>());
        let got = notes::marcel::for_(data.as_deref(), input["name"].as_str(), input["declared_type"].as_str());
        if case["expected"]["value"] != got {
            failures.push(format!(
                "{} {:?} {:?}: Reference {}, Port {got}",
                input["label"], input["name"], input["declared_type"], case["expected"]["value"]
            ));
        }
    }
    assert!(cases.len() > 2000, "the corpus shrank");
    assert!(failures.is_empty(), "{} differ:\n{}", failures.len(), failures.iter().take(20).cloned().collect::<Vec<_>>().join("\n"));
}
