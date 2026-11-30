//! Facts the Java and C# parsers record for `crate::resolve::java_cs`.
//!
//! Nothing here is resolved: a parser writes down what the source says, as
//! `TypeExpr` values, and the resolver evaluates them against the whole
//! index.
//!
//! # A call row
//!
//! `ParsedCall::receiver_type` is a tuple of three parts:
//!
//! 1. the receiver: the type of the expression before the dot, `Unknown`
//!    for a bare name, `Named [LOCAL]` for a bare name bound to a local
//!    value (a C# delegate), or for `new T(…)` the type `T` as written;
//! 2. the arguments, in order, each as the type of its expression. A C#
//!    named argument is `Field { base, name: "=name" }`;
//! 3. the explicit type arguments (`this.<T>f()`, `F<T>()`).
//!
//! The value of a call expression is `TypeExpr::Call` whose `receiver` is
//! that tuple.
//!
//! # Expressions
//!
//! A local variable or parameter is replaced by the description of its
//! type where it is used. A name the method does not bind is
//! `Item { path: [name] }`, and a dotted chain of such names
//! `Item { path: [a, b, c] }`: a field of an enclosing class, a type, or a
//! package or namespace followed by a type, which only the resolver can
//! tell apart. `expr.f` is `Field { base, name: f }`, `a[i]` is
//! `Inner(a)`, an element of `for (x : a)` (`foreach`) is
//! `Named [EACH] [a]`, `c ? a : b` is `Union [a, b]`.
//!
//! Markers, all `Named` with a path starting with `#`: [`THIS`] (with the
//! class name for `Outer.this`), [`SUPER`] (with the interface name for
//! `I.super`; C# `base` too), [`NULL`], [`INT`] (an integer literal),
//! [`ARRAY`] (element type as the one argument), [`OP`] (operator as the
//! second segment, operands as arguments), [`LAMBDA`] (one argument per
//! parameter), [`METHOD_REF`], [`AWAIT`], [`CLASS_LITERAL`].
//!
//! Primitive types are their keyword (`int`, `boolean`, C# `bool`); C#
//! aliases of library types are written as those types (`string` is
//! `System.String`).
//!
//! # Declarations
//!
//! A method's `facts.params` are `Field { base: type, name }`, the name
//! prefixed with `*` for a Java varargs or C# `params` parameter and with
//! `=` for a C# parameter with a default value; `facts.declared_type` is
//! its return type, `facts.type_params` its own type parameters, and
//! `facts.has_receiver` says it is not `static`. A C# extension method
//! has its extended type as `facts.owner`. A constructor is a `Method`
//! named as its class with the decorator [`CONSTRUCTOR`]. A class's
//! `facts.type_params` are its type parameters. Decorators hold the
//! modifiers as written, and [`ANONYMOUS`], [`ENUM_CONSTANT`], `struct`,
//! `record` or `static_class` for those kinds of declaration.
//!
//! Fields, C# properties and enum constants are `ParsedField`s of their
//! class; `extends` and `implements` (a C# base list is all `Extends`)
//! are `ParsedHeritage`. An anonymous class, and a Java enum constant
//! with a body, extends the type it is written with.
//!
//! The package (Java) is a `ParsedBinding` of kind `Module` with an empty
//! name. Imports and usings are bindings too: a single-type import or a
//! using alias is an `Item`, an on-demand import or a using of a namespace
//! a `Glob`; a static import has [`STATIC`] as the first segment of its
//! target. A C# using written inside a namespace block has that
//! namespace as its `module`, as do symbols and calls written there.

use crate::parse::types::TypeExpr;

pub const THIS: &str = "#this";
pub const SUPER: &str = "#super";
pub const NULL: &str = "#null";
pub const INT: &str = "#int";
pub const ARRAY: &str = "#array";
pub const OP: &str = "#op";
pub const LAMBDA: &str = "#lambda";
pub const METHOD_REF: &str = "#mref";
pub const AWAIT: &str = "#await";
pub const CLASS_LITERAL: &str = "#class";
pub const EACH: &str = "#each";
pub const LOCAL: &str = "#local";
pub const STATIC: &str = "#static";

pub const CONSTRUCTOR: &str = "constructor";
pub const ANONYMOUS: &str = "anonymous";
pub const ENUM_CONSTANT: &str = "enum_constant";
pub const EXTENSION: &str = "extension";

/// The longest receiver kept verbatim in `ParsedCall::receiver`.
pub const MAX_RECEIVER_TEXT: usize = 120;
/// How deep a description may nest before it is cut to `Unknown`.
pub const MAX_DEPTH: usize = 32;

pub fn marker(name: &str) -> TypeExpr {
    TypeExpr::named(name)
}

pub fn marker_with(name: &str, args: Vec<TypeExpr>) -> TypeExpr {
    TypeExpr::Named {
        path: vec![name.to_string()],
        args,
    }
}

pub fn path_type(path: &[&str]) -> TypeExpr {
    TypeExpr::Named {
        path: path.iter().map(|s| s.to_string()).collect(),
        args: Vec::new(),
    }
}

pub fn array_of(element: TypeExpr) -> TypeExpr {
    marker_with(ARRAY, vec![element])
}

pub fn operator(op: &str, operands: Vec<TypeExpr>) -> TypeExpr {
    TypeExpr::Named {
        path: vec![OP.to_string(), op.to_string()],
        args: operands,
    }
}

/// `Unknown` in place of a description nested too deep to be worth keeping.
pub fn capped(ty: TypeExpr) -> TypeExpr {
    if ty.depth() > MAX_DEPTH {
        TypeExpr::Unknown
    } else {
        ty
    }
}

/// The receiver text kept on a call row: whitespace removed, cut short.
pub fn receiver_text(text: &str) -> String {
    let compact: String = text.split_whitespace().collect();
    if compact.len() <= MAX_RECEIVER_TEXT {
        return compact;
    }
    let mut end = MAX_RECEIVER_TEXT;
    while !compact.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &compact[..end])
}

/// The value of a call: what the resolver evaluates for `f(x).g()`.
pub fn call_value(form: crate::parse::types::CallForm, name: &str, row: &TypeExpr) -> TypeExpr {
    TypeExpr::Call {
        form,
        name: name.to_string(),
        qualifier: Vec::new(),
        receiver: Some(Box::new(row.clone())),
    }
}

/// A call row: receiver, arguments and type arguments.
pub fn call_row(receiver: TypeExpr, args: Vec<TypeExpr>, type_args: Vec<TypeExpr>) -> TypeExpr {
    TypeExpr::Tuple(vec![
        capped(receiver),
        TypeExpr::Tuple(args.into_iter().map(capped).collect()),
        TypeExpr::Tuple(type_args),
    ])
}
