//! Shared path classification: module grouping, prod/test/fixture scope, and
//! the file change-risk score.
//!
//! These are the single server-side definitions behind every dashboard view
//! (and the legacy `/api/modules` grouping), so the browser never re-derives
//! a module or a scope from a path on its own.

use serde::{Deserialize, Serialize};

/// Top-level directories that hold source rather than name a module.
pub const SOURCE_ROOTS: [&str; 6] = ["src", "lib", "app", "pkg", "internal", "source"];

/// Path segments that mark a file as a test fixture (sample input, not code
/// under test). Fixtures are excluded from every dashboard view by default.
const FIXTURE_SEGMENTS: [&str; 4] = ["fixtures", "__fixtures__", "testdata", "test_data"];

/// Path segments that mark a file as test code.
const TEST_SEGMENTS: [&str; 5] = ["tests", "test", "__tests__", "spec", "specs"];

/// Whether a directory name is a .NET test project (`MyApp.Tests`,
/// `MyApp.UnitTests`, `MyApp.IntegrationTests`, `MyApp.Test`), the usual
/// home of C# tests, which often sit at the repository root.
fn is_dotnet_test_project(segment: &str) -> bool {
    segment
        .rsplit_once('.')
        .is_some_and(|(stem, last)| !stem.is_empty() && (last == "Test" || last.ends_with("Tests")))
}

/// A file whose risk score is at or above this value is a hotspot.
pub const HOTSPOT_THRESHOLD: f64 = 0.4;

/// Which kind of code a file holds.
///
/// Declaration order is the display order: production first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    Prod,
    Test,
    Fixture,
}

impl Scope {
    pub fn label(self) -> &'static str {
        match self {
            Scope::Prod => "prod",
            Scope::Test => "test",
            Scope::Fixture => "fixture",
        }
    }
}

/// The `scope=` query parameter: which scopes a view includes.
/// Fixtures are never included.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScopeFilter {
    /// Production files and symbols only.
    #[default]
    Prod,
    /// Production plus test files and symbols.
    All,
}

impl ScopeFilter {
    /// Parse the `scope` query value. `None` means the default (`prod`);
    /// an unknown value yields `None`.
    pub fn from_query(value: Option<&str>) -> Option<Self> {
        match value {
            None | Some("prod") => Some(ScopeFilter::Prod),
            Some("all") => Some(ScopeFilter::All),
            Some(_) => None,
        }
    }

    /// Whether a file or symbol of `scope` belongs in this view.
    pub fn includes(self, scope: Scope) -> bool {
        match scope {
            Scope::Prod => true,
            Scope::Test => self == ScopeFilter::All,
            Scope::Fixture => false,
        }
    }
}

fn segments(path: &str) -> impl Iterator<Item = &str> {
    path.split('/').filter(|s| !s.is_empty())
}

/// Module a repo-relative path (with `/` separators) belongs to.
///
/// - Under a source root (`src/`, `lib/`, …) with 3+ segments: segment 1
///   (`src/db/query.rs` → `db`).
/// - Under a source root with exactly 2 segments: `root` (`src/main.rs`).
/// - Otherwise with 2+ segments: segment 0 (`tests/test_x.rs` → `tests`).
/// - A file at the repo root: `root`.
pub fn module_of(path: &str) -> String {
    let segs: Vec<&str> = segments(path).collect();
    match segs.as_slice() {
        [] | [_] => "root".to_string(),
        [first, rest @ ..] if SOURCE_ROOTS.contains(first) => {
            if rest.len() >= 2 {
                rest[0].to_string()
            } else {
                "root".to_string()
            }
        }
        [first, ..] => (*first).to_string(),
    }
}

/// Whether a file name matches one of the test-file patterns:
/// `*_test.*`, `test_*.*`, `*.test.*`, `*.spec.*`, `*_spec.*`.
pub fn is_test_file_name(name: &str) -> bool {
    name.contains("_test.")
        || name.contains(".test.")
        || name.contains(".spec.")
        || name.contains("_spec.")
        || name
            .strip_prefix("test_")
            .is_some_and(|rest| rest.contains('.'))
}

/// Classify a repo-relative path as production, test, or fixture code.
///
/// `is_test_symbol_majority` is true when most of the file's symbols carry
/// `symbols.is_test = 1`.
pub fn scope_of(path: &str, is_test_symbol_majority: bool) -> Scope {
    if is_fixture_path(path) {
        return Scope::Fixture;
    }
    if is_test_path(path) || is_test_symbol_majority {
        return Scope::Test;
    }
    Scope::Prod
}

