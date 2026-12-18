use std::fs;
use std::path::Path;

use agent_feedback_mcp::config::Config;
use agent_feedback_mcp::mcp;
use serde_json::{Value, json};

use crate::support::{Fixture, finding, submit};

const DEFAULTS: &str = "";

fn tree(root: &Path) -> Vec<(String, Vec<u8>)> {
    let mut entries = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else {
                entries.push((path.display().to_string(), fs::read(&path).unwrap()));
            }
        }
    }
    entries.sort();
    entries
}

fn lines(fixture: &Fixture) -> Vec<Value> {
    fs::read_to_string(fixture.data().join("findings.jsonl"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

// @verifies REQ-0006
#[test]
fn the_server_offers_one_tool_and_answers_ok() {
    let fixture = Fixture::new();
    let repo = fixture.checkout("demo", None);
    let mut server = fixture.server(DEFAULTS);
    let request = |method: &str| json!({"jsonrpc": "2.0", "id": 1, "method": method});
    let answer = mcp::handle(&mut server, &request("tools/list")).unwrap();
    let tools = answer["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0]["name"], "submit");
    assert_eq!(
        submit(&mut server, &repo, &json!({"smooth": true})).unwrap(),
        "ok"
    );
    assert!(
        mcp::handle(
            &mut server,
            &json!({"jsonrpc": "2.0", "method": "notifications/initialized"})
        )
        .is_none()
    );
    assert_eq!(
        mcp::handle(&mut server, &request("ping")).unwrap()["result"],
        json!({})
    );
    assert_eq!(
        mcp::handle(&mut server, &request("nope")).unwrap()["error"]["code"],
        -32601
    );
}

// @verifies REQ-0003, REQ-0011
#[test]
fn an_iteration_is_stored_with_what_the_server_adds() {
    let fixture = Fixture::new();
    let repo = fixture.checkout("demo", Some("git@github.com:Example-Org/Demo.git"));
    let mut server = fixture.server(DEFAULTS);
    let initialize = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {"protocolVersion": "2025-06-18", "clientInfo": {"name": "codex", "version": "1"}}});
    let _ = mcp::handle(&mut server, &initialize).unwrap();
    submit(
        &mut server,
        &repo,
        &json!({"findings": [finding("stale-context"), finding("other")], "helped": ["for_files named the owner"]}),
    )
    .unwrap();
    submit(&mut server, &repo, &json!({"smooth": true})).unwrap();
    let records = lines(&fixture);
    assert_eq!(records.len(), 2);
    assert_eq!(records[0]["repo"], "example-org/demo");
    assert_eq!(records[0]["host"], "github.com");
    assert_eq!(records[0]["client"], "codex");
    assert_eq!(records[0]["ref"], "abc123");
    assert_eq!(records[0]["smooth"], false);
    assert!(records[0]["ts"].as_str().unwrap().ends_with('Z'));
    let id = records[0]["id"].as_str().unwrap();
    assert_eq!(records[0]["findings"][1]["id"], format!("{id}.2"));
    assert_eq!(records[0]["helped"], json!(["for_files named the owner"]));
    assert_eq!(records[1]["smooth"], true);
    assert_ne!(records[1]["id"], records[0]["id"]);
}

// @verifies REQ-0003
#[test]
fn fixed_here_is_an_optional_boolean_with_guidance() {
    let fixture = Fixture::new();
    let server = fixture.server(DEFAULTS);
    let tools = server.tools().unwrap();
    let item = &tools[0]["inputSchema"]["properties"]["findings"]["items"];
    let field = &item["properties"]["fixed_here"];
    assert_eq!(field["type"], "boolean");
    assert_eq!(field["default"], false);
    assert!(
        !item["required"]
            .as_array()
            .unwrap()
            .contains(&json!("fixed_here"))
    );
    let description = field["description"].as_str().unwrap();
    assert!(description.contains("the change you commit removes the cause for later agents"));
    assert!(description.contains("A workaround for this session does not count"));
    assert!(server.instructions().contains("fixed_here: true"));
    assert!(server.guide().unwrap().contains(description));
}

// @verifies REQ-0003
#[test]
fn an_iteration_is_either_smooth_or_has_one_to_five_complete_findings() {
    let fixture = Fixture::new();
    let repo = fixture.checkout("demo", None);
    let mut server = fixture.server(DEFAULTS);
    let mut fails = |rest: Value| submit(&mut server, &repo, &rest).unwrap_err().to_string();
    assert!(fails(json!({})).contains("smooth=true or 1 to 5 findings"));
    assert!(
        fails(json!({"smooth": true, "findings": [finding("late-failure")]}))
            .contains("without findings")
    );
    let six: Vec<Value> = (0..6).map(|_| finding("late-failure")).collect();
    assert!(fails(json!({"findings": six})).contains("at most 5"));
    let mut incomplete = finding("late-failure");
    incomplete.as_object_mut().unwrap().remove("evidence");
    assert!(fails(json!({"findings": [incomplete]})).contains("evidence is required"));
    let mut vague = finding("late-failure");
    vague["consequence"] = json!("terrible");
    assert!(fails(json!({"findings": [vague]})).contains("unknown consequence"));
    assert!(fails(json!({"smooth": true, "helped": ["a", "b", "c"]})).contains("at most 2"));
    assert!(fails(json!({"smooth": true, "ref": ""})).contains("ref is required"));
    assert!(!fixture.data().join("findings.jsonl").exists());
    let relative = server.call(
        "submit",
        &json!({"repo": "demo", "ref": "x", "smooth": true}),
    );
    assert!(relative.unwrap_err().to_string().contains("absolute path"));
}

// @verifies REQ-0004
#[test]
fn the_kinds_come_from_the_configuration_and_other_always_exists() {
    let fixture = Fixture::new();
    let repo = fixture.checkout("demo", None);
    let mut server = fixture.server("kinds:\n  slow-ci: the pipeline took long\n");
    let tools = server.tools().unwrap();
    let schema = &tools[0]["inputSchema"]["properties"]["findings"]["items"]["properties"]["kind"];
    assert_eq!(schema["enum"], json!(["slow-ci", "other"]));
    let description = tools[0]["description"].as_str().unwrap();
    assert!(description.contains("    - slow-ci: the pipeline took long\n"));
    assert!(description.contains("    - other: "));
    assert!(!description.contains("{KINDS}") && !description.contains("stale-context"));
    submit(
        &mut server,
        &repo,
        &json!({"findings": [finding("slow-ci"), finding("other")]}),
    )
    .unwrap();
    let error = submit(
        &mut server,
        &repo,
        &json!({"findings": [finding("rework")]}),
    )
    .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("unknown kind `rework`; use one of: slow-ci, other")
    );
}

// @verifies REQ-0005
#[test]
fn exceptions_are_told_to_the_agent_and_never_filter_findings() {
    let fixture = Fixture::new();
    let repo = fixture.checkout("demo", None);
    let mut server = fixture.server("exceptions:\n  - Compile time of Rust is decided.\n");
    let initialize = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}});
    let answer = mcp::handle(&mut server, &initialize).unwrap();
    let instructions = answer["result"]["instructions"].as_str().unwrap();
    assert!(instructions.contains("DO NOT REPORT"));
    assert!(instructions.contains("- Compile time of Rust is decided.\n"));
    let mut excepted = finding("environment");
    excepted["evidence"] = json!("Compile time of Rust is decided, yet slow");
    submit(&mut server, &repo, &json!({"findings": [excepted]})).unwrap();
    assert_eq!(lines(&fixture)[0]["findings"].as_array().unwrap().len(), 1);
    let plain = fixture.server(DEFAULTS).instructions();
    assert!(!plain.contains("DO NOT REPORT") && !plain.contains('{'));
}

