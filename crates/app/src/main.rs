//! The Port's server: binds BIND:PORT (127.0.0.1:7070 by default) and serves
//! the notes app from the Production State named by NOTES_STORAGE, with the
//! recurring jobs in process. `notes task purge|sweep` runs one job instead, and
//! `notes user add|password` manages accounts.

use std::net::SocketAddr;
use std::sync::Arc;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{ConnectInfo, State as AxumState};
use axum::http::{HeaderName, HeaderValue, Request, Response, StatusCode};
use notes::jobs;
use notes::operator;
use notes::state::{Config, State};
use notes::web;

/// The largest request body the Port reads: ten attachments at the
/// controllers' 25 MB limit, with room for the form around them.
const MAX_BODY: usize = 256 * 1024 * 1024;

/// A request refused before it reaches the app, logged like any other.
fn refuse(status: StatusCode, parts: &axum::http::request::Parts, cause: &str) -> Response<Body> {
    notes::log::error(format!("{} {}: {cause}", parts.method, parts.uri.path()));
    notes::log::request(parts.method.as_str(), parts.uri.path(), status.as_u16(), std::time::Duration::ZERO, None);
    let mut out = Response::new(Body::from(status.canonical_reason().unwrap_or("").to_string()));
    *out.status_mut() = status;
    out.headers_mut().insert("content-type", HeaderValue::from_static("text/plain; charset=utf-8"));
    out
}

async fn handle(
    AxumState(state): AxumState<Arc<State>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request<Body>,
) -> Response<Body> {
    let (parts, body) = request.into_parts();
    // Bodies are read into memory, so they are bounded (Puma spools to disk
    // instead): a larger one is refused before it is read.
    let declared = parts.headers.get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse::<u64>().ok());
    if declared.is_some_and(|n| n > MAX_BODY as u64) {
        return refuse(StatusCode::PAYLOAD_TOO_LARGE, &parts, "the body is over the limit");
    }
    let body = match to_bytes(body, MAX_BODY).await {
        Ok(bytes) => bytes.to_vec(),
        // Over the limit without a declared length (chunked), or cut short.
        Err(error) if declared.is_none() => return refuse(StatusCode::PAYLOAD_TOO_LARGE, &parts, &error.to_string()),
        Err(error) => return refuse(StatusCode::BAD_REQUEST, &parts, &error.to_string()),
    };
    let mut headers: Vec<(String, String)> = Vec::new();
    for (name, value) in &parts.headers {
        let value = String::from_utf8_lossy(value.as_bytes()).into_owned();
        match headers.iter_mut().find(|(k, _)| k == name.as_str()) {
            Some((_, existing)) => {
                existing.push_str(", ");
                existing.push_str(&value);
            }
            None => headers.push((name.as_str().to_string(), value)),
        }
    }
    let request = web::Request {
        method: parts.method.as_str().to_string(),
        path: parts.uri.path().to_string(),
        query: parts.uri.query().unwrap_or("").to_string(),
        headers,
        body,
        remote_ip: peer.ip().to_string(),
        original_method: None,
    };
    let response = tokio::task::spawn_blocking(move || web::handle(&state, request)).await.unwrap_or_else(|error| {
        notes::log::error(format!("the request handler panicked: {error}"));
        web::Response { status: 500, headers: vec![("content-type".into(), "text/html; charset=UTF-8".into())], body: vec![] }
    });
    let chunked = response.headers.iter().any(|(k, v)| k == "transfer-encoding" && v == "chunked");
    let body = if chunked {
        // Let hyper chunk it: a stream of unknown length.
        Body::from_stream(futures_util::stream::once(
            async move { Ok::<_, std::convert::Infallible>(axum::body::Bytes::from(response.body)) },
        ))
    } else {
        Body::from(response.body)
    };
    let mut out = Response::new(body);
    *out.status_mut() = StatusCode::from_u16(response.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    for (name, value) in response.headers {
        if name == "transfer-encoding" || (chunked && name == "content-length") {
            continue;
        }
        if let (Ok(name), Ok(value)) = (HeaderName::from_bytes(name.as_bytes()), HeaderValue::from_str(&value)) {
            out.headers_mut().append(name, value);
        }
    }
    out
}

/// `notes task purge|sweep` runs one recurring job against NOTES_STORAGE
/// and waits for the embedding it queues, as `bin/rails runner
/// 'RetrievalSweepJob.perform_now'` would with a job worker running.
fn task(name: &str) -> Result<(), Box<dyn std::error::Error>> {
    let task = jobs::Task::from_name(name).ok_or("usage: notes task purge|sweep")?;
    let state = State::new(Config::from_env()?)?;
    let line = task.run(&state)?;
    eprintln!("{line}");
    if !state.embedding.wait_idle(std::time::Duration::from_secs(600)) {
        return Err("embedding did not finish in 10 minutes".into());
    }
    Ok(())
}

/// `notes user add|password` against the database in NOTES_STORAGE; the app
/// may be running.
fn user(command: &str, email: &str, rest: &[&str]) -> Result<(), Box<dyn std::error::Error>> {
    let storage = std::env::var_os("NOTES_STORAGE").ok_or("NOTES_STORAGE must name the storage directory")?;
    let db = db::Database::open(std::path::Path::new(&storage), 1)?;
    match (command, rest) {
        ("password", []) => {
            operator::set_password(&db, email, &operator::read_password()?)?;
            eprintln!("{email} has a new password");
        }
        ("add", [name]) | ("add", [name, "admin"]) => {
            operator::add(&db, email, name, rest.len() == 2, &operator::read_password()?)?;
            eprintln!("{email} can now sign in");
        }
        _ => return Err("usage: notes user password EMAIL | notes user add EMAIL NAME [admin]".into()),
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        [] => serve(),
        ["task", name] => task(name),
        ["user", command @ ("add" | "password"), email, rest @ ..] => user(command, email, rest),
        _ => Err("usage: notes [task purge|sweep | user password EMAIL | user add EMAIL NAME [admin]]".into()),
    }
}

#[tokio::main]
async fn serve() -> Result<(), Box<dyn std::error::Error>> {
    jobs::check_zone()?;
    let config = Config::from_env()?;
    let address = format!("{}:{}", config.bind, config.port);
    let state = Arc::new(State::new(config)?);
    // EmbedPassagesJob survives a restart in Solid Queue's database; the
    // Port's requests do not, so it catches up on starting.
    state.embedding.notify();
    jobs::start(state.clone());
    // AnalyzeJob too: blobs attached but not analyzed are picked up.
    notes::analysis::Worker::start(state.clone());
    let app = Router::new().fallback(handle).with_state(state);
    let listener = tokio::net::TcpListener::bind(&address).await?;
    eprintln!("notes: listening on {address}");
    axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).with_graceful_shutdown(shutdown()).await?;
    Ok(())
}

/// SIGTERM (systemd's stop) or SIGINT: stop accepting, let in-flight
/// requests finish, as Puma does. Background work (embedding, analysis, the
/// recurring tasks) is rebuilt from database state on the next start, so it
/// may stop between transactions.
async fn shutdown() {
    use tokio::signal::unix::{SignalKind, signal};
    let mut terminate = match signal(SignalKind::terminate()) {
        Ok(stream) => stream,
        Err(_) => {
            let _ = tokio::signal::ctrl_c().await;
            return;
        }
    };
    tokio::select! {
        _ = terminate.recv() => {}
        _ = tokio::signal::ctrl_c() => {}
    }
    eprintln!("notes: shutting down, finishing requests in flight");
}
