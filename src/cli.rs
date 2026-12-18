//! The commands that evaluate the collected findings: summary, findings, clusters, kinds and check.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};

use crate::config::{Config, Handoff};
use crate::identity::{self, Identity};
use crate::store::{
    CLUSTER_STATUSES, Cluster, ClusterUpdate, Dataset, Finding, Iteration, OUTCOMES, UNASSIGNED,
    WATCHING, WITHOUT_OUTCOME,
};
use crate::tools::{CONSEQUENCES, Server};

/// The command line is a client of the server named `cli`; it stores what the tool stores.
pub fn submit(server: &mut Server, input: &str) -> Result<String> {
    server.client = "cli".to_string();
    let arguments = serde_json::from_str(input).context("standard input is not valid JSON")?;
    server.call("submit", &arguments)
}

const HELPED_SHOWN: usize = 10;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    #[default]
    Open,
    Addressed,
    All,
}

/// The repository a command is narrowed to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scope {
    /// A name as typed: trailing segments of `host/path`.
    Named(String),
    /// The repositories a checkout or a name stands for in the findings.
    Repositories(Vec<Identity>),
}

impl Scope {
    fn takes(&self, repo: &Identity) -> bool {
        match self {
            Scope::Named(key) => identity::matches(&repo.qualified(), key),
            Scope::Repositories(repos) => repos.contains(repo),
        }
    }

