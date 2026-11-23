# Redcarpet's Markdown core

The C files here are copied unchanged from the redcarpet 3.6.1 gem
(`ext/redcarpet/`), the version the Reference's Gemfile.lock pins: the
sundown parser and its HTML renderer, without the Ruby bindings
(`rc_markdown.c`, `rc_render.c`) or SmartyPants. `SHA256SUMS` lists their
hashes; `COPYING` is the gem's licence (MIT/ISC).

`notes.c` is the Port's own: it builds the renderer the way
`NotesHelper#render_markdown` configures `Redcarpet::Render::HTML` and
`Redcarpet::Markdown`, and prints `link_attributes` as the gem's
`cb_link_attribute` does.

Decision 9 of the conversion plan: replacing this with a Rust engine is a
deliberate rendering change for after Rails is retired.
