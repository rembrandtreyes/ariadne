//! Java call resolution: every linked edge must rest on evidence.
//!
//! Each test indexes a few Java files written to a temp dir and checks
//! which definition each call site was linked to, or that it was left
//! unlinked with an honest label.

mod common;

use common::{assert_target, assert_unlinked, call, index};

// ---------------------------------------------------------------------------
// Names
// ---------------------------------------------------------------------------

#[test]
fn a_bare_call_reaches_a_method_of_the_class_or_its_superclass() {
    let calls = index(&[
        (
            "src/app/Base.java",
            "package app;\n\
             public class Base {\n\
             \x20   protected void inherited() {}\n\
             }\n",
        ),
        (
            "src/app/Main.java",
            "package app;\n\
             public class Main extends Base {\n\
             \x20   void own() {}\n\
             \x20   void run() {\n\
             \x20       own();\n\
             \x20       inherited();\n\
             \x20   }\n\
             }\n",
        ),
    ]);
    assert_target(
        &calls,
        "src/app/Main.java",
        5,
        "own",
        "src/app/Main.java:Main.own",
    );
    assert_eq!(
        call(&calls, "src/app/Main.java", 5, "own").resolution,
        "same_file"
    );
    assert_target(
        &calls,
        "src/app/Main.java",
        6,
        "inherited",
        "src/app/Base.java:Base.inherited",
    );
}

#[test]
fn a_class_of_another_package_is_reached_only_through_an_import() {
    let calls = index(&[
        (
            "src/lib/Tool.java",
            "package lib;\n\
             public class Tool {\n\
             \x20   public void use() {}\n\
             }\n",
        ),
        (
            "src/other/Tool.java",
            "package other;\n\
             public class Tool {\n\
             \x20   public void use() {}\n\
             }\n",
        ),
        (
            "src/app/Main.java",
            "package app;\n\
             import lib.Tool;\n\
             class Main {\n\
             \x20   void run(Tool tool) {\n\
             \x20       tool.use();\n\
             \x20   }\n\
             }\n",
        ),
        (
            "src/app/Star.java",
            "package app;\n\
             import other.*;\n\
             class Star {\n\
             \x20   void run(Tool tool) {\n\
             \x20       tool.use();\n\
             \x20   }\n\
             }\n",
        ),
    ]);
    assert_target(
        &calls,
        "src/app/Main.java",
        5,
        "tool.use",
        "src/lib/Tool.java:Tool.use",
    );
    assert_target(
        &calls,
        "src/app/Star.java",
        5,
        "tool.use",
        "src/other/Tool.java:Tool.use",
    );
}

#[test]
fn a_static_import_names_the_method() {
    let calls = index(&[
        (
            "src/lib/Util.java",
            "package lib;\n\
             public class Util {\n\
             \x20   public static int twice(int x) { return 2 * x; }\n\
             }\n",
        ),
        (
            "src/app/Main.java",
            "package app;\n\
             import static lib.Util.twice;\n\
             class Main {\n\
             \x20   int run() { return twice(2); }\n\
             }\n",
        ),
    ]);
    assert_target(
        &calls,
        "src/app/Main.java",
        4,
        "twice",
        "src/lib/Util.java:Util.twice",
    );
    assert_eq!(
        call(&calls, "src/app/Main.java", 4, "twice").resolution,
        "import_guided"
    );
}

// ---------------------------------------------------------------------------
// Receivers
// ---------------------------------------------------------------------------

#[test]
fn a_receiver_is_typed_by_its_declaration() {
    let calls = index(&[
        (
            "src/app/Node.java",
            "package app;\n\
             class Node {\n\
             \x20   String text() { return \"\"; }\n\
             \x20   Node parent() { return null; }\n\
             }\n",
        ),
        (
            "src/app/Other.java",
            "package app;\n\
             class Other {\n\
             \x20   String text() { return \"\"; }\n\
             }\n",
        ),
        (
            "src/app/Main.java",
            "package app;\n\
             class Main {\n\
             \x20   private Node field;\n\
             \x20   void run(Node param) {\n\
             \x20       Node local = param;\n\
             \x20       var made = new Node();\n\
             \x20       param.text();\n\
             \x20       local.text();\n\
             \x20       made.text();\n\
             \x20       field.text();\n\
             \x20       this.field.parent().text();\n\
             \x20   }\n\
             }\n",
        ),
    ]);
    let node = "src/app/Node.java:Node.text";
    assert_target(&calls, "src/app/Main.java", 7, "param.text", node);
    assert_target(&calls, "src/app/Main.java", 8, "local.text", node);
    assert_target(&calls, "src/app/Main.java", 9, "made.text", node);
    assert_target(&calls, "src/app/Main.java", 10, "field.text", node);
    assert_target(
        &calls,
        "src/app/Main.java",
        11,
        "this.field.parent().text",
        node,
    );
    assert_eq!(
        call(&calls, "src/app/Main.java", 7, "param.text").resolution,
        "receiver_type"
    );
}

