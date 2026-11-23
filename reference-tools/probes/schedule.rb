# Recurring schedules (config/recurring.yml, production): each task's cron
# line, and the next time Solid Queue would enqueue it as seen from a set of
# instants, through SolidQueue::RecurringTask#next_time itself with the clock
# moved there. Fugit resolves the zone through et-orbi: TZ, then Rails'
# Time.zone, then the OS zone. The systemd unit sets no TZ, so neither does
# this probe; the zone it resolves is recorded.
require_relative "frame"
require "active_support/testing/time_helpers"

raise "run the schedule probe without TZ, as the systemd unit runs" if ENV.key?("TZ")

include ActiveSupport::Testing::TimeHelpers

config = Rails.application.config_for(:recurring)
instants = [
  "2026-11-23 02:59:59.999999", "2026-11-23 03:00:00", "2026-11-23 03:00:00.000001", "2026-11-23 03:00:59.999999",
  "2026-11-23 03:01:00", "2026-11-23 03:09:59.5", "2026-11-23 03:10:00", "2026-11-23 03:10:00.5", "2026-11-23 03:12:00",
  "2026-11-23 15:04:05.123456", "2026-11-23 23:55:00", "2026-11-23 23:59:59.999999", "2026-11-24 00:00:00",
  "2026-12-31 23:50:00.000001", "2026-12-31 23:59:59", "2027-01-01 00:00:00", "2028-02-28 03:00:01", "2028-02-29 02:59:59",
  # America/Toronto changes offset at 07:00 and 06:00 UTC on these days.
  "2026-03-08 06:59:59", "2026-03-08 07:00:00", "2026-11-01 05:59:59", "2026-11-01 06:00:00", "2026-11-01 02:00:00",
  "1970-01-01 00:00:00", "2038-01-19 03:14:07"
]

cases = []
config.each do |key, options|
  task = SolidQueue::RecurringTask.from_configuration(key.to_s, **options.symbolize_keys)
  parsed = task.send(:parsed_schedule)
  cases << {
    "input" => { "kind" => "task", "key" => task.key },
    "expected" => {
      "class" => task.class_name, "command" => task.command, "schedule" => task.schedule,
      "cron" => parsed.to_cron_s, "zone" => EtOrbi.determine_local_tzone.name
    }
  }
  instants.each do |instant|
    from = Time.find_zone!("UTC").parse(instant)
    next_time = travel_to(from, with_usec: true) { task.next_time }
    cases << {
      "input" => { "kind" => "next_time", "key" => task.key, "from" => from.utc.iso8601(6) },
      "expected" => { "value" => next_time.utc.iso8601(6) }
    }
  end
end

Probe.emit(cases)
