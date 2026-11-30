//! `ariadne check`: one verdict for a change.
//!
//! Each test builds a small git repository, commits a base, changes the
//! working tree and asks for the verdict of that change against the base.

use std::fs;
use std::path::Path;

use ariadne::analysis::check::{self, Report, Verdict};
use tempfile::TempDir;

/// A repository with `files` committed as its first commit.
fn repo(files: &[(&str, &str)]) -> TempDir {
    let dir = tempfile::tempdir().expect("temp dir");
    write(dir.path(), files);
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

fn write(root: &Path, files: &[(&str, &str)]) {
    for (path, content) in files {
        let full = root.join(path);
        fs::create_dir_all(full.parent().expect("parent")).expect("create dir");
        fs::write(full, content).expect("write file");
    }
}

/// The verdict of the working tree against the last commit.
fn verdict_of(dir: &TempDir) -> Report {
    check::check_repository(dir.path(), "HEAD").expect("check")
}

fn rules_of(report: &Report) -> Vec<&str> {
    report.findings.iter().map(|f| f.rule).collect()
}

const LIB: &str = "def helper():\n    return 1\n\n\ndef unused():\n    return 2\n";
const APP: &str = "from lib import helper\n\n\ndef run():\n    return helper()\n";
const TESTS: &str = "from app import run\n\n\ndef test_run():\n    assert run() == 1\n";
const BASE: &[(&str, &str)] = &[
    ("lib.py", LIB),
    ("app.py", APP),
    ("tests/test_app.py", TESTS),
];

#[test]
fn nothing_changed_passes() {
    let dir = repo(BASE);
    let report = verdict_of(&dir);
    assert_eq!(report.verdict, Verdict::Pass);
    assert_eq!(report.changed_files, 0);
    assert!(report.findings.is_empty());
}

#[test]
fn a_change_inside_a_function_passes_and_names_what_it_reaches() {
    let dir = repo(BASE);
    write(
        dir.path(),
        &[(
            "lib.py",
            "def helper():\n    return 1 + 0\n\n\ndef unused():\n    return 2\n",
        )],
    );

    let report = verdict_of(&dir);
    assert_eq!(report.verdict, Verdict::Pass, "{:?}", report.findings);
    assert_eq!(report.changed_files, 1);
    let touched: Vec<&str> = report.touched.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(touched, ["helper"], "only the function whose lines changed");
    assert_eq!(report.touched[0].callers, 1);
    assert_eq!(report.touched[0].callers_outside_change, 1);
    assert_eq!(report.touched[0].reach, 2, "run and test_run");

    // Tests to run, nearest first.
    let tests: Vec<(&str, u32)> = report
        .affected_tests
        .iter()
        .map(|t| (t.name.as_str(), t.distance))
        .collect();
    assert_eq!(tests, [("test_run", 2)]);
}

#[test]
fn removing_a_function_that_is_still_called_blocks() {
    let dir = repo(BASE);
    // `helper` goes; `app.py` still imports and calls it.
    write(dir.path(), &[("lib.py", "def unused():\n    return 2\n")]);

    let report = verdict_of(&dir);
    assert_eq!(report.verdict, Verdict::Block);
    let broken = report
        .findings
        .iter()
        .find(|f| f.rule == "broken-callers")
        .expect("a broken-callers finding");
    assert_eq!(broken.level, Verdict::Block);
    assert!(broken.message.contains("`helper`"), "{}", broken.message);
    let callers: Vec<(&str, &str)> = broken
        .related
        .iter()
        .map(|p| (p.file.as_str(), p.name.as_str()))
        .collect();
    assert_eq!(callers, [("app.py", "run")]);
}

#[test]
fn renaming_a_function_and_its_callers_does_not_block() {
    let dir = repo(BASE);
    write(
        dir.path(),
        &[
            (
                "lib.py",
                "def helper_v2():\n    return 1\n\n\ndef unused():\n    return 2\n",
            ),
            (
                "app.py",
                "from lib import helper_v2\n\n\ndef run():\n    return helper_v2()\n",
            ),
        ],
    );
    let report = verdict_of(&dir);
    assert!(
        !rules_of(&report).contains(&"broken-callers"),
        "every caller was updated: {:?}",
        report.findings
    );
    assert_ne!(report.verdict, Verdict::Block);
}

#[test]
fn renaming_a_function_and_missing_a_caller_blocks() {
    let dir = repo(&[
        ("lib.py", LIB),
        ("app.py", APP),
        (
            "jobs.py",
            "from lib import helper\n\n\ndef nightly():\n    return helper()\n",
        ),
    ]);
    // `app.py` is updated; `jobs.py` is forgotten.
    write(
        dir.path(),
        &[
            (
                "lib.py",
                "def helper_v2():\n    return 1\n\n\ndef unused():\n    return 2\n",
            ),
            (
                "app.py",
                "from lib import helper_v2\n\n\ndef run():\n    return helper_v2()\n",
            ),
        ],
    );
    let report = verdict_of(&dir);
    assert_eq!(report.verdict, Verdict::Block);
    let broken = report
        .findings
        .iter()
        .find(|f| f.rule == "broken-callers")
        .expect("a broken-callers finding");
    let callers: Vec<&str> = broken.related.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(callers, ["nightly"], "only the caller that was missed");
}

const BOX: &str = "class Alpha:\n    def send(self):\n        return 1\n\n\nclass Beta:\n    def send(self):\n        return 2\n";
const BOX_RENAMED: &str = "class Alpha:\n    def send_now(self):\n        return 1\n\n\nclass Beta:\n    def send(self):\n        return 2\n";
/// `a.send()` is Alpha's; whose `other.send()` is cannot be read from the source.
const USES_BOTH: &str =
    "from box import Alpha\n\n\ndef run(other):\n    a = Alpha()\n    return a.send() + other.send()\n";

#[test]
fn a_caller_that_also_calls_a_namesake_is_not_broken_by_a_complete_rename() {
    let dir = repo(&[("box.py", BOX), ("app.py", USES_BOTH)]);
    // Alpha's method is renamed and its one call with it. The call that
    // remains by the old name was never known to be Alpha's.
    write(
        dir.path(),
        &[
            ("box.py", BOX_RENAMED),
            (
                "app.py",
                "from box import Alpha\n\n\ndef run(other):\n    a = Alpha()\n    return a.send_now() + other.send()\n",
            ),
        ],
    );
    let report = verdict_of(&dir);
    assert!(
        !rules_of(&report).contains(&"broken-callers"),
        "the rename is complete: {:?}",
        report.findings
    );
    assert_ne!(report.verdict, Verdict::Block);
}

#[test]
fn a_call_left_behind_beside_a_namesake_still_blocks() {
    let dir = repo(&[("box.py", BOX), ("app.py", USES_BOTH)]);
    // The method is renamed; its caller is not touched.
    write(dir.path(), &[("box.py", BOX_RENAMED)]);
    let report = verdict_of(&dir);
    assert_eq!(report.verdict, Verdict::Block, "{:?}", report.findings);
    let broken = report
        .findings
        .iter()
        .find(|f| f.rule == "broken-callers")
        .expect("a broken-callers finding");
    let callers: Vec<&str> = broken.related.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(callers, ["run"]);
}

const RUST_LIB: &str = "mod util;\nmod context;\n";
const RUST_UTIL: &str =
    "pub fn read_json() -> u32 {\n    1\n}\n\npub fn exists() -> bool {\n    true\n}\n";
const RUST_CONTEXT: &str = "use crate::util::{exists, read_json};\n\npub fn load() -> u32 {\n    if exists() {\n        read_json()\n    } else {\n        0\n    }\n}\n";
const RUST_UTIL_RENAMED: &str =
    "pub fn load_json() -> u32 {\n    1\n}\n\npub fn exists() -> bool {\n    true\n}\n";

#[test]
fn a_use_left_behind_by_a_rename_blocks() {
    let dir = repo(&[
        ("src/lib.rs", RUST_LIB),
        ("src/util.rs", RUST_UTIL),
        ("src/context.rs", RUST_CONTEXT),
    ]);
    // The function and its call are renamed; the `use` still names it.
    write(
        dir.path(),
        &[
            ("src/util.rs", RUST_UTIL_RENAMED),
            (
                "src/context.rs",
                "use crate::util::{exists, read_json};\n\npub fn load() -> u32 {\n    if exists() {\n        crate::util::load_json()\n    } else {\n        0\n    }\n}\n",
            ),
        ],
    );
    let report = verdict_of(&dir);
    assert_eq!(report.verdict, Verdict::Block, "{:?}", report.findings);
    let broken = report
        .findings
        .iter()
        .find(|f| f.rule == "broken-callers")
        .expect("a broken-callers finding");
    assert!(broken.message.contains("import"), "{}", broken.message);
    let at: Vec<(&str, u32)> = broken
        .related
        .iter()
        .map(|p| (p.file.as_str(), p.line))
        .collect();
    assert_eq!(at, [("src/context.rs", 1)], "the `use` line");
}

/// The same in a workspace, with the name on its own line of a `use` list:
/// the finding points at that line.
#[test]
fn a_use_left_behind_in_a_workspace_crate_blocks_at_its_line() {
    let context = "use crate::util::{\n    exists,\n    read_json,\n};\n\npub fn load() -> u32 {\n    if exists() {\n        read_json()\n    } else {\n        0\n    }\n}\n";
    let dir = repo(&[
        ("Cargo.toml", "[workspace]\nmembers = [\"crates/*\"]\n"),
        (
            "crates/ctx/Cargo.toml",
            "[package]\nname = \"ctx\"\nversion = \"0.1.0\"\n",
        ),
        ("crates/ctx/src/lib.rs", RUST_LIB),
        ("crates/ctx/src/util.rs", RUST_UTIL),
        ("crates/ctx/src/context.rs", context),
    ]);
    write(
        dir.path(),
        &[
            ("crates/ctx/src/util.rs", RUST_UTIL_RENAMED),
            (
                "crates/ctx/src/context.rs",
                &context.replace("        read_json()", "        crate::util::load_json()"),
            ),
        ],
    );
    let report = verdict_of(&dir);
    assert_eq!(report.verdict, Verdict::Block, "{:?}", report.findings);
    let broken = report
        .findings
        .iter()
        .find(|f| f.rule == "broken-callers")
        .expect("a broken-callers finding");
    let at: Vec<(&str, u32)> = broken
        .related
        .iter()
        .map(|p| (p.file.as_str(), p.line))
        .collect();
    assert_eq!(at, [("crates/ctx/src/context.rs", 3)], "the line naming it");
}

#[test]
fn a_rename_that_also_renames_the_use_does_not_block() {
    let dir = repo(&[
        ("src/lib.rs", RUST_LIB),
        ("src/util.rs", RUST_UTIL),
        ("src/context.rs", RUST_CONTEXT),
    ]);
    write(
        dir.path(),
        &[
            ("src/util.rs", RUST_UTIL_RENAMED),
            (
                "src/context.rs",
                "use crate::util::{exists, load_json};\n\npub fn load() -> u32 {\n    if exists() {\n        load_json()\n    } else {\n        0\n    }\n}\n",
            ),
        ],
    );
    let report = verdict_of(&dir);
    assert!(
        !rules_of(&report).contains(&"broken-callers"),
        "{:?}",
        report.findings
    );
}

#[test]
fn a_python_import_left_behind_by_a_rename_blocks() {
    let dir = repo(BASE);
    // `helper` is renamed and its call with it; the import is not.
    write(
        dir.path(),
        &[
            (
                "lib.py",
                "def helper_v2():\n    return 1\n\n\ndef unused():\n    return 2\n",
            ),
            (
                "app.py",
                "from lib import helper\nimport lib\n\n\ndef run():\n    return lib.helper_v2()\n",
            ),
        ],
    );
    let report = verdict_of(&dir);
    assert_eq!(report.verdict, Verdict::Block, "{:?}", report.findings);
    let broken = report
        .findings
        .iter()
        .find(|f| f.rule == "broken-callers")
        .expect("a broken-callers finding");
    assert!(
        broken
            .related
            .iter()
            .any(|p| p.file == "app.py" && p.line == 1),
        "{:?}",
        broken.related
    );
}

#[test]
fn a_function_left_behind_as_a_value_blocks() {
    let lib = "mod nums;\n";
    let nums = "fn double(x: u32) -> u32 {\n    x * 2\n}\n\npub fn run(items: Vec<u32>) -> Vec<u32> {\n    items.into_iter().map(double).collect()\n}\n";
    let dir = repo(&[("src/lib.rs", lib), ("src/nums.rs", nums)]);
    // The function is renamed; the `map` that passes it along is not.
    write(
        dir.path(),
        &[(
            "src/nums.rs",
            "fn twice(x: u32) -> u32 {\n    x * 2\n}\n\npub fn run(items: Vec<u32>) -> Vec<u32> {\n    items.into_iter().map(double).collect()\n}\n",
        )],
    );
    let report = verdict_of(&dir);
    assert_eq!(report.verdict, Verdict::Block, "{:?}", report.findings);
    let broken = report
        .findings
        .iter()
        .find(|f| f.rule == "broken-callers")
        .expect("a broken-callers finding");
    let callers: Vec<&str> = broken.related.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(callers, ["run"]);
}

#[test]
fn a_call_left_behind_inside_a_json_body_blocks() {
    let lib = "mod score;\n";
    let score = "pub fn num(x: f64) -> f64 {\n    x\n}\n\npub fn report(a: f64) -> serde_json::Value {\n    serde_json::json!({\n        \"a\": num(a),\n        \"b\": num(a * 2.0),\n    })\n}\n";
    let dir = repo(&[("src/lib.rs", lib), ("src/score.rs", score)]);
    // `num` is renamed and one of its two calls; the other is left behind.
    write(
        dir.path(),
        &[(
            "src/score.rs",
            "pub fn rounded(x: f64) -> f64 {\n    x\n}\n\npub fn report(a: f64) -> serde_json::Value {\n    serde_json::json!({\n        \"a\": rounded(a),\n        \"b\": num(a * 2.0),\n    })\n}\n",
        )],
    );
    let report = verdict_of(&dir);
    assert_eq!(report.verdict, Verdict::Block, "{:?}", report.findings);
    let broken = report
        .findings
        .iter()
        .find(|f| f.rule == "broken-callers")
        .expect("a broken-callers finding");
    let callers: Vec<&str> = broken.related.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(callers, ["report"]);
}

#[test]
fn a_changed_signature_with_callers_left_as_they_were_warns() {
    let dir = repo(BASE);
    write(
        dir.path(),
        &[(
            "lib.py",
            "def helper(scale):\n    return 1 * scale\n\n\ndef unused():\n    return 2\n",
        )],
    );

    let report = verdict_of(&dir);
    assert_eq!(report.verdict, Verdict::Warn, "{:?}", report.findings);
    let changed = report
        .findings
        .iter()
        .find(|f| f.rule == "signature-changed")
        .expect("a signature-changed finding");
    assert_eq!(changed.level, Verdict::Warn);
    let callers: Vec<&str> = changed.related.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(callers, ["run"]);
}

/// Two types named `N` in one file, each with a method `text`: the index
/// knows both as `N::text`.
const TWINS: &str = "pub mod first {
    pub struct N;
    impl N {
        pub fn text(self, t: &str) -> N {
            let _ = t;
            self
        }
    }
    pub fn build() -> N {
        N.text(\"a\")
    }
}
pub mod second {
    pub struct N;
    impl N {
        pub fn text(&self) -> String {
            String::new()
        }
    }
    pub fn read(n: &N) -> String {
        n.text()
    }
}
pub fn other() -> u8 {
    1
}
";

#[test]
fn functions_that_share_a_name_are_not_mistaken_for_one_that_changed() {
    let manifest = "[package]\nname = \"twins\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";
    let dir = repo(&[("Cargo.toml", manifest), ("src/lib.rs", TWINS)]);
    // Nothing about either `text` changes.
    write(
        dir.path(),
        &[("src/lib.rs", &TWINS.replace("    1\n}", "    2\n}"))],
    );
    // Asked several times: the answer must not depend on the order in which
    // the functions happen to be met.
    for _ in 0..8 {
        let report = verdict_of(&dir);
        assert!(
            !rules_of(&report).contains(&"signature-changed"),
            "no signature changed: {:?}",
            report.findings
        );
    }
}

#[test]
fn one_of_two_same_named_functions_changing_its_signature_still_warns() {
    let manifest = "[package]\nname = \"twins\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";
    let dir = repo(&[("Cargo.toml", manifest), ("src/lib.rs", TWINS)]);
    // `second::N::text` takes a parameter now; its caller is left alone.
    write(
        dir.path(),
        &[(
            "src/lib.rs",
            &TWINS.replace(
                "pub fn text(&self) -> String {",
                "pub fn text(&self, pad: usize) -> String {",
            ),
        )],
    );
    for _ in 0..8 {
        let report = verdict_of(&dir);
        let changed: Vec<&check::Finding> = report
            .findings
            .iter()
            .filter(|f| f.rule == "signature-changed")
            .collect();
        assert_eq!(changed.len(), 1, "{:?}", report.findings);
        let callers: Vec<&str> = changed[0].related.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(callers, ["read"]);
    }
}

#[test]
fn recursion_inside_one_file_is_not_a_finding() {
    let dir = repo(&[(
        "walk.py",
        "def walk(node):\n    return node\n\n\ndef visit(node):\n    return node\n",
    )]);
    // A function that calls itself, and two that call each other, in one
    // file: how a tree is walked, not a dependency gone wrong.
    write(
        dir.path(),
        &[(
            "walk.py",
            "def walk(node):\n    return walk(node) if node else visit(node)\n\n\ndef visit(node):\n    return walk(node)\n",
        )],
    );
    let report = verdict_of(&dir);
    assert!(
        !rules_of(&report).contains(&"new-cycle"),
        "{:?}",
        report.findings
    );
    assert_eq!(report.verdict, Verdict::Pass, "{:?}", report.findings);
}

#[test]
fn a_new_cycle_of_calls_across_files_warns_and_an_old_one_does_not() {
    let dir = repo(&[
        ("a.py", "from b import b\n\n\ndef a():\n    return b()\n"),
        ("b.py", "def b():\n    return 1\n"),
        ("c.py", "from d import d\n\n\ndef c():\n    return d()\n"),
        ("d.py", "from c import c\n\n\ndef d():\n    return c()\n"),
    ]);
    // An unrelated edit: the cycle between `c` and `d` was there before.
    write(dir.path(), &[("b.py", "def b():\n    return 1 + 0\n")]);
    assert!(!rules_of(&verdict_of(&dir)).contains(&"new-cycle"));

    // Now `b` calls `a` back, across the two files.
    write(
        dir.path(),
        &[("b.py", "from a import a\n\n\ndef b():\n    return a()\n")],
    );
    let report = verdict_of(&dir);
    let cycle = report
        .findings
        .iter()
        .find(|f| f.rule == "new-cycle")
        .expect("a new-cycle finding");
    assert_eq!(
        cycle.level,
        Verdict::Warn,
        "a cycle is a warning unless a rule forbids it"
    );
    let members: Vec<(&str, &str)> = cycle
        .related
        .iter()
        .map(|p| (p.file.as_str(), p.name.as_str()))
        .collect();
    assert_eq!(members, [("a.py", "a"), ("b.py", "b")]);
    assert_eq!(report.verdict, Verdict::Warn, "{:?}", report.findings);
}

#[test]
fn a_ring_of_imports_blocks_when_a_rule_forbids_rings() {
    let rule = "[[rules]]\nname = \"no-rings\"\nfrom = \"*\"\nto = \"*\"\ntype = \"no-circular\"\nseverity = \"error\"\n";
    let dir = repo(&[
        ("ariadne.toml", rule),
        ("a.py", "from b import b\n\n\ndef a():\n    return b()\n"),
        ("b.py", "def b():\n    return 1\n"),
    ]);
    // A one-way import is what the base already had: nothing to report.
    write(dir.path(), &[("b.py", "def b():\n    return 2\n")]);
    assert_eq!(verdict_of(&dir).verdict, Verdict::Pass);

    write(
        dir.path(),
        &[("b.py", "from a import a\n\n\ndef b():\n    return a()\n")],
    );
    let report = verdict_of(&dir);
    assert_eq!(report.verdict, Verdict::Block, "{:?}", report.findings);
    assert!(
        report
            .findings
            .iter()
            .any(|f| f.rule == "rule-violation" && f.message.contains("no-rings")),
        "{:?}",
        report.findings
    );
}

#[test]
fn a_rule_the_change_newly_breaks_blocks_and_an_old_breach_does_not() {
    let rule = "[[rules]]\nname = \"core-stays-clear-of-web\"\nfrom = \"core/*\"\nto = \"web/*\"\nseverity = \"error\"\n";
    let dir = repo(&[
        ("ariadne.toml", rule),
        ("web/views.py", "def render():\n    return 1\n"),
        (
            "core/old.py",
            "from web.views import render\n\n\ndef legacy():\n    return render()\n",
        ),
        ("core/model.py", "def load():\n    return 1\n"),
    ]);
    // An edit elsewhere: the breach in `core/old.py` is not this change's.
    write(
        dir.path(),
        &[("core/model.py", "def load():\n    return 2\n")],
    );
    assert!(!rules_of(&verdict_of(&dir)).contains(&"rule-violation"));

    write(
        dir.path(),
        &[(
            "core/model.py",
            "from web.views import render\n\n\ndef load():\n    return render()\n",
        )],
    );
    let report = verdict_of(&dir);
    assert_eq!(report.verdict, Verdict::Block);
    let breach = report
        .findings
        .iter()
        .find(|f| f.rule == "rule-violation")
        .expect("a rule-violation finding");
    assert_eq!(breach.file.as_deref(), Some("core/model.py"));
    assert!(
        breach.message.contains("core-stays-clear-of-web"),
        "{}",
        breach.message
    );
}

#[test]
fn a_report_renders_as_json_markdown_and_sarif() {
    let dir = repo(BASE);
    write(dir.path(), &[("lib.py", "def unused():\n    return 2\n")]);
    let report = verdict_of(&dir);

    let json: serde_json::Value = serde_json::to_value(&report).expect("serializable");
    assert_eq!(json["verdict"], "BLOCK");
    assert_eq!(json["findings"][0]["rule"], "broken-callers");

    let markdown = check::to_markdown(&report);
    assert!(markdown.contains("BLOCK"), "{markdown}");
    assert!(markdown.contains("`helper`"), "{markdown}");
    assert!(markdown.contains("app.py"), "{markdown}");

    let sarif = check::to_sarif(&report);
    assert_eq!(sarif["version"], "2.1.0");
    let run = &sarif["runs"][0];
    assert_eq!(run["tool"]["driver"]["name"], "ariadne");
    let result = &run["results"][0];
    assert_eq!(result["ruleId"], "broken-callers");
    assert_eq!(result["level"], "error");
    assert_eq!(
        result["locations"][0]["physicalLocation"]["artifactLocation"]["uri"],
        "app.py"
    );
    // Every rule a result names is declared by the driver.
    let declared: Vec<&str> = run["tool"]["driver"]["rules"]
        .as_array()
        .expect("rules")
        .iter()
        .map(|r| r["id"].as_str().expect("id"))
        .collect();
    assert!(declared.contains(&"broken-callers"), "{declared:?}");
}

#[test]
fn a_range_that_does_not_end_at_the_working_tree_is_refused() {
    let dir = repo(BASE);
    let error = check::check_repository(dir.path(), "HEAD..some-other-branch")
        .expect_err("the index describes the working tree only");
    assert!(error.to_string().contains("working tree"), "{error}");
}
