//! `ariadne check` on TypeScript projects tested with vitest or jest.
//!
//! Each test copies a fixture project under `tests/fixtures/` into a new git
//! repository, commits it as the base, changes the working tree and asks
//! for the verdict. The fixtures keep their tests in `__tests__/` and import
//! the code under test through the `@/` alias of their `tsconfig.json`.

use std::fs;
use std::path::Path;

use ariadne::analysis::check::{self, Report, Verdict};
use tempfile::TempDir;

/// A repository holding a copy of `tests/fixtures/<fixture>`, committed.
fn repo_from(fixture: &str) -> TempDir {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(fixture);
    let dir = tempfile::tempdir().expect("temp dir");
    copy_dir(&source, dir.path());
    commit_all(dir.path());
    dir
}

/// Make the files under `root` a repository's first commit.
fn commit_all(root: &Path) {
    let repo = git2::Repository::init(root).expect("git init");
    let mut index = repo.index().expect("index");
    index
        .add_all(["*"], git2::IndexAddOption::DEFAULT, None)
        .expect("add");
    index.write().expect("write index");
    let tree = repo
        .find_tree(index.write_tree().expect("tree"))
        .expect("find tree");
    let who = git2::Signature::now("Test", "test@example.invalid").expect("signature");
    repo.commit(Some("HEAD"), &who, &who, "base", &tree, &[])
        .expect("commit");
}

fn copy_dir(from: &Path, to: &Path) {
    for entry in fs::read_dir(from).expect("read fixture") {
        let entry = entry.expect("entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("type").is_dir() {
            fs::create_dir_all(&target).expect("mkdir");
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).expect("copy");
        }
    }
}

fn write(root: &Path, path: &str, content: &str) {
    let full = root.join(path);
    fs::create_dir_all(full.parent().expect("parent")).expect("create dir");
    fs::write(full, content).expect("write file");
}

/// Replace `from` with `to` in a file of the working tree.
fn edit(root: &Path, path: &str, from: &str, to: &str) {
    let full = root.join(path);
    let text = fs::read_to_string(&full).expect("read");
    assert!(text.contains(from), "{path} has no `{from}`");
    fs::write(full, text.replacen(from, to, 1)).expect("write");
}

fn verdict_of(dir: &TempDir) -> Report {
    check::check_repository(dir.path(), "HEAD").expect("check")
}

/// The tests to run, as (file, name, distance).
/// The tests found through calls.
fn tests_of(report: &Report) -> Vec<(&str, &str, u32)> {
    report
        .affected_tests
        .iter()
        .filter(|t| t.via == "call")
        .map(|t| (t.file.as_str(), t.name.as_str(), t.distance))
        .collect()
}

/// The tests found through imports, which come after those found through
/// calls.
fn tests_by_import(report: &Report) -> Vec<(&str, &str, u32)> {
    let first = report
        .affected_tests
        .iter()
        .position(|t| t.via == "import")
        .unwrap_or(report.affected_tests.len());
    assert!(
        report.affected_tests[first..]
            .iter()
            .all(|t| t.via == "import"),
        "a test found by call listed after one found by import"
    );
    report.affected_tests[first..]
        .iter()
        .map(|t| (t.file.as_str(), t.name.as_str(), t.distance))
        .collect()
}

fn risk_reasons<'r>(report: &'r Report, file: &str) -> &'r [String] {
    &report
        .risks
        .iter()
        .find(|r| r.file == file)
        .unwrap_or_else(|| panic!("no risk entry for {file}: {:?}", report.risks))
        .reasons
}

// ---------------------------------------------------------------------------
// vitest
// ---------------------------------------------------------------------------

const VITEST_MATH_TEST: &str = "src/__tests__/math.test.ts";

