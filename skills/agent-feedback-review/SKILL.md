---
name: agent-feedback-review
description: Reviews the findings that coding agents collected with the agent-feedback MCP for one repository, in a dialog. Clusters them, keeps recurring causes as watched clusters with a threshold, turns each cluster into an issue in the owning repository, an exception or a dismissal, and maintains the kinds and exceptions of feedback.yaml. Use when the user asks to review or evaluate agent feedback, or names this skill.
---

# Feedback review

Evaluate the findings, decide per cluster what happens, and leave nothing behind that was not agreed. Nothing outward-facing happens without their explicit yes, cluster by cluster.

You are the one who knows what to do. For every cluster you reach a conclusion and put **one recommendation** to the user, with one reason. They answer yes or no, or name what they want instead; you do not lay out alternatives. Say a doubt only when you have a concrete one ("unclear whether the rule lives in A or B"), never a percentage.

## Rules that always hold

- Clusters may span repositories, because a cause often sits in something they share. Always match against the clusters and unassigned findings of **all** repositories, never only the one you were started in. An issue always goes to exactly one repository, the one that owns the cause (see "Who owns the cause"), and its text never carries evidence that belongs to another one.
- Read and change findings only through the `agent-feedback-mcp` commands. Never edit `findings.jsonl` by hand.
- Change `feedback.yaml` only after showing the diff and getting a yes, then run `agent-feedback-mcp check`.
- Never create or comment on an issue without showing the final text first. Never close an issue.
- **Privacy: nothing personal leaves the machine.** See "What an issue may contain".

## Steps

1. **Preconditions.** `agent-feedback-mcp --version` must work. Otherwise tell the user what is missing and stop; do not install anything. Creating issues also needs the command-line client of the repository's issue tracker, signed in (the commands below use `gh` for GitHub; use the equivalent client for another host). Without one, review and dismiss still work: show the issue text and let the user file it. When the user has findings files that workflows collected elsewhere, merge them first with `agent-feedback-mcp import FILE` (or `-` for standard input); it skips known iterations.
2. **Choose the scope.** Start with the repository of the working folder: `agent-feedback-mcp summary --repo <absolute path of the working folder>` (an absolute folder path names its repository, also inside worktrees and subfolders).
   - With open findings: continue with it. Matching and grouping in steps 4 and 5 still look at all repositories.
   - Without any: run `agent-feedback-mcp repos`, show the list, let the user pick one (name it by the `owner/name` shown), and continue with that repository only. If the list is empty, say there is nothing to review and stop.
   - Issues need a repository with an issue tracker. If the repository's name has no `owner/`, it has no remote: review and dismiss are possible, issues are not; say so.