// @verifies REQ-0007
#[test]
fn a_disabled_repository_is_answered_with_disabled_and_stores_nothing() {
    let fixture = Fixture::new();
    let quiet = fixture.checkout("quiet", Some("https://github.com/example-org/quiet.git"));
    let loud = fixture.checkout("loud", Some("https://github.com/example-org/loud.git"));
    let config = "enabled: true\nrepos:\n  example-org/quiet:\n    enabled: false\n";
    let mut server = fixture.server(config);
    assert_eq!(
        submit(&mut server, &quiet, &json!({"smooth": true})).unwrap(),
        "disabled"
    );
    assert!(!fixture.data().exists());
    assert_eq!(
        submit(&mut server, &loud, &json!({"smooth": true})).unwrap(),
        "ok"
    );

    let mut off = fixture.server("enabled: false\nrepos:\n  loud:\n    enabled: true\n");
    assert_eq!(
        submit(&mut off, &quiet, &json!({"smooth": true})).unwrap(),
        "disabled"
    );
    assert_eq!(
        submit(&mut off, &loud, &json!({"smooth": true})).unwrap(),
        "ok"
    );
}

// @verifies REQ-0001
#[test]
fn the_checkout_is_not_changed_by_a_submission() {
    let fixture = Fixture::new();
    let repo = fixture.checkout("demo", Some("git@github.com:example-org/demo.git"));
    fs::write(repo.join("README.md"), "# Demo\n").unwrap();
    let before = tree(&repo);
    let mut server = fixture.server(DEFAULTS);
    submit(
        &mut server,
        &repo,
        &json!({"findings": [finding("late-failure")]}),
    )
    .unwrap();
    submit(&mut server, &repo, &json!({"smooth": true})).unwrap();
    assert_eq!(tree(&repo), before);
}

