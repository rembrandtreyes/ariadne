//! Keeping answers honest about a working tree that moved after indexing.
//!
//! A file is stale when its modification time on disk differs from the one
//! recorded when it was indexed, or when it is gone. An answer names the
//! stale files it mentions, and `reconcile` re-indexes what changed.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime};

use rusqlite::params;
use serde_json::{json, Value};

use crate::config::RepoConfig;
use crate::db::Database;
use crate::pipeline::incremental;

/// Modification times are stored as floating-point seconds; this absorbs
/// the round trip through the database.
const MTIME_TOLERANCE: f64 = 0.001;
/// Stale and pending files named in one answer.
const LISTED: usize = 20;
/// How long a tool call waits for the scan a server starts with.
const SCAN_WAIT: Duration = Duration::from_secs(10);
/// How long a tool call waits for a first index before saying it is being
/// built.
const BUILD_WAIT: Duration = Duration::from_secs(20);
/// Quiet time after the last file event before a batch is re-indexed.
const WATCH_DEBOUNCE_MS: u64 = 300;

fn modified_at(path: &Path) -> Option<f64> {
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    Some(
        modified
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs_f64(),
    )
}

/// Whether the file changed, or went away, after it was indexed.
fn is_stale(absolute: &Path, indexed: f64) -> bool {
    match modified_at(absolute) {
        Some(now) => (now - indexed).abs() > MTIME_TOLERANCE,
        None => true,
    }
}

/// A file of the working tree, with the service root it belongs to.
#[derive(Debug, Clone)]
pub struct TreeFile {
    pub absolute: PathBuf,
    pub root: PathBuf,
}

impl TreeFile {
    /// The path as the index stores it: relative to the service root.
    fn relative(&self) -> String {
        crate::pipeline::relative_path(&self.root, &self.absolute)
    }
}

/// How the working tree differs from the index.
#[derive(Debug, Default)]
pub struct Drift {
    /// Indexed files whose content changed.
    pub changed: Vec<TreeFile>,
    /// Source files the index has never seen.
    pub added: Vec<TreeFile>,
    /// Indexed files that no longer exist.
    pub deleted: Vec<TreeFile>,
}

impl Drift {
    pub fn is_empty(&self) -> bool {
        self.changed.is_empty() && self.added.is_empty() && self.deleted.is_empty()
    }

    /// Every file waiting for re-index, as the index names it.
    fn pending(&self) -> Vec<String> {
        let mut pending: Vec<String> = self
            .changed
            .iter()
            .chain(&self.added)
            .chain(&self.deleted)
            .map(TreeFile::relative)
            .collect();
        pending.sort();
        pending
    }
}

/// What a reconcile did.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Reconciled {
    pub changed: usize,
    pub added: usize,
    pub deleted: usize,
}

/// Compare every indexed file with the working tree, and look for source
/// files the index has not seen. `config` is used for a service root that
/// has no configuration of its own.
pub fn drift(db: &Database, config: &RepoConfig) -> anyhow::Result<Drift> {
    let mut stmt = db.conn().prepare(
        "SELECT f.absolute_path, f.last_modified, s.repo_path
         FROM files f JOIN services s ON s.id = f.service_id
         ORDER BY f.absolute_path",
    )?;
    let indexed: Vec<(String, f64, String)> = stmt
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<Result<_, _>>()?;

    let mut drift = Drift::default();
    let mut known: BTreeSet<&str> = BTreeSet::new();
    for (absolute, modified, root) in &indexed {
        known.insert(absolute.as_str());
        let file = TreeFile {
            absolute: PathBuf::from(absolute),
            root: PathBuf::from(root),
        };
        if !file.absolute.exists() {
            drift.deleted.push(file);
        } else if is_stale(&file.absolute, *modified) {
            drift.changed.push(file);
        }
    }

    // New files: the same discovery the indexer runs, once per service. A
    // file under two service roots belongs to the innermost.
    let mut roots = db
        .conn()
        .prepare("SELECT DISTINCT repo_path FROM services ORDER BY LENGTH(repo_path), repo_path")?;
    let roots: Vec<String> = roots
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    let mut added: BTreeMap<PathBuf, PathBuf> = BTreeMap::new();
    for root in roots {
        let root = PathBuf::from(root);
        if !root.is_dir() {
            continue;
        }
        let own = crate::config::repo::load(&root);
        let config = own.as_ref().unwrap_or(config);
        let found = crate::pipeline::discovery::discover(&root, config)?;
        let paths = found
            .files
            .into_iter()
            .map(|file| file.path)
            .chain(found.plugin_files.into_iter().map(|file| file.path));
        for path in paths {
            if !known.contains(path.to_string_lossy().as_ref()) {
                added.insert(path, root.clone());
            }
        }
    }
    drift.added = added
        .into_iter()
        .map(|(absolute, root)| TreeFile { absolute, root })
        .collect();
    Ok(drift)
}

