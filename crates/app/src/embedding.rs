//! In-process embedding (decision 6), in place of the Reference's
//! EmbedPassagesJob: after a commit that recut Passages, one worker thread
//! embeds every Passage without an embedding from the current model, in id
//! order, 32 at a time, with the document model (two ONNX threads). Requests
//! coalesce while it runs, as `limits_concurrency key: "all"` does.

use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use db::Database;
use db::rows;
use retrieval::embedder::{self, Embedder, Kind};
use retrieval::passage;

pub struct Worker {
    shared: Arc<Shared>,
}

/// Requests are numbered; a pass started after request `n` covers it, so
/// `wait_idle` knows when everything asked for so far has been done.
#[derive(Default)]
struct Shared {
    progress: Mutex<Progress>,
    changed: Condvar,
}

#[derive(Default, Clone, Copy)]
struct Progress {
    requested: u64,
    completed: u64,
}

const BATCH: i64 = 32;

impl Worker {
    pub fn start(db: Arc<Database>, models: PathBuf, onnxruntime: PathBuf) -> Worker {
        let shared = Arc::new(Shared::default());
        let thread_shared = shared.clone();
        std::thread::Builder::new()
            .name("embedding".into())
            .spawn(move || run(&db, &models, &onnxruntime, &thread_shared))
            .expect("start the embedding thread");
        Worker { shared }
    }

    /// `EmbedPassagesJob.perform_later`.
    pub fn notify(&self) {
        let mut progress = self.shared.progress.lock().unwrap_or_else(|e| e.into_inner());
        progress.requested += 1;
        self.shared.changed.notify_all();
    }

    /// Whether a requested pass has not finished yet.
    pub fn busy(&self) -> bool {
        let progress = *self.shared.progress.lock().unwrap_or_else(|e| e.into_inner());
        progress.completed < progress.requested
    }

    /// Waits until every pass requested before the call has finished, or the
    /// timeout passes; returns whether it finished.
    pub fn wait_idle(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut progress = self.shared.progress.lock().unwrap_or_else(|e| e.into_inner());
        let target = progress.requested;
        while progress.completed < target {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            progress = self.shared.changed.wait_timeout(progress, left).unwrap_or_else(|e| e.into_inner()).0;
        }
        true
    }
}

fn run(db: &Database, models: &std::path::Path, onnxruntime: &std::path::Path, shared: &Shared) {
    let mut model: Option<Embedder> = None;
    loop {
        let target = {
            let mut progress = shared.progress.lock().unwrap_or_else(|e| e.into_inner());
            while progress.completed == progress.requested {
                progress = shared.changed.wait(progress).unwrap_or_else(|e| e.into_inner());
            }
            progress.requested
        };
        if model.is_none() {
            match Embedder::load(models, onnxruntime, Kind::Document) {
                Ok(loaded) => model = Some(loaded),
                Err(e) => eprintln!("embedding: {e}"),
            }
        }
        if let Some(model) = &model
            && let Err(e) = embed_pending(db, model)
        {
            eprintln!("embedding: {e}");
        }
        let mut progress = shared.progress.lock().unwrap_or_else(|e| e.into_inner());
        progress.completed = target;
        shared.changed.notify_all();
    }
}

/// EmbedPassagesJob#perform. A Passage that fails is skipped and picked up
/// by the next run.
fn embed_pending(db: &Database, model: &Embedder) -> db::rusqlite::Result<()> {
    let key = embedder::model_key();
    let mut last_id = 0_i64;
    loop {
        let batch = db.read(|c| {
            c.prepare_cached(
                r#"SELECT "passages".* FROM "passages" WHERE ("passages"."embedding_model" IS NULL OR "passages"."embedding_model" != ?) AND (id > ?) ORDER BY "passages"."id" ASC LIMIT ?"#,
            )?
            .query_map((&key, last_id, BATCH), rows::passage)?
            .collect::<Result<Vec<_>, _>>()
        })?;
        let Some(last) = batch.last() else { return Ok(()) };
        last_id = last.id;
        for p in &batch {
            let trail: Vec<String> = serde_json::from_str(&p.heading_trail).unwrap_or_default();
            let Ok(vector) = model.embed(&passage::embedding_input(p.title.as_deref(), &trail, &p.body)) else { continue };
            let blob = embedder::pack(&vector);
            db.write(|tx| {
                tx.prepare_cached(r#"UPDATE "passages" SET "embedding" = ?, "embedding_model" = ? WHERE "passages"."id" = ?"#)?
                    .execute((&blob, &key, p.id))
                    .map(|_| ())
            })?;
        }
    }
}
