//! What the C and C++ parser records: definitions, declarations, types and
//! every call with what the resolver needs to decide it.

use ariadne::parse::c_family::{
    call_site_parts, callable, pointer, ALTERNATIVE, ANONYMOUS_NAMESPACE, CONDITIONAL, DECLARATION,
    FUNCTION_LIKE, MACRO, MACRO_ARGUMENT, MACRO_DEFINED, PURE_VIRTUAL, STATIC,
};
use ariadne::parse::types::{
    BindingKind, CallForm, Language, ParseResult, ParsedCall, ParsedSymbol, SymbolKind, TypeExpr,
};

fn parse(language: Language, source: &str) -> ParseResult {
    ariadne::parse::get_parser(language)
        .parse_file(source, "fixture")
        .expect("the fixture parses")
}

fn c(source: &str) -> ParseResult {
    parse(Language::C, source)
}

fn cpp(source: &str) -> ParseResult {
    parse(Language::Cpp, source)
}

fn symbols<'a>(result: &'a ParseResult, name: &str) -> Vec<&'a ParsedSymbol> {
    result.symbols.iter().filter(|s| s.name == name).collect()
}

/// The one symbol with this name.
fn symbol<'a>(result: &'a ParseResult, name: &str) -> &'a ParsedSymbol {
    let found = symbols(result, name);
    assert_eq!(
        found.len(),
        1,
        "expected one symbol `{name}`, found {found:#?}\nall: {:#?}",
        result.symbols
    );
    found[0]
}

/// The one call of this name.
fn call<'a>(result: &'a ParseResult, name: &str) -> &'a ParsedCall {
    let found: Vec<&ParsedCall> = result
        .calls
        .iter()
        .filter(|c| c.callee_name == name)
        .collect();
    assert_eq!(
        found.len(),
        1,
        "expected one call of `{name}`, found {found:#?}\nall: {:#?}",
        result.calls
    );
    found[0]
}

/// What the call site says about its receiver (or, for a call through a
/// local, about the value called).
fn receiver(call: &ParsedCall) -> Option<TypeExpr> {
    call_site_parts(call.receiver_type.as_ref()).0.cloned()
}

fn argument_types(call: &ParsedCall) -> Vec<TypeExpr> {
    call_site_parts(call.receiver_type.as_ref()).1.to_vec()
}

fn has(symbol: &ParsedSymbol, decorator: &str) -> bool {
    symbol.decorators.iter().any(|d| d == decorator)
}

fn named(path: &[&str]) -> TypeExpr {
    TypeExpr::Named {
        path: path.iter().map(|s| s.to_string()).collect(),
        args: Vec::new(),
    }
}

fn caller<'a>(result: &'a ParseResult, call: &ParsedCall) -> &'a str {
    call.caller_index
        .map(|i| result.symbols[i].qualified_name.as_str())
        .unwrap_or("<module>")
}

// ---------------------------------------------------------------------------
// C
// ---------------------------------------------------------------------------

#[test]
fn c_definitions_and_prototypes_are_told_apart() {
    let r = c("int add(int a, int b);\n\
               static int twice(int a) {\n\
               \x20   return add(a, a);\n\
               }\n\
               int add(int a, int b) { return a + b; }\n");
    let adds = symbols(&r, "add");
    assert_eq!(adds.len(), 2);
    assert!(has(adds[0], DECLARATION) && adds[0].line_start == 1);
    assert!(!has(adds[1], DECLARATION) && adds[1].line_start == 5);
    assert!(adds.iter().all(|s| s.kind == SymbolKind::Function));
    assert_eq!(adds[1].facts.params, vec![named(&["int"]), named(&["int"])]);
    assert_eq!(adds[1].facts.declared_type, Some(named(&["int"])));

    let twice = symbol(&r, "twice");
    assert!(
        !twice.is_exported,
        "a static function is internal to its file"
    );
    assert!(adds[1].is_exported);
    assert_eq!((twice.line_start, twice.line_end), (2, 4));

    let add = call(&r, "add");
    assert_eq!(add.form, CallForm::Free);
    assert_eq!((add.line, add.col, add.arg_count), (3, Some(11), Some(2)));
    assert_eq!(caller(&r, add), "twice");
}

#[test]
fn c_definitions_behind_macros_keep_their_names() {
    // `VMX_API` and `x_sinline` are macros the parser cannot expand: two
    // names stand where the grammar expects one type.
    let r = c("VMX_API int vmx_checkstack (vmx_State *L, int n) {\n\
               \x20 return grow(L, n);\n\
               }\n\
               x_sinline SlotT index2slots (vmx_State *L, int idx) {\n\
               \x20 return base(L) + idx;\n\
               }\n\
               VMX_API vmx_CFunction vmx_atpanic (vmx_State *L, vmx_CFunction panicf) {\n\
               \x20 return swap(L, panicf);\n\
               }\n\
               VMX_API vmx_State *(vmx_newstate) (vmx_Alloc f, void *ud);\n\
               VMXI_FUNC x_noret vmxG_typeerror (vmx_State *L, const XValue *o,\n\
               \x20                                               const char *opname);\n");
    for (name, line) in [
        ("vmx_checkstack", 1),
        ("index2slots", 4),
        ("vmx_atpanic", 7),
    ] {
        let s = symbol(&r, name);
        assert_eq!(s.line_start, line, "{name}");
        assert!(!has(s, DECLARATION), "{name} has a body");
    }
    assert!(has(symbol(&r, "vmx_newstate"), DECLARATION));
    assert!(has(symbol(&r, "vmxG_typeerror"), DECLARATION));
    assert_eq!(caller(&r, call(&r, "grow")), "vmx_checkstack");
    assert_eq!(caller(&r, call(&r, "base")), "index2slots");
    assert_eq!(caller(&r, call(&r, "swap")), "vmx_atpanic");
    assert_eq!(
        symbol(&r, "vmx_atpanic").facts.declared_type,
        Some(named(&["vmx_CFunction"]))
    );
    assert!(symbols(&r, "vmx_CFunction").is_empty());
}

#[test]
fn c_calls_through_values_are_not_calls_of_a_name() {
    let r = c("typedef int (*handler)(int);\n\
               struct ops { handler run; int (*stop)(void); };\n\
               static handler table[4];\n\
               int drive(struct ops *o, handler h, int x) {\n\
               \x20   int (*local)(int) = h;\n\
               \x20   (*h)(x);\n\
               \x20   table[1](x);\n\
               \x20   o->run(x);\n\
               \x20   local(x);\n\
               \x20   return (plain)(x);\n\
               }\n");
    // `(*h)(x)` and `table[1](x)` name no function.
    let names: Vec<&str> = r.calls.iter().map(|c| c.callee_name.as_str()).collect();
    assert_eq!(names, ["run", "local", "plain"]);

    let run = call(&r, "run");
    assert_eq!(run.form, CallForm::Method);
    assert_eq!(run.receiver.as_deref(), Some("o"));

    // A call through a local carries what the local holds.
    let local = call(&r, "local");
    assert_eq!(local.form, CallForm::Free);
    assert_eq!(receiver(local), Some(callable()));

    // A parenthesised name is still that name.
    let plain = call(&r, "plain");
    assert_eq!((plain.form, plain.col), (CallForm::Free, Some(12)));
    assert_eq!(receiver(plain), None);
}

