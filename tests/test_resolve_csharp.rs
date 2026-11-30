//! C# call resolution: every linked edge must rest on evidence.
//!
//! Each test indexes a few C# files written to a temp dir and checks which
//! definition each call site was linked to, or that it was left unlinked
//! with an honest label.

mod common;

use common::{assert_target, assert_unlinked, call, index};

// ---------------------------------------------------------------------------
// Names
// ---------------------------------------------------------------------------

#[test]
fn a_bare_call_reaches_the_class_its_base_and_the_namespace() {
    let calls = index(&[
        (
            "src/Base.cs",
            "namespace App\n\
             {\n\
             \x20   public class Base\n\
             \x20   {\n\
             \x20       protected void Inherited() { }\n\
             \x20   }\n\
             }\n",
        ),
        (
            "src/Main.cs",
            "namespace App;\n\
             public class Main : Base\n\
             {\n\
             \x20   void Own() { }\n\
             \x20   void Run()\n\
             \x20   {\n\
             \x20       Own();\n\
             \x20       Inherited();\n\
             \x20   }\n\
             }\n",
        ),
    ]);
    assert_target(&calls, "src/Main.cs", 7, "Own", "src/Main.cs:Main.Own");
    assert_eq!(
        call(&calls, "src/Main.cs", 7, "Own").resolution,
        "same_file"
    );
    assert_target(
        &calls,
        "src/Main.cs",
        8,
        "Inherited",
        "src/Base.cs:Base.Inherited",
    );
}

#[test]
fn a_type_of_another_namespace_needs_a_using() {
    let calls = index(&[
        (
            "src/Lib.cs",
            "namespace Lib { public class Tool { public void Use() { } } }\n\
             namespace Other { public class Tool { public void Use() { } } }\n",
        ),
        (
            "src/Main.cs",
            "using Lib;\n\
             namespace App.Inner\n\
             {\n\
             \x20   class Main\n\
             \x20   {\n\
             \x20       void Run(Tool tool) { tool.Use(); }\n\
             \x20   }\n\
             }\n",
        ),
        (
            "src/Nested.cs",
            "namespace Other\n\
             {\n\
             \x20   namespace Deeper\n\
             \x20   {\n\
             \x20       class User\n\
             \x20       {\n\
             \x20           void Run(Tool tool) { tool.Use(); }\n\
             \x20       }\n\
             \x20   }\n\
             }\n",
        ),
    ]);
    assert_target(&calls, "src/Main.cs", 6, "tool.Use", "src/Lib.cs:Tool.Use");
    // An enclosing namespace is in scope without a using.
    let nested = call(&calls, "src/Nested.cs", 7, "tool.Use");
    assert_eq!(
        nested.target.as_deref(),
        Some("src/Lib.cs:Tool.Use"),
        "{nested:?}"
    );
    assert_eq!(nested.target_line, Some(2), "Other.Tool: {nested:?}");
}

// ---------------------------------------------------------------------------
// Receivers
// ---------------------------------------------------------------------------

#[test]
fn a_receiver_is_typed_by_its_declaration() {
    let calls = index(&[(
        "src/A.cs",
        "namespace App\n\
         {\n\
         \x20   class Node\n\
         \x20   {\n\
         \x20       public string Text() => \"\";\n\
         \x20       public Node Parent { get; set; }\n\
         \x20   }\n\
         \x20   class Main\n\
         \x20   {\n\
         \x20       private Node field;\n\
         \x20       private Node Prop { get; }\n\
         \x20       void Run(Node param, System.Collections.Generic.Dictionary<string, Node> map)\n\
         \x20       {\n\
         \x20           var made = new Node();\n\
         \x20           param.Text();\n\
         \x20           made.Text();\n\
         \x20           field.Text();\n\
         \x20           Prop.Parent.Text();\n\
         \x20           field?.Text();\n\
         \x20           if (map.TryGetValue(\"a\", out var found)) { }\n\
         \x20           if (param is Node n) { n.Text(); }\n\
         \x20       }\n\
         \x20   }\n\
         }\n",
    )]);
    let text = "src/A.cs:Node.Text";
    assert_target(&calls, "src/A.cs", 15, "param.Text", text);
    assert_target(&calls, "src/A.cs", 16, "made.Text", text);
    assert_target(&calls, "src/A.cs", 17, "field.Text", text);
    assert_target(&calls, "src/A.cs", 18, "Prop.Parent.Text", text);
    assert_target(&calls, "src/A.cs", 19, "field?.Text", text);
    assert_target(&calls, "src/A.cs", 21, "n.Text", text);
    assert_unlinked(&calls, "src/A.cs", 20, "map.TryGetValue", "external");
}

