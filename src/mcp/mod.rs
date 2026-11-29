pub mod freshness;
pub mod server;
pub mod surface;
pub mod tools;

pub use server::{AriadneServer, ToolProfile};

/// Open the index of `root` for serving.
pub fn open_service(root: &std::path::Path) -> anyhow::Result<tools::AriadneService> {
    let db_path = root.join(".ariadne.db");

    if !db_path.exists() {
        anyhow::bail!(
            "No index found at {}. Run `ariadne index` first.",
            db_path.display()
        );
    }

    let db = crate::db::Database::open(&db_path)?;
    Ok(tools::AriadneService::with_root(db, root))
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

/// Start the MCP server on stdio, over the `.ariadne.db` of the current
/// working directory.
///
/// The index is reconciled with the working tree as the server starts: files
/// changed, added or deleted since the last index run are re-indexed in the
/// background, and until that is done answers say which files are waiting.
pub async fn serve_stdio(profile: ToolProfile) -> anyhow::Result<()> {
    let root = std::env::current_dir()?;
    let service = open_service(&root)?;
    freshness::spawn_reconciler(service.freshness(), root.join(".ariadne.db"), root);
    serve_service(service, profile).await
}
