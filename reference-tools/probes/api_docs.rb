# The API docs page's view (api_docs/index.html.erb) is static: no request,
# user or record data. This renders it without the layout, as the Port
# serves it (crates/app/templates/api_docs/index.html is this output).
require_relative "frame"

html = ApplicationController.render(template: "api_docs/index", layout: false)
Probe.emit([ { "input" => { "template" => "api_docs/index" },
               "expected" => { "html" => html, "sha256" => Digest::SHA256.hexdigest(html) } } ])
