//! The local configuration: which kinds of findings exist, which topics agents leave out and where feedback is off.
//!
//! `~/.agent-feedback-mcp/feedback.yaml` (or `$AGENT_FEEDBACK_MCP_HOME/feedback.yaml`) is optional; without it the
//! defaults apply.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use yaml_rust2::{Yaml, YamlLoader};

use crate::identity;

pub const MAX_KINDS: usize = 12;
pub const MAX_EXCEPTIONS: usize = 10;
pub const MAX_EXCEPTION_CHARS: usize = 160;
pub const DEFAULT_RETENTION_DAYS: u32 = 365;
pub const MAX_RETENTION_DAYS: u32 = 36_500;
/// The kind for findings that fit no configured kind. It always exists and always comes last.
pub const OTHER: &str = "other";
const OTHER_HINT: &str = "anything that fits none of the above; say what it is in the evidence";

pub const DEFAULT_KINDS: [(&str, &str); 6] = [
    (
        "missing-context",
        "needed information was not where it should be, or not available at all",
    ),
    (
        "stale-context",
        "documentation, a rule or a configuration was outdated or misleading",
    ),
    (
        "unclear-requirement",
        "the task left open what was wanted, so a decision or a question was needed",
    ),
    (
        "tool-gap",
        "a tool was missing, unsuitable, too noisy or too slow for the job",
    ),
    (
        "late-failure",
        "a check, gate or hook failed late, after work it could have prevented",
    ),
    (
        "environment",
        "setup, permissions, dependencies or slow commands got in the way",
    ),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kind {
    pub id: String,
    pub hint: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// Whether feedback is collected in repositories without an override.
    pub enabled: bool,
    /// The configured kinds followed by [`OTHER`].
    pub kinds: Vec<Kind>,
    /// Topics that are decided or handled elsewhere; agents are told not to report them.
    pub exceptions: Vec<String>,
    /// Minimum age of an addressed finding before `address` can delete it; 0 allows immediate deletion.
    pub retention_days: u32,
    overrides: Vec<(String, bool)>,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            enabled: true,
            kinds: with_other(
                DEFAULT_KINDS
                    .iter()
                    .map(|(id, hint)| Kind {
                        id: (*id).to_string(),
                        hint: (*hint).to_string(),
                    })
                    .collect(),
            ),
            exceptions: Vec::new(),
            retention_days: DEFAULT_RETENTION_DAYS,
            overrides: Vec::new(),
        }
    }
}

#[must_use]
pub fn home() -> PathBuf {
    match std::env::var_os("AGENT_FEEDBACK_MCP_HOME") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default()
            .join(".agent-feedback-mcp"),
    }
}

#[must_use]
pub fn config_path() -> PathBuf {
    home().join("feedback.yaml")
}

fn with_other(mut kinds: Vec<Kind>) -> Vec<Kind> {
    kinds.push(Kind {
        id: OTHER.to_string(),
        hint: OTHER_HINT.to_string(),
    });
    kinds
}

