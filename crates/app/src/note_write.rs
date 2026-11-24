//! Writing notes as the Reference's Note model does (app/models/note.rb):
//! ActiveModel typecasting of permitted parameters, validations with Rails'
//! messages, dirty tracking (only changed columns are written, `updated_at`
//! among them, nothing at all when nothing changed), and the callbacks in
//! order: `create_version` after an update that changed the body, then
//! `cut_passages!` inside the same transaction when the note is new or its
//! title or body changed. Embedding happens after commit
//! ([`crate::embedding`]).

use db::generated::NotesRow;
use db::rows;
use db::rusqlite::types::Value;
use db::rusqlite::{OptionalExtension, Transaction, params_from_iter};
use rails_compat::{json as rjson, ruby, time};
use retrieval::{cutter, passage};

use crate::params::{Param, Params};

/// The writable columns, in schema order (UPDATE lists changed ones in this
/// order).
const COLUMNS: &[&str] = &[
    "title",
    "body",
    "pinned",
    "archived",
    "trashed",
    "trashed_at",
    "max_size",
    "user_id",
    "created_at",
    "updated_at",
    "checklist",
    "passages_version",
];

/// A column value as written to SQLite.
#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    Null,
    Text(String),
    Int(i64),
}

impl From<&Cell> for Value {
    fn from(cell: &Cell) -> Value {
        match cell {
            Cell::Null => Value::Null,
            Cell::Text(s) => Value::Text(s.clone()),
            Cell::Int(n) => Value::Integer(*n),
        }
    }
}

fn cells(note: &NotesRow) -> Vec<(&'static str, Cell)> {
    let text = |s: &Option<String>| s.clone().map_or(Cell::Null, Cell::Text);
    let time = |t: &Option<db::generated::Timestamp>| t.as_ref().map_or(Cell::Null, |t| Cell::Text(t.0.clone()));
    vec![
        ("title", text(&note.title)),
        ("body", text(&note.body)),
        ("pinned", Cell::Int(note.pinned.into())),
        ("archived", Cell::Int(note.archived.into())),
        ("trashed", Cell::Int(note.trashed.into())),
        ("trashed_at", time(&note.trashed_at)),
        ("max_size", Cell::Int(note.max_size)),
        ("user_id", Cell::Int(note.user_id)),
        ("created_at", Cell::Text(note.created_at.0.clone())),
        ("updated_at", Cell::Text(note.updated_at.0.clone())),
        ("checklist", Cell::Int(note.checklist.into())),
        ("passages_version", note.passages_version.map_or(Cell::Null, Cell::Int)),
    ]
}

/// The current time, as `Time.current`.
pub fn now() -> time::Timestamp {
    let elapsed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    time::Timestamp { seconds: elapsed.as_secs() as i64, nanos: elapsed.subsec_nanos() }
}

/// What the save did, for the caller's after-commit work and response.
pub struct Saved {
    pub note: NotesRow,
    /// Passages were recut, so embedding must run after commit.
    pub recut: bool,
    /// For an existing record that was saved, the order Active Model now
    /// holds its attributes in (see [`Draft::assigned`]); None for a new
    /// record, which keeps schema order.
    pub key_order: Option<Vec<&'static str>>,
}

/// A note about to be saved: its attributes, what they were, and the raw
/// `max_size` value Rails validates before casting.
pub struct Draft {
    pub note: NotesRow,
    pub before: Option<NotesRow>,
    pub raw_max_size: Option<Param>,
    /// `updated_at` was assigned explicitly, so the timestamp is not touched.
    pub explicit_updated_at: bool,
    pub explicit_created_at: bool,
    /// Attributes written, in the order they were first assigned. A saved
    /// record's attributes are rebuilt with these first, then `user_id`,
    /// `max_size` and `id` (touched by validation), then the rest in schema
    /// order, which is the order `as_json` then writes them in.
    pub assigned: Vec<&'static str>,
}

impl Draft {
    pub fn new(note: NotesRow) -> Draft {
        Draft { note, before: None, raw_max_size: None, explicit_updated_at: false, explicit_created_at: false, assigned: vec![] }
    }

    pub fn edit(note: NotesRow) -> Draft {
        Draft { before: Some(note.clone()), ..Draft::new(note) }
    }

    /// Records that a model method wrote an attribute.
    pub fn wrote(&mut self, name: &'static str) {
        if !self.assigned.contains(&name) {
            self.assigned.push(name);
        }
    }

    /// Assigns `note_params`: `params.permit(:title, :body, :pinned,
    /// :checklist, :max_size, :created_at, :updated_at)`, each cast by its
    /// column type, in that order (permit builds its result in filter
    /// order). Arrays and hashes are not permitted scalars and are dropped.
    pub fn assign(&mut self, params: &Params) {
        self.assign_permitted(params, &["title", "body", "pinned", "checklist", "max_size", "created_at", "updated_at"]);
    }

