//! Reference-generated expectations (vectors/rack_mime.json): Rack's MIME
//! table and lookups, which ActionDispatch::Static and Rack::Files use.

use notes::static_files::mime_type;
use serde_json::Value;

#[test]
fn rack_mime_matches_the_reference() {
    let envelope: Value = serde_json::from_str(include_str!("../../../vectors/rack_mime.json")).unwrap();
    for case in envelope["data"].as_array().unwrap() {
        match case["input"]["kind"].as_str().unwrap() {
            "table" => {
                let table = case["expected"]["value"].as_object().unwrap();
                assert_eq!(table.len(), notes::rack_mime::MIME_TYPES.len());
                for (ext, ty) in notes::rack_mime::MIME_TYPES {
                    assert_eq!(table[*ext], *ty, "{ext}");
                }
            }
            "lookup" => {
                assert_eq!(case["expected"]["value"].as_str(), mime_type(case["input"]["ext"].as_str().unwrap()), "{}", case["input"])
            }
            "default_static_extension" => assert_eq!(case["expected"]["value"], ".html"),
            _ => {}
        }
    }
}
