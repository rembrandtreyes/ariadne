pub mod server;
pub mod surface;
pub mod tools;

pub use server::{AriadneServer, ToolProfile};

/// Start the MCP server on stdio.
///
/// Loads the `.ariadne.db` of the current working directory and serves the
/// tools of `profile` over the MCP stdio transport. Stdio is the only
/// transport: a network transport would expose the index without
/// authentication.
pub async fn serve_stdio(profile: ToolProfile) -> anyhow::Result<()> {
    let root = std::env::current_dir()?;
    let db_path = root.join(".ariadne.db");

    if !db_path.exists() {
        anyhow::bail!(
            "No index found at {}. Run `ariadne index` first.",
            db_path.display()
        );
    }

    let db = crate::db::Database::open(&db_path)?;
    tracing::info!("Starting Ariadne MCP server on stdio");

    let service = tools::AriadneService::with_root(db, &root);
    let server = AriadneServer::new(service, profile);
    let running = rmcp::ServiceExt::serve(server, rmcp::transport::io::stdio()).await?;
    running.waiting().await?;
    Ok(())
}
