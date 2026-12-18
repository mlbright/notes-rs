//! The tools: what `tools/list` answers (tools.json), the check of a call's
//! arguments against the same schemas, and the API request each tool makes.
//! Results and errors read as the TypeScript server wrote them: the API's
//! answer as JavaScript's JSON, and zod's words for wrong arguments.

use notes_client::{Error, Session, credentials};
use serde_json::{Map, Value, json};

use crate::js;

const USER_AGENT: &str = concat!("notes-mcp/", env!("CARGO_PKG_VERSION"));

const NOT_SIGNED_IN: &str = "not signed in: run `note login`";
const REFUSED: &str = "your API Token has expired or was refused: run `note login`";
const KEYWORD_ONLY: &str = "Note: semantic matching was unavailable, so these passages matched on wording only. If nothing fits, retry with words the notes are likely to contain.";

/// JavaScript's Number.MAX_SAFE_INTEGER: zod's bound for an integer.
const SAFE: f64 = 9_007_199_254_740_991.0;

pub struct Tools {
    definitions: Vec<Value>,
}

impl Tools {
    pub fn new() -> Tools {
        Tools { definitions: serde_json::from_str(include_str!("tools.json")).expect("tools.json is JSON") }
    }

    pub fn list(&self) -> &[Value] {
        &self.definitions
    }

    /// The result of `tools/call`: the tool's answer, or an error for the
    /// model to read (`isError`).
    pub fn call(&self, name: &str, arguments: &Map<String, Value>) -> Value {
        let Some(tool) = self.definitions.iter().find(|tool| tool["name"] == name) else {
            return failure(format!("MCP error -32602: Tool {name} not found"));
        };
        let problems = check(&tool["inputSchema"], arguments);
        if !problems.is_empty() {
            return failure(format!(
                "MCP error -32602: Input validation error: Invalid arguments for tool {name}: {}",
                problems.join("\n")
            ));
        }
        let (method, path, body) = request(name, arguments);
        match send(method, &path, body.as_ref()) {
            Ok((status, text)) => result(name, status, &text),
            Err(message) => failure(message),
        }
    }
}

fn failure(message: String) -> Value {
    json!({ "content": [{ "type": "text", "text": message }], "isError": true })
}

/// One request as the user signed in with `note login`. The credentials
/// file is read for each, so a new sign-in counts at once.
fn send(method: &str, path: &str, body: Option<&Value>) -> Result<(u16, String), String> {
    let file = credentials::path().ok_or("no home directory: HOME is not set")?;
    let mut session =
        Session::open(&file, USER_AGENT).map_err(|e| format!("could not read {}: {e}", file.display()))?.ok_or(NOT_SIGNED_IN)?;
    match session.renew_if_due() {
        Ok(()) => {}
        Err(Error::Unauthorized) => return Err(REFUSED.into()),
        Err(e) => return Err(e.to_string()),
    }
    match session.client.request(method, path, Some(&session.credentials.token), body) {
        Ok((401, _)) => Err(REFUSED.into()),
        Ok(answer) => Ok(answer),
        Err(e) => Err(e.to_string()),
    }
}

/// The tool's result from the API's answer.
fn result(name: &str, status: u16, text: &str) -> Value {
    let answer = serde_json::from_str::<Value>(text).unwrap_or_else(|_| json!({ "raw": text }));
    if !(200..300).contains(&status) {
        let message = answer.as_object().and_then(|fields| fields.get("error")).map_or_else(|| text.to_string(), js::string);
        return failure(format!("API error ({status}): {message}"));
    }
    let mut content = vec![json!({ "type": "text", "text": js::stringify(&answer) })];
    if name == "retrieve_passages" && answer["ranking"] == "keyword" {
        content.insert(0, json!({ "type": "text", "text": KEYWORD_ONLY }));
    }
    json!({ "content": content })
}

