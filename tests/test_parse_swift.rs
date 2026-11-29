//! Swift parser: what one file states about its symbols and calls.
//!
//! Every test parses an inline fixture and looks at the facts recorded.
//! Nothing is resolved here; `tests/test_resolve_swift.rs` covers that.

use ariadne::parse::get_parser;
use ariadne::parse::types::{
    CallForm, FieldKind, Language, ParseResult, ParsedCall, ParsedSymbol, SymbolKind, TypeExpr,
};

fn parse(source: &str) -> ParseResult {
    get_parser(Language::Swift)
        .parse_file(source, "a.swift")
        .expect("parse succeeds")
}

/// The one symbol with this qualified name.
fn symbol<'a>(result: &'a ParseResult, qualified: &str) -> &'a ParsedSymbol {
    let found: Vec<&ParsedSymbol> = result
        .symbols
        .iter()
        .filter(|s| s.qualified_name == qualified)
        .collect();
    assert_eq!(
        found.len(),
        1,
        "expected one symbol `{qualified}`, found {}: {:#?}",
        found.len(),
        result
            .symbols
            .iter()
            .map(|s| (&s.qualified_name, s.line_start))
            .collect::<Vec<_>>()
    );
    found[0]
}

/// The one call to `name` on `line`.
fn call<'a>(result: &'a ParseResult, line: u32, name: &str) -> &'a ParsedCall {
    let found: Vec<&ParsedCall> = result
        .calls
        .iter()
        .filter(|c| c.line == line && c.callee_name == name)
        .collect();
    assert_eq!(
        found.len(),
        1,
        "expected one call to `{name}` on line {line}; calls: {:#?}",
        result
            .calls
            .iter()
            .map(|c| (&c.callee_name, c.line))
            .collect::<Vec<_>>()
    );
    found[0]
}

/// The receiver's type of a call, without the argument types the parser
/// keeps with it (`#call(receiver, arguments…)`).
fn receiver(call: &ParsedCall) -> Option<TypeExpr> {
    match &call.receiver_type {
        Some(TypeExpr::Named { path, args }) if path == &["#call"] => {
            args.first().filter(|r| !r.is_unknown()).cloned()
        }
        other => other.clone(),
    }
}

fn caller<'a>(result: &'a ParseResult, call: &ParsedCall) -> &'a str {
    match call.caller_index {
        Some(index) => &result.symbols[index].qualified_name,
        None => "<module>",
    }
}

fn named(path: &[&str]) -> TypeExpr {
    TypeExpr::Named {
        path: path.iter().map(|s| s.to_string()).collect(),
        args: Vec::new(),
    }
}

fn generic(name: &str, args: Vec<TypeExpr>) -> TypeExpr {
    TypeExpr::Named {
        path: vec![name.to_string()],
        args,
    }
}

// ---------------------------------------------------------------------------
// Symbols
// ---------------------------------------------------------------------------

#[test]
fn types_are_symbols_with_their_kind_and_extent() {
    let result = parse(
        "struct Point {\n\
         \x20 var x: Int\n\
         }\n\
         final class Node {}\n\
         actor Counter {}\n\
         enum Kind {\n\
         \x20 case a\n\
         \x20 struct Payload {}\n\
         }\n\
         protocol Shape {}\n\
         typealias Alias = Point\n",
    );
    let point = symbol(&result, "Point");
    assert_eq!(point.kind, SymbolKind::Class);
    assert_eq!((point.line_start, point.line_end), (1, 3));
    assert_eq!(symbol(&result, "Node").kind, SymbolKind::Class);
    assert_eq!(symbol(&result, "Counter").kind, SymbolKind::Class);
    assert_eq!(symbol(&result, "Kind").kind, SymbolKind::Enum);
    assert_eq!(symbol(&result, "Shape").kind, SymbolKind::Interface);
    let alias = symbol(&result, "Alias");
    assert_eq!(alias.kind, SymbolKind::TypeAlias);
    assert_eq!(alias.facts.declared_type, Some(named(&["Point"])));
    // A nested type is named through the type it is written in.
    let payload = symbol(&result, "Kind.Payload");
    assert_eq!(payload.name, "Payload");
    let kind_index = result
        .symbols
        .iter()
        .position(|s| s.qualified_name == "Kind")
        .expect("Kind");
    assert_eq!(payload.parent_index, Some(kind_index));
}

