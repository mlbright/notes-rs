# Sessions (decision 5): the `_web_session` cookie, masked CSRF tokens and
# the session timeout, as the Reference writes and checks them with the
# fixture's test secret (reference-tools/test-secret-key-base).
#
# - key: the cookie encryption key, from Rails' own key generator.
# - cookie: Set-Cookie headers written by real requests through the whole
#   middleware stack (sign-in flows), each with its AES-256-GCM plaintext
#   (the metadata envelope) and the session JSON inside it. The IV in each
#   cookie lets the Port reproduce the exact value.
# - csrf: masked tokens for given stored tokens and one-time pads, and
#   whether Rails accepts a submitted token for a request path and method.
# - last_seen_at: how a session time is written, and whether
#   check_session_timeout's `String < TimeWithZone` comparison expires it.
require_relative "frame"
require "openssl"
require "base64"
require "cgi"
require "securerandom"
require "active_support/testing/time_helpers"

include ActiveSupport::Testing::TimeHelpers

cases = []
generator = Rails.application.key_generator.instance_variable_get(:@key_generator)
salt = Rails.application.config.action_dispatch.authenticated_encrypted_cookie_salt
key = Rails.application.key_generator.generate_key(salt, 32)
cases << {
  "input" => { "kind" => "key", "salt" => salt, "length" => 32 },
  "expected" => {
    "iterations" => generator.instance_variable_get(:@iterations),
    "digest" => generator.instance_variable_get(:@hash_digest_class).name,
    "cipher" => Rails.application.config.action_dispatch.encrypted_cookie_cipher || "aes-256-gcm",
    "serializer" => Rails.application.config.action_dispatch.cookies_serializer.to_s,
    "session_key" => Rails.application.config.session_options[:key],
    "key_hex" => key.unpack1("H*")
  }
}

def decrypt(key, value)
  ct, iv, tag = CGI.unescape(value).split("--").map { |part| Base64.strict_decode64(part) }
  cipher = OpenSSL::Cipher.new("aes-256-gcm").decrypt
  cipher.key = key
  cipher.iv = iv
  cipher.auth_tag = tag
  cipher.auth_data = ""
  plaintext = cipher.update(ct) + cipher.final
  envelope = JSON.parse(plaintext)
  { "iv_hex" => iv.unpack1("H*"), "plaintext" => plaintext,
    "session" => Base64.strict_decode64(envelope.dig("_rails", "message")) }
end

browser = { "HTTP_USER_AGENT" => "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36" }
s = ActionDispatch::Integration::Session.new(Rails.application)
s.host! "notes.test"
s.https!
record = lambda do |label|
  header = Array(s.response.headers["set-cookie"]).find { |c| c.start_with?("_web_session=") }
  value = header && header[/\A_web_session=([^;]*)/, 1]
  cases << {
    "input" => { "kind" => "cookie", "step" => label },
    "expected" => {
      "status" => s.response.status,
      "attributes" => header&.sub(/\A_web_session=[^;]*/, "_web_session=VALUE"),
      "value" => value
    }.merge(value ? decrypt(key, value) : {})
  }
end

travel_to(Time.utc(2026, 1, 8, 12, 0, 0) + 0.1234567r, with_usec: true) do
  s.get "/login", headers: browser
  record.("anonymous login page")
  token = s.response.body[/name="authenticity_token" value="([^"]+)"/, 1]
  s.post "/login", params: { email: "bo@example.com", password: "wrong", authenticity_token: token }, headers: browser
  record.("failed sign-in")
  s.post "/login", params: { email: "bo@example.com", password: "fixture-bo-password", authenticity_token: token }, headers: browser
  record.("sign-in")
end
travel_to(Time.utc(2026, 1, 8, 12, 0, 5), with_usec: true) do
  s.get "/notes", headers: browser
  record.("notes after sign-in")
  s.get "/notes", headers: browser
  record.("notes again")
end
travel_to(Time.utc(2026, 1, 9, 12, 0, 5), with_usec: true) do
  s.get "/notes", headers: browser
  record.("notes a day later")
