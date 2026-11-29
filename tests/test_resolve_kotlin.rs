//! Kotlin call resolution: every linked edge must rest on evidence.
//!
//! Each test indexes a few Kotlin files written to a temp dir and checks
//! which definition each call site was linked to, or that it was left
//! unlinked with an honest label.

mod common;

use common::{assert_target, assert_unlinked, call, index};

// ---------------------------------------------------------------------------
// Names
// ---------------------------------------------------------------------------

#[test]
fn a_function_of_the_same_file_or_package_needs_no_import() {
    let calls = index(&[
        (
            "src/app/Main.kt",
            "package app\n\
             fun helper() {}\n\
             fun run() {\n\
             \x20 helper()\n\
             \x20 shared()\n\
             }\n",
        ),
        ("src/app/Shared.kt", "package app\nfun shared() {}\n"),
    ]);
    assert_target(
        &calls,
        "src/app/Main.kt",
        4,
        "helper",
        "src/app/Main.kt:helper",
    );
    assert_eq!(
        call(&calls, "src/app/Main.kt", 4, "helper").resolution,
        "same_file"
    );
    assert_target(
        &calls,
        "src/app/Main.kt",
        5,
        "shared",
        "src/app/Shared.kt:shared",
    );
    assert_eq!(
        call(&calls, "src/app/Main.kt", 5, "shared").resolution,
        "scope"
    );
}

#[test]
fn another_package_is_reached_only_through_an_import() {
    let lib = (
        "src/lib/Lib.kt",
        "package lib\nfun plain() {}\nfun renamed() {}\nfun starred() {}\n",
    );
    let other = (
        "src/other/Other.kt",
        "package other\nfun starred() {}\nfun hidden() {}\n",
    );
    let calls = index(&[
        lib,
        other,
        (
            "src/app/Main.kt",
            "package app\n\
             import lib.plain\n\
             import lib.renamed as alias\n\
             import other.*\n\
             fun run() {\n\
             \x20 plain()\n\
             \x20 alias()\n\
             \x20 starred()\n\
             \x20 renamed()\n\
             }\n",
        ),
    ]);
    assert_target(
        &calls,
        "src/app/Main.kt",
        6,
        "plain",
        "src/lib/Lib.kt:plain",
    );
    assert_eq!(
        call(&calls, "src/app/Main.kt", 6, "plain").resolution,
        "import_guided"
    );
    assert_target(
        &calls,
        "src/app/Main.kt",
        7,
        "alias",
        "src/lib/Lib.kt:renamed",
    );
    // The star import names package `other`, not `lib`.
    assert_target(
        &calls,
        "src/app/Main.kt",
        8,
        "starred",
        "src/other/Other.kt:starred",
    );
    // `renamed` is imported under another name only.
    assert_unlinked(&calls, "src/app/Main.kt", 9, "renamed", "unknown");
}

#[test]
fn a_private_function_is_visible_in_its_file_only() {
    let calls = index(&[
        (
            "src/app/A.kt",
            "package app\nprivate fun secret() {}\nfun a() { secret() }\n",
        ),
        ("src/app/B.kt", "package app\nfun b() { secret() }\n"),
    ]);
    assert_target(&calls, "src/app/A.kt", 3, "secret", "src/app/A.kt:secret");
    assert_unlinked(&calls, "src/app/B.kt", 2, "secret", "unknown");
}

#[test]
fn two_definitions_in_one_package_are_ambiguous_not_guessed() {
    // The same package and name in two source sets: nothing in the call
    // says which one is meant.
    let calls = index(&[
        ("a/src/app/Util.kt", "package app\nfun helper() {}\n"),
        ("b/src/app/Util.kt", "package app\nfun helper() {}\n"),
        ("c/src/app/Main.kt", "package app\nfun run() { helper() }\n"),
    ]);
    assert_unlinked(&calls, "c/src/app/Main.kt", 2, "helper", "ambiguous");
}

#[test]
fn a_bare_name_inside_a_class_is_a_member_before_it_is_anything_else() {
    let calls = index(&[(
        "src/A.kt",
        "package app\n\
         fun peek(): Int = 0\n\
         fun free(): Int = 1\n\
         open class Base {\n\
         \x20 fun inherited() {}\n\
         }\n\
         class Reader : Base() {\n\
         \x20 fun peek(): Int = 2\n\
         \x20 fun run() {\n\
         \x20   peek()\n\
         \x20   inherited()\n\
         \x20   free()\n\
         \x20 }\n\
         }\n",
    )]);
    assert_target(&calls, "src/A.kt", 10, "peek", "src/A.kt:Reader.peek");
    assert_target(
        &calls,
        "src/A.kt",
        11,
        "inherited",
        "src/A.kt:Base.inherited",
    );
    assert_target(&calls, "src/A.kt", 12, "free", "src/A.kt:free");
}

#[test]
fn a_member_that_cannot_take_the_arguments_gives_way_to_the_next_scope() {
    let calls = index(&[(
        "src/A.kt",
        "package app\n\
         fun require(condition: Boolean) {}\n\
         class Reader {\n\
         \x20 fun require(kind: String, expected: String) {}\n\
         \x20 fun run(ok: Boolean) {\n\
         \x20   require(ok)\n\
         \x20   require(\"a\", \"b\")\n\
         \x20 }\n\
         }\n",
    )]);
    assert_target(&calls, "src/A.kt", 6, "require", "src/A.kt:require");
    assert_target(&calls, "src/A.kt", 7, "require", "src/A.kt:Reader.require");
}

#[test]
fn companion_and_object_members() {
    let calls = index(&[(
        "src/A.kt",
        "package app\n\
         class Reader {\n\
         \x20 fun run() {\n\
         \x20   create()\n\
         \x20   Reader.create()\n\
         \x20   Registry.lookup()\n\
         \x20   Reader.Options.of()\n\
         \x20 }\n\
         \x20 companion object {\n\
         \x20   fun create(): Reader = Reader()\n\
         \x20 }\n\
         \x20 class Options {\n\
         \x20   companion object { fun of(): Options = Options() }\n\
         \x20 }\n\
         }\n\
         object Registry {\n\
         \x20 fun lookup() {}\n\
         }\n",
    )]);
    assert_target(
        &calls,
        "src/A.kt",
        4,
        "create",
        "src/A.kt:Reader.Companion.create",
    );
    assert_target(
        &calls,
        "src/A.kt",
        5,
        "Reader.create",
        "src/A.kt:Reader.Companion.create",
    );
    assert_eq!(
        call(&calls, "src/A.kt", 5, "Reader.create").resolution,
        "qualified"
    );
    assert_target(
        &calls,
        "src/A.kt",
        6,
        "Registry.lookup",
        "src/A.kt:Registry.lookup",
    );
    assert_target(
        &calls,
        "src/A.kt",
        7,
        "Reader.Options.of",
        "src/A.kt:Reader.Options.Companion.of",
    );
}

#[test]
fn a_nested_class_does_not_see_the_instance_of_the_outer_one() {
    let calls = index(&[(
        "src/A.kt",
        "package app\n\
         class Outer {\n\
         \x20 fun step() {}\n\
         \x20 class Nested {\n\
         \x20   fun run() { step() }\n\
         \x20 }\n\
         \x20 inner class Inner {\n\
         \x20   fun run() { step() }\n\
         \x20 }\n\
         \x20 fun make() = object : Runnable {\n\
         \x20   override fun run() { step() }\n\
         \x20 }\n\
         }\n",
    )]);
    // `Nested` has no `Outer` to call `step` on.
    assert_unlinked(&calls, "src/A.kt", 5, "step", "unknown");
    assert_target(&calls, "src/A.kt", 8, "step", "src/A.kt:Outer.step");
    assert_target(&calls, "src/A.kt", 11, "step", "src/A.kt:Outer.step");
}

#[test]
fn a_constructor_call_is_linked_to_its_class() {
    let calls = index(&[
        (
            "src/app/Main.kt",
            "package app\n\
             import lib.Widget\n\
             import lib.Gadget as Tool\n\
             class Outer {\n\
             \x20 class Node\n\
             \x20 fun run() {\n\
             \x20   Widget(1)\n\
             \x20   Tool()\n\
             \x20   Node()\n\
             \x20   Outer.Node()\n\
             \x20   StringBuilder()\n\
             \x20 }\n\
             }\n",
        ),
        (
            "src/lib/Lib.kt",
            "package lib\n\
             class Widget(val size: Int) {\n\
             \x20 constructor() : this(0)\n\
             }\n\
             class Gadget\n",
        ),
    ]);
    assert_target(
        &calls,
        "src/app/Main.kt",
        7,
        "Widget",
        "src/lib/Lib.kt:Widget",
    );
    assert_target(
        &calls,
        "src/app/Main.kt",
        8,
        "Tool",
        "src/lib/Lib.kt:Gadget",
    );
    assert_target(
        &calls,
        "src/app/Main.kt",
        9,
        "Node",
        "src/app/Main.kt:Outer.Node",
    );
    assert_target(
        &calls,
        "src/app/Main.kt",
        10,
        "Outer.Node",
        "src/app/Main.kt:Outer.Node",
    );
    assert_unlinked(&calls, "src/app/Main.kt", 11, "StringBuilder", "external");
}

