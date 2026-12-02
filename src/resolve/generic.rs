//! Call resolution for languages whose parsers record only names.
//!
//! Without type facts the resolver links a call when the language's scope
//! rules or an import single out one definition, and abstains otherwise. A
//! method call on a value of unknown type is never linked by name.

use std::collections::HashMap;
use std::path::Path;

use crate::parse::types::Language;

use super::model::{CallRow, FileIdx, ImportRow, Kind, Model, SymId};
use super::{Decision, Label};

/// Receivers that always name a JavaScript or Node runtime object.
const BUILTIN_RECEIVERS: &[&str] = &[
    "console",
    "window",
    "document",
    "navigator",
    "location",
    "history",
    "Math",
    "JSON",
    "Object",
    "Array",
    "Promise",
    "Number",
    "String",
    "Boolean",
    "RegExp",
    "Date",
    "Map",
    "Set",
    "WeakMap",
    "WeakSet",
    "Symbol",
    "Proxy",
    "Reflect",
    "Intl",
    "Atomics",
    "SharedArrayBuffer",
    "ArrayBuffer",
    "DataView",
    "Float32Array",
    "Float64Array",
    "Int8Array",
    "Int16Array",
    "Int32Array",
    "Uint8Array",
    "process",
    "Buffer",
    "global",
    "globalThis",
    "Error",
    "TypeError",
    "RangeError",
    "SyntaxError",
    "ReferenceError",
    "URL",
    "URLSearchParams",
    "Headers",
    "Request",
    "Response",
    "TextEncoder",
    "TextDecoder",
    "AbortController",
    "AbortSignal",
    "FormData",
    "Blob",
    "File",
    "FileReader",
    "crypto",
    "performance",
];