#[test]
fn c_structs_typedefs_and_fields() {
    let r = c("typedef struct vmx_State vmx_State;\n\
               typedef int (*vmx_CFunction) (vmx_State *L);\n\
               typedef struct Proto {\n\
               \x20 int sizek;\n\
               \x20 struct Proto **p;\n\
               \x20 vmx_CFunction f;\n\
               \x20 int (*cb)(int);\n\
               } Proto;\n\
               typedef struct { int a; } Anon;\n\
               typedef Proto *ProtoRef;\n\
               static Proto *current;\n");
    let proto = symbol(&r, "Proto");
    assert_eq!(proto.kind, SymbolKind::Class);
    assert_eq!((proto.line_start, proto.line_end), (3, 8));
    assert_eq!(symbol(&r, "Anon").kind, SymbolKind::Class);
    assert!(
        symbols(&r, "vmx_State").is_empty(),
        "an alias of a tag to itself"
    );

    let function = symbol(&r, "vmx_CFunction");
    assert_eq!(function.kind, SymbolKind::TypeAlias);
    assert_eq!(function.facts.declared_type, Some(callable()));
    assert_eq!(
        symbol(&r, "ProtoRef").facts.declared_type,
        Some(pointer(named(&["Proto"])))
    );

    let field = |owner: &[&str], name: &str| {
        r.fields
            .iter()
            .find(|f| f.name == name && f.owner == owner)
            .unwrap_or_else(|| panic!("no field {name}: {:#?}", r.fields))
            .ty
            .clone()
    };
    assert_eq!(field(&["Proto"], "sizek"), named(&["int"]));
    assert_eq!(field(&["Proto"], "p"), pointer(pointer(named(&["Proto"]))));
    assert_eq!(field(&["Proto"], "f"), named(&["vmx_CFunction"]));
    assert_eq!(field(&["Proto"], "cb"), callable());
    assert_eq!(field(&["Anon"], "a"), named(&["int"]));
    // A file-level variable is a field of no type.
    assert_eq!(field(&[], "current"), pointer(named(&["Proto"])));
}

#[test]
fn c_includes_and_macros() {
    let r = c("#include \"vmx.h\"\n\
               #include <stdio.h>\n\
               #define vmx_lock(L) ((void) 0)\n\
               #define MAXSTACK 100\n\
               void f(vmx_State *L) {\n\
               \x20 vmx_lock(L);\n\
               \x20 api_check(L, valid(L, 1), \"bad\");\n\
               \x20 int n = cast(int, size(L));\n\
               }\n");
    let includes: Vec<(&str, bool)> = r
        .imports
        .iter()
        .map(|i| (i.module_path.as_str(), i.is_external))
        .collect();
    assert_eq!(includes, [("vmx.h", false), ("stdio.h", true)]);

    let lock = symbol(&r, "vmx_lock");
    assert_eq!(lock.kind, SymbolKind::Constant);
    assert!(has(lock, MACRO) && has(lock, FUNCTION_LIKE));
    let max = symbol(&r, "MAXSTACK");
    assert!(has(max, MACRO) && !has(max, FUNCTION_LIKE));

    // Calls written as macro arguments are calls someone wrote.
    assert_eq!(caller(&r, call(&r, "valid")), "f");
    assert_eq!(call(&r, "size").line, 8);
    assert_eq!(call(&r, "cast").arg_count, Some(2));
}

#[test]
fn code_under_if_zero_is_not_read() {
    let r = c("#if 0\n\
               int dead(void) { return gone(); }\n\
               #else\n\
               int live(void) { return here(); }\n\
               #endif\n\
               #if defined(A)\n\
               int either(void) { return 1; }\n\
               #else\n\
               int either(void) { return 2; }\n\
               #endif\n");
    assert!(symbols(&r, "dead").is_empty());
    assert!(r.calls.iter().all(|c| c.callee_name != "gone"));
    assert_eq!(symbol(&r, "live").line_start, 4);
    assert_eq!(call(&r, "here").line, 4);
    // Which branch of any other condition is compiled is not known.
    assert_eq!(symbols(&r, "either").len(), 2);
}

#[test]
fn c_local_prototypes_are_not_variables() {
    let r = c("int outer(int x) {\n\
               \x20   extern int helper(int);\n\
               \x20   int other(int);\n\
               \x20   return helper(x) + other(x);\n\
               }\n");
    assert_eq!(receiver(call(&r, "helper")), None);
    assert_eq!(receiver(call(&r, "other")), None);
}

#[test]
fn c_macros_among_the_specifiers_are_kept_as_specifiers() {
    // `ZEXPORT` stands between the type and the name, `local` and
    // `ZEXTERN` before the type. None of them is the type or the name.
    let r = c("#define local static\n\
               #define ZEXTERN extern\n\
               ZEXTERN int ZEXPORT inflate(z_streamp strm, int flush);\n\
               int ZEXPORT deflate(z_streamp strm, int flush) {\n\
               \x20   return longest(strm);\n\
               }\n\
               local int longest(z_streamp strm) { return 1; }\n\
               void ZLIB_INTERNAL _tr_init(deflate_state *s) { }\n\
               local void slide(deflate_state *s);\n\
               local unsigned read_buf(z_streamp strm) { return 0; }\n\
               ZEXTERN const char * ZEXPORT version(void);\n");
    let int = Some(named(&["int"]));
    let inflate = symbol(&r, "inflate");
    assert!(has(inflate, DECLARATION));
    assert!(has(inflate, "specifier:ZEXTERN") && has(inflate, "specifier:ZEXPORT"));
    assert_eq!(inflate.facts.declared_type, int);
    assert_eq!(inflate.facts.params.len(), 2);

    let deflate = symbol(&r, "deflate");
    assert!(!has(deflate, DECLARATION) && has(deflate, "specifier:ZEXPORT"));
    assert_eq!(deflate.facts.declared_type, int);
    assert_eq!((deflate.line_start, deflate.line_end), (4, 6));
    assert_eq!(caller(&r, call(&r, "longest")), "deflate");

    let longest = symbols(&r, "longest");
    assert_eq!(longest.len(), 1);
    assert!(has(longest[0], "specifier:local"));
    assert_eq!(longest[0].facts.declared_type, int);
    assert!(has(symbol(&r, "_tr_init"), "specifier:ZLIB_INTERNAL"));
    assert!(has(symbol(&r, "slide"), "specifier:local") && has(symbol(&r, "slide"), DECLARATION));

    let read_buf = symbol(&r, "read_buf");
    assert!(has(read_buf, "specifier:local"));
    assert_eq!(read_buf.facts.declared_type, Some(named(&["unsigned"])));
    let version = symbol(&r, "version");
    assert!(has(version, "specifier:ZEXTERN") && has(version, "specifier:ZEXPORT"));
    assert_eq!(version.facts.declared_type, Some(pointer(named(&["char"]))));
    assert!(version.facts.params.is_empty());
    // No declaration is cut in two, so no variable appears.
    assert!(r.fields.is_empty(), "{:#?}", r.fields);

    // What a macro expands to says whether it means `static`.
    assert!(has(symbol(&r, "local"), STATIC));
    assert!(!has(symbol(&r, "ZEXTERN"), STATIC));
    assert!(symbols(&r, "ZEXPORT").is_empty());
}

