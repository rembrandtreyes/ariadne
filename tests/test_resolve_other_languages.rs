//! Call resolution for languages whose parsers record names only (Go, Java,
//! C#, Ruby, PHP): link what scope and imports decide, abstain otherwise.

mod common;

use common::{assert_target, index};

/// The single call on `line` of `file` whose written callee ends in `suffix`.
fn call_ending<'a>(
    calls: &'a [common::Call],
    file: &str,
    line: u32,
    suffix: &str,
) -> &'a common::Call {
    let found: Vec<&common::Call> = calls
        .iter()
        .filter(|c| c.file == file && c.line == line && c.name.ends_with(suffix))
        .collect();
    assert_eq!(
        found.len(),
        1,
        "one call ending in `{suffix}` at {file}:{line}: {calls:#?}"
    );
    found[0]
}

#[test]
fn java_call_on_another_object_is_not_linked_to_the_callers_own_method() {
    // The parser used to drop the receiver, so `other.size()` looked like a
    // call to this class's `size()`.
    let calls = index(&[(
        "Box.java",
        "import java.util.List;\n\
         public class Box {\n\
         \x20   int size() { return 1; }\n\
         \x20   int total(List<String> other) {\n\
         \x20       return other.size() + size() + this.size();\n\
         \x20   }\n\
         }\n",
    )]);
    let on_other = call_ending(&calls, "Box.java", 5, "other.size");
    assert_eq!(on_other.target, None, "{on_other:?}");
    let own: Vec<_> = calls
        .iter()
        .filter(|c| c.line == 5 && c.target.as_deref() == Some("Box.java:Box.size"))
        .collect();
    assert_eq!(
        own.len(),
        2,
        "`size()` and `this.size()` are the class's own: {calls:#?}"
    );
}

#[test]
fn ruby_call_on_another_object_is_not_linked_to_the_callers_own_method() {
    let calls = index(&[(
        "box.rb",
        "class Box\n\
         \x20 def size\n\
         \x20   1\n\
         \x20 end\n\
         \x20 def total(other)\n\
         \x20   other.size() + size()\n\
         \x20 end\n\
         end\n",
    )]);
    let on_other = call_ending(&calls, "box.rb", 6, "other.size");
    assert_eq!(on_other.target, None, "{on_other:?}");
    assert_target(&calls, "box.rb", 6, "size", "box.rb:Box#size");
}

#[test]
fn php_call_on_another_object_is_not_linked_to_a_same_named_function() {
    let calls = index(&[(
        "box.php",
        "<?php\n\
         function size() { return 1; }\n\
         class Box {\n\
         \x20   function total($other) {\n\
         \x20       return $other->size() + size();\n\
         \x20   }\n\
         }\n",
    )]);
    let on_other = call_ending(&calls, "box.php", 5, "$other->size");
    assert_eq!(on_other.target, None, "{on_other:?}");
    assert_target(&calls, "box.php", 5, "size", "box.php:size");
}

#[test]
fn go_package_function_resolves_across_files_of_a_directory() {
    let calls = index(&[
        (
            "pkg/a.go",
            "package pkg\n\nfunc Helper() int { return 1 }\n",
        ),
        (
            "pkg/b.go",
            "package pkg\n\nfunc Use() int { return Helper() }\n",
        ),
        (
            "other/c.go",
            "package other\n\nfunc Helper() int { return 2 }\n",
        ),
    ]);
    assert_target(&calls, "pkg/b.go", 3, "Helper", "pkg/a.go:Helper");
}

#[test]
fn go_call_on_the_receiver_variable_resolves_to_a_method_of_its_type() {
    let calls = index(&[(
        "pkg/a.go",
        "package pkg\n\n\
         type T struct{}\n\
         type U struct{}\n\n\
         func (t *T) Run() int { return t.step() }\n\
         func (t *T) step() int { return 1 }\n\
         func (u *U) step() int { return 2 }\n\
         func use(x Other) int { return x.step() }\n",
    )]);
    let on_receiver = call_ending(&calls, "pkg/a.go", 6, "t.step");
    assert_eq!(
        on_receiver.target.as_deref(),
        Some("pkg/a.go:(t *T).step"),
        "{on_receiver:?}"
    );
    let on_other = call_ending(&calls, "pkg/a.go", 9, "x.step");
    assert_eq!(on_other.target, None, "{on_other:?}");
}

#[test]
fn csharp_calls_inside_methods_are_recorded() {
    // Method bodies used to be skipped.
    let calls = index(&[(
        "A.cs",
        "namespace N {\n\
         \x20 public class A {\n\
         \x20   int Run(B other) { return Helper() + this.Other() + other.Helper(); }\n\
         \x20   int Helper() { return 1; }\n\
         \x20   int Other() { return 2; }\n\
         \x20 }\n\
         }\n",
    )]);
    assert_target(&calls, "A.cs", 3, "Helper", "A.cs:A.Helper");
    assert_target(&calls, "A.cs", 3, "this.Other", "A.cs:A.Other");
    let on_other = call_ending(&calls, "A.cs", 3, "other.Helper");
    assert_eq!(on_other.target, None, "{on_other:?}");
}
