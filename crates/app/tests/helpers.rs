//! Reference-generated expectations (vectors/helpers.json):
//! distance_of_time_in_words, pagy's series_nav and number_with_delimiter.

use notes::pagy::Pagy;
use notes::params::parse_query;
use rails_compat::text::{distance_of_time_in_words, number_with_delimiter};
use rails_compat::time::parse_iso8601;
use serde_json::Value;

#[test]
fn view_helpers_match_the_reference() {
    let envelope: Value = serde_json::from_str(include_str!("../../../vectors/helpers.json")).unwrap();
    let mut failures = Vec::new();
    let mut seen = std::collections::HashMap::new();
    for case in envelope["data"].as_array().unwrap() {
        let (input, expected) = (&case["input"], &case["expected"]);
        let kind = input["kind"].as_str().unwrap();
        *seen.entry(kind.to_string()).or_insert(0) += 1;
        match kind {
            "distance" => {
                let from = parse_iso8601(input["from"].as_str().unwrap()).unwrap();
                let to = parse_iso8601(input["to"].as_str().unwrap()).unwrap();
                let got = distance_of_time_in_words(from, to);
                if got != expected["value"] {
                    failures.push(format!("{input}: Reference {}, Port {got:?}", expected["value"]));
                }
            }
            "series_nav" => {
                let (path, query) = input["path"].as_str().unwrap().split_once('?').unwrap_or((input["path"].as_str().unwrap(), ""));
                let query = parse_query(query).unwrap();
                let page = input["page"].as_i64().unwrap_or_else(|| Pagy::resolve_page(&query));
                let pagy = Pagy::new(input["count"].as_i64().unwrap(), page);
                let want = &expected["value"];
                if want["pages"] != pagy.pages() || want["page"] != pagy.page || want["nav"] != pagy.series_nav(path, &query) {
                    failures.push(format!(
                        "{input}:\n  Reference {}\n  Port      {} {} {}",
                        want,
                        pagy.pages(),
                        pagy.page,
                        pagy.series_nav(path, &query)
                    ));
                }
            }
            "delimiter" => assert_eq!(expected["value"], number_with_delimiter(input["number"].as_i64().unwrap())),
            other => panic!("unknown kind {other}"),
        }
    }
    assert!(seen["distance"] >= 200 && seen["series_nav"] >= 800, "the corpus shrank");
    assert!(failures.is_empty(), "{} differ:\n{}", failures.len(), failures.iter().take(10).cloned().collect::<Vec<_>>().join("\n"));
}
