//! `has_many_attached :attachments` writes, as the attachments controllers
//! use them: `note.attachments.attach(files)` and `attachment.purge`.
//!
//! Attaching builds each upload's blob after unfurling (an MD5 checksum,
//! Marcel's type from the data, the sanitized filename and the declared
//! type, a 28-character base36 key) or finds a blob by its signed id, then
//! saves the note: blob and attachment rows and one touch of the note in a
//! transaction, the files once committed, then analysis: inline for a blob
//! no analyzer accepts, by the analysis task for images, video and audio
//! (ActiveStorage::AnalyzeJob, decision 6).

use std::sync::Arc;

use base64::Engine;
use db::generated::NotesRow;
use db::rusqlite::OptionalExtension;
use db::rusqlite::types::ValueRef;
use md5::Digest;
use serde_json::{Map, Value};

use crate::params::{Param, Upload};
use crate::state::State;
use crate::web::Failure;

/// The controllers' MAX_FILE_SIZE (`25.megabytes`).
pub const MAX_FILE_SIZE: usize = 25 * 1024 * 1024;

/// A blob as the attach and analysis code needs it.
#[derive(Debug, Clone)]
pub struct Blob {
    pub id: i64,
    pub key: String,
    /// The stored filename (raw: Rails sanitizes it when read).
    pub filename: Vec<u8>,
    pub content_type: Option<String>,
    pub metadata: Option<String>,
    pub byte_size: i64,
    pub checksum: Option<String>,
}

pub fn blob_row(r: &db::rusqlite::Row<'_>) -> db::rusqlite::Result<Blob> {
    let filename = match r.get_ref("filename")? {
        ValueRef::Text(t) | ValueRef::Blob(t) => t.to_vec(),
        _ => Vec::new(),
    };
    Ok(Blob {
        id: r.get("id")?,
        key: r.get("key")?,
        filename,
        content_type: r.get("content_type")?,
        metadata: r.get("metadata")?,
        byte_size: r.get("byte_size")?,
        checksum: r.get("checksum")?,
    })
}

impl Blob {
    /// `ActiveStorage::Filename#to_s`.
    pub fn sanitized_filename(&self) -> String {
        rails_compat::message::sanitize_filename(&String::from_utf8_lossy(&self.filename))
    }

    fn flag(&self, name: &str) -> bool {
        self.metadata
            .as_deref()
            .and_then(|m| serde_json::from_str::<Map<String, Value>>(m).ok())
            .is_some_and(|m| m.get(name).is_some_and(|v| *v != Value::Null && *v != Value::Bool(false)))
    }

    fn analyzed(&self) -> bool {
        self.flag("analyzed")
    }

    /// `identify_without_saving` for a blob made before its file arrived
    /// (a direct upload): Marcel's type from its first 4 KB, the sanitized
    /// filename and its declared type, and `identified: true`. A missing
    /// file raises (FileNotFoundError).
    fn identify(&mut self, state: &State) -> Result<bool, Failure> {
        if self.flag("identified") {
            return Ok(false);
        }
        let chunk = if self.byte_size > 0 {
            use std::io::Read;
            let mut file = std::fs::File::open(path_for(state, &self.key)).map_err(|_| Failure::Internal)?;
            let mut chunk = Vec::with_capacity(4096);
            file.by_ref().take(4096).read_to_end(&mut chunk).map_err(|_| Failure::Internal)?;
            chunk
        } else {
            Vec::new()
        };
        self.content_type = Some(crate::marcel::for_(Some(&chunk), Some(&self.sanitized_filename()), self.content_type.as_deref()));
        let mut extra = Map::new();
        extra.insert("identified".into(), Value::Bool(true));
        self.metadata = Some(merged_metadata(self.metadata.as_deref(), extra));
        Ok(true)
    }
}

/// What can be attached: a new upload or an existing blob.
pub enum Attachable {
    Upload(Arc<Upload>),
    Blob(Blob),
}

/// The controllers' checks on `params[:files]` before `attach`.
pub enum Files {
    Blank,
    Oversized,
    /// `files.size` (blank elements included) and what `attach` would
    /// attach once flattened and compacted.
    Attach {
        count: usize,
        attachables: Vec<Attachable>,
    },
}

