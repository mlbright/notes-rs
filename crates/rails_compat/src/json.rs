//! JSON as ActiveSupport encodes it (`to_json`, `render json:`, and
//! JSON-serialized columns): compact, with `<`, `>` and `&` escaped as
//! `<`, `>` and `&`, control characters escaped, and every
//! other character, U+2028 and U+2029 included, written as UTF-8.

use std::io;

use serde::Serialize;
use serde_json::ser::{CompactFormatter, Formatter, Serializer};

/// serde_json's compact output with ActiveSupport's HTML-entity escapes.
/// serde_json already escapes `"`, `\` and control characters as Ruby's json
/// does (`\b \f \n \r \t`, otherwise `\u00XX` in lowercase hex).
#[derive(Clone, Copy, Debug, Default)]
pub struct RailsFormatter;

impl Formatter for RailsFormatter {
    fn write_string_fragment<W: ?Sized + io::Write>(&mut self, writer: &mut W, fragment: &str) -> io::Result<()> {
        let mut start = 0;
        for (i, b) in fragment.bytes().enumerate() {
            let escape: &[u8] = match b {
                b'<' => b"\\u003c",
                b'>' => b"\\u003e",
                b'&' => b"\\u0026",
                _ => continue,
            };
            writer.write_all(&fragment.as_bytes()[start..i])?;
            writer.write_all(escape)?;
            start = i + 1;
        }
        writer.write_all(&fragment.as_bytes()[start..])
    }

    fn write_f64<W: ?Sized + io::Write>(&mut self, writer: &mut W, value: f64) -> io::Result<()> {
        CompactFormatter.write_f64(writer, value)
    }
}

/// Encodes a value as ActiveSupport would.
pub fn to_vec<T: Serialize + ?Sized>(value: &T) -> Vec<u8> {
    let mut out = Vec::with_capacity(128);
    let mut serializer = Serializer::with_formatter(&mut out, RailsFormatter);
    value.serialize(&mut serializer).expect("serializing to memory cannot fail for these types");
    out
}

/// Encodes a value as a Rails 8.1 controller renders JSON.
pub fn render_vec<T: Serialize + ?Sized>(value: &T) -> Vec<u8> {
    serde_json::to_vec(value).expect("serializing to memory cannot fail for these types")
}

pub fn to_string<T: Serialize + ?Sized>(value: &T) -> String {
    String::from_utf8(to_vec(value)).expect("serde_json writes UTF-8")
}

/// Serializes a [`crate::time::Timestamp`] field the way ActiveSupport
/// encodes a time: a string with UTC milliseconds.
pub mod timestamp {
    use crate::time::Timestamp;
    use serde::Serializer;

    pub fn serialize<S: Serializer>(value: &Timestamp, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&value.to_json_string())
    }

    pub mod option {
        use crate::time::Timestamp;
        use serde::Serializer;

        pub fn serialize<S: Serializer>(value: &Option<Timestamp>, serializer: S) -> Result<S::Ok, S::Error> {
            match value {
                Some(time) => serializer.serialize_str(&time.to_json_string()),
                None => serializer.serialize_none(),
            }
        }
    }
}