#[test]
fn c_parenthesised_name_after_a_macro_is_a_function() {
    // `MACRO type (name) (params);`: with the macro in front, the grammar
    // reads a function called `type` that returns a function, which the
    // language does not have.
    let r = c(
        "VMXLIB_API void (vmxL_checkversion_) (vmx_State *L, vmx_Number ver, size_t sz);\n\
         VMXLIB_API vmx_Number (vmxL_checknumber) (vmx_State *L, int arg);\n\
         VMXLIB_API const char *(vmxL_tolstring) (vmx_State *L, int idx, size_t *len);\n\
         x_inline int (compare) (vmx_State *L, int a) { return less(L, a); }\n",
    );
    for (name, params, returns) in [
        ("vmxL_checkversion_", 3, named(&["void"])),
        ("vmxL_checknumber", 2, named(&["vmx_Number"])),
        ("vmxL_tolstring", 3, pointer(named(&["char"]))),
    ] {
        let s = symbol(&r, name);
        assert!(has(s, DECLARATION), "{name}");
        assert!(has(s, "specifier:VMXLIB_API"), "{name}: {:?}", s.decorators);
        assert_eq!(s.facts.params.len(), params, "{name}");
        assert_eq!(s.facts.declared_type, Some(returns), "{name}");
    }
    let compare = symbol(&r, "compare");
    assert!(!has(compare, DECLARATION) && has(compare, "specifier:x_inline"));
    assert_eq!(compare.facts.declared_type, Some(named(&["int"])));
    assert_eq!(compare.facts.params.len(), 2);
    assert_eq!(caller(&r, call(&r, "less")), "compare");
    assert!(r.fields.is_empty(), "{:#?}", r.fields);
}

#[test]
fn c_conditional_branches_that_open_the_same_block_do_not_swallow_the_file() {
    // Both branches open the block that is closed once after `#endif`.
    // Read one after the other they leave a brace open, and everything
    // that follows would be inside `first`.
    let r = c("int first(int a) {\n\
               #if defined(FAST)\n\
               \x20 if (quick(a)) {\n\
               #else\n\
               \x20 if (slow(a)) {\n\
               #endif\n\
               \x20   return one(a);\n\
               \x20 }\n\
               \x20 return 0;\n\
               }\n\
               int second(int b) { return two(b); }\n\
               #if 0\n\
               int third(int c) {\n\
               #else\n\
               int third(long c) {\n\
               #endif\n\
               \x20 return three(c);\n\
               }\n\
               int fourth(void) { return four(); }\n");
    let first = symbol(&r, "first");
    assert_eq!((first.line_start, first.line_end), (1, 10));
    let second = symbol(&r, "second");
    assert_eq!((second.line_start, second.line_end), (11, 11));
    for name in ["quick", "slow", "one"] {
        assert_eq!(caller(&r, call(&r, name)), "first", "{name}");
    }
    assert_eq!(caller(&r, call(&r, "two")), "second");
    // `#if 0` is never compiled: the other branch is the one that stands.
    let third = symbol(&r, "third");
    assert_eq!((third.line_start, third.line_end), (15, 18));
    assert_eq!(third.facts.params, vec![named(&["long"])]);
    assert_eq!(caller(&r, call(&r, "three")), "third");
    assert_eq!(caller(&r, call(&r, "four")), "fourth");
}

#[test]
fn c_function_written_inside_another_is_a_function_of_the_file() {
    // `END` closes the block for the compiler; the source has one brace
    // too few, and the grammar reads `second` inside `first`. The
    // language has no function inside a function.
    let r = c("#define END }\n\
               int first(int a) {\n\
               \x20 if (a) {\n\
               \x20   one(a);\n\
               \x20 END\n\
               \x20 return 0;\n\
               }\n\
               int second(int b) { return two(b); }\n\
               static int third(int c) {\n\
               \x20 return three(c);\n\
               }\n");
    let first = symbol(&r, "first");
    assert_eq!((first.line_start, first.line_end), (2, 7));
    assert_eq!(symbol(&r, "second").line_start, 8);
    assert_eq!(symbol(&r, "second").parent_index, None);
    assert_eq!(caller(&r, call(&r, "one")), "first");
    assert_eq!(caller(&r, call(&r, "two")), "second");
    assert_eq!(caller(&r, call(&r, "three")), "third");
    assert!(!symbol(&r, "third").is_exported);
}

#[test]
fn c_macro_with_a_block_inside_a_function_is_not_a_function() {
    // `vmdispatch (x) { … }` is a macro that opens a `switch`. The grammar
    // reads a type, a parenthesised declarator and a body; no function is
    // named there.
    let r = c("void execute(State *L) {\n\
               \x20 for (;;) {\n\
               \x20   vmdispatch (GET_OPCODE(i)) {\n\
               \x20     vmcase(OP_MOVE) {\n\
               \x20       move(L);\n\
               \x20       vmbreak;\n\
               \x20     }\n\
               \x20   }\n\
               \x20 }\n\
               }\n");
    let execute = symbol(&r, "execute");
    assert_eq!((execute.line_start, execute.line_end), (1, 10));
    assert_eq!(caller(&r, call(&r, "move")), "execute");
    assert_eq!(caller(&r, call(&r, "GET_OPCODE")), "execute");
}

// ---------------------------------------------------------------------------
// C++: definitions
// ---------------------------------------------------------------------------

#[test]
fn cpp_class_members_are_named_as_the_compiler_names_them() {
    let r = cpp("class Env : public Base, private ns::Mixin<int> {\n\
                 \x20public:\n\
                 \x20 Env();\n\
                 \x20 explicit Env(int x) : Base(x), n_(x) {}\n\
                 \x20 virtual ~Env();\n\
                 \x20 virtual Iterator* NewIterator() const = 0;\n\
                 \x20 static Env* Default();\n\
                 \x20 bool operator==(const Env& o) const { return n_ == o.n_; }\n\
                 \x20 explicit operator bool() const { return n_ != 0; }\n\
                 \x20 operator const char*() const;\n\
                 \x20 Env(const Env&) = delete;\n\
                 \x20 Env& operator=(const Env&) = default;\n\
                 \x20 int Get(int k, int fallback = 0, ...) const;\n\
                 \x20private:\n\
                 \x20 int n_;\n\
                 };\n");
    let class_index = r
        .symbols
        .iter()
        .position(|s| s.name == "Env" && s.kind == SymbolKind::Class)
        .expect("the class");
    let class = &r.symbols[class_index];
    assert_eq!((class.line_start, class.line_end), (1, 16));

    // Constructors carry the class name; they are told apart by line.
    let constructors: Vec<&ParsedSymbol> = r
        .symbols
        .iter()
        .filter(|s| s.name == "Env" && s.kind == SymbolKind::Method)
        .collect();
    let lines: Vec<u32> = constructors.iter().map(|s| s.line_start).collect();
    assert_eq!(lines, [3, 4, 11]);
    assert!(has(constructors[0], DECLARATION));
    assert!(!has(constructors[1], DECLARATION));
    assert!(constructors
        .iter()
        .all(|s| s.parent_index == Some(class_index)));
    assert_eq!(constructors[1].qualified_name, "Env::Env");

    let destructor = symbol(&r, "~Env");
    assert!(has(destructor, DECLARATION));
    let pure = symbol(&r, "NewIterator");
    assert!(has(pure, PURE_VIRTUAL));
    assert_eq!(
        pure.facts.declared_type,
        Some(pointer(named(&["Iterator"])))
    );
    assert!(pure.facts.has_receiver);
    assert!(!symbol(&r, "Default").facts.has_receiver);

    assert!(!has(symbol(&r, "operator=="), DECLARATION));
    assert!(!has(symbol(&r, "operator bool"), DECLARATION));
    assert!(has(symbol(&r, "operator const char*"), DECLARATION));
    assert!(
        !has(symbol(&r, "operator="), DECLARATION),
        "a defaulted member is defined where it is declared"
    );

    let get = symbol(&r, "Get");
    assert_eq!(get.facts.params, vec![named(&["int"]), named(&["int"])]);
    assert!(has(get, "defaults:1") && has(get, "variadic"));

    let bases: Vec<&TypeExpr> = r.heritage.iter().map(|h| &h.parent).collect();
    assert_eq!(
        bases,
        [
            &named(&["Base"]),
            &TypeExpr::Named {
                path: vec!["ns".into(), "Mixin".into()],
                args: vec![named(&["int"])]
            }
        ]
    );
    assert!(r
        .heritage
        .iter()
        .all(|h| h.child_index == Some(class_index)));
    assert!(r
        .fields
        .iter()
        .any(|f| f.name == "n_" && f.owner_index == Some(class_index)));
}

