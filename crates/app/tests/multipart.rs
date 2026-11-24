//! Reference-generated expectations (vectors/multipart.json): Rails'
//! request_parameters for multipart bodies, through Rack 3.2's parser.

use notes::params::{BadRequest, Param, parse_body};
use serde_json::{Value, json};

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(h: &str) -> Vec<u8> {
    (0..h.len()).step_by(2).map(|i| u8::from_str_radix(&h[i..i + 2], 16).unwrap()).collect()
}

/// The Reference's dump with strings decoded from their encoding.
fn expected(v: &Value) -> Value {
    match v {
        Value::Array(pairs) => Value::Array(pairs.iter().map(|p| json!([p[0], expected(&p[1])])).collect()),
        Value::Object(o) if o.contains_key("array") => {
            json!({"array": o["array"].as_array().unwrap().iter().map(expected).collect::<Vec<_>>()})
        }
        Value::Object(o) if o.contains_key("string_hex") => {
            let bytes = unhex(o["string_hex"].as_str().unwrap());
            let s: String = match o["encoding"].as_str().unwrap() {
                "UTF-8" | "US-ASCII" => String::from_utf8(bytes).unwrap(),
                "ISO-8859-1" | "ASCII-8BIT" => bytes.iter().map(|&b| b as char).collect(),
                other => panic!("unexpected encoding {other}"),
            };
            json!({"str": s})
        }
        other => other.clone(),
    }
}

fn port(param: &Param) -> Value {
    match param {
        Param::Hash(pairs) => Value::Array(pairs.iter().map(|(k, v)| json!([hex(k.as_bytes()), port(v)])).collect()),
        Param::Arr(items) => json!({"array": items.iter().map(port).collect::<Vec<_>>()}),
        Param::Str(s) => json!({"str": s}),
        Param::File(upload) => json!({"file": {
            "filename_hex": hex(&upload.filename),
            "sanitized": upload.sanitized_filename(),
            "type": upload.content_type,
            "data_hex": hex(&upload.data),
        }}),
        other => json!({"other": other.inspect()}),
    }
}

#[test]
fn multipart_matches_the_reference() {
    let envelope: Value = serde_json::from_str(include_str!("../../../vectors/multipart.json")).unwrap();
    let mut failures = Vec::new();
    let cases = envelope["data"].as_array().unwrap();
    for case in cases {
        let input = &case["input"];
        let got = match input["query"].as_str() {
            Some(query) => notes::params::parse_query(query),
            None => parse_body(input["content_type"].as_str(), &unhex(input["body_hex"].as_str().unwrap())),
        };
        let want = &case["expected"];
        let ok = match (want.get("error").and_then(Value::as_str), &got) {
            (Some("ActionController::BadRequest"), Err(BadRequest::Invalid | BadRequest::Parse)) => true,
            (Some(_), Err(BadRequest::Raise)) => want["error"] != "ActionController::BadRequest",
            (Some(_), _) => false,
            (None, Ok(_)) if want["value"] == "parsed" => true,
            (None, Ok(params)) => expected(&want["value"]) == port(&Param::Hash(params.0.clone())),
            (None, Err(_)) => false,
        };
        if !ok {
            let shown = match &got {
                Ok(p) => port(&Param::Hash(p.0.clone())).to_string(),
                Err(e) => format!("{e:?}"),
            };
            failures.push(format!(
                "{}: Reference {}, Port {}",
                input["label"],
                want.to_string().chars().take(300).collect::<String>(),
                shown.chars().take(300).collect::<String>()
            ));
        }
    }
    assert!(cases.len() > 90, "the corpus shrank");
    assert!(failures.is_empty(), "{} of {} differ:\n{}", failures.len(), cases.len(), failures.join("\n"));
}
