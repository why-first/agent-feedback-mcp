//! The commands that evaluate the collected findings: summary, findings and check.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};

use crate::config::Config;
use crate::identity;
use crate::store::{Dataset, Finding, Iteration};
use crate::tools::{CONSEQUENCES, Server};

/// The command line is a client of the server named `cli`; it stores what the tool stores.
pub fn submit(server: &mut Server, input: &str) -> Result<String> {
    server.client = "cli".to_string();
    let arguments = serde_json::from_str(input).context("standard input is not valid JSON")?;
    server.call("submit", &arguments)
}

const HELPED_SHOWN: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Open,
    Addressed,
    All,
}

#[derive(Debug, Clone)]
pub struct Filter {
    pub repo: Option<String>,
    pub status: Status,
    pub kind: Option<String>,
    pub place: Option<String>,
    /// A day, `2026-11-29`: only iterations from that day on.
    pub since: Option<String>,
}

fn options(args: &[String], allowed: &[&str]) -> Result<Vec<(String, String)>> {
    let mut args = args.iter();
    let mut pairs = Vec::new();
    while let Some(flag) = args.next() {
        if !allowed.contains(&flag.as_str()) {
            bail!("unknown option: {flag}");
        }
        let value = args.next().ok_or_else(|| anyhow!("{flag} needs a value"))?;
        pairs.push((flag.clone(), value.clone()));
    }
    Ok(pairs)
}

/// A repository by name, or by the absolute path of a folder in it.
fn repository(value: &str) -> String {
    if Path::new(value).is_absolute() {
        identity::of(Path::new(value))
    } else {
        value.to_string()
    }
}

fn day(value: &str) -> Result<String> {
    let digits = |range: std::ops::Range<usize>| {
        value
            .get(range)
            .is_some_and(|part| part.bytes().all(|b| b.is_ascii_digit()))
    };
    if value.len() == 10
        && digits(0..4)
        && digits(5..7)
        && digits(8..10)
        && value.as_bytes()[4] == b'-'
        && value.as_bytes()[7] == b'-'
    {
        Ok(value.to_string())
    } else {
        bail!("--since takes a day like 2026-11-29")
    }
}

impl Filter {
    /// The options of `findings`: `--repo`, `--since`, `--status`, `--kind` and `--where`.
    pub fn parse(args: &[String]) -> Result<Filter> {
        let mut filter = Filter::for_summary(&[])?;
        let allowed = ["--repo", "--since", "--status", "--kind", "--where"];
        for (flag, value) in options(args, &allowed)? {
            match flag.as_str() {
                "--repo" => filter.repo = Some(repository(&value)),
                "--since" => filter.since = Some(day(&value)?),
                "--kind" => filter.kind = Some(value),
                "--where" => filter.place = Some(value),
                _ => {
                    filter.status = match value.as_str() {
                        "open" => Status::Open,
                        "addressed" => Status::Addressed,
                        "all" => Status::All,
                        _ => bail!("--status takes open, addressed or all"),
                    };
                }
            }
        }
        Ok(filter)
    }

    /// The options of `summary`: `--repo` and `--since`.
    pub fn for_summary(args: &[String]) -> Result<Filter> {
        let mut filter = Filter {
            repo: None,
            status: Status::Open,
            kind: None,
            place: None,
            since: None,
        };
        for (flag, value) in options(args, &["--repo", "--since"])? {
            if flag == "--repo" {
                filter.repo = Some(repository(&value));
            } else {
                filter.since = Some(day(&value)?);
            }
        }
        Ok(filter)
    }

    fn takes_iteration(&self, iteration: &Iteration) -> bool {
        self.repo
            .as_ref()
            .is_none_or(|repo| identity::matches(&iteration.repo, repo))
            && self
                .since
                .as_ref()
                .is_none_or(|since| iteration.ts.as_str() >= since.as_str())
    }

    fn takes_finding(&self, finding: &Finding) -> bool {
        let status = match self.status {
            Status::Open => !finding.addressed,
            Status::Addressed => finding.addressed,
            Status::All => true,
        };
        status
            && self.kind.as_ref().is_none_or(|kind| &finding.kind == kind)
            && self
                .place
                .as_ref()
                .is_none_or(|place| finding.place.to_lowercase().contains(&place.to_lowercase()))
    }
}

fn severity(consequence: &str) -> usize {
    CONSEQUENCES
        .iter()
        .position(|c| *c == consequence)
        .unwrap_or_default()
}

fn ranked(counts: BTreeMap<&str, usize>) -> Vec<(&str, usize)> {
    let mut counts: Vec<(&str, usize)> = counts.into_iter().collect();
    counts.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    counts
}

/// The iterations and open findings, counted by place, kind and consequence.
#[must_use]
pub fn summary(dataset: &Dataset, filter: &Filter) -> String {
    let iterations: Vec<&Iteration> = dataset
        .iterations
        .iter()
        .filter(|i| filter.takes_iteration(i))
        .collect();
    if iterations.is_empty() {
        return "no feedback collected yet\n".to_string();
    }
    let smooth = iterations.iter().filter(|i| i.smooth).count();
    let all: Vec<&Finding> = iterations.iter().flat_map(|i| &i.findings).collect();
    let open: Vec<&Finding> = all.iter().copied().filter(|f| !f.addressed).collect();
    let mut out = format!(
        "iterations: {}, smooth: {} ({}%)\nfindings: {} open, {} addressed\n",
        iterations.len(),
        smooth,
        smooth * 100 / iterations.len(),
        open.len(),
        all.len() - open.len()
    );
    if !open.is_empty() {
        out.push_str(&open_findings(&open));
    }
    let mut helped: BTreeMap<&str, usize> = BTreeMap::new();
    for text in iterations.iter().flat_map(|i| &i.helped) {
        *helped.entry(text).or_default() += 1;
    }
    if !helped.is_empty() {
        out.push_str("helped (keep as is): count | what\n");
        for (text, count) in ranked(helped).into_iter().take(HELPED_SHOWN) {
            let _ = writeln!(out, "  {count} | {text}");
        }
    }
    out
}

