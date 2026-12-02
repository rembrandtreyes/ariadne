//! TypeScript and TSX that compiles reads without syntax errors.
//!
//! tree-sitter-typescript 0.23.2, the latest release, misreads some syntax
//! that TypeScript 5 compiles. The commonest is vitest's mock factory,
//! `importOriginal<typeof import("./x")>()`, which put a syntax error in
//! most vitest test files. The parser works around each; a file with a
//! real syntax error still reports it, at its line.

use std::path::Path;

use ariadne::parse::typescript::TypeScriptParser;
use ariadne::parse::LanguageParser;

fn parse_fixture(name: &str) -> ariadne::parse::types::ParseResult {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/ts_syntax")
        .join(name);
    let source = std::fs::read_to_string(&path).expect("fixture");
    TypeScriptParser::new()
        .parse_file(&source, &path.to_string_lossy())
        .expect("parse")
}

#[test]
fn modern_typescript_reads_without_syntax_errors() {
    let result = parse_fixture("modern.test.ts");
    assert_eq!(
        (result.syntax_error_count, result.syntax_error_line),
        (0, None),
        "first error at line {:?}",
        result.syntax_error_line
    );
    // The file is read as written, not as the grammar was given it.
    let service = result
        .symbols
        .iter()
        .find(|s| s.name == "Service")
        .expect("the class");
    assert_eq!(service.signature, "class Service");
    let test = result
        .symbols
        .iter()
        .find(|s| s.name == "builds")
        .expect("the test");
    assert_eq!(test.qualified_name, "build > builds");
    assert!(
        result
            .calls
            .iter()
            .any(|c| c.callee_name == "build" && c.caller_name == "build > builds"),
        "the test's call of `build` belongs to it"
    );
}

#[test]
fn modern_tsx_reads_without_syntax_errors() {
    let result = parse_fixture("modern.test.tsx");
    assert_eq!(
        (result.syntax_error_count, result.syntax_error_line),
        (0, None),
        "first error at line {:?}",
        result.syntax_error_line
    );
    assert!(
        result
            .calls
            .iter()
            .any(|c| c.callee_name == "Button" && c.caller_name == "<Button /> > renders its label"),
        "a JSX element in a test belongs to the test: {:?}",
        result
            .calls
            .iter()
            .filter(|c| c.callee_name == "Button")
            .collect::<Vec<_>>()
    );
}

#[test]
fn a_real_syntax_error_is_reported_at_its_line() {
    let result = parse_fixture("broken.ts");
    assert!(result.syntax_error_count > 0);
    assert_eq!(result.syntax_error_line, Some(9));
}

#[test]
fn syntax_the_workarounds_touch_is_left_alone_in_strings_and_comments() {
    // A template's text and a comment that look like the syntax rewritten
    // stay as they were: the file has a real error, and it is still found.
    let source = "const t = `a<b>` + \"typeof import('x')\"; // f<typeof import(\"y\")>()\n\
                  export function broken(: number {}\n";
    let result = TypeScriptParser::new()
        .parse_file(source, "src/strings.ts")
        .expect("parse");
    assert_eq!(result.syntax_error_line, Some(2));
}

#[test]
fn an_ampersand_in_jsx_text_is_text_in_javascript_too() {
    use ariadne::parse::javascript::JavaScriptParser;
    let source = "export function Terms() {\n\
                  \x20 return <h3>Terms & Conditions & more</h3>;\n\
                  }\n";
    let result = JavaScriptParser::new()
        .parse_file(source, "src/Terms.jsx")
        .expect("parse");
    assert_eq!(
        (result.syntax_error_count, result.syntax_error_line),
        (0, None)
    );
    assert!(result.symbols.iter().any(|s| s.name == "Terms"));
}

#[test]
fn a_real_error_in_jsx_is_still_reported() {
    // An unclosed element is an error whatever its text holds.
    let source = "export const A = () => (\n\
                  \x20 <div>\n\
                  \x20   <span>Save & Exit</span>\n\
                  \x20   <p>unclosed\n\
                  \x20 </div>\n\
                  );\n";
    let result = TypeScriptParser::new()
        .parse_file(source, "src/A.tsx")
        .expect("parse");
    assert!(result.syntax_error_count > 0, "{result:?}");
}