#[test]
fn a_function_declared_in_a_body_is_linked_and_owns_its_calls() {
    let calls = index(&[(
        "src/A.kt",
        "package app\n\
         fun helper() {}\n\
         fun run() {\n\
         \x20 fun local(n: Int) { helper() }\n\
         \x20 local(1)\n\
         }\n",
    )]);
    assert_target(&calls, "src/A.kt", 5, "local", "src/A.kt:run.local");
    assert_eq!(call(&calls, "src/A.kt", 4, "helper").caller, "run.local");
}

// ---------------------------------------------------------------------------
// Receivers
// ---------------------------------------------------------------------------

#[test]
fn receiver_type_from_parameters_properties_and_locals() {
    let calls = index(&[(
        "src/A.kt",
        "package app\n\
         class Db { fun query(): Row = Row() }\n\
         class Row { fun id(): Int = 1 }\n\
         class App(private val db: Db, extra: Db) {\n\
         \x20 val field: Db = Db()\n\
         \x20 val inferred = Db()\n\
         \x20 fun run(p: Db) {\n\
         \x20   val declared: Db = make()\n\
         \x20   val built = Db()\n\
         \x20   p.query()\n\
         \x20   db.query()\n\
         \x20   field.query()\n\
         \x20   inferred.query()\n\
         \x20   declared.query()\n\
         \x20   built.query()\n\
         \x20   this.db.query()\n\
         \x20   opaque.query()\n\
         \x20 }\n\
         }\n",
    )]);
    for (line, name) in [
        (10, "p.query"),
        (11, "db.query"),
        (12, "field.query"),
        (13, "inferred.query"),
        (14, "declared.query"),
        (15, "built.query"),
        (16, "this.db.query"),
    ] {
        assert_target(&calls, "src/A.kt", line, name, "src/A.kt:Db.query");
        assert_eq!(
            call(&calls, "src/A.kt", line, name).resolution,
            "receiver_type"
        );
    }
    // Nothing says what `opaque` is.
    assert_unlinked(&calls, "src/A.kt", 17, "opaque.query", "unknown");
}

#[test]
fn chained_calls_follow_return_types() {
    let calls = index(&[(
        "src/A.kt",
        "package app\n\
         class Db { fun query(): Row = Row(); val last: Row get() = Row() }\n\
         class Row { fun id(): Int = 1; fun next(): Row? = null }\n\
         fun connect(): Db = Db()\n\
         fun implied() = Db()\n\
         fun run() {\n\
         \x20 connect().query().id()\n\
         \x20 implied().query()\n\
         \x20 connect().last.id()\n\
         \x20 connect().query().next()?.id()\n\
         \x20 connect().query().next()!!.id()\n\
         }\n",
    )]);
    assert_target(
        &calls,
        "src/A.kt",
        7,
        "connect().query",
        "src/A.kt:Db.query",
    );
    assert_target(
        &calls,
        "src/A.kt",
        7,
        "connect().query().id",
        "src/A.kt:Row.id",
    );
    assert_target(
        &calls,
        "src/A.kt",
        8,
        "implied().query",
        "src/A.kt:Db.query",
    );
    assert_target(
        &calls,
        "src/A.kt",
        9,
        "connect().last.id",
        "src/A.kt:Row.id",
    );
    assert_target(
        &calls,
        "src/A.kt",
        10,
        "connect().query().next()?.id",
        "src/A.kt:Row.id",
    );
    assert_target(
        &calls,
        "src/A.kt",
        11,
        "connect().query().next()!!.id",
        "src/A.kt:Row.id",
    );
}

#[test]
fn this_and_super_name_the_class_and_its_parent() {
    let calls = index(&[(
        "src/A.kt",
        "package app\n\
         open class Base { open fun close() {} }\n\
         class Reader : Base() {\n\
         \x20 override fun close() {\n\
         \x20   super.close()\n\
         \x20   this.flush()\n\
         \x20 }\n\
         \x20 fun flush() {}\n\
         }\n",
    )]);
    assert_target(&calls, "src/A.kt", 5, "super.close", "src/A.kt:Base.close");
    assert_target(&calls, "src/A.kt", 6, "this.flush", "src/A.kt:Reader.flush");
}

#[test]
fn an_inherited_method_is_found_on_the_static_type() {
    let calls = index(&[
        (
            "src/app/Base.kt",
            "package app\n\
             interface Source { fun read(): Int }\n\
             abstract class Adapter : Source {\n\
             \x20 fun lenient(): Adapter = this\n\
             \x20 abstract fun write(v: Int)\n\
             }\n",
        ),
        (
            "src/app/Impl.kt",
            "package app\n\
             class Plain : Adapter() {\n\
             \x20 override fun read(): Int = 1\n\
             \x20 override fun write(v: Int) {}\n\
             }\n\
             fun run(a: Adapter, p: Plain) {\n\
             \x20 a.read()\n\
             \x20 a.write(1)\n\
             \x20 p.read()\n\
             \x20 p.lenient()\n\
             }\n",
        ),
    ]);
    // On the abstract type the call is of the method declared there.
    assert_target(
        &calls,
        "src/app/Impl.kt",
        7,
        "a.read",
        "src/app/Base.kt:Source.read",
    );
    assert_target(
        &calls,
        "src/app/Impl.kt",
        8,
        "a.write",
        "src/app/Base.kt:Adapter.write",
    );
    // On the subclass it is the override, or what it inherits.
    assert_target(
        &calls,
        "src/app/Impl.kt",
        9,
        "p.read",
        "src/app/Impl.kt:Plain.read",
    );
    assert_target(
        &calls,
        "src/app/Impl.kt",
        10,
        "p.lenient",
        "src/app/Base.kt:Adapter.lenient",
    );
}

#[test]
fn is_checks_give_the_receiver_its_narrowed_type() {
    let calls = index(&[(
        "src/A.kt",
        "package app\n\
         open class Shape { fun area(): Int = 0 }\n\
         class Circle : Shape() { fun radius(): Int = 1 }\n\
         class Square : Shape() { fun side(): Int = 1 }\n\
         fun run(s: Shape, t: Shape) {\n\
         \x20 if (s is Circle) s.radius()\n\
         \x20 when (s) {\n\
         \x20   is Square -> s.side()\n\
         \x20   else -> s.area()\n\
         \x20 }\n\
         \x20 if (t !is Circle) return\n\
         \x20 t.radius()\n\
         \x20 t.area()\n\
         }\n",
    )]);
    assert_target(&calls, "src/A.kt", 6, "s.radius", "src/A.kt:Circle.radius");
    assert_target(&calls, "src/A.kt", 8, "s.side", "src/A.kt:Square.side");
    assert_target(&calls, "src/A.kt", 9, "s.area", "src/A.kt:Shape.area");
    assert_target(&calls, "src/A.kt", 12, "t.radius", "src/A.kt:Circle.radius");
    // The declared type's own members stay reachable.
    assert_target(&calls, "src/A.kt", 13, "t.area", "src/A.kt:Shape.area");
}

#[test]
fn an_is_check_on_this_narrows_bare_names_too() {
    let calls = index(&[(
        "src/A.kt",
        "package app\n\
         sealed class Node { fun common() {} }\n\
         class Leaf : Node() { fun leafOnly() {} }\n\
         class Branch : Node() { fun branchOnly() {} }\n\
         fun helper() {}\n\
         fun Node.visit() {\n\
         \x20 leafOnly()\n\
         \x20 when (this) {\n\
         \x20   is Leaf -> { leafOnly(); common(); helper() }\n\
         \x20   is Branch -> branchOnly()\n\
         \x20 }\n\
         \x20 if (this is Leaf) this.leafOnly()\n\
         \x20 if (this !is Branch) return\n\
         \x20 branchOnly()\n\
         }\n",
    )]);
    // A `Node` has no `leafOnly`.
    assert!(call(&calls, "src/A.kt", 7, "leafOnly").target.is_none());
    assert_target(&calls, "src/A.kt", 9, "leafOnly", "src/A.kt:Leaf.leafOnly");
    assert_target(&calls, "src/A.kt", 9, "common", "src/A.kt:Node.common");
    assert_target(&calls, "src/A.kt", 9, "helper", "src/A.kt:helper");
    assert_target(
        &calls,
        "src/A.kt",
        10,
        "branchOnly",
        "src/A.kt:Branch.branchOnly",
    );
    assert_target(
        &calls,
        "src/A.kt",
        12,
        "this.leafOnly",
        "src/A.kt:Leaf.leafOnly",
    );
    assert_target(
        &calls,
        "src/A.kt",
        14,
        "branchOnly",
        "src/A.kt:Branch.branchOnly",
    );
}

