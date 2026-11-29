pub mod debounce;
/// Re-indexing single files lives with the pipeline; the name here is kept
/// for code that reaches it through the watcher.
pub use crate::pipeline::incremental;

use notify::{Event, EventKind, RecursiveMode, Watcher};
use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

pub struct FileWatcher {
    _watcher: notify::RecommendedWatcher,
    receiver: mpsc::Receiver<notify::Result<Event>>,
}

impl FileWatcher {
    pub fn new(root: &Path) -> anyhow::Result<Self> {
        let (tx, rx) = mpsc::channel();

        let mut watcher = notify::recommended_watcher(move |res| {
            let _ = tx.send(res);
        })?;

        watcher.watch(root, RecursiveMode::Recursive)?;

        Ok(Self {
            _watcher: watcher,
            receiver: rx,
        })
    }

    pub fn poll_events(&self, timeout: Duration) -> Vec<Event> {
        let mut events = Vec::new();

        while let Ok(Ok(event)) = self.receiver.recv_timeout(timeout) {
            match event.kind {
                EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_) => {
                    events.push(event);
                }
                _ => {}
            }
        }

        events
    }
}

/// Watch for file changes and re-index them in the database.
pub fn watch_and_reindex(
    root: &Path,
    db_path: &Path,
    debounce_ms: u64,
    config: &crate::config::RepoConfig,
) -> anyhow::Result<()> {
    watch_and_reindex_from(root, db_path, debounce_ms, config, None)
}

/// As `watch_and_reindex`, first bringing the index up to a tree that
/// changed while nothing watched. `freshness` is a running server's record
/// of the files still waiting.
pub fn watch_and_reindex_from(
    root: &Path,
    db_path: &Path,
    debounce_ms: u64,
    config: &crate::config::RepoConfig,
    freshness: Option<&crate::mcp::freshness::Freshness>,
) -> anyhow::Result<()> {
    let db = crate::db::Database::open(db_path)?;
    // The watcher starts first: a save during the catch-up is not lost.
    let watcher = FileWatcher::new(root)?;
    if let Some(freshness) = freshness {
        freshness.reconcile_once(&db, root, config);
    }
    let debounce = Duration::from_millis(debounce_ms);
    // Same acceptance filter as full discovery — without it, saves inside
    // target/, node_modules/, or user-excluded globs get indexed and pollute
    // the graph (cargo build alone generates .rs files under target/).
    let filter = crate::pipeline::discovery::PathFilter::new(root, config);

    tracing::info!(path = %root.display(), "Watching for changes");

    loop {
        let events = watcher.poll_events(debounce);
        if !events.is_empty() {
            // Separate events by kind: creates/modifies vs removals
            let mut modified_paths = Vec::new();
            let mut deleted_paths = Vec::new();

            for event in &events {
                for path in &event.paths {
                    if filter.indexable_language(path).is_none() {
                        continue;
                    }

                    match event.kind {
                        EventKind::Remove(_) => deleted_paths.push(path.as_path()),
                        EventKind::Create(_) | EventKind::Modify(_) => {
                            modified_paths.push(path.as_path())
                        }
                        _ => {}
                    }
                }
            }

            if modified_paths.is_empty() && deleted_paths.is_empty() {
                continue;
            }

            // One transaction per debounced batch.
            let batch = incremental::in_transaction(&db, || {
                if !deleted_paths.is_empty() {
                    tracing::info!(count = deleted_paths.len(), "Cleaning up deleted files");
                    incremental::handle_deleted_files(&db, &deleted_paths)?;
                }
                if !modified_paths.is_empty() {
                    tracing::info!(count = modified_paths.len(), "Re-indexing changed files");
                    incremental::reindex_files(&db, root, &modified_paths)?;
                }
                // Re-run resolution phases and bump generation so MCP cache refreshes
                incremental::run_post_reindex_resolution(&db, root, config)?;
                incremental::bump_generation(&db)
            });
            match batch {
                Ok(()) => {
                    let rate = crate::db::query::resolution_rate(&db).unwrap_or(0.0);
                    tracing::info!(
                        resolution_rate = format!("{:.0}%", rate * 100.0),
                        "Incremental reindex complete"
                    );
                }
                // The next save retries from scratch.
                Err(e) => {
                    tracing::error!(error = %e, "Incremental reindex failed; batch rolled back")
                }
            }
        }
    }
}

/// Watch for file changes and simultaneously serve the MCP server.
pub async fn watch_and_serve(
    root: std::path::PathBuf,
    db_path: std::path::PathBuf,
    debounce_ms: u64,
    config: crate::config::RepoConfig,
) -> anyhow::Result<()> {
    tracing::info!("Starting watch mode with MCP server");

    let service = crate::mcp::open_service(&root)?;
    // The watcher thread is the one writer: it catches the index up with
    // the tree, then follows changes.
    let freshness = service.freshness();
    freshness.begin_scan();
    std::thread::spawn(move || {
        let watched =
            watch_and_reindex_from(&root, &db_path, debounce_ms, &config, Some(&freshness));
        // Never leave tool calls waiting on a scan that will not finish.
        freshness.scan_done(Vec::new());
        if let Err(e) = watched {
            tracing::error!(error = %e, "Watch error");
        }
    });

    // Run MCP server on the tokio runtime
    crate::mcp::serve_service(service, crate::mcp::ToolProfile::default()).await
}
