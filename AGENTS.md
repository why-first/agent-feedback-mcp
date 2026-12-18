# Working on the Agent Feedback MCP

## Why and changes

- `why/` is the source of truth for what the server does and why. Update it in the same change as the code, the tests and the README. The structure follows the [Why specification](https://github.com/why-first/why).
- Tests that need the marker in a fixture assemble it from parts so that they do not cite requirements through their fixtures.
- Write a decision only for a significant choice with a real alternative.
- Changing the tool, its arguments or what it returns updates `src/resources/tools.json`, the instructions in `src/resources/instructions.txt` and the tool table in the README together; the `submit` and `instructions` subcommands follow the same files.
- Changing the tool, the stored format or the steps of the review skill updates the diagrams and tables of `docs/product.md` in the same change.
- Changing the configuration keys or their defaults updates `feedback.example.yaml`, which a test holds equal to the defaults, and the configuration table in the README.

## Hard rules

- The server never writes to a repository and the MCP server opens no network port. Findings are collected only locally: the configuration and the data stay in the directory the environment names with `AGENT_FEEDBACK_MCP_HOME` (by default the user's `~/.agent-feedback-mcp`), never in this repository, and nothing is sent anywhere: moving findings out of a short-lived environment is the workflow's job, and `import` merges them.
- Agents see exactly one tool, `submit`; the `submit` subcommand is the same function for scripts and adds no tool. Everything that evaluates or maintains findings is a subcommand of the executable, not a tool: every tool costs tokens in every session of every agent.
- Exceptions are advice to the agent in the instructions. The server never drops a finding because of its text.
- The dependency set is small on purpose: no async runtime, no MCP SDK, no serde derive, no regular-expression crate.

## Discussions

- An issue that comes from a discussion links it and says whether it covers the discussion in full or in part; the discussion gets a comment that links the issue.
- After the commit that completes such an issue is pushed, comment on the discussion with the commit. Close the discussion only when its issues cover it in full; otherwise it stays open.

## Validation

- Run focused tests with `cargo test --locked <filter>`.
- The format of the summary, the list of findings and every other answer is relied on by skills and the smoke test: keep it, or change it together with them.