/// Bare names that are runtime functions or constructors, per language.
fn is_builtin_name(name: &str, language: Option<Language>) -> bool {
    match language {
        Some(Language::JavaScript | Language::TypeScript) => matches!(
            name,
            "setTimeout"
                | "setInterval"
                | "clearTimeout"
                | "clearInterval"
                | "requestAnimationFrame"
                | "cancelAnimationFrame"
                | "parseInt"
                | "parseFloat"
                | "isNaN"
                | "isFinite"
                | "encodeURI"
                | "decodeURI"
                | "encodeURIComponent"
                | "decodeURIComponent"
                | "fetch"
                | "atob"
                | "btoa"
                | "structuredClone"
                | "eval"
                | "alert"
                | "confirm"
                | "prompt"
                | "require"
                | "import"
                | "super"
                | "Number"
                | "String"
                | "Boolean"
                | "Array"
                | "Object"
                | "Symbol"
                | "BigInt"
                | "Error"
                | "TypeError"
                | "RangeError"
                | "SyntaxError"
                | "setImmediate"
                | "clearImmediate"
                | "queueMicrotask"
                | "Promise"
                | "Map"
                | "Set"
                | "Date"
                | "RegExp"
                | "Proxy"
                | "URL"
                | "WeakMap"
                | "WeakSet"
        ),
        Some(Language::Python) => matches!(
            name,
            "print"
                | "len"
                | "range"
                | "str"
                | "int"
                | "float"
                | "bool"
                | "list"
                | "dict"
                | "set"
                | "tuple"
                | "type"
                | "isinstance"
                | "issubclass"
                | "hasattr"
                | "getattr"
                | "setattr"
                | "delattr"
                | "super"
                | "open"
                | "iter"
                | "next"
                | "enumerate"
                | "zip"
                | "map"
                | "filter"
                | "sorted"
                | "reversed"
                | "min"
                | "max"
                | "sum"
                | "any"
                | "all"
                | "abs"
                | "round"
                | "repr"
                | "id"
                | "hash"
                | "callable"
                | "vars"
                | "dir"
                | "format"
                | "bytes"
                | "bytearray"
                | "frozenset"
                | "object"
                | "property"
                | "staticmethod"
                | "classmethod"
                | "input"
                | "ord"
                | "chr"
                | "divmod"
                | "pow"
                | "hex"
                | "oct"
                | "bin"
                | "slice"
                | "memoryview"
                | "globals"
                | "locals"
                | "exec"
                | "eval"
                | "compile"
                | "__import__"
                | "Exception"
                | "ValueError"
                | "TypeError"
                | "KeyError"
                | "IndexError"
                | "RuntimeError"
                | "AttributeError"
                | "NotImplementedError"
                | "StopIteration"
                | "OSError"
                | "IOError"
                | "AssertionError"
                | "ImportError"
                | "LookupError"
                | "DeprecationWarning"
                | "UserWarning"
                | "BaseException"
                | "SystemExit"
                | "KeyboardInterrupt"
                | "FileNotFoundError"
                | "PermissionError"
                | "UnicodeDecodeError"
                | "ZeroDivisionError"
                | "NameError"
                | "TimeoutError"
        ),
        Some(Language::Go) => matches!(
            name,
            "len"
                | "cap"
                | "make"
                | "new"
                | "append"
                | "copy"
                | "delete"
                | "panic"
                | "recover"
                | "print"
                | "println"
                | "close"
                | "complex"
                | "real"
                | "imag"
                | "min"
                | "max"
                | "clear"
                | "string"
                | "int"
                | "int8"
                | "int16"
                | "int32"
                | "int64"
                | "uint"
                | "uint8"
                | "uint16"
                | "uint32"
                | "uint64"
                | "float32"
                | "float64"
                | "byte"
                | "rune"
                | "bool"
                | "error"
                | "uintptr"
        ),
        Some(Language::Ruby) => matches!(
            name,
            "puts"
                | "print"
                | "p"
                | "pp"
                | "require"
                | "require_relative"
                | "raise"
                | "loop"
                | "lambda"
                | "proc"
                | "attr_accessor"
                | "attr_reader"
                | "attr_writer"
                | "include"
                | "extend"
                | "private"
                | "public"
                | "protected"
                | "format"
                | "sprintf"
                | "printf"
                | "gets"
                | "catch"
                | "throw"
                | "freeze"
                | "block_given?"
                | "yield"
                | "module_function"
                | "alias_method"
                | "define_method"
                | "new"
        ),
        Some(Language::Php) => matches!(
            name,
            "echo"
                | "print"
                | "isset"
                | "unset"
                | "empty"
                | "die"
                | "exit"
                | "count"
                | "strlen"
                | "array_map"
                | "array_filter"
                | "array_merge"
                | "in_array"
                | "explode"
                | "implode"
                | "sprintf"
                | "printf"
                | "json_encode"
                | "json_decode"
                | "is_array"
                | "is_string"
                | "is_null"
                | "is_int"
                | "var_dump"
                | "print_r"
                | "array_keys"
                | "array_values"
                | "str_replace"
                | "substr"
                | "strpos"
                | "trim"
                | "define"
                | "function_exists"
                | "class_exists"
                | "file_get_contents"
        ),
        _ => false,
    }
}

/// React state setters, promise callbacks and callback props: calls through
/// local values that never name a definition.
fn is_local_pattern(name: &str) -> bool {
    let starts_upper_after = |prefix: &str| {
        name.strip_prefix(prefix)
            .and_then(|rest| rest.chars().next())
            .is_some_and(|c| c.is_uppercase())
    };
    starts_upper_after("set")
        || starts_upper_after("on")
        || matches!(
            name,
            "resolve"
                | "reject"
                | "callback"
                | "cb"
                | "done"
                | "next"
                | "handler"
                | "refetch"
                | "mutate"
                | "revalidate"
        )
}

pub struct GenericResolver<'m> {
    m: &'m Model,
    /// Innermost class a symbol is written inside.
    class_of: HashMap<SymId, SymId>,
    /// Methods of a class by name.
    methods: HashMap<SymId, HashMap<String, Vec<SymId>>>,
    /// Files by directory, for package-scoped languages.
    files_by_dir: HashMap<String, Vec<FileIdx>>,
}

