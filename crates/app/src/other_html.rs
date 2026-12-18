//! The smaller HTML controllers: TagsController, SharesController,
//! NoteVersionsController, AdminController, PasswordsController,
//! SessionTimeoutsController and ApiDocsController.

use db::generated::{NotesRow, TagsRow, UsersRow};
use db::rows;
use db::rusqlite::types::Value;
use db::rusqlite::{Connection, OptionalExtension, Transaction, params_from_iter};
use rails_compat::ruby;
use rails_compat::time::Timestamp;

use crate::html::{Action, Controller, Halt, finish};
use crate::mime;
use crate::note_write::now;
use crate::notes_html::{ago, present};
use crate::params::{Param, Params};
use crate::state::State;
use crate::views;
use crate::web::{Context, Failure, Response};

/// `Array#to_sentence`.
pub fn to_sentence(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [a, b] => format!("{a} and {b}"),
        [rest @ .., last] => format!("{}, and {last}", rest.join(", ")),
    }
}

fn param_str(params: &Params, key: &str) -> Option<String> {
    match params.get(key) {
        None | Some(Param::Nil) => None,
        Some(p) => Some(p.to_ruby_s()),
    }
}

/// `params.require(key)` as a Hash; ParameterMissing (400) when absent or
/// blank, NoMethodError (500) for `.permit` on anything else.
fn require_hash(params: &Params, key: &str) -> Result<Params, Halt> {
    match params.get(key) {
        Some(Param::Hash(pairs)) if !pairs.is_empty() => Ok(Params(pairs.clone())),
        None | Some(Param::Nil) | Some(Param::Hash(_)) => Err(Failure::BadRequest.into()),
        Some(Param::Str(s)) if ruby::is_blank(s) => Err(Failure::BadRequest.into()),
        Some(Param::Arr(a)) if a.is_empty() => Err(Failure::BadRequest.into()),
        Some(_) => Err(Failure::Internal.into()),
    }
}

/// A permitted scalar: present and not an Array or Hash.
fn scalar<'a>(params: &'a Params, key: &str) -> Option<&'a Param> {
    params.get(key).filter(|p| !matches!(p, Param::Arr(_) | Param::Hash(_)))
}

