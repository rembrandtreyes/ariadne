# How call edges are decided

Every call site Ariadne finds is a row in the `calls` table. The resolver
links a row to a definition only when evidence singles one out. It never
picks one of several same-named definitions by proximity or file order.

## Labels

`calls.resolution` says how the row was decided. `calls.evidence` is one line
of plain text saying why.

Linked (`callee_symbol_id` is set):

| Label | Evidence |
|---|---|
| `same_file` | The name resolves to a definition in the same file by the language's scope rules |
| `import_guided` | The name reaches the definition through an import |
| `scope` | The language's scope rules reach another file without an import (a Go package) |
| `qualified` | A path or namespace names the definition: `Type::f`, `module.f` |
| `receiver_type` | The receiver's type provides the method |
| `name_unique` | The repository has one definition with this name and the language gives no scope evidence (Ruby, PHP) |

Not linked (`callee_symbol_id` is NULL):

| Label | Meaning |
|---|---|
| `ambiguous` | Several definitions remain possible; their ids are in `calls.candidates` |
| `unknown` | The receiver's type or the name could not be determined; same-named methods, if any, are in `calls.candidates` |
| `external` | The callee is defined outside the repository |
| `builtin` | A language or runtime built-in |
| `local` | A call through a variable, parameter or property holding a value |
| `macro` | A macro invocation |
| `constructor` | A tuple-struct or enum-variant constructor |

`calls.candidate_count` is 1 for every linked row.

## What the parsers record

`calls.form` is `free`, `path`, `method`, `macro` or `new`. `qualifier` and
`receiver` hold what was written before the name (for Swift, `qualifier`
holds the call's argument labels, which are part of a function's name
there). `receiver_type` is a
description of the receiver's type built from syntax alone: declared types,
constructor calls, fields, patterns, loops. The resolver evaluates it against
the whole index.

## What each language resolves

