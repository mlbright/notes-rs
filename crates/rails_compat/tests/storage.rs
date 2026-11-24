//! Reference-generated expectations (vectors/storage.json): I18n's
//! transliteration table and Content-Disposition for filenames.

use rails_compat::message::content_disposition;
use serde_json::Value;

#[test]
fn content_disposition_matches_the_reference() {
    let envelope: Value = serde_json::from_str(include_str!("../../../vectors/storage.json")).unwrap();
    let mut n = 0;
    for case in envelope["data"].as_array().unwrap() {
        match case["input"]["kind"].as_str().unwrap() {
            "approximations" => {
                let table = case["expected"]["value"].as_object().unwrap();
                assert_eq!(table.len(), rails_compat::transliterate::APPROXIMATIONS.len());
                for (c, v) in rails_compat::transliterate::APPROXIMATIONS {
                    assert_eq!(table[&c.to_string()], *v, "{c}");
                }
            }
            "content_disposition" => {
                n += 1;
                let name = case["input"]["filename"].as_str().unwrap();
                assert_eq!(content_disposition("attachment", name), case["expected"]["attachment"].as_str().unwrap(), "{name:?}");
            }
            _ => {}
        }
    }
    assert!(n >= 15);
}
