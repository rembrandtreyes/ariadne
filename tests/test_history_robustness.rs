//! An index is of the working tree. What git can or cannot say about the
//! tree's past must never keep it from being built.

use std::path::Path;
use std::process::Command;

use ariadne::db::Database;

const APP: &str = "def target():\n    return 1\n\n\ndef caller():\n    return target()\n";

fn git(dir: &Path, args: &[&str]) {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .output()
        .expect("git runs");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn functions(db: &Database) -> i64 {
    db.conn()
        .query_row(
            "SELECT COUNT(*) FROM symbols WHERE kind = 'function'",
            [],
            |row| row.get(0),
        )
        .expect("count")
}

#[test]
fn a_repository_with_no_commit_yet_is_indexed() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    git2::Repository::init(dir.path()).expect("git init");
    std::fs::write(dir.path().join("app.py"), APP).expect("write");

    let db = Database::open_in_memory().expect("db");
    let symbols = ariadne::commands::index::build_index(&db, dir.path())
        .expect("a repository without history is still indexed");
    assert!(symbols >= 2);
    assert_eq!(functions(&db), 2);
}

#[test]
fn a_worktree_of_a_shallow_clone_is_indexed() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let origin = dir.path().join("origin");
    std::fs::create_dir(&origin).expect("mkdir");
    git(&origin, &["init", "-q", "."]);
    for round in 0..3 {
        std::fs::write(origin.join("app.py"), format!("{APP}# {round}\n")).expect("write");
        std::fs::write(origin.join("other.py"), format!("X = {round}\n")).expect("write");
        git(&origin, &["add", "."]);
        git(&origin, &["commit", "-q", "-m", &format!("round {round}")]);
    }

    // One commit deep: the parent of HEAD is named but not there.
    // A plain path would be cloned whole; only a URL is cloned shallow.
    let path = origin.display().to_string().replace('\\', "/");
    let url = if path.starts_with('/') {
        format!("file://{path}")
    } else {
        format!("file:///{path}")
    };
    git(
        dir.path(),
        &["clone", "-q", "--depth", "1", &url, "shallow"],
    );
    let shallow = dir.path().join("shallow");
    let worktree = dir.path().join("worktree");
    git(
        &shallow,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            worktree.to_str().expect("utf-8 path"),
            "HEAD",
        ],
    );

    for root in [&shallow, &worktree] {
        let db = Database::open_in_memory().expect("db");
        ariadne::commands::index::build_index(&db, root)
            .unwrap_or_else(|e| panic!("{} is indexed: {e:#}", root.display()));
        assert_eq!(functions(&db), 2, "{}", root.display());
    }
}

#[test]
fn history_that_stops_short_still_yields_what_it_holds() {
    // Two files changed together in three commits: with the whole history
    // at hand the pair is recorded as coupled.
    let dir = tempfile::TempDir::new().expect("tempdir");
    git(dir.path(), &["init", "-q", "."]);
    for round in 0..4 {
        std::fs::write(dir.path().join("app.py"), format!("{APP}# {round}\n")).expect("write");
        std::fs::write(dir.path().join("other.py"), format!("X = {round}\n")).expect("write");
        git(dir.path(), &["add", "."]);
        git(
            dir.path(),
            &["commit", "-q", "-m", &format!("round {round}")],
        );
    }
    let db = Database::open_in_memory().expect("db");
    ariadne::commands::index::build_index(&db, dir.path()).expect("indexed");
    let pairs: i64 = db
        .conn()
        .query_row("SELECT COUNT(*) FROM coupling", [], |row| row.get(0))
        .expect("count");
    assert_eq!(pairs, 1, "the two files that change together are coupled");
}
