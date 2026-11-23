# ActiveSupport's JSON encoding and Active Record's time columns:
#
# - string: value.to_json, as serialized columns write it
# - render_string: value.to_json(escape: false), as `render json:` writes it
# - read_time: a datetime(6) column's stored text, read back through the
#   attribute type and encoded as JSON
# - write_time: a time with given microseconds, as Active Record binds it
#   when writing a datetime(6) column
# - heading_trail: how Passage's JSON-serialized heading_trail is stored
require_relative "frame"

strings = [
  "", "plain", "<script>alert(\"x\")</script>", "a & b", "it's", "back\\slash", "/path/", "tab\there",
  "line\nbreak", "cr\rret", "\u0000\u0001\u001f\u007f", "\u{2028}\u{2029}", "é", "日本語", "👩\u{200D}💻", "\u{1F600}",
  "\u{00A0}", "\u{FEFF}", "\u{200B}", "e\u{0301}", "\"quoted\"", "{}[]", "\u0085",
  "\b\f", "\e[0m", "</script>", "\u{10FFFF}"
]

stored_times = [
  "2026-01-05 13:00:00.123456", "2026-01-05 14:00:00.999999", "2026-01-05 23:00:00", "2026-01-06 08:00:00.500000",
  "2026-01-05 09:00:00.000001", "2026-01-05 09:00:00.0005", "2026-01-05 09:00:00.5", "1999-12-31 23:59:59.999999",
  "2026-01-05T09:00:00", "2026-01-05 09:00"
]

usecs = [ 0, 1, 500, 999, 1_000, 123_456, 500_000, 999_999 ]

created_at = Note.type_for_attribute("created_at")
cases = strings.map { |s| { "input" => { "kind" => "string", "value" => s }, "expected" => s.to_json } }
# `render json:` in Rails 8.1 passes escape: false (escape_json_responses is off).
strings.each do |s|
  cases << { "input" => { "kind" => "render_string", "value" => s }, "expected" => s.to_json(escape: false) }
end
stored_times.each do |text|
  cases << { "input" => { "kind" => "read_time", "value" => text },
             "expected" => Probe.outcome { created_at.deserialize(text).to_json } }
end
usecs.each do |usec|
  time = Time.utc(2026, 1, 5, 9, 0, 0, usec)
  cases << { "input" => { "kind" => "write_time", "usec" => usec },
             "expected" => ActiveRecord::Base.connection.type_cast(created_at.serialize(time)) }
end
[ [], [ "Plain" ], [ "Q&A <draft> / “notes”", "\u{2028}", "'quoted' \\ back" ], [ "Café", "日本語" ] ].each do |trail|
  cases << { "input" => { "kind" => "heading_trail", "value" => trail },
             "expected" => Passage.type_for_attribute("heading_trail").serialize(trail) }
end

Probe.emit(cases)
