//! Reference-generated expectations (vectors/params.json): how
//! ActionDispatch parses query strings, form bodies and JSON bodies into
//! `params`, value types included.

use notes::params::{self, BadRequest, Param, Params};
use serde_json::{Value, json};

fn typed(value: &Param) -> Value {
    match value {
        Param::Nil => json!({ "nil": true }),
        Param::Str(s) => json!({ "str": s }),
        Param::Int(n) => json!({ "int": n.to_string() }),
        Param::BigInt(digits) => json!({ "int": digits }),
        Param::Float(f) => json!({ "float": params::ruby_float(*f) }),
        Param::Bool(b) => json!({ "bool": b }),
        Param::Arr(items) => json!({ "arr": items.iter().map(typed).collect::<Vec<_>>() }),
        Param::Hash(pairs) => json!({ "hash": pairs.iter().map(|(k, v)| json!([k, typed(v)])).collect::<Vec<_>>() }),
        Param::File(upload) => json!({ "file": String::from_utf8_lossy(&upload.filename) }),
    }
}

fn outcome(result: Result<Params, BadRequest>) -> Value {
    match result {
        Ok(params) => json!({ "value": typed(&Param::Hash(params.0)) }),
        Err(BadRequest::Invalid) => json!({ "error": "ActionController::BadRequest" }),
        Err(BadRequest::Parse) => json!({ "error": "ActionDispatch::Http::Parameters::ParseError" }),
        Err(BadRequest::Raise) => json!({ "error": "unrescued" }),
    }
}

#[test]
fn params_match_the_reference() {
    let envelope: Value = serde_json::from_str(include_str!("../../../vectors/params.json")).unwrap();
    let cases = envelope["data"].as_array().unwrap();
    let mut failures = Vec::new();
    for case in cases {
        let input = &case["input"];
        let actual = match input["kind"].as_str().unwrap() {
            "query" => outcome(params::parse_query(input["query"].as_str().unwrap())),
            "body" => {
                let body = params::parse_body(input["content_type"].as_str(), input["body"].as_str().unwrap().as_bytes());
                outcome(body.and_then(|mut body| {
                    body.merge(params::parse_query("q=query")?);
                    Ok(body)
                }))
            }
            other => panic!("unknown case kind {other}"),
        };
        if actual != case["expected"] {
            failures.push(format!("{input}\n  expected {}\n  actual   {actual}", case["expected"]));
        }
    }
    assert!(failures.is_empty(), "{} of {} cases differ:\n{}", failures.len(), cases.len(), failures.join("\n"));
}

/// Go's url.ParseQuery and Values.Encode, as Thruster applies them.
#[test]
fn thruster_cleans_queries_like_go() {
    assert_eq!(params::clean_query("q=%zz"), "");
    assert_eq!(params::clean_query("b=2&a=1&q=%zz"), "a=1&b=2");
    assert_eq!(params::clean_query("a=1;b=2&c=3"), "c=3");
    assert_eq!(params::clean_query("a=%FF&b=x"), "a=%FF&b=x");
    assert_eq!(params::clean_query("z=1&a[]=2&%zz=3"), "a%5B%5D=2&z=1");
}
