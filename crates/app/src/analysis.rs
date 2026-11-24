//! In-process blob analysis (decision 6), in place of the Reference's
//! ActiveStorage::AnalyzeJob: after an attach commits, one worker thread
//! analyzes every attached image, video or audio blob not yet analyzed, in
//! id order, and merges what it finds into the blob's metadata with
//! `analyzed: true`, touching the blob's notes, as `blob.analyze` does.
//!
//! Images go through libvips (ImageAnalyzer::Vips: width and height,
//! swapped for an EXIF orientation that rotates), loaded at run time as
//! ruby-vips loads it, with its untrusted loaders blocked as Active Storage
//! blocks them; without libvips the metadata is empty, as without the gem. Video and audio go through `ffprobe` on PATH (VideoAnalyzer,
//! AudioAnalyzer); without it the metadata is empty too. Like the job, the
//! analyzer reads a copy of the file named `ActiveStorage-<id>-…<ext>` in
//! the temporary directory, checked against the blob's checksum. A blob
//! whose analysis fails (a missing file, a checksum mismatch, output Ruby
//! would raise on) stays unanalyzed and is not retried until a restart.

use std::collections::HashSet;
use std::ffi::{CString, c_char, c_int, c_void};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use base64::Engine;
use md5::Digest;
use serde_json::{Map, Value};

use crate::state::State;
use crate::uploads::{Blob, blob_row, merged_metadata};

pub struct Worker {
    shared: Arc<Shared>,
}

#[derive(Default)]
struct Shared {
    progress: Mutex<Progress>,
    changed: Condvar,
}

#[derive(Default, Clone, Copy)]
struct Progress {
    requested: u64,
    completed: u64,
}

impl Worker {
    /// The thread starts once the state exists (it needs the database and
    /// the storage root); see [`Worker::run`].
    pub fn new() -> Worker {
        Worker { shared: Arc::new(Shared::default()) }
    }

    /// `ActiveStorage::AnalyzeJob.perform_later`.
    pub fn notify(&self) {
        let mut progress = self.shared.progress.lock().unwrap_or_else(|e| e.into_inner());
        progress.requested += 1;
        self.shared.changed.notify_all();
    }

    /// Waits until every pass requested before the call has finished, or
    /// the timeout passes; returns whether it finished.
    pub fn wait_idle(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut progress = self.shared.progress.lock().unwrap_or_else(|e| e.into_inner());
        let target = progress.requested;
        while progress.completed < target {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            progress = self.shared.changed.wait_timeout(progress, left).unwrap_or_else(|e| e.into_inner()).0;
        }
        true
    }

    /// Starts the worker thread for the process's state, with one pass for
    /// blobs left unanalyzed when the process last stopped.
    pub fn start(state: Arc<State>) {
        let shared = state.analysis.shared.clone();
        std::thread::Builder::new()
            .name("analysis".into())
            .spawn(move || {
                let mut failed = HashSet::new();
                analyze_pending(&state, &mut failed);
                loop {
                    let target = {
                        let mut progress = shared.progress.lock().unwrap_or_else(|e| e.into_inner());
                        while progress.completed == progress.requested {
                            progress = shared.changed.wait(progress).unwrap_or_else(|e| e.into_inner());
                        }
                        progress.requested
                    };
                    analyze_pending(&state, &mut failed);
                    let mut progress = shared.progress.lock().unwrap_or_else(|e| e.into_inner());
                    progress.completed = target;
                    shared.changed.notify_all();
                }
            })
            .expect("start the analysis thread");
    }
}

impl Default for Worker {
    fn default() -> Worker {
        Worker::new()
    }
}

