//! NotesController (the HTML one): the before actions, the read actions
//! and their views' data. Queries are the Reference's own statements
//! (recorded from its notifications), so rows without an ORDER BY come back
//! in the same order.

use db::generated::{NotesRow, TagsRow, UsersRow};
use db::rows;
use db::rusqlite::types::Value;
use db::rusqlite::{Connection, OptionalExtension, params_from_iter};
use rails_compat::ruby;
use rails_compat::text::distance_of_time_in_words;
use rails_compat::time::Timestamp;

use crate::controllers::ACCESSIBLE;
use crate::html::{Action, Controller, Halt, finish};
use crate::mime;
use crate::pagy::{LIMIT, Pagy};
use crate::params::{Param, Params};
use crate::state::State;
use crate::views;
use crate::web::{Context, Failure, Response};

const MEMBER: &[&str] = &[
    "show",
    "edit",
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
];
const EDIT: &[&str] = &["edit", "update", "archive", "unarchive", "toggle_pin", "toggle_checklist", "toggle_checklist_item"];

/// `CGI.escape`, as `url_for` escapes query values.
pub fn cgi_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_' | b'.' | b'-' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// `notes_path(filter:, tag:)`: nil values are left out.
pub fn notes_path(filter: Option<&str>, tag: Option<&str>) -> String {
    let pairs: Vec<String> =
        [("filter", filter), ("tag", tag)].into_iter().filter_map(|(k, v)| v.map(|v| format!("{k}={}", cgi_escape(v)))).collect();
    if pairs.is_empty() { "/notes".into() } else { format!("/notes?{}", pairs.join("&")) }
}

/// `String#lines(chomp: true)`.
pub fn lines_chomp(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        match rest.find('\n') {
            Some(i) => {
                let line = &rest[..i];
                out.push(line.strip_suffix('\r').unwrap_or(line));
                rest = &rest[i + 1..];
            }
            None => {
                out.push(rest);
                break;
            }
        }
    }
    out
}

fn ws(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\x0b' | '\x0c' | '\r')
}

/// A checklist line as the views read it: `/^\s*- \[x\]/i` done,
/// `/^\s*- \[ \]/` open, else plain; with the marker and following
/// whitespace removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    Done(String),
    Open(String),
    Plain(String),
    /// A line that is only whitespace (the show page keeps a gap).
    Blank,
}

pub fn checklist_line(line: &str) -> Line {
    let rest = line.trim_start_matches(ws);
    if rest.get(..5).is_some_and(|h| h.eq_ignore_ascii_case("- [x]")) {
        return Line::Done(rest[5..].trim_start_matches(ws).to_string());
    }
    if let Some(after) = rest.strip_prefix("- [ ]") {
        return Line::Open(after.trim_start_matches(ws).to_string());
    }
    Line::Plain(line.to_string())
}

pub fn present(s: Option<&str>) -> Option<&str> {
    s.filter(|s| !ruby::is_blank(s))
}

/// A tag as the views print it (`tag.color` may be nil).
pub struct TagView {
    pub id: i64,
    pub name: String,
    pub color: String,
}

impl From<&TagsRow> for TagView {
    fn from(t: &TagsRow) -> TagView {
        TagView { id: t.id, name: t.name.clone(), color: t.color.clone().unwrap_or_default() }
    }
}

/// notes/_card.html.erb's data for one note.
pub struct Card {
    pub id: i64,
    pub title: Option<String>,
    pub body: Option<String>,
    pub checklist: bool,
    pub lines: Vec<Line>,
    pub preview: String,
    pub tags: Vec<TagView>,
    pub pinned: bool,
    pub attachments: bool,
    pub shared_by: Option<String>,
    pub ago: String,
}

fn exists(c: &Connection, sql: &str, binds: &[Value]) -> db::rusqlite::Result<bool> {
    Ok(c.prepare_cached(sql)?.query_row(params_from_iter(binds.iter()), |_| Ok(())).optional()?.is_some())
}