#[test]
fn methods_initializers_and_subscripts_are_named_as_the_compiler_names_them() {
    let result = parse(
        "struct Box {\n\
         \x20 init(side: Double) {}\n\
         \x20 init?(_ text: String) { return nil }\n\
         \x20 deinit {}\n\
         \x20 func scaled(by factor: Double) -> Box { self }\n\
         \x20 static func make() -> Box { Box(side: 1) }\n\
         \x20 class func build() {}\n\
         \x20 subscript(i: Int) -> Double { 0 }\n\
         \x20 static func == (lhs: Box, rhs: Box) -> Bool { true }\n\
         }\n\
         func free(_ x: Int) {}\n",
    );
    let inits: Vec<&ParsedSymbol> = result
        .symbols
        .iter()
        .filter(|s| s.qualified_name == "Box.init")
        .collect();
    assert_eq!(inits.len(), 2);
    assert!(inits
        .iter()
        .all(|s| s.name == "init" && s.kind == SymbolKind::Method));
    assert_eq!(symbol(&result, "Box.deinit").name, "deinit");
    let scaled = symbol(&result, "Box.scaled");
    assert_eq!(scaled.kind, SymbolKind::Method);
    assert!(scaled.facts.has_receiver);
    assert_eq!(scaled.facts.owner, Some(named(&["Box"])));
    assert_eq!(scaled.facts.declared_type, Some(named(&["Box"])));
    assert_eq!(scaled.facts.params, vec![named(&["Double"])]);
    assert!(!symbol(&result, "Box.make").facts.has_receiver);
    assert!(!symbol(&result, "Box.build").facts.has_receiver);
    assert_eq!(symbol(&result, "Box.subscript").name, "subscript");
    assert_eq!(symbol(&result, "Box.==").name, "==");
    let free = symbol(&result, "free");
    assert_eq!(free.kind, SymbolKind::Function);
    assert_eq!(free.facts.owner, None);
}

#[test]
fn argument_labels_are_part_of_a_definition() {
    let result = parse(
        "struct Reader {\n\
         \x20 func read(until end: Character) {}\n\
         \x20 func take(_ count: Int, from start: Int = 0, rest: Int...) {}\n\
         \x20 init(name: String, _ flag: Bool = false) {}\n\
         }\n",
    );
    assert_eq!(symbol(&result, "Reader.read").facts.labels, ["until"]);
    // `=` marks a parameter with a default, `...` a variadic one.
    assert_eq!(
        symbol(&result, "Reader.take").facts.labels,
        ["_", "from=", "rest..."]
    );
    assert_eq!(symbol(&result, "Reader.init").facts.labels, ["name", "_="]);
}

#[test]
fn members_of_an_extension_belong_to_the_extended_type() {
    let result = parse(
        "struct Box {}\n\
         extension Box: CustomStringConvertible {\n\
         \x20 var description: String { \"box\" }\n\
         \x20 func describe() -> String { description }\n\
         }\n\
         extension Outer.Inner {\n\
         \x20 static func make() {}\n\
         }\n",
    );
    let describe = symbol(&result, "Box.describe");
    assert_eq!(describe.kind, SymbolKind::Method);
    assert_eq!(describe.facts.owner, Some(named(&["Box"])));
    // The extension is not a definition of its own.
    assert_eq!(
        result
            .symbols
            .iter()
            .filter(|s| s.qualified_name == "Box")
            .count(),
        1
    );
    let make = symbol(&result, "Outer.Inner.make");
    assert_eq!(make.facts.owner, Some(named(&["Outer", "Inner"])));
    assert!(result
        .heritage
        .iter()
        .any(|h| h.child == named(&["Box"]) && h.parent == named(&["CustomStringConvertible"])));
}