/// `files.blank?`, `files.select { |f| f.size > MAX_FILE_SIZE }.any?`, then
/// `attach`'s `attachables.flatten.compact_blank` and its lookups. A Ruby
/// error is Failure::Internal (NoMethodError for a non-Array or an element
/// without `size`; ArgumentError for an element that is not attachable;
/// InvalidSignature for a bad signed id); a signed id whose blob is gone is
/// RecordNotFound.
pub fn files(state: &State, files: Option<&Param>) -> Result<Files, Failure> {
    let Some(files) = files.filter(|f| !f.is_blank()) else { return Ok(Files::Blank) };
    let Param::Arr(items) = files else { return Err(Failure::Internal) };
    let mut oversized = false;
    for item in items {
        let size = match item {
            Param::File(upload) => upload.data.len(),
            Param::Str(s) => rails_compat::ruby::length(s),
            // Integer#size: bytes in the machine representation.
            Param::Int(_) | Param::BigInt(_) => 8,
            Param::Arr(a) => a.len(),
            _ => return Err(Failure::Internal),
        };
        oversized |= size > MAX_FILE_SIZE;
    }
    if oversized {
        return Ok(Files::Oversized);
    }
    let mut flat = Vec::new();
    flatten(items, &mut flat);
    let mut attachables = Vec::new();
    for item in flat {
        if item.is_blank() {
            continue;
        }
        match item {
            Param::File(upload) => attachables.push(Attachable::Upload(upload.clone())),
            Param::Str(signed) => attachables.push(Attachable::Blob(find_signed(state, signed)?)),
            _ => return Err(Failure::Internal),
        }
    }
    Ok(Files::Attach { count: items.len(), attachables })
}

fn flatten<'a>(items: &'a [Param], out: &mut Vec<&'a Param>) {
    for item in items {
        match item {
            Param::Arr(inner) => flatten(inner, out),
            other => out.push(other),
        }
    }
}

/// `ActiveStorage::Blob.find_signed!`.
fn find_signed(state: &State, signed: &str) -> Result<Blob, Failure> {
    let Some(Value::Number(id)) = state.blobs.verified(signed, "blob_id") else { return Err(Failure::Internal) };
    let Some(id) = id.as_i64() else { return Err(Failure::NotFound) };
    state
        .db
        .read(|c| {
            c.prepare_cached(
                r#"SELECT "active_storage_blobs".* FROM "active_storage_blobs" WHERE "active_storage_blobs"."id" = ? LIMIT ?"#,
            )?
            .query_row((id, 1), blob_row)
            .optional()
        })?
        .ok_or(Failure::NotFound)
}

/// `SecureRandom.base36(28)`.
fn base36_key() -> String {
    const ALPHABET: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut key = String::with_capacity(28);
    while key.len() < 28 {
        let mut bytes = [0u8; 32];
        crate::session::random_bytes(&mut bytes);
        for b in bytes {
            let i = usize::from(b % 64);
            if i < ALPHABET.len() && key.len() < 28 {
                key.push(char::from(ALPHABET[i]));
            }
        }
    }
    key
}

/// The Disk service's `xx/yy/key` layout.
pub fn path_for(state: &State, key: &str) -> std::path::PathBuf {
    state.config.storage.join(&key[0..2]).join(&key[2..4]).join(key)
}

/// `metadata.merge(extra)`, as ActiveRecord's JSON coder writes it.
pub fn merged_metadata(metadata: Option<&str>, extra: Map<String, Value>) -> String {
    let mut map: Map<String, Value> = metadata.and_then(|m| serde_json::from_str(m).ok()).unwrap_or_default();
    for (k, v) in extra {
        map.insert(k, v);
    }
    rails_compat::json::to_string(&Value::Object(map))
}

