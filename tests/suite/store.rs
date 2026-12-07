use std::fs;

use serde_json::json;

use crate::support::{Fixture, finding, submit};

fn two_iterations(fixture: &Fixture) -> Vec<String> {
    let repo = fixture.checkout("demo", None);
    let mut server = fixture.server("");
    submit(
        &mut server,
        &repo,
        &json!({"findings": [finding("rework"), finding("tool-gap")]}),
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
    let error = store.address(&["nope.1".to_string()], None).unwrap_err();
    assert!(error.to_string().contains("unknown finding id: nope.1"));
    store.address(&[ids[0].clone()], None).unwrap();
    let dataset = store.load().unwrap();
    assert!(dataset.iterations[0].findings[0].addressed);
    assert!(!dataset.iterations[0].findings[1].addressed);
}

// @verifies REQ-0012
#[test]
fn purge_removes_addressed_findings_and_keeps_every_iteration() {
    let fixture = Fixture::new();
    let ids = two_iterations(&fixture);
    let store = fixture.store();
    assert_eq!(store.purge_addressed().unwrap(), 0);
    store.address(&[ids[0].clone()], None).unwrap();
    assert_eq!(store.purge_addressed().unwrap(), 1);
    let dataset = store.load().unwrap();
    assert_eq!(dataset.iterations.len(), 2);
    assert_eq!(dataset.iterations[0].findings.len(), 1);
    assert_eq!(dataset.iterations[0].findings[0].id, ids[1]);
    assert!(!dataset.iterations[0].findings[0].addressed);
    let text = fs::read_to_string(fixture.data().join("findings.jsonl")).unwrap();
    assert!(!text.contains("addressed") && text.lines().count() == 2);
    assert!(!fixture.data().join("findings.jsonl.tmp").exists());
    assert_eq!(Fixture::new().store().purge_addressed().unwrap(), 0);
}

// @verifies REQ-0012
#[test]
fn purge_with_an_argument_deletes_nothing() {
    let fixture = Fixture::new();
    let ids = two_iterations(&fixture);
    fixture.store().address(&ids[..1], None).unwrap();
    let file = fixture.data().join("findings.jsonl");
    let before = fs::read_to_string(&file).unwrap();
    for (argument, code) in [("--help", 0), ("-h", 0), ("--force", 2), ("x", 2)] {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_agent-feedback-mcp"))
            .args(["purge", argument])
            .env("AGENT_FEEDBACK_MCP_HOME", fixture.dir.path())
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(code), "{argument}");
        assert_eq!(fs::read_to_string(&file).unwrap(), before, "{argument}");
    }
}