#[test]
fn a_computed_property_is_code_and_its_accessors_are_callers() {
    let result = parse(
        "struct Box {\n\
         \x20 var area: Double { compute() }\n\
         \x20 var side: Double {\n\
         \x20   get { load() }\n\
         \x20   set { store(newValue) }\n\
         \x20 }\n\
         \x20 var watched: Int = 0 {\n\
         \x20   willSet { before() }\n\
         \x20   didSet { after() }\n\
         \x20 }\n\
         \x20 subscript(i: Int) -> Int {\n\
         \x20   get { read(i) }\n\
         \x20   set { write(i) }\n\
         \x20 }\n\
         }\n\
         var global: Int { helper() }\n",
    );
    let area = symbol(&result, "Box.area");
    assert_eq!(area.name, "area");
    assert_eq!(area.kind, SymbolKind::Method);
    assert!(area.decorators.iter().any(|d| d == "property"));
    assert_eq!(area.facts.declared_type, Some(named(&["Double"])));
    assert_eq!(caller(&result, call(&result, 2, "compute")), "Box.area");
    // The getter goes by the property's name; `set` is its own definition.
    let side = symbol(&result, "Box.side");
    assert_eq!((side.line_start, side.line_end), (3, 6));
    assert_eq!(caller(&result, call(&result, 4, "load")), "Box.side");
    let setter = symbol(&result, "Box.side.set");
    assert_eq!(setter.name, "set");
    assert_eq!((setter.line_start, setter.line_end), (5, 5));
    assert_eq!(caller(&result, call(&result, 5, "store")), "Box.side.set");
    // Observers of a stored property.
    assert_eq!(symbol(&result, "Box.watched.willSet").name, "willSet");
    assert_eq!(
        caller(&result, call(&result, 8, "before")),
        "Box.watched.willSet"
    );
    assert_eq!(
        caller(&result, call(&result, 9, "after")),
        "Box.watched.didSet"
    );
    assert_eq!(caller(&result, call(&result, 12, "read")), "Box.subscript");
    assert_eq!(
        caller(&result, call(&result, 13, "write")),
        "Box.subscript.set"
    );
    let global = symbol(&result, "global");
    assert_eq!(global.kind, SymbolKind::Function);
    assert_eq!(caller(&result, call(&result, 16, "helper")), "global");
}

#[test]
fn stored_properties_are_fields_with_declared_or_inferred_types() {
    let result = parse(
        "struct Holder {\n\
         \x20 let width: Double\n\
         \x20 var items: [Item] = []\n\
         \x20 var cache = Cache()\n\
         \x20 var parent: Holder?\n\
         \x20 var table: [String: Item] = [:]\n\
         \x20 static let shared = Holder()\n\
         }\n\
         extension Holder {\n\
         \x20 var size: Int { 0 }\n\
         }\n\
         let top: Holder = Holder()\n",
    );
    let field = |owner: &[&str], name: &str| {
        result
            .fields
            .iter()
            .find(|f| f.owner == owner && f.name == name)
            .unwrap_or_else(|| panic!("no field {owner:?}.{name}: {:#?}", result.fields))
    };
    assert_eq!(field(&["Holder"], "width").ty, named(&["Double"]));
    assert_eq!(field(&["Holder"], "width").kind, FieldKind::Field);
    assert_eq!(
        field(&["Holder"], "items").ty,
        generic("Array", vec![named(&["Item"])])
    );
    // No annotation: the initializer says what the property holds.
    let cache = field(&["Holder"], "cache");
    assert_eq!(cache.kind, FieldKind::Inferred);
    assert!(matches!(&cache.ty, TypeExpr::Call { name, .. } if name == "Cache"));
    assert_eq!(
        field(&["Holder"], "parent").ty,
        generic("Optional", vec![named(&["Holder"])])
    );
    assert_eq!(
        field(&["Holder"], "table").ty,
        generic("Dictionary", vec![named(&["String"]), named(&["Item"])])
    );
    assert!(matches!(
        &field(&["Holder"], "shared").ty,
        TypeExpr::Call { .. }
    ));
    // A property of an extension is a property of the type.
    assert_eq!(field(&["Holder"], "size").ty, named(&["Int"]));
    assert_eq!(field(&["Holder"], "size").owner_index, None);
    // A global.
    assert_eq!(field(&[], "top").ty, named(&["Holder"]));
}

#[test]
fn enum_cases_are_variants_with_their_payload() {
    let result = parse(
        "enum Update {\n\
         \x20 case none, all\n\
         \x20 case unary(Int, label: String)\n\
         }\n",
    );
    let variants: Vec<&str> = result
        .fields
        .iter()
        .filter(|f| f.kind == FieldKind::Variant)
        .map(|f| f.name.as_str())
        .collect();
    assert_eq!(variants, ["none", "all", "unary"]);
    let payload: Vec<(&str, &TypeExpr)> = result
        .fields
        .iter()
        .filter(|f| f.owner == ["Update", "unary"])
        .map(|f| (f.name.as_str(), &f.ty))
        .collect();
    assert_eq!(
        payload,
        [("0", &named(&["Int"])), ("label", &named(&["String"]))]
    );
    // Cases are not functions.
    assert!(result.symbols.iter().all(|s| s.name != "unary"));
}

