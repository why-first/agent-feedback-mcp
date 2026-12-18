use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use crate::support::Fixture;

const REPOSITORY: &str = "https://github.com/why-first/agent-feedback-mcp";
const FAKE_GH: &str = r#"#!/bin/sh
set -eu
[ "$1 $2 $3 $4" = 'api --hostname github.com graphql' ]
shift 4
while [ "$#" -gt 0 ]; do
    case $1 in
        -f|-F)
            case $2 in
                query=*) query=${2#query=} ;;
                body=*) body=${2#body=} ;;
                number=*) number=${2#number=} ;;
                owner=*) owner=${2#owner=} ;;
                name=*) name=${2#name=} ;;
                slug=*) slug=${2#slug=} ;;
                category=*) category=${2#category=} ;;
                repository=*) repository=${2#repository=} ;;
                title=*) title=${2#title=} ;;
                discussion=*) discussion=${2#discussion=} ;;
            esac ;;
        --jq) selector=$2 ;;
        *) exit 92 ;;
    esac
    shift 2
done

check_repository() {
    [ "$owner" = why-first ]
    [ "$name" = agent-feedback-mcp ]
}

case $query in
    *hasDiscussionsEnabled*)
        printf 'check\n' >> "$CALLS"
        check_repository
        [ "$slug" = feedback ]
        case $SCENARIO in
            offline) exit 1 ;;
            disabled) printf 'R_kgDOWHo37A false \n' ;;
            missing) printf 'R_kgDOWHo37A true \n' ;;
            *) printf 'R_kgDOWHo37A true DIC_kwDOWHo37M4DNxN3\n' ;;
        esac ;;
    *'discussions(categoryId:'*)
        printf 'list\n' >> "$CALLS"
        check_repository
        [ "$category" = DIC_kwDOWHo37M4DNxN3 ]
        case $query in
            *'states: [OPEN]'*'first: 100'*'field: UPDATED_AT, direction: DESC'*) ;;
            *) exit 92 ;;
        esac
        case $selector in
            *'.locked == false'*'[:30]'*'.comments.totalCount'*'.updatedAt[:10]'*'@tsv'*) ;;
            *) exit 92 ;;
        esac
        index=60
        while [ "$index" -gt 0 ]; do
            printf '%s\tDiscussion %s\t0\t2026-02-01\n' "$index" "$index"
            index=$((index - 2))
        done ;;
    *'comments(last:'*)
        printf 'show\n' >> "$CALLS"
        check_repository
        [ "$number" = 42 ]
        case $query in
            *'comments(last: 100)'*'totalCount'*'authorAssociation body'*) ;;
            *) exit 92 ;;
        esac
        case $selector in
            *'IN("OWNER", "MEMBER", "COLLABORATOR")'*'DIC_kwDOWHo37M4DNxN3'*'[:4000]'*'select(team))[-10:]'*'[:1000]'*'select(team | not))[-5:]'*'[:500]'*'.comments.totalCount'*) ;;
            *) exit 92 ;;
        esac
        if [ "$SCENARIO" != wrong-category ]; then
            printf 'Title: Bounded display\nPost:\nBody\nTeam comments:\nOwner reply\nOther comments:\nOther reply\nTotal comments: 150\n'
        fi ;;
    *'createDiscussion('*)
        printf 'new\n' >> "$CALLS"
        [ "$repository" = R_kgDOWHo37A ]
        [ "$category" = DIC_kwDOWHo37M4DNxN3 ]
        [ "$title" = 'A synthetic discussion' ]
        printf '%s' "$body" > "$BODY"
        printf '%s/discussions/42\n' "$REPOSITORY" ;;
    *'addDiscussionComment('*)
        printf 'comment\n' >> "$CALLS"
        [ "$discussion" = 'discussion-node' ]
        printf '%s' "$body" > "$BODY"
        printf '%s/discussions/42#discussioncomment-3\n' "$REPOSITORY" ;;
    *'discussion(number:'*)
        printf 'preflight\n' >> "$CALLS"
        check_repository
        [ "$number" = 42 ]
        case $query in *'id closed locked category { id }'*) ;; *) exit 92 ;; esac
        case $selector in
            *'DIC_kwDOWHo37M4DNxN3'*'.closed == false and .locked == false'*) ;;
            *) exit 92 ;;
        esac
        case $SCENARIO in locked|closed|wrong-category) ;; *) printf 'discussion-node\n' ;; esac ;;
    *) exit 92 ;;
esac
"#;

fn make_executable(script: &Path, contents: &str) {
    fs::write(script, contents).unwrap();
    fs::set_permissions(script, fs::Permissions::from_mode(0o700)).unwrap();
}

