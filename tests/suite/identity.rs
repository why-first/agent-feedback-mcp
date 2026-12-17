use std::fs;

use agent_feedback_mcp::identity::{self, Identity};

use crate::support::Fixture;

// @verifies REQ-0008
#[test]
fn a_repository_is_named_by_its_origin_or_else_by_its_folder() {
    let fixture = Fixture::new();
    let named = Identity::new("github.com", "why-first/agent-feedback-mcp");
    let with = fixture.checkout(
        "Checkout",
        Some("git@github.com:Why-First/Agent-Feedback-MCP.git"),
    );
    assert_eq!(identity::of(&with), named);
    let inside = with.join("src/deep");
    fs::create_dir_all(&inside).unwrap();
    assert_eq!(identity::of(&inside), named);
    let without = fixture.checkout("Lonely", None);
    assert_eq!(identity::of(&without), Identity::new("", "lonely"));
    let local = fixture.checkout("Local", Some("/srv/git/project.git"));
    assert_eq!(identity::of(&local), Identity::new("", "local"));
    assert_eq!(
        identity::of(&fixture.dir.path().join("missing")),
        Identity::new("", "missing")
    );
}

// @verifies REQ-0008
#[test]
fn nested_groups_and_the_host_tell_repositories_apart() {
    let fixture = Fixture::new();
    let nested = fixture.checkout("nested", Some("git@gitlab.example:Group/Subgroup/Name.git"));
    let other = fixture.checkout(
        "other",
        Some("https://gitlab.example/other/subgroup/name.git"),
    );
    let mirror = fixture.checkout("mirror", Some("https://github.com/group/subgroup/name"));
    assert_eq!(
        identity::of(&nested),
        Identity::new("gitlab.example", "group/subgroup/name")
    );
    assert_eq!(
        identity::of(&nested).qualified(),
        "gitlab.example/group/subgroup/name"
    );
    assert_ne!(identity::of(&nested), identity::of(&other));
    assert_ne!(identity::of(&nested), identity::of(&mirror));
    assert_eq!(identity::of(&nested).path, identity::of(&mirror).path);
}

// @verifies REQ-0008
#[test]
fn without_an_origin_the_only_remote_names_the_repository() {
    let fixture = Fixture::new();
    let url = "https://gitlab.example/group/name.git";
    let only = fixture.checkout_with_remotes("only", &[("upstream", url)]);
    assert_eq!(
        identity::of(&only),
        Identity::new("gitlab.example", "group/name")
    );
    let fork = ("fork", "https://github.com/someone/name.git");
    let both = fixture.checkout_with_remotes("both", &[fork, ("origin", url)]);
    assert_eq!(
        identity::of(&both),
        Identity::new("gitlab.example", "group/name")
    );
    let several = fixture.checkout_with_remotes("several", &[fork, ("upstream", url)]);
    assert_eq!(identity::of(&several), Identity::new("", "several"));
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
    assert_eq!(
        identity::of(&worktree),
        Identity::new("github.com", "example-org/demo")
    );
}
