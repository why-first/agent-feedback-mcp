use std::fs;

use agent_feedback_mcp::config::DEFAULT_RETENTION_DAYS;
use agent_feedback_mcp::identity::Identity;
use agent_feedback_mcp::store::ClusterUpdate;
use serde_json::json;

use crate::support::{Fixture, finding, submit};

fn two_iterations(fixture: &Fixture) -> Vec<String> {
    let repo = fixture.checkout("demo", None);
    let mut server = fixture.server("");
    submit(
        &mut server,
        &repo,
        &json!({"findings": [finding("late-failure"), finding("tool-gap")]}),
    )
    .unwrap();
    submit(&mut server, &repo, &json!({"smooth": true})).unwrap();
    fixture
        .store()
        .load()
        .unwrap()
        .iterations
        .iter()
        .flat_map(|i| i.findings.iter().map(|f| f.id.clone()))
        .collect()
}

// @verifies REQ-0011
#[test]
fn findings_are_appended_to_one_file_and_read_back_in_order() {
    let fixture = Fixture::new();
    let ids = two_iterations(&fixture);
    let text = fs::read_to_string(fixture.data().join("findings.jsonl")).unwrap();
    assert_eq!(text.lines().count(), 2);
    let dataset = fixture.store().load().unwrap();
    assert_eq!(dataset.iterations.len(), 2);
    assert_eq!(dataset.iterations[0].findings[0].id, ids[0]);
    assert_eq!(dataset.iterations[0].findings[1].kind, "tool-gap");
    assert!(dataset.iterations[1].smooth);
    assert!(fixture.store().load().is_ok());
    let empty = Fixture::new();
    assert_eq!(empty.store().load().unwrap().iterations.len(), 0);
}

// @verifies REQ-0011
#[test]
fn an_unreadable_line_is_skipped() {
    let fixture = Fixture::new();
    two_iterations(&fixture);
    let path = fixture.data().join("findings.jsonl");
    let mut text = fs::read_to_string(&path).unwrap();
    text.push_str("not json\n");
    fs::write(&path, text).unwrap();
    assert_eq!(fixture.store().load().unwrap().iterations.len(), 2);
}

// @verifies REQ-0012
#[test]
fn addressed_findings_are_marked_and_unknown_ids_are_refused() {
    let fixture = Fixture::new();
    let ids = two_iterations(&fixture);
    let store = fixture.store();
    let error = store
        .address(
            &["nope.1".to_string()],
            "resolved",
            None,
            DEFAULT_RETENTION_DAYS,
        )
        .unwrap_err();
    assert!(error.to_string().contains("unknown finding id: nope.1"));
    store
        .address(&ids[..1], "resolved", None, DEFAULT_RETENTION_DAYS)
        .unwrap();
    let dataset = store.load().unwrap();
    assert!(dataset.iterations[0].findings[0].addressed);
    assert!(!dataset.iterations[0].findings[1].addressed);
}

// @verifies REQ-0012
#[test]
fn address_removes_expired_findings_and_keeps_every_iteration() {
    let fixture = Fixture::new();
    let ids = two_iterations(&fixture);
    let store = fixture.store();
    assert_eq!(store.address(&ids[..1], "resolved", None, 0).unwrap(), 1);
    let dataset = store.load().unwrap();
    assert_eq!(dataset.iterations.len(), 2);
    assert_eq!(dataset.iterations[0].findings.len(), 1);
    assert_eq!(dataset.iterations[0].findings[0].id, ids[1]);
    assert!(!dataset.iterations[0].findings[0].addressed);
    let text = fs::read_to_string(fixture.data().join("findings.jsonl")).unwrap();
    assert!(!text.contains("addressed") && text.lines().count() == 3);
    assert!(!fixture.data().join("findings.jsonl.tmp").exists());
}

