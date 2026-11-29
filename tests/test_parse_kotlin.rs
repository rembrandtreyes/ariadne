//! What the Kotlin parser records: declarations, and for every call the
//! facts the resolver decides it by.

use ariadne::parse::kotlin::{KotlinParser, LAMBDA, LOCAL_FN, THIS, TRAILING};
use ariadne::parse::types::{
    BindingKind, CallForm, HeritageKind, ParseResult, ParsedCall, ParsedSymbol, SymbolKind,
    TypeExpr,
};
use ariadne::parse::LanguageParser;

fn parse(source: &str) -> ParseResult {
    KotlinParser::new()
        .parse_file(source, "Sample.kt")
        .expect("parses")
}

fn sym<'a>(result: &'a ParseResult, qualified: &str) -> &'a ParsedSymbol {
    let found: Vec<&ParsedSymbol> = result
        .symbols
        .iter()
        .filter(|s| s.qualified_name == qualified)
        .collect();
    assert_eq!(
        found.len(),
        1,
        "one symbol `{qualified}`; have {:?}",
        result
            .symbols
            .iter()
            .map(|s| &s.qualified_name)
            .collect::<Vec<_>>()
    );
    found[0]
}

fn call<'a>(result: &'a ParseResult, line: u32, name: &str) -> &'a ParsedCall {
    let found: Vec<&ParsedCall> = result
        .calls
        .iter()
        .filter(|c| c.line == line && c.callee_name == name)
        .collect();
    assert_eq!(
        found.len(),
        1,
        "one call `{name}` on line {line}; have {:?}",
        result
            .calls
            .iter()
            .map(|c| (c.line, &c.callee_name))
            .collect::<Vec<_>>()
    );
    found[0]
}

/// The four parts of a call row: receiver, arguments, type arguments and
/// enclosing lambdas.
fn facts(call: &ParsedCall) -> (TypeExpr, Vec<TypeExpr>, Vec<TypeExpr>, Vec<TypeExpr>) {
    let Some(TypeExpr::Tuple(parts)) = &call.receiver_type else {
        panic!("call facts are a tuple: {call:?}");
    };
    let list = |part: &TypeExpr| match part {
        TypeExpr::Tuple(items) => items.clone(),
        other => panic!("a tuple: {other:?}"),
    };
    assert_eq!(parts.len(), 4, "{call:?}");
    (
        parts[0].clone(),
        list(&parts[1]),
        list(&parts[2]),
        list(&parts[3]),
    )
}

fn named(path: &[&str]) -> TypeExpr {
    TypeExpr::Named {
        path: path.iter().map(|s| s.to_string()).collect(),
        args: Vec::new(),
    }
}

fn item(path: &[&str]) -> TypeExpr {
    TypeExpr::Item {
        path: path.iter().map(|s| s.to_string()).collect(),
    }
}

fn param(name: &str, ty: TypeExpr) -> TypeExpr {
    TypeExpr::Field {
        base: Box::new(ty),
        name: name.to_string(),
    }
}

// ---------------------------------------------------------------------------
// Packages and imports
// ---------------------------------------------------------------------------

#[test]
fn package_and_imports_become_bindings() {
    let result = parse(
        "package com.example.app\n\
         \n\
         import com.example.lib.Helper\n\
         import com.example.lib.util.*\n\
         import com.example.lib.Thing as Other\n",
    );
    let bindings: Vec<(&str, String, BindingKind)> = result
        .bindings
        .iter()
        .map(|b| (b.name.as_str(), b.target.join("."), b.kind))
        .collect();
    assert_eq!(
        bindings,
        [
            ("", "com.example.app".to_string(), BindingKind::Module),
            (
                "Helper",
                "com.example.lib.Helper".to_string(),
                BindingKind::Item
            ),
            ("", "com.example.lib.util".to_string(), BindingKind::Glob),
            (
                "Other",
                "com.example.lib.Thing".to_string(),
                BindingKind::Item
            ),
        ]
    );
    let imports: Vec<(&str, &str, Option<&str>, u32)> = result
        .imports
        .iter()
        .map(|i| {
            (
                i.imported_name.as_str(),
                i.module_path.as_str(),
                i.original_name.as_deref(),
                i.line,
            )
        })
        .collect();
    assert_eq!(
        imports,
        [
            ("Helper", "com.example.lib.Helper", None, 3),
            ("*", "com.example.lib.util", None, 4),
            ("Other", "com.example.lib.Thing", Some("Thing"), 5),
        ]
    );
}

// ---------------------------------------------------------------------------
// Declarations
// ---------------------------------------------------------------------------