#[test]
fn cpp_out_of_line_definitions_name_their_class() {
    let r = cpp("namespace storage {\n\
                 Status Engine::Get(const Slice& key) { return Lookup(key); }\n\
                 Engine::~Engine() { Close(); }\n\
                 Engine::Engine(const Options& o) : env_(o.env) {}\n\
                 struct Table::Rep {\n\
                 \x20 ~Rep() { Free(); }\n\
                 \x20 Options options;\n\
                 };\n\
                 template <typename Key, class Comparator>\n\
                 typename SkipList<Key, Comparator>::Node*\n\
                 SkipList<Key, Comparator>::NewNode(const Key& key, int height) {\n\
                 \x20 return Make(key);\n\
                 }\n\
                 inline bool operator!=(const Slice& x, const Slice& y) { return !(x == y); }\n\
                 }\n");
    let get = symbol(&r, "Get");
    assert_eq!(get.kind, SymbolKind::Method);
    assert_eq!(get.qualified_name, "storage::Engine::Get");
    assert_eq!(get.facts.module, ["storage"]);
    assert_eq!(get.facts.owner, Some(named(&["Engine"])));
    assert_eq!(
        symbol(&r, "~Engine").qualified_name,
        "storage::Engine::~Engine"
    );
    assert_eq!(symbol(&r, "Engine").facts.owner, Some(named(&["Engine"])));
    assert_eq!(caller(&r, call(&r, "Close")), "storage::Engine::~Engine");

    let rep = symbol(&r, "Rep");
    assert_eq!(rep.kind, SymbolKind::Class);
    assert_eq!(rep.qualified_name, "storage::Table::Rep");
    assert_eq!(rep.facts.owner, Some(named(&["Table"])));
    assert_eq!(
        symbol(&r, "~Rep").qualified_name,
        "storage::Table::Rep::~Rep"
    );

    let node = symbol(&r, "NewNode");
    assert_eq!((node.line_start, node.line_end), (9, 13));
    assert_eq!(node.facts.owner, Some(named(&["SkipList"])));
    let params: Vec<&str> = node
        .facts
        .type_params
        .iter()
        .map(|(n, _)| n.as_str())
        .collect();
    assert_eq!(params, ["Key", "Comparator"]);
    // A type parameter is no type of the repository.
    assert_eq!(node.facts.params, vec![TypeExpr::Unknown, named(&["int"])]);

    let unequal = symbol(&r, "operator!=");
    assert_eq!(unequal.kind, SymbolKind::Function);
    assert_eq!(unequal.qualified_name, "storage::operator!=");
}

#[test]
fn cpp_namespaces_and_linkage() {
    let r = cpp("namespace a {\n\
                 namespace {\n\
                 void hidden() {}\n\
                 class Local { void m(); };\n\
                 }\n\
                 static void also_hidden() {}\n\
                 void shown() {}\n\
                 namespace b::c { void deep() {} }\n\
                 }\n\
                 extern \"C\" { void c_api(int); }\n\
                 using namespace a;\n\
                 using a::shown;\n\
                 namespace short_name = a::b::c;\n");
    let hidden = symbol(&r, "hidden");
    assert_eq!(hidden.facts.module, ["a", ANONYMOUS_NAMESPACE]);
    assert_eq!(hidden.qualified_name, "a::hidden");
    assert!(!hidden.is_exported);
    assert!(!symbol(&r, "Local").is_exported);
    assert!(!symbol(&r, "m").is_exported);
    assert!(!symbol(&r, "also_hidden").is_exported);
    assert!(symbol(&r, "shown").is_exported);
    assert_eq!(symbol(&r, "deep").qualified_name, "a::b::c::deep");
    assert_eq!(symbol(&r, "deep").facts.module, ["a", "b", "c"]);
    assert!(has(symbol(&r, "c_api"), DECLARATION));
    assert!(symbol(&r, "c_api").facts.module.is_empty());

    let namespace = symbol(&r, "a");
    assert_eq!(namespace.kind, SymbolKind::Module);
    assert_eq!((namespace.line_start, namespace.line_end), (1, 9));

    let binding = |name: &str| {
        r.bindings
            .iter()
            .find(|b| b.name == name)
            .unwrap_or_else(|| panic!("no binding `{name}`: {:#?}", r.bindings))
    };
    assert_eq!(
        (binding("").kind, binding("").target.clone()),
        (BindingKind::Glob, vec!["a".to_string()])
    );
    assert_eq!(binding("shown").kind, BindingKind::Item);
    assert_eq!(binding("shown").target, ["a", "shown"]);
    assert_eq!(binding("short_name").kind, BindingKind::Module);
    assert_eq!(binding("short_name").target, ["a", "b", "c"]);
}

#[test]
fn cpp_fields_aliases_and_nested_types() {
    let r = cpp("template <typename Key, class Comparator>\n\
                 class SkipList {\n\
                 \x20public:\n\
                 \x20 class Iterator { public: bool Valid() const; };\n\
                 \x20private:\n\
                 \x20 struct Node;\n\
                 \x20 Node* const head_;\n\
                 \x20 Comparator const compare_;\n\
                 \x20 std::unique_ptr<Arena> arena_;\n\
                 \x20 std::vector<Node*> nodes_, *spare_;\n\
                 \x20 std::function<void(int)> hook_;\n\
                 \x20 typedef SkipList<const char*, KeyComparator> Table;\n\
                 \x20 using Map = std::map<int, Node*>;\n\
                 \x20 enum Kind { kA, kB };\n\
                 };\n");
    let list = symbol(&r, "SkipList");
    assert_eq!(
        list.facts
            .type_params
            .iter()
            .map(|(n, _)| n.as_str())
            .collect::<Vec<_>>(),
        ["Key", "Comparator"]
    );
    let iterator = symbol(&r, "Iterator");
    assert_eq!(iterator.qualified_name, "SkipList::Iterator");
    assert_eq!(
        symbol(&r, "Valid").qualified_name,
        "SkipList::Iterator::Valid"
    );
    assert!(symbols(&r, "Node").is_empty(), "declared, not defined");
    assert_eq!(symbol(&r, "Kind").kind, SymbolKind::Enum);

    let field = |name: &str| {
        r.fields
            .iter()
            .find(|f| f.name == name)
            .unwrap_or_else(|| panic!("no field {name}: {:#?}", r.fields))
    };
    assert_eq!(field("head_").owner, ["SkipList"]);
    assert_eq!(field("head_").ty, pointer(named(&["Node"])));
    assert_eq!(field("compare_").ty, TypeExpr::Unknown);
    assert_eq!(
        field("arena_").ty,
        TypeExpr::Named {
            path: vec!["std".into(), "unique_ptr".into()],
            args: vec![named(&["Arena"])]
        }
    );
    let nodes = TypeExpr::Named {
        path: vec!["std".into(), "vector".into()],
        args: vec![pointer(named(&["Node"]))],
    };
    assert_eq!(field("nodes_").ty, nodes);
    assert_eq!(field("spare_").ty, pointer(nodes));

    let table = symbol(&r, "Table");
    assert_eq!(table.kind, SymbolKind::TypeAlias);
    assert_eq!(table.qualified_name, "SkipList::Table");
    assert_eq!(
        table.facts.declared_type,
        Some(TypeExpr::Named {
            path: vec!["SkipList".into()],
            args: vec![pointer(named(&["char"])), named(&["KeyComparator"])]
        })
    );
    assert_eq!(symbol(&r, "Map").kind, SymbolKind::TypeAlias);
}

