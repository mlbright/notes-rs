//! Controllers: Api::BaseController and the ported actions of
//! Api::V1::NotesController and Api::V1::PassagesController, plus /up.
//!
//! Queries are the SQL the Reference issues (recorded from its debug log),
//! with the same placeholders and bind values, so SQLite returns rows that
//! have no ORDER BY in the same order. Unported controllers answer 501.

use db::generated::{NoteTagsRow, NotesRow, SharesRow, TagsRow, UsersRow};
use db::rows;
use db::rusqlite::types::Value;
use db::rusqlite::{Connection, OptionalExtension, params_from_iter};
use rails_compat::{json as rjson, ruby, time};
use retrieval::{embedder, query as fts, rank};
use serde::Serialize;

use crate::params::{BadRequest, Param, Params};
use crate::state::State;
use crate::web::{Context, DEFAULT_HEADERS, Failure, Response};

impl From<db::rusqlite::Error> for Failure {
    fn from(error: db::rusqlite::Error) -> Failure {
        crate::log::internal(error)
    }
}

impl From<BadRequest> for Failure {
    fn from(error: BadRequest) -> Failure {
        match error {
            BadRequest::Raise => Failure::Internal,
            BadRequest::Invalid | BadRequest::Parse => Failure::BadRequest,
        }
    }
}

pub fn dispatch(state: &State, ctx: &Context<'_>) -> Result<Response, Failure> {
    match (ctx.route.controller.as_str(), ctx.route.action.as_str()) {
        ("rails/health", "show") => Ok(health(ctx)),
        ("sessions", action) => crate::accounts::sessions(state, ctx, action),
        ("notes", action) => crate::notes_html::notes(state, ctx, action),
        ("tags", action) => crate::other_html::tags(state, ctx, action),
        ("shares", action) => crate::other_html::shares(state, ctx, action),
        ("attachments", action) => crate::attachments::html(state, ctx, action),
        ("note_versions", action) => crate::other_html::note_versions(state, ctx, action),
        ("admin", action) => crate::other_html::admin(state, ctx, action),
        ("passwords", action) => crate::other_html::passwords(state, ctx, action),
        ("session_timeouts", action) => crate::other_html::session_timeouts(state, ctx, action),
        ("api_docs", "index") => crate::other_html::api_docs(state, ctx),
        (c, _) if c.starts_with("active_storage/") => crate::active_storage::dispatch(state, ctx),
        ("api/v1/notes", action) => notes(state, ctx, action),
        ("api/v1/tags", action) => crate::api_more::tags(state, ctx, action),
        ("api/v1/shares", action) => crate::api_more::shares(state, ctx, action),
        ("api/v1/attachments", action) => crate::attachments::api(state, ctx, action),
        ("api/v1/note_versions", action) => crate::api_more::versions(state, ctx, action),
        ("api/v1/auth", action) => crate::api_more::auth(state, ctx, action),
        ("api/v1/passages", "index") => {
            let user = authenticate(state, ctx)?;
            match user {
                Some(user) => passages(state, ctx, &user),
                None => Ok(unauthorized(ctx)),
            }
        }
        _ => Err(Failure::NotImplemented),
    }
}

/// Rails::HealthController#show.
fn health(ctx: &Context<'_>) -> Response {
    let mut response = Response::new(
        200,
        "text/html; charset=utf-8",
        b"<!DOCTYPE html><html><body style=\"background-color: green\"></body></html>".to_vec(),
    );
    controller_headers(ctx, &mut response);
    response
}

fn controller_headers(ctx: &Context<'_>, response: &mut Response) {
    for (name, value) in DEFAULT_HEADERS {
        response.set(name, *value);
    }
    if ctx.varies_on_accept() {
        response.set("vary", "Accept");
    }
}

/// `render json:` from an API controller.
pub(crate) fn render_json(ctx: &Context<'_>, status: u16, body: Vec<u8>) -> Response {
    let mut response = Response::new(status, "application/json; charset=utf-8", body);
    controller_headers(ctx, &mut response);
    response
}