#[test]
fn protocol_requirements_are_definitions_without_a_body() {
    let result = parse(
        "protocol Shape: Drawable {\n\
         \x20 var area: Double { get }\n\
         \x20 func scaled(by factor: Double) -> Self\n\
         \x20 static func unit() -> Self\n\
         \x20 init(side: Double)\n\
         }\n",
    );
    let scaled = symbol(&result, "Shape.scaled");
    assert_eq!(scaled.kind, SymbolKind::Method);
    assert_eq!((scaled.line_start, scaled.line_end), (3, 3));
    assert_eq!(scaled.facts.labels, ["by"]);
    assert!(scaled.facts.has_receiver);
    assert!(!symbol(&result, "Shape.unit").facts.has_receiver);
    assert_eq!(symbol(&result, "Shape.init").name, "init");
    // A property requirement has no accessor body: a field, not a symbol.
    assert!(result.symbols.iter().all(|s| s.name != "area"));
    assert!(result
        .fields
        .iter()
        .any(|f| f.owner == ["Shape"] && f.name == "area" && f.ty == named(&["Double"])));
    assert!(result
        .heritage
        .iter()
        .any(|h| h.child == named(&["Shape"]) && h.parent == named(&["Drawable"])));
}

#[test]
fn inheritance_and_generic_bounds_are_recorded() {
    let result = parse(
        "class Node<Value: Hashable>: Base, Shape {}\n\
         func use<T: Shape, U>(_ t: T, _ u: U) where U: Drawable {}\n",
    );
    let parents: Vec<&TypeExpr> = result
        .heritage
        .iter()
        .filter(|h| h.child == named(&["Node"]))
        .map(|h| &h.parent)
        .collect();
    assert_eq!(parents, [&named(&["Base"]), &named(&["Shape"])]);
    assert_eq!(
        symbol(&result, "Node").facts.type_params,
        vec![("Value".to_string(), vec![named(&["Hashable"])])]
    );
    assert_eq!(
        symbol(&result, "use").facts.type_params,
        vec![
            ("T".to_string(), vec![named(&["Shape"])]),
            ("U".to_string(), vec![named(&["Drawable"])]),
        ]
    );
}

#[test]
fn local_functions_are_owned_by_their_function() {
    let result = parse(
        "func outer() {\n\
         \x20 func inner() { leaf() }\n\
         \x20 inner()\n\
         \x20 let work = { deep() }\n\
         }\n",
    );
    let inner = symbol(&result, "outer.inner");
    assert_eq!(inner.kind, SymbolKind::Function);
    assert_eq!(caller(&result, call(&result, 2, "leaf")), "outer.inner");
    assert_eq!(caller(&result, call(&result, 3, "inner")), "outer");
    // A closure is not a definition; its calls belong to the function.
    assert_eq!(caller(&result, call(&result, 4, "deep")), "outer");
}

#[test]
fn imports_name_their_module() {
    let result =
        parse("import Foundation\n@testable import ArgumentParser\nimport struct Lib.Thing\n");
    let modules: Vec<&str> = result
        .imports
        .iter()
        .map(|i| i.module_path.as_str())
        .collect();
    assert_eq!(modules, ["Foundation", "ArgumentParser", "Lib"]);
}

// ---------------------------------------------------------------------------
// Calls
// ---------------------------------------------------------------------------

#[test]
fn every_call_form_is_recorded_at_its_name() {
    let result = parse(
        "func run(a: Box, b: Box?) {\n\
         \x20 free(1, label: 2)\n\
         \x20 a.method(x: 1)\n\
         \x20 b?.method(x: 1)\n\
         \x20 self.own()\n\
         \x20 super.inherited()\n\
         \x20 Box.make()\n\
         \x20 let made = Box(side: 1)\n\
         \x20 let other = Box.init(side: 2)\n\
         \x20 let third: Box = .init(side: 3)\n\
         \x20 let wrapped = Wrapper<Int>(value: 1)\n\
         \x20 self.init(a: 1)\n\
         \x20 super.init(b: 2)\n\
         }\n",
    );
    let free = call(&result, 2, "free");
    assert_eq!(free.form, CallForm::Free);
    assert_eq!(free.col, Some(2));
    assert_eq!(free.qualifier.as_deref(), Some("_:label:"));
    assert_eq!(free.arg_count, Some(2));

    let method = call(&result, 3, "method");
    assert_eq!(method.form, CallForm::Method);
    assert_eq!(method.col, Some(4));
    assert_eq!(method.receiver.as_deref(), Some("a"));
    assert_eq!(receiver(method), Some(named(&["Box"])));
    assert_eq!(method.qualifier.as_deref(), Some("x:"));

    // Optional chaining unwraps the receiver.
    let chained = call(&result, 4, "method");
    assert_eq!(
        receiver(chained),
        Some(TypeExpr::Deref(Box::new(generic(
            "Optional",
            vec![named(&["Box"])]
        ))))
    );

    assert_eq!(receiver(call(&result, 5, "own")), Some(named(&["Self"])));
    assert_eq!(
        receiver(call(&result, 6, "inherited")),
        Some(named(&["#super"]))
    );
    // A name that is not a local is looked up by the resolver.
    assert_eq!(
        receiver(call(&result, 7, "make")),
        Some(TypeExpr::Item {
            path: vec!["Box".to_string()]
        })
    );
    // `Box(…)` is written as a call of `Box`; `Box.init(…)` as a call of `init`.
    let made = call(&result, 8, "Box");
    assert_eq!(made.form, CallForm::Free);
    assert_eq!(made.col, Some(13));
    assert_eq!(made.qualifier.as_deref(), Some("side:"));
    assert_eq!(call(&result, 9, "init").col, Some(18));
    // `.init(…)`: the declared type says whose initializer it is.
    let implicit = call(&result, 10, "init");
    assert_eq!(implicit.form, CallForm::Path);
    assert_eq!(implicit.col, Some(20));
    assert_eq!(
        receiver(implicit),
        Some(generic("#meta", vec![named(&["Box"])]))
    );
    let wrapped = call(&result, 11, "Wrapper");
    assert_eq!(wrapped.col, Some(16));
    assert_eq!(wrapped.qualifier.as_deref(), Some("value:"));
    assert_eq!(receiver(call(&result, 12, "init")), Some(named(&["Self"])));
    assert_eq!(
        receiver(call(&result, 13, "init")),
        Some(named(&["#super"]))
    );
}

