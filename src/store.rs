//! The collected findings: one append-only JSON Lines file in the local data directory.
//!
//! A line is either an iteration with its findings or a note that findings are addressed. Only `purge` rewrites the
//! file, and only to drop addressed findings.

use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use crate::config;

const FILE: &str = "findings.jsonl";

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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Iteration {
    pub id: String,
    pub ts: String,
    pub client: String,
    pub repo: String,
    pub reference: String,
    pub smooth: bool,
    pub findings: Vec<Finding>,
    pub helped: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Dataset {
    pub iterations: Vec<Iteration>,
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

/// The current time in UTC.
#[must_use]
pub fn timestamp() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
    format_time(seconds)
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

fn iteration(record: &Value) -> Option<Iteration> {
    let findings = record.get("findings").and_then(Value::as_array);
    Some(Iteration {
        id: record.get("id")?.as_str()?.to_string(),
        ts: text(record, "ts"),
        client: text(record, "client"),
        repo: text(record, "repo"),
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
                    })
                    .collect()
            })
            .unwrap_or_default(),
        helped: strings(record, "helped"),
    })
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

    /// Every iteration in the order it was recorded, with the addressed findings marked.
    pub fn load(&self) -> Result<Dataset> {
        let mut dataset = Dataset::default();
        let mut addressed: HashMap<String, String> = HashMap::new();
        for (number, line) in self.lines()?.iter().enumerate() {
            let Ok(record) = serde_json::from_str::<Value>(line) else {
                eprintln!(
                    "skipping unreadable line {} of {}",
                    number + 1,
                    self.path().display()
                );
                continue;
            };
            if record.get("addressed").is_some() {
                let note = text(&record, "note");
                for id in strings(&record, "addressed") {
                    addressed.insert(id, note.clone());
                }
            } else if let Some(iteration) = iteration(&record) {
                dataset.iterations.push(iteration);
            }
        }
        for finding in dataset
            .iterations
            .iter_mut()
            .flat_map(|i| i.findings.iter_mut())
        {
            if let Some(note) = addressed.get(&finding.id) {
                finding.addressed = true;
                finding.note.clone_from(note);
            }
        }
        Ok(dataset)
    }

    /// Mark findings as addressed, with an optional note; every id must exist.
    pub fn address(&self, ids: &[String], note: Option<&str>) -> Result<()> {
        let dataset = self.load()?;
        let known: HashSet<&str> = dataset
            .iterations
            .iter()
            .flat_map(|i| i.findings.iter().map(|f| f.id.as_str()))
            .collect();
        if let Some(unknown) = ids.iter().find(|id| !known.contains(id.as_str())) {
            bail!("unknown finding id: {unknown}");
        }
        let mut record = json!({"ts": timestamp(), "addressed": ids});
        if let Some(note) = note {
            record["note"] = json!(note);
        }
        self.append(&record)
    }

    /// Remove the addressed findings and the notes about them; iterations stay, so rates remain correct.
    /// Returns how many findings were removed.
    pub fn purge_addressed(&self) -> Result<usize> {
        let lines = self.lines()?;
        let mut addressed = HashSet::new();
        for record in lines
            .iter()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        {
            addressed.extend(strings(&record, "addressed"));
        }
        let mut removed = 0;
        let mut notes = 0;
        let mut kept = String::new();
        for line in &lines {
            let record = serde_json::from_str::<Value>(line).ok();
            let kept_line = match record {
                Some(record) if record.get("addressed").is_some() => {
                    notes += 1;
                    continue;
                }
                Some(mut record) => {
                    if let Some(items) = record.get_mut("findings").and_then(Value::as_array_mut) {
                        let before = items.len();
                        items.retain(|f| !addressed.contains(&text(f, "id")));
                        removed += before - items.len();
                    }
                    record.to_string()
                }
                None => line.clone(),
            };
            kept.push_str(&kept_line);
            kept.push('\n');
        }
        if removed > 0 || notes > 0 {
            let temporary = self.dir.join(format!("{FILE}.tmp"));
            fs::write(&temporary, kept)
                .and_then(|()| fs::rename(&temporary, self.path()))
                .with_context(|| format!("cannot rewrite {}", self.path().display()))?;
        }
        Ok(removed)
    }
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