#[test]
fn vitest_a_changed_function_lists_the_test_that_calls_it() {
    let dir = repo_from("vitest_app");
    edit(
        dir.path(),
        "src/lib/math.ts",
        "return a + b;",
        "return b + a;",
    );

    let report = verdict_of(&dir);
    assert_eq!(report.verdict, Verdict::Pass, "{:?}", report.findings);
    assert_eq!(
        tests_of(&report),
        [
            (VITEST_MATH_TEST, "adds two numbers", 1),
            ("src/__tests__/cart.spec.ts", "totals a cart", 2),
        ],
        "the test calling `add` through `@/lib/math`, then the one calling it through `total`"
    );
    let reasons = risk_reasons(&report, "src/lib/math.ts");
    assert!(
        !reasons.iter().any(|r| r.contains("no test reaches")),
        "{reasons:?}"
    );
}

#[test]
fn vitest_a_function_reached_through_a_test_helper_lists_the_test() {
    let dir = repo_from("vitest_app");
    edit(
        dir.path(),
        "src/lib/math.ts",
        "return a * b;",
        "return b * a;",
    );

    let report = verdict_of(&dir);
    assert_eq!(
        tests_of(&report),
        [(VITEST_MATH_TEST, "squares %i", 2)],
        "`it.each` calls the helper `square`, which calls `multiply`"
    );
    assert_eq!(
        tests_by_import(&report),
        [("src/__tests__/cart.spec.ts", "totals a cart", 2)],
        "no call reaches `multiply` from the cart's test, but it imports the cart, \
         which imports the changed file"
    );
    assert_eq!(report.touched[0].callers, 1, "the helper calls it");
}

#[test]
fn vitest_a_function_no_test_reaches_lists_none() {
    let dir = repo_from("vitest_app");
    edit(
        dir.path(),
        "src/lib/math.ts",
        "return a / b;",
        "return a / b / 1;",
    );

    let report = verdict_of(&dir);
    assert!(tests_of(&report).is_empty(), "{:?}", tests_of(&report));
    // No call reaches `divide`, but the tests that load its file run it.
    assert_eq!(
        tests_by_import(&report),
        [
            (VITEST_MATH_TEST, "math", 1),
            ("src/__tests__/cart.spec.ts", "totals a cart", 2),
        ]
    );
    let reasons = risk_reasons(&report, "src/lib/math.ts");
    assert!(
        reasons.iter().any(|r| r == "no test reaches what changed"),
        "{reasons:?}"
    );
}

#[test]
fn vitest_a_changed_test_file_is_listed_as_changed_itself() {
    let dir = repo_from("vitest_app");
    // Only an import line changes: no test function's lines.
    edit(
        dir.path(),
        VITEST_MATH_TEST,
        "import { add, multiply } from \"@/lib/math\";",
        "import { multiply, add } from \"@/lib/math\";",
    );

    let report = verdict_of(&dir);
    assert_eq!(tests_of(&report), [(VITEST_MATH_TEST, "math", 0)]);
}

#[test]
fn vitest_a_change_inside_a_test_lists_that_test_at_distance_zero() {
    let dir = repo_from("vitest_app");
    edit(dir.path(), VITEST_MATH_TEST, "toBe(3)", "toEqual(3)");

    let report = verdict_of(&dir);
    let tests = tests_of(&report);
    assert!(
        tests.contains(&(VITEST_MATH_TEST, "adds two numbers", 0)),
        "{tests:?}"
    );
    assert!(tests.iter().all(|t| t.2 == 0), "{tests:?}");
}

// ---------------------------------------------------------------------------
// jest
// ---------------------------------------------------------------------------

const JEST_TEST: &str = "src/cart/__tests__/pricing.test.ts";

#[test]
fn jest_a_changed_function_lists_the_test_that_calls_it() {
    let dir = repo_from("jest_app");
    edit(
        dir.path(),
        "src/cart/pricing.ts",
        "return total - (total * percent) / 100;",
        "return total * (1 - percent / 100);",
    );

    let report = verdict_of(&dir);
    assert_eq!(report.verdict, Verdict::Pass, "{:?}", report.findings);
    assert_eq!(tests_of(&report), [(JEST_TEST, "applies a discount", 1)]);
}

#[test]
fn jest_a_method_reached_through_a_test_helper_lists_the_test() {
    let dir = repo_from("jest_app");
    edit(
        dir.path(),
        "src/cart/cart.ts",
        "this.lines.push(line);",
        "this.lines = [...this.lines, line];",
    );

    let report = verdict_of(&dir);
    assert_eq!(
        tests_of(&report),
        [(JEST_TEST, "totals to %d", 2)],
        "`cartOf` calls `Cart.add`"
    );
}