// @verifies REQ-0012
#[test]
fn address_only_appends_when_no_findings_or_clusters_are_due() {
    let fixture = Fixture::new();
    let ids = two_iterations(&fixture);
    let store = fixture.store();
    let watched = watched_cluster(&fixture, &ids[..1]);
    store
        .update_cluster(
            &watched,
            ClusterUpdate {
                threshold: Some(12),
                ..ClusterUpdate::default()
            },
        )
        .unwrap();
    let file = fixture.data().join("findings.jsonl");
    let before = fs::read_to_string(&file).unwrap();
    assert_eq!(
        store
            .address(&ids[..1], "resolved", Some("recent"), 0)
            .unwrap(),
        0
    );
    let after = fs::read_to_string(&file).unwrap();
    let appended = after.strip_prefix(&before).unwrap();
    assert_eq!(appended.lines().count(), 1);
    let record: serde_json::Value = serde_json::from_str(appended).unwrap();
    assert_eq!(record["addressed"], json!(ids[..1]));
    assert_eq!(record["outcome"], "resolved");
    assert_eq!(record["note"], "recent");
}

fn watched_cluster(fixture: &Fixture, ids: &[String]) -> String {
    let store = fixture.store();
    let id = store
        .create_cluster("stale command", "the documented command is gone", None)
        .unwrap();
    store.assign(&id, ids).unwrap();
    id
}

// @verifies REQ-0021
#[test]
fn a_cluster_holds_findings_and_its_status_and_threshold_can_change() {
    let fixture = Fixture::new();
    let ids = two_iterations(&fixture);
    let store = fixture.store();
    let first = watched_cluster(&fixture, &ids[..1]);
    let second = store
        .create_cluster("slow tool", "the tool is slow", Some(3))
        .unwrap();
    assert_eq!((first.as_str(), second.as_str()), ("c1", "c2"));
    store.assign(&second, &ids).unwrap();
    store
        .update_cluster(
            &first,
            ClusterUpdate {
                status: Some("issue".into()),
                threshold: Some(4),
                ..ClusterUpdate::default()
            },
        )
        .unwrap();
    let dataset = store.load().unwrap();
    let cluster = |id: &str| {
        dataset
            .clusters
            .iter()
            .find(|c| c.id == id)
            .unwrap()
            .clone()
    };
    assert_eq!(
        (cluster("c1").status.as_str(), cluster("c1").threshold),
        ("issue", 4)
    );
    assert_eq!(
        (cluster("c2").status.as_str(), cluster("c2").threshold),
        ("watching", 3)
    );
    let owners: Vec<Option<&str>> = dataset.iterations[0]
        .findings
        .iter()
        .map(|f| f.cluster.as_deref())
        .collect();
    assert_eq!(owners, [Some("c2"), Some("c2")]);
    let default = store.create_cluster("x", "y", None).unwrap();
    assert_eq!(store.load().unwrap().clusters[2].threshold, 10, "{default}");
}

// @verifies REQ-0021
#[test]
fn clusters_refuse_unknown_ids_bad_statuses_and_empty_values() {
    let fixture = Fixture::new();
    let ids = two_iterations(&fixture);
    let store = fixture.store();
    let id = watched_cluster(&fixture, &ids[..1]);
    let message = |result: anyhow::Result<()>| result.unwrap_err().to_string();
    assert!(message(store.assign("c9", &ids)).contains("unknown cluster id: c9"));
    assert!(message(store.assign(&id, &["nope.1".to_string()])).contains("unknown finding id"));
    let update = |update| message(store.update_cluster(&id, update));
    assert!(
        update(ClusterUpdate {
            status: Some("done".into()),
            ..ClusterUpdate::default()
        })
        .contains("--status takes")
    );
    assert!(
        update(ClusterUpdate {
            threshold: Some(0),
            ..ClusterUpdate::default()
        })
        .contains("at least 1")
    );
    assert!(
        update(ClusterUpdate {
            title: Some(" ".into()),
            ..ClusterUpdate::default()
        })
        .contains("--title")
    );
    assert!(
        update(ClusterUpdate {
            title: Some("new title".into()),
            description: Some(String::new()),
            ..ClusterUpdate::default()
        })
        .contains("--about")
    );
    assert_eq!(store.load().unwrap().clusters[0].title, "stale command");
    assert!(store.create_cluster(" ", "about", None).is_err());
    assert!(store.create_cluster("title", "", Some(5)).is_err());
}

