# Markdown as the Reference renders note bodies: NotesHelper#render_markdown
# (note pages), and the card preview, render_markdown(truncate(body,
# length: 500, omission: "…", escape: false)). The corpus: the synthetic
# seed's bodies, hand-written edge cases for each enabled extension and
# option, and strings generated from Markdown's building blocks with a fixed
# seed.
require_relative "frame"

helper = ApplicationController.helpers

edge = [
  "", " ", "\n\n", " ", "plain", "line one\nline two", "para one\n\npara two", "trailing spaces  \nnext",
  "# H1\n## H2\n### H3\n#### H4\n##### H5\n###### H6\n####### H7", "Setext\n======\n\nSub\n---",
  "*em* _em_ **strong** __strong__ ***both***", "snake_case_word and foo*bar*baz", "~~struck~~ and ==marked==",
  "<b>raw</b> <script>alert(1)</script> &amp; &copy; &#169; & < > \" '", "<div>\nblock html\n</div>", "<!-- comment -->",
  "[link](https://example.com) [rel](/notes/1) [js](javascript:alert(1)) [data](data:text/html,x) [mail](mailto:a@example.com)",
  "[ref][1]\n\n[1]: https://example.com \"Title\"", "![img](https://example.com/a.png \"t\") ![js](javascript:x)",
  "autolink https://example.com/path?q=1&r=2. and www.example.com and a@example.com and http://x",
  "<https://example.com> <mailto:x@example.com>", "`code` ``co`de`` `<b>`", "    indented code\n    line 2",
  "```\nfenced\n```", "```ruby\ndef x; end\n```", "~~~\ntilde fence\n~~~", "```\nunclosed fence",
  "> quote\n> more\n>> nested", "- a\n- b\n  - c\n    - d", "1. one\n2. two\n10. ten", "* star\n+ plus\n- dash",
  "- [ ] todo\n- [x] done", "| a | b |\n|---|:-:|\n| 1 | 2 |\n| x | y | z |", "a | b\n--|--\n1 | 2",
  "line\\\nbackslash break", "\\*escaped\\* \\_ \\# \\[", "---\n***\n___", "tab\tseparated\tvalues", "crlf\r\nline\r\n\r\npara",
  "lone\rcarriage", "unicode café 日本語 🎉 ΣΑΣ", " sep ", "a\u0000b", "<<<>>>", "&notanentity; &#xZZ;",
  "*unclosed **emphasis", "[unclosed link(", "list\n- right after\n- para", "lax\n1. spacing\n2. here",
  ("> " * 20) + "deep", ("- " * 20) + "deep list", ("[" * 30) + "x" + ("]" * 30), "*" * 100, "_" * 50,
  "x" * 600, ("word " * 150).strip, "Visit https://example.com/<script>", "[a](https://example.com \"<b>\")",
  "http://example.com/a_b_c and http://example.com/(paren)", "foo@bar", "ftp://example.com", "javascript:alert(1)",
  "#hashtag not heading", "#no space", "  # indented heading", "Term\n: definition", "H~2~O and x^2^",
  "footnote[^1]\n\n[^1]: note", "Hello<br>world", "<a href=\"javascript:x\">a</a>", "line one  \n  line two",
  "1) paren list", "- item\n\n  continued para\n- next", "```\n<b>in fence</b>\n```", "    <b>in code</b>"
]

seed = Note.order(:id).pluck(:body).compact

rng = Random.new(20_261_124)
blocks = [ "# ", "## ", "> ", "- ", "* ", "1. ", "    ", "```", "~~~", "| a | b |", "|---|---|", "---", "", "\n", "\n\n",
  "*", "**", "_", "__", "~~", "==", "`", "[", "](", ")", "<", ">", "&", "\\", "https://example.com", "www.example.com",
  "a@example.com", "javascript:", "<b>", "</b>", "word", "two words", "x_y_z", "日本", "🎉", "\t", "  ", "!", "[x]", "- [ ] ", "|" ]
generated = Array.new(1500) { Array.new(rng.rand(1..14)) { blocks.sample(random: rng) }.join }

cases = []
(edge + seed + generated).uniq.each do |text|
  cases << { "input" => { "kind" => "render", "text" => text }, "expected" => Probe.outcome { helper.render_markdown(text) } }
end
(seed + edge.select { |t| t.length > 400 } + [ "é" * 501, "a" * 499 + "🎉🎉", "a" * 500, "a" * 501, "\n" * 600 ]).uniq.each do |text|
  preview = helper.truncate(text, length: 500, omission: "…", escape: false)
  cases << { "input" => { "kind" => "preview", "text" => text },
             "expected" => { "truncated" => preview.to_str, "html" => helper.render_markdown(preview) } }
end
Probe.emit(cases)