pub(crate) fn error_json(ctx: &Context<'_>, status: u16, message: &str) -> Response {
    #[derive(Serialize)]
    struct Error<'a> {
        error: &'a str,
    }
    render_json(ctx, status, rjson::render_vec(&Error { error: message }))
}

pub(crate) fn unauthorized(ctx: &Context<'_>) -> Response {
    error_json(ctx, 401, "Unauthorized")
}

fn now() -> time::Timestamp {
    let elapsed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    time::Timestamp { seconds: elapsed.as_secs() as i64, nanos: elapsed.subsec_nanos() }
}

/// `User.authenticate_by_api_token(bearer_token)`: the user whose token it
/// is, unless it has expired.
pub(crate) fn authenticate(state: &State, ctx: &Context<'_>) -> Result<Option<UsersRow>, Failure> {
    let Some(token) = ruby::last_field(ctx.request.header("authorization")).filter(|t| !ruby::is_blank(t)) else {
        return Ok(None);
    };
    let user = state.db.read(|c| {
        c.prepare_cached(r#"SELECT "users".* FROM "users" WHERE "users"."api_token" = ? LIMIT ?"#)?
            .query_row((token, 1), rows::user)
            .optional()
    })?;
    Ok(user.filter(|u| u.token_expires_at.as_ref().and_then(|t| t.instant()).is_some_and(|expires| expires >= now())))
}

pub(crate) const ACCESSIBLE: &str = r#"("notes"."id" IN (SELECT "notes"."id" FROM "notes" WHERE "notes"."user_id" = ?) OR "notes"."id" IN (SELECT "notes"."id" FROM "notes" INNER JOIN "shares" ON "notes"."id" = "shares"."note_id" WHERE "shares"."user_id" = ?))"#;

const LIMIT: i64 = 20;

fn query_rows<T>(
    c: &Connection,
    sql: &str,
    binds: &[Value],
    map: impl FnMut(&db::rusqlite::Row<'_>) -> db::rusqlite::Result<T>,
) -> db::rusqlite::Result<Vec<T>> {
    c.prepare_cached(sql)?.query_map(params_from_iter(binds.iter()), map)?.collect()
}

fn ints(ids: &[i64]) -> Vec<Value> {
    ids.iter().map(|&id| Value::Integer(id)).collect()
}

/// Tags and shared users per note, as `includes(:tags, :shared_users)`
/// preloads them: through-records in the order SQLite returns them.
struct Preloaded {
    tags: Vec<(i64, Vec<TagsRow>)>,
    users: Vec<(i64, Vec<UsersRow>)>,
}

fn preload(c: &Connection, notes: &[NotesRow]) -> db::rusqlite::Result<Preloaded> {
    let ids: Vec<i64> = notes.iter().map(|n| n.id).collect();
    let mut tags = Vec::new();
    let mut users = Vec::new();
    if ids.is_empty() {
        return Ok(Preloaded { tags, users });
    }
    let sql = format!(r#"SELECT "note_tags".* FROM "note_tags" WHERE {}"#, db::in_list(r#""note_tags"."note_id""#, ids.len()));
    let note_tags: Vec<NoteTagsRow> = query_rows(c, &sql, &ints(&ids), rows::note_tag)?;
    let tag_ids = distinct(note_tags.iter().map(|nt| nt.tag_id));
    let tag_rows: Vec<TagsRow> = if tag_ids.is_empty() {
        vec![]
    } else {
        let sql = format!(r#"SELECT "tags".* FROM "tags" WHERE {}"#, db::in_list(r#""tags"."id""#, tag_ids.len()));
        query_rows(c, &sql, &ints(&tag_ids), rows::tag)?
    };
    let sql = format!(r#"SELECT "shares".* FROM "shares" WHERE {}"#, db::in_list(r#""shares"."note_id""#, ids.len()));
    let shares: Vec<SharesRow> = query_rows(c, &sql, &ints(&ids), rows::share)?;
    let user_ids = distinct(shares.iter().map(|s| s.user_id));
    let user_rows: Vec<UsersRow> = if user_ids.is_empty() {
        vec![]
    } else {
        let sql = format!(r#"SELECT "users".* FROM "users" WHERE {}"#, db::in_list(r#""users"."id""#, user_ids.len()));
        query_rows(c, &sql, &ints(&user_ids), rows::user)?
    };
    for &id in &ids {
        let note_tag_rows = note_tags.iter().filter(|nt| nt.note_id == id);
        tags.push((id, note_tag_rows.filter_map(|nt| tag_rows.iter().find(|t| t.id == nt.tag_id).cloned()).collect()));
        let share_rows = shares.iter().filter(|s| s.note_id == id);
        users.push((id, share_rows.filter_map(|s| user_rows.iter().find(|u| u.id == s.user_id).cloned()).collect()));
    }
    Ok(Preloaded { tags, users })
}

fn distinct(values: impl Iterator<Item = i64>) -> Vec<i64> {
    let mut out: Vec<i64> = Vec::new();
    for v in values {
        if !out.contains(&v) {
            out.push(v);
        }
    }
    out
}

#[derive(Serialize)]
struct TagJson<'a> {
    id: i64,
    name: &'a str,
    color: Option<&'a str>,
}

#[derive(Serialize)]
struct UserJson<'a> {
    id: i64,
    name: &'a str,
    email: &'a str,
}

/// `note.as_json(include: { tags: { only: [:id, :name, :color] },
/// shared_users: { only: [:id, :name, :email] } }, methods: [...])`:
/// every column in schema order, then the two associations.
#[derive(Serialize)]
pub(crate) struct NoteJson<'a> {
    id: i64,
    title: Option<&'a str>,
    body: Option<&'a str>,
    pinned: bool,
    archived: bool,
    trashed: bool,
    trashed_at: Option<String>,
    max_size: i64,
    user_id: i64,
    created_at: String,
    updated_at: String,
    checklist: bool,
    passages_version: Option<i64>,
    tags: Vec<TagJson<'a>>,
    shared_users: Vec<UserJson<'a>>,
}

pub(crate) fn json_time(t: &db::generated::Timestamp) -> String {
    t.instant().map(|i| i.to_json_string()).unwrap_or_default()
}

pub(crate) fn note_json<'a>(note: &'a NotesRow, tags: &'a [TagsRow], users: &'a [UsersRow]) -> NoteJson<'a> {
    NoteJson {
        id: note.id,
        title: note.title.as_deref(),
        body: note.body.as_deref(),
        pinned: note.pinned,
        archived: note.archived,
        trashed: note.trashed,
        trashed_at: note.trashed_at.as_ref().map(json_time),
        max_size: note.max_size,
        user_id: note.user_id,
        created_at: json_time(&note.created_at),
        updated_at: json_time(&note.updated_at),
        checklist: note.checklist,
        passages_version: note.passages_version,
        tags: tags.iter().map(|t| TagJson { id: t.id, name: &t.name, color: t.color.as_deref() }).collect(),
        shared_users: users.iter().map(|u| UserJson { id: u.id, name: &u.name, email: &u.email }).collect(),
    }
}

#[derive(Serialize)]
struct Pagination {
    page: i64,
    limit: i64,
    pages: i64,
    count: i64,
}

#[derive(Serialize)]
struct NotesPage<'a> {
    notes: Vec<NoteJson<'a>>,
    pagination: Pagination,
}

