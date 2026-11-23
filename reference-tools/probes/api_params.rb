# How the API reads request values, through the controllers' own methods:
#
# - bearer: Api::BaseController#bearer_token (Rack::Attack keys its token
#   throttle on the same expression)
# - limit: PassagesController#limit_param, then Retrieval's clamp
# - time: PassagesController#time_param, and the literal Active Record puts
#   in the updated_at comparison
require_relative "frame"

whitespace = [ " ", "\t", "\n", "\v", "\f", "\r", "\0", "\u{00A0}", "\u{2003}", "\u{3000}" ]

bearer = [
  nil, "", " ", "Bearer", "Bearer abc", "bearer abc", "Bearer  abc  ", "  Bearer abc", "abc",
  "Token token=abc", "Bearer a b", "Bearer abc ", "Basic dXNlcjpwYXNz",
  "Bearer fixture-token-ada-0000000000000000000000000000000000000000000000000000000001"
] + whitespace.map { |w| "Bearer#{w}abc#{w}" }

limits = [
  nil, "8", "08", "+3", "-1", "0", "1", "50", "51", " 7 ", "\t7\n", "1_0", "1__0", "_1", "1_", "0x10", "0b1",
  "0o7", "0d9", "1e3", "1.5", "", " ", "10abc", "٣", "99999999999999999999", "-0", "+", "--1", "0_0", "７",
  "1 2", "\u{00A0}7"
]

times = [
  nil, "", "2026-01-05", "2026-01-05T10:00:00Z", "2026-01-05T10:00:00+05:00", "2026-01-05T10:00:00-0130",
  "2026-01-05T10:00", "2026-01-05T10", "2026-01-05 10:00:00", "2026-01-05T10:00:00.123456789Z",
  "2026-01-05T10:00:00,5Z", "20260105", "20260105T100000Z", "2026-W01-1", "2026-005", "2026-01",
  "2026", "2026-13-01", "2026-02-30", "2026-01-05T24:00:00Z", "2026-01-05T23:59:60Z", "bad", " 2026-01-05",
  "2026-01-05 ", "2026-1-5", "+002026-01-05", "2026-01-05T10:00:00.5", "2026-01-05t10:00:00z", "T10:00:00",
  "2026-01-05T10:00:00.000000Z", "1969-12-31T23:59:59.999999Z", "26-01-05", "69-01-05", "0026-01-05",
  "-0001-01-01", "99999-01-01", "2026-01-05T10:00:00+05", "2026-01-05T10:00:00+0530", "2026-01-05T10:00:00-00:00",
  "2026-01-05T10:00:00+14:00", "2026-01-05T10:00:00+25:00", "2026-01-05T10:00:00.999999999999Z", "2026-01-05T10:00:61Z",
  "2026-01-05T10:60:00Z", "2026-01-05T25:00:00Z", "2026-00-10", "2026-01-00", "2026-01-32", "2026-366", "2028-366",
  "2026-000", "2026-01-05T10:00:00Z\n", "\t2026-01-05\n", "2026-01-05Z", "2026-01-05T10:00:00 Z", "--01-05",
  "2026-01-05T1000", "2026-01-05T10:00:00.", "2026-02-29", "2028-02-29", "2026-04-31"
]

def controller(params, headers = {})
  controller = Api::V1::PassagesController.new
  controller.request = ActionDispatch::TestRequest.create(headers)
  controller.params = ActionController::Parameters.new(params)
  controller
end

user = User.first
cases = []

bearer.each do |value|
  headers = value.nil? ? {} : { "HTTP_AUTHORIZATION" => value }
  cases << { "input" => { "kind" => "bearer", "value" => value },
             "expected" => Probe.outcome { controller({}, headers).send(:bearer_token) } }
end

limits.each do |value|
  result = Probe.outcome do
    limit = controller({ limit: value }).send(:limit_param)
    { "param" => limit, "clamped" => Retrieval.new(user:, query: "x", limit:).instance_variable_get(:@limit) }
  end
  cases << { "input" => { "kind" => "limit", "value" => value }, "expected" => result }
end

times.each do |value|
  result = Probe.outcome do
    time = controller({ updated_after: value }).send(:time_param, :updated_after)
    next nil if time.nil?

    sql = Note.unscoped.where(updated_at: time..).to_sql
    { "utc" => time.utc.iso8601(9), "bind" => sql[/>= '([^']*)'/, 1] }
  end
  cases << { "input" => { "kind" => "time", "value" => value }, "expected" => result }
end

Probe.emit(cases)
