//! The `submit` tool: checks one finished iteration and stores it.

use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};

use crate::config::Config;
use crate::identity;
use crate::store::{self, Store};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const MAX_FINDINGS: usize = 5;
pub const MAX_HELPED: usize = 2;
pub const CONSEQUENCES: [&str; 4] = ["noticed", "extra-steps", "rework", "blocked"];
const TOOLS: &str = include_str!("resources/tools.json");
const INSTRUCTIONS: &str = include_str!("resources/instructions.txt");

pub struct Server {
    config: Config,
    store: Store,
    /// The name the client gave in the handshake.
    pub client: String,
    session: String,
    sequence: u32,
}

fn required<'a>(value: &'a Value, key: &str) -> Result<&'a str> {
    match value.get(key).and_then(Value::as_str).map(str::trim) {
        Some(text) if !text.is_empty() => Ok(text),
        _ => bail!("{key} is required and must be a non-empty string"),
    }
}

fn list<'a>(value: &'a Value, key: &str) -> Result<&'a [Value]> {
    match value.get(key) {
        None | Some(Value::Null) => Ok(&[]),
        Some(Value::Array(items)) => Ok(items),
        Some(_) => bail!("{key} must be a list"),
    }
}

impl Server {
    #[must_use]
    pub fn new(config: Config, store: Store) -> Server {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        Server {
            config,
            store,
            client: "unknown".to_string(),
            session: format!("{:08x}", nanos ^ std::process::id().rotate_left(16)),
            sequence: 0,
        }
    }

    #[must_use]
    pub fn instructions(&self) -> String {
        let exceptions = if self.config.exceptions.is_empty() {
            String::new()
        } else {
            let items: Vec<String> = self
                .config
                .exceptions
                .iter()
                .map(|e| format!("- {e}"))
                .collect();
            format!(
                "\nDO NOT REPORT (decided or handled elsewhere):\n{}\n",
                items.join("\n")
            )
        };
        INSTRUCTIONS
            .replace("{VERSION}", VERSION)
            .replace("{EXCEPTIONS}", &exceptions)
    }

    /// What an agent without MCP needs: the instructions, then the description of `submit` with the kinds.
    pub fn guide(&self) -> Result<String> {
        let tools = self.tools()?;
        let description = tools
            .iter()
            .find_map(|tool| tool.get("description").and_then(Value::as_str))
            .unwrap_or_default();
        Ok(format!(
            "{}\nSUBMIT: pipe one JSON object with the arguments below to `agent-feedback-mcp submit`. It answers `ok` or `disabled` (exit code 3).\n\n{description}\n",
            self.instructions().trim_end()
        ))
    }

    pub fn tools(&self) -> Result<Vec<Value>> {
        let mut tools: Vec<Value> = serde_json::from_str(TOOLS)?;
        let kinds: Vec<String> = self
            .config
            .kinds
            .iter()
            .map(|k| format!("    - {}: {}", k.id, k.hint))
            .collect();
        let kinds = kinds.join("\n");
        for tool in &mut tools {
            if let Some(description) = tool.get_mut("description")
                && let Some(text) = description.as_str()
            {
                *description = Value::String(text.replace("{KINDS}", &kinds));
            }
            let ids: Vec<Value> = self.config.kinds.iter().map(|k| json!(k.id)).collect();
            if let Some(slot) =
                tool.pointer_mut("/inputSchema/properties/findings/items/properties/kind/enum")
            {
                *slot = Value::Array(ids);
            }
        }
        Ok(tools)
    }

    pub fn call(&mut self, name: &str, arguments: &Value) -> Result<String> {
        match name {
            "submit" => self.submit(arguments),
            _ => Err(anyhow!("unknown tool: {name}")),
        }
    }

    fn submit(&mut self, arguments: &Value) -> Result<String> {
        let repo = required(arguments, "repo")?;
        if !Path::new(repo).is_absolute() {
            bail!("repo must be the absolute path of the folder you worked in");
        }
        let identity = identity::of(Path::new(repo));
        if !self.config.is_enabled(&identity.qualified()) {
            return Ok("disabled".to_string());
        }
        let reference = required(arguments, "ref")?;
        let smooth = arguments.get("smooth") == Some(&Value::Bool(true));
        let findings = list(arguments, "findings")?;
        let helped = Server::helped(arguments)?;
        match (smooth, findings.len()) {
            (true, 0) => {}
            (true, _) => bail!("smooth=true must come without findings"),
            (false, 0) => bail!("give smooth=true or 1 to {MAX_FINDINGS} findings"),
            (false, n) if n > MAX_FINDINGS => {
                bail!("at most {MAX_FINDINGS} findings, most costly first")
            }
            (false, _) => {}
        }
        self.sequence += 1;
        let id = format!("{}{:x}", self.session, self.sequence);
        let findings = findings
            .iter()
            .enumerate()
            .map(|(index, finding)| self.finding(&id, index + 1, finding))
            .collect::<Result<Vec<Value>>>()?;
        self.store
            .append(&json!({
                "id": id,
                "ts": store::timestamp(),
                "client": self.client,
                "session": self.session,
                "version": VERSION,
                "setup": self.config.setup(),
                "repo": identity.path,
                "host": identity.host(),
                "ref": reference,
                "smooth": smooth,
                "findings": findings,
                "helped": helped,
            }))
            .context("the finding could not be stored")?;
        Ok("ok".to_string())
    }

    fn helped(arguments: &Value) -> Result<Vec<String>> {
        let items = list(arguments, "helped")?;
        if items.len() > MAX_HELPED {
            bail!("helped takes at most {MAX_HELPED} entries");
        }
        items
            .iter()
            .map(|item| match item.as_str().map(str::trim) {
                Some(text) if !text.is_empty() => Ok(text.to_string()),
                _ => bail!("helped entries must be non-empty strings"),
            })
            .collect()
    }

    fn finding(&self, iteration: &str, number: usize, finding: &Value) -> Result<Value> {
        let kind = required(finding, "kind")?;
        if !self.config.kinds.iter().any(|k| k.id == kind) {
            let known: Vec<&str> = self.config.kinds.iter().map(|k| k.id.as_str()).collect();
            bail!("unknown kind `{kind}`; use one of: {}", known.join(", "));
        }
        let consequence = required(finding, "consequence")?;
        if !CONSEQUENCES.contains(&consequence) {
            bail!(
                "unknown consequence `{consequence}`; use one of: {}",
                CONSEQUENCES.join(", ")
            );
        }
        let mut stored = json!({
            "id": format!("{iteration}.{number}"),
            "kind": kind,
            "where": required(finding, "where")?,
            "consequence": consequence,
            "evidence": required(finding, "evidence")?,
            "change": required(finding, "change")?,
        });
        match finding.get("fixed_here") {
            Some(Value::Bool(true)) => stored["fixed_here"] = json!(true),
            None | Some(Value::Bool(false)) => {}
            Some(_) => bail!("fixed_here must be a boolean"),
        }
        Ok(stored)
    }
}
