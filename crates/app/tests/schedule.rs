//! Reference-generated expectations (vectors/schedule.json): the recurring
//! tasks in config/recurring.yml, the cron line Fugit reads from each
//! phrase, the zone it resolves without TZ, and the next time Solid Queue
//! enqueues each task from a set of instants.

use notes::jobs::{RAILS_ONLY, Task};
use rails_compat::time;
use serde_json::Value;

#[test]
fn recurring_tasks_match_the_reference() {
    let envelope: Value = serde_json::from_str(include_str!("../../../vectors/schedule.json")).unwrap();
    let mut failures = Vec::new();
    let mut keys = Vec::new();
    let mut times = 0;
    for case in envelope["data"].as_array().unwrap() {
        let (input, expected) = (&case["input"], &case["expected"]);
        let key = input["key"].as_str().unwrap();
        let task = Task::ALL.into_iter().find(|task| task.key() == key);
        match input["kind"].as_str().unwrap() {
            "task" => {
                keys.push(key.to_string());
                assert_eq!(expected["zone"], "Etc/UTC", "{key} is scheduled outside UTC");
                match task {
                    Some(task) => {
                        if expected["class"] != task.class_name() || expected["cron"] != task.cron().to_cron_s().as_str() {
                            failures.push(format!("{key}: Reference {expected}, Port {} {}", task.class_name(), task.cron().to_cron_s()));
                        }
                    }
                    None if RAILS_ONLY.contains(&key) => {}
                    None => failures.push(format!("{key}: a recurring task the Port does not run")),
                }
            }
            "next_time" => {
                let Some(task) = task else { continue };
                let from = time::parse_iso8601(input["from"].as_str().unwrap()).unwrap();
                let actual = task.cron().next_after(from).to_iso8601_nanos();
                let want = time::parse_iso8601(expected["value"].as_str().unwrap()).unwrap().to_iso8601_nanos();
                times += 1;
                if actual != want {
                    failures.push(format!("{key} from {from}: Reference {want}, Port {actual}"));
                }
            }
            other => panic!("unknown case kind {other}"),
        }
    }
    for task in Task::ALL {
        assert!(keys.iter().any(|key| key == task.key()), "{} is not in the Reference's recurring.yml", task.key());
    }
    assert!(times >= 40, "only {times} next-time cases");
    assert!(failures.is_empty(), "{} failures:\n{}", failures.len(), failures.join("\n"));
}

#[test]
fn only_utc_is_accepted_as_the_schedule_zone() {
    // SAFETY: this test is the only one in this binary touching TZ.
    let check = |value: Option<&str>| {
        unsafe {
            match value {
                Some(v) => std::env::set_var("TZ", v),
                None => std::env::remove_var("TZ"),
            }
        }
        notes::jobs::check_zone().is_ok()
    };
    assert!(check(None));
    assert!(check(Some("")));
    assert!(check(Some("UTC")));
    assert!(check(Some(":Etc/UTC")));
    assert!(!check(Some("America/Toronto")));
    assert!(!check(Some("EST5EDT")));
    assert!(check(None));
}
