//! Recurring work (decision 6), in place of the Reference's Solid Queue
//! recurring tasks (`config/recurring.yml`): the Retrieval sweep every 10
//! minutes and the permanent trash deletion daily at 03:00. The third
//! Reference task, `clear_solid_queue_finished_jobs`, tidies Solid Queue's
//! own database, which the Port does not open.
//!
//! Solid Queue asks Fugit for each task's next time, and Fugit takes its
//! zone from et-orbi: `TZ`, then Rails' `Time.zone` (UTC here), then the OS.
//! The systemd unit sets no `TZ`, so both run in UTC (vectors/schedule.json);
//! the Port refuses to start under any other `TZ` rather than drift.

use std::sync::Arc;
use std::time::Duration;

use db::generated::NotesRow;
use db::rows;
use db::rusqlite::OptionalExtension;
use rails_compat::time::Timestamp;
use retrieval::{cutter, embedder};

use crate::api_write;
use crate::note_write::{self, now};
use crate::state::State;

/// The recurring tasks the Reference defines but leaves to Rails.
pub const RAILS_ONLY: &[&str] = &["clear_solid_queue_finished_jobs"];

/// A cron line as Fugit reads config/recurring.yml's phrases: listed
/// minutes, every hour or listed hours, any day; zero seconds.
#[derive(Debug, Clone, Copy)]
pub struct Cron {
    minutes: &'static [i64],
    hours: Option<&'static [i64]>,
}

impl Cron {
    /// Fugit's `to_cron_s`.
    pub fn to_cron_s(self) -> String {
        let list = |values: &[i64]| values.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
        format!("{} {} * * *", list(self.minutes), self.hours.map_or("*".to_string(), list))
    }