#[test]
fn a_call_on_a_library_value_is_external() {
    let calls = index(&[(
        "src/app/Main.java",
        "package app;\n\
         import java.util.List;\n\
         class Main {\n\
         \x20   int size() { return 0; }\n\
         \x20   int run(List<String> items, String s) {\n\
         \x20       return items.size() + s.length();\n\
         \x20   }\n\
         }\n",
    )]);
    assert_unlinked(&calls, "src/app/Main.java", 6, "items.size", "external");
    assert_unlinked(&calls, "src/app/Main.java", 6, "s.length", "external");
}

#[test]
fn a_method_inherited_or_overridden_is_the_one_the_static_type_has() {
    let calls = index(&[(
        "src/app/Shapes.java",
        "package app;\n\
         class Shape {\n\
         \x20   void draw() {}\n\
         \x20   void name() {}\n\
         }\n\
         class Circle extends Shape {\n\
         \x20   @Override void draw() {}\n\
         }\n\
         class Main {\n\
         \x20   void run(Shape shape, Circle circle) {\n\
         \x20       shape.draw();\n\
         \x20       circle.draw();\n\
         \x20       circle.name();\n\
         \x20   }\n\
         }\n",
    )]);
    let file = "src/app/Shapes.java";
    assert_target(
        &calls,
        file,
        11,
        "shape.draw",
        "src/app/Shapes.java:Shape.draw",
    );
    assert_target(
        &calls,
        file,
        12,
        "circle.draw",
        "src/app/Shapes.java:Circle.draw",
    );
    assert_target(
        &calls,
        file,
        13,
        "circle.name",
        "src/app/Shapes.java:Shape.name",
    );
}

#[test]
fn super_and_this_name_the_class_and_its_superclass() {
    let calls = index(&[(
        "src/app/A.java",
        "package app;\n\
         class Base {\n\
         \x20   void step() {}\n\
         }\n\
         class A extends Base {\n\
         \x20   @Override void step() {\n\
         \x20       super.step();\n\
         \x20       this.other();\n\
         \x20   }\n\
         \x20   void other() {}\n\
         }\n",
    )]);
    assert_target(
        &calls,
        "src/app/A.java",
        7,
        "super.step",
        "src/app/A.java:Base.step",
    );
    assert_target(
        &calls,
        "src/app/A.java",
        8,
        "this.other",
        "src/app/A.java:A.other",
    );
}

#[test]
fn a_default_method_is_reached_through_the_interface() {
    let calls = index(&[(
        "src/app/I.java",
        "package app;\n\
         interface Named {\n\
         \x20   default String label() { return \"\"; }\n\
         }\n\
         class Thing implements Named {\n\
         \x20   void run() { label(); }\n\
         }\n",
    )]);
    assert_target(
        &calls,
        "src/app/I.java",
        6,
        "label",
        "src/app/I.java:Named.label",
    );
}

#[test]
fn return_types_carry_type_arguments() {
    let calls = index(&[(
        "src/app/Main.java",
        "package app;\n\
         import java.util.List;\n\
         import java.util.Map;\n\
         class Element {\n\
         \x20   void show() {}\n\
         }\n\
         class Box<T> {\n\
         \x20   T get() { return null; }\n\
         }\n\
         class Main {\n\
         \x20   void run(List<Element> list, Box<Element> box, Map<String, Element> map) {\n\
         \x20       list.get(0).show();\n\
         \x20       box.get().show();\n\
         \x20       map.get(\"a\").show();\n\
         \x20       for (Element e : list) { e.show(); }\n\
         \x20   }\n\
         }\n",
    )]);
    let show = "src/app/Main.java:Element.show";
    assert_target(&calls, "src/app/Main.java", 12, "list.get(0).show", show);
    assert_target(&calls, "src/app/Main.java", 13, "box.get().show", show);
    assert_target(&calls, "src/app/Main.java", 14, "map.get(\"a\").show", show);
    assert_target(&calls, "src/app/Main.java", 15, "e.show", show);
}