3. **Overview.** Show `summary --repo REPO` in two or three lines: iterations, smooth rate, the top places and the `clusters:` line (watched, due, closest to due). Do not discuss watched clusters that are not due; name them only when the user asks (`clusters`). Note the `helped (keep as is)` list; no change may remove what is listed there.
4. **Match, then cluster.** Run `clusters --status all` (without `--repo`, so a cluster seen in another repository is matched too, and handled clusters as well), `findings --brief --repo REPO --cluster none`, and `findings --places --cluster none`, the unassigned findings of all repositories grouped by place, to see whether the same cause shows up elsewhere. Sort from these lists; for a place that matters, list its findings (`findings --brief --where TEXT --cluster none`), and read the full evidence (`findings --where TEXT`, with the other filters) only for the groups you present.
   - First assign every unassigned finding that belongs to a known cluster, handled ones included (`assign CLUSTER ID...`), judging by cause, not by spelling. A finding assigned to a cluster whose status is `issue`, `exception` or `closed` is how its `recurrence:` line turns to `returned`. Report it in one line ("3 findings assigned to ...") and take back what the user corrects.
   - When the evidence shows that a watched cluster covers a wider cause, widen its title and description in place with `cluster set ID --title "TITLE" --about "DESCRIPTION"` so future reviews match against the updated cause.
   - **Noise first.** Take the unassigned findings that look like noise: consequence `noticed`, no sibling with the same cause in any repository, not `blocked`. A missing sibling proves nothing when the cause is new: if the file, rule or tool the finding names appeared only days ago (`git log`), it had no chance to recur, so propose watching it (step 5) instead. Show them as one block (the `--brief` lines) and ask once whether to dismiss them all; on a yes, `address ID... --note "dismissed: noise"`. The user may take single ones out. Do not present them one by one.
   - **Learn from earlier dismissals.** `findings --status addressed` shows what was dismissed before, with its note kept for at least `retention_days`. When a group resembles two or more earlier dismissals by kind and cause, recommend an exception for the agents (step 5) instead of dismissing it again: the reports should stop coming, not be sorted away every time.
   - **Blockers go stale.** Before you present a cluster that is due only because of an open `blocked` finding, check that the blocker still stands (the issue or dependency the finding names, the tracker's client, the repository). If it was resolved, recommend a dismissal with the note `dismissed: blocker resolved`.
   - Group the rest by cause, the same place is written in different ways, and rank the groups by count, then by worst consequence (`blocked` > `rework` > `extra-steps` > `noticed`).
   - Present, one at a time, the clusters that are **due** (`due` in the list) and the new groups, most costly first: what happens, how often, in which repositories, the worst consequence, the evidence in your own words, the changes the agents proposed merged into one, then your recommendation (step 5).
5. **Decide per cluster, then recommend one.** Choose by these rules and say which one applied:
   - For a machine or setup cause, follow "Who owns the cause" before applying the issue rules below.
   - A cause that shows in two or more repositories, or whose file or rule sits in something they share, goes to the owner of that shared thing, not to the repositories that observed it.
   - A `blocked` finding is an issue.
   - A cause that was handled before (status `issue` or `exception`, or findings addressed with a note) and comes back means the handling did not hold: its `recurrence:` line says `returned`. Say so and recommend a stronger change, not the same one again. `calm` means unproven, not fixed: say how many more iterations it needs. Only `held` justifies saying that the change worked.
   - A one-off is a dismissal; not a one-off without a solution yet is watched.
   - Among changes, prefer in this order: remove the cause, make the failure message or the check say what to do, document it. Documentation in a file that is loaded in every session (for example `AGENTS.md` or `CLAUDE.md`) comes last, because it grows what every session pays for; a failing check that already says it clearly needs no documentation.
   The possible outcomes are:
   - **Issue**: the cause can be fixed in the repository. Continue with "Create an issue", then `cluster set ID --status issue` (create the cluster first with `cluster new` when it is a new group).
   - **Exception**: the finding is known and accepted, for example a slow compile that is the price of the chosen language. Write one sentence of at most 160 characters in the form the agents read ("Do not suggest ..., decided because ..."), add it to `exceptions` (at most 10), then `address` the findings with a note naming the exception and `cluster set ID --status exception`.
   - **Dismiss**: a one-off, no action. `address` the findings with a note such as `dismissed`; they are purged later and the cause starts at zero if it comes back.
   - **Watch**: not a one-off and no solution yet. `cluster new "TITLE" --about "the cause, the typical place and kind, in one or two sentences"` for a new group, then `assign` its findings. The description is what the next run matches against, so it must be specific. Propose the threshold (10 iterations by default) and let the user change it. A cluster that reached its threshold and stays unresolved is offered the same again with a higher threshold: propose twice the old one (`cluster set ID --threshold N`); the user may name another.
6. **Kinds.** Run `kinds --repo REPO` (without `--repo` for all repositories); it counts purged findings too. Show it when the user asks and when it suggests a change: a large share for `other`, or a configured kind that is `never` used over many iterations.
   - When `other` is large, or three or more findings that use it share a lever (`findings --kind other`), propose a new kind (id, one-line hint) for `feedback.yaml` (at most 12 kinds).
   - Propose removing a kind that was hardly or never used over many iterations; say how many iterations the count covers.
   - A kind names the lever to pull, a consequence the cost. Point out a kind that only restates a consequence.
   - Always validate with `check`.
7. **Repository switch.** When the smooth rate is high (for example above 90% over at least 20 iterations) and few findings are open, offer `repos: OWNER/NAME: enabled: false`.
8. **Close.** Report what was done per cluster. For clusters with status `issue` or `exception`, the `recurrence:` line of `clusters --status all` shows whether the problem came back after the change (`returned`, `calm`, `held`): say so.

## Who owns the cause

The issue goes where the change has to be made, which is not always where the finding was reported. Look it up instead of guessing:

- For a machine or setup cause, use the repository that defines the setup when the user names one. Otherwise, present the cluster to the user without filing an issue.
- If the element named in `where` is part of the reporting repository (for example with `git ls-files` or a text search), that repository owns the cause.
- If it comes from something several repositories share (a shared configuration, a library, a template, a tool), find the repository that holds it, for example through the dependency and configuration files of the reporting repository or, when it is available, the Why MCP with `repo="all"`. That repository owns the cause; the reporting ones are evidence of how often it hurts.
- If you cannot tell, name the two candidates in the recommendation and ask which one.

## Create an issue

1. **Context.** Read the repository's instructions for agents or its contributing guide (for example `AGENTS.md`, `CLAUDE.md` or `CONTRIBUTING.md`), its recent issues for language and shape (`gh issue list --repo OWNER/NAME --state all --limit 10`), and, when the repository has a `why/` folder and the Why MCP is available, the Why MCP (`for_files`, `neighbors`, `search` by the repository name) for the components and requirements the cause touches. Reference those by id.
2. **Duplicates.** Search the open issues for the terms (`gh issue list --repo OWNER/NAME --state open --search "TERMS"`). On a plausible match, propose a comment on it instead of a new issue, and show the comment text.
3. **Draft.** Title: the problem, not the solution. Body: the problem; how often it occurred, how many iterations, the worst consequence; the evidence rewritten as facts about the repository; the proposed change; the affected documents, components and requirements by repository-relative path or id; what would show that it is fixed. Write in the language the repository's issues use, English if unclear.
4. **Privacy check.** Apply "What an issue may contain" to every sentence, then search the draft for `/Users/`, `/home/`, `~/`, drive letters and UNC paths, email addresses and `@` mentions, host names, IP addresses, `://`, upper-case names with underscores, and long random-looking strings. Fix every hit. Tell the user the check was done.
5. **Confirm.** Show the exact title and body. Create only after a yes: `gh issue create --repo OWNER/NAME --title ... --body-file -`.
6. **Hand over.** `agent-feedback-mcp address ID... --note URL` with the issue's URL for every finding of the cluster.

## What an issue may contain

Allowed: everything that is in the repository: its files by repository-relative path, its commands, tasks, requirement ids, documents and wording. Describe the problem.

Forbidden, also when an agent wrote it into a finding:

- Paths outside the repository, home directories, user names, host names, machine and tool setup.
- Names of customers, employers or projects that are not this repository.
- Secrets in any form: keys, tokens, passwords, their values, and the **names** of environment variables or key entries that hold them. Say what is missing, not how it is called: "the API key for the review service is not set", never the variable's name or the key's value.
- Email addresses, personal URLs, account names, and log lines or output that contain any of this.

If you cannot tell whether a detail is in the repository, check it (for example with `git ls-files` or a text search). If it is not there, generalize it or leave it out. When in doubt, leave it out and ask the user.
