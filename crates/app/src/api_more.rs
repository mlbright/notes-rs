//! The rest of the API: Api::V1::AuthController, TagsController,
//! SharesController and NoteVersionsController. JSON is built with explicit
//! key orders, as `as_json` writes attributes.

use db::generated::{NotesRow, TagsRow, UsersRow};
use db::rows;
use db::rusqlite::types::Value as Sql;
use db::rusqlite::{Connection, OptionalExtension, params_from_iter};
use rails_compat::ruby;
use serde_json::{Map, Value, json};

use crate::controllers::{ACCESSIBLE, authenticate, error_json, json_time, render_json, unauthorized};
use crate::note_write::now;
use crate::other_html::TagDraft;
use crate::params::{Param, Params};
use crate::state::State;
use crate::web::{Context, Failure, Response};

fn time(t: &db::generated::Timestamp) -> Value {
    Value::String(json_time(t))
}

fn opt(s: &Option<String>) -> Value {
    s.clone().map_or(Value::Null, Value::String)
}

fn render(ctx: &Context<'_>, status: u16, value: &Value) -> Response {
    render_json(ctx, status, rails_compat::json::render_vec(value))
}

/// A tag's attributes in schema order.
fn tag_json(t: &TagsRow) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("id".into(), json!(t.id));
    m.insert("name".into(), json!(t.name));
    m.insert("color".into(), opt(&t.color));
    m.insert("user_id".into(), json!(t.user_id));
    m.insert("created_at".into(), time(&t.created_at));
    m.insert("updated_at".into(), time(&t.updated_at));
    m
}

/// A note's attributes in schema order (`as_json` with no options).
pub(crate) fn plain_note_json(n: &NotesRow) -> Map<String, Value> {
    let Value::Object(mut m) = serde_json::to_value(crate::controllers::note_json(n, &[], &[])).expect("note JSON") else { unreachable!() };
    m.shift_remove("tags");
    m.shift_remove("shared_users");
    m
}

/// `params[key]` as a permitted scalar for `params.permit(...)`.
fn scalar<'a>(params: &'a Params, key: &str) -> Option<&'a Param> {
    params.get(key).filter(|p| !matches!(p, Param::Arr(_) | Param::Hash(_)))
}

fn value_of(p: &Param) -> Option<String> {
    match p {
        Param::Nil => None,
        p => Some(p.to_ruby_s()),
    }
}

fn id_param(params: &Params, key: &str) -> Option<i64> {
    match params.get(key) {
        Some(Param::Str(s)) => match ruby::cast_integer(s) {
            Some(ruby::Integer::Small(n)) => Some(n),
            _ => None,
        },
        Some(Param::Int(n)) => Some(*n),
        _ => None,
    }
}