#[test]
fn classes_interfaces_objects_and_enums_are_symbols() {
    let result = parse(
        "class Plain\n\
         interface Listener { fun on(e: Event) }\n\
         fun interface Fn { fun call(x: Int): Int }\n\
         object Registry { fun get(n: String): Int = 1 }\n\
         enum class Token { A, B }\n\
         annotation class Json(val name: String)\n\
         data class Lookup<K, V : Any>(val key: K, val value: V?)\n\
         typealias Handler = (Event) -> Unit\n",
    );
    assert_eq!(sym(&result, "Plain").kind, SymbolKind::Class);
    assert_eq!(sym(&result, "Listener").kind, SymbolKind::Interface);
    assert_eq!(sym(&result, "Listener.on").kind, SymbolKind::Method);
    let function_interface = sym(&result, "Fn");
    assert_eq!(function_interface.kind, SymbolKind::Interface);
    assert!(function_interface.decorators.contains(&"fun".to_string()));
    let registry = sym(&result, "Registry");
    assert_eq!(registry.kind, SymbolKind::Class);
    assert!(registry.decorators.contains(&"object".to_string()));
    assert_eq!(sym(&result, "Registry.get").kind, SymbolKind::Method);
    assert_eq!(sym(&result, "Token").kind, SymbolKind::Enum);
    assert!(sym(&result, "Json")
        .decorators
        .contains(&"annotation".to_string()));
    let lookup = sym(&result, "Lookup");
    assert!(lookup.decorators.contains(&"data".to_string()));
    assert_eq!(
        lookup.facts.type_params,
        [
            ("K".to_string(), vec![]),
            ("V".to_string(), vec![named(&["Any"])])
        ]
    );
    let alias = sym(&result, "Handler");
    assert_eq!(alias.kind, SymbolKind::TypeAlias);
    assert_eq!(
        alias.facts.declared_type,
        Some(TypeExpr::Named {
            path: vec!["->".to_string()],
            args: vec![named(&["Unit"]), named(&["Event"])],
        })
    );
}

#[test]
fn a_symbol_spans_its_declaration_and_keeps_its_modifiers() {
    let result = parse(
        "package a\n\
         \n\
         @Suppress(\"x\")\n\
         internal abstract class Reader : Closeable {\n\
         \x20 @JvmStatic private fun peek(): Int = 1\n\
         }\n",
    );
    let reader = sym(&result, "Reader");
    assert_eq!((reader.line_start, reader.line_end), (3, 6));
    assert_eq!(reader.decorators, ["Suppress", "internal", "abstract"]);
    assert_eq!(
        reader.signature,
        "internal abstract class Reader : Closeable"
    );
    assert!(reader.is_exported);
    let peek = sym(&result, "Reader.peek");
    assert_eq!((peek.line_start, peek.line_end), (5, 5));
    assert_eq!(peek.decorators, ["JvmStatic", "private"]);
    assert_eq!(peek.signature, "private fun peek(): Int");
    assert!(!peek.is_exported, "private");
    assert_eq!(peek.parent_name.as_deref(), Some("Reader"));
    assert_eq!(peek.parent_index, Some(0));
}

#[test]
fn a_companion_object_is_named_companion_unless_it_has_a_name() {
    let result = parse(
        "class A { companion object { fun of(): A = A() } }\n\
         class B { companion object Factory { fun of(): B = B() } }\n",
    );
    let companion = sym(&result, "A.Companion");
    assert_eq!(companion.kind, SymbolKind::Class);
    assert!(companion.decorators.contains(&"companion".to_string()));
    assert!(companion.decorators.contains(&"object".to_string()));
    assert_eq!(sym(&result, "A.Companion.of").kind, SymbolKind::Method);
    assert_eq!(sym(&result, "B.Factory.of").kind, SymbolKind::Method);
}

#[test]
fn enum_entries_are_constants_that_extend_their_enum() {
    let result = parse(
        "enum class Token(val code: Int) {\n\
         \x20 A(1),\n\
         \x20 B(2) {\n\
         \x20   override fun f() = g()\n\
         \x20 };\n\
         \n\
         \x20 abstract fun f()\n\
         }\n",
    );
    let a = sym(&result, "Token.A");
    assert_eq!(a.kind, SymbolKind::Constant);
    assert!(a.decorators.contains(&"enum_entry".to_string()));
    assert_eq!(a.facts.declared_type, Some(named(&["Token"])));
    let b = sym(&result, "Token.B");
    assert_eq!((b.line_start, b.line_end), (3, 5));
    // A method of an entry's body belongs to the entry.
    assert_eq!(sym(&result, "Token.B.f").kind, SymbolKind::Method);
    assert_eq!(sym(&result, "Token.f").kind, SymbolKind::Method);
    assert_eq!(call(&result, 4, "g").caller_name, "Token.B.f");
    let parents: Vec<(Option<usize>, &TypeExpr)> = result
        .heritage
        .iter()
        .map(|h| (h.child_index, &h.parent))
        .collect();
    let token = named(&["Token"]);
    assert!(parents.contains(&(Some(2), &token)), "{parents:?}");
    assert!(parents.contains(&(Some(3), &token)), "{parents:?}");
}

#[test]
fn functions_record_receiver_parameters_and_return_type() {
    let result = parse(
        "fun top(a: Int, b: String? = null, vararg rest: Any): Boolean = true\n\
         fun Type?.canon(): Type = this!!\n\
         fun <T : Comparable<T>> List<T>.best(): T = first()\n\
         class C { fun member() {} }\n",
    );
    let top = sym(&result, "top");
    assert_eq!(top.kind, SymbolKind::Function);
    assert_eq!(
        top.facts.params,
        [
            param("a", named(&["Int"])),
            param(
                "=b",
                TypeExpr::Named {
                    path: vec!["?".to_string()],
                    args: vec![named(&["String"])],
                }
            ),
            param("*rest", named(&["Any"])),
        ]
    );
    assert_eq!(top.facts.declared_type, Some(named(&["Boolean"])));
    assert!(!top.facts.has_receiver);
    let canon = sym(&result, "canon");
    assert!(canon.facts.has_receiver);
    assert_eq!(
        canon.facts.owner,
        Some(TypeExpr::Named {
            path: vec!["?".to_string()],
            args: vec![named(&["Type"])],
        })
    );
    assert_eq!(canon.facts.declared_type, Some(named(&["Type"])));
    let best = sym(&result, "best");
    assert_eq!(
        best.facts.owner,
        Some(TypeExpr::Named {
            path: vec!["List".to_string()],
            args: vec![named(&["T"])],
        })
    );
    assert_eq!(best.facts.type_params.len(), 1);
    assert_eq!(best.facts.type_params[0].0, "T");
    assert_eq!(sym(&result, "C.member").kind, SymbolKind::Method);
}

