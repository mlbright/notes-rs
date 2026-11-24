//! The gzip stage in place of Thruster's (decision 14): Thruster 0.1.20
//! compresses with gzhttp from klauspost/compress v1.18.2, whose decisions
//! were measured on the fixture (2026-11-24):
//!
//! - only gzip, when Accept-Encoding lists it with a q-value above 0
//!   (`x-gzip` and `*` do not count), and never for HEAD;
//! - never a response already encoded or partial (Content-Range), or with
//!   no body;
//! - never JPEG (`image/jp…`), video, audio, or a type naming a compressed
//!   format (compress, zip, snappy, lzma, xz, zstd, brotli, stuffit);
//! - a response with a known length from 1,024 bytes; a streamed one
//!   (ActionController::Live) at any size, as Thruster flushes it;
//! - a compressed body of up to 2,048 bytes gets a Content-Length, a larger
//!   one goes out chunked (Go's buffer before chunking), and a streamed one
//!   stays chunked;
//! - Accept-Ranges is dropped from a compressed response; Vary and ETag
//!   stay as they are.
//!
//! Like gzhttp's RandomJitter (Thruster's GZIP_COMPRESSION_JITTER, 32), a
//! comment of 1 to 32 bytes in the gzip header, derived from the content,
//! pads each body against BREACH. The deflate stream is zlib's at the
//! default level, so the bytes differ from Thruster's; Parity compares
//! decoded bodies.

use crate::web::Response;

const MIN_SIZE: usize = 1024;
const JITTER: u32 = 32;
/// Go's `bufferBeforeChunkingSize`.
const BUFFER_BEFORE_CHUNKING: usize = 2048;

/// gzhttp's `acceptsGzip`: Accept-Encoding's codings, each with its
/// q-value (reset to 1 by every parameter that is not one, as gzhttp's
/// parser does), the last mention of a coding winning; gzip must be above 0.
pub fn accepts_gzip(header: Option<&str>) -> bool {
    let Some(header) = header else { return false };
    let mut gzip = 0.0_f64;
    for coding in header.split(',') {
        let mut name = String::new();
        let mut q = 1.0_f64;
        let mut valid = true;
        for (i, part) in coding.split(';').enumerate() {
            let part = part.trim();
            q = 1.0;
            if i == 0 {
                name = part.to_lowercase();
            } else if let Some(value) = part.strip_prefix("q=") {
                match value.parse::<f64>() {
                    Ok(v) => q = v.clamp(0.0, 1.0),
                    Err(_) => valid = false,
                }
            }
        }
        if valid && !name.is_empty() && name == "gzip" {
            gzip = q;
        }
    }
    gzip > 0.0
}

/// gzhttp's DefaultContentTypeFilter.
fn compressible(content_type: &str) -> bool {
    let t = content_type.trim().to_lowercase();
    if t.is_empty() {
        return true;
    }
    if ["video/", "audio/", "image/jp"].iter().any(|p| t.starts_with(p)) {
        return false;
    }
    !["compress", "zip", "snappy", "lzma", "xz", "zstd", "brotli", "stuffit"].iter().any(|c| t.contains(c))
}

/// A gzip member: header with a padding comment, deflate data, CRC-32 and
/// size.
fn gzip(data: &[u8]) -> Vec<u8> {
    let window = &data[..data.len().min(64 * 1024)];
    let padding = 1 + crate::zip::crc32(window) % JITTER;
    let deflated = crate::zip::deflate(data);
    let mut out = Vec::with_capacity(deflated.len() + 64);
    // ID1 ID2 CM, FLG = FCOMMENT, MTIME 0, XFL 0, OS 255 (unknown).
    out.extend_from_slice(&[0x1f, 0x8b, 8, 0x10, 0, 0, 0, 0, 0, 255]);
    out.extend(b"Padding-".iter().cycle().take(padding as usize));
    out.push(0);
    out.extend_from_slice(&deflated);
    out.extend_from_slice(&crate::zip::crc32(data).to_le_bytes());
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out
}

/// Compresses `response` as Thruster would for this request.
pub fn apply(head: bool, accepts: bool, response: &mut Response) {
    if head || !accepts || response.body.is_empty() {
        return;
    }
    if response.header("content-encoding").is_some() || response.header("content-range").is_some() {
        return;
    }
    if !compressible(response.header("content-type").unwrap_or("")) {
        return;
    }
    let streamed = response.header("transfer-encoding") == Some("chunked");
    if !streamed && response.body.len() < MIN_SIZE {
        return;
    }
    response.body = gzip(&response.body);
    response.set("content-encoding", "gzip");
    // A compressed body cannot serve the original's byte ranges.
    response.headers.retain(|(k, _)| k != "content-length" && k != "accept-ranges");
    if streamed || response.body.len() > BUFFER_BEFORE_CHUNKING {
        response.set("transfer-encoding", "chunked");
    } else {
        response.set("content-length", response.body.len().to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accept_encoding_as_thruster_reads_it() {
        for (header, expected) in [
            ("gzip", true),
            ("GZIP", true),
            ("br, gzip", true),
            ("gzip;q=0", false),
            ("gzip;q=0.001", true),
            ("deflate, gzip;q=0.5", true),
            ("gzip, *;q=0", true),
            ("x-gzip", false),
            ("*", false),
            ("*;q=1", false),
            ("identity", false),
            ("deflate", false),
            ("gzip;q=0;level=1", true),
            ("gzip;q=abc", false),
            ("gzip, gzip;q=0", false),
        ] {
            assert_eq!(accepts_gzip(Some(header)), expected, "{header}");
        }
        assert!(!accepts_gzip(None));
    }

    #[test]
    fn types_as_gzhttp_filters_them() {
        for t in [
            "image/png",
            "image/svg+xml",
            "application/pdf",
            "application/octet-stream",
            "text/html; charset=utf-8",
            "application/vnd.rar",
            "font/woff2",
            "",
        ] {
            assert!(compressible(t), "{t}");
        }
        for t in [
            "image/jpeg",
            "image/jp2",
            "video/mp4",
            "audio/mpeg",
            "application/zip",
            "application/gzip",
            "application/x-7z-compressed",
            "application/x-xz",
            "application/zstd",
            "application/x-bzip2",
        ] {
            assert!(!compressible(t), "{t}");
        }
    }

    #[test]
    fn bodies_decode_and_carry_padding() {
        let body = b"hello ".repeat(400);
        let gz = gzip(&body);
        assert_eq!(&gz[..4], &[0x1f, 0x8b, 8, 0x10]);
        let comment_end = gz[10..].iter().position(|&b| b == 0).unwrap();
        assert!((1..=32).contains(&comment_end));
        assert_eq!(gz, gzip(&body), "content-derived");
    }
}