#[test]
fn trailing_closures_are_arguments() {
    let result = parse(
        "func run(a: Box) {\n\
         \x20 apply { $0 }\n\
         \x20 apply(1) { x in x }\n\
         \x20 a.multi(1) { $0 } second: { $1 }\n\
         }\n",
    );
    assert_eq!(call(&result, 2, "apply").qualifier.as_deref(), Some("{}:"));
    assert_eq!(
        call(&result, 3, "apply").qualifier.as_deref(),
        Some("_:{}:")
    );
    assert_eq!(
        call(&result, 4, "multi").qualifier.as_deref(),
        Some("_:{}:second:")
    );
}

#[test]
fn subscripts_patterns_and_defer_are_not_calls() {
    let result = parse(
        "func run(list: [Item], kind: Kind) {\n\
         \x20 list[0].touch()\n\
         \x20 defer { cleanup() }\n\
         \x20 switch kind {\n\
         \x20 case .custom(let size, _): size.use()\n\
         \x20 default: break\n\
         \x20 }\n\
         \x20 if case .custom(let n, _) = kind { n.use() }\n\
         }\n",
    );
    let names: Vec<&str> = result
        .calls
        .iter()
        .map(|c| c.callee_name.as_str())
        .collect();
    assert_eq!(names, ["touch", "cleanup", "use", "use"]);
    // Indexing gives an element: recorded as a call of `subscript` in the
    // receiver's description only.
    assert!(matches!(
        &receiver(call(&result, 2, "touch")),
        Some(TypeExpr::Call { name, receiver: Some(_), .. }) if name == "subscript"
    ));
}

#[test]
fn chains_describe_the_receiver_step_by_step() {
    let result = parse(
        "struct App {\n\
         \x20 var db: Db\n\
         \x20 func run() {\n\
         \x20   db.query(text: \"q\").first()\n\
         \x20   self.db.rows.count()\n\
         \x20 }\n\
         }\n",
    );
    // `db` is not a local: the resolver finds the property.
    let query = call(&result, 4, "query");
    assert_eq!(
        receiver(query),
        Some(TypeExpr::Item {
            path: vec!["db".to_string()]
        })
    );
    let first = call(&result, 4, "first");
    match &receiver(first) {
        Some(TypeExpr::Call {
            form: CallForm::Method,
            name,
            qualifier,
            receiver: Some(_),
        }) => {
            assert_eq!(name, "query");
            assert_eq!(qualifier, &["text"]);
        }
        other => panic!("unexpected receiver of `first`: {other:?}"),
    }
    let count = call(&result, 5, "count");
    assert_eq!(
        receiver(count),
        Some(TypeExpr::Field {
            base: Box::new(TypeExpr::Field {
                base: Box::new(named(&["Self"])),
                name: "db".to_string(),
            }),
            name: "rows".to_string(),
        })
    );
}

