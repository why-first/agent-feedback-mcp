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
            &Filter::for_summary(&[]).unwrap()
        ),
        "no feedback collected yet\n"
    );
    filled(&fixture);
    let dataset = fixture.store().load().unwrap();
    let all = cli::summary(&dataset, &Filter::for_summary(&[]).unwrap());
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
        &Filter::for_summary(&args(&["--repo", "alpha"])).unwrap(),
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
    fixture.store().address(&[id], None).unwrap();
    let text = cli::summary(
        &fixture.store().load().unwrap(),
        &Filter::for_summary(&[]).unwrap(),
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
    fixture
        .store()
        .address(std::slice::from_ref(&id), None)
        .unwrap();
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
    assert!(Filter::for_summary(&args(&["--kind", "x"])).is_err());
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

// @verifies REQ-0018
#[test]
fn summary_and_findings_can_start_at_a_day() {
    let fixture = Fixture::new();
    filled(&fixture);
    let dataset = fixture.store().load().unwrap();
    let today = agent_feedback_mcp::store::timestamp();
    let today = today.get(..10).unwrap();
    let from = |day: &str| args(&["--since", day]);
    let summary = |day: &str| cli::summary(&dataset, &Filter::for_summary(&from(day)).unwrap());
    assert!(summary("2000-01-01").starts_with("iterations: 4, smooth: 2"));
    assert!(summary(today).starts_with("iterations: 4, smooth: 2"));
    assert_eq!(summary("2999-01-01"), "no feedback collected yet\n");
    let list = |day: &str| cli::findings(&dataset, &Filter::parse(&from(day)).unwrap());
    assert_eq!(list("2000-01-01").matches(" | open\n").count(), 4);
    assert_eq!(list("2999-01-01"), "no findings\n");
    for bad in [
        "yesterday",
        "2026-1-5",
        "2026/01/05",
        "2026-01-0x",
        "2026-01-055",
    ] {
        let error = Filter::parse(&from(bad)).unwrap_err().to_string();
        assert!(error.contains("a day like 2026-11-29"), "{bad}");
    }
}

// @verifies REQ-0019
#[test]
fn a_repository_can_be_named_by_a_folder_in_it() {
    let fixture = Fixture::new();
    filled(&fixture);
    let inside = fixture.dir.path().join("a").join("src");
    std::fs::create_dir_all(&inside).unwrap();
    let dataset = fixture.store().load().unwrap();
    let path = args(&["--repo", inside.to_str().unwrap()]);
    let summary = cli::summary(&dataset, &Filter::for_summary(&path).unwrap());
    assert!(summary.starts_with("iterations: 3, smooth: 2"), "{summary}");
    let list = cli::findings(&dataset, &Filter::parse(&path).unwrap());
    assert!(!list.contains("release.yml"));
}

// @verifies REQ-0019
#[test]
fn the_repositories_with_open_findings_are_listed_most_affected_first() {
    let fixture = Fixture::new();
    assert_eq!(
        cli::repos(&fixture.store().load().unwrap()),
        "no open findings\n"
    );
    filled(&fixture);
    let today = agent_feedback_mcp::store::timestamp();
    let today = today.get(..10).unwrap();
    assert_eq!(
        cli::repos(&fixture.store().load().unwrap()),
        format!(
            "repository | open findings | last feedback\n  example-org/alpha | 3 | {today}\n  example-org/beta | 1 | {today}\n"
        )
    );
    let ids: Vec<String> = fixture.store().load().unwrap().iterations[3]
        .findings
        .iter()
        .map(|f| f.id.clone())
        .collect();
    fixture.store().address(&ids, None).unwrap();
    assert!(!cli::repos(&fixture.store().load().unwrap()).contains("beta"));
}

// @verifies REQ-0012
#[test]
fn an_addressed_finding_shows_its_note() {
    let fixture = Fixture::new();
    filled(&fixture);
    let id = fixture.store().load().unwrap().iterations[0].findings[0]
        .id
        .clone();
    fixture
        .store()
        .address(
            std::slice::from_ref(&id),
            Some("https://example.org/issues/7"),
        )
        .unwrap();
    let list = cli::findings(
        &fixture.store().load().unwrap(),
        &Filter::parse(&args(&["--status", "addressed"])).unwrap(),
    );
    assert!(list.contains(" | addressed\n"));
    assert!(
        list.ends_with("  note: https://example.org/issues/7\n"),
        "{list}"
    );
    let open = cli::findings(
        &fixture.store().load().unwrap(),
        &Filter::parse(&[]).unwrap(),
    );
    assert!(!open.contains("note:"));
}

// @verifies REQ-0012
#[test]
fn the_arguments_of_address_are_checked() {
    let parsed = cli::address_arguments(&args(&["a.1", "--note", " see issue ", "b.2"])).unwrap();
    assert_eq!(
        parsed,
        (args(&["a.1", "b.2"]), Some("see issue".to_string()))
    );
    let error = |items: &[&str]| {
        cli::address_arguments(&args(items))
            .unwrap_err()
            .to_string()
    };
    assert!(error(&[]).contains("at least one finding id"));
    assert!(error(&["--note", "x"]).contains("at least one finding id"));
    assert!(error(&["a.1", "--note"]).contains("--note needs a text"));
    assert!(error(&["a.1", "--note", " "]).contains("--note needs a text"));
    assert!(error(&["a.1", "--force"]).contains("unknown option: --force"));
}

// @verifies REQ-0020
#[test]
fn submit_on_the_command_line_stores_what_the_tool_stores() {
    let fixture = Fixture::new();
    let repo = fixture.checkout("demo", None);
    let input = json!({"repo": repo.to_str().unwrap(), "ref": "abc123", "findings": [finding("stale-context")]});
    let mut server = fixture.server("");
    assert_eq!(cli::submit(&mut server, &input.to_string()).unwrap(), "ok");
    let stored = fixture.store().load().unwrap();
    assert_eq!(stored.iterations.len(), 1);
    assert_eq!(stored.iterations[0].client, "cli");
    let mut invalid = input.clone();
    invalid["findings"][0]["kind"] = json!("nonsense");
    let error = cli::submit(&mut server, &invalid.to_string()).unwrap_err();
    assert!(error.to_string().contains("use one of: missing-context"));
    let error = cli::submit(&mut server, "not json").unwrap_err();
    assert!(error.to_string().contains("not valid JSON"));
    assert_eq!(fixture.store().load().unwrap().iterations.len(), 1);
}

// @verifies REQ-0020
#[test]
fn submit_on_the_command_line_stores_nothing_for_a_disabled_repository() {
    let fixture = Fixture::new();
    let repo = fixture.checkout("quiet", Some("git@github.com:example-org/quiet.git"));
    let mut server = fixture.server("repos:\n  quiet:\n    enabled: false\n");
    let input = json!({"repo": repo.to_str().unwrap(), "ref": "abc123", "smooth": true});
    assert_eq!(
        cli::submit(&mut server, &input.to_string()).unwrap(),
        "disabled"
    );
    assert!(!fixture.data().join("findings.jsonl").exists());
}

// @verifies REQ-0020
#[test]
fn the_guide_gives_a_client_without_mcp_the_instructions_kinds_and_exceptions() {
    let fixture = Fixture::new();
    let server = fixture.server(
        "kinds:\n  slow-ci: the pipeline took long\nexceptions:\n  - Compile time is decided.\n",
    );
    let guide = server.guide().unwrap();
    assert!(guide.contains("WHEN: call submit once for each finished issue"));
    assert!(guide.contains("- Compile time is decided."));
    assert!(guide.contains("- slow-ci: the pipeline took long"));
    assert!(guide.contains("agent-feedback-mcp submit"));
}
