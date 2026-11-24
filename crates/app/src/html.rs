//! The HTML side of the app: ApplicationController's callback chain, the
//! helpers the views use, and rendering a view inside the layout.
//!
//! ApplicationController's before actions, in Rails' order:
//! 1. `verify_authenticity_token` (`protect_from_forgery with: :exception`,
//!    added to ActionController::Base before the app's callbacks);
//! 2. `allow_browser versions: :modern` (406 page);
//! 3. `check_session_timeout` (unless the controller skips it);
//!
//! then the controller's own. Views render first and the layout around
//! them, as in Rails. Views are Askama templates mirroring the ERB ones
//! (templates/), escaped as `ERB::Util.html_escape` escapes.

use std::collections::HashMap;
use std::fmt;
use std::path::Path;

use db::generated::UsersRow;
use db::rows;
use db::rusqlite::OptionalExtension;
use rails_compat::csrf;
use rails_compat::useragent::{self, Outcome};
use serde_json::Value;

use crate::mime::{self, Format};
use crate::session;
use crate::state::State;
use crate::web::{Context, DEFAULT_HEADERS, Failure, Response};

/// `ERB::Util.html_escape`: `& < > " '` as `&amp; &lt; &gt; &quot; &#39;`.
#[derive(Clone, Copy, Debug, Default)]
pub struct RailsHtml;

impl askama::filters::Escaper for RailsHtml {
    fn write_escaped_str<W: fmt::Write>(&self, mut dest: W, string: &str) -> fmt::Result {
        let mut last = 0;
        for (i, b) in string.bytes().enumerate() {
            let entity = match b {
                b'&' => "&amp;",
                b'<' => "&lt;",
                b'>' => "&gt;",
                b'"' => "&quot;",
                b'\'' => "&#39;",
                _ => continue,
            };
            dest.write_str(&string[last..i])?;
            dest.write_str(entity)?;
            last = i + 1;
        }
        dest.write_str(&string[last..])
    }
}

/// `h(text)`.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    askama::filters::Escaper::write_escaped_str(&RailsHtml, &mut out, text).expect("writing to a String");
    out
}

/// The precompiled assets (`public/assets/.manifest.json`): logical path to
/// digested path.
#[derive(Debug, Default)]
pub struct Assets {
    digested: HashMap<String, String>,
}

/// `stylesheet_link_tag :app`: app/assets' stylesheets, in Propshaft's
/// order (HTML Parity checks the rendered tags against the Reference).
pub const APP_STYLESHEETS: &[&str] = &["application.css", "tailwind.css"];

/// config/importmap.rb's pins, in order: (name, logical path).
pub const IMPORTMAP: &[(&str, &str)] = &[
    ("application", "application.js"),
    ("@hotwired/turbo-rails", "turbo.min.js"),
    ("@hotwired/stimulus", "stimulus.min.js"),
    ("@hotwired/stimulus-loading", "stimulus-loading.js"),
    ("controllers/application", "controllers/application.js"),
    ("controllers/checklist_controller", "controllers/checklist_controller.js"),
    ("controllers/dropdown_controller", "controllers/dropdown_controller.js"),
    ("controllers/editor_controller", "controllers/editor_controller.js"),
    ("controllers/hello_controller", "controllers/hello_controller.js"),
    ("controllers", "controllers/index.js"),
];

impl Assets {
    pub fn load(public: &Path) -> Result<Assets, String> {
        let path = public.join("assets/.manifest.json");
        let text = std::fs::read_to_string(&path).map_err(|e| format!("could not read {}: {e} (run assets:precompile)", path.display()))?;
        let manifest: HashMap<String, Value> = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        let digested = manifest
            .into_iter()
            .filter_map(|(logical, entry)| entry.get("digested_path").and_then(Value::as_str).map(|d| (logical, d.to_string())))
            .collect();
        let assets = Assets { digested };
        for logical in APP_STYLESHEETS.iter().copied().chain(IMPORTMAP.iter().map(|(_, l)| *l)) {
            assets.path(logical).map_err(|_| format!("the asset manifest has no {logical}"))?;
        }
        Ok(assets)
    }

    /// `asset_path(logical)`.
    pub fn path(&self, logical: &str) -> Result<String, Failure> {
        self.digested.get(logical).map(|d| format!("/assets/{d}")).ok_or(Failure::Internal)
    }