#[test]
fn an_expression_body_gives_the_return_type_when_none_is_declared() {
    let result = parse(
        "fun make() = Widget(1)\n\
         fun declared(): Base = Widget(1)\n\
         fun block() { Widget(1) }\n",
    );
    match &sym(&result, "make").facts.declared_type {
        Some(TypeExpr::Call { form, name, .. }) => {
            assert_eq!((*form, name.as_str()), (CallForm::Free, "Widget"));
        }
        other => panic!("the type of the call: {other:?}"),
    }
    assert_eq!(
        sym(&result, "declared").facts.declared_type,
        Some(named(&["Base"]))
    );
    assert_eq!(sym(&result, "block").facts.declared_type, None);
}

#[test]
fn primary_constructor_parameters_and_properties() {
    let result = parse(
        "class Reader(private val source: Source, count: Int = 0, vararg var tags: String)\n",
    );
    let reader = sym(&result, "Reader");
    assert_eq!(
        reader.facts.params,
        [
            param("source", named(&["Source"])),
            param("=count", named(&["Int"])),
            param("*tags", named(&["String"])),
        ]
    );
    let source = sym(&result, "Reader.source");
    assert_eq!(source.kind, SymbolKind::Constant);
    assert_eq!(source.facts.declared_type, Some(named(&["Source"])));
    assert!(!source.is_exported);
    let tags = sym(&result, "Reader.tags");
    assert_eq!(tags.kind, SymbolKind::Variable);
    assert_eq!(
        tags.facts.declared_type,
        Some(TypeExpr::Named {
            path: vec!["kotlin".to_string(), "Array".to_string()],
            args: vec![named(&["String"])],
        })
    );
    // `count` is a parameter only.
    assert!(result
        .symbols
        .iter()
        .all(|s| s.qualified_name != "Reader.count"));
}

#[test]
fn secondary_constructors_and_initializer_blocks_are_symbols() {
    let result = parse(
        "class Reader : Base {\n\
         \x20 constructor(source: Source) : super(wrap(source)) {\n\
         \x20   setup()\n\
         \x20 }\n\
         \x20 init {\n\
         \x20   push(1)\n\
         \x20 }\n\
         }\n",
    );
    let constructor = sym(&result, "Reader.constructor");
    assert_eq!(constructor.kind, SymbolKind::Method);
    assert_eq!((constructor.line_start, constructor.line_end), (2, 4));
    assert_eq!(
        constructor.facts.params,
        [param("source", named(&["Source"]))]
    );
    let init = sym(&result, "Reader.init");
    assert_eq!(init.kind, SymbolKind::Method);
    assert_eq!((init.line_start, init.line_end), (5, 7));
    assert_eq!(call(&result, 2, "wrap").caller_name, "Reader.constructor");
    assert_eq!(call(&result, 3, "setup").caller_name, "Reader.constructor");
    assert_eq!(call(&result, 6, "push").caller_name, "Reader.init");
    // `super(…)` itself is a delegation, not a call by name.
    assert!(result.calls.iter().all(|c| c.callee_name != "super"));
}

#[test]
fn properties_record_declared_and_initializer_types() {
    let result = parse(
        "val limit: Int = 3\n\
         var buffer = Buffer()\n\
         val Type.rawType: Class<*> get() = Types.getRawType(this)\n\
         class C {\n\
         \x20 val name: String get() = compute()\n\
         \x20 val cached by lazy { Widget() }\n\
         \x20 val shown get() = Widget()\n\
         }\n",
    );
    let limit = sym(&result, "limit");
    assert_eq!(limit.kind, SymbolKind::Constant);
    assert_eq!(limit.facts.declared_type, Some(named(&["Int"])));
    let buffer = sym(&result, "buffer");
    assert_eq!(buffer.kind, SymbolKind::Variable);
    assert!(
        matches!(&buffer.facts.declared_type, Some(TypeExpr::Call { name, .. }) if name == "Buffer")
    );
    let raw = sym(&result, "rawType");
    assert!(raw.facts.has_receiver);
    assert_eq!(raw.facts.owner, Some(named(&["Type"])));
    assert_eq!(
        sym(&result, "C.name").facts.declared_type,
        Some(named(&["String"]))
    );
    // `by lazy { … }` reads what the lambda returns.
    assert!(matches!(
        &sym(&result, "C.cached").facts.declared_type,
        Some(TypeExpr::Call { name, .. }) if name == "Widget"
    ));
    assert!(matches!(
        &sym(&result, "C.shown").facts.declared_type,
        Some(TypeExpr::Call { name, .. }) if name == "Widget"
    ));
}

#[test]
fn supertypes_are_heritage() {
    let result = parse(
        "class Reader(s: Source) : Base<Int>(s), Closeable, Flushable by s\n\
         object Registry : Listener\n",
    );
    let heritage: Vec<(Option<usize>, String, HeritageKind)> = result
        .heritage
        .iter()
        .map(|h| {
            let parent = match &h.parent {
                TypeExpr::Named { path, .. } => path.join("."),
                other => format!("{other:?}"),
            };
            (h.child_index, parent, h.kind)
        })
        .collect();
    assert_eq!(
        heritage,
        [
            (Some(0), "Base".to_string(), HeritageKind::Extends),
            (Some(0), "Closeable".to_string(), HeritageKind::Implements),
            (Some(0), "Flushable".to_string(), HeritageKind::Implements),
            (Some(1), "Listener".to_string(), HeritageKind::Implements),
        ]
    );
    // A delegation call is not a call by name.
    assert!(result.calls.is_empty(), "{:?}", result.calls);
}

