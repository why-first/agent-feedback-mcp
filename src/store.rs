//! The collected findings: one JSON Lines file in the local data directory.
//!
//! A line is an iteration with its findings, a note that findings are addressed, a cluster, an assignment of findings
//! to a cluster or to none, or the tally of purged findings by kind. Only `address` can rewrite the file.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use crate::config;
use crate::identity::Identity;

const FILE: &str = "findings.jsonl";

pub const CLUSTER_STATUSES: [&str; 4] = ["watching", "issue", "exception", "closed"];
pub const WATCHING: &str = "watching";
pub const UNASSIGNED: &str = "none";
pub const DEFAULT_THRESHOLD: usize = 10;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub id: String,
    pub kind: String,
    pub place: String,
    pub consequence: String,
    pub evidence: String,
    pub change: String,
    pub addressed: bool,
    /// What the person who addressed the finding wrote down, such as the link to an issue.
    pub note: String,
    /// The id of the cluster the finding was assigned to.
    pub cluster: Option<String>,
    /// When the finding was addressed, as `timestamp`; empty while it is open.
    pub addressed_at: String,
}

/// A cause that recurs, with the number of distinct iterations at which it comes up for review.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cluster {
    pub id: String,
    pub title: String,
    pub description: String,
    pub status: String,
    pub threshold: usize,
    /// When the cluster was last written, as `timestamp`.
    pub updated: String,
}

#[derive(Debug, Default)]
pub struct ClusterUpdate {
    pub title: Option<String>,
    pub description: Option<String>,
    pub status: Option<String>,
    pub threshold: Option<usize>,
}