/// `blob.update!(metadata:)`, then `touch_attachments`: each attachment's
/// note is touched.
pub fn write_metadata(state: &State, blob: i64, metadata: &str) -> Result<(), Failure> {
    state.db.write(|tx| -> db::rusqlite::Result<()> {
        tx.prepare_cached(r#"UPDATE "active_storage_blobs" SET "metadata" = ? WHERE "active_storage_blobs"."id" = ?"#)?
            .execute((metadata, blob))?;
        let records: Vec<(String, i64)> = tx
            .prepare_cached(r#"SELECT "active_storage_attachments"."record_type", "active_storage_attachments"."record_id" FROM "active_storage_attachments" WHERE "active_storage_attachments"."blob_id" = ?"#)?
            .query_map([blob], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        for (record_type, record_id) in records {
            if record_type == "Note" {
                let stamp = crate::note_write::now().to_db();
                tx.prepare_cached(r#"UPDATE "notes" SET "updated_at" = ? WHERE "notes"."id" = ?"#)?.execute((&stamp, record_id))?;
            }
        }
        Ok(())
    })?;
    Ok(())
}

/// Whether ActiveStorage.analyzers has an analyzer for the type (vips for
/// images, ffprobe for video and audio); others get the NullAnalyzer, which
/// runs inline.
pub fn analyzed_later(content_type: Option<&str>) -> bool {
    content_type.is_some_and(|t| t.starts_with("image") || t.starts_with("video") || t.starts_with("audio"))
}

/// `note.attachments.attach(attachables)` on a persisted note: nothing is
/// saved when the note is invalid.
pub fn attach(state: &State, note: &NotesRow, attachables: Vec<Attachable>) -> Result<(), Failure> {
    struct New {
        blob: Blob,
        data: Option<Arc<Upload>>,
    }
    let existing: Vec<i64> = state.db.read(|c| {
        c.prepare_cached(
            r#"SELECT "active_storage_attachments"."blob_id" FROM "active_storage_attachments" WHERE "active_storage_attachments"."record_id" = ? AND "active_storage_attachments"."record_type" = ? AND "active_storage_attachments"."name" = ?"#,
        )?
        .query_map((note.id, "Note", "attachments"), |r| r.get(0))?
        .collect()
    })?;
    // CreateOne#initialize identifies a blob before the note is saved.
    let mut attachables = attachables;
    let mut identified = Vec::new();
    for attachable in &mut attachables {
        if let Attachable::Blob(blob) = attachable
            && blob.identify(state)?
        {
            identified.push(blob.clone());
        }
    }
    if !crate::note_write::Draft::edit(note.clone()).errors().is_empty() {
        return Ok(());
    }
    let mut planned = Vec::new();
    for attachable in attachables {
        match attachable {
            Attachable::Upload(upload) => {
                let sanitized = upload.sanitized_filename();
                let content_type = crate::marcel::for_(Some(&upload.data), Some(&sanitized), upload.content_type.as_deref());
                let checksum = base64::engine::general_purpose::STANDARD.encode(md5::Md5::digest(&upload.data));
                let blob = Blob {
                    id: 0,
                    key: base36_key(),
                    filename: upload.filename.clone(),
                    content_type: Some(content_type),
                    metadata: Some(r#"{"identified":true}"#.into()),
                    byte_size: upload.data.len() as i64,
                    checksum: Some(checksum),
                };
                planned.push(New { blob, data: Some(upload) });
            }
            Attachable::Blob(blob) if existing.contains(&blob.id) => {}
            Attachable::Blob(blob) => planned.push(New { blob, data: None }),
        }
    }
    if planned.is_empty() && identified.is_empty() {
        return Ok(());
    }
    let planned = state.db.write(|tx| -> db::rusqlite::Result<Vec<New>> {
        // An identified blob is autosaved before its attachment, and its
        // update touches the records it is already attached to.
        for blob in &identified {
            tx.prepare_cached(r#"UPDATE "active_storage_blobs" SET "content_type" = ?, "metadata" = ? WHERE "active_storage_blobs"."id" = ?"#)?
                .execute((&blob.content_type, &blob.metadata, blob.id))?;
            let notes: Vec<i64> = tx
                .prepare_cached(r#"SELECT "active_storage_attachments"."record_id" FROM "active_storage_attachments" WHERE "active_storage_attachments"."blob_id" = ? AND "active_storage_attachments"."record_type" = ?"#)?
                .query_map((blob.id, "Note"), |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            for id in notes {
                let stamp = crate::note_write::now().to_db();
                tx.prepare_cached(r#"UPDATE "notes" SET "updated_at" = ? WHERE "notes"."id" = ?"#)?.execute((&stamp, id))?;
            }
        }
        let mut saved = Vec::with_capacity(planned.len());
        for mut new in planned {
            if let Some(upload) = &new.data {
                let stamp = crate::note_write::now().to_db();
                new.blob.id = tx
                    .prepare_cached(r#"INSERT INTO "active_storage_blobs" ("key", "filename", "content_type", "metadata", "service_name", "byte_size", "checksum", "created_at") VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING "id""#)?
                    .query_row(
                        (
                            &new.blob.key,
                            db::rusqlite::types::ToSqlOutput::Borrowed(ValueRef::Text(&new.blob.filename)),
                            &new.blob.content_type,
                            &new.blob.metadata,
                            "local",
                            upload.data.len() as i64,
                            &new.blob.checksum,
                            &stamp,
                        ),
                        |r| r.get(0),
                    )?;
            }
            let stamp = crate::note_write::now().to_db();
            tx.prepare_cached(r#"INSERT INTO "active_storage_attachments" ("name", "record_type", "record_id", "blob_id", "created_at") VALUES (?, ?, ?, ?, ?) RETURNING "id""#)?
                .query_row(("attachments", "Note", note.id, new.blob.id, &stamp), |r| r.get::<_, i64>(0))?;
            saved.push(new);
        }
        if !saved.is_empty() {
            let stamp = crate::note_write::now().to_db();
            tx.prepare_cached(r#"UPDATE "notes" SET "updated_at" = ? WHERE "notes"."id" = ?"#)?.execute((&stamp, note.id))?;
        }
        Ok(saved)
    })?;
    // After commit: the uploads, as DiskService#upload writes them.
    for new in &planned {
        if let Some(upload) = &new.data {
            let path = path_for(state, &new.blob.key);
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir).map_err(|_| Failure::Internal)?;
            }
            std::fs::write(&path, &upload.data).map_err(|_| Failure::Internal)?;
        }
    }
    // Then each attachment's analyze_blob_later.
    let mut later = false;
    for new in &planned {
        if new.blob.analyzed() {
            continue;
        }
        if analyzed_later(new.blob.content_type.as_deref()) {
            later = true;
        } else {
            let mut extra = Map::new();
            extra.insert("analyzed".into(), Value::Bool(true));
            write_metadata(state, new.blob.id, &merged_metadata(new.blob.metadata.as_deref(), extra))?;
        }
    }
    if later {
        state.analysis.notify();
    }
    Ok(())
}

/// `Blob.create_before_direct_upload!`'s INSERT: the blob and its
/// `created_at`.
pub fn create_blob(
    state: &State,
    filename: &str,
    content_type: Option<&str>,
    metadata: Option<&str>,
    byte_size: i64,
    checksum: Option<&str>,
) -> Result<(Blob, db::generated::Timestamp), Failure> {
    let key = base36_key();
    let stamp = crate::note_write::now().to_db();
    let id = state.db.write(|tx| {
        tx.prepare_cached(r#"INSERT INTO "active_storage_blobs" ("key", "filename", "content_type", "metadata", "service_name", "byte_size", "checksum", "created_at") VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING "id""#)?
            .query_row((&key, filename, content_type, metadata, "local", byte_size, checksum, &stamp), |r| r.get::<_, i64>(0))
    })?;
    let blob = Blob {
        id,
        key,
        filename: filename.as_bytes().to_vec(),
        content_type: content_type.map(str::to_string),
        metadata: metadata.map(str::to_string),
        byte_size,
        checksum: checksum.map(str::to_string),
    };
    Ok((blob, db::generated::Timestamp(stamp)))
}

/// An attachment of the note, by id (`note.attachments.find(id)`).
pub fn find_attachment(state: &State, note: &NotesRow, id: i64) -> Result<Option<(i64, Blob)>, Failure> {
    Ok(state.db.read(|c| {
        let found: Option<(i64, i64)> = c
            .prepare_cached(r#"SELECT "active_storage_attachments"."id", "active_storage_attachments"."blob_id" FROM "active_storage_attachments" WHERE "active_storage_attachments"."record_id" = ? AND "active_storage_attachments"."record_type" = ? AND "active_storage_attachments"."name" = ? AND "active_storage_attachments"."id" = ? LIMIT ?"#)?
            .query_row((note.id, "Note", "attachments", id, 1), |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        let Some((attachment, blob)) = found else { return Ok(None) };
        let blob = c
            .prepare_cached(r#"SELECT "active_storage_blobs".* FROM "active_storage_blobs" WHERE "active_storage_blobs"."id" = ? LIMIT ?"#)?
            .query_row((blob, 1), blob_row)
            .optional()?;
        Ok(blob.map(|b| (attachment, b)))
    })?)
}

/// `attachment.purge`: the row deleted and the note touched together, then
/// the blob purged unless another attachment uses it.
pub fn purge(state: &State, note: &NotesRow, attachment: i64, blob: &Blob) -> Result<(), Failure> {
    state.db.write(|tx| -> db::rusqlite::Result<()> {
        tx.prepare_cached(r#"DELETE FROM "active_storage_attachments" WHERE "active_storage_attachments"."id" = ?"#)?
            .execute([attachment])?;
        let stamp = crate::note_write::now().to_db();
        tx.prepare_cached(r#"UPDATE "notes" SET "updated_at" = ? WHERE "notes"."id" = ?"#)?.execute((&stamp, note.id))?;
        Ok(())
    })?;
    crate::api_write::purge_blob(state, blob.id, &blob.key)
}
