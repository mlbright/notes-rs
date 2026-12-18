//! The HTTP server: the app behind axum, with the recurring jobs and the
//! background workers. main.rs runs it on BIND:PORT; tests run it on an
//! ephemeral port.

use std::net::SocketAddr;
use std::sync::Arc;

use crate::state::State;
use crate::{analysis, jobs, web};
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{ConnectInfo, State as AxumState};
use axum::http::{HeaderName, HeaderValue, Request, Response, StatusCode};

/// The largest request body the Port reads: ten attachments at the
/// controllers' 25 MB limit, with room for the form around them.
const MAX_BODY: usize = 256 * 1024 * 1024;

/// A request refused before it reaches the app, logged like any other.
fn refuse(status: StatusCode, parts: &axum::http::request::Parts, cause: &str) -> Response<Body> {
    crate::log::error(format!("{} {}: {cause}", parts.method, parts.uri.path()));
    crate::log::request(parts.method.as_str(), parts.uri.path(), status.as_u16(), std::time::Duration::ZERO, None);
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
        crate::log::error(format!("the request handler panicked: {error}"));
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

/// Serves the app on `listener` until `shutdown` completes, then lets the
/// requests in flight finish. Starts the recurring jobs and the background
/// workers first.
pub async fn serve(
    listener: tokio::net::TcpListener,
    state: Arc<State>,
    shutdown: impl std::future::Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    // EmbedPassagesJob survives a restart in Solid Queue's database; the
    // Port's requests do not, so it catches up on starting.
    state.embedding.notify();
    jobs::start(state.clone());
    // AnalyzeJob too: blobs attached but not analyzed are picked up.
    analysis::Worker::start(state.clone());
    let app = Router::new().fallback(handle).with_state(state);
    axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).with_graceful_shutdown(shutdown).await
}