impl<'m> GenericResolver<'m> {
    pub fn new(model: &'m Model) -> Self {
        let mut class_of = HashMap::new();
        let mut methods: HashMap<SymId, HashMap<String, Vec<SymId>>> = HashMap::new();
        let mut files_by_dir: HashMap<String, Vec<FileIdx>> = HashMap::new();
        for (file_idx, file) in model.files.iter().enumerate() {
            let dir = Path::new(&file.path)
                .parent()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default();
            files_by_dir.entry(dir).or_default().push(file_idx);

            let classes: Vec<SymId> = file
                .symbols
                .iter()
                .copied()
                .filter(|&s| {
                    matches!(
                        model.symbols[s].kind,
                        Kind::Class | Kind::Interface | Kind::Trait | Kind::Enum
                    )
                })
                .collect();
            for &sym in &file.symbols {
                let s = &model.symbols[sym];
                // Prefer the recorded parent; fall back to line containment.
                let recorded = s.parent.and_then(|p| model.enclosing(p, classes_kind));
                let owner = recorded.or_else(|| {
                    classes
                        .iter()
                        .copied()
                        .filter(|&c| {
                            let class = &model.symbols[c];
                            c != sym
                                && class.line_start <= s.line_start
                                && s.line_end <= class.line_end
                        })
                        .min_by_key(|&c| model.symbols[c].line_end - model.symbols[c].line_start)
                });
                if let Some(owner) = owner {
                    class_of.insert(sym, owner);
                    if s.kind.is_callable() {
                        methods
                            .entry(owner)
                            .or_default()
                            .entry(s.name.clone())
                            .or_default()
                            .push(sym);
                    }
                }
            }
        }
        Self {
            m: model,
            class_of,
            methods,
            files_by_dir,
        }
    }

    pub fn resolve(&self, call: &CallRow) -> Decision {
        let language = self.m.files[call.file].language;
        let text = call.callee_name.trim();
        if let Some(name) = text.strip_suffix('!') {
            let _ = name;
            return Decision::unlinked(Label::Macro, "macro invocation");
        }
        let (qualifier, name) = split_callee(text);
        match qualifier {
            None => self.bare(call, name, language),
            Some(qualifier) => self.dotted(call, qualifier, name, language),
        }
    }

