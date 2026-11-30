//! Go call resolution: package scope, imports through the module path,
//! receiver types from declarations, struct fields, `:=`, method sets and
//! embedding.

mod common;

use common::{assert_target, assert_unlinked, call, index};

const GO_MOD: (&str, &str) = ("go.mod", "module example.com/app\n\ngo 1.22\n");

#[test]
fn a_package_spans_its_directory_and_its_test_files() {
    let calls = index(&[
        GO_MOD,
        (
            "cmd/args.go",
            "package cmd\n\nfunc NoArgs() error { return check() }\n\nfunc check() error { return nil }\n",
        ),
        (
            "cmd/args_test.go",
            "package cmd\n\nimport \"testing\"\n\nfunc TestNoArgs(t *testing.T) {\n\tNoArgs()\n\tt.Fatal()\n}\n",
        ),
    ]);
    assert_target(&calls, "cmd/args.go", 3, "check", "cmd/args.go:check");
    assert_eq!(
        call(&calls, "cmd/args.go", 3, "check").resolution,
        "same_file"
    );
    assert_target(
        &calls,
        "cmd/args_test.go",
        6,
        "NoArgs",
        "cmd/args.go:NoArgs",
    );
    assert_eq!(
        call(&calls, "cmd/args_test.go", 6, "NoArgs").resolution,
        "scope"
    );
    assert_unlinked(&calls, "cmd/args_test.go", 7, "t.Fatal", "external");
}

#[test]
fn an_import_of_the_module_names_a_package_of_the_repository() {
    let calls = index(&[
        GO_MOD,
        (
            "lib/lib.go",
            "package lib\n\nfunc Build() *Thing { return &Thing{} }\n\n\
             type Thing struct{}\n\nfunc (t *Thing) Run() {}\n",
        ),
        (
            "lib/lib_test.go",
            "package lib_test\n\nimport (\n\t\"testing\"\n\n\t\"example.com/app/lib\"\n)\n\n\
             func TestBuild(t *testing.T) {\n\tlib.Build().Run()\n}\n",
        ),
        (
            "main.go",
            "package main\n\nimport (\n\t\"fmt\"\n\n\tl \"example.com/app/lib\"\n)\n\n\
             func main() {\n\tthing := l.Build()\n\tthing.Run()\n\tfmt.Println(thing)\n}\n",
        ),
    ]);
    assert_target(
        &calls,
        "lib/lib_test.go",
        10,
        "lib.Build",
        "lib/lib.go:Build",
    );
    assert_target(
        &calls,
        "lib/lib_test.go",
        10,
        "lib.Build().Run",
        "lib/lib.go:(t *Thing).Run",
    );
    assert_target(&calls, "main.go", 10, "l.Build", "lib/lib.go:Build");
    assert_target(
        &calls,
        "main.go",
        11,
        "thing.Run",
        "lib/lib.go:(t *Thing).Run",
    );
    assert_unlinked(&calls, "main.go", 12, "fmt.Println", "external");
}

#[test]
fn receiver_types_come_from_declarations() {
    let calls = index(&[
        GO_MOD,
        (
            "app/cmd.go",
            "package app\n\n\
             type Command struct {\n\tparent *Command\n\tname string\n}\n\n\
             type Flags struct{}\n\n\
             func (f *Flags) Parse() {}\n\n\
             func NewCommand() (*Command, error) { return &Command{}, nil }\n\n\
             func (c *Command) Root() *Command { return c.parent.Root() }\n\n\
             func (c *Command) Flags() *Flags { return &Flags{} }\n\n\
             func (c *Command) Name() string { return c.name }\n\n\
             func use(c *Command) {\n\
             \tc.Flags().Parse()\n\
             \tvar other Command\n\
             \tother.Name()\n\
             \tmade := &Command{}\n\
             \tmade.Root().Name()\n\
             \tcmd, err := NewCommand()\n\
             \tcmd.Name()\n\
             \t_ = err\n\
             }\n",
        ),
    ]);
    let root = "app/cmd.go:(c *Command).Root";
    let name = "app/cmd.go:(c *Command).Name";
    assert_target(&calls, "app/cmd.go", 14, "c.parent.Root", root);
    assert_target(
        &calls,
        "app/cmd.go",
        21,
        "c.Flags",
        "app/cmd.go:(c *Command).Flags",
    );
    assert_target(
        &calls,
        "app/cmd.go",
        21,
        "c.Flags().Parse",
        "app/cmd.go:(f *Flags).Parse",
    );
    assert_target(&calls, "app/cmd.go", 23, "other.Name", name);
    assert_target(&calls, "app/cmd.go", 25, "made.Root", root);
    assert_target(&calls, "app/cmd.go", 25, "made.Root().Name", name);
    assert_target(
        &calls,
        "app/cmd.go",
        26,
        "NewCommand",
        "app/cmd.go:NewCommand",
    );
    assert_target(&calls, "app/cmd.go", 27, "cmd.Name", name);
}