#[test]
fn cpp_macros_that_stand_in_for_attributes_do_not_hide_declarations() {
    // `class EXPORT Name` has two names where the language allows one, and
    // `name MACRO(args)` has a second declarator where none can follow.
    let r = cpp("class LEVELDB_EXPORT DB {\n\
                 \x20public:\n\
                 \x20 virtual Status Put(const Slice& key) = 0;\n\
                 \x20private:\n\
                 \x20 port::Mutex mutex_;\n\
                 \x20 MemTable* imm_ GUARDED_BY(mutex_);\n\
                 \x20 int count_ GUARDED_BY(mutex_) = 0;\n\
                 \x20 void Compact() EXCLUSIVE_LOCKS_REQUIRED(mutex_);\n\
                 \x20 void Wait(int n) EXCLUSIVE_LOCKS_REQUIRED(mutex_) { Sleep(n); }\n\
                 };\n\
                 class SCOPED_LOCKABLE MutexLock {\n\
                 \x20public:\n\
                 \x20 explicit MutexLock(port::Mutex* mu) EXCLUSIVE_LOCK_FUNCTION(mu) : mu_(mu) {}\n\
                 \x20 ~MutexLock() UNLOCK_FUNCTION() { mu_->Unlock(); }\n\
                 \x20private:\n\
                 \x20 port::Mutex* const mu_;\n\
                 };\n\
                 LEVELDB_EXPORT Status DestroyDB(const std::string& name);\n");
    assert_eq!(r.syntax_error_count, 0);
    let db = symbol(&r, "DB");
    assert_eq!(
        (db.kind, db.line_start, db.line_end),
        (SymbolKind::Class, 1, 10)
    );
    assert!(has(symbol(&r, "Put"), PURE_VIRTUAL));
    assert!(has(symbol(&r, "Compact"), DECLARATION));
    let wait = symbol(&r, "Wait");
    assert!(!has(wait, DECLARATION));
    assert_eq!(wait.qualified_name, "DB::Wait");
    assert_eq!(caller(&r, call(&r, "Sleep")), "DB::Wait");
    for (name, ty) in [
        ("imm_", pointer(named(&["MemTable"]))),
        ("count_", named(&["int"])),
    ] {
        let field = r.fields.iter().find(|f| f.name == name).expect(name);
        assert_eq!(field.ty, ty);
        assert_eq!(field.owner, ["DB"]);
    }
    assert!(symbols(&r, "GUARDED_BY").is_empty());
    assert!(symbols(&r, "EXCLUSIVE_LOCKS_REQUIRED").is_empty());

    assert_eq!(symbols(&r, "MutexLock").len(), 2);
    assert_eq!(caller(&r, call(&r, "Unlock")), "MutexLock::~MutexLock");
    let destroy = symbol(&r, "DestroyDB");
    assert!(has(destroy, DECLARATION));
    assert_eq!(destroy.facts.declared_type, Some(named(&["Status"])));
}

#[test]
fn cpp_forward_declaration_with_an_export_macro_declares_no_variable() {
    let r = cpp("class LEVELDB_EXPORT Env;\n\
                 struct LEVELDB_EXPORT Options;\n\
                 struct stat info;\n");
    let names: Vec<&str> = r.fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["info"]);
}

#[test]
fn cpp_function_written_through_a_macro_is_marked() {
    // `TEST(Suite, Name) { … }` has no return type and is no constructor:
    // a macro wrote the head of this definition, and what it belongs to
    // cannot be read.
    let r = cpp("TEST(Suite, Name) { Helper(); }\n\
                 TEST_F(Fixture, Other) { Reset(); }\n\
                 Widget::Widget() { Init(); }\n\
                 struct Gadget { Gadget() { Init(); } ~Gadget() {} operator bool() { return true; } };\n\
                 int plain() { return 0; }\n");
    assert!(has(symbol(&r, "TEST"), MACRO_DEFINED));
    assert!(has(symbol(&r, "TEST_F"), MACRO_DEFINED));
    assert_eq!(caller(&r, call(&r, "Reset")), "TEST_F");
    for name in ["Widget", "~Gadget", "operator bool", "plain"] {
        assert!(!has(symbol(&r, name), MACRO_DEFINED), "{name}");
    }
    assert!(symbols(&r, "Gadget").iter().all(|s| !has(s, MACRO_DEFINED)));
}

#[test]
fn cpp_member_type_of_a_template_keeps_the_template_arguments() {
    let r = cpp("void walk(std::vector<Node*>& nodes) {\n\
                 \x20 for (std::vector<Node*>::iterator i = nodes.begin(); i != nodes.end(); ++i)\n\
                 \x20   (*i)->Visit();\n\
                 }\n");
    let iterator = TypeExpr::Named {
        path: vec!["std".into(), "vector".into(), "iterator".into()],
        args: vec![pointer(named(&["Node"]))],
    };
    assert_eq!(
        receiver(call(&r, "Visit")),
        Some(TypeExpr::Deref(Box::new(TypeExpr::Deref(Box::new(
            iterator
        )))))
    );
}

// ---------------------------------------------------------------------------
// C++: calls
// ---------------------------------------------------------------------------

#[test]
fn cpp_call_forms() {
    let r = cpp("void Engine::Run(Foo* p, Bar& b) {\n\
                 \x20 Plain(1, 2);\n\
                 \x20 ns::Helper(1);\n\
                 \x20 ::Global();\n\
                 \x20 Env::Default()->Sleep();\n\
                 \x20 p->Start();\n\
                 \x20 b.Stop(3);\n\
                 \x20 this->Locked();\n\
                 \x20 Tmpl<int>(3);\n\
                 \x20 b.get<int>();\n\
                 \x20 p->~Foo();\n\
                 \x20 static_cast<Base*>(p)->Cast();\n\
                 \x20 (void)int(4.5);\n\
                 }\n");
    let plain = call(&r, "Plain");
    assert_eq!(
        (plain.form, plain.arg_count, plain.line),
        (CallForm::Free, Some(2), 2)
    );
    assert_eq!(caller(&r, plain), "Engine::Run");

    let helper = call(&r, "Helper");
    assert_eq!(
        (helper.form, helper.qualifier.as_deref(), helper.col),
        (CallForm::Path, Some("ns"), Some(6))
    );
    let global = call(&r, "Global");
    assert_eq!(
        (global.form, global.qualifier.as_deref()),
        (CallForm::Path, Some("::"))
    );
    let default = call(&r, "Default");
    assert_eq!(
        (default.form, default.qualifier.as_deref()),
        (CallForm::Path, Some("Env"))
    );

    let sleep = call(&r, "Sleep");
    assert_eq!(sleep.form, CallForm::Method);
    assert_eq!(
        receiver(sleep),
        Some(TypeExpr::Deref(Box::new(TypeExpr::Call {
            form: CallForm::Path,
            name: "Default".into(),
            qualifier: vec!["Env".into()],
            receiver: None,
        })))
    );

    let start = call(&r, "Start");
    assert_eq!(
        (start.form, start.receiver.as_deref()),
        (CallForm::Method, Some("p"))
    );
    assert_eq!(
        receiver(start),
        Some(TypeExpr::Deref(Box::new(pointer(named(&["Foo"])))))
    );
    assert_eq!(receiver(call(&r, "Stop")), Some(named(&["Bar"])));
    assert_eq!(
        receiver(call(&r, "Locked")),
        Some(TypeExpr::Deref(Box::new(pointer(named(&["Self"])))))
    );
    assert_eq!(call(&r, "Tmpl").form, CallForm::Free);
    assert_eq!(call(&r, "get").form, CallForm::Method);
    assert_eq!(
        (call(&r, "~Foo").form, call(&r, "~Foo").col),
        (CallForm::Method, Some(5))
    );
    // A cast is no call; what it yields has the type it names.
    assert_eq!(
        receiver(call(&r, "Cast")),
        Some(TypeExpr::Deref(Box::new(pointer(named(&["Base"])))))
    );
    assert!(r
        .calls
        .iter()
        .all(|c| c.callee_name != "static_cast" && c.callee_name != "int"));
}

