//! Ruby: definitions, mixins and call sites, with what each call's receiver
//! is as far as the syntax says.
//!
//! Ruby decides at run time what a name means, so the parser records what
//! the source states and leaves the lookup to the resolver
//! (`resolve/ruby.rs`):
//!
//! - classes and modules, with the constant path written after `class` or
//!   `module` (`facts.declared_type`) and the lexically enclosing one as
//!   parent; a constant assigned `Class.new`, `Module.new` or `Struct.new`
//!   is a class or module too;
//! - methods: `has_receiver` is true for an instance method and false for
//!   a singleton method (`def self.x`, `class << self`). A `def` at top
//!   level is a function. `attr_reader`, `attr_writer` and `attr_accessor`
//!   define readers and writers (`name=`). `alias` and `alias_method`
//!   define a method whose decorator `alias=<old>` names the original;
//! - `include`, `prepend` and `extend` as heritage;
//! - Minitest's spec DSL, which defines classes and methods at run time:
//!   a `describe` block is a class (decorator `describe`) and `it`,
//!   `before` and `after` blocks are its methods (decorator `spec_block`);
//!   `let(:name) { … }` defines a method `name`;
//! - every call, with or without parentheses, including a bare name that
//!   is not a local variable. A bare name is a local variable where an
//!   assignment to it, or a parameter of that name, comes before it in the
//!   same scope, which is how Ruby's own parser decides.
//!
//! Receiver types use these forms:
//!
//! - `Named["Self"]`: an instance of the enclosing class (`self` in an
//!   instance method);
//! - `Item["Self"]`: the enclosing class or module itself (`self` in a
//!   class body or a singleton method; at top level, the main object);
//! - `Item[path]`: the class or module a constant path names; a leading
//!   empty segment is `::`;
//! - `Call { name, receiver }`: what a call returns (`Foo.new`);
//! - `Named[class]` for a literal (`"x"` is a `String`);
//! - a local variable has the type of what is assigned to it, if every
//!   assignment in its scope agrees (`Union` otherwise).

use std::collections::{HashMap, HashSet};

use tree_sitter::Node;

use crate::parse::types::{
    CallForm, HeritageKind, Language, ParseResult, ParsedCall, ParsedHeritage, ParsedImport,
    ParsedSymbol, SymbolFacts, SymbolKind, TypeExpr,
};
use crate::parse::LanguageParser;

pub struct RubyParser;

impl Default for RubyParser {
    fn default() -> Self {
        Self::new()
    }
}

impl RubyParser {
    pub fn new() -> Self {
        Self
    }
}

/// Decorator of a method that is both an instance and a singleton method
/// (`module_function`).
pub const MODULE_FUNCTION: &str = "module_function";
/// Decorator prefix of an alias: `alias=<original>`.
pub const ALIAS_PREFIX: &str = "alias=";
/// Decorator of a class made by a `describe` block.
pub const DESCRIBE: &str = "describe";
/// Decorator of an `it`, `before` or `after` block: a method no one calls
/// by name.
pub const SPEC_BLOCK: &str = "spec_block";
/// Decorator of a `def` written inside a block: the method exists only
/// once the block has run, and on whatever `self` is then.
pub const IN_BLOCK: &str = "in_block";
/// Decorator of a method defined on one object (`def obj.x`, `class << obj`).
pub const OBJECT_SINGLETON: &str = "object_singleton";

/// What `self` is where code is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SelfIs {
    /// An instance of the enclosing class: inside an instance method.
    Instance,
    /// The enclosing class or module: its body, a singleton method, or the
    /// main object at top level.
    Class,
    /// A block that `instance_eval` or a similar method runs with another
    /// `self`.
    Unknown,
}

#[derive(Debug, Clone)]
struct Ctx {
    /// Innermost class, module or `describe` block.
    owner: Option<usize>,
    /// Qualified name of the owner, for the names of what it defines.
    owner_name: String,
    /// The definition the calls written here belong to.
    caller: Option<usize>,
    self_is: SelfIs,
    /// A `def` here defines a singleton method (`class << self`).
    singleton: bool,
    /// The owner is a `describe` block and this is its body.
    spec: bool,
    /// Inside a block that is not a class body.
    in_block: bool,
    /// A `def` here defines a method of some other object (`class << obj`).
    detached: bool,
}

impl Ctx {
    fn top() -> Self {
        Self {
            owner: None,
            owner_name: String::new(),
            caller: None,
            self_is: SelfIs::Class,
            singleton: false,
            spec: false,
            in_block: false,
            detached: false,
        }
    }

    fn member_name(&self, name: &str, singleton: bool) -> String {
        if self.owner_name.is_empty() {
            name.to_string()
        } else if singleton {
            format!("{}.{name}", self.owner_name)
        } else {
            format!("{}#{name}", self.owner_name)
        }
    }

    fn nested_name(&self, name: &str) -> String {
        if self.owner_name.is_empty() {
            name.to_string()
        } else {
            format!("{}::{name}", self.owner_name)
        }
    }
}

/// One local-variable scope.
struct Scope<'t> {
    /// A method or class body: the variables of enclosing scopes are not
    /// visible. Blocks are not hard.
    hard: bool,
    /// Variables assigned or bound so far, in source order.
    declared: HashSet<String>,
    /// Every assignment in the scope, nested blocks included. A variable
    /// first assigned in a block belongs to that block, so two blocks
    /// that each assign `x` have two variables.
    assigned: Assignments<'t>,
}

/// Where the value of a local variable comes from.
#[derive(Clone, Copy)]
enum Source<'t> {
    Expr(Node<'t>),
    /// `x ||= expr`: what `x` held before, or `expr`.
    OrAssign(Node<'t>),
    /// `rescue A, B => x`: an instance of one of the classes listed.
    Rescue(Node<'t>),
    /// A parameter, a multiple assignment, a loop or rescue variable.
    Unknown,
}

/// Every assignment to each local variable of one method or class body.
type Assignments<'t> = HashMap<String, Vec<Source<'t>>>;

/// Calls that define, include or describe rather than call something the
/// repository could define; they are read, not recorded as calls.
const DEFINING_CALLS: &[&str] = &[
    "attr_reader",
    "attr_writer",
    "attr_accessor",
    "attr",
    "include",
    "extend",
    "prepend",
    "module_function",
    "alias_method",
    "describe",
    "it",
    "before",
    "after",
    "let",
    "require",
    "require_relative",
];

/// Methods that run their block with another `self`.
const SELF_CHANGING: &[&str] = &[
    "instance_eval",
    "instance_exec",
    "class_eval",
    "class_exec",
    "module_eval",
    "module_exec",
    "define_method",
    "define_singleton_method",
];

fn text<'a>(node: Node, src: &'a [u8]) -> &'a str {
    node.utf8_text(src).unwrap_or_default()
}

