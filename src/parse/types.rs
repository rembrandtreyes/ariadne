use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SymbolKind {
    Function,
    Method,
    Class,
    Interface,
    Module,
    Variable,
    Constant,
    TypeAlias,
    Enum,
    Trait,
}

impl std::fmt::Display for SymbolKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Function => write!(f, "function"),
            Self::Method => write!(f, "method"),
            Self::Class => write!(f, "class"),
            Self::Interface => write!(f, "interface"),
            Self::Module => write!(f, "module"),
            Self::Variable => write!(f, "variable"),
            Self::Constant => write!(f, "constant"),
            Self::TypeAlias => write!(f, "type_alias"),
            Self::Enum => write!(f, "enum"),
            Self::Trait => write!(f, "trait"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParsedSymbol {
    pub name: String,
    pub qualified_name: String,
    pub kind: SymbolKind,
    pub line_start: u32,
    pub line_end: u32,
    pub is_exported: bool,
    pub signature: String,
    pub decorators: Vec<String>,
    pub parent_name: Option<String>,
    /// Index into `ParseResult::symbols` of the definition this one is
    /// written inside (the class of a method, the function of a nested
    /// function). `None` at module level, and for parsers that do not track it.
    #[serde(default)]
    pub parent_index: Option<usize>,
    /// What the declaration says about types. Empty for parsers that do not
    /// extract it.
    #[serde(default)]
    pub facts: SymbolFacts,
}

/// Type-level facts a declaration states in source. The resolver reads these;
/// nothing here is inferred.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SymbolFacts {
    /// Module path inside the file (`mod a { mod b { … } }` → `["a", "b"]`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub module: Vec<String>,
    /// For a method: the type it is defined on, as written (`impl Foo<T>`,
    /// the class of a method). For a trait method: the trait.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<TypeExpr>,
    /// For a method in `impl Trait for Type`: the trait, as written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub implements: Option<TypeExpr>,
    /// Declared return type of a function, or declared type of a constant,
    /// static, or type alias target.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declared_type: Option<TypeExpr>,
    /// Generic parameters in scope with their bounds: `(name, bounds)`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub type_params: Vec<(String, Vec<TypeExpr>)>,
    /// Generic parameter names of the type itself, in order (`struct S<A, B>`),
    /// or of the `impl` target for methods (`impl<T> S<T, u8>` → the
    /// arguments as written), used to substitute generics.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub type_args: Vec<TypeExpr>,
    /// True when the function takes `self`/`this` (an instance method).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub has_receiver: bool,
    /// Declared parameter types, in order, without the receiver.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub params: Vec<TypeExpr>,
    /// Argument labels of the parameters, in order, where a call writes
    /// them (Swift): the label, or `_` for none. A trailing `=` marks a
    /// parameter with a default value, a trailing `...` a variadic one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
}

/// How a call is written at the call site.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CallForm {
    /// `name(…)` — a bare name.
    #[default]
    Free,
    /// `Qualifier::name(…)` or `module.name(…)` — a path or namespace.
    Path,
    /// `receiver.name(…)` — a method call on a value.
    Method,
    /// `name!(…)` — a macro invocation.
    Macro,
    /// `new Name(…)` — an explicit constructor call.
    New,
    /// `map(name)`, `map(Type::name)` — a function passed along by name,
    /// not called where it is written.
    Value,
}

impl CallForm {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Free => "free",
            Self::Path => "path",
            Self::Method => "method",
            Self::Macro => "macro",
            Self::New => "new",
            Self::Value => "value",
        }
    }

    pub fn parse(text: &str) -> Self {
        match text {
            "path" => Self::Path,
            "method" => Self::Method,
            "macro" => Self::Macro,
            "new" => Self::New,
            "value" => Self::Value,
            _ => Self::Free,
        }
    }
}