/// The request a tool makes: method, path with its query, and body. The
/// arguments have been checked.
fn request(name: &str, arguments: &Map<String, Value>) -> (&'static str, String, Option<Value>) {
    let id = |key: &str| arguments.get(key).and_then(Value::as_f64).unwrap_or_default() as i64;
    let note = |action: &str| format!("/api/v1/notes/{}{action}", id("id"));
    let query = |path: &str, pairs: &[(&str, &str)]| query(path, arguments, pairs);
    let fields =
        |keys: &[&str]| Some(Value::Object(keys.iter().filter_map(|k| Some((k.to_string(), js::value(arguments.get(*k)?)))).collect()));
    let note_fields = ["title", "body", "pinned", "tag_ids"];
    match name {
        "list_notes" => (
            "GET",
            query("/api/v1/notes", &[("filter", "filter"), ("tag", "tag"), ("sort", "sort"), ("direction", "direction"), ("page", "page")]),
            None,
        ),
        "get_note" => ("GET", note(""), None),
        "create_note" => ("POST", "/api/v1/notes".into(), fields(&note_fields)),
        "update_note" => ("PATCH", note(""), fields(&note_fields)),
        "delete_note" => ("DELETE", note(""), None),
        "search_notes" => ("GET", query("/api/v1/notes/search", &[("q", "query"), ("page", "page")]), None),
        "retrieve_passages" => {
            let pairs = [
                ("q", "query"),
                ("tag", "tag"),
                ("archived", "archived"),
                ("updated_after", "updated_after"),
                ("updated_before", "updated_before"),
                ("limit", "limit"),
            ];
            ("GET", query("/api/v1/passages", &pairs), None)
        }
        "pin_note" => ("PATCH", note("/toggle_pin"), None),
        "archive_note" => ("PATCH", note("/archive"), None),
        "unarchive_note" => ("PATCH", note("/unarchive"), None),
        "restore_note" => ("PATCH", note("/restore"), None),
        "list_trash" => ("GET", query("/api/v1/notes/trash", &[("page", "page")]), None),
        "list_tags" => ("GET", "/api/v1/tags".into(), None),
        "create_tag" => ("POST", "/api/v1/tags".into(), fields(&["name", "color"])),
        "list_shares" => ("GET", format!("/api/v1/notes/{}/shares", id("note_id")), None),
        "share_note" => ("POST", format!("/api/v1/notes/{}/shares", id("note_id")), fields(&["email"])),
        "revoke_share" => ("DELETE", format!("/api/v1/notes/{}/shares/{}", id("note_id"), id("share_id")), None),
        _ => unreachable!("tools.json has a tool without a request: {name}"),
    }
}

/// `path` with the arguments given as the query (`parameter`, `argument`),
/// encoded as URLSearchParams does. An empty string counts as not given.
fn query(path: &str, arguments: &Map<String, Value>, pairs: &[(&str, &str)]) -> String {
    let parameters: Vec<String> = pairs
        .iter()
        .filter_map(|(parameter, argument)| {
            let value = match arguments.get(*argument)? {
                Value::String(s) if s.is_empty() => return None,
                Value::String(s) => s.clone(),
                Value::Number(n) => js::number(n),
                _ => return None,
            };
            Some(format!("{parameter}={}", form_encode(&value)))
        })
        .collect();
    if parameters.is_empty() { path.to_string() } else { format!("{path}?{}", parameters.join("&")) }
}