#[test]
fn a_method_promoted_from_an_embedded_field() {
    let calls = index(&[
        GO_MOD,
        (
            "w/w.go",
            "package w\n\n\
             type Base struct{}\n\nfunc (b *Base) Hello() {}\n\n\
             type Other struct{}\n\nfunc (o Other) Hello() {}\n\n\
             type Wrap struct {\n\t*Base\n}\n\n\
             type Both struct {\n\tBase\n\tOther\n}\n\n\
             type Shadow struct {\n\tBase\n}\n\nfunc (s Shadow) Hello() {}\n\n\
             func use(x Wrap, y Both, z Shadow) {\n\tx.Hello()\n\ty.Hello()\n\tz.Hello()\n}\n",
        ),
    ]);
    assert_target(&calls, "w/w.go", 27, "x.Hello", "w/w.go:(b *Base).Hello");
    // Two embedded fields at the same depth: the selector is ambiguous.
    assert_unlinked(&calls, "w/w.go", 28, "y.Hello", "ambiguous");
    // A method of the type itself hides the promoted one.
    assert_target(&calls, "w/w.go", 29, "z.Hello", "w/w.go:(s Shadow).Hello");
}

#[test]
fn an_interface_value_calls_the_interface_method() {
    let calls = index(&[
        GO_MOD,
        (
            "s/s.go",
            "package s\n\n\
             type Named interface {\n\tName() string\n}\n\n\
             type Shape interface {\n\tNamed\n\tArea() float64\n}\n\n\
             type Square struct{}\n\nfunc (q Square) Area() float64 { return 1 }\n\n\
             func (q Square) Name() string { return \"sq\" }\n\n\
             func use(s Shape) {\n\ts.Area()\n\ts.Name()\n}\n",
        ),
    ]);
    assert_target(&calls, "s/s.go", 19, "s.Area", "s/s.go:Shape.Area");
    assert_target(&calls, "s/s.go", 20, "s.Name", "s/s.go:Named.Name");
}

#[test]
fn a_function_value_is_called_through_a_variable_or_field() {
    let calls = index(&[
        GO_MOD,
        (
            "f/f.go",
            "package f\n\n\
             type Command struct {\n\tRun func(args []string)\n}\n\n\
             func Run(args []string) {}\n\n\
             func use(c *Command, hook func()) {\n\
             \tc.Run(nil)\n\
             \thook()\n\
             \tdone := func() {}\n\
             \tdone()\n\
             }\n",
        ),
    ]);
    assert_unlinked(&calls, "f/f.go", 10, "c.Run", "local");
    assert_unlinked(&calls, "f/f.go", 11, "hook", "local");
    assert_unlinked(&calls, "f/f.go", 13, "done", "local");
}

#[test]
fn loops_switches_and_assertions_bind_typed_values() {
    let calls = index(&[
        GO_MOD,
        (
            "l/l.go",
            "package l\n\n\
             type Item struct{}\n\nfunc (i *Item) Done() {}\n\n\
             type Group struct {\n\titems []*Item\n\tbyName map[string]*Item\n}\n\n\
             func use(g *Group, v interface{}) {\n\
             \tfor _, it := range g.items {\n\t\tit.Done()\n\t}\n\
             \tfor name, it := range g.byName {\n\t\tit.Done()\n\t\t_ = name\n\t}\n\
             \tg.items[0].Done()\n\
             \tswitch x := v.(type) {\n\tcase *Item:\n\t\tx.Done()\n\t}\n\
             \tv.(*Item).Done()\n\
             \tif it, ok := v.(*Item); ok {\n\t\tit.Done()\n\t}\n\
             }\n",
        ),
    ]);
    let done = "l/l.go:(i *Item).Done";
    assert_target(&calls, "l/l.go", 14, "it.Done", done);
    assert_target(&calls, "l/l.go", 17, "it.Done", done);
    assert_target(&calls, "l/l.go", 20, "g.items[0].Done", done);
    assert_target(&calls, "l/l.go", 23, "x.Done", done);
    assert_target(&calls, "l/l.go", 25, "v.(*Item).Done", done);
    assert_target(&calls, "l/l.go", 27, "it.Done", done);
}

