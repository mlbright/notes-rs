//! Ruby and Rails behaviour that leaks into the notes app's observable output:
//! request parsing, JSON encoding, time columns and User-Agent reading. Each module is checked by
//! tests against vectors captured from the pinned Reference (see `vectors/`);
//! expected values never come from this crate.

pub mod csrf;
pub mod json;
pub mod message;
pub mod ruby;
pub mod text;
pub mod time;
pub mod transliterate;
pub mod useragent;
