use std::fs;

use agent_feedback_mcp::identity;

use crate::support::Fixture;

// @verifies REQ-0008
#[test]
fn a_repository_is_named_by_its_origin_or_else_by_its_folder() {
    let fixture = Fixture::new();
    let with = fixture.checkout(
        "Checkout",
        Some("git@github.com:Why-First/Agent-Feedback-MCP.git"),
    );
    assert_eq!(identity::of(&with), "why-first/agent-feedback-mcp");
    let inside = with.join("src/deep");
    fs::create_dir_all(&inside).unwrap();
    assert_eq!(identity::of(&inside), "why-first/agent-feedback-mcp");
    let without = fixture.checkout("Lonely", None);
    assert_eq!(identity::of(&without), "lonely");
    let local = fixture.checkout("Local", Some("/srv/git/project.git"));
    assert_eq!(identity::of(&local), "local");
    assert_eq!(identity::of(&fixture.dir.path().join("missing")), "missing");
}

// @verifies REQ-0008
#[test]
fn a_linked_worktree_is_named_like_its_main_checkout() {
    let fixture = Fixture::new();
    let main = fixture.checkout("main", Some("https://github.com/example-org/demo"));
    let own = main.join(".git/worktrees/feature");
    fs::create_dir_all(&own).unwrap();
    fs::write(own.join("commondir"), "../..\n").unwrap();
    let worktree = fixture.dir.path().join("feature");
    fs::create_dir_all(&worktree).unwrap();
    fs::write(
        worktree.join(".git"),
        format!("gitdir: {}\n", own.display()),
    )
    .unwrap();
    assert_eq!(identity::of(&worktree), "example-org/demo");
}