    /// The scope as it applies to the findings: a name becomes the one repository it names, and a checkout takes
    /// along what was stored for it before hosts were, unless that may belong to another repository as well.
    fn resolved(self, known: &[&Identity]) -> Result<Scope> {
        match self {
            Scope::Named(key) => {
                let mut named: Vec<&Identity> = known
                    .iter()
                    .copied()
                    .filter(|repo| identity::matches(&repo.qualified(), &key))
                    .collect();
                if let Some(exact) = named
                    .iter()
                    .copied()
                    .find(|repo| repo.qualified() == key.to_lowercase())
                {
                    named = vec![exact];
                }
                match named.as_slice() {
                    [] => Ok(Scope::Named(key)),
                    [only] => Ok(Scope::Repositories(vec![(*only).clone()])),
                    several => bail!(
                        "{key} names several repositories: {}; give more of the path or the host",
                        several
                            .iter()
                            .map(|repo| repo.qualified())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                }
            }
            Scope::Repositories(mut repos) => {
                if let [checkout] = repos.as_slice()
                    && !known.contains(&checkout)
                {
                    let earlier: Vec<Identity> = known
                        .iter()
                        .filter(|old| checkout.continues(old))
                        .filter(|old| !known.iter().any(|other| other.continues(old)))
                        .map(|old| (*old).clone())
                        .collect();
                    repos.extend(earlier);
                }
                Ok(Scope::Repositories(repos))
            }
        }
    }
}

#[derive(Debug, Default, Clone)]
pub struct Filter {
    pub repo: Option<Scope>,
    pub status: Status,
    pub kind: Option<String>,
    pub place: Option<String>,
    /// A cluster id, or `none` for the findings without a cluster.
    pub cluster: Option<String>,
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
fn repository(value: &str) -> Scope {
    if Path::new(value).is_absolute() {
        Scope::Repositories(vec![identity::of(Path::new(value))])
    } else {
        Scope::Named(value.to_string())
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
    /// The options of `findings`: `--repo`, `--since`, `--status`, `--kind`, `--where` and `--cluster`.
    pub fn parse(args: &[String]) -> Result<Filter> {
        let mut filter = Filter::for_summary(&[])?;
        let allowed = [
            "--repo",
            "--since",
            "--status",
            "--kind",
            "--where",
            "--cluster",
        ];
        for (flag, value) in options(args, &allowed)? {
            match flag.as_str() {
                "--repo" => filter.repo = Some(repository(&value)),
                "--since" => filter.since = Some(day(&value)?),
                "--kind" => filter.kind = Some(value),
                "--where" => filter.place = Some(value),
                "--cluster" => filter.cluster = Some(value),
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
        let mut filter = Filter::default();
        for (flag, value) in options(args, &["--repo", "--since"])? {
            if flag == "--repo" {
                filter.repo = Some(repository(&value));
            } else {
                filter.since = Some(day(&value)?);
            }
        }
        Ok(filter)
    }

    /// The only option of `kinds`: `--repo`.
    pub fn for_repo(args: &[String]) -> Result<Filter> {
        let mut filter = Filter::for_summary(&[])?;
        for (_, value) in options(args, &["--repo"])? {
            filter.repo = Some(repository(&value));
        }
        Ok(filter)
    }

    /// The filter with its repository resolved against the findings; a name that several repositories carry is
    /// refused with the candidates.
    pub fn resolved(mut self, dataset: &Dataset) -> Result<Filter> {
        self.repo = self
            .repo
            .map(|scope| scope.resolved(&dataset.repositories()))
            .transpose()?;
        Ok(self)
    }

    /// The repository the filter narrows to, as `host/path` or as it was typed.
    #[must_use]
    pub fn repository(&self) -> Option<String> {
        match self.repo.as_ref()? {
            Scope::Named(key) => Some(key.to_lowercase()),
            Scope::Repositories(repos) => repos.first().map(Identity::qualified),
        }
    }

    fn takes_repository(&self, repo: &Identity) -> bool {
        self.repo.as_ref().is_none_or(|scope| scope.takes(repo))
    }

    fn takes_iteration(&self, iteration: &Iteration) -> bool {
        self.takes_repository(&iteration.repo)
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
            && self.cluster.as_ref().is_none_or(|cluster| {
                finding.cluster.as_deref().unwrap_or(UNASSIGNED) == cluster.as_str()
            })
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
    out.push_str(&outcome_line(dataset, filter, &all));
    let standings = standings(dataset, filter);
    out.push_str(&watched_line(&standings));
    out.push_str(&handoff_recurrence_line(dataset, &standings));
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

fn outcome_line(dataset: &Dataset, filter: &Filter, findings: &[&Finding]) -> String {
    let mut counts = BTreeMap::new();
    for finding in findings.iter().filter(|f| f.addressed) {
        *counts
            .entry(finding.outcome.as_deref().unwrap_or(WITHOUT_OUTCOME))
            .or_default() += 1;
    }
    // Historical tallies have no iteration dates to match against --since.
    if filter.since.is_none() {
        for tally in dataset
            .tally
            .iter()
            .filter(|t| filter.takes_repository(&t.repo))
        {
            for (outcome, count) in &tally.outcomes {
                *counts.entry(outcome).or_default() += count;
            }
        }
    }
    let total: usize = counts.values().sum();
    if total == 0 {
        return String::new();
    }
    let shares: Vec<String> = OUTCOMES
        .into_iter()
        .chain([WITHOUT_OUTCOME])
        .map(|outcome| {
            let count = counts.get(outcome).copied().unwrap_or_default();
            format!("{outcome} {count} ({}%)", count * 100 / total)
        })
        .collect();
    format!("outcomes: {}\n", shares.join(", "))
}

fn handoff_recurrence_line(dataset: &Dataset, standings: &[Standing]) -> String {
    let mut counts = BTreeMap::new();
    for recurrence in standings
        .iter()
        .filter(|s| s.cluster.status == "issue")
        .filter_map(|s| Recurrence::of(dataset, s.cluster))
    {
        *counts.entry(recurrence.state()).or_insert(0) += 1;
    }
    if counts.is_empty() {
        return String::new();
    }
    format!(
        "handed-over clusters: {} held, {} calm, {} returned\n",
        counts.get("held").copied().unwrap_or_default(),
        counts.get("calm").copied().unwrap_or_default(),
        counts.get("returned").copied().unwrap_or_default()
    )
}

/// The findings of one place, with the repositories they came from.
struct Place<'a> {
    name: &'a str,
    count: usize,
    worst: usize,
    kinds: Vec<&'a str>,
    repos: Vec<&'a str>,
}

/// The places of the findings, ranked by count, then worst consequence.
fn places<'a>(findings: impl Iterator<Item = (&'a str, &'a Finding)>) -> Vec<Place<'a>> {
    let mut grouped: BTreeMap<&str, Place> = BTreeMap::new();
    for (repo, finding) in findings {
        let place = grouped.entry(&finding.place).or_insert_with(|| Place {
            name: &finding.place,
            count: 0,
            worst: 0,
            kinds: Vec::new(),
            repos: Vec::new(),
        });
        place.count += 1;
        place.worst = place.worst.max(severity(&finding.consequence));
        if !place.kinds.contains(&finding.kind.as_str()) {
            place.kinds.push(&finding.kind);
        }
        if !place.repos.contains(&repo) {
            place.repos.push(repo);
        }
    }
    let mut places: Vec<Place> = grouped.into_values().collect();
    places.sort_by(|a, b| (b.count, b.worst, a.name).cmp(&(a.count, a.worst, b.name)));
    places
}

fn open_findings(open: &[&Finding]) -> String {
    let mut out =
        String::from("open findings by place: where | count | worst consequence | kinds\n");
    for place in places(open.iter().map(|f| ("", *f))) {
        let _ = writeln!(
            out,
            "  {} | {} | {} | {}",
            place.name,
            place.count,
            CONSEQUENCES[place.worst],
            place.kinds.join(", ")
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

/// A cluster with what stands behind it in the iterations a filter takes.
struct Standing<'a> {
    cluster: &'a Cluster,
    count: usize,
    worst: usize,
    blocked: bool,
    repos: Vec<&'a str>,
}

impl Standing<'_> {
    fn due(&self) -> bool {
        self.cluster.status == WATCHING && (self.count >= self.cluster.threshold || self.blocked)
    }
}

fn standings<'a>(dataset: &'a Dataset, filter: &Filter) -> Vec<Standing<'a>> {
    dataset
        .clusters
        .iter()
        .map(|cluster| {
            let mut standing = Standing {
                cluster,
                count: 0,
                worst: 0,
                blocked: false,
                repos: Vec::new(),
            };
            for iteration in dataset
                .iterations
                .iter()
                .filter(|i| filter.takes_iteration(i))
            {
                let members: Vec<&Finding> = iteration
                    .findings
                    .iter()
                    .filter(|f| f.cluster.as_deref() == Some(cluster.id.as_str()))
                    .collect();
                if members.is_empty() {
                    continue;
                }
                standing.count += 1;
                if !standing.repos.contains(&iteration.name.as_str()) {
                    standing.repos.push(&iteration.name);
                }
                for finding in members {
                    standing.worst = standing.worst.max(severity(&finding.consequence));
                    standing.blocked |=
                        !finding.addressed && finding.consequence == CONSEQUENCES[3];
                }
            }
            standing
        })
        .filter(|s| filter.repo.is_none() || s.count > 0)
        .collect()
}

/// Whether the cause of a handled cluster came back after the cluster was last changed, counted in the iterations of
/// the repositories where it was seen: the cause is `returned` at the first new finding, `held` once as many
/// iterations passed without it as its former rate predicts for a change that worked (three times the iterations per
/// hit), and `calm` before that.
struct Recurrence {
    since: String,
    before: (usize, usize),
    after: (usize, usize),
    needed: usize,
    /// Open findings in those repositories since the change that no cluster has taken yet.
    unassigned: usize,
}

impl Recurrence {
    fn of(dataset: &Dataset, cluster: &Cluster) -> Option<Recurrence> {
        if cluster.status == WATCHING || cluster.updated.is_empty() {
            return None;
        }
        let hits = |iteration: &Iteration| {
            iteration
                .findings
                .iter()
                .any(|f| f.cluster.as_deref() == Some(cluster.id.as_str()))
        };
        let repos: Vec<&Identity> = dataset
            .iterations
            .iter()
            .filter(|i| hits(i))
            .map(|i| &i.repo)
            .collect();
        if repos.is_empty() {
            return None;
        }
        let (mut before, mut after, mut unassigned) = ((0, 0), (0, 0), 0);
        for iteration in dataset
            .iterations
            .iter()
            .filter(|i| repos.contains(&&i.repo))
        {
            let side = if iteration.ts <= cluster.updated {
                &mut before
            } else {
                &mut after
            };
            side.0 += 1;
            side.1 += usize::from(hits(iteration));
            if iteration.ts > cluster.updated {
                unassigned += iteration
                    .findings
                    .iter()
                    .filter(|f| f.cluster.is_none() && !f.addressed)
                    .count();
            }
        }
        Some(Recurrence {
            since: cluster.updated.clone(),
            before,
            after,
            needed: (3 * before.0).checked_div(before.1).map_or(0, |n| n.max(1)),
            unassigned,
        })
    }

    fn state(&self) -> &'static str {
        if self.after.1 > 0 {
            "returned"
        } else if self.after.0 >= self.needed {
            "held"
        } else {
            "calm"
        }
    }

    fn line(&self) -> String {
        let needs = if self.state() == "calm" {
            format!(", needs {} to hold", self.needed)
        } else {
            String::new()
        };
        let unassigned = if self.unassigned == 0 {
            String::new()
        } else {
            format!(
                "; {} unassigned findings since in these repositories, assign them first",
                self.unassigned
            )
        };
        format!(
            "{}: {} of {} iterations since {}{needs} (before: {} of {}){unassigned}",
            self.state(),
            self.after.1,
            self.after.0,
            &self.since[..self.since.len().min(10)],
            self.before.1,
            self.before.0
        )
    }

    fn json(&self) -> Value {
        json!({
            "state": self.state(),
            "since": self.since,
            "before_iterations": self.before.0,
            "before_hits": self.before.1,
            "after_iterations": self.after.0,
            "after_hits": self.after.1,
            "needed": self.needed,
            "unassigned": self.unassigned,
        })
    }
}

fn watched_line(standings: &[Standing]) -> String {
    let watched: Vec<&Standing> = standings
        .iter()
        .filter(|s| s.cluster.status == WATCHING)
        .collect();
    if watched.is_empty() {
        return String::new();
    }
    let due = watched.iter().filter(|s| s.due()).count();
    let mut line = format!("clusters: {} watched, {due} due", watched.len());
    if let Some(closest) = watched
        .iter()
        .filter(|s| !s.due())
        .max_by_key(|s| s.count * 1000 / s.cluster.threshold)
    {
        let _ = write!(
            line,
            "; closest to due: {}/{}",
            closest.count, closest.cluster.threshold
        );
    }
    line.push('\n');
    line
}

/// The options of `clusters`: `--repo` and `--status`, one of the statuses or `all` (default: watching).
pub fn cluster_filter(args: &[String]) -> Result<(Filter, Option<String>)> {
    let mut filter = Filter::for_summary(&[])?;
    let mut status = Some(WATCHING.to_string());
    for (flag, value) in options(args, &["--repo", "--status"])? {
        if flag == "--repo" {
            filter.repo = Some(repository(&value));
        } else if value == "all" {
            status = None;
        } else if CLUSTER_STATUSES.contains(&value.as_str()) {
            status = Some(value);
        } else {
            bail!("--status takes {} or all", CLUSTER_STATUSES.join(", "));
        }
    }
    Ok((filter, status))
}

/// The clusters, the ones that are due first, with their count against the threshold.
#[must_use]
pub fn clusters(dataset: &Dataset, filter: &Filter, status: Option<&str>) -> String {
    let standings = listed_standings(dataset, filter, status);
    if standings.is_empty() {
        return "no clusters\n".to_string();
    }
    let mut out = String::new();
    for s in &standings {
        let _ = write!(
            out,
            "{} | {} | {}/{} iterations | worst: {} | {}\n  title: {}\n  repos: {}\n  about: {}\n",
            s.cluster.id,
            s.cluster.status,
            s.count,
            s.cluster.threshold,
            CONSEQUENCES[s.worst],
            if s.due() { "due" } else { "not due" },
            s.cluster.title,
            s.repos.join(", "),
            s.cluster.description
        );
        if let Some(recurrence) = Recurrence::of(dataset, s.cluster) {
            let _ = writeln!(out, "  recurrence: {}", recurrence.line());
        }
    }
    out
}

fn listed_standings<'a>(
    dataset: &'a Dataset,
    filter: &Filter,
    status: Option<&str>,
) -> Vec<Standing<'a>> {
    let mut standings: Vec<Standing> = standings(dataset, filter)
        .into_iter()
        .filter(|s| status.is_none_or(|status| s.cluster.status == status))
        .collect();
    standings
        .sort_by(|a, b| (b.due(), b.count, &a.cluster.id).cmp(&(a.due(), a.count, &b.cluster.id)));
    standings
}

/// The clusters as a JSON array, the ones that are due first.
#[must_use]
pub fn clusters_json(dataset: &Dataset, filter: &Filter, status: Option<&str>) -> String {
    let items: Vec<Value> = listed_standings(dataset, filter, status)
        .iter()
        .map(|s| {
            json!({
                "id": s.cluster.id,
                "status": s.cluster.status,
                "title": s.cluster.title,
                "description": s.cluster.description,
                "threshold": s.cluster.threshold,
                "iterations": s.count,
                "worst": CONSEQUENCES[s.worst],
                "due": s.due(),
                "repos": s.repos,
                "recurrence": Recurrence::of(dataset, s.cluster).map(|r| r.json()),
            })
        })
        .collect();
    document(&Value::Array(items))
}

struct KindCounts {
    iterations: usize,
    total: usize,
    rows: Vec<KindRow>,
}

struct KindRow {
    kind: String,
    count: usize,
    last: String,
    configured: bool,
}

impl KindRow {
    fn share(&self, total: usize) -> usize {
        (self.count * 100).checked_div(total).unwrap_or_default()
    }
}

fn kind_counts(dataset: &Dataset, config: &Config, filter: &Filter) -> Option<KindCounts> {
    let iterations: Vec<&Iteration> = dataset
        .iterations
        .iter()
        .filter(|i| filter.takes_iteration(i))
        .collect();
    if iterations.is_empty() {
        return None;
    }
    let mut used: BTreeMap<&str, (usize, &str)> = BTreeMap::new();
    for iteration in &iterations {
        for finding in &iteration.findings {
            let entry = used.entry(&finding.kind).or_default();
            entry.0 += 1;
            entry.1 = entry.1.max(iteration.ts.get(..10).unwrap_or(&iteration.ts));
        }
    }
    for tally in dataset
        .tally
        .iter()
        .filter(|t| filter.takes_repository(&t.repo))
    {
        for (kind, tally) in &tally.kinds {
            let entry = used.entry(kind).or_default();
            entry.0 += tally.count;
            entry.1 = entry.1.max(tally.last.get(..10).unwrap_or(&tally.last));
        }
    }
    for kind in &config.kinds {
        used.entry(&kind.id).or_default();
    }
    let mut rows: Vec<KindRow> = used
        .into_iter()
        .map(|(kind, (count, last))| KindRow {
            kind: kind.to_string(),
            count,
            last: last.to_string(),
            configured: config.kinds.iter().any(|k| k.id == kind),
        })
        .collect();
    rows.sort_by(|a, b| b.count.cmp(&a.count).then(a.kind.cmp(&b.kind)));
    Some(KindCounts {
        iterations: iterations.len(),
        total: rows.iter().map(|r| r.count).sum(),
        rows,
    })
}

/// The kinds by how often agents chose them, purged findings included, so unused and overused kinds show.
#[must_use]
pub fn kinds(dataset: &Dataset, config: &Config, filter: &Filter) -> String {
    let Some(counts) = kind_counts(dataset, config, filter) else {
        return "no feedback collected yet\n".to_string();
    };
    let mut out = format!(
        "iterations: {}, findings: {} (purged ones included)\nkind | findings | share | last used\n",
        counts.iterations, counts.total
    );
    for row in &counts.rows {
        let _ = writeln!(
            out,
            "  {} | {} | {}% | {}{}",
            row.kind,
            row.count,
            row.share(counts.total),
            if row.count == 0 { "never" } else { &row.last },
            if row.configured {
                ""
            } else {
                " (not configured)"
            }
        );
    }
    out
}

/// The kinds as a JSON object with the number of iterations and findings, `last_used` is null for a kind never chosen.
#[must_use]
pub fn kinds_json(dataset: &Dataset, config: &Config, filter: &Filter) -> String {
    let counts = kind_counts(dataset, config, filter);
    let (iterations, total) = counts.as_ref().map_or((0, 0), |c| (c.iterations, c.total));
    let rows: Vec<Value> = counts
        .iter()
        .flat_map(|c| &c.rows)
        .map(|row| {
            json!({
                "kind": row.kind,
                "findings": row.count,
                "share_percent": row.share(total),
                "last_used": if row.count == 0 { Value::Null } else { json!(row.last) },
                "configured": row.configured,
            })
        })
        .collect();
    document(&json!({"iterations": iterations, "findings": total, "kinds": rows}))
}

/// The arguments of `cluster new`: a title, `--about TEXT` and an optional `--threshold N`.
pub fn cluster_new_arguments(args: &[String]) -> Result<(String, String, Option<usize>)> {
    let (title, rest) = split_first(args, "a title")?;
    let mut about = None;
    let mut threshold = None;
    for (flag, value) in options(rest, &["--about", "--threshold"])? {
        if flag == "--about" {
            about = Some(value);
        } else {
            threshold = Some(number(&value)?);
        }
    }
    let about = about.ok_or_else(|| anyhow!("--about needs the description of the cause"))?;
    Ok((title, about, threshold))
}

/// The arguments of `cluster set`: a cluster id and at least one field to update.
pub fn cluster_set_arguments(args: &[String]) -> Result<(String, ClusterUpdate)> {
    let (id, rest) = split_first(args, "a cluster id")?;
    if rest.is_empty() {
        bail!("give at least one of --title, --about, --status or --threshold");
    }
    let mut update = ClusterUpdate::default();
    for (flag, value) in options(rest, &["--title", "--about", "--status", "--threshold"])? {
        match flag.as_str() {
            "--title" => update.title = Some(value),
            "--about" => update.description = Some(value),
            "--status" => update.status = Some(value),
            _ => update.threshold = Some(number(&value)?),
        }
    }
    Ok((id, update))
}

/// The arguments of `assign`: a cluster id or `none`, then at least one finding id.
pub fn assign_arguments(args: &[String]) -> Result<(String, Vec<String>)> {
    let (cluster, ids) = split_first(args, "a cluster id or none")?;
    if ids.is_empty() || ids.iter().any(|id| id.starts_with("--")) {
        bail!("give at least one finding id after the cluster id or none");
    }
    Ok((cluster, ids.to_vec()))
}

fn split_first<'a>(args: &'a [String], what: &str) -> Result<(String, &'a [String])> {
    match args.split_first() {
        Some((first, rest)) if !first.starts_with("--") && !first.trim().is_empty() => {
            Ok((first.clone(), rest))
        }
        _ => bail!("give {what} first"),
    }
}

fn number(value: &str) -> Result<usize> {
    value
        .parse()
        .map_err(|_| anyhow!("--threshold takes a whole number"))
}

/// The argument of `import`: a file, or `-` for standard input.
pub fn import_argument(args: &[String]) -> Result<&str> {
    match args {
        [source] if !source.starts_with("--") => Ok(source),
        _ => bail!("import takes one file, or - for standard input"),
    }
}

/// What `import` did.
#[must_use]
pub fn imported(counts: (usize, usize, usize)) -> String {
    format!(
        "imported {} iterations, {} already known, {} lines ignored\n",
        counts.0, counts.1, counts.2
    )
}

/// The arguments of `address`: finding ids, a required `--outcome` and an optional `--note TEXT`.
pub fn address_arguments(args: &[String]) -> Result<(Vec<String>, &str, Option<String>)> {
    let mut ids = Vec::new();
    let mut outcome = None;
    let mut note = None;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg == "--note" {
            match args.next().map(|text| text.trim()) {
                Some(text) if !text.is_empty() => note = Some(text.to_string()),
                _ => bail!("--note needs a text"),
            }
        } else if arg == "--outcome" {
            if outcome.is_some() {
                bail!("give --outcome once");
            }
            outcome = Some(
                args.next()
                    .filter(|value| !value.starts_with("--"))
                    .ok_or_else(|| anyhow!("--outcome needs a value"))?
                    .as_str(),
            );
        } else if arg.starts_with("--") {
            bail!("unknown option: {arg}");
        } else {
            ids.push(arg.clone());
        }
    }
    if ids.is_empty() {
        bail!("give at least one finding id");
    }
    Ok((
        ids,
        outcome.ok_or_else(|| anyhow!("--outcome is required"))?,
        note,
    ))
}

