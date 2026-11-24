# Active Storage's serving rules and the Content-Disposition header:
# ActionDispatch::Http::ContentDisposition.format for filenames (I18n's
# transliteration in the ASCII form), the content types served inline or
# forced to binary, and Service#content_disposition_with.
require_relative "frame"

cases = []
names = [ "plain.txt", "my file.txt", "Bo's private plan.md", "quote\"d.md", "résumé.pdf", "Ærøskøbing ßtraße.md", "日本語.md", "emoji 🎉.md",
  "a;b,c.md", "percent%20.md", "tab\tnew\nline.md", "back\\slash.md", "Œuvre — draft.md", "ﬁligree.md", "Ĳssel.md", "Ð ð Þ þ.md", "untitled.md", "" ]
names.each do |name|
  cases << { "input" => { "kind" => "content_disposition", "filename" => name },
             "expected" => { "attachment" => ActionDispatch::Http::ContentDisposition.format(disposition: "attachment", filename: name),
                             "transliterated" => I18n.transliterate(name) } }
end
service = ActiveStorage::Blob.service
[ nil, "attachment", "inline", "bogus", "" ].each do |type|
  cases << { "input" => { "kind" => "service_disposition", "type" => type },
             "expected" => { "value" => service.send(:content_disposition_with, type: type, filename: ActiveStorage::Filename.new("a b.png")) } }
end
cases << { "input" => { "kind" => "serving" },
           "expected" => { "inline" => ActiveStorage.content_types_allowed_inline, "binary" => ActiveStorage.content_types_to_serve_as_binary,
                           "binary_content_type" => ActiveStorage.binary_content_type, "expires_in" => ActiveStorage.service_urls_expire_in.to_i,
                           "service" => service.name, "root" => service.root.to_s.sub(Rails.root.to_s, "") } }
# I18n's default transliteration table (the ASCII filename in
# Content-Disposition): every non-ASCII character it maps.
cases << { "input" => { "kind" => "approximations" },
           "expected" => { "value" => I18n::Backend::Transliterator::HashTransliterator::DEFAULT_APPROXIMATIONS } }
Probe.emit(cases)