fn analyze_pending(state: &State, failed: &mut HashSet<i64>) {
    let mut last_id = 0_i64;
    loop {
        let batch: Result<Vec<Blob>, _> = state.db.read(|c| {
            c.prepare_cached(
                r#"SELECT "active_storage_blobs".* FROM "active_storage_blobs" WHERE "active_storage_blobs"."id" > ? AND substr("active_storage_blobs"."content_type", 1, 5) IN ('image', 'video', 'audio') AND (json_extract("active_storage_blobs"."metadata", '$.analyzed') IS NULL OR json_extract("active_storage_blobs"."metadata", '$.analyzed') IN (0, 'false')) AND EXISTS (SELECT 1 FROM "active_storage_attachments" WHERE "active_storage_attachments"."blob_id" = "active_storage_blobs"."id") ORDER BY "active_storage_blobs"."id" ASC LIMIT 32"#,
            )?
            .query_map([last_id], blob_row)?
            .collect()
        });
        let batch = match batch {
            Ok(batch) => batch,
            Err(e) => {
                eprintln!("analysis: {e}");
                return;
            }
        };
        let Some(last) = batch.last() else { return };
        last_id = last.id;
        for blob in batch {
            if failed.contains(&blob.id) {
                continue;
            }
            match analyze(state, &blob) {
                Ok(extra) => {
                    let mut extra = extra;
                    extra.insert("analyzed".into(), Value::Bool(true));
                    if let Err(e) = crate::uploads::write_metadata(state, blob.id, &merged_metadata(blob.metadata.as_deref(), extra)) {
                        eprintln!("analysis: blob {}: {e:?}", blob.id);
                        failed.insert(blob.id);
                    }
                }
                Err(e) => {
                    eprintln!("analysis: blob {}: {e}", blob.id);
                    failed.insert(blob.id);
                }
            }
        }
    }
}

/// The analyzer's metadata for one blob.
fn analyze(state: &State, blob: &Blob) -> Result<Map<String, Value>, String> {
    let content_type = blob.content_type.as_deref().unwrap_or("");
    let copy = TempCopy::new(state, blob)?;
    if content_type.starts_with("image") {
        Ok(image_metadata(&copy.path))
    } else if content_type.starts_with("video") {
        match ffprobe(&copy.path)? {
            Some(probe) => video_metadata(&probe),
            None => Ok(Map::new()),
        }
    } else {
        match ffprobe(&copy.path)? {
            Some(probe) => audio_metadata(&probe),
            None => Ok(Map::new()),
        }
    }
}

/// `blob.open(tmpdir: Dir.tmpdir)`: the file copied to a tempfile named
/// like Ruby's, verified against the checksum, removed when dropped.
struct TempCopy {
    path: PathBuf,
}

impl TempCopy {
    fn new(state: &State, blob: &Blob) -> Result<TempCopy, String> {
        let data = std::fs::read(crate::uploads::path_for(state, &blob.key)).map_err(|e| format!("FileNotFoundError: {e}"))?;
        let checksum = base64::engine::general_purpose::STANDARD.encode(md5::Md5::digest(&data));
        if blob.checksum.as_deref() != Some(checksum.as_str()) {
            return Err("IntegrityError".into());
        }
        let ext = extname(&String::from_utf8_lossy(&blob.filename)).to_string();
        let mut random = [0u8; 6];
        crate::session::random_bytes(&mut random);
        let suffix: String = random.iter().map(|b| format!("{b:02x}")).collect();
        let path = std::env::temp_dir().join(format!("ActiveStorage-{}-{}-{suffix}{ext}", blob.id, std::process::id()));
        std::fs::write(&path, &data).map_err(|e| format!("tempfile: {e}"))?;
        Ok(TempCopy { path })
    }
}