fn selected<'a>(
    dataset: &'a Dataset,
    filter: &'a Filter,
) -> impl Iterator<Item = (&'a Iteration, &'a Finding)> {
    dataset
        .iterations
        .iter()
        .filter(|i| filter.takes_iteration(i))
        .flat_map(|i| i.findings.iter().map(move |f| (i, f)))
        .filter(|(_, f)| filter.takes_finding(f))
}

/// The findings that match the filter, one block each.
#[must_use]
pub fn findings(dataset: &Dataset, filter: &Filter) -> String {
    let mut out = String::new();
    for (iteration, finding) in selected(dataset, filter) {
        let _ = write!(
            out,
            "{} | {} | {} | {} | {}\n  kind: {} | consequence: {} | where: {}\n  evidence: {}\n  change: {}\n",
            finding.id,
            iteration.name,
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
        if finding.addressed {
            let outcome = finding.outcome.as_deref().unwrap_or(WITHOUT_OUTCOME);
            let _ = writeln!(out, "  outcome: {outcome}");
        }
        if !finding.note.is_empty() {
            let _ = writeln!(out, "  note: {}", finding.note);
        }
        if let Some(cluster) = &finding.cluster {
            let _ = writeln!(out, "  cluster: {cluster}");
        }
    }
    if out.is_empty() {
        "no findings\n".to_string()
    } else {
        out
    }
}

const BRIEF_EVIDENCE_CHARS: usize = 90;

/// The findings that match the filter, one line each: id, repository, consequence, kind, place, the start of the
/// evidence and the cluster, for sorting a long list before reading the evidence of the ones that matter.
#[must_use]
pub fn findings_brief(dataset: &Dataset, filter: &Filter) -> String {
    let mut out = String::new();
    for (iteration, finding) in selected(dataset, filter) {
        let evidence: String = finding
            .evidence
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let cut: String = evidence.chars().take(BRIEF_EVIDENCE_CHARS).collect();
        let _ = write!(
            out,
            "{} | {} | {} | {} | {} | {}{}",
            finding.id,
            iteration.name,
            finding.consequence,
            finding.kind,
            finding.place,
            cut,
            if cut == evidence { "" } else { "..." }
        );
        if let Some(cluster) = &finding.cluster {
            let _ = write!(out, " | {cluster}");
        }
        if finding.addressed {
            let outcome = finding.outcome.as_deref().unwrap_or(WITHOUT_OUTCOME);
            let _ = write!(out, " | outcome: {outcome}");
        }
        out.push('\n');
    }
    if out.is_empty() {
        "no findings\n".to_string()
    } else {
        out
    }
}

/// The findings that match the filter grouped by place, one line each with the count, the worst consequence, the
/// kinds and the repositories, so the list grows with the places, not with the findings.
#[must_use]
pub fn findings_by_place(dataset: &Dataset, filter: &Filter) -> String {
    let places = places(selected(dataset, filter).map(|(i, f)| (i.name.as_str(), f)));
    if places.is_empty() {
        return "no findings\n".to_string();
    }
    let mut out = String::from("where | count | worst consequence | kinds | repositories\n");
    for place in places {
        let _ = writeln!(
            out,
            "  {} | {} | {} | {} | {}",
            place.name,
            place.count,
            CONSEQUENCES[place.worst],
            place.kinds.join(", "),
            place.repos.join(", ")
        );
    }
    out
}

/// The findings that match the filter as a JSON array, one object each.
#[must_use]
pub fn findings_json(dataset: &Dataset, filter: &Filter) -> String {
    let items: Vec<Value> = selected(dataset, filter)
        .map(|(iteration, finding)| {
            json!({
                "id": finding.id,
                "repo": iteration.repo.path,
                "host": iteration.repo.host(),
                "ts": iteration.ts,
                "ref": iteration.reference,
                "status": if finding.addressed { "addressed" } else { "open" },
                "kind": finding.kind,
                "consequence": finding.consequence,
                "where": finding.place,
                "evidence": finding.evidence,
                "change": finding.change,
                "note": finding.note,
                "outcome": finding.outcome,
                "cluster": finding.cluster,
            })
        })
        .collect();
    document(&Value::Array(items))
}

fn document(value: &Value) -> String {
    format!(
        "{}\n",
        serde_json::to_string_pretty(value).unwrap_or_default()
    )
}

/// `--brief` anywhere in the arguments of `findings`, and the other arguments.
#[must_use]
pub fn brief_flag(args: &[String]) -> (Vec<String>, bool) {
    let rest: Vec<String> = args.iter().filter(|a| *a != "--brief").cloned().collect();
    let brief = rest.len() != args.len();
    (rest, brief)
}

/// `--places` anywhere in the arguments of `findings`, and the other arguments.
#[must_use]
pub fn places_flag(args: &[String]) -> (Vec<String>, bool) {
    let rest: Vec<String> = args.iter().filter(|a| *a != "--places").cloned().collect();
    let places = rest.len() != args.len();
    (rest, places)
}

/// `--json` anywhere in the arguments of a listing, and the other arguments.
#[must_use]
pub fn json_flag(args: &[String]) -> (Vec<String>, bool) {
    let rest: Vec<String> = args.iter().filter(|a| *a != "--json").cloned().collect();
    let json = rest.len() != args.len();
    (rest, json)
}

#[derive(Default)]
struct RepoReview<'a> {
    open: usize,
    unassigned: usize,
    due: usize,
    last: &'a str,
}