#[test]
fn names_are_kept_as_written_with_backticks() {
    let result = parse(
        "class `-Reader` {\n\
         \x20 fun `is`(x: Int) = x\n\
         \x20 fun run() = `is`(1)\n\
         }\n\
         fun make() = `-Reader`()\n",
    );
    assert_eq!(sym(&result, "`-Reader`").kind, SymbolKind::Class);
    assert_eq!(sym(&result, "`-Reader`.`is`").kind, SymbolKind::Method);
    assert_eq!(call(&result, 3, "`is`").col, Some(14));
    assert_eq!(call(&result, 5, "`-Reader`").form, CallForm::Free);
}

// ---------------------------------------------------------------------------
// Calls
// ---------------------------------------------------------------------------

#[test]
fn every_way_of_writing_a_call_is_a_row() {
    let result = parse(
        "class C : Base() {\n\
         \x20 fun run(x: Foo, y: Foo?) {\n\
         \x20   plain(1)\n\
         \x20   x.method(1, 2)\n\
         \x20   y?.safe()\n\
         \x20   this.own()\n\
         \x20   super.inherited()\n\
         \x20   Registry.lookup(\"a\")\n\
         \x20   com.example.lib.top(x)\n\
         \x20   Widget(x)\n\
         \x20   x.chained().next()\n\
         \x20   x shl 2\n\
         \x20 }\n\
         }\n",
    );
    let plain = call(&result, 3, "plain");
    assert_eq!(
        (plain.form, plain.col, plain.arg_count),
        (CallForm::Free, Some(4), Some(1))
    );
    assert_eq!(plain.caller_name, "C.run");
    assert_eq!(facts(plain).0, TypeExpr::Unknown);

    let method = call(&result, 4, "x.method");
    assert_eq!(
        (method.form, method.col, method.arg_count),
        (CallForm::Method, Some(6), Some(2))
    );
    assert_eq!(method.receiver.as_deref(), Some("x"));
    assert_eq!(facts(method).0, named(&["Foo"]));

    // `?.` calls on the value where it is not null.
    let safe = call(&result, 5, "y?.safe");
    assert_eq!(safe.form, CallForm::Method);
    assert_eq!(facts(safe).0, named(&["Foo"]));

    assert_eq!(facts(call(&result, 6, "this.own")).0, named(&[THIS]));
    assert_eq!(
        facts(call(&result, 7, "super.inherited")).0,
        named(&["#super"])
    );
    // A type or a package before the dot is a path for the resolver.
    assert_eq!(
        facts(call(&result, 8, "Registry.lookup")).0,
        item(&["Registry"])
    );
    assert_eq!(
        facts(call(&result, 9, "com.example.lib.top")).0,
        item(&["com", "example", "lib"])
    );
    let constructor = call(&result, 10, "Widget");
    assert_eq!(constructor.form, CallForm::Free);
    assert_eq!(facts(constructor).1, [named(&["Foo"])]);

    // The receiver of a chained call is the call before it.
    let next = call(&result, 11, "x.chained().next");
    match facts(next).0 {
        TypeExpr::Call { form, name, .. } => {
            assert_eq!((form, name.as_str()), (CallForm::Method, "chained"));
        }
        other => panic!("{other:?}"),
    }
    // An infix call is a call of a method with one argument.
    let infix = call(&result, 12, "x.shl");
    assert_eq!(
        (infix.form, infix.col, infix.arg_count),
        (CallForm::Method, Some(6), Some(1))
    );
}

#[test]
fn a_prefix_operator_applies_to_the_whole_call_after_it() {
    // The grammar reads `!f(x)` as `(!f)(x)` and `!a.b()` as `(!a).b()`.
    let result = parse(
        "fun run(a: Foo, n: Int) {\n\
         \x20 if (!check(n)) return\n\
         \x20 if (!a.ready()) return\n\
         \x20 val m = -a.size()\n\
         \x20 val c = !a.child().ready(n)\n\
         \x20 val d = a.child()!!.ready()\n\
         }\n",
    );
    let check = call(&result, 2, "check");
    assert_eq!(
        (check.form, check.col, check.arg_count),
        (CallForm::Free, Some(7), Some(1))
    );
    let ready = call(&result, 3, "a.ready");
    assert_eq!((ready.form, ready.col), (CallForm::Method, Some(9)));
    assert_eq!(facts(ready).0, named(&["Foo"]));
    assert_eq!(facts(call(&result, 4, "a.size")).0, named(&["Foo"]));
    assert_eq!(facts(call(&result, 5, "a.child")).0, named(&["Foo"]));
    assert!(matches!(
        facts(call(&result, 5, "a.child().ready")).0,
        TypeExpr::Call { ref name, .. } if name == "child"
    ));
    // `!!` after a value belongs to that value alone, and says it is
    // not null.
    let TypeExpr::Named { path, args } = facts(call(&result, 6, "a.child()!!.ready")).0 else {
        panic!("the receiver of `ready` is a value known not to be null");
    };
    assert_eq!(path, ["#nonnull"]);
    assert!(matches!(&args[0], TypeExpr::Call { name, .. } if name == "child"));
}