impl Drop for TempCopy {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Ruby's `File.extname` (a trailing dot is an extension of ".").
fn extname(name: &str) -> &str {
    let base = name.rsplit('/').next().unwrap_or("");
    let trimmed = base.trim_start_matches('.');
    match trimmed.rfind('.') {
        Some(i) => &trimmed[i..],
        None => "",
    }
}

// --- Images ------------------------------------------------------------

struct Vips {
    _lib: libloading::Library,
    new_from_file: unsafe extern "C" fn(*const c_char, ...) -> *mut c_void,
    width: unsafe extern "C" fn(*const c_void) -> c_int,
    height: unsafe extern "C" fn(*const c_void) -> c_int,
    get_as_string: unsafe extern "C" fn(*const c_void, *const c_char, *mut *mut c_char) -> c_int,
    unref: unsafe extern "C" fn(*mut c_void),
    free: unsafe extern "C" fn(*mut c_void),
    error_clear: unsafe extern "C" fn(),
}

/// libvips as ruby-vips finds it on Linux (`libvips.so.42`), initialized
/// once; None when it is not installed.
fn vips() -> Option<&'static Vips> {
    static VIPS: OnceLock<Option<Vips>> = OnceLock::new();
    VIPS.get_or_init(|| {
        // SAFETY: the symbols are libvips's and GLib's C API, called with
        // their documented signatures; the library stays loaded for the
        // process (it is held in the static).
        unsafe {
            let lib = libloading::Library::new("libvips.so.42").ok()?;
            let init = *lib.get::<unsafe extern "C" fn(*const c_char) -> c_int>(b"vips_init\0").ok()?;
            let argv0 = CString::new("notes").ok()?;
            if init(argv0.as_ptr()) != 0 {
                return None;
            }
            // Active Storage 8.1.3.1 disables libvips's unfuzzed loaders on
            // boot (`Vips.block_untrusted(true)`; it refuses to boot without
            // libvips 8.13's call for it): SVG, BMP, JPEG XL and the like
            // load nothing, so record no width or height.
            let block_untrusted = *lib.get::<unsafe extern "C" fn(c_int)>(b"vips_block_untrusted_set\0").ok()?;
            block_untrusted(1);
            Some(Vips {
                new_from_file: *lib.get(b"vips_image_new_from_file\0").ok()?,
                width: *lib.get(b"vips_image_get_width\0").ok()?,
                height: *lib.get(b"vips_image_get_height\0").ok()?,
                get_as_string: *lib.get(b"vips_image_get_as_string\0").ok()?,
                unref: *lib.get(b"g_object_unref\0").ok()?,
                free: *lib.get(b"g_free\0").ok()?,
                error_clear: *lib.get(b"vips_error_clear\0").ok()?,
                _lib: lib,
            })
        }
    })
    .as_ref()
}

/// ImageAnalyzer::Vips#metadata: `Vips::Image.new_from_file(path, access:
/// :sequential)`; empty when libvips is missing or cannot load the file.
fn image_metadata(path: &Path) -> Map<String, Value> {
    let mut out = Map::new();
    let Some(vips) = vips() else { return out };
    let Ok(name) = CString::new(path.as_os_str().as_encoded_bytes()) else { return out };
    // SAFETY: see `vips`; the image is unreferenced once read, and strings
    // libvips returns are freed with g_free.
    unsafe {
        const SEQUENTIAL: c_int = 1;
        let image = (vips.new_from_file)(name.as_ptr(), c"access".as_ptr(), SEQUENTIAL, std::ptr::null::<c_char>());
        if image.is_null() {
            (vips.error_clear)();
            return out;
        }
        let (width, height) = ((vips.width)(image), (vips.height)(image));
        let mut orientation: *mut c_char = std::ptr::null_mut();
        let rotated = if (vips.get_as_string)(image, c"exif-ifd0-Orientation".as_ptr(), &mut orientation) == 0 && !orientation.is_null() {
            let text = std::ffi::CStr::from_ptr(orientation).to_string_lossy().into_owned();
            (vips.free)(orientation.cast());
            ["Right-top", "Left-bottom", "Top-right", "Bottom-left"].iter().any(|r| text.contains(r))
        } else {
            (vips.error_clear)();
            false
        };
        (vips.unref)(image);
        let (width, height) = if rotated { (height, width) } else { (width, height) };
        out.insert("width".into(), Value::from(width));
        out.insert("height".into(), Value::from(height));
    }
    out
}