#[test]
fn jest_skipped_tests_are_tests_and_unreached_functions_list_none() {
    let dir = repo_from("jest_app");
    edit(
        dir.path(),
        "src/cart/pricing.ts",
        "return Math.round(amount * 100) / 100;",
        "return Math.round(amount * 100) / 100.0;",
    );
    edit(
        dir.path(),
        "src/cart/pricing.ts",
        "return `$${amount.toFixed(2)}`;",
        "return `$ ${amount.toFixed(2)}`;",
    );

    let report = verdict_of(&dir);
    let tests = tests_of(&report);
    // `roundCents` is called by `test.skip(…)` and, through `Cart.total`,
    // by the `describe.each` test; `formatPrice` by nothing.
    assert_eq!(
        tests,
        [
            (JEST_TEST, "rounds half up", 1),
            (JEST_TEST, "totals to %d", 2),
        ]
    );
    let names: Vec<&str> = report.touched.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["roundCents", "formatPrice"]);
}

#[test]
fn jest_test_names_nest_under_their_suites() {
    let dir = repo_from("jest_app");
    let db = ariadne::db::Database::open_in_memory().expect("db");
    ariadne::commands::index::build_index(&db, dir.path()).expect("index");
    let mut stmt = db
        .conn()
        .prepare(
            "SELECT s.qualified_name, s.decorators FROM symbols s JOIN files f ON f.id = s.file_id
             WHERE f.path = ?1 AND s.kind = 'function' ORDER BY s.line_start",
        )
        .expect("prepare");
    let rows: Vec<(String, bool)> = stmt
        .query_map([JEST_TEST], |row| {
            let decorators: String = row.get(1)?;
            Ok((row.get(0)?, decorators.contains("\"test_fn\"")))
        })
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("rows");
    assert_eq!(
        rows,
        [
            ("cartOf".to_string(), false),
            ("pricing".to_string(), true),
            ("pricing > applies a discount".to_string(), true),
            ("pricing > a cart of %d and %d".to_string(), true),
            (
                "pricing > a cart of %d and %d > totals to %d".to_string(),
                true
            ),
            ("pricing > rounds half up".to_string(), true),
        ],
        "`test.todo` has no function to run"
    );
}

// ---------------------------------------------------------------------------
// Re-exports
// ---------------------------------------------------------------------------

const SLUG: &str = "export function slugify(text: string): string {\n  \
                    return text.trim().toLowerCase().split(/\\s+/).join(\"-\");\n}\n";

/// The verdict after `slugify` moves to `src/text/slug.ts` and
/// `src/strings.ts` becomes `strings`; the test is left as it was.
fn after_move(strings: &str, slug: &str) -> Report {
    let dir = repo_from("ts_reexports");
    write(dir.path(), "src/text/slug.ts", slug);
    write(dir.path(), "src/strings.ts", strings);
    verdict_of(&dir)
}

fn assert_passes(report: &Report, form: &str) {
    assert_eq!(
        report.verdict,
        Verdict::Pass,
        "{form}: {:?}",
        report.findings
    );
}

#[test]
fn a_moved_function_imported_and_exported_again_passes() {
    let report = after_move(
        "import { slugify } from \"./text/slug\";\nexport { slugify };\n",
        SLUG,
    );
    assert_passes(&report, "import { f } from …; export { f }");
}

#[test]
fn a_moved_function_re_exported_from_passes() {
    let report = after_move("export { slugify } from \"./text/slug\";\n", SLUG);
    assert_passes(&report, "export { f } from …");
}

#[test]
fn a_moved_function_re_exported_under_its_old_name_passes() {
    let report = after_move(
        "export { toSlug as slugify } from \"./text/slug\";\n",
        &SLUG.replace("slugify", "toSlug"),
    );
    assert_passes(&report, "export { f as g } from …");
}

#[test]
fn a_moved_function_re_exported_by_a_star_passes() {
    let report = after_move("export * from \"./text/slug\";\n", SLUG);
    assert_passes(&report, "export * from …");
}

