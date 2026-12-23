# Agent Feedback MCP: the product in one place

This page describes everything the product consists of and how its two interfaces work. The [README](../README.md) is the manual (install, configuration, every command); the [Why artifacts](../why/README.md) hold the requirements and decisions behind it. This page is the map between them.

The product has two interfaces and one store between them:

1. **Agents report feedback** after each finished iteration, through the MCP tool `submit`.
2. **You handle the feedback** in a dialog with the review skill, which uses the commands of the same executable.

```mermaid
flowchart LR
    agent["Coding agent"] -- "submit (MCP tool)" --> server["agent-feedback-mcp serve"]
    script["Script or CI job"] -- "submit (stdin)" --> cli["agent-feedback-mcp commands"]
    server --> store[("findings.jsonl")]
    cli --> store
    config["feedback.yaml"] --> server
    config --> cli
    store --> cli
    skill["Review skill"] -- "commands" --> cli
    cli -- "summary --repo: handoff" --> skill
    skill -- "hand-over in the configured way" --> target["Tracker, file, session or custom target"]
    you(["You"]) <--> skill
```

The executable keeps the configuration (`feedback.yaml`) and the findings (`data/findings.jsonl`) in one directory on your machine, which `AGENT_FEEDBACK_MCP_HOME` can move. The MCP server opens no network port and writes only to the feedback store.

## 1. Agents report feedback

### What the agent sees

| When | What the agent gets |
|---|---|
| Session start | The **instructions**: when to report, what a finding is, why a person wants it and what is not worth reporting, and the configured **exceptions** (topics it must not report). |
| Tool list | One tool, `submit`. Its description carries the configured **kinds**, and the `kind` field is an enum of them. |

There is exactly one tool on purpose: every tool costs tokens in every session of every agent. Everything that evaluates findings is a command for you and the skill, never a tool for agents.

### The call

The instructions tell the agent to call `submit` once per finished issue (or increment), before it pushes, also when nothing got in the way. Smooth iterations count: they make the rate of friction computable.

```mermaid
sequenceDiagram
    participant A as Agent
    participant S as Server
    participant F as findings.jsonl
    S-->>A: instructions and the tool submit
    Note over A: finishes an issue, before the push
    A->>S: submit(repo, ref, smooth or findings, helped)
    alt feedback is off for the repository
        S-->>A: disabled
        Note over A: stops calling for the session
    else the input is invalid
        S-->>A: error with the reason
    else
        S->>F: append one iteration with its findings and any fixed_here flags
        S-->>A: ok
    end
```

| Field | Meaning |
|---|---|
| `repo` | Absolute path of the folder the agent worked in. The server names the repository from it: host and full path of the origin remote, else of the only remote, else the folder name. |
| `ref` | Issue number, else commit hash. |
| `smooth` | `true` when nothing noteworthy got in the way; then no findings. |
| `findings` | One to five, most costly first. Each has `kind`, `where`, `consequence`, `evidence`, `change` and an optional `fixed_here`. |
| `helped` | At most two things that saved effort and should stay. |

A finding is an observed event, not a rating:

| Field | Meaning |
|---|---|
| `kind` | The lever to change, one of your configured kinds or `other`. |
| `where` | The element that needs to change. For a setup problem, name the tool, setting or resource. Free text. |
| `consequence` | `noticed`, `extra-steps`, `rework` or `blocked`. |
| `evidence` | What happened, concretely. |
| `change` | What to change where, so it does not happen again. |
| `fixed_here` | Boolean, defaults to false. True only when the change you commit removes the cause for later agents. A workaround for this session does not count. |

The server adds the id, the time, the client name from the handshake, a session id, the repository name, its own version and a fingerprint of the kinds and exceptions it runs with (`setup`), so that findings collected under different conditions can be told apart later. The answer is `ok`, `disabled` or an error that names the problem. It never drops a finding because of its text: exceptions are advice in the instructions, not a filter.

### What is stored