/// An unevaluated description of a value's type, built from syntax alone.
///
/// Parsers record what the source says ("the result of calling `Foo::new`",
/// "field `db` of `Self`"); the resolver evaluates it against the whole
/// index. Paths are kept as written and resolved in the scope of the file
/// and module they came from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum TypeExpr {
    /// A type named in source: path segments plus generic arguments.
    /// `Self` is `["Self"]`.
    #[serde(rename = "n")]
    Named {
        #[serde(rename = "p")]
        path: Vec<String>,
        #[serde(rename = "a", default, skip_serializing_if = "Vec::is_empty")]
        args: Vec<TypeExpr>,
    },
    /// The type of the value item at this path: a constant, static, unit
    /// struct, enum variant or module-level variable.
    #[serde(rename = "i")]
    Item {
        #[serde(rename = "p")]
        path: Vec<String>,
    },
    /// The value returned by a call.
    #[serde(rename = "c")]
    Call {
        #[serde(rename = "f")]
        form: CallForm,
        #[serde(rename = "n")]
        name: String,
        #[serde(rename = "q", default, skip_serializing_if = "Vec::is_empty")]
        qualifier: Vec<String>,
        #[serde(rename = "r", default, skip_serializing_if = "Option::is_none")]
        receiver: Option<Box<TypeExpr>>,
    },
    /// A field or property of a value.
    #[serde(rename = "f")]
    Field {
        #[serde(rename = "b")]
        base: Box<TypeExpr>,
        #[serde(rename = "n")]
        name: String,
    },
    /// The payload of a wrapper: what `?`, `unwrap`, iteration, indexing,
    /// `await` or a `Some(x)` pattern yields.
    #[serde(rename = "in")]
    Inner(Box<TypeExpr>),
    /// What `*value` gives: one reference or smart-pointer layer removed.
    #[serde(rename = "d")]
    Deref(Box<TypeExpr>),
    /// One element of a tuple-typed value.
    #[serde(rename = "te")]
    TupleElem {
        #[serde(rename = "b")]
        base: Box<TypeExpr>,
        #[serde(rename = "i")]
        index: usize,
    },
    #[serde(rename = "t")]
    Tuple(Vec<TypeExpr>),
    /// A value known only by the traits or interfaces it satisfies
    /// (`impl Trait`, `dyn Trait`).
    #[serde(rename = "b")]
    Bound(Vec<TypeExpr>),
    /// Any one of several types (`A | B`, or branches that differ).
    #[serde(rename = "u")]
    Union(Vec<TypeExpr>),
    #[serde(rename = "?")]
    Unknown,
}

impl TypeExpr {
    pub fn named(name: &str) -> Self {
        Self::Named {
            path: vec![name.to_string()],
            args: Vec::new(),
        }
    }

    pub fn is_unknown(&self) -> bool {
        matches!(self, Self::Unknown)
    }

    /// Nesting depth, used to cap how far local inference chains.
    pub fn depth(&self) -> usize {
        match self {
            Self::Named { args, .. } => 1 + args.iter().map(Self::depth).max().unwrap_or(0),
            Self::Call { receiver, .. } => 1 + receiver.as_ref().map_or(0, |r| r.depth()),
            Self::Field { base, .. } | Self::TupleElem { base, .. } => 1 + base.depth(),
            Self::Inner(inner) | Self::Deref(inner) => 1 + inner.depth(),
            Self::Tuple(items) | Self::Bound(items) | Self::Union(items) => {
                1 + items.iter().map(Self::depth).max().unwrap_or(0)
            }
            Self::Item { .. } | Self::Unknown => 1,
        }
    }
}

/// A field, enum-variant payload or associated type declared on a type.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParsedField {
    /// Module path inside the file.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub module: Vec<String>,
    /// The declaring type, as a path inside the module: `["Foo"]`, or
    /// `["Kind", "Variant"]` for an enum variant's payload. Empty for a
    /// module-level variable.
    pub owner: Vec<String>,
    /// Index into `ParseResult::symbols` of the declaring type, when the
    /// parser tracks it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_index: Option<usize>,
    /// Field name; `"0"`, `"1"`, … for positional fields.
    pub name: String,
    pub ty: TypeExpr,
    #[serde(default)]
    pub kind: FieldKind,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FieldKind {
    /// A field or property holding a value of the given type.
    #[default]
    Field,
    /// An enum variant; `ty` is the enum itself.
    Variant,
    /// An associated type declared by a trait; `ty` holds its bounds.
    AssocType,
    /// A field whose type is inferred from an assignment rather than
    /// declared. A declaration anywhere in the class hierarchy outranks it.
    Inferred,
    /// Not a field: a macro invoked among the items of an `impl` or trait
    /// body, which may define members the parser cannot see. `name` is the
    /// macro and `ty` the type the block is for.
    MacroMembers,
}

