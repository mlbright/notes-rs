//! Ruby and Rails behaviour that leaks into the notes app's observable output:
//! request parsing, JSON encoding and time columns. Each module is checked by
//! tests against vectors captured from the pinned Reference (see `vectors/`);
//! expected values never come from this crate.

pub mod json;
pub mod ruby;
pub mod time;