#[test]
fn a_trailing_lambda_belongs_to_its_call() {
    let result = parse(
        "fun run(items: List<Foo>) {\n\
         \x20 use { step() }\n\
         \x20 guard(1) { step() }\n\
         \x20 items.forEach { it.go() }\n\
         \x20 items.fold(0) { acc, item -> item.add(acc) }\n\
         }\n",
    );
    let bare = call(&result, 2, "use");
    assert_eq!(bare.arg_count, Some(1));
    assert!(matches!(&facts(bare).1[0], TypeExpr::Named { path, .. } if path[0] == TRAILING));
    // `guard(1) { … }` is one call with two arguments.
    let guard = call(&result, 3, "guard");
    assert_eq!(guard.arg_count, Some(2));
    assert_eq!(guard.col, Some(2));
    let (_, args, _, _) = facts(guard);
    assert_eq!(args[0], named(&["#int"]));
    assert!(matches!(&args[1], TypeExpr::Named { path, .. } if path[0] == TRAILING));
    assert_eq!(
        result.calls.iter().filter(|c| c.line == 3).count(),
        2,
        "`guard` and `step`"
    );

    // A call inside the lambda knows the call the lambda is passed to.
    let step = call(&result, 3, "step");
    let (_, _, _, lambdas) = facts(step);
    assert_eq!(lambdas.len(), 1);
    match &lambdas[0] {
        TypeExpr::Bound(owner) => match &owner[0] {
            TypeExpr::Call {
                name, qualifier, ..
            } => {
                assert_eq!(name, "guard");
                assert_eq!(qualifier, &[TRAILING, "#d1", "#l0"]);
            }
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    }

    // `it` and named parameters are parameters of that lambda.
    let go = call(&result, 4, "it.go");
    match facts(go).0 {
        TypeExpr::TupleElem { base, index } => {
            assert_eq!(index, 0);
            assert!(
                matches!(*base, TypeExpr::Bound(ref owner) if matches!(&owner[0], TypeExpr::Call { name, .. } if name == "forEach"))
            );
        }
        other => panic!("{other:?}"),
    }
    let add = call(&result, 5, "item.add");
    assert!(matches!(facts(add).0, TypeExpr::TupleElem { index: 1, .. }));
    assert!(matches!(
        &facts(add).1[0],
        TypeExpr::TupleElem { index: 0, .. }
    ));
}

#[test]
fn a_lambda_argument_carries_the_type_of_its_last_expression() {
    let result = parse("fun run() {\n  val w = build { Widget() }\n}\n");
    let build = call(&result, 2, "build");
    match &facts(build).1[0] {
        TypeExpr::Named { path, args } => {
            assert_eq!(path[0], TRAILING);
            assert!(matches!(&args[0], TypeExpr::Call { name, .. } if name == "Widget"));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn generic_calls_are_calls_however_the_grammar_reads_them() {
    // The grammar reads `f<T>(x)` and `f<T> { … }` as comparisons.
    let result = parse(
        "fun run(x: Foo) {\n\
         \x20 val a = make<Foo>(1)\n\
         \x20 val b = x.cast<a.b.Bar>(x)\n\
         \x20 val c = lazyOf<Foo> { x }\n\
         \x20 val d = make<Foo>(1, 2)\n\
         \x20 val e = empty<Foo>()\n\
         \x20 make<Foo>(1).next()\n\
         }\n",
    );
    let make = call(&result, 2, "make");
    assert_eq!((make.col, make.arg_count), (Some(10), Some(1)));
    let (_, args, type_args, _) = facts(make);
    assert_eq!(args, [named(&["#int"])]);
    assert_eq!(type_args, [named(&["Foo"])]);

    let cast = call(&result, 3, "x.cast");
    assert_eq!((cast.form, cast.col), (CallForm::Method, Some(12)));
    assert_eq!(facts(cast).2, [named(&["a", "b", "Bar"])]);

    let lazy_of = call(&result, 4, "lazyOf");
    assert_eq!(lazy_of.arg_count, Some(1));
    assert!(matches!(&facts(lazy_of).1[0], TypeExpr::Named { path, .. } if path[0] == TRAILING));

    assert_eq!(call(&result, 5, "make").arg_count, Some(2));
    assert_eq!(facts(call(&result, 6, "empty")).2, [named(&["Foo"])]);
    assert_eq!(call(&result, 7, "make").arg_count, Some(1));
    assert_eq!(call(&result, 7, "make<Foo>(1).next").form, CallForm::Method);
}

#[test]
fn a_generic_call_after_an_operator_is_still_that_call() {
    // `x + f<T>(y)` comes as `((x + f) < T) > (y)`, or as a call of
    // `x + f`.
    let result = parse(
        "fun run(x: Foo, q: Bar) {\n\
         \x20 val a = x + make<Foo>(1)\n\
         \x20 val b = x ?: make<Foo>(1)\n\
         \x20 val c = !has<Foo>(1)\n\
         \x20 val d = x + make<Foo>(1) + side()\n\
         \x20 val e = x + q.cast<Foo>(1)\n\
         \x20 val f = x + make<Foo>(1).next()\n\
         \x20 val g = first() + make<Foo> { it }\n\
         \x20 val h = x && has<Foo>(1) && side()\n\
         }\n",
    );
    for (line, name, col) in [
        (2, "make", 14),
        (3, "make", 15),
        (4, "has", 11),
        (5, "make", 14),
        (8, "make", 20),
        (9, "has", 15),
    ] {
        let found = call(&result, line, name);
        assert_eq!(
            (found.form, found.col, found.arg_count),
            (CallForm::Free, Some(col), Some(1)),
            "line {line}"
        );
        assert_eq!(facts(found).2, [named(&["Foo"])], "line {line}");
    }
    // What stands around the call is read once.
    assert_eq!(call(&result, 5, "side").col, Some(29));
    assert_eq!(call(&result, 8, "first").col, Some(10));
    assert_eq!(call(&result, 9, "side").col, Some(30));
    let cast = call(&result, 6, "q.cast");
    assert_eq!((cast.form, cast.col), (CallForm::Method, Some(16)));
    assert_eq!(facts(cast).0, named(&["Bar"]));
    // `.next()` is called on what `make` gives, not on the sum.
    assert_eq!(call(&result, 7, "make").col, Some(14));
    assert!(matches!(
        facts(call(&result, 7, "make<Foo>(1).next")).0,
        TypeExpr::Call { ref name, .. } if name == "make"
    ));
    assert_eq!(result.calls.len(), 12, "{:#?}", result.calls);
}

#[test]
fn arguments_record_names_spreads_and_literal_types() {
    let result = parse(
        "fun run(x: Foo, rest: Array<Foo>) {\n\
         \x20 send(x, name = \"a\", *rest)\n\
         \x20 mix(1, 2L, 1.5, 'c', true, null, { it }, ::run, Foo::class)\n\
         }\n",
    );
    let (_, args, _, _) = facts(call(&result, 2, "send"));
    assert_eq!(args[0], named(&["Foo"]));
    assert_eq!(args[1], param("=name", named(&["kotlin", "String"])));
    assert_eq!(
        args[2],
        TypeExpr::Deref(Box::new(TypeExpr::Named {
            path: vec!["Array".to_string()],
            args: vec![named(&["Foo"])],
        }))
    );
    let (_, args, _, _) = facts(call(&result, 3, "mix"));
    assert_eq!(args[0], named(&["#int"]));
    assert_eq!(args[1], named(&["kotlin", "Long"]));
    assert_eq!(args[2], named(&["kotlin", "Double"]));
    assert_eq!(args[3], named(&["kotlin", "Char"]));
    assert_eq!(args[4], named(&["kotlin", "Boolean"]));
    assert_eq!(args[5], named(&["#null"]));
    assert!(matches!(&args[6], TypeExpr::Named { path, .. } if path[0] == LAMBDA));
    assert_eq!(args[7], named(&[LAMBDA]));
    assert_eq!(
        args[8],
        TypeExpr::Named {
            path: vec![
                "kotlin".to_string(),
                "reflect".to_string(),
                "KClass".to_string()
            ],
            args: vec![named(&["Foo"])],
        }
    );
}

// ---------------------------------------------------------------------------
// Callers
// ---------------------------------------------------------------------------

#[test]
fn the_caller_is_the_declaration_the_call_is_written_in() {
    let result = parse(
        "val top = compute()\n\
         class C(val a: Int = first(), b: Int = second()) : Base(third()) {\n\
         \x20 val field = fourth()\n\
         \x20 val shown: Int\n\
         \x20   get() = fifth()\n\
         \x20 fun run() {\n\
         \x20   items.forEach { sixth() }\n\
         \x20   fun local() { seventh() }\n\
         \x20   val o = object : Listener {\n\
         \x20     override fun on() { eighth() }\n\
         \x20   }\n\
         \x20 }\n\
         }\n",
    );
    assert_eq!(call(&result, 1, "compute").caller_name, "top");
    // A default value belongs to the property it initialises, or to the class.
    assert_eq!(call(&result, 2, "first").caller_name, "C.a");
    assert_eq!(call(&result, 2, "second").caller_name, "C");
    assert_eq!(call(&result, 2, "third").caller_name, "C");
    assert_eq!(call(&result, 3, "fourth").caller_name, "C.field");
    assert_eq!(call(&result, 5, "fifth").caller_name, "C.shown");
    assert_eq!(call(&result, 7, "sixth").caller_name, "C.run");
    assert_eq!(call(&result, 8, "seventh").caller_name, "C.run.local");
    assert_eq!(call(&result, 10, "eighth").caller_name, "C.run.<object>.on");
    assert_eq!(sym(&result, "C.run.local").kind, SymbolKind::Function);
    assert_eq!(sym(&result, "C.run.<object>").kind, SymbolKind::Class);
}

// ---------------------------------------------------------------------------
// Types of local names
// ---------------------------------------------------------------------------

#[test]
fn locals_carry_their_declared_or_initializer_type() {
    let result = parse(
        "fun run(p: Foo, items: List<Foo>, pairs: Map<String, Foo>) {\n\
         \x20 val declared: Bar = make()\n\
         \x20 val built = Widget(1)\n\
         \x20 p.a(); declared.b(); built.c()\n\
         \x20 for (item in items) item.d()\n\
         \x20 for ((key, value) in pairs) value.e(key)\n\
         \x20 val (first, second) = split()\n\
         \x20 second.f()\n\
         \x20 try { risky() } catch (e: IOException) { e.g() }\n\
         \x20 unknown.h()\n\
         }\n",
    );
    assert_eq!(facts(call(&result, 4, "p.a")).0, named(&["Foo"]));
    assert_eq!(facts(call(&result, 4, "declared.b")).0, named(&["Bar"]));
    assert!(matches!(
        facts(call(&result, 4, "built.c")).0,
        TypeExpr::Call { ref name, .. } if name == "Widget"
    ));
    let items = TypeExpr::Named {
        path: vec!["List".to_string()],
        args: vec![named(&["Foo"])],
    };
    assert_eq!(
        facts(call(&result, 5, "item.d")).0,
        TypeExpr::Inner(Box::new(items))
    );
    assert!(matches!(
        facts(call(&result, 6, "value.e")).0,
        TypeExpr::TupleElem { index: 1, .. }
    ));
    assert!(matches!(
        facts(call(&result, 8, "second.f")).0,
        TypeExpr::TupleElem { index: 1, .. }
    ));
    assert_eq!(facts(call(&result, 9, "e.g")).0, named(&["IOException"]));
    // A name that is not local is left for the resolver.
    assert_eq!(facts(call(&result, 10, "unknown.h")).0, item(&["unknown"]));
}

#[test]
fn a_call_of_a_local_says_what_the_name_is_bound_to() {
    let result = parse(
        "fun run(block: () -> Unit) {\n\
         \x20 fun helper() {}\n\
         \x20 val handler = { x: Int -> x }\n\
         \x20 block()\n\
         \x20 helper()\n\
         \x20 handler(1)\n\
         \x20 other()\n\
         }\n",
    );
    assert!(matches!(
        facts(call(&result, 4, "block")).0,
        TypeExpr::Deref(ref held) if matches!(**held, TypeExpr::Named { ref path, .. } if path[0] == "->")
    ));
    assert_eq!(facts(call(&result, 5, "helper")).0, item(&[LOCAL_FN]));
    assert_eq!(
        facts(call(&result, 6, "handler")).0,
        TypeExpr::Deref(Box::new(named(&[LAMBDA])))
    );
    assert_eq!(facts(call(&result, 7, "other")).0, TypeExpr::Unknown);
}

#[test]
fn null_checks_narrow_a_name_where_they_hold() {
    let result = parse(
        "fun run(x: Foo?, y: Foo?) {\n\
         \x20 if (x != null) x.a() else x.b()\n\
         \x20 if (y == null) return\n\
         \x20 y.c()\n\
         \x20 y = other()\n\
         \x20 y.d()\n\
         }\n",
    );
    let maybe = TypeExpr::Named {
        path: vec!["?".to_string()],
        args: vec![named(&["Foo"])],
    };
    let not_null = TypeExpr::Named {
        path: vec!["#nonnull".to_string()],
        args: vec![maybe.clone()],
    };
    assert_eq!(facts(call(&result, 2, "x.a")).0, not_null);
    assert_eq!(facts(call(&result, 2, "x.b")).0, maybe);
    assert_eq!(facts(call(&result, 4, "y.c")).0, not_null);
    assert_eq!(facts(call(&result, 6, "y.d")).0, maybe);
}

#[test]
fn is_checks_narrow_a_name_where_they_hold() {
    let result = parse(
        "fun run(x: Base, y: Base) {\n\
         \x20 if (x is Left) x.a() else x.b()\n\
         \x20 if (x is Left && x.c()) return\n\
         \x20 when (x) {\n\
         \x20   is Right -> x.d()\n\
         \x20   is Left, is Other -> x.e()\n\
         \x20   else -> x.f()\n\
         \x20 }\n\
         \x20 if (y !is Left) return\n\
         \x20 y.g()\n\
         \x20 y = other()\n\
         \x20 y.h()\n\
         }\n",
    );
    let narrowed = |to: &str| TypeExpr::Bound(vec![named(&[to]), named(&["Base"])]);
    assert_eq!(facts(call(&result, 2, "x.a")).0, narrowed("Left"));
    assert_eq!(facts(call(&result, 2, "x.b")).0, named(&["Base"]));
    assert_eq!(facts(call(&result, 3, "x.c")).0, narrowed("Left"));
    assert_eq!(facts(call(&result, 5, "x.d")).0, narrowed("Right"));
    assert_eq!(facts(call(&result, 6, "x.e")).0, named(&["Base"]));
    assert_eq!(facts(call(&result, 7, "x.f")).0, named(&["Base"]));
    // `if (y !is Left) return` leaves `y` a `Left` afterwards,
    assert_eq!(facts(call(&result, 10, "y.g")).0, narrowed("Left"));
    // until it is assigned.
    assert_eq!(facts(call(&result, 12, "y.h")).0, named(&["Base"]));
}

#[test]
fn a_constructor_parameter_is_visible_in_initializers_only() {
    let result = parse(
        "class C(builder: Builder) {\n\
         \x20 val a = builder.first()\n\
         \x20 init { builder.second() }\n\
         \x20 fun run() { builder.third() }\n\
         }\n",
    );
    assert_eq!(
        facts(call(&result, 2, "builder.first")).0,
        named(&["Builder"])
    );
    assert_eq!(
        facts(call(&result, 3, "builder.second")).0,
        named(&["Builder"])
    );
    // In a member function `builder` is some other name.
    assert_eq!(
        facts(call(&result, 4, "builder.third")).0,
        item(&["builder"])
    );
}

#[test]
fn a_local_used_in_an_inner_definition_keeps_where_it_was_written() {
    let result = parse(
        "fun run() {\n\
         \x20 val made = make()\n\
         \x20 val typed: Foo = make()\n\
         \x20 val o = object : Listener {\n\
         \x20   override fun on() { made.a(); typed.b() }\n\
         \x20 }\n\
         \x20 use { made.c() }\n\
         }\n",
    );
    // `make()` is resolved as seen from `run`, one definition out.
    match facts(call(&result, 5, "made.a")).0 {
        TypeExpr::Field { base, name } => {
            assert_eq!(name, "#ctx:2:0");
            assert!(matches!(*base, TypeExpr::Call { ref name, .. } if name == "make"));
        }
        other => panic!("{other:?}"),
    }
    // A declared type means the same everywhere.
    assert_eq!(facts(call(&result, 5, "typed.b")).0, named(&["Foo"]));
    // Inside a lambda: the same definition, outside the lambda.
    match facts(call(&result, 7, "made.c")).0 {
        TypeExpr::Field { name, .. } => assert_eq!(name, "#ctx:0:0"),
        other => panic!("{other:?}"),
    }
}

// ---------------------------------------------------------------------------
// Robustness
// ---------------------------------------------------------------------------

#[test]
fn a_primary_constructor_on_its_own_line_does_not_lose_the_file() {
    // The grammar ends a nested class at the line break before
    // `private constructor` and gives up on everything after it.
    let result = parse(
        "class Outer {\n\
         \x20 class Options\n\
         \x20 private constructor(val names: List<String>) {\n\
         \x20   fun size() = names.count()\n\
         \x20 }\n\
         \n\
         \x20 fun after() = later()\n\
         }\n",
    );
    assert_eq!(result.syntax_error_count, 0);
    let options = sym(&result, "Outer.Options");
    assert_eq!((options.line_start, options.line_end), (2, 5));
    assert_eq!(
        options.facts.params,
        [param(
            "names",
            TypeExpr::Named {
                path: vec!["List".to_string()],
                args: vec![named(&["String"])],
            }
        )]
    );
    let size = sym(&result, "Outer.Options.size");
    assert_eq!(size.line_start, 4);
    let count = call(&result, 4, "names.count");
    assert_eq!(count.col, Some(23));
    assert_eq!(call(&result, 7, "later").caller_name, "Outer.after");
}

#[test]
fn a_class_body_on_one_line_does_not_lose_the_file() {
    // The grammar wants a line break after the last member of a body.
    let result = parse(
        "class A { val x = 1 }\n\
         class B { fun run() { step(\"a }\") } }\n\
         class C { companion object { fun of() = make() } }\n\
         fun after() = later()\n",
    );
    assert_eq!(result.syntax_error_count, 0);
    assert_eq!(sym(&result, "A.x").line_start, 1);
    let step = call(&result, 2, "step");
    assert_eq!((step.col, step.caller_name.as_str()), (Some(22), "B.run"));
    assert_eq!(call(&result, 3, "make").caller_name, "C.Companion.of");
    assert_eq!(call(&result, 4, "later").caller_name, "after");
    assert_eq!(sym(&result, "after").line_start, 4);
}

#[test]
fn a_modifier_word_used_as_a_name_does_not_lose_the_file() {
    // `open`, `internal` and the like are names too; the grammar takes them
    // for modifiers at the start of a statement.
    let result = parse(
        "fun run(internal: Db) {\n\
         \x20 open().close()\n\
         \x20 internal.go()\n\
         \x20 final = open(1)\n\
         }\n\
         open class Base\n\
         internal fun after() {}\n",
    );
    assert_eq!(result.syntax_error_count, 0);
    assert_eq!(sym(&result, "run").line_end, 5);
    let open = call(&result, 2, "open");
    assert_eq!((open.form, open.col), (CallForm::Free, Some(2)));
    assert_eq!(call(&result, 2, "open().close").col, Some(9));
    assert_eq!(facts(call(&result, 3, "internal.go")).0, named(&["Db"]));
    assert_eq!(call(&result, 4, "open").arg_count, Some(1));
    // Where they are modifiers they stay modifiers.
    assert_eq!(sym(&result, "Base").decorators, ["open"]);
    assert_eq!(sym(&result, "after").decorators, ["internal"]);
}

#[test]
fn text_the_grammar_cannot_read_keeps_its_names_and_calls() {
    // Multi-dollar interpolation is newer than the grammar.
    let result = parse(
        "package app\n\
         fun lost(): String {\n\
         \x20 return $$\"a $b $$c\"\n\
         }\n\
         fun alsoLost(x: Foo) = helper(1) + x.count { it }\n\
         class Gone { fun inside() {} }\n",
    );
    assert!(result.syntax_error_count > 0);
    // Every declared name is known, as a symbol or as a name that could
    // not be read.
    for name in ["lost", "alsoLost", "Gone", "inside"] {
        let symbol = result.symbols.iter().any(|s| s.name == name);
        let unread = result
            .bindings
            .iter()
            .any(|b| b.name == name && b.target == ["#unparsed"]);
        assert!(
            symbol || unread,
            "`{name}` is recorded: {:?}",
            result.bindings
        );
    }
    // Every call has a row at the position of its name.
    let helper: Vec<_> = result
        .calls
        .iter()
        .filter(|c| c.callee_name == "helper")
        .collect();
    assert_eq!(helper.len(), 1, "{:?}", result.calls);
    assert_eq!((helper[0].line, helper[0].col), (5, Some(23)));
    let count: Vec<_> = result
        .calls
        .iter()
        .filter(|c| c.callee_name.ends_with("count"))
        .collect();
    assert_eq!(count.len(), 1, "{:?}", result.calls);
    assert_eq!((count[0].line, count[0].col), (5, Some(37)));
    // A declaration is not a call.
    assert!(result.calls.iter().all(|c| c.callee_name != "inside"
        && c.callee_name != "lost"
        && c.callee_name != "alsoLost"));
}

#[test]
fn syntax_errors_are_counted() {
    let result = parse("fun broken( {\n");
    assert!(result.syntax_error_count > 0);
    let clean = parse("fun fine() {}\n");
    assert_eq!(clean.syntax_error_count, 0);
}
