# Format negotiation for the HTML controllers: the registered MIME types
# (Mime::SET, in order), `request.formats` for Accept headers, `format`
# parameters, extensions and XHR, and which format a `respond_to` with html
# and json (require_login, set_note) or with turbo_stream and html
# (toggle_checklist_item) picks, or none (406).
require_relative "frame"

cases = Mime::SET.map do |m|
  { "input" => { "kind" => "mime", "symbol" => m.symbol.to_s },
    "expected" => { "string" => m.to_s, "synonyms" => m.instance_variable_get(:@synonyms),
                    "extensions" => Mime::EXTENSION_LOOKUP.select { |_, t| t == m }.keys } }
end

accepts = [ nil, "", "*/*", "text/html", "application/json", "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
  "text/vnd.turbo-stream.html, text/html, application/xhtml+xml", "application/json, text/plain, */*", "text/*", "application/*",
  "text/plain", "image/png", "application/xml", "text/xml", "text/xml, application/xml", "application/xml, text/xml;q=0.5",
  "application/xhtml+xml", "application/atom+xml, application/xml", "*/*;q=0.5, application/json", "text/html;q=0.1, application/json;q=0.2",
  "application/json;q=1, text/html", "text/html; charset=utf-8", "text/html;level=1", "TEXT/HTML", "application/vnd.api+json",
  "foo/bar", "foo/bar, text/html", "text/html, */*", "*/*, application/json", "application/json;q=0", "application/json;q=\"0.5\", text/html;q=0.4",
  "text/html,,application/json", " text/html ", "text/html;q=abc", "application/json;q=0.555, text/html;q=0.554", "image/*",
  "text/markdown", "text/csv, */*", "application/x-www-form-urlencoded", "multipart/form-data", "text/javascript", "application/pdf;q=0.9, text/html;q=0.9",
  "foo", "text", "text/html/x", "a b/c", "text/html, foo", "text/html;", "text/html; q=0.5, application/json", "text/html;q=0.5;level=1, application/json;q=0.6",
  "*/*;q=0.1", "text/html\tapplication/json", "text/html , application/json", "application/json, text/xml;q=0.9, application/xml;q=0.8",
  "application/rss+xml, application/xml;q=0.9, text/html;q=0.9", "text/html, application/json, */*;q=0.01", "application/json; charset=utf-8, text/html",
  "text/*, application/json", "text/html;q=1.5, application/json" ]
xhr = [ false, true ]
requests = []
accepts.each { |a| xhr.each { |x| requests << { "accept" => a, "xhr" => x } } }
[ "html", "json", "turbo_stream", "xml", "js", "xyz", "md", "" ].each do |f|
  requests << { "format" => f, "accept" => "application/json" }
  requests << { "format" => f }
end
[ "/notes.json", "/notes.html", "/notes.xml", "/notes.xyz", "/notes/1.json" ].each { |p| requests << { "path" => p } }
[ "/notes.json", "/notes.html" ].each { |p| requests << { "path" => p, "accept" => "text/html" } }
requests << { "content_type" => "application/json", "xhr" => true }
requests << { "content_type" => "application/json" }

requests.each do |r|
  env = Rack::MockRequest.env_for("https://notes.test#{r['path'] || '/notes'}")
  env["HTTP_ACCEPT"] = r["accept"] unless r["accept"].nil?
  env["HTTP_X_REQUESTED_WITH"] = "XMLHttpRequest" if r["xhr"]
  env["CONTENT_TYPE"] = r["content_type"] if r["content_type"]
  request = ActionDispatch::Request.new(env)
  request.path_parameters = r.key?("format") ? { format: r["format"] } : {}
  formats = Probe.outcome { request.formats.map(&:to_s) }
  pick = lambda do |symbols|
    Probe.outcome do
      collector = ActionController::MimeResponds::Collector.new(symbols, request.variant)
      symbols.each { |s| collector.custom(Mime[s]) }
      collector.negotiate_format(request)&.symbol&.to_s
    end
  end
  cases << { "input" => { "kind" => "formats" }.merge(r),
             "expected" => { "formats" => formats, "html_json" => pick.([ :html, :json ]),
                             "turbo_stream_html" => pick.([ :turbo_stream, :html ]), "html" => pick.([ :html ]) } }
end
Probe.emit(cases)