#[test]
fn elements_of_collections_and_parts_of_data_classes() {
    let calls = index(&[(
        "src/A.kt",
        "package app\n\
         class Item { fun go() {} }\n\
         data class Entry(val key: String, val item: Item)\n\
         fun run(items: List<Item>, array: Array<Item>, byName: Map<String, Item>, e: Entry) {\n\
         \x20 for (item in items) item.go()\n\
         \x20 items[0].go()\n\
         \x20 array[1].go()\n\
         \x20 for ((name, item) in byName) item.go()\n\
         \x20 val (key, held) = e\n\
         \x20 held.go()\n\
         \x20 items.first().go()\n\
         \x20 listOf(Item()).first().go()\n\
         }\n",
    )]);
    assert_target(&calls, "src/A.kt", 5, "item.go", "src/A.kt:Item.go");
    assert_target(&calls, "src/A.kt", 6, "items[0].go", "src/A.kt:Item.go");
    assert_target(&calls, "src/A.kt", 7, "array[1].go", "src/A.kt:Item.go");
    assert_target(&calls, "src/A.kt", 8, "item.go", "src/A.kt:Item.go");
    assert_target(&calls, "src/A.kt", 10, "held.go", "src/A.kt:Item.go");
    assert_target(
        &calls,
        "src/A.kt",
        11,
        "items.first().go",
        "src/A.kt:Item.go",
    );
    assert_target(
        &calls,
        "src/A.kt",
        12,
        "listOf(Item()).first().go",
        "src/A.kt:Item.go",
    );
}

#[test]
fn enum_entries_and_type_aliases() {
    let calls = index(&[(
        "src/A.kt",
        "package app\n\
         enum class Token {\n\
         \x20 A,\n\
         \x20 B {\n\
         \x20   override fun label(): String = shared()\n\
         \x20 };\n\
         \x20 open fun label(): String = \"t\"\n\
         \x20 fun shared(): String = \"s\"\n\
         }\n\
         class Db { fun query() {} }\n\
         typealias Store = Db\n\
         fun run(store: Store, token: Token) {\n\
         \x20 Token.A.label()\n\
         \x20 token.shared()\n\
         \x20 store.query()\n\
         \x20 Token.valueOf(\"A\")\n\
         }\n",
    )]);
    // An entry's body is a subclass of the enum.
    assert_target(&calls, "src/A.kt", 5, "shared", "src/A.kt:Token.shared");
    assert_target(
        &calls,
        "src/A.kt",
        13,
        "Token.A.label",
        "src/A.kt:Token.label",
    );
    assert_target(
        &calls,
        "src/A.kt",
        14,
        "token.shared",
        "src/A.kt:Token.shared",
    );
    assert_target(&calls, "src/A.kt", 15, "store.query", "src/A.kt:Db.query");
    // The compiler writes `valueOf` for the enum: it is the repository's,
    // though no line of it defines it.
    assert_unlinked(&calls, "src/A.kt", 16, "Token.valueOf", "unknown");
}

#[test]
fn members_the_compiler_generates_are_not_called_external() {
    let calls = index(&[(
        "src/A.kt",
        "package app\n\
         enum class Token { A, B; fun all() = values() }\n\
         data class Point(val x: Int, val y: Int) {\n\
         \x20 fun moved() = copy(x = 1)\n\
         }\n\
         class Plain(val x: Int)\n\
         fun run(p: Point, q: Plain) {\n\
         \x20 Token.values()\n\
         \x20 p.copy(y = 2)\n\
         \x20 p.component1()\n\
         \x20 p.toString()\n\
         \x20 q.toString()\n\
         }\n",
    )]);
    assert_unlinked(&calls, "src/A.kt", 2, "values", "unknown");
    assert_unlinked(&calls, "src/A.kt", 4, "copy", "unknown");
    assert_unlinked(&calls, "src/A.kt", 8, "Token.values", "unknown");
    assert_unlinked(&calls, "src/A.kt", 9, "p.copy", "unknown");
    assert_unlinked(&calls, "src/A.kt", 10, "p.component1", "unknown");
    assert_unlinked(&calls, "src/A.kt", 11, "p.toString", "unknown");
    // A class that is not `data` has the `toString` of `Any`.
    assert_unlinked(&calls, "src/A.kt", 12, "q.toString", "external");
}

#[test]
fn a_generic_function_returns_what_its_arguments_fix() {
    let calls = index(&[(
        "src/A.kt",
        "package app\n\
         class Db { fun query() {} }\n\
         class Box<T>(val value: T) { fun get(): T = value }\n\
         fun <T> known(value: T?): T = value!!\n\
         fun <T> made(): T = TODO()\n\
         fun run(maybe: Db?, boxed: Box<Db>) {\n\
         \x20 known(maybe).query()\n\
         \x20 made<Db>().query()\n\
         \x20 boxed.get().query()\n\
         \x20 boxed.value.query()\n\
         \x20 made().query()\n\
         }\n",
    )]);
    assert_target(
        &calls,
        "src/A.kt",
        7,
        "known(maybe).query",
        "src/A.kt:Db.query",
    );
    assert_target(
        &calls,
        "src/A.kt",
        8,
        "made<Db>().query",
        "src/A.kt:Db.query",
    );
    assert_target(
        &calls,
        "src/A.kt",
        9,
        "boxed.get().query",
        "src/A.kt:Db.query",
    );
    assert_target(
        &calls,
        "src/A.kt",
        10,
        "boxed.value.query",
        "src/A.kt:Db.query",
    );
    // Nothing fixes `T` here.
    assert_unlinked(&calls, "src/A.kt", 11, "made().query", "unknown");
}

// ---------------------------------------------------------------------------
// Extension functions
// ---------------------------------------------------------------------------

#[test]
fn an_extension_is_found_by_the_receiver_type() {
    let calls = index(&[
        (
            "src/app/Ext.kt",
            "package app\n\
             import java.lang.reflect.Type\n\
             open class Shape\n\
             class Circle : Shape()\n\
             fun Shape.describe(): String = \"s\"\n\
             fun Type.canonical(): Type = this\n\
             fun String.shout(): String = this\n\
             fun Int.shout(): String = \"\"\n\
             fun Any?.orNothing() {}\n",
        ),
        (
            "src/app/Main.kt",
            "package app\n\
             import java.lang.reflect.Type\n\
             fun run(c: Circle, t: Type, kind: Class<String>, s: String, n: Int, q: Circle?) {\n\
             \x20 c.describe()\n\
             \x20 t.canonical()\n\
             \x20 kind.canonical()\n\
             \x20 s.shout()\n\
             \x20 n.shout()\n\
             \x20 \"a\".shout()\n\
             \x20 q.orNothing()\n\
             \x20 q?.describe()\n\
             \x20 s.describe()\n\
             }\n",
        ),
    ]);
    let main = "src/app/Main.kt";
    // Declared for a supertype of the receiver.
    assert_target(&calls, main, 4, "c.describe", "src/app/Ext.kt:describe");
    assert_eq!(
        call(&calls, main, 4, "c.describe").resolution,
        "receiver_type"
    );
    // Declared for a type from outside the repository.
    assert_target(&calls, main, 5, "t.canonical", "src/app/Ext.kt:canonical");
    // A `Class` is a `Type`.
    assert_target(
        &calls,
        main,
        6,
        "kind.canonical",
        "src/app/Ext.kt:canonical",
    );
    // Two extensions of one name are told apart by the receiver: see
    // `extensions_of_one_name_are_told_apart_by_the_receiver`.
    assert_target(&calls, main, 10, "q.orNothing", "src/app/Ext.kt:orNothing");
    assert_target(&calls, main, 11, "q?.describe", "src/app/Ext.kt:describe");
    // A `String` is not a `Shape`.
    assert!(call(&calls, main, 12, "s.describe").target.is_none());
}