// @verifies REQ-0006
#[test]
fn an_iteration_records_the_version_and_a_fingerprint_of_the_kinds_and_exceptions() {
    let fixture = Fixture::new();
    let repo = fixture.checkout("demo", None);
    let setups: Vec<String> = [
        "",
        "retention_days: 30\n",
        "exceptions:\n  - Compile time is decided.\n",
        "kinds:\n  slow-ci: the pipeline took long\n",
    ]
    .iter()
    .map(|config| {
        let mut server = fixture.server(config);
        submit(&mut server, &repo, &json!({"smooth": true})).unwrap();
        lines(&fixture).last().unwrap()["setup"]
            .as_str()
            .unwrap()
            .to_string()
    })
    .collect();
    let records = lines(&fixture);
    assert_eq!(records[0]["version"], env!("CARGO_PKG_VERSION"));
    assert!(setups.iter().all(|setup| setup.len() == 8));
    assert_eq!(
        setups[0], setups[1],
        "the retention period does not shape reports"
    );
    assert_ne!(setups[0], setups[2]);
    assert_ne!(setups[0], setups[3]);
    assert_ne!(setups[2], setups[3]);
}

// @verifies REQ-0030
#[test]
fn the_instructions_say_why_feedback_is_wanted_and_what_is_worth_reporting() {
    let fixture = Fixture::new();
    let plain = fixture.server(DEFAULTS).instructions();
    for part in [
        "WHY: a person reviews what you report",
        "Report friction that another agent would likely encounter too, including machine and setup problems.",
        "For setup problems, name the tool, setting or resource that needs to change in `where`",
        "`shell PATH` or `container VM disk`",
        "Leave out slips of your own that no document could have prevented.",
        "(`noticed`) unless a document or rule states something false",
        "smooth=true is data too",
    ] {
        assert!(plain.contains(part), "{part}");
    }
}

// @verifies REQ-0031
#[test]
fn the_hand_over_is_not_part_of_what_agents_are_told() {
    let fixture = Fixture::new();
    let configured = "handoff:\n  via: custom\n  instructions: Call the intake script.\n";
    let told = |config: &str| {
        let server = fixture.server(config);
        (server.instructions(), server.guide().unwrap())
    };
    assert_eq!(told(configured), told(""));
    assert_eq!(
        Config::parse(configured).unwrap().setup(),
        Config::default().setup()
    );
}
