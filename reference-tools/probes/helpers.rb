# View helpers behind the notes pages: time_ago_in_words (distance between
# two instants, en locale), pagy's series_nav for a request and a count, and
# number_with_delimiter.
require_relative "frame"

helpers = ApplicationController.helpers
cases = []

base = Time.utc(2026, 11, 23, 12, 0, 0)
offsets = [ 0, 1, 29, 29.5, 30, 59, 59.5, 60, 89, 89.5, 90, 119, 2 * 60 + 29, 2 * 60 + 30, 44 * 60 + 29, 44 * 60 + 30, 45 * 60,
  89 * 60 + 29, 89 * 60 + 30, 90 * 60, 3 * 3600, 23 * 3600 + 59 * 60 + 29, 23 * 3600 + 59 * 60 + 30, 24 * 3600, 41 * 3600 + 59 * 60 + 30,
  42 * 3600, 2 * 86400 + 12 * 3600, 29 * 86400 + 23 * 3600 + 59 * 60 + 30, 30 * 86400, 45 * 86400, 59 * 86400 + 23 * 3600 + 59 * 60 + 30,
  60 * 86400, 75 * 86400, 364 * 86400, 365 * 86400, 365 * 86400 + 89 * 86400, 365 * 86400 + 91 * 86400, 365 * 86400 + 274 * 86400,
  365 * 86400 + 275 * 86400, 2 * 365 * 86400, 3 * 365 * 86400 + 100 * 86400, 10 * 365 * 86400, 40 * 365 * 86400 + 300 * 86400, -60, -86400 * 400 ]
froms = [ base, Time.utc(2024, 2, 29, 23, 59, 59), Time.utc(2025, 3, 1), Time.utc(2026, 1, 8, 10, 30, 15) + 0.123456r, Time.utc(1999, 12, 31) ]
froms.each do |from|
  offsets.each do |seconds|
    to = from + seconds
    cases << { "input" => { "kind" => "distance", "from" => from.iso8601(9), "to" => to.iso8601(9) },
               "expected" => { "value" => helpers.distance_of_time_in_words(from, to) } }
  end
end

include Pagy::Method
paths = [ "/notes", "/notes?filter=archived", "/notes?tag=work&filter=pinned&page=3", "/notes?page=2&limit=5", "/notes/search?q=a+b%26c",
  "/notes?q[]=x&q[]=y", "/notes?a[b]=1&a[c]=2", "/notes?empty=&flag", "/notes?page=abc", "/notes?page=99", "/notes/search?q=%E6%97%A5%E6%9C%AC" ]
counts = [ 0, 1, 20, 21, 40, 41, 100, 155, 1000 ]
paths.each do |path|
  counts.each do |count|
    env = Rack::MockRequest.env_for("https://notes.test#{path}")
    request = ActionDispatch::Request.new(env)
    pagy_request = Pagy::Request.new(request: request)
    [ nil, 1, 2, 3, 5, 7, 8, 9, 50 ].each do |page|
      out = Probe.outcome do
        p = Pagy::Offset.new(count: count, page: page || pagy_request.resolve_page, limit: 20, request: pagy_request)
        { "pages" => p.pages, "page" => p.page, "nav" => p.series_nav }
      end
      cases << { "input" => { "kind" => "series_nav", "path" => path, "count" => count, "page" => page }, "expected" => out }
    end
  end
end

[ 0, 7, 999, 1000, 12_345, 1_234_567, -1234, 1_000_000_000 ].each do |n|
  cases << { "input" => { "kind" => "delimiter", "number" => n }, "expected" => { "value" => helpers.number_with_delimiter(n) } }
end
Probe.emit(cases)
