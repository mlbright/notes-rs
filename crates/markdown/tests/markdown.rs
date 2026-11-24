//! Reference-generated expectations (vectors/markdown.json):
//! NotesHelper#render_markdown byte for byte, and the card preview
//! (truncate to 500 characters with "…", then render).

use serde_json::Value;

#[test]
fn markdown_renders_byte_for_byte() {
    let envelope: Value = serde_json::from_str(include_str!("../../../vectors/markdown.json")).unwrap();
    let mut failures = Vec::new();
    let (mut renders, mut previews) = (0, 0);
    for case in envelope["data"].as_array().unwrap() {
        let text = case["input"]["text"].as_str().unwrap();
        match case["input"]["kind"].as_str().unwrap() {
            "render" => {
                renders += 1;
                let want = case["expected"]["value"].as_str().unwrap();
                let got = markdown::render_markdown(text);
                if got != want {
                    failures.push(format!("{text:?}:\n  Reference {want:?}\n  Port      {got:?}"));
                }
            }
            "preview" => {
                previews += 1;
                let truncated = rails_compat::text::truncate(text, 500, "…");
                assert_eq!(truncated, case["expected"]["truncated"].as_str().unwrap(), "{text:?}");
                assert_eq!(markdown::render_markdown(&truncated), case["expected"]["html"].as_str().unwrap(), "{text:?}");
            }
            other => panic!("unknown kind {other}"),
        }
    }
    assert!(renders >= 1500 && previews >= 10, "the corpus shrank");
    assert!(
        failures.is_empty(),
        "{} of {renders} differ:\n{}",
        failures.len(),
        failures.iter().take(15).cloned().collect::<Vec<_>>().join("\n")
    );
}