    /// Fugit's `next_time(from)`: the first matching minute strictly after
    /// `from`, in UTC.
    pub fn next_after(self, from: Timestamp) -> Timestamp {
        let mut minute = from.seconds.div_euclid(60) + 1;
        loop {
            let (of_hour, of_day) = (minute.rem_euclid(60), minute.div_euclid(60).rem_euclid(24));
            if self.minutes.contains(&of_hour) && self.hours.is_none_or(|hours| hours.contains(&of_day)) {
                return Timestamp { seconds: minute * 60, nanos: 0 };
            }
            minute += 1;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Task {
    Purge,
    Sweep,
}

impl Task {
    /// In the order they run when both fall due: the purge first, so the
    /// sweep does not recut notes about to be deleted.
    pub const ALL: [Task; 2] = [Task::Purge, Task::Sweep];

    pub fn from_name(name: &str) -> Option<Task> {
        match name {
            "purge" => Some(Task::Purge),
            "sweep" => Some(Task::Sweep),
            _ => None,
        }
    }

    /// The task's key in config/recurring.yml.
    pub fn key(self) -> &'static str {
        match self {
            Task::Purge => "permanent_trash_deletion",
            Task::Sweep => "retrieval_sweep",
        }
    }

    pub fn class_name(self) -> &'static str {
        match self {
            Task::Purge => "PermanentTrashDeletionJob",
            Task::Sweep => "RetrievalSweepJob",
        }
    }

    pub fn cron(self) -> Cron {
        match self {
            // "every day at 3am"
            Task::Purge => Cron { minutes: &[0], hours: Some(&[3]) },
            // "every 10 minutes"
            Task::Sweep => Cron { minutes: &[0, 10, 20, 30, 40, 50], hours: None },
        }
    }

    /// Runs the job once; returns its log line.
    pub fn run(self, state: &State) -> Result<String, String> {
        match self {
            Task::Purge => {
                let deleted = purge(state)?;
                Ok(format!("PermanentTrashDeletionJob: Deleted {deleted} trashed notes older than 30 days"))
            }
            Task::Sweep => {
                let recut = sweep(state).map_err(|e| format!("RetrievalSweepJob: {e}"))?;
                Ok(format!("RetrievalSweepJob: recut {recut} notes"))
            }
        }
    }
}

/// `RetrievalSweepJob#perform`: recuts every note whose Passages an older
/// cutter version made, or that was never cut (`find_each`, 1000 at a time
/// in id order, one transaction per note), records the time, and queues
/// embedding if any Passage lacks a current one.
pub fn sweep(state: &State) -> db::rusqlite::Result<usize> {
    const BATCH: i64 = 1000;
    let mut after: Option<i64> = None;
    let mut recut = 0;
    loop {
        let batch: Vec<NotesRow> = state.db.read(|c| match after {
            None => c
                .prepare_cached(
                    r#"SELECT "notes".* FROM "notes" WHERE ("notes"."passages_version" IS NULL OR "notes"."passages_version" != ?) ORDER BY "notes"."id" ASC LIMIT ?"#,
                )?
                .query_map((cutter::CUTTER_VERSION, BATCH), rows::note)?
                .collect(),
            Some(id) => c
                .prepare_cached(
                    r#"SELECT "notes".* FROM "notes" WHERE ("notes"."passages_version" IS NULL OR "notes"."passages_version" != ?) AND "notes"."id" > ? ORDER BY "notes"."id" ASC LIMIT ?"#,
                )?
                .query_map((cutter::CUTTER_VERSION, id, BATCH), rows::note)?
                .collect(),
        })?;
        let full = batch.len() as i64 == BATCH;
        after = batch.last().map(|note| note.id);
        for mut note in batch {
            state.db.write(|tx| note_write::cut_passages(tx, &mut note))?;
            recut += 1;
        }
        if !full {
            break;
        }
    }
    *state.last_sweep_at.lock().unwrap_or_else(|e| e.into_inner()) = Some(now());
    let pending = state.db.read(|c| {
        c.prepare_cached(
            r#"SELECT 1 AS one FROM "passages" WHERE ("passages"."embedding_model" IS NULL OR "passages"."embedding_model" != ?) LIMIT ?"#,
        )?
        .query_row((embedder::model_key(), 1), |_| Ok(()))
        .optional()
    })?;
    if pending.is_some() {
        state.embedding.notify();
    }
    Ok(recut)
}

/// `PermanentTrashDeletionJob#perform`: `Note.stale_trash.destroy_all`,
/// notes in the trash since at least 30 days ago (`trashed_at <=`, compared
/// as Rails' quoted time text), each destroyed with its dependents and its
/// attachments' files.
pub fn purge(state: &State) -> Result<usize, String> {
    let current = now();
    let threshold = Timestamp { seconds: current.seconds - 30 * 86_400, nanos: current.nanos };
    let notes: Vec<NotesRow> = state
        .db
        .read(|c| {
            c.prepare_cached(r#"SELECT "notes".* FROM "notes" WHERE "notes"."trashed" = ? AND "notes"."trashed_at" <= ?"#)?
                .query_map((true, threshold.to_db()), rows::note)?
                .collect()
        })
        .map_err(|e| format!("PermanentTrashDeletionJob: {e}"))?;
    for note in &notes {
        api_write::destroy_note(state, note)
            .map_err(|e| format!("PermanentTrashDeletionJob: could not destroy note {}: {e:?}", note.id))?;
    }
    Ok(notes.len())
}

/// Checks that the schedule zone is UTC, as the Reference resolves it.
pub fn check_zone() -> Result<(), String> {
    const UTC: &[&str] =
        &["UTC", "Etc/UTC", "UCT", "Etc/UCT", "GMT", "Etc/GMT", "Universal", "Etc/Universal", "Zulu", "Etc/Zulu", "UTC0", "GMT0"];
    match std::env::var("TZ") {
        Err(_) => Ok(()),
        Ok(zone) if zone.is_empty() || UTC.contains(&zone.trim_start_matches(':')) => Ok(()),
        Ok(zone) => {
            Err(format!("TZ={zone}: Rails would run the recurring tasks in that zone; the Port schedules them only in UTC. Unset TZ."))
        }
    }
}

/// Starts the scheduler thread. Each task fires at its next time, computed
/// when it last fired, as Solid Queue's recurring schedule does; a run that
/// outlasts its period runs the next one straight after, once.
pub fn start(state: Arc<State>) {
    std::thread::Builder::new()
        .name("recurring".into())
        .spawn(move || {
            let started = now();
            let mut due: Vec<(Task, Timestamp)> = Task::ALL.iter().map(|&task| (task, task.cron().next_after(started))).collect();
            loop {
                let current = now();
                let next = due.iter().map(|&(_, at)| at).min().expect("tasks");
                if current < next {
                    // Wake at least every 30 s, so a clock change is noticed.
                    let left_ms = (next.seconds - current.seconds) * 1000 + (i64::from(next.nanos) - i64::from(current.nanos)) / 1_000_000;
                    std::thread::sleep(Duration::from_millis(left_ms.clamp(1, 30_000) as u64));
                    continue;
                }
                for (task, at) in due.iter_mut() {
                    if *at <= current {
                        *at = task.cron().next_after(current);
                        match task.run(&state) {
                            Ok(line) => eprintln!("{line}"),
                            Err(e) => eprintln!("{e}"),
                        }
                    }
                }
            }
        })
        .expect("start the recurring thread");
}
