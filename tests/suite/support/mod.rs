//! Small checkouts, servers and findings for the tests.

use std::fs;
use std::path::{Path, PathBuf};

use agent_feedback_mcp::config::Config;
use agent_feedback_mcp::store::Store;
use agent_feedback_mcp::tools::Server;
use serde_json::{Value, json};
use tempfile::TempDir;

pub struct Fixture {
    pub dir: TempDir,
}

impl Fixture {
    pub fn new() -> Fixture {
        Fixture {
            dir: tempfile::tempdir().unwrap(),
        }
    }

    pub fn data(&self) -> PathBuf {
        self.dir.path().join("data")
    }

    pub fn store(&self) -> Store {
        Store::in_directory(self.data())
    }

    pub fn server(&self, config: &str) -> Server {
        Server::new(Config::parse(config).unwrap(), self.store())
    }

    /// A folder with a `.git` directory whose origin remote is `remote`, if given.
    pub fn checkout(&self, name: &str, remote: Option<&str>) -> PathBuf {
        let origin: Vec<(&str, &str)> = remote.iter().map(|url| ("origin", *url)).collect();
        self.checkout_with_remotes(name, &origin)
    }

    /// A folder with a `.git` directory and the remotes `(name, url)`.
    pub fn checkout_with_remotes(&self, name: &str, remotes: &[(&str, &str)]) -> PathBuf {
        let root = self.dir.path().join(name);
        fs::create_dir_all(root.join(".git")).unwrap();
        let sections: Vec<String> = remotes
            .iter()
            .map(|(remote, url)| format!("[remote \"{remote}\"]\n\turl = {url}\n"))
            .collect();
        let config = sections.concat();
        fs::write(root.join(".git/config"), config).unwrap();
        root
    }
}

pub fn finding(kind: &str) -> Value {
    json!({
        "kind": kind,
        "where": "AGENTS.md",
        "consequence": "rework",
        "evidence": "the documented command no longer exists",
        "change": "update the command in AGENTS.md"
    })
}

pub fn submit(server: &mut Server, repo: &Path, rest: &Value) -> anyhow::Result<String> {
    let mut arguments = json!({"repo": repo.to_str().unwrap(), "ref": "abc123"});
    for (key, value) in rest.as_object().unwrap() {
        arguments[key] = value.clone();
    }
    server.call("submit", &arguments)
}
