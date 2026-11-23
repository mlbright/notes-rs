//! Reference-generated expectations (vectors/formats.json): Mime::SET, and
//! `request.formats` with the format `respond_to` picks for Accept headers,
//! `format` parameters, extensions and XHR requests.

use notes::mime::{self, Format, Request, SET};
use serde_json::Value;

#[test]
fn registered_types_match_the_reference() {
    let envelope: Value = serde_json::from_str(include_str!("../../../vectors/formats.json")).unwrap();
    let types: Vec<&Value> = envelope["data"].as_array().unwrap().iter().filter(|c| c["input"]["kind"] == "mime").collect();
    assert_eq!(types.len(), SET.len());
    for (case, m) in types.iter().zip(SET) {
        assert_eq!(case["input"]["symbol"], m.symbol);
        assert_eq!(case["expected"]["string"], m.string);
        assert_eq!(case["expected"]["synonyms"], serde_json::json!(m.synonyms));
        assert_eq!(case["expected"]["extensions"], serde_json::json!(m.extensions), "{}", m.symbol);
    }
}

#[test]
fn formats_and_negotiation_match_the_reference() {
    let envelope: Value = serde_json::from_str(include_str!("../../../vectors/formats.json")).unwrap();
    let mut failures = Vec::new();
    let mut n = 0;
    for case in envelope["data"].as_array().unwrap().iter().filter(|c| c["input"]["kind"] == "formats") {
        n += 1;
        let input = &case["input"];
        let request = Request {
            format: input["format"].as_str(),
            accept: input["accept"].as_str(),
            xhr: input["xhr"].as_bool().unwrap_or(false),
            content_type: input["content_type"].as_str(),
            path: input["path"].as_str().unwrap_or("/notes"),
        };
        let port = mime::formats(&request);
        let expected = &case["expected"];
        let shown = |r: &Result<Vec<Format>, mime::InvalidType>| match r {
            Ok(v) => serde_json::json!({"value": v.iter().map(|f| f.string()).collect::<Vec<_>>()}),
            Err(_) => serde_json::json!({"error": "ActionDispatch::Http::MimeNegotiation::InvalidType"}),
        };
        if shown(&port) != expected["formats"] {
            failures.push(format!("{input}: formats Reference {}, Port {}", expected["formats"], shown(&port)));
            continue;
        }
        for (key, order) in [("html_json", &["html", "json"][..]), ("turbo_stream_html", &["turbo_stream", "html"]), ("html", &["html"])] {
            let picked = port.as_ref().map(|f| mime::negotiate(f, order));
            let shown = match picked {
                Ok(p) => serde_json::json!({ "value": p }),
                Err(_) => serde_json::json!({"error": "ActionDispatch::Http::MimeNegotiation::InvalidType"}),
            };
            if shown != expected[key] {
                failures.push(format!("{input}: {key} Reference {}, Port {shown}", expected[key]));
            }
        }
    }
    assert!(n >= 100, "the corpus shrank");
    assert!(failures.is_empty(), "{} differ:\n{}", failures.len(), failures.join("\n"));
}