/// The repositories with open findings, in review order.
#[must_use]
pub fn repos(dataset: &Dataset) -> String {
    let mut repos: BTreeMap<&str, RepoReview> = BTreeMap::new();
    for iteration in &dataset.iterations {
        let entry = repos.entry(&iteration.name).or_default();
        for finding in iteration.findings.iter().filter(|f| !f.addressed) {
            entry.open += 1;
            entry.unassigned += usize::from(finding.cluster.is_none());
        }
        entry.last = iteration.ts.get(..10).unwrap_or(&iteration.ts);
    }
    for standing in standings(dataset, &Filter::default())
        .into_iter()
        .filter(Standing::due)
    {
        for repo in standing.repos {
            repos.entry(repo).or_default().due += 1;
        }
    }
    let mut repos: Vec<_> = repos
        .into_iter()
        .filter(|(_, review)| review.open > 0)
        .collect();
    repos.sort_by(|(a, x), (b, y)| {
        (y.due, y.unassigned, y.open, a).cmp(&(x.due, x.unassigned, x.open, b))
    });
    if repos.is_empty() {
        return "no open findings\n".to_string();
    }
    let mut out =
        String::from("repository | open findings | unassigned | due clusters | last feedback\n");
    for (
        repo,
        RepoReview {
            open,
            unassigned,
            due,
            last,
        },
    ) in repos
    {
        let _ = writeln!(out, "  {repo} | {open} | {unassigned} | {due} | {last}");
    }
    out
}

