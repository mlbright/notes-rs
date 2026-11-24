# Rails' request_parameters for multipart bodies (Rack 3.2's parser, then
# ActionDispatch::ParamBuilder): boundaries, Content-Disposition parsing,
# filenames, part limits and malformed bodies. Uploads are reported as
# their original filename bytes, ActiveStorage::Filename's sanitized form,
# declared type and data.
require_relative "frame"
require "rack/mock"

def dump(value)
  case value
  when Hash, ActionController::Parameters then value.to_h.map { |k, v| [ k.b.unpack1("H*"), dump(v) ] }
  when Array then { "array" => value.map { |v| dump(v) } }
  when ActionDispatch::Http::UploadedFile
    { "file" => { "filename_hex" => value.original_filename&.b&.unpack1("H*"),
                  "sanitized" => value.original_filename && ActiveStorage::Filename.new(value.original_filename).sanitized,
                  "type" => value.content_type, "data_hex" => value.read.b.unpack1("H*") } }
  when String then { "string_hex" => value.b.unpack1("H*"), "valid" => value.valid_encoding?, "encoding" => value.encoding.name }
  else { "other" => value.inspect }
  end
end

B = "XyZ123"
def head_lines(lines) = lines.map { |l| "#{l}\r\n" }.join
def part(lines, body) = "#{head_lines(lines)}\r\n#{body}"
def form(*parts, boundary: B, close: true)
  (parts.map { |p| "--#{boundary}\r\n#{p}\r\n" }.join + (close ? "--#{boundary}--\r\n" : "")).b
end
def field(name, value) = part([ "Content-Disposition: form-data; name=\"#{name}\"" ], value)
def file(name, filename, data, type = "application/octet-stream")
  part([ "Content-Disposition: form-data; name=\"#{name}\"; filename=\"#{filename}\"", ("Content-Type: #{type}" if type) ].compact, data)
end
png = File.binread(Rails.root.join("public/icon.png"))
ct = "multipart/form-data; boundary=#{B}"