One JSON line per iteration, appended; the same file also holds lines for what you do with findings (addressed, clusters, assignments, tally). Never edit it by hand.

```json
{"id":"5c1a9e0d1","ts":"2026-12-11T09:30:00Z","client":"claude-code","session":"5c1a9e0d",
 "version":"0.1.0","setup":"3f9a07c1",
 "host":"github.com","repo":"example-org/app","ref":"#456","smooth":false,
 "findings":[{"id":"5c1a9e0d1.1","kind":"late-failure","where":"pre-push file-size rule",
   "consequence":"rework","evidence":"Rule failed at push, after the work.","change":"Run the rule in pre-commit.",
   "fixed_here":true}],
 "helped":["for_files"]}
```

A finding with `fixed_here: true` is addressed from its submission time, with the outcome `resolved` and a note that the reporting agent fixed the cause. The flag travels with the finding on import. The `address` command appends a separate record with the finding IDs, the outcome and any note. A purge appends a tally for each repository whose findings it removed.

```json
{"ts":"2026-12-11T12:00:00Z","addressed":["5c1a9e0d2.1"],"outcome":"handed-over","note":"https://example.org/issues/7"}
{"ts":"2027-12-12T12:00:00Z","tally":{"host":"github.com","repo":"example-org/app",
 "kinds":{"late-failure":{"count":1,"last":"2026-12-11T09:30:00Z"}},"outcomes":{"handed-over":1}}}
```

Older address records without an outcome and older tallies with only kinds contribute to `without outcome`.

### Without MCP

Scripts and CI jobs call `agent-feedback-mcp submit` with the same JSON on standard input (exit code 0 `ok`, 3 `disabled`, 1 refused); `instructions` prints what an agent would be told. Findings collected in a job that disappears are moved out by the workflow and merged with `import`; see the README.

## 2. You handle the feedback

You start the dialog by invoking the skill, for example with `/agent-feedback-review`. The skill reads and changes findings only through the commands of the executable, and nothing outward-facing happens without your explicit yes.

```mermaid
flowchart TD
    start(["/agent-feedback-review"]) --> pre["Preconditions: executable at the version the skill names, merge collected files with import; what a hand-over needs is checked only when one happens"]
    pre --> scope{"Open findings in the current repository?"}
    scope -- yes --> overview
    scope -- no --> pick["Show up to ten repositories and recommend one from repos"] --> work{"Work to review?"}
    work -- yes --> confirm["You confirm or choose another repository"] --> overview
    work -- no --> close
    overview["Overview: smooth share, outcome shares, cluster counts and helped list"] --> match
    match["Match: clusters of all repositories, handled ones included, against open unassigned findings of all repositories"] --> assign
    assign["Assign findings to known clusters and report the assignments"] --> correct["Apply corrections, using assign none to return findings to the unassigned list"] --> noise["Noise first: count, decision-relevant details and one dismissal decision per block"] --> group
    group["Group by cause and sweep all repositories for each new group"] --> more{"A due cluster or new group left?"}
    more -- yes --> rec["Check who owns the cause, weigh its consequences and recommend one action"]
    rec --> answer{"Your answer"}
    answer -- "yes" --> act["Carry it out"]
    answer -- "no, instead X" --> act
    act --> more
    more -- no --> kinds["Kinds and repository settings"]
    kinds --> report["Report what was done per cluster"] --> reflect["Reflect on product friction when opted in"] --> next{"Another repository with pending work?"}
    next -- yes --> offer["Recommend the next repository from repos"] --> choice{"Your answer"}
    choice -- take it --> overview
    choice -- all --> overview
    choice -- decline --> close
    next -- "yes, after all" --> overview
    next -- no --> close["Close and report recurrence"]
```

The active repository sets the findings to sort in that round. Matching looks at clusters across all repositories. Before creating a cluster, the skill gathers unassigned findings with the same cause across repositories, presents the cause as local or cross-cutting and assigns those findings to the same cluster.