// @verifies REQ-0012
#[test]
fn address_keeps_the_findings_of_watched_clusters_and_drops_expired_clusters() {
    let fixture = Fixture::new();
    let ids = two_iterations(&fixture);
    let store = fixture.store();
    let watched = watched_cluster(&fixture, &ids[..1]);
    let closed = store.create_cluster("done", "was fixed", None).unwrap();
    store.assign(&closed, &ids[1..]).unwrap();
    store
        .update_cluster(
            &closed,
            ClusterUpdate {
                status: Some("closed".into()),
                ..ClusterUpdate::default()
            },
        )
        .unwrap();
    assert_eq!(store.address(&ids, "resolved", Some("note"), 0).unwrap(), 1);
    let dataset = store.load().unwrap();
    assert_eq!(dataset.clusters.len(), 1);
    let kept = &dataset.iterations[0].findings;
    assert_eq!(kept.len(), 1);
    assert!(kept[0].addressed && kept[0].note == "note");
    assert_eq!(kept[0].cluster.as_deref(), Some(watched.as_str()));
}

// @verifies REQ-0012
// @verifies REQ-0024
#[test]
fn address_tallies_kinds_and_outcomes_of_deleted_findings() {
    let fixture = Fixture::new();
    let ids = two_iterations(&fixture);
    let store = fixture.store();
    store
        .append(&json!({"ts": "2020-01-01T00:00:00Z", "addressed": [&ids[0]]}))
        .unwrap();
    assert!(
        store.load().unwrap().iterations[0].findings[0]
            .outcome
            .is_none()
    );
    assert_eq!(store.address(&ids[1..], "resolved", None, 0).unwrap(), 2);
    let tally = store.load().unwrap().tally;
    assert_eq!(tally.len(), 1);
    assert_eq!(tally[0].repo.qualified(), "demo");
    assert_eq!(tally[0].kinds["late-failure"].count, 1);
    assert_eq!(tally[0].kinds["tool-gap"].count, 1);
    assert!(tally[0].kinds.values().all(|entry| entry.last.len() == 20));
    assert_eq!(tally[0].outcomes["without outcome"], 1);
    assert_eq!(tally[0].outcomes["resolved"], 1);
}

// @verifies REQ-0026
#[test]
fn import_adds_unknown_iterations_once_and_ignores_other_lines() {
    let source = Fixture::new();
    let ids = two_iterations(&source);
    source
        .store()
        .address(&ids[..1], "resolved", None, DEFAULT_RETENTION_DAYS)
        .unwrap();
    watched_cluster(&source, &ids[..1]);
    let mut file = fs::read_to_string(source.data().join("findings.jsonl")).unwrap();
    file.push_str("not json\n\n");
    let first_iteration = file.lines().next().unwrap().to_string();
    file.push_str(&first_iteration);
    file.push('\n');
    let target = Fixture::new();
    assert_eq!(target.store().import(&file).unwrap(), (2, 1, 4));
    let dataset = target.store().load().unwrap();
    assert_eq!(dataset.iterations.len(), 2);
    assert!(dataset.clusters.is_empty() && !dataset.iterations[0].findings[0].addressed);
    assert_eq!(target.store().import(&file).unwrap(), (0, 3, 4));
    assert_eq!(target.store().load().unwrap().iterations.len(), 2);
}

// @verifies REQ-0012, REQ-0026, REQ-0028
#[test]
fn fixed_here_survives_import_and_counts_after_retention() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let mut fixed = finding("late-failure");
    fixed["id"] = json!("old.1");
    fixed["fixed_here"] = json!(true);
    let record = json!({
        "id": "old", "ts": "2020-01-01T00:00:00Z", "repo": "demo", "findings": [fixed]
    });
    assert_eq!(store.import(&record.to_string()).unwrap(), (1, 0, 0));
    let dataset = store.load().unwrap();
    let imported = &dataset.iterations[0].findings[0];
    assert!(imported.addressed);
    assert_eq!(imported.outcome.as_deref(), Some("resolved"));
    assert_eq!(imported.addressed_at, "2020-01-01T00:00:00Z");

    let ids = two_iterations(&fixture);
    assert_eq!(
        store.address(&ids[1..2], "dismissed", None, 365).unwrap(),
        1
    );
    let dataset = store.load().unwrap();
    assert_eq!(dataset.iterations[0].findings, []);
    assert_eq!(dataset.tally[0].outcomes["resolved"], 1);
    assert_eq!(dataset.tally[0].kinds["late-failure"].count, 1);
}

