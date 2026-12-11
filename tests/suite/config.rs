use std::fmt::Write as _;
use std::fs;

use agent_feedback_mcp::config::{Config, DEFAULT_KINDS, MAX_EXCEPTIONS, MAX_KINDS};

use crate::support::Fixture;

const EXAMPLE: &str = include_str!("../../feedback.example.yaml");

fn error(text: &str) -> String {
    format!("{:#}", Config::parse(text).unwrap_err())
}

// @verifies REQ-0009
#[test]
fn without_a_file_or_with_an_empty_one_the_defaults_apply() {
    let fixture = Fixture::new();
    let missing = Config::load(&fixture.dir.path().join("feedback.yaml")).unwrap();
    assert_eq!(missing, Config::default());
    assert!(missing.enabled && missing.exceptions.is_empty());
    let ids: Vec<&str> = missing.kinds.iter().map(|k| k.id.as_str()).collect();
    assert_eq!(ids.last(), Some(&"other"));
    assert_eq!(ids.len(), DEFAULT_KINDS.len() + 1);
    assert_eq!(Config::parse("").unwrap(), Config::default());
    let path = fixture.dir.path().join("feedback.yaml");
    fs::write(&path, "enabled: false\n").unwrap();
    assert!(!Config::load(&path).unwrap().enabled);
}

// @verifies REQ-0009
#[test]
fn the_example_file_states_the_defaults() {
    assert_eq!(Config::parse(EXAMPLE).unwrap(), Config::default());
}

fn block(key: &str, count: usize, line: impl Fn(usize) -> String) -> String {
    let mut text = format!("{key}:\n");
    for i in 0..count {
        let _ = writeln!(text, "{}", line(i));
    }
    text
}

// @verifies REQ-0010
#[test]
fn limits_keep_the_text_in_every_session_short() {
    let kinds = |count| block("kinds", count, |i| format!("  kind-{i}: hint"));
    assert!(error(&kinds(MAX_KINDS + 1)).contains("at most 12 kinds"));
    assert_eq!(
        Config::parse(&kinds(MAX_KINDS)).unwrap().kinds.len(),
        MAX_KINDS + 1
    );
    let exceptions = block("exceptions", MAX_EXCEPTIONS + 1, |i| {
        format!("  - statement {i}")
    });
    assert!(error(&exceptions).contains("at most 10 exceptions"));
    let long = "x".repeat(161);
    assert!(error(&format!("exceptions:\n  - {long}\n")).contains("1 to 160 characters"));
    assert!(error("exceptions:\n  - ''\n").contains("1 to 160 characters"));
}

// @verifies REQ-0010
#[test]
fn kinds_and_other_settings_must_be_well_formed() {
    assert!(error("kinds:\n  Bad_Id: hint\n").contains("must start with a lowercase letter"));
    assert!(error("kinds:\n  other: hint\n").contains("always exists"));
    assert!(error("kinds:\n  fine:\n").contains("needs a one-line hint"));
    assert!(error("kinds: [a]\n").contains("mapping"));
    assert!(error("enabled: maybe\n").contains("true or false"));
    assert!(error("repos:\n  demo: {}\n").contains("repos.demo.enabled"));
    assert!(error("id: [\n").contains("invalid YAML"));
    let folded = Config::parse("kinds:\n  slow-ci: >-\n    the pipeline\n    took long\n").unwrap();
    assert_eq!(folded.kinds[0].hint, "the pipeline took long");
}

// @verifies REQ-0007
#[test]
fn a_repository_override_beats_the_global_switch_by_owner_and_name_or_name() {
    let config = Config::parse("enabled: true\nrepos:\n  Example-Org/Quiet:\n    enabled: false\n  why-mcp:\n    enabled: false\n").unwrap();
    assert!(!config.is_enabled("example-org/quiet"));
    assert!(!config.is_enabled("why-first/why-mcp"));
    assert!(config.is_enabled("other-org/quiet"));
    assert!(config.is_enabled("loud"));
    let off = Config::parse("enabled: false\nrepos:\n  loud:\n    enabled: true\n").unwrap();
    assert!(off.is_enabled("example-org/loud") && !off.is_enabled("quiet"));
}

// @verifies REQ-0028
#[test]
fn the_retention_period_defaults_to_a_year_and_is_bounded() {
    assert_eq!(Config::parse("").unwrap().retention_days, 365);
    assert_eq!(
        Config::parse("retention_days: 0").unwrap().retention_days,
        0
    );
    assert_eq!(
        Config::parse("retention_days: 36500")
            .unwrap()
            .retention_days,
        36_500
    );
    for bad in [
        "retention_days: -1",
        "retention_days: 36501",
        "retention_days: soon",
    ] {
        assert!(error(bad).contains("retention_days"), "{bad}");
    }
}