    /// Assigns the permitted scalar keys, in filter order.
    pub fn assign_permitted(&mut self, params: &Params, keys: &[&'static str]) {
        for &key in keys {
            let Some(value) = params.get(key) else { continue };
            if matches!(value, Param::Arr(_) | Param::Hash(_)) {
                continue;
            }
            self.wrote(key);
            match key {
                "title" => self.note.title = cast_string(value),
                "body" => self.note.body = cast_string(value),
                "pinned" => {
                    if let Some(b) = cast_boolean(value) {
                        self.note.pinned = b;
                    }
                }
                "checklist" => {
                    if let Some(b) = cast_boolean(value) {
                        self.note.checklist = b;
                    }
                }
                "max_size" => {
                    self.raw_max_size = Some(value.clone());
                    if let Some(n) = cast_integer(value) {
                        self.note.max_size = n;
                    }
                }
                "created_at" => {
                    if let Some(t) = cast_time(value) {
                        self.note.created_at = db::generated::Timestamp(t.to_db());
                        self.explicit_created_at = true;
                    }
                }
                "updated_at" => {
                    if let Some(t) = cast_time(value) {
                        self.note.updated_at = db::generated::Timestamp(t.to_db());
                        self.explicit_updated_at = true;
                    }
                }
                _ => {}
            }
        }
    }

    /// The note's validations, in declaration order, as full messages.
    pub fn errors(&self) -> Vec<String> {
        let mut errors = Vec::new();
        let max = if self.max_size_given_nil() { 32_768 } else { self.note.max_size };
        let length = self.note.body.as_deref().map_or(0, ruby::length) as i64;
        if length > max {
            errors.push(format!("Body is too long (maximum is {max} character{})", if max == 1 { "" } else { "s" }));
        }
        match self.raw_max_size.as_ref() {
            Some(Param::Nil) => errors.push("Max size is not a number".into()),
            Some(Param::Str(s)) if ruby::is_blank(s) => errors.push("Max size is not a number".into()),
            Some(Param::Str(s)) => match ruby_float(s) {
                None => errors.push("Max size is not a number".into()),
                Some(f) if f <= 0.0 => errors.push("Max size must be greater than 0".into()),
                Some(_) => {}
            },
            Some(Param::Bool(_)) => errors.push("Max size is not a number".into()),
            Some(Param::Int(n)) if *n <= 0 => errors.push("Max size must be greater than 0".into()),
            Some(Param::Float(f)) if *f <= 0.0 => errors.push("Max size must be greater than 0".into()),
            _ if self.note.max_size <= 0 => errors.push("Max size must be greater than 0".into()),
            _ => {}
        }
        if self.note.archived && self.note.pinned {
            errors.push("Pinned cannot be true for archived notes".into());
        }
        errors
    }

    fn max_size_given_nil(&self) -> bool {
        matches!(&self.raw_max_size, Some(Param::Nil)) || matches!(&self.raw_max_size, Some(Param::Str(s)) if ruby::is_blank(s))
    }

    /// Saves inside the caller's transaction: INSERT or UPDATE, then the
    /// callbacks. `Err` carries validation messages (nothing written).
    pub fn save(self, tx: &Transaction<'_>) -> Result<Result<Saved, Vec<String>>, db::rusqlite::Error> {
        self.save_with(tx, |_, _| Ok(()))
    }

    /// `save`, with `after_insert` run right after a new record's INSERT
    /// (autosaved associations come before the model's after_save).
    pub fn save_with(
        mut self,
        tx: &Transaction<'_>,
        after_insert: impl FnOnce(&Transaction<'_>, i64) -> db::rusqlite::Result<()>,
    ) -> Result<Result<Saved, Vec<String>>, db::rusqlite::Error> {
        let errors = self.errors();
        if !errors.is_empty() {
            return Ok(Err(errors));
        }
        let stamp = db::generated::Timestamp(now().to_db());
        match self.before.clone() {
            None => {
                if !self.explicit_created_at {
                    self.note.created_at = stamp.clone();
                }
                if !self.explicit_updated_at {
                    self.note.updated_at = stamp;
                }
                let values = cells(&self.note);
                let sql = format!(
                    r#"INSERT INTO "notes" ({}) VALUES ({}) RETURNING "id""#,
                    COLUMNS.iter().map(|c| format!("\"{c}\"")).collect::<Vec<_>>().join(", "),
                    vec!["?"; COLUMNS.len()].join(", ")
                );
                let binds: Vec<Value> = values.iter().map(|(_, c)| c.into()).collect();
                self.note.id = tx.prepare_cached(&sql)?.query_row(params_from_iter(binds.iter()), |r| r.get(0))?;
                after_insert(tx, self.note.id)?;
                cut_passages(tx, &mut self.note)?;
                Ok(Ok(Saved { note: self.note, recut: true, key_order: None }))
            }
            Some(before) => {
                let mut key_order = self.assigned.clone();
                for touched in ["user_id", "max_size", "id"] {
                    if !key_order.contains(&touched) {
                        key_order.push(touched);
                    }
                }
                let key_order = Some(key_order);
                let old = cells(&before);
                let mut new = cells(&self.note);
                let changed_any = old.iter().zip(&new).any(|(a, b)| a.1 != b.1);
                if !changed_any {
                    return Ok(Ok(Saved { note: self.note, recut: false, key_order }));
                }
                if !self.explicit_updated_at {
                    self.note.updated_at = stamp;
                    new = cells(&self.note);
                }
                let changed: Vec<(&str, &Cell)> = old.iter().zip(&new).filter(|(a, b)| a.1 != b.1).map(|(_, b)| (b.0, &b.1)).collect();
                let sql = format!(
                    r#"UPDATE "notes" SET {} WHERE "notes"."id" = ?"#,
                    changed.iter().map(|(c, _)| format!("\"{c}\" = ?")).collect::<Vec<_>>().join(", ")
                );
                let mut binds: Vec<Value> = changed.iter().map(|(_, c)| (*c).into()).collect();
                binds.push(Value::Integer(self.note.id));
                tx.prepare_cached(&sql)?.execute(params_from_iter(binds.iter()))?;
                let body_changed = before.body != self.note.body;
                if body_changed {
                    create_version(tx, &before, &self.note)?;
                }
                let recut = body_changed || before.title != self.note.title;
                if recut {
                    cut_passages(tx, &mut self.note)?;
                }
                Ok(Ok(Saved { note: self.note, recut, key_order }))
            }
        }
    }
}

/// ActiveModel::Type::String: strings as they are, booleans as "t"/"f",
/// numbers as Ruby prints them.
fn cast_string(value: &Param) -> Option<String> {
    match value {
        Param::Nil => None,
        Param::Str(s) => Some(s.clone()),
        Param::Bool(true) => Some("t".into()),
        Param::Bool(false) => Some("f".into()),
        other => Some(other.to_ruby_s()),
    }
}

/// ActiveModel::Type::Boolean: blank is nil (no change to a NOT NULL
/// column here), FALSE_VALUES are false, anything else true.
fn cast_boolean(value: &Param) -> Option<bool> {
    const FALSE: &[&str] = &["0", "f", "F", "false", "FALSE", "off", "OFF"];
    match value {
        Param::Nil => None,
        Param::Str(s) if s.is_empty() => None,
        Param::Str(s) => Some(!FALSE.contains(&s.as_str())),
        Param::Bool(b) => Some(*b),
        Param::Int(n) => Some(*n != 0),
        _ => Some(true),
    }
}

/// ActiveModel::Type::Integer.
fn cast_integer(value: &Param) -> Option<i64> {
    match value {
        Param::Str(s) => match ruby::cast_integer(s)? {
            ruby::Integer::Small(n) => Some(n),
            ruby::Integer::Huge { .. } => None,
        },
        Param::Int(n) => Some(*n),
        Param::Float(f) if f.is_finite() => Some(f.trunc() as i64),
        _ => None,
    }
}

/// ActiveModel's datetime cast for the formats Rails' fast path reads
/// (ISO 8601 date-times and the database's own text).
fn cast_time(value: &Param) -> Option<time::Timestamp> {
    let Param::Str(s) = value else { return None };
    time::parse_db(s).or_else(|| time::parse_iso8601(s).filter(|_| s.contains(['T', 't', ' '])))
}

/// Ruby's `Float(s)` for decimal text, as numericality validation reads a
/// raw String (surrounding whitespace allowed).
pub(crate) fn ruby_float(s: &str) -> Option<f64> {
    let t = s.trim_matches(ruby::is_space);
    let ok = !t.is_empty()
        && t.chars().all(|c| c.is_ascii_digit() || matches!(c, '+' | '-' | '.' | 'e' | 'E' | '_'))
        && !t.starts_with('_')
        && !t.ends_with(['_', '.', 'e', 'E']);
    if !ok {
        return None;
    }
    t.replace('_', "").parse().ok()
}

/// `create_version`: the previous title and body as the next version.
fn create_version(tx: &Transaction<'_>, before: &NotesRow, note: &NotesRow) -> db::rusqlite::Result<()> {
    let max: Option<i64> = tx
        .prepare_cached(r#"SELECT MAX("note_versions"."version_number") FROM "note_versions" WHERE "note_versions"."note_id" = ?"#)?
        .query_row([note.id], |r| r.get(0))?;
    let changed_at = now();
    #[derive(serde::Serialize)]
    struct Metadata {
        changed_at: String,
    }
    let metadata = rjson::to_string(&Metadata { changed_at: changed_at.to_json_string() });
    let stamp = now().to_db();
    tx.prepare_cached(
        r#"INSERT INTO "note_versions" ("note_id", "title", "body", "version_number", "metadata", "created_at", "updated_at") VALUES (?, ?, ?, ?, ?, ?, ?) RETURNING "id""#,
    )?
    .query_row(
        (note.id, before.title.as_deref(), before.body.as_deref(), max.unwrap_or(0) + 1, metadata, &stamp, &stamp),
        |r| r.get::<_, i64>(0),
    )?;
    Ok(())
}

/// `Note#cut_passages!`: replaces the note's Passages with ones cut from its
/// title and body; a Passage whose embedding input is unchanged keeps its
/// embedding.
pub fn cut_passages(tx: &Transaction<'_>, note: &mut NotesRow) -> db::rusqlite::Result<()> {
    let previous: Vec<(String, Vec<u8>, Option<String>)> = tx
        .prepare_cached(
            r#"SELECT "passages"."digest", "passages"."embedding", "passages"."embedding_model" FROM "passages" WHERE "passages"."note_id" = ? AND "passages"."embedding" IS NOT NULL"#,
        )?
        .query_map([note.id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<_, _>>()?;
    tx.prepare_cached(r#"DELETE FROM "passages" WHERE "passages"."note_id" = ?"#)?.execute([note.id])?;
    let cuts = cutter::cuts(note.title.as_deref(), note.body.as_deref(), note.checklist);
    for (position, cut) in cuts.iter().enumerate() {
        let digest = passage::digest(note.title.as_deref(), &cut.heading_trail, &cut.body);
        // Ruby's Hash#to_h keeps the last pair for a repeated digest.
        let reused = previous.iter().rev().find(|(d, _, _)| *d == digest);
        tx.prepare_cached(
            r#"INSERT INTO "passages" ("note_id","position","title","heading_trail","body","digest","embedding","embedding_model") VALUES (?, ?, ?, ?, ?, ?, ?, ?)"#,
        )?
        .execute((
            note.id,
            position as i64,
            note.title.as_deref(),
            rjson::to_string(&cut.heading_trail),
            &cut.body,
            &digest,
            reused.map(|(_, e, _)| e.clone()),
            reused.and_then(|(_, _, m)| m.clone()),
        ))?;
    }
    tx.prepare_cached(r#"UPDATE "notes" SET "passages_version" = ? WHERE "notes"."id" = ?"#)?.execute((cutter::CUTTER_VERSION, note.id))?;
    note.passages_version = Some(cutter::CUTTER_VERSION);
    Ok(())
}

/// Loads a note by id inside a transaction.
pub fn reload(tx: &Transaction<'_>, id: i64) -> db::rusqlite::Result<Option<NotesRow>> {
    tx.prepare_cached(r#"SELECT "notes".* FROM "notes" WHERE "notes"."id" = ? LIMIT ?"#)?.query_row((id, 1), rows::note).optional()
}

/// `Note#convert_body_to_checklist!`: lines that are not already checklist
/// items (`/^\s*- \[[ x]\]/i`) or blank become `- [ ] ` items, without a
/// leading bullet.
pub fn checklist_body(body: &str) -> String {
    body.lines()
        .map(|line| {
            let trimmed = line.trim_start_matches(ruby::is_space).as_bytes();
            let item = trimmed.len() >= 5 && trimmed.starts_with(b"- [") && matches!(trimmed[3], b' ' | b'x' | b'X') && trimmed[4] == b']';
            if item || ruby::strip(line).is_empty() { line.to_string() } else { format!("- [ ] {}", strip_bullet(line)) }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// `line.sub(/^\s*[-*]\s*/, '')`.
fn strip_bullet(line: &str) -> &str {
    let rest = line.trim_start_matches(ruby::is_space);
    match rest.strip_prefix(['-', '*']) {
        Some(after) => after.trim_start_matches(ruby::is_space),
        None => line,
    }
}

/// `Note#toggle_checklist_item!`'s line toggle: `/^\s*- \[x\]/i` becomes
/// `- [ ]`, `/^\s*- \[ \]/` becomes `- [x]`, other lines stay.
pub fn toggle_line(line: &str) -> String {
    let trimmed = line.trim_start_matches(ruby::is_space);
    let indent = &line[..line.len() - trimmed.len()];
    let checked = trimmed.get(..5).filter(|head| head.eq_ignore_ascii_case("- [x]")).map(|_| &trimmed[5..]);
    match (checked, trimmed.strip_prefix("- [ ]")) {
        (Some(rest), _) => format!("{indent}- [ ]{rest}"),
        (None, Some(rest)) => format!("{indent}- [x]{rest}"),
        _ => line.to_string(),
    }
}