#[test]
fn a_moved_function_behind_a_namespace_re_export_passes() {
    let dir = repo_from("ts_reexports");
    fs::remove_file(dir.path().join("src/format/index.ts")).expect("remove");
    write(
        dir.path(),
        "src/text/case.ts",
        "export function titleCase(text: string): string {\n  \
         return text.replace(/\\b\\w/g, (letter) => letter.toUpperCase());\n}\n",
    );
    write(
        dir.path(),
        "src/lib.ts",
        "export * as format from \"./text/case\";\n",
    );
    let report = verdict_of(&dir);
    assert_passes(&report, "export * as ns from …");
}

#[test]
fn a_removed_function_nothing_re_exports_still_blocks() {
    // Moved, but `strings.ts` no longer exports it: the test's import and
    // call are broken.
    let report = after_move("export {};\n", SLUG);
    assert_eq!(report.verdict, Verdict::Block);
    let broken = report
        .findings
        .iter()
        .find(|f| f.rule == "broken-callers")
        .expect("a broken-callers finding");
    assert!(broken.message.contains("`slugify`"), "{}", broken.message);
    assert_eq!(
        broken
            .related
            .first()
            .map(|p| (p.file.as_str(), p.name.as_str())),
        Some(("src/__tests__/strings.test.ts", "slugifies"))
    );
}

#[test]
fn a_star_re_export_of_a_module_without_the_function_still_blocks() {
    let report = after_move(
        "export * from \"./text/slug\";\n",
        &SLUG.replace("slugify", "kebabCase"),
    );
    assert_eq!(report.verdict, Verdict::Block, "{:?}", report.findings);
}

#[test]
fn an_import_used_but_not_exported_again_still_blocks() {
    // `strings.ts` imports the moved function for itself and does not
    // export it: importing it from there no longer compiles.
    let report = after_move(
        "import { slugify } from \"./text/slug\";\n\nexport const slug = (t: string) => slugify(t);\n",
        SLUG,
    );
    assert_eq!(report.verdict, Verdict::Block, "{:?}", report.findings);
}

// ---------------------------------------------------------------------------
// Parse errors
// ---------------------------------------------------------------------------

#[test]
fn a_vitest_mock_factory_is_not_a_parse_error() {
    let dir = repo_from("vitest_app");
    edit(
        dir.path(),
        VITEST_MATH_TEST,
        "describe(\"math\", () => {",
        "describe(\"math\", () => {\n  it.skip(\"waits\", async () => {\n    await vi.importActual<typeof import(\"@/lib/cart\")>(\"@/lib/cart\");\n  });",
    );
    let report = verdict_of(&dir);
    assert!(
        !report.findings.iter().any(|f| f.rule == "parse-errors"),
        "{:?}",
        report.findings
    );
}

#[test]
fn a_parse_error_is_reported_at_its_line() {
    let dir = repo_from("vitest_app");
    edit(
        dir.path(),
        "src/lib/math.ts",
        "export function divide(a: number, b: number): number {",
        "export function divide(a: number, b: number: number {",
    );
    let report = verdict_of(&dir);
    let finding = report
        .findings
        .iter()
        .find(|f| f.rule == "parse-errors")
        .expect("a parse-errors finding");
    assert_eq!(finding.line, Some(9), "{}", finding.message);
    assert!(finding.message.contains("line 9"), "{}", finding.message);
}

// ---------------------------------------------------------------------------
// Many tests
// ---------------------------------------------------------------------------

