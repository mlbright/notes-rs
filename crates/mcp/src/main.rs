//! notes-mcp: the notes API as tools for an MCP client such as Claude Code.
//! It speaks JSON-RPC on standard input and output, a message a line, one
//! request at a time, and answers as the TypeScript server it replaces did
//! (recordings/mcp.json). It signs in with `note`'s credentials file.

mod js;
mod tools;

use std::io::{self, BufRead, Write};

use serde_json::{Map, Value, json};

/// The protocol versions it speaks, newest first: an `initialize` asking
/// for another gets the newest. They are the TypeScript SDK's.
const PROTOCOL_VERSIONS: [&str; 5] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05", "2024-10-07"];

fn main() {
    let tools = tools::Tools::new();
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let mut line = Vec::new();
    loop {
        line.clear();
        match input.read_until(b'\n', &mut line) {
            Ok(0) => break,
            Ok(_) => {}
            Err(e) => {
                eprintln!("notes-mcp: {e}");
                break;
            }
        }
        let text = String::from_utf8_lossy(&line);
        let text = text.strip_suffix('\n').unwrap_or(&text);
        if let Some(answer) = answer(&tools, text.strip_suffix('\r').unwrap_or(text))
            && writeln!(output, "{answer}").and_then(|()| output.flush()).is_err()
        {
            break;
        }
    }
}

/// The answer to one line. Notifications have none, and neither has a line
/// that is not a JSON-RPC request, which is reported on standard error.
fn answer(tools: &tools::Tools, line: &str) -> Option<Value> {
    let Ok(message) = serde_json::from_str::<Value>(line) else {
        eprintln!("notes-mcp: a line that is not JSON was ignored");
        return None;
    };
    let (Some(method), true) = (message["method"].as_str(), message["jsonrpc"] == "2.0") else {
        // The answer to a request of ours, of which there are none.
        if message["jsonrpc"] != "2.0" || message.get("id").is_none() {
            eprintln!("notes-mcp: a line that is not a JSON-RPC message was ignored");
        }
        return None;
    };
    let id = match message.get("id") {
        None => return None,
        Some(id @ (Value::String(_) | Value::Number(_))) => id.clone(),
        Some(_) => {
            eprintln!("notes-mcp: a request whose id is neither a string nor a number was ignored");
            return None;
        }
    };
    let params = &message["params"];
    let result = match method {
        "initialize" => initialize(params),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tools.list() })),
        "tools/call" => call(tools, params),
        _ => Err((-32601, "Method not found".to_string())),
    };
    Some(match result {
        Ok(result) => json!({ "result": result, "jsonrpc": "2.0", "id": id }),
        Err((code, message)) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }),
    })
}

type Answer = Result<Value, (i64, String)>;

fn initialize(params: &Value) -> Answer {
    let Some(asked) = params["protocolVersion"].as_str() else {
        return Err((-32602, "Invalid params: initialize needs a protocolVersion".into()));
    };
    let version = PROTOCOL_VERSIONS.iter().find(|v| **v == asked).unwrap_or(&PROTOCOL_VERSIONS[0]);
    Ok(json!({
        "protocolVersion": version,
        "capabilities": { "tools": { "listChanged": true } },
        "serverInfo": { "name": "notes", "version": env!("CARGO_PKG_VERSION") },
    }))
}

fn call(tools: &tools::Tools, params: &Value) -> Answer {
    let empty = Map::new();
    let arguments = match params.get("arguments") {
        None => Some(&empty),
        Some(arguments) => arguments.as_object(),
    };
    match (params["name"].as_str(), arguments) {
        (Some(name), Some(arguments)) => Ok(tools.call(name, arguments)),
        _ => Err((-32602, "Invalid params: tools/call needs a tool's name, and its arguments as an object".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(line: &str) -> Option<Value> {
        answer(&tools::Tools::new(), line)
    }

    #[test]
    fn requests_that_break_the_protocol_are_invalid_params() {
        for line in [
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#,
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/call"}"#,
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"arguments":{}}}"#,
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"list_tags","arguments":null}}"#,
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"get_note","arguments":[1]}}"#,
        ] {
            let answer = ask(line).unwrap();
            assert_eq!(answer["error"]["code"], -32602, "{line}");
            assert_eq!(answer["id"], 1);
        }
    }

    #[test]
    fn a_request_id_comes_back_as_it_was_sent() {
        assert_eq!(ask(r#"{"jsonrpc":"2.0","id":"x-1","method":"ping"}"#).unwrap()["id"], "x-1");
        assert_eq!(ask(r#"{"jsonrpc":"2.0","id":7,"method":"ping"}"#).unwrap().to_string(), r#"{"result":{},"jsonrpc":"2.0","id":7}"#);
        assert_eq!(ask(r#"{"jsonrpc":"2.0","id":{},"method":"ping"}"#), None);
    }
}