#[test]
fn locals_take_their_declared_type_or_their_initializer() {
    let result = parse(
        "func run(list: [Item], maybe: Item?, any: Any) {\n\
         \x20 let a: Item = load()\n\
         \x20 a.one()\n\
         \x20 let b = Item(name: \"b\")\n\
         \x20 b.two()\n\
         \x20 if let c = maybe { c.three() }\n\
         \x20 guard let d = maybe else { return }\n\
         \x20 d.four()\n\
         \x20 for e in list { e.five() }\n\
         \x20 let f = any as? Item\n\
         \x20 f?.six()\n\
         \x20 if let maybe { maybe.seven() }\n\
         }\n",
    );
    let item = named(&["Item"]);
    let optional_item = generic("Optional", vec![item.clone()]);
    assert_eq!(receiver(call(&result, 3, "one")), Some(item.clone()));
    assert!(matches!(
        &receiver(call(&result, 5, "two")),
        Some(TypeExpr::Call { form: CallForm::Free, name, .. }) if name == "Item"
    ));
    let unwrapped = Some(TypeExpr::Deref(Box::new(optional_item.clone())));
    assert_eq!(receiver(call(&result, 6, "three")), unwrapped);
    assert_eq!(receiver(call(&result, 8, "four")), unwrapped);
    assert_eq!(
        receiver(call(&result, 9, "five")),
        Some(TypeExpr::Inner(Box::new(generic(
            "Array",
            vec![item.clone()]
        ))))
    );
    assert_eq!(
        receiver(call(&result, 11, "six")),
        Some(TypeExpr::Deref(Box::new(optional_item.clone())))
    );
    assert_eq!(receiver(call(&result, 12, "seven")), unwrapped);
}

#[test]
fn a_call_through_a_local_value_says_so() {
    let result = parse(
        "func run(handler: (Int) -> Void) {\n\
         \x20 handler(1)\n\
         \x20 let work = { helper() }\n\
         \x20 work()\n\
         }\n",
    );
    // The parameter's type travels with the call: it is a value, not a name
    // the resolver should look up.
    assert!(receiver(call(&result, 2, "handler")).is_some());
    assert!(receiver(call(&result, 4, "work")).is_some());
    assert_eq!(receiver(call(&result, 3, "helper")), None);
}

#[test]
fn closure_parameters_are_typed_from_the_call_they_are_passed_to() {
    let result = parse(
        "func run(items: [Item]) {\n\
         \x20 items.forEach { $0.one() }\n\
         \x20 items.map { item in item.two() }\n\
         \x20 walk(items) { (x: Item) in x.three() }\n\
         }\n",
    );
    // `$0` is parameter 0 of the function the trailing closure is passed as.
    match &receiver(call(&result, 2, "one")) {
        Some(TypeExpr::Named { path, args }) => {
            assert_eq!(path, &["#param", "0"]);
            match &args[0] {
                TypeExpr::Named { path, args } => {
                    assert_eq!(path, &["#arg", "{}", "0"]);
                    assert!(matches!(&args[0], TypeExpr::Call { name, .. } if name == "forEach"));
                }
                other => panic!("unexpected closure type: {other:?}"),
            }
        }
        other => panic!("unexpected receiver of `one`: {other:?}"),
    }
    assert!(matches!(
        &receiver(call(&result, 3, "two")),
        Some(TypeExpr::Named { path, .. }) if path == &["#param", "0"]
    ));
    // A written type wins.
    assert_eq!(receiver(call(&result, 4, "three")), Some(named(&["Item"])));
}

#[test]
fn an_implicit_member_takes_the_type_its_context_states() {
    let result = parse(
        "struct Maker {\n\
         \x20 var kind: Kind\n\
         \x20 func make() -> Kind {\n\
         \x20   return .build(1)\n\
         \x20 }\n\
         \x20 func short() -> Kind { .build(2) }\n\
         \x20 func assign() {\n\
         \x20   let k: Kind? = .build(3)\n\
         \x20   consume(kind: .build(4))\n\
         \x20   _ = .build(5)\n\
         \x20 }\n\
         }\n",
    );
    let meta_kind = Some(generic("#meta", vec![named(&["Kind"])]));
    assert_eq!(call(&result, 4, "build").form, CallForm::Path);
    assert_eq!(receiver(call(&result, 4, "build")), meta_kind);
    assert_eq!(receiver(call(&result, 6, "build")), meta_kind);
    assert_eq!(
        receiver(call(&result, 8, "build")),
        Some(generic(
            "#meta",
            vec![generic("Optional", vec![named(&["Kind"])])]
        ))
    );
    // An argument: the type of the parameter it is passed to.
    match &receiver(call(&result, 9, "build")) {
        Some(TypeExpr::Named { path, args }) => {
            assert_eq!(path, &["#meta"]);
            assert!(
                matches!(&args[0], TypeExpr::Named { path, .. } if path == &["#arg", "kind", "0"])
            );
        }
        other => panic!("unexpected receiver of `build`: {other:?}"),
    }
    // Nothing states the type: the call is recorded without one.
    assert_eq!(receiver(call(&result, 10, "build")), None);
}

