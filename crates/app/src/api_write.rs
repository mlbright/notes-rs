//! The mutating actions of Api::V1::NotesController, with the model
//! behaviour in [`crate::note_write`]. Each action's writes follow the
//! Reference's transaction boundaries: the note save (with versions and
//! Passages) in one, tag assignment in another, embedding after commit.

use db::generated::{NotesRow, TagsRow, UsersRow};
use db::rows;
use db::rusqlite::{OptionalExtension, Transaction, params_from_iter};
use rails_compat::ruby;
use serde::Serialize;

use crate::controllers::{self, ACCESSIBLE, error_json, render_json};
use crate::note_write::{self, Draft, Saved};
use crate::params::{Param, Params};
use crate::state::State;
use crate::web::{Context, Failure, Response};

/// A save that failed validation, as `render_validation_errors`.
fn invalid(ctx: &Context<'_>, errors: Vec<String>) -> Response {
    #[derive(Serialize)]
    struct Errors {
        errors: Vec<String>,
    }
    render_json(ctx, 422, rails_compat::json::render_vec(&Errors { errors }))
}

/// A note as the action holds it: its row and the order of its attributes.
pub struct Held {
    pub note: NotesRow,
    pub key_order: Option<Vec<&'static str>>,
}

impl Held {
    fn loaded(note: NotesRow) -> Held {
        Held { note, key_order: None }
    }
}

/// Saves a draft in its own transaction and embeds after commit.
pub(crate) fn save(state: &State, draft: Draft) -> Result<Result<Held, Vec<String>>, Failure> {
    let outcome = state.db.write(|tx| draft.save(tx))?;
    Ok(outcome.map(|Saved { note, recut, key_order }| {
        if recut {
            state.embedding.notify();
        }
        Held { note, key_order }
    }))
}

/// `update!`: a validation failure raises RecordInvalid, which Rails shows
/// as the 422 page.
pub(crate) fn save_bang(state: &State, draft: Draft) -> Result<Held, Failure> {
    save(state, draft)?.map_err(|_| Failure::Unprocessable)
}

/// The response for a note just written: its tags as the association holds
/// them (`loaded`) or as a fresh query returns them.
fn respond(state: &State, ctx: &Context<'_>, status: u16, held: &Held, loaded: Option<Vec<TagsRow>>) -> Result<Response, Failure> {
    let note = &held.note;
    let body = state.db.read(|c| {
        let tags = match &loaded {
            Some(tags) => tags.clone(),
            None => controllers::note_tags(c, note.id)?,
        };
        let users = controllers::shared_users(c, note.id)?;
        let json = controllers::note_json(note, &tags, &users);
        Ok(match &held.key_order {
            None => rails_compat::json::render_vec(&json),
            Some(order) => rails_compat::json::render_vec(&reorder(&json, order)),
        })
    })?;
    Ok(render_json(ctx, status, body))
}

/// A note's JSON with its attributes in Active Model's order after a save:
/// `first` (assigned, then touched by validation), the remaining columns in
/// schema order, then the associations.
pub(crate) fn reorder(json: &controllers::NoteJson<'_>, first: &[&str]) -> serde_json::Value {
    let serde_json::Value::Object(map) = serde_json::to_value(json).expect("note JSON") else { unreachable!() };
    let mut ordered = serde_json::Map::new();
    for key in first {
        if let Some(v) = map.get(*key) {
            ordered.insert((*key).to_string(), v.clone());
        }
    }
    for (key, value) in &map {
        if !ordered.contains_key(key) {
            ordered.insert(key.clone(), value.clone());
        }
    }
    serde_json::Value::Object(ordered)
}

/// `@note.editable_by?(current_user)`.
fn editable(state: &State, note: &NotesRow, user: &UsersRow) -> Result<bool, Failure> {
    if note.user_id == user.id {
        return Ok(true);
    }
    Ok(state.db.read(|c| {
        c.prepare_cached(
            r#"SELECT 1 AS one FROM "shares" WHERE "shares"."note_id" = ? AND "shares"."user_id" = ? AND "shares"."permission" = ? LIMIT ?"#,
        )?
        .query_row((note.id, user.id, 0, 1), |_| Ok(()))
        .optional()
    })?
    .is_some())
}

fn permission_denied(ctx: &Context<'_>) -> Response {
    error_json(ctx, 403, "Permission denied")
}