#[test]
fn cpp_constructor_calls() {
    let r = cpp(
        "Widget::Widget(int n) : Base(n), count_(Compute(n)), Mixin<int>{n} {\n\
                 \x20 Foo* p = new Foo(1, 2);\n\
                 \x20 auto* q = new ns::Bar(3);\n\
                 \x20 Foo made = Foo(4);\n\
                 \x20 Slice key(GetKey(n));\n\
                 \x20 MutexLock l(&mutex_);\n\
                 \x20 int* raw = new int[8];\n\
                 \x20 q->Go();\n\
                 \x20 key.size();\n\
                 \x20 Handle** table = new Handle*[n];\n\
                 \x20 Handle* row = new Handle[n];\n\
                 }\n",
    );
    // A base or member initialiser is written like a constructor call; the
    // resolver decides which it is.
    let base = call(&r, "Base");
    assert_eq!(
        (base.form, base.arg_count, base.col),
        (CallForm::New, Some(1), Some(24))
    );
    assert_eq!(caller(&r, base), "Widget::Widget");
    assert_eq!(call(&r, "count_").form, CallForm::New);
    assert_eq!(caller(&r, call(&r, "Compute")), "Widget::Widget");

    let foos: Vec<&ParsedCall> = r.calls.iter().filter(|c| c.callee_name == "Foo").collect();
    assert_eq!(foos.len(), 2);
    assert_eq!(
        (foos[0].form, foos[0].line, foos[0].col, foos[0].arg_count),
        (CallForm::New, 2, Some(15), Some(2))
    );
    assert_eq!((foos[1].form, foos[1].line), (CallForm::Free, 4));

    let bar = call(&r, "Bar");
    assert_eq!(
        (bar.form, bar.qualifier.as_deref(), bar.col),
        (CallForm::New, Some("ns"), Some(20))
    );
    assert_eq!(
        receiver(call(&r, "Go")),
        Some(TypeExpr::Deref(Box::new(pointer(named(&["ns", "Bar"])))))
    );

    // `Slice key(GetKey(n));` declares a variable; its argument is a call.
    let get_key = call(&r, "GetKey");
    assert_eq!(
        (get_key.form, get_key.line, get_key.arg_count),
        (CallForm::Free, 5, Some(1))
    );
    assert_eq!(receiver(call(&r, "size")), Some(named(&["Slice"])));
    // An array of pointers, or of objects, is not written as a call of
    // the class either.
    assert!(r.calls.iter().all(|c| c.callee_name != "Handle"));
    // A declaration with arguments is not written as a call of the class.
    assert!(r.calls.iter().all(|c| !matches!(
        c.callee_name.as_str(),
        "Slice" | "MutexLock" | "int" | "key" | "l"
    )));
}

#[test]
fn cpp_receivers_from_declarations() {
    let r = cpp(
        "Status Reader::Read(const Options& options, std::vector<File*>* files) {\n\
                 \x20 Status s;\n\
                 \x20 s.ok();\n\
                 \x20 options.env->Now();\n\
                 \x20 auto it = table_.NewIterator();\n\
                 \x20 it->Seek();\n\
                 \x20 std::unique_ptr<Block> block = std::make_unique<Block>(1);\n\
                 \x20 block->Size();\n\
                 \x20 for (File* f : *files) f->Close();\n\
                 \x20 for (auto& kv : map_) kv.second->Unref();\n\
                 \x20 (*files)[0]->Sync();\n\
                 \x20 if (Cache* c = cache()) c->Prune();\n\
                 \x20 try { Step(); } catch (const Error& e) { e.what(); }\n\
                 \x20 rep_->options.comparator->Compare(1, 2);\n\
                 \x20 return s;\n\
                 }\n",
    );
    let deref = |t: TypeExpr| TypeExpr::Deref(Box::new(t));
    let item = |name: &str| TypeExpr::Item {
        path: vec![name.to_string()],
    };
    let field = |base: TypeExpr, name: &str| TypeExpr::Field {
        base: Box::new(base),
        name: name.to_string(),
    };

    assert_eq!(receiver(call(&r, "ok")), Some(named(&["Status"])));
    assert_eq!(
        receiver(call(&r, "Now")),
        Some(deref(field(named(&["Options"]), "env")))
    );
    // `auto` takes the type of its initialiser.
    let iterator = TypeExpr::Call {
        form: CallForm::Method,
        name: "NewIterator".into(),
        qualifier: Vec::new(),
        receiver: Some(Box::new(item("table_"))),
    };
    assert_eq!(receiver(call(&r, "Seek")), Some(deref(iterator)));
    let block = TypeExpr::Named {
        path: vec!["std".into(), "unique_ptr".into()],
        args: vec![named(&["Block"])],
    };
    assert_eq!(receiver(call(&r, "Size")), Some(deref(block)));
    assert_eq!(
        receiver(call(&r, "Close")),
        Some(deref(pointer(named(&["File"]))))
    );
    assert_eq!(
        receiver(call(&r, "Unref")),
        Some(deref(field(
            // What a range-based `for` binds: `*map_.begin()`.
            deref(TypeExpr::Call {
                form: CallForm::Method,
                name: "begin".into(),
                qualifier: Vec::new(),
                receiver: Some(Box::new(item("map_"))),
            }),
            "second"
        )))
    );
    let files = pointer(TypeExpr::Named {
        path: vec!["std".into(), "vector".into()],
        args: vec![pointer(named(&["File"]))],
    });
    assert_eq!(
        receiver(call(&r, "Sync")),
        Some(deref(TypeExpr::Inner(Box::new(deref(files)))))
    );
    assert_eq!(
        receiver(call(&r, "Prune")),
        Some(deref(pointer(named(&["Cache"]))))
    );
    assert_eq!(receiver(call(&r, "what")), Some(named(&["Error"])));
    assert_eq!(
        receiver(call(&r, "Compare")),
        Some(deref(field(
            field(deref(item("rep_")), "options"),
            "comparator"
        )))
    );
    assert_eq!(caller(&r, call(&r, "Step")), "Reader::Read");
}

