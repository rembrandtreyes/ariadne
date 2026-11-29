//! Pipeline Phase 9: Temporal Coupling Analysis
//!
//! Reads: `files` (to resolve file IDs from git paths)
//! Writes: `coupling` (file pairs with co-change counts and strength)
//!
//! Analyzes git history to detect files that frequently change together,
//! revealing implicit coupling not visible through imports or call graphs.

use crate::db::Database;
use std::path::Path;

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

    // Walk the commit history (limited to recent commits for performance).
    // History is read as far as it goes: a repository with no commit yet
    // has none, and in a shallow clone a commit can name a parent that is
    // not there. Neither is a reason to fail an index of the working tree.
    let Some(mut revwalk) = head_walk(&repo) else {
        return Ok(());
    };

    let mut commit_files: Vec<Vec<String>> = Vec::new();
    let max_commits = 500;

    for oid in revwalk.by_ref().take(max_commits) {
        let Some(files_in_commit) = oid.ok().and_then(|oid| changed_files(&repo, oid)) else {
            break;
        };
        if files_in_commit.len() > 1 && files_in_commit.len() <= 20 {
            commit_files.push(files_in_commit);
        }
    }

    // Count co-changes between file pairs
    let mut co_changes: std::collections::HashMap<(String, String), i32> =
        std::collections::HashMap::new();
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

/// A walk from HEAD, newest first; `None` when there is no commit to start at.
fn head_walk(repo: &git2::Repository) -> Option<git2::Revwalk<'_>> {
    let mut revwalk = repo.revwalk().ok()?;
    revwalk.push_head().ok()?;
    revwalk.set_sorting(git2::Sort::TIME).ok()?;
    Some(revwalk)
}

/// The files a commit changed against its first parent: empty for a root
/// commit, `None` when the commit, its parent or a tree cannot be read.
fn changed_files(repo: &git2::Repository, oid: git2::Oid) -> Option<Vec<String>> {
    let commit = repo.find_commit(oid).ok()?;
    if commit.parent_count() == 0 {
        return Some(Vec::new());
    }
    let parent = commit.parent(0).ok()?;
    let diff = repo
        .diff_tree_to_tree(Some(&parent.tree().ok()?), Some(&commit.tree().ok()?), None)
        .ok()?;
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
    )
    .ok()?;
    Some(files)
}
