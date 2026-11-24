# Rack::Mime's table (extension to type), which ActionDispatch::Static and
# Rack::Files use, and Rails' default static extension.
require_relative "frame"
cases = [ { "input" => { "kind" => "table" }, "expected" => { "value" => Rack::Mime::MIME_TYPES } },
          { "input" => { "kind" => "default_static_extension" }, "expected" => { "value" => ActionController::Base.default_static_extension } } ]
%w[.png .PNG .Html .js .mjs .css .map .svg .ico .txt .json .webmanifest .wasm .md .xyz].each do |ext|
  cases << { "input" => { "kind" => "lookup", "ext" => ext }, "expected" => { "value" => Rack::Mime.mime_type(ext, nil) } }
end
Probe.emit(cases)
