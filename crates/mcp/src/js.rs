//! JSON as JavaScript reads and writes it. The TypeScript server answered
//! with `JSON.stringify(answer, null, 2)`, and its answers are kept.

use serde_json::{Number, Value};

/// `JSON.stringify(value, null, 2)`.
pub fn stringify(value: &Value) -> String {
    let mut out = String::new();
    write(&mut out, value, 0);
    out
}

fn write(out: &mut String, value: &Value, depth: usize) {
    let indent = |out: &mut String, depth: usize| out.extend(std::iter::repeat_n("  ", depth));
    match value {
        Value::Array(items) if !items.is_empty() => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                out.push_str(if i == 0 { "\n" } else { ",\n" });
                indent(out, depth + 1);
                write(out, item, depth + 1);
            }
            out.push('\n');
            indent(out, depth);
            out.push(']');
        }
        Value::Object(fields) if !fields.is_empty() => {
            out.push('{');
            for (i, (key, field)) in fields.iter().enumerate() {
                out.push_str(if i == 0 { "\n" } else { ",\n" });
                indent(out, depth + 1);
                out.push_str(&Value::from(key.as_str()).to_string());
                out.push_str(": ");
                write(out, field, depth + 1);
            }
            out.push('\n');
            indent(out, depth);
            out.push('}');
        }
        Value::Number(n) => out.push_str(&number(n)),
        // Strings are escaped as JavaScript does: quotes, backslashes and
        // control characters, nothing else.
        other => out.push_str(&other.to_string()),
    }
}

/// The value as JavaScript would send it: its numbers rewritten as
/// JavaScript reads and writes them (`2.0` is `2`).
pub fn value(value: &Value) -> Value {
    match value {
        Value::Number(n) => serde_json::from_str(&number(n)).unwrap_or(Value::Null),
        Value::Array(items) => items.iter().map(self::value).collect(),
        Value::Object(fields) => Value::Object(fields.iter().map(|(k, v)| (k.clone(), self::value(v))).collect()),
        other => other.clone(),
    }
}

/// A number as JavaScript writes it in JSON: the double it reads, in its
/// shortest digits (Number::toString), and `null` when it is too large.
pub fn number(n: &Number) -> String {
    n.as_f64().map_or_else(|| "null".to_string(), double)
}

/// ECMAScript's Number::toString for a finite double.
pub fn double(x: f64) -> String {
    if x == 0.0 {
        return "0".into();
    }
    if !x.is_finite() {
        return "null".into();
    }
    // The shortest digits that read back as x, and where the point goes:
    // x = 0.digits × 10^n.
    let scientific = format!("{:e}", x.abs());
    let (mantissa, exponent) = scientific.split_once('e').expect("{:e} has an exponent");
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let k = digits.len() as i32;
    let n = exponent.parse::<i32>().expect("the exponent is a number") + 1;
    let written = if k <= n && n <= 21 {
        format!("{digits}{}", "0".repeat((n - k) as usize))
    } else if 0 < n && n <= 21 {
        format!("{}.{}", &digits[..n as usize], &digits[n as usize..])
    } else if -6 < n && n <= 0 {
        format!("0.{}{digits}", "0".repeat(-n as usize))
    } else {
        let (first, rest) = digits.split_at(1);
        let point = if rest.is_empty() { String::new() } else { format!(".{rest}") };
        format!("{first}{point}e{}{}", if n > 0 { "+" } else { "-" }, (n - 1).abs())
    };
    if x < 0.0 { format!("-{written}") } else { written }
}

/// `String(value)` for the `error` of an answer, which is a string.
pub fn string(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_as_javascript_writes_them() {
        for (x, written) in [
            (1.0, "1"),
            (-0.0, "0"),
            (100.0, "100"),
            (0.5, "0.5"),
            (-2.25, "-2.25"),
            (123456.789, "123456.789"),
            (0.000001, "0.000001"),
            (1e-7, "1e-7"),
            (1.5e-7, "1.5e-7"),
            (1e20, "100000000000000000000"),
            (1e21, "1e+21"),
            (1.25e300, "1.25e+300"),
            (9007199254740993.0, "9007199254740992"),
            (0.1 + 0.2, "0.30000000000000004"),
        ] {
            assert_eq!(double(x), written, "{x:e}");
        }
        let read = |text: &str| number(&serde_json::from_str(text).unwrap());
        assert_eq!(read("2.0"), "2");
        assert_eq!(read("1E2"), "100");
        assert_eq!(read("-1e+300"), "-1e+300");
        assert_eq!(read("1e400"), "null");
        assert_eq!(value(&serde_json::json!({"ids": [2.0, 3]})).to_string(), r#"{"ids":[2,3]}"#);
    }

    #[test]
    fn stringify_indents_by_two_and_keeps_the_order() {
        let value: Value = serde_json::from_str(r#"{"b":[1,{"c":null,"a":"\u0001\"é"}],"a":{},"e":[]}"#).unwrap();
        assert_eq!(
            stringify(&value),
            "{\n  \"b\": [\n    1,\n    {\n      \"c\": null,\n      \"a\": \"\\u0001\\\"é\"\n    }\n  ],\n  \"a\": {},\n  \"e\": []\n}"
        );
        assert_eq!(stringify(&Value::from("x")), "\"x\"");
    }
}