#[test]
fn calls_know_the_type_they_are_written_in() {
    let result = parse(
        "struct Box {\n\
         \x20 static let shared = make()\n\
         \x20 func run() { step() }\n\
         }\n\
         extension Box.Kind {\n\
         \x20 static let all = list()\n\
         }\n\
         let top = boot()\n",
    );
    // An initializer of a stored property belongs to the type.
    assert_eq!(caller(&result, call(&result, 2, "make")), "Box");
    assert_eq!(call(&result, 2, "make").module, ["Box"]);
    assert_eq!(caller(&result, call(&result, 3, "step")), "Box.run");
    // In an extension there is no symbol to own it; the path says where.
    assert_eq!(caller(&result, call(&result, 6, "list")), "<module>");
    assert_eq!(call(&result, 6, "list").module, ["Box", "Kind"]);
    assert_eq!(caller(&result, call(&result, 8, "boot")), "<module>");
    assert!(call(&result, 8, "boot").module.is_empty());
}

#[test]
fn a_function_named_with_its_labels_is_a_reference_to_it() {
    let result = parse(
        "func run(names: [String]) {\n\
         \x20 names.map(Name.init(parsing:))\n\
         \x20 let f = self.load(from:)\n\
         }\n",
    );
    assert_eq!(
        call(&result, 2, "init").qualifier.as_deref(),
        Some("parsing:")
    );
    assert_eq!(call(&result, 3, "load").qualifier.as_deref(), Some("from:"));
}

#[test]
fn a_postfix_after_an_operator_belongs_to_the_last_operand() {
    // The grammar reads `a + b.c()` as `(a + b).c()`.
    let result = parse(
        "func run(a: Item, b: Item, flag: Bool) {\n\
         \x20 _ = a.one() + b.two()\n\
         \x20 _ = a.size * make(3)\n\
         \x20 _ = !b.three()\n\
         \x20 _ = a.size + b.inner.four().five()\n\
         \x20 _ = try a.size - b.six()\n\
         }\n",
    );
    let item = Some(named(&["Item"]));
    assert_eq!(receiver(call(&result, 2, "one")), item);
    let two = call(&result, 2, "two");
    assert_eq!(two.receiver.as_deref(), Some("b"));
    assert_eq!(receiver(two), item);
    assert_eq!(call(&result, 3, "make").form, CallForm::Free);
    assert_eq!(receiver(call(&result, 4, "three")), item);
    assert_eq!(
        receiver(call(&result, 5, "four")),
        Some(TypeExpr::Field {
            base: Box::new(named(&["Item"])),
            name: "inner".to_string(),
        })
    );
    assert!(matches!(
        &receiver(call(&result, 5, "five")),
        Some(TypeExpr::Call { name, .. }) if name == "four"
    ));
    assert_eq!(receiver(call(&result, 6, "six")), item);
}

#[test]
fn a_function_named_each_is_called_like_any_other() {
    // The grammar reads `each` as the keyword of parameter packs.
    let result = parse(
        "func run<each T>(items: repeat each T) {\n\
         \x20 each { $0 }\n\
         \x20 each(1, label: 2) { x in x }\n\
         \x20 each(3)\n\
         \x20 let all = (repeat wrap(each items))\n\
         }\n",
    );
    let trailing = call(&result, 2, "each");
    assert_eq!(trailing.form, CallForm::Free);
    assert_eq!(trailing.col, Some(2));
    assert_eq!(trailing.qualifier.as_deref(), Some("{}:"));
    assert_eq!(
        call(&result, 3, "each").qualifier.as_deref(),
        Some("_:label:{}:")
    );
    assert_eq!(call(&result, 4, "each").qualifier.as_deref(), Some("_:"));
    // A pack expansion is not a call of `each`, and the call under
    // `repeat` is still a call.
    assert_eq!(call(&result, 5, "wrap").form, CallForm::Free);
    assert_eq!(
        result
            .calls
            .iter()
            .filter(|c| c.callee_name == "each")
            .count(),
        3
    );
}

#[test]
fn a_thrown_expression_is_walked() {
    let result = parse(
        "func run() throws {\n\
         \x20 throw Failure(code: 1)\n\
         \x20 throw Failure.make(wrap(2))\n\
         }\n",
    );
    let names: Vec<&str> = result
        .calls
        .iter()
        .map(|c| c.callee_name.as_str())
        .collect();
    assert_eq!(names, ["Failure", "make", "wrap"]);
}

