//! ActiveStorage::DirectUploadsController#create and DiskController#update:
//! a blob made before its file arrives, and the file PUT to the Disk
//! service's signed URL. Neither is used by the app's own pages, but the
//! engine routes are served, so they behave as Rails's do: the create
//! needs only a valid CSRF token (ActiveStorage::BaseController is not the
//! app's ApplicationController, so there is no sign-in or browser check),
//! the PUT only its token.

use serde_json::{Map, Value, json};

use crate::html::{Action, Controller, finish};
use crate::params::Param;
use crate::state::State;
use crate::uploads;
use crate::web::{Context, Failure, Response};

/// `ActiveStorage.service_urls_expire_in`.
const URLS_EXPIRE_IN: i64 = 300;
/// Blob::PROTECTED_METADATA, which `filter_metadata` drops.
const PROTECTED_METADATA: [&str; 3] = ["analyzed", "identified", "composed"];

/// A permitted scalar (`permitted_scalar?`) for the blob's attributes.
fn scalar(value: &Param) -> bool {
    matches!(value, Param::Str(_) | Param::Nil | Param::Int(_) | Param::BigInt(_) | Param::Float(_) | Param::Bool(_) | Param::File(_))
}

/// `permit_any_in_parameters` (a `metadata: {}` filter): scalars, arrays
/// and hashes, as JSON.
fn permit_any(value: &Param) -> Option<Value> {
    match value {
        Param::Nil => Some(Value::Null),
        Param::Str(s) => Some(json!(s)),
        Param::Int(n) => Some(json!(n)),
        Param::BigInt(digits) => serde_json::from_str(digits).ok(),
        Param::Float(f) => serde_json::from_str(&crate::params::ruby_float(*f)).ok(),
        Param::Bool(b) => Some(json!(b)),
        Param::Arr(items) => Some(Value::Array(items.iter().filter_map(permit_any).collect())),
        Param::Hash(pairs) => Some(Value::Object(pairs.iter().filter_map(|(k, v)| permit_any(v).map(|v| (k.clone(), v))).collect())),
        // An upload is a permitted scalar, but Rails would write its
        // `inspect` (with an object address); the Port refuses it.
        Param::File(_) => None,
    }
}

/// ActiveModel::Type::String's cast: `true` is "t", `false` "f".
fn cast_string(value: &Param) -> Result<Option<String>, Failure> {
    Ok(match value {
        Param::Nil => None,
        Param::Str(s) => Some(s.clone()),
        Param::Int(n) => Some(n.to_string()),
        Param::BigInt(digits) => Some(digits.clone()),
        Param::Float(f) => Some(crate::params::ruby_float(*f)),
        Param::Bool(true) => Some("t".into()),
        Param::Bool(false) => Some("f".into()),
        _ => return Err(Failure::Internal),
    })
}

/// ActiveModel::Type::Integer's cast for an 8-byte column; out of range
/// raises (ActiveModel::RangeError).
fn cast_integer(value: &Param) -> Result<Option<i64>, Failure> {
    Ok(match value {
        Param::Nil => None,
        Param::Int(n) => Some(*n),
        Param::Bool(b) => Some(i64::from(*b)),
        Param::Float(f) if f.is_finite() => Some(f.trunc() as i64),
        Param::Str(s) if rails_compat::ruby::is_blank(s) => None,
        Param::Str(s) => match rails_compat::ruby::to_i(s) {
            rails_compat::ruby::Integer::Small(n) => Some(n),
            rails_compat::ruby::Integer::Huge { .. } => return Err(Failure::Internal),
        },
        _ => return Err(Failure::Internal),
    })
}

/// DirectUploadsController#create.
pub fn create(state: &State, ctx: &Context<'_>) -> Result<Response, Failure> {
    let mut c = Controller::new(state, ctx);
    finish((|| -> Action {
        c.verify_authenticity_token()?;
        let params = ctx.params().map_err(Failure::from)?;
        // params.expect(blob: [:filename, :byte_size, :checksum,
        // :content_type, metadata: {}]): a hash with something permitted,
        // else ParameterMissing (400).
        let Some(Param::Hash(blob)) = params.get("blob") else { return Err(Failure::BadRequest.into()) };
        let mut args: Map<String, Value> = Map::new();
        let mut given: Vec<(&str, &Param)> = Vec::new();
        for (key, value) in blob {
            match key.as_str() {
                "filename" | "byte_size" | "checksum" | "content_type" if scalar(value) => given.push((key.as_str(), value)),
                "metadata" if matches!(value, Param::Hash(_)) => {
                    if let Some(m) = permit_any(value) {
                        args.insert("metadata".into(), m);
                    }
                }
                _ => {}
            }
        }
        if given.is_empty() && args.is_empty() {
            return Err(Failure::BadRequest.into());
        }
        let get = |k: &str| given.iter().find(|(key, _)| *key == k).map(|(_, v)| *v);
        // create_before_direct_upload!(filename:, byte_size:, checksum:):
        // a missing keyword is an ArgumentError.
        let (Some(filename), Some(byte_size), Some(checksum)) = (get("filename"), get("byte_size"), get("checksum")) else {
            return Err(Failure::Internal.into());
        };
        let filename = cast_string(filename)?;
        let byte_size = cast_integer(byte_size)?;
        let checksum = cast_string(checksum)?;
        let content_type = get("content_type").map(cast_string).transpose()?.flatten();
        // validates :checksum, presence: true (RecordInvalid, 422).
        if checksum.as_deref().is_none_or(rails_compat::ruby::is_blank) {
            return Err(Failure::Unprocessable.into());
        }
        // NOT NULL columns.
        let (Some(filename), Some(byte_size)) = (filename, byte_size) else { return Err(Failure::Internal.into()) };
        let metadata = match args.remove("metadata") {
            Some(Value::Object(mut m)) => {
                for key in PROTECTED_METADATA {
                    m.shift_remove(key);
                }
                Some(Value::Object(m))
            }
            _ => None,
        };
        let stored_metadata = metadata.as_ref().map(rails_compat::json::to_string);
        let (blob, created_at) =
            uploads::create_blob(state, &filename, content_type.as_deref(), stored_metadata.as_deref(), byte_size, checksum.as_deref())?;
        let token_data = json!({
            "key": blob.key,
            "content_type": content_type,
            "content_length": byte_size,
            "checksum": checksum,
            "service_name": "local",
        });
        let now = rails_compat::time::Timestamp::now();
        let expires = rails_compat::time::Timestamp { seconds: now.seconds + URLS_EXPIRE_IN, nanos: now.nanos };
        let token = state.blobs.generate(&rails_compat::json::to_string(&token_data), expires, "blob_token");
        let mut body = Map::new();
        body.insert("id".into(), json!(blob.id));
        body.insert("key".into(), json!(blob.key));
        body.insert("filename".into(), json!(blob.sanitized_filename()));
        body.insert("content_type".into(), json!(content_type));
        body.insert("metadata".into(), metadata.unwrap_or_else(|| Value::Object(Map::new())));
        body.insert("service_name".into(), json!("local"));
        body.insert("byte_size".into(), json!(byte_size));
        body.insert("checksum".into(), json!(checksum));
        body.insert("created_at".into(), json!(crate::controllers::json_time(&created_at)));
        body.insert("signed_id".into(), json!(state.blobs.signed_blob_id(blob.id)));
        body.insert(
            "direct_upload".into(),
            json!({
                "url": ctx.url(&format!("/rails/active_storage/disk/{token}")),
                "headers": { "Content-Type": content_type },
            }),
        );
        Ok(c.json(200, rails_compat::json::render_vec(&Value::Object(body))))
    })())
}