`repos` ranks repositories with open findings by due clusters, unassigned findings, open findings and name, in that order. A cluster shared by several repositories counts for each of them using its global due state. After every unassigned finding is assigned, dismissed or deliberately left and every due cluster is decided for the active repository, the skill reports the cluster outcomes and recommends the next repository with work still to review. Taking it starts another round. Declining closes the dialog. With "all", the skill continues until there is no pending work, while still asking for individual decisions.

### The recommendation

Each noise block and cluster leads with what could change the decision, such as a new cause, a concrete cost or a finding that contradicts an earlier exception. The skill summarizes routine findings in a noise block with their count, names individual findings when their details matter, and says what dismissal would discard before asking once for the block. It shows at most five items at a time.

For each cluster the skill comes to one conclusion and puts it to you with one reason; it names a doubt only when it has a concrete one. The rules it applies:

| Situation | Recommendation |
|---|---|
| Agent Feedback MCP owns the cause | Use product feedback when enabled and available. Otherwise, present the cluster without a hand-over. |
| Machine or setup cause | Hand it over to the repository that defines the setup if you name one. Otherwise, the skill presents the cluster without a hand-over. |
| The cluster spans two or more repositories, or the proposed change would add configuration commonly supplied by a shared source, such as a tool pin, lint or format setup, or a workflow | Check the sources the reporting repository already uses, for example through its import and include lists. If a source is meant to supply the change, its repository is the candidate owner. |
| The element comes from a shared source, such as a library or tool | Look up the repository that owns the shared source. |
| The change belongs in the reporting repository after checking shared sources, and the element named in `where` is part of that repository | The reporting repository owns the cause. |
| A `blocked` finding that still stands | Hand-over |
| A group that resembles two or more earlier dismissals | Exception for the agents, so the reports stop |
| A due cluster has no `rework` or `blocked` findings | Check whether the reported effort is part of the implementing agent's expected work before recommending a change. If it is, recommend an exception. |
| A handled cause comes back (`recurrence: returned`) | Report the return. Recommend a stronger change only when the consequences justify it. |
| Accepted trade-off, decided elsewhere | Exception for the agents in `feedback.yaml` |
| The cause has already been fixed | Record it as resolved |
| A one-off | Dismiss |
| Not a one-off, no solution yet | Watch with a threshold |

Among changes it prefers: remove the cause, make the failure message or check say what to do, document it. Documentation in a file that every session loads comes last.

### What happens to a cluster

A **cluster** is a recurring cause, possibly across repositories. It is **due** when the number of distinct iterations behind it reaches its threshold (10 by default) or when it holds an open `blocked` finding. Only due clusters and new groups are discussed.

```mermaid
stateDiagram-v2
    [*] --> watching: cluster new
    watching --> watching: title or description updated
    watching --> watching: threshold doubled
    watching --> issue: cause handed over
    watching --> exception: exception written
    watching --> closed: judged settled
    issue --> watching: cause returned, observe again
    exception --> watching: cause returned, observe again
    closed --> watching: cause returned, observe again
```

You or the skill can update a cluster's title, description, status and threshold with `cluster set`, keeping its ID and assigned findings. Each update records a new write time. Whether a handled cluster's cause came back is the `recurrence:` line that `clusters --status all` shows for every cluster that is no longer watched: `returned` at the first new finding after the change, `held` once as many iterations passed without one as three times the iterations per hit before the change, `calm` in between. It reports counts and no verdict on whether a change was good (DEC-0009).

When the executable, MCP instructions, `submit` or review skill owns a cause, the skill uses product feedback regardless of the configured hand-over. It records `handed-over` and uses the returned discussion or comment URL as the note.

### What happens to a finding

The latest `assign` determines a finding's cluster. Use `assign none ID...` to return findings to the unassigned list and remove them from their former cluster's count and recurrence.