/// How often a kind was used by findings that have since been deleted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tally {
    pub repo: Identity,
    pub kind: String,
    pub count: usize,
    pub last: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Iteration {
    pub id: String,
    pub ts: String,
    pub client: String,
    /// The version of the server and the fingerprint of the kinds and exceptions it was started with.
    pub version: String,
    pub setup: String,
    pub repo: Identity,
    /// How the repository is shown: its path, with the host in front when the path exists on several hosts.
    pub name: String,
    pub reference: String,
    pub smooth: bool,
    pub findings: Vec<Finding>,
    pub helped: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Dataset {
    pub iterations: Vec<Iteration>,
    pub clusters: Vec<Cluster>,
    pub tally: Vec<Tally>,
}

impl Dataset {
    /// Every repository with an iteration or a count of deleted findings, each once.
    #[must_use]
    pub fn repositories(&self) -> Vec<&Identity> {
        let repos: BTreeSet<&Identity> = self
            .iterations
            .iter()
            .map(|i| &i.repo)
            .chain(self.tally.iter().map(|t| &t.repo))
            .collect();
        repos.into_iter().collect()
    }
}

pub struct Store {
    dir: PathBuf,
}

/// A moment in UTC, `2026-11-29T10:15:00Z`.
#[must_use]
pub fn format_time(utc_seconds: i64) -> String {
    let (days, rest) = (
        utc_seconds.div_euclid(86_400),
        utc_seconds.rem_euclid(86_400),
    );
    // civil date from days since 1970-01-01 (Howard Hinnant's algorithm)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

fn now_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// The current time in UTC.
#[must_use]
pub fn timestamp() -> String {
    format_time(now_seconds())
}

/// The moment `days` days ago in UTC; a record is older than that when its time is not after it.
fn days_ago(days: u32) -> String {
    format_time(now_seconds() - i64::from(days) * 86_400)
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn strings(value: &Value, key: &str) -> Vec<String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn identity(record: &Value) -> Identity {
    Identity::new(&text(record, "host"), &text(record, "repo"))
}

/// Counts a record without a host to the one repository with a host that its name ends, so that what was stored
/// under the last two path segments stays with its repository, then sets how each repository is shown.
fn attribute(dataset: &mut Dataset) {
    let known: Vec<Identity> = dataset.repositories().into_iter().cloned().collect();
    let successor = |repo: &Identity| {
        let mut candidates = known.iter().filter(|other| other.continues(repo));
        match (candidates.next(), candidates.next()) {
            (Some(only), None) => Some(only.clone()),
            _ => None,
        }
    };
    let repos = dataset
        .iterations
        .iter_mut()
        .map(|i| &mut i.repo)
        .chain(dataset.tally.iter_mut().map(|t| &mut t.repo));
    for repo in repos {
        if let Some(successor) = successor(repo) {
            *repo = successor;
        }
    }
    let known: Vec<Identity> = dataset.repositories().into_iter().cloned().collect();
    for iteration in &mut dataset.iterations {
        let shared = known
            .iter()
            .any(|other| other.path == iteration.repo.path && other.host != iteration.repo.host);
        iteration.name = if shared {
            iteration.repo.qualified()
        } else {
            iteration.repo.path.clone()
        };
    }
}

fn iteration(record: &Value) -> Option<Iteration> {
    let findings = record.get("findings").and_then(Value::as_array);
    Some(Iteration {
        id: record.get("id")?.as_str()?.to_string(),
        ts: text(record, "ts"),
        client: text(record, "client"),
        version: text(record, "version"),
        setup: text(record, "setup"),
        repo: identity(record),
        name: String::new(),
        reference: text(record, "ref"),
        smooth: record.get("smooth") == Some(&Value::Bool(true)),
        findings: findings
            .map(|items| {
                items
                    .iter()
                    .map(|f| Finding {
                        id: text(f, "id"),
                        kind: text(f, "kind"),
                        place: text(f, "where"),
                        consequence: text(f, "consequence"),
                        evidence: text(f, "evidence"),
                        change: text(f, "change"),
                        addressed: false,
                        note: String::new(),
                        cluster: None,
                        addressed_at: String::new(),
                    })
                    .collect()
            })
            .unwrap_or_default(),
        helped: strings(record, "helped"),
    })
}

fn cluster(record: &Value) -> Cluster {
    Cluster {
        id: text(record, "cluster"),
        title: text(record, "title"),
        description: text(record, "description"),
        status: text(record, "status"),
        threshold: record
            .get("threshold")
            .and_then(Value::as_u64)
            .and_then(|n| usize::try_from(n).ok())
            .unwrap_or(DEFAULT_THRESHOLD),
        updated: text(record, "ts"),
    }
}

fn tallies(record: &Value) -> Vec<Tally> {
    let repo = identity(record);
    let Some(kinds) = record.get("kinds").and_then(Value::as_object) else {
        return Vec::new();
    };
    kinds
        .iter()
        .map(|(kind, entry)| Tally {
            repo: repo.clone(),
            kind: kind.clone(),
            count: entry
                .get("count")
                .and_then(Value::as_u64)
                .and_then(|n| usize::try_from(n).ok())
                .unwrap_or_default(),
            last: text(entry, "last"),
        })
        .collect()
}

fn cluster_record(cluster: &Cluster) -> Value {
    json!({
        "ts": cluster.updated,
        "cluster": cluster.id,
        "title": cluster.title,
        "description": cluster.description,
        "status": cluster.status,
        "threshold": cluster.threshold,
    })
}

fn is_other_record(record: &Value) -> bool {
    ["addressed", "cluster", "assign", "tally"]
        .iter()
        .any(|key| record.get(key).is_some())
}

fn finding_ids(dataset: &Dataset) -> HashSet<&str> {
    dataset
        .iterations
        .iter()
        .flat_map(|i| i.findings.iter().map(|f| f.id.as_str()))
        .collect()
}

impl Store {
    #[must_use]
    pub fn new() -> Store {
        Store::in_directory(config::home().join("data"))
    }

    #[must_use]
    pub fn in_directory(dir: PathBuf) -> Store {
        Store { dir }
    }

    fn path(&self) -> PathBuf {
        self.dir.join(FILE)
    }

    /// Append one record as a line. A single write keeps lines of concurrent sessions apart.
    pub fn append(&self, record: &Value) -> Result<()> {
        fs::create_dir_all(&self.dir)
            .with_context(|| format!("cannot create {}", self.dir.display()))?;
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.path())
            .with_context(|| format!("cannot open {}", self.path().display()))?;
        file.write_all(format!("{record}\n").as_bytes())
            .with_context(|| format!("cannot write {}", self.path().display()))
    }

    fn lines(&self) -> Result<Vec<String>> {
        match fs::read_to_string(self.path()) {
            Ok(content) => Ok(content.lines().map(str::to_string).collect()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => {
                Err(error).with_context(|| format!("cannot read {}", self.path().display()))
            }
        }
    }

    /// Every iteration in the order it was recorded, with the addressed findings marked and the clusters.
    pub fn load(&self) -> Result<Dataset> {
        Ok(self.parse(&self.lines()?, true))
    }

    fn parse(&self, lines: &[String], report: bool) -> Dataset {
        let mut dataset = Dataset::default();
        let mut addressed: HashMap<String, (String, String)> = HashMap::new();
        let mut assigned: HashMap<String, String> = HashMap::new();
        for (number, line) in lines.iter().enumerate() {
            let Ok(record) = serde_json::from_str::<Value>(line) else {
                if report {
                    eprintln!(
                        "skipping unreadable line {} of {}",
                        number + 1,
                        self.path().display()
                    );
                }
                continue;
            };
            if record.get("addressed").is_some() {
                let (note, at) = (text(&record, "note"), text(&record, "ts"));
                for id in strings(&record, "addressed") {
                    addressed.insert(id, (note.clone(), at.clone()));
                }
            } else if record.get("cluster").is_some() {
                let cluster = cluster(&record);
                match dataset.clusters.iter_mut().find(|c| c.id == cluster.id) {
                    Some(known) => *known = cluster,
                    None => dataset.clusters.push(cluster),
                }
            } else if record.get("assign").is_some() {
                let cluster = text(&record, "assign");
                for id in strings(&record, "findings") {
                    if cluster == UNASSIGNED {
                        assigned.remove(&id);
                    } else {
                        assigned.insert(id, cluster.clone());
                    }
                }
            } else if let Some(tally) = record.get("tally") {
                dataset.tally.extend(tallies(tally));
            } else if let Some(iteration) = iteration(&record) {
                dataset.iterations.push(iteration);
            }
        }
        for finding in dataset
            .iterations
            .iter_mut()
            .flat_map(|i| i.findings.iter_mut())
        {
            if let Some((note, at)) = addressed.get(&finding.id) {
                finding.addressed = true;
                finding.note.clone_from(note);
                finding.addressed_at.clone_from(at);
            }
            finding.cluster = assigned
                .get(&finding.id)
                .filter(|id| dataset.clusters.iter().any(|c| &c.id == *id))
                .cloned();
        }
        attribute(&mut dataset);
        dataset
    }

    /// Mark known findings as addressed with an optional note, then return how many expired findings were removed.
    pub fn address(
        &self,
        ids: &[String],
        note: Option<&str>,
        retention_days: u32,
    ) -> Result<usize> {
        let dataset = self.load()?;
        require_known(&dataset, ids)?;
        let mut record = json!({"ts": timestamp(), "addressed": ids});
        if let Some(note) = note {
            record["note"] = json!(note);
        }
        self.append(&record)?;
        self.purge_addressed(retention_days)
    }

    /// Append the iterations of a findings file whose ids are not known yet. Returns how many were imported, how many
    /// were known already and how many lines were not an iteration or not readable.
    pub fn import(&self, content: &str) -> Result<(usize, usize, usize)> {
        let mut known: HashSet<String> =
            self.load()?.iterations.into_iter().map(|i| i.id).collect();
        let (mut imported, mut skipped, mut ignored) = (0, 0, 0);
        for line in content.lines().filter(|l| !l.trim().is_empty()) {
            let record = serde_json::from_str::<Value>(line).ok();
            let iteration = record
                .as_ref()
                .filter(|r| !is_other_record(r))
                .and_then(iteration);
            match (record, iteration) {
                (Some(record), Some(iteration)) if known.insert(iteration.id.clone()) => {
                    self.append(&record)?;
                    imported += 1;
                }
                (_, Some(_)) => skipped += 1,
                _ => ignored += 1,
            }
        }
        Ok((imported, skipped, ignored))
    }

    /// Group findings of one cause under a new watched cluster and return its id.
    pub fn create_cluster(
        &self,
        title: &str,
        description: &str,
        threshold: Option<usize>,
    ) -> Result<String> {
        if title.trim().is_empty() || description.trim().is_empty() {
            bail!("a cluster needs a title and a description");
        }
        let threshold = valid_threshold(threshold.unwrap_or(DEFAULT_THRESHOLD))?;
        let dataset = self.load()?;
        let next = dataset
            .clusters
            .iter()
            .filter_map(|c| c.id.strip_prefix('c')?.parse::<usize>().ok())
            .max()
            .unwrap_or_default()
            + 1;
        let cluster = Cluster {
            id: format!("c{next}"),
            title: title.trim().to_string(),
            description: description.trim().to_string(),
            status: WATCHING.to_string(),
            threshold,
            updated: timestamp(),
        };
        self.append(&cluster_record(&cluster))?;
        Ok(cluster.id)
    }

    /// Assign findings to a cluster or clear their assignment with `none`.
    pub fn assign(&self, cluster: &str, ids: &[String]) -> Result<()> {
        let dataset = self.load()?;
        if cluster != UNASSIGNED {
            require_cluster(&dataset, cluster)?;
        }
        require_known(&dataset, ids)?;
        self.append(&json!({"ts": timestamp(), "assign": cluster, "findings": ids}))
    }

    /// Append the cluster with the supplied fields updated.
    pub fn update_cluster(&self, cluster: &str, update: ClusterUpdate) -> Result<()> {
        let dataset = self.load()?;
        let mut current = require_cluster(&dataset, cluster)?.clone();
        if let Some(title) = update.title {
            let title = title.trim();
            if title.is_empty() {
                bail!("--title needs a non-empty title");
            }
            current.title = title.to_string();
        }
        if let Some(description) = update.description {
            let description = description.trim();
            if description.is_empty() {
                bail!("--about needs a non-empty description");
            }
            current.description = description.to_string();
        }
        if let Some(status) = update.status {
            if !CLUSTER_STATUSES.contains(&status.as_str()) {
                bail!("--status takes {}", CLUSTER_STATUSES.join(", "));
            }
            current.status = status;
        }
        if let Some(threshold) = update.threshold {
            current.threshold = valid_threshold(threshold)?;
        }
        current.updated = timestamp();
        self.append(&cluster_record(&current))
    }

    /// Remove the findings that were addressed more than `retention_days` days ago and the notes about them, except
    /// the findings of watched clusters, and the clusters that are no longer watched, have no finding left and were
    /// not written within the retention period. Iterations stay, so rates remain correct, and the kinds of the removed
    /// findings are counted in a tally. Returns how many findings were removed.
    fn purge_addressed(&self, retention_days: u32) -> Result<usize> {
        let lines = self.lines()?;
        let dataset = self.parse(&lines, false);
        let cutoff = days_ago(retention_days);
        let findings: Vec<&Finding> = dataset
            .iterations
            .iter()
            .flat_map(|i| &i.findings)
            .collect();
        let in_watched_cluster = |f: &Finding| {
            dataset
                .clusters
                .iter()
                .any(|c| c.status == WATCHING && f.cluster.as_deref() == Some(c.id.as_str()))
        };
        let purged: HashSet<&str> = findings
            .iter()
            .filter(|f| f.addressed && f.addressed_at <= cutoff && !in_watched_cluster(f))
            .map(|f| f.id.as_str())
            .collect();
        let known: HashSet<&str> = findings.iter().map(|f| f.id.as_str()).collect();
        let members_of = |cluster: &Cluster| -> Vec<&str> {
            findings
                .iter()
                .filter(|f| f.cluster.as_deref() == Some(cluster.id.as_str()))
                .map(|f| f.id.as_str())
                .filter(|id| !purged.contains(id))
                .collect()
        };
        let retained: Vec<(&Cluster, Vec<&str>)> = dataset
            .clusters
            .iter()
            .map(|c| (c, members_of(c)))
            .filter(|(c, members)| {
                c.status == WATCHING || !members.is_empty() || c.updated > cutoff
            })
            .collect();
        if purged.is_empty() && retained.len() == dataset.clusters.len() {
            return Ok(0);
        }
        let mut removed = 0;
        let mut counted: BTreeMap<(Identity, String), (usize, String)> = BTreeMap::new();
        let mut kept = String::new();
        let mut keep_line = |record: &str| {
            kept.push_str(record);
            kept.push('\n');
        };
        for line in &lines {
            let Ok(mut record) = serde_json::from_str::<Value>(line) else {
                keep_line(line);
                continue;
            };
            if record.get("addressed").is_some() {
                let remaining: Vec<String> = strings(&record, "addressed")
                    .into_iter()
                    .filter(|id| known.contains(id.as_str()) && !purged.contains(id.as_str()))
                    .collect();
                if !remaining.is_empty() {
                    record["addressed"] = json!(remaining);
                    keep_line(&record.to_string());
                }
            } else if record.get("cluster").is_none() && record.get("assign").is_none() {
                let repo = identity(&record);
                let ts = text(&record, "ts");
                if let Some(items) = record.get_mut("findings").and_then(Value::as_array_mut) {
                    let before = items.len();
                    items.retain(|f| {
                        let drop = purged.contains(text(f, "id").as_str());
                        if drop {
                            let entry = counted.entry((repo.clone(), text(f, "kind"))).or_default();
                            entry.0 += 1;
                            if ts > entry.1 {
                                entry.1.clone_from(&ts);
                            }
                        }
                        !drop
                    });
                    removed += before - items.len();
                }
                keep_line(&record.to_string());
            }
        }
        let mut repos: BTreeMap<&Identity, serde_json::Map<String, Value>> = BTreeMap::new();
        for ((repo, kind), (count, last)) in &counted {
            repos
                .entry(repo)
                .or_default()
                .insert(kind.clone(), json!({"count": count, "last": last}));
        }
        for (repo, kinds) in repos {
            keep_line(
                &json!({"ts": timestamp(), "tally": {"repo": repo.path, "host": repo.host(), "kinds": kinds}})
                    .to_string(),
            );
        }
        for (cluster, members) in &retained {
            keep_line(&cluster_record(cluster).to_string());
            if !members.is_empty() {
                keep_line(
                    &json!({"ts": timestamp(), "assign": cluster.id, "findings": members})
                        .to_string(),
                );
            }
        }
        let temporary = self.dir.join(format!("{FILE}.tmp"));
        fs::write(&temporary, kept)
            .and_then(|()| fs::rename(&temporary, self.path()))
            .with_context(|| format!("cannot rewrite {}", self.path().display()))?;
        Ok(removed)
    }
}

fn valid_threshold(threshold: usize) -> Result<usize> {
    if threshold == 0 {
        bail!("a threshold is at least 1");
    }
    Ok(threshold)
}

fn require_known(dataset: &Dataset, ids: &[String]) -> Result<()> {
    let known = finding_ids(dataset);
    match ids.iter().find(|id| !known.contains(id.as_str())) {
        Some(unknown) => bail!("unknown finding id: {unknown}"),
        None => Ok(()),
    }
}

fn require_cluster<'a>(dataset: &'a Dataset, id: &str) -> Result<&'a Cluster> {
    dataset
        .clusters
        .iter()
        .find(|c| c.id == id)
        .ok_or_else(|| anyhow::anyhow!("unknown cluster id: {id}"))
}

impl Default for Store {
    fn default() -> Store {
        Store::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_moment_is_shown_in_utc() {
        assert_eq!(format_time(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_time(1_800_000_000), "2027-01-15T08:00:00Z");
    }

    #[test]
    fn the_current_timestamp_has_the_shape_of_a_utc_iso_time() {
        let t = timestamp();
        assert!(
            t.len() == 20 && t.starts_with("20") && t.as_bytes()[10] == b'T' && t.ends_with('Z'),
            "{t}"
        );
    }
}