corpus = {
  "text and file" => [ ct, form(field("title", "Hello"), file("files[]", "icon.png", png, "image/png")) ],
  "browser upload with the hidden field" => [ ct, form(field("authenticity_token", "abc"), field("files[]", ""), file("files[]", "a.txt", "hello\n", "text/plain"), file("files[]", "b.bin", "\x00\x01\xFF".b)) ],
  "no file chosen" => [ ct, form(field("files[]", ""), file("files[]", "", "", "application/octet-stream")) ],
  "nested names" => [ ct, form(field("note[title]", "T"), file("note[files][]", "x.txt", "x"), file("note[files][]", "y.txt", "y")) ],
  "same name twice" => [ ct, form(file("files", "x.txt", "x"), file("files", "y.txt", "y")) ],
  "windows path" => [ ct, form(file("files[]", "C:\\Users\\me\\photo.png", "p")) ],
  "unix path" => [ ct, form(file("files[]", "/home/me/photo.png", "p")) ],
  "trailing slash" => [ ct, form(file("files[]", "dir/", "p")) ],
  "only a slash" => [ ct, form(file("files[]", "/", "p")) ],
  "escaped quote" => [ ct, form(part([ "Content-Disposition: form-data; name=\"f\"; filename=\"a\\\"b.txt\"" ], "q")) ],
  "escaped name" => [ ct, form(part([ "Content-Disposition: form-data; name=\"a\\\"b\"" ], "q")) ],
  "filename star" => [ ct, form(part([ "Content-Disposition: form-data; name=\"f\"; filename*=UTF-8''caf%C3%A9.txt" ], "q")) ],
  "filename and star" => [ ct, form(part([ "Content-Disposition: form-data; name=\"f\"; filename=\"plain.txt\"; filename*=UTF-8''st%61r.txt" ], "q")) ],
  "percent filename" => [ ct, form(file("f", "caf%C3%A9.txt", "q")) ],
  "percent invalid" => [ ct, form(file("f", "100%.txt", "q")) ],
  "percent mixed" => [ ct, form(file("f", "a%41%zz.txt", "q")) ],
  "percent slash" => [ ct, form(file("f", "a%2Fb.txt", "q")) ],
  "utf8 filename" => [ ct, form(file("f", "café ☕.txt", "q")) ],
  "invalid utf8 filename" => [ ct, form(file("f", "bad\xFF\xFEname.txt".b, "q")) ],
  "truncated utf8 filename" => [ ct, form(file("f", "x\xE2\x82.txt".b, "q")) ],
  "percent invalid utf8" => [ ct, form(file("f", "x%FF.txt", "q")) ],
  "control filename" => [ ct, form(file("f", "a:b\tc.txt", "q")) ],
  "spaces filename" => [ ct, form(file("f", "  spaced.txt  ", "q")) ],
  "unquoted" => [ ct, form(part([ "Content-Disposition: form-data; name=f; filename=plain.txt" ], "q")) ],
  "unquoted trailing" => [ ct, form(part([ "Content-Disposition: form-data; name=f; filename=plain.txt   " ], "q")) ],
  "unquoted with semicolon space" => [ ct, form(part([ "Content-Disposition: form-data; name= f ; filename= a.txt ;" ], "q")) ],
  "unterminated quote" => [ ct, form(part([ "Content-Disposition: form-data; name=\"f\"; filename=\"abc.txt" ], "q")) ],
  "unterminated with escape" => [ ct, form(part([ "Content-Disposition: form-data; name=\"f\"; filename=\"ab\\c.txt" ], "q")) ],
  "no name" => [ ct, form(part([ "Content-Disposition: form-data; filename=\"n.txt\"" ], "q")) ],
  "no name no filename" => [ ct, form(part([ "Content-Disposition: form-data; foo=bar" ], "q")) ],
  "no name typed" => [ ct, form(part([ "Content-Disposition: form-data; foo=bar", "Content-Type: application/json" ], "{}")) ],
  "disposition without params" => [ ct, form(part([ "Content-Disposition: form-data" ], "q")) ],
  "content id" => [ ct, form(part([ "Content-ID: cid1" ], "q")) ],
  "no headers" => [ ct, form(part([], "q")) ],
  "lowercase headers" => [ ct, form(part([ "content-disposition: form-data; name=\"f\"; filename=\"l.txt\"", "content-type: text/plain" ], "q")) ],
  "space before colon" => [ ct, form(part([ "Content-Disposition : form-data; name=\"f\"", "Content-Type : text/plain" ], "q")) ],
  "folded disposition" => [ ct, form(part([ "Content-Disposition: form-data;\r\n name=\"folded\"" ], "q")) ],
  "typed params" => [ ct, form(file("f", "i.png", "q", "Image/PNG; foo=bar")) ],
  "no content type" => [ ct, form(file("f", "i.png", "q", nil)) ],
  "tab after colon" => [ ct, form(part([ "Content-Disposition:\tform-data; name=\"f\"; filename=\"t.txt\"", "Content-Type:\ttext/plain" ], "q")) ],
  "long disposition" => [ ct, form(part([ "Content-Disposition: form-data; name=\"#{"n" * 1600}\"", "Content-ID: fromid" ], "q")) ],
  "many params" => [ ct, form(part([ "Content-Disposition: form-data; " + (1..20).map { |i| "p#{i}=v" }.join("; ") + "; name=\"late\"" ], "q")) ],
  "empty file" => [ ct, form(file("f", "empty.txt", "")) ],
  "crlf in data" => [ ct, form(file("f", "c.txt", "a\r\nb\r\n\r\n")) ],
  "boundary lookalike" => [ ct, form(file("f", "l.txt", "x\r\n--#{B}x\r\n--#{B}-y")) ],
  "boundary without crlf" => [ ct, form(file("f", "l.txt", "x--#{B}\r\ny")) ],
  "preamble and epilogue" => [ ct, "preamble\r\n".b + form(field("a", "1")) + "epilogue".b ],
  "preamble without crlf" => [ ct, "preamble".b + form(field("a", "1")) ],
  "only close" => [ ct, "--#{B}--\r\n".b ],
  "only close no crlf" => [ ct, "--#{B}--".b ],
  "close then junk" => [ ct, "--#{B}--\r\nmore".b ],
  "empty body" => [ ct, "".b ],
  "no closing boundary" => [ ct, form(field("a", "1"), close: false) ],
  "truncated part" => [ ct, "--#{B}\r\nContent-Disposition: form-data; name=\"a\"\r\n\r\nvalue".b ],
  "truncated head" => [ ct, "--#{B}\r\nContent-Disposition: form-data; name=\"a\"\r\n".b ],
  "no boundary in body" => [ ct, "just text".b ],
  "bare lf" => [ ct, form(field("a", "1")).gsub("\r\n", "\n") ],
  "close without final crlf" => [ ct, form(field("a", "1")).chomp ],
  "empty field" => [ ct, form(field("a", "")) ],
  "invalid utf8 field" => [ ct, form(field("a", "\xFF\xFE".b)) ],
  "invalid utf8 name" => [ ct, form(field("\xFF".b, "v")) ],
  "latin1 field" => [ ct, form(part([ "Content-Disposition: form-data; name=\"a\"", "Content-Type: text/plain; charset=iso-8859-1" ], "caf\xE9".b)) ],
  "utf8 charset field" => [ ct, form(part([ "Content-Disposition: form-data; name=\"a\"", "Content-Type: text/plain; charset=\"UTF-8\"" ], "ok")) ],
  "unknown charset" => [ ct, form(part([ "Content-Disposition: form-data; name=\"a\"", "Content-Type: text/plain; charset=bogus" ], "ok")) ],
  "conflicting types" => [ ct, form(field("a", "1"), field("a[b]", "2")) ],
  "file then hash" => [ ct, form(file("a", "x.txt", "x"), field("a[b]", "2")) ],
  "deep name" => [ ct, form(field("a" + "[b]" * 40, "v")) ],
  "bracket name" => [ ct, form(field("a[]b", "v"), field("[x]", "y"), field("c[", "z")) ],
  "127 files" => [ ct, form(*(1..127).map { |i| file("files[]", "f#{i}.txt", "x") }) ],
  "128 files" => [ ct, form(*(1..128).map { |i| file("files[]", "f#{i}.txt", "x") }) ],
  "128 empty filenames" => [ ct, form(*(1..128).map { |i| file("files[]", "", "") }) ],
  "4095 parts" => [ ct, form(*(1..4095).map { |i| field("p#{i}", "v") }) ],
  "4096 parts" => [ ct, form(*(1..4096).map { |i| field("p#{i}", "v") }) ],
  "big preamble" => [ ct, ("x" * 20_000).b + "\r\n" + form(field("a", "1")) ],
}
boundaries = {
  "quoted boundary" => [ "multipart/form-data; boundary=\"a b+c\"", "a b+c" ],
  "boundary first" => [ "multipart/form-data; boundary=q1; charset=utf-8", "q1" ],
  "boundary last" => [ "multipart/form-data; charset=utf-8; boundary=q2", "q2" ],
  "uppercase" => [ "MULTIPART/FORM-DATA; BOUNDARY=Q3", "Q3" ],
  "regex specials" => [ "multipart/form-data; boundary=a.b*c(d)[e]$", "a.b*c(d)[e]$" ],
  "comma after" => [ "multipart/form-data; boundary=q4,x=y", "q4" ],
  "space before equals" => [ "multipart/form-data; boundary =q5", "q5" ],
  "two boundaries" => [ "multipart/form-data; boundary=q6; boundary=q7", "q6" ],
  "boundary star" => [ "multipart/form-data; boundary*=q8; boundary=q8", "q8" ],
  "seventy" => [ "multipart/form-data; boundary=#{"b" * 70}", "b" * 70 ],
  "seventy one" => [ "multipart/form-data; boundary=#{"b" * 71}", "b" * 71 ],
  "mixed" => [ "multipart/mixed; boundary=m1", "m1" ],
  "related" => [ "multipart/related; boundary=m2", "m2" ],
  "alternative" => [ "multipart/alternative; boundary=m3", "m3" ],
  "comma media type" => [ "multipart/form-data, boundary=m4", "m4" ],
  "spaces around" => [ "multipart/form-data ; boundary=m5", "m5" ],
  "no boundary param" => [ "multipart/form-data", "nb" ],
  "empty boundary" => [ "multipart/form-data; boundary=", "" ],
  "boundary in other param" => [ "multipart/form-data; xboundary=m6", "m6" ],
  "boundary word earlier" => [ "multipart/form-data; note=boundaryless; boundary=m7", "m7" ],
}
[ 31, 32 ].each do |n|
  corpus["multipart depth #{n}"] = [ ct, form(field("a" + "[b]" * n, "v")) ]
  corpus["form depth #{n}"] = [ "application/x-www-form-urlencoded", ("a" + "%5Bb%5D" * n + "=v").b ]