#[test]
fn extensions_of_one_name_are_told_apart_by_the_receiver() {
    let rows = sqlite_lines(&[(
        "src/A.kt",
        "package app\n\
         fun String.shout(): String = this\n\
         fun Int.shout(): String = \"\"\n\
         fun CharSequence.size(): Int = 0\n\
         fun Any.size(): Int = 1\n\
         fun run(s: String, n: Int, other: Thing) {\n\
         \x20 s.shout()\n\
         \x20 n.shout()\n\
         \x20 \"a\".shout()\n\
         \x20 1.shout()\n\
         \x20 s.size()\n\
         \x20 n.size()\n\
         }\n",
    )]);
    assert_eq!(
        rows,
        [
            (7, Some(2)),
            (8, Some(3)),
            (9, Some(2)),
            (10, Some(3)),
            // A `String` is a `CharSequence`, the narrower of the two.
            (11, Some(4)),
            (12, Some(5)),
        ]
    );
}

#[test]
fn a_member_wins_over_an_extension_of_the_same_name() {
    let calls = index(&[(
        "src/A.kt",
        "package app\n\
         class Db { fun close() {} }\n\
         fun Db.close() {}\n\
         fun Db.flush() {}\n\
         fun run(db: Db) {\n\
         \x20 db.close()\n\
         \x20 db.flush()\n\
         }\n",
    )]);
    assert_target(&calls, "src/A.kt", 6, "db.close", "src/A.kt:Db.close");
    assert_target(&calls, "src/A.kt", 7, "db.flush", "src/A.kt:flush");
}

#[test]
fn inside_an_extension_its_receiver_is_this() {
    let calls = index(&[(
        "src/A.kt",
        "package app\n\
         class Db { fun query() {}; fun close() {} }\n\
         fun Db.reset() {\n\
         \x20 query()\n\
         \x20 this.close()\n\
         \x20 again()\n\
         }\n\
         fun Db.again() {}\n\
         val Db.fresh: Db get() { reset(); return this }\n\
         class App(val db: Db) {\n\
         \x20 fun run() { db.again(); db.fresh.query() }\n\
         }\n",
    )]);
    assert_target(&calls, "src/A.kt", 4, "query", "src/A.kt:Db.query");
    assert_target(&calls, "src/A.kt", 5, "this.close", "src/A.kt:Db.close");
    assert_target(&calls, "src/A.kt", 6, "again", "src/A.kt:again");
    assert_target(&calls, "src/A.kt", 9, "reset", "src/A.kt:reset");
    assert_target(&calls, "src/A.kt", 11, "db.again", "src/A.kt:again");
    // An extension property gives the receiver of the next call its type.
    assert_target(
        &calls,
        "src/A.kt",
        11,
        "db.fresh.query",
        "src/A.kt:Db.query",
    );
}

#[test]
fn an_extension_whose_receiver_cannot_be_compared_is_not_linked() {
    // `Buffered` comes from a library; whether it is a `Source` cannot be
    // read from the repository.
    let calls = index(&[(
        "src/A.kt",
        "package app\n\
         import okio.Buffered\n\
         import okio.Source\n\
         fun Source.drain() {}\n\
         fun run(b: Buffered, s: Source) {\n\
         \x20 b.drain()\n\
         \x20 s.drain()\n\
         }\n",
    )]);
    assert_unlinked(&calls, "src/A.kt", 6, "b.drain", "unknown");
    assert_target(&calls, "src/A.kt", 7, "s.drain", "src/A.kt:drain");
}

// ---------------------------------------------------------------------------
// Lambdas
// ---------------------------------------------------------------------------

#[test]
fn lambda_parameters_take_their_type_from_the_call() {
    let calls = index(&[(
        "src/A.kt",
        "package app\n\
         class Item { fun go() {}; fun child(): Item = this }\n\
         fun each(item: Item, block: (Item) -> Unit) { block(item) }\n\
         fun run(item: Item, items: List<Item>) {\n\
         \x20 item.let { it.go() }\n\
         \x20 item.also { other -> other.go() }\n\
         \x20 items.forEach { it.go() }\n\
         \x20 items.forEachIndexed { index, each -> each.go() }\n\
         \x20 each(item) { it.go() }\n\
         \x20 item.let { it.child() }.go()\n\
         }\n",
    )]);
    assert_target(&calls, "src/A.kt", 5, "it.go", "src/A.kt:Item.go");
    assert_target(&calls, "src/A.kt", 6, "other.go", "src/A.kt:Item.go");
    assert_target(&calls, "src/A.kt", 7, "it.go", "src/A.kt:Item.go");
    assert_target(&calls, "src/A.kt", 8, "each.go", "src/A.kt:Item.go");
    // A function of the repository declares what its lambda takes.
    assert_target(&calls, "src/A.kt", 9, "it.go", "src/A.kt:Item.go");
    // `let` gives what its lambda gives.
    assert_target(
        &calls,
        "src/A.kt",
        10,
        "item.let{it.child()}.go",
        "src/A.kt:Item.go",
    );
}

#[test]
fn a_lambda_for_a_fun_interface_takes_the_parameters_of_its_method() {
    let calls = index(&[(
        "src/A.kt",
        "package app\n\
         class Item { fun go() {} }\n\
         fun interface Handler { fun handle(item: Item, count: Int) }\n\
         interface Plain { fun handle(item: Item) }\n\
         fun register(handler: Handler) {}\n\
         fun run() {\n\
         \x20 val h = Handler { item, n -> item.go() }\n\
         \x20 register { item, n -> item.go() }\n\
         \x20 register(Handler { item, _ -> item.go() })\n\
         \x20 Plain { item -> item.go() }\n\
         }\n",
    )]);
    // `Handler { … }` makes a `Handler`, as a constructor call would.
    assert_target(&calls, "src/A.kt", 7, "Handler", "src/A.kt:Handler");
    assert_target(&calls, "src/A.kt", 7, "item.go", "src/A.kt:Item.go");
    assert_target(&calls, "src/A.kt", 8, "item.go", "src/A.kt:Item.go");
    assert_target(&calls, "src/A.kt", 9, "item.go", "src/A.kt:Item.go");
    // An interface that is not `fun` cannot be made from a lambda.
    assert_unlinked(&calls, "src/A.kt", 10, "Plain", "unknown");
    assert_unlinked(&calls, "src/A.kt", 10, "item.go", "unknown");
}

#[test]
fn a_lambda_with_a_receiver_makes_that_receiver_this() {
    let calls = index(&[(
        "src/A.kt",
        "package app\n\
         class Builder { fun add(n: Int) {}; fun build() {} }\n\
         fun build(block: Builder.() -> Unit) { Builder().block() }\n\
         class App {\n\
         \x20 fun add(n: Int) {}\n\
         \x20 fun own() {}\n\
         \x20 fun run(b: Builder) {\n\
         \x20   b.apply { add(1) }\n\
         \x20   with(b) { add(2) }\n\
         \x20   build { add(3) }\n\
         \x20   b.apply { own() }\n\
         \x20   b.also { add(4) }\n\
         \x20 }\n\
         }\n",
    )]);
    let builder_add = "src/A.kt:Builder.add";
    assert_target(&calls, "src/A.kt", 8, "add", builder_add);
    assert_target(&calls, "src/A.kt", 9, "add", builder_add);
    assert_target(&calls, "src/A.kt", 10, "add", builder_add);
    // What the receiver does not have is looked up further out.
    assert_target(&calls, "src/A.kt", 11, "own", "src/A.kt:App.own");
    // `also` has no receiver: `add` is the class's own.
    assert_target(&calls, "src/A.kt", 12, "add", "src/A.kt:App.add");
}

#[test]
fn a_name_the_receiver_of_a_lambda_may_define_is_not_linked_further_out() {
    let calls = index(&[(
        "src/A.kt",
        "package app\n\
         import lib.Canvas\n\
         fun describe(n: Int): Int = n\n\
         class App {\n\
         \x20 fun add(n: Int) {}\n\
         \x20 fun draw() {}\n\
         \x20 fun run(canvas: Canvas) {\n\
         \x20   val built = buildList { add(describe(1)) }\n\
         \x20   canvas.apply { draw() }\n\
         \x20   add(2)\n\
         \x20 }\n\
         }\n",
    )]);
    // `add` inside `buildList` is the list's.
    assert_unlinked(&calls, "src/A.kt", 8, "add", "external");
    // A list has no `describe`: that one is the file's.
    assert_target(&calls, "src/A.kt", 8, "describe", "src/A.kt:describe");
    // `Canvas` is a library type: it may have a `draw` of its own.
    assert_unlinked(&calls, "src/A.kt", 9, "draw", "unknown");
    assert_target(&calls, "src/A.kt", 10, "add", "src/A.kt:App.add");
}

// ---------------------------------------------------------------------------
// Overloads
// ---------------------------------------------------------------------------