end
travel_to(Time.utc(2026, 1, 16, 12, 0, 6), with_usec: true) do
  s.get "/notes", headers: browser
  record.("notes past the timeout")
  s.get "/login", headers: browser
  record.("login page after expiry")
end

# CSRF, through the controller's own methods on a request whose session holds
# the stored token.
stored_tokens = [ SecureRandom.urlsafe_base64(32), "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA", "-_-_-_-_-_-_-_-_-_-_-_-_-_-_-_-_-_-_-_-_-_8" ]
pads = [ "\x00".b * 32, (0..31).to_a.pack("C*"), SecureRandom.random_bytes(32) ]
forms = [ [ "/logout", "delete" ], [ "/login", "post" ], [ "/notes/1/toggle_pin", "patch" ], [ "/notes", "post" ], [ "/notes/1", "patch" ],
  [ "/notes/1/shares", "post" ], [ "/tags/2", "delete" ], [ "/admin/users/3", "patch" ], [ "/notes/1/", "post" ] ]
controller_for = lambda do |stored, path = "/", method = "POST", origin: nil|
  env = Rack::MockRequest.env_for("https://notes.test#{path}", method: method)
  env["HTTP_ORIGIN"] = origin if origin
  request = ActionDispatch::Request.new(env)
  request.session = ActionController::TestSession.new("_csrf_token" => stored)
  controller = ApplicationController.new
  controller.set_request!(request)
  controller
end
# Reading the cookie back: Rails' own encrypted jar on a Cookie header, and
# the status of a page that loads the session (GET /login) with it. Values
# are well-formed, malformed, tampered, or sealed with the key around
# contents Rails never writes (only a holder of the secret can make those).
def seal(key, plaintext, iv: SecureRandom.random_bytes(12))
  c = OpenSSL::Cipher.new("aes-256-gcm").encrypt
  c.key = key
  c.iv = iv
  c.auth_data = ""
  ct = c.update(plaintext) + c.final
  [ ct, iv, c.auth_tag(16) ].map { |part| Base64.strict_encode64(part) }.join("--")
end
envelope = lambda do |inner, pur: "cookie._web_session", exp: nil|
  ActiveSupport::JSON.encode({ "_rails" => { "message" => Base64.strict_encode64(inner), "exp" => exp, "pur" => pur } })
end
esc = ->(v) { Rack::Utils.escape(v) }
session_json = '{"session_id":"0123456789abcdef0123456789abcdef","_csrf_token":"UBClER6QfY1P18VZV9nk9rvDQUZrkkmyg-d8mpfWsSE","user_id":2,"last_seen_at":"2026-01-08T12:00:05.000Z"}'
valid = seal(key, envelope.(session_json))
ct, iv, tag = valid.split("--")
cbc_secret = Rails.application.key_generator.generate_key(Rails.application.config.action_dispatch.encrypted_cookie_salt, 32)
cbc_sign = Rails.application.key_generator.generate_key(Rails.application.config.action_dispatch.encrypted_signed_cookie_salt)
cbc = ActiveSupport::MessageEncryptor.new(cbc_secret, cbc_sign, cipher: "aes-256-cbc", digest: "SHA1",
  serializer: ActiveSupport::MessageEncryptor::NullSerializer).encrypt_and_sign(session_json, purpose: "cookie._web_session")