/// Re-index what `drift` lists, in one transaction: readers see the index
/// before or after, never between.
pub fn apply(
    db: &Database,
    root: &Path,
    config: &RepoConfig,
    drift: &Drift,
) -> anyhow::Result<Reconciled> {
    if drift.is_empty() {
        return Ok(Reconciled::default());
    }
    incremental::in_transaction(db, || {
        let deleted: Vec<&Path> = drift.deleted.iter().map(|f| f.absolute.as_path()).collect();
        incremental::handle_deleted_files(db, &deleted)?;
        for file in drift.changed.iter().chain(&drift.added) {
            incremental::reindex_files(db, &file.root, &[file.absolute.as_path()])?;
        }
        incremental::run_post_reindex_resolution(db, root, config)?;
        incremental::bump_generation(db)
    })?;
    Ok(Reconciled {
        changed: drift.changed.len(),
        added: drift.added.len(),
        deleted: drift.deleted.len(),
    })
}

/// Bring the index up to the working tree.
pub fn reconcile(db: &Database, root: &Path, config: &RepoConfig) -> anyhow::Result<Reconciled> {
    let drift = drift(db, config)?;
    apply(db, root, config, &drift)
}

#[derive(Default)]
struct State {
    /// The repository has no index yet and the first one is being built.
    building: bool,
    /// The scan a server starts with has not finished.
    scanning: bool,
    /// Files found changed and not yet re-indexed.
    pending: Vec<String>,
    /// Something re-indexes changed files while the server runs.
    upkeep: bool,
}

/// What a running server knows about files waiting for re-index.
#[derive(Default)]
pub struct Freshness {
    state: Mutex<State>,
    scanned: Condvar,
    /// Wakes the reconciler when an answer met a stale file.
    wake: Mutex<Option<mpsc::Sender<()>>>,
}

impl Freshness {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        // A panic while holding this lock leaves plain data behind, which
        // is still the best information there is.
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Tool calls wait for the scan that follows.
    pub fn begin_scan(&self) {
        let mut state = self.state();
        state.scanning = true;
        state.upkeep = true;
    }

    /// The scan found these files waiting for re-index.
    pub fn scan_done(&self, pending: Vec<String>) {
        let mut state = self.state();
        state.scanning = false;
        state.pending = pending;
        self.scanned.notify_all();
    }

    /// The repository has no index: one is being built, and until it is
    /// there tool calls say so instead of answering from nothing.
    pub fn begin_build(&self) {
        let mut state = self.state();
        state.building = true;
        state.upkeep = true;
    }

    /// The first index is in place, or could not be built.
    pub fn build_done(&self) {
        self.state().building = false;
        self.scanned.notify_all();
    }

    /// Wait, within a limit, for a first index that is being built. True
    /// when it is still not there.
    pub(crate) fn still_building(&self) -> bool {
        let state = self.state();
        match self
            .scanned
            .wait_timeout_while(state, BUILD_WAIT, |state| state.building)
        {
            Ok((state, _)) => state.building,
            Err(_) => false,
        }
    }

