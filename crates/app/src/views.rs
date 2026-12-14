//! The Askama views (templates/, mirroring those of the Rails app it replaced).

use askama::Template;

use crate::html::{Page, View};

/// `name[0].upcase`.
pub fn initial(name: &str) -> String {
    name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default()
}

#[derive(Template)]
#[template(path = "layouts/application.html")]
struct Layout<'a, 'r> {
    view: &'a View<'r>,
    body: &'a str,
    notice: Option<String>,
    alert: Option<String>,
}

/// layouts/application.html.erb around a rendered view (the file ends with
/// a newline, which Askama drops).
pub fn layout(view: &View<'_>, body: &str, flash: (Option<String>, Option<String>)) -> askama::Result<String> {
    Layout { view, body, notice: flash.0, alert: flash.1 }.render().map(|html| html + "\n")
}

#[derive(Template)]
#[template(path = "layouts/turbo_rails/frame.html")]
struct FrameLayout<'a, 'r> {
    view: &'a View<'r>,
    body: &'a str,
}

/// turbo-rails' layouts/turbo_rails/frame.html.erb.
pub fn frame_layout(view: &View<'_>, body: &str) -> askama::Result<String> {
    FrameLayout { view, body }.render().map(|html| html + "\n")
}

#[derive(Template)]
#[template(path = "sessions/new.html")]
struct SessionsNew<'a, 'r> {
    view: &'a View<'r>,
}

pub fn sessions_new(view: &View<'_>, status: u16) -> Result<Page, crate::web::Failure> {
    let body = SessionsNew { view }.render().map_err(|_| crate::web::Failure::Internal)?;
    Ok(Page { status, body })
}

use crate::notes_html::{IndexPage, SearchPage, ShowPage, TagView};

fn paged(status: u16, body: askama::Result<String>) -> Result<Page, crate::web::Failure> {
    Ok(Page { status, body: body.map_err(|_| crate::web::Failure::Internal)? })
}

#[derive(Template)]
#[template(path = "notes/index.html")]
struct NotesIndex<'a, 'r> {
    view: &'a View<'r>,
    page: &'a IndexPage,
}

pub fn notes_index(view: &View<'_>, data: &IndexPage) -> Result<Page, crate::web::Failure> {
    paged(200, NotesIndex { view, page: data }.render())
}

#[derive(Template)]
#[template(path = "notes/search.html")]
#[allow(dead_code)] // the card partial does not read the view
struct NotesSearch<'a, 'r> {
    view: &'a View<'r>,
    page: &'a SearchPage,
}

pub fn notes_search(view: &View<'_>, data: &SearchPage) -> Result<Page, crate::web::Failure> {
    paged(200, NotesSearch { view, page: data }.render())
}

#[derive(Template)]
#[template(path = "notes/show.html")]
struct NotesShow<'a, 'r> {
    view: &'a View<'r>,
    page: &'a ShowPage,
}

pub fn notes_show(view: &View<'_>, data: &ShowPage) -> Result<Page, crate::web::Failure> {
    paged(200, NotesShow { view, page: data }.render())
}

#[derive(Template)]
#[template(path = "notes/_form.html")]
struct NoteForm<'a, 'r> {
    view: &'a View<'r>,
    note: &'a db::generated::NotesRow,
    persisted: bool,
    tags: &'a [TagView],
    checked: &'a [i64],
    errors: &'a [String],
    action: String,
    method: &'static str,
    /// ActionView's field_error_proc wraps the body field when it has errors.
    body_error: bool,
}

/// notes/new and notes/edit (both render the form partial).
pub fn note_form(
    view: &View<'_>,
    note: &db::generated::NotesRow,
    persisted: bool,
    tags: &[TagView],
    checked: &[i64],
    errors: &[String],
    status: u16,
) -> Result<Page, crate::web::Failure> {
    let (action, method) = if persisted { (format!("/notes/{}", note.id), "patch") } else { ("/notes".to_string(), "post") };
    let body_error = errors.iter().any(|e| e.starts_with("Body "));
    paged(status, NoteForm { view, note, persisted, tags, checked, errors, action, method, body_error }.render())
}

#[derive(Template)]
#[template(path = "notes/_checklist_stream.html")]
struct ChecklistStream<'a, 'r> {
    view: &'a View<'r>,
    note_id: i64,
    lines: &'a [(usize, crate::notes_html::Line)],
}

/// notes/_checklist_body.html.erb on its own (the Turbo Stream replace).
pub fn checklist_body(view: &View<'_>, note_id: i64, lines: &[(usize, crate::notes_html::Line)]) -> Result<String, crate::web::Failure> {
    ChecklistStream { view, note_id, lines }.render().map(|html| html + "\n").map_err(|_| crate::web::Failure::Internal)
}