#[test]
fn overloads_are_told_apart_by_argument_count_and_names() {
    let rows = sqlite_lines(&[(
        "src/A.kt",
        "package app\n\
         class W {\n\
         \x20 fun put(a: Int) {}\n\
         \x20 fun put(a: Int, b: Int) {}\n\
         \x20 fun put(a: Int, b: Int, c: Int = 0, d: Int = 0) {}\n\
         \x20 fun opt(a: Int, flag: Boolean = false) {}\n\
         \x20 fun opt(a: Int, name: String = \"\", extra: Int = 0) {}\n\
         }\n\
         fun run(w: W) {\n\
         \x20 w.put(1)\n\
         \x20 w.put(1, 2)\n\
         \x20 w.put(1, 2, 3)\n\
         \x20 w.opt(1, name = \"n\")\n\
         \x20 w.put()\n\
         }\n",
    )]);
    assert_eq!(
        rows,
        [
            (10, Some(3)),
            // Two arguments: the overload that needs no default values.
            (11, Some(4)),
            (12, Some(5)),
            // Only one `opt` has a parameter called `name`.
            (13, Some(7)),
            // No overload takes no arguments.
            (14, None),
        ]
    );
}

/// For each call of a fixture, its line and the line its target starts on.
fn sqlite_lines(files: &[(&str, &str)]) -> Vec<(u32, Option<u32>)> {
    use ariadne::config::RepoConfig;
    use ariadne::db::Database;
    use ariadne::pipeline::run_full_pipeline;
    let dir = tempfile::tempdir().expect("temp dir");
    for (path, content) in files {
        let full = dir.path().join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, content).unwrap();
    }
    let db = Database::open_in_memory().expect("in-memory db");
    run_full_pipeline(&db, dir.path(), &RepoConfig::default()).expect("pipeline");
    let mut stmt = db
        .conn()
        .prepare(
            "SELECT c.line, t.line_start FROM calls c
             LEFT JOIN symbols t ON t.id = c.callee_symbol_id
             ORDER BY c.line, c.col",
        )
        .unwrap();
    let rows = stmt
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap();
    rows.map(Result::unwrap).collect()
}

#[test]
fn overloads_are_told_apart_by_argument_types_that_can_be_read() {
    let rows = sqlite_lines(&[(
        "src/A.kt",
        "package app\n\
         import java.lang.reflect.Type\n\
         class Shape\n\
         class W {\n\
         \x20 fun value(v: String) {}\n\
         \x20 fun value(v: Boolean) {}\n\
         \x20 fun value(v: Long) {}\n\
         \x20 fun value(v: Shape) {}\n\
         \x20 fun of(t: Type) {}\n\
         \x20 fun of(t: Class<*>) {}\n\
         \x20 fun of(t: Set<String>) {}\n\
         }\n\
         fun run(w: W, s: String, shape: Shape, t: Type, known: Set<String>) {\n\
         \x20 w.value(s)\n\
         \x20 w.value(\"text\")\n\
         \x20 w.value(true)\n\
         \x20 w.value(42)\n\
         \x20 w.value(shape)\n\
         \x20 w.value(s.length > 1)\n\
         \x20 w.value(s.toString())\n\
         \x20 w.of(t)\n\
         \x20 w.of(String::class.java)\n\
         \x20 w.of(known)\n\
         \x20 w.of(setOf(\"a\"))\n\
         }\n",
    )]);
    assert_eq!(
        rows,
        [
            (14, Some(5)),
            (15, Some(5)),
            (16, Some(6)),
            (17, Some(7)),
            (18, Some(8)),
            (19, Some(6)),
            (20, Some(5)),
            (20, None),
            // A `Type` is not a `Class`; a `Class` is both, and `Class` is
            // the narrower parameter.
            (21, Some(9)),
            (22, Some(10)),
            (23, Some(11)),
            (24, Some(11)),
            (24, None),
        ]
    );
}

#[test]
fn a_parameter_of_exactly_the_arguments_type_is_the_narrowest() {
    // Whether a `Reader` is also a `Source` cannot be read, but if it is,
    // the overload declared for `Reader` is still the more specific one.
    let rows = sqlite_lines(&[(
        "src/A.kt",
        "package app\n\
         import okio.Source\n\
         import okio.Sink\n\
         import java.io.Closeable\n\
         class Reader : Closeable\n\
         class Writer : Closeable\n\
         abstract class Adapter<T> {\n\
         \x20 abstract fun read(reader: Reader): T\n\
         \x20 fun read(source: Source): T = read(Reader())\n\
         \x20 fun read(text: String): T = read(Reader())\n\
         \x20 abstract fun write(writer: Writer, value: T)\n\
         \x20 fun write(sink: Sink, value: T) {}\n\
         }\n\
         fun <T> run(a: Adapter<T>, r: Reader, w: Writer, s: Source, v: T, any: okio.BufferedSource) {\n\
         \x20 a.read(r)\n\
         \x20 a.read(s)\n\
         \x20 a.read(\"x\")\n\
         \x20 a.write(w, v)\n\
         \x20 a.read(any)\n\
         }\n",
    )]);
    assert_eq!(
        rows,
        [
            (9, Some(8)),
            (9, Some(5)),
            (10, Some(8)),
            (10, Some(5)),
            (15, Some(8)),
            (16, Some(9)),
            (17, Some(10)),
            (18, Some(11)),
            // A library's `BufferedSource` is no `Reader`, a class of the
            // repository: the overload for `Source` is the one left.
            (19, Some(9)),
        ]
    );
}

#[test]
fn an_overload_that_fits_wins_when_no_other_can_be_narrower() {
    // Code that compiles has one most specific overload. `write(Writer)`
    // takes a `ValueWriter` for certain; `write(Sink)` could only win by
    // being narrower, and a library type is no subtype of `Writer`.
    let rows = sqlite_lines(&[(
        "src/A.kt",
        "package app\n\
         import okio.Sink\n\
         import okio.Buffer\n\
         import java.io.Closeable\n\
         open class Writer : Closeable\n\
         class ValueWriter : Writer()\n\
         class Adapter {\n\
         \x20 fun write(writer: Writer, v: Int) {}\n\
         \x20 fun write(sink: Sink, v: Int) {}\n\
         }\n\
         fun run(a: Adapter, value: ValueWriter, sink: Sink, buffer: Buffer) {\n\
         \x20 a.write(value, 1)\n\
         \x20 a.write(sink, 1)\n\
         \x20 a.write(buffer, 1)\n\
         }\n",
    )]);
    assert_eq!(
        rows,
        [
            (12, Some(8)),
            (13, Some(9)),
            // A library's `Buffer` is no `Writer`.
            (14, Some(9)),
        ]
    );
}

#[test]
fn a_null_check_makes_the_value_not_null() {
    let rows = sqlite_lines(&[(
        "src/A.kt",
        "package app\n\
         class W {\n\
         \x20 fun value(v: Boolean) {}\n\
         \x20 fun value(v: Boolean?) {}\n\
         }\n\
         fun run(w: W, flag: Boolean?, other: Boolean?) {\n\
         \x20 if (flag != null) w.value(flag) else w.value(flag)\n\
         \x20 when {\n\
         \x20   other != null -> w.value(other)\n\
         \x20 }\n\
         \x20 if (other == null) return\n\
         \x20 w.value(other)\n\
         }\n",
    )]);
    assert_eq!(
        rows,
        [
            (7, Some(3)),
            // In the `else` branch it is null: only `Boolean?` takes it.
            (7, None),
            (9, Some(3)),
            (12, Some(3)),
        ]
    );
}

#[test]
fn explicit_type_arguments_need_a_generic_callee() {
    let calls = index(&[(
        "src/A.kt",
        "package app\n\
         object Types {\n\
         \x20 fun arrayOf(component: String): String = component\n\
         \x20 fun <T> boxOf(value: T): T = value\n\
         \x20 fun run(s: String) {\n\
         \x20   arrayOf<String>(s)\n\
         \x20   arrayOf(s)\n\
         \x20   boxOf<String>(s)\n\
         \x20 }\n\
         }\n",
    )]);
    // `Types.arrayOf` takes no type argument: this is some other `arrayOf`.
    assert_unlinked(&calls, "src/A.kt", 6, "arrayOf", "unknown");
    assert_target(&calls, "src/A.kt", 7, "arrayOf", "src/A.kt:Types.arrayOf");
    assert_target(&calls, "src/A.kt", 8, "boxOf", "src/A.kt:Types.boxOf");
}

