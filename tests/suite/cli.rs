use std::path::Path;
use std::process::Command;

use agent_feedback_mcp::cli::{self, Filter};
use agent_feedback_mcp::config::{Config, DEFAULT_RETENTION_DAYS};
use agent_feedback_mcp::store::ClusterUpdate;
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
        &json!({"findings": [with("late-failure", "release.yml", "blocked")]}),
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
        \x20 release.yml | 1 | blocked | late-failure\n\
        \x20 mise.toml | 1 | noticed | tool-gap\n\
        by kind: late-failure 1, missing-context 1, stale-context 1, tool-gap 1\n\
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
    fixture
        .store()
        .address(&[id], "resolved", None, DEFAULT_RETENTION_DAYS)
        .unwrap();
    let text = cli::summary(
        &fixture.store().load().unwrap(),
        &Filter::for_summary(&[]).unwrap(),
    );
    assert!(text.contains("findings: 3 open, 1 addressed\n"));
    assert!(text.contains("  AGENTS.md | 1 | extra-steps | missing-context\n"));
}

// @verifies REQ-0013
#[test]
fn outcome_shares_include_live_and_purged_findings_by_repository() {
    let fixture = Fixture::new();
    filled(&fixture);
    let ids = open_ids(&fixture);
    let store = fixture.store();
    store
        .append(&json!({"ts": "2020-01-01T00:00:00Z", "addressed": [&ids[0]]}))
        .unwrap();
    store
        .append(&json!({"ts": "2020-01-01T00:00:00Z", "tally": {
            "repo": "example-org/alpha", "kinds": {"tool-gap": {"count": 1, "last": "2019-12-01"}}
        }}))
        .unwrap();
    store.address(&ids[3..], "exception", None, 365).unwrap();
    let summary = |options: &[&str]| {
        let dataset = store.load().unwrap();
        let filter = Filter::for_summary(&args(options))
            .unwrap()
            .resolved(&dataset)
            .unwrap();
        cli::summary(&dataset, &filter)
    };
    assert!(summary(&[]).contains("exception 1 (33%)"));
    assert!(summary(&["--repo", "alpha"]).contains("without outcome 2 (100%)"));
    assert!(!summary(&["--repo", "beta"]).contains("without outcome 2"));
    store.address(&ids[1..2], "handed-over", None, 0).unwrap();
    store.address(&ids[2..3], "resolved", None, 365).unwrap();
    let all = summary(&[]);
    assert!(all.contains("outcomes: handed-over 1 (20%), resolved 1 (20%), exception 1 (20%), noise 0 (0%), dismissed 0 (0%), without outcome 2 (40%)"), "{all}");
    let alpha = summary(&["--repo", "alpha"]);
    assert!(
        alpha.contains("handed-over 1 (25%)") && alpha.contains("without outcome 2 (50%)"),
        "{alpha}"
    );
    let since = summary(&["--repo", "alpha", "--since", "2000-01-01"]);
    assert!(
        since.contains("resolved 1 (100%)") && since.contains("without outcome 0 (0%)"),
        "{since}"
    );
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
        .address(
            std::slice::from_ref(&id),
            "resolved",
            None,
            DEFAULT_RETENTION_DAYS,
        )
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
        "configuration ok: /nonexistent/feedback.yaml (no file, defaults in use)\nenabled: true\nkinds: 6 and other\nexceptions: 1\nretention: 365 days\nhandoff: github\nrepository overrides: 1\nproduct feedback: off\n"
    );
    let config = Config::parse(
        "handoff:\n  via: file\n  instructions: Name the file by the day.\nrepos:\n  example-org/tooling:\n    handoff:\n      via: gitlab\n",
    )
    .unwrap();
    let text = cli::check(&config, Path::new("/nonexistent/feedback.yaml"));
    assert!(
        text.ends_with(
            "handoff: file, with instructions\nhandoff for example-org/tooling: gitlab\nrepository overrides: 1\nproduct feedback: off\n"
        ),
        "{text}"
    );
}

// @verifies REQ-0036
#[test]
fn check_reports_product_feedback_opt_in_without_changing_instructions() {
    let fixture = Fixture::new();
    let run = |arg: &str| {
        Command::new(env!("CARGO_BIN_EXE_agent-feedback-mcp"))
            .arg(arg)
            .env("AGENT_FEEDBACK_MCP_HOME", fixture.dir.path())
            .output()
            .unwrap()
    };
    let assert_check = |setting: &str| {
        let output = run("check");
        assert!(output.status.success());
        assert!(String::from_utf8(output.stdout).unwrap().ends_with(setting));
    };
    let path = fixture.dir.path().join("feedback.yaml");
    assert_check("product feedback: off\n");
    std::fs::write(&path, "enabled: true\n").unwrap();
    assert_check("product feedback: off\n");
    let before = run("instructions");
    assert!(before.status.success());
    std::fs::write(&path, "product_feedback: true\n").unwrap();
    assert_check("product feedback: on\n");
    let after = run("instructions");
    assert!(after.status.success());
    assert_eq!(before.stdout, after.stdout);

    for value in ["maybe", "null", "1", "'true'"] {
        std::fs::write(&path, format!("product_feedback: {value}\n")).unwrap();
        let output = run("check");
        assert!(!output.status.success());
        assert!(
            String::from_utf8(output.stderr)
                .unwrap()
                .contains("product_feedback must be true or false")
        );
    }
}