#[test]
fn builtins_and_conversions_are_not_calls_of_the_repository() {
    let calls = index(&[
        GO_MOD,
        (
            "b/b.go",
            "package b\n\n\
             type Name string\n\n\
             func use(xs []int) int {\n\
             \txs = append(xs, len(xs))\n\
             \t_ = Name(\"x\")\n\
             \treturn len(xs)\n\
             }\n",
        ),
        (
            "c/c.go",
            "package c\n\nfunc len(x []int) int { return 0 }\n\nfunc use() int { return len(nil) }\n",
        ),
    ]);
    assert_unlinked(&calls, "b/b.go", 6, "append", "builtin");
    assert_unlinked(&calls, "b/b.go", 6, "len", "builtin");
    assert_unlinked(&calls, "b/b.go", 7, "Name", "constructor");
    // A package may declare a name the universe also has.
    assert_target(&calls, "c/c.go", 5, "len", "c/c.go:len");
}

#[test]
fn a_function_declared_once_per_platform_is_ambiguous() {
    let calls = index(&[
        GO_MOD,
        (
            "p/hook_unix.go",
            "//go:build !windows\n\npackage p\n\nfunc preExec() {}\n",
        ),
        (
            "p/hook_windows.go",
            "//go:build windows\n\npackage p\n\nfunc preExec() {}\n",
        ),
        ("p/p.go", "package p\n\nfunc Run() { preExec() }\n"),
    ]);
    assert_unlinked(&calls, "p/p.go", 3, "preExec", "ambiguous");
}

#[test]
fn calls_in_closures_belong_to_the_function_and_initialisers_to_the_file() {
    let calls = index(&[
        GO_MOD,
        (
            "k/k.go",
            "package k\n\n\
             var defaultName = compute()\n\n\
             func compute() string { return \"x\" }\n\n\
             func Run() {\n\tgo func() {\n\t\tcompute()\n\t}()\n}\n",
        ),
    ]);
    let init = call(&calls, "k/k.go", 3, "compute");
    assert_eq!(init.target.as_deref(), Some("k/k.go:compute"), "{init:?}");
    assert_eq!(init.caller, "<module>", "{init:?}");
    let inner = call(&calls, "k/k.go", 9, "compute");
    assert_eq!(inner.target.as_deref(), Some("k/k.go:compute"), "{inner:?}");
    assert_eq!(inner.caller, "Run", "{inner:?}");
}

#[test]
fn generic_functions_and_methods_of_generic_types() {
    let calls = index(&[
        GO_MOD,
        (
            "g/g.go",
            "package g\n\n\
             func Map[T any](xs []T, f func(T) T) []T { return xs }\n\n\
             type List[T any] struct {\n\titems []T\n}\n\n\
             func (l *List[T]) Push(v T) {}\n\n\
             func use() {\n\
             \tMap[int](nil, nil)\n\
             \tMap([]int{1}, nil)\n\
             \tl := &List[int]{}\n\
             \tl.Push(1)\n\
             }\n",
        ),
    ]);
    assert_target(&calls, "g/g.go", 12, "Map", "g/g.go:Map");
    assert_target(&calls, "g/g.go", 13, "Map", "g/g.go:Map");
    assert_target(&calls, "g/g.go", 15, "l.Push", "g/g.go:(l *List[T]).Push");
}