    fn imports(&self, file: FileIdx) -> &[ImportRow] {
        self.m
            .imports
            .get(&file)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    /// Top-level definitions of a file with the given name.
    fn top_level(&self, file: FileIdx, name: &str) -> Vec<SymId> {
        self.m.files[file]
            .symbols
            .iter()
            .copied()
            .filter(|&s| {
                let sym = &self.m.symbols[s];
                sym.name == name
                    && sym.kind != Kind::Module
                    && !sym.is_test_callback()
                    && !self.class_of.contains_key(&s)
            })
            .collect()
    }

    fn pick(&self, mut candidates: Vec<SymId>, label: Label, why: String) -> Option<Decision> {
        candidates.sort();
        candidates.dedup();
        // Exported definitions win over private ones of the same name only
        // when that leaves exactly one.
        match candidates.len() {
            0 => None,
            1 => Some(Decision::linked(candidates[0], label, why)),
            _ => Some(Decision::ambiguous(candidates, why)),
        }
    }

    fn enclosing_class(&self, call: &CallRow) -> Option<SymId> {
        let caller = call.caller?;
        if classes_kind(self.m.symbols[caller].kind) {
            return Some(caller);
        }
        self.class_of.get(&caller).copied()
    }

    fn bare(&self, call: &CallRow, name: &str, language: Option<Language>) -> Decision {
        // 1. An import binds the name.
        let mut external_import = false;
        for import in self.imports(call.file) {
            if import.imported_name != name {
                continue;
            }
            if let Some(target_file) = import.resolved_file {
                let wanted = import.original_name.as_deref().unwrap_or(name);
                let mut candidates = self.top_level(target_file, wanted);
                if candidates.is_empty() {
                    // Re-exported by the file it is imported from.
                    candidates.extend(import.resolved_symbol);
                }
                let path = &self.m.files[target_file].path;
                if let Some(decision) = self.pick(
                    candidates,
                    Label::Import,
                    format!("`{name}` is imported from `{path}`"),
                ) {
                    return decision;
                }
                return Decision::unlinked(
                    Label::Unknown,
                    format!(
                        "`{name}` is imported from `{path}`, which does not define it directly"
                    ),
                );
            }
            if import.is_external {
                external_import = true;
            }
        }
        if external_import {
            return Decision::unlinked(
                Label::External,
                format!("`{name}` is imported from outside the repository"),
            );
        }

        // 2. The language's scope rules inside the file.
        let class = self.enclosing_class(call);
        let implicit_self = matches!(
            language,
            Some(Language::Java | Language::CSharp | Language::Ruby)
        );
        if implicit_self {
            if let Some(class) = class {
                let own = self
                    .methods
                    .get(&class)
                    .and_then(|m| m.get(name))
                    .cloned()
                    .unwrap_or_default();
                let class_name = &self.m.symbols[class].name;
                if let Some(decision) = self.pick(
                    own,
                    Label::SameFile,
                    format!("method `{name}` of the enclosing class `{class_name}`"),
                ) {
                    return decision;
                }
            }
        }
        let visible = self.visible_in_file(call, name);
        if let Some(decision) = self.pick(
            visible,
            Label::SameFile,
            format!("`{name}` is defined in this file"),
        ) {
            return decision;
        }

        // 3. Go: package scope spans the files of a directory.
        if language == Some(Language::Go) {
            let dir = Path::new(&self.m.files[call.file].path)
                .parent()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default();
            let mut candidates = Vec::new();
            for &file in self
                .files_by_dir
                .get(&dir)
                .map(Vec::as_slice)
                .unwrap_or_default()
            {
                if self.m.files[file].language == Some(Language::Go) {
                    candidates.extend(
                        self.top_level(file, name)
                            .into_iter()
                            .filter(|&s| self.m.symbols[s].kind == Kind::Function),
                    );
                }
            }
            if let Some(decision) = self.pick(
                candidates,
                Label::Scope,
                format!("function `{name}` of the same package"),
            ) {
                return decision;
            }
        }

        if is_builtin_name(name, language) {
            return Decision::unlinked(Label::Builtin, format!("`{name}` is a built-in"));
        }
        if matches!(language, Some(Language::JavaScript | Language::TypeScript))
            && is_local_pattern(name)
        {
            return Decision::unlinked(Label::Local, "call through a local value or callback");
        }

        // 4. Languages that reach other files without an import statement
        //    naming the function: accept a name only when it is unique.
        let cross_file_by_name = matches!(
            language,
            Some(Language::Ruby | Language::Php | Language::Java | Language::CSharp)
        );
        if cross_file_by_name {
            let candidates: Vec<SymId> = self
                .m
                .by_name
                .get(name)
                .map(|syms| {
                    syms.iter()
                        .copied()
                        .filter(|&s| {
                            let sym = &self.m.symbols[s];
                            self.m.language_of(s) == language
                                && match language {
                                    Some(Language::Php) => sym.kind == Kind::Function,
                                    Some(Language::Ruby) => sym.kind.is_callable(),
                                    // `new Type(…)` is recorded as a bare type name.
                                    _ => matches!(sym.kind, Kind::Class | Kind::Interface),
                                }
                        })
                        .collect()
                })
                .unwrap_or_default();
            if let Some(decision) = self.pick(
                candidates,
                Label::NameUnique,
                format!("the only definition named `{name}` in the repository"),
            ) {
                return decision;
            }
        }
        Decision::unlinked(
            Label::Unknown,
            format!("no definition of `{name}` is in scope"),
        )
    }

    /// Same-file definitions a bare name can reach: top-level ones, and
    /// ones nested in a definition that encloses the call.
    fn visible_in_file(&self, call: &CallRow, name: &str) -> Vec<SymId> {
        let language = self.m.files[call.file].language;
        let mut nested: Vec<SymId> = Vec::new();
        let mut top: Vec<SymId> = Vec::new();
        for &s in &self.m.files[call.file].symbols {
            let sym = &self.m.symbols[s];
            if sym.name != name || sym.kind == Kind::Module || sym.is_test_callback() {
                continue;
            }
            let in_class = self.class_of.contains_key(&s);
            if in_class {
                continue;
            }
            // Go functions and methods share no bare-name scope.
            if language == Some(Language::Go) && sym.kind == Kind::Method {
                continue;
            }
            // JavaScript and TypeScript rows that reach this resolver are
            // references by bare name (`const a = b`, `<Component />`). Only
            // a function or class is in scope that way: a method of an
            // object literal is not, nor is a local of another function.
            if matches!(language, Some(Language::JavaScript | Language::TypeScript))
                && (sym.kind == Kind::Method || !(sym.kind.is_callable() || sym.kind.is_type()))
            {
                continue;
            }
            match sym.parent {
                None => top.push(s),
                Some(parent) => {
                    if self.encloses(parent, call) {
                        nested.push(s);
                    }
                }
            }
        }
        if nested.is_empty() {
            top
        } else {
            nested
        }
    }

    fn encloses(&self, ancestor: SymId, call: &CallRow) -> bool {
        let mut current = call.caller;
        let mut guard = 0;
        while let Some(sym) = current {
            if sym == ancestor {
                return true;
            }
            current = self.m.symbols[sym].parent;
            guard += 1;
            if guard > 64 {
                break;
            }
        }
        false
    }

    fn dotted(
        &self,
        call: &CallRow,
        qualifier: &str,
        name: &str,
        language: Option<Language>,
    ) -> Decision {
        let head = qualifier
            .split(['.', ':', '-', '>', '?'])
            .find(|part| !part.is_empty())
            .unwrap_or(qualifier);
        let simple = qualifier == head;

        // `this.f()`, `self.f()`: the enclosing class.
        if matches!(
            qualifier,
            "this" | "self" | "cls" | "$this" | "base" | "super" | "static" | "parent"
        ) {
            let Some(class) = self.enclosing_class(call) else {
                return Decision::unlinked(Label::Unknown, "no enclosing class");
            };
            let class_name = &self.m.symbols[class].name;
            if matches!(qualifier, "base" | "super" | "parent") {
                return Decision::unlinked(
                    Label::Unknown,
                    format!("`{name}` belongs to a parent of `{class_name}`"),
                );
            }
            let own = self
                .methods
                .get(&class)
                .and_then(|m| m.get(name))
                .cloned()
                .unwrap_or_default();
            return self
                .pick(
                    own,
                    Label::ReceiverType,
                    format!("method `{name}` of the enclosing class `{class_name}`"),
                )
                .unwrap_or_else(|| {
                    Decision::unlinked(
                        Label::Unknown,
                        format!(
                            "`{class_name}` does not define `{name}` itself; it may be inherited"
                        ),
                    )
                });
        }

        // Go: `t.method()` inside `func (t *T) …` is a method of `T`.
        if simple && language == Some(Language::Go) {
            if let Some(decision) = self.go_receiver_call(call, head, name) {
                return decision;
            }
        }

        if simple {
            // The qualifier is an import: a module, namespace or class.
            let mut external_import = false;
            for import in self.imports(call.file) {
                if import.imported_name != head {
                    continue;
                }
                if let Some(target_file) = import.resolved_file {
                    let path = &self.m.files[target_file].path;
                    let wanted = import.original_name.as_deref().unwrap_or(head);
                    // An imported class: a static method.
                    let classes: Vec<SymId> = self
                        .top_level(target_file, wanted)
                        .into_iter()
                        .filter(|&s| classes_kind(self.m.symbols[s].kind))
                        .collect();
                    if let [class] = classes[..] {
                        let methods = self
                            .methods
                            .get(&class)
                            .and_then(|m| m.get(name))
                            .cloned()
                            .unwrap_or_default();
                        if let Some(decision) = self.pick(
                            methods,
                            Label::Qualified,
                            format!("`{head}.{name}`: `{head}` is imported from `{path}`"),
                        ) {
                            return decision;
                        }
                        return Decision::unlinked(
                            Label::Unknown,
                            format!("`{head}` from `{path}` does not define `{name}` itself"),
                        );
                    }
                    // An imported module or namespace: a top-level definition,
                    // in that file or (Go) its package directory.
                    let mut candidates = self.top_level(target_file, name);
                    if language == Some(Language::Go) {
                        let dir = Path::new(path)
                            .parent()
                            .map(|p| p.to_string_lossy().to_string())
                            .unwrap_or_default();
                        for &file in self
                            .files_by_dir
                            .get(&dir)
                            .map(Vec::as_slice)
                            .unwrap_or_default()
                        {
                            if file != target_file {
                                candidates.extend(self.top_level(file, name));
                            }
                        }
                    }
                    if let Some(decision) = self.pick(
                        candidates,
                        Label::Import,
                        format!("`{head}.{name}`: `{head}` is imported from `{path}`"),
                    ) {
                        return decision;
                    }
                    return Decision::unlinked(
                        Label::Unknown,
                        format!("`{path}` does not define `{name}` directly"),
                    );
                }
                if import.is_external {
                    external_import = true;
                }
            }
            if external_import {
                return Decision::unlinked(
                    Label::External,
                    format!("`{head}` is imported from outside the repository"),
                );
            }

            // The qualifier names a class in this file: a static method.
            let classes: Vec<SymId> = self
                .top_level(call.file, head)
                .into_iter()
                .filter(|&s| classes_kind(self.m.symbols[s].kind))
                .collect();
            if let [class] = classes[..] {
                let methods = self
                    .methods
                    .get(&class)
                    .and_then(|m| m.get(name))
                    .cloned()
                    .unwrap_or_default();
                if let Some(decision) = self.pick(
                    methods,
                    Label::Qualified,
                    format!("`{head}.{name}`: `{head}` is a class in this file"),
                ) {
                    return decision;
                }
            }
        }

        if BUILTIN_RECEIVERS.contains(&head)
            && matches!(language, Some(Language::JavaScript | Language::TypeScript))
        {
            return Decision::unlinked(Label::Builtin, format!("`{head}` is a runtime object"));
        }
        if self
            .imports(call.file)
            .iter()
            .any(|i| i.imported_name == head && i.is_external)
        {
            return Decision::unlinked(
                Label::External,
                format!("`{head}` is imported from outside the repository"),
            );
        }
        let mut decision = Decision::unlinked(
            Label::Unknown,
            format!("the type of `{qualifier}` is not known"),
        );
        decision.candidates = self.same_named_methods(name, language);
        decision
    }

    /// A call on the receiver variable of the enclosing Go method.
    fn go_receiver_call(&self, call: &CallRow, variable: &str, name: &str) -> Option<Decision> {
        let caller = call.caller?;
        let (receiver, receiver_type) = go_receiver(&self.m.symbols[caller].qualified_name)?;
        if receiver != variable {
            return None;
        }
        let dir = Path::new(&self.m.files[call.file].path)
            .parent()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();
        let mut candidates = Vec::new();
        for &file in self
            .files_by_dir
            .get(&dir)
            .map(Vec::as_slice)
            .unwrap_or_default()
        {
            for &sym in &self.m.files[file].symbols {
                let s = &self.m.symbols[sym];
                if s.kind == Kind::Method
                    && s.name == name
                    && go_receiver(&s.qualified_name).is_some_and(|(_, ty)| ty == receiver_type)
                {
                    candidates.push(sym);
                }
            }
        }
        Some(
            self.pick(
                candidates,
                Label::ReceiverType,
                format!("method `{name}` of `{receiver_type}`, the receiver's type"),
            )
            .unwrap_or_else(|| {
                Decision::unlinked(
                    Label::Unknown,
                    format!("`{receiver_type}` declares no method `{name}` in this package; it may be promoted from an embedded type"),
                )
            }),
        )
    }

    fn same_named_methods(&self, name: &str, language: Option<Language>) -> Vec<SymId> {
        let mut out: Vec<SymId> = self
            .m
            .by_name
            .get(name)
            .map(|syms| {
                syms.iter()
                    .copied()
                    .filter(|&s| {
                        self.m.symbols[s].kind.is_callable() && self.m.language_of(s) == language
                    })
                    .collect()
            })
            .unwrap_or_default();
        out.truncate(20);
        out
    }
}

fn classes_kind(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Class | Kind::Interface | Kind::Trait | Kind::Enum
    )
}

/// Split a callee as written into (qualifier, name): `a.b.c` → (`a.b`, `c`).
fn split_callee(text: &str) -> (Option<&str>, &str) {
    let mut best: Option<(usize, usize)> = None;
    for separator in ["?.", "::", "->", "."] {
        if let Some(pos) = text.rfind(separator) {
            if best.is_none_or(|(p, _)| pos > p) {
                best = Some((pos, separator.len()));
            }
        }
    }
    match best {
        Some((pos, len)) if pos > 0 && pos + len < text.len() => {
            let qualifier = text[..pos].trim_end_matches('?');
            (Some(qualifier), &text[pos + len..])
        }
        _ => (None, text),
    }
}

/// Receiver variable and type of a Go method from its qualified name:
/// `(t *T).Run` → (`t`, `T`).
fn go_receiver(qualified_name: &str) -> Option<(&str, &str)> {
    let inner = qualified_name.strip_prefix('(')?;
    let (receiver, _) = inner.split_once(')')?;
    let (variable, ty) = receiver.trim().split_once(' ')?;
    let ty = ty.trim().trim_start_matches('*');
    let ty = ty.split('[').next().unwrap_or(ty);
    Some((variable.trim(), ty))
}