// --- Video and audio ---------------------------------------------------

/// `ffprobe -print_format json -show_streams -show_format -v error PATH`,
/// parsed; None when ffprobe is not installed. Output that is not JSON is
/// an error, as JSON.parse raises.
fn ffprobe(path: &Path) -> Result<Option<Value>, String> {
    let output = match std::process::Command::new("ffprobe")
        .args(["-print_format", "json", "-show_streams", "-show_format", "-v", "error"])
        .arg(path)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::inherit())
        .output()
    {
        Ok(output) => output,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("ffprobe: {e}")),
    };
    serde_json::from_slice(&output.stdout).map(Some).map_err(|e| format!("JSON::ParserError: {e}"))
}

fn stream<'a>(probe: &'a Value, kind: &str) -> Option<&'a Map<String, Value>> {
    probe
        .get("streams")?
        .as_array()?
        .iter()
        .filter_map(Value::as_object)
        .find(|s| s.get("codec_type").and_then(Value::as_str) == Some(kind))
}

/// Ruby's `Float(x)` for a JSON value: numbers, and strings Ruby accepts.
fn ruby_float(v: &Value) -> Result<f64, String> {
    match v {
        Value::Number(n) => n.as_f64().ok_or_else(|| "Float".to_string()),
        Value::String(s) => crate::note_write::ruby_float(s).ok_or_else(|| format!("ArgumentError: Float({s:?})")),
        other => Err(format!("TypeError: Float({other})")),
    }
}

/// Ruby's `Integer(x)` for a JSON value.
fn ruby_integer(v: &Value) -> Result<i64, String> {
    match v {
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_f64().filter(|f| f.is_finite()).map(|f| f.trunc() as i64))
            .ok_or_else(|| "FloatDomainError".to_string()),
        Value::String(s) => match rails_compat::ruby::parse_integer(s) {
            Some(rails_compat::ruby::Integer::Small(n)) => Ok(n),
            _ => Err(format!("ArgumentError: Integer({s:?})")),
        },
        other => Err(format!("TypeError: Integer({other})")),
    }
}

/// A Float as ActiveSupport's JSON encoder writes it (`Float#to_s`).
fn float(f: f64) -> Value {
    serde_json::from_str(&crate::params::ruby_float(f)).unwrap_or(Value::Null)
}

fn present(v: Option<&Value>) -> Option<&Value> {
    v.filter(|v| !v.is_null())
}

