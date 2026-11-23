# Passage cutting and the keyword query, through the Reference's own code:
#
# - cuts: Passage::Cutter#cuts for a title, body and checklist flag, with each
#   cut's embedding input and digest (Passage.embedding_input/digest_for)
# - fts_query: Retrieval#fts_query, the FTS5 MATCH expression for a query
#
# Cutter inputs are the seed's notes, hand-picked edge cases and bodies drawn
# from a fixed pseudo-random generator, so the same cases come back each run.
require_relative "frame"

def cuts(title, body, checklist)
  Passage::Cutter.new(title:, body:, checklist:).cuts.map do |cut|
    input = Passage.embedding_input(title:, heading_trail: cut.heading_trail, body: cut.body)
    { "heading_trail" => cut.heading_trail, "body" => cut.body, "embedding_input" => input,
      "digest" => Passage.digest_for(title:, heading_trail: cut.heading_trail, body: cut.body) }
  end
end

edge = [
  [ nil, nil, false ], [ "", "", false ], [ "Title", nil, false ], [ "  Title  ", "", false ], [ nil, "Body only", false ],
  [ "T", "T", false ], [ "T", "# Only a heading", false ], [ "T", "# One\n## Two\n### Three", false ],
  [ nil, "####### seven hashes\ntext", false ], [ nil, "#hashtag\ntext", false ], [ nil, "   # three spaces\ntext", false ],
  [ nil, "    # four spaces\ntext", false ], [ nil, "## closed ##\ntext", false ], [ nil, "##\ttab\ttext\t#\t\ntext", false ],
  [ nil, "# a\n```\n# not a heading\n\n\nstill code\n```\nafter", false ], [ nil, "~~~\nunclosed fence\n# hidden", false ],
  [ nil, "line\r\nwith\r\ncrlf\r\n\r\npara", false ], [ nil, "lone\rcarriage", false ], [ nil, "\n\n\n", false ],
  [ nil, " \t \n\u{00A0}\n\u{3000}", false ], [ "T", "- [ ] a\n\n- [x] b\n   \nc", true ], [ "T", "", true ],
  [ nil, "x" * 1500, false ], [ nil, "x" * 1501, false ], [ nil, ("word " * 400).strip, false ],
  [ nil, "é" * 1501, false ], [ nil, "Sentence one. Sentence two! Sentence three? " * 60, false ],
  [ nil, ("a" * 1499) + " " + ("b" * 10), false ], [ nil, " " + ("c" * 1600), false ],
  [ nil, "para one\n\npara two\n\npara three", false ], [ nil, "# H\n\n\u0000null\u0000", false ],
  [ "Café", "## Ünï\n\nbody", false ], [ nil, "# A\n## B\n# C\ntext under C", false ], [ nil, "## B first\n# A\ntext", false ]
]

pieces = [
  "# Heading", "## Sub heading", "### Deep", "#### Four", "##### Five", "###### Six", "####### Seven",
  "```", "~~~", "```ruby", "", "", "", " ", "\t", "\u{00A0}", "- [ ] task", "- [x] done", "* bullet",
  "Plain sentence.", "Question? Answer!", "Ends without punctuation", "Unicode: café 日本語 👩\u{200D}💻",
  "A long line " + ("lorem ipsum dolor " * 30), "x" * 700, ("y" * 1600), "trailing spaces   ",
  "  leading spaces", "#nospace", "## closed ##", "\r", "tab\tinside", "Mr. Smith went. Then?"
]
random = Random.new(20_261_122)
fuzz = Array.new(300) do
  body = Array.new(random.rand(1..40)) { pieces[random.rand(pieces.size)] }.join(random.rand < 0.2 ? "\r\n" : "\n")
  title = [ nil, "", "Fuzz title", "  Spaced  ", "Ünïcödé" ][random.rand(5)]
  [ title, body, random.rand < 0.25 ]
end

seed = Note.order(:id).map { |note| [ note.title, note.body, note.checklist ] }

cases = (seed + edge + fuzz).map do |title, body, checklist|
  { "input" => { "kind" => "cuts", "title" => title, "body" => body, "checklist" => checklist },
    "expected" => cuts(title, body, checklist) }
end

queries = [
  "", "   ", "sourdough", "Sourdough Starter", "the", "the and of", "how do I deploy to kubernetes?",
  "C++ & Rust's \"borrow\" checker", "naïve café", "日本語の段落", "İstanbul", "ΣΑΣ", "Straße", "ǅungla",
  "x" * 10, (1..40).map { |i| "w#{i}" }.join(" "), "repeat repeat Repeat", "it's", "e-mail", "3.14 v2",
  "emoji 👩\u{200D}💻 test", "under_score", "ﬁle", "Ⅻ", "\u{00A0}spaced\u{00A0}", "a b c", "what is this", "OR AND NOT",
  "\"quoted\"", "*", "-negated", "col:value", "dash—em"
]
user = User.first
queries.each do |query|
  cases << { "input" => { "kind" => "fts_query", "query" => query },
             "expected" => Retrieval.new(user:, query:).send(:fts_query) }
end

Probe.emit(cases)
