//! Reference-generated expectations (vectors/json-encoding.json):
//! ActiveSupport string escaping, datetime columns read as JSON and written
//! as SQLite text, and serialized Heading Trails.

use rails_compat::{json, time};
use serde_json::{Value, json};

#[test]
fn json_encoding_matches_the_reference() {
    let envelope: Value = serde_json::from_str(include_str!("../../../vectors/json-encoding.json")).unwrap();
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
    assert!(failures.is_empty(), "{} of {} cases differ:\n{}", failures.len(), cases.len(), failures.join("\n"));
}

fn run_case(input: &Value) -> Value {
    match input["kind"].as_str().unwrap() {
        "string" => json!(json::to_string(input["value"].as_str().unwrap())),
        "render_string" => json!(String::from_utf8(json::render_vec(input["value"].as_str().unwrap())).unwrap()),
        "read_time" => match time::parse_db(input["value"].as_str().unwrap()) {
            Some(t) => json!({ "value": json::to_string(&t.to_json_string()) }),
            None => json!({ "error": "unparsed" }),
        },
        "write_time" => {
            let usec = input["usec"].as_u64().unwrap() as u32;
            let t = time::parse_db("2026-01-05 09:00:00").unwrap();
            json!(time::Timestamp { nanos: usec * 1_000, ..t }.to_db())
        }
        "heading_trail" => {
            let trail: Vec<String> = serde_json::from_value(input["value"].clone()).unwrap();
            json!(json::to_string(&trail))
        }
        other => panic!("unknown case kind {other}"),
    }
}