impl Config {
    /// The configuration at `path`, or the defaults when there is no such file.
    pub fn load(path: &Path) -> Result<Config> {
        match fs::read_to_string(path) {
            Ok(text) => Config::parse(&text).with_context(|| format!("in {}", path.display())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
            Err(error) => Err(error).with_context(|| format!("cannot read {}", path.display())),
        }
    }

    pub fn load_default() -> Result<Config> {
        Config::load(&config_path())
    }

    pub fn parse(text: &str) -> Result<Config> {
        let documents =
            YamlLoader::load_from_str(text).map_err(|e| anyhow!("invalid YAML: {e}"))?;
        let document = documents.first().cloned().unwrap_or(Yaml::Null);
        let mut config = Config::default();
        match &document["enabled"] {
            Yaml::BadValue | Yaml::Null => {}
            Yaml::Boolean(enabled) => config.enabled = *enabled,
            _ => bail!("enabled must be true or false"),
        }
        match &document["kinds"] {
            Yaml::BadValue | Yaml::Null => {}
            Yaml::Hash(map) => config.kinds = with_other(kinds(map)?),
            _ => bail!("kinds must be a mapping of id to hint"),
        }
        config.exceptions = exceptions(&document["exceptions"])?;
        match &document["retention_days"] {
            Yaml::BadValue | Yaml::Null => {}
            Yaml::Integer(days) => {
                config.retention_days = u32::try_from(*days)
                    .ok()
                    .filter(|days| *days <= MAX_RETENTION_DAYS)
                    .ok_or_else(|| {
                        anyhow!("retention_days must be between 0 and {MAX_RETENTION_DAYS}")
                    })?;
            }
            _ => bail!("retention_days must be a number of days"),
        }
        config.overrides = overrides(&document["repos"])?;
        Ok(config)
    }

    /// Whether feedback is collected for the repository with this identity (see [`identity::of`]).
    #[must_use]
    pub fn is_enabled(&self, identity: &str) -> bool {
        self.overrides
            .iter()
            .find(|(key, _)| identity::matches(identity, key))
            .map_or(self.enabled, |(_, enabled)| *enabled)
    }

    /// A short fingerprint of what shapes the reports an agent makes, the kinds with their hints and the exceptions,
    /// so that iterations collected under different conditions can be told apart later.
    #[must_use]
    pub fn setup(&self) -> String {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        let kinds = self.kinds.iter().map(|k| format!("k:{}={}", k.id, k.hint));
        let exceptions = self.exceptions.iter().map(|e| format!("e:{e}"));
        for part in kinds.chain(exceptions) {
            for byte in part.bytes().chain(std::iter::once(0)) {
                hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
            }
        }
        format!("{:08x}", u32::try_from(hash >> 32).unwrap_or_default())
    }

    #[must_use]
    pub fn override_count(&self) -> usize {
        self.overrides.len()
    }
}

fn kinds(map: &yaml_rust2::yaml::Hash) -> Result<Vec<Kind>> {
    if map.len() > MAX_KINDS {
        bail!(
            "at most {MAX_KINDS} kinds are allowed besides `{OTHER}`: every kind costs tokens in each session"
        );
    }
    map.iter()
        .map(|(key, value)| {
            let id = key.as_str().unwrap_or_default();
            let valid = id.starts_with(|c: char| c.is_ascii_lowercase())
                && id
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
            if !valid {
                bail!("kind `{id}` must start with a lowercase letter and use only lowercase letters, digits and hyphens");
            }
            if id == OTHER {
                bail!("kind `{OTHER}` always exists and must not be listed");
            }
            let hint = match value {
                Yaml::String(hint) => hint.split_whitespace().collect::<Vec<_>>().join(" "),
                _ => bail!("kind `{id}` needs a one-line hint"),
            };
            Ok(Kind {
                id: id.to_string(),
                hint,
            })
        })
        .collect()
}

fn exceptions(value: &Yaml) -> Result<Vec<String>> {
    let items = match value {
        Yaml::BadValue | Yaml::Null => return Ok(Vec::new()),
        Yaml::Array(items) => items,
        _ => bail!("exceptions must be a list of short statements"),
    };
    if items.len() > MAX_EXCEPTIONS {
        bail!(
            "at most {MAX_EXCEPTIONS} exceptions are allowed: every one costs tokens in each session"
        );
    }
    items
        .iter()
        .map(|item| {
            let text = item.as_str().map(str::trim).unwrap_or_default();
            if text.is_empty() || text.chars().count() > MAX_EXCEPTION_CHARS {
                bail!(
                    "each exception must be a statement of 1 to {MAX_EXCEPTION_CHARS} characters"
                );
            }
            Ok(text.to_string())
        })
        .collect()
}

fn overrides(value: &Yaml) -> Result<Vec<(String, bool)>> {
    let map = match value {
        Yaml::BadValue | Yaml::Null => return Ok(Vec::new()),
        Yaml::Hash(map) => map,
        _ => bail!("repos must be a mapping of repository name to settings"),
    };
    map.iter()
        .map(|(key, settings)| {
            let name = key.as_str().unwrap_or_default();
            match &settings["enabled"] {
                Yaml::Boolean(enabled) if !name.is_empty() => Ok((name.to_string(), *enabled)),
                _ => bail!("repos.{name}.enabled must be true or false"),
            }
        })
        .collect()
}