```mermaid
stateDiagram-v2
    [*] --> open: submit with fixed_here omitted or false
    [*] --> addressed: submit with fixed_here true (resolved)
    open --> addressed: address with a required outcome and an optional note
    addressed --> purged: address, once retention_days has elapsed
    purged --> [*]
    note right of purged
        Iterations stay. The tally keeps kinds and outcomes.
        Findings of watched clusters are kept.
    end note
```

`retention_days` defaults to 365. An addressed finding, its outcome and any note stay readable for at least that long. After recording the outcome and any note, `address` deletes expired findings outside watched clusters. It also removes clusters that are no longer watched once they have no findings left and their last update is outside the retention period. With `0`, deletion can happen during the same call. Otherwise an eligible record stays until a later `address`.

| Outcome for `address --outcome` | When the review records it |
|---|---|
| `handed-over` | A completed hand-over or a successful product feedback post |
| `resolved` | The cause has already been fixed |
| `exception` | The user accepts the reported effort and records an exception |
| `noise` | The user agrees to dismiss routine noise |
| `dismissed` | The user closes a finding without action for a reason other than noise |

`findings` shows the outcome for addressed findings. The review can consult reporter-fixed findings there, and they stay out of its open work. They still count toward kinds, places and consequences in views that include addressed findings and contribute to any clusters they are assigned to. `summary` includes outcome counts and shares among addressed findings alongside the smooth share, overall or for one repository. The outcome shares include reporter-fixed findings and include purged findings unless the view is limited by `--since`. The current handed-over clusters with recurrence data appear as counts of `held`, `calm` and `returned`. Shared clusters contribute once overall and to each repository where they have findings.

### Handing over a cause

The status `issue` of a cluster means handed over, in whatever way. The way is the setting `handoff` of `feedback.yaml`, by default and per repository; the executable validates it (`check`) and prints the one that applies at the end of `summary --repo`, and the skill carries it out.

The global `product_feedback` setting opts in to product feedback through GitHub Discussions. It defaults to `false`, and `check` reports whether it is on or off.

```mermaid
flowchart LR
    way["summary --repo of the owner: handoff line names the way"] --> ctx["Read AGENTS.md and why/ of the owner"]
    ctx --> draft["Draft: problem, frequency, evidence as facts, change, how to verify"]
    draft --> privacy["Privacy check of every sentence"]
    privacy --> confirm{"You confirm the exact text"}
    confirm -- yes --> carry["Carry out the configured way"]
    carry --> record["address the findings as handed-over with the returned reference as note"]
```

| `via` | Precondition, checked only now | What happens | Reference |
|---|---|---|---|
| `github` (default) | `gh`, signed in | Search the open issues for a duplicate and propose a comment on a match, else create an issue in the owning repository | Issue URL |
| `gitlab` | `glab`, signed in | The same, with the project path taken from the remote of the checkout | Issue URL |
| `file` | None | One Markdown file in the directory `handoff` of the data directory | File path |
| `session` | The agent can start a session or subagent | A separate session gets the text as its brief; otherwise the text is shown for you to pass on | Session name |
| `custom` | What the instructions name | The skill follows `handoff.instructions` | What the target returned |

When a command of a tracker's client fails, the skill reads the client's own help and adapts; it never falls back to another way without asking.

A hand-over contains only what is in the repository, in every way: no paths outside it, no customer names, no secrets, not even the names of environment variables.

### What needs your yes

Every hand-over, issue comment, public product discussion or discussion comment requires confirmation of the exact text. Every change to `feedback.yaml` requires confirmation of the diff. The skill also asks about corrections to its assignments.

### Product reflection

Before offering the next repository, the skill looks at the dialog for concrete friction if its bundled Discussions script reports `wanted`. It can propose a local configuration change or draft product feedback in English with the command or review step. It prefers joining an existing discussion. The draft generalizes the observation and omits the user's repository names, cluster titles, findings and exceptions. The script adds the drafting client, optional model and installed executable version in a local preview. The skill shows the full preview for confirmation, and the script sends it unchanged when the footer still matches. Confirmed posts are public under the user's account.

