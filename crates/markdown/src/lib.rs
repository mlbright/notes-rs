//! Markdown as the Reference renders note bodies: `NotesHelper#render_markdown`
//! (Redcarpet 3.6.1's C core, compiled in; c/README.md), checked against
//! vectors/markdown.json.

use std::os::raw::c_void;

unsafe extern "C" {
    fn notes_markdown_render(text: *const u8, size: usize) -> *mut c_void;
    fn notes_markdown_data(ob: *const c_void, size: *mut usize) -> *const u8;
    fn notes_markdown_free(ob: *mut c_void);
}

/// Redcarpet's output for `text`'s bytes.
pub fn render(text: &str) -> String {
    // SAFETY: the C side reads `size` bytes from `text`, returns a buffer it
    // owns, which is read here and released exactly once.
    let bytes = unsafe {
        let ob = notes_markdown_render(text.as_ptr(), text.len());
        assert!(!ob.is_null(), "Redcarpet could not allocate its output buffer");
        let mut size = 0;
        let data = notes_markdown_data(ob, &mut size);
        let bytes = if size == 0 { Vec::new() } else { std::slice::from_raw_parts(data, size).to_vec() };
        notes_markdown_free(ob);
        bytes
    };
    // The renderer copies input byte ranges and adds ASCII, so UTF-8 input
    // gives UTF-8 output.
    String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

/// `render_markdown(text)`: "" for a blank text, else the rendered HTML.
pub fn render_markdown(text: &str) -> String {
    if text.chars().all(char::is_whitespace) { String::new() } else { render(text) }
}
