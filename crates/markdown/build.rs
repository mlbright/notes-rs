//! Compiles the vendored Redcarpet C core (c/) and the Port's shim.
fn main() {
    let files = ["autolink.c", "buffer.c", "houdini_href_e.c", "houdini_html_e.c", "html.c", "markdown.c", "stack.c", "notes.c"];
    let mut build = cc::Build::new();
    build.include("c").warnings(false).flag_if_supported("-fvisibility=hidden");
    for f in files {
        build.file(format!("c/{f}"));
        println!("cargo:rerun-if-changed=c/{f}");
    }
    for h in ["autolink.h", "buffer.h", "houdini.h", "html.h", "html_blocks.h", "markdown.h", "stack.h"] {
        println!("cargo:rerun-if-changed=c/{h}");
    }
    build.compile("notesmarkdown");
}