#[test]
fn an_attribute_with_arguments_calls_the_initializer_of_its_type() {
    let result = parse(
        "struct Command {\n\
         \x20 @Option(name: .long, help: describe()) var count: Int\n\
         \x20 @Flag() var verbose: Bool\n\
         \x20 @Argument var rest: [String]\n\
         \x20 @available(*, deprecated, message: \"old\")\n\
         \x20 func run() {}\n\
         }\n",
    );
    let option = call(&result, 2, "Option");
    assert_eq!(option.form, CallForm::New);
    assert_eq!(option.col, Some(3));
    assert_eq!(option.qualifier.as_deref(), Some("name:help:"));
    assert_eq!(caller(&result, option), "Command");
    // Its arguments are expressions like any other.
    assert_eq!(call(&result, 2, "describe").form, CallForm::Free);
    assert_eq!(call(&result, 3, "Flag").qualifier.as_deref(), Some(""));
    // No argument list: the compiler inserts the call. A language attribute
    // is not a type.
    assert!(result
        .calls
        .iter()
        .all(|c| c.callee_name != "Argument" && c.callee_name != "available"));
}

#[test]
fn a_closure_body_takes_the_result_type_of_the_function_expected() {
    let result = parse(
        "func run() {\n\
         \x20 register { key in .build(key) }\n\
         \x20 register { key in\n\
         \x20   log(key)\n\
         \x20   return .build(key)\n\
         \x20 }\n\
         }\n",
    );
    for line in [2, 5] {
        match &call(&result, line, "build").receiver_type {
            Some(TypeExpr::Named { path, args }) => {
                assert_eq!(path, &["#meta"]);
                assert!(matches!(
                    &args[0],
                    TypeExpr::Named { path, .. } if path == &["#return"]
                ));
            }
            other => panic!("unexpected receiver of `build`: {other:?}"),
        }
    }
}

#[test]
fn readable_argument_types_travel_with_the_call() {
    let result = parse(
        "func run(index: Int, item: Item) {\n\
         \x20 remove(at: index)\n\
         \x20 item.move(to: index, named: \"x\")\n\
         \x20 remove(at: 3)\n\
         \x20 store(.fresh, [item], { item })\n\
         }\n",
    );
    assert_eq!(
        call(&result, 2, "remove").receiver_type,
        Some(generic("#call", vec![TypeExpr::Unknown, named(&["Int"])]))
    );
    // The receiver first. A literal's type is the parameter's: only its
    // kind is known.
    assert_eq!(
        call(&result, 3, "move").receiver_type,
        Some(generic(
            "#call",
            vec![
                named(&["Item"]),
                named(&["Int"]),
                named(&["#literal", "string"])
            ]
        ))
    );
    assert_eq!(
        call(&result, 4, "remove").receiver_type,
        Some(generic(
            "#call",
            vec![TypeExpr::Unknown, named(&["#literal", "int"])]
        ))
    );
    // Implicit members, collection literals and closures say nothing.
    assert_eq!(call(&result, 5, "store").receiver_type, None);
}

#[test]
fn a_struct_without_an_initializer_states_its_memberwise_labels() {
    let result = parse(
        "struct Point {\n\
         \x20 var x: Int\n\
         \x20 var y: Int = 0\n\
         \x20 let fixed = 1\n\
         \x20 let name: String\n\
         \x20 var note: String?\n\
         \x20 static var origin = 0\n\
         \x20 var sum: Int { x + y }\n\
         \x20 lazy var cache = 0\n\
         }\n\
         extension Point { init(both: Int) { self.init(x: both, name: \"p\") } }\n\
         struct Custom {\n\
         \x20 var x: Int\n\
         \x20 init() { x = 0 }\n\
         }\n\
         class Reference { var x: Int = 0 }\n",
    );
    // A constant with a value, statics, computed and lazy properties are
    // not parameters; a default or an optional `var` may be left out.
    let point = symbol(&result, "Point");
    assert_eq!(point.facts.labels, ["x", "y=", "name", "note="]);
    assert_eq!(point.facts.params[0], named(&["Int"]));
    // An initializer in the body, or a class: none is written.
    assert!(symbol(&result, "Custom").facts.labels.is_empty());
    assert!(symbol(&result, "Reference").facts.labels.is_empty());
}

#[test]
fn an_empty_file_and_broken_syntax_do_not_fail() {
    assert!(parse("").symbols.is_empty());
    let broken = parse("struct Box {\n  func run( {\n}\n");
    assert!(broken.syntax_error_count > 0);
}
