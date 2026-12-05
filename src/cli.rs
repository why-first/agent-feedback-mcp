//! The commands that evaluate the collected findings: summary, findings and check.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use anyhow::{Result, anyhow, bail};

use crate::config::Config;
use crate::identity;
use crate::store::{Dataset, Finding, Iteration};
use crate::tools::CONSEQUENCES;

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

impl Filter {
    /// The options of `findings`: `--repo`, `--status`, `--kind` and `--where`.
    pub fn parse(args: &[String]) -> Result<Filter> {
        let mut filter = Filter::repo_only(&[])?;
        for (flag, value) in options(args, &["--repo", "--status", "--kind", "--where"])? {
            match flag.as_str() {
                "--repo" => filter.repo = Some(value),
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

    /// The only option of `summary`: `--repo`.
    pub fn repo_only(args: &[String]) -> Result<Filter> {
        let mut filter = Filter {
            repo: None,
            status: Status::Open,
            kind: None,
            place: None,
        };
        if let Some((_, value)) = options(args, &["--repo"])?.pop() {
            filter.repo = Some(value);
        }
        Ok(filter)
    }

    fn takes_iteration(&self, iteration: &Iteration) -> bool {
        self.repo
            .as_ref()
            .is_none_or(|repo| identity::matches(&iteration.repo, repo))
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
        }
    }
    if out.is_empty() {
        "no findings\n".to_string()
    } else {
        out
    }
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