#[test]
fn a_method_of_a_type_from_outside_the_repository_is_external() {
    let calls = index(&[
        GO_MOD,
        (
            "x/x.go",
            "package x\n\nimport \"github.com/spf13/pflag\"\n\n\
             type Command struct {\n\tflags *pflag.FlagSet\n}\n\n\
             func (c *Command) Parse() {}\n\n\
             func (c *Command) use() {\n\tc.flags.Parse(nil)\n\tc.Parse()\n}\n",
        ),
    ]);
    assert_unlinked(&calls, "x/x.go", 12, "c.flags.Parse", "external");
    assert_target(&calls, "x/x.go", 13, "c.Parse", "x/x.go:(c *Command).Parse");
}

#[test]
fn a_method_on_a_value_of_unknown_type_is_not_linked_by_name() {
    let calls = index(&[
        GO_MOD,
        (
            "u/u.go",
            "package u\n\nimport \"strings\"\n\n\
             type Item struct{}\n\nfunc (i *Item) Done() {}\n\n\
             func use() {\n\tvar b strings.Builder\n\tb.String()\n\tmystery().Done()\n}\n",
        ),
    ]);
    assert_unlinked(&calls, "u/u.go", 11, "b.String", "external");
    assert_unlinked(&calls, "u/u.go", 12, "mystery().Done", "unknown");
}

#[test]
fn a_struct_type_written_in_place_has_the_fields_it_lists() {
    // Table-driven tests range over a slice of an anonymous struct type.
    let calls = index(&[
        GO_MOD,
        (
            "t/t.go",
            "package t\n\n\
             type Command struct{}\n\nfunc (c *Command) Find() {}\n\n\
             func use() {\n\
             \tcases := []struct {\n\t\tname string\n\t\tcmd  *Command\n\t}{\n\
             \t\t{\"a\", &Command{}},\n\t}\n\
             \tfor _, tc := range cases {\n\t\ttc.cmd.Find()\n\t}\n\
             }\n",
        ),
    ]);
    assert_target(
        &calls,
        "t/t.go",
        15,
        "tc.cmd.Find",
        "t/t.go:(c *Command).Find",
    );
}

#[test]
fn results_of_functions_from_outside_the_repository_are_outside_it() {
    let calls = index(&[
        GO_MOD,
        (
            "o/o.go",
            "package o\n\nimport \"os\"\n\n\
             func use() {\n\t_, err := os.Open(\"x\")\n\terr.Error()\n}\n",
        ),
    ]);
    assert_unlinked(&calls, "o/o.go", 7, "err.Error", "external");
}

#[test]
fn a_long_receiver_keeps_the_name_of_the_method_called() {
    // The receiver is a call whose argument is a function literal written
    // over several lines: the call is still a call of `Handler`.
    let filler = "x".repeat(90);
    let source = format!(
        "package c\n\n\
         type Chain []func()\n\n\
         func (c Chain) Handler(x int) int {{ return x }}\n\n\
         func Build(fs ...func()) Chain {{ return Chain(fs) }}\n\n\
         func use() {{\n\
         \tBuild(func() {{\n\
         \t\tprintln(\"a{filler}\")\n\
         \t\tprintln(\"b{filler}\")\n\
         \t\tprintln(\"c{filler}\")\n\
         \t}}).Handler(1)\n\
         }}\n"
    );
    let calls = index(&[GO_MOD, ("c/c.go", source.as_str())]);
    let handler: Vec<&common::Call> = calls
        .iter()
        .filter(|c| c.file == "c/c.go" && c.line == 14 && c.name.ends_with(".Handler"))
        .collect();
    assert_eq!(handler.len(), 1, "{calls:#?}");
    assert_eq!(
        handler[0].target.as_deref(),
        Some("c/c.go:(c Chain).Handler"),
        "{:?}",
        handler[0]
    );
}

#[test]
fn a_variable_declared_once_per_platform_is_still_a_variable() {
    let calls = index(&[
        GO_MOD,
        (
            "v/hook_unix.go",
            "//go:build !windows\n\npackage v\n\nvar hook func()\n",
        ),
        (
            "v/hook_windows.go",
            "//go:build windows\n\npackage v\n\nvar hook = func() {}\n",
        ),
        ("v/v.go", "package v\n\nfunc Run() { hook() }\n"),
    ]);
    assert_unlinked(&calls, "v/v.go", 3, "hook", "local");
}
