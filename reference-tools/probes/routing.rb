# Route recognition for the API, through the Reference's router: for a verb
# and path, the controller, action and path parameters Rails picks (formats
# included), or that no route matches. Also how Note IDs from the path are
# cast for find (ActiveModel::Type::Integer), and how Pagy reads `page`.
require_relative "frame"

paths = [
  "/api/v1/notes", "/api/v1/notes/", "/api/v1/notes.json", "/api/v1/notes.xml", "/api/v1/notes/3", "/api/v1/notes/3.json",
  "/api/v1/notes/3.xml", "/api/v1/notes/3.", "/api/v1/notes/3abc", "/api/v1/notes/abc", "/api/v1/notes/-1", "/api/v1/notes/1e3",
  "/api/v1/notes/search", "/api/v1/notes/search.json", "/api/v1/notes/trash", "/api/v1/notes/bulk_export", "/api/v1/notes/3/export",
  "/api/v1/notes/3/export.json", "/api/v1/notes/3/restore", "/api/v1/notes/3/archive", "/api/v1/notes/3/toggle_pin",
  "/api/v1/notes/3/duplicate", "/api/v1/notes/3/merge", "/api/v1/notes/3/versions", "/api/v1/notes/3/shares",
  "/api/v1/notes/3/attachments", "/api/v1/passages", "/api/v1/passages.json", "/api/v1/passages/1", "/api/v1/tags",
  "/api/v1/auth/token", "/API/v1/notes", "/api/v1//notes", "/api/v1/notes/3/", "/api/v1/notes/%33", "/api/v1/notes/3%2Fexport",
  "/api/v1/notes/3.json.xml", "/api/v1/notes/a.b", "/api/v2/notes", "/api/v1/notes/new", "/api/v1/notes/3/edit"
]
verbs = %w[GET POST PATCH PUT DELETE HEAD]

cases = []
paths.each do |path|
  verbs.each do |verb|
    result = Probe.outcome do
      Rails.application.routes.recognize_path(path, method: verb).transform_keys(&:to_s).transform_values(&:to_s)
    end
    cases << { "input" => { "kind" => "recognize", "verb" => verb, "path" => path }, "expected" => result }
  end
end

integer = ActiveModel::Type::Integer.new
[ "3", "03", "3abc", "abc", "", " 3", "-1", "1e3", "3.9", "0x10", "1_0", "+3", "99999999999999999999", "3 ", "٣" ].each do |id|
  cases << { "input" => { "kind" => "id_cast", "value" => id }, "expected" => Probe.outcome { integer.cast(id) } }
end

[ nil, "", "1", "2", "0", "-1", "abc", "1.5", " 2", "2abc", "1_0", "1__0", "0x10", "0d9", "+3", "٣", "99999999999999999999",
  "\t3", "3 ", "\u{00A0}3" ].each do |page|
  pagy_request = Pagy::Request.new(request: { base_url: "", path: "", params: { "page" => page }, cookie: nil })
  cases << { "input" => { "kind" => "page", "value" => page }, "expected" => Probe.outcome { pagy_request.resolve_page } }
end
[ [ "2" ], { "a" => "2" } ].each do |page|
  pagy_request = Pagy::Request.new(request: { base_url: "", path: "", params: { "page" => page }, cookie: nil })
  cases << { "input" => { "kind" => "page", "value" => page }, "expected" => Probe.outcome { pagy_request.resolve_page } }
end

Probe.emit(cases)