#[test]
fn collections_give_their_elements() {
    let calls = index(&[(
        "src/A.cs",
        "using System.Collections.Generic;\n\
         using System.Linq;\n\
         class Item { public void Show() { } }\n\
         class Main\n\
         {\n\
         \x20   void Run(List<Item> items, IDictionary<string, Item> byName)\n\
         \x20   {\n\
         \x20       items[0].Show();\n\
         \x20       byName[\"a\"].Show();\n\
         \x20       items.First().Show();\n\
         \x20       foreach (var item in items) { item.Show(); }\n\
         \x20   }\n\
         }\n",
    )]);
    let show = "src/A.cs:Item.Show";
    assert_target(&calls, "src/A.cs", 8, "items[0].Show", show);
    assert_target(&calls, "src/A.cs", 9, "byName[\"a\"].Show", show);
    assert_target(&calls, "src/A.cs", 10, "items.First().Show", show);
    assert_target(&calls, "src/A.cs", 11, "item.Show", show);
}

#[test]
fn base_and_this_name_the_class_and_its_base() {
    let calls = index(&[(
        "src/A.cs",
        "class Base { public virtual void Step() { } }\n\
         class A : Base\n\
         {\n\
         \x20   public override void Step()\n\
         \x20   {\n\
         \x20       base.Step();\n\
         \x20       this.Other();\n\
         \x20   }\n\
         \x20   void Other() { }\n\
         }\n",
    )]);
    assert_target(&calls, "src/A.cs", 6, "base.Step", "src/A.cs:Base.Step");
    assert_target(&calls, "src/A.cs", 7, "this.Other", "src/A.cs:A.Other");
}

#[test]
fn a_partial_class_has_the_members_of_every_part() {
    let calls = index(&[
        (
            "src/A.cs",
            "namespace App { partial class Worker { void Run() { Help(); } } }\n",
        ),
        (
            "src/B.cs",
            "namespace App { partial class Worker { void Help() { } } }\n",
        ),
    ]);
    assert_target(&calls, "src/A.cs", 1, "Help", "src/B.cs:Worker.Help");
}

#[test]
fn a_call_through_an_interface_is_the_interface_method() {
    let calls = index(&[(
        "src/A.cs",
        "interface IShape { void Draw(); }\n\
         class Circle : IShape\n\
         {\n\
         \x20   public void Draw() { }\n\
         \x20   void IShapeOnly() { }\n\
         }\n\
         class Main\n\
         {\n\
         \x20   void Run(IShape shape, Circle circle)\n\
         \x20   {\n\
         \x20       shape.Draw();\n\
         \x20       circle.Draw();\n\
         \x20   }\n\
         }\n",
    )]);
    assert_target(&calls, "src/A.cs", 11, "shape.Draw", "src/A.cs:IShape.Draw");
    assert_target(
        &calls,
        "src/A.cs",
        12,
        "circle.Draw",
        "src/A.cs:Circle.Draw",
    );
}

