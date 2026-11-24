# Marcel (the gem Active Storage identifies uploads with), as loaded with its
# definitions: the extension, parent and magic tables, and
# Marcel::MimeType.for over a corpus: a file built to satisfy each magic
# rule, common real formats, filenames and declared types.
require_relative "frame"
require "marcel"
require "stringio"

def dump_matches(matches)
  matches.map do |offset, value, children|
    o = offset.is_a?(Range) ? [ offset.begin, offset.end ] : offset
    v = if value.nil? then { "none" => true }
        elsif value.is_a?(Regexp) then { "regex" => value.source, "options" => value.options }
        else { "hex" => value.b.unpack1("H*") }
        end
    entry = [ o, v ]
    entry << dump_matches(children) if children
    entry
  end
end

cases = []
cases << { "input" => { "kind" => "tables" },
           "expected" => { "extensions" => Marcel::EXTENSIONS, "parents" => Marcel::TYPE_PARENTS,
                           "magic" => Marcel::MAGIC.map { |type, matches| [ type, dump_matches(matches) ] } } }

# A file satisfying a rule's first alternative and its first child's, each
# value written at its (absolute) offset.
def overlay(buf, offset, value)
  start = offset.is_a?(Range) ? offset.begin : offset
  buf << ("\0".b * (start + value.bytesize - buf.bytesize)) if buf.bytesize < start + value.bytesize
  buf[start, value.bytesize] = value.b
end

def sample_for(matches)
  offset, value, children = matches.first
  return nil if value.nil? || value.is_a?(Regexp)
  buf = "".b
  overlay(buf, offset, value)
  while children
    o, v, c = children.first
    return nil if v.nil? || v.is_a?(Regexp)
    overlay(buf, o, v)
    children = c
  end
  buf
end

samples = {}
Marcel::MAGIC.each { |type, matches| (s = sample_for(matches)) && samples["magic:#{type}"] = s }
samples.merge!(
  "empty" => "".b, "text" => "hello world\n", "utf8" => "café ☕\n", "html" => "<!DOCTYPE html><html></html>", "svg" => "<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>",
  "xml" => "<?xml version=\"1.0\"?><a/>", "json" => "{\"a\":1}", "csv" => "a,b\n1,2\n", "binary" => (0..255).to_a.pack("C*"),
  "png" => File.binread(Rails.root.join("public/icon.png")), "pdf" => "%PDF-1.4\n%âãÏÓ\n", "zip" => "PK\x03\x04".b + ("\0".b * 26),
  "docx" => "PK\x03\x04".b + ("\0".b * 26) + "[Content_Types].xml".b + ("\0".b * 30) + "word/".b, "gif" => "GIF89a\x01\x00".b,
  "jpeg" => "\xFF\xD8\xFF\xE0\x00\x10JFIF\x00".b, "mp4" => "\x00\x00\x00\x18ftypisom".b, "webm" => "\x1A\x45\xDF\xA3".b, "ogg" => "OggS".b + ("\0".b * 25) + "vorbis".b,
  "wav" => "RIFF\x00\x00\x00\x00WAVEfmt ".b, "bz2" => "BZh9".b, "markdown" => "# Title\n\n- item\n"
)
names = [ nil, "file", "photo.png", "PHOTO.PNG", "doc.pdf", "notes.md", "data.csv", "page.html", "image.svg", "archive.zip", "report.docx",
  "movie.mp4", "song.mp3", "voice.ogg", "x.txt", "weird.unknownext", ".hidden", "a.tar.gz", "noext." ]
declared = [ nil, "application/octet-stream", "image/png", "text/plain", "text/html; charset=utf-8", "application/pdf", "TEXT/PLAIN", "garbage", "image/svg+xml", "" ]
rng = Random.new(42)
samples.each do |label, data|
  combos = [ [ nil, nil ] ] + Array.new(4) { [ names.sample(random: rng), declared.sample(random: rng) ] }
  combos << [ "photo.png", "image/png" ] if label.start_with?("png", "magic:image/png")
  combos.uniq.each do |name, type|
    result = Probe.outcome { Marcel::MimeType.for(StringIO.new(data), name: name, declared_type: type) }
    cases << { "input" => { "kind" => "for", "label" => label, "data_hex" => data.unpack1("H*"), "name" => name, "declared_type" => type },
               "expected" => result }
  end
end
names.each do |name|
  declared.each do |type|
    cases << { "input" => { "kind" => "for", "label" => "no data", "data_hex" => nil, "name" => name, "declared_type" => type },
               "expected" => Probe.outcome { Marcel::MimeType.for(nil, name: name, declared_type: type) } }
  end
end
Probe.emit(cases)