fn load_tag(c: &Connection, id: i64) -> db::rusqlite::Result<TagsRow> {
    c.query_row(r#"SELECT "tags".* FROM "tags" WHERE "tags"."id" = ?"#, [id], rows::tag)
}

pub fn tags(state: &State, ctx: &Context<'_>, action: &str) -> Result<Response, Failure> {
    let Some(user) = authenticate(state, ctx)? else { return Ok(unauthorized(ctx)) };
    let params = ctx.params()?;
    let tag = if matches!(action, "show" | "update" | "destroy") {
        let found = match id_param(&params, "id") {
            Some(id) => state.db.read(|c| {
                c.prepare_cached(r#"SELECT "tags".* FROM "tags" WHERE "tags"."user_id" = ? AND "tags"."id" = ? LIMIT ?"#)?
                    .query_row((user.id, id, 1), rows::tag)
                    .optional()
            })?,
            None => None,
        };
        match found {
            Some(t) => Some(t),
            None => return Ok(error_json(ctx, 404, "Tag not found")),
        }
    } else {
        None
    };
    match (action, tag) {
        ("index", _) => {
            let tags: Vec<TagsRow> = state.db.read(|c| {
                c.prepare_cached(r#"SELECT "tags".* FROM "tags" WHERE "tags"."user_id" = ? ORDER BY "tags"."name" ASC"#)?
                    .query_map([user.id], rows::tag)?
                    .collect()
            })?;
            Ok(render(ctx, 200, &Value::Array(tags.iter().map(|t| Value::Object(tag_json(t))).collect())))
        }
        ("show", Some(tag)) => {
            let notes: Vec<NotesRow> = state.db.read(|c| {
                c.prepare_cached(r#"SELECT "notes".* FROM "notes" INNER JOIN "note_tags" ON "notes"."id" = "note_tags"."note_id" WHERE "note_tags"."tag_id" = ?"#)?
                    .query_map([tag.id], rows::note)?
                    .collect()
            })?;
            let mut m = tag_json(&tag);
            m.insert("notes".into(), Value::Array(notes.iter().map(|n| Value::Object(plain_note_json(n))).collect()));
            Ok(render(ctx, 200, &Value::Object(m)))
        }
        ("create", _) => {
            let mut draft = TagDraft {
                id: None,
                name: scalar(&params, "name").and_then(value_of),
                color: scalar(&params, "color").and_then(value_of),
                errors: vec![],
                name_error: false,
                color_error: false,
            };
            state.db.read(|c| draft.validate_tag(c, user.id))?;
            if !draft.errors.is_empty() {
                return Ok(render(ctx, 422, &json!({ "errors": draft.errors })));
            }
            let stamp = now().to_db();
            let id: i64 = state.db.write(|tx| {
                tx.prepare_cached(
                    r#"INSERT INTO "tags" ("name", "color", "user_id", "created_at", "updated_at") VALUES (?, ?, ?, ?, ?) RETURNING "id""#,
                )?
                .query_row((&draft.name, &draft.color, user.id, &stamp, &stamp), |r| r.get(0))
            })?;
            // A new record keeps schema order.
            let tag = state.db.read(|c| load_tag(c, id))?;
            Ok(render(ctx, 201, &Value::Object(tag_json(&tag))))
        }
        ("update", Some(tag)) => {
            let mut draft = TagDraft {
                id: Some(tag.id),
                name: Some(tag.name.clone()),
                color: tag.color.clone(),
                errors: vec![],
                name_error: false,
                color_error: false,
            };
            let mut assigned: Vec<&str> = Vec::new();
            if let Some(p) = scalar(&params, "name") {
                draft.name = value_of(p);
                assigned.push("name");
            }
            if let Some(p) = scalar(&params, "color") {
                draft.color = value_of(p);
                assigned.push("color");
            }
            // Active Model lists attributes in the order they were first
            // touched: user_id (the association's find), the assigned ones,
            // name (normalize_name), id (the uniqueness check), color (its
            // format check), then the rest.
            let given = assigned.clone();
            let mut order: Vec<&str> = vec!["user_id"];
            order.extend(given.iter().copied());
            if !given.contains(&"name") {
                order.push("name");
            }
            order.push("id");
            if !given.contains(&"color") {
                order.push("color");
            }
            state.db.read(|c| draft.validate_tag(c, user.id))?;
            if !draft.errors.is_empty() {
                return Ok(render(ctx, 422, &json!({ "errors": draft.errors })));
            }
            let mut sets = Vec::new();
            let mut binds: Vec<Sql> = Vec::new();
            if draft.name.as_deref() != Some(tag.name.as_str()) {
                sets.push(r#""name" = ?"#);
                binds.push(draft.name.clone().map_or(Sql::Null, Sql::Text));
            }
            if draft.color != tag.color {
                sets.push(r#""color" = ?"#);
                binds.push(draft.color.clone().map_or(Sql::Null, Sql::Text));
            }
            if !sets.is_empty() {
                sets.push(r#""updated_at" = ?"#);
                binds.push(Sql::Text(now().to_db()));
                binds.push(Sql::Integer(tag.id));
                let sql = format!(r#"UPDATE "tags" SET {} WHERE "tags"."id" = ?"#, sets.join(", "));
                state.db.write(|tx| tx.prepare_cached(&sql)?.execute(params_from_iter(binds.iter())))?;
            }
            let fresh = state.db.read(|c| load_tag(c, tag.id))?;
            Ok(render(ctx, 200, &Value::Object(ordered(tag_json(&fresh), &order))))
        }
        ("destroy", Some(tag)) => {
            state.db.write(|tx| crate::other_html::destroy_tag_rows(tx, tag.id))?;
            Ok(render(ctx, 200, &json!({ "message": "Tag deleted" })))
        }
        _ => Err(Failure::NotFound),
    }
}

/// Attributes listed first in `first`, the rest after in their order.
fn ordered(map: Map<String, Value>, first: &[&str]) -> Map<String, Value> {
    let mut out = Map::new();
    for k in first {
        if let Some(v) = map.get(*k) {
            out.insert((*k).to_string(), v.clone());
        }
    }
    for (k, v) in map {
        if !out.contains_key(&k) {
            out.insert(k, v);
        }
    }
    out
}

fn find_accessible(state: &State, user: &UsersRow, params: &Params, key: &str) -> Result<Option<NotesRow>, Failure> {
    let Some(id) = id_param(params, key) else { return Ok(None) };
    let sql = format!(r#"SELECT "notes".* FROM "notes" WHERE {ACCESSIBLE} AND "notes"."id" = ? LIMIT ?"#);
    Ok(state.db.read(|c| c.prepare_cached(&sql)?.query_row((user.id, user.id, id, 1), rows::note).optional())?)
}

struct ShareRow {
    id: i64,
    note_id: i64,
    user_id: i64,
    permission: i64,
    created_at: db::generated::Timestamp,
    updated_at: db::generated::Timestamp,
}

fn share_row(r: &db::rusqlite::Row<'_>) -> db::rusqlite::Result<ShareRow> {
    Ok(ShareRow {
        id: r.get("id")?,
        note_id: r.get("note_id")?,
        user_id: r.get("user_id")?,
        permission: r.get("permission")?,
        created_at: db::generated::Timestamp(r.get("created_at")?),
        updated_at: db::generated::Timestamp(r.get("updated_at")?),
    })
}

fn share_json(s: &ShareRow, user: &UsersRow, first: &[&str]) -> Value {
    let mut m = Map::new();
    m.insert("id".into(), json!(s.id));
    m.insert("note_id".into(), json!(s.note_id));
    m.insert("user_id".into(), json!(s.user_id));
    m.insert("permission".into(), json!(if s.permission == 0 { "read_write" } else { "" }));
    m.insert("created_at".into(), time(&s.created_at));
    m.insert("updated_at".into(), time(&s.updated_at));
    let mut m = ordered(m, first);
    m.insert("user".into(), json!({ "id": user.id, "name": user.name, "email": user.email }));
    Value::Object(m)
}

pub fn shares(state: &State, ctx: &Context<'_>, action: &str) -> Result<Response, Failure> {
    let Some(user) = authenticate(state, ctx)? else { return Ok(unauthorized(ctx)) };
    let params = ctx.params()?;
    let Some(note) = find_accessible(state, &user, &params, "note_id")? else { return Ok(error_json(ctx, 404, "Note not found")) };
    match action {
        "index" => {
            let shares: Vec<ShareRow> = state.db.read(|c| {
                c.prepare_cached(r#"SELECT "shares".* FROM "shares" WHERE "shares"."note_id" = ?"#)?
                    .query_map([note.id], share_row)?
                    .collect()
            })?;
            let mut ids: Vec<i64> = Vec::new();
            for s in &shares {
                if !ids.contains(&s.user_id) {
                    ids.push(s.user_id);
                }
            }
            let users: Vec<UsersRow> = if ids.is_empty() {
                vec![]
            } else {
                let sql = format!(
                    r#"SELECT "users".* FROM "users" WHERE {}"#,
                    if ids.len() == 1 { r#""users"."id" = ?"#.to_string() } else { db::in_list(r#""users"."id""#, ids.len()) }
                );
                state.db.read(|c| c.prepare_cached(&sql)?.query_map(params_from_iter(ids.iter()), rows::user)?.collect())?
            };
            let list: Vec<Value> =
                shares.iter().filter_map(|s| users.iter().find(|u| u.id == s.user_id).map(|u| share_json(s, u, &[]))).collect();
            Ok(render(ctx, 200, &Value::Array(list)))
        }
        "create" => {
            if note.user_id != user.id {
                return Ok(error_json(ctx, 403, "Only the owner can share this note"));
            }
            let target = match params.get("email") {
                Some(Param::Str(e)) => state.db.read(|c| {
                    c.prepare_cached(r#"SELECT "users".* FROM "users" WHERE "users"."email" = ? LIMIT ?"#)?
                        .query_row((e, 1), rows::user)
                        .optional()
                })?,
                None | Some(Param::Nil) => state.db.read(|c| {
                    c.prepare_cached(r#"SELECT "users".* FROM "users" WHERE "users"."email" IS NULL LIMIT ?"#)?
                        .query_row([1], rows::user)
                        .optional()
                })?,
                _ => None,
            };
            let Some(target) = target else { return Ok(error_json(ctx, 404, "User not found")) };
            let mut errors = Vec::new();
            let taken = state.db.read(|c| {
                c.prepare_cached(r#"SELECT 1 AS one FROM "shares" WHERE "shares"."user_id" = ? AND "shares"."note_id" = ? LIMIT ?"#)?
                    .query_row((target.id, note.id, 1), |_| Ok(()))
                    .optional()
            })?;
            if taken.is_some() {
                errors.push("User already has access to this note".to_string());
            }
            if target.id == note.user_id {
                errors.push("User cannot share a note with its owner".to_string());
            }
            if !errors.is_empty() {
                return Ok(render(ctx, 422, &json!({ "errors": errors })));
            }
            let stamp = now().to_db();
            let id: i64 = state.db.write(|tx| {
                tx.prepare_cached(r#"INSERT INTO "shares" ("note_id", "user_id", "permission", "created_at", "updated_at") VALUES (?, ?, ?, ?, ?) RETURNING "id""#)?
                    .query_row((note.id, target.id, 0, &stamp, &stamp), |r| r.get(0))
            })?;
            let share = state.db.read(|c| c.query_row(r#"SELECT * FROM "shares" WHERE "id" = ?"#, [id], share_row))?;
            // A new record keeps schema order.
            Ok(render(ctx, 201, &share_json(&share, &target, &[])))
        }
        "destroy" => {
            if note.user_id != user.id {
                return Ok(error_json(ctx, 403, "Only the owner can manage sharing"));
            }
            let share = match id_param(&params, "id") {
                Some(id) => state.db.read(|c| {
                    c.prepare_cached(r#"SELECT "shares".* FROM "shares" WHERE "shares"."note_id" = ? AND "shares"."id" = ? LIMIT ?"#)?
                        .query_row((note.id, id, 1), share_row)
                        .optional()
                })?,
                None => None,
            };
            let Some(share) = share else { return Ok(error_json(ctx, 404, "Share not found")) };
            state.db.write(|tx| tx.prepare_cached(r#"DELETE FROM "shares" WHERE "shares"."id" = ?"#)?.execute([share.id]))?;
            Ok(render(ctx, 200, &json!({ "message": "Share revoked" })))
        }
        _ => Err(Failure::NotFound),
    }
}

fn version_json(r: &db::rusqlite::Row<'_>) -> db::rusqlite::Result<Map<String, Value>> {
    let mut m = Map::new();
    m.insert("id".into(), json!(r.get::<_, i64>("id")?));
    m.insert("note_id".into(), json!(r.get::<_, i64>("note_id")?));
    m.insert("title".into(), opt(&r.get("title")?));
    m.insert("body".into(), opt(&r.get("body")?));
    m.insert("version_number".into(), json!(r.get::<_, i64>("version_number")?));
    m.insert("metadata".into(), opt(&r.get("metadata")?));
    m.insert("created_at".into(), time(&db::generated::Timestamp(r.get("created_at")?)));
    m.insert("updated_at".into(), time(&db::generated::Timestamp(r.get("updated_at")?)));
    Ok(m)
}

pub fn versions(state: &State, ctx: &Context<'_>, action: &str) -> Result<Response, Failure> {
    let Some(user) = authenticate(state, ctx)? else { return Ok(unauthorized(ctx)) };
    let params = ctx.params()?;
    let Some(note) = find_accessible(state, &user, &params, "note_id")? else { return Ok(error_json(ctx, 404, "Note not found")) };
    let find = |id: Option<i64>| -> Result<Option<Map<String, Value>>, Failure> {
        let Some(id) = id else { return Ok(None) };
        Ok(state.db.read(|c| {
            c.prepare_cached(
                r#"SELECT "note_versions".* FROM "note_versions" WHERE "note_versions"."note_id" = ? AND "note_versions"."id" = ? LIMIT ?"#,
            )?
            .query_row((note.id, id, 1), version_json)
            .optional()
        })?)
    };
    match action {
        "index" => {
            let list: Vec<Map<String, Value>> = state.db.read(|c| {
                c.prepare_cached(r#"SELECT "note_versions".* FROM "note_versions" WHERE "note_versions"."note_id" = ? ORDER BY "note_versions"."version_number" DESC"#)?
                    .query_map([note.id], version_json)?
                    .collect()
            })?;
            Ok(render(ctx, 200, &Value::Array(list.into_iter().map(Value::Object).collect())))
        }
        "show" => {
            let Some(mut v) = find(id_param(&params, "id"))? else { return Ok(error_json(ctx, 404, "Version not found")) };
            let diff = json!({
                "title": { "was": v["title"].clone(), "now": note.title.clone() },
                "body": { "was": v["body"].clone(), "now": note.body.clone() },
            });
            v.insert("diff_from_current".into(), diff);
            Ok(render(ctx, 200, &Value::Object(v)))
        }
        "restore" => {
            let Some(v) = find(id_param(&params, "id"))? else { return Ok(error_json(ctx, 404, "Version not found")) };
            let mut draft = crate::note_write::Draft::edit(note);
            draft.note.title = v["title"].as_str().map(str::to_string);
            draft.note.body = v["body"].as_str().map(str::to_string);
            draft.wrote("title");
            draft.wrote("body");
            let held = crate::api_write::save_bang(state, draft)?;
            let tags = state.db.read(|c| crate::controllers::note_tags(c, held.note.id))?;
            let json = crate::controllers::note_json(&held.note, &tags, &[]);
            let mut value = match &held.key_order {
                Some(order) => crate::api_write::reorder(&json, order),
                None => serde_json::to_value(&json).expect("note JSON"),
            };
            if let Value::Object(m) = &mut value {
                m.shift_remove("shared_users");
            }
            Ok(render(ctx, 200, &value))
        }
        _ => Err(Failure::NotFound),
    }
}

/// `SecureRandom.hex(32)`.
fn new_token() -> String {
    let mut bytes = [0_u8; 32];
    crate::session::random_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn auth(state: &State, ctx: &Context<'_>, action: &str) -> Result<Response, Failure> {
    let params = ctx.params()?;
    let expires = rails_compat::time::Timestamp { seconds: now().seconds + 30 * 86_400, nanos: now().nanos };
    match action {
        "create_token" => {
            let present = params.get("password").is_some_and(|p| !p.is_blank());
            let user =
                if present { crate::accounts::authenticate_by_password(state, params.get("email"), params.get("password"))? } else { None };
            let Some(user) = user else { return Ok(error_json(ctx, 401, "Invalid credentials")) };
            let stamp = now();
            let expires = rails_compat::time::Timestamp { seconds: stamp.seconds + 30 * 86_400, nanos: stamp.nanos };
            // The user's API Token is shared by every program acting for them
            // (ADR 0007): while it is valid, signing in returns it, renewed as
            // refresh renews it; a new one is issued only once it has expired.
            // Read and written in one transaction, so two sign-ins at once
            // agree on the token.
            let token = state.db.write(|tx| {
                let current: Option<UsersRow> = tx
                    .prepare_cached(r#"SELECT "users".* FROM "users" WHERE "users"."id" = ? LIMIT ?"#)?
                    .query_row((user.id, 1), rows::user)
                    .optional()?;
                let token = current
                    .filter(|u| u.token_expires_at.as_ref().and_then(|t| t.instant()).is_some_and(|expires| expires >= stamp))
                    .and_then(|u| u.api_token)
                    .filter(|t| !ruby::is_blank(t))
                    .unwrap_or_else(new_token);
                tx.prepare_cached(
                    r#"UPDATE "users" SET "api_token" = ?, "token_expires_at" = ?, "updated_at" = ? WHERE "users"."id" = ?"#,
                )?
                .execute((&token, expires.to_db(), stamp.to_db(), user.id))?;
                Ok::<_, db::rusqlite::Error>(token)
            })?;
            Ok(render(ctx, 200, &json!({ "token": token, "expires_at": expires.to_json_string() })))
        }
        "refresh_token" => {
            let Some(user) = authenticate(state, ctx)? else { return Ok(error_json(ctx, 401, "Invalid token")) };
            let stamp = now();
            let expires = rails_compat::time::Timestamp { seconds: stamp.seconds + 30 * 86_400, nanos: stamp.nanos };
            state.db.write(|tx| {
                tx.prepare_cached(r#"UPDATE "users" SET "token_expires_at" = ?, "updated_at" = ? WHERE "users"."id" = ?"#)?.execute((
                    expires.to_db(),
                    stamp.to_db(),
                    user.id,
                ))
            })?;
            Ok(render(ctx, 200, &json!({ "token": user.api_token, "expires_at": expires.to_json_string() })))
        }
        _ => {
            let _ = expires;
            Err(Failure::NotFound)
        }
    }
}
