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
| `receiver_union` | The receiver is one of several types (`A \| B`), each providing its own method, so the call runs one of them depending on the value. It is linked to each: one row per definition, all listed in `calls.candidates`; the call site's own row has `site_id` NULL and each further row holds that row's id. A member defined outside the repository adds no row; a member whose method is undecided leaves the call `ambiguous`. TypeScript and JavaScript |
| `name_unique` | The repository has one definition with this name and the language gives no scope evidence (`new` in Java and C#, where nothing else decides) |

Not linked (`callee_symbol_id` is NULL):

| Label | Meaning |
|---|---|
| `ambiguous` | Several definitions remain possible; their ids are in `calls.candidates` |
| `unknown` | The receiver's type or the name could not be determined; same-named methods, if any, are in `calls.candidates` |
| `external` | The callee is defined outside the repository |
| `builtin` | A language or runtime built-in |
| `local` | A call through a variable, parameter or property holding a value |
| `macro` | A macro invocation |
| `constructor` | A tuple-struct or enum-variant constructor, or a Go conversion `T(x)` |
| `value` | A name passed as a value (`form` is `value`) that reaches no function of the repository; it may name any value, so it is no candidate for anything |

`calls.candidate_count` is 1 for every linked row.

## What the parsers record

`calls.form` is `free`, `path`, `method`, `macro`, `new` or `value`. A
`value` row is a function named as an argument instead of called, as in
`.map(identity)` or `spawn(Self::worker)`; Rust's parser records these,
leaving out names bound in the function and capitalised names (types,
variants and constants by Rust's naming rules). Linked, it is an edge like
a call: the function passed along is used, and runs where it is passed.
`qualifier` and
`receiver` hold what was written before the name (for Swift, `qualifier`
holds the call's argument labels, which are part of a function's name
there). `receiver_type` is a
description of the receiver's type built from syntax alone: declared types,
constructor calls, fields, patterns, loops. The resolver evaluates it against
the whole index.

## What each language resolves

| Language | Names | Receivers |
|---|---|---|
| Rust | Crates, modules, `use` trees, globs, re-exports, function-local `use` | Parameters, `let`, patterns, fields, return types, trait bounds, associated types, deref through smart pointers, calls inside macro arguments, including the values of a `json!({ … })` body; functions passed by name; the value of a `macro_rules!` macro whose every rule expands to one expression, evaluated where the macro is defined; each argument of a macro on its own when the list as a whole is no expression (an inline snapshot `@"…"`); a method of a repository trait implemented for every type its bound admits, on an outside type, where exactly one such trait is in scope |
| TypeScript, JavaScript | Module scope, imports, re-exports, default exports, namespaces, a namespace merged with the class, enum or function of its name; `require` returns what the module assigns to `module.exports` (a class, a function, an object's properties, `exports.name`), and an export assigned more than once is ambiguous; a directory is its `package.json` main, then its index; a package of an npm, Yarn, pnpm or Lerna workspace by its `exports` and entry fields, build output mapped back to its sources | Annotations, `new`, class fields, parameter properties, destructuring, `for…of`, `await` (of a class that implements `PromiseLike<T>` or extends `Promise<T>` too), `instanceof` (in `if`, `?:` and after `&&`), callback parameters, interfaces and class hierarchies; the properties of an object a function returns; a mock made by ts-mockito, jest-mock-extended, vitest-mock-extended or @golevelup/ts-jest as what it mocks; a field a JavaScript class assigns holds any of the values assigned |
| Python | Interpreter import order, relative imports, `__init__` re-exports, function-local imports | Annotations, assignments, `self` attributes, base classes, `super()`, returned expressions |
| Swift | The enclosing type and its extensions, nested types, the module (`Sources/<Target>/` beside a `Package.swift`), imports, `private` and `fileprivate` | Declared types, initializers, `if let`, `guard let`, `for`, `as`, closure parameters, return types, generic arguments, typealiases; superclasses and protocol extensions; a value known by a protocol calls the requirement; overloads by argument labels, then by argument types where both are readable |
| C | Linkage (`static`, macros that expand to it), the include closure; a link needs the definition or a declaration of it in sight; of several definitions, the one the caller includes | None: a call through a struct member or a function pointer is `local` |
| C++ | Namespaces, `using`, the include closure, the enclosing class and its bases, out-of-line definitions placed in their class | Declared types of parameters, locals and fields, `this`, `new`, return types, `auto` from a constructor, containers, smart pointers and iterators; a call through an abstract base is a call of the method declared there; overloads by arity, argument types, then which conversions are possible |
| Kotlin | Local functions, implicit receivers innermost first (lambda receivers, the extension receiver, enclosing classes and companions), nested classes, explicit imports, the package, star imports; `expect`/`actual` as one declaration | Declared types, constructor calls, return types with their type arguments, `is` and null checks, `this` and `super`, collection elements, destructuring; extensions by receiver type; overloads by arity, names, defaults, `vararg` and argument types, and only where the arguments fit for certain |
| Go | The function's scopes, the package (the files of a directory with one package clause, external tests apart), dot imports, the universe; an import names a package of the repository when its path lies under a `go.mod`'s module path | Declared types of parameters, results, `var` and struct fields; `:=` from the value (each name its own result of a multi-value call); `range`, type switches and assertions, composite literals, struct types written in place; methods and fields promoted from embedded fields, the shallowest depth first, ambiguous at a tie; an interface value calls the interface's method; a field or variable of function type is `local` |
| Java | The enclosing classes from the innermost out, their members declared or inherited (an anonymous class and an enum constant's body are classes of their own), then static imports; types from the enclosing classes and their supertypes, the file, single-type imports, the package, on-demand imports and `java.lang`; private, protected and package access | Declared types of parameters, locals, `var` and fields, `this`, `Outer.this`, `super`, `I.super`, casts, literals, `instanceof` patterns, return types with their type arguments, bounds of type parameters, for-each, and what the element-giving members of `java.util` collections give; overloads by arity, then without boxing, with boxing and with varargs, the most specific of what fits |
| C# | As Java, with each enclosing namespace and the usings written in it, using aliases, `global using`, qualified names that start in an enclosing namespace, local functions first, partial types as one type; an explicit interface implementation is no member of its class | As Java, with properties, indexers, `out var`, `is T x` and other patterns, `?.`, `await`, deconstruction (unread), LINQ's element methods; an extension method in scope where the type has no member of that name; named and optional arguments, `params`; a member holding a delegate is called as a `local` value |
| Ruby | Constants looked up lexically, then in the innermost class's ancestors, then at top level; every `class` or `module` block of one constant path is one class; a class written in a `describe` block is named where the block is; a top-level `def` is a method of `Object` | `self`, written or implicit; a constant; `Foo.new`, which runs the `initialize` an instance finds; `self.class`, `dup`; a local variable by every assignment to it in its block; `rescue Foo => e`. Methods through the ancestors in Ruby's order (prepended modules, the class, included modules last first, the superclass); class methods through singleton methods, `extend` and the superclass's; `module_function`, `extend self`, `alias`, `attr_*`; Minitest's `describe`, `it`, `before`, `after` and `let` |
| PHP | Namespaces, `use` imports of classes and functions, `namespace\`; an unqualified function in a namespace falls back to the global one | `$this`, `self::`, `static::`, `parent::`, a named class, `new`; declared or `@var` property types, promoted constructor parameters, parameter types, a variable by all its assignments; declared or `@return` return types, `static` as the class called on; intersection types. Methods through the class, its traits, its parents, then what its interfaces declare; `@method` in a class's doc comment; names compared without regard to case |

## Known gaps

Calls these rules do not see, found by running the oracle on repositories
the resolver was not developed against:

- Rust: calls written inside attribute arguments, such as the format
  arguments of a derive helper (`#[snafu(display("…", List::of(x)))]`), are
  not recorded.
- Rust: calls written in a macro body that is neither a list of
  expressions, a struct literal's fields nor a JSON object or array are not
  recorded; the macro invocation is.
- Rust: a function named as a value other than as an argument
  (`let f = identity;`, a struct field `run: identity`) is not recorded.
- Rust: a method reached through `Box<T>` is linked to `T`'s
  implementation even when a third-party crate implements the same trait
  for `Box<T>` itself (serde's `Serialize`).
- TypeScript: a method of an object literal is not the caller of the calls
  in its body; they are attributed to the enclosing function or the module.
- TypeScript: a union is narrowed by `instanceof` only. After a check by
  `typeof`, a type predicate (`isOk(): this is Ok`) or a discriminant
  (`r.kind === "ok"`), a call on it is still linked to the members the
  check ruled out (`receiver_union`), as 2 of hono's 5 such calls are.
- JavaScript: a value whose type is given only by a JSDoc comment
  (`@param {WebSocket} ws`) is `unknown`. An export
  replaced under a condition (`if (native) module.exports.mask = …`) is
  `ambiguous`, while the compiler takes the first assignment. `.mjs` and
  `.cjs` files are not read.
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
- Ruby: a method has no return type without a signature, so a call on
  what a method returns is `unknown` (`Foo.build.run`), and so is a call
  on an instance variable or a parameter. A method defined twice in one
  class, as in the two branches of an `if`, is `ambiguous`. A block that
  `instance_eval` or `define_method` runs has an unknown `self`.
  `method_missing`, `define_method` and `respond_to?` are not followed. A
  `def self.x` inside an instance method defines a method of one object
  and is not linked to. Minitest's own classes are taken to define none of
  the repository's names.
- PHP: `insteadof` and `as` in a trait `use` are not read, so a method two
  traits give the class is `ambiguous`. A class with `__call` or
  `__callStatic` makes a call of a method it does not define `unknown`.
  Doc-comment generics and arrays (`array<Foo>`, `Foo[]`), `catch (Foo $e)`,
  `foreach` values and `Closure::bind` are not read; nor are the
  conditions under which a function is declared.
- Go: build constraints are not evaluated, so a function declared once per
  platform file (`hook_unix.go`, `hook_windows.go`) is `ambiguous` to its
  callers. The signatures of packages outside the repository are not
  known, so a value they return is `external`, and so is any call on it.
  A value of a type parameter's type is `unknown`. Methods promoted
  through embedded fields of a struct type written in place, and the
  fields a defined type (`type X Y`) takes from `Y`, are not followed.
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
direct dependent, the `resolution`, `evidence` and line of its call. A
dependent whose call reaches the target only as one of a union's members
(`receiver_union`) is a dependent with certainty `may`. Calls left
`ambiguous` or `unknown` that list the target among their candidates
appear under `possible_dependents`, apart from the dependents.

Counts of calls count call sites: the further rows of a `receiver_union`
call are left out.

## Checking it

`bench/oracle/run.sh --gate` compares the linked edges with compiler-built
indexes of pinned repositories. See `bench/oracle/README.md`.