fn open_findings(open: &[&Finding]) -> String {
    let mut places: BTreeMap<&str, Vec<&Finding>> = BTreeMap::new();
    for finding in open {
        places.entry(&finding.place).or_default().push(finding);
    }
    let mut places: Vec<(&str, Vec<&Finding>)> = places.into_iter().collect();
    let worst = |findings: &[&Finding]| {
        findings
            .iter()
            .map(|f| severity(&f.consequence))
            .max()
            .unwrap_or_default()
    };
    places.sort_by(|a, b| (b.1.len(), worst(&b.1), a.0).cmp(&(a.1.len(), worst(&a.1), b.0)));
    let mut out =
        String::from("open findings by place: where | count | worst consequence | kinds\n");
    for (place, findings) in &places {
        let mut kinds: Vec<&str> = Vec::new();
        for finding in findings {
            if !kinds.contains(&finding.kind.as_str()) {
                kinds.push(&finding.kind);
            }
        }
        let _ = writeln!(
            out,
            "  {place} | {} | {} | {}",
            findings.len(),
            CONSEQUENCES[worst(findings)],
            kinds.join(", ")
        );
    }
    let mut by_kind: BTreeMap<&str, usize> = BTreeMap::new();
    let mut by_consequence: BTreeMap<&str, usize> = BTreeMap::new();
    for finding in open {
        *by_kind.entry(&finding.kind).or_default() += 1;
        *by_consequence.entry(&finding.consequence).or_default() += 1;
    }
    let join = |counts: Vec<(&str, usize)>| {
        counts
            .iter()
            .map(|(name, count)| format!("{name} {count}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let _ = writeln!(out, "by kind: {}", join(ranked(by_kind)));
    let mut consequences: Vec<(&str, usize)> = by_consequence.into_iter().collect();
    consequences.sort_by_key(|(name, _)| std::cmp::Reverse(severity(name)));
    let _ = writeln!(out, "by consequence: {}", join(consequences));
    out
}

/// The arguments of `address`: finding ids and an optional `--note TEXT`.
pub fn address_arguments(args: &[String]) -> Result<(Vec<String>, Option<String>)> {
    let mut ids = Vec::new();
    let mut note = None;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg == "--note" {
            match args.next().map(|text| text.trim()) {
                Some(text) if !text.is_empty() => note = Some(text.to_string()),
                _ => bail!("--note needs a text"),
            }
        } else if arg.starts_with("--") {
            bail!("unknown option: {arg}");
        } else {
            ids.push(arg.clone());
        }
    }
    if ids.is_empty() {
        bail!("give at least one finding id");
    }
    Ok((ids, note))
}

/// The findings that match the filter, one block each.
#[must_use]
pub fn findings(dataset: &Dataset, filter: &Filter) -> String {
    let mut out = String::new();
    for iteration in dataset
        .iterations
        .iter()
        .filter(|i| filter.takes_iteration(i))
    {
        for finding in iteration
            .findings
            .iter()
            .filter(|f| filter.takes_finding(f))
        {
            let _ = write!(
                out,
                "{} | {} | {} | {} | {}\n  kind: {} | consequence: {} | where: {}\n  evidence: {}\n  change: {}\n",
                finding.id,
                iteration.repo,
                iteration.ts.get(..10).unwrap_or(&iteration.ts),
                iteration.reference,
                if finding.addressed {
                    "addressed"
                } else {
                    "open"
                },
                finding.kind,
                finding.consequence,
                finding.place,
                finding.evidence,
                finding.change
            );
            if !finding.note.is_empty() {
                let _ = writeln!(out, "  note: {}", finding.note);
            }
        }
    }
    if out.is_empty() {
        "no findings\n".to_string()
    } else {
        out
    }
}

/// The repositories with open findings, the most affected first.
#[must_use]
pub fn repos(dataset: &Dataset) -> String {
    let mut repos: BTreeMap<&str, (usize, &str)> = BTreeMap::new();
    for iteration in &dataset.iterations {
        let entry = repos.entry(&iteration.repo).or_default();
        entry.0 += iteration.findings.iter().filter(|f| !f.addressed).count();
        entry.1 = iteration.ts.get(..10).unwrap_or(&iteration.ts);
    }
    let mut repos: Vec<(&str, (usize, &str))> = repos
        .into_iter()
        .filter(|(_, (open, _))| *open > 0)
        .collect();
    repos.sort_by(|a, b| b.1.0.cmp(&a.1.0).then(a.0.cmp(b.0)));
    if repos.is_empty() {
        return "no open findings\n".to_string();
    }
    let mut out = String::from("repository | open findings | last feedback\n");
    for (repo, (open, last)) in repos {
        let _ = writeln!(out, "  {repo} | {open} | {last}");
    }
    out
}

/// What a valid configuration contains.
#[must_use]
pub fn check(config: &Config, path: &Path) -> String {
    format!(
        "configuration ok: {} ({})\nenabled: {}\nkinds: {} and other\nexceptions: {}\nrepository overrides: {}\n",
        path.display(),
        if path.exists() {
            "read"
        } else {
            "no file, defaults in use"
        },
        config.enabled,
        config.kinds.len() - 1,
        config.exceptions.len(),
        config.override_count()
    )
}