    /// `stylesheet_link_tag :app, "data-turbo-track": "reload"`.
    pub fn stylesheet_tags(&self) -> String {
        APP_STYLESHEETS
            .iter()
            .map(|l| {
                format!("<link rel=\"stylesheet\" href=\"{}\" data-turbo-track=\"reload\" />", escape(&self.path(l).unwrap_or_default()))
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The Link header `stylesheet_link_tag` adds (preload_links_header).
    pub fn preload_links(&self) -> String {
        APP_STYLESHEETS
            .iter()
            .map(|l| format!("<{}>; rel=preload; as=style; nopush", self.path(l).unwrap_or_default()))
            .collect::<Vec<_>>()
            .join(",")
    }

    /// `javascript_importmap_tags`.
    pub fn importmap_tags(&self) -> String {
        let imports: Vec<String> = IMPORTMAP
            .iter()
            .map(|(name, l)| {
                format!(
                    "    {}: {}",
                    serde_json::to_string(name).unwrap(),
                    serde_json::to_string(&self.path(l).unwrap_or_default()).unwrap()
                )
            })
            .collect();
        let mut out = format!(
            "<script type=\"importmap\" data-turbo-track=\"reload\">{{\n  \"imports\": {{\n{}\n  }}\n}}</script>\n",
            imports.join(",\n")
        );
        for (_, l) in IMPORTMAP {
            out.push_str(&format!("<link rel=\"modulepreload\" href=\"{}\">\n", escape(&self.path(l).unwrap_or_default())));
        }
        out.push_str("<script type=\"module\">import \"application\"</script>");
        out
    }
}

/// What the views read: the request, the signed-in user and the session's
/// CSRF token (loaded before rendering, as the layout always asks for it).
pub struct View<'r> {
    pub state: &'r State,
    pub ctx: &'r Context<'r>,
    pub user: Option<UsersRow>,
    token: csrf::Token,
}

impl View<'_> {
    fn pad() -> [u8; csrf::TOKEN_LENGTH] {
        let mut pad = [0_u8; csrf::TOKEN_LENGTH];
        session::random_bytes(&mut pad);
        pad
    }

    /// The masked per-form token for a form's action and method.
    pub fn form_token(&self, action: &str, method: &str) -> String {
        self.token.masked(Some((action, method)), Self::pad())
    }

    /// `csrf_meta_tags`.
    pub fn csrf_meta_tags(&self) -> String {
        format!(
            "<meta name=\"csrf-param\" content=\"authenticity_token\" />\n<meta name=\"csrf-token\" content=\"{}\" />",
            self.token.masked(None, Self::pad())
        )
    }

    pub fn stylesheet_tags(&self) -> String {
        self.state.assets.stylesheet_tags()
    }

    pub fn importmap_tags(&self) -> String {
        self.state.assets.importmap_tags()
    }

    /// `params[name]` as a string (`to_s`), when given.
    pub fn param(&self, name: &str) -> Option<String> {
        let params = self.ctx.params().ok()?;
        match params.get(name)? {
            crate::params::Param::Nil => None,
            p => Some(p.to_ruby_s()),
        }
    }

    /// `params[name] == value` for a String parameter.
    pub fn param_is(&self, name: &str, value: &str) -> bool {
        self.ctx.params().ok().is_some_and(|p| p.str(name) == Some(value))
    }

    /// `params[name].blank?`.
    pub fn param_blank(&self, name: &str) -> bool {
        self.ctx.params().map(|p| p.blank(name)).unwrap_or(true)
    }

    /// `params[name]` when it is a String.
    pub fn param_str(&self, name: &str) -> Option<String> {
        self.ctx.params().ok().and_then(|p| p.str(name).map(str::to_string))
    }

    /// `params[name]` is given at all (even empty).
    pub fn has_param(&self, name: &str) -> bool {
        self.ctx.params().ok().is_some_and(|p| p.get(name).is_some_and(|v| *v != crate::params::Param::Nil))
    }

    /// `current_page?(path)` for a path without a query: GET or HEAD, and the
    /// request path (unescaped, one trailing slash dropped).
    pub fn current_page(&self, path: &str) -> bool {
        if !matches!(self.ctx.request.method.as_str(), "GET" | "HEAD") {
            return false;
        }
        let request = routes::unescape(&self.ctx.request.path);
        let request = if request != "/" { request.strip_suffix('/').unwrap_or(&request).to_string() } else { request };
        request == path
    }
}

/// A rendered page and its status, before the layout.
pub struct Page {
    pub status: u16,
    pub body: String,
}

/// The ApplicationController a request runs through.
pub struct Controller<'r> {
    pub state: &'r State,
    pub ctx: &'r Context<'r>,
    user: Option<Option<UsersRow>>,
}

/// An early response from a callback, or a failure.
pub enum Halt {
    Response(Response),
    Failure(Failure),
}

impl From<Failure> for Halt {
    fn from(f: Failure) -> Halt {
        Halt::Failure(f)
    }
}