#[test]
fn library_members_the_tables_know_give_types() {
    let calls = index(&[(
        "src/A.kt",
        "package app\n\
         import java.lang.reflect.Type\n\
         import kotlin.reflect.KClass\n\
         class Chain { fun push() {} }\n\
         class Names { fun of(name: String) {}; fun of(type: Class<*>) {} }\n\
         fun Type.asArray(): Type = this\n\
         fun KClass<*>.asArray(): Type = java.asArray()\n\
         class App {\n\
         \x20 private val chains = ThreadLocal<Chain>()\n\
         \x20 fun run(names: Names, kind: Class<*>) {\n\
         \x20   chains.get().push()\n\
         \x20   var chain = chains.get()\n\
         \x20   chain.push()\n\
         \x20   names.of(kind.name)\n\
         \x20 }\n\
         }\n",
    )]);
    // Inside the extension, `java` is a property of its `KClass` receiver.
    let inner = call(&calls, "src/A.kt", 7, "java.asArray");
    assert_eq!(inner.resolution, "receiver_type", "{inner:?}");
    assert_target(
        &calls,
        "src/A.kt",
        11,
        "chains.get().push",
        "src/A.kt:Chain.push",
    );
    assert_target(&calls, "src/A.kt", 13, "chain.push", "src/A.kt:Chain.push");
    assert!(call(&calls, "src/A.kt", 14, "names.of").target.is_some());
}

#[test]
fn overloads_that_the_arguments_cannot_tell_apart_stay_ambiguous() {
    let calls = index(&[(
        "src/A.kt",
        "package app\n\
         class W {\n\
         \x20 fun value(v: String) {}\n\
         \x20 fun value(v: Boolean) {}\n\
         \x20 fun maybe(v: Boolean) {}\n\
         \x20 fun maybe(v: Boolean?) {}\n\
         }\n\
         fun run(w: W, flag: Boolean, perhaps: Boolean?) {\n\
         \x20 w.value(mystery())\n\
         \x20 w.maybe(flag)\n\
         \x20 w.maybe(perhaps)\n\
         }\n",
    )]);
    assert_unlinked(&calls, "src/A.kt", 9, "w.value", "ambiguous");
    // A value that cannot be null takes the narrower overload.
    assert!(call(&calls, "src/A.kt", 10, "w.maybe").target.is_some());
    // One that may be null may have been checked: either could be meant.
    assert_unlinked(&calls, "src/A.kt", 11, "w.maybe", "ambiguous");
}

#[test]
fn vararg_and_trailing_lambda_overloads() {
    let rows = sqlite_lines(&[(
        "src/A.kt",
        "package app\n\
         class W {\n\
         \x20 fun of(a: String, b: String) {}\n\
         \x20 fun of(a: String, vararg rest: String) {}\n\
         \x20 fun run(block: () -> Unit) {}\n\
         \x20 fun run(name: String) {}\n\
         }\n\
         fun go(w: W) {\n\
         \x20 w.of(\"a\", \"b\")\n\
         \x20 w.of(\"a\", \"b\", \"c\")\n\
         \x20 w.of(\"a\")\n\
         \x20 w.run { }\n\
         \x20 w.run(\"n\")\n\
         }\n",
    )]);
    assert_eq!(
        rows,
        [
            (9, Some(3)),
            (10, Some(4)),
            (11, Some(4)),
            (12, Some(5)),
            (13, Some(6)),
        ]
    );
}

// ---------------------------------------------------------------------------
// Labels
// ---------------------------------------------------------------------------

#[test]
fn library_calls_are_external() {
    let calls = index(&[(
        "src/A.kt",
        "package app\n\
         import okio.Buffer\n\
         class Db { fun size(): Int = 0 }\n\
         fun run(names: List<String>, text: String, buffer: Buffer, db: Db) {\n\
         \x20 println(text)\n\
         \x20 names.size()\n\
         \x20 text.trim()\n\
         \x20 buffer.size()\n\
         \x20 kotlin.math.max(1, 2)\n\
         \x20 db.toString()\n\
         \x20 db.let { it }\n\
         }\n",
    )]);
    assert_unlinked(&calls, "src/A.kt", 5, "println", "external");
    // `size` is the repository's name too, but not on a `List` or a `Buffer`.
    assert_unlinked(&calls, "src/A.kt", 6, "names.size", "external");
    assert_unlinked(&calls, "src/A.kt", 7, "text.trim", "external");
    assert_unlinked(&calls, "src/A.kt", 8, "buffer.size", "external");
    assert_unlinked(&calls, "src/A.kt", 9, "kotlin.math.max", "external");
    assert_unlinked(&calls, "src/A.kt", 10, "db.toString", "external");
    assert_unlinked(&calls, "src/A.kt", 11, "db.let", "external");
}

#[test]
fn a_call_of_a_function_value_is_local() {
    let calls = index(&[(
        "src/A.kt",
        "package app\n\
         class App(val onDone: () -> Unit) {\n\
         \x20 fun run(block: (Int) -> Unit) {\n\
         \x20   val twice = { n: Int -> n * 2 }\n\
         \x20   block(1)\n\
         \x20   twice(2)\n\
         \x20   onDone()\n\
         \x20 }\n\
         }\n",
    )]);
    assert_unlinked(&calls, "src/A.kt", 5, "block", "local");
    assert_unlinked(&calls, "src/A.kt", 6, "twice", "local");
    assert_unlinked(&calls, "src/A.kt", 7, "onDone", "local");
}

#[test]
fn a_local_value_does_not_hide_a_function_it_cannot_be() {
    let calls = index(&[(
        "src/A.kt",
        "package app\n\
         class Adapter\n\
         fun adapter(n: Int): Adapter = Adapter()\n\
         fun run() {\n\
         \x20 val adapter = adapter(1)\n\
         \x20 adapter(2)\n\
         }\n",
    )]);
    assert_target(&calls, "src/A.kt", 5, "adapter", "src/A.kt:adapter");
    // The local is an `Adapter`, which cannot be called.
    assert_target(&calls, "src/A.kt", 6, "adapter", "src/A.kt:adapter");
}

#[test]
fn a_class_that_extends_a_library_class_inherits_from_outside() {
    let calls = index(&[(
        "src/A.kt",
        "package app\n\
         class Failure(message: String) : RuntimeException(message) {\n\
         \x20 fun explain() {}\n\
         \x20 fun run() {\n\
         \x20   explain()\n\
         \x20   printStackTrace()\n\
         \x20 }\n\
         }\n\
         fun handle(f: Failure) {\n\
         \x20 f.explain()\n\
         \x20 f.printStackTrace()\n\
         }\n",
    )]);
    assert_target(&calls, "src/A.kt", 5, "explain", "src/A.kt:Failure.explain");
    assert_unlinked(&calls, "src/A.kt", 6, "printStackTrace", "external");
    assert_target(
        &calls,
        "src/A.kt",
        10,
        "f.explain",
        "src/A.kt:Failure.explain",
    );
    assert_unlinked(&calls, "src/A.kt", 11, "f.printStackTrace", "external");
}

#[test]
fn a_name_only_another_language_defines_is_not_called_external() {
    let calls = index(&[
        (
            "src/app/Legacy.java",
            "package app;\npublic class Legacy { public static void migrate() {} }\n",
        ),
        (
            "src/app/Main.kt",
            "package app\nfun run(l: Legacy) {\n  l.migrate()\n  Legacy()\n}\n",
        ),
    ]);
    // The Kotlin resolver does not read Java: it must not claim the call
    // leaves the repository.
    assert_unlinked(&calls, "src/app/Main.kt", 3, "l.migrate", "unknown");
    assert_unlinked(&calls, "src/app/Main.kt", 4, "Legacy", "unknown");
}

#[test]
fn an_extension_that_is_not_imported_is_neither_linked_nor_called_external() {
    let calls = index(&[
        (
            "src/lib/Ext.kt",
            "package lib\nfun String.shout(): String = this\n",
        ),
        (
            "src/app/Main.kt",
            "package app\nfun run(s: String, n: Int) {\n  s.shout()\n  n.shout()\n}\n",
        ),
    ]);
    // `lib.shout` is not in scope here, so this is some other `shout`; but
    // the repository does define one for a `String`.
    assert_unlinked(&calls, "src/app/Main.kt", 3, "s.shout", "unknown");
    // An `Int` is not a `String`: that one cannot be meant.
    assert_unlinked(&calls, "src/app/Main.kt", 4, "n.shout", "external");
}

// ---------------------------------------------------------------------------
// Declarations in two parts
// ---------------------------------------------------------------------------