fn named_children(node: Node) -> Vec<Node> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor).collect()
}

/// The segments of a constant path: `A::B` → `["A", "B"]`, `::A` → `["", "A"]`.
fn constant_path(node: Node, src: &[u8]) -> Option<Vec<String>> {
    match node.kind() {
        "constant" => Some(vec![text(node, src).to_string()]),
        "scope_resolution" => {
            let name = node.child_by_field_name("name")?;
            if name.kind() != "constant" {
                return None;
            }
            let mut path = match node.child_by_field_name("scope") {
                Some(scope) => constant_path(scope, src)?,
                None => vec![String::new()],
            };
            path.push(text(name, src).to_string());
            Some(path)
        }
        _ => None,
    }
}

/// The content of a string or symbol literal: `"a b"` → `a b`, `:x` → `x`.
fn literal_name(node: Node, src: &[u8]) -> Option<String> {
    match node.kind() {
        "simple_symbol" => Some(text(node, src).trim_start_matches(':').to_string()),
        "string" | "delimited_symbol" => {
            let raw = text(node, src);
            let raw = raw.strip_prefix(':').unwrap_or(raw);
            let mut chars = raw.chars();
            chars.next();
            chars.next_back();
            Some(chars.as_str().to_string())
        }
        "hash_key_symbol" | "identifier" | "constant" => Some(text(node, src).to_string()),
        _ => None,
    }
}

/// The class of a literal.
fn literal_type(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "string" | "chained_string" | "heredoc_beginning" => "String",
        "integer" => "Integer",
        "float" => "Float",
        "rational" => "Rational",
        "complex" => "Complex",
        "array" | "string_array" | "symbol_array" => "Array",
        "hash" => "Hash",
        "simple_symbol" | "delimited_symbol" => "Symbol",
        "regex" => "Regexp",
        "range" => "Range",
        "nil" => "NilClass",
        "true" => "TrueClass",
        "false" => "FalseClass",
        "lambda" => "Proc",
        _ => return None,
    })
}

fn self_type(self_is: SelfIs) -> TypeExpr {
    match self_is {
        SelfIs::Instance => TypeExpr::named("Self"),
        SelfIs::Class => TypeExpr::Item {
            path: vec!["Self".to_string()],
        },
        SelfIs::Unknown => TypeExpr::Unknown,
    }
}

/// The method node of a `call`, when it is a name and not an operator.
fn method_node(call: Node) -> Option<Node> {
    let method = call.child_by_field_name("method")?;
    matches!(method.kind(), "identifier" | "constant").then_some(method)
}

/// The block passed to a call, if any.
fn block_of(call: Node) -> Option<Node> {
    call.child_by_field_name("block")
}

/// Positional arguments of a call, without blocks passed with `&`.
fn arguments(call: Node) -> Vec<Node> {
    call.child_by_field_name("arguments")
        .map(|args| {
            named_children(args)
                .into_iter()
                .filter(|a| a.kind() != "block_argument")
                .collect()
        })
        .unwrap_or_default()
}

/// Names bound by a parameter list or a pattern.
fn bound_names(node: Node, src: &[u8], out: &mut Vec<String>) {
    match node.kind() {
        "identifier" => out.push(text(node, src).to_string()),
        "optional_parameter"
        | "keyword_parameter"
        | "splat_parameter"
        | "hash_splat_parameter"
        | "block_parameter" => {
            if let Some(name) = node.child_by_field_name("name") {
                out.push(text(name, src).to_string());
            }
        }
        // Defaults of optional parameters are expressions, not bindings.
        _ => {
            for child in named_children(node) {
                if !matches!(child.kind(), "integer" | "string" | "nil" | "call") {
                    bound_names(child, src, out);
                }
            }
        }
    }
}

/// Collect the assignments of one hard scope, without descending into
/// nested definitions, which have scopes of their own.
fn collect_assignments<'t>(node: Node<'t>, src: &[u8], out: &mut Assignments<'t>) {
    for child in named_children(node) {
        match child.kind() {
            "method" | "singleton_method" | "class" | "module" | "singleton_class" => {}
            "assignment" => {
                if let (Some(left), Some(right)) = (
                    child.child_by_field_name("left"),
                    child.child_by_field_name("right"),
                ) {
                    match left.kind() {
                        "identifier" => out
                            .entry(text(left, src).to_string())
                            .or_default()
                            .push(Source::Expr(right)),
                        "left_assignment_list" => {
                            let mut names = Vec::new();
                            bound_names(left, src, &mut names);
                            for name in names {
                                out.entry(name).or_default().push(Source::Unknown);
                            }
                        }
                        _ => {}
                    }
                }
                collect_assignments(child, src, out);
            }
            "operator_assignment" => {
                if let (Some(left), Some(right)) = (
                    child.child_by_field_name("left"),
                    child.child_by_field_name("right"),
                ) {
                    if left.kind() == "identifier" {
                        let op = child
                            .child_by_field_name("operator")
                            .map(|o| text(o, src))
                            .unwrap_or_default();
                        let source = if op == "||=" {
                            Source::OrAssign(right)
                        } else {
                            Source::Unknown
                        };
                        out.entry(text(left, src).to_string())
                            .or_default()
                            .push(source);
                    }
                }
                collect_assignments(child, src, out);
            }
            "block_parameters" | "lambda_parameters" | "method_parameters" => {
                let mut names = Vec::new();
                bound_names(child, src, &mut names);
                for name in names {
                    out.entry(name).or_default().push(Source::Unknown);
                }
                collect_assignments(child, src, out);
            }
            "rescue" => {
                if let Some(variable) = child.child_by_field_name("variable") {
                    let mut names = Vec::new();
                    bound_names(variable, src, &mut names);
                    for name in names {
                        out.entry(name).or_default().push(Source::Rescue(child));
                    }
                }
                for field in ["exceptions", "body"] {
                    if let Some(part) = child.child_by_field_name(field) {
                        collect_assignments(part, src, out);
                    }
                }
            }
            "in_clause" => {
                let mut names = Vec::new();
                bound_names(child, src, &mut names);
                for name in names {
                    out.entry(name).or_default().push(Source::Unknown);
                }
                collect_assignments(child, src, out);
            }
            "for" => {
                if let Some(pattern) = child.child_by_field_name("pattern") {
                    let mut names = Vec::new();
                    bound_names(pattern, src, &mut names);
                    for name in names {
                        out.entry(name).or_default().push(Source::Unknown);
                    }
                }
                collect_assignments(child, src, out);
            }
            _ => collect_assignments(child, src, out),
        }
    }
}

