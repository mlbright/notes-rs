# NotesController#generate_zip (rubyzip 3.4.0's OutputStream over Ruby's
# compiled-in zlib 1.3.1) at a fixed DOS time, for the bulk export's zips:
# names (non-ASCII, nested, duplicate, invalid), empty and large contents.
require_relative "frame"

require "zip"
FIXED = Zip::DOSTime.from_time(Time.new(2026, 1, 5, 12, 34, 56))
Zip::DOSTime.define_singleton_method(:now) { FIXED }

def zip_of(files)
  NotesController.new.send(:generate_zip, files)
end

rng = Random.new(7)
words = %w[alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu]
long = Array.new(30_000) { words.sample(random: rng) }.join(" ")
noise = Array.new(70_000) { rng.rand(256) }.pack("C*").unpack1("H*")
corpus = {
  "none" => [],
  "one" => [ { filename: "Groceries.md", content: "# Groceries\n\n- milk\n" } ],
  "empty content" => [ { filename: "note-4.md", content: "" } ],
  "unicode" => [ { filename: "Café ☕ 日本.md", content: "Ünïcödé 🎌\r\nline" } ],
  "nested" => [ { filename: "a/b/c.md", content: "x" }, { filename: "dir/.md", content: "y" } ],
  "duplicate" => [ { filename: "Same.md", content: "first" }, { filename: "Same.md", content: "second" }, { filename: "Other.md", content: "third" } ],
  "long text" => [ { filename: "long.md", content: long } ],
  "incompressible" => [ { filename: "noise.md", content: noise } ],
  "many" => (1..40).map { |i| { filename: "note-#{i}.md", content: "Note #{i}\n" * i } },
  "leading slash" => [ { filename: "/etc.md", content: "x" } ],
  "backslash" => [ { filename: "a\\b.md", content: "x" } ],
}
cases = corpus.map do |label, files|
  outcome = Probe.outcome { zip_of(files).unpack1("H*") }
  { "input" => { "label" => label, "files" => files.map { |f| { "filename" => f[:filename], "content" => f[:content] } } },
    "expected" => outcome }
end
cases << { "input" => { "kind" => "zone" }, "expected" => { "value" => Time.now.zone } }
Probe.emit(cases)
