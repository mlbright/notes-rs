# Shared framing for contract probes. A probe builds a list of
# { "input" => ..., "expected" => ... } cases from the Reference's own code
# and calls Probe.emit; the toolkit's oracle command checks the envelope and
# writes vectors/KIND.json.
#
# Run a probe with: bin/rails-to-rust oracle KIND --script reference-tools/probes/FILE.rb
require "json"

module Probe
  def self.runtime
    { "ruby_version" => RUBY_VERSION, "ruby_patchlevel" => RUBY_PATCHLEVEL, "rails_version" => Rails.version }
  end

  def self.emit(cases)
    raise "probe produced no cases" if cases.empty?

    puts "--- RAILS_TO_RUST_JSON_BEGIN ---"
    puts JSON.pretty_generate({
      "version" => 1,
      "kind" => ENV.fetch("RAILS_TO_RUST_EXPORT"),
      "reference_sha" => ENV.fetch("RAILS_TO_RUST_REFERENCE_SHA"),
      "runtime" => runtime,
      "data" => cases
    })
    puts "--- RAILS_TO_RUST_JSON_END ---"
  end

  # { "value" => result } or { "error" => exception class }, so rejected
  # inputs are recorded as outcomes rather than skipped.
  def self.outcome
    { "value" => yield }
  rescue StandardError => e
    { "error" => e.class.name }
  end
end
