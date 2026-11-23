//! Reference-generated expectations (vectors/session.json) for the
//! `_web_session` cookie and CSRF tokens: the derived key, cookies Rails
//! wrote during sign-in flows (read back, and re-sealed with their IV to the
//! same bytes), Rails' reading of well-formed, malformed and forged cookie
//! headers, and token masking and checking.

use rails_compat::csrf::{self, Token};
use rails_compat::message::{CookieCipher, Read, escape, parse_cookies, pbkdf2_sha256, unescape};
use serde_json::Value;

const SECRET: &str = include_str!("../../../reference-tools/test-secret-key-base");
/// The one cookie format the Port does not read (see message.rs).
const KNOWN_DIFFERENCES: &[&str] = &["legacy AES-256-CBC"];

fn cases(kind: &str) -> Vec<Value> {
    let envelope: Value = serde_json::from_str(include_str!("../../../vectors/session.json")).unwrap();
    envelope["data"].as_array().unwrap().iter().filter(|c| c["input"]["kind"] == kind).cloned().collect()
}

fn hex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

fn cipher() -> CookieCipher {
    CookieCipher::new(SECRET.trim())
}

#[test]
fn the_cookie_key_is_derived_like_rails() {
    let case = &cases("key")[0];
    let expected = &case["expected"];
    assert_eq!(expected["iterations"], 1000);
    assert_eq!(expected["digest"], "OpenSSL::Digest::SHA256");
    assert_eq!(expected["cipher"], "aes-256-gcm");
    assert_eq!(expected["serializer"], "json");
    assert_eq!(expected["session_key"], "_web_session");
    assert_eq!(case["input"]["salt"], rails_compat::message::COOKIE_SALT);
    let mut key = [0_u8; 32];
    pbkdf2_sha256(SECRET.trim().as_bytes(), rails_compat::message::COOKIE_SALT.as_bytes(), 1000, &mut key);
    assert_eq!(key.to_vec(), hex(expected["key_hex"].as_str().unwrap()));
}

#[test]
fn rails_written_cookies_read_back_and_reseal_to_the_same_bytes() {
    let cipher = cipher();
    let flows = cases("cookie");
    assert!(flows.len() >= 6);
    for case in flows {
        let step = case["input"]["step"].as_str().unwrap();
        let expected = &case["expected"];
        assert_eq!(expected["attributes"], "_web_session=VALUE; path=/; secure; httponly; samesite=lax", "{step}");
        let value = expected["value"].as_str().unwrap();
        let session = expected["session"].as_str().unwrap();
        let read = cipher.read("_web_session", Some(&unescape(value.as_bytes()).unwrap()));
        let Read::Value(read) = read else { panic!("{step}: the Port could not read Rails' cookie: {read:?}") };
        assert_eq!(rails_compat::json::to_string(&read), session, "{step}: session JSON");
        let iv: [u8; 12] = hex(expected["iv_hex"].as_str().unwrap()).try_into().unwrap();
        assert_eq!(escape(&cipher.seal("_web_session", session, iv)), value, "{step}: resealed cookie");
    }
}

#[test]
fn cookie_headers_read_as_rails_reads_them() {
    let cipher = cipher();
    let reads = cases("cookie_read");
    assert!(reads.len() >= 30);
    let mut failures = Vec::new();
    for case in reads {
        let label = case["input"]["label"].as_str().unwrap();
        let header = case["input"]["header"].as_str().unwrap();
        let cookies = parse_cookies(Some(header.as_bytes()));
        let value = cookies.iter().find(|(n, _)| n == b"_web_session").and_then(|(_, v)| v.clone());
        let found = cookies.iter().any(|(n, _)| n == b"_web_session");
        let port = if found { cipher.read("_web_session", value.as_deref()) } else { Read::Nil };
        let read = &case["expected"]["read"];
        let want = if read.get("error").is_some() || read["json"].get("error").is_some() {
            Read::Raise
        } else {
            match read["json"]["value"].as_str().unwrap() {
                "null" => Read::Nil,
                text => Read::Value(serde_json::from_str(text).unwrap()),
            }
        };
        let port_text = |r: &Read| match r {
            Read::Value(v) => rails_compat::json::to_string(v),
            other => format!("{other:?}"),
        };
        if KNOWN_DIFFERENCES.contains(&label) {
            assert!(matches!(want, Read::Value(_)) && port == Read::Nil, "{label}: the known difference changed");
            continue;
        }
        if port_text(&port) != port_text(&want) {
            failures.push(format!("{label}: Reference {}, Port {}", port_text(&want), port_text(&port)));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn csrf_tokens_mask_and_check_as_rails_does() {
    let masks = cases("csrf_mask");
    assert!(masks.len() >= 60);
    for case in masks {
        let input = &case["input"];
        let token = Token::from_stored(input["stored"].as_str().unwrap()).unwrap();
        let pad: [u8; 32] = hex(input["pad_hex"].as_str().unwrap()).try_into().unwrap();
        let form = input["form"].as_array().map(|f| (f[0].as_str().unwrap(), f[1].as_str().unwrap()));
        assert_eq!(token.masked(form, pad), case["expected"]["value"].as_str().unwrap(), "{input}");
    }
    let checks = cases("csrf_valid");
    assert!(checks.len() >= 50);
    for case in checks {
        let input = &case["input"];
        let token = Token::from_stored(input["stored"].as_str().unwrap()).unwrap();
        let valid = token.valid(input["token"].as_str().unwrap(), input["path"].as_str().unwrap(), input["method"].as_str().unwrap());
        assert_eq!(valid, case["expected"]["value"].as_bool().unwrap(), "{input}");
    }
    for case in cases("csrf_origin") {
        let origin = case["input"]["origin"].as_str();
        let port = csrf::valid_origin(origin, "https://notes.test");
        match case["expected"].get("value") {
            Some(v) => assert_eq!(port, Ok(v.as_bool().unwrap()), "{origin:?}"),
            None => assert_eq!(port, Err(csrf::NullOrigin), "{origin:?}"),
        }
    }
}
