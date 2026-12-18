//! The local configuration: which kinds of findings exist, which topics agents leave out, where feedback is off and
//! how the review hands over a cause.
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

/// The ways in which the review hands over a cause that needs a change, by the name the configuration uses.
pub const WAYS: [(&str, Via); 5] = [
    ("github", Via::Github),
    ("gitlab", Via::Gitlab),
    ("file", Via::File),
    ("session", Via::Session),
    ("custom", Via::Custom),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Via {
    Github,
    Gitlab,
    File,
    Session,
    Custom,
}

impl Via {
    #[must_use]
    pub fn name(self) -> &'static str {
        WAYS.iter()
            .find(|(_, via)| *via == self)
            .map_or("", |(name, _)| name)
    }
}

/// How the review hands over a cause. The server only validates and reports it; the review skill acts on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Handoff {
    pub via: Via,
    /// What to do for [`Via::Custom`]; for a preset an addition to its steps, or empty.
    pub instructions: String,
}

impl Default for Handoff {
    fn default() -> Handoff {
        Handoff {
            via: Via::Github,
            instructions: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Override {
    name: String,
    enabled: Option<bool>,
    handoff: Option<Handoff>,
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
    /// How a cause is handed over in repositories without an override.
    pub handoff: Handoff,
    pub product_feedback: bool,
    overrides: Vec<Override>,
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
            handoff: Handoff::default(),
            product_feedback: false,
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
        if let Some(handoff) = handoff(&document["handoff"], "handoff", false)? {
            config.handoff = handoff;
        }
        match &document["product_feedback"] {
            Yaml::BadValue => {}
            Yaml::Boolean(value) => config.product_feedback = *value,
            _ => bail!("product_feedback must be true or false"),
        }
        config.overrides = overrides(&document["repos"])?;
        Ok(config)
    }

    /// What the entries that name the repository `qualified` (see [`identity::Identity::qualified`]) set, the entry
    /// that names most of it first.
    fn settings<'a, T>(
        &'a self,
        qualified: &str,
        setting: impl Fn(&'a Override) -> Option<T>,
    ) -> Option<T> {
        let mut entries: Vec<&Override> = self
            .overrides
            .iter()
            .filter(|entry| identity::matches(qualified, &entry.name))
            .collect();
        entries.sort_by_key(|entry| std::cmp::Reverse(identity::specificity(&entry.name)));
        entries.into_iter().find_map(setting)
    }

    /// Whether feedback is collected for the repository `qualified`.
    #[must_use]
    pub fn is_enabled(&self, qualified: &str) -> bool {
        self.settings(qualified, |entry| entry.enabled)
            .unwrap_or(self.enabled)
    }

    /// How a cause is handed over for the repository `qualified`: its own way as a whole, else the default.
    #[must_use]
    pub fn handoff_for(&self, qualified: &str) -> &Handoff {
        self.settings(qualified, |entry| entry.handoff.as_ref())
            .unwrap_or(&self.handoff)
    }

    /// The repositories that deviate from the default hand-over, as configured.
    pub fn handoff_overrides(&self) -> impl Iterator<Item = (&str, &Handoff)> {
        self.overrides
            .iter()
            .filter_map(|entry| Some((entry.name.as_str(), entry.handoff.as_ref()?)))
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

/// The hand-over under `key`. A repository names its way; the default may leave it out.
fn handoff(value: &Yaml, key: &str, via_required: bool) -> Result<Option<Handoff>> {
    match value {
        Yaml::BadValue | Yaml::Null => return Ok(None),
        Yaml::Hash(_) => {}
        _ => bail!("{key} must be a mapping with via and instructions"),
    }
    let names = || WAYS.map(|(name, _)| name).join(", ");
    let via = match &value["via"] {
        Yaml::BadValue | Yaml::Null if !via_required => Via::Github,
        Yaml::String(name) => WAYS
            .iter()
            .find(|(way, _)| way == name)
            .map(|(_, via)| *via)
            .ok_or_else(|| anyhow!("{key}.via must be one of {}, not `{name}`", names()))?,
        _ => bail!("{key}.via must be one of {}", names()),
    };
    let instructions = match &value["instructions"] {
        Yaml::BadValue | Yaml::Null => String::new(),
        Yaml::String(text) => text.trim().to_string(),
        _ => bail!("{key}.instructions must be a text"),
    };
    if via == Via::Custom && instructions.is_empty() {
        bail!("{key}.via custom needs {key}.instructions that say how a cause is handed over");
    }
    Ok(Some(Handoff { via, instructions }))
}

fn overrides(value: &Yaml) -> Result<Vec<Override>> {
    let map = match value {
        Yaml::BadValue | Yaml::Null => return Ok(Vec::new()),
        Yaml::Hash(map) => map,
        _ => bail!("repos must be a mapping of repository name to settings"),
    };
    map.iter()
        .map(|(key, settings)| {
            let name = key.as_str().unwrap_or_default();
            let enabled = match &settings["enabled"] {
                Yaml::BadValue | Yaml::Null => None,
                Yaml::Boolean(enabled) => Some(*enabled),
                _ => bail!("repos.{name}.enabled must be true or false"),
            };
            let handoff = handoff(&settings["handoff"], &format!("repos.{name}.handoff"), true)?;
            if name.is_empty() || (enabled.is_none() && handoff.is_none()) {
                bail!("repos.{name} needs enabled or handoff");
            }
            Ok(Override {
                name: name.to_string(),
                enabled,
                handoff,
            })
        })
        .collect()
}