/// `token[:content_type] == request.content_mime_type`: the request's type
/// (before any `,` or `;`, stripped and lowercased) as Mime::Type#==
/// compares, its synonyms included; both absent compare equal.
fn same_type(token: Option<&str>, header: Option<&str>) -> bool {
    let requested = header.map(|h| h.split([',', ';']).next().unwrap_or("").trim().to_ascii_lowercase());
    match (token, requested) {
        (None, None) => true,
        (Some(token), Some(requested)) => {
            match crate::mime::SET.iter().find(|m| m.string == requested || m.synonyms.contains(&requested.as_str())) {
                Some(m) => m.string == token || m.synonyms.contains(&token),
                None => requested == token,
            }
        }
        _ => false,
    }
}

/// DiskController#update.
pub fn update(state: &State, ctx: &Context<'_>) -> Result<Response, Failure> {
    let head = |status: u16| {
        let mut response = Response::new(status, &crate::active_storage::head_type(ctx), vec![]);
        crate::active_storage::default_headers(&mut response);
        response
    };
    // `params[:encoded_token]` builds `params`, so a body Rails parses
    // (JSON, a form) must parse: a file of such a type cannot be PUT.
    ctx.params()?;
    let encoded = ctx.route.param("encoded_token").unwrap_or("");
    let Some(Value::Object(token)) = state.blobs.verified(encoded, "blob_token") else { return Ok(head(404)) };
    let content_length: i64 = if ctx.request.header("transfer-encoding").is_some() {
        ctx.request.body.len() as i64
    } else {
        match rails_compat::ruby::to_i(ctx.request.header("content-length").unwrap_or("")) {
            rails_compat::ruby::Integer::Small(n) => n,
            rails_compat::ruby::Integer::Huge { .. } => -1,
        }
    };
    let acceptable = same_type(token.get("content_type").and_then(Value::as_str), ctx.request.header("content-type"))
        && token.get("content_length").and_then(Value::as_i64) == Some(content_length);
    if !acceptable {
        return Ok(head(422));
    }
    let Some(key) = token.get("key").and_then(Value::as_str).filter(|k| k.len() >= 4 && k.bytes().all(|b| b.is_ascii_alphanumeric()))
    else {
        return Ok(head(422));
    };
    // Rack reads a form body (URL-encoded or multipart) to its end when it
    // builds `params`, and Rails copies what is left of the stream: nothing.
    let consumed = ctx.request.header("content-type").is_some_and(|t| crate::params::rack_form(Some(t)));
    let data: &[u8] = if consumed { &[] } else { &ctx.request.body };
    let path = uploads::path_for(state, key);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|_| Failure::Internal)?;
    }
    std::fs::write(&path, data).map_err(|_| Failure::Internal)?;
    if let Some(checksum) = token.get("checksum").and_then(Value::as_str) {
        use base64::Engine;
        use md5::Digest;
        let actual = base64::engine::general_purpose::STANDARD.encode(md5::Md5::digest(data));
        if actual != checksum {
            // ensure_integrity_of deletes the file and raises IntegrityError.
            let _ = std::fs::remove_file(&path);
            return Ok(head(422));
        }
    }
    let mut response = Response::new(204, "", vec![]);
    response.headers.clear();
    crate::active_storage::default_headers(&mut response);
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::same_type;

    #[test]
    fn content_types_compare_as_mime_types() {
        assert!(same_type(Some("image/png"), Some("image/png")));
        assert!(same_type(Some("image/png"), Some("IMAGE/PNG; q=1")));
        assert!(!same_type(Some("image/png"), Some("image/jpeg")));
        assert!(same_type(Some("application/x-foo"), Some("application/x-foo")));
        assert!(same_type(None, None));
        assert!(!same_type(Some("image/png"), None));
    }
}
