//! In-process embedding (decision 6), in place of the Reference's
//! EmbedPassagesJob: after a commit that recut Passages, one worker thread
//! embeds every Passage without an embedding from the current model, in id
//! order, 32 at a time, with the document model (two ONNX threads). Requests
//! coalesce while it runs, as `limits_concurrency key: "all"` does.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};

use db::Database;
use db::rows;
use retrieval::embedder::{self, Embedder, Kind};
use retrieval::passage;

pub struct Worker {
    sender: Mutex<Sender<()>>,
    /// Batches in flight, so tests and snapshots can wait for quiet.
    busy: Arc<Mutex<bool>>,
}

const BATCH: i64 = 32;

impl Worker {
    pub fn start(db: Arc<Database>, models: PathBuf, onnxruntime: PathBuf) -> Worker {
        let (sender, receiver) = mpsc::channel();
        let busy = Arc::new(Mutex::new(false));
        let flag = busy.clone();
        std::thread::Builder::new()
            .name("embedding".into())
            .spawn(move || run(&db, &models, &onnxruntime, &receiver, &flag))
            .expect("start the embedding thread");
        let worker = Worker { sender: Mutex::new(sender), busy };
        // Catch up on anything left from before a restart, as the sweep would.
        worker.notify();
        worker
    }

    /// `EmbedPassagesJob.perform_later`.
    pub fn notify(&self) {
        let _ = self.sender.lock().unwrap_or_else(|e| e.into_inner()).send(());
    }

    pub fn busy(&self) -> bool {
        *self.busy.lock().unwrap_or_else(|e| e.into_inner())
    }
}

fn run(db: &Database, models: &std::path::Path, onnxruntime: &std::path::Path, receiver: &Receiver<()>, busy: &Mutex<bool>) {
    let mut model: Option<Embedder> = None;
    while receiver.recv().is_ok() {
        while receiver.try_recv().is_ok() {}
        *busy.lock().unwrap_or_else(|e| e.into_inner()) = true;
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
        *busy.lock().unwrap_or_else(|e| e.into_inner()) = false;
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