#[test]
fn a_library_receiver_is_external_and_a_delegate_is_local() {
    let calls = index(&[(
        "src/A.cs",
        "using System;\n\
         class A\n\
         {\n\
         \x20   private Action<int> callback;\n\
         \x20   int Length() => 0;\n\
         \x20   void Run(string s)\n\
         \x20   {\n\
         \x20       s.Trim();\n\
         \x20       Console.WriteLine(s);\n\
         \x20       callback(1);\n\
         \x20       Func<int> f = () => 1;\n\
         \x20       f();\n\
         \x20   }\n\
         }\n",
    )]);
    assert_unlinked(&calls, "src/A.cs", 8, "s.Trim", "external");
    assert_unlinked(&calls, "src/A.cs", 9, "Console.WriteLine", "external");
    assert_unlinked(&calls, "src/A.cs", 10, "callback", "local");
    assert_unlinked(&calls, "src/A.cs", 12, "f", "local");
}

// ---------------------------------------------------------------------------
// Overloads and extension methods
// ---------------------------------------------------------------------------

#[test]
fn an_overload_is_chosen_on_types_names_defaults_and_params() {
    let calls = index(&[(
        "src/A.cs",
        "class A\n\
         {\n\
         \x20   void Put(string s) { }\n\
         \x20   void Put(int i) { }\n\
         \x20   void Opt(int a, int b = 2) { }\n\
         \x20   void Log(string format, params object[] args) { }\n\
         \x20   void Named(int first, string second) { }\n\
         \x20   void Run()\n\
         \x20   {\n\
         \x20       Put(\"x\");\n\
         \x20       Put(1);\n\
         \x20       Opt(1);\n\
         \x20       Log(\"a\", 1, 2);\n\
         \x20       Named(second: \"b\", first: 1);\n\
         \x20   }\n\
         }\n",
    )]);
    let line_of = |line: u32, name: &str| call(&calls, "src/A.cs", line, name).target_line;
    assert_eq!(line_of(10, "Put"), Some(3), "{calls:#?}");
    assert_eq!(line_of(11, "Put"), Some(4), "{calls:#?}");
    assert_eq!(line_of(12, "Opt"), Some(5), "{calls:#?}");
    assert_eq!(line_of(13, "Log"), Some(6), "{calls:#?}");
    assert_eq!(line_of(14, "Named"), Some(7), "{calls:#?}");
}

#[test]
fn an_extension_method_is_reached_when_the_type_has_no_such_member() {
    let calls = index(&[(
        "src/A.cs",
        "namespace App\n\
         {\n\
         \x20   static class TextExtensions\n\
         \x20   {\n\
         \x20       public static string Shout(this string s) => s;\n\
         \x20       public static void Twice(this Node n) { }\n\
         \x20   }\n\
         \x20   class Node { public void Twice() { } }\n\
         \x20   class Main\n\
         \x20   {\n\
         \x20       void Run(string s, Node node)\n\
         \x20       {\n\
         \x20           s.Shout();\n\
         \x20           node.Twice();\n\
         \x20       }\n\
         \x20   }\n\
         }\n",
    )]);
    assert_target(
        &calls,
        "src/A.cs",
        13,
        "s.Shout",
        "src/A.cs:TextExtensions.Shout",
    );
    // An instance method wins over an extension method.
    assert_target(&calls, "src/A.cs", 14, "node.Twice", "src/A.cs:Node.Twice");
}

#[test]
fn an_explicit_interface_implementation_is_not_a_member_of_the_class() {
    let calls = index(&[(
        "src/A.cs",
        "interface IRun { void Go(); }\n\
         class Runner : IRun\n\
         {\n\
         \x20   void IRun.Go() { }\n\
         \x20   void Use(Runner r, IRun i)\n\
         \x20   {\n\
         \x20       i.Go();\n\
         \x20   }\n\
         }\n",
    )]);
    assert_target(&calls, "src/A.cs", 7, "i.Go", "src/A.cs:IRun.Go");
}

