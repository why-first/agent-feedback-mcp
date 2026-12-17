use std::fmt::Write as _;
use std::fs;

use agent_feedback_mcp::config::{Config, DEFAULT_KINDS, Handoff, MAX_EXCEPTIONS, MAX_KINDS, Via};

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
    assert!(error("repos:\n  demo: {}\n").contains("repos.demo needs enabled or handoff"));
    assert!(error("repos:\n  demo:\n    enabled: maybe\n").contains("repos.demo.enabled"));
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

// @verifies REQ-0031
#[test]
fn the_hand_over_defaults_to_github_and_names_one_of_five_ways() {
    assert_eq!(Config::parse("").unwrap().handoff, Handoff::default());
    assert_eq!(Handoff::default().via, Via::Github);
    for (name, via) in [
        ("github", Via::Github),
        ("gitlab", Via::Gitlab),
        ("file", Via::File),
        ("session", Via::Session),
    ] {
        let config = Config::parse(&format!("handoff:\n  via: {name}\n")).unwrap();
        assert_eq!((config.handoff.via, via.name()), (via, name));
        assert_eq!(config.handoff.instructions, "");
    }
    let custom = Config::parse(
        "handoff:\n  via: custom\n  instructions: |\n    Run the script.\n    Report its output.\n",
    )
    .unwrap();
    assert_eq!(custom.handoff.via, Via::Custom);
    assert_eq!(
        custom.handoff.instructions,
        "Run the script.\nReport its output."
    );
    let addition = Config::parse("handoff:\n  instructions: Add the label feedback.\n").unwrap();
    assert_eq!(addition.handoff.via, Via::Github);
    assert_eq!(addition.handoff.instructions, "Add the label feedback.");
}

// @verifies REQ-0031
#[test]
fn a_repository_hands_over_in_its_own_way_as_a_whole() {
    let config = Config::parse(
        "handoff:\n  via: custom\n  instructions: Call the script.\nrepos:\n  Example-Org/Tooling:\n    handoff:\n      via: gitlab\n  quiet:\n    enabled: false\n",
    )
    .unwrap();
    let own = config.handoff_for("example-org/tooling");
    assert_eq!((own.via, own.instructions.as_str()), (Via::Gitlab, ""));
    assert_eq!(config.handoff_for("other-org/tooling").via, Via::Custom);
    assert_eq!(config.handoff_for("example-org/quiet"), &config.handoff);
    assert!(config.is_enabled("example-org/tooling") && !config.is_enabled("example-org/quiet"));
    let named: Vec<&str> = config.handoff_overrides().map(|(name, _)| name).collect();
    assert_eq!(named, ["Example-Org/Tooling"]);
}

// @verifies REQ-0010
#[test]
fn an_unknown_way_and_a_custom_way_without_instructions_are_rejected() {
    let unknown = error("handoff:\n  via: jira\n");
    assert!(
        unknown.contains(
            "handoff.via must be one of github, gitlab, file, session, custom, not `jira`"
        ),
        "{unknown}"
    );
    assert!(error("handoff:\n  via: 3\n").contains("handoff.via must be one of"));
    assert!(error("handoff: gitlab\n").contains("handoff must be a mapping"));
    assert!(
        error("handoff:\n  instructions: [a]\n").contains("handoff.instructions must be a text")
    );
    for missing in [
        "handoff:\n  via: custom\n",
        "handoff:\n  via: custom\n  instructions: '  '\n",
    ] {
        assert!(error(missing).contains("handoff.via custom needs handoff.instructions"));
    }
    let repository = error("repos:\n  demo:\n    handoff:\n      via: custom\n");
    assert!(
        repository.contains("repos.demo.handoff.via custom needs repos.demo.handoff.instructions"),
        "{repository}"
    );
    assert!(
        error("repos:\n  demo:\n    handoff:\n      instructions: Add a label.\n")
            .contains("repos.demo.handoff.via must be one of")
    );
}

// @verifies REQ-0033
#[test]
fn the_entry_that_names_most_of_a_repository_wins() {
    let config = Config::parse(
        "repos:\n  name:\n    enabled: false\n    handoff:\n      via: file\n  GitLab.example/group/subgroup/name:\n    enabled: true\n  subgroup/name:\n    handoff:\n      via: gitlab\n",
    )
    .unwrap();
    assert!(config.is_enabled("gitlab.example/group/subgroup/name"));
    assert!(!config.is_enabled("github.com/group/subgroup/name"));
    assert!(!config.is_enabled("gitlab.example/other/name"));
    assert!(config.is_enabled("gitlab.example/group/rename"));
    assert_eq!(
        config.handoff_for("github.com/group/subgroup/name").via,
        Via::Gitlab
    );
    assert_eq!(config.handoff_for("github.com/other/name").via, Via::File);
}