/// A name made visible in a module scope by an import or a re-export.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParsedBinding {
    /// Module path inside the file where the binding is declared.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub module: Vec<String>,
    /// The local name. Empty for a glob (`use a::*`, `from a import *`).
    pub name: String,
    /// The path it points at, as written.
    pub target: Vec<String>,
    pub kind: BindingKind,
    /// Visible to other modules (`pub use`, `export … from`).
    #[serde(default)]
    pub is_public: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BindingKind {
    /// A named item: `use a::b`, `import { b } from "a"`, `from a import b`.
    Item,
    /// Everything a module exports: `use a::*`, `from a import *`,
    /// `export * from "a"`.
    Glob,
    /// A module or namespace object: `import * as ns`, `import a.b`,
    /// `mod x;`, `extern crate`.
    Module,
    /// The default export of a module: `import x from "a"`.
    Default,
    /// A child module declared here: `mod x;` (target empty, or
    /// `["#path", file]`) or `mod x { … }` (target `["#inline"]`).
    Child,
    /// A CommonJS export: an assignment to `module.exports` (name
    /// [`COMMONJS_MODULE`]) or to one of its properties (`exports.name = …`,
    /// or a property of an object assigned to `module.exports`). The target
    /// is `["", local]` when the value is a name of this file, `[specifier]`
    /// when it is `require(specifier)`, and empty for any other value. A
    /// name assigned more than once has a binding for each assignment.
    Export,
}

/// The name of a CommonJS binding that sets `module.exports` as a whole:
/// what `require` returns. No identifier can be spelled this way.
pub const COMMONJS_MODULE: &str = "module.exports";

/// A supertype relation stated in source.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParsedHeritage {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub module: Vec<String>,
    /// The subtype, as written in its own module (`impl Trait for Child`).
    pub child: TypeExpr,
    /// Index into `ParseResult::symbols` of the subtype, when the parser
    /// tracks it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub child_index: Option<usize>,
    /// The supertype, trait or interface, as written.
    pub parent: TypeExpr,
    pub kind: HeritageKind,
    /// Generic parameters in scope at the declaration, with bounds.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub type_params: Vec<(String, Vec<TypeExpr>)>,
    /// Associated types the declaration fixes (`type Target = Foo;`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assoc_types: Vec<(String, TypeExpr)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HeritageKind {
    /// Class inheritance, or a supertrait.
    Extends,
    /// An interface or trait implementation.
    Implements,
    /// A module whose methods the class gains as its own instance methods,
    /// looked up after the class's own: Ruby `include`, a PHP `use` of a
    /// trait.
    Mixin,
    /// Ruby `prepend`: a mixin looked up before the class's own methods.
    Prepend,
    /// Ruby `extend`: the module's instance methods become methods of the
    /// object itself, which for a class are class methods.
    #[serde(rename = "singleton_mixin")]
    SingletonMixin,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParsedImport {
    pub imported_name: String,
    pub module_path: String,
    pub line: u32,
    pub is_external: bool,
    /// For renamed imports (`import { helper as h }`), the name as exported
    /// by the source module ("helper"); `imported_name` holds the local
    /// binding ("h"). None when the import is not renamed.
    pub original_name: Option<String>,
    /// How the module is loaded. Parsers of languages that do not tell
    /// these apart leave it `Named`.
    #[serde(default)]
    pub kind: ImportKind,
}

/// How an import loads its module, as JavaScript and TypeScript tell apart.
/// A load that names no binding (`require`, `import()`, a mock) has the
/// module path as its `imported_name`, as a side-effect import does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportKind {
    /// `import { a } from "m"`: one name the module exports.
    #[default]
    Named,
    /// `import a from "m"`: the module's default export.
    Default,
    /// `import * as ns from "m"`: everything the module exports.
    Namespace,
    /// `import "m"`: the module runs, and nothing is bound.
    SideEffect,
    /// `import type { T } from "m"`, `import { type T }`, `export type { T }
    /// from "m"`: erased before the code runs.
    Type,
    /// `export { a } from "m"`: a name passed on from another module.
    Reexport,
    /// `export * from "m"`, `export * as ns from "m"`.
    ReexportAll,
    /// `require("m")`.
    Require,
    /// `import("m")` with a literal string.
    Dynamic,
    /// `vi.mock("m")`, `jest.mock("m")` and their `doMock`, `importMock`
    /// and `requireMock`: a test that replaces the module.
    Mock,
    /// `vi.importActual("m")`, `jest.requireActual("m")`.
    Actual,
}

