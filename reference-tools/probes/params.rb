# Request parameter parsing through ActionDispatch::Request, as controllers
# see it: query strings, form bodies and JSON bodies. Values are encoded with
# their Ruby type, so strings, nil, numbers, arrays and hashes stay distinct.
require_relative "frame"

def typed(value)
  case value
  when nil then { "nil" => true }
  when String then { "str" => value.valid_encoding? ? value : { "hex" => value.unpack1("H*") } }
  when Integer then { "int" => value.to_s }
  when Float then { "float" => value.to_s }
  when true, false then { "bool" => value }
  when Array then { "arr" => value.map { |v| typed(v) } }
  when Hash then { "hash" => value.map { |k, v| [ k.to_s, typed(v) ] } }
  else { "other" => value.class.name }
  end
end

def parse(env)
  request = ActionDispatch::Request.new(env)
  typed(request.parameters.except("controller", "action").to_h)
end

queries = [
  "", "a=1", "a=1&a=2", "a", "a=", "=1", "&&a=1&&", "a=1;b=2", "a=%zz", "a=%2", "a=%E2%82%AC", "a=%FF", "a+b=c+d",
  "a[]=1&a[]=2", "a[]=1&a=2", "a=2&a[]=1", "a[x]=1&a[y]=2", "a[x][y]=1", "a[][x]=1&a[][x]=2", "a[x]=1&a=2", "a[]",
  "a[=1", "a]=1", "a[]x=1", "note_ids[]=3&note_ids[]=1", "q=caf%C3%A9", "q=%00", "page=2&page=3", "a.b=1", "a%5B%5D=1"
]
cases = queries.map do |query|
  # Set QUERY_STRING as the server does; MockRequest would reject bad escapes itself.
  env = Rack::MockRequest.env_for("/api/v1/notes").merge("QUERY_STRING" => query)
  { "input" => { "kind" => "query", "query" => query }, "expected" => Probe.outcome { parse(env) } }
end

bodies = [
  [ "application/json", "{\"a\":1}" ], [ "application/json", "{\"a\":1.5,\"b\":true,\"c\":null,\"d\":[1,\"x\"],\"e\":{\"f\":\"g\"}}" ],
  [ "application/json", "[1,2]" ], [ "application/json", "\"text\"" ], [ "application/json", "" ], [ "application/json", "  " ],
  [ "application/json", "{bad" ], [ "application/json", "{\"a\":1e400}" ], [ "application/json", "{\"a\":12345678901234567890}" ],
  [ "application/json", "{\"a\":\"\\u0000\"}" ], [ "application/json", "{\"a\":1,\"a\":2}" ], [ "application/json; charset=utf-8", "{\"a\":1}" ],
  [ "text/plain", "{\"a\":1}" ], [ "application/x-www-form-urlencoded", "a=1&b[]=2" ], [ "application/x-www-form-urlencoded", "a=%zz" ],
  [ nil, "a=1" ], [ "application/vnd.api+json", "{\"a\":1}" ], [ "application/json", "{\"note_ids\":[3,\"1\"]}" ]
]
bodies.each do |content_type, body|
  env = Rack::MockRequest.env_for("/api/v1/notes/bulk_export?q=query", method: "POST", input: body)
  content_type ? env["CONTENT_TYPE"] = content_type : env.delete("CONTENT_TYPE")
  cases << { "input" => { "kind" => "body", "content_type" => content_type, "body" => body },
             "expected" => Probe.outcome { parse(env) } }
end

Probe.emit(cases)