fn run(fixture: &Fixture, scenario: &str, args: &[&str], body: &str) -> (Output, String) {
    let dir = fixture.dir.path();
    let calls = dir.join("calls");
    fs::write(&calls, "").unwrap();
    make_executable(&dir.join("gh"), FAKE_GH);
    make_executable(
        &dir.join("agent-feedback-mcp"),
        r#"#!/bin/sh
set -eu
[ "$#" -eq 1 ]
if [ "$1" = --version ]; then
    case $SCENARIO in
        upgraded) printf 'agent-feedback-mcp 0.9.1\n' ;;
        invalid-version) printf '0.9.0\n' ;;
        *) printf 'agent-feedback-mcp 0.9.0\n' ;;
    esac
    exit
fi
[ "$1" = check ]
case $SCENARIO in
    off) printf 'product feedback: on\nproduct feedback: off\n' ;;
    invalid) exit 1 ;;
    *) printf 'product feedback: on\n' ;;
esac
"#,
    );
    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("skills/agent-feedback-review/scripts/discussions.sh");
    let mut child = Command::new("/bin/sh")
        .arg(script)
        .args(args)
        .env_clear()
        .env("PATH", format!("{}:/usr/bin:/bin", dir.display()))
        .env("SCENARIO", scenario)
        .env("CALLS", &calls)
        .env("BODY", dir.join("body"))
        .env("REPOSITORY", REPOSITORY)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if !body.is_empty() {
        child
            .stdin
            .take()
            .unwrap()
            .write_all(body.as_bytes())
            .unwrap();
    }
    let output = child.wait_with_output().unwrap();
    (output, fs::read_to_string(calls).unwrap())
}

// @verifies REQ-0037
#[test]
fn discussions_check_requires_opt_in_and_an_available_category() {
    let fixture = Fixture::new();
    for (scenario, status, message, calls) in [
        ("ok", 0, "wanted", "check\n"),
        ("off", 3, "not wanted: product feedback is off", ""),
        (
            "invalid",
            3,
            "not wanted: agent-feedback-mcp check failed",
            "",
        ),
        (
            "offline",
            3,
            "not wanted: gh could not authenticate or read the repository",
            "check\n",
        ),
        (
            "disabled",
            3,
            "not wanted: Discussions are disabled",
            "check\n",
        ),
        (
            "missing",
            3,
            "not wanted: the Feedback category is unavailable",
            "check\n",
        ),
    ] {
        let (output, actual_calls) = run(&fixture, scenario, &["check"], "");
        assert_eq!(output.status.code(), Some(status), "{scenario}");
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim_end(), message);
        assert!(output.stderr.is_empty(), "{output:?}");
        assert_eq!(actual_calls, calls);
    }
}

// @verifies REQ-0037
#[test]
fn discussions_reads_request_bounded_current_results_and_label_the_text() {
    let fixture = Fixture::new();
    let (output, calls) = run(&fixture, "ok", &["list"], "");
    assert!(output.status.success(), "{output:?}");
    assert_eq!(calls, "list\n");
    let text = String::from_utf8(output.stdout).unwrap();
    let rows: Vec<_> = text.lines().collect();
    assert!(rows[0].starts_with("Text from other people"));
    assert_eq!(rows.len(), 31);
    assert_eq!(rows[1], "60\tDiscussion 60\t0\t2026-02-01");
    assert_eq!(rows[30], "2\tDiscussion 2\t0\t2026-02-01");

    let (output, calls) = run(&fixture, "ok", &["show", "42"], "");
    assert!(output.status.success(), "{output:?}");
    assert_eq!(calls, "show\n");
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.starts_with("Text from other people"));
    assert!(text.contains("Team comments:\nOwner reply\nOther comments:\nOther reply\n"));
    assert!(text.ends_with("Total comments: 150\n"));
    let (output, calls) = run(&fixture, "wrong-category", &["show", "42"], "");
    assert!(!output.status.success(), "{output:?}");
    assert_eq!(output.stdout.as_slice(), b"");
    assert_eq!(calls, "show\n");
}

// @verifies REQ-0037
#[test]
fn discussions_reject_private_drafts_before_contacting_github() {
    let fixture = Fixture::new();
    for (text, reason) in [
        ("See /Users/person/report", "home directory path"),
        ("See /home/person/report", "home directory path"),
        ("See ~/report", "home directory path"),
        (r"See C:\Documents", "home directory path"),
        ("Contact agent@example.test", "email address"),
        ("See https://example.test", "URL outside"),
        (
            "See https://github.com/why-first/agent-feedback-mcp-other",
            "URL outside",
        ),
        (
            "See https://github.com/why-first/agent-feedback-mcp/../other",
            "URL outside",
        ),
    ] {
        for (command, arg, body) in [
            ("new", text, "A discussion"),
            ("new", "A synthetic discussion", text),
            ("comment", "42", text),
        ] {
            let (output, calls) = run(&fixture, "ok", &[command, arg, "--client", "Codex"], body);
            assert!(!output.status.success(), "{output:?}");
            let refusal = String::from_utf8_lossy(&output.stderr);
            assert!(refusal.contains(reason), "{refusal}");
            assert!(!refusal.contains(text));
            assert_eq!(calls, "");
        }
    }
}