// @verifies REQ-0031
#[test]
fn the_hand_over_of_a_repository_is_printed_with_its_instructions() {
    let config = Config::parse(
        "handoff:\n  via: custom\n  instructions: |\n    Append a record to the list.\n    Report its number.\nrepos:\n  example-org/tooling:\n    handoff:\n      via: gitlab\n",
    )
    .unwrap();
    assert_eq!(
        cli::handoff(config.handoff_for("example-org/tooling")),
        "handoff: gitlab\n"
    );
    assert_eq!(
        cli::handoff(config.handoff_for("example-org/other")),
        "handoff: custom\nhandoff instructions:\n  Append a record to the list.\n  Report its number.\n"
    );
    assert_eq!(
        cli::handoff(Config::default().handoff_for("example-org/other")),
        "handoff: github\n"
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
            "repository | open findings | unassigned | due clusters | last feedback\n  example-org/alpha | 3 | 3 | 0 | {today}\n  example-org/beta | 1 | 1 | 0 | {today}\n"
        )
    );
    let ids: Vec<String> = fixture.store().load().unwrap().iterations[3]
        .findings
        .iter()
        .map(|f| f.id.clone())
        .collect();
    fixture
        .store()
        .address(&ids, "resolved", None, DEFAULT_RETENTION_DAYS)
        .unwrap();
    assert!(!cli::repos(&fixture.store().load().unwrap()).contains("beta"));
}