#[test]
fn cpp_lambdas_and_local_callables() {
    let r = cpp("void Pool::Run(std::function<void()> job) {\n\
                 \x20 auto wrap = [&](int a) { return Helper(a); };\n\
                 \x20 wrap(1);\n\
                 \x20 job();\n\
                 \x20 Other();\n\
                 }\n");
    // A lambda is not a definition: its calls are the enclosing function's.
    assert_eq!(caller(&r, call(&r, "Helper")), "Pool::Run");
    assert_eq!(receiver(call(&r, "wrap")), Some(callable()));
    assert!(receiver(call(&r, "job")).is_some());
    assert_eq!(receiver(call(&r, "Other")), None);
}

#[test]
fn cpp_calls_at_class_and_file_level() {
    let r = cpp("static const int kLimit = Compute(3);\n\
                 class Holder {\n\
                 \x20 int size_ = Measure();\n\
                 \x20 friend bool operator<(const Holder& a, const Holder& b) { return Less(a, b); }\n\
                 };\n");
    assert_eq!(caller(&r, call(&r, "Compute")), "<module>");
    assert_eq!(caller(&r, call(&r, "Measure")), "Holder");
    // A friend defined in the class is a function of the namespace.
    let less = symbol(&r, "operator<");
    assert_eq!(less.kind, SymbolKind::Function);
    assert_eq!(less.parent_index, None);
    assert_eq!(caller(&r, call(&r, "Less")), "operator<");
}

#[test]
fn cpp_argument_types_are_recorded_where_they_can_be_read() {
    let r = cpp("void Use(const Slice& key, Table* t) {\n\
                 \x20 Compare(key, t, 1, \"s\", key.size() + 1, &key, 'c', true);\n\
                 \x20 Plain(1 + 2);\n\
                 \x20 t->Seek(key);\n\
                 \x20 t->Next();\n\
                 \x20 new Node(key);\n\
                 }\n");
    let compare = call(&r, "Compare");
    assert_eq!(receiver(compare), None);
    assert_eq!(
        argument_types(compare),
        [
            named(&["Slice"]),
            pointer(named(&["Table"])),
            named(&["int"]),
            pointer(named(&["char"])),
            TypeExpr::Unknown,
            pointer(named(&["Slice"])),
            named(&["char"]),
            named(&["bool"]),
        ]
    );
    assert_eq!(compare.arg_count, Some(8));
    // Nothing can be read: nothing is stored.
    assert_eq!(call(&r, "Plain").receiver_type, None);
    let seek = call(&r, "Seek");
    assert_eq!(
        receiver(seek),
        Some(TypeExpr::Deref(Box::new(pointer(named(&["Table"])))))
    );
    assert_eq!(argument_types(seek), [named(&["Slice"])]);
    // A receiver alone is stored as it is.
    assert_eq!(
        call(&r, "Next").receiver_type,
        Some(TypeExpr::Deref(Box::new(pointer(named(&["Table"])))))
    );
    assert_eq!(argument_types(call(&r, "Node")), [named(&["Slice"])]);
}

#[test]
fn cpp_calls_are_read_wherever_an_expression_stands() {
    let r = cpp("enum Limits { kSmall = Small(), kLarge = 4 };\n\
         static Registry registry(Create(kSmall));\n\
         void Fill() {\n\
         \x20 char buffer[Size()];\n\
         \x20 int grid[2][Width(1)];\n\
         }\n\
         struct Holder { int slots[Count()]; };\n\
         auto Make(int n) -> Widget* { return 0; }\n");
    assert_eq!(caller(&r, call(&r, "Small")), "<module>");
    // `Registry registry(Create(kSmall));` at file level: an object with
    // a constructor argument.
    assert_eq!(caller(&r, call(&r, "Create")), "<module>");
    assert_eq!(call(&r, "Create").arg_count, Some(1));
    assert_eq!(caller(&r, call(&r, "Size")), "Fill");
    assert_eq!(caller(&r, call(&r, "Width")), "Fill");
    assert_eq!(caller(&r, call(&r, "Count")), "Holder");
    // A trailing return type is the return type.
    assert_eq!(
        symbol(&r, "Make").facts.declared_type,
        Some(pointer(named(&["Widget"])))
    );
}

#[test]
fn cpp_local_prototype_is_not_a_variable() {
    // `int helper(int);` cannot construct an `int`, and `Status later();`
    // is a declaration by the language's own rule. `Slice key(name);`
    // constructs a `Slice`.
    let r = cpp("void Run(const char* name) {\n\
         \x20 int helper(int);\n\
         \x20 Status later();\n\
         \x20 Slice key(name);\n\
         \x20 helper(1);\n\
         \x20 later();\n\
         \x20 key.size();\n\
         }\n");
    assert_eq!(receiver(call(&r, "helper")), None);
    assert_eq!(receiver(call(&r, "later")), None);
    assert_eq!(receiver(call(&r, "size")), Some(named(&["Slice"])));
}

#[test]
fn c_names_passed_to_a_macro_at_file_level_are_recorded() {
    let r = c("DEFINE_METHOD(md, sha256_method) { fill(); }\n\
               DEFINE_GETTER(md5_method);\n\
               DEFINE_HOOK(hook, 1);\n\
               static int seed = start(origin);\n\
               int use(int inner) { return call(inner); }\n");
    let passed: Vec<(&str, &str)> = r
        .bindings
        .iter()
        .filter(|b| b.target.first().map(String::as_str) == Some(MACRO_ARGUMENT))
        .map(|b| (b.name.as_str(), b.target[1].as_str()))
        .collect();
    assert!(
        passed.contains(&("sha256_method", "DEFINE_METHOD")),
        "{passed:?}"
    );
    assert!(
        passed.contains(&("md5_method", "DEFINE_GETTER")),
        "{passed:?}"
    );
    assert!(passed.contains(&("hook", "DEFINE_HOOK")), "{passed:?}");
    // An initialiser and a call inside a function are calls, not macros.
    assert!(
        !passed.iter().any(|(name, _)| *name == "origin"),
        "{passed:?}"
    );
    assert!(
        !passed.iter().any(|(name, _)| *name == "inner"),
        "{passed:?}"
    );
}

#[test]
fn c_names_passed_to_macros_written_without_a_semicolon_are_recorded() {
    let r = c("IMPLEMENT_FUNCTIONS(ITEM)\n\n\
               IMPLEMENT_FUNCTIONS_const(OTHER)\n\
               int user(void) { return 1; }\n\
               DEFINE_STACK_OF(ENTRY)\n\
               DECLARE_TABLE(TABLE) = { 1, 2 } END_TABLE(TABLE)\n\
               IMPLEMENT_FUNCTIONS(LAST)\n");
    let passed: Vec<(&str, &str)> = r
        .bindings
        .iter()
        .filter(|b| b.target.first().map(String::as_str) == Some(MACRO_ARGUMENT))
        .map(|b| (b.name.as_str(), b.target[1].as_str()))
        .collect();
    for name in ["ITEM", "OTHER", "ENTRY", "TABLE", "LAST"] {
        assert!(passed.iter().any(|(n, _)| *n == name), "{name}: {passed:?}");
    }
    assert!(symbols(&r, "user").len() == 1, "{:?}", r.symbols);
}

#[test]
fn cpp_declaration_in_a_condition_has_its_calls() {
    let r = cpp("struct Edge {};\n\
                 struct Node { Edge* in_link(); };\n\
                 int Count();\n\
                 void f(Node* v) {\n\
                 \x20 if (Edge* e = v->in_link()) { use(e); }\n\
                 \x20 switch (int n = Count()) { case 0: break; }\n\
                 \x20 while (Edge* w = v->in_link()) { use(w); }\n\
                 \x20 if (auto made = v->in_link()) { made->touch(); }\n\
                 }\n");
    let lines = |name: &str| -> Vec<u32> {
        r.calls
            .iter()
            .filter(|c| c.callee_name.rsplit(['.', '>']).next() == Some(name))
            .map(|c| c.line)
            .collect()
    };
    assert_eq!(lines("in_link"), [5, 7, 8]);
    assert_eq!(lines("Count"), [6]);
    // The name declared in the condition has the type of its value.
    let touch = call(&r, "touch");
    assert!(receiver(touch).is_some(), "{touch:?}");
}

