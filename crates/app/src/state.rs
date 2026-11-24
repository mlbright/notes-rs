//! Process-wide state: configuration, the database, the query embedder
//! (loaded on first use, like the Reference's) and Rack::Attack's counters.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use retrieval::embedder::{Embedder, Kind, Unavailable};

use crate::web::{Request, Response};

/// Where the Production State is and how the Port serves it.
#[derive(Clone, Debug)]
pub struct Config {
    /// The Reference's `web/storage`: databases and Active Storage files.
    pub storage: PathBuf,
    /// The Reference's `web/vendor/models`.
    pub models: PathBuf,
    /// The ONNX Runtime shared library (vendor/onnxruntime).
    pub onnxruntime: PathBuf,
    /// The Rails app's `public` directory: static files and precompiled
    /// assets.
    pub public: PathBuf,
    /// APP_HOST: the only Host accepted, when set.
    pub app_host: Option<String>,
    /// SECRET_KEY_BASE: the Rails app's, so sessions carry over both ways.
    pub secret_key_base: String,
    pub bind: String,
    pub port: u16,
}

impl Config {
    /// From the environment, as the Port's unit sets it.
    pub fn from_env() -> Result<Config, String> {
        let var = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
        let storage = var("NOTES_STORAGE").ok_or("NOTES_STORAGE must name the Rails app's storage directory")?;
        let models = var("NOTES_MODELS").ok_or("NOTES_MODELS must name the Rails app's vendor/models directory")?;
        let onnxruntime = var("ORT_DYLIB_PATH").ok_or("ORT_DYLIB_PATH must name libonnxruntime.so")?;
        let public = var("NOTES_PUBLIC").ok_or("NOTES_PUBLIC must name the Rails app's public directory")?;
        let secret_key_base = var("SECRET_KEY_BASE").ok_or("SECRET_KEY_BASE must be the Rails app's secret_key_base")?;
        let port = var("PORT").unwrap_or_else(|| "7070".into()).parse().map_err(|_| "PORT must be a number")?;
        Ok(Config {
            storage: storage.into(),
            models: models.into(),
            onnxruntime: onnxruntime.into(),
            public: public.into(),
            app_host: var("APP_HOST"),
            secret_key_base,
            bind: var("BIND").unwrap_or_else(|| "127.0.0.1".into()),
            port,
        })
    }
}

pub struct State {
    pub config: Config,
    pub db: std::sync::Arc<db::Database>,
    pub embedding: crate::embedding::Worker,
    /// Blob analysis (ActiveStorage::AnalyzeJob); its thread starts with
    /// the server.
    pub analysis: crate::analysis::Worker,
    pub limiter: Limiter,
    /// The `_web_session` cookie's cipher.
    pub cookies: rails_compat::message::CookieCipher,
    /// The precompiled assets' digests.
    pub assets: crate::html::Assets,
    /// `ActiveStorage.verifier`, for signed blob ids.
    pub blobs: rails_compat::message::ActiveStorageVerifier,
    /// Thruster's response cache, which the Port stands in for.
    pub thruster_cache: crate::web::ThrusterCache,
    /// `RetrievalSweepJob.last_run_at`, kept in memory (decision 6).
    pub last_sweep_at: Mutex<Option<rails_compat::time::Timestamp>>,
    query_embedder: Mutex<Option<Result<std::sync::Arc<Embedder>, String>>>,
}

impl State {
    pub fn new(config: Config) -> Result<State, String> {
        let db = std::sync::Arc::new(db::Database::open(&config.storage, 4).map_err(|e| format!("could not open the database: {e}"))?);
        let embedding = crate::embedding::Worker::start(db.clone(), config.models.clone(), config.onnxruntime.clone());
        let cookies = rails_compat::message::CookieCipher::new(&config.secret_key_base);
        let assets = crate::html::Assets::load(&config.public)?;
        let blobs = rails_compat::message::ActiveStorageVerifier::new(&config.secret_key_base);
        Ok(State {
            config,
            db,
            embedding,
            analysis: crate::analysis::Worker::new(),
            limiter: Limiter::default(),
            cookies,
            assets,
            blobs,
            thruster_cache: Default::default(),
            last_sweep_at: Mutex::new(None),
            query_embedder: Mutex::new(None),
        })
    }

