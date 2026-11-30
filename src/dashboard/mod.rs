pub mod api;
pub mod assets;
pub mod describe;
pub mod metrics;
pub mod v3;

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;

use axum::routing::get;
use tower_http::cors::CorsLayer;

/// Configuration for the web dashboard server.
pub struct DashboardConfig {
    pub port: u16,
}

impl Default for DashboardConfig {
    fn default() -> Self {
        Self { port: 1337 }
    }
}

/// Build the dashboard router for a server listening on `port`.
///
/// `port` pins the `Host` allowlist (`127.0.0.1:<port>`, `localhost:<port>`)
/// and the CORS origins. Every route is `GET`; anything that is not an API
/// route is served from the embedded static assets.
pub fn router(state: api::DbState, port: u16) -> anyhow::Result<axum::Router> {
    let origin_127 = format!("http://127.0.0.1:{port}").parse::<axum::http::HeaderValue>()?;
    let origin_localhost = format!("http://localhost:{port}").parse::<axum::http::HeaderValue>()?;

    let cors = CorsLayer::new()
        .allow_origin([origin_127, origin_localhost])
        .allow_methods([axum::http::Method::GET])
        .allow_headers([axum::http::header::CONTENT_TYPE]);

    let allowlist = Arc::new(assets::HostAllowlist::for_port(port));

    Ok(axum::Router::new()
        .route("/api/health", get(api::health))
        .route("/api/stats", get(api::stats))
        .route("/api/graph", get(api::graph_data))
        .route("/api/search", get(api::search_symbols))
        .route("/api/graph/neighborhood", get(api::neighborhood))
        .route("/api/graph/insights", get(api::insights))
        .route("/api/source", get(api::source))
        .route("/api/modules", get(api::modules))
        .route("/api/coupling", get(api::coupling))
        .route("/api/describe", get(api::describe))
        .route("/api/entry_points", get(api::entry_points))
        .route("/api/complexity_hotspots", get(api::complexity_hotspots))
        .route("/api/god_objects", get(api::god_objects))
        .route("/api/dependency_path", get(api::dependency_path))
        .route("/api/propose_edit_plan", get(api::propose_edit_plan))
        .route("/api/files", get(v3::files_handler))
        .route("/api/overview", get(v3::overview_handler))
        .route("/api/architecture", get(v3::architecture_handler))
        .route("/api/symbol", get(v3::symbol_handler))
        .route("/api/blast_radius", get(v3::blast_radius_handler))
        .route("/api/file", get(v3::file_handler))
        .route("/api/module", get(v3::module_handler))
        .fallback(get(assets::static_handler))
        .layer(cors)
        // Outermost: the Host check and security headers cover every
        // response, assets and errors included.
        .layer(axum::middleware::from_fn_with_state(
            allowlist,
            assets::guard,
        ))
        .with_state(state))
}

/// Start the web dashboard server on 127.0.0.1.
///
/// Serves an embedded single-page application with interactive
/// graph visualization, search, and analysis tools.
pub async fn serve(config: DashboardConfig, db_path: &Path) -> anyhow::Result<()> {
    let state: api::DbState = Arc::new(db_path.to_path_buf());

    let addr = SocketAddr::from(([127, 0, 0, 1], config.port));
    let listener = tokio::net::TcpListener::bind(addr).await?;
    let bound = listener.local_addr()?;
    let app = router(state, bound.port())?;

    println!("Dashboard running at http://{}", bound);
    axum::serve(listener, app).await?;
    Ok(())
}