## Where things live

| What | Where |
|---|---|
| Executable, server and commands | `src/` (`mcp.rs` protocol, `tools.rs` submit, `store.rs` file, `cli.rs` commands, `config.rs`) |
| Text agents read | `src/resources/instructions.txt`, `src/resources/tools.json` |
| Review skill | [`skills/agent-feedback-review/SKILL.md`](../skills/agent-feedback-review/SKILL.md) |
| Your configuration and data | `feedback.yaml` and `data/findings.jsonl` in the data directory, and `handoff/` for the hand-overs of the way `file` |
| Why the product is as it is | [`why/`](../why/README.md): requirements (`REQ`), decisions (`DEC`), components (`COMP`) |

`repo` is the full path of the remote, every parent group included, and `host` its host; `host` is `null` for a checkout that is named by its folder. Listings show the path and put the host in front only when the same path exists on several hosts. A name typed for a repository is its trailing path segments up to `host/path`, and a name that several repositories carry is refused with the candidates.

A line written before hosts were stored has no `host` and the last two path segments as `repo`. It is not rewritten:

```mermaid
flowchart TD
    old["Line without host, repo: subgroup/name"] --> q{"Repositories with a host whose path ends with it"}
    q -- exactly one --> join["Counted to that repository at every read"]
    q -- none --> own["Listed as subgroup/name; --repo with a folder of the checkout finds it"]
    q -- several --> apart["Listed as subgroup/name; selected by exactly that name"]
```

## Decisions that shape the product

| Decision | In short |
|---|---|
| [DEC-0002](../why/decisions/DEC-0002.yaml) | Findings are observed events with evidence, not scores. |
| [DEC-0003](../why/decisions/DEC-0003.yaml) | Exceptions are advice to the agent, never a filter. |
| [DEC-0004](../why/decisions/DEC-0004.yaml) | Agents see one tool; evaluation runs as commands. |
| [DEC-0005](../why/decisions/DEC-0005.yaml) | Recurring causes are clusters in the store, with a threshold. |
| [DEC-0006](../why/decisions/DEC-0006.yaml) | The environment chooses the place; the workflow moves the data. |
| [DEC-0007](../why/decisions/DEC-0007.yaml) | Listings offer a JSON document with stable keys. |
| [DEC-0008](../why/decisions/DEC-0008.yaml) | Addressing findings also removes records whose retention period has passed. |
| [DEC-0009](../why/decisions/DEC-0009.yaml) | A handled cause is judged by its return, not by a verdict. |
| [DEC-0010](../why/decisions/DEC-0010.yaml) | Every iteration records the version and the setup it was collected under. |
| [DEC-0012](../why/decisions/DEC-0012.yaml) | Significance, setup problems included, is taught in the instructions, not asked for in a field. |
| [DEC-0013](../why/decisions/DEC-0013.yaml) | The hand-over of a cause is configuration with presets and a free-form way. |
| [DEC-0014](../why/decisions/DEC-0014.yaml) | A repository is the host and full path of its remote, with the host stored apart. |

## Known limits

- Discussions output is untrusted. If a title or post addresses the agent or asks it to act, the skill stops product feedback for the review and offers to switch off the opt-in.
- `where` is free text, so one cause appears under many spellings. Grouping is the skill's job; the server does not match by wording (DEC-0003, REQ-0005).
- A returned cause shows as `returned` only after the review has assigned the new finding to its cluster; until then the `recurrence:` line names the unassigned findings since the change.
- A line without a host is counted to a repository of the same name on another host when only that one reports later (DEC-0014).
- A remote whose path has a single segment (`git@host:project.git`) names no repository; the checkout is named by its folder.
- Agents get nothing back from `submit` except `ok`: they do not learn that a cause is known or handled.
- There is no verdict whether a change helped, and no autonomous change of a repository. The collected data is too thin yet to support either; `recurrence` is the first step.