end
corpus["form trailing nul"] = [ "application/x-www-form-urlencoded", "a=1&b=2\0".b ]
corpus["form two trailing nuls"] = [ "application/x-www-form-urlencoded", "a=1&b=2\0\0".b ]
corpus["multipart without boundary as form"] = [ "multipart/form-data", "a=1&b=%41".b ]
boundaries.each do |label, (type, b)|
  corpus[label] = [ type, form(field("a", "1"), file("f", "x.txt", "x"), boundary: b) ]
end

cases = corpus.map do |label, (type, body)|
  env = Rack::MockRequest.env_for("/notes/1/attachments", method: "POST", input: body, "CONTENT_TYPE" => type)
  result = Probe.outcome { dump(ActionDispatch::Request.new(env).request_parameters) }
  { "input" => { "label" => label, "content_type" => type, "body_hex" => body.unpack1("H*") }, "expected" => result }
end
[ 31, 32, 99, 100 ].each do |n|
  query = "a" + "[b]" * n + "=v"
  env = Rack::MockRequest.env_for("/notes?#{query}")
  # Too deep to dump as JSON: whether it parses is enough.
  result = Probe.outcome { ActionDispatch::Request.new(env).query_parameters && "parsed" }
  cases << { "input" => { "label" => "query depth #{n}", "query" => query }, "expected" => result }
end
Probe.emit(cases)
