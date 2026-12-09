# Agent Feedback MCP

**This server lets coding agents report friction after each iteration.**

Agent Feedback MCP collects structured feedback from coding agents about their work in a repository: what cost effort, where the cause sits and what to change. Evaluated over many iterations, the findings show which documents, rules, tools and gates cost the most tokens and time.

It is experimental. It is one small executable that never writes to your repositories and sends nothing anywhere.

## What an agent can do with it

| Tool | Use |
|---|---|
| `submit` | Report one finished iteration: either `smooth` when nothing got in the way, or one to five findings. The answer is `ok`, or `disabled` when feedback is off for the repository. |

It is the only tool on purpose: every tool definition costs tokens in every session. A finding is an observed event, not a rating:

| Field | Meaning |
|---|---|
| `kind` | The lever to change, from the list in your configuration (for example `stale-context` or `tool-gap`), or `other`. |
| `where` | The file, tool, rule or command that caused it. This is what findings are counted by. |
| `consequence` | `noticed` (no real effort lost), `extra-steps` (additional reads, calls or retries), `rework` or `blocked`. |
| `evidence` | What happened, concretely. |
| `change` | What to change where, so that it does not happen again. |

Besides, `submit` takes the absolute path of the repository folder (`repo`), a reference to the iteration (`ref`, a commit hash or an issue number) and at most two things that `helped` and should stay as they are. The server adds the time, the client name and the session, and names the repository by the `owner/name` of its origin remote.

The instructions of the server tell the agent to call `submit` once for each finished issue, before it pushes, also when nothing got in the way: a smooth iteration is data too, because it makes the rate of friction computable. When rework or a failing hook causes new friction afterwards, the agent calls it again with the same `ref` and only the new findings; every call is stored as its own iteration. Put the same rule into the instructions of your agents, for example: "Before pushing, call `submit` of the `agent-feedback` server with `repo` and `ref`."

### Without MCP

A scripted workflow, for example a kit that is installed into projects, can ask for feedback without registering the server. `instructions` prints what the server sends to an agent at start, with your kinds and exceptions. `submit` reads the JSON of the tool from standard input, validates and stores it exactly as the tool does, and answers `ok` or `disabled`. The exit code is 0 for `ok`, 3 for `disabled` and 1 when the input is refused, for example for an unknown kind:

```bash
agent-feedback-mcp instructions
echo '{"repo": "/path/to/repo", "ref": "#456", "smooth": true}' | agent-feedback-mcp submit
```

## Install

Agent Feedback MCP is one native executable without dependencies for macOS and Linux (Apple Silicon and Intel, x86-64 and ARM64). There is no Windows build.

