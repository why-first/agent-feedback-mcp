"""Exercise the real executable on fixture repositories: version, MCP session, evaluation commands, read-only access."""

import hashlib
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path
from typing import IO, cast, final

USAGE_ERROR = 2
DISABLED = 3


def parse_json(text: str) -> object:
    return cast("object", json.loads(text))


def as_object(value: object) -> dict[str, object]:
    if not isinstance(value, dict):
        raise TypeError(f"Expected a JSON object, got {type(value).__name__}")
    return cast("dict[str, object]", value)


def as_list(value: object) -> list[object]:
    if not isinstance(value, list):
        raise TypeError(f"Expected a JSON array, got {type(value).__name__}")
    return cast("list[object]", value)


def target_directory() -> Path:
    result = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--no-deps", "--offline"], capture_output=True, text=True, check=False
    )
    return Path(str(as_object(parse_json(result.stdout))["target_directory"])) if result.returncode == 0 else Path("target")


def tree_digest(root: Path) -> str:
    digest = hashlib.sha256()
    for path in sorted(root.rglob("*")):
        digest.update(str(path.relative_to(root)).encode())
        if path.is_file():
            digest.update(path.read_bytes())
    return digest.hexdigest()


def write(path: Path, text: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    _ = path.write_text(text)


def lines(*text: str) -> str:
    return "".join(f"{line}\n" for line in text)


def checkout(root: Path, name: str) -> Path:
    folder = root / name
    write(folder / ".git/config", f'[remote "origin"]\n\turl = git@github.com:example-org/{name}.git\n')
    write(folder / "README.md", f"# {name}\n")
    return folder


@final
class Session:
    def __init__(self, binary: Path, env: dict[str, str]) -> None:
        self.process: subprocess.Popen[str] = subprocess.Popen(
            [str(binary)], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, env=env, text=True
        )
        if self.process.stdin is None or self.process.stdout is None:
            raise RuntimeError("The server process has no pipes")
        self.stdin: IO[str] = self.process.stdin
        self.stdout: IO[str] = self.process.stdout
        self.number = 0

    def request(self, method: str, params: dict[str, object] | None = None) -> dict[str, object]:
        self.number += 1
        message: dict[str, object] = {"jsonrpc": "2.0", "id": self.number, "method": method, "params": params or {}}
        _ = self.stdin.write(json.dumps(message) + "\n")
        self.stdin.flush()
        answer = as_object(parse_json(self.stdout.readline()))
        assert answer["id"] == self.number and "error" not in answer, answer
        return as_object(answer["result"])

    def submit(self, **arguments: object) -> tuple[bool, str]:
        result = self.request("tools/call", {"name": "submit", "arguments": arguments})
        return bool(result["isError"]), str(as_object(as_list(result["content"])[0])["text"])

    def close(self) -> None:
        self.stdin.close()
        _ = self.process.wait(timeout=10)


def run(binary: Path, env: dict[str, str], *arguments: str) -> str:
    return subprocess.run([str(binary), *arguments], capture_output=True, text=True, env=env, check=True).stdout


def check_kinds_clusters_and_import(binary: Path, env: dict[str, str], root: Path, home: Path) -> None:
    assert "  slow-ci | 1 | 100% | " in run(binary, env, "kinds"), "the kind stays counted after the purge"
    assert run(binary, env, "cluster", "new", "slow ci", "--about", "ci takes long") == "c1\n"
    assert "c1 | watching | 0/10 iterations" in run(binary, env, "clusters"), "clusters"
    clusters = as_list(parse_json(run(binary, env, "clusters", "--json")))
    assert as_object(clusters[0])["id"] == "c1" and as_object(clusters[0])["due"] is False, clusters
    assert as_list(parse_json(run(binary, env, "findings", "--json"))) == [], "no open finding is left"
    kinds = as_object(parse_json(run(binary, env, "kinds", "--json")))
    assert isinstance(kinds["iterations"], int) and "kinds" in kinds, "kinds as JSON"
    collected = home / "data" / "findings.jsonl"
    other = dict(env, AGENT_FEEDBACK_MCP_HOME=str(root / "evaluator"))
    first = "imported 3 iterations, 0 already known, 2 lines ignored\n"
    again = "imported 0 iterations, 3 already known, 2 lines ignored\n"
    assert run(binary, other, "import", str(collected)) == first, "import"
    assert run(binary, other, "import", str(collected)) == again, "import twice"
    assert "iterations: 3, smooth: 2" in run(binary, other, "summary"), "the imported findings are evaluated"


def check_address(binary: Path, env: dict[str, str], home: Path, identifier: str) -> None:
    address = ("address", identifier, "--outcome", "handed-over")
    assert run(binary, env, *address, "--note", "issue 7") == "addressed 1 findings\n"
    assert "  outcome: handed-over\n  note: issue 7\n" in run(binary, env, "findings", "--status", "addressed")
    summary = run(binary, env, "summary")
    assert "findings: 0 open, 1 addressed" in summary and "outcomes: handed-over 1 (100%)" in summary, summary
    config = home / "feedback.yaml"
    write(config, config.read_text().replace("retention_days: 365", "retention_days: 0"))
    assert run(binary, env, *address) == "addressed 1 findings\nremoved 1 addressed findings\n"
    summary = run(binary, env, "summary")
    assert "findings: 0 open, 0 addressed" in summary and "outcomes: handed-over 1 (100%)" in summary, summary


def main() -> None:
    target = os.environ.get("BUILD_TARGET")
    default_binary = target_directory() / (f"{target}/release/agent-feedback-mcp" if target else "release/agent-feedback-mcp")
    binary = (Path(sys.argv[1]) if len(sys.argv) > 1 else default_binary).resolve()
    release_tag = os.environ.get("RELEASE_TAG")
    with tempfile.TemporaryDirectory(prefix="agent-feedback-mcp-smoke-") as temporary:
        root = Path(temporary)
        demo, quiet, home = checkout(root, "demo"), checkout(root, "quiet"), root / "home"
        write(
            home / "feedback.yaml",
            lines(
                "kinds:",
                "  slow-ci: the pipeline took long",
                "retention_days: 365",
                "exceptions:",
                "  - Rust compile time is decided.",
                "repos:",
                "  example-org/quiet:",
                "    enabled: false",
                "  example-org/demo:",
                "    handoff:",
                "      via: file",
            ),
        )
        before = tree_digest(root / "demo"), tree_digest(root / "quiet")
        env = dict(os.environ, AGENT_FEEDBACK_MCP_HOME=str(home))

        version = run(binary, env, "--version").strip()
        if release_tag and version != f"agent-feedback-mcp {release_tag.removeprefix('v')}":
            raise AssertionError("Smoke-tested binary does not match the planned release version")
        print(f"[0] agent-feedback-mcp --version -> {version}")
        assert "agent-feedback-mcp summary" in run(binary, env, "--help")
        assert subprocess.run([str(binary), "unknown"], capture_output=True, env=env, check=False).returncode == USAGE_ERROR
        assert "configuration ok" in run(binary, env, "check") and "kinds: 1 and other" in run(binary, env, "check")
        assert run(binary, env, "summary") == "no feedback collected yet\n"
        assert not (home / "data").exists(), "data was written before any feedback was given"

        session = Session(binary, env)
        initialized = session.request(
            "initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "smoke", "version": "0"}}
        )
        assert as_object(initialized["serverInfo"])["name"] == "agent-feedback"
        assert "- Rust compile time is decided." in str(initialized["instructions"])
        assert session.request("ping") == {}
        tools = [as_object(tool) for tool in as_list(session.request("tools/list")["tools"])]
        assert [tool["name"] for tool in tools] == ["submit"], tools
        assert "- slow-ci: the pipeline took long" in str(tools[0]["description"])
        failed, answer = session.submit(repo=str(demo), ref="abc123", findings=[])
        assert failed and "smooth=true or 1 to 5 findings" in answer, answer
        assert session.submit(repo=str(demo), ref="abc123", smooth=True) == (False, "ok")
        finding = {"kind": "slow-ci", "where": "ci.yml", "consequence": "extra-steps", "evidence": "waited", "change": "cache"}
        assert session.submit(repo=str(demo), ref="def456", findings=[finding], helped=["for_files"]) == (False, "ok")
        assert session.submit(repo=str(quiet), ref="abc123", smooth=True) == (False, "disabled")
        session.close()
        print("[0] MCP handshake, submit, disabled repository")

        guide = run(binary, env, "instructions")
        assert "- Rust compile time is decided." in guide and "- slow-ci: the pipeline took long" in guide, guide
        scripted = {"repo": str(demo), "ref": "ghi789", "smooth": True}
        submitted = subprocess.run(
            [str(binary), "submit"], input=json.dumps(scripted), capture_output=True, text=True, env=env, check=False
        )
        assert (submitted.returncode, submitted.stdout) == (0, "ok\n"), submitted
        scripted["repo"] = str(quiet)
        refused = subprocess.run([str(binary), "submit"], input=json.dumps(scripted), capture_output=True, text=True, env=env, check=False)
        assert (refused.returncode, refused.stdout) == (DISABLED, "disabled\n"), refused
        scripted["repo"] = str(demo)
        scripted["smooth"] = False
        invalid = subprocess.run([str(binary), "submit"], input=json.dumps(scripted), capture_output=True, text=True, env=env, check=False)
        assert invalid.returncode == 1 and "smooth=true or 1 to 5 findings" in invalid.stderr, invalid
        print("[0] submit and instructions without MCP")

        summary = run(binary, env, "summary")
        assert "iterations: 3, smooth: 2 (66%)" in summary and "  ci.yml | 1 | extra-steps | slow-ci" in summary, summary
        assert run(binary, env, "repos").startswith(
            "repository | open findings | unassigned | due clusters | last feedback\n  example-org/demo | 1 | 1 | 0 | "
        ), "repos"
        assert run(binary, env, "summary", "--repo", str(demo / "src")) == summary + "handoff: file\n", "a folder names its repository"
        assert run(binary, env, "summary", "--repo", "Demo") == summary + "handoff: file\n", "a name resolves to its repository"
        assert run(binary, env, "summary", "--since", "2999-01-01") == "no feedback collected yet\n", "since"
        listing = run(binary, env, "findings")
        identifier = listing.split(" | ", 1)[0]
        assert "example-org/demo" in listing and "evidence: waited" in listing, listing
        check_address(binary, env, home, identifier)
        check_kinds_clusters_and_import(binary, env, root, home)
        print("[0] summary, findings, address, kinds, clusters, import")

        assert (tree_digest(root / "demo"), tree_digest(root / "quiet")) == before, "a checkout was changed"
    print("Smoke test passed: version, MCP session, disabled repository, evaluation commands and read-only checkouts.")


if __name__ == "__main__":
    try:
        main()
    except AssertionError as error:
        print(f"FAIL: {error}", file=sys.stderr)
        sys.exit(1)
    except Exception as error:  # A crash is a technical failure, never a FAIL verdict.
        print(f"ERROR: {type(error).__name__}: {error}", file=sys.stderr)
        sys.exit(2)