    /// Wait, within a limit, for the scan a server starts with.
    fn wait_for_scan(&self) {
        let state = self.state();
        let _ = self
            .scanned
            .wait_timeout_while(state, SCAN_WAIT, |state| state.scanning);
    }

    fn pending(&self) -> Vec<String> {
        self.state().pending.clone()
    }

    fn has_upkeep(&self) -> bool {
        self.state().upkeep
    }

    /// Ask the reconciler, if one runs, to look at the tree again.
    fn request(&self) {
        let wake = self.wake.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(wake) = wake.as_ref() {
            let _ = wake.send(());
        }
    }

    /// One scan and re-index, keeping `pending` true to what is left.
    pub fn reconcile_once(&self, db: &Database, root: &Path, config: &RepoConfig) {
        let found = drift(db, config);
        match found {
            Ok(drift) => {
                self.scan_done(drift.pending());
                match apply(db, root, config, &drift) {
                    Ok(done) if done != Reconciled::default() => tracing::info!(
                        changed = done.changed,
                        added = done.added,
                        deleted = done.deleted,
                        "Index reconciled with the working tree"
                    ),
                    Ok(_) => {}
                    // The files stay pending, and answers keep saying so.
                    Err(e) => {
                        tracing::error!(error = %e, "Reconcile failed; the index is unchanged");
                        return;
                    }
                }
                self.scan_done(Vec::new());
            }
            Err(e) => {
                tracing::error!(error = %e, "Could not compare the index with the working tree");
                self.scan_done(Vec::new());
            }
        }
    }
}

/// How a server keeps its index current.
#[derive(Debug, Clone, Copy)]
pub struct Upkeep {
    /// The repository had no index when the server started: build one.
    pub first_index: bool,
    /// Follow file changes while the server runs.
    pub watch: bool,
}

/// Keep the index current on a thread of its own, with its own connection.
///
/// First the index is built, when there is none, or caught up with a
/// working tree that changed since it was. Then file changes are followed,
/// when asked for and the platform allows it; otherwise the index is caught
/// up again whenever an answer meets a file that changed since.
pub fn spawn_upkeep(freshness: Arc<Freshness>, db_path: PathBuf, root: PathBuf, upkeep: Upkeep) {
    if upkeep.first_index {
        freshness.begin_build();
    } else {
        freshness.begin_scan();
    }
    let (wake, woken) = mpsc::channel();
    *freshness.wake.lock().unwrap_or_else(|e| e.into_inner()) = Some(wake);
    std::thread::spawn(move || {
        let opened =
            Database::open(&db_path).and_then(|db| Ok((db, crate::config::repo::load(&root)?)));
        let (db, config) = match opened {
            Ok(opened) => opened,
            Err(e) => {
                tracing::error!(error = %e, "Index upkeep could not start");
                freshness.build_done();
                freshness.scan_done(Vec::new());
                return;
            }
        };
        let catch_up = |db: &Database| {
            if upkeep.first_index {
                match crate::commands::index::build_index(db, &root) {
                    Ok(symbols) => tracing::info!(symbols, "Index built"),
                    Err(e) => tracing::error!(error = %e, "Could not build the index"),
                }
                if let Err(e) = incremental::bump_generation(db) {
                    tracing::error!(error = %e, "Could not mark the new index");
                }
                freshness.build_done();
            } else {
                freshness.reconcile_once(db, &root, &config);
            }
        };

        #[cfg(feature = "watch")]
        let catch_up = {
            let mut catch_up = Some(catch_up);
            if upkeep.watch {
                // The watcher starts first: a save during the catch-up is
                // not lost.
                match crate::watch::FileWatcher::new(&root) {
                    Ok(watcher) => {
                        if let Some(run) = catch_up.take() {
                            run(&db);
                        }
                        crate::watch::follow(&db, &watcher, &root, WATCH_DEBOUNCE_MS, &config);
                        return;
                    }
                    Err(e) => tracing::warn!(
                        error = %e,
                        "Cannot watch this repository; the index is caught up on demand instead"
                    ),
                }
            }
            catch_up
        };
        #[cfg(not(feature = "watch"))]
        let catch_up = Some(catch_up);

        if let Some(run) = catch_up {
            run(&db);
        }
        loop {
            if woken.recv().is_err() {
                return;
            }
            // Several answers may have asked while the last round ran.
            while woken.try_recv().is_ok() {}
            freshness.reconcile_once(&db, &root, &config);
        }
    });
}