    /// The query embedder, loaded on first use. Once loading fails it is not
    /// retried, as the Reference's memoized pipeline is not.
    pub fn query_embedder(&self) -> Result<std::sync::Arc<Embedder>, Unavailable> {
        let mut slot = self.query_embedder.lock().unwrap_or_else(|e| e.into_inner());
        slot.get_or_insert_with(|| {
            Embedder::load(&self.config.models, &self.config.onnxruntime, Kind::Query).map(std::sync::Arc::new).map_err(|e| e.0)
        })
        .clone()
        .map_err(Unavailable)
    }
}

/// config/initializers/rack_attack.rb: 3000 requests per 5 minutes per IP
/// and per bearer token under /api/. Rack::Attack counts in fixed windows of
/// `epoch / period` and stops at the first throttle that is over its limit.
#[derive(Default)]
pub struct Limiter {
    counts: Mutex<HashMap<String, u64>>,
}

const LIMIT: u64 = 3_000;
const PERIOD: u64 = 300;

impl Limiter {
    pub fn check(&self, request: &Request) -> Option<Response> {
        if !request.path.starts_with("/api/") {
            return None;
        }
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let window = now / PERIOD;
        let token = rails_compat::ruby::last_field(request.header("authorization")).map(str::to_string);
        let discriminators = [("api/ip", Some(client_ip(request))), ("api/token", token)];
        let mut counts = self.counts.lock().unwrap_or_else(|e| e.into_inner());
        counts.retain(|key, _| key.starts_with(&format!("{window}:")));
        for (name, discriminator) in discriminators {
            let Some(discriminator) = discriminator else { continue };
            let count = counts.entry(format!("{window}:{name}:{discriminator}")).or_insert(0);
            *count += 1;
            if *count > LIMIT {
                return Some(Response::new(429, "application/json", br#"{"error":"Rate limit exceeded. Retry later."}"#.to_vec()));
            }
        }
        None
    }
}

/// Rack's trusted proxies: loopback, private ranges, unique-local IPv6.
fn trusted(ip: &str) -> bool {
    let ip = ip.trim().to_ascii_lowercase();
    ip == "127.0.0.1"
        || ip == "::1"
        || ip == "localhost"
        || ip.starts_with("unix")
        || ip.starts_with("10.")
        || ip.starts_with("192.168.")
        || (ip.starts_with("172.") && ip.split('.').nth(1).and_then(|o| o.parse::<u8>().ok()).is_some_and(|o| (16..=31).contains(&o)))
        || (ip.starts_with("fd")
            && ip.len() > 4
            && ip.as_bytes()[2].is_ascii_hexdigit()
            && ip.as_bytes()[3].is_ascii_hexdigit()
            && ip.as_bytes()[4] == b':')
}

/// Rack::Request#ip.
pub fn client_ip(request: &Request) -> String {
    let remote: Vec<&str> = request.remote_ip.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
    if let Some(external) = remote.iter().rev().find(|ip| !trusted(ip)) {
        return external.to_string();
    }
    let forwarded: Vec<&str> =
        request.header("x-forwarded-for").map(|h| h.split(',').map(str::trim).filter(|s| !s.is_empty()).collect()).unwrap_or_default();
    if !forwarded.is_empty() {
        return forwarded.iter().rev().find(|ip| !trusted(ip)).or(forwarded.first()).map(|s| s.to_string()).unwrap_or_default();
    }
    remote.first().map(|s| s.to_string()).unwrap_or_default()
}