#[test]
fn an_expect_declaration_and_its_actual_are_one_definition() {
    let calls = index(&[
        (
            "src/commonMain/kotlin/app/Platform.kt",
            "package app\n\
             expect fun platformName(): String\n\
             expect class Clock() {\n\
             \x20 fun now(): Long\n\
             }\n\
             fun describe(clock: Clock): String {\n\
             \x20 clock.now()\n\
             \x20 return platformName()\n\
             }\n",
        ),
        (
            "src/jvmMain/kotlin/app/Platform.jvm.kt",
            "package app\n\
             actual fun platformName(): String = \"jvm\"\n\
             actual class Clock actual constructor() {\n\
             \x20 actual fun now(): Long = tick()\n\
             \x20 fun tick(): Long = 0\n\
             }\n\
             fun jvmOnly(clock: Clock) {\n\
             \x20 clock.now()\n\
             \x20 clock.tick()\n\
             \x20 Clock()\n\
             \x20 platformName()\n\
             }\n",
        ),
        (
            "src/jsMain/kotlin/app/Platform.js.kt",
            "package app\n\
             actual fun platformName(): String = \"js\"\n\
             actual class Clock actual constructor() {\n\
             \x20 actual fun now(): Long = 1\n\
             \x20 fun tick(): Long = 1\n\
             \x20 fun jsOnly() {}\n\
             }\n",
        ),
    ]);
    let common = "src/commonMain/kotlin/app/Platform.kt";
    let jvm = "src/jvmMain/kotlin/app/Platform.jvm.kt";
    // Not three candidates: the call is of the declaration all platforms
    // share.
    assert_target(
        &calls,
        common,
        7,
        "clock.now",
        &format!("{common}:Clock.now"),
    );
    assert_target(
        &calls,
        common,
        8,
        "platformName",
        &format!("{common}:platformName"),
    );
    assert_target(&calls, jvm, 8, "clock.now", &format!("{common}:Clock.now"));
    assert_target(&calls, jvm, 10, "Clock", &format!("{common}:Clock"));
    assert_target(
        &calls,
        jvm,
        11,
        "platformName",
        &format!("{common}:platformName"),
    );
    // Inside the actual class, its own members.
    assert_target(&calls, jvm, 4, "tick", &format!("{jvm}:Clock.tick"));
    // A member two platforms' classes each declare, and the shared
    // declaration does not: which platform this file is compiled for is
    // not written in it.
    assert_unlinked(&calls, jvm, 9, "clock.tick", "ambiguous");
}

#[test]
fn an_expect_class_with_an_actual_alias_is_not_guessed() {
    let calls = index(&[
        (
            "src/commonMain/kotlin/app/Lock.kt",
            "package app\n\
             expect class Lock() { fun lock() }\n\
             fun use(l: Lock) { l.lock() }\n",
        ),
        (
            "src/jvmMain/kotlin/app/Lock.jvm.kt",
            "package app\n\
             actual typealias Lock = java.util.concurrent.locks.ReentrantLock\n\
             fun jvm(l: Lock) { l.lock() }\n",
        ),
    ]);
    // On the JVM `Lock` is a library class; in shared code it is the
    // declaration. Which one a file sees is not written in it.
    assert_unlinked(
        &calls,
        "src/jvmMain/kotlin/app/Lock.jvm.kt",
        3,
        "l.lock",
        "unknown",
    );
    assert_unlinked(
        &calls,
        "src/commonMain/kotlin/app/Lock.kt",
        3,
        "l.lock",
        "unknown",
    );
}

// ---------------------------------------------------------------------------
// Text the grammar cannot read
// ---------------------------------------------------------------------------

#[test]
fn a_definition_in_text_the_grammar_cannot_read_still_owns_its_name() {
    let calls = index(&[
        (
            "src/app/New.kt",
            // Multi-dollar interpolation: newer than the grammar.
            "package app\n\
             fun lost(): String {\n\
             \x20 return $$\"a $b $$c\"\n\
             }\n\
             fun alsoLost() = helper(1)\n",
        ),
        (
            "src/app/Main.kt",
            "package app\n\
             fun helper(n: Int) {}\n\
             fun run() {\n\
             \x20 lost()\n\
             \x20 println(\"x\")\n\
             }\n",
        ),
    ]);
    // `lost` is the repository's even if its file could not be read.
    let lost = call(&calls, "src/app/Main.kt", 4, "lost");
    assert!(
        lost.target.is_some() || lost.resolution == "unknown",
        "{lost:?}"
    );
    assert_unlinked(&calls, "src/app/Main.kt", 5, "println", "external");
    // A call written in that text has a row, and an honest label.
    let helper: Vec<_> = calls
        .iter()
        .filter(|c| c.file == "src/app/New.kt" && c.name == "helper")
        .collect();
    assert_eq!(helper.len(), 1, "{calls:#?}");
    assert!(
        helper[0].target.is_some() || helper[0].resolution == "unknown",
        "{helper:?}"
    );
}

// ---------------------------------------------------------------------------
// What the arguments can and cannot tell
// ---------------------------------------------------------------------------

#[test]
fn overloads_that_differ_in_a_type_argument_are_told_apart_by_it() {
    let rows = sqlite_lines(&[(
        "src/A.kt",
        "package app\n\
         class Block\n\
         class Name\n\
         class Writer {\n\
         \x20 fun emit(parts: List<Name>) {}\n\
         \x20 fun emit(parts: List<Block>) {}\n\
         \x20 fun emit(parts: List<String>) {}\n\
         }\n\
         fun make(): Block = Block()\n\
         fun run(w: Writer, names: List<Name>, blocks: List<Block>, raw: List<*>) {\n\
         \x20 w.emit(names)\n\
         \x20 w.emit(blocks)\n\
         \x20 w.emit(names.map { make() })\n\
         \x20 w.emit(listOf(\"a\"))\n\
         \x20 w.emit(raw)\n\
         }\n",
    )]);
    assert_eq!(
        rows,
        [
            (9, Some(2)),
            (11, Some(5)),
            (12, Some(6)),
            // A list of what the lambda gives.
            (13, Some(6)),
            (13, None),
            (13, Some(9)),
            (14, Some(7)),
            (14, None),
            // A list of something: any of the three.
            (15, None),
        ]
    );
}

#[test]
fn the_same_parameter_types_are_told_apart_by_the_defaults_left_unused() {
    let rows = sqlite_lines(&[(
        "src/A.kt",
        "package app\n\
         class Mark\n\
         open class Name {\n\
         \x20 fun copy(nullable: Boolean = false, marks: List<Mark> = emptyList()): Name = copy(nullable, marks, \"\")\n\
         \x20 fun copy(nullable: Boolean = false, marks: List<Mark> = emptyList(), tag: String = \"\"): Name = this\n\
         }\n\
         fun run(n: Name, marks: List<Mark>) {\n\
         \x20 n.copy(marks = marks)\n\
         \x20 n.copy(nullable = true)\n\
         \x20 n.copy(true, marks, \"t\")\n\
         \x20 n.copy()\n\
         }\n",
    )]);
    assert_eq!(
        rows,
        [
            (4, None),
            (4, Some(5)),
            (5, None),
            // Both take the call; the first falls back on fewer defaults.
            (8, Some(4)),
            (9, Some(4)),
            (10, Some(5)),
            (11, Some(4)),
        ]
    );
}

#[test]
fn a_call_that_only_may_fit_is_not_linked_when_another_scope_can_take_it() {
    let rows = sqlite_lines(&[(
        "src/A.kt",
        "package app\n\
         import java.lang.reflect.ParameterizedType\n\
         import java.lang.reflect.Type\n\
         open class Base {\n\
         \x20 companion object {\n\
         \x20   fun get(type: Type, depth: Int = 0): Base = Base()\n\
         \x20 }\n\
         }\n\
         class Derived : Base() {\n\
         \x20 companion object {\n\
         \x20   fun get(type: ParameterizedType, depth: Int = 0): Derived {\n\
         \x20     type.actualTypeArguments.map { get(it, depth = 1) }\n\
         \x20     get(type.ownerType, depth = 1)\n\
         \x20     get(type, depth = 1)\n\
         \x20     return Derived()\n\
         \x20   }\n\
         \x20   fun only(type: ParameterizedType) {\n\
         \x20     only(type.ownerType)\n\
         \x20   }\n\
         \x20 }\n\
         }\n",
    )]);
    assert_eq!(
        rows,
        [
            (6, Some(4)),
            // What `it` and `ownerType` are is not written here: the nearer
            // `get` may not take them, and then the other one is called.
            (12, None),
            (12, None),
            (13, None),
            // A `ParameterizedType` for certain: the nearer one.
            (14, Some(11)),
            (15, Some(9)),
            // Nothing else is called `only`.
            (18, Some(17)),
        ]
    );
}