impl From<db::rusqlite::Error> for Halt {
    fn from(_: db::rusqlite::Error) -> Halt {
        Halt::Failure(Failure::Internal)
    }
}

pub type Action = Result<Response, Halt>;

fn formats_or_406(ctx: &Context<'_>) -> Result<Vec<Format>, Halt> {
    mime::request_formats(ctx).map_err(|_| Halt::Failure(Failure::NotAcceptable))
}

impl<'r> Controller<'r> {
    pub fn new(state: &'r State, ctx: &'r Context<'r>) -> Controller<'r> {
        Controller { state, ctx, user: None }
    }

    /// `current_user`: `User.find_by(id: session[:user_id]) if session[:user_id]`.
    pub fn current_user(&mut self) -> Result<Option<&UsersRow>, Halt> {
        if self.user.is_none() {
            let id = self.ctx.session.borrow_mut().get("user_id")?;
            let user = match id.as_ref().and_then(user_id) {
                Some(id) => self.state.db.read(|c| {
                    c.prepare_cached(r#"SELECT "users".* FROM "users" WHERE "users"."id" = ? LIMIT ?"#)?
                        .query_row((id, 1), rows::user)
                        .optional()
                })?,
                None => None,
            };
            self.user = Some(user);
        }
        Ok(self.user.as_ref().and_then(Option::as_ref))
    }

    pub fn logged_in(&mut self) -> Result<bool, Halt> {
        Ok(self.current_user()?.is_some())
    }

    /// `verify_authenticity_token`: GET and HEAD pass; otherwise the Origin
    /// must be absent or the request's, and the form's `authenticity_token`
    /// or the X-CSRF-Token header must be valid for this session.
    pub fn verify_authenticity_token(&mut self) -> Result<(), Halt> {
        let request = self.ctx.request;
        if matches!(request.method.as_str(), "GET" | "HEAD") {
            return Ok(());
        }
        let base_url = format!("https://{}", self.ctx.host_with_port);
        let origin_ok = csrf::valid_origin(request.header("origin"), &base_url).map_err(|_| Failure::Unprocessable)?;
        if !origin_ok {
            return Err(Failure::Unprocessable.into());
        }
        let params = self.ctx.params().map_err(Failure::from)?;
        let token = self.ctx.session.borrow_mut().csrf()?;
        let candidates = [
            params.get("authenticity_token").and_then(|p| p.as_str()).map(str::to_string),
            request.header("x-csrf-token").map(str::to_string),
        ];
        let valid = candidates.iter().flatten().any(|t| token.valid(t, &request.path, &request.method));
        if valid { Ok(()) } else { Err(Failure::Unprocessable.into()) }
    }

    /// `allow_browser versions: :modern`: the 406 page for an old browser.
    pub fn allow_browser(&self) -> Result<(), Halt> {
        match useragent::check_modern(self.ctx.request.header("user-agent").map(str::as_bytes)) {
            Outcome::Allowed => Ok(()),
            Outcome::Raises => Err(Failure::Internal.into()),
            Outcome::Blocked => {
                let mut response = Response::new(406, "text/html; charset=utf-8", crate::pages::UNSUPPORTED_BROWSER.to_vec());
                self.headers(&mut response);
                Err(Halt::Response(response))
            }
        }
    }

    /// `check_session_timeout`.
    pub fn check_session_timeout(&mut self) -> Result<(), Halt> {
        let Some(timeout) = self.current_user()?.map(|u| u.session_timeout) else { return Ok(()) };
        let now = rails_compat::time::Timestamp::now();
        let last_seen = self.ctx.session.borrow_mut().get("last_seen_at")?;
        let expired = match &last_seen {
            Some(v) if !v.is_null() && *v != Value::Bool(false) => session::expired(v, timeout, now)?,
            _ => false,
        };
        if expired {
            self.ctx.session.borrow_mut().reset()?;
            return Err(Halt::Response(self.redirect_to("/login", Some(("alert", "Session expired. Please sign in again.")))?));
        }
        self.ctx.session.borrow_mut().set("last_seen_at", session::time_value(now))?;
        Ok(())
    }

    /// ApplicationController's chain; `timeout` is false for the actions
    /// that skip check_session_timeout.
    pub fn before_actions(&mut self, timeout: bool) -> Result<(), Halt> {
        self.verify_authenticity_token()?;
        self.allow_browser()?;
        if timeout {
            self.check_session_timeout()?;
        }
        Ok(())
    }

    /// `require_login`: HTML redirects to the sign-in page, JSON gets 401.
    pub fn require_login(&mut self) -> Result<(), Halt> {
        if self.logged_in()? {
            return Ok(());
        }
        let formats = formats_or_406(self.ctx)?;
        match mime::negotiate(&formats, &["html", "json"]) {
            Some("html") => Err(Halt::Response(self.redirect_to("/login", Some(("alert", "Please sign in to continue.")))?)),
            Some(_) => Err(Halt::Response(self.json(401, br#"{"error":"Unauthorized"}"#.to_vec()))),
            None => Err(Failure::NotAcceptable.into()),
        }
    }

    /// The controller response headers for a rendered response, with
    /// `Vary: Accept` where Rails negotiates on it (`_set_vary_header`).
    pub fn headers(&self, response: &mut Response) {
        self.plain_headers(response);
        if self.ctx.varies_on_accept() {
            response.set("vary", "Accept");
        }
    }

    /// The headers of a response nothing rendered (`redirect_to`, `head`).
    pub fn plain_headers(&self, response: &mut Response) {
        for (name, value) in DEFAULT_HEADERS {
            response.set(name, *value);
        }
    }

    pub fn json(&self, status: u16, body: Vec<u8>) -> Response {
        let mut response = Response::new(status, "application/json; charset=utf-8", body);
        self.headers(&mut response);
        response
    }

    /// `redirect_to path, notice:/alert:`: 302 to the absolute URL, no body.
    pub fn redirect_to(&self, path: &str, flash: Option<(&str, &str)>) -> Result<Response, Halt> {
        if let Some((key, message)) = flash {
            self.ctx.session.borrow_mut().flash()?.set(key, message);
        }
        let mut response = Response::new(302, "text/html; charset=utf-8", vec![]);
        self.plain_headers(&mut response);
        response.set("location", self.ctx.url(path));
        Ok(response)
    }

    /// The view context; loads the session's CSRF token, as the layout's
    /// `csrf_meta_tags` does.
    pub fn view(&mut self) -> Result<View<'r>, Halt> {
        let token = self.ctx.session.borrow_mut().csrf()?;
        let user = self.current_user()?.cloned();
        Ok(View { state: self.state, ctx: self.ctx, user, token })
    }

    /// `render` of an HTML view in its layout. ActionView finds the HTML
    /// template when the request accepts HTML, accepts anything, names no
    /// type Rails knows, or is a bare JavaScript request (LookupContext
    /// falls back from js to html). Otherwise an implicit render answers 406
    /// (UnknownFormat) and an explicit one 500 (MissingTemplate).
    pub fn render(&mut self, explicit: bool, page: impl FnOnce(&View<'_>) -> Result<Page, Failure>) -> Action {
        let formats = formats_or_406(self.ctx)?;
        let html = formats.is_empty() || formats == [Format::Type("js")] || mime::negotiate(&formats, &["html"]).is_some();
        if !html {
            return Err(if explicit { Failure::Internal } else { Failure::NotAcceptable }.into());
        }
        let view = self.view()?;
        let page = page(&view)?;
        // The js-to-html fallback finds templates, not layouts: a bare
        // JavaScript request gets the view alone.
        let bare = formats == [Format::Type("js")];
        // Turbo::Frames::FrameRequest: a frame request gets turbo_rails/frame.
        let frame = self.ctx.request.header("turbo-frame").is_some_and(|f| !rails_compat::ruby::is_blank(f));
        let html = if bare {
            Ok(page.body)
        } else if frame {
            crate::views::frame_layout(&view, &page.body)
        } else {
            let flash = if view.user.is_some() {
                let mut session = self.ctx.session.borrow_mut();
                let flash = session.flash()?;
                (flash.get("notice").map(str::to_string), flash.get("alert").map(str::to_string))
            } else {
                (None, None)
            };
            crate::views::layout(&view, &page.body, flash)
        }
        .map_err(|_| Failure::Internal)?;
        let mut response = Response::new(page.status, "text/html; charset=utf-8", html.into_bytes());
        self.headers(&mut response);
        if !frame && !bare {
            response.set("link", self.state.assets.preload_links());
        }
        Ok(response)
    }
}

/// A session's `user_id` as Active Record casts it for `find_by(id:)`.
fn user_id(value: &Value) -> Option<i64> {
    match value {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => match rails_compat::ruby::cast_integer(s)? {
            rails_compat::ruby::Integer::Small(n) => Some(n),
            rails_compat::ruby::Integer::Huge { .. } => None,
        },
        Value::Bool(_) | Value::Null => None,
        _ => None,
    }
}

/// Turns a controller's outcome into the pipeline's.
pub fn finish(outcome: Action) -> Result<Response, Failure> {
    match outcome {
        Ok(response) | Err(Halt::Response(response)) => Ok(response),
        Err(Halt::Failure(f)) => Err(f),
    }
}
