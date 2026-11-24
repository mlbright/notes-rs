//! The Askama views (templates/, mirroring reference/web/app/views).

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
