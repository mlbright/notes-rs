# Loads the fixture's primary database through the Reference, as Rails would
# meet it after a rollback (decision 15): every row of every table through
# its Active Record model with each attribute type-cast (times, enums,
# serialized JSON, secure password), validity, the attachments' files and
# checksums, pending migrations and the FTS5 indexes against their content.
#
# Prints one JSON document. Times from 2026-01-08 on (written during a
# scenario) have their digits masked (shape kept) and binary values become SHA-256, so a
# Rails-written and a Port-written state from the same scenario compare equal.
#
# Usage: reference-tools/reference bin/rails runner reference-tools/load-all.rb
require "json"
require "digest"

Rails.application.eager_load!
# The seed's own times are all before 2026-01-08; the local tier passes the
# moment its copy was taken (parity/.snapshot/TAKEN, UTC).
SCENARIO_START = Time.find_zone!("UTC").parse(ENV.fetch("PARITY_SCENARIO_START", "2026-01-08 00:00:00"))
SCENARIO_START_TEXT = SCENARIO_START.strftime("%Y-%m-%d %H:%M:%S")
TIME_TEXT = /\d{4}-\d\d-\d\d[ T]\d\d:\d\d:\d\d(?:\.\d+)?Z?/

def plain(value)
  case value
  when ActiveSupport::TimeWithZone, Time, DateTime
    value >= SCENARIO_START ? "<now>" : value.utc.iso8601(6)
  when Date then value.iso8601
  when String
    if value.encoding == Encoding::BINARY
      { "sha256" => Digest::SHA256.hexdigest(value), "bytes" => value.bytesize }
    else
      # Times inside text (note_versions.metadata holds JSON), as parity/snapshot.py masks them.
      value.gsub(TIME_TEXT) { |time| "#{time[0, 10]} #{time[11, 8]}" >= SCENARIO_START_TEXT ? time.tr("0-9", "n") : time }
    end
  when Float then { "float" => value.to_s }
  when BigDecimal then value.to_s
  when Array then value.map { |item| plain(item) }
  when Hash then value.transform_values { |item| plain(item) }
  else value
  end
end

models = ApplicationRecord.descendants.reject(&:abstract_class?) +
  [ ActiveStorage::Blob, ActiveStorage::Attachment, ActiveStorage::VariantRecord ]
connection = ActiveRecord::Base.connection
fts = connection.select_values("SELECT name FROM sqlite_master WHERE type = 'table' AND sql LIKE 'CREATE VIRTUAL TABLE%'")
internal = %w[schema_migrations ar_internal_metadata sqlite_sequence]
tables = connection.tables.reject { |t| internal.include?(t) || fts.any? { |f| t == f || t.start_with?("#{f}_") } }
uncovered = tables - models.map(&:table_name)
raise "tables without a model: #{uncovered.join(", ")}" if uncovered.any?

report = { "models" => {}, "problems" => [] }
models.sort_by(&:name).each do |model|
  rows = []
  model.unscoped.find_each(order: :asc) do |record|
    row = {}
    model.attribute_names.each do |name|
      row[name] = plain(record.public_send(name))
    rescue StandardError => e
      report["problems"] << "#{model.name} #{record.id} #{name}: #{e.class}: #{e.message}"
    end
    unless record.valid?
      row["_invalid"] = record.errors.full_messages
    end
    rows << row
  end
  report["models"][model.name] = { "count" => rows.size, "rows" => rows }
end

ActiveStorage::Blob.find_each do |blob|
  if !blob.service.exist?(blob.key)
    report["problems"] << "blob #{blob.id}: no file for #{blob.key}"
  elsif Digest::MD5.file(blob.service.path_for(blob.key)).base64digest != blob.checksum
    report["problems"] << "blob #{blob.id}: file does not match its checksum"
  end
end

migrations = ActiveRecord::Base.connection_pool.migration_context
report["problems"] << "pending migrations" if migrations.needs_migration?
report["schema_version"] = migrations.current_version

fts.each do |index|
  connection.execute("INSERT INTO #{index}(#{index}, rank) VALUES('integrity-check', 1)")
rescue ActiveRecord::StatementInvalid => e
  report["problems"] << "#{index}: #{e.message}"
end

puts JSON.pretty_generate(report)