#[test]
fn every_test_file_a_change_reaches_is_listed_past_the_cap() {
    // 250 tests in one file call `f`; two other files hold one test each,
    // one at the same distance and one further away. Past the nearest 200
    // tests, each further file is still named by its nearest test.
    let mut many = String::from("import { f } from \"../f\";\n\ndescribe(\"many\", () => {\n");
    for i in 0..250 {
        many.push_str(&format!("  it(\"case {i:03}\", () => {{ f(); }});\n"));
    }
    many.push_str("});\n");
    let dir = tempfile::tempdir().expect("temp dir");
    for (path, content) in [
        ("src/f.ts", "export function f(): number {\n  return 1;\n}\n"),
        ("src/__tests__/a.test.ts", many.as_str()),
        (
            "src/__tests__/b.test.ts",
            "import { f } from \"../f\";\nconst g = () => f();\nit(\"through a helper\", () => { g(); });\n",
        ),
        (
            "src/__tests__/c.test.ts",
            "import { f } from \"../f\";\nit(\"directly\", () => { f(); });\n",
        ),
    ] {
        write(dir.path(), path, content);
    }
    commit_all(dir.path());
    edit(dir.path(), "src/f.ts", "return 1;", "return 2;");

    let report = verdict_of(&dir);
    let mut files: Vec<&str> = report
        .affected_tests
        .iter()
        .map(|t| t.file.as_str())
        .collect();
    files.dedup();
    assert_eq!(
        files,
        [
            "src/__tests__/a.test.ts",
            "src/__tests__/c.test.ts",
            "src/__tests__/b.test.ts"
        ],
        "nearest first, every file named"
    );
    // `describe("many")` calls nothing itself: its tests call `f`.
    assert_eq!(report.affected_tests.len(), 202);
    assert_eq!(report.affected_tests_omitted, 50);
    let distances: Vec<u32> = report.affected_tests.iter().map(|t| t.distance).collect();
    assert!(distances.windows(2).all(|w| w[0] <= w[1]), "{distances:?}");
}

#[test]
fn a_function_reached_through_a_nested_helper_passed_by_name_lists_the_test() {
    // `label` calls `describe`, and nothing calls `label`: `run` passes it
    // to `map` by name. It runs when `run` does, so the test of `run` is
    // reached.
    let dir = tempfile::tempdir().expect("temp dir");
    for (path, content) in [
        (
            "src/describe.ts",
            "export function describeItem(id: string): string {\n  return `item ${id}`;\n}\n",
        ),
        (
            "src/run.ts",
            "import { describeItem } from \"./describe\";\n\n\
             export function run(ids: string[]): string[] {\n\
             \x20 const label = (id: string) => describeItem(id);\n\
             \x20 return ids.map(label);\n}\n",
        ),
        (
            "src/__tests__/run.test.ts",
            "import { run } from \"../run\";\n\ntest(\"labels every id\", () => {\n  expect(run([\"a\"])).toEqual([\"item a\"]);\n});\n",
        ),
    ] {
        write(dir.path(), path, content);
    }
    commit_all(dir.path());
    edit(
        dir.path(),
        "src/describe.ts",
        "`item ${id}`",
        "`Item ${id}`",
    );

    let report = verdict_of(&dir);
    assert_eq!(
        tests_of(&report),
        [("src/__tests__/run.test.ts", "labels every id", 3)],
        "describeItem <- label <- run <- the test"
    );
    assert_eq!(
        report.touched[0].callers, 1,
        "the nested helper is the one function that calls it"
    );
}

#[test]
fn callers_are_counted_apart_from_the_tests_that_call() {
    // `price` is called by 12 tests and by two functions of the app.
    let dir = repo_from("vitest_callers");
    edit(
        dir.path(),
        "src/price.ts",
        "toFixed(2)",
        "toFixed(2).padStart(5)",
    );

    let report = verdict_of(&dir);
    let touched = report
        .touched
        .iter()
        .find(|t| t.name == "price")
        .expect("`price` is touched");
    assert_eq!(touched.callers, 14);
    assert_eq!(
        touched.callers_outside_change, 14,
        "kept as it was: tests included"
    );
    assert_eq!(touched.callers_outside_change_non_test, 2);
    assert_eq!(touched.test_callers, 12);

    // 14 callers would pass the `many callers` mark; the 2 that are not
    // tests do not.
    let risk = report
        .risks
        .iter()
        .find(|r| r.file == "src/price.ts")
        .expect("a risk for the changed file");
    assert_eq!(risk.level, "low", "{:?}", risk.reasons);
    assert!(
        !report.findings.iter().any(|f| f.rule == "file-risk"),
        "{:?}",
        report.findings
    );
}
