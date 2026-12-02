//! Which symbols are test functions.
//!
//! `is_test` marks test code: anything the test runner compiles only for
//! tests. The `test_fn` decorator marks the functions the runner actually
//! invokes. "Which tests should I run?" needs the second, and needs it in
//! every language that has a convention for it.

use std::collections::BTreeMap;
use std::fs;

use ariadne::config::RepoConfig;
use ariadne::db::Database;
use ariadne::pipeline::run_full_pipeline;

/// name -> (is_test, is a test function)
fn flags(files: &[(&str, &str)]) -> BTreeMap<String, (bool, bool)> {
    let dir = tempfile::tempdir().expect("temp dir");
    for (path, content) in files {
        let full = dir.path().join(path);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::write(full, content).unwrap();
    }
    let db = Database::open_in_memory().expect("in-memory db");
    run_full_pipeline(&db, dir.path(), &RepoConfig::default()).expect("pipeline");
    let mut stmt = db
        .conn()
        .prepare(
            "SELECT name, is_test, decorators FROM symbols WHERE kind IN ('function', 'method')",
        )
        .unwrap();
    let rows = stmt
        .query_map([], |row| {
            let decorators: String = row.get::<_, Option<String>>(2)?.unwrap_or_default();
            Ok((
                row.get::<_, String>(0)?,
                (row.get::<_, bool>(1)?, decorators.contains("test_fn")),
            ))
        })
        .unwrap();
    rows.map(Result::unwrap).collect()
}

#[test]
fn rust_test_functions_are_told_from_helpers_in_test_modules() {
    let f = flags(&[(
        "src/lib.rs",
        "pub fn real() {}\n\
         #[cfg(test)]\n\
         mod tests {\n\
         \x20   fn helper() {}\n\
         \x20   #[test]\n\
         \x20   fn plain() { helper(); }\n\
         \x20   #[tokio::test]\n\
         \x20   async fn with_runtime() {}\n\
         \x20   #[crate::test]\n\
         \x20   #[should_panic(\n\
         \x20       expected = \"no\"\n\
         \x20   )]\n\
         \x20   async fn custom_macro() {}\n\
         \x20   #[rstest]\n\
         \x20   fn parametrised() {}\n\
         }\n",
    )]);
    assert_eq!(f["real"], (false, false));
    // Test code, but not something the runner invokes.
    assert_eq!(f["helper"], (true, false));
    for name in ["plain", "with_runtime", "custom_macro", "parametrised"] {
        assert_eq!(f[name], (true, true), "{name}");
    }
}

#[test]
fn python_test_functions_follow_the_naming_convention() {
    let f = flags(&[
        (
            "pkg/core.py",
            "def test_me_not():\n    pass\n\ndef build():\n    pass\n",
        ),
        (
            "tests/test_core.py",
            "def helper():\n    pass\n\n\
             def test_builds():\n    helper()\n\n\
             class CoreTests:\n\
             \x20   def setUp(self):\n        pass\n\
             \x20   def test_method(self):\n        pass\n",
        ),
        ("pkg/tests.py", "def test_in_tests_module():\n    pass\n"),
    ]);
    // A `test_` name outside a test module is an ordinary function.
    assert_eq!(f["test_me_not"], (false, false));
    assert_eq!(f["build"], (false, false));
    assert_eq!(f["test_builds"], (true, true));
    assert_eq!(f["test_method"], (true, true));
    assert_eq!(f["test_in_tests_module"], (true, true));
    // In a test module, but not a test.
    assert_eq!(f["helper"], (true, false));
    assert_eq!(f["setUp"], (true, false));
}

#[test]
fn go_test_functions_follow_the_naming_convention() {
    let f = flags(&[
        (
            "pkg/core.go",
            "package pkg\n\nfunc Build() {}\n\nfunc TestNotATest() {}\n",
        ),
        (
            "pkg/core_test.go",
            "package pkg\n\nimport \"testing\"\n\n\
             func helper() {}\n\n\
             func TestBuild(t *testing.T) { helper() }\n\n\
             func BenchmarkBuild(b *testing.B) {}\n",
        ),
    ]);
    assert_eq!(f["Build"], (false, false));
    assert_eq!(f["TestNotATest"], (false, false));
    assert_eq!(f["TestBuild"], (true, true));
    assert_eq!(f["BenchmarkBuild"], (true, true));
    assert_eq!(f["helper"], (true, false));
}

#[test]
fn javascript_and_typescript_tests_follow_the_runner_conventions() {
    let f = flags(&[
        (
            "src/math.ts",
            "export function add(a: number, b: number) { return a + b; }\n\
             // A file that is not a test file declares no tests.\n\
             it(\"looks like a test\", () => add(1, 2));\n",
        ),
        (
            "src/math.test.ts",
            "import { add } from './math';\n\
             function twice(n: number) { return add(n, n); }\n\
             describe('math', () => {\n\
             \x20 it('adds', () => { add(1, 2); });\n\
             \x20 it.only('doubles', () => { twice(2); });\n\
             \x20 test.concurrent.each([[1]])('each %i', (n) => { add(n, n); });\n\
             \x20 it.todo('subtracts');\n\
             });\n",
        ),
        (
            "src/__tests__/format.ts",
            "test.skipIf(process.env.CI)('formats', function () {});\n",
        ),
        ("lib/parse.spec.mjs", "describe.skip('parses', () => {});\n"),
        ("lib/run.spec.cts", "xit('runs', async () => {});\n"),
        ("src/testing.ts", "export function testHelper() {}\n"),
    ]);
    assert_eq!(f["add"], (false, false));
    assert_eq!(f["looks like a test"], (false, false));
    assert_eq!(f["testHelper"], (false, false));
    // In a test file, but not something the runner invokes.
    assert_eq!(f["twice"], (true, false));
    for name in [
        "math", "adds", "doubles", "each %i", "formats", "parses", "runs",
    ] {
        assert_eq!(f[name], (true, true), "{name}");
    }
    assert!(!f.contains_key("subtracts"), "`it.todo` runs nothing");
}