fn tags_any(c: &Connection, note_id: i64) -> db::rusqlite::Result<bool> {
    exists(
        c,
        r#"SELECT 1 AS one FROM "tags" INNER JOIN "note_tags" ON "tags"."id" = "note_tags"."tag_id" WHERE "note_tags"."note_id" = ? LIMIT ?"#,
        &[Value::Integer(note_id), Value::Integer(1)],
    )
}

pub fn attachments_any(c: &Connection, note_id: i64) -> db::rusqlite::Result<bool> {
    exists(
        c,
        r#"SELECT 1 AS one FROM "active_storage_attachments" WHERE "active_storage_attachments"."record_id" = ? AND "active_storage_attachments"."record_type" = ? AND "active_storage_attachments"."name" = ? LIMIT ?"#,
        &[Value::Integer(note_id), Value::Text("Note".into()), Value::Text("attachments".into()), Value::Integer(1)],
    )
}

fn user_by_id(c: &Connection, id: i64) -> db::rusqlite::Result<Option<UsersRow>> {
    c.prepare_cached(r#"SELECT "users".* FROM "users" WHERE "users"."id" = ? LIMIT ?"#)?.query_row((id, 1), rows::user).optional()
}

fn tags_of(c: &Connection, sql: &str, binds: &[Value]) -> db::rusqlite::Result<Vec<TagsRow>> {
    c.prepare_cached(sql)?.query_map(params_from_iter(binds.iter()), rows::tag)?.collect()
}

/// The time a note's `updated_at` (or `created_at`) was, in words, from now.
pub fn ago(stamp: &db::generated::Timestamp, now: Timestamp) -> String {
    stamp.instant().map(|t| distance_of_time_in_words(t, now)).unwrap_or_default()
}

/// The card partial's data, querying as the partial does.
pub fn card(c: &Connection, note: &NotesRow, user: &UsersRow, now: Timestamp) -> db::rusqlite::Result<Card> {
    let title = present(note.title.as_deref()).map(str::to_string);
    let body = present(note.body.as_deref()).map(str::to_string);
    let (lines, preview) = match &body {
        Some(b) if note.checklist => {
            (lines_chomp(b).into_iter().filter(|l| !ruby::strip(l).is_empty()).take(8).map(checklist_line).collect(), String::new())
        }
        Some(b) => (vec![], markdown::render_markdown(&rails_compat::text::truncate(b, 500, "…"))),
        None => (vec![], String::new()),
    };
    let tags = if tags_any(c, note.id)? {
        tags_of(
            c,
            r#"SELECT "tags".* FROM "tags" INNER JOIN "note_tags" ON "tags"."id" = "note_tags"."tag_id" WHERE "note_tags"."note_id" = ? LIMIT ?"#,
            &[Value::Integer(note.id), Value::Integer(4)],
        )?
        .iter()
        .map(TagView::from)
        .collect()
    } else {
        vec![]
    };
    let attachments = attachments_any(c, note.id)?;
    let shared_by = if note.user_id != user.id { user_by_id(c, note.user_id)?.map(|u| u.name) } else { None };
    Ok(Card {
        id: note.id,
        title,
        body,
        checklist: note.checklist,
        lines,
        preview,
        tags,
        pinned: note.pinned,
        attachments,
        shared_by,
        ago: ago(&note.updated_at, now),
    })
}

/// A note list query: FROM (with joins), conditions, binds.
struct Listing {
    from: String,
    conditions: String,
    binds: Vec<Value>,
    order: &'static str,
}

impl Listing {
    fn count(&self, c: &Connection) -> db::rusqlite::Result<i64> {
        c.prepare_cached(&format!(r#"SELECT COUNT(*) FROM "notes"{} WHERE {}"#, self.from, self.conditions))?
            .query_row(params_from_iter(self.binds.iter()), |r| r.get(0))
    }

    /// `@notes.empty?` on the page: one row at the page's offset.
    fn page_empty(&self, c: &Connection, pagy: &Pagy) -> db::rusqlite::Result<bool> {
        let mut binds = self.binds.clone();
        binds.extend([Value::Integer(1), Value::Integer(pagy.offset)]);
        Ok(!exists(c, &format!(r#"SELECT 1 AS one FROM "notes"{} WHERE {} LIMIT ? OFFSET ?"#, self.from, self.conditions), &binds)?)
    }

    fn page(&self, c: &Connection, pagy: &Pagy) -> db::rusqlite::Result<Vec<NotesRow>> {
        let mut binds = self.binds.clone();
        binds.extend([Value::Integer(LIMIT), Value::Integer(pagy.offset)]);
        let sql =
            format!(r#"SELECT "notes".* FROM "notes"{} WHERE {} ORDER BY {} LIMIT ? OFFSET ?"#, self.from, self.conditions, self.order);
        c.prepare_cached(&sql)?.query_map(params_from_iter(binds.iter()), rows::note)?.collect()
    }

    /// `@notes.count` on a loaded page relation: the rows on the page.
    fn page_count(&self, c: &Connection, pagy: &Pagy) -> db::rusqlite::Result<i64> {
        let mut binds = self.binds.clone();
        binds.extend([Value::Integer(LIMIT), Value::Integer(pagy.offset)]);
        let sql = format!(
            r#"SELECT COUNT(*) FROM (SELECT 1 AS one FROM "notes"{} WHERE {} LIMIT ? OFFSET ?) AS subquery_for_count"#,
            self.from, self.conditions
        );
        c.prepare_cached(&sql)?.query_row(params_from_iter(binds.iter()), |r| r.get(0))
    }
}

/// The tags of the user, by name, when they have any (`user_tags.any?`).
pub fn user_tags(c: &Connection, user: &UsersRow) -> db::rusqlite::Result<Vec<TagView>> {
    if !exists(c, r#"SELECT 1 AS one FROM "tags" WHERE "tags"."user_id" = ? LIMIT ?"#, &[Value::Integer(user.id), Value::Integer(1)])? {
        return Ok(vec![]);
    }
    Ok(tags_of(c, r#"SELECT "tags".* FROM "tags" WHERE "tags"."user_id" = ? ORDER BY "tags"."name" ASC"#, &[Value::Integer(user.id)])?
        .iter()
        .map(TagView::from)
        .collect())
}

/// Pagy's parameters: the query string (and form body) only.
fn pagy_params(ctx: &Context<'_>) -> Params {
    crate::params::parse_query(&ctx.request.query).unwrap_or(Params(vec![]))
}

/// `respond_to` with html and json for set_note's not-found answer.
fn not_found(c: &Controller<'_>) -> Action {
    let formats = mime::request_formats(c.ctx).map_err(|_| Halt::Failure(Failure::NotAcceptable))?;
    match mime::negotiate(&formats, &["html", "json"]) {
        Some("html") => Err(Halt::Response(c.redirect_to("/notes", Some(("alert", "Note not found.")))?)),
        Some(_) => Err(Halt::Response(c.json(404, br#"{"error":"Note not found"}"#.to_vec()))),
        None => Err(Failure::NotAcceptable.into()),
    }
}

/// `editable_by?`: the owner, or a read-write share.
pub fn editable(c: &Connection, note: &NotesRow, user: &UsersRow) -> db::rusqlite::Result<bool> {
    if note.user_id == user.id {
        return Ok(true);
    }
    exists(
        c,
        r#"SELECT 1 AS one FROM "shares" WHERE "shares"."note_id" = ? AND "shares"."user_id" = ? AND "shares"."permission" = ? LIMIT ?"#,
        &[Value::Integer(note.id), Value::Integer(user.id), Value::Integer(0), Value::Integer(1)],
    )
}

pub fn notes(state: &State, ctx: &Context<'_>, action: &str) -> Result<Response, Failure> {
    let mut c = Controller::new(state, ctx);
    finish((|| -> Action {
        c.before_actions(true)?;
        c.require_login()?;
        let user = c.current_user()?.cloned().ok_or(Failure::Internal)?;
        let note = if MEMBER.contains(&action) {
            match crate::controllers::find_note(state, ctx, &user)? {
                Some(note) => Some(note),
                None => return not_found(&c),
            }
        } else {
            None
        };
        if let Some(note) = &note
            && EDIT.contains(&action)
            && !state.db.read(|db| editable(db, note, &user))?
        {
            return c.redirect_to(&format!("/notes/{}", note.id), Some(("alert", "You don't have permission to edit this note.")));
        }
        match (action, note) {
            ("index", _) => index(&mut c, &user),
            ("search", _) => search(&mut c, &user),
            ("trash", _) => trash(&mut c, &user),
            ("new", _) => {
                let note = crate::api_write::blank_note(&user);
                let tags = state.db.read(|db| user_tags(db, &user))?;
                c.render(false, |view| views::note_form(view, &note, false, &tags, &[], &[], 200))
            }
            ("edit", Some(note)) => {
                let (tags, checked) = state.db.read(|db| form_tags(db, &note, &user))?;
                c.render(false, |view| views::note_form(view, &note, true, &tags, &checked, &[], 200))
            }
            ("show", Some(note)) => show(&mut c, &user, &note),
            ("export", Some(note)) => Ok(export(&c, &note)),
            _ => Err(Failure::NotImplemented.into()),
        }
    })())
}

/// The form's tags, and which of them `note.tags.include?` (one query each).
pub fn form_tags(c: &Connection, note: &NotesRow, user: &UsersRow) -> db::rusqlite::Result<(Vec<TagView>, Vec<i64>)> {
    let tags = user_tags(c, user)?;
    let mut checked = Vec::new();
    for tag in &tags {
        if exists(
            c,
            r#"SELECT 1 AS one FROM "tags" INNER JOIN "note_tags" ON "tags"."id" = "note_tags"."tag_id" WHERE "note_tags"."note_id" = ? AND "tags"."id" = ? LIMIT ?"#,
            &[Value::Integer(note.id), Value::Integer(tag.id), Value::Integer(1)],
        )? {
            checked.push(tag.id);
        }
    }
    Ok((tags, checked))
}

/// The index page's data.
pub struct IndexPage {
    pub filter: Option<String>,
    pub tag: Option<String>,
    pub tags: Vec<TagView>,
    pub cards: Vec<Card>,
    pub nav: Option<String>,
}

fn index(c: &mut Controller<'_>, user: &UsersRow) -> Action {
    let (state, ctx) = (c.state, c.ctx);
    let params = ctx.params().map_err(Failure::from)?;
    let filter = params.str("filter");
    let mut listing = Listing {
        from: String::new(),
        conditions: ACCESSIBLE.into(),
        binds: vec![Value::Integer(user.id), Value::Integer(user.id)],
        order: r#""notes"."updated_at" DESC"#,
    };
    let (scope, binds): (&str, Vec<i64>) = match filter {
        Some("pinned") => (r#" AND "notes"."pinned" = ? AND "notes"."trashed" = ?"#, vec![1, 0]),
        Some("archived") => (r#" AND "notes"."archived" = ? AND "notes"."trashed" = ?"#, vec![1, 0]),
        Some("trash") => (r#" AND "notes"."trashed" = ?"#, vec![1]),
        _ => (r#" AND "notes"."trashed" = ? AND "notes"."archived" = ?"#, vec![0, 0]),
    };
    listing.conditions.push_str(scope);
    listing.binds.extend(binds.into_iter().map(Value::Integer));
    if !params.blank("tag") {
        let tag = match params.get("tag") {
            Some(Param::Str(name)) => state.db.read(|db| {
                db.prepare_cached(r#"SELECT "tags".* FROM "tags" WHERE "tags"."user_id" = ? AND "tags"."name" = ? LIMIT ?"#)?
                    .query_row((user.id, name, 1), rows::tag)
                    .optional()
            })?,
            _ => None,
        };
        if let Some(tag) = tag {
            listing.from = r#" INNER JOIN "note_tags" ON "note_tags"."note_id" = "notes"."id""#.into();
            listing.conditions.push_str(r#" AND "note_tags"."tag_id" = ?"#);
            listing.binds.push(Value::Integer(tag.id));
        }
    }
    let page = Pagy::resolve_page(&pagy_params(ctx));
    let now = Timestamp::now();
    let page_data = state.db.read(|db| {
        let pagy = Pagy::new(listing.count(db)?, page);
        let tags = user_tags(db, user)?;
        let cards = if listing.page_empty(db, &pagy)? {
            vec![]
        } else {
            listing.page(db, &pagy)?.iter().map(|n| card(db, n, user, now)).collect::<Result<Vec<_>, _>>()?
        };
        let nav = (pagy.pages() > 1 && !cards.is_empty()).then(|| pagy.series_nav(&ctx.request.path, &pagy_params(ctx)));
        Ok(IndexPage { filter: params.get("filter").map(Param::to_ruby_s), tag: params.get("tag").map(Param::to_ruby_s), tags, cards, nav })
    })?;
    c.render(false, |view| views::notes_index(view, &page_data))
}

/// The search page's data: None when there is no query.
pub struct SearchPage {
    pub q: Option<String>,
    pub count: i64,
    pub cards: Vec<Card>,
    pub nav: Option<String>,
}

fn search(c: &mut Controller<'_>, user: &UsersRow) -> Action {
    let (state, ctx) = (c.state, c.ctx);
    let params = ctx.params().map_err(Failure::from)?;
    let q = (!params.blank("q")).then(|| params.get("q").map(Param::to_ruby_s).unwrap_or_default());
    let now = Timestamp::now();
    let page_data = match &q {
        None => SearchPage { q: None, count: 0, cards: vec![], nav: None },
        Some(q) => {
            let terms: Vec<String> = ruby::split_whitespace(q).map(|t| format!("\"{}\"", t.replace('"', "\"\""))).collect();
            if terms.is_empty() {
                // Note.search returns `none`: no queries.
                SearchPage { q: Some(q.clone()), count: 0, cards: vec![], nav: None }
            } else {
                let listing = Listing {
                    from: String::new(),
                    conditions: format!(
                        r#"{ACCESSIBLE} AND (id IN (SELECT rowid FROM notes_search_index WHERE notes_search_index MATCH ?)) AND "notes"."trashed" = ?"#
                    ),
                    binds: vec![Value::Integer(user.id), Value::Integer(user.id), Value::Text(terms.join(" ")), Value::Integer(0)],
                    order: r#""notes"."updated_at" DESC"#,
                };
                let page = Pagy::resolve_page(&pagy_params(ctx));
                state.db.read(|db| {
                    let pagy = Pagy::new(listing.count(db)?, page);
                    let count = listing.page_count(db, &pagy)?;
                    let cards = listing.page(db, &pagy)?.iter().map(|n| card(db, n, user, now)).collect::<Result<Vec<_>, _>>()?;
                    let nav = (pagy.pages() > 1 && !cards.is_empty()).then(|| pagy.series_nav(&ctx.request.path, &pagy_params(ctx)));
                    Ok(SearchPage { q: Some(q.clone()), count, cards, nav })
                })?
            }
        }
    };
    c.render(false, |view| views::notes_search(view, &page_data))
}

/// `trash`: the page is counted and loaded, but there is no template: a
/// browser's GET gets MissingExactTemplate (406), anything else 204.
fn trash(c: &mut Controller<'_>, user: &UsersRow) -> Action {
    let ctx = c.ctx;
    let listing = Listing {
        from: String::new(),
        conditions: r#""notes"."user_id" = ? AND "notes"."trashed" = ?"#.into(),
        binds: vec![Value::Integer(user.id), Value::Integer(1)],
        order: r#""notes"."pinned" DESC, "notes"."updated_at" DESC"#,
    };
    let page = Pagy::resolve_page(&pagy_params(ctx));
    c.state.db.read(|db| listing.count(db).map(|count| Pagy::new(count, page)))?;
    let formats = mime::request_formats(ctx).map_err(|_| Halt::Failure(Failure::NotAcceptable))?;
    let xhr = ctx.request.header("x-requested-with").is_some_and(|v| v.to_ascii_lowercase().contains("xmlhttprequest"));
    let html_first = formats.first() == Some(&mime::Format::Type("html"));
    if ctx.request.method == "GET" && html_first && !xhr {
        return Err(Failure::NotAcceptable.into());
    }
    let mut response = Response::new(204, "", vec![]);
    response.headers.clear();
    c.plain_headers(&mut response);
    Ok(response)
}

/// The show page's data.
pub struct ShowPage {
    pub note: NotesRow,
    pub owner: bool,
    pub editable: bool,
    pub shared_by: Option<String>,
    pub tags: Vec<TagView>,
    pub lines: Vec<(usize, Line)>,
    pub body_html: String,
    pub attachments: Vec<AttachmentView>,
    pub shares: Vec<ShareView>,
    pub created_ago: String,
    pub updated_ago: String,
}

pub struct AttachmentView {
    pub id: i64,
    pub filename: String,
    pub href: String,
}

pub struct ShareView {
    pub id: i64,
    pub name: String,
    pub email: String,
}

fn show(c: &mut Controller<'_>, user: &UsersRow, note: &NotesRow) -> Action {
    let state = c.state;
    let now = Timestamp::now();
    let page = state.db.read(|db| -> db::rusqlite::Result<ShowPage> {
        let owner = note.user_id == user.id;
        let shared_by = if owner { None } else { user_by_id(db, note.user_id)?.map(|u| u.name) };
        let tags = if tags_any(db, note.id)? {
            tags_of(db, r#"SELECT "tags".* FROM "tags" INNER JOIN "note_tags" ON "tags"."id" = "note_tags"."tag_id" WHERE "note_tags"."note_id" = ?"#, &[Value::Integer(note.id)])?
                .iter()
                .map(TagView::from)
                .collect()
        } else {
            vec![]
        };
        let (lines, body_html) = if note.checklist {
            (lines_chomp(note.body.as_deref().unwrap_or("")).into_iter().map(|l| if ruby::strip(l).is_empty() { Line::Blank } else { checklist_line(l) }).enumerate().collect(), String::new())
        } else {
            (vec![], markdown::render_markdown(note.body.as_deref().unwrap_or("")))
        };
        let attachments = if attachments_any(db, note.id)? { attachments(db, &state.blobs, note.id)? } else { vec![] };
        let editable = editable(db, note, user)?;
        let shares = if owner { shares(db, note.id)? } else { vec![] };
        Ok(ShowPage {
            note: note.clone(),
            owner,
            editable,
            shared_by,
            tags,
            lines,
            body_html,
            attachments,
            shares,
            created_ago: ago(&note.created_at, now),
            updated_ago: ago(&note.updated_at, now),
        })
    })?;
    c.render(false, |view| views::notes_show(view, &page))
}

/// `@note.attachments.each` with each blob loaded for its filename.
fn attachments(
    db: &Connection,
    verifier: &rails_compat::message::ActiveStorageVerifier,
    note_id: i64,
) -> db::rusqlite::Result<Vec<AttachmentView>> {
    let list: Vec<(i64, i64)> = db
        .prepare_cached(
            r#"SELECT "active_storage_attachments".* FROM "active_storage_attachments" WHERE "active_storage_attachments"."record_id" = ? AND "active_storage_attachments"."record_type" = ? AND "active_storage_attachments"."name" = ?"#,
        )?
        .query_map((note_id, "Note", "attachments"), |r| Ok((r.get::<_, i64>("id")?, r.get::<_, i64>("blob_id")?)))?
        .collect::<Result<_, _>>()?;
    let mut out = Vec::new();
    for (id, blob_id) in list {
        let filename: Option<String> = db
            .prepare_cached(r#"SELECT "active_storage_blobs".* FROM "active_storage_blobs" WHERE "active_storage_blobs"."id" = ? LIMIT ?"#)?
            .query_row((blob_id, 1), |r| r.get("filename"))
            .optional()?;
        let filename = filename.unwrap_or_default();
        out.push(AttachmentView { id, href: rails_compat::message::blob_path(verifier, blob_id, &filename), filename });
    }
    Ok(out)
}

/// `@note.shares.includes(:user)`, when there are any.
fn shares(db: &Connection, note_id: i64) -> db::rusqlite::Result<Vec<ShareView>> {
    if !exists(db, r#"SELECT 1 AS one FROM "shares" WHERE "shares"."note_id" = ? LIMIT ?"#, &[Value::Integer(note_id), Value::Integer(1)])?
    {
        return Ok(vec![]);
    }
    let shares: Vec<(i64, i64)> = db
        .prepare_cached(r#"SELECT "shares".* FROM "shares" WHERE "shares"."note_id" = ?"#)?
        .query_map([note_id], |r| Ok((r.get::<_, i64>("id")?, r.get::<_, i64>("user_id")?)))?
        .collect::<Result<_, _>>()?;
    let mut ids: Vec<i64> = Vec::new();
    for (_, u) in &shares {
        if !ids.contains(u) {
            ids.push(*u);
        }
    }
    let sql = if ids.len() == 1 {
        r#"SELECT "users".* FROM "users" WHERE "users"."id" = ?"#.to_string()
    } else {
        format!(r#"SELECT "users".* FROM "users" WHERE {}"#, db::in_list(r#""users"."id""#, ids.len()))
    };
    let users: Vec<UsersRow> = db.prepare_cached(&sql)?.query_map(params_from_iter(ids.iter()), rows::user)?.collect::<Result<_, _>>()?;
    Ok(shares
        .into_iter()
        .filter_map(|(id, u)| users.iter().find(|x| x.id == u).map(|x| ShareView { id, name: x.name.clone(), email: x.email.clone() }))
        .collect())
}

/// `send_data @note.to_markdown, filename:, type: "text/markdown"`.
fn export(c: &Controller<'_>, note: &NotesRow) -> Response {
    let title = present(note.title.as_deref()).unwrap_or("untitled");
    let mut response = Response::new(200, "text/markdown", crate::controllers::to_markdown(note).into_bytes());
    c.headers(&mut response);
    response.set("content-disposition", content_disposition("attachment", &format!("{title}.md")));
    response.set("content-transfer-encoding", "binary");
    response
}

/// ActionDispatch::Http::ContentDisposition.format.
pub fn content_disposition(disposition: &str, filename: &str) -> String {
    // ascii_filename: I18n.transliterate (non-ASCII to "?"), `"` and `\`
    // escaped; utf8_filename: percent-encoded outside [A-Za-z0-9!#$&+.^_`|~-].
    let ascii: String = filename.chars().map(|c| if c.is_ascii() { c } else { '?' }).collect();
    let ascii = ascii.replace('\\', "\\\\").replace('"', "\\\"");
    let mut utf8 = String::new();
    for &b in filename.as_bytes() {
        if b.is_ascii_alphanumeric() || b"!#$&+.^_`|~-".contains(&b) {
            utf8.push(b as char);
        } else {
            utf8.push_str(&format!("%{b:02X}"));
        }
    }
    format!("{disposition}; filename=\"{ascii}\"; filename*=UTF-8''{utf8}")
}
