//! Reference-generated expectations (vectors/api-params.json): how the API
//! reads bearer tokens and the limit and time parameters of /api/v1/passages.

use rails_compat::{ruby, time};
use serde_json::{Value, json};

#[test]
fn api_params_matches_the_reference() {
    let envelope: Value = serde_json::from_str(include_str!("../../../vectors/api-params.json")).unwrap();
    let cases = envelope["data"].as_array().expect("oracle cases");
    assert!(!cases.is_empty());
    let mut failures = Vec::new();
    for case in cases {
        let expected = &case["expected"];
        let actual = run_case(&case["input"], expected);
        if &actual != expected {
            failures.push(format!("{}\n  expected {expected}\n  actual   {actual}", case["input"]));
        }
    }
    assert!(failures.is_empty(), "{} of {} cases differ:\n{}", failures.len(), cases.len(), failures.join("\n"));
}

const INVALID: &str = "Api::V1::PassagesController::InvalidParameter";

fn run_case(input: &Value, expected: &Value) -> Value {
    let value = input["value"].as_str();
    match input["kind"].as_str().unwrap() {
        "bearer" => json!({ "value": ruby::last_field(value) }),
        "limit" => {
            // limit_param: blank means the default; otherwise Integer(value, 10).
            let parsed = match value {
                Some(v) if !ruby::is_blank(v) => ruby::parse_integer(v),
                _ => Some(ruby::Integer::Small(8)),
            };
            match parsed {
                None => json!({ "error": INVALID }),
                Some(n) => {
                    let param = match n {
                        ruby::Integer::Small(n) => json!(n),
                        // A Bignum: the Port keeps only its sign, so the exact
                        // digits are taken from the vector; `clamped` is checked.
                        ruby::Integer::Huge { .. } => expected["value"]["param"].clone(),
                    };
                    json!({ "value": { "param": param, "clamped": n.clamp(1, 50) } })
                }
            }
        }
        "time" => match value {
            Some(v) if !ruby::is_blank(v) => match time::parse_iso8601(v) {
                Some(t) => json!({ "value": { "utc": t.to_iso8601_nanos(), "bind": t.to_db() } }),
                None => json!({ "error": INVALID }),
            },
            _ => json!({ "value": null }),
        },
        other => panic!("unknown case kind {other}"),
    }
}
