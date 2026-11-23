# Reads and seals `_web_session` cookie values for the parity harness, with
# plain Ruby and OpenSSL (no Rails, and none of the Port's code). One JSON line
# in, one out:
#   {"value": escaped cookie value} -> {"session": session JSON text} or {"error": why}
#   {"seal": session JSON text}     -> {"value": escaped cookie value}
# Uses the fixture's test-only secret, so it can only make fixture sessions.
require "json"
require "openssl"
require "base64"
require "cgi"

secret = File.read(File.join(__dir__, "test-secret-key-base")).strip
key = OpenSSL::KDF.pbkdf2_hmac(secret, salt: "authenticated encrypted cookie", iterations: 1000, length: 32, hash: "SHA256")
$stdout.sync = true
$stdin.each_line do |line|
  input = JSON.parse(line)
  if input.key?("seal")
    message = { "_rails" => { "message" => Base64.strict_encode64(input["seal"]), "exp" => nil, "pur" => "cookie._web_session" } }
    cipher = OpenSSL::Cipher.new("aes-256-gcm").encrypt
    cipher.key = key
    iv = cipher.random_iv
    cipher.auth_data = ""
    ct = cipher.update(JSON.generate(message)) + cipher.final
    value = [ ct, iv, cipher.auth_tag(16) ].map { |part| Base64.strict_encode64(part) }.join("--")
    puts JSON.generate({ "value" => CGI.escape(value) })
    next
  end
  value = input["value"]
  begin
    ct, iv, tag = CGI.unescape(value).split("--").map { |part| Base64.strict_decode64(part) }
    cipher = OpenSSL::Cipher.new("aes-256-gcm").decrypt
    cipher.key = key
    cipher.iv = iv
    cipher.auth_tag = tag
    cipher.auth_data = ""
    envelope = JSON.parse(cipher.update(ct) + cipher.final)
    raise "purpose #{envelope.dig("_rails", "pur").inspect}" unless envelope.dig("_rails", "pur") == "cookie._web_session"
    puts JSON.generate({ "session" => Base64.strict_decode64(envelope.dig("_rails", "message")) })
  rescue StandardError => e
    puts JSON.generate({ "error" => "#{e.class}: #{e.message}" })
  end
end