// ---------------------------------------------------------------------------
// Overloads
// ---------------------------------------------------------------------------

#[test]
fn an_overload_is_chosen_on_the_argument_types() {
    let calls = index(&[(
        "src/app/Out.java",
        "package app;\n\
         class Node {}\n\
         class Element extends Node {}\n\
         class Out {\n\
         \x20   void put(String s) {}\n\
         \x20   void put(int i) {}\n\
         \x20   void add(Node n) {}\n\
         \x20   void add(Element e) {}\n\
         \x20   void run(Element e, Node n, Object unknown) {\n\
         \x20       put(\"x\");\n\
         \x20       put(1);\n\
         \x20       add(e);\n\
         \x20       add(n);\n\
         \x20       put(helper());\n\
         \x20   }\n\
         }\n",
    )]);
    let file = "src/app/Out.java";
    let lines: Vec<u32> = calls
        .iter()
        .filter(|c| c.file == file && c.name == "put" && c.target.is_some())
        .map(|c| c.line)
        .collect();
    assert_eq!(lines, vec![10, 11], "{calls:#?}");
    let line_of = |line: u32, name: &str| call(&calls, file, line, name).target_line;
    assert_eq!(line_of(10, "put"), Some(5), "put(String): {calls:#?}");
    assert_eq!(line_of(11, "put"), Some(6), "put(int): {calls:#?}");
    assert_eq!(
        line_of(12, "add"),
        Some(8),
        "the most specific, add(Element): {calls:#?}"
    );
    assert_eq!(line_of(13, "add"), Some(7), "add(Node): {calls:#?}");
    // `helper()` is not defined: its type cannot be read.
    assert_unlinked(&calls, file, 14, "put", "ambiguous");
}

#[test]
fn varargs_take_any_number_of_arguments() {
    let calls = index(&[(
        "src/app/V.java",
        "package app;\n\
         class V {\n\
         \x20   void log(String format, Object... args) {}\n\
         \x20   void run() {\n\
         \x20       log(\"a\");\n\
         \x20       log(\"a\", 1, 2);\n\
         \x20   }\n\
         }\n",
    )]);
    assert_target(&calls, "src/app/V.java", 5, "log", "src/app/V.java:V.log");
    assert_target(&calls, "src/app/V.java", 6, "log", "src/app/V.java:V.log");
}

#[test]
fn a_constructor_is_chosen_like_a_method() {
    let calls = index(&[(
        "src/app/P.java",
        "package app;\n\
         class Point {\n\
         \x20   Point(int x) {}\n\
         \x20   Point(String s) {}\n\
         }\n\
         class Plain {}\n\
         class Main {\n\
         \x20   void run() {\n\
         \x20       new Point(1);\n\
         \x20       new Plain();\n\
         \x20   }\n\
         }\n",
    )]);
    let ctor = call(&calls, "src/app/P.java", 9, "Point");
    assert_eq!(
        ctor.target.as_deref(),
        Some("src/app/P.java:Point.Point"),
        "{ctor:?}"
    );
    assert_eq!(ctor.target_line, Some(3), "Point(int): {ctor:?}");
    assert_target(
        &calls,
        "src/app/P.java",
        10,
        "Plain",
        "src/app/P.java:Plain",
    );
}

// ---------------------------------------------------------------------------
// Nested, anonymous and enum bodies
// ---------------------------------------------------------------------------

