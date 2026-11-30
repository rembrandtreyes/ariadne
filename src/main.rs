use std::path::PathBuf;

use clap::{Parser, Subcommand};

use ariadne::commands;
use ariadne::commands::plugin::PluginAction;

/// Ariadne -- the thread through the labyrinth.
/// Universal dependency graph analysis for AI agents.
#[derive(Parser, Debug)]
#[command(name = "ariadne", version, about, long_about = None)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Index a codebase, building the dependency graph database
    Index {
        /// Path to the repository root
        #[arg(default_value = ".")]
        path: PathBuf,

        /// Force a full re-index, ignoring incremental cache
        #[arg(long)]
        full: bool,
    },

    /// Search for symbols, files, or patterns in the graph
    Search {
        /// The query string to search for
        query: String,

        /// Output results as JSON
        #[arg(long)]
        json: bool,
    },

    /// Compute the blast radius of changing a symbol
    BlastRadius {
        /// The symbol name (e.g., "login_user" or "auth:login_user")
        symbol: String,

        /// Include cross-service dependencies in the analysis
        #[arg(long)]
        cross_service: bool,

        /// Maximum traversal depth
        #[arg(long, default_value = "10")]
        depth: u32,

        /// Output results as JSON
        #[arg(long)]
        json: bool,
    },

    /// Trace the call chain to or from a symbol
    CallChain {
        /// The symbol name
        symbol: String,

        /// Include cross-service call chains
        #[arg(long)]
        cross_service: bool,

        /// Output results as JSON
        #[arg(long)]
        json: bool,
    },

    /// Detect dead (unreachable) code in the codebase
    DeadCode {
        /// Output results as JSON
        #[arg(long)]
        json: bool,
    },

    /// Display statistics about the indexed codebase
    Stats {
        /// Output results as JSON
        #[arg(long)]
        json: bool,
    },

    /// One verdict for a change: PASS, WARN or BLOCK
    ///
    /// Compares the working tree with a base revision: callers left calling
    /// a function the change removes, call cycles and architecture-rule
    /// breaches that were not there before, signatures changed under
    /// callers that were not touched; and what the change reaches and which
    /// tests to run. Exits non-zero on BLOCK.
    Check {
        /// Base revision: `HEAD` (uncommitted changes), `origin/main`, or
        /// `origin/main..HEAD`. The other end is always the working tree.
        #[arg(long, default_value = "HEAD")]
        diff: String,

        /// How to write the report
        #[arg(long, value_enum, default_value = "markdown")]
        format: commands::check::Format,

        /// The lowest verdict that makes the command exit non-zero
        #[arg(long, value_enum, default_value = "block")]
        fail_on: commands::check::FailOn,

        /// Repository to check
        #[arg(long)]
        path: Option<PathBuf>,
    },

    /// Register Ariadne with the coding agents on this machine
    ///
    /// Writes the MCP server entry each agent reads and a marked section in
    /// the project's instruction files, then builds the index. Agents found
    /// on this machine are set up; name others with `--agent`.
    Install {
        /// Agent to set up; may be given more than once
        #[arg(long, value_enum)]
        agent: Vec<commands::install::Agent>,

        /// Print what would be written and write nothing
        #[arg(long)]
        dry_run: bool,

        /// Do not build the index; `ariadne serve` builds it when first asked
        #[arg(long)]
        no_index: bool,

        /// Also add the Claude Code hook that lists callers before an edit.
        /// It costs tokens and was not shown to help, so it is off unless asked
        #[arg(long)]
        hook: bool,

        /// Repository to set up
        #[arg(long)]
        path: Option<PathBuf>,
    },

    /// Remove what `ariadne install` wrote
    Uninstall {
        /// Agent to remove the setup of; all of them when not given
        #[arg(long, value_enum)]
        agent: Vec<commands::install::Agent>,

        /// Print what would be removed and remove nothing
        #[arg(long)]
        dry_run: bool,

        /// Repository that was set up
        #[arg(long)]
        path: Option<PathBuf>,
    },

    /// Run by a coding agent's hooks; prints context for the agent
    #[command(hide = true)]
    Hook {
        /// The hook event, such as `session-start`
        event: String,
    },

    /// Start the MCP server for AI agent integration
    Serve {
        /// Not supported: HTTP/SSE transport is deliberately disabled (it
        /// would expose all tools over the network with no authentication).
        /// The flag is accepted for compatibility and ignored; the server
        /// always speaks stdio.
        #[arg(long)]
        http: Option<String>,

        /// Tool set to expose: `default` (four intent-level tools) or
        /// `legacy` (the 32 single-purpose tools of earlier releases).
        #[arg(long, default_value = "default")]
        tools: ariadne::mcp::ToolProfile,

        /// Do not follow file changes while serving. The index is still
        /// built when missing and caught up with the working tree at start.
        #[arg(long)]
        no_watch: bool,

        /// Repository to serve. Defaults to the directory the client names
        /// in `CLAUDE_PROJECT_DIR`, else the current directory.
        #[arg(long)]
        path: Option<PathBuf>,
    },

    /// Detect module communities in the dependency graph
    Communities {
        /// Output results as JSON
        #[arg(long)]
        json: bool,
    },

    /// Analyze module boundaries in a monolith codebase
    Boundaries {
        /// Output results as JSON
        #[arg(long)]
        json: bool,
    },

    /// Find tests affected by recent code changes
    AffectedTests {
        /// Git diff reference (e.g., HEAD~1, main..HEAD)
        #[arg(long, default_value = "HEAD~1")]
        diff: String,

        /// Output results as JSON
        #[arg(long)]
        json: bool,
    },

    /// Check architectural rules defined in ariadne.toml
    CheckRules {
        /// Output results as JSON
        #[arg(long)]
        json: bool,
    },

    /// Display service dependency topology as a Mermaid diagram
    Topology {
        /// Output results as JSON instead of Mermaid
        #[arg(long)]
        json: bool,
    },

    /// Launch the interactive web dashboard
    Dash {
        /// Port to bind on
        #[arg(long, default_value = "1337")]
        port: u16,
    },

    /// Export the index in SCIP (Sourcegraph) format
    ExportScip {
        /// Output file path
        #[arg(default_value = "index.scip.json")]
        output: PathBuf,
    },

    /// Manage language parser plugins
    Plugin {
        #[command(subcommand)]
        action: PluginAction,
    },

    /// Explain why a symbol matters: callers, callees, blast radius, status
    Why {
        /// The symbol name (e.g., "login_user" or "auth:login_user")
        symbol: String,

        /// Output results as JSON
        #[arg(long)]
        json: bool,
    },

    /// Start the LSP server for IDE integration
    #[cfg(feature = "lsp")]
    Lsp,

    /// Watch for file changes and re-index incrementally
    #[cfg(feature = "watch")]
    Watch {
        /// Also start the MCP server
        #[arg(long)]
        serve: bool,

        /// Debounce interval in milliseconds
        #[arg(long, default_value = "500")]
        debounce: u64,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::from_default_env()
                .add_directive("ariadne=info".parse().unwrap_or_default()),
        )
        .with_target(false)
        .without_time()
        // Logs go to stderr: stdout is the protocol stream for `serve` and
        // `lsp`, and the data stream for `--json` output.
        .with_writer(std::io::stderr)
        .init();

    let cli = Cli::parse();

    match cli.command {
        Commands::Index { path, full } => commands::index::cmd_index(&path, full),
        Commands::Search { query, json } => commands::search::cmd_search(&query, json),
        Commands::BlastRadius {
            symbol,
            cross_service,
            depth,
            json,
        } => commands::graph::cmd_blast_radius(&symbol, cross_service, depth, json),
        Commands::CallChain {
            symbol,
            cross_service,
            json,
        } => commands::graph::cmd_call_chain(&symbol, cross_service, json),
        Commands::DeadCode { json } => commands::analysis::cmd_dead_code(json),
        Commands::Stats { json } => commands::analysis::cmd_stats(json),
        Commands::Serve {
            http,
            tools,
            no_watch,
            path,
        } => {
            if http.is_some() {
                eprintln!(
                    "Warning: --http is not supported (no authentication layer). \
                     Using stdio transport only."
                );
            }
            ariadne::mcp::serve_stdio(ariadne::mcp::ServeOptions {
                profile: tools,
                watch: !no_watch,
                root: path,
            })
            .await
        }
        Commands::Communities { json } => commands::analysis::cmd_communities(json),
        Commands::Boundaries { json } => commands::analysis::cmd_boundaries(json),
        Commands::AffectedTests { diff, json } => {
            commands::analysis::cmd_affected_tests(&diff, json)
        }
        Commands::CheckRules { json } => commands::analysis::cmd_check_rules(json),
        Commands::Topology { json } => commands::serve::cmd_topology(json),
        Commands::Why { symbol, json } => commands::graph::cmd_why(&symbol, json),
        Commands::Dash { port } => commands::serve::cmd_dash(port).await,
        Commands::Check {
            diff,
            format,
            fail_on,
            path,
        } => {
            if commands::check::cmd_check(path.as_deref(), &diff, format, fail_on)? {
                std::process::exit(1);
            }
            Ok(())
        }
        Commands::Install {
            agent,
            dry_run,
            no_index,
            hook,
            path,
        } => commands::install::cmd_install(path.as_deref(), &agent, dry_run, no_index, hook),
        Commands::Uninstall {
            agent,
            dry_run,
            path,
        } => commands::install::cmd_uninstall(path.as_deref(), &agent, dry_run),
        Commands::Hook { event } => commands::hook::cmd_hook(&event),
        Commands::ExportScip { output } => commands::serve::cmd_export_scip(&output),
        Commands::Plugin { action } => commands::plugin::cmd_plugin(action),
        #[cfg(feature = "lsp")]
        Commands::Lsp => {
            let root = std::env::current_dir()?;
            let db_path = root.join(commands::DB_FILENAME);
            ariadne::lsp::serve_lsp_stdio(db_path).await
        }
        #[cfg(feature = "watch")]
        Commands::Watch { serve, debounce } => {
            if serve {
                // `serve` watches by itself now; this spelling is kept.
                ariadne::mcp::serve_stdio(ariadne::mcp::ServeOptions::default()).await
            } else {
                commands::watch::cmd_watch(debounce)
            }
        }
    }
}
