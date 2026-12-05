use std::path::Path;

use agent_feedback_mcp::cli::{self, Filter};
use agent_feedback_mcp::config::Config;
use serde_json::{Value, json};

use crate::support::{Fixture, finding, submit};

fn args(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

fn with(kind: &str, place: &str, consequence: &str) -> Value {
    let mut f = finding(kind);
    f["where"] = json!(place);
    f["consequence"] = json!(consequence);
    f
}

fn filled(fixture: &Fixture) {
    let a = fixture.checkout("a", Some("https://github.com/example-org/alpha"));
    let b = fixture.checkout("b", Some("https://github.com/example-org/beta"));
    let mut server = fixture.server("");
    let findings = json!([
        with("stale-context", "AGENTS.md", "rework"),
        with("missing-context", "AGENTS.md", "extra-steps"),
        with("tool-gap", "mise.toml", "noticed")
    ]);
    submit(
        &mut server,
        &a,
        &json!({"findings": findings, "helped": ["for_files"]}),
    )
    .unwrap();
    submit(
        &mut server,
        &a,
        &json!({"smooth": true, "helped": ["for_files", "neighbors"]}),
    )
    .unwrap();
    submit(&mut server, &a, &json!({"smooth": true})).unwrap();
    submit(
        &mut server,
        &b,
        &json!({"findings": [with("rework", "release.yml", "blocked")]}),
    )
    .unwrap();
}

// @verifies REQ-0013
#[test]
fn the_summary_ranks_places_and_shows_the_smooth_rate() {
    let fixture = Fixture::new();
    assert_eq!(
        cli::summary(
            &fixture.store().load().unwrap(),
            &Filter::repo_only(&[]).unwrap()
        ),
        "no feedback collected yet\n"
    );
    filled(&fixture);
    let dataset = fixture.store().load().unwrap();
    let all = cli::summary(&dataset, &Filter::repo_only(&[]).unwrap());
    let expected = "iterations: 4, smooth: 2 (50%)\n\
        findings: 4 open, 0 addressed\n\
        open findings by place: where | count | worst consequence | kinds\n\
        \x20 AGENTS.md | 2 | rework | stale-context, missing-context\n\
        \x20 release.yml | 1 | blocked | rework\n\
        \x20 mise.toml | 1 | noticed | tool-gap\n\
        by kind: missing-context 1, rework 1, stale-context 1, tool-gap 1\n\
        by consequence: blocked 1, rework 1, extra-steps 1, noticed 1\n\
        helped (keep as is): count | what\n\
        \x20 2 | for_files\n\
        \x20 1 | neighbors\n";
    assert_eq!(all, expected);
    let alpha = cli::summary(
        &dataset,
        &Filter::repo_only(&args(&["--repo", "alpha"])).unwrap(),
    );
    assert!(alpha.starts_with("iterations: 3, smooth: 2 (66%)\nfindings: 3 open"));
    assert!(!alpha.contains("release.yml"));
}

// @verifies REQ-0013
#[test]
fn addressed_findings_leave_the_open_counts() {
    let fixture = Fixture::new();
    filled(&fixture);
    let id = fixture.store().load().unwrap().iterations[0].findings[0]
        .id
        .clone();
    fixture.store().address(&[id]).unwrap();
    let text = cli::summary(
        &fixture.store().load().unwrap(),
        &Filter::repo_only(&[]).unwrap(),
    );
    assert!(text.contains("findings: 3 open, 1 addressed\n"));
    assert!(text.contains("  AGENTS.md | 1 | extra-steps | missing-context\n"));
}

// @verifies REQ-0014
#[test]
fn findings_can_be_filtered_by_repository_status_kind_and_place() {
    let fixture = Fixture::new();
    filled(&fixture);
    let dataset = fixture.store().load().unwrap();
    let list = |options: &[&str]| cli::findings(&dataset, &Filter::parse(&args(options)).unwrap());
    let all = list(&[]);
    assert_eq!(all.matches(" | open\n").count(), 4);
    assert!(all.contains(" | example-org/alpha | "));
    assert!(all.contains("  kind: stale-context | consequence: rework | where: AGENTS.md\n  evidence: the documented command no longer exists\n  change: update the command in AGENTS.md\n"));
    assert_eq!(list(&["--repo", "beta"]).matches(" | open\n").count(), 1);
    assert_eq!(
        list(&["--kind", "tool-gap"]).matches(" | open\n").count(),
        1
    );
    assert_eq!(list(&["--where", "agents"]).matches(" | open\n").count(), 2);
    assert_eq!(list(&["--status", "addressed"]), "no findings\n");
    let id = dataset.iterations[0].findings[2].id.clone();
    fixture.store().address(std::slice::from_ref(&id)).unwrap();
    let dataset = fixture.store().load().unwrap();
    let after = |options: &[&str]| cli::findings(&dataset, &Filter::parse(&args(options)).unwrap());
    assert_eq!(after(&["--status", "addressed"]).matches(&id).count(), 1);
    assert_eq!(after(&["--status", "all"]).matches("\n  kind: ").count(), 4);
    assert_eq!(after(&[]).matches(" | open\n").count(), 3);
}

// @verifies REQ-0014
#[test]
fn options_are_checked() {
    let error = |options: &[&str]| Filter::parse(&args(options)).unwrap_err().to_string();
    assert!(error(&["--nope", "x"]).contains("unknown option: --nope"));
    assert!(error(&["--kind"]).contains("--kind needs a value"));
    assert!(error(&["--status", "done"]).contains("open, addressed or all"));
    assert!(Filter::repo_only(&args(&["--kind", "x"])).is_err());
}

// @verifies REQ-0015
#[test]
fn the_check_reports_what_the_configuration_holds() {
    let config =
        Config::parse("exceptions:\n  - one\nrepos:\n  demo:\n    enabled: false\n").unwrap();
    let text = cli::check(&config, Path::new("/nonexistent/feedback.yaml"));
    assert_eq!(
        text,
        "configuration ok: /nonexistent/feedback.yaml (no file, defaults in use)\nenabled: true\nkinds: 7 and other\nexceptions: 1\nrepository overrides: 1\n"
    );
}
