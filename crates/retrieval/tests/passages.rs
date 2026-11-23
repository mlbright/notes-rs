//! Reference-generated expectations (vectors/passages.json): Passage cuts
//! with their embedding inputs and digests, and the FTS5 keyword query.

use retrieval::{cutter, passage, query};
use serde_json::{Value, json};

#[test]
fn passages_match_the_reference() {
    let envelope: Value = serde_json::from_str(include_str!("../../../vectors/passages.json")).unwrap();
    let cases = envelope["data"].as_array().expect("oracle cases");
    assert!(!cases.is_empty());
    let mut failures = Vec::new();
    for case in cases {
        let expected = &case["expected"];
        let actual = run_case(&case["input"]);
        if &actual != expected {
            failures.push(format!("{}\n  expected {expected}\n  actual   {actual}", case["input"]));
        }
    }
    let shown: Vec<_> = failures.iter().take(5).cloned().collect();
    assert!(failures.is_empty(), "{} of {} cases differ:\n{}", failures.len(), cases.len(), shown.join("\n"));
}

fn run_case(input: &Value) -> Value {
    match input["kind"].as_str().unwrap() {
        "cuts" => {
            let title = input["title"].as_str();
            let cuts = cutter::cuts(title, input["body"].as_str(), input["checklist"].as_bool().unwrap());
            Value::Array(
                cuts.iter()
                    .map(|cut| {
                        json!({
                            "heading_trail": cut.heading_trail,
                            "body": cut.body,
                            "embedding_input": passage::embedding_input(title, &cut.heading_trail, &cut.body),
                            "digest": passage::digest(title, &cut.heading_trail, &cut.body),
                        })
                    })
                    .collect(),
            )
        }
        "fts_query" => json!(query::fts_query(input["query"].as_str().unwrap())),
        other => panic!("unknown case kind {other}"),
    }
}