1. Download the archive for your platform from the [latest release](https://github.com/why-first/agent-feedback-mcp/releases/latest): `agent-feedback-mcp-vX.Y.Z-aarch64-apple-darwin.tar.gz`, `x86_64-apple-darwin`, `x86_64-unknown-linux-gnu` or `aarch64-unknown-linux-gnu`. Check it against `SHA256SUMS`, unpack it and put `agent-feedback-mcp` where you keep programs, for example `~/.local/bin`.

   ```bash
   tar -xzf agent-feedback-mcp-v0.1.0-aarch64-apple-darwin.tar.gz
   install -m 755 agent-feedback-mcp-v0.1.0-aarch64-apple-darwin/agent-feedback-mcp ~/.local/bin/
   ```

   The macOS executable is not notarized yet. If macOS blocks it, remove the quarantine mark once: `xattr -d com.apple.quarantine ~/.local/bin/agent-feedback-mcp`.

   With [mise](https://mise.jdx.dev) you can install a release and pin its version instead:

   ```bash
   mise use --global github:why-first/agent-feedback-mcp@0.1.0
   ```

   Register the shim `~/.local/share/mise/shims/agent-feedback-mcp` in step 3, so that the registration survives updates.

2. Optionally create your configuration. Without it, the defaults apply. `~/.agent-feedback-mcp` holds everything that belongs to your machine: `feedback.yaml` and the collected `data/`. Set `AGENT_FEEDBACK_MCP_HOME` to a directory to use another place; see [short-lived environments](#short-lived-environments-and-parallel-agents). The archive contains `feedback.example.yaml` to start from, and [this repository](feedback.example.yaml) too.

3. Register the server with your agent. The command is always the path to the executable, without arguments.

To build it yourself instead: `cargo build --release` produces `target/release/agent-feedback-mcp`.

### Claude Code

```bash
claude mcp add --scope user agent-feedback -- ~/.local/bin/agent-feedback-mcp
```

### Codex

In `~/.codex/config.toml`:

```toml
[mcp_servers.agent-feedback]
command = "/home/you/.local/bin/agent-feedback-mcp"
```

### Any other client

Every client that can start a stdio MCP server works: give it the command `agent-feedback-mcp` with its full path and no arguments. The executable writes only protocol messages to standard output.

## Configuration

`feedback.yaml` has four optional parts. [`feedback.example.yaml`](feedback.example.yaml) shows the defaults.

| Key | Use |
|---|---|
| `enabled` | Whether agents are asked for feedback in repositories without an entry under `repos`. Default `true`. |
| `kinds` | The kinds of findings by the lever you would pull: an id and a one-line hint each. `other` always exists. At most 12. |
| `exceptions` | Short statements about topics that are decided or handled elsewhere, for example "In Rust repositories, compile time and the choice of language are decided." At most 10 of up to 160 characters. |
| `repos` | Switch feedback on or off for single repositories, by `owner/name` of the origin remote or by name alone, ignoring case. |

Kinds and exceptions are sent to the agent in every session, which is why they are limited: every entry costs tokens. Exceptions are advice, not a filter. The server tells the agents not to report these topics, and it stores whatever they submit. If a finding on an excepted topic shows up anyway, refine the statement.

A repository with feedback switched off is answered with `disabled`, and the agent stops calling for the rest of the session.

## Evaluating the findings

The findings are one JSON Lines file, `~/.agent-feedback-mcp/data/findings.jsonl`. The executable reads them for you:

```bash
agent-feedback-mcp summary [--repo NAME|PATH] [--since DAY]
agent-feedback-mcp findings [--repo NAME|PATH] [--since DAY] [--status open|addressed|all] [--kind KIND] [--where TEXT] [--cluster ID|none] [--json]
agent-feedback-mcp clusters [--repo NAME|PATH] [--status watching|issue|exception|closed|all] [--json]
agent-feedback-mcp cluster new TITLE --about TEXT [--threshold N]
agent-feedback-mcp cluster set ID [--status S] [--threshold N]
agent-feedback-mcp assign CLUSTER ID...
agent-feedback-mcp kinds [--repo NAME|PATH] [--json]
agent-feedback-mcp import FILE|-
agent-feedback-mcp repos
agent-feedback-mcp address ID... [--note TEXT]
agent-feedback-mcp purge
agent-feedback-mcp check
```

- `summary` shows how many iterations there were and how many were smooth, then ranks the places that caused open findings by count and worst consequence, with their kinds. The top of that list is the first thing to change. It also lists what helped, which should survive a cleanup.
- `findings` lists the findings with their ids, evidence and proposed change, and the note of an addressed one. It shows open ones unless you ask for others.
- `--repo` takes `owner/name`, the bare name, or the absolute path of a folder in the repository. `--since DAY` (`2026-11-29`) limits `summary` and `findings` to iterations from that day on, which shows whether a change held.
- `clusters` lists the clusters, the causes that keep coming back, with the number of distinct iterations behind each against its threshold. A cluster is due when it reaches the threshold (10 by default) or holds an open `blocked` finding. `cluster new` creates a watched cluster, `assign` puts findings into it, which may come from several repositories, and `cluster set` changes its status (`watching`, `issue`, `exception`, `closed`) or threshold. `summary` shows watched clusters in one line.
- `kinds` shows how often each kind was chosen, with the share and the day of last use, purged findings included. It shows whether `other` is overused and which kinds nobody chooses.
- `--json` makes `findings`, `clusters` and `kinds` print one JSON document instead of the text, for scripts and dashboards. The text is for people and skills and may change; the JSON keys are stable, and new keys may be added but none is renamed or removed. `findings` is an array of objects with `id`, `repo`, `ts`, `ref`, `status` (`open` or `addressed`), `kind`, `consequence`, `where`, `evidence`, `change`, `note` (empty if none) and `cluster` (`null` if none). `clusters` is an array with `id`, `status`, `title`, `description`, `threshold`, `iterations`, `worst`, `due` and `repos`. `kinds` is an object with `iterations`, `findings` and `kinds`, whose entries have `kind`, `findings`, `share_percent`, `last_used` (`null` if never chosen) and `configured`. An empty result is `[]`.

  ```bash
  agent-feedback-mcp findings --status all --json | jq -r '.[] | select(.status == "open") | .where' | sort | uniq -c
  ```
- `import` adds the iterations of a findings file, or of standard input for `-`, that are not known yet, and ignores everything else in it. Importing the same file twice adds nothing. See the next section.
- `repos` lists the repositories that have open findings, the most affected first.
- `address` marks findings as addressed after you changed something, with an optional note such as the link to the issue that took them over. They stay visible as a baseline: a new finding for the same place afterwards means the change did not hold.
- `purge` deletes addressed findings, except those of watched clusters, and clusters that are no longer watched. The iterations stay, so the rate of smooth iterations remains correct, and the kinds of the deleted findings stay counted for `kinds`. It takes no arguments; with any argument, `--help` included, it shows the usage and deletes nothing.
- `check` validates the configuration and shows what it holds. Run it after you edit `feedback.yaml`.

## Short-lived environments and parallel agents

Where the findings live is a property of the environment, never of the agent. `AGENT_FEEDBACK_MCP_HOME` names one directory that holds `feedback.yaml` and `data/findings.jsonl`, for the server, for `submit` and for every evaluation command alike. Without it, the folder `.agent-feedback-mcp` in the home directory is used. The agent does not name it and passes nothing extra to `submit`; set the variable for the whole agent session, in the MCP registration or in the environment of the container or job.

- **Parallel agents collect separately.** Give each session its own directory, for example a temporary one per job. Nothing is shared and nothing can collide.
- **Parallel agents collect together.** Point them at the same directory. A submission is one appended line, so concurrent sessions do not corrupt each other.
- **A container or CI job that disappears.** Let the variable point into the job's workspace. The server never sends anything and never writes into a repository, so moving the findings out is a step of your workflow after the agent has finished: copy `$AGENT_FEEDBACK_MCP_HOME/data/findings.jsonl` to a bucket, an artifact store or an address, with the credentials the workflow already has.
- **Back on your machine.** `agent-feedback-mcp import findings.jsonl` (or `... | agent-feedback-mcp import -`) merges such a file into your own findings. Iterations that are already there are skipped by their id, so files may overlap, be concatenated or be imported again.

```bash
# in the job: collect into the workspace, then move the file out after the agent
export AGENT_FEEDBACK_MCP_HOME="$RUNNER_TEMP/agent-feedback"
agent-feedback-mcp submit < submission.json          # or an agent with the MCP server registered
aws s3 cp "$AGENT_FEEDBACK_MCP_HOME/data/findings.jsonl" "s3://bucket/feedback/$JOB_ID.jsonl"

# on your machine
aws s3 cp "s3://bucket/feedback/$JOB_ID.jsonl" - | agent-feedback-mcp import -
```

An iteration is named by the repository's origin remote, so the findings of a job and of your checkout of the same repository belong together.

## The review skill

[`skills/feedback-review`](skills/feedback-review/SKILL.md) evaluates the findings of one repository in a dialog. It clusters them, and for each cluster you decide: a GitHub issue in that repository, an exception, a dismissal, or watching it until it recurs often enough to be due. Watched clusters below their threshold are not discussed again. It also extends the kinds and the exceptions of `feedback.yaml` when the findings call for it. An issue contains only what is in the repository: no paths outside it, no customer names and no secrets, not even the names of environment variables. Copy or link the folder into the skills folder of your agent, for example `~/.claude/skills/`.

## Privacy

Findings contain what agents write about your work, so they stay on your machine: in `~/.agent-feedback-mcp/data`, never in a repository, and nothing is ever sent anywhere. The server opens no network port.

## Development

```bash
mise install && mise run setup    # tools and locked dependencies
mise run format                   # rustfmt, Ruff and shfmt
mise run build                    # the release executable in target/release
```

The Why of this repository is in [`why/`](why/README.md): requirements, decisions and components, checked by the [Why ruleset](https://github.com/christianpflugradt/repository-catalog/blob/main/docs/why.md).

## License

[Apache-2.0](LICENSE)
