//! The Model Context Protocol over standard input and output: newline-delimited JSON-RPC 2.0.
//!
//! Only what a tool server needs: initialize, ping, tools/list and tools/call. Nothing but protocol messages is
//! written to standard output; diagnostics go to standard error.

use std::io::{BufRead, Write};

use serde_json::{Value, json};

use crate::tools::Server;

const SUPPORTED: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

fn error(id: &Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

/// The answer to one request, or nothing for a notification.
pub fn handle(server: &mut Server, message: &Value) -> Option<Value> {
    let method = message
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let id = message.get("id")?; // a notification expects no answer
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    let result = match method {
        "initialize" => {
            let asked = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let version = SUPPORTED
                .iter()
                .find(|v| **v == asked)
                .unwrap_or(&SUPPORTED[0]);
            if let Some(name) = params.pointer("/clientInfo/name").and_then(Value::as_str) {
                server.client = name.to_string();
            }
            json!({
                "protocolVersion": version,
                "capabilities": {"tools": {"listChanged": false}},
                "serverInfo": {"name": "agent-feedback", "version": env!("CARGO_PKG_VERSION")},
                "instructions": server.instructions(),
            })
        }
        "ping" => json!({}),
        "tools/list" => match server.tools() {
            Ok(tools) => json!({"tools": tools}),
            Err(e) => return Some(error(id, -32603, &format!("internal error: {e}"))),
        },
        "tools/call" => {
            let name = params
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let arguments = params.get("arguments").cloned().unwrap_or(json!({}));
            match server.call(name, &arguments) {
                Ok(text) => json!({"content": [{"type": "text", "text": text}], "isError": false}),
                Err(e) => {
                    json!({"content": [{"type": "text", "text": format!("error: {e:#}")}], "isError": true})
                }
            }
        }
        "resources/list" => json!({"resources": []}),
        "prompts/list" => json!({"prompts": []}),
        _ => return Some(error(id, -32601, &format!("method not found: {method}"))),
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

/// Serve until standard input ends.
pub fn serve(
    server: &mut Server,
    input: impl BufRead,
    mut output: impl Write,
) -> std::io::Result<()> {
    for line in input.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let answer = match serde_json::from_str::<Value>(&line) {
            Ok(message) => handle(server, &message),
            Err(e) => Some(error(&Value::Null, -32700, &format!("parse error: {e}"))),
        };
        if let Some(answer) = answer {
            writeln!(output, "{answer}")?;
            output.flush()?;
        }
    }
    Ok(())
}