reads = {
  "valid" => "_web_session=#{esc.(valid)}",
  "valid, unescaped" => "_web_session=#{valid}",
  "valid, lower-case escapes" => "_web_session=#{esc.(valid).gsub(/%[0-9A-F]{2}/, &:downcase)}",
  "valid, bad escape appended" => "_web_session=#{esc.(valid)}%zz",
  "tampered tag" => "_web_session=#{esc.([ ct, iv, tag.sub(/\A./) { |c| c == "A" ? "B" : "A" } ].join("--"))}",
  "tampered ciphertext" => "_web_session=#{esc.([ ct.sub(/\A./) { |c| c == "A" ? "B" : "A" }, iv, tag ].join("--"))}",
  "empty" => "_web_session=",
  "no equals sign" => "_web_session",
  "duplicate, valid first" => "_web_session=#{esc.(valid)}; _web_session=junk",
  "duplicate, junk first" => "_web_session=junk; _web_session=#{esc.(valid)}",
  "after another, spaced" => "a=1;   _web_session=#{esc.(valid)}",
  "after another, unspaced" => "a=1;_web_session=#{esc.(valid)}",
  "leading space in name" => " _web_session=#{esc.(valid)}",
  "made-up parts" => "_web_session=#{esc.("AAAA--AAAAAAAAAAAAAAAA--AAAAAAAAAAAAAAAAAAAAAAAA")}",
  "11-byte iv" => "_web_session=#{esc.([ ct, "AAAAAAAAAAAAAAA=", tag ].join("--"))}",
  "10-byte iv" => "_web_session=#{esc.([ ct, "AAAAAAAAAAAAAA==", tag ].join("--"))}",
  "17-byte tag" => "_web_session=#{esc.([ ct, iv, "AAAAAAAAAAAAAAAAAAAAAAA=" ].join("--"))}",
  "short" => "_web_session=abc",
  "separators only" => "_web_session=----",
  "other purpose" => "_web_session=#{esc.(seal(key, envelope.(session_json, pur: "cookie.other")))}",
  "null purpose" => "_web_session=#{esc.(seal(key, envelope.(session_json, pur: nil)))}",
  "no envelope" => "_web_session=#{esc.(seal(key, session_json))}",
  "expired" => "_web_session=#{esc.(seal(key, envelope.(session_json, exp: "2000-01-01T00:00:00.000Z")))}",
  "expires later" => "_web_session=#{esc.(seal(key, envelope.(session_json, exp: "2999-01-01T00:00:00.000Z")))}",
  "data envelope" => "_web_session=#{esc.(seal(key, ActiveSupport::JSON.encode({ "_rails" => { "data" => JSON.parse(session_json), "pur" => "cookie._web_session" } })))}",
  "inner array" => "_web_session=#{esc.(seal(key, envelope.("[1,2]")))}",
  "inner string" => "_web_session=#{esc.(seal(key, envelope.('"x"')))}",
  "inner null" => "_web_session=#{esc.(seal(key, envelope.("null")))}",
  "inner number" => "_web_session=#{esc.(seal(key, envelope.("5")))}",
  "inner true" => "_web_session=#{esc.(seal(key, envelope.("true")))}",
  "inner not JSON" => "_web_session=#{esc.(seal(key, envelope.("hello")))}",
  "inner empty object" => "_web_session=#{esc.(seal(key, envelope.("{}")))}",
  "inner duplicate keys" => "_web_session=#{esc.(seal(key, envelope.('{"user_id":1,"session_id":"0123456789abcdef0123456789abcdef","user_id":2}')))}",
  "inner invalid UTF-8" => "_web_session=#{esc.(seal(key, envelope.("{\"a\":\"\xFF\"}".b)))}",
  "envelope not JSON" => "_web_session=#{esc.(seal(key, '{"_rails":{"message":'))}",
  "message not base64" => "_web_session=#{esc.(seal(key, '{"_rails":{"message":"!!","exp":null,"pur":"cookie._web_session"}}'))}",
  "legacy AES-256-CBC" => "_web_session=#{esc.(cbc)}"
}
reads.each do |label, header|
  env = Rails.application.env_config.merge(Rack::MockRequest.env_for("https://notes.test/login", "HTTP_COOKIE" => header))
  read = Probe.outcome { ActionDispatch::Request.new(env).cookie_jar.encrypted["_web_session"] }
  # The value as JSON text (Ruby's encoder cannot write invalid UTF-8).
  read = { "json" => Probe.outcome { ActiveSupport::JSON.encode(read["value"]) } } if read.key?("value")
  page = ActionDispatch::Integration::Session.new(Rails.application)
  page.host! "notes.test"
  page.https!
  page.get "/login", headers: browser.merge("HTTP_COOKIE" => header)
  cases << { "input" => { "kind" => "cookie_read", "label" => label, "header" => header },
             "expected" => { "read" => read, "status" => page.response.status } }
end