/// application/x-www-form-urlencoded, as URLSearchParams writes it.
fn form_encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        match byte {
            b' ' => out.push('+'),
            b'*' | b'-' | b'.' | b'_' | b'0'..=b'9' | b'A'..=b'Z' | b'a'..=b'z' => out.push(byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// What is wrong with the arguments, as zod says it: each problem with the
/// path of the argument, in the order of the schema's properties.
fn check(schema: &Value, arguments: &Map<String, Value>) -> Vec<String> {
    let required = |key: &str| schema["required"].as_array().is_some_and(|keys| keys.iter().any(|k| k == key));
    let mut problems = Vec::new();
    for (key, property) in schema["properties"].as_object().into_iter().flatten() {
        match arguments.get(key) {
            Some(value) => check_value(property, value, key, &mut problems),
            None if required(key) => problems.push(match property["enum"].as_array() {
                Some(options) => format!("{} at {key}", invalid_option(options)),
                None => format!("Invalid input: expected {}, received undefined at {key}", expected(property)),
            }),
            None => {}
        }
    }
    problems
}

fn check_value(property: &Value, value: &Value, path: &str, problems: &mut Vec<String>) {
    let mut problem = |message: String| problems.push(format!("{message} at {path}"));
    if let Some(options) = property["enum"].as_array() {
        if !options.contains(value) {
            problem(invalid_option(options));
        }
        return;
    }
    match (property["type"].as_str(), value) {
        (Some("string"), Value::String(s)) => {
            if let Some(min) = property["minLength"].as_u64()
                && (s.encode_utf16().count() as u64) < min
            {
                problem(format!("Too small: expected string to have >={min} characters"));
            }
            if property["format"] == "email" {
                if !email(s) {
                    problem("Invalid email address".into());
                }
            } else if let Some(pattern) = property["pattern"].as_str()
                && !matches(pattern, s)
            {
                problem(format!("Invalid string: must match pattern /{pattern}/"));
            }
        }
        (Some("boolean"), Value::Bool(_)) => {}
        (Some("integer"), Value::Number(n)) => {
            let x = n.as_f64().unwrap_or(f64::INFINITY);
            if x.fract() != 0.0 {
                return problem("Invalid input: expected int, received number".into());
            }
            if x < -SAFE {
                problem("Too small: expected int to be >=-9007199254740991".into());
            }
            if x > SAFE {
                problem("Too big: expected int to be <=9007199254740991".into());
            }
            if let Some(bound) = property["exclusiveMinimum"].as_f64()
                && x <= bound
            {
                problem(format!("Too small: expected number to be >{}", js::double(bound)));
            }
            if let Some(bound) = property["minimum"].as_f64()
                && x < bound
            {
                problem(format!("Too small: expected number to be >={}", js::double(bound)));
            }
            // A maximum of MAX_SAFE_INTEGER is the integer's own bound.
            if let Some(bound) = property["maximum"].as_f64()
                && bound != SAFE
                && x > bound
            {
                problem(format!("Too big: expected number to be <={}", js::double(bound)));
            }
        }
        (Some("array"), Value::Array(items)) => {
            for (i, item) in items.iter().enumerate() {
                check_value(&property["items"], item, &format!("{path}[{i}]"), problems);
            }
        }
        (_, value) => problem(format!("Invalid input: expected {}, received {}", expected(property), received(value))),
    }
}

fn invalid_option(options: &[Value]) -> String {
    format!("Invalid option: expected one of {}", options.iter().map(Value::to_string).collect::<Vec<_>>().join("|"))
}

fn expected(property: &Value) -> &str {
    match property["type"].as_str() {
        Some("integer") | None => "number",
        Some(other) => other,
    }
}

fn received(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

/// zod's email check, the pattern tools.json gives for it:
/// `^(?:[A-Za-z0-9_'+\-]+\.)*[A-Za-z0-9_'+\-]*[A-Za-z0-9_+-]@(?:[A-Za-z0-9][A-Za-z0-9\-]*\.)+[A-Za-z]{2,}$`
fn email(text: &str) -> bool {
    let Some((local, domain)) = text.split_once('@') else { return false };
    let local_char = |c: char| c.is_ascii_alphanumeric() || "_'+-".contains(c);
    let label = |label: &str| {
        label.starts_with(|c: char| c.is_ascii_alphanumeric()) && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    };
    let labels: Vec<&str> = domain.split('.').collect();
    let (top, others) = labels.split_last().expect("split gives one piece at least");
    local.split('.').all(|part| !part.is_empty() && part.chars().all(local_char))
        && !local.ends_with('\'')
        && !others.is_empty()
        && others.iter().all(|l| label(l))
        && top.len() >= 2
        && top.chars().all(|c| c.is_ascii_alphabetic())
}

/// The patterns tools.json gives, as JavaScript matches them.
fn matches(pattern: &str, text: &str) -> bool {
    match pattern {
        "^#[0-9a-fA-F]{6}$" => text.len() == 7 && text.starts_with('#') && text[1..].chars().all(|c| c.is_ascii_hexdigit()),
        _ => unreachable!("tools.json has a pattern this does not check: {pattern}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_has_a_request_and_every_pattern_a_check() {
        let tools = Tools::new();
        for tool in tools.list() {
            let (_, path, _) = request(tool["name"].as_str().unwrap(), &Map::new());
            assert!(path.starts_with("/api/v1/"), "{path}");
            for property in tool["inputSchema"]["properties"].as_object().unwrap().values() {
                if let (Some(pattern), false) = (property["pattern"].as_str(), property["format"] == "email") {
                    matches(pattern, "");
                }
            }
        }
    }

    #[test]
    fn the_query_is_encoded_as_url_search_params_does() {
        let arguments = json!({ "query": "café & co/2 *ok*", "tag": "", "limit": 3.0 });
        let pairs = [("q", "query"), ("tag", "tag"), ("limit", "limit"), ("archived", "archived")];
        assert_eq!(query("/p", arguments.as_object().unwrap(), &pairs), "/p?q=caf%C3%A9+%26+co%2F2+*ok*&limit=3");
        assert_eq!(query("/p", &Map::new(), &pairs), "/p");
    }

    #[test]
    fn only_keyword_passages_carry_the_warning() {
        let content =
            |ranking: &str| result("retrieve_passages", 200, &format!(r#"{{"ranking":"{ranking}","passages":[]}}"#))["content"].clone();
        assert_eq!(content("keyword").as_array().unwrap().len(), 2);
        assert_eq!(content("hybrid"), json!([{ "type": "text", "text": "{\n  \"ranking\": \"hybrid\",\n  \"passages\": []\n}" }]));
    }

    #[test]
    fn answers_that_are_not_json() {
        assert_eq!(result("list_tags", 200, "ok")["content"][0]["text"], "{\n  \"raw\": \"ok\"\n}");
        assert_eq!(result("list_tags", 502, "<h1>Bad gateway</h1>")["content"][0]["text"], "API error (502): <h1>Bad gateway</h1>");
    }

    #[test]
    fn email_addresses_as_zod_takes_them() {
        for good in ["a@b.co", "o'brien.x+y@sub.example.co", "a-b_c@x-1.example.org"] {
            assert!(email(good), "{good}");
        }
        for bad in [
            "",
            "a",
            "a@b",
            "a@b.c",
            "@b.co",
            "a.@b.co",
            ".a@b.co",
            "a..b@b.co",
            "x'@b.co",
            "a@-b.co",
            "a@b..co",
            "a@b.c0",
            "a@@b.co",
            "é@b.co",
        ] {
            assert!(!email(bad), "{bad}");
        }
    }
}