/// `params[:x].to_i` for an element of `tag_ids` or `line_index`.
pub(crate) fn to_i(param: Option<&Param>) -> Result<i64, Failure> {
    Ok(match param {
        None | Some(Param::Nil) => 0,
        Some(Param::Str(s)) => match ruby::to_i(s) {
            ruby::Integer::Small(n) => n,
            ruby::Integer::Huge { .. } => return Err(Failure::Internal),
        },
        Some(Param::Int(n)) => *n,
        Some(Param::Float(f)) if f.is_finite() => f.trunc() as i64,
        // true.to_i, [].to_i and {}.to_i raise NoMethodError.
        Some(_) => return Err(Failure::Internal),
    })
}

/// `apply_tags`: when `tag_ids` is an Array, the note's tags become those of
/// the user's own tags it names. Returns the association as it then holds
/// the tags (kept ones in their stored order, then added ones), or None when
/// `tag_ids` was not an Array.
fn apply_tags(state: &State, params: &Params, user: &UsersRow, note: &NotesRow) -> Result<Option<Vec<TagsRow>>, Failure> {
    let Some(Param::Arr(items)) = params.get("tag_ids") else { return Ok(None) };
    let ids = items.iter().map(|p| to_i(Some(p))).collect::<Result<Vec<_>, _>>()?;
    let mine: Vec<i64> = state.db.read(|c| {
        c.prepare_cached(r#"SELECT "tags"."id" FROM "tags" WHERE "tags"."user_id" = ?"#)?.query_map([user.id], |r| r.get(0))?.collect()
    })?;
    let mut wanted: Vec<i64> = Vec::new();
    for id in ids {
        if mine.contains(&id) && !wanted.contains(&id) {
            wanted.push(id);
        }
    }
    let records: Vec<TagsRow> = if wanted.is_empty() {
        vec![]
    } else {
        let sql = format!(r#"SELECT "tags".* FROM "tags" WHERE {}"#, db::in_list(r#""tags"."id""#, wanted.len()));
        let found = state
            .db
            .read(|c| c.prepare_cached(&sql)?.query_map(params_from_iter(wanted.iter()), rows::tag)?.collect::<Result<Vec<_>, _>>())?;
        wanted.iter().filter_map(|id| found.iter().find(|t| t.id == *id).cloned()).collect()
    };
    let current = state.db.read(|c| controllers::note_tags(c, note.id))?;
    let removed: Vec<&TagsRow> = current.iter().filter(|t| !records.iter().any(|r| r.id == t.id)).collect();
    let added: Vec<&TagsRow> = records.iter().filter(|t| !current.iter().any(|c| c.id == t.id)).collect();
    if records.iter().map(|t| t.id).ne(current.iter().map(|t| t.id)) {
        state.db.write(|tx| -> Result<(), db::rusqlite::Error> {
            for tag in &removed {
                tx.prepare_cached(r#"DELETE FROM "note_tags" WHERE "note_tags"."note_id" = ? AND "note_tags"."tag_id" = ?"#)?
                    .execute((note.id, tag.id))?;
            }
            for tag in &added {
                insert_note_tag(tx, note.id, tag.id)?;
            }
            Ok(())
        })?;
    }
    let mut target: Vec<TagsRow> = current.into_iter().filter(|t| records.iter().any(|r| r.id == t.id)).collect();
    target.extend(added.into_iter().cloned());
    Ok(Some(target))
}

pub(crate) fn insert_note_tag(tx: &Transaction<'_>, note_id: i64, tag_id: i64) -> db::rusqlite::Result<()> {
    let stamp = note_write::now().to_db();
    tx.prepare_cached(r#"INSERT INTO "note_tags" ("note_id", "tag_id", "created_at", "updated_at") VALUES (?, ?, ?, ?) RETURNING "id""#)?
        .query_row((note_id, tag_id, &stamp, &stamp), |r| r.get::<_, i64>(0))?;
    Ok(())
}

/// A new note's defaults (the column defaults in the schema).
pub(crate) fn blank_note(user: &UsersRow) -> NotesRow {
    NotesRow {
        id: 0,
        title: None,
        body: None,
        pinned: false,
        archived: false,
        trashed: false,
        trashed_at: None,
        max_size: 32_768,
        user_id: user.id,
        created_at: db::generated::Timestamp(String::new()),
        updated_at: db::generated::Timestamp(String::new()),
        checklist: false,
        passages_version: None,
    }
}

pub fn create(state: &State, ctx: &Context<'_>, user: &UsersRow) -> Result<Response, Failure> {
    let params = ctx.params()?;
    let mut draft = Draft::new(blank_note(user));
    draft.assign(&params);
    let held = match save(state, draft)? {
        Ok(held) => held,
        Err(errors) => return Ok(invalid(ctx, errors)),
    };
    let tags = apply_tags(state, &params, user, &held.note)?;
    respond(state, ctx, 201, &held, tags)
}

pub fn update(state: &State, ctx: &Context<'_>, user: &UsersRow, note: NotesRow) -> Result<Response, Failure> {
    if !editable(state, &note, user)? {
        return Ok(permission_denied(ctx));
    }
    let params = ctx.params()?;
    let mut draft = Draft::edit(note);
    draft.assign(&params);
    let held = match save(state, draft)? {
        Ok(held) => held,
        Err(errors) => return Ok(invalid(ctx, errors)),
    };
    let truthy = params.get("tag_ids").is_some_and(|p| !matches!(p, Param::Nil | Param::Bool(false)));
    let tags = if truthy { apply_tags(state, &params, user, &held.note)? } else { None };
    respond(state, ctx, 200, &held, tags)
}

/// `soft_delete!`: to the trash, unpinned.
pub(crate) fn soft_delete(state: &State, note: NotesRow) -> Result<Held, Failure> {
    let mut draft = Draft::edit(note);
    draft.note.trashed = true;
    draft.note.trashed_at = Some(db::generated::Timestamp(note_write::now().to_db()));
    draft.note.pinned = false;
    for name in ["trashed", "trashed_at", "pinned"] {
        draft.wrote(name);
    }
    save_bang(state, draft)
}

pub fn destroy(state: &State, ctx: &Context<'_>, user: &UsersRow, note: NotesRow) -> Result<Response, Failure> {
    #[derive(Serialize)]
    struct Message<'a> {
        message: &'a str,
    }
    if note.user_id != user.id {
        return Ok(error_json(ctx, 403, "Only the owner can delete this note"));
    }
    if note.trashed {
        destroy_note(state, &note)?;
        Ok(render_json(ctx, 200, rails_compat::json::render_vec(&Message { message: "Note permanently deleted" })))
    } else {
        soft_delete(state, note)?;
        Ok(render_json(ctx, 200, rails_compat::json::render_vec(&Message { message: "Note moved to trash" })))
    }
}

/// `destroy!` with the associations' dependent options, in declaration
/// order, then the attachments' blobs once committed (purge_later).
pub fn destroy_note(state: &State, note: &NotesRow) -> Result<(), Failure> {
    let blobs: Vec<(i64, String)> = state.db.write(|tx| -> Result<_, db::rusqlite::Error> {
        for (table, select) in [
            ("note_tags", r#"SELECT "note_tags"."id" FROM "note_tags" WHERE "note_tags"."note_id" = ?"#),
            ("note_versions", r#"SELECT "note_versions"."id" FROM "note_versions" WHERE "note_versions"."note_id" = ?"#),
            ("shares", r#"SELECT "shares"."id" FROM "shares" WHERE "shares"."note_id" = ?"#),
        ] {
            let ids: Vec<i64> = tx.prepare_cached(select)?.query_map([note.id], |r| r.get(0))?.collect::<Result<_, _>>()?;
            for id in ids {
                tx.prepare_cached(&format!(r#"DELETE FROM "{table}" WHERE "{table}"."id" = ?"#))?.execute([id])?;
            }
        }
        tx.prepare_cached(
            r#"DELETE FROM "passages" WHERE ("passages"."id") IN (SELECT "passages"."id" FROM "passages" WHERE "passages"."note_id" = ? ORDER BY "passages"."position" ASC)"#,
        )?
        .execute([note.id])?;
        let attachments: Vec<(i64, i64, String)> = tx
            .prepare_cached(
                r#"SELECT "active_storage_attachments"."id", "active_storage_blobs"."id", "active_storage_blobs"."key" FROM "active_storage_attachments" INNER JOIN "active_storage_blobs" ON "active_storage_blobs"."id" = "active_storage_attachments"."blob_id" WHERE "active_storage_attachments"."record_id" = ? AND "active_storage_attachments"."record_type" = ? AND "active_storage_attachments"."name" = ?"#,
            )?
            .query_map((note.id, "Note", "attachments"), |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_, _>>()?;
        for (attachment, _, _) in &attachments {
            tx.prepare_cached(r#"DELETE FROM "active_storage_attachments" WHERE "active_storage_attachments"."id" = ?"#)?.execute([attachment])?;
        }
        tx.prepare_cached(r#"DELETE FROM "notes" WHERE "notes"."id" = ?"#)?.execute([note.id])?;
        Ok(attachments.into_iter().map(|(_, blob, key)| (blob, key)).collect())
    })?;
    for (blob, key) in blobs {
        purge_blob(state, blob, &key)?;
    }
    Ok(())
}

/// ActiveStorage::Blob#purge for a blob no other attachment uses: its
/// variant records and row, then the file in the Disk service's
/// `xx/yy/key` layout.
pub(crate) fn purge_blob(state: &State, blob: i64, key: &str) -> Result<(), Failure> {
    let still_used = state.db.read(|c| {
        c.prepare_cached(r#"SELECT 1 FROM "active_storage_attachments" WHERE "active_storage_attachments"."blob_id" = ? LIMIT 1"#)?
            .query_row([blob], |_| Ok(()))
            .optional()
    })?;
    if still_used.is_some() {
        return Ok(());
    }
    state.db.write(|tx| -> Result<(), db::rusqlite::Error> {
        tx.prepare_cached(r#"DELETE FROM "active_storage_variant_records" WHERE "active_storage_variant_records"."blob_id" = ?"#)?
            .execute([blob])?;
        tx.prepare_cached(r#"DELETE FROM "active_storage_blobs" WHERE "active_storage_blobs"."id" = ?"#)?.execute([blob])?;
        Ok(())
    })?;
    if key.len() >= 4 {
        let path = state.config.storage.join(&key[0..2]).join(&key[2..4]).join(key);
        // DiskService#delete removes the file only.
        let _ = std::fs::remove_file(&path);
    }
    Ok(())
}

/// A member action that saves with `update!` and answers with the note.
pub fn member(state: &State, ctx: &Context<'_>, user: &UsersRow, note: NotesRow, action: &str) -> Result<Response, Failure> {
    if matches!(action, "toggle_checklist" | "toggle_checklist_item") && !editable(state, &note, user)? {
        return Ok(permission_denied(ctx));
    }
    let line_index = if action == "toggle_checklist_item" { to_i(ctx.params()?.get("line_index"))? } else { 0 };
    let held = member_op(state, note, action, line_index)?;
    respond(state, ctx, 200, &held, None)
}

/// The Note model methods behind the member actions: `restore!`,
/// `archive!`, `unarchive!`, `toggle_pin!`, `toggle_checklist!` and
/// `toggle_checklist_item!(line_index)`.
pub(crate) fn member_op(state: &State, note: NotesRow, action: &str, index: i64) -> Result<Held, Failure> {
    Ok(match action {
        "restore" => {
            let mut draft = Draft::edit(note);
            draft.note.trashed = false;
            draft.note.trashed_at = None;
            draft.wrote("trashed");
            draft.wrote("trashed_at");
            save_bang(state, draft)?
        }
        "archive" => {
            let mut draft = Draft::edit(note);
            draft.note.archived = true;
            draft.note.pinned = false;
            draft.wrote("archived");
            draft.wrote("pinned");
            save_bang(state, draft)?
        }
        "unarchive" => {
            let mut draft = Draft::edit(note);
            draft.note.archived = false;
            draft.wrote("archived");
            save_bang(state, draft)?
        }
        "toggle_pin" => {
            if note.archived && !note.pinned {
                Held::loaded(note)
            } else {
                let mut draft = Draft::edit(note);
                draft.note.pinned = !draft.note.pinned;
                draft.wrote("pinned");
                save_bang(state, draft)?
            }
        }
        "toggle_checklist" => {
            if note.checklist {
                let mut draft = Draft::edit(note);
                draft.note.checklist = false;
                draft.wrote("checklist");
                save_bang(state, draft)?
            } else {
                let mut draft = Draft::edit(note);
                if let Some(body) = draft.note.body.as_deref().filter(|b| !ruby::is_blank(b)) {
                    // convert_body_to_checklist! assigns the body first; the
                    // update! that follows saves both.
                    draft.note.body = Some(note_write::checklist_body(body));
                    draft.wrote("body");
                }
                draft.note.checklist = true;
                draft.wrote("checklist");
                save_bang(state, draft)?
            }
        }
        "toggle_checklist_item" => {
            let toggled = note.checklist && note.body.as_deref().is_some_and(|b| !ruby::is_blank(b)) && {
                let lines: Vec<&str> = note.body.as_deref().unwrap_or("").lines().collect();
                index >= 0 && (index as usize) < lines.len()
            };
            if toggled {
                let mut lines: Vec<String> = note.body.as_deref().unwrap_or("").lines().map(str::to_string).collect();
                lines[index as usize] = note_write::toggle_line(&lines[index as usize]);
                let mut draft = Draft::edit(note);
                draft.note.body = Some(lines.join("\n"));
                draft.wrote("body");
                save_bang(state, draft)?
            } else {
                Held::loaded(note)
            }
        }
        _ => return Err(Failure::NotImplemented),
    })
}

/// `Note#duplicate!(new_owner: current_user)`.
pub fn duplicate(state: &State, ctx: &Context<'_>, user: &UsersRow, note: NotesRow) -> Result<Response, Failure> {
    let held = duplicate_note(state, user, note)?;
    respond(state, ctx, 201, &held, None)
}

pub(crate) fn duplicate_note(state: &State, user: &UsersRow, note: NotesRow) -> Result<Held, Failure> {
    let original_tags = state.db.read(|c| controllers::note_tags(c, note.id))?;
    let mut copy = note.clone();
    copy.id = 0;
    copy.user_id = user.id;
    copy.pinned = false;
    copy.archived = false;
    copy.trashed = false;
    copy.trashed_at = None;
    copy.title = note.title.as_deref().filter(|t| !ruby::is_blank(t)).map(|t| format!("{t} (copy)"));
    let held = save_bang(state, Draft::new(copy))?;
    for tag in &original_tags {
        // `new_note.tags << tag rescue nil`: each in its own transaction.
        let _ = state.db.write(|tx| insert_note_tag(tx, held.note.id, tag.id));
    }
    Ok(held)
}

/// `merge`: the other note's body appended, its tags added, then it is
/// moved to the trash.
pub fn merge(state: &State, ctx: &Context<'_>, user: &UsersRow, note: NotesRow) -> Result<Response, Failure> {
    let params = ctx.params()?;
    let other_id = match params.get("merge_with_id") {
        Some(Param::Str(s)) => ruby::cast_integer(s),
        Some(Param::Int(n)) => Some(ruby::Integer::Small(*n)),
        _ => None,
    };
    let other = match other_id {
        Some(ruby::Integer::Small(id)) => {
            let sql = format!(r#"SELECT "notes".* FROM "notes" WHERE {ACCESSIBLE} AND "notes"."id" = ? LIMIT ?"#);
            state.db.read(|c| c.prepare_cached(&sql)?.query_row((user.id, user.id, id, 1), rows::note).optional())?
        }
        _ => None,
    };
    let Some(other) = other else { return Ok(error_json(ctx, 404, "Note to merge with not found")) };
    let (held, tags) = merge_notes(state, note, other)?;
    respond(state, ctx, 200, &held, Some(tags))
}

/// `merge_with!(other)` then `other.soft_delete!`: each missing tag added
/// in its own transaction, the bodies joined and saved, the other note
/// moved to the trash.
pub(crate) fn merge_notes(state: &State, note: NotesRow, other: NotesRow) -> Result<(Held, Vec<TagsRow>), Failure> {
    let mut tags = state.db.read(|c| controllers::note_tags(c, note.id))?;
    for tag in state.db.read(|c| controllers::note_tags(c, other.id))? {
        if !tags.iter().any(|t| t.id == tag.id) {
            state.db.write(|tx| insert_note_tag(tx, note.id, tag.id))?;
            tags.push(tag);
        }
    }
    let mut draft = Draft::edit(note);
    draft.note.body = Some([draft.note.body.clone(), other.body.clone()].into_iter().flatten().collect::<Vec<_>>().join("\n\n---\n\n"));
    draft.wrote("body");
    let held = save_bang(state, draft)?;
    soft_delete(state, other)?;
    Ok((held, tags))
}

/// Loads the note a member action works on.
pub fn find(state: &State, ctx: &Context<'_>, user: &UsersRow) -> Result<Option<NotesRow>, Failure> {
    controllers::find_note(state, ctx, user)
}