// @verifies REQ-0025
#[test]
fn the_environment_variable_chooses_the_directory() {
    let fixture = Fixture::new();
    let repo = fixture.checkout("demo", None);
    let input = format!(
        r#"{{"repo": "{}", "ref": "abc123", "smooth": true}}"#,
        repo.display()
    );
    let submit = |variable: Option<&std::path::Path>, home: &std::path::Path| {
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_agent-feedback-mcp"));
        command
            .arg("submit")
            .env("HOME", home)
            .env_remove("AGENT_FEEDBACK_MCP_HOME")
            .stdin(std::process::Stdio::piped());
        if let Some(variable) = variable {
            command.env("AGENT_FEEDBACK_MCP_HOME", variable);
        }
        let mut child = command.spawn().unwrap();
        std::io::Write::write_all(&mut child.stdin.take().unwrap(), input.as_bytes()).unwrap();
        assert!(child.wait().unwrap().success());
    };
    let (chosen, home) = (
        fixture.dir.path().join("chosen"),
        fixture.dir.path().join("home"),
    );
    submit(Some(&chosen), &home);
    assert!(chosen.join("data/findings.jsonl").exists() && !home.exists());
    submit(Some(std::path::Path::new("")), &home);
    assert!(
        home.join(".agent-feedback-mcp/data/findings.jsonl")
            .exists()
    );
    let again = fixture.dir.path().join("again");
    submit(None, &again);
    assert!(
        again
            .join(".agent-feedback-mcp/data/findings.jsonl")
            .exists()
    );
}

fn address_long_ago(fixture: &Fixture, ids: &[String]) {
    fixture
        .store()
        .append(&json!({"ts": "2020-01-01T00:00:00Z", "addressed": ids, "note": "issue 7"}))
        .unwrap();
}

// @verifies REQ-0028
#[test]
fn address_keeps_a_finding_until_its_retention_period_has_passed() {
    let fixture = Fixture::new();
    let ids = two_iterations(&fixture);
    let store = fixture.store();
    address_long_ago(&fixture, &ids[1..]);
    let path = fixture.data().join("findings.jsonl");
    let before = fs::read_to_string(&path).unwrap();
    let repo = fixture.checkout("another", None);
    submit(&mut fixture.server(""), &repo, &json!({"smooth": true})).unwrap();
    let after = fs::read_to_string(&path).unwrap();
    assert_eq!(after.strip_prefix(&before).unwrap().lines().count(), 1);
    assert_eq!(
        store
            .address(&ids[..1], "resolved", Some("recent"), 365)
            .unwrap(),
        1
    );
    let findings = &store.load().unwrap().iterations;
    let left: Vec<_> = findings.iter().flat_map(|i| &i.findings).collect();
    assert_eq!(left.len(), 1);
    assert!(left[0].addressed && left[0].note == "recent");
    assert_eq!(store.address(&ids[..1], "resolved", None, 0).unwrap(), 1);
}

// @verifies REQ-0028
#[test]
fn address_keeps_a_cluster_with_findings_or_written_within_the_period() {
    let fixture = Fixture::new();
    let ids = two_iterations(&fixture);
    let store = fixture.store();
    let handled = store.create_cluster("handled", "was fixed", None).unwrap();
    store.assign(&handled, &ids[..1]).unwrap();
    store
        .update_cluster(
            &handled,
            ClusterUpdate {
                status: Some("issue".into()),
                ..ClusterUpdate::default()
            },
        )
        .unwrap();
    store
        .append(
            &json!({"ts": "2000-01-01T00:00:00Z", "cluster": "c2", "title": "old",
            "description": "handled long ago", "status": "closed", "threshold": 10}),
        )
        .unwrap();
    store
        .update_cluster(
            "c2",
            ClusterUpdate {
                title: Some("recent".into()),
                ..ClusterUpdate::default()
            },
        )
        .unwrap();
    assert_eq!(
        store
            .address(&ids[..1], "resolved", Some("issue 7"), 365)
            .unwrap(),
        0
    );
    let dataset = store.load().unwrap();
    assert_eq!(dataset.clusters.len(), 2);
    assert_eq!(
        dataset.iterations[0].findings[0].cluster.as_deref(),
        Some(handled.as_str())
    );
    assert_eq!(store.address(&ids[..1], "resolved", None, 0).unwrap(), 1);
    assert_eq!(store.load().unwrap().clusters.len(), 0);
}

