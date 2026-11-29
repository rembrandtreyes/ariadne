//! Indexing must survive files no person would write: generated code and
//! parser stress tests nest thousands of levels deep.

mod common;

use common::{assert_target, index};

fn nested(open: &str, close: &str, levels: usize, core: &str) -> String {
    format!("{}{}{}", open.repeat(levels), core, close.repeat(levels))
}

#[test]
fn a_pathologically_nested_file_does_not_stop_the_index() {
    // 20,000 nested parentheses overflow any recursive walk. The file is
    // skipped; the rest of the repository is indexed as usual.
    let deep_rust = format!(
        "pub fn deep() -> u32 {{\n    {}\n}}\n",
        nested("(", ")", 20_000, "1")
    );
    let deep_python = format!("x = {}\n", nested("(", ")", 20_000, "1"));
    let deep_ts = format!("export const x = {}\n", nested("[", "]", 20_000, "1"));
    let calls = index(&[
        ("src/deep.rs", deep_rust.as_str()),
        ("src/deep.py", deep_python.as_str()),
        ("src/deep.ts", deep_ts.as_str()),
        (
            "src/lib.rs",
            "pub fn helper() {}\npub fn run() {\n    helper();\n}\n",
        ),
    ]);
    assert_target(&calls, "src/lib.rs", 3, "helper", "src/lib.rs:helper");
}

#[test]
fn deep_but_plausible_nesting_is_still_walked() {
    // 400 nested blocks is far deeper than hand-written code gets and just
    // inside the limit. The call at the bottom is found, without the walk
    // running out of stack.
    let body = nested("{ ", " }", 400, "helper();");
    let source = format!("pub fn helper() {{}}\npub fn run() {{\n    {body}\n}}\n");
    let calls = index(&[("src/lib.rs", source.as_str())]);
    assert_target(&calls, "src/lib.rs", 3, "helper", "src/lib.rs:helper");
}
