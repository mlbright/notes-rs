//! Reference-generated expectations (vectors/routing.json, "recognize"
//! cases): which controller and action Rails picks for a verb and path, with
//! the path parameters, or that no route matches.

use serde_json::{Map, Value, json};

#[test]
fn recognition_matches_the_reference() {
    let envelope: Value = serde_json::from_str(include_str!("../../../vectors/routing.json")).unwrap();
    let cases: Vec<&Value> = envelope["data"].as_array().unwrap().iter().filter(|c| c["input"]["kind"] == "recognize").collect();
    assert!(!cases.is_empty());
    let mut failures = Vec::new();
    for case in &cases {
        let input = &case["input"];
        let actual = match routes::recognize(input["verb"].as_str().unwrap(), input["path"].as_str().unwrap()) {
            Some(route) => {
                let mut value = Map::new();
                value.insert("controller".into(), json!(route.controller));
                value.insert("action".into(), json!(route.action));
                for (k, v) in &route.params {
                    value.insert(k.clone(), json!(v));
                }
                json!({ "value": value })
            }
            None => json!({ "error": "ActionController::RoutingError" }),
        };
        if actual != case["expected"] {
            failures.push(format!("{input}\n  expected {}\n  actual   {actual}", case["expected"]));
        }
    }
    assert!(failures.is_empty(), "{} of {} cases differ:\n{}", failures.len(), cases.len(), failures.join("\n"));
}