// @verifies REQ-0019
#[test]
fn repos_prioritizes_due_clusters_then_unassigned_findings() {
    let fixture = Fixture::new();
    filled(&fixture);
    let ids = open_ids(&fixture);
    let store = fixture.store();
    let waiting = store
        .create_cluster("waiting", "below threshold", Some(3))
        .unwrap();
    let due = store
        .create_cluster("due", "spans repositories", Some(2))
        .unwrap();
    store.assign(&waiting, &ids[..2]).unwrap();
    store.assign(&due, &ids[2..]).unwrap();
    stored(&fixture, "c", None, "gamma");
    stored(&fixture, "d", None, "delta");
    store.assign(&waiting, &["d.1".to_string()]).unwrap();
    let today = agent_feedback_mcp::store::timestamp();
    let today = today.get(..10).unwrap();
    assert_eq!(
        cli::repos(&store.load().unwrap()),
        format!(
            "repository | open findings | unassigned | due clusters | last feedback\n  \
            example-org/alpha | 3 | 0 | 1 | {today}\n  \
            example-org/beta | 1 | 0 | 1 | {today}\n  \
            gamma | 1 | 1 | 0 | 2026-02-01\n  \
            delta | 1 | 0 | 0 | 2026-02-01\n"
        )
    );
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
            "handed-over",
            Some("https://example.org/issues/7"),
            DEFAULT_RETENTION_DAYS,
        )
        .unwrap();
    let list = cli::findings(
        &fixture.store().load().unwrap(),
        &Filter::parse(&args(&["--status", "addressed"])).unwrap(),
    );
    assert!(list.contains(" | addressed\n"));
    assert!(list.contains("  outcome: handed-over\n"));
    let brief = cli::findings_brief(
        &fixture.store().load().unwrap(),
        &Filter::parse(&args(&["--status", "addressed"])).unwrap(),
    );
    assert!(brief.ends_with(" | outcome: handed-over\n"));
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
    let arguments = args(&[
        "a.1",
        "--note",
        " see issue ",
        "b.2",
        "--outcome",
        "handed-over",
    ]);
    let parsed = cli::address_arguments(&arguments).unwrap();
    assert_eq!(
        parsed,
        (
            args(&["a.1", "b.2"]),
            "handed-over",
            Some("see issue".to_string())
        )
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
    assert!(error(&["a.1"]).contains("--outcome is required"));
    assert!(error(&["a.1", "--outcome"]).contains("--outcome needs a value"));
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

// @verifies REQ-0003, REQ-0012, REQ-0020, REQ-0021, REQ-0024
#[test]
fn fixed_here_counts_as_resolved_on_both_submission_paths() {
    for use_cli in [false, true] {
        let fixture = Fixture::new();
        let repo = fixture.checkout("demo", None);
        let mut server = fixture.server("");
        let mut send = |input: &Value| {
            if use_cli {
                cli::submit(&mut server, &input.to_string())
            } else {
                server.call("submit", input)
            }
        };
        let mut fixed = with("stale-context", "README.md", "blocked");
        fixed["fixed_here"] = json!(true);
        let mut open = finding("tool-gap");
        open["fixed_here"] = json!(false);
        let input = json!({
            "repo": repo,
            "ref": "abc123",
            "findings": [fixed, open, finding("other")]
        });
        assert_eq!(send(&input).unwrap(), "ok");
        let mut invalid = input;
        for value in [json!("true"), Value::Null] {
            invalid["findings"][2]["fixed_here"] = value;
            let error = send(&invalid).unwrap_err();
            assert!(error.to_string().contains("fixed_here must be a boolean"));
        }

        let store = fixture.store();
        let dataset = store.load().unwrap();
        assert_eq!(dataset.iterations.len(), 1);
        let iteration = &dataset.iterations[0];
        let resolved = &iteration.findings[0];
        assert_eq!(resolved.addressed_at, iteration.ts);
        let list = |options| {
            let filter = Filter::parse(&args(options)).unwrap();
            serde_json::from_str::<Vec<Value>>(&cli::findings_json(&dataset, &filter)).unwrap()
        };
        let open = list(&[]);
        assert_eq!(open.len(), 2);
        assert_eq!(open[0]["kind"], "tool-gap");
        assert_eq!(open[1]["kind"], "other");
        let addressed = list(&["--status", "addressed"]);
        assert_eq!(addressed.len(), 1);
        assert_eq!(addressed[0]["id"], resolved.id);
        assert_eq!(addressed[0]["outcome"], "resolved");
        assert_eq!(addressed[0]["note"], "Fixed by the reporting agent.");

        let all = Filter::parse(&args(&["--status", "all"])).unwrap();
        let places = cli::findings_by_place(&dataset, &all);
        assert!(places.contains("README.md | 1 | blocked | stale-context"));
        let kinds = cli::kinds(&dataset, &Config::parse("").unwrap(), &all);
        assert!(kinds.contains("stale-context | 1 | 33%"));
        let summary = cli::summary(&dataset, &all);
        assert!(summary.contains("findings: 2 open, 1 addressed"));
        assert!(summary.contains("resolved 1 (100%)"));
        assert!(!summary.contains("README.md"));

        let cluster = store
            .create_cluster("Documentation", "Stale instructions", Some(2))
            .unwrap();
        store
            .assign(&cluster, std::slice::from_ref(&resolved.id))
            .unwrap();
        let clusters = cli::clusters(&store.load().unwrap(), &all, None);
        assert!(clusters.contains("1/2 iterations | worst: blocked | not due"));
    }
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

fn open_ids(fixture: &Fixture) -> Vec<String> {
    fixture
        .store()
        .load()
        .unwrap()
        .iterations
        .iter()
        .flat_map(|i| i.findings.iter().map(|f| f.id.clone()))
        .collect()
}

fn list_clusters(fixture: &Fixture, options: &[&str]) -> String {
    let (filter, status) = cli::cluster_filter(&args(options)).unwrap();
    cli::clusters(&fixture.store().load().unwrap(), &filter, status.as_deref())
}

// @verifies REQ-0022
#[test]
fn clusters_show_their_count_against_the_threshold_and_when_they_are_due() {
    let fixture = Fixture::new();
    assert_eq!(list_clusters(&fixture, &[]), "no clusters\n");
    filled(&fixture);
    let ids = open_ids(&fixture);
    let store = fixture.store();
    let docs = store
        .create_cluster("stale docs", "docs are outdated", Some(2))
        .unwrap();
    store.assign(&docs, &ids[..2]).unwrap();
    let text = list_clusters(&fixture, &[]);
    assert!(
        text.starts_with("c1 | watching | 1/2 iterations | worst: rework | not due\n"),
        "{text}"
    );
    assert!(
        text.contains(
            "  title: stale docs\n  repos: example-org/alpha\n  about: docs are outdated\n"
        )
    );
    store.assign(&docs, &ids[3..]).unwrap();
    let text = list_clusters(&fixture, &[]);
    assert!(
        text.contains("| 2/2 iterations | worst: blocked | due\n"),
        "{text}"
    );
    assert!(text.contains("repos: example-org/alpha, example-org/beta"));
    assert!(list_clusters(&fixture, &["--repo", "beta"]).contains("1/2 iterations"));
    assert_eq!(
        list_clusters(&fixture, &["--status", "closed"]),
        "no clusters\n"
    );
}

// @verifies REQ-0022
#[test]
fn a_blocked_finding_makes_a_cluster_due_below_the_threshold() {
    let fixture = Fixture::new();
    filled(&fixture);
    let ids = open_ids(&fixture);
    let id = fixture
        .store()
        .create_cluster("release", "release fails", None)
        .unwrap();
    fixture.store().assign(&id, &ids[3..]).unwrap();
    assert!(list_clusters(&fixture, &[]).contains("| 1/10 iterations | worst: blocked | due\n"));
}

// @verifies REQ-0022
#[test]
fn findings_can_be_listed_by_cluster_or_without_one() {
    let fixture = Fixture::new();
    filled(&fixture);
    let ids = open_ids(&fixture);
    let id = fixture
        .store()
        .create_cluster("docs", "docs are outdated", None)
        .unwrap();
    fixture.store().assign(&id, &ids[..1]).unwrap();
    let dataset = fixture.store().load().unwrap();
    let list = |options: &[&str]| cli::findings(&dataset, &Filter::parse(&args(options)).unwrap());
    assert_eq!(list(&["--cluster", "none"]).matches(" | open\n").count(), 3);
    let own = list(&["--cluster", &id]);
    assert_eq!(own.matches(" | open\n").count(), 1);
    assert!(own.contains("  cluster: c1\n"));
    assert!(!list(&["--cluster", "none"]).contains("cluster: c1"));
}

// @verifies REQ-0023
#[test]
fn the_summary_names_watched_clusters_in_one_line() {
    let fixture = Fixture::new();
    filled(&fixture);
    let ids = open_ids(&fixture);
    let summary = || {
        cli::summary(
            &fixture.store().load().unwrap(),
            &Filter::for_summary(&[]).unwrap(),
        )
    };
    assert!(!summary().contains("clusters:"));
    let store = fixture.store();
    let slow = store
        .create_cluster("slow", "tool is slow", Some(4))
        .unwrap();
    store.assign(&slow, &ids[2..3]).unwrap();
    assert!(
        summary().contains(
            "findings: 4 open, 0 addressed\nclusters: 1 watched, 0 due; closest to due: 1/4\n"
        ),
        "{}",
        summary()
    );
    let release = store
        .create_cluster("release", "release fails", None)
        .unwrap();
    store.assign(&release, &ids[3..]).unwrap();
    assert!(summary().contains("clusters: 2 watched, 1 due; closest to due: 1/4\n"));
    store
        .update_cluster(
            &release,
            ClusterUpdate {
                status: Some("closed".into()),
                ..ClusterUpdate::default()
            },
        )
        .unwrap();
    assert!(summary().contains("clusters: 1 watched, 0 due; closest to due: 1/4\n"));
}

// @verifies REQ-0012
// @verifies REQ-0028
#[test]
fn address_reports_expired_findings_and_replaces_the_purge_command() {
    let fixture = Fixture::new();
    filled(&fixture);
    let ids = open_ids(&fixture);
    let store = fixture.store();
    store
        .append(&json!({"ts": "2020-01-01T00:00:00Z", "addressed": &ids[..1]}))
        .unwrap();
    let run = |arguments: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_agent-feedback-mcp"))
            .args(arguments)
            .env("AGENT_FEEDBACK_MCP_HOME", fixture.dir.path())
            .output()
            .unwrap()
    };

    let output = run(&["purge"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(!String::from_utf8_lossy(&output.stderr).contains("agent-feedback-mcp purge"));

    let output = run(&["address", &ids[1], "--outcome", "unknown"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("--outcome takes"));

    let output = run(&[
        "address",
        &ids[1],
        "--outcome",
        "handed-over",
        "--note",
        "issue 7",
    ]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        output.stdout,
        b"addressed 1 findings\nremoved 1 addressed findings\n"
    );
    let addressed = run(&["findings", "--status", "addressed"]);
    let listed = String::from_utf8(addressed.stdout).unwrap();
    assert!(listed.contains(&ids[1]) && listed.contains("note: issue 7"));
    assert!(!listed.contains(&ids[0]));

    let output = run(&["address", &ids[2], "--outcome", "dismissed"]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, b"addressed 1 findings\n");
}

// @verifies REQ-0024
#[test]
fn kinds_are_counted_with_purged_findings_and_unused_ones_show() {
    let fixture = Fixture::new();
    let config = Config::parse("").unwrap();
    let kinds = |options: &[&str]| {
        cli::kinds(
            &fixture.store().load().unwrap(),
            &config,
            &Filter::for_repo(&args(options)).unwrap(),
        )
    };
    assert_eq!(kinds(&[]), "no feedback collected yet\n");
    filled(&fixture);
    let ids = open_ids(&fixture);
    let today = agent_feedback_mcp::store::timestamp();
    let today = today.get(..10).unwrap();
    let before = kinds(&[]);
    assert!(before.starts_with("iterations: 4, findings: 4 (purged ones included)\nkind | findings | share | last used\n"), "{before}");
    assert!(before.contains(&format!("  tool-gap | 1 | 25% | {today}\n")));
    assert!(before.contains("  other | 0 | 0% | never\n"));
    assert_eq!(
        fixture.store().address(&ids, "resolved", None, 0).unwrap(),
        4
    );
    assert_eq!(kinds(&[]), before);
    assert!(kinds(&["--repo", "beta"]).contains("  late-failure | 1 | 100% |"));
    assert!(kinds(&["--repo", "beta"]).contains("  tool-gap | 0 | 0% | never\n"));
    assert!(Filter::for_repo(&args(&["--since", "2026-01-01"])).is_err());
}

// @verifies REQ-0021
#[test]
fn cluster_arguments_are_checked() {
    let new = |items: &[&str]| cli::cluster_new_arguments(&args(items));
    assert_eq!(
        new(&["title", "--about", "why", "--threshold", "7"]).unwrap(),
        ("title".to_string(), "why".to_string(), Some(7))
    );
    assert!(new(&["title"]).unwrap_err().to_string().contains("--about"));
    assert!(new(&["--about", "x"]).is_err());
    assert!(new(&["t", "--about", "x", "--threshold", "many"]).is_err());
    let set = |items: &[&str]| cli::cluster_set_arguments(&args(items));
    assert!(set(&["c1"]).is_err());
    assert!(set(&["c1", "--title"]).is_err());
    assert!(set(&["c1", "--about"]).is_err());
    assert_eq!(
        set(&["c1", "--status", "closed"])
            .unwrap()
            .1
            .status
            .as_deref(),
        Some("closed")
    );
    assert!(cli::assign_arguments(&args(&["c1"])).is_err());
    assert_eq!(
        cli::assign_arguments(&args(&["c1", "a.1", "a.2"]))
            .unwrap()
            .1
            .len(),
        2
    );
}

// @verifies REQ-0021
#[test]
fn cluster_new_prints_an_id_that_assign_and_set_accept() {
    let fixture = Fixture::new();
    filled(&fixture);
    let finding_id = &open_ids(&fixture)[0];
    let run = |arguments: &[&str]| {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_agent-feedback-mcp"))
            .args(arguments)
            .env("AGENT_FEEDBACK_MCP_HOME", fixture.dir.path())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    };

    let output = run(&["cluster", "new", "slow ci", "--about", "ci takes long"]);
    assert_eq!(output, "c1\n");
    let id = output.strip_suffix('\n').unwrap();
    assert_eq!(
        run(&["assign", id, finding_id]),
        "assigned 1 findings to c1\n"
    );
    assert_eq!(
        run(&["cluster", "set", id, "--threshold", "7"]),
        "updated cluster c1\n"
    );
    assert_eq!(
        run(&[
            "cluster",
            "set",
            id,
            "--title",
            "slow hooks",
            "--about",
            "hooks take long"
        ]),
        "updated cluster c1\n"
    );
    let clusters = run(&["clusters"]);
    assert!(clusters.starts_with("c1 | watching | 1/7 iterations"));
    assert!(clusters.contains("  title: slow hooks\n"));
    assert!(clusters.contains("  about: hooks take long\n"));
    let dataset = fixture.store().load().unwrap();
    assert_eq!(dataset.clusters.len(), 1);
    let assigned = dataset
        .iterations
        .iter()
        .flat_map(|i| &i.findings)
        .find(|f| f.id == *finding_id)
        .unwrap();
    assert_eq!(assigned.cluster.as_deref(), Some(id));
}

// @verifies REQ-0026
#[test]
fn import_takes_one_source_and_reports_its_counts() {
    assert_eq!(
        cli::import_argument(&args(&["findings.jsonl"])).unwrap(),
        "findings.jsonl"
    );
    assert_eq!(cli::import_argument(&args(&["-"])).unwrap(), "-");
    assert!(cli::import_argument(&args(&[])).is_err());
    assert!(cli::import_argument(&args(&["a", "b"])).is_err());
    assert!(cli::import_argument(&args(&["--force"])).is_err());
    assert_eq!(
        cli::imported((2, 1, 3)),
        "imported 2 iterations, 1 already known, 3 lines ignored\n"
    );
}

fn parsed(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

// @verifies REQ-0027
#[test]
fn findings_are_printed_as_a_json_array_with_the_same_filters() {
    let fixture = Fixture::new();
    assert_eq!(
        parsed(&cli::findings_json(
            &fixture.store().load().unwrap(),
            &Filter::parse(&[]).unwrap()
        )),
        json!([])
    );
    filled(&fixture);
    let id = fixture.store().load().unwrap().iterations[0].findings[0]
        .id
        .clone();
    let cluster = fixture
        .store()
        .create_cluster("docs", "docs are outdated", None)
        .unwrap();
    fixture
        .store()
        .assign(&cluster, std::slice::from_ref(&id))
        .unwrap();
    fixture
        .store()
        .address(
            std::slice::from_ref(&id),
            "handed-over",
            Some("issue 7"),
            DEFAULT_RETENTION_DAYS,
        )
        .unwrap();
    let dataset = fixture.store().load().unwrap();
    let list = |options: &[&str]| {
        parsed(&cli::findings_json(
            &dataset,
            &Filter::parse(&args(options)).unwrap(),
        ))
    };
    let all = list(&["--status", "all"]);
    assert_eq!(all.as_array().unwrap().len(), 4);
    let first = &all[0];
    assert_eq!(first["id"], json!(id));
    assert_eq!(first["repo"], "example-org/alpha");
    assert_eq!(first["host"], "github.com");
    assert_eq!(first["status"], "addressed");
    assert_eq!(first["outcome"], "handed-over");
    assert_eq!(first["note"], "issue 7");
    assert_eq!(first["cluster"], json!(cluster));
    assert_eq!(first["kind"], "stale-context");
    assert_eq!(first["where"], "AGENTS.md");
    assert_eq!(first["consequence"], "rework");
    assert!(first["ts"].as_str().unwrap().ends_with('Z') && first["ref"] == "abc123");
    assert!(first["evidence"].is_string() && first["change"].is_string());
    assert!(all[1]["cluster"].is_null() && all[1]["note"] == "" && all[1]["status"] == "open");
    assert!(all[1]["outcome"].is_null());
    assert_eq!(list(&["--repo", "beta"]).as_array().unwrap().len(), 1);
    assert_eq!(list(&["--kind", "nothing"]), json!([]));
}

// @verifies REQ-0027
#[test]
fn clusters_are_printed_as_a_json_array() {
    let fixture = Fixture::new();
    filled(&fixture);
    let ids = open_ids(&fixture);
    let id = fixture
        .store()
        .create_cluster("release", "release fails", None)
        .unwrap();
    fixture.store().assign(&id, &ids[3..]).unwrap();
    let dataset = fixture.store().load().unwrap();
    let (filter, status) = cli::cluster_filter(&[]).unwrap();
    let list = parsed(&cli::clusters_json(&dataset, &filter, status.as_deref()));
    assert_eq!(
        list,
        json!([{
            "id": "c1", "status": "watching", "title": "release", "description": "release fails",
            "threshold": 10, "iterations": 1, "worst": "blocked", "due": true,
            "repos": ["example-org/beta"], "recurrence": null
        }])
    );
    assert_eq!(
        parsed(&cli::clusters_json(&dataset, &filter, Some("closed"))),
        json!([])
    );
}

// @verifies REQ-0027
#[test]
fn kinds_are_printed_as_a_json_object() {
    let fixture = Fixture::new();
    let config = Config::parse("").unwrap();
    let kinds = |fixture: &Fixture| {
        parsed(&cli::kinds_json(
            &fixture.store().load().unwrap(),
            &config,
            &Filter::for_repo(&[]).unwrap(),
        ))
    };
    let empty = kinds(&fixture);
    assert_eq!(
        (&empty["iterations"], &empty["findings"]),
        (&json!(0), &json!(0))
    );
    assert_eq!(empty["kinds"], json!([]));
    filled(&fixture);
    let counts = kinds(&fixture);
    assert_eq!(
        (&counts["iterations"], &counts["findings"]),
        (&json!(4), &json!(4))
    );
    let rows = counts["kinds"].as_array().unwrap();
    let find = |name: &str| rows.iter().find(|r| r["kind"] == name).unwrap();
    assert_eq!(find("tool-gap")["findings"], 1);
    assert_eq!(find("tool-gap")["share_percent"], 25);
    assert!(find("tool-gap")["last_used"].is_string() && find("tool-gap")["configured"] == true);
    assert!(find("other")["last_used"].is_null() && find("other")["findings"] == 0);
}

// @verifies REQ-0027
#[test]
fn the_json_option_is_taken_out_of_the_arguments_wherever_it_stands() {
    assert_eq!(
        cli::json_flag(&args(&["--repo", "a", "--json"])),
        (args(&["--repo", "a"]), true)
    );
    assert_eq!(
        cli::json_flag(&args(&["--json", "--kind", "x"])),
        (args(&["--kind", "x"]), true)
    );
    assert_eq!(cli::json_flag(&args(&[])), (args(&[]), false));
}

/// A handled cluster changed on 2026-01-10 whose cause hit 2 of 10 iterations before that.
fn handled_cluster(fixture: &Fixture, after: &[(&str, bool)]) -> String {
    let store = fixture.store();
    let iteration = |id: String, day: &str, hit: bool| {
        let findings = if hit {
            json!([{"id": format!("{id}.1"), "kind": "late-failure", "where": "gate",
                "consequence": "rework", "evidence": "e", "change": "c"}])
        } else {
            json!([])
        };
        store
            .append(
                &json!({"id": id, "ts": format!("{day}T10:00:00Z"), "repo": "demo",
                "ref": "#1", "smooth": !hit, "findings": findings}),
            )
            .unwrap();
    };
    for day in 1..=10 {
        iteration(
            format!("b{day}"),
            &format!("2026-01-{day:02}"),
            day % 5 == 0,
        );
    }
    for (number, (day, hit)) in after.iter().enumerate() {
        iteration(format!("a{number}"), day, *hit);
    }
    store
        .append(
            &json!({"ts": "2026-01-10T12:00:00Z", "cluster": "c1", "title": "gate",
            "description": "the gate fails late", "status": "issue", "threshold": 10}),
        )
        .unwrap();
    let mut assigned = vec!["b5.1".to_string(), "b10.1".to_string()];
    assigned.extend(
        after
            .iter()
            .enumerate()
            .filter(|(_, (_, hit))| *hit)
            .map(|(number, _)| format!("a{number}.1")),
    );
    store
        .append(&json!({"ts": "2026-01-10T12:00:01Z", "assign": "c1",
            "findings": assigned}))
        .unwrap();
    let dataset = store.load().unwrap();
    let (filter, _) = cli::cluster_filter(&[]).unwrap();
    cli::clusters(&dataset, &filter, None)
}

// @verifies REQ-0029
#[test]
fn a_handled_cluster_is_calm_until_enough_iterations_passed_and_returned_at_the_first_hit() {
    let quiet = |count: usize| -> Vec<(&'static str, bool)> {
        (0..count).map(|_| ("2026-02-01", false)).collect()
    };
    let listing = handled_cluster(&Fixture::new(), &quiet(5));
    assert!(
        listing.contains(
            "  recurrence: calm: 0 of 5 iterations since 2026-01-10, needs 15 to hold (before: 2 of 10)\n"
        ),
        "{listing}"
    );
    let listing = handled_cluster(&Fixture::new(), &quiet(15));
    assert!(
        listing.contains(
            "  recurrence: held: 0 of 15 iterations since 2026-01-10 (before: 2 of 10)\n"
        ),
        "{listing}"
    );
    let mut back = quiet(3);
    back.push(("2026-02-02", true));
    let listing = handled_cluster(&Fixture::new(), &back);
    assert!(
        listing.contains(
            "  recurrence: returned: 1 of 4 iterations since 2026-01-10 (before: 2 of 10)\n"
        ),
        "{listing}"
    );
}

// @verifies REQ-0013
#[test]
fn summary_counts_the_recurrence_of_handed_over_clusters() {
    let check = |count, hit, expected| {
        let fixture = Fixture::new();
        let after = vec![("2026-02-01", hit); count];
        handled_cluster(&fixture, &after);
        let dataset = fixture.store().load().unwrap();
        for options in [&[][..], &["--repo", "demo"][..]] {
            let filter = Filter::for_summary(&args(options)).unwrap();
            let summary = cli::summary(&dataset, &filter);
            assert!(summary.contains(expected), "{summary}");
        }
    };
    check(
        5,
        false,
        "handed-over clusters: 0 held, 1 calm, 0 returned\n",
    );
    check(
        15,
        false,
        "handed-over clusters: 1 held, 0 calm, 0 returned\n",
    );
    check(
        1,
        true,
        "handed-over clusters: 0 held, 0 calm, 1 returned\n",
    );
}

// @verifies REQ-0029
// @verifies REQ-0027
#[test]
fn the_json_of_a_handled_cluster_carries_its_recurrence() {
    let fixture = Fixture::new();
    handled_cluster(&fixture, &[("2026-02-01", false), ("2026-02-02", true)]);
    let dataset = fixture.store().load().unwrap();
    let (filter, _) = cli::cluster_filter(&[]).unwrap();
    let list = parsed(&cli::clusters_json(&dataset, &filter, None));
    assert_eq!(
        list[0]["recurrence"],
        json!({"state": "returned", "since": "2026-01-10T12:00:00Z", "before_iterations": 10,
            "before_hits": 2, "after_iterations": 2, "after_hits": 1, "needed": 15, "unassigned": 0})
    );
}

// @verifies REQ-0021
// @verifies REQ-0029
#[test]
fn assign_none_clears_a_handled_clusters_hit_and_allows_reassignment() {
    let fixture = Fixture::new();
    handled_cluster(&fixture, &[("2026-02-01", true)]);
    let command = |arguments: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_agent-feedback-mcp"))
            .args(arguments)
            .env("AGENT_FEEDBACK_MCP_HOME", fixture.dir.path())
            .output()
            .unwrap()
    };
    let run = |arguments: &[&str]| {
        let output = command(arguments);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    };
    let clusters = || parsed(&run(&["clusters", "--status", "all", "--json"]));
    let before = clusters();
    assert_eq!(before[0]["iterations"], 3);
    assert_eq!(before[0]["recurrence"]["state"], "returned");

    let failed = command(&["assign", "none", "a0.1", "unknown.1"]);
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("unknown finding id: unknown.1"));
    assert_eq!(clusters(), before);

    assert_eq!(run(&["assign", "none", "a0.1"]), "unassigned 1 findings\n");
    let unassigned = parsed(&run(&["findings", "--cluster", "none", "--json"]));
    assert_eq!(unassigned.as_array().unwrap().len(), 1);
    assert_eq!(unassigned[0]["id"], "a0.1");
    assert!(unassigned[0]["cluster"].is_null());

    let after = clusters();
    assert_eq!(after.as_array().unwrap().len(), 1);
    assert_eq!(after[0]["id"], "c1");
    assert_eq!(after[0]["iterations"], 2);
    assert_eq!(after[0]["recurrence"]["state"], "calm");
    assert_eq!(after[0]["recurrence"]["after_hits"], 0);
    assert_eq!(after[0]["recurrence"]["unassigned"], 1);

    assert_eq!(
        run(&["assign", "c1", "a0.1"]),
        "assigned 1 findings to c1\n"
    );
    assert_eq!(clusters(), before);
}

// @verifies REQ-0029
#[test]
fn a_handled_cluster_names_the_findings_since_the_change_that_no_cluster_has_taken() {
    let fixture = Fixture::new();
    handled_cluster(&fixture, &[("2026-02-01", false)]);
    fixture
        .store()
        .append(
            &json!({"id": "late", "ts": "2026-02-03T10:00:00Z", "repo": "demo", "ref": "#2",
            "smooth": false, "findings": [{"id": "late.1", "kind": "late-failure", "where": "gate",
            "consequence": "rework", "evidence": "e", "change": "c"}]}),
        )
        .unwrap();
    let dataset = fixture.store().load().unwrap();
    let (filter, _) = cli::cluster_filter(&[]).unwrap();
    let listing = cli::clusters(&dataset, &filter, None);
    assert!(
        listing
            .contains("; 1 unassigned findings since in these repositories, assign them first\n"),
        "{listing}"
    );
}

// @verifies REQ-0014
#[test]
fn findings_can_be_listed_one_line_each_for_sorting() {
    let fixture = Fixture::new();
    filled(&fixture);
    let dataset = fixture.store().load().unwrap();
    let ids = open_ids(&fixture);
    fixture
        .store()
        .assign(
            &fixture.store().create_cluster("c", "about", None).unwrap(),
            &ids[..1],
        )
        .unwrap();
    let dataset_with_cluster = fixture.store().load().unwrap();
    let brief = cli::findings_brief(&dataset_with_cluster, &Filter::parse(&[]).unwrap());
    let lines: Vec<&str> = brief.lines().collect();
    assert_eq!(lines.len(), 4, "{brief}");
    assert_eq!(
        lines[0],
        format!(
            "{} | example-org/alpha | rework | stale-context | AGENTS.md | the documented command no longer exists | c1",
            ids[0]
        )
    );
    assert!(lines[1].starts_with(&format!(
        "{} | example-org/alpha | extra-steps | missing-context |",
        ids[1]
    )));
    assert!(!lines[1].ends_with("| c1"));
    assert_eq!(
        cli::findings_brief(
            &dataset,
            &Filter::parse(&args(&["--kind", "nope"])).unwrap()
        ),
        "no findings\n"
    );
    let long = "word ".repeat(40);
    fixture
        .store()
        .append(
            &json!({"id": "long", "ts": "2026-02-01T10:00:00Z", "repo": "demo", "ref": "#1",
            "smooth": false, "findings": [{"id": "long.1", "kind": "late-failure", "where": "gate",
            "consequence": "rework", "evidence": long, "change": "c"}]}),
        )
        .unwrap();
    let cut = cli::findings_brief(
        &fixture.store().load().unwrap(),
        &Filter::parse(&args(&["--repo", "demo"])).unwrap(),
    );
    assert!(cut.trim_end().ends_with("..."), "{cut}");
    assert!(cut.len() < 160, "{cut}");
}

// @verifies REQ-0014
#[test]
fn findings_can_be_grouped_by_place_across_repositories() {
    let fixture = Fixture::new();
    filled(&fixture);
    let b = fixture.checkout("b", Some("https://github.com/example-org/beta"));
    submit(
        &mut fixture.server(""),
        &b,
        &json!({"findings": [with("stale-context", "AGENTS.md", "noticed")]}),
    )
    .unwrap();
    let ids = open_ids(&fixture);
    fixture
        .store()
        .assign(
            &fixture.store().create_cluster("c", "about", None).unwrap(),
            &ids[2..3],
        )
        .unwrap();
    let dataset = fixture.store().load().unwrap();
    assert_eq!(
        cli::findings_by_place(
            &dataset,
            &Filter::parse(&args(&["--cluster", "none"])).unwrap()
        ),
        "where | count | worst consequence | kinds | repositories\n  \
         AGENTS.md | 3 | rework | stale-context, missing-context | example-org/alpha, example-org/beta\n  \
         release.yml | 1 | blocked | late-failure | example-org/beta\n"
    );
    assert_eq!(
        cli::findings_by_place(
            &dataset,
            &Filter::parse(&args(&["--kind", "nope"])).unwrap()
        ),
        "no findings\n"
    );
}

// @verifies REQ-0014
#[test]
fn listing_formats_cannot_be_combined() {
    let fixture = Fixture::new();
    filled(&fixture);
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_agent-feedback-mcp"))
        .args(["findings", "--brief", "--json"])
        .env(
            "AGENT_FEEDBACK_MCP_HOME",
            fixture.dir.path().join("data").parent().unwrap(),
        )
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("--brief, --places and --json cannot be combined")
    );
}

fn stored(fixture: &Fixture, id: &str, host: Option<&str>, repo: &str) {
    fixture
        .store()
        .append(&json!({"id": id, "ts": "2026-02-01T10:00:00Z", "host": host, "repo": repo, "ref": "#1",
            "smooth": false, "findings": [{"id": format!("{id}.1"), "kind": "late-failure", "where": "gate",
            "consequence": "rework", "evidence": "e", "change": "c"}]}))
        .unwrap();
}

fn brief(fixture: &Fixture, repo: &str) -> anyhow::Result<String> {
    let dataset = fixture.store().load().unwrap();
    let filter = Filter::parse(&args(&["--repo", repo]))?.resolved(&dataset)?;
    Ok(cli::findings_brief(&dataset, &filter))
}

// @verifies REQ-0033
#[test]
fn a_name_that_several_repositories_carry_is_refused_with_the_candidates() {
    let fixture = Fixture::new();
    stored(&fixture, "a", Some("gitlab.example"), "group/subgroup/name");
    stored(&fixture, "b", Some("gitlab.example"), "other/subgroup/name");
    stored(&fixture, "c", Some("github.com"), "group/subgroup/name");
    assert_eq!(
        cli::repos(&fixture.store().load().unwrap()),
        "repository | open findings | unassigned | due clusters | last feedback\n  \
        github.com/group/subgroup/name | 1 | 1 | 0 | 2026-02-01\n  \
        gitlab.example/group/subgroup/name | 1 | 1 | 0 | 2026-02-01\n  \
        other/subgroup/name | 1 | 1 | 0 | 2026-02-01\n"
    );
    assert_eq!(
        brief(&fixture, "Subgroup/Name").unwrap_err().to_string(),
        "Subgroup/Name names several repositories: github.com/group/subgroup/name, \
        gitlab.example/group/subgroup/name, gitlab.example/other/subgroup/name; \
        give more of the path or the host"
    );
    assert!(brief(&fixture, "group/subgroup/name").is_err());
    let one = |repo: &str| brief(&fixture, repo).unwrap();
    assert!(one("other/subgroup/name").starts_with("b.1 | other/subgroup/name | "));
    assert!(one("GitLab.example/group/subgroup/name").starts_with("a.1 | gitlab.example/group/"));
    assert_eq!(one("github.com/group/subgroup/name").lines().count(), 1);
    assert_eq!(one("unknown"), "no findings\n");
}

// @verifies REQ-0033, REQ-0034
#[test]
fn a_name_stored_without_a_host_is_selected_by_exactly_that_name() {
    let fixture = Fixture::new();
    stored(&fixture, "old", None, "subgroup/name");
    stored(&fixture, "a", Some("gitlab.example"), "group/subgroup/name");
    stored(&fixture, "b", Some("gitlab.example"), "other/subgroup/name");
    let old = brief(&fixture, "subgroup/name").unwrap();
    assert!(old.starts_with("old.1 | subgroup/name | ") && old.lines().count() == 1);
    assert!(brief(&fixture, "name").is_err());
}

// @verifies REQ-0034
#[test]
fn a_checkout_takes_along_what_was_stored_for_it_without_a_host() {
    let fixture = Fixture::new();
    stored(&fixture, "old", None, "subgroup/name");
    let nested = fixture.checkout("nested", Some("git@gitlab.example:group/subgroup/name.git"));
    let mirror = fixture.checkout("mirror", Some("git@github.com:other/subgroup/name.git"));
    let by = |path: &Path| brief(&fixture, path.to_str().unwrap()).unwrap();
    assert!(by(&nested).starts_with("old.1 | subgroup/name | "));
    assert!(by(&mirror).starts_with("old.1 | subgroup/name | "));

    stored(
        &fixture,
        "new",
        Some("gitlab.example"),
        "group/subgroup/name",
    );
    assert_eq!(by(&nested).lines().count(), 2);
    assert!(by(&nested).starts_with("old.1 | group/subgroup/name | "));
    assert_eq!(by(&mirror), "no findings\n");
    assert_eq!(brief(&fixture, "subgroup/name").unwrap().lines().count(), 2);
}

// @verifies REQ-0033
#[test]
fn the_hand_over_applies_to_the_repository_a_name_resolves_to() {
    let fixture = Fixture::new();
    stored(&fixture, "a", Some("gitlab.example"), "group/subgroup/name");
    let dataset = fixture.store().load().unwrap();
    let filter = Filter::for_summary(&args(&["--repo", "Name"]))
        .unwrap()
        .resolved(&dataset)
        .unwrap();
    assert_eq!(
        filter.repository().as_deref(),
        Some("gitlab.example/group/subgroup/name")
    );
    let unknown = Filter::for_summary(&args(&["--repo", "Group/Else"]))
        .unwrap()
        .resolved(&dataset)
        .unwrap();
    assert_eq!(unknown.repository().as_deref(), Some("group/else"));
}
