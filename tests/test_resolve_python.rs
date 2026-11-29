//! Python call resolution: links rest on scope, imports and receiver types.

mod common;

use common::{assert_target, assert_unlinked, call, index};

#[test]
fn absolute_import_of_a_sibling_module_resolves() {
    // The parser cannot tell `utils` from an installed package; the file
    // tree can. This import used to be marked external.
    let calls = index(&[
        (
            "main.py",
            "from utils import helper\n\ndef greet(name):\n    return helper(name)\n",
        ),
        ("utils.py", "def helper(text):\n    return text\n"),
    ]);
    assert_target(&calls, "main.py", 4, "helper", "utils.py:helper");
}

#[test]
fn bare_name_in_another_file_is_not_linked_without_an_import() {
    let calls = index(&[
        ("a.py", "def helper():\n    pass\n"),
        ("b.py", "def caller():\n    helper()\n"),
    ]);
    assert_unlinked(&calls, "b.py", 2, "helper", "unknown");
}

#[test]
fn package_reexports_and_module_attributes() {
    let calls = index(&[
        (
            "pkg/__init__.py",
            "from .core import make as make\nfrom . import tools\n",
        ),
        ("pkg/core.py", "def make():\n    return 1\n"),
        ("pkg/tools.py", "def tidy():\n    pass\n"),
        (
            "app.py",
            "import pkg\nimport pkg.tools as t\nfrom pkg import make\n\n\
             def run():\n    make()\n    pkg.make()\n    pkg.tools.tidy()\n    t.tidy()\n",
        ),
    ]);
    assert_target(&calls, "app.py", 6, "make", "pkg/core.py:make");
    assert_target(&calls, "app.py", 7, "pkg.make", "pkg/core.py:make");
    assert_target(&calls, "app.py", 8, "pkg.tools.tidy", "pkg/tools.py:tidy");
    assert_target(&calls, "app.py", 9, "t.tidy", "pkg/tools.py:tidy");
}

#[test]
fn methods_resolve_through_self_and_base_classes() {
    let calls = index(&[(
        "shapes.py",
        "class Base:\n\
         \x20   def area(self):\n\
         \x20       return 0\n\
         \x20   def describe(self):\n\
         \x20       return self.area()\n\
         \n\
         class Square(Base):\n\
         \x20   def area(self):\n\
         \x20       return 4\n\
         \x20   def twice(self):\n\
         \x20       return self.area() + super().area() + self.describe()\n",
    )]);
    assert_target(&calls, "shapes.py", 5, "self.area", "shapes.py:Base.area");
    let on_line_11: Vec<_> = calls.iter().filter(|c| c.line == 11).collect();
    let targets: Vec<Option<&str>> = on_line_11.iter().map(|c| c.target.as_deref()).collect();
    assert_eq!(
        targets,
        vec![
            Some("shapes.py:Square.area"),
            Some("shapes.py:Base.area"),
            Some("shapes.py:Base.describe"),
        ],
        "self → own override, super() → the base, inherited method → the base: {on_line_11:?}"
    );
}

#[test]
fn receiver_types_from_annotations_constructors_and_fields() {
    let calls = index(&[(
        "svc.py",
        "class Db:\n\
         \x20   def query(self) -> \"Row\":\n\
         \x20       return Row()\n\
         \n\
         class Row:\n\
         \x20   def id(self):\n\
         \x20       return 1\n\
         \n\
         class App:\n\
         \x20   def __init__(self, db: Db):\n\
         \x20       self.db = db\n\
         \x20       self.cache = Db()\n\
         \x20   def run(self):\n\
         \x20       return self.db.query().id() + self.cache.query().id()\n\
         \n\
         def use(app: App, rows: list[Row]):\n\
         \x20   db = Db()\n\
         \x20   db.query()\n\
         \x20   for row in rows:\n\
         \x20       row.id()\n\
         \x20   app.run()\n",
    )]);
    for c in calls
        .iter()
        .filter(|c| c.line == 14 && c.name.ends_with("query"))
    {
        assert_eq!(c.target.as_deref(), Some("svc.py:Db.query"), "{c:?}");
    }
    for c in calls
        .iter()
        .filter(|c| c.line == 14 && c.name.ends_with("id"))
    {
        assert_eq!(c.target.as_deref(), Some("svc.py:Row.id"), "{c:?}");
    }
    assert_target(&calls, "svc.py", 18, "db.query", "svc.py:Db.query");
    assert_target(&calls, "svc.py", 20, "row.id", "svc.py:Row.id");
    assert_target(&calls, "svc.py", 21, "app.run", "svc.py:App.run");
}

#[test]
fn method_on_an_untyped_parameter_is_not_linked_by_name() {
    let calls = index(&[(
        "svc.py",
        "class Store:\n\
         \x20   def get(self, key):\n\
         \x20       return key\n\
         \n\
         def read(client):\n\
         \x20   return client.get('/')\n",
    )]);
    assert_unlinked(&calls, "svc.py", 6, "client.get", "unknown");
}

#[test]
fn call_through_a_variable_is_not_linked_to_what_it_holds() {
    // `session_class` is an attribute holding a class. The call names the
    // attribute; the compiler does too.
    let calls = index(&[(
        "svc.py",
        "class Session:\n\
         \x20   pass\n\
         \n\
         class Interface:\n\
         \x20   session_class = Session\n\
         \x20   def open(self):\n\
         \x20       return self.session_class()\n",
    )]);
    assert_unlinked(&calls, "svc.py", 7, "self.session_class", "local");
}

#[test]
fn declared_attribute_type_outranks_an_assignment_in_a_subclass() {
    let calls = index(&[(
        "svc.py",
        "class Group:\n\
         \x20   def command(self):\n\
         \x20       pass\n\
         \n\
         class AppGroup(Group):\n\
         \x20   def command(self):\n\
         \x20       pass\n\
         \n\
         class Scaffold:\n\
         \x20   cli: Group\n\
         \n\
         class Blueprint(Scaffold):\n\
         \x20   def __init__(self):\n\
         \x20       self.cli = AppGroup()\n\
         \n\
         def register(bp: Blueprint):\n\
         \x20   bp.cli.command()\n",
    )]);
    assert_target(
        &calls,
        "svc.py",
        17,
        "bp.cli.command",
        "svc.py:Group.command",
    );
}

#[test]
fn nested_and_module_level_calls_are_recorded() {
    // Calls inside call arguments and calls at module level used to be
    // dropped by the parser.
    let calls = index(&[(
        "app.py",
        "def inner():\n    return 1\n\ndef outer(x):\n    return x\n\nresult = outer(inner())\n",
    )]);
    assert_target(&calls, "app.py", 7, "outer", "app.py:outer");
    let nested = call(&calls, "app.py", 7, "inner");
    assert_eq!(nested.target.as_deref(), Some("app.py:inner"));
    assert_eq!(nested.caller, "<module>");
}
