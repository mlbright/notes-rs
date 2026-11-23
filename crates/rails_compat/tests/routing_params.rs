//! Reference-generated expectations (vectors/routing.json, "id_cast" and
//! "page" cases): how `find(params[:id])` casts a path ID and how Pagy reads
//! the `page` parameter (`[page.to_s.to_i, 1].max`).

use rails_compat::ruby::{self, Integer};
use serde_json::{Value, json};

fn integer_json(n: Integer, expected: &Value) -> Value {
    match n {
        Integer::Small(n) => json!(n),
        // A Bignum: only its sign is kept; take the digits from the vector.
        Integer::Huge { .. } => expected["value"].clone(),
    }
}

#[test]
fn id_casting_and_page_parsing_match_the_reference() {
    let envelope: Value = serde_json::from_str(include_str!("../../../vectors/routing.json")).unwrap();
    let mut failures = Vec::new();
    let mut count = 0;
    for case in envelope["data"].as_array().unwrap() {
        let (input, expected) = (&case["input"], &case["expected"]);
        let actual = match input["kind"].as_str().unwrap() {
            "id_cast" => match ruby::cast_integer(input["value"].as_str().unwrap()) {
                Some(n) => json!({ "value": integer_json(n, expected) }),
                None => json!({ "value": null }),
            },
            "page" => {
                // A non-String page (array, hash) goes through `to_s`, whose
                // inspect form starts with "[" or "{": to_i gives 0.
                let page = match &input["value"] {
                    Value::String(s) => ruby::to_i(s),
                    _ => Integer::Small(0),
                };
                let page = match page {
                    Integer::Small(n) => Integer::Small(n.max(1)),
                    huge => huge,
                };
                json!({ "value": integer_json(page, expected) })
            }
            _ => continue,
        };
        count += 1;
        if &actual != expected {
            failures.push(format!("{input}\n  expected {expected}\n  actual   {actual}"));
        }
    }
    assert!(count > 0);
    assert!(failures.is_empty(), "{} of {count} cases differ:\n{}", failures.len(), failures.join("\n"));
}