use crate::other_html::{Dashboard, TagDraft, TagItem, VersionView};

/// `value.presence || default`.
pub fn presence_or<'a>(value: Option<&'a str>, default: &'a str) -> &'a str {
    value.filter(|v| !rails_compat::ruby::is_blank(v)).unwrap_or(default)
}

/// `color_field`'s value: the attribute when it holds a colour
/// (`/#[0-9a-fA-F]{6}/`, down-cased), else "#000000".
pub fn color_value(value: Option<&str>) -> String {
    let v = value.unwrap_or("");
    let found = v.as_bytes().windows(7).any(|w| w[0] == b'#' && w[1..].iter().all(u8::is_ascii_hexdigit));
    if found { v.to_lowercase() } else { "#000000".into() }
}

fn new_tag() -> TagDraft {
    TagDraft { id: None, name: None, color: None, errors: vec![], name_error: false, color_error: false }
}

#[derive(Template)]
#[template(path = "tags/index.html")]
struct TagsIndex<'a, 'r> {
    view: &'a View<'r>,
    items: &'a [TagItem],
    tag: TagDraft,
}

pub fn tags_index(view: &View<'_>, items: &[TagItem]) -> Result<Page, crate::web::Failure> {
    paged(200, TagsIndex { view, items, tag: new_tag() }.render())
}

#[derive(Template)]
#[template(path = "tags/create.html")]
struct TagsCreate<'a, 'r> {
    view: &'a View<'r>,
    item: &'a TagItem,
    tag: TagDraft,
}

/// tags/create.turbo_stream.erb.
pub fn tags_create_stream(view: &View<'_>, item: &TagItem) -> Result<String, crate::web::Failure> {
    TagsCreate { view, item, tag: new_tag() }.render().map(|h| h + "\n").map_err(|_| crate::web::Failure::Internal)
}

#[derive(Template)]
#[template(path = "tags/_form.html")]
struct TagFormPartial<'a, 'r> {
    view: &'a View<'r>,
    tag: &'a TagDraft,
}

pub fn tag_form(view: &View<'_>, tag: &TagDraft) -> Result<String, crate::web::Failure> {
    TagFormPartial { view, tag }.render().map(|h| h + "\n").map_err(|_| crate::web::Failure::Internal)
}

#[derive(Template)]
#[template(path = "tags/edit.html")]
struct TagEdit<'a, 'r> {
    view: &'a View<'r>,
    tag: &'a TagDraft,
    tag_id: i64,
}

pub fn tag_edit(view: &View<'_>, tag: &TagDraft, status: u16) -> Result<Page, crate::web::Failure> {
    paged(status, TagEdit { view, tag, tag_id: tag.id.unwrap_or_default() }.render())
}

#[derive(Template)]
#[template(path = "note_versions/index.html")]
struct VersionsIndex<'a, 'r> {
    view: &'a View<'r>,
    note_id: i64,
    versions: &'a [VersionView],
}

pub fn versions_index(view: &View<'_>, note_id: i64, versions: &[VersionView]) -> Result<Page, crate::web::Failure> {
    paged(200, VersionsIndex { view, note_id, versions }.render())
}

#[derive(Template)]
#[template(path = "note_versions/show.html")]
struct VersionShow<'a, 'r> {
    view: &'a View<'r>,
    note_id: i64,
    version: &'a VersionView,
    html: &'a str,
}

pub fn version_show(view: &View<'_>, note_id: i64, version: &VersionView, html: &str) -> Result<Page, crate::web::Failure> {
    paged(200, VersionShow { view, note_id, version, html }.render())
}

#[derive(Template)]
#[template(path = "admin/dashboard.html")]
struct AdminDashboard<'a, 'r> {
    view: &'a View<'r>,
    data: &'a Dashboard,
}

pub fn admin_dashboard(view: &View<'_>, data: &Dashboard) -> Result<Page, crate::web::Failure> {
    paged(200, AdminDashboard { view, data }.render())
}

#[derive(Template)]
#[template(path = "passwords/edit.html")]
struct PasswordEdit<'a, 'r> {
    view: &'a View<'r>,
    has_password: bool,
}

pub fn password_edit(view: &View<'_>, status: u16) -> Result<Page, crate::web::Failure> {
    let has_password = view.user.as_ref().and_then(|u| u.password_digest.as_deref()).is_some_and(|d| !rails_compat::ruby::is_blank(d));
    paged(status, PasswordEdit { view, has_password }.render())
}

#[derive(Template)]
#[template(path = "session_timeouts/edit.html")]
struct TimeoutEdit<'a, 'r> {
    view: &'a View<'r>,
    current: i64,
}

pub fn timeout_edit(view: &View<'_>, current: i64, status: u16) -> Result<Page, crate::web::Failure> {
    paged(status, TimeoutEdit { view, current }.render())
}