/// VideoAnalyzer#metadata.
fn video_metadata(probe: &Value) -> Result<Map<String, Value>, String> {
    let empty = Map::new();
    let video = stream(probe, "video").unwrap_or(&empty);
    let audio = stream(probe, "audio");
    let container = probe.get("format").and_then(Value::as_object).unwrap_or(&empty);
    let tags = video.get("tags").and_then(Value::as_object);
    let angle = if let Some(rotate) = tags.and_then(|t| present(t.get("rotate"))) {
        Some(ruby_integer(rotate)?)
    } else {
        let matrix = video.get("side_data_list").and_then(Value::as_array).and_then(|list| {
            list.iter().filter_map(Value::as_object).find(|d| d.get("side_data_type").and_then(Value::as_str) == Some("Display Matrix"))
        });
        match matrix.and_then(|m| present(m.get("rotation"))) {
            Some(rotation) => Some(ruby_integer(rotation)?),
            None => None,
        }
    };
    let aspect = match present(video.get("display_aspect_ratio")) {
        Some(descriptor) => {
            let text = descriptor.as_str().ok_or("NoMethodError: split")?;
            let mut terms = text.splitn(2, ':');
            let numerator = ruby_integer(&Value::String(terms.next().unwrap_or("").into()))?;
            let denominator = match terms.next() {
                Some(d) => ruby_integer(&Value::String(d.into()))?,
                None => return Err("TypeError: Integer(nil)".into()),
            };
            (numerator != 0).then_some((numerator, denominator))
        }
        None => None,
    };
    let rotated = matches!(angle, Some(90 | 270 | -90 | -270));
    let encoded_width = present(video.get("width")).map(ruby_float).transpose()?;
    let encoded_height = present(video.get("height")).map(ruby_float).transpose()?;
    let scale = aspect.map(|(n, d)| d as f64 / n as f64);
    let computed_height = match (encoded_width, scale) {
        (Some(w), Some(s)) => Some(w * s),
        _ => None,
    };
    let (width, height) =
        if rotated { (computed_height.or(encoded_height), encoded_width) } else { (encoded_width, computed_height.or(encoded_height)) };
    let duration = match present(video.get("duration")).or_else(|| present(container.get("duration"))) {
        Some(d) => Some(ruby_float(d)?),
        None => None,
    };
    let mut out = Map::new();
    if let Some(w) = width {
        out.insert("width".into(), float(w));
    }
    if let Some(h) = height {
        out.insert("height".into(), float(h));
    }
    if let Some(d) = duration {
        out.insert("duration".into(), float(d));
    }
    if let Some(a) = angle {
        out.insert("angle".into(), Value::from(a));
    }
    if let Some((n, d)) = aspect {
        out.insert("display_aspect_ratio".into(), Value::Array(vec![Value::from(n), Value::from(d)]));
    }
    out.insert("audio".into(), Value::Bool(audio.is_some_and(|a| !a.is_empty())));
    out.insert("video".into(), Value::Bool(!video.is_empty()));
    Ok(out)
}

/// AudioAnalyzer#metadata.
fn audio_metadata(probe: &Value) -> Result<Map<String, Value>, String> {
    let empty = Map::new();
    let audio = stream(probe, "audio").unwrap_or(&empty);
    let mut out = Map::new();
    if let Some(d) = present(audio.get("duration")) {
        out.insert("duration".into(), float(ruby_float(d)?));
    }
    if let Some(b) = present(audio.get("bit_rate")) {
        out.insert("bit_rate".into(), Value::from(ruby_integer(b)?));
    }
    if let Some(s) = present(audio.get("sample_rate")) {
        out.insert("sample_rate".into(), Value::from(ruby_integer(s)?));
    }
    if let Some(t) = present(audio.get("tags")) {
        // Hash(tags): an object as it is, an empty array as {}.
        match t {
            Value::Object(_) => {
                out.insert("tags".into(), t.clone());
            }
            Value::Array(a) if a.is_empty() => {
                out.insert("tags".into(), Value::Object(Map::new()));
            }
            _ => return Err("TypeError: Hash(tags)".into()),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn video_metadata_follows_the_analyzer() {
        let probe = json!({"streams": [
            {"codec_type": "video", "width": 1920, "height": 1080, "display_aspect_ratio": "16:9", "duration": "5.005000", "tags": {"rotate": "90"}},
            {"codec_type": "audio"}
        ], "format": {"duration": "6.0"}});
        let m = video_metadata(&probe).unwrap();
        assert_eq!(
            serde_json::to_string(&m).unwrap(),
            r#"{"width":1080.0,"height":1920.0,"duration":5.005,"angle":90,"display_aspect_ratio":[16,9],"audio":true,"video":true}"#
        );
        let m = video_metadata(&json!({})).unwrap();
        assert_eq!(serde_json::to_string(&m).unwrap(), r#"{"audio":false,"video":false}"#);
    }

    #[test]
    fn extname_is_rubys() {
        assert_eq!(extname("foo."), ".");
        assert_eq!(extname(".bashrc"), "");
        assert_eq!(extname("a.tar.gz"), ".gz");
        assert_eq!(extname("..x"), "");
    }
}