struct Walker<'s, 't> {
    src: &'s [u8],
    out: ParseResult,
    scopes: Vec<Scope<'t>>,
    /// Modules whose later `def`s are module functions (a bare
    /// `module_function`).
    module_function: HashSet<usize>,
    /// Local variables whose type is being worked out, against cycles.
    evaluating: Vec<String>,
}

impl<'s, 't> Walker<'s, 't> {
    fn text(&self, node: Node) -> &'s str {
        text(node, self.src)
    }

    // ----------------------------------------------------------------------
    // Scopes
    // ----------------------------------------------------------------------

    fn push_scope(&mut self, hard: bool, body: Option<Node<'t>>, params: Option<Node<'t>>) {
        let mut assigned = Assignments::new();
        let mut declared = HashSet::new();
        if let Some(params) = params {
            let mut names = Vec::new();
            bound_names(params, self.src, &mut names);
            for name in names {
                assigned
                    .entry(name.clone())
                    .or_default()
                    .push(Source::Unknown);
                declared.insert(name);
            }
            collect_assignments(params, self.src, &mut assigned);
        }
        if let Some(body) = body {
            collect_assignments(body, self.src, &mut assigned);
        }
        self.scopes.push(Scope {
            hard,
            declared,
            assigned,
        });
    }

    fn push_hard(&mut self, body: Option<Node<'t>>, params: Option<Node<'t>>) {
        self.push_scope(true, body, params);
    }

    fn pop_hard(&mut self) {
        self.scopes.pop();
    }

    fn push_soft(&mut self, params: Option<Node<'t>>, body: Option<Node<'t>>) {
        self.push_scope(false, body, params);
    }

    /// An assignment: to the variable already visible, or a new one of the
    /// innermost scope.
    fn declare(&mut self, name: &str) {
        if self.is_local(name) {
            return;
        }
        if let Some(scope) = self.scopes.last_mut() {
            scope.declared.insert(name.to_string());
        }
    }

    fn is_local(&self, name: &str) -> bool {
        for scope in self.scopes.iter().rev() {
            if scope.declared.contains(name) {
                return true;
            }
            if scope.hard {
                break;
            }
        }
        false
    }

    // ----------------------------------------------------------------------
    // Types
    // ----------------------------------------------------------------------

    fn local_type(&mut self, name: &str, ctx: &Ctx) -> TypeExpr {
        if self.evaluating.iter().any(|n| n == name) || self.evaluating.len() > 8 {
            return TypeExpr::Unknown;
        }
        let mut sources = None;
        for scope in self.scopes.iter().rev() {
            if scope.declared.contains(name) {
                sources = scope.assigned.get(name).cloned();
                break;
            }
            if scope.hard {
                break;
            }
        }
        let Some(sources) = sources else {
            return TypeExpr::Unknown;
        };
        self.evaluating.push(name.to_string());
        let mut types: Vec<TypeExpr> = Vec::new();
        let mut unknown = false;
        for source in sources {
            let ty = match source {
                Source::Expr(expr) | Source::OrAssign(expr) => self.ty(expr, ctx),
                Source::Rescue(rescue) => self.rescued(rescue),
                Source::Unknown => TypeExpr::Unknown,
            };
            match ty {
                TypeExpr::Unknown => unknown = true,
                // Assigning `nil` leaves nothing to call a method on.
                TypeExpr::Named { ref path, .. } if path == &["NilClass"] => {}
                ty => {
                    if !types.contains(&ty) {
                        types.push(ty);
                    }
                }
            }
        }
        self.evaluating.pop();
        if unknown {
            return TypeExpr::Unknown;
        }
        match types.len() {
            0 => TypeExpr::Unknown,
            1 => types.pop().unwrap_or(TypeExpr::Unknown),
            _ => TypeExpr::Union(types),
        }
    }

    /// What `rescue A, B => x` binds: an instance of `A` or `B`.
    fn rescued(&self, rescue: Node<'t>) -> TypeExpr {
        let Some(exceptions) = rescue.child_by_field_name("exceptions") else {
            return TypeExpr::Unknown;
        };
        let mut types = Vec::new();
        for class in named_children(exceptions) {
            let Some(path) = constant_path(class, self.src) else {
                return TypeExpr::Unknown;
            };
            types.push(TypeExpr::Call {
                form: CallForm::Method,
                name: "new".to_string(),
                qualifier: Vec::new(),
                receiver: Some(Box::new(TypeExpr::Item { path })),
            });
        }
        match types.len() {
            0 => TypeExpr::Unknown,
            1 => types.pop().unwrap_or(TypeExpr::Unknown),
            _ => TypeExpr::Union(types),
        }
    }

    /// The type of the value of an expression.
    fn ty(&mut self, node: Node<'t>, ctx: &Ctx) -> TypeExpr {
        match node.kind() {
            "self" => self_type(ctx.self_is),
            "constant" | "scope_resolution" => match constant_path(node, self.src) {
                Some(path) => TypeExpr::Item { path },
                None => TypeExpr::Unknown,
            },
            "identifier" => {
                let name = self.text(node);
                if self.is_local(name) {
                    self.local_type(name, ctx)
                } else {
                    TypeExpr::Call {
                        form: CallForm::Free,
                        name: name.to_string(),
                        qualifier: Vec::new(),
                        receiver: Some(Box::new(self_type(ctx.self_is))),
                    }
                }
            }
            "call" => {
                let Some(method) = method_node(node) else {
                    return TypeExpr::Unknown;
                };
                let name = self.text(method).to_string();
                let receiver = match node.child_by_field_name("receiver") {
                    Some(receiver) => self.ty(receiver, ctx),
                    None => self_type(ctx.self_is),
                };
                TypeExpr::Call {
                    form: CallForm::Method,
                    name,
                    qualifier: Vec::new(),
                    receiver: Some(Box::new(receiver)),
                }
            }
            "parenthesized_statements" => {
                let children = named_children(node);
                match children.as_slice() {
                    [only] => self.ty(*only, ctx),
                    _ => TypeExpr::Unknown,
                }
            }
            "conditional" => {
                let branches = [
                    node.child_by_field_name("consequence"),
                    node.child_by_field_name("alternative"),
                ];
                self.union_of(branches.into_iter().flatten().collect(), ctx)
            }
            "binary" => {
                let op = node
                    .child_by_field_name("operator")
                    .map(|o| self.text(o))
                    .unwrap_or_default();
                if matches!(op, "||" | "or") {
                    let sides = [
                        node.child_by_field_name("left"),
                        node.child_by_field_name("right"),
                    ];
                    self.union_of(sides.into_iter().flatten().collect(), ctx)
                } else {
                    TypeExpr::Unknown
                }
            }
            kind => match literal_type(kind) {
                Some(class) => TypeExpr::named(class),
                None => TypeExpr::Unknown,
            },
        }
    }

    fn union_of(&mut self, nodes: Vec<Node<'t>>, ctx: &Ctx) -> TypeExpr {
        let mut types = Vec::new();
        for node in nodes {
            match self.ty(node, ctx) {
                TypeExpr::Unknown => return TypeExpr::Unknown,
                TypeExpr::Named { ref path, .. } if path == &["NilClass"] => {}
                ty => {
                    if !types.contains(&ty) {
                        types.push(ty);
                    }
                }
            }
        }
        match types.len() {
            0 => TypeExpr::Unknown,
            1 => types.pop().unwrap_or(TypeExpr::Unknown),
            _ => TypeExpr::Union(types),
        }
    }

    // ----------------------------------------------------------------------
    // Definitions
    // ----------------------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    fn symbol(
        &mut self,
        node: Node,
        name: String,
        qualified_name: String,
        kind: SymbolKind,
        ctx: &Ctx,
        facts: SymbolFacts,
        decorators: Vec<String>,
    ) -> usize {
        let signature = self
            .text(node)
            .lines()
            .next()
            .unwrap_or_default()
            .trim()
            .to_string();
        self.out.symbols.push(ParsedSymbol {
            name,
            qualified_name,
            kind,
            line_start: node.start_position().row as u32 + 1,
            line_end: node.end_position().row as u32 + 1,
            is_exported: true,
            signature,
            decorators,
            parent_name: ctx
                .owner
                .map(|o| self.out.symbols[o].qualified_name.clone()),
            parent_index: ctx.owner,
            facts,
        });
        self.out.symbols.len() - 1
    }

    /// A method defined in the current context.
    fn method_symbol(
        &mut self,
        node: Node,
        name: &str,
        singleton: bool,
        ctx: &Ctx,
        mut decorators: Vec<String>,
    ) -> usize {
        if ctx.detached {
            decorators.push(OBJECT_SINGLETON.to_string());
        }
        if ctx.in_block && !ctx.spec {
            decorators.push(IN_BLOCK.to_string());
        }
        let kind = if ctx.owner.is_some() {
            SymbolKind::Method
        } else {
            SymbolKind::Function
        };
        let facts = SymbolFacts {
            has_receiver: !singleton,
            ..Default::default()
        };
        let qualified = ctx.member_name(name, singleton);
        self.symbol(
            node,
            name.to_string(),
            qualified,
            kind,
            ctx,
            facts,
            decorators,
        )
    }

    fn heritage(&mut self, child: usize, parent: TypeExpr, kind: HeritageKind) {
        self.out.heritage.push(ParsedHeritage {
            module: Vec::new(),
            child: TypeExpr::named(&self.out.symbols[child].qualified_name),
            child_index: Some(child),
            parent,
            kind,
            type_params: Vec::new(),
            assoc_types: Vec::new(),
        });
    }

    /// `class` and `module`; `kind` says which.
    fn class_like(&mut self, node: Node<'t>, kind: SymbolKind, ctx: &Ctx) {
        let Some(name_node) = node.child_by_field_name("name") else {
            self.walk_children(node, ctx);
            return;
        };
        let path = constant_path(name_node, self.src)
            .unwrap_or_else(|| vec![self.text(name_node).to_string()]);
        let name = path.last().cloned().unwrap_or_default();
        let written = path
            .iter()
            .filter(|s| !s.is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join("::");
        let qualified = if path.first().is_some_and(String::is_empty) {
            written
        } else {
            ctx.nested_name(&written)
        };
        let facts = SymbolFacts {
            declared_type: Some(TypeExpr::Named {
                path,
                args: Vec::new(),
            }),
            ..Default::default()
        };
        let index = self.symbol(node, name, qualified.clone(), kind, ctx, facts, Vec::new());
        if let Some(superclass) = node.child_by_field_name("superclass") {
            let expr = named_children(superclass).into_iter().next();
            if let Some(expr) = expr {
                let parent = match constant_path(expr, self.src) {
                    Some(path) => TypeExpr::Named {
                        path,
                        args: Vec::new(),
                    },
                    // `class Point < Struct.new(:x)`: a class made at run time.
                    None => TypeExpr::Unknown,
                };
                self.heritage(index, parent, HeritageKind::Extends);
                self.walk(expr, ctx);
            }
        }
        let inner = Ctx {
            owner: Some(index),
            owner_name: qualified,
            caller: Some(index),
            self_is: SelfIs::Class,
            singleton: false,
            spec: false,
            in_block: false,
            detached: false,
        };
        let body = node.child_by_field_name("body");
        self.push_hard(body, None);
        if let Some(body) = body {
            self.walk_children(body, &inner);
        }
        self.pop_hard();
    }

    /// `class << self` and `class << obj`.
    fn singleton_class(&mut self, node: Node<'t>, ctx: &Ctx) {
        let on_self = node
            .child_by_field_name("value")
            .is_some_and(|v| v.kind() == "self");
        // `class << self` where `self` is the enclosing class opens its
        // singleton class; anywhere else (in a method, in a block run with
        // another `self`) the singleton class of some other object.
        let on_class = on_self && ctx.self_is == SelfIs::Class && !ctx.detached;
        let inner = Ctx {
            singleton: true,
            detached: !on_class,
            self_is: if on_class {
                SelfIs::Class
            } else {
                SelfIs::Unknown
            },
            // Its body is a class body, where `attr_*` and the like define.
            caller: ctx.owner,
            ..ctx.clone()
        };
        let body = node.child_by_field_name("body");
        self.push_hard(body, None);
        if let Some(body) = body {
            self.walk_children(body, &inner);
        }
        self.pop_hard();
    }

    fn method(&mut self, node: Node<'t>, ctx: &Ctx) {
        let Some(name_node) = node.child_by_field_name("name") else {
            return;
        };
        let name = self.text(name_node).to_string();
        let mut decorators = Vec::new();
        if ctx.owner.is_some_and(|o| self.module_function.contains(&o)) && !ctx.singleton {
            decorators.push(MODULE_FUNCTION.to_string());
        }
        let singleton = ctx.singleton;
        let index = self.method_symbol(node, &name, singleton, ctx, decorators);
        let self_is = if ctx.detached {
            SelfIs::Unknown
        } else if singleton {
            SelfIs::Class
        } else {
            SelfIs::Instance
        };
        self.method_body(node, index, self_is, ctx);
    }

    fn singleton_method(&mut self, node: Node<'t>, ctx: &Ctx) {
        let Some(name_node) = node.child_by_field_name("name") else {
            return;
        };
        let name = self.text(name_node).to_string();
        // `def self.x`, or `def Name.x` inside `class Name`.
        let on_owner = node.child_by_field_name("object").is_some_and(|object| {
            object.kind() == "self"
                || (object.kind() == "constant"
                    && ctx
                        .owner
                        .is_some_and(|o| self.out.symbols[o].name == self.text(object)))
        });
        let inner_ctx = Ctx {
            detached: ctx.detached || !on_owner,
            ..ctx.clone()
        };
        let index = self.method_symbol(node, &name, true, &inner_ctx, Vec::new());
        let self_is = if on_owner {
            SelfIs::Class
        } else {
            SelfIs::Unknown
        };
        self.method_body(node, index, self_is, ctx);
    }

    fn method_body(&mut self, node: Node<'t>, index: usize, self_is: SelfIs, ctx: &Ctx) {
        let inner = Ctx {
            caller: Some(index),
            self_is,
            in_block: false,
            spec: false,
            ..ctx.clone()
        };
        let params = node.child_by_field_name("parameters");
        let body = node.child_by_field_name("body");
        self.push_hard(body, params);
        if let Some(params) = params {
            self.parameter_defaults(params, &inner);
        }
        if let Some(body) = body {
            self.walk(body, &inner);
        }
        self.pop_hard();
    }

    /// Default values of parameters are expressions evaluated in the method.
    fn parameter_defaults(&mut self, params: Node<'t>, ctx: &Ctx) {
        for param in named_children(params) {
            if let Some(value) = param.child_by_field_name("value") {
                self.walk(value, ctx);
            }
        }
    }

    /// `attr_reader :a, :b` and the like.
    fn accessors(&mut self, call: Node<'t>, which: &str, ctx: &Ctx) {
        for arg in arguments(call) {
            let Some(name) = literal_name(arg, self.src) else {
                continue;
            };
            if name.is_empty() {
                continue;
            }
            if matches!(which, "attr_reader" | "attr_accessor" | "attr") {
                self.method_symbol(arg, &name, ctx.singleton, ctx, Vec::new());
            }
            if matches!(which, "attr_writer" | "attr_accessor") {
                self.method_symbol(arg, &format!("{name}="), ctx.singleton, ctx, Vec::new());
            }
        }
    }

    fn alias(&mut self, node: Node, new: &str, old: &str, ctx: &Ctx) {
        if new.is_empty() || old.is_empty() {
            return;
        }
        self.method_symbol(
            node,
            new,
            ctx.singleton,
            ctx,
            vec![format!("{ALIAS_PREFIX}{old}")],
        );
    }

    /// A Minitest `describe` block: a class whose body is the block.
    fn describe(&mut self, call: Node<'t>, block: Node<'t>, ctx: &Ctx) {
        let description = arguments(call)
            .first()
            .map(|arg| {
                constant_path(*arg, self.src)
                    .map(|p| p.join("::"))
                    .or_else(|| literal_name(*arg, self.src))
                    .unwrap_or_else(|| self.text(*arg).to_string())
            })
            .unwrap_or_default();
        let name = format!("describe {description}");
        let qualified = ctx.nested_name(&name);
        let index = self.symbol(
            call,
            name,
            qualified.clone(),
            SymbolKind::Class,
            ctx,
            SymbolFacts::default(),
            vec![DESCRIBE.to_string()],
        );
        for arg in arguments(call) {
            self.walk(arg, ctx);
        }
        let inner = Ctx {
            owner: Some(index),
            owner_name: qualified,
            caller: Some(index),
            self_is: SelfIs::Class,
            singleton: false,
            spec: true,
            in_block: true,
            detached: false,
        };
        // A block sees the local variables around it.
        self.block_body(block, &inner, false);
    }

    /// `it "…" do … end`, `before do … end`, `let(:name) { … }` in a
    /// `describe` block: a method of it.
    fn spec_method(
        &mut self,
        call: Node<'t>,
        block: Node<'t>,
        name: String,
        spec_block: bool,
        ctx: &Ctx,
    ) {
        let decorators = if spec_block {
            vec![SPEC_BLOCK.to_string()]
        } else {
            Vec::new()
        };
        let index = self.method_symbol(call, &name, false, ctx, decorators);
        let inner = Ctx {
            caller: Some(index),
            self_is: SelfIs::Instance,
            spec: false,
            in_block: false,
            ..ctx.clone()
        };
        self.block_body(block, &inner, false);
    }

    /// The body of a block: a scope of its own, hard when the block is a
    /// method or class body.
    fn block_body(&mut self, block: Node<'t>, ctx: &Ctx, hard: bool) {
        let params = block.child_by_field_name("parameters");
        let body = block.child_by_field_name("body");
        if hard {
            self.push_hard(body, params);
        } else {
            self.push_soft(params, body);
        }
        if let Some(params) = params {
            self.parameter_defaults(params, ctx);
        }
        if let Some(body) = body {
            self.walk(body, ctx);
        }
        if hard {
            self.pop_hard();
        } else {
            self.scopes.pop();
        }
    }

    /// `Name = Class.new(Base) do … end`, `Name = Struct.new(:a) do … end`,
    /// `Name = Module.new do … end`: a class or module named by a constant.
    fn constant_class(
        &mut self,
        assignment: Node<'t>,
        name: &str,
        call: Node<'t>,
        ctx: &Ctx,
    ) -> bool {
        let Some(method) = method_node(call) else {
            return false;
        };
        let Some(receiver) = call.child_by_field_name("receiver") else {
            return false;
        };
        let maker = self.text(receiver);
        let kind = match (maker, self.text(method)) {
            ("Class" | "::Class", "new") | ("Struct" | "::Struct", "new") => SymbolKind::Class,
            ("Data" | "::Data", "define") => SymbolKind::Class,
            ("Module" | "::Module", "new") => SymbolKind::Module,
            _ => return false,
        };
        let qualified = ctx.nested_name(name);
        let facts = SymbolFacts {
            declared_type: Some(TypeExpr::named(name)),
            ..Default::default()
        };
        let index = self.symbol(
            assignment,
            name.to_string(),
            qualified.clone(),
            kind,
            ctx,
            facts,
            Vec::new(),
        );
        let inner = Ctx {
            owner: Some(index),
            owner_name: qualified,
            caller: Some(index),
            self_is: SelfIs::Class,
            singleton: false,
            spec: false,
            in_block: false,
            detached: false,
        };
        let args = arguments(call);
        match maker.trim_start_matches("::") {
            "Class" => {
                let parent = args
                    .first()
                    .and_then(|a| constant_path(*a, self.src))
                    .map(|path| TypeExpr::Named {
                        path,
                        args: Vec::new(),
                    });
                if let Some(parent) = parent {
                    self.heritage(index, parent, HeritageKind::Extends);
                }
            }
            "Struct" | "Data" => {
                // The members are readers (and, for a Struct, writers) of
                // a class the library makes.
                self.heritage(index, TypeExpr::Unknown, HeritageKind::Extends);
                for arg in &args {
                    if arg.kind() != "simple_symbol" {
                        continue;
                    }
                    let Some(member) = literal_name(*arg, self.src) else {
                        continue;
                    };
                    self.method_symbol(*arg, &member, false, &inner, Vec::new());
                    if maker.trim_start_matches("::") == "Struct" {
                        self.method_symbol(*arg, &format!("{member}="), false, &inner, Vec::new());
                    }
                }
            }
            _ => {}
        }
        for arg in &args {
            self.walk(*arg, ctx);
        }
        if let Some(block) = block_of(call) {
            self.block_body(block, &inner, true);
        }
        true
    }

    // ----------------------------------------------------------------------
    // Calls
    // ----------------------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    fn record(
        &mut self,
        name_node: Node,
        name: String,
        form: CallForm,
        receiver: Option<Node<'t>>,
        separator: &str,
        receiver_type: TypeExpr,
        arg_count: usize,
        ctx: &Ctx,
    ) {
        let receiver_text = receiver.map(|r| {
            let compact: String = self.text(r).split_whitespace().collect();
            if compact.len() > 80 {
                "…".to_string()
            } else {
                compact
            }
        });
        let callee_name = match &receiver_text {
            Some(r) => format!("{r}{separator}{name}"),
            None => name.clone(),
        };
        let qualifier = match (&form, receiver) {
            (CallForm::Path, Some(r)) => constant_path(r, self.src).map(|p| p.join("::")),
            _ => None,
        };
        self.out.calls.push(ParsedCall {
            caller_name: ctx
                .caller
                .map(|c| self.out.symbols[c].qualified_name.clone())
                .unwrap_or_else(|| "<main>".to_string()),
            callee_name,
            line: name_node.start_position().row as u32 + 1,
            col: Some(name_node.start_position().column as u32),
            form,
            qualifier,
            receiver: receiver_text,
            receiver_type: Some(receiver_type),
            caller_index: ctx.caller,
            module: Vec::new(),
            arg_count: Some(arg_count as u32),
        });
    }

    /// A call to `name` on the receiver of `call` (or on `self`).
    fn record_on(
        &mut self,
        call: Node<'t>,
        name_node: Node,
        name: String,
        arg_count: usize,
        ctx: &Ctx,
    ) {
        let receiver = call.child_by_field_name("receiver");
        let separator = call
            .child_by_field_name("operator")
            .map(|o| self.text(o))
            .unwrap_or(".");
        let (form, receiver_type) = match receiver {
            None => (CallForm::Free, self_type(ctx.self_is)),
            Some(r) => match constant_path(r, self.src) {
                Some(path) => (CallForm::Path, TypeExpr::Item { path }),
                None => (CallForm::Method, self.ty(r, ctx)),
            },
        };
        self.record(
            name_node,
            name,
            form,
            receiver,
            separator,
            receiver_type,
            arg_count,
            ctx,
        );
    }

    fn call(&mut self, node: Node<'t>, ctx: &Ctx) {
        let Some(method) = method_node(node) else {
            // `super(…)`, an operator method: only what is inside.
            self.walk_children(node, ctx);
            return;
        };
        let name = self.text(method).to_string();
        let receiver = node.child_by_field_name("receiver");
        let block = block_of(node);
        let args = arguments(node);
        let in_body = ctx.caller == ctx.owner || (ctx.owner.is_none() && ctx.caller.is_none());

        if receiver.is_none()
            && DEFINING_CALLS.contains(&name.as_str())
            && self.defining_call(node, &name, &args, block, in_body, ctx)
        {
            return;
        }

        self.record_on(node, method, name.clone(), args.len(), ctx);
        if let Some(receiver) = receiver {
            self.walk(receiver, ctx);
        }
        if let Some(arguments) = node.child_by_field_name("arguments") {
            self.walk(arguments, ctx);
        }
        if let Some(block) = block {
            let changes_self = SELF_CHANGING.contains(&name.as_str())
                || (matches!(name.as_str(), "new")
                    && receiver.is_some_and(|r| {
                        matches!(self.text(r), "Class" | "Module" | "Struct" | "::Class")
                    }));
            let inner = Ctx {
                self_is: if changes_self {
                    SelfIs::Unknown
                } else {
                    ctx.self_is
                },
                in_block: true,
                spec: false,
                ..ctx.clone()
            };
            self.block_body(block, &inner, false);
        }
    }

    /// `attr_*`, `include`, `describe` and the other calls that define
    /// something. True when the call was taken as a definition.
    fn defining_call(
        &mut self,
        node: Node<'t>,
        name: &str,
        args: &[Node<'t>],
        block: Option<Node<'t>>,
        in_body: bool,
        ctx: &Ctx,
    ) -> bool {
        match name {
            "require" | "require_relative" => {
                if let Some(path) = args.first().and_then(|a| literal_name(*a, self.src)) {
                    self.out.imports.push(ParsedImport {
                        imported_name: path.clone(),
                        module_path: path,
                        line: node.start_position().row as u32 + 1,
                        is_external: name == "require",
                        original_name: None,
                        kind: crate::parse::types::ImportKind::Named,
                    });
                }
                true
            }
            "attr_reader" | "attr_writer" | "attr_accessor" | "attr" if in_body => {
                self.accessors(node, name, ctx);
                true
            }
            "include" | "extend" | "prepend" if in_body => {
                let Some(owner) = ctx.owner else {
                    return false;
                };
                let kind = match (name, ctx.singleton) {
                    ("include", false) => HeritageKind::Mixin,
                    ("prepend", false) => HeritageKind::Prepend,
                    _ => HeritageKind::SingletonMixin,
                };
                for arg in args {
                    let parent = if arg.kind() == "self" {
                        TypeExpr::named("Self")
                    } else {
                        match constant_path(*arg, self.src) {
                            Some(path) => TypeExpr::Named {
                                path,
                                args: Vec::new(),
                            },
                            None => TypeExpr::Unknown,
                        }
                    };
                    self.heritage(owner, parent, kind);
                }
                true
            }
            "module_function" if in_body => {
                let Some(owner) = ctx.owner else {
                    return false;
                };
                if args.is_empty() {
                    self.module_function.insert(owner);
                } else {
                    // A copy of each named method, as a singleton method.
                    for arg in args {
                        if let Some(method) = literal_name(*arg, self.src) {
                            self.method_symbol(*arg, &method, true, ctx, Vec::new());
                        }
                    }
                }
                true
            }
            "alias_method" if in_body => {
                if let [new, old, ..] = args {
                    if let (Some(new), Some(old)) =
                        (literal_name(*new, self.src), literal_name(*old, self.src))
                    {
                        self.alias(node, &new, &old, ctx);
                    }
                }
                true
            }
            "describe" if (in_body || ctx.spec) => match block {
                Some(block) => {
                    self.describe(node, block, ctx);
                    true
                }
                None => false,
            },
            "it" | "before" | "after" if ctx.spec || self.in_class_body(in_body, ctx) => {
                match block {
                    Some(block) => {
                        let label = if name == "it" {
                            args.first()
                                .and_then(|a| literal_name(*a, self.src))
                                .unwrap_or_else(|| "it".to_string())
                        } else {
                            name.to_string()
                        };
                        self.spec_method(node, block, label, true, ctx);
                        true
                    }
                    None => false,
                }
            }
            "let" if ctx.spec || self.in_class_body(in_body, ctx) => {
                match (block, args.first().and_then(|a| literal_name(*a, self.src))) {
                    (Some(block), Some(method)) => {
                        self.spec_method(node, block, method, false, ctx);
                        true
                    }
                    _ => false,
                }
            }
            _ => false,
        }
    }

    /// The body of a class, where Minitest's DSL defines methods too
    /// (`class FooTest < Minitest::Spec; it "…" do … end`).
    fn in_class_body(&self, in_body: bool, ctx: &Ctx) -> bool {
        in_body
            && ctx
                .owner
                .is_some_and(|o| self.out.symbols[o].kind == SymbolKind::Class)
    }

    // ----------------------------------------------------------------------
    // Walk
    // ----------------------------------------------------------------------

    fn walk_children(&mut self, node: Node<'t>, ctx: &Ctx) {
        for child in named_children(node) {
            self.walk(child, ctx);
        }
    }

    fn walk(&mut self, node: Node<'t>, ctx: &Ctx) {
        match node.kind() {
            "class" => self.class_like(node, SymbolKind::Class, ctx),
            "module" => self.class_like(node, SymbolKind::Module, ctx),
            "singleton_class" => self.singleton_class(node, ctx),
            "method" => self.method(node, ctx),
            "singleton_method" => self.singleton_method(node, ctx),
            "call" => self.call(node, ctx),
            "identifier" => {
                let name = self.text(node);
                // A bare `module_function`: the `def`s after it are module
                // functions.
                if name == "module_function" && ctx.owner.is_some() && ctx.caller == ctx.owner {
                    if let Some(owner) = ctx.owner {
                        self.module_function.insert(owner);
                    }
                    return;
                }
                if !self.is_local(name) {
                    let receiver_type = self_type(ctx.self_is);
                    self.record(
                        node,
                        name.to_string(),
                        CallForm::Free,
                        None,
                        ".",
                        receiver_type,
                        0,
                        ctx,
                    );
                }
            }
            "assignment" => self.assignment(node, ctx),
            "operator_assignment" => {
                let left = node.child_by_field_name("left");
                if let Some(left) = left {
                    match left.kind() {
                        "identifier" => {
                            let name = self.text(left).to_string();
                            self.declare(&name);
                        }
                        // `x.count += 1` reads with `count` and writes with `count=`.
                        "call" => {
                            if let Some(method) = method_node(left) {
                                let name = self.text(method).to_string();
                                self.record_on(left, method, name.clone(), 0, ctx);
                                self.record_on(left, method, format!("{name}="), 1, ctx);
                            }
                            if let Some(receiver) = left.child_by_field_name("receiver") {
                                self.walk(receiver, ctx);
                            }
                        }
                        _ => self.walk(left, ctx),
                    }
                }
                if let Some(right) = node.child_by_field_name("right") {
                    self.walk(right, ctx);
                }
            }
            "alias" => {
                if let (Some(new), Some(old)) = (
                    node.child_by_field_name("name"),
                    node.child_by_field_name("alias"),
                ) {
                    let (new, old) = (self.text(new).to_string(), self.text(old).to_string());
                    self.alias(node, &new, &old, ctx);
                }
            }
            "block" | "do_block" | "lambda" => {
                let inner = Ctx {
                    in_block: true,
                    spec: false,
                    ..ctx.clone()
                };
                let block = if node.kind() == "lambda" {
                    node.child_by_field_name("body")
                } else {
                    Some(node)
                };
                if let Some(block) = block {
                    let params = if node.kind() == "lambda" {
                        node.child_by_field_name("parameters")
                    } else {
                        block.child_by_field_name("parameters")
                    };
                    let body = block.child_by_field_name("body");
                    self.push_soft(params, body);
                    if let Some(params) = params {
                        self.parameter_defaults(params, &inner);
                    }
                    if let Some(body) = body {
                        self.walk(body, &inner);
                    }
                    self.scopes.pop();
                }
            }
            "method_parameters" | "block_parameters" | "lambda_parameters" => {
                self.parameter_defaults(node, ctx);
            }
            "exception_variable" => {
                let mut names = Vec::new();
                bound_names(node, self.src, &mut names);
                for name in names {
                    self.declare(&name);
                }
            }
            "for" => {
                if let Some(pattern) = node.child_by_field_name("pattern") {
                    let mut names = Vec::new();
                    bound_names(pattern, self.src, &mut names);
                    for name in names {
                        self.declare(&name);
                    }
                }
                for field in ["value", "body"] {
                    if let Some(child) = node.child_by_field_name(field) {
                        self.walk(child, ctx);
                    }
                }
            }
            "in_clause" => {
                if let Some(pattern) = node.child_by_field_name("pattern") {
                    let mut names = Vec::new();
                    bound_names(pattern, self.src, &mut names);
                    for name in names {
                        self.declare(&name);
                    }
                }
                for field in ["guard", "body"] {
                    if let Some(child) = node.child_by_field_name(field) {
                        self.walk(child, ctx);
                    }
                }
            }
            // `defined?(x)` asks about a name without calling it.
            "unary" if self.text(node).starts_with("defined?") => {}
            // A key in `{ name: value }` is a symbol, not a call.
            "pair" => {
                if let Some(key) = node.child_by_field_name("key") {
                    if !matches!(key.kind(), "hash_key_symbol" | "simple_symbol" | "string") {
                        self.walk(key, ctx);
                    }
                }
                if let Some(value) = node.child_by_field_name("value") {
                    self.walk(value, ctx);
                }
            }
            // `undef name` names a method without calling it.
            "comment" | "heredoc_end" | "undef" => {}
            _ => self.walk_children(node, ctx),
        }
    }

    fn assignment(&mut self, node: Node<'t>, ctx: &Ctx) {
        let (Some(left), right) = (
            node.child_by_field_name("left"),
            node.child_by_field_name("right"),
        ) else {
            self.walk_children(node, ctx);
            return;
        };
        match left.kind() {
            "identifier" => {
                let name = self.text(left).to_string();
                self.declare(&name);
            }
            "constant" => {
                let name = self.text(left).to_string();
                if let Some(right) = right {
                    if right.kind() == "call" && self.constant_class(node, &name, right, ctx) {
                        return;
                    }
                    let qualified = ctx.nested_name(&name);
                    self.symbol(
                        node,
                        name,
                        qualified,
                        SymbolKind::Constant,
                        ctx,
                        SymbolFacts::default(),
                        Vec::new(),
                    );
                }
            }
            // `x.size = 1` calls the writer `size=`.
            "call" => {
                if let Some(method) = method_node(left) {
                    let name = format!("{}=", self.text(method));
                    self.record_on(left, method, name, 1, ctx);
                }
                if let Some(receiver) = left.child_by_field_name("receiver") {
                    self.walk(receiver, ctx);
                }
            }
            "left_assignment_list" => {
                let mut names = Vec::new();
                for item in named_children(left) {
                    match item.kind() {
                        "identifier" => names.push(self.text(item).to_string()),
                        "rest_assignment" => {
                            for inner in named_children(item) {
                                if inner.kind() == "identifier" {
                                    names.push(self.text(inner).to_string());
                                } else {
                                    self.walk(inner, ctx);
                                }
                            }
                        }
                        "call" => {
                            if let Some(method) = method_node(item) {
                                let name = format!("{}=", self.text(method));
                                self.record_on(item, method, name, 1, ctx);
                            }
                            if let Some(receiver) = item.child_by_field_name("receiver") {
                                self.walk(receiver, ctx);
                            }
                        }
                        "destructured_left_assignment" => bound_names(item, self.src, &mut names),
                        _ => self.walk(item, ctx),
                    }
                }
                for name in names {
                    self.declare(&name);
                }
            }
            _ => self.walk(left, ctx),
        }
        if let Some(right) = right {
            self.walk(right, ctx);
        }
    }
}

impl LanguageParser for RubyParser {
    fn language(&self) -> Language {
        Language::Ruby
    }

    fn parse_file(&self, source: &str, file_path: &str) -> anyhow::Result<ParseResult> {
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&tree_sitter_ruby::LANGUAGE.into())?;

        let tree = parser
            .parse(source, None)
            .ok_or_else(|| anyhow::anyhow!("Failed to parse {}", file_path))?;

        let root = tree.root_node();
        crate::parse::ensure_walkable(root, file_path)?;
        let mut walker = Walker {
            src: source.as_bytes(),
            out: ParseResult {
                syntax_error_count: crate::parse::count_syntax_errors(root),
                syntax_error_line: crate::parse::first_syntax_error_line(root),
                ..ParseResult::default()
            },
            scopes: Vec::new(),
            module_function: HashSet::new(),
            evaluating: Vec::new(),
        };
        let ctx = Ctx::top();
        walker.push_hard(Some(root), None);
        walker.walk_children(root, &ctx);
        walker.pop_hard();
        Ok(walker.out)
    }
}