# Masking with a given one-time pad, through the controller's own pieces.
stored_tokens.each do |stored|
  pads.each do |pad|
    [ nil, *forms ].each do |form|
      c = controller_for.(stored)
      raw = form ? c.send(:per_form_csrf_token, nil, c.send(:normalize_action_path, form[0]), form[1]) : c.send(:global_csrf_token)
      masked = c.send(:encode_csrf_token, pad + c.send(:xor_byte_strings, pad, raw))
      cases << { "input" => { "kind" => "csrf_mask", "stored" => stored, "pad_hex" => pad.unpack1("H*"), "form" => form },
                 "expected" => { "value" => masked } }
    end
  end
end

stored = stored_tokens.first
c = controller_for.(stored)
global = c.send(:mask_token, c.send(:global_csrf_token))
per_form = ->(path, method) { c.send(:mask_token, c.send(:per_form_csrf_token, nil, path, method)) }
real = c.send(:mask_token, c.send(:real_csrf_token))
submitted = {
  "global" => global, "real masked" => real, "real unmasked" => stored,
  "per-form logout" => per_form.("/logout", "delete"), "per-form notes post" => per_form.("/notes", "post"),
  "global padded" => Base64.urlsafe_encode64(Base64.urlsafe_decode64(global)), "global std alphabet" => global.tr("-_", "+/"),
  "global truncated" => global[0..-2], "global with junk" => global + "!", "empty" => "", "other session" => controller_for.(stored_tokens[1]).send(:mask_token, controller_for.(stored_tokens[1]).send(:global_csrf_token)),
  "global newline" => global + "\n", "short" => "abc", "masked of 64 zero bytes" => Base64.urlsafe_encode64("\x00".b * 64, padding: false)
}
requests = [ [ "/logout", "DELETE" ], [ "/notes", "POST" ], [ "/notes/", "POST" ], [ "/login", "POST" ], [ "/notes/1", "PATCH" ] ]
submitted.each do |label, token|
  requests.each do |path, method|
    v = controller_for.(stored, path, method)
    cases << { "input" => { "kind" => "csrf_valid", "stored" => stored, "token" => token, "label" => label, "path" => path, "method" => method },
               "expected" => { "value" => v.send(:valid_authenticity_token?, v.session, token) } }
  end
end
[ nil, "https://notes.test", "http://notes.test", "https://notes.test:443", "https://evil.test", "null", "https://NOTES.test" ].each do |origin|
  v = controller_for.(stored, "/notes", "POST", origin: origin)
  cases << { "input" => { "kind" => "csrf_origin", "origin" => origin },
             "expected" => Probe.outcome { v.send(:valid_request_origin?) } }
end

# Session times: how check_session_timeout writes last_seen_at, and how its
# comparison reads the string back.
[ Time.utc(2026, 1, 8, 12, 0, 0), Time.utc(2026, 1, 8, 12, 0, 0) + 0.1234567r, Time.utc(2026, 1, 8, 12, 0, 0) + 0.9999999r,
  Time.utc(1999, 12, 31, 23, 59, 59) ].each do |t|
  travel_to(t, with_usec: true) do
    cases << { "input" => { "kind" => "last_seen_at_dump", "now" => t.iso8601(9) },
               "expected" => { "value" => ActiveSupport::JSON.encode({ "last_seen_at" => Time.current }) } }
  end
end
now = Time.utc(2026, 1, 16, 12, 0, 0) + 0.5r
[ [ "2026-01-09T12:00:00.500Z", 604_800 ], [ "2026-01-09T12:00:00.499Z", 604_800 ], [ "2026-01-09T12:00:00.501Z", 604_800 ],
  [ "2026-01-16T11:00:00.500Z", 3600 ], [ "2026-01-16T11:00:00.499Z", 3600 ], [ "2026-01-16T11:00:00Z", 3600 ],
  [ "2026-01-16T11:00:00.5004Z", 3600 ], [ "2026-01-16T11:00:00.4996Z", 3600 ] ].each do |stored_time, timeout|
  travel_to(now, with_usec: true) do
    cases << { "input" => { "kind" => "timeout", "last_seen_at" => stored_time, "timeout" => timeout, "now" => now.iso8601(9) },
               "expected" => Probe.outcome { stored_time < timeout.seconds.ago } }
  end
end

Probe.emit(cases)
