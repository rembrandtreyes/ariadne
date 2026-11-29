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

#[test]
fn calls_inside_assignment_targets_are_recorded() {
    // `d[f(x)] = v` calls `f`; so does `g().attr = v`. Calls written on
    // the left of `=` used to be dropped.
    let calls = index(&[(
        "store.py",
        "def key_for(name):\n\
         \x20   return name\n\
         \n\
         def make():\n\
         \x20   return {}\n\
         \n\
         class Store:\n\
         \x20   def __init__(self):\n\
         \x20       self.items = {}\n\
         \n\
         \x20   def put(self, name, value):\n\
         \x20       self.items[key_for(name)] = value\n\
         \x20       make()[name] = value\n\
         \x20       make().attr = value\n\
         \x20       self.items[key_for(name)] += value\n",
    )]);
    assert_target(&calls, "store.py", 12, "key_for", "store.py:key_for");
    assert_target(&calls, "store.py", 13, "make", "store.py:make");
    assert_target(&calls, "store.py", 14, "make", "store.py:make");
    assert_target(&calls, "store.py", 15, "key_for", "store.py:key_for");
}

#[test]
fn a_type_alias_stands_for_the_type_it_names() {
    // `Body: TypeAlias = A | B` makes `Body` mean `A | B`. Read as a value
    // of type `TypeAlias`, every method called through it was labelled
    // external.
    let calls = index(&[
        (
            "pkg/_types.py",
            "from typing import Protocol, TypeAlias\n\
             \n\
             class SupportsRead(Protocol):\n\
             \x20   def read(self) -> bytes: ...\n\
             \n\
             class Reader:\n\
             \x20   def read(self) -> bytes:\n\
             \x20       return b''\n\
             \n\
             Body: TypeAlias = bytes | str | SupportsRead | None\n\
             Source: TypeAlias = Reader\n\
             MaybeReader: TypeAlias = Reader | None\n",
        ),
        (
            "pkg/models.py",
            "from . import _types as _t\n\
             \n\
             class Prepared:\n\
             \x20   body: _t.Body\n\
             \x20   source: _t.Source\n\
             \x20   reader: _t.MaybeReader\n\
             \n\
             def use(p: Prepared):\n\
             \x20   p.body.read()\n\
             \x20   p.source.read()\n\
             \x20   p.reader.read()\n\
             \x20   _t.Source().read()\n",
        ),
        ("pkg/__init__.py", ""),
    ]);
    // In-repo and outside types in one union: not provably either.
    assert_unlinked(&calls, "pkg/models.py", 9, "p.body.read", "ambiguous");
    assert_target(
        &calls,
        "pkg/models.py",
        10,
        "p.source.read",
        "pkg/_types.py:Reader.read",
    );
    assert_target(
        &calls,
        "pkg/models.py",
        11,
        "p.reader.read",
        "pkg/_types.py:Reader.read",
    );
    // An alias of one class is still that class when called.
    assert_target(
        &calls,
        "pkg/models.py",
        12,
        "_t.Source().read",
        "pkg/_types.py:Reader.read",
    );
}

#[test]
fn with_binds_what_the_context_manager_enters() {
    // `with f() as x` binds what `__enter__` returns. For a
    // `@contextmanager` generator that is the yielded value, not the
    // iterator the function is annotated with.
    let calls = index(&[(
        "cm.py",
        "import contextlib\n\
         import typing\n\
         \n\
         class Response:\n\
         \x20   def read(self) -> bytes:\n\
         \x20       return b''\n\
         \n\
         class Session:\n\
         \x20   def __enter__(self) -> 'Session':\n\
         \x20       return self\n\
         \x20   def __exit__(self, *args):\n\
         \x20       pass\n\
         \x20   def send(self) -> Response:\n\
         \x20       return Response()\n\
         \n\
         class Plain:\n\
         \x20   def close(self):\n\
         \x20       pass\n\
         \n\
         @contextlib.contextmanager\n\
         def stream() -> typing.Iterator[Response]:\n\
         \x20   yield Response()\n\
         \n\
         def use():\n\
         \x20   with stream() as response:\n\
         \x20       response.read()\n\
         \x20   with Session() as session:\n\
         \x20       session.send()\n\
         \x20   with Plain() as plain:\n\
         \x20       plain.close()\n",
    )]);
    assert_target(&calls, "cm.py", 26, "response.read", "cm.py:Response.read");
    assert_target(&calls, "cm.py", 28, "session.send", "cm.py:Session.send");
    // `Plain` defines no `__enter__`, so what `plain` holds is not known.
    assert_unlinked(&calls, "cm.py", 30, "plain.close", "unknown");
}

#[test]
fn a_value_annotated_any_is_unknown_not_external() {
    let calls = index(&[(
        "eq.py",
        "import typing\n\
         \n\
         class Params:\n\
         \x20   def items(self):\n\
         \x20       return []\n\
         \x20   def same(self, other: typing.Any, thing: object) -> bool:\n\
         \x20       return self.items() == other.items() or thing.items()\n",
    )]);
    assert_target(&calls, "eq.py", 7, "self.items", "eq.py:Params.items");
    assert_unlinked(&calls, "eq.py", 7, "other.items", "unknown");
    assert_unlinked(&calls, "eq.py", 7, "thing.items", "unknown");
}

#[test]
fn a_method_returning_the_type_of_self_returns_the_receiver() {
    // `def __enter__(self: T) -> T` is the pre-`Self` way to say "returns
    // this object".
    let calls = index(&[(
        "client.py",
        "import typing\n\
         \n\
         T = typing.TypeVar('T', bound='Client')\n\
         \n\
         class Client:\n\
         \x20   def __enter__(self: T) -> T:\n\
         \x20       return self\n\
         \x20   def __exit__(self, *args):\n\
         \x20       pass\n\
         \x20   def request(self):\n\
         \x20       pass\n\
         \n\
         def get():\n\
         \x20   with Client() as client:\n\
         \x20       return client.request()\n",
    )]);
    assert_target(
        &calls,
        "client.py",
        15,
        "client.request",
        "client.py:Client.request",
    );
}
