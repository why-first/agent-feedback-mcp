use std::fmt::Write as _;
use std::io::{self, BufReader, Read};
use std::process::ExitCode;

use agent_feedback_mcp::cli::{self, Filter};
use agent_feedback_mcp::config::{self, Config};
use agent_feedback_mcp::mcp;
use agent_feedback_mcp::store::{Store, UNASSIGNED};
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
      Show smooth and outcome shares, handed-over cluster recurrence and open finding counts; with --repo, also
      print how the review hands over a cause of that repository
  agent-feedback-mcp findings [--repo NAME|PATH] [--since DAY] [--status open|addressed|all] [--kind KIND] [--where TEXT] [--cluster ID|none] [--brief|--places|--json]
      List findings with their ids (default: open ones), or with --places their places with counts and repositories
  agent-feedback-mcp clusters [--repo NAME|PATH] [--status watching|issue|exception|closed|all] [--json]
      List the clusters of recurring causes with their count against the threshold (default: watching ones)
  agent-feedback-mcp cluster new TITLE --about TEXT [--threshold N]
      Create a watched cluster and print its id; the threshold is the number of iterations at which it is due (10)
  agent-feedback-mcp cluster set ID [--title TEXT] [--about TEXT] [--status S] [--threshold N]
      Update at least one of the cluster's title, description, status and threshold
  agent-feedback-mcp assign CLUSTER|none ID...
      Assign findings to a cluster or return them to the unassigned findings
  agent-feedback-mcp kinds [--repo NAME|PATH] [--json]
      Count how often each kind was chosen, purged findings included
      With --json, findings, clusters and kinds print one JSON document instead of text
  agent-feedback-mcp import FILE|-
      Add the iterations of a findings file, or of standard input, that are not known yet
  agent-feedback-mcp repos
      List the repositories with open findings
  agent-feedback-mcp address ID... --outcome handed-over|resolved|exception|noise|dismissed [--note TEXT]
      Record the outcome and optional note, then delete expired findings outside watched clusters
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
        Some("summary") => Filter::for_summary(rest).and_then(|f| {
            let dataset = Store::new().load()?;
            let f = f.resolved(&dataset)?;
            let mut out = cli::summary(&dataset, &f);
            if let Some(repo) = f.repository() {
                out.push_str(&cli::handoff(Config::load_default()?.handoff_for(&repo)));
            }
            Ok(out)
        }),
        Some("findings") => {
            let (rest, json) = cli::json_flag(rest);
            let (rest, brief) = cli::brief_flag(&rest);
            let (rest, places) = cli::places_flag(&rest);
            Filter::parse(&rest).and_then(|f| {
                if usize::from(json) + usize::from(brief) + usize::from(places) > 1 {
                    anyhow::bail!("--brief, --places and --json cannot be combined");
                }
                let dataset = Store::new().load()?;
                let f = f.resolved(&dataset)?;
                Ok(if json {
                    cli::findings_json(&dataset, &f)
                } else if places {
                    cli::findings_by_place(&dataset, &f)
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
                let filter = filter.resolved(&dataset)?;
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
                let f = f.resolved(&dataset)?;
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
    let (ids, outcome, note) = cli::address_arguments(args)?;
    let config = Config::load_default()?;
    let removed = Store::new().address(&ids, outcome, note.as_deref(), config.retention_days)?;
    let mut output = format!("addressed {} findings\n", ids.len());
    if removed > 0 {
        writeln!(output, "removed {removed} addressed findings")?;
    }
    Ok(output)
}

fn cluster(args: &[String]) -> Result<String> {
    match args.split_first() {
        Some((verb, rest)) if verb == "new" => {
            let (title, about, threshold) = cli::cluster_new_arguments(rest)?;
            let id = Store::new().create_cluster(&title, &about, threshold)?;
            Ok(format!("{id}\n"))
        }
        Some((verb, rest)) if verb == "set" => {
            let (id, update) = cli::cluster_set_arguments(rest)?;
            Store::new().update_cluster(&id, update)?;
            Ok(format!("updated cluster {id}\n"))
        }
        _ => anyhow::bail!("cluster takes new or set"),
    }
}

fn assign(args: &[String]) -> Result<String> {
    let (cluster, ids) = cli::assign_arguments(args)?;
    Store::new().assign(&cluster, &ids)?;
    if cluster == UNASSIGNED {
        return Ok(format!("unassigned {} findings\n", ids.len()));
    }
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
