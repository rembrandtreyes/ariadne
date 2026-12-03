//! `ariadne check` lists the tests whose files load a changed file, when no
//! call reaches what changed: `affected_tests[].via` is `import`.
//!
//! The fixture `tests/fixtures/vitest_imports` imports through the `@/`
//! alias of a tsconfig its own one `extends`, and through a barrel
//! (`src/components/index.ts`) that names one component and passes on
//! another with `export *`. Each change here is to a module-level value, so
//! no function is touched and every test listed is found by import. A
//! barrel adds nothing to the distance: taking `Button` from it is as near
//! as importing `Button.tsx`.

use std::fs;
use std::path::Path;

use ariadne::analysis::check::{self, Report};
use tempfile::TempDir;

const BUTTON_TEST: &str = "src/components/Button.test.tsx";
const TOOLBAR_TEST: &str = "src/__tests__/toolbar.test.tsx";
const CARD_TEST: &str = "src/__tests__/card.test.tsx";
const COMPONENTS_TEST: &str = "src/__tests__/components.test.ts";

fn repo_from(fixture: &str) -> TempDir {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(fixture);
    let dir = tempfile::tempdir().expect("temp dir");
    copy_dir(&source, dir.path());
    let repo = git2::Repository::init(dir.path()).expect("git init");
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
    dir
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

/// Replace `from` with `to` in a file of the working tree.
fn edit(root: &Path, path: &str, from: &str, to: &str) {
    let full = root.join(path);
    let text = fs::read_to_string(&full).expect("read");
    assert!(text.contains(from), "{path} has no `{from}`");
    fs::write(full, text.replacen(from, to, 1)).expect("write");
}

fn checked(root: &Path, path: &str, from: &str, to: &str) -> Report {
    edit(root, path, from, to);
    let report = check::check_repository(root, "HEAD").expect("check");
    assert!(
        report.touched.is_empty(),
        "the change is to a module-level value, not a function: {:?}",
        report.touched
    );
    report
}

/// The tests listed, as (file, name, distance), all found by import.
fn by_import(report: &Report) -> Vec<(&str, &str, u32)> {
    assert!(
        report.affected_tests.iter().all(|t| t.via == "import"),
        "{:?}",
        report.affected_tests
    );
    report
        .affected_tests
        .iter()
        .map(|t| (t.file.as_str(), t.name.as_str(), t.distance))
        .collect()
}

fn files(report: &Report) -> Vec<&str> {
    let mut files: Vec<&str> = report
        .affected_tests
        .iter()
        .map(|t| t.file.as_str())
        .collect();
    files.dedup();
    files
}

#[test]
fn a_test_that_only_renders_a_changed_component_is_listed_by_import() {
    let dir = repo_from("vitest_imports");
    let report = checked(
        dir.path(),
        "src/components/Button.tsx",
        "btn-primary",
        "btn-main",
    );
    assert_eq!(
        by_import(&report),
        [
            (COMPONENTS_TEST, "exports every component", 1),
            (TOOLBAR_TEST, "shows a danger button", 1),
            (BUTTON_TEST, "Button", 1),
        ],
        "the test importing the component, and those taking it from the barrel"
    );
}

#[test]
fn a_test_that_imports_through_an_alias_and_a_barrel_is_listed_by_import() {
    let dir = repo_from("vitest_imports");
    let report = checked(
        dir.path(),
        "src/components/Button.tsx",
        "btn-danger",
        "btn-warning",
    );
    let toolbar = report
        .affected_tests
        .iter()
        .find(|t| t.file == TOOLBAR_TEST)
        .expect("`@/components` is the barrel through the alias of the extended tsconfig");
    assert_eq!((toolbar.via, toolbar.distance), ("import", 1));
}

#[test]
fn a_barrel_passes_on_only_the_names_taken_from_it() {
    let dir = repo_from("vitest_imports");
    let report = checked(
        dir.path(),
        "src/components/Card.tsx",
        "PADDING = 4",
        "PADDING = 8",
    );
    assert_eq!(
        by_import(&report),
        [
            (CARD_TEST, "shows a card", 1),
            (COMPONENTS_TEST, "exports every component", 1),
        ],
        "the toolbar's test takes only `Button` from the barrel, and the button's test \
         imports the button itself"
    );
    assert!(!files(&report).contains(&TOOLBAR_TEST));
    assert!(!files(&report).contains(&BUTTON_TEST));
}

#[test]
fn a_test_that_mocks_a_changed_module_is_listed_by_import() {
    let dir = repo_from("vitest_imports");
    let report = checked(dir.path(), "src/lib/flags.ts", "beta: false", "beta: true");
    assert_eq!(
        by_import(&report),
        [
            ("src/__tests__/actual.test.ts", "keeps the real flags", 1),
            ("src/__tests__/greeting.test.ts", "greets beta users", 1),
            (
                "src/__tests__/lazy.test.ts",
                "loads the flags when asked",
                1
            ),
        ],
        "`vi.importActual`, `vi.mock` and `import()` each name the changed module; \
         the greeting's test would be 2 imports away through `greeting.ts` alone"
    );
}

#[test]
fn a_require_is_an_import_and_a_type_only_import_is_none() {
    let dir = repo_from("vitest_imports");
    let report = checked(dir.path(), "src/lib/legacy.js", "RATE = 2", "RATE = 3");
    assert_eq!(
        by_import(&report),
        [("src/__tests__/legacy.test.js", "doubles", 1)]
    );

    let dir = repo_from("vitest_imports");
    let report = checked(
        dir.path(),
        "src/lib/plans.ts",
        "[\"free\", \"pro\"]",
        "[\"free\", \"pro\", \"team\"]",
    );
    assert!(
        report.affected_tests.is_empty(),
        "`import type` is gone before the test runs: {:?}",
        report.affected_tests
    );
}

#[test]
fn a_test_that_imports_a_changed_file_the_index_does_not_parse_is_listed() {
    let dir = repo_from("vitest_imports");
    let report = checked(dir.path(), "src/locales/en.json", "\"Hi\"", "\"Hello\"");
    assert_eq!(
        by_import(&report),
        [("src/__tests__/copy.test.ts", "greets in English", 1)],
        "`@/locales/en.json` is a file the test imports, though no symbol is in it"
    );
}

#[test]
fn a_step_into_another_package_counts_one_more() {
    // `@shop/cart` takes `format` from the barrel of `@shop/money`, a
    // package of the same workspace. The library's own tests are nearest;
    // the app's test that imports the library is one step further for the
    // package it crosses into, and the app's test of its own module that
    // imports the library is one further still.
    let dir = repo_from("vitest_workspace");
    let report = checked(
        dir.path(),
        "packages/money/src/format.ts",
        "SYMBOL = \"$\"",
        "SYMBOL = \"€\"",
    );
    assert_eq!(
        by_import(&report),
        [
            ("packages/money/__tests__/symbol.test.ts", "is a dollar", 1),
            ("packages/money/src/format.test.ts", "format", 1),
            ("packages/cart/src/price.test.ts", "shows a price", 2),
            ("packages/cart/src/total.test.ts", "adds the prices", 3),
        ],
    );
}

#[test]
fn a_relative_import_is_no_step_into_another_package() {
    // `packages/money/__tests__` has a `package.json` of its own, for the
    // tests' dependencies, and imports `../src/format` by its path. A path
    // names a file, not a package: the test is as near as one beside the
    // code.
    let dir = repo_from("vitest_workspace");
    let report = checked(
        dir.path(),
        "packages/money/src/format.ts",
        "SYMBOL = \"$\"",
        "SYMBOL = \"€\"",
    );
    let symbol = report
        .affected_tests
        .iter()
        .find(|t| t.file == "packages/money/__tests__/symbol.test.ts")
        .expect("the test imports the changed file");
    assert_eq!((symbol.via, symbol.distance), ("import", 1));
}

#[test]
fn a_package_passes_on_only_the_names_taken_from_it() {
    let dir = repo_from("vitest_workspace");
    let report = checked(
        dir.path(),
        "packages/money/src/round.ts",
        "PLACES = 2",
        "PLACES = 3",
    );
    assert!(
        report.affected_tests.is_empty(),
        "the app takes only `format` from the library: {:?}",
        report.affected_tests
    );
}