#[test]
fn a_constructor_is_chosen_like_a_method() {
    let calls = index(&[(
        "src/A.cs",
        "class Point\n\
         {\n\
         \x20   public Point(int x) { }\n\
         \x20   public Point(string s) { }\n\
         }\n\
         class Plain { }\n\
         class Main\n\
         {\n\
         \x20   void Run()\n\
         \x20   {\n\
         \x20       new Point(\"a\");\n\
         \x20       new Plain();\n\
         \x20   }\n\
         }\n",
    )]);
    let ctor = call(&calls, "src/A.cs", 11, "Point");
    assert_eq!(
        ctor.target.as_deref(),
        Some("src/A.cs:Point.Point"),
        "{ctor:?}"
    );
    assert_eq!(ctor.target_line, Some(4), "Point(string): {ctor:?}");
    assert_target(&calls, "src/A.cs", 12, "Plain", "src/A.cs:Plain");
}

// ---------------------------------------------------------------------------
// What YamlDotNet's first run found
// ---------------------------------------------------------------------------

#[test]
fn a_value_of_a_constrained_type_parameter_has_the_members_of_its_bound() {
    let calls = index(&[(
        "src/A.cs",
        "interface IBuffer { char Peek(int offset); }\n\
         class Analyzer<TBuffer> where TBuffer : class, IBuffer\n\
         {\n\
         \x20   private readonly TBuffer buffer;\n\
         \x20   char First() { return buffer.Peek(0); }\n\
         }\n",
    )]);
    assert_target(
        &calls,
        "src/A.cs",
        5,
        "buffer.Peek",
        "src/A.cs:IBuffer.Peek",
    );
}

#[test]
fn a_name_bound_by_deconstruction_is_not_taken_for_a_library_type() {
    let calls = index(&[(
        "src/A.cs",
        "class Inspector { public string Name() => \"\"; }\n\
         class Other { public string Name() => \"\"; }\n\
         class A\n\
         {\n\
         \x20   string Run((int, Inspector) context)\n\
         \x20   {\n\
         \x20       var (count, inspector) = context;\n\
         \x20       return inspector.Name();\n\
         \x20   }\n\
         }\n",
    )]);
    let c = call(&calls, "src/A.cs", 8, "inspector.Name");
    assert_eq!(c.target, None, "{c:?}");
    assert_ne!(c.resolution, "external", "{c:?}");
}

#[test]
fn a_qualified_name_starts_in_the_enclosing_namespaces() {
    let calls = index(&[
        (
            "src/Factories.cs",
            "namespace Lib.Serialization.Factories\n\
             {\n\
             \x20   public class Factory { public bool IsReady() => true; }\n\
             }\n",
        ),
        (
            "src/User.cs",
            "namespace Lib.Serialization.Users\n\
             {\n\
             \x20   class User\n\
             \x20   {\n\
             \x20       private readonly Factories.Factory factory;\n\
             \x20       bool Run() { return factory.IsReady(); }\n\
             \x20   }\n\
             }\n",
        ),
    ]);
    assert_target(
        &calls,
        "src/User.cs",
        6,
        "factory.IsReady",
        "src/Factories.cs:Factory.IsReady",
    );
}

#[test]
fn an_extension_is_not_linked_where_the_library_type_has_a_method_of_that_name() {
    let calls = index(&[(
        "src/A.cs",
        "using System;\n\
         namespace App\n\
         {\n\
         \x20   static class Polyfills\n\
         \x20   {\n\
         \x20       public static bool Contains(this string s, char c) => false;\n\
         \x20       public static object[] GetProperties(this Type t) => null;\n\
         \x20       public static string Shout(this string s) => s;\n\
         \x20   }\n\
         \x20   class A\n\
         \x20   {\n\
         \x20       void Run(string s, Type t)\n\
         \x20       {\n\
         \x20           s.Contains('a');\n\
         \x20           t.GetProperties();\n\
         \x20           s.Shout();\n\
         \x20       }\n\
         \x20   }\n\
         }\n",
    )]);
    // Whether `string.Contains` and `Type.GetProperties` take these
    // arguments is not known here.
    assert_unlinked(&calls, "src/A.cs", 14, "s.Contains", "unknown");
    assert_unlinked(&calls, "src/A.cs", 15, "t.GetProperties", "unknown");
    assert_target(
        &calls,
        "src/A.cs",
        16,
        "s.Shout",
        "src/A.cs:Polyfills.Shout",
    );
}