| Language | Names | Receivers |
|---|---|---|
| Rust | Crates, modules, `use` trees, globs, re-exports, function-local `use` | Parameters, `let`, patterns, fields, return types, trait bounds, associated types, deref through smart pointers, calls inside macro arguments |
| TypeScript, JavaScript | Module scope, imports, re-exports, default exports, namespaces, `require` | Annotations, `new`, class fields, parameter properties, destructuring, `for…of`, `await`, `instanceof`, callback parameters, interfaces and class hierarchies |
| Python | Interpreter import order, relative imports, `__init__` re-exports, function-local imports | Annotations, assignments, `self` attributes, base classes, `super()`, returned expressions |
| Swift | The enclosing type and its extensions, nested types, the module (`Sources/<Target>/` beside a `Package.swift`), imports, `private` and `fileprivate` | Declared types, initializers, `if let`, `guard let`, `for`, `as`, closure parameters, return types, generic arguments, typealiases; superclasses and protocol extensions; a value known by a protocol calls the requirement; overloads by argument labels, then by argument types where both are readable |
| C | Linkage (`static`, macros that expand to it), the include closure; a link needs the definition or a declaration of it in sight; of several definitions, the one the caller includes | None: a call through a struct member or a function pointer is `local` |
| C++ | Namespaces, `using`, the include closure, the enclosing class and its bases, out-of-line definitions placed in their class | Declared types of parameters, locals and fields, `this`, `new`, return types, `auto` from a constructor, containers, smart pointers and iterators; a call through an abstract base is a call of the method declared there; overloads by arity, argument types, then which conversions are possible |
| Kotlin | Local functions, implicit receivers innermost first (lambda receivers, the extension receiver, enclosing classes and companions), nested classes, explicit imports, the package, star imports; `expect`/`actual` as one declaration | Declared types, constructor calls, return types with their type arguments, `is` and null checks, `this` and `super`, collection elements, destructuring; extensions by receiver type; overloads by arity, names, defaults, `vararg` and argument types, and only where the arguments fit for certain |
| Go | File and package scope, imports | The method's own receiver variable |
| Java | The enclosing classes from the innermost out, their members declared or inherited (an anonymous class and an enum constant's body are classes of their own), then static imports; types from the enclosing classes and their supertypes, the file, single-type imports, the package, on-demand imports and `java.lang`; private, protected and package access | Declared types of parameters, locals, `var` and fields, `this`, `Outer.this`, `super`, `I.super`, casts, literals, `instanceof` patterns, return types with their type arguments, bounds of type parameters, for-each, and what the element-giving members of `java.util` collections give; overloads by arity, then without boxing, with boxing and with varargs, the most specific of what fits |
| C# | As Java, with each enclosing namespace and the usings written in it, using aliases, `global using`, qualified names that start in an enclosing namespace, local functions first, partial types as one type; an explicit interface implementation is no member of its class | As Java, with properties, indexers, `out var`, `is T x` and other patterns, `?.`, `await`, deconstruction (unread), LINQ's element methods; an extension method in scope where the type has no member of that name; named and optional arguments, `params`; a member holding a delegate is called as a `local` value |
| Ruby, PHP | The enclosing class, a repository-wide unique name | `self`, `$this` |

## Known gaps

Calls these rules do not see, found by running the oracle on repositories
the resolver was not developed against:

- Rust: calls written inside attribute arguments, such as the format
  arguments of a derive helper (`#[snafu(display("…", List::of(x)))]`), are
  not recorded.
- Rust: calls written in a macro body that is not a list of expressions,
  such as `json!({ "score": num(x) })`, are not recorded; the macro
  invocation is. Found by `bench/agent/leftbehind.py`.
- Rust: a method reached through `Box<T>` is linked to `T`'s
  implementation even when a third-party crate implements the same trait
  for `Box<T>` itself (serde's `Serialize`).
- TypeScript: a method of an object literal is not the caller of the calls
  in its body; they are attributed to the enclosing function or the module.
- Python: a `with` target is `unknown` when the manager's class inherits
  `__enter__` from outside the repository.
- C and C++: the build's configuration is not known, so a function
  defined in several `#if` branches, or once per platform file
  (`env_posix.cc`, `env_windows.cc`), is `ambiguous` to its callers; both
  branches are indexed. Calls a macro's body makes are not recorded, and a
  name a macro may define is `unknown`. Overloads that differ in `const`
  or in what converts to `va_list` are `ambiguous`. A class with template
  specialisations is `ambiguous`. Angle includes are matched to
  repository files by path suffix. `.inl`, `.ipp` and `.tcc` files are not
  read.
- Kotlin: a receiver that comes from a library the resolver has no
  signatures for (okio, `java.lang.reflect`, `javax.lang.model`) is
  `unknown`, and overloads decided by such a value are `ambiguous`; so are
  return types inferred through `if` or `with` bodies, and members the
  compiler generates (`copy`, `values`). A repository extension on a
  library type is linked without knowing whether a library member of the
  same name shadows it. Calls from Kotlin into Java sources of the same
  repository are not measured: the compiler index used holds Kotlin
  files only.
- Swift: a receiver whose type comes out of a closure or a generic library
  call (`x.map { $0.f() }`, `.joined().f()`) is `unknown`; overloads that
  differ only in a type so derived, or in a `where` clause, are
  `ambiguous`. Both branches of an `#if` are indexed, so a function
  defined in each is ambiguous to its callers. `path:` in `Package.swift`
  and `@_exported import` are not read.
- Java: a receiver typed by a lambda's parameter (`x -> x.f()`), or by
  a library call the tables do not know, is `unknown`, and overloads that
  only such a value could tell apart are `ambiguous`. A record's
  implicit accessors are declared nowhere in the source: a call of one
  is `unknown`, or `external` where the repository declares nothing of
  that name.
- C#: an extension method on a library type that has a method of the
  same name is `unknown`: the table knows the library's method names, not
  their parameters. Both branches of an `#if` are read, as in C, and a
  file the grammar cannot read is read again with the branches as plain
  text. `new(…)`, typed by where it is written, is not recorded. A
  `global using` is taken to hold in every C# file of the repository,
  since the parser does not know which files make one project.

## Where it shows up

`ariadne blast-radius` and the `blast_radius` MCP tool report, for each
direct dependent, the `resolution`, `evidence` and line of its call. Calls
left `ambiguous` or `unknown` that list the target among their candidates
appear under `possible_dependents`, apart from the dependents.

## Checking it

`bench/oracle/run.sh --gate` compares the linked edges with compiler-built
indexes of pinned repositories. See `bench/oracle/README.md`.
