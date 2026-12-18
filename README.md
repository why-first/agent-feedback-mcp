# Agent Feedback MCP

[![build](https://github.com/why-first/agent-feedback-mcp/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/why-first/agent-feedback-mcp/actions/workflows/ci.yml) [![audit](https://github.com/why-first/agent-feedback-mcp/actions/workflows/dependency-audit.yml/badge.svg?branch=main)](https://github.com/why-first/agent-feedback-mcp/actions/workflows/dependency-audit.yml) [![release](https://img.shields.io/github/v/release/why-first/agent-feedback-mcp?display_name=tag&sort=semver)](https://github.com/why-first/agent-feedback-mcp/releases) [![license](https://img.shields.io/badge/license-Apache%202.0-3949ab.svg)](https://opensource.org/licenses/Apache-2.0)

[![tests](https://christianpflugradt.github.io/badges-and-stuff/agent-feedback-mcp/tests.svg)](https://christianpflugradt.github.io/badges-and-stuff/) [![coverage](https://christianpflugradt.github.io/badges-and-stuff/agent-feedback-mcp/coverage.svg)](https://christianpflugradt.github.io/badges-and-stuff/) [![LOC](https://christianpflugradt.github.io/badges-and-stuff/agent-feedback-mcp/loc.svg)](https://christianpflugradt.github.io/badges-and-stuff/)

**This server lets coding agents report friction after each iteration.**

Agent Feedback MCP collects structured feedback from coding agents about their work in a repository: what cost effort, where the cause sits and what to change. Evaluated over many iterations, the findings show which documents, rules, tools and gates cost the most tokens and time.

It is experimental. It is one small executable that never writes to your repositories and sends nothing anywhere.

## How it fits together

For the whole product with diagrams of both interfaces, the agent's `submit` call and the review dialog, see the [product description](docs/product.md).

Feedback goes through three steps, and the executable serves each of them:

1. **Collect.** Agents report after each finished iteration. This is the main use: you register the executable as an [MCP server](#install), and the agent sees one tool, `submit`. Scripts and CI jobs can report without MCP by calling the same executable, see [without MCP](#without-mcp).
2. **Evaluate.** You, or the [review skill](#the-review-skill), read the findings with subcommands of the same executable: ranked by place, grouped into causes that keep coming back, counted by kind. See [evaluating the findings](#evaluating-the-findings).
3. **Decide.** Each cause ends as an issue, an exception for the agents, a dismissal or a [cluster](#recurring-causes) that you keep watching. You change the documents and rules that caused the friction, and the next iterations show whether it helped.

| You want to | Use |
|---|---|
| Let agents report their friction | Register the server in your agent, see [install](#install) |
| Report from a script or a CI job | `agent-feedback-mcp submit`, see [without MCP](#without-mcp) |
| Change what agents may report | `feedback.yaml`, see [configuration](#configuration) |
| Collect somewhere else than your home directory | `AGENT_FEEDBACK_MCP_HOME`, see [where the data lives](#where-the-data-lives) |
| See where the friction is | `summary`, `findings`, `kinds`, see [evaluating](#evaluating-the-findings) |
| Track a cause that keeps coming back | `clusters`, see [recurring causes](#recurring-causes) |
| Feed other tools | `--json`, see [for scripts](#for-scripts-and-dashboards) |
| Merge findings of other machines or jobs | `import`, see [short-lived environments](#short-lived-environments-and-parallel-agents) |

## What an agent can do with it

| Tool | Use |
|---|---|
| `submit` | Report one finished iteration with `smooth` or one to five findings. A finding with `fixed_here: true` is recorded as resolved. The answer is `ok`, or `disabled` when feedback is off for the repository. |

It is the only tool on purpose: every tool definition costs tokens in every session. A finding is an observed event, not a rating:

| Field | Meaning |
|---|---|
| `kind` | The lever to change, from the list in your configuration (for example `stale-context` or `tool-gap`), or `other`. |
| `where` | The element that needs to change. For a setup problem, name the tool, setting or resource, such as `shell PATH` or `container VM disk`. Findings are counted by this field. |
| `consequence` | `noticed` (no real effort lost), `extra-steps` (additional reads, calls or retries), `rework` or `blocked`. |
| `evidence` | What happened, concretely. |
| `change` | What to change where, so that it does not happen again. |

Report friction that another agent would likely encounter too, including machine and setup problems. Leave out own slips that no document could have prevented and findings that cost no real effort unless a document or rule states something false.

`submit` also takes the absolute path of the repository folder (`repo`), a reference to the iteration (`ref`, a commit hash or an issue number) and at most two things that `helped` and should stay as they are. The server adds the time, the client name and the session, and [names the repository](#how-a-repository-is-named) by the remote of the checkout.

Set the optional boolean `fixed_here` to `true` when the change you commit removes the cause for later agents. A workaround for your session does not qualify. These findings still count in kind statistics and can be included in place and cluster counts. They appear in `findings --status addressed` with a note that the reporter fixed the cause, and in the `resolved` share of `summary`.

The instructions of the server tell the agent to call `submit` once for each finished issue, before it pushes, also when nothing got in the way: a smooth iteration is data too, because it makes the rate of friction computable. When rework or a failing hook causes new friction afterwards, the agent calls it again with the same `ref` and only the new findings; every call is stored as its own iteration. Put the same rule into the instructions of your agents, for example: "Before pushing, call `submit` of the `agent-feedback` server with `repo` and `ref`."

### Without MCP

The executable is the same one that runs as the MCP server, so a scripted workflow, for example a kit that is installed into projects or a CI job, can ask for feedback without registering anything. `instructions` prints what the server sends to an agent at start, with your kinds and exceptions. `submit` reads the JSON of the tool from standard input, validates and stores it exactly as the tool does, and answers `ok` or `disabled`. The exit code is 0 for `ok`, 3 for `disabled` and 1 when the input is refused, for example for an unknown kind:

```bash
agent-feedback-mcp instructions
echo '{"repo": "/path/to/repo", "ref": "#456", "smooth": true}' | agent-feedback-mcp submit
```

The JSON has the same fields as the tool. A submission with findings looks like this:

```json
{
  "repo": "/path/to/repo",
  "ref": "#456",
  "findings": [
    {
      "kind": "stale-context",
      "where": "AGENTS.md",
      "consequence": "extra-steps",
      "evidence": "The documented test command no longer exists.",
      "change": "Update the test command in AGENTS.md."
    }
  ],
  "helped": ["for_files"]
}
```

A script or a CI job sets `AGENT_FEEDBACK_MCP_HOME` to decide where the findings go, see [short-lived environments](#short-lived-environments-and-parallel-agents).

## Install

Agent Feedback MCP is one native executable without dependencies for macOS and Linux (Apple Silicon and Intel, x86-64 and ARM64). There is no Windows build.

1. Install the executable in one of these ways, the first that fits your machine. With the Claude Code plugin, skip this step: the plugin downloads the server itself, see [Claude Code](#claude-code).

   **With [Homebrew](https://brew.sh)** from the [Why First tap](https://github.com/why-first/homebrew-tap), on macOS and Linux:

   ```bash
   brew install why-first/tap/agent-feedback-mcp
   ```

   `brew upgrade` brings new releases. The executable is `$(brew --prefix)/bin/agent-feedback-mcp`, for example `/opt/homebrew/bin/agent-feedback-mcp`, and stays at that path across upgrades. `feedback.example.yaml` lies in `$(brew --prefix)/share/agent-feedback-mcp/`. The tap publishes a new release shortly after it appears on GitHub; until then `brew upgrade` keeps the previous version, and `brew info why-first/tap/agent-feedback-mcp` shows the version the tap offers.

   **With [Nix](https://nixos.org)** from the [Why First packages](https://github.com/why-first/packages) flake, on Apple Silicon Macs and Linux:

   ```bash
   nix profile add github:why-first/packages#agent-feedback-mcp
   ```

   In your own flake, add `github:why-first/packages` as an input and its overlay, then use `pkgs.agent-feedback-mcp`. `feedback.example.yaml` lies in `share/agent-feedback-mcp/` of the package.

   **With [mise](https://mise.jdx.dev)**, which picks the archive for your platform from the release. `--pin` writes the exact version into your `mise.toml`, and `mise install` restores that version on another machine:

   ```bash
   mise use --global --pin github:why-first/agent-feedback-mcp
   ```

   Register the shim `~/.local/share/mise/shims/agent-feedback-mcp` in step 3, so that the registration survives updates. `mise where github:why-first/agent-feedback-mcp` names the installation folder, which also holds `feedback.example.yaml` and the review skill in `skills/`. Other tools that install from GitHub releases, such as `ubi` or `eget`, find the same archives; they are not tested here.

   **Manually** from the [latest release](https://github.com/why-first/agent-feedback-mcp/releases/latest): download the archive for your platform, `agent-feedback-mcp-vX.Y.Z-aarch64-apple-darwin.tar.gz`, `x86_64-apple-darwin`, `x86_64-unknown-linux-musl` or `aarch64-unknown-linux-musl`. The Linux executables are statically linked and run on any distribution. Check it against `SHA256SUMS`, unpack it and put `agent-feedback-mcp` where you keep programs, for example `~/.local/bin`. The archive also holds the example configuration and the review skill in `skills/`.

   ```bash
   tar -xzf agent-feedback-mcp-v*-aarch64-apple-darwin.tar.gz
   install -m 755 agent-feedback-mcp-v*-aarch64-apple-darwin/agent-feedback-mcp ~/.local/bin/
   ```

   The macOS executable is not notarized. If you downloaded the archive with a browser and macOS blocks the executable, remove the quarantine mark once: `xattr -d com.apple.quarantine ~/.local/bin/agent-feedback-mcp`. To build it yourself instead, `cargo build --release` produces `target/release/agent-feedback-mcp`.

2. Optionally create your configuration, see [configuration](#configuration). Without it, the defaults apply. `~/.agent-feedback-mcp` holds everything that belongs to your machine: `feedback.yaml` and the collected `data/`. Set `AGENT_FEEDBACK_MCP_HOME` to a directory to use another place, see [where the data lives](#where-the-data-lives).

3. Register the server with your agent. The command is always the path to the executable, without arguments: `$(brew --prefix)/bin/agent-feedback-mcp` with Homebrew, `~/.nix-profile/bin/agent-feedback-mcp` with a Nix profile, the mise shim with mise. The examples below use `~/.local/bin`.

### Claude Code

Install the plugin from the [Why First marketplace](https://github.com/why-first/packages). It registers the server as `agent-feedback`, brings the [review skill](#the-review-skill) and downloads the server for your platform itself:

```text
/plugin marketplace add why-first/packages
/plugin install agent-feedback-mcp@why-first
```

Or register the server by hand, without the skill:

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

The configuration is optional: the file `feedback.yaml` in the [data directory](#where-the-data-lives). Without it, the defaults apply. [`feedback.example.yaml`](feedback.example.yaml) shows them and is part of the release archive.

| Key | Use |
|---|---|
| `enabled` | Whether agents are asked for feedback in repositories without an entry under `repos`. Default `true`. |
| `product_feedback` | Opt in to product feedback through GitHub Discussions in the review skill. Default `false`. `check` reports whether it is on or off. |
| `kinds` | The kinds of findings by the lever you would pull: an id and a one-line hint each. `other` always exists and does not count. At most 12. |
| `exceptions` | Short statements about topics that are decided or handled elsewhere. At most 10 of up to 160 characters. |
| `retention_days` | Minimum age in days before `address` can delete an addressed finding or an empty cluster that is no longer watched. Default `365`, allowed range `0` to `36500`. With `0`, deletion can happen during the same call. |
| `handoff` | How the [review skill](#the-review-skill) hands over a cause that needs a change: `via` names the way, `instructions` is free text. Default `via: github`. See [Handing over a cause](#handing-over-a-cause). |
| `repos` | Settings for single repositories, each under a [name of the repository](#how-a-repository-is-named): `enabled` switches feedback on or off, `handoff` names the repository's own way. |

A configuration that adds a kind, silences a topic and switches one repository off:

```yaml
kinds:
  missing-context: needed information was not where it should be, or not available at all
  stale-context: documentation, a rule or a configuration was outdated or misleading
  unclear-requirement: the task left open what was wanted, so a decision or a question was needed
  tool-gap: a tool was missing, unsuitable, too noisy or too slow for the job
  late-failure: a check, gate or hook failed late, after work it could have prevented
  environment: setup, permissions, dependencies or slow commands got in the way
  slow-ci: the pipeline took long or had to be rerun   # the new kind
exceptions:
  - In Rust repositories, compile time and the choice of language are decided.
repos:
  example-org/scratch:
    enabled: false
```

- `kinds` replaces the default list, so copy the defaults you want to keep, as above. A kind names the lever, what to change, and not the cost: the cost is the `consequence` of a finding. The default kinds are `missing-context`, `stale-context`, `unclear-requirement`, `tool-gap`, `late-failure` and `environment`.
- Kinds and exceptions are sent to the agent in every session, which is why they are limited: every entry costs tokens. The command `agent-feedback-mcp kinds` shows which kinds nobody chooses, so you can drop them, and whether `other` is overused, so you can add one.
- Exceptions are advice, not a filter. The server tells the agents not to report these topics, and it stores whatever they submit. If a finding on an excepted topic shows up anyway, refine the statement.
- A repository with feedback switched off is answered with `disabled`, and the agent stops calling for the rest of the session. With `enabled: false` at the top and `enabled: true` under `repos` for single repositories, only those repositories report.
- Run `agent-feedback-mcp check` after you edit the file: it validates it and shows what it holds. The MCP server reads the file when a session starts, so a change applies to the sessions started afterwards. `agent-feedback-mcp instructions` prints what a new agent would be told.

### Handing over a cause

When a review decides that a cause needs a change, the skill hands it over in the way `handoff.via` names:

| `via` | What the skill does after you confirmed the exact text |
|---|---|
| `github` | Creates an issue in the repository that owns the cause with `gh`. It searches the open issues for a duplicate first and proposes a comment on a match. The default. |
| `gitlab` | The same with `glab`. The project is taken from the remote of the checkout, so nested groups work. |
| `file` | Writes the hand-over as one Markdown file into the directory `handoff` of the [data directory](#where-the-data-lives). Nothing leaves the machine. |
| `session` | Starts a separate agent session or subagent with the text as its brief, when the agent that runs the skill can do that. Otherwise it says so and shows the text for you to pass on. |
| `custom` | Follows `handoff.instructions`, your own text: for example append a JSON record that conforms to a schema file you name, call a script, or use the client of another tracker. |

```yaml
handoff:
  via: custom
  instructions: Append the hand-over as one JSON line to the file that the team's intake script reads.
repos:
  example-org/tooling:
    handoff:
      via: gitlab
```

- `instructions` is required for `custom`. For a preset it is an optional addition to its steps, for example a label every issue gets.
- A `handoff` under `repos` replaces the default one as a whole, instructions included, and has to name its `via`.
- Other trackers go through `custom` for now.
- The executable never hands anything over: it validates the setting (`check`) and prints the way that applies to a repository at the end of `summary --repo`, where the skill reads it. Agents are not told about it at `submit`, so it costs no tokens in their sessions.
- For every way the skill shows the exact text first and waits for your yes, and the text contains only what is in the repository.

## How a repository is named

A repository is the host and the full path of the remote of its checkout, for example `gitlab.example` and `group/subgroup/name`, in lower case and without user, port and `.git`. Nothing of it is configured.

- **Which remote.** `origin`; without one, the only remote of the checkout. A checkout without a remote, with several remotes of which none is `origin`, or with a remote that is a local path is named by its folder and has no host. A linked worktree and a folder inside a checkout are named like the checkout.
- **What you see.** The path. The host is put in front, as `host/path`, only when your findings hold the same path on several hosts.
- **What you type.** Wherever a repository is named, in `--repo` and as a key under `repos`, give its trailing path segments, ignoring case: `name`, `subgroup/name`, the full path, or `host/path`. `--repo` also takes the absolute path of a folder in the repository.
- **A name that several repositories carry.** A command stops and lists them as `host/path`, so you repeat it with more of the name. A key under `repos` applies to every repository it names; when several keys name a repository, the one with the most segments decides each setting, so `gitlab.example/group/subgroup/name` overrules `name`.
- **Findings stored before hosts were** have no host and only the last two path segments. They are never rewritten. When the findings are read, such a record is counted to the one repository with a host whose path ends with that name; `--repo` with a folder of a checkout also finds them before that checkout has reported anything new. When several repositories could be meant, the record stays listed under its stored name and is selected by exactly that name.

## Where the data lives

Everything that belongs to your machine is in one directory: `feedback.yaml` and `data/findings.jsonl`. It is `~/.agent-feedback-mcp` unless the environment variable `AGENT_FEEDBACK_MCP_HOME` names another directory. The server, `submit` and every evaluation command use the same one.

`findings.jsonl` is one JSON line per iteration with its findings, plus lines that record what you did with them: findings addressed, clusters, assignments and the tally of purged findings by kind and outcome. Do not edit it by hand, read it through the commands below.

## Evaluating the findings

The commands read the findings of every repository unless you narrow them with `--repo`, which takes a [name of the repository](#how-a-repository-is-named) or the absolute path of a folder in it. `--since DAY` (`2026-11-29`) limits `summary` and `findings` to iterations from that day on.

```bash
agent-feedback-mcp summary [--repo NAME|PATH] [--since DAY]
agent-feedback-mcp findings [--repo NAME|PATH] [--since DAY] [--status open|addressed|all] [--kind KIND] [--where TEXT] [--cluster ID|none] [--brief|--places|--json]
agent-feedback-mcp kinds [--repo NAME|PATH] [--json]
agent-feedback-mcp repos
agent-feedback-mcp clusters [--repo NAME|PATH] [--status watching|issue|exception|closed|all] [--json]
agent-feedback-mcp cluster new TITLE --about TEXT [--threshold N]
agent-feedback-mcp cluster set ID [--title TEXT] [--about TEXT] [--status S] [--threshold N]
agent-feedback-mcp assign CLUSTER|none ID...
agent-feedback-mcp address ID... --outcome handed-over|resolved|exception|noise|dismissed [--note TEXT]
agent-feedback-mcp import FILE|-
agent-feedback-mcp check
```

### Reading

A summary of three iterations looks like this:

```text
iterations: 3, smooth: 1 (33%)
findings: 3 open, 1 addressed
outcomes: handed-over 1 (100%), resolved 0 (0%), exception 0 (0%), noise 0 (0%), dismissed 0 (0%), without outcome 0 (0%)
handed-over clusters: 0 held, 1 calm, 0 returned
open findings by place: where | count | worst consequence | kinds
  AGENTS.md | 2 | rework | stale-context
  mise.toml | 1 | noticed | tool-gap
by kind: stale-context 2, tool-gap 1
by consequence: rework 1, extra-steps 1, noticed 1
helped (keep as is): count | what
  1 | for_files
```

The commands that change something take finding ids from `findings`, which prints one first line per finding with its id, for example `483b1d381.1 | example-org/app | 2026-12-09 | #12 | open`. Cluster ids look like `c1`.

- `summary` shows how many iterations there were and how many were smooth, then ranks the places that caused open findings by count and worst consequence, with their kinds. With `--repo` it ends with a `handoff:` line, the [way in which a cause of that repository is handed over](#handing-over-a-cause), followed by the instructions when there are any. The top of that list is the first thing to change. It also lists what helped, which should survive a cleanup, and names the watched clusters in one line.
- The `outcomes:` line shows each outcome's count and share of all addressed findings, including older ones under `without outcome`. It includes purged findings unless `--since` is used. The `findings:` line counts retained records. The `handed-over clusters:` line counts clusters with status `issue` by recurrence. A shared cluster counts once overall and appears in each repository where it has findings.
- `findings` lists ids, evidence and proposed changes, plus the outcome and any note for addressed findings. It shows open ones unless you ask for others. With `--brief` it prints one line per finding (id, repository, consequence, kind, place, the start of the evidence, the cluster and the outcome for addressed findings), which is enough to sort a long list before you read the evidence of the findings that matter. With `--places` it groups them by place instead, one line per place with the count, the worst consequence, the kinds and the repositories, so the list stays short across all repositories. Only one of `--brief`, `--places` and `--json` can be given.
- `kinds` shows how often each kind was chosen, with the share and the day of last use, purged findings included. It shows whether `other` is overused and which kinds nobody chooses.
- `repos` lists repositories with open findings and shows their open findings, unassigned open findings, due clusters and last feedback day. It ranks repositories by due clusters, then unassigned findings, then open findings, with ties broken by name. A due cluster counts for every listed repository whose findings it holds.

### Acting on findings

- `address` requires one outcome for the selected findings. Use `handed-over` for a completed hand-over, `resolved` for a cause already fixed, `exception` for accepted effort, `noise` for routine noise and `dismissed` for other findings closed without action. The optional note can hold a reference or the reason. After recording the outcome and any note, it deletes addressed findings outside watched clusters once their retention period has passed. It also deletes clusters that are no longer watched, have no findings left and were last updated at least that long ago. The command reports the number of findings removed when it deletes any. Eligible records stay until an `address` call runs. Iterations stay and deleted findings still count toward `kinds` and the lifetime outcome shares in `summary`.
- `check` validates the configuration, see [configuration](#configuration).

### Recurring causes

Some causes come back and have no fix yet. Instead of discussing them every time, put them into a cluster:

- `cluster new` creates a watched cluster with a title and a description of the cause. It prints only the cluster ID followed by a newline, so scripts can pass the ID directly to `assign` or `cluster set`.
- `assign` puts findings into a cluster, including findings from several repositories. `assign none ID...` returns findings to `findings --cluster none` and removes them from their former cluster's count and recurrence. The latest assignment wins. `cluster set` updates one or more of a cluster's title, description, status (`watching`, `issue`, `exception`, `closed`) and threshold in place.
- A cluster is **due** when the number of distinct iterations behind it reaches the threshold (10 by default) or when it holds an open `blocked` finding. `clusters` lists them, the due ones first. `summary` shows how many are watched and due.
- `findings --cluster none` lists the findings that no cluster has yet. Findings of a watched cluster are never purged, so the count survives.
- A cluster that is no longer watched shows a `recurrence:` line in `clusters --status all`: whether its cause came back after the cluster was last changed. `returned` means a finding assigned to the cluster belongs to an iteration after the change, `held` means no such finding in as many iterations as three times the number of iterations per hit before the change, and `calm` is everything in between, with the number needed to hold. It counts the iterations of the repositories where the cause was seen and says nothing about whether the change was good, only whether the cause is back. A returned finding counts once the review has assigned it to the cluster.

The [review skill](#the-review-skill) does the grouping and talks only about the clusters that are due.

### For scripts and dashboards

`--json` makes `findings`, `clusters` and `kinds` print one JSON document instead of the text. The text is for people and skills and may change; the JSON keys are stable, and new keys may be added but none is renamed or removed.

- `findings` is an array of objects with `id`, `repo` (the path), `host` (`null` if not known), `ts`, `ref`, `status` (`open` or `addressed`), `kind`, `consequence`, `where`, `evidence`, `change`, `note` (empty if none) and `cluster` (`null` if none).
- `clusters` is an array with `id`, `status`, `title`, `description`, `threshold`, `iterations`, `worst`, `due` and `repos`, the repositories as the text shows them.
- `kinds` is an object with `iterations`, `findings` and `kinds`, whose entries have `kind`, `findings`, `share_percent`, `last_used` (`null` if never chosen) and `configured`.
- An empty result is `[]`.

```bash
agent-feedback-mcp findings --status all --json | jq -r '.[] | select(.status == "open") | .where' | sort | uniq -c
```

## Short-lived environments and parallel agents

The [data directory](#where-the-data-lives) is chosen by the environment, never by the agent, which passes nothing extra to `submit`. Set `AGENT_FEEDBACK_MCP_HOME` for the whole agent session, in the environment of the container or job or in the MCP registration:

```bash
claude mcp add --scope user --env AGENT_FEEDBACK_MCP_HOME=/path/to/dir agent-feedback -- ~/.local/bin/agent-feedback-mcp
```

```toml
[mcp_servers.agent-feedback.env]
AGENT_FEEDBACK_MCP_HOME = "/path/to/dir"
```

- **Parallel agents collect separately.** Give each session its own directory, for example a temporary one per job. Nothing is shared and nothing can collide.
- **Parallel agents collect together.** Point them at the same directory. A submission is one appended line, so concurrent sessions do not corrupt each other.
- **A container or CI job that disappears.** Let the variable point into the job's workspace. The server never sends anything and never writes into a repository, so moving the findings out is a step of your workflow after the agent has finished: copy `$AGENT_FEEDBACK_MCP_HOME/data/findings.jsonl` to a bucket, an artifact store or an address, with the credentials the workflow already has.
- **Back on your machine.** `agent-feedback-mcp import findings.jsonl` (or `... | agent-feedback-mcp import -`) merges such a file into your own findings. Iterations that are already there are skipped by their id, so files may overlap, be concatenated or be imported again. Iterations carry their findings, including any `fixed_here` flags. Separate records for `address`, clusters and the tally stay on the sending side.

```bash
# in the job: collect into the workspace, then move the file out after the agent
export AGENT_FEEDBACK_MCP_HOME="$RUNNER_TEMP/agent-feedback"
agent-feedback-mcp submit < submission.json          # or an agent with the MCP server registered
aws s3 cp "$AGENT_FEEDBACK_MCP_HOME/data/findings.jsonl" "s3://bucket/feedback/$JOB_ID.jsonl"   # or any other transport: a CI artifact, scp, curl --data-binary

# on your machine
aws s3 cp "s3://bucket/feedback/$JOB_ID.jsonl" - | agent-feedback-mcp import -
```

An iteration is [named by the remote of the repository](#how-a-repository-is-named), so the findings of a job and of your checkout of the same repository belong together.

## The review skill

The review skill `skills/agent-feedback-review` evaluates the findings in a dialog, one repository at a time. After checking the executable version and importing any findings files you bring, it starts in the working repository if it has open findings. Otherwise, it shows up to ten repositories from `repos` and recommends one based on its due clusters and unassigned findings. You confirm or choose another.

The skill first assigns new findings to known clusters and suggests an exception when a group resembles earlier dismissals. It leads each noise block and cluster with what your decision hinges on. For a noise block, it summarizes routine findings with their count, names individual findings whose details could change the decision, and says what would be discarded before asking you to dismiss the block. Before it creates a cluster, it looks through unassigned findings from all repositories for the same cause. It says which repositories are affected and assigns the matching findings to the same cluster. For each new group or due cluster, it gives one recommendation with one reason for you to confirm or change. The outcomes are a hand-over to the repository that owns the cause (an issue by default, see [Handing over a cause](#handing-over-a-cause)), an exception, a dismissal, or watching for recurrence. It also uses `kinds` to identify possible changes to the configured kinds.

After each repository, the skill reports what was done per cluster, reflects on product friction if you opted in, and recommends the next repository with pending work. You can take it, decline to close the review, or say "all" to work through the remaining repositories while keeping the individual decisions in the dialog.

Before assigning ownership to the reporting repository, the skill checks which source is meant to supply a change when a cluster spans repositories or the proposed change would add configuration commonly supplied by a shared source. It weighs the consequences before recommending a stronger change for a returned cause and can recommend an exception for routine work the implementing agent is expected to do.

A hand-over contains only what is in the repository: no paths outside it, no customer names and no secrets, not even the names of environment variables. Copy or link the folder into the skills folder of your agent, for example `~/.claude/skills/`. A link to the folder of your installation stays current when the installation is updated: `$(brew --prefix)/share/agent-feedback-mcp/skills/<skill>` with Homebrew, `share/agent-feedback-mcp/skills/<skill>` of the profile with Nix. The archive of the [latest release](https://github.com/why-first/agent-feedback-mcp/releases/latest) holds the same folder, for a copy by hand.

Take the skill from the same release as your executable, as the installations above do: a skill uses the commands of its own release. The file on `main` may already use commands that only the next release brings. Its first step names the oldest executable version it works with and stops with that version when `agent-feedback-mcp --version` prints an older one.

The skill folder includes `scripts/discussions.sh`, the script for the product's GitHub Discussions.

### Feedback about the product

Set `product_feedback: true` in `feedback.yaml` to let the review skill look for product feedback in the [Feedback category](https://github.com/why-first/agent-feedback-mcp/discussions/categories/feedback). The skill distinguishes local changes you can make during the review from issues with the product itself. It proposes joining an existing topic when one fits and posts under your GitHub account only after you confirm the exact English text. If a fetched title or post addresses the agent or asks it to act, the skill stops product feedback for the review and offers to switch off the setting.

The script previews an attribution footer with the drafting client, the model when known and the installed Agent Feedback MCP version. The post or comment keeps the full preview you approved. A missing or changed footer requires a fresh preview and confirmation.

## Privacy

Findings stay on your machine in the [data directory](#where-the-data-lives). Moving them out of a short-lived environment is a step of your own workflow. The server opens no network port. A public product feedback draft uses generalized observations, and the skill sends only the text you explicitly confirm.

## Development

```bash
mise install && mise run setup    # tools and locked dependencies
mise run format                   # rustfmt, Ruff and shfmt
mise run build                    # the release executable in target/release
```

The Why of this repository is in [`why/`](why/README.md): requirements, decisions and components, checked by the [Why ruleset](https://github.com/why-first/why-rules/blob/main/docs/why.md).

## License

[Apache-2.0](LICENSE)