impl ImportKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ImportKind::Named => "named",
            ImportKind::Default => "default",
            ImportKind::Namespace => "namespace",
            ImportKind::SideEffect => "side_effect",
            ImportKind::Type => "type",
            ImportKind::Reexport => "reexport",
            ImportKind::ReexportAll => "reexport_all",
            ImportKind::Require => "require",
            ImportKind::Dynamic => "dynamic",
            ImportKind::Mock => "mock",
            ImportKind::Actual => "actual",
        }
    }

    /// The kind stored as `as_str` spells it; `Named` for anything else,
    /// including rows written before kinds were recorded.
    pub fn parse(text: &str) -> Self {
        match text {
            "default" => ImportKind::Default,
            "namespace" => ImportKind::Namespace,
            "side_effect" => ImportKind::SideEffect,
            "type" => ImportKind::Type,
            "reexport" => ImportKind::Reexport,
            "reexport_all" => ImportKind::ReexportAll,
            "require" => ImportKind::Require,
            "dynamic" => ImportKind::Dynamic,
            "mock" => ImportKind::Mock,
            "actual" => ImportKind::Actual,
            _ => ImportKind::Named,
        }
    }

    /// A load of the whole module rather than of names it exports.
    pub fn takes_whole_module(self) -> bool {
        matches!(
            self,
            ImportKind::Namespace
                | ImportKind::SideEffect
                | ImportKind::Require
                | ImportKind::Dynamic
                | ImportKind::Mock
                | ImportKind::Actual
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ParsedCall {
    pub caller_name: String,
    pub callee_name: String,
    /// 1-based line of the callee name.
    pub line: u32,
    /// 0-based column of the callee name on that line, when the parser
    /// records it.
    #[serde(default)]
    pub col: Option<u32>,
    #[serde(default)]
    pub form: CallForm,
    /// The path or namespace before the name, as written: `Vec` in
    /// `Vec::new()`, `os.path` in `os.path.join()`.
    #[serde(default)]
    pub qualifier: Option<String>,
    /// The receiver expression of a method call, as written.
    #[serde(default)]
    pub receiver: Option<String>,
    /// What the parser could tell about the receiver's type.
    #[serde(default)]
    pub receiver_type: Option<TypeExpr>,
    /// Index into `ParseResult::symbols` of the enclosing definition.
    /// `None` for a call at module level, and for parsers that only record
    /// `caller_name`.
    #[serde(default)]
    pub caller_index: Option<usize>,
    /// Module path inside the file where the call is written.
    #[serde(default)]
    pub module: Vec<String>,
    /// Number of arguments at the call site, when known.
    #[serde(default)]
    pub arg_count: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiEndpoint {
    pub method: String,
    pub path_pattern: String,
    pub handler_name: String,
    pub line: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiCallSite {
    pub method: String,
    pub url_pattern: String,
    pub caller_name: String,
    pub line: u32,
    pub is_dynamic: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ParseResult {
    pub symbols: Vec<ParsedSymbol>,
    pub imports: Vec<ParsedImport>,
    pub calls: Vec<ParsedCall>,
    /// Fields, variant payloads and associated types declared on types.
    #[serde(default)]
    pub fields: Vec<ParsedField>,
    /// Names bound in module scopes by imports and re-exports.
    #[serde(default)]
    pub bindings: Vec<ParsedBinding>,
    /// Supertype relations stated in source.
    #[serde(default)]
    pub heritage: Vec<ParsedHeritage>,
    /// Macros that expand to a function named by one of their arguments.
    #[serde(default)]
    pub macro_fns: Vec<ParsedMacroFn>,
    /// Macro invocations written at item level.
    #[serde(default)]
    pub macro_calls: Vec<ParsedMacroCall>,
    /// Macros that expand to a value whose description can be read.
    #[serde(default)]
    pub macro_values: Vec<ParsedMacroValue>,
    pub api_endpoints: Vec<ApiEndpoint>,
    pub api_calls: Vec<ApiCallSite>,
    /// ERROR/MISSING nodes tree-sitter produced for this file. Non-zero means
    /// extraction was partial: symbols and calls under error nodes are absent,
    /// so graph answers for this file may be incomplete.
    #[serde(default)]
    pub syntax_error_count: usize,
    /// Line (1-based) of the first ERROR/MISSING node, when there is one.
    #[serde(default)]
    pub syntax_error_line: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Language {
    Python,
    JavaScript,
    TypeScript,
    Go,
    Java,
    Rust,
    CSharp,
    Ruby,
    Php,
    C,
    Cpp,
    Kotlin,
    Swift,
}

impl Language {
    pub fn from_extension(ext: &str) -> Option<Self> {
        match ext {
            "py" => Some(Self::Python),
            "js" | "jsx" | "mjs" | "cjs" => Some(Self::JavaScript),
            "ts" | "tsx" | "mts" | "cts" => Some(Self::TypeScript),
            "go" => Some(Self::Go),
            "java" => Some(Self::Java),
            "rs" => Some(Self::Rust),
            "cs" => Some(Self::CSharp),
            "rb" => Some(Self::Ruby),
            "php" => Some(Self::Php),
            // A `.h` is C by its extension alone; where a repository also
            // holds C++ sources its headers are read as C++ (`header`).
            "c" | "h" => Some(Self::C),
            "cc" | "cpp" | "cxx" | "hpp" | "hh" | "hxx" => Some(Self::Cpp),
            "kt" | "kts" => Some(Self::Kotlin),
            "swift" => Some(Self::Swift),
            _ => None,
        }
    }

    pub fn extensions(&self) -> &[&str] {
        match self {
            Self::Python => &["py"],
            Self::JavaScript => &["js", "jsx", "mjs", "cjs"],
            Self::TypeScript => &["ts", "tsx", "mts", "cts"],
            Self::Go => &["go"],
            Self::Java => &["java"],
            Self::Rust => &["rs"],
            Self::CSharp => &["cs"],
            Self::Ruby => &["rb"],
            Self::Php => &["php"],
            Self::C => &["c", "h"],
            Self::Cpp => &["cc", "cpp", "cxx", "hpp", "hh", "hxx"],
            Self::Kotlin => &["kt", "kts"],
            Self::Swift => &["swift"],
        }
    }

    /// The language of a `.h` file: C++ in a repository that has C++
    /// sources, C otherwise. Any other file keeps the language it has.
    pub fn header(self, extension: &str, repository_has_cpp: bool) -> Self {
        if self == Self::C && extension == "h" && repository_has_cpp {
            Self::Cpp
        } else {
            self
        }
    }

    pub fn display_name(&self) -> &str {
        match self {
            Self::Python => "python",
            Self::JavaScript => "javascript",
            Self::TypeScript => "typescript",
            Self::Go => "go",
            Self::Java => "java",
            Self::Rust => "rust",
            Self::CSharp => "csharp",
            Self::Ruby => "ruby",
            Self::Php => "php",
            Self::C => "c",
            Self::Cpp => "cpp",
            Self::Kotlin => "kotlin",
            Self::Swift => "swift",
        }
    }
}

impl std::fmt::Display for Language {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.display_name())
    }
}

/// A `macro_rules!` rule whose expansion defines `fn $name`, where `$name`
/// is the macro's argument at `arg_index`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParsedMacroFn {
    pub name: String,
    pub arg_index: usize,
    /// The generated function carries `#[test]`.
    #[serde(default)]
    pub is_test: bool,
}

/// What a `macro_rules!` macro gives as a value: the expression every one
/// of its rules expands to, when they all expand to one of the same
/// description.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParsedMacroValue {
    pub name: String,
    /// The inline module the macro is defined in, within its file.
    #[serde(default)]
    pub module: Vec<String>,
    /// `#[macro_export]`: reachable as `crate_name::name!` from other crates.
    #[serde(default)]
    pub exported: bool,
    /// The expansion as written, `crate` standing for `$crate`.
    pub value: TypeExpr,
}

/// A macro invocation at item level, with the arguments that are bare
/// identifiers (`None` for any other argument).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParsedMacroCall {
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub module: Vec<String>,
    pub line_start: u32,
    pub line_end: u32,
    pub ident_args: Vec<Option<String>>,
}
