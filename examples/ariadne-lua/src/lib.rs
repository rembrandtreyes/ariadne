//! Example Ariadne plugin: Lua.
//!
//! A plugin is a WebAssembly component that exports the `language-parser`
//! interface of `wit/ariadne-plugin.wit`: `get-info` says which files it
//! reads, `parse-file` turns one file into symbols, imports and calls. It
//! gets the file's text and nothing else: no filesystem, no network, no
//! clock.
//!
//! This one reads Lua line by line, which is enough to show the shape of a
//! plugin and to find functions and the calls written in them. A plugin
//! for real use would carry a parser.

wit_bindgen::generate!({
    world: "ariadne-plugin",
    path: "wit",
});

use exports::ariadne::plugin::language_parser::{
    Guest, LanguageInfo, ParseResult, ParsedCall, ParsedImport, ParsedSymbol, SymbolKind,
};

struct LuaPlugin;

export!(LuaPlugin);

/// Words that are followed by `(` without being calls.
const KEYWORDS: &[&str] = &[
    "and", "do", "else", "elseif", "end", "for", "function", "if", "in", "local", "not", "or",
    "repeat", "return", "then", "until", "while",
];

impl Guest for LuaPlugin {
    fn get_info() -> LanguageInfo {
        LanguageInfo {
            name: "lua".to_string(),
            extensions: vec![".lua".to_string()],
            version: env!("CARGO_PKG_VERSION").to_string(),
        }
    }

    fn parse_file(source: String, _file_path: String) -> ParseResult {
        let mut symbols: Vec<ParsedSymbol> = Vec::new();
        let mut imports = Vec::new();
        let mut calls = Vec::new();
        // The functions being read, innermost last: (index into `symbols`,
        // blocks still open inside it).
        let mut open: Vec<(usize, u32)> = Vec::new();

        for (index, raw) in source.lines().enumerate() {
            let line_number = index as u32 + 1;
            let line = raw.split("--").next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }

            if let Some(module) = required(line) {
                imports.push(ParsedImport {
                    imported_name: module.rsplit('.').next().unwrap_or(module).to_string(),
                    module_path: module.to_string(),
                    line: line_number,
                    is_external: false,
                });
            }

            let defined = defined_function(line);
            if let Some((qualified, signature)) = &defined {
                let name = qualified.rsplit(['.', ':']).next().unwrap_or(qualified);
                let parent = qualified
                    .rfind(['.', ':'])
                    .map(|at| qualified[..at].to_string());
                symbols.push(ParsedSymbol {
                    name: name.to_string(),
                    qualified_name: qualified.replace(':', "."),
                    kind: if parent.is_some() {
                        SymbolKind::Method
                    } else {
                        SymbolKind::Function
                    },
                    line_start: line_number,
                    line_end: line_number,
                    is_exported: !line.starts_with("local "),
                    signature: signature.clone(),
                    decorators: Vec::new(),
                    parent_name: parent,
                });
                open.push((symbols.len() - 1, 0));
            }

            // Calls written on this line belong to the innermost function.
            if let Some(&(caller, _)) = open.last() {
                let body = match &defined {
                    // Past the parameter list of the definition itself.
                    Some(_) => line.split_once(')').map(|(_, rest)| rest).unwrap_or(""),
                    None => line,
                };
                for callee in called(body) {
                    calls.push(ParsedCall {
                        caller_name: symbols[caller].name.clone(),
                        callee_name: callee,
                        line: line_number,
                    });
                }
            }

            // Blocks: every opener is closed by one `end` (or `until`).
            let mut opened = words(line)
                .filter(|w| matches!(*w, "do" | "then" | "repeat" | "function"))
                .count() as i64;
            if defined.is_some() {
                opened -= 1;
            }
            let closed = words(line).filter(|w| matches!(*w, "end" | "until")).count() as i64;
            let mut change = opened - closed;
            while change != 0 {
                let Some((symbol, depth)) = open.last_mut() else {
                    break;
                };
                if change > 0 {
                    *depth += change as u32;
                    change = 0;
                } else if *depth > 0 {
                    *depth -= 1;
                    change += 1;
                } else {
                    symbols[*symbol].line_end = line_number;
                    open.pop();
                    change += 1;
                }
            }
        }

        ParseResult {
            symbols,
            imports,
            calls,
            api_endpoints: Vec::new(),
            api_calls: Vec::new(),
        }
    }
}

fn words(line: &str) -> impl Iterator<Item = &str> {
    line.split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|w| !w.is_empty())
}

/// `function name(a, b)`, `local function name()`, `function M.name()`,
/// `function M:name()`: the name as written, and the line as its signature.
fn defined_function(line: &str) -> Option<(String, String)> {
    let rest = line.strip_prefix("local ").unwrap_or(line).trim_start();
    let rest = rest.strip_prefix("function ")?.trim_start();
    let name = rest.split('(').next()?.trim();
    let valid = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | ':'));
    valid.then(|| (name.to_string(), line.to_string()))
}

/// The module of `require("a.b")` or `require "a.b"`.
fn required(line: &str) -> Option<&str> {
    let rest = &line[line.find("require")? + "require".len()..];
    let rest = rest.trim_start().trim_start_matches('(').trim_start();
    let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    rest[1..].split(quote).next()
}

/// Names written directly before a `(`: `f(`, `m.f(`, `obj:f(`.
fn called(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let bytes = text.as_bytes();
    let mut in_string: Option<u8> = None;
    for (at, &byte) in bytes.iter().enumerate() {
        match in_string {
            Some(quote) => {
                if byte == quote {
                    in_string = None;
                }
                continue;
            }
            None if byte == b'"' || byte == b'\'' => {
                in_string = Some(byte);
                continue;
            }
            None => {}
        }
        if byte != b'(' {
            continue;
        }
        let name: String = text[..at]
            .trim_end()
            .chars()
            .rev()
            .take_while(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | ':'))
            .collect::<Vec<char>>()
            .into_iter()
            .rev()
            .collect();
        let last = name.rsplit(['.', ':']).next().unwrap_or("");
        let starts_as_name = last.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_');
        if starts_as_name && !KEYWORDS.contains(&last) {
            found.push(name.replace(':', "."));
        }
    }
    found
}