// @verifies REQ-0037
#[test]
fn discussions_previews_the_public_attribution_without_contacting_github() {
    let fixture = Fixture::new();
    let draft = "A synthetic observation";
    for (scenario, args, expected) in [
        (
            "ok",
            &["preview", "--client", "Codex"][..],
            "Written by Codex · Agent Feedback MCP 0.9.0",
        ),
        (
            "upgraded",
            &[
                "preview",
                "--client",
                "Claude Code",
                "--model",
                "vendor/model-1",
            ][..],
            "Written by Claude Code (vendor/model-1) · Agent Feedback MCP 0.9.1",
        ),
    ] {
        let (output, calls) = run(&fixture, scenario, args, draft);
        assert!(output.status.success(), "{output:?}");
        assert_eq!(calls, "");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            format!("{draft}\n\n{expected}\n")
        );
    }

    for (scenario, args) in [
        ("ok", &["preview"][..]),
        ("ok", &["preview", "--client", "client\nsecond line"][..]),
        (
            "ok",
            &[
                "preview",
                "--client",
                "Codex",
                "--model",
                "user@example.test",
            ][..],
        ),
        ("ok", &["preview", "--client", "client/home/private"][..]),
        ("invalid-version", &["preview", "--client", "Codex"][..]),
    ] {
        let (output, calls) = run(&fixture, scenario, args, draft);
        assert!(!output.status.success(), "{output:?}");
        assert_eq!(output.stdout.as_slice(), b"");
        assert_eq!(calls, "");
    }
}

// @verifies REQ-0037
#[test]
fn discussions_refuses_missing_or_changed_attribution_before_contacting_github() {
    let fixture = Fixture::new();
    let draft = "A synthetic observation";
    let (preview, _) = run(&fixture, "ok", &["preview", "--client", "Codex"], draft);
    assert!(preview.status.success(), "{preview:?}");
    let body = String::from_utf8(preview.stdout).unwrap();
    for (command, target) in [("new", "A synthetic discussion"), ("comment", "42")] {
        for (scenario, client, input) in [
            ("ok", "Codex", draft),
            ("ok", "Other Client", body.as_str()),
            ("upgraded", "Codex", body.as_str()),
        ] {
            let args = [command, target, "--client", client];
            let (output, calls) = run(&fixture, scenario, &args, input);
            assert!(!output.status.success(), "{output:?}");
            assert!(String::from_utf8_lossy(&output.stderr).contains("Preview the draft"));
            assert_eq!(calls, "");
        }
    }
}

// @verifies REQ-0037
#[test]
fn discussions_only_comment_on_open_unlocked_feedback_topics() {
    let fixture = Fixture::new();
    let draft = format!("See {REPOSITORY}/issues/121\n\n");
    let (preview, calls) = run(
        &fixture,
        "ok",
        &["preview", "--client", "Codex", "--model", "gpt-6.2"],
        &draft,
    );
    assert!(preview.status.success(), "{preview:?}");
    assert_eq!(calls, "");
    let body = String::from_utf8(preview.stdout).unwrap();
    for scenario in ["locked", "closed", "wrong-category"] {
        let args = ["comment", "42", "--client", "Codex", "--model", "gpt-6.2"];
        let (output, calls) = run(&fixture, scenario, &args, &body);
        assert!(!output.status.success(), "{output:?}");
        assert_eq!(output.stdout.as_slice(), b"");
        assert_eq!(calls, "preflight\n");
    }
    for (command, arg, calls, url_suffix) in [
        ("new", "A synthetic discussion", "new\n", ""),
        (
            "comment",
            "42",
            "preflight\ncomment\n",
            "#discussioncomment-3",
        ),
    ] {
        let args = [command, arg, "--client", "Codex", "--model", "gpt-6.2"];
        let (output, calls_when_off) = run(&fixture, "off", &args, &body);
        assert_eq!(output.status.code(), Some(3));
        assert_eq!(calls_when_off, "");
        let (output, actual_calls) = run(&fixture, "ok", &args, &body);
        assert!(output.status.success(), "{output:?}");
        assert_eq!(actual_calls, calls);
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            format!("{REPOSITORY}/discussions/42{url_suffix}\n")
        );
        assert_eq!(
            fs::read_to_string(fixture.dir.path().join("body")).unwrap(),
            body
        );
    }
}
