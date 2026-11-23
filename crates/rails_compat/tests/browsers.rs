//! Reference-generated expectations (vectors/browsers.json): whether
//! `allow_browser versions: :modern` blocks a User-Agent header, raises on
//! it, or lets it through, and the useragent gem's browser, version and bot
//! reading of it.

use rails_compat::useragent::{Outcome, UserAgent, check_modern};
use serde_json::Value;

fn hex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

fn text(v: &Option<Vec<u8>>) -> Value {
    match v {
        Some(b) => Value::String(String::from_utf8_lossy(b).into_owned()),
        None => Value::Null,
    }
}

#[test]
fn browser_checks_match_the_reference() {
    let envelope: Value = serde_json::from_str(include_str!("../../../vectors/browsers.json")).unwrap();
    let cases = envelope["data"].as_array().unwrap();
    assert!(cases.len() >= 1000, "the corpus shrank");
    let mut failures = Vec::new();
    let (mut blocked, mut raises) = (0, 0);
    for case in cases {
        let header = case["input"]["user_agent"].as_str().map(hex);
        let expected = &case["expected"];
        let outcome = check_modern(header.as_deref());
        let want = if expected.get("error").is_some() {
            raises += 1;
            Outcome::Raises
        } else if expected["blocked"] == true {
            blocked += 1;
            Outcome::Blocked
        } else {
            Outcome::Allowed
        };
        let shown = String::from_utf8_lossy(header.as_deref().unwrap_or(b"<none>")).into_owned();
        if outcome != want {
            failures.push(format!("{shown:?}: Reference {want:?}, Port {outcome:?}"));
        }
        if expected.get("error").is_some() {
            continue;
        }
        let ua = UserAgent::parse(header.as_deref());
        let (browser, version) = ua.describe();
        if expected["browser"]["value"] != text(&browser) {
            failures.push(format!("{shown:?}: browser Reference {}, Port {:?}", expected["browser"], text(&browser)));
        }
        match (&expected["version"], &version) {
            (v, Some(port)) if v.get("value").is_some() => {
                if v["value"] != text(&Some(port.clone())) {
                    failures.push(format!("{shown:?}: version Reference {v}, Port {:?}", text(&Some(port.clone()))));
                }
            }
            (v, None) if v.get("error").is_some() => {}
            (v, port) => failures.push(format!("{shown:?}: version Reference {v}, Port {port:?}")),
        }
        if expected["bot"]["value"] != ua.bot() {
            failures.push(format!("{shown:?}: bot Reference {}, Port {}", expected["bot"], ua.bot()));
        }
    }
    assert!(blocked > 100 && raises > 10, "the corpus lost its blocked or raising cases");
    assert!(failures.is_empty(), "{} of {} cases differ:\n{}", failures.len(), cases.len(), failures.join("\n"));
}
