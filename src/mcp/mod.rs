pub mod freshness;
pub mod server;
pub mod surface;
pub mod tools;

pub use server::{AriadneServer, ToolProfile};

/// How `ariadne serve` is started.
#[derive(Debug, Clone)]
pub struct ServeOptions {
    pub profile: ToolProfile,
    /// Follow file changes while serving.
    pub watch: bool,
    /// The repository to serve. `None`: the directory the client names in
    /// `CLAUDE_PROJECT_DIR`, else the current directory.
    pub root: Option<std::path::PathBuf>,
}

impl Default for ServeOptions {
    fn default() -> Self {
        Self {
            profile: ToolProfile::default(),
            watch: true,
            root: None,
        }
    }
}

/// The repository a server is for.
///
/// A client is free to start the server anywhere. Claude Code names the
/// project in `CLAUDE_PROJECT_DIR`; without it, or an explicit path, the
/// current directory is the repository.
pub fn serve_root(explicit: Option<&std::path::Path>) -> anyhow::Result<std::path::PathBuf> {
    let named = std::env::var_os("CLAUDE_PROJECT_DIR")
        .map(std::path::PathBuf::from)
        .filter(|dir| dir.is_dir());
    let root = match (explicit, named) {
        (Some(path), _) => path.to_path_buf(),
        (None, Some(dir)) => dir,
        (None, None) => std::env::current_dir()?,
    };
    // The index stores canonical paths; serve the same spelling.
    Ok(std::fs::canonicalize(&root).unwrap_or(root))
}

/// Serve the tools of `profile` over the MCP stdio transport. Stdio is the
/// only transport: a network transport would expose the index without
/// authentication.
pub async fn serve_service(
    service: tools::AriadneService,
    profile: ToolProfile,
) -> anyhow::Result<()> {
    tracing::info!("Starting Ariadne MCP server on stdio");
    let server = AriadneServer::new(service, profile);
    let running = rmcp::ServiceExt::serve(server, rmcp::transport::io::stdio()).await?;
    running.waiting().await?;
    Ok(())
}

/// Start the MCP server on stdio for one repository.
///
/// Nothing has to be run first. Without an index the server builds one in
/// the background and says so until it is there. With one, files changed,
/// added or deleted since the last index run are re-indexed, and answers
/// name the files still waiting. Either way the server then follows file
/// changes, unless told not to.
pub async fn serve_stdio(options: ServeOptions) -> anyhow::Result<()> {
    let root = serve_root(options.root.as_deref())?;
    let db_path = root.join(".ariadne.db");
    let first_index = !db_path.exists();
    let db = crate::db::Database::open(&db_path)?;
    let service = tools::AriadneService::with_root(db, &root);
    freshness::spawn_upkeep(
        service.freshness(),
        db_path,
        root,
        freshness::Upkeep {
            first_index,
            watch: options.watch,
        },
    );
    serve_service(service, options.profile).await
}
