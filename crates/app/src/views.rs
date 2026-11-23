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