/// Pagy's page: `[params[:page].to_s.to_i, 1].max`.
fn page_param(params: &Params) -> Result<i64, Failure> {
    let page = match params.get("page") {
        Some(Param::Str(s)) => ruby::to_i(s),
        Some(Param::Int(n)) => ruby::Integer::Small(*n),
        Some(other) => ruby::to_i(&other.to_ruby_s()),
        None => ruby::Integer::Small(0),
    };
    match page {
        ruby::Integer::Small(n) if n <= i64::MAX / LIMIT => Ok(n.max(1)),
        ruby::Integer::Huge { negative: true } => Ok(1),
        _ => Err(Failure::Internal),
    }
}

/// A paginated note list: COUNT, then the page, then the preloads.
fn paginate(
    state: &State,
    ctx: &Context<'_>,
    params: &Params,
    from: &str,
    conditions: &str,
    order: &str,
    binds: Vec<Value>,
) -> Result<Response, Failure> {
    let page = page_param(params)?;
    let body = state.db.read(|c| {
        let count: i64 = c
            .prepare_cached(&format!(r#"SELECT COUNT(*) FROM "notes"{from} WHERE {conditions}"#))?
            .query_row(params_from_iter(binds.iter()), |r| r.get(0))?;
        let mut page_binds = binds.clone();
        page_binds.push(Value::Integer(LIMIT));
        page_binds.push(Value::Integer((page - 1) * LIMIT));
        let sql = format!(r#"SELECT "notes".* FROM "notes"{from} WHERE {conditions} ORDER BY {order} LIMIT ? OFFSET ?"#);
        let notes = query_rows(c, &sql, &page_binds, rows::note)?;
        let pre = preload(c, &notes)?;
        let json = NotesPage {
            notes: notes.iter().zip(pre.tags.iter().zip(pre.users.iter())).map(|(n, ((_, t), (_, u)))| note_json(n, t, u)).collect(),
            pagination: Pagination { page, limit: LIMIT, pages: ((count + LIMIT - 1) / LIMIT).max(1), count },
        };
        Ok(rjson::render_vec(&json))
    })?;
    Ok(render_json(ctx, 200, body))
}

const NOTE_ACTIONS: &[&str] = &[
    "index",
    "show",
    "create",
    "update",
    "destroy",
    "restore",
    "archive",
    "unarchive",
    "toggle_pin",
    "toggle_checklist",
    "toggle_checklist_item",
    "duplicate",
    "merge",
    "export",
    "search",
    "trash",
    "bulk_export",
];

fn notes(state: &State, ctx: &Context<'_>, action: &str) -> Result<Response, Failure> {
    if !NOTE_ACTIONS.contains(&action) {
        // AbstractController::ActionNotFound (the API routes include new/edit).
        return Err(Failure::NotFound);
    }
    let Some(user) = authenticate(state, ctx)? else { return Ok(unauthorized(ctx)) };
    match action {
        "index" => index(state, ctx, &user),
        "search" => search(state, ctx, &user),
        "trash" => trash(state, ctx, &user),
        "bulk_export" => bulk_export(state, ctx, &user),
        "create" => crate::api_write::create(state, ctx, &user),
        _ => {
            // before_action :set_note
            let Some(note) = find_note(state, ctx, &user)? else { return Ok(error_json(ctx, 404, "Note not found")) };
            match action {
                "show" => show(state, ctx, &note),
                "export" => Ok(export(ctx, &note)),
                "update" => crate::api_write::update(state, ctx, &user, note),
                "destroy" => crate::api_write::destroy(state, ctx, &user, note),
                "duplicate" => crate::api_write::duplicate(state, ctx, &user, note),
                "merge" => crate::api_write::merge(state, ctx, &user, note),
                other => crate::api_write::member(state, ctx, &user, note, other),
            }
        }
    }
}

/// `set_note`: `current_user.accessible_notes.find(params[:id])`.
pub(crate) fn find_note(state: &State, ctx: &Context<'_>, user: &UsersRow) -> Result<Option<NotesRow>, Failure> {
    let params = ctx.params()?;
    let id = match params.get("id") {
        Some(Param::Str(s)) => ruby::cast_integer(s),
        _ => None,
    };
    let Some(ruby::Integer::Small(id)) = id else { return Ok(None) };
    let sql = format!(r#"SELECT "notes".* FROM "notes" WHERE {ACCESSIBLE} AND "notes"."id" = ? LIMIT ?"#);
    Ok(state.db.read(|c| c.prepare_cached(&sql)?.query_row((user.id, user.id, id, 1), rows::note).optional())?)
}

fn index(state: &State, ctx: &Context<'_>, user: &UsersRow) -> Result<Response, Failure> {
    let params = ctx.params()?;
    let mut binds = vec![Value::Integer(user.id), Value::Integer(user.id)];
    let mut conditions = ACCESSIBLE.to_string();
    let (filter, filter_binds): (&str, &[i64]) = match params.str("filter") {
        Some("pinned") => (r#" AND "notes"."pinned" = ? AND "notes"."trashed" = ?"#, &[1, 0]),
        Some("archived") => (r#" AND "notes"."archived" = ? AND "notes"."trashed" = ?"#, &[1, 0]),
        Some("trash") => (r#" AND "notes"."trashed" = ?"#, &[1]),
        _ => (r#" AND "notes"."trashed" = ? AND "notes"."archived" = ?"#, &[0, 0]),
    };
    conditions.push_str(filter);
    binds.extend(filter_binds.iter().map(|&b| Value::Integer(b)));
    let mut from = String::new();
    if let Some(tag) = params.presence("tag") {
        let names: Vec<String> = match tag {
            Param::Arr(items) => items.iter().map(Param::to_ruby_s).collect(),
            Param::Hash(_) => return Err(Failure::Internal),
            other => vec![other.to_ruby_s()],
        };
        let sql = format!(
            r#"SELECT "tags".* FROM "tags" WHERE "tags"."user_id" = ? AND {} LIMIT ?"#,
            db::in_list(r#""tags"."name""#, names.len())
        );
        let mut tag_binds = vec![Value::Integer(user.id)];
        tag_binds.extend(names.into_iter().map(Value::Text));
        tag_binds.push(Value::Integer(1));
        let found = state.db.read(|c| c.prepare_cached(&sql)?.query_row(params_from_iter(tag_binds.iter()), rows::tag).optional())?;
        if let Some(tag) = found {
            from = r#" INNER JOIN "note_tags" ON "note_tags"."note_id" = "notes"."id""#.into();
            conditions.push_str(r#" AND "note_tags"."tag_id" = ?"#);
            binds.push(Value::Integer(tag.id));
        }
    }
    let direction = if params.str("direction") == Some("asc") { "ASC" } else { "DESC" };
    let order = match params.str("sort") {
        Some("created_at") => format!(r#""notes"."created_at" {direction}"#),
        Some("title") => format!(r#""notes"."title" {direction}"#),
        _ => r#""notes"."pinned" DESC, "notes"."updated_at" DESC"#.to_string(),
    };
    paginate(state, ctx, &params, &from, &conditions, &order, binds)
}

/// `Note.search`: every whitespace-separated term, each quoted for FTS5.
fn search(state: &State, ctx: &Context<'_>, user: &UsersRow) -> Result<Response, Failure> {
    let params = ctx.params()?;
    if params.blank("q") {
        return Ok(error_json(ctx, 400, "Query parameter 'q' is required"));
    }
    let q = params.get("q").map(Param::to_ruby_s).unwrap_or_default();
    let terms: Vec<String> = ruby::split_whitespace(&q).map(|t| format!("\"{}\"", t.replace('"', "\"\""))).collect();
    if terms.is_empty() {
        let json = NotesPage { notes: vec![], pagination: Pagination { page: page_param(&params)?, limit: LIMIT, pages: 1, count: 0 } };
        return Ok(render_json(ctx, 200, rjson::render_vec(&json)));
    }
    let conditions = format!(
        r#"{ACCESSIBLE} AND (id IN (SELECT rowid FROM notes_search_index WHERE notes_search_index MATCH ?)) AND "notes"."trashed" = ?"#
    );
    let binds = vec![Value::Integer(user.id), Value::Integer(user.id), Value::Text(terms.join(" ")), Value::Integer(0)];
    paginate(state, ctx, &params, "", &conditions, r#""notes"."updated_at" DESC"#, binds)
}

fn trash(state: &State, ctx: &Context<'_>, user: &UsersRow) -> Result<Response, Failure> {
    let params = ctx.params()?;
    let binds = vec![Value::Integer(user.id), Value::Integer(1)];
    let conditions = r#""notes"."user_id" = ? AND "notes"."trashed" = ?"#;
    paginate(state, ctx, &params, "", conditions, r#""notes"."pinned" DESC, "notes"."updated_at" DESC"#, binds)
}

/// `note.tags` loaded on its own: the JOIN Rails issues.
pub(crate) fn note_tags(c: &Connection, note_id: i64) -> db::rusqlite::Result<Vec<TagsRow>> {
    query_rows(
        c,
        r#"SELECT "tags".* FROM "tags" INNER JOIN "note_tags" ON "tags"."id" = "note_tags"."tag_id" WHERE "note_tags"."note_id" = ?"#,
        &[Value::Integer(note_id)],
        rows::tag,
    )
}

/// `note.shared_users` loaded on its own.
pub(crate) fn shared_users(c: &Connection, note_id: i64) -> db::rusqlite::Result<Vec<UsersRow>> {
    query_rows(
        c,
        r#"SELECT "users".* FROM "users" INNER JOIN "shares" ON "users"."id" = "shares"."user_id" WHERE "shares"."note_id" = ?"#,
        &[Value::Integer(note_id)],
        rows::user,
    )
}

fn show(state: &State, ctx: &Context<'_>, note: &NotesRow) -> Result<Response, Failure> {
    let body = state.db.read(|c| {
        let (tags, users) = (note_tags(c, note.id)?, shared_users(c, note.id)?);
        Ok(rjson::render_vec(&note_json(note, &tags, &users)))
    })?;
    Ok(render_json(ctx, 200, body))
}

/// `Note#to_markdown`.
pub(crate) fn to_markdown(note: &NotesRow) -> String {
    let mut content = String::new();
    if let Some(title) = note.title.as_deref().filter(|t| !ruby::is_blank(t)) {
        content.push_str(&format!("# {title}\n\n"));
    }
    content.push_str(note.body.as_deref().unwrap_or(""));
    content
}

#[derive(Serialize)]
struct ExportJson {
    filename: String,
    content: String,
}

fn export(ctx: &Context<'_>, note: &NotesRow) -> Response {
    let title = note.title.as_deref().filter(|t| !ruby::is_blank(t)).unwrap_or("untitled");
    render_json(ctx, 200, rjson::render_vec(&ExportJson { filename: format!("{title}.md"), content: to_markdown(note) }))
}

fn bulk_export(state: &State, ctx: &Context<'_>, user: &UsersRow) -> Result<Response, Failure> {
    #[derive(Serialize)]
    struct Files {
        files: Vec<ExportJson>,
    }
    let files = export_files(state, ctx, user)?.into_iter().map(|(filename, content)| ExportJson { filename, content }).collect();
    Ok(render_json(ctx, 200, rjson::render_vec(&Files { files })))
}

/// Both bulk exports' files: the user's untrashed notes (those in
/// `note_ids` when present), each as "<title or note-ID>.md" and its
/// Markdown, in id order.
pub(crate) fn export_files(state: &State, ctx: &Context<'_>, user: &UsersRow) -> Result<Vec<(String, String)>, Failure> {
    let params = ctx.params()?;
    let mut sql = r#"SELECT "notes".* FROM "notes" WHERE "notes"."user_id" = ? AND "notes"."trashed" = ?"#.to_string();
    let mut binds = vec![Value::Integer(user.id), Value::Integer(0)];
    if let Some(ids) = params.presence("note_ids") {
        let ids: Vec<Value> = match ids {
            Param::Arr(items) => items.iter().map(id_value).collect(),
            other => vec![id_value(other)],
        };
        sql.push_str(&format!(" AND {}", db::in_list(r#""notes"."id""#, ids.len())));
        binds.extend(ids);
    }
    let notes = state.db.read(|c| query_rows(c, &sql, &binds, rows::note))?;
    Ok(notes
        .iter()
        .map(|note| {
            let name = note.title.as_deref().filter(|t| !ruby::is_blank(t)).map(str::to_string).unwrap_or(format!("note-{}", note.id));
            (format!("{name}.md"), to_markdown(note))
        })
        .collect())
}

/// An ID as Active Record binds it in `where(id: value)`.
fn id_value(param: &Param) -> Value {
    match param {
        Param::Int(n) => Value::Integer(*n),
        Param::Str(s) => match ruby::cast_integer(s) {
            Some(ruby::Integer::Small(n)) => Value::Integer(n),
            _ => Value::Null,
        },
        _ => Value::Null,
    }
}

/// Api::V1::PassagesController#index with Retrieval#call.
fn passages(state: &State, ctx: &Context<'_>, user: &UsersRow) -> Result<Response, Failure> {
    let params = ctx.params()?;
    if params.blank("q") {
        return Ok(error_json(ctx, 400, "Query parameter 'q' is required"));
    }
    let query = params.get("q").map(Param::to_ruby_s).unwrap_or_default();
    let tag = params.presence("tag").map(|t| ruby::downcase(ruby::strip(&t.to_ruby_s())));

    // Keyword arguments are evaluated in order, so the first bad one is reported.
    let archived = match params.presence("archived") {
        None => "include".to_string(),
        Some(Param::Str(s)) if ["include", "exclude", "only"].contains(&s.as_str()) => s.clone(),
        Some(_) => return Ok(error_json(ctx, 400, "archived must be one of: include, exclude, only")),
    };
    let mut times = [None, None];
    for (slot, name) in times.iter_mut().zip(["updated_after", "updated_before"]) {
        *slot = match params.presence(name) {
            None => None,
            Some(Param::Str(s)) => match time::parse_iso8601(s) {
                Some(t) => Some(t),
                None => return Ok(error_json(ctx, 400, &format!("{name} must be an ISO 8601 date or date-time"))),
            },
            // Date._iso8601 raises TypeError for a non-String, which is not rescued.
            Some(_) => return Err(Failure::Internal),
        };
    }
    let limit = match params.get("limit").filter(|p| !p.is_blank()) {
        None => rank::DEFAULT_LIMIT,
        Some(Param::Str(s)) => match ruby::parse_integer(s) {
            Some(n) => n.clamp(1, rank::MAX_LIMIT),
            None => return Ok(error_json(ctx, 400, "limit must be an integer")),
        },
        Some(_) => return Ok(error_json(ctx, 400, "limit must be an integer")),
    };

    let mut notes_sql = format!(r#"SELECT "notes"."id" FROM "notes" WHERE {ACCESSIBLE} AND "notes"."trashed" = ?"#);
    let mut binds = vec![Value::Integer(user.id), Value::Integer(user.id), Value::Integer(0)];
    match archived.as_str() {
        "exclude" => {
            notes_sql.push_str(r#" AND "notes"."archived" = ?"#);
            binds.push(Value::Integer(0));
        }
        "only" => {
            notes_sql.push_str(r#" AND "notes"."archived" = ?"#);
            binds.push(Value::Integer(1));
        }
        _ => {}
    }
    if let Some(tag) = &tag {
        notes_sql.push_str(r#" AND "notes"."id" IN (SELECT "note_tags"."note_id" FROM "note_tags" INNER JOIN "tags" ON "tags"."id" = "note_tags"."tag_id" WHERE "tags"."name" = ?)"#);
        binds.push(Value::Text(tag.clone()));
    }
    if let Some(after) = times[0] {
        notes_sql.push_str(r#" AND "notes"."updated_at" >= ?"#);
        binds.push(Value::Text(after.to_db()));
    }
    if let Some(before) = times[1] {
        notes_sql.push_str(r#" AND "notes"."updated_at" < ?"#);
        binds.push(Value::Text(before.to_db()));
    }

    let keyword: Vec<i64> = match fts::fts_query(&query) {
        Some(matching) => {
            let sql = format!(
                r#"SELECT "passages"."id" FROM "passages" JOIN passages_search_index ON passages_search_index.rowid = passages.id WHERE "passages"."note_id" IN ({notes_sql}) AND (passages_search_index MATCH ?) ORDER BY bm25(passages_search_index) LIMIT ?"#
            );
            let mut b = binds.clone();
            b.push(Value::Text(matching));
            b.push(Value::Integer(rank::CANDIDATES));
            state.db.read(|c| query_rows(c, &sql, &b, |r| r.get(0)))?
        }
        None => vec![],
    };

    // If the query cannot be embedded, results fall back to keyword matches.
    let (semantic, ranking) = match state.query_embedder().and_then(|e| e.embed(&query)) {
        Ok(vector) => {
            let sql = format!(
                r#"SELECT "passages"."id", vec_distance_cosine(embedding, ?) AS distance FROM "passages" WHERE "passages"."note_id" IN ({notes_sql}) AND "passages"."embedding_model" = ? ORDER BY distance LIMIT ?"#
            );
            let mut b = vec![Value::Blob(embedder::pack(&vector))];
            b.extend(binds.iter().cloned());
            b.push(Value::Text(embedder::model_key()));
            b.push(Value::Integer(rank::CANDIDATES));
            match state.db.read(|c| query_rows(c, &sql, &b, |r| Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?)))) {
                Ok(rows) => (rows, "hybrid"),
                Err(_) => (vec![], "keyword"),
            }
        }
        Err(_) => (vec![], "keyword"),
    };

    let scores = rank::fuse(&keyword, &semantic);
    let body = state.db.read(|c| {
        let ids: Vec<i64> = scores.iter().map(|(id, _)| *id).collect();
        let found = if ids.is_empty() {
            vec![]
        } else {
            let sql = format!(r#"SELECT "passages".* FROM "passages" WHERE {}"#, db::in_list(r#""passages"."id""#, ids.len()));
            query_rows(c, &sql, &ints(&ids), rows::passage)?
        };
        let chosen = rank::best(&scores, limit as usize, |id| found.iter().find(|p| p.id == id).map(|p| p.note_id));
        let note_ids = distinct(chosen.iter().filter_map(|id| found.iter().find(|p| p.id == *id)).map(|p| p.note_id));
        let notes = if note_ids.is_empty() {
            vec![]
        } else {
            let sql = format!(r#"SELECT "notes".* FROM "notes" WHERE {}"#, db::in_list(r#""notes"."id""#, note_ids.len()));
            query_rows(c, &sql, &ints(&note_ids), rows::note)?
        };
        let pre = preload(c, &notes)?;
        let passages: Vec<PassageJson> = chosen
            .iter()
            .filter_map(|id| found.iter().find(|p| p.id == *id))
            .filter_map(|p| {
                let note = notes.iter().find(|n| n.id == p.note_id)?;
                let mut tags: Vec<String> = pre
                    .tags
                    .iter()
                    .find(|(id, _)| *id == note.id)
                    .map(|(_, t)| t.iter().map(|t| t.name.clone()).collect())
                    .unwrap_or_default();
                tags.sort();
                Some(PassageJson {
                    text: p.body.clone(),
                    heading_trail: serde_json::from_str(&p.heading_trail).unwrap_or_default(),
                    note: PassageNote {
                        id: note.id,
                        title: note.title.clone(),
                        tags,
                        created_at: json_time(&note.created_at),
                        updated_at: json_time(&note.updated_at),
                        archived: note.archived,
                        owned: note.user_id == user.id,
                        url: ctx.url(&format!("/notes/{}", note.id)),
                    },
                })
            })
            .collect();
        Ok(rjson::render_vec(&RetrievalJson { ranking, passages }))
    })?;
    Ok(render_json(ctx, 200, body))
}

#[derive(Serialize)]
struct RetrievalJson {
    ranking: &'static str,
    passages: Vec<PassageJson>,
}

#[derive(Serialize)]
struct PassageJson {
    text: String,
    heading_trail: Vec<String>,
    note: PassageNote,
}

#[derive(Serialize)]
struct PassageNote {
    id: i64,
    title: Option<String>,
    tags: Vec<String>,
    created_at: String,
    updated_at: String,
    archived: bool,
    owned: bool,
    url: String,
}