/// What a valid configuration contains.
#[must_use]
pub fn check(config: &Config, path: &Path) -> String {
    format!(
        "configuration ok: {} ({})\nenabled: {}\nkinds: {} and other\nexceptions: {}\nretention: {} days\n{}repository overrides: {}\nproduct feedback: {}\n",
        path.display(),
        if path.exists() {
            "read"
        } else {
            "no file, defaults in use"
        },
        config.enabled,
        config.kinds.len() - 1,
        config.exceptions.len(),
        config.retention_days,
        handoffs(config),
        config.override_count(),
        if config.product_feedback { "on" } else { "off" }
    )
}

fn handoffs(config: &Config) -> String {
    let line = |handoff: &Handoff| {
        let addition = if handoff.instructions.is_empty() {
            ""
        } else {
            ", with instructions"
        };
        format!("{}{addition}\n", handoff.via.name())
    };
    let mut out = format!("handoff: {}", line(&config.handoff));
    for (name, handoff) in config.handoff_overrides() {
        let _ = write!(out, "handoff for {name}: {}", line(handoff));
    }
    out
}

/// How the review hands over a cause, with the instructions when there are any: the end of a summary of one
/// repository.
#[must_use]
pub fn handoff(handoff: &Handoff) -> String {
    let mut out = format!("handoff: {}\n", handoff.via.name());
    if !handoff.instructions.is_empty() {
        out.push_str("handoff instructions:\n");
        for line in handoff.instructions.lines() {
            let _ = writeln!(out, "  {line}");
        }
    }
    out
}
