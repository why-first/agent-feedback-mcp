use std::io::{self, BufReader};
use std::process::ExitCode;

use agent_feedback_mcp::cli::{self, Filter};
use agent_feedback_mcp::config::{self, Config};
use agent_feedback_mcp::mcp;
use agent_feedback_mcp::store::Store;
use agent_feedback_mcp::tools::Server;
use anyhow::{Result, bail};

const HELP: &str = "agent-feedback-mcp: collects structured friction findings from coding agents

Usage:
  agent-feedback-mcp
      Run the MCP server over standard input and output
  agent-feedback-mcp summary [--repo NAME]
      Count iterations and open findings by place, kind and consequence
  agent-feedback-mcp findings [--repo NAME] [--status open|addressed|all] [--kind KIND] [--where TEXT]
      List findings with their ids (default: open ones)
  agent-feedback-mcp address ID...
      Mark findings as addressed
  agent-feedback-mcp purge
      Delete addressed findings; the iterations stay
  agent-feedback-mcp check
      Validate the configuration
  agent-feedback-mcp --version

The configuration is ~/.agent-feedback-mcp/feedback.yaml (or $AGENT_FEEDBACK_MCP_HOME/feedback.yaml); findings are
stored in the data directory next to it.
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rest = args.get(1..).unwrap_or_default();
    let result = match args.first().map(String::as_str) {
        None | Some("serve") => serve().map(|()| String::new()),
        Some("summary") => {
            Filter::repo_only(rest).and_then(|f| Ok(cli::summary(&Store::new().load()?, &f)))
        }
        Some("findings") => {
            Filter::parse(rest).and_then(|f| Ok(cli::findings(&Store::new().load()?, &f)))
        }
        Some("address") => address(rest),
        Some("purge") => Store::new()
            .purge_addressed()
            .map(|removed| format!("removed {removed} addressed findings\n")),
        Some("check") => Config::load_default().map(|c| cli::check(&c, &config::config_path())),
        Some("--version" | "-V") => Ok(format!(
            "agent-feedback-mcp {}\n",
            env!("CARGO_PKG_VERSION")
        )),
        Some("--help" | "-h") => Ok(HELP.to_string()),
        Some(_) => {
            eprint!("{HELP}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(text) => {
            print!("{text}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error:#}");
            ExitCode::from(1)
        }
    }
}

fn serve() -> Result<()> {
    let mut server = Server::new(Config::load_default()?, Store::new());
    mcp::serve(&mut server, BufReader::new(io::stdin()), io::stdout())?;
    Ok(())
}

fn address(ids: &[String]) -> Result<String> {
    if ids.is_empty() {
        bail!("give at least one finding id");
    }
    Store::new().address(ids)?;
    Ok(format!("addressed {} findings\n", ids.len()))
}
