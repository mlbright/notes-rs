//! AttachmentsController and Api::V1::AttachmentsController: listing,
//! attaching and removing a note's attachments (see uploads.rs for the
//! Active Storage writes).

use db::generated::{NotesRow, UsersRow};
use db::rows;
use db::rusqlite::OptionalExtension;
use serde_json::{Map, Value, json};

use crate::controllers::{ACCESSIBLE, authenticate, error_json, json_time, render_json, unauthorized};
use crate::html::{Action, Controller, Halt, finish};
use crate::params::{Param, Params};
use crate::state::State;
use crate::uploads::{self, Files};
use crate::web::{Context, Failure, Response};

/// `params[key]` as Active Record's `find` casts an id.
fn id_param(params: &Params, key: &str) -> Option<i64> {
    match params.get(key) {
        Some(Param::Str(s)) => match rails_compat::ruby::cast_integer(s) {
            Some(rails_compat::ruby::Integer::Small(n)) => Some(n),
            _ => None,
        },
        Some(Param::Int(n)) => Some(*n),
        _ => None,
    }
}

/// `current_user.accessible_notes.find(params[key])`, None when not found.
fn find_accessible(state: &State, user: &UsersRow, params: &Params, key: &str) -> Result<Option<NotesRow>, Failure> {
    let Some(id) = id_param(params, key) else { return Ok(None) };
    let sql = format!(r#"SELECT "notes".* FROM "notes" WHERE {ACCESSIBLE} AND "notes"."id" = ? LIMIT ?"#);
    Ok(state.db.read(|c| c.prepare_cached(&sql)?.query_row((user.id, user.id, id, 1), rows::note).optional())?)
}

fn editable(state: &State, note: &NotesRow, user: &UsersRow) -> Result<bool, Failure> {
    Ok(state.db.read(|c| crate::notes_html::editable(c, note, user))?)
}

/// AttachmentsController#create and #destroy.
pub fn html(state: &State, ctx: &Context<'_>, action: &str) -> Result<Response, Failure> {
    let mut c = Controller::new(state, ctx);
    finish((|| -> Action {
        c.before_actions(true)?;
        c.require_login()?;
        let user = c.current_user()?.cloned().ok_or(Failure::Internal)?;
        let params = ctx.params().map_err(Failure::from)?;
        let Some(note) = find_accessible(state, &user, &params, "note_id")? else { return Err(Halt::Failure(Failure::NotFound)) };
        let back = format!("/notes/{}", note.id);
        match action {
            "create" => {
                if !editable(state, &note, &user)? {
                    return c.redirect_to(&back, Some(("alert", "You don't have permission to add attachments.")));
                }
                match uploads::files(state, params.get("files"))? {
                    Files::Blank => c.redirect_to(&back, Some(("alert", "No files selected."))),
                    Files::Oversized => c.redirect_to(&back, Some(("alert", "Files must be under 25 MB each."))),
                    Files::Attach { count, attachables } => {
                        uploads::attach(state, &note, attachables)?;
                        c.redirect_to(&back, Some(("notice", &format!("{count} file(s) attached."))))
                    }
                }
            }
            "destroy" => {
                if !editable(state, &note, &user)? {
                    return c.redirect_to(&back, Some(("alert", "You don't have permission to remove attachments.")));
                }
                let found = match id_param(&params, "id") {
                    Some(id) => uploads::find_attachment(state, &note, id)?,
                    None => None,
                };
                let Some((attachment, blob)) = found else { return Err(Halt::Failure(Failure::NotFound)) };
                uploads::purge(state, &note, attachment, &blob)?;
                c.redirect_to(&back, Some(("notice", "Attachment removed.")))
            }
            _ => Err(Halt::Failure(Failure::NotImplemented)),
        }
    })())
}

fn render(ctx: &Context<'_>, status: u16, value: &Value) -> Response {
    render_json(ctx, status, rails_compat::json::render_vec(value))
}

fn message(ctx: &Context<'_>, status: u16, text: &str) -> Response {
    render(ctx, status, &json!({ "message": text }))
}

/// Api::V1::AttachmentsController#index, #create and #destroy.
pub fn api(state: &State, ctx: &Context<'_>, action: &str) -> Result<Response, Failure> {
    let Some(user) = authenticate(state, ctx)? else { return Ok(unauthorized(ctx)) };
    let params = ctx.params()?;
    let Some(note) = find_accessible(state, &user, &params, "note_id")? else { return Ok(error_json(ctx, 404, "Note not found")) };
    match action {
        "index" => {
            let attachments: Vec<(i64, db::generated::Timestamp, i64)> = state.db.read(|c| {
                c.prepare_cached(
                    r#"SELECT "active_storage_attachments"."id", "active_storage_attachments"."created_at", "active_storage_attachments"."blob_id" FROM "active_storage_attachments" WHERE "active_storage_attachments"."record_id" = ? AND "active_storage_attachments"."record_type" = ? AND "active_storage_attachments"."name" = ?"#,
                )?
                .query_map((note.id, "Note", "attachments"), |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect()
            })?;
            let mut list = Vec::with_capacity(attachments.len());
            for (id, created_at, blob) in attachments {
                let row: Option<(uploads::Blob, i64)> = state.db.read(|c| {
                    c.prepare_cached(
                        r#"SELECT "active_storage_blobs".* FROM "active_storage_blobs" WHERE "active_storage_blobs"."id" = ? LIMIT ?"#,
                    )?
                    .query_row((blob, 1), |r| Ok((uploads::blob_row(r)?, r.get("byte_size")?)))
                    .optional()
                })?;
                // A missing blob is nil, and nil.filename raises.
                let Some((blob, byte_size)) = row else { return Err(Failure::Internal) };
                let mut m = Map::new();
                m.insert("id".into(), json!(id));
                m.insert("filename".into(), json!(blob.sanitized_filename()));
                m.insert("content_type".into(), blob.content_type.clone().map_or(Value::Null, Value::String));
                m.insert("byte_size".into(), json!(byte_size));
                m.insert("created_at".into(), json!(json_time(&created_at)));
                list.push(Value::Object(m));
            }
            Ok(render(ctx, 200, &Value::Array(list)))
        }
        "create" => {
            if !editable(state, &note, &user)? {
                return Ok(error_json(ctx, 403, "Permission denied"));
            }
            match uploads::files(state, params.get("files"))? {
                Files::Blank => Ok(error_json(ctx, 400, "No files provided")),
                Files::Oversized => Ok(error_json(ctx, 422, "Files must be under 25 MB each")),
                Files::Attach { count, attachables } => {
                    uploads::attach(state, &note, attachables)?;
                    Ok(message(ctx, 201, &format!("{count} file(s) attached")))
                }
            }
        }
        "destroy" => {
            if !editable(state, &note, &user)? {
                return Ok(error_json(ctx, 403, "Permission denied"));
            }
            let found = match id_param(&params, "id") {
                Some(id) => uploads::find_attachment(state, &note, id)?,
                None => None,
            };
            let Some((attachment, blob)) = found else { return Ok(error_json(ctx, 404, "Attachment not found")) };
            uploads::purge(state, &note, attachment, &blob)?;
            Ok(message(ctx, 200, "Attachment removed"))
        }
        _ => Err(Failure::NotImplemented),
    }
}
