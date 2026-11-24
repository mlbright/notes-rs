# Active Storage links in the views: rails_blob_path(attachment,
# disposition: :attachment), i.e. the blob's signed id (ActiveStorage's
# message verifier, purpose "blob_id") and its filename in the path, for
# blob ids and filenames Rails sanitizes and escapes.
require_relative "frame"

cases = []
verifier = ActiveStorage.verifier
cases << { "input" => { "kind" => "verifier" },
           "expected" => { "class" => verifier.class.name, "digest" => verifier.instance_variable_get(:@digest),
                           "url_safe" => verifier.instance_variable_get(:@url_safe),
                           "key_hex" => Rails.application.key_generator.generate_key("ActiveStorage").unpack1("H*") } }
helpers = Rails.application.routes.url_helpers
names = [ "photo.png", "my file.txt", "résumé.pdf", "日本語.md", "a/b.txt", "q?x#y.txt", "100%.txt", "plus+sign.txt", "semi;colon.txt",
  "quote\"s.txt", "<tag>.html", "tab\tname.txt", ".hidden", "no_extension", "UPPER.PNG", "emoji 🎉.gif", "a&b=c.txt", "x" * 300 + ".txt",
  "dots...txt", "tilde~name.txt", "comma,name.txt", "back\\slash.txt", "nul\u0000byte.txt" ]
[ 1, 2, 17, 255, 1000, 123_456_789 ].each_with_index do |id, i|
  blob = ActiveStorage::Blob.new(id: id, key: "fixturekey#{id}", filename: names[i], content_type: "text/plain", byte_size: 1, checksum: "x", service_name: "local")
  blob.instance_variable_set(:@new_record, false) # as loaded from the database
  cases << { "input" => { "kind" => "signed_id", "id" => id }, "expected" => { "value" => blob.signed_id } }
end
names.each do |name|
  blob = ActiveStorage::Blob.new(id: 42, key: "k", filename: name, content_type: "text/plain", byte_size: 1, checksum: "x", service_name: "local")
  blob.instance_variable_set(:@new_record, false)
  cases << { "input" => { "kind" => "blob_path", "id" => 42, "filename" => name },
             "expected" => Probe.outcome { helpers.rails_blob_path(blob, disposition: :attachment, only_path: true) } }
end
Probe.emit(cases)