/// Classify one symbol. Unlike [`scope_of`], this ignores the file's majority:
/// a production function in a test-heavy file stays production, and a test the
/// parser marked (a Rust `#[test]` or `mod tests`) is a test even inside a
/// production file. Symbols in test paths are tests in every language, since
/// only some parsers mark tests themselves.
pub fn symbol_scope(path: &str, is_test: bool) -> Scope {
    if is_fixture_path(path) {
        Scope::Fixture
    } else if is_test || is_test_path(path) {
        Scope::Test
    } else {
        Scope::Prod
    }
}

fn is_fixture_path(path: &str) -> bool {
    segments(path).any(|s| FIXTURE_SEGMENTS.contains(&s))
}

fn is_test_path(path: &str) -> bool {
    let segs: Vec<&str> = segments(path).collect();
    let Some((file_name, dirs)) = segs.split_last() else {
        return false;
    };
    segs.iter().any(|s| TEST_SEGMENTS.contains(s))
        || dirs.iter().any(|d| is_dotnet_test_project(d))
        || is_test_file_name(file_name)
}

/// True when strictly more than half of `symbol_count` symbols are tests.
pub fn is_test_majority(test_symbols: i64, symbol_count: i64) -> bool {
    symbol_count > 0 && test_symbols * 2 > symbol_count
}

/// Round to `places` decimal places.
pub fn round_to(value: f64, places: i32) -> f64 {
    let factor = 10f64.powi(places);
    (value * factor).round() / factor
}

/// File change risk: churn weighted by production fan-in.
///
/// `risk = (commits / max_commits) * sqrt(callers_prod / max_callers_prod)`,
/// with both maxima taken over production files. Clamped to [0, 1] and
/// rounded to 3 decimals; 0 when either maximum is 0.
pub fn file_risk(commits: i64, callers_prod: i64, max_commits: i64, max_callers_prod: i64) -> f64 {
    if max_commits <= 0 || max_callers_prod <= 0 {
        return 0.0;
    }
    let churn = commits.max(0) as f64 / max_commits as f64;
    let fan_in = callers_prod.max(0) as f64 / max_callers_prod as f64;
    round_to((churn * fan_in.sqrt()).clamp(0.0, 1.0), 3)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn module_of_cases() {
        assert_eq!(module_of("src/db/query.rs"), "db");
        assert_eq!(module_of("src/main.rs"), "root");
        assert_eq!(module_of("main.rs"), "root");
        assert_eq!(module_of("tests/test_x.rs"), "tests");
        assert_eq!(module_of("lib/foo/bar/baz.rb"), "foo");
    }

    #[test]
    fn scope_filter_parse() {
        assert_eq!(ScopeFilter::from_query(None), Some(ScopeFilter::Prod));
        assert_eq!(ScopeFilter::from_query(Some("all")), Some(ScopeFilter::All));
        assert_eq!(ScopeFilter::from_query(Some("tests")), None);
        assert!(!ScopeFilter::All.includes(Scope::Fixture));
    }

    #[test]
    fn symbol_scope_follows_the_symbol_not_the_file_majority() {
        // A Rust `mod tests` inside a production file.
        assert_eq!(symbol_scope("src/db/query.rs", true), Scope::Test);
        // A production function in a file that is mostly tests.
        assert_eq!(
            symbol_scope("src/pipeline/import_resolution.rs", false),
            Scope::Prod
        );
        assert_eq!(
            scope_of("src/pipeline/import_resolution.rs", true),
            Scope::Test
        );
        // Languages whose parsers don't mark tests: the path decides.
        assert_eq!(symbol_scope("tests/test_api.py", false), Scope::Test);
        assert_eq!(symbol_scope("web/src/app.spec.ts", false), Scope::Test);
        assert_eq!(
            symbol_scope("pkg/server/handler_test.go", false),
            Scope::Test
        );
        assert_eq!(symbol_scope("src/app.py", false), Scope::Prod);
        assert_eq!(symbol_scope("spec/models/user_spec.rb", false), Scope::Test);
        assert_eq!(
            symbol_scope("src/test/java/com/acme/FooTest.java", false),
            Scope::Test
        );
        assert_eq!(
            symbol_scope("web/src/__tests__/app.tsx", false),
            Scope::Test
        );
        assert_eq!(
            symbol_scope("MyApp.Tests/OrderTests.cs", false),
            Scope::Test
        );
        assert_eq!(
            symbol_scope("src/MyApp.UnitTests/OrderTests.cs", false),
            Scope::Test
        );
        // A .NET test-project name only counts as a directory, and only with a stem.
        assert_eq!(symbol_scope("src/MyApp/Order.Tests", false), Scope::Prod);
        assert_eq!(symbol_scope("src/.Tests/order.cs", false), Scope::Prod);
        assert_eq!(symbol_scope("src/MyApp/Contest.cs", false), Scope::Prod);
        // Fixtures win over everything.
        assert_eq!(
            symbol_scope("tests/fixtures/repo/app.py", true),
            Scope::Fixture
        );
    }
}
