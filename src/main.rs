use std::io::{self, BufReader, Read};
use std::process::ExitCode;

use agent_feedback_mcp::cli::{self, Filter};
use agent_feedback_mcp::config::{self, Config};
use agent_feedback_mcp::mcp;
use agent_feedback_mcp::store::Store;
use agent_feedback_mcp::tools::Server;
use anyhow::{Context, Result};

const HELP: &str = "agent-feedback-mcp: collects structured friction findings from coding agents

Usage:
  agent-feedback-mcp
      Run the MCP server over standard input and output
  agent-feedback-mcp submit
      Store one finished iteration given as the JSON of the MCP tool submit on standard input; answers ok, or
      disabled with exit code 3
  agent-feedback-mcp instructions
      Print the instructions and the description of submit, with the configured kinds and exceptions
  agent-feedback-mcp summary [--repo NAME|PATH] [--since DAY]
      Count iterations and open findings by place, kind and consequence
  agent-feedback-mcp findings [--repo NAME|PATH] [--since DAY] [--status open|addressed|all] [--kind KIND] [--where TEXT] [--cluster ID|none] [--brief|--json]
      List findings with their ids (default: open ones)
  agent-feedback-mcp clusters [--repo NAME|PATH] [--status watching|issue|exception|closed|all] [--json]
      List the clusters of recurring causes with their count against the threshold (default: watching ones)
  agent-feedback-mcp cluster new TITLE --about TEXT [--threshold N]
      Create a watched cluster and print its id; the threshold is the number of iterations at which it is due (10)
  agent-feedback-mcp cluster set ID [--status S] [--threshold N]
      Change the status or the threshold of a cluster
  agent-feedback-mcp assign CLUSTER ID...
      Assign findings to a cluster
  agent-feedback-mcp kinds [--repo NAME|PATH] [--json]
      Count how often each kind was chosen, purged findings included
      With --json, findings, clusters and kinds print one JSON document instead of text
  agent-feedback-mcp import FILE|-
      Add the iterations of a findings file, or of standard input, that are not known yet
  agent-feedback-mcp repos
      List the repositories with open findings
  agent-feedback-mcp address ID... [--note TEXT]
      Mark findings as addressed, with a note such as the link to an issue
  agent-feedback-mcp purge
      Delete findings addressed longer ago than retention_days, except those of watched clusters; the iterations stay, the kinds are tallied. Takes
      no arguments
  agent-feedback-mcp check
      Validate the configuration
  agent-feedback-mcp --version

The configuration is ~/.agent-feedback-mcp/feedback.yaml (or $AGENT_FEEDBACK_MCP_HOME/feedback.yaml); findings are
stored in the data directory next to it, in findings.jsonl.
";

const DISABLED: u8 = 3;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rest = args.get(1..).unwrap_or_default();
    let result = match args.first().map(String::as_str) {
        None | Some("serve") => serve().map(|()| String::new()),
        Some("submit" | "instructions") if !rest.is_empty() => {
            eprint!("{HELP}");
            return ExitCode::from(2);
        }
        Some("submit") => match submit() {
            Ok(answer) if answer == "disabled" => {
                println!("{answer}");
                return ExitCode::from(DISABLED);
            }
            other => other.map(|answer| format!("{answer}\n")),
        },
        Some("instructions") => {
            Config::load_default().and_then(|c| Server::new(c, Store::new()).guide())
        }
        Some("summary") => {
            Filter::for_summary(rest).and_then(|f| Ok(cli::summary(&Store::new().load()?, &f)))
        }
        Some("findings") => {
            let (rest, json) = cli::json_flag(rest);
            let (rest, brief) = cli::brief_flag(&rest);
            Filter::parse(&rest).and_then(|f| {
                if json && brief {
                    anyhow::bail!("--brief and --json cannot be combined");
                }
                let dataset = Store::new().load()?;
                Ok(if json {
                    cli::findings_json(&dataset, &f)
                } else if brief {
                    cli::findings_brief(&dataset, &f)
                } else {
                    cli::findings(&dataset, &f)
                })
            })
        }
        Some("clusters") => {
            let (rest, json) = cli::json_flag(rest);
            cli::cluster_filter(&rest).and_then(|(filter, status)| {
                let dataset = Store::new().load()?;
                Ok(if json {
                    cli::clusters_json(&dataset, &filter, status.as_deref())
                } else {
                    cli::clusters(&dataset, &filter, status.as_deref())
                })
            })
        }
        Some("cluster") => cluster(rest),
        Some("assign") => assign(rest),
        Some("kinds") => {
            let (rest, json) = cli::json_flag(rest);
            Filter::for_repo(&rest).and_then(|f| {
                let (dataset, config) = (Store::new().load()?, Config::load_default()?);
                Ok(if json {
                    cli::kinds_json(&dataset, &config, &f)
                } else {
                    cli::kinds(&dataset, &config, &f)
                })
            })
        }
        Some("repos") => Store::new().load().map(|d| cli::repos(&d)),
        Some("address") => address(rest),
        Some("import") => import(rest),
        Some("purge") if matches!(rest, [flag] if flag == "--help" || flag == "-h") => {
            Ok(HELP.to_string())
        }
        Some("purge") if !rest.is_empty() => {
            eprint!("{HELP}");
            return ExitCode::from(2);
        }
        Some("purge") => Config::load_default().and_then(|config| {
            Store::new()
                .purge_addressed(config.retention_days)
                .map(|removed| format!("removed {removed} addressed findings\n"))
        }),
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

fn submit() -> Result<String> {
    let mut input = String::new();
    io::stdin().read_to_string(&mut input)?;
    let mut server = Server::new(Config::load_default()?, Store::new());
    cli::submit(&mut server, &input)
}

fn address(args: &[String]) -> Result<String> {
    let (ids, note) = cli::address_arguments(args)?;
    Store::new().address(&ids, note.as_deref())?;
    Ok(format!("addressed {} findings\n", ids.len()))
}

fn cluster(args: &[String]) -> Result<String> {
    match args.split_first() {
        Some((verb, rest)) if verb == "new" => {
            let (title, about, threshold) = cli::cluster_new_arguments(rest)?;
            let id = Store::new().create_cluster(&title, &about, threshold)?;
            Ok(format!("created cluster {id}\n"))
        }
        Some((verb, rest)) if verb == "set" => {
            let (id, status, threshold) = cli::cluster_set_arguments(rest)?;
            Store::new().update_cluster(&id, status.as_deref(), threshold)?;
            Ok(format!("updated cluster {id}\n"))
        }
        _ => anyhow::bail!("cluster takes new or set"),
    }
}

fn assign(args: &[String]) -> Result<String> {
    let (cluster, ids) = cli::assign_arguments(args)?;
    Store::new().assign(&cluster, &ids)?;
    Ok(format!("assigned {} findings to {cluster}\n", ids.len()))
}

fn import(args: &[String]) -> Result<String> {
    let source = cli::import_argument(args)?;
    let content = if source == "-" {
        let mut input = String::new();
        io::stdin().read_to_string(&mut input)?;
        input
    } else {
        std::fs::read_to_string(source).with_context(|| format!("cannot read {source}"))?
    };
    Ok(cli::imported(Store::new().import(&content)?))
}