fn exists(c: &Connection, sql: &str, binds: &[Value]) -> db::rusqlite::Result<bool> {
    Ok(c.prepare_cached(sql)?.query_row(params_from_iter(binds.iter()), |_| Ok(())).optional()?.is_some())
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

// --- Tags -----------------------------------------------------------------

/// A tag in the list, with `tag.notes.count`.
pub struct TagItem {
    pub id: i64,
    pub name: String,
    pub color: String,
    pub notes: i64,
}

fn tag_notes_count(c: &Connection, tag_id: i64) -> db::rusqlite::Result<i64> {
    c.prepare_cached(
        r#"SELECT COUNT(*) FROM "notes" INNER JOIN "note_tags" ON "notes"."id" = "note_tags"."note_id" WHERE "note_tags"."tag_id" = ?"#,
    )?
    .query_row([tag_id], |r| r.get(0))
}

fn tag_item(c: &Connection, tag: &TagsRow) -> db::rusqlite::Result<TagItem> {
    Ok(TagItem { id: tag.id, name: tag.name.clone(), color: tag.color.clone().unwrap_or_default(), notes: tag_notes_count(c, tag.id)? })
}

/// A tag being written: its attributes and validation.
pub struct TagDraft {
    pub id: Option<i64>,
    pub name: Option<String>,
    pub color: Option<String>,
    pub errors: Vec<String>,
    /// Which attributes have errors, for field_with_errors.
    pub name_error: bool,
    pub color_error: bool,
}

impl TagDraft {
    pub fn validate_tag(&mut self, c: &Connection, user_id: i64) -> db::rusqlite::Result<()> {
        // before_validation :normalize_name
        self.name = self.name.as_deref().map(|n| ruby::downcase(ruby::strip(n)));
        if self.name.as_deref().is_none_or(ruby::is_blank) {
            self.errors.push("Name can't be blank".into());
            self.name_error = true;
        }
        let (sql, mut binds) = match &self.name {
            Some(n) => (
                r#"SELECT 1 AS one FROM "tags" WHERE "tags"."name" = ? AND "tags"."user_id" = ?"#.to_string(),
                vec![Value::Text(n.clone()), Value::Integer(user_id)],
            ),
            None => (
                r#"SELECT 1 AS one FROM "tags" WHERE "tags"."name" IS NULL AND "tags"."user_id" = ?"#.to_string(),
                vec![Value::Integer(user_id)],
            ),
        };
        let sql = match self.id {
            Some(id) => {
                binds.push(Value::Integer(id));
                format!(r#"{sql} AND "tags"."id" != ? LIMIT ?"#)
            }
            None => format!("{sql} LIMIT ?"),
        };
        binds.push(Value::Integer(1));
        if exists(c, &sql, &binds)? {
            self.errors.push("Name has already been taken".into());
            self.name_error = true;
        }
        if let Some(color) = self.color.as_deref().filter(|c| !ruby::is_blank(c)) {
            let b = color.as_bytes();
            let valid = b.len() == 7 && b[0] == b'#' && b[1..].iter().all(u8::is_ascii_hexdigit);
            if !valid {
                self.errors.push("Color is invalid".into());
                self.color_error = true;
            }
        }
        Ok(())
    }
}

fn find_tag(state: &State, user: &UsersRow, params: &Params) -> Result<TagsRow, Halt> {
    let Some(id) = id_param(params, "id") else { return Err(Failure::NotFound.into()) };
    state
        .db
        .read(|c| {
            c.prepare_cached(r#"SELECT "tags".* FROM "tags" WHERE "tags"."user_id" = ? AND "tags"."id" = ? LIMIT ?"#)?
                .query_row((user.id, id, 1), rows::tag)
                .optional()
        })?
        .ok_or(Halt::Failure(Failure::NotFound))
}

fn user_tags_ordered(c: &Connection, user: &UsersRow) -> db::rusqlite::Result<Vec<TagsRow>> {
    c.prepare_cached(r#"SELECT "tags".* FROM "tags" WHERE "tags"."user_id" = ? ORDER BY "tags"."name" ASC"#)?
        .query_map([user.id], rows::tag)?
        .collect()
}

/// `tag.destroy!`: its note_tags one by one (dependent: :destroy), then it.
pub(crate) fn destroy_tag_rows(tx: &Transaction<'_>, tag_id: i64) -> db::rusqlite::Result<()> {
    let joins: Vec<i64> = tx
        .prepare_cached(r#"SELECT "note_tags".* FROM "note_tags" WHERE "note_tags"."tag_id" = ?"#)?
        .query_map([tag_id], |r| r.get("id"))?
        .collect::<Result<_, _>>()?;
    for id in joins {
        tx.prepare_cached(r#"DELETE FROM "note_tags" WHERE "note_tags"."id" = ?"#)?.execute([id])?;
    }
    tx.prepare_cached(r#"DELETE FROM "tags" WHERE "tags"."id" = ?"#)?.execute([tag_id])?;
    Ok(())
}

fn stream_response(c: &Controller<'_>, body: String) -> Response {
    let mut response = Response::new(200, "text/vnd.turbo-stream.html; charset=utf-8", body.into_bytes());
    c.headers(&mut response);
    response
}

pub fn tags(state: &State, ctx: &Context<'_>, action: &str) -> Result<Response, Failure> {
    let mut c = Controller::new(state, ctx);
    finish((|| -> Action {
        c.before_actions(true)?;
        c.require_login()?;
        let user = c.current_user()?.cloned().ok_or(Failure::Internal)?;
        let params = ctx.params().map_err(Failure::from)?;
        let tag = if matches!(action, "edit" | "update" | "destroy") { Some(find_tag(state, &user, &params)?) } else { None };
        match (action, tag) {
            ("index", _) => {
                let items =
                    state.db.read(|db| user_tags_ordered(db, &user)?.iter().map(|t| tag_item(db, t)).collect::<Result<Vec<_>, _>>())?;
                c.render(false, |view| views::tags_index(view, &items))
            }
            ("create", _) => {
                let tp = require_hash(&params, "tag")?;
                let mut draft = TagDraft {
                    id: None,
                    name: param_str(&tp, "name").filter(|_| scalar(&tp, "name").is_some()),
                    color: param_str(&tp, "color").filter(|_| scalar(&tp, "color").is_some()),
                    errors: vec![],
                    name_error: false,
                    color_error: false,
                };
                state.db.read(|db| draft.validate_tag(db, user.id))?;
                let formats = mime::request_formats(ctx).map_err(|_| Halt::Failure(Failure::NotAcceptable))?;
                let format = mime::negotiate(&formats, &["html", "turbo_stream"]);
                if draft.errors.is_empty() {
                    let stamp = now().to_db();
                    let id: i64 = state.db.write(|tx| {
                        tx.prepare_cached(r#"INSERT INTO "tags" ("name", "color", "user_id", "created_at", "updated_at") VALUES (?, ?, ?, ?, ?) RETURNING "id""#)?
                            .query_row((&draft.name, &draft.color, user.id, &stamp, &stamp), |r| r.get(0))
                    })?;
                    match format {
                        Some("html") => crate::notes_html::redirect_back_with(&c, "/tags", Some(("notice", "Tag created."))),
                        Some(_) => {
                            let item = TagItem {
                                id,
                                name: draft.name.clone().unwrap_or_default(),
                                color: draft.color.clone().unwrap_or_default(),
                                notes: state.db.read(|db| tag_notes_count(db, id))?,
                            };
                            let view = c.view()?;
                            Ok(stream_response(&c, views::tags_create_stream(&view, &item)?))
                        }
                        None => Err(Failure::NotAcceptable.into()),
                    }
                } else {
                    match format {
                        Some("html") => crate::notes_html::redirect_back_with(&c, "/tags", Some(("alert", &draft.errors.join(", ")))),
                        Some(_) => {
                            let view = c.view()?;
                            let form = views::tag_form(&view, &draft)?;
                            Ok(stream_response(
                                &c,
                                format!("<turbo-stream action=\"replace\" target=\"tag_form\"><template>{form}</template></turbo-stream>"),
                            ))
                        }
                        None => Err(Failure::NotAcceptable.into()),
                    }
                }
            }
            ("edit", Some(tag)) => {
                let draft = TagDraft {
                    id: Some(tag.id),
                    name: Some(tag.name.clone()),
                    color: tag.color.clone(),
                    errors: vec![],
                    name_error: false,
                    color_error: false,
                };
                c.render(false, |view| views::tag_edit(view, &draft, 200))
            }
            ("update", Some(tag)) => {
                let tp = require_hash(&params, "tag")?;
                let mut draft = TagDraft {
                    id: Some(tag.id),
                    name: Some(tag.name.clone()),
                    color: tag.color.clone(),
                    errors: vec![],
                    name_error: false,
                    color_error: false,
                };
                if let Some(p) = scalar(&tp, "name") {
                    draft.name = match p {
                        Param::Nil => None,
                        p => Some(p.to_ruby_s()),
                    };
                }
                if let Some(p) = scalar(&tp, "color") {
                    draft.color = match p {
                        Param::Nil => None,
                        p => Some(p.to_ruby_s()),
                    };
                }
                state.db.read(|db| draft.validate_tag(db, user.id))?;
                if !draft.errors.is_empty() {
                    return c.render(true, |view| views::tag_edit(view, &draft, 422));
                }
                let mut sets = Vec::new();
                let mut binds = Vec::new();
                if draft.name.as_deref() != Some(tag.name.as_str()) {
                    sets.push(r#""name" = ?"#);
                    binds.push(draft.name.clone().map_or(Value::Null, Value::Text));
                }
                if draft.color != tag.color {
                    sets.push(r#""color" = ?"#);
                    binds.push(draft.color.clone().map_or(Value::Null, Value::Text));
                }
                if !sets.is_empty() {
                    sets.push(r#""updated_at" = ?"#);
                    binds.push(Value::Text(now().to_db()));
                    binds.push(Value::Integer(tag.id));
                    let sql = format!(r#"UPDATE "tags" SET {} WHERE "tags"."id" = ?"#, sets.join(", "));
                    state.db.write(|tx| tx.prepare_cached(&sql)?.execute(params_from_iter(binds.iter())))?;
                }
                c.redirect_to("/tags", Some(("notice", "Tag updated.")))
            }
            ("destroy", Some(tag)) => {
                state.db.write(|tx| destroy_tag_rows(tx, tag.id))?;
                let formats = mime::request_formats(ctx).map_err(|_| Halt::Failure(Failure::NotAcceptable))?;
                match mime::negotiate(&formats, &["html", "turbo_stream"]) {
                    Some("html") => c.redirect_to("/tags", Some(("notice", "Tag deleted."))),
                    Some(_) => {
                        c.view()?;
                        Ok(stream_response(&c, format!("<turbo-stream action=\"remove\" target=\"tag_{}\"></turbo-stream>\n", tag.id)))
                    }
                    None => Err(Failure::NotAcceptable.into()),
                }
            }
            _ => Err(Failure::NotFound.into()),
        }
    })())
}

// --- Shares ---------------------------------------------------------------

pub fn shares(state: &State, ctx: &Context<'_>, action: &str) -> Result<Response, Failure> {
    let mut c = Controller::new(state, ctx);
    finish((|| -> Action {
        c.before_actions(true)?;
        c.require_login()?;
        let user = c.current_user()?.cloned().ok_or(Failure::Internal)?;
        let params = ctx.params().map_err(Failure::from)?;
        // set_note: the user's own notes; not found redirects.
        let note = match id_param(&params, "note_id") {
            Some(id) => state.db.read(|db| {
                db.prepare_cached(r#"SELECT "notes".* FROM "notes" WHERE "notes"."user_id" = ? AND "notes"."id" = ? LIMIT ?"#)?
                    .query_row((user.id, id, 1), rows::note)
                    .optional()
            })?,
            None => None,
        };
        let Some(note) = note else { return c.redirect_to("/notes", Some(("alert", "Note not found."))) };
        let back = format!("/notes/{}", note.id);
        match action {
            "create" => {
                let email = params.get("email");
                let target = match email {
                    Some(Param::Str(e)) => state.db.read(|db| {
                        db.prepare_cached(r#"SELECT "users".* FROM "users" WHERE "users"."email" = ? LIMIT ?"#)?
                            .query_row((e, 1), rows::user)
                            .optional()
                    })?,
                    None | Some(Param::Nil) => state.db.read(|db| {
                        db.prepare_cached(r#"SELECT "users".* FROM "users" WHERE "users"."email" IS NULL LIMIT ?"#)?
                            .query_row([1], rows::user)
                            .optional()
                    })?,
                    _ => None,
                };
                let Some(target) = target else { return c.redirect_to(&back, Some(("alert", "User not found."))) };
                let mut errors = Vec::new();
                if state.db.read(|db| {
                    exists(
                        db,
                        r#"SELECT 1 AS one FROM "shares" WHERE "shares"."user_id" = ? AND "shares"."note_id" = ? LIMIT ?"#,
                        &[Value::Integer(target.id), Value::Integer(note.id), Value::Integer(1)],
                    )
                })? {
                    errors.push("User already has access to this note".to_string());
                }
                if target.id == note.user_id {
                    errors.push("User cannot share a note with its owner".to_string());
                }
                if !errors.is_empty() {
                    return c.redirect_to(&back, Some(("alert", &errors.join(", "))));
                }
                let stamp = now().to_db();
                state.db.write(|tx| {
                    tx.prepare_cached(r#"INSERT INTO "shares" ("note_id", "user_id", "permission", "created_at", "updated_at") VALUES (?, ?, ?, ?, ?) RETURNING "id""#)?
                        .query_row((note.id, target.id, 0, &stamp, &stamp), |r| r.get::<_, i64>(0))
                })?;
                c.redirect_to(&back, Some(("notice", &format!("Note shared with {}.", target.name))))
            }
            "destroy" => {
                let Some(id) = id_param(&params, "id") else { return Err(Failure::NotFound.into()) };
                let share: Option<i64> = state.db.read(|db| {
                    db.prepare_cached(r#"SELECT "shares".* FROM "shares" WHERE "shares"."note_id" = ? AND "shares"."id" = ? LIMIT ?"#)?
                        .query_row((note.id, id, 1), |r| r.get("id"))
                        .optional()
                })?;
                let Some(share) = share else { return Err(Failure::NotFound.into()) };
                state.db.write(|tx| tx.prepare_cached(r#"DELETE FROM "shares" WHERE "shares"."id" = ?"#)?.execute([share]))?;
                c.redirect_to(&back, Some(("notice", "Share revoked.")))
            }
            _ => Err(Failure::NotFound.into()),
        }
    })())
}

// --- Note versions --------------------------------------------------------

pub struct VersionView {
    pub id: i64,
    pub number: i64,
    pub title: Option<String>,
    pub body: Option<String>,
    pub ago: String,
}

fn version_view(r: &db::rusqlite::Row<'_>, now: Timestamp) -> db::rusqlite::Result<VersionView> {
    let created: String = r.get("created_at")?;
    let title: Option<String> = r.get("title")?;
    Ok(VersionView {
        id: r.get("id")?,
        number: r.get("version_number")?,
        title: present(title.as_deref()).map(str::to_string),
        body: r.get("body")?,
        ago: ago(&db::generated::Timestamp(created), now),
    })
}

pub fn note_versions(state: &State, ctx: &Context<'_>, action: &str) -> Result<Response, Failure> {
    let mut c = Controller::new(state, ctx);
    finish((|| -> Action {
        c.before_actions(true)?;
        c.require_login()?;
        let user = c.current_user()?.cloned().ok_or(Failure::Internal)?;
        let params = ctx.params().map_err(Failure::from)?;
        let note: NotesRow = match id_param(&params, "note_id") {
            Some(id) => {
                let sql = format!(r#"SELECT "notes".* FROM "notes" WHERE {} AND "notes"."id" = ? LIMIT ?"#, crate::controllers::ACCESSIBLE);
                state.db.read(|db| db.prepare_cached(&sql)?.query_row((user.id, user.id, id, 1), rows::note).optional())?
            }
            None => None,
        }
        .ok_or(Halt::Failure(Failure::NotFound))?;
        let now = Timestamp::now();
        let version = if matches!(action, "show" | "restore") {
            let Some(id) = id_param(&params, "id") else { return Err(Failure::NotFound.into()) };
            Some(
                state
                    .db
                    .read(|db| {
                        db.prepare_cached(r#"SELECT "note_versions".* FROM "note_versions" WHERE "note_versions"."note_id" = ? AND "note_versions"."id" = ? LIMIT ?"#)?
                            .query_row((note.id, id, 1), |r| version_view(r, now))
                            .optional()
                    })?
                    .ok_or(Halt::Failure(Failure::NotFound))?,
            )
        } else {
            None
        };
        match (action, version) {
            ("index", _) => {
                let versions: Vec<VersionView> = state.db.read(|db| {
                    db.prepare_cached(r#"SELECT "note_versions".* FROM "note_versions" WHERE "note_versions"."note_id" = ? ORDER BY "note_versions"."version_number" DESC"#)?
                        .query_map([note.id], |r| version_view(r, now))?
                        .collect()
                })?;
                c.render(false, |view| views::versions_index(view, note.id, &versions))
            }
            ("show", Some(version)) => {
                let html = markdown::render_markdown(version.body.as_deref().unwrap_or(""));
                c.render(false, |view| views::version_show(view, note.id, &version, &html))
            }
            ("restore", Some(version)) => {
                // `@note.update!(title: @version.title, body: @version.body)`
                let mut draft = crate::note_write::Draft::edit(note.clone());
                let title: Option<String> = state
                    .db
                    .read(|db| db.query_row(r#"SELECT "title" FROM "note_versions" WHERE "id" = ?"#, [version.id], |r| r.get(0)))?;
                draft.note.title = title;
                draft.note.body = version.body.clone();
                draft.wrote("title");
                draft.wrote("body");
                crate::api_write::save_bang(state, draft)?;
                c.redirect_to(&format!("/notes/{}", note.id), Some(("notice", &format!("Note restored to version {}.", version.number))))
            }
            _ => Err(Failure::NotFound.into()),
        }
    })())
}

// --- Admin ------------------------------------------------------------------

pub struct AdminUser {
    pub id: i64,
    pub name: String,
    pub email: String,
    pub role: &'static str,
    pub session_timeout: i64,
    pub notes: i64,
    pub me: bool,
}

pub struct Dashboard {
    pub users: Vec<AdminUser>,
    pub total_notes: String,
    pub total_users: String,
    pub notes_embedded: String,
    pub notes_total: String,
    pub model: &'static str,
    pub model_installed: bool,
    pub last_sweep: Option<String>,
}

fn require_admin(c: &mut Controller<'_>) -> Result<UsersRow, Halt> {
    c.require_login()?;
    let user = c.current_user()?.cloned().ok_or(Failure::Internal)?;
    if user.role == 1 {
        return Ok(user);
    }
    let formats = mime::request_formats(c.ctx).map_err(|_| Halt::Failure(Failure::NotAcceptable))?;
    match mime::negotiate(&formats, &["html", "json"]) {
        Some("html") => Err(Halt::Response(c.redirect_to("/", Some(("alert", "Access denied.")))?)),
        Some(_) => Err(Halt::Response(c.json(403, br#"{"error":"Forbidden"}"#.to_vec()))),
        None => Err(Failure::NotAcceptable.into()),
    }
}

/// `@user.destroy!`: notes, tags and shares (dependent: :destroy, in
/// declaration order), then the user.
fn destroy_user(state: &State, user_id: i64) -> Result<(), Halt> {
    let notes: Vec<NotesRow> = state.db.read(|db| {
        db.prepare_cached(r#"SELECT "notes".* FROM "notes" WHERE "notes"."user_id" = ?"#)?.query_map([user_id], rows::note)?.collect()
    })?;
    for note in &notes {
        crate::api_write::destroy_note(state, note)?;
    }
    state.db.write(|tx| -> db::rusqlite::Result<()> {
        let tags: Vec<i64> = tx
            .prepare_cached(r#"SELECT "tags".* FROM "tags" WHERE "tags"."user_id" = ?"#)?
            .query_map([user_id], |r| r.get("id"))?
            .collect::<Result<_, _>>()?;
        for tag in tags {
            destroy_tag_rows(tx, tag)?;
        }
        let shares: Vec<i64> = tx
            .prepare_cached(r#"SELECT "shares".* FROM "shares" WHERE "shares"."user_id" = ?"#)?
            .query_map([user_id], |r| r.get("id"))?
            .collect::<Result<_, _>>()?;
        for share in shares {
            tx.prepare_cached(r#"DELETE FROM "shares" WHERE "shares"."id" = ?"#)?.execute([share])?;
        }
        tx.prepare_cached(r#"DELETE FROM "users" WHERE "users"."id" = ?"#)?.execute([user_id])?;
        Ok(())
    })?;
    Ok(())
}

fn find_user(state: &State, params: &Params) -> Result<UsersRow, Halt> {
    let Some(id) = id_param(params, "id") else { return Err(Failure::NotFound.into()) };
    state
        .db
        .read(|db| {
            db.prepare_cached(r#"SELECT "users".* FROM "users" WHERE "users"."id" = ? LIMIT ?"#)?.query_row((id, 1), rows::user).optional()
        })?
        .ok_or(Halt::Failure(Failure::NotFound))
}

/// User's validations for the attributes the HTML side changes.
fn user_errors(user: &UsersRow, password: Option<&str>) -> Vec<String> {
    let mut errors = Vec::new();
    if user.session_timeout <= 0 {
        errors.push("Session timeout must be greater than 0".to_string());
    }
    if password.is_some_and(|p| p.chars().count() < 4) {
        errors.push("Password is too short (minimum is 4 characters)".to_string());
    }
    if user.password_digest.as_deref().is_none_or(ruby::is_blank) {
        errors.push("Must have a password".to_string());
    }
    errors
}

fn update_user_columns(state: &State, before: &UsersRow, after: &UsersRow) -> Result<(), Halt> {
    let mut sets = Vec::new();
    let mut binds: Vec<Value> = Vec::new();
    if before.role != after.role {
        sets.push(r#""role" = ?"#);
        binds.push(Value::Integer(after.role));
    }
    if before.session_timeout != after.session_timeout {
        sets.push(r#""session_timeout" = ?"#);
        binds.push(Value::Integer(after.session_timeout));
    }
    if before.password_digest != after.password_digest {
        sets.push(r#""password_digest" = ?"#);
        binds.push(after.password_digest.clone().map_or(Value::Null, Value::Text));
        // Changing the password revokes the API Token (ADR 0007).
        sets.push(r#""api_token" = ?"#);
        binds.push(Value::Null);
        sets.push(r#""token_expires_at" = ?"#);
        binds.push(Value::Null);
    }
    if sets.is_empty() {
        return Ok(());
    }
    sets.push(r#""updated_at" = ?"#);
    binds.push(Value::Text(now().to_db()));
    binds.push(Value::Integer(after.id));
    let sql = format!(r#"UPDATE "users" SET {} WHERE "users"."id" = ?"#, sets.join(", "));
    state.db.write(|tx| tx.prepare_cached(&sql)?.execute(params_from_iter(binds.iter())))?;
    Ok(())
}

pub fn admin(state: &State, ctx: &Context<'_>, action: &str) -> Result<Response, Failure> {
    let mut c = Controller::new(state, ctx);
    finish((|| -> Action {
        c.before_actions(true)?;
        let me = require_admin(&mut c)?;
        let params = ctx.params().map_err(Failure::from)?;
        match action {
            "dashboard" => {
                let model = "Xenova/bge-small-en-v1.5@ea104da/q8";
                let dir = state.config.models.join("Xenova/bge-small-en-v1.5/ea104dacec62c0de699686887e3f920caeb4f3e3");
                let installed = ["config.json", "tokenizer.json", "tokenizer_config.json", "onnx/model_quantized.onnx"]
                    .iter()
                    .all(|f| dir.join(f).is_file());
                let last = *state.last_sweep_at.lock().unwrap_or_else(|e| e.into_inner());
                let now = Timestamp::now();
                let data = state.db.read(|db| -> db::rusqlite::Result<Dashboard> {
                    let users: Vec<UsersRow> = db.prepare_cached(r#"SELECT "users".* FROM "users" ORDER BY "users"."name" ASC"#)?.query_map([], rows::user)?.collect::<Result<_, _>>()?;
                    let total_notes: i64 = db.query_row(r#"SELECT COUNT(*) FROM "notes""#, [], |r| r.get(0))?;
                    let total_users: i64 = db.query_row(r#"SELECT COUNT(*) FROM "users""#, [], |r| r.get(0))?;
                    let notes_total: i64 = db.query_row(r#"SELECT COUNT(*) FROM "notes" WHERE "notes"."trashed" = ?"#, [0], |r| r.get(0))?;
                    let notes_embedded: i64 = db.query_row(
                        r#"SELECT COUNT(*) FROM "notes" WHERE "notes"."trashed" = ? AND "notes"."passages_version" = ? AND "notes"."id" NOT IN (SELECT "passages"."note_id" FROM "passages" WHERE ("passages"."embedding_model" IS NULL OR "passages"."embedding_model" != ?))"#,
                        (0, retrieval::CUTTER_VERSION, model),
                        |r| r.get(0),
                    )?;
                    let mut list = Vec::new();
                    for u in users {
                        let notes: i64 = db.prepare_cached(r#"SELECT COUNT(*) FROM "notes" WHERE "notes"."user_id" = ?"#)?.query_row([u.id], |r| r.get(0))?;
                        list.push(AdminUser { id: u.id, name: u.name.clone(), email: u.email.clone(), role: if u.role == 1 { "admin" } else { "user" }, session_timeout: u.session_timeout, notes, me: u.id == me.id });
                    }
                    Ok(Dashboard {
                        users: list,
                        total_notes: total_notes.to_string(),
                        total_users: total_users.to_string(),
                        notes_embedded: rails_compat::text::number_with_delimiter(notes_embedded),
                        notes_total: rails_compat::text::number_with_delimiter(notes_total),
                        model,
                        model_installed: installed,
                        last_sweep: last.map(|t| rails_compat::text::distance_of_time_in_words(t, now)),
                    })
                })?;
                c.render(false, |view| views::admin_dashboard(view, &data))
            }
            "update_user" => {
                let user = find_user(state, &params)?;
                let up = require_hash(&params, "user")?;
                let mut after = user.clone();
                if let Some(role) = scalar(&up, "role") {
                    after.role = match role.to_ruby_s().as_str() {
                        "user" | "0" => 0,
                        "admin" | "1" => 1,
                        // An unknown enum value raises ArgumentError.
                        _ => return Err(Failure::Internal.into()),
                    };
                }
                if let Some(timeout) = scalar(&up, "session_timeout") {
                    after.session_timeout = match timeout {
                        Param::Int(n) => *n,
                        p => match ruby::to_i(&p.to_ruby_s()) {
                            ruby::Integer::Small(n) => n,
                            ruby::Integer::Huge { .. } => return Err(Failure::Internal.into()),
                        },
                    };
                }
                let errors = user_errors(&after, None);
                if !errors.is_empty() {
                    return c.redirect_to("/admin", Some(("alert", &errors.join(", "))));
                }
                update_user_columns(state, &user, &after)?;
                c.redirect_to("/admin", Some(("notice", "User updated.")))
            }
            "destroy_user" => {
                let user = find_user(state, &params)?;
                if user.id == me.id {
                    return c.redirect_to("/admin", Some(("alert", "You cannot delete yourself.")));
                }
                destroy_user(state, user.id)?;
                c.redirect_to("/admin", Some(("notice", "User deleted.")))
            }
            _ => Err(Failure::NotFound.into()),
        }
    })())
}

// --- Passwords and session timeouts ---------------------------------------

pub fn passwords(state: &State, ctx: &Context<'_>, action: &str) -> Result<Response, Failure> {
    let mut c = Controller::new(state, ctx);
    finish((|| -> Action {
        c.before_actions(true)?;
        c.require_login()?;
        let user = c.current_user()?.cloned().ok_or(Failure::Internal)?;
        match action {
            "edit" => c.render(false, |view| views::password_edit(view, 200)),
            "update" => {
                let params = ctx.params().map_err(Failure::from)?;
                if let Some(digest) = user.password_digest.as_deref().filter(|d| !ruby::is_blank(d)) {
                    let current = params.get("current_password").map(Param::to_ruby_s).unwrap_or_default();
                    if !crate::accounts::bcrypt_matches(digest, current.as_bytes())? {
                        ctx.session.borrow_mut().flash()?.now("alert", "Current password is incorrect.");
                        return c.render(true, |view| views::password_edit(view, 422));
                    }
                }
                let mut after = user.clone();
                let mut password = None;
                if let Some(p) = scalar(&params, "password") {
                    match p {
                        Param::Nil => after.password_digest = None,
                        p => {
                            let text = p.to_ruby_s();
                            if !text.is_empty() {
                                let secret = &text.as_bytes()[..text.len().min(72)];
                                if secret.contains(&0) {
                                    return Err(Failure::Internal.into());
                                }
                                let digest = bcrypt::hash_with_result(secret, 12)
                                    .map_err(crate::log::internal)?
                                    .format_for_version(bcrypt::Version::TwoA);
                                after.password_digest = Some(digest);
                                password = Some(text);
                            }
                        }
                    }
                }
                let errors = user_errors(&after, password.as_deref());
                if !errors.is_empty() {
                    ctx.session.borrow_mut().flash()?.now("alert", &to_sentence(&errors));
                    return c.render(true, |view| views::password_edit(view, 422));
                }
                update_user_columns(state, &user, &after)?;
                c.redirect_to("/notes", Some(("notice", "Password updated successfully.")))
            }
            _ => Err(Failure::NotFound.into()),
        }
    })())
}

pub const TIMEOUT_OPTIONS: &[(&str, i64)] =
    &[("1 hour", 3600), ("8 hours", 28_800), ("1 day", 86_400), ("7 days", 604_800), ("30 days", 2_592_000)];

pub fn session_timeouts(state: &State, ctx: &Context<'_>, action: &str) -> Result<Response, Failure> {
    let mut c = Controller::new(state, ctx);
    finish((|| -> Action {
        c.before_actions(true)?;
        c.require_login()?;
        let user = c.current_user()?.cloned().ok_or(Failure::Internal)?;
        match action {
            "edit" => c.render(false, |view| views::timeout_edit(view, user.session_timeout, 200)),
            "update" => {
                let params = ctx.params().map_err(Failure::from)?;
                let timeout = crate::api_write::to_i(params.get("session_timeout"))?;
                let mut after = user.clone();
                after.session_timeout = timeout;
                let errors = user_errors(&after, None);
                if !errors.is_empty() {
                    ctx.session.borrow_mut().flash()?.now("alert", &to_sentence(&errors));
                    return c.render(true, |view| views::timeout_edit(view, after.session_timeout, 422));
                }
                update_user_columns(state, &user, &after)?;
                c.redirect_to("/notes", Some(("notice", "Session timeout updated.")))
            }
            _ => Err(Failure::NotFound.into()),
        }
    })())
}

pub fn api_docs(state: &State, ctx: &Context<'_>) -> Result<Response, Failure> {
    let mut c = Controller::new(state, ctx);
    finish((|| -> Action {
        c.before_actions(false)?;
        c.render(false, |_| Ok(crate::html::Page { status: 200, body: include_str!("../templates/api_docs/index.html").to_string() }))
    })())
}