#[test]
fn an_enum_constant_body_and_an_anonymous_class_see_their_supertype() {
    let calls = index(&[(
        "src/app/State.java",
        "package app;\n\
         enum State {\n\
         \x20   Start {\n\
         \x20       @Override void process() { helper(); }\n\
         \x20   };\n\
         \x20   abstract void process();\n\
         \x20   static void helper() {}\n\
         }\n\
         abstract class Task {\n\
         \x20   abstract void run();\n\
         \x20   void finish() {}\n\
         }\n\
         class Main {\n\
         \x20   void go(State s) {\n\
         \x20       s.process();\n\
         \x20       Task t = new Task() {\n\
         \x20           @Override void run() { finish(); }\n\
         \x20       };\n\
         \x20   }\n\
         }\n",
    )]);
    let file = "src/app/State.java";
    assert_target(&calls, file, 4, "helper", "src/app/State.java:State.helper");
    assert_target(
        &calls,
        file,
        15,
        "s.process",
        "src/app/State.java:State.process",
    );
    assert_target(&calls, file, 17, "finish", "src/app/State.java:Task.finish");
}

#[test]
fn a_nested_class_is_named_through_its_outer_class() {
    let calls = index(&[(
        "src/app/Outer.java",
        "package app;\n\
         class Outer {\n\
         \x20   static class Inner {\n\
         \x20       static void make() {}\n\
         \x20       void use() {}\n\
         \x20   }\n\
         }\n\
         class Main {\n\
         \x20   void run(Outer.Inner inner) {\n\
         \x20       Outer.Inner.make();\n\
         \x20       inner.use();\n\
         \x20   }\n\
         }\n",
    )]);
    let file = "src/app/Outer.java";
    assert_target(
        &calls,
        file,
        10,
        "Outer.Inner.make",
        "src/app/Outer.java:Outer.Inner.make",
    );
    assert_target(
        &calls,
        file,
        11,
        "inner.use",
        "src/app/Outer.java:Outer.Inner.use",
    );
}

#[test]
fn a_receiver_whose_type_cannot_be_read_is_unknown() {
    let calls = index(&[(
        "src/app/U.java",
        "package app;\n\
         class A { void go() {} }\n\
         class B { void go() {} }\n\
         class U {\n\
         \x20   void run(java.util.function.Supplier<A> s) {\n\
         \x20       s.get().go();\n\
         \x20       mystery().go();\n\
         \x20   }\n\
         }\n",
    )]);
    let c = call(&calls, "src/app/U.java", 7, "mystery().go");
    assert_eq!(c.target, None, "{c:?}");
    assert!(
        c.resolution == "unknown" || c.resolution == "ambiguous",
        "{c:?}"
    );
}

#[test]
fn a_value_of_a_bounded_type_parameter_has_the_members_of_its_bound() {
    let calls = index(&[(
        "src/app/Box.java",
        "package app;\n\
         class Node { String text() { return \"\"; } }\n\
         class Box<T extends Node> {\n\
         \x20   private T item;\n\
         \x20   String run() { return item.text(); }\n\
         }\n",
    )]);
    assert_target(
        &calls,
        "src/app/Box.java",
        5,
        "item.text",
        "src/app/Box.java:Node.text",
    );
}

#[test]
fn a_private_method_of_a_superclass_is_not_a_member() {
    let calls = index(&[(
        "src/app/A.java",
        "package app;\n\
         class Base {\n\
         \x20   private void step() {}\n\
         }\n\
         class Outer {\n\
         \x20   void step() {}\n\
         \x20   class Inner extends Base {\n\
         \x20       void run() { step(); }\n\
         \x20   }\n\
         }\n",
    )]);
    assert_target(
        &calls,
        "src/app/A.java",
        8,
        "step",
        "src/app/A.java:Outer.step",
    );
}

#[test]
fn overload_phases_are_tried_in_order() {
    let calls = index(&[(
        "src/app/Ph.java",
        "package app;\n\
         class Ph {\n\
         \x20   void f(long x) {}\n\
         \x20   void f(Integer x) {}\n\
         \x20   void g(Integer x) {}\n\
         \x20   void g(int... xs) {}\n\
         \x20   void run() {\n\
         \x20       f(1);\n\
         \x20       g(1);\n\
         \x20   }\n\
         }\n",
    )]);
    let file = "src/app/Ph.java";
    let line_of = |line: u32, name: &str| call(&calls, file, line, name).target_line;
    // Phase 1 (widening) is tried before phase 2 (boxing).
    assert_eq!(
        line_of(8, "f"),
        Some(3),
        "f(long) over f(Integer): {calls:#?}"
    );
    // Phase 2 (boxing) is tried before phase 3 (varargs).
    assert_eq!(
        line_of(9, "g"),
        Some(5),
        "g(Integer) over g(int...): {calls:#?}"
    );
}