#[test]
fn cpp_macro_between_type_and_name_in_a_declaration() {
    // The C++ grammar reads `void INTERNAL name(…)` as `INTERNAL::name`
    // with the `::` missing.
    let r = cpp("void INTERNAL tr_init(state *s);\n\
                 int INTERNAL tr_tally(state *s, unsigned dist);\n\
                 namespace store {\n\
                 class EXPORT Policy {};\n\
                 EXPORT const Policy* NewPolicy(int bits);\n\
                 }\n\
                 EXPORT comparator_t* comparator_create(\n\
                 \x20   void* state, void (*destructor)(void*),\n\
                 \x20   const char* (*name)(void*));\n");
    for (name, qualified, specifier) in [
        ("tr_init", "tr_init", "specifier:INTERNAL"),
        ("tr_tally", "tr_tally", "specifier:INTERNAL"),
        ("NewPolicy", "store::NewPolicy", "specifier:EXPORT"),
        ("comparator_create", "comparator_create", "specifier:EXPORT"),
    ] {
        let s = symbol(&r, name);
        assert_eq!(s.kind, SymbolKind::Function, "{name}");
        assert_eq!(s.qualified_name, qualified);
        assert!(has(s, DECLARATION), "{name}: {:?}", s.decorators);
        assert!(has(s, specifier), "{name}: {:?}", s.decorators);
    }
    assert_eq!(r.syntax_error_count, 0);
}

#[test]
fn c_parenthesized_names_after_a_typedef_are_declarations() {
    // `Number (version) (State *L);` reads as a call of a call: outside a
    // function it can only be a declaration.
    let r = c("typedef struct S State;\n\
               typedef double Number;\n\
               typedef int (*Alloc)(int);\n\
               API void (close) (State *L);\n\
               API State *(newthread) (State *L);\n\
               API Alloc (getallocf) (State *L, void **ud);\n\
               API Number (version) (State *L);\n\
               Number (plain) (State *L);\n\
               State *(pointer) (State *L);\n");
    for (name, line) in [
        ("close", 4),
        ("newthread", 5),
        ("getallocf", 6),
        ("version", 7),
        ("plain", 8),
        ("pointer", 9),
    ] {
        let s = symbol(&r, name);
        assert_eq!(
            (s.kind, s.line_start),
            (SymbolKind::Function, line),
            "{name}"
        );
        assert!(has(s, DECLARATION), "{name}: {:?}", s.decorators);
    }
    assert!(r.calls.is_empty(), "{:?}", r.calls);
    assert_eq!(r.syntax_error_count, 0);

    // Inside an include guard the grammar reads `(void)` as an argument.
    let r = c("#ifndef lib_h\n\
               #define lib_h\n\
               typedef struct S State;\n\
               API int (ref) (State *L, int t);\n\
               API State *(newstate) (void);\n\
               #endif\n");
    assert!(has(symbol(&r, "newstate"), DECLARATION));
    assert!(r.calls.is_empty(), "{:?}", r.calls);
}

#[test]
fn c_conditional_branches_and_alternative_includes_are_recorded() {
    let r = c("#ifndef GUARD_H\n\
               #define GUARD_H\n\
               #ifdef SOLO\n\
               static int open_file(void) { return 1; }\n\
               #else\n\
               int other(void);\n\
               #endif\n\
               #if defined(_WIN32) || defined (_AIX)\n\
               #include \"getopt.h\"\n\
               #else\n\
               #include <getopt.h>\n\
               #endif\n\
               #include \"always.h\"\n\
               #endif\n");
    let marked = |marker: &str| -> Vec<(String, Vec<String>)> {
        r.bindings
            .iter()
            .filter(|b| b.target.first().map(String::as_str) == Some(marker))
            .map(|b| (b.name.clone(), b.target[1..].to_vec()))
            .collect()
    };
    // The include guard is no condition; an `#else` holds where the test
    // before it does not.
    let branches = marked(CONDITIONAL);
    let of = |lines: &str| -> Vec<String> {
        let found = branches.iter().find(|(name, _)| name == lines);
        found
            .map(|(_, atoms)| atoms.clone())
            .unwrap_or_else(|| panic!("{lines}: {branches:?}"))
    };
    assert_eq!(of("3-5"), ["defined(SOLO)"]);
    assert_eq!(of("5-7"), ["!defined(SOLO)"]);
    assert_eq!(of("8-10"), ["defined(_WIN32)||defined(_AIX)"]);
    assert_eq!(of("10-12"), ["!(defined(_WIN32)||defined(_AIX))"]);
    assert_eq!(branches.len(), 4, "{branches:?}");
    assert_eq!(
        marked(ALTERNATIVE),
        [
            (
                "\"getopt.h\"".to_string(),
                vec![
                    "<getopt.h>".to_string(),
                    String::new(),
                    "defined(_WIN32)||defined(_AIX)".to_string()
                ]
            ),
            (
                "<getopt.h>".to_string(),
                vec![
                    "\"getopt.h\"".to_string(),
                    String::new(),
                    "!(defined(_WIN32)||defined(_AIX))".to_string()
                ]
            ),
        ]
    );
}

#[test]
fn c_macro_around_the_return_type_and_macro_after_the_parameters() {
    // `EXTERN(int)` stands where the type does; what type it gives is not
    // read. `FORMAT(2, 3)` after the parameters is an annotation.
    let r = c("BEGIN_DECL\n\
               EXTERN(void) error_clear(void);\n\
               END_DECL\n\
               EXTERN(void) error_set(int error_class, const char *fmt, ...)\n\
               \tFORMAT(2, 3);\n\
               EXTERN(int) commit_lookup(\n\
               \tcommit **out, repository *repo);\n\
               int str_printf(str *s, const char *format, ...) FORMAT(2, 3);\n\
               INLINE(int) after_callback(int code, const char *action)\n\
               {\n\
               \treturn check(code);\n\
               }\n\
               static STACK_OF(entry) *entries_of(table *t) NONNULL(1);\n\
               static INLINE int16_t reduce(int16_t a)\n\
               contract(ensures(result > -HALF && result < HALF))\n\
               {\n\
               \treturn a;\n\
               }\n");
    for (name, line) in [
        ("error_clear", 2),
        ("error_set", 4),
        ("commit_lookup", 6),
        ("str_printf", 8),
        ("entries_of", 13),
    ] {
        let s = symbol(&r, name);
        assert_eq!(
            (s.kind, s.line_start),
            (SymbolKind::Function, line),
            "{name}"
        );
        assert!(has(s, DECLARATION), "{name}: {:?}", s.decorators);
    }
    let defined = symbol(&r, "after_callback");
    assert_eq!((defined.line_start, defined.line_end), (9, 12));
    assert!(!has(defined, DECLARATION) && !has(defined, MACRO_DEFINED));
    assert_eq!(caller(&r, call(&r, "check")), "after_callback");
    // `(int16_t a)` is a parameter list, not a type a macro is given.
    let reduce = symbol(&r, "reduce");
    assert!(!has(reduce, DECLARATION), "{:?}", reduce.decorators);
    assert_eq!(reduce.line_start, 14);
}