#[test]
fn a_constructor_that_cannot_be_called_gives_way_to_invoke_of_the_companion() {
    let rows = sqlite_lines(&[(
        "src/A.kt",
        "package app\n\
         class Tags private constructor(val all: Map<String, Any>) {\n\
         \x20 companion object {\n\
         \x20   operator fun invoke(all: Map<String, Any>): Tags = Tags(all.toMap())\n\
         \x20 }\n\
         }\n\
         class Open(val n: Int) {\n\
         \x20 companion object {\n\
         \x20   operator fun invoke(text: String): Open = Open(text.length)\n\
         \x20 }\n\
         }\n\
         fun run(all: Map<String, Any>) {\n\
         \x20 Tags(all)\n\
         \x20 Open(1)\n\
         \x20 Open(\"one\")\n\
         }\n",
    )]);
    assert_eq!(
        rows,
        [
            // Inside the class its private constructor can be called.
            (4, Some(2)),
            (4, None),
            (9, Some(7)),
            // Outside it cannot: `invoke` of the companion.
            (13, Some(4)),
            (14, Some(7)),
            // No constructor takes a string.
            (15, Some(9)),
        ]
    );
}

#[test]
fn an_indexed_value_is_what_get_gives() {
    let rows = sqlite_lines(&[(
        "src/A.kt",
        "package app\n\
         class Spec {\n\
         \x20 fun emit() {}\n\
         }\n\
         class Table {\n\
         \x20 operator fun get(key: String): Spec = Spec()\n\
         }\n\
         fun run(byName: Map<String, Spec>, list: List<Spec>, table: Table, key: String) {\n\
         \x20 val found = byName[key]\n\
         \x20 if (found != null) found.emit()\n\
         \x20 byName[key]?.emit()\n\
         \x20 list[0].emit()\n\
         \x20 table[key].emit()\n\
         }\n",
    )]);
    assert_eq!(
        rows,
        [
            (6, Some(2)),
            (10, Some(3)),
            (11, Some(3)),
            (12, Some(3)),
            (13, Some(3)),
        ]
    );
}

#[test]
fn to_string_of_a_value_that_may_be_null_is_not_the_members() {
    let rows = sqlite_lines(&[(
        "src/A.kt",
        "package app\n\
         class Block {\n\
         \x20 override fun toString(): String = \"b\"\n\
         \x20 fun size(): Int = 1\n\
         }\n\
         class Holder(val block: Block?, val sure: Block)\n\
         fun run(h: Holder) {\n\
         \x20 h.block.toString()\n\
         \x20 h.block?.toString()\n\
         \x20 h.sure.toString()\n\
         \x20 h.block!!.toString()\n\
         \x20 val b = h.block\n\
         \x20 if (b != null) b.toString()\n\
         \x20 h.block?.size()\n\
         }\n",
    )]);
    assert_eq!(
        rows,
        [
            // `Any?.toString()` of the library, unless a check was made.
            (8, None),
            (9, Some(3)),
            (10, Some(3)),
            (11, Some(3)),
            (13, Some(3)),
            (14, Some(4)),
        ]
    );
}

#[test]
fn an_extension_for_exactly_the_receivers_type_is_the_narrowest() {
    let rows = sqlite_lines(&[(
        "src/A.kt",
        "package app\n\
         import javax.lang.model.type.TypeMirror\n\
         import java.lang.reflect.Type\n\
         import kotlin.reflect.KClass\n\
         class Name\n\
         fun TypeMirror.asName(): Name = Name()\n\
         fun Type.asName(): Name = Name()\n\
         fun KClass<*>.asName(): Name = Name()\n\
         fun run(mirror: TypeMirror, type: Type, other: javax.lang.model.element.Element) {\n\
         \x20 mirror.asName()\n\
         \x20 type.asName()\n\
         \x20 other.asName()\n\
         }\n",
    )]);
    assert_eq!(
        rows,
        [
            (6, Some(5)),
            (7, Some(5)),
            (8, Some(5)),
            // Whatever else a `TypeMirror` is, no extension is narrower
            // than the one declared for it.
            (10, Some(6)),
            (11, Some(7)),
            // What an `Element` is, the repository does not say.
            (12, None),
        ]
    );
}

#[test]
fn an_imported_extension_that_may_apply_comes_before_the_package() {
    let calls = index(&[
        (
            "src/lib/Lib.kt",
            "package lib\n\
             import java.lang.reflect.Type\n\
             fun Type.show() {}\n",
        ),
        (
            "src/app/Main.kt",
            "package app\n\
             import lib.show\n\
             import javax.lang.model.type.TypeMirror\n\
             fun TypeMirror.show() {}\n\
             fun run(mirror: TypeMirror) {\n\
             \x20 mirror.show()\n\
             }\n",
        ),
    ]);
    // An explicit import is asked before the package: if a `TypeMirror` is
    // a `Type`, the imported extension is the one called.
    assert_unlinked(&calls, "src/app/Main.kt", 6, "mirror.show", "unknown");
}

#[test]
fn overloads_that_ask_the_same_of_an_unread_argument_follow_the_order_of_preference() {
    let rows = sqlite_lines(&[(
        "src/A.kt",
        "package app\n\
         class Mark\n\
         open class Name {\n\
         \x20 fun copy(nullable: Boolean = false, marks: List<Mark> = emptyList()): Name = this\n\
         \x20 fun copy(nullable: Boolean = false, marks: List<Mark> = emptyList(), tag: String = \"\"): Name = this\n\
         \x20 fun with(mark: Mark): Name = this\n\
         \x20 fun with(mark: String): Name = this\n\
         }\n\
         fun run(n: Name, more: Collection<Mark>) {\n\
         \x20 n.copy(marks = more + more)\n\
         \x20 n.with(more.unknownToTheTables())\n\
         }\n",
    )]);
    assert_eq!(
        rows,
        [
            (4, None),
            (5, None),
            // What `more + more` is cannot be read, but both overloads ask
            // the same of it: the one with fewer defaults left is called.
            (10, Some(4)),
            // Here they ask different things.
            (11, None),
            (11, None),
        ]
    );
}

#[test]
fn what_the_library_gives_where_the_language_fixes_it() {
    let rows = sqlite_lines(&[(
        "src/A.kt",
        "package app\n\
         import javax.lang.model.element.Element\n\
         class Name\n\
         class Sink {\n\
         \x20 fun put(text: String) {}\n\
         \x20 fun put(name: Name) {}\n\
         \x20 fun all(names: Map<String, Name>) {}\n\
         \x20 fun all(names: List<Name>) {}\n\
         \x20 fun indent() = apply { }\n\
         }\n\
         fun String.escaped(): String = this\n\
         fun List<Name>.joined(): Name = Name()\n\
         fun run(sink: Sink, element: Element, mixed: List<Any>) {\n\
         \x20 sink.put(element.simpleName.toString())\n\
         \x20 element.toString().escaped()\n\
         \x20 sink.all(mutableMapOf())\n\
         \x20 sink.all(emptyList())\n\
         \x20 sink.indent().put(Name())\n\
         \x20 mixed.filterIsInstance<Name>().joined()\n\
         }\n",
    )]);
    assert_eq!(
        rows,
        [
            (9, None),
            (12, Some(3)),
            // `toString()` gives a `String`, whatever it is called on.
            (14, Some(5)),
            (14, None),
            (15, None),
            (15, Some(11)),
            // An empty map is a map of whatever is asked for, not a list.
            (16, Some(7)),
            (16, None),
            (17, Some(8)),
            (17, None),
            // `apply` gives the `this` it is called on.
            (18, Some(9)),
            (18, Some(6)),
            (18, Some(3)),
            (19, None),
            (19, Some(12)),
        ]
    );
}

#[test]
fn a_lambda_written_where_a_function_type_is_declared_has_its_parameters_and_receiver() {
    let rows = sqlite_lines(&[(
        "src/A.kt",
        "package app\n\
         class Spec {\n\
         \x20 fun emit() {}\n\
         }\n\
         class Writer {\n\
         \x20 fun line() {}\n\
         }\n\
         fun line() {}\n\
         val each: (Spec) -> Unit = { it.emit() }\n\
         val block: Writer.() -> Unit = { line() }\n\
         fun all(each: (Spec) -> Unit = { it.emit() }, last: Writer.(Spec) -> Unit = { spec -> spec.emit() }) {\n\
         \x20 val local: (Spec) -> Unit = { spec -> spec.emit() }\n\
         \x20 val plain = { line() }\n\
         }\n",
    )]);
    assert_eq!(
        rows,
        [
            (9, Some(3)),
            // `this` is a `Writer` there: its `line`, not the one above.
            (10, Some(6)),
            (11, Some(3)),
            (11, Some(3)),
            (12, Some(3)),
            // No type is declared: no receiver.
            (13, Some(8)),
        ]
    );
}