/// Every string under a `file` key, at any depth.
fn mentioned_files(value: &Value, out: &mut BTreeSet<String>) {
    match value {
        Value::Object(map) => {
            for (key, value) in map {
                match value {
                    Value::String(path) if key == "file" => {
                        out.insert(path.clone());
                    }
                    other => mentioned_files(other, out),
                }
            }
        }
        Value::Array(items) => items.iter().for_each(|item| mentioned_files(item, out)),
        _ => {}
    }
}

/// The files among `mentioned` that changed after they were indexed.
fn stale_among(db: &Database, mentioned: &BTreeSet<String>) -> anyhow::Result<Vec<String>> {
    let mut stmt = db
        .conn()
        .prepare_cached("SELECT absolute_path, last_modified FROM files WHERE path = ?1")?;
    let mut checked: HashMap<&str, bool> = HashMap::new();
    for path in mentioned {
        let rows: Vec<(String, f64)> = stmt
            .query_map(params![path], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<_, _>>()?;
        let stale = rows
            .iter()
            .any(|(absolute, indexed)| is_stale(Path::new(absolute), *indexed));
        checked.insert(path, stale);
    }
    Ok(mentioned
        .iter()
        .filter(|path| checked.get(path.as_str()).copied().unwrap_or(false))
        .cloned()
        .collect())
}

fn listed(files: &[String]) -> Value {
    json!(files.iter().take(LISTED).collect::<Vec<_>>())
}

/// Add a `stale` block to an answer that mentions files changed after they
/// were indexed, or that was computed while files wait for re-index. An
/// answer over an index that matches the tree is left as it is.
pub(crate) fn annotate(freshness: &Freshness, db: &Database, answer: &mut Value) {
    let mut mentioned = BTreeSet::new();
    mentioned_files(answer, &mut mentioned);
    let stale = stale_among(db, &mentioned).unwrap_or_default();
    let pending = freshness.pending();
    let Some(answer) = answer.as_object_mut() else {
        return;
    };
    if stale.is_empty() && pending.is_empty() {
        return;
    }
    let upkeep = freshness.has_upkeep();

    let mut block = serde_json::Map::new();
    let mut note = Vec::new();
    if !stale.is_empty() {
        block.insert("files".into(), listed(&stale));
        if stale.len() > LISTED {
            block.insert("files_omitted".into(), json!(stale.len() - LISTED));
        }
        note.push(
            "`files` changed after they were indexed, so what this answer says about them may be \
             out of date."
                .to_string(),
        );
        note.push(if upkeep {
            "They are being re-indexed; read them directly until this note is gone.".to_string()
        } else {
            "Read them directly; `ariadne index` brings the index up to date.".to_string()
        });
    }
    if !pending.is_empty() {
        block.insert("pending".into(), json!(pending.len()));
        block.insert("pending_files".into(), listed(&pending));
        note.push(format!(
            "{} changed since the index was built and {} being re-indexed; callers and calls in \
             {} may be missing from this answer.",
            if pending.len() == 1 {
                "1 file".to_string()
            } else {
                format!("{} files", pending.len())
            },
            if pending.len() == 1 { "is" } else { "are" },
            if pending.len() == 1 { "it" } else { "them" },
        ));
    }
    block.insert("note".into(), json!(note.join(" ")));
    answer.insert("stale".into(), Value::Object(block));
    if !stale.is_empty() {
        freshness.request();
    }
}

/// Wait for the scan a server starts with, so the first answers already
/// know which files are pending.
pub(crate) fn settle(freshness: &Freshness) {
    freshness.wait_for_scan();
}