// @verifies REQ-0028
#[test]
fn address_removes_an_expired_empty_cluster_even_with_no_expired_findings() {
    let fixture = Fixture::new();
    let ids = two_iterations(&fixture);
    let store = fixture.store();
    store
        .append(&json!({
            "ts": "2020-01-01T00:00:00Z",
            "cluster": "c1",
            "title": "done",
            "description": "was fixed",
            "status": "closed",
            "threshold": 10
        }))
        .unwrap();
    assert_eq!(store.load().unwrap().clusters.len(), 1);
    assert_eq!(store.address(&ids[..1], "resolved", None, 365).unwrap(), 0);
    assert_eq!(store.load().unwrap().clusters, []);
}

fn stored(fixture: &Fixture, id: &str, host: Option<&str>, repo: &str) {
    fixture
        .store()
        .append(&json!({"id": id, "ts": "2026-02-01T10:00:00Z", "host": host, "repo": repo, "ref": "#1",
            "smooth": false, "findings": [{"id": format!("{id}.1"), "kind": "late-failure", "where": "gate",
            "consequence": "rework", "evidence": "e", "change": "c"}]}))
        .unwrap();
}

// @verifies REQ-0034
#[test]
fn a_record_without_a_host_counts_to_the_one_repository_its_name_ends() {
    let fixture = Fixture::new();
    fixture
        .store()
        .append(
            &json!({"id": "old", "ts": "2026-01-01T10:00:00Z", "repo": "subgroup/name", "ref": "#1",
            "smooth": true, "findings": []}),
        )
        .unwrap();
    stored(&fixture, "folder", None, "name");
    let alone = fixture.store().load().unwrap();
    assert_eq!(alone.iterations[0].repo, Identity::new("", "subgroup/name"));
    assert_eq!(alone.iterations[0].name, "subgroup/name");

    stored(
        &fixture,
        "new",
        Some("gitlab.example"),
        "group/subgroup/name",
    );
    let path = fixture.data().join("findings.jsonl");
    let before = fs::read_to_string(&path).unwrap();
    let joined = fixture.store().load().unwrap();
    let nested = Identity::new("gitlab.example", "group/subgroup/name");
    assert_eq!(joined.iterations[0].repo, nested);
    assert_eq!(joined.iterations[2].repo, nested);
    assert_eq!(joined.iterations[0].name, "group/subgroup/name");
    assert_eq!(joined.iterations[1].repo, Identity::new("", "name"));
    assert_eq!(fs::read_to_string(&path).unwrap(), before);

    stored(
        &fixture,
        "mirror",
        Some("github.com"),
        "group/subgroup/name",
    );
    let apart = fixture.store().load().unwrap();
    let names: Vec<&str> = apart.iterations.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "subgroup/name",
            "name",
            "gitlab.example/group/subgroup/name",
            "github.com/group/subgroup/name"
        ]
    );
    assert_eq!(apart.repositories().len(), 4);
}

// @verifies REQ-0034
#[test]
fn the_tally_of_deleted_findings_keeps_the_host() {
    let fixture = Fixture::new();
    stored(
        &fixture,
        "new",
        Some("gitlab.example"),
        "group/subgroup/name",
    );
    let store = fixture.store();
    assert_eq!(
        store
            .address(&["new.1".to_string()], "resolved", None, 0)
            .unwrap(),
        1
    );
    let tally = store.load().unwrap().tally;
    assert_eq!(tally.len(), 1);
    assert_eq!(
        tally[0].repo,
        Identity::new("gitlab.example", "group/subgroup/name")
    );
}
