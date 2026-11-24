//! A short fuzz of everything that reads request data (the review before
//! the Switch): seeded random inputs, biased toward the bytes these parsers
//! branch on, must never panic. Deterministic, so a failure reproduces;
//! HOSTILE_ROUNDS and HOSTILE_SEED run longer or other passes.

use notes::params::{parse_body, parse_query};

/// xorshift64*: small, seeded, good enough to spread inputs.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    /// Bytes mixing the pieces parsers care about with arbitrary ones.
    fn bytes(&mut self, max: usize) -> Vec<u8> {
        const PIECES: &[&[u8]] = &[
            b"%",
            b"%2",
            b"%41",
            b"%zz",
            b"%FF",
            b"\r\n",
            b"\r\n\r\n",
            b"\n",
            b"--",
            b"--XyZ",
            b"--XyZ--",
            b";",
            b"=",
            b",",
            b"\"",
            b"\\",
            b"[",
            b"]",
            b"[]",
            b"&",
            b"+",
            b" ",
            b"\t",
            b"\0",
            b"q=0",
            b"gzip",
            b"bytes=",
            b"-",
            b"0",
            b"9",
            b"999999999999999999999",
            b"Content-Disposition: form-data; name=\"a\"",
            b"filename=\"x.txt\"",
            b"filename*=UTF-8''",
            b"Content-Type: text/plain",
            b"charset=",
            b"boundary=",
            "é".as_bytes(),
            "日本".as_bytes(),
            "🎌".as_bytes(),
            b"\xff",
            b"\xe2\x82",
            b"#",
            b"*",
            b"_",
            b"`",
            b"<script>",
            b"](javascript:",
            b"- [ ] ",
            b"| a | b |",
            b"~~",
            b"^",
            b"/",
            b"..",
            b"../",
            b"{",
            b"}",
            b"\"_rails\"",
        ];
        let target = self.below(max + 1);
        let mut out = Vec::with_capacity(target);
        while out.len() < target {
            if self.below(3) == 0 {
                out.push(self.next() as u8);
            } else {
                out.extend_from_slice(PIECES[self.below(PIECES.len())]);
            }
        }
        out
    }

    fn text(&mut self, max: usize) -> String {
        String::from_utf8_lossy(&self.bytes(max)).into_owned()
    }
}

fn rounds() -> usize {
    std::env::var("HOSTILE_ROUNDS").ok().and_then(|v| v.parse().ok()).unwrap_or(4000)
}

fn seed(base: u64) -> Rng {
    let extra: u64 = std::env::var("HOSTILE_SEED").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    Rng(base ^ extra.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
}

#[test]
fn form_json_and_query_parsers_take_anything() {
    let mut rng = seed(0x5eed_0001);
    for _ in 0..rounds() {
        let body = rng.bytes(300);
        let _ = parse_body(Some("application/x-www-form-urlencoded"), &body);
        let _ = parse_body(Some("application/json"), &body);
        let _ = parse_body(None, &body);
        let _ = parse_query(&rng.text(200));
    }
}

#[test]
fn the_multipart_parser_takes_anything() {
    let mut rng = seed(0x5eed_0002);
    for _ in 0..rounds() {
        let mut body = b"--XyZ\r\n".to_vec();
        body.extend(rng.bytes(400));
        let content_type = match rng.below(4) {
            0 => "multipart/form-data; boundary=XyZ".to_string(),
            1 => format!("multipart/form-data; {}", rng.text(40)),
            2 => format!("multipart/mixed; boundary={}", rng.text(10)),
            _ => rng.text(60),
        };
        let _ = parse_body(Some(&content_type), &body);
        let _ = notes::multipart::charset(Some(&rng.bytes(60)));
    }
}

#[test]
fn header_parsers_take_anything() {
    let mut rng = seed(0x5eed_0003);
    for _ in 0..rounds() {
        let header = rng.text(80);
        let _ = notes::static_files::byte_ranges(Some(&header), rng.below(5000) as u64);
        let _ = notes::gzip::accepts_gzip(Some(&header));
        let _ = notes::mime::formats(&notes::mime::Request {
            format: if rng.below(2) == 0 { Some(&header) } else { None },
            accept: Some(&header),
            xhr: rng.below(2) == 0,
            content_type: Some(&header),
            path: "/notes",
        });
        let _ = rails_compat::useragent::check_modern(Some(header.as_bytes()));
        let _ = rails_compat::time::parse_iso8601(&header);
        let _ = rails_compat::time::parse_db(&header);
        let _ = rails_compat::message::content_disposition("attachment", &header);
    }
}

#[test]
fn cookies_and_signed_tokens_take_anything() {
    let mut rng = seed(0x5eed_0004);
    let secret = "0".repeat(128);
    let cookies = rails_compat::message::CookieCipher::new(&secret);
    let blobs = rails_compat::message::ActiveStorageVerifier::new(&secret);
    let csrf = rails_compat::csrf::Token::from_stored("dGhpcyBpcyBhIHRlc3QgdG9rZW4gb2YgMzIgYnl0ZXMhIQ")
        .or_else(|| rails_compat::csrf::Token::from_stored(&"A".repeat(43)));
    for _ in 0..rounds() {
        let raw = rng.bytes(200);
        let _ = rails_compat::message::parse_cookies(Some(&raw));
        let _ = cookies.read("_web_session", Some(&raw));
        let text = String::from_utf8_lossy(&raw).into_owned();
        let _ = blobs.verified(&text, "blob_id");
        let _ = blobs.verified(&format!("{text}--{}", "0".repeat(40)), "blob_key");
        if let Some(token) = &csrf {
            let _ = token.valid(&text, "/notes", "post");
        }
    }
}

#[test]
fn uploads_and_exports_take_anything() {
    let mut rng = seed(0x5eed_0005);
    for _ in 0..rounds() / 4 {
        let data = rng.bytes(600);
        let name = rng.text(40);
        let _ = notes::marcel::for_(Some(&data), Some(&name), Some(&rng.text(30)));
        let files: Vec<(String, Vec<u8>)> = (0..rng.below(4)).map(|_| (rng.text(30), rng.bytes(200))).collect();
        let _ = notes::zip::write(&files, || notes::zip::DosTime::new(2026, 1, 5, 12, 0, 0));
    }
}

#[test]
fn redcarpet_renders_anything() {
    let mut rng = seed(0x5eed_0006);
    for _ in 0..rounds() / 2 {
        let _ = markdown::render_markdown(&rng.text(800));
    }
    // Deep nesting and long runs, which recursive parsers dislike.
    for text in ["> ".repeat(5000), "[".repeat(20000), "*".repeat(50000), "- ".repeat(5000) + "x", "`".repeat(30000), "|".repeat(10000)] {
        let _ = markdown::render_markdown(&text);
    }
}
