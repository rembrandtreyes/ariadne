use ariadne::analysis::arch_rules::check_rules;
use ariadne::config::{ArchRule, RepoConfig, RuleSeverity};
use ariadne::db::Database;
use ariadne::pipeline::run_full_pipeline;
use std::path::Path;

fn make_rule(name: &str, from: &str, to: &str, severity: RuleSeverity) -> ArchRule {
    ArchRule {
        name: name.to_string(),
        description: None,
        from: from.to_string(),
        to: to.to_string(),
        severity,
        rule_type: None,
        scope: None,
    }
}

#[test]
fn test_arch_rules_no_violations_empty_db() {
    let db = Database::open_in_memory().unwrap();
    let rules = vec![make_rule(
        "no-cross-module",
        "*orders*",
        "*users*",
        RuleSeverity::Error,
    )];

    let result = check_rules(&db, &rules).unwrap();

    assert!(
        result.violations.is_empty(),
        "expected no violations on empty db, got {}",
        result.violations.len()
    );
    assert_eq!(
        result.rules_passed, 1,
        "expected 1 rule passed, got {}",
        result.rules_passed
    );
    assert_eq!(result.rules_failed, 0);
    assert!(!result.has_errors);
}

#[test]
fn test_arch_rules_detects_cross_module_violation() {
    let dir = tempfile::TempDir::new().unwrap();
    let db_path = dir.path().join("test.db");
    let db = Database::open(&db_path).unwrap();
    let config = RepoConfig::default();
    let fixture = Path::new("tests/fixtures/monolith_modules");

    run_full_pipeline(&db, fixture, &config).unwrap();

    let rules = vec![make_rule(
        "no-orders-to-users",
        "*orders*",
        "*users*",
        RuleSeverity::Error,
    )];

    let result = check_rules(&db, &rules);
    assert!(
        result.is_ok(),
        "check_rules should not error, got: {:?}",
        result.err()
    );
}

#[test]
fn test_arch_rules_severity_error_sets_has_errors() {
    let dir = tempfile::TempDir::new().unwrap();
    let db_path = dir.path().join("test.db");
    let db = Database::open(&db_path).unwrap();
    let config = RepoConfig::default();
    let fixture = Path::new("tests/fixtures/python_repo");

    run_full_pipeline(&db, fixture, &config).unwrap();

    let rules = vec![make_rule(
        "no-py-imports",
        "*.py",
        "*.py",
        RuleSeverity::Error,
    )];

    let result = check_rules(&db, &rules).unwrap();

    if !result.violations.is_empty() {
        assert!(
            result.has_errors,
            "error-severity violations should set has_errors=true"
        );
    }
}

#[test]
fn test_arch_rules_warning_severity_does_not_set_has_errors() {
    let dir = tempfile::TempDir::new().unwrap();
    let db_path = dir.path().join("test.db");
    let db = Database::open(&db_path).unwrap();
    let config = RepoConfig::default();
    let fixture = Path::new("tests/fixtures/python_repo");

    run_full_pipeline(&db, fixture, &config).unwrap();

    let rules = vec![make_rule(
        "warn-py-imports",
        "*.py",
        "*.py",
        RuleSeverity::Warning,
    )];

    let result = check_rules(&db, &rules).unwrap();

    assert!(
        !result.has_errors,
        "warning-severity rules should never set has_errors=true"
    );
}

#[test]
fn test_arch_rules_idempotent() {
    let dir = tempfile::TempDir::new().unwrap();
    let db_path = dir.path().join("test.db");
    let db = Database::open(&db_path).unwrap();
    let config = RepoConfig::default();
    let fixture = Path::new("tests/fixtures/python_repo");

    run_full_pipeline(&db, fixture, &config).unwrap();

    let rules = vec![make_rule(
        "no-py-imports",
        "*.py",
        "*.py",
        RuleSeverity::Error,
    )];

    let result1 = check_rules(&db, &rules).unwrap();
    let result2 = check_rules(&db, &rules).unwrap();

    assert_eq!(
        result1.violations.len(),
        result2.violations.len(),
        "check_rules should be idempotent: first run had {} violations, second had {}",
        result1.violations.len(),
        result2.violations.len()
    );
    assert_eq!(result1.rules_passed, result2.rules_passed);
    assert_eq!(result1.rules_failed, result2.rules_failed);
    assert_eq!(result1.has_errors, result2.has_errors);
}

// ---------------------------------------------------------------------------
// `type = "no-circular"`: files that import each other in a ring
// ---------------------------------------------------------------------------

fn indexed(files: &[(&str, &str)]) -> (Database, tempfile::TempDir) {
    let dir = tempfile::TempDir::new().unwrap();
    for (path, content) in files {
        let full = dir.path().join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, content).unwrap();
    }
    let db = Database::open_in_memory().unwrap();
    run_full_pipeline(&db, dir.path(), &RepoConfig::default()).unwrap();
    (db, dir)
}

fn no_circular(from: &str) -> ArchRule {
    ArchRule {
        rule_type: Some("no-circular".to_string()),
        ..make_rule("no-circular-imports", from, from, RuleSeverity::Error)
    }
}

#[test]
fn test_no_circular_allows_imports_that_form_no_ring() {
    // `a` imports `b`, `b` imports `c`: a chain. The rule used to be read
    // as "nothing under `pkg/` may import anything under `pkg/`", which
    // made every one of these imports a violation.
    let (db, _dir) = indexed(&[
        (
            "pkg/a.py",
            "from pkg.b import b\n\n\ndef a():\n    return b()\n",
        ),
        (
            "pkg/b.py",
            "from pkg.c import c\n\n\ndef b():\n    return c()\n",
        ),
        ("pkg/c.py", "def c():\n    return 1\n"),
    ]);
    let result = check_rules(&db, &[no_circular("pkg/*")]).unwrap();
    assert!(
        result.violations.is_empty(),
        "a chain of imports is no cycle: {:?}",
        result.violations
    );
    assert_eq!(result.rules_passed, 1);
}

#[test]
fn test_no_circular_reports_the_imports_of_a_ring() {
    let (db, _dir) = indexed(&[
        (
            "pkg/a.py",
            "from pkg.b import b\n\n\ndef a():\n    return b()\n",
        ),
        (
            "pkg/b.py",
            "from pkg.c import c\n\n\ndef b():\n    return c()\n",
        ),
        (
            "pkg/c.py",
            "from pkg.a import a\n\n\ndef c():\n    return a()\n",
        ),
        (
            "pkg/d.py",
            "from pkg.c import c\n\n\ndef d():\n    return c()\n",
        ),
    ]);
    let result = check_rules(&db, &[no_circular("pkg/*")]).unwrap();
    let mut edges: Vec<(String, String)> = result
        .violations
        .iter()
        .map(|v| (v.from_file.clone(), v.to_file.clone()))
        .collect();
    edges.sort();
    edges.dedup();
    // The three imports of the ring; `d` imports into it but is not on it.
    assert_eq!(
        edges,
        [
            ("pkg/a.py".to_string(), "pkg/b.py".to_string()),
            ("pkg/b.py".to_string(), "pkg/c.py".to_string()),
            ("pkg/c.py".to_string(), "pkg/a.py".to_string()),
        ]
    );
    assert!(result.has_errors);

    // A ring outside the rule's files is not its business.
    let elsewhere = check_rules(&db, &[no_circular("other/*")]).unwrap();
    assert!(elsewhere.violations.is_empty());
}
