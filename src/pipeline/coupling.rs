//! Pipeline Phase 9: Temporal Coupling Analysis
//!
//! Reads: `files` (to resolve file IDs from git paths)
//! Writes: `coupling` (file pairs with co-change counts and strength),
//! `files.commit_count`, and the `git_*` metadata keys
//!
//! Analyzes git history to detect files that frequently change together,
//! revealing implicit coupling not visible through imports or call graphs.
//! The same commit walk also yields per-file churn (distinct commits touching
//! each file) and the commit window it was measured over.

use crate::db::Database;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Most recent commits walked (the churn and coupling window).
pub const MAX_COMMITS: usize = 500;

/// One walked commit and the repo-relative paths its first-parent diff touches.
#[derive(Debug, Clone)]
pub struct CommitTouches {
    /// Commit time, unix seconds.
    pub time: i64,
    /// True for a parentless commit (diffed against the empty tree).
    pub is_root: bool,
    /// Paths touched, relative to the repository work tree, in diff order.
    pub files: Vec<String>,
}

/// Walk up to [`MAX_COMMITS`] commits from HEAD, newest first. An unborn
/// HEAD (repository without commits) yields an empty history.
pub fn walk_history(repo: &git2::Repository) -> anyhow::Result<Vec<CommitTouches>> {
    let mut revwalk = repo.revwalk()?;
    if revwalk.push_head().is_err() {
        return Ok(Vec::new());
    }
    revwalk.set_sorting(git2::Sort::TIME)?;

    let mut history = Vec::new();
    for oid in revwalk {
        if history.len() >= MAX_COMMITS {
            break;
        }
        let commit = repo.find_commit(oid?)?;
        let is_root = commit.parent_count() == 0;
        let parent_tree = if is_root {
            None
        } else {
            Some(commit.parent(0)?.tree()?)
        };
        let diff = repo.diff_tree_to_tree(parent_tree.as_ref(), Some(&commit.tree()?), None)?;

        let mut files = Vec::new();
        diff.foreach(
            &mut |delta, _| {
                if let Some(path) = delta.new_file().path() {
                    files.push(path.to_string_lossy().to_string());
                }
                true
            },
            None,
            None,
            None,
        )?;

        history.push(CommitTouches {
            time: commit.time().seconds(),
            is_root,
            files,
        });
    }
    Ok(history)
}

/// Phase 9: Analyze git-based temporal coupling between files.
///
/// Uses git log to find files that frequently change together,
/// indicating implicit coupling that may not be visible in imports.
pub fn analyze_coupling(db: &Database, root: &Path) -> anyhow::Result<()> {
    // Attempt to open the git repository
    let repo = match git2::Repository::discover(root) {
        Ok(repo) => repo,
        Err(_) => {
            // No git repository found; skip coupling analysis
            return Ok(());
        }
    };

    let history = walk_history(&repo)?;
    if history.is_empty() {
        return Ok(());
    }

    record_commit_counts(db, &repo, root, &history)?;
    let times: Vec<i64> = history.iter().map(|c| c.time).collect();
    crate::pipeline::metadata::record_git_window(db, &times)?;
    write_coupling(db, &history)
}

/// Directory of `root` relative to the repository work tree, or `None` when
/// it cannot be placed inside it (bare repository, unresolvable path).
fn root_within_workdir(repo: &git2::Repository, root: &Path) -> Option<PathBuf> {
    let workdir = repo.workdir()?.canonicalize().ok()?;
    let root = root.canonicalize().ok()?;
    root.strip_prefix(&workdir).ok().map(Path::to_path_buf)
}

/// Set `files.commit_count` to the number of walked commits touching each
/// indexed file.
fn record_commit_counts(
    db: &Database,
    repo: &git2::Repository,
    root: &Path,
    history: &[CommitTouches],
) -> anyhow::Result<()> {
    let Some(prefix) = root_within_workdir(repo, root) else {
        return Ok(());
    };

    // git paths are work-tree relative; files.path is relative to the index
    // root, which may be a subdirectory of the work tree.
    let mut counts: HashMap<String, i64> = HashMap::new();
    for commit in history {
        let touched: HashSet<&str> = commit.files.iter().map(String::as_str).collect();
        for git_path in touched {
            if let Ok(rel) = Path::new(git_path).strip_prefix(&prefix) {
                *counts
                    .entry(rel.to_string_lossy().replace('\\', "/"))
                    .or_insert(0) += 1;
            }
        }
    }

    let conn = db.conn();
    let mut file_ids: BTreeMap<String, Vec<i64>> = BTreeMap::new();
    {
        let mut stmt = conn.prepare("SELECT id, path FROM files ORDER BY id")?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (id, path) = row?;
            file_ids
                .entry(path.replace('\\', "/"))
                .or_default()
                .push(id);
        }
    }

    // Path order: identical input produces identical database bytes.
    let mut update = conn.prepare("UPDATE files SET commit_count = ?1 WHERE id = ?2")?;
    for (path, ids) in &file_ids {
        let count = counts.get(path).copied().unwrap_or(0);
        for id in ids {
            update.execute(rusqlite::params![count, id])?;
        }
    }
    Ok(())
}

/// Count co-changes between file pairs and store the pairs that co-changed
/// at least twice. Root commits and commits touching one file or more than
/// 20 files carry no coupling signal and are skipped.
fn write_coupling(db: &Database, history: &[CommitTouches]) -> anyhow::Result<()> {
    let commit_files: Vec<&Vec<String>> = history
        .iter()
        .filter(|c| !c.is_root && c.files.len() > 1 && c.files.len() <= 20)
        .map(|c| &c.files)
        .collect();

    // Count co-changes between file pairs
    let mut co_changes: HashMap<(String, String), i32> = HashMap::new();
    for files in &commit_files {
        for i in 0..files.len() {
            for j in (i + 1)..files.len() {
                let pair = if files[i] < files[j] {
                    (files[i].clone(), files[j].clone())
                } else {
                    (files[j].clone(), files[i].clone())
                };
                *co_changes.entry(pair).or_insert(0) += 1;
            }
        }
    }

    // Insert coupling records for pairs that co-changed multiple times.
    // Sorted: insertion (rowid) order must not follow HashMap iteration order,
    // so identical input produces identical database bytes.
    let mut co_change_pairs: Vec<(&(String, String), &i32)> = co_changes.iter().collect();
    co_change_pairs.sort_unstable_by_key(|(pair, _)| *pair);
    let conn = db.conn();
    for ((file_a, file_b), changes) in co_change_pairs {
        if *changes < 2 {
            continue;
        }

        let file_a_id: Option<i64> = conn
            .query_row(
                "SELECT id FROM files WHERE path LIKE '%' || ?1",
                rusqlite::params![file_a],
                |row| row.get(0),
            )
            .ok();

        let file_b_id: Option<i64> = conn
            .query_row(
                "SELECT id FROM files WHERE path LIKE '%' || ?1",
                rusqlite::params![file_b],
                |row| row.get(0),
            )
            .ok();

        if let (Some(a_id), Some(b_id)) = (file_a_id, file_b_id) {
            let total_commits = commit_files.len().max(1) as f64;
            let strength = *changes as f64 / total_commits;
            crate::db::write::insert_coupling(db, a_id, b_id, *changes, strength)?;
        }
    }

    Ok(())
}
