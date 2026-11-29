#!/usr/bin/env python3
"""Index C and C++ call references with libclang and write them as SCIP.

No SCIP indexer for C or C++ can be installed here, so this script asks the
compiler itself. libclang parses every translation unit listed in a
compile_commands.json, and what its semantic analysis says about functions
is written in the form `scip.py` reads:

  definition   a function, method, constructor, destructor, conversion
               function or function template with a body, at its name
               token, with the extent of the whole definition as enclosing
               range. Classes, structs and unions are defined as well, so
               that `Foo(…)` can be compared with the class `Foo`
               (`--no-types` leaves them out). A pure virtual method has
               no body: a call through the interface refers to a symbol
               without definition, like a call into a library, unless
               `--pure-virtual` records the declaration as its definition.
  reference    a name the compiler resolved to a function-like declaration,
               at the name token as written. Taking a function's address is
               a reference too; the harness looks for the `(` itself.

    python3 bench/oracle/clang_index.py <checkout> <out.scip> \\
        --compile-commands <compile_commands.json>
    python3 bench/oracle/clang_index.py <checkout> <out.scip> --prepare lua

Symbols are `clang . . . <descriptors>`: namespaces as `name/`, classes as
`Name#`, functions as `name(<8 hex digits of sha1(USR)>).`. The USR is
clang's own name for an entity, different for each overload; the USR of
the first declaration is used, so that a declaration, the definition and
every reference agree. A constructor is named like its class, a destructor
`~Foo`. An entity with internal linkage (`static`, an anonymous namespace)
gets the file that defines it as its first descriptor, because its USR
holds only the base name of that file: `` `lapi.c`/index2value(1a2b3c4d). ``

Only what is written in a file of the checkout is recorded:

  - a name that comes out of a macro body is skipped; a name passed as a
    macro argument is recorded where the argument is written
  - `a + b`, `f(x)` on a lambda and implicit conversions name no function
    in the source and are skipped
  - a constructor call is recorded at the class name: `Foo(1)`, `new Foo(1)`,
    the base initializer `: Foo(1)`, and the declared type of `Foo x(1);`
    and `Foo x;`. A conversion, a copy or a member initializer `x_(1)`
    names no class and is skipped
  - a call in a template body that depends on a template parameter has no
    target until the template is instantiated, and libclang does not show
    instantiations: skipped
  - a reference to an instantiation (`v.push(x)` on `Vec<int>`) is recorded
    against the template member it was instantiated from

libclang comes from PyPI, into its own virtual environment:

    python3 -m venv bench/oracle/.cache/venvs/clang
    bench/oracle/.cache/venvs/clang/bin/pip install libclang==18.1.1

The wheel has no builtin headers (stddef.h), so the resource directory of an
installed clang 18 is passed to it. The standard library is used otherwise.

`--json FILE` writes the counts and every site that was left out, with the
reason, for checking what the index does not say.
"""

import argparse
import collections
import concurrent.futures
import ctypes
import glob
import hashlib
import json
import os
import re
import shlex
import shutil
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import scip_write  # noqa: E402

CACHE = os.path.join(HERE, ".cache")
VENV = os.path.join(CACHE, "venvs", "clang")
LIBCLANG = "libclang==18.1.1"
SCHEME = "clang"
ANONYMOUS = "<anonymous>"

# The repositories this index is built for: where each is pinned, and how its
# compile_commands.json is made (see `prepare`).
REPOS = {
    "lua": {
        "language": "c",
        "url": "https://github.com/lua/lua",
        "ref": "v5.4.7",
        "commit": "1ab3208a1fceb12fca8f24ba57d6e13c5bff15e3",
    },
    "leveldb": {
        "language": "cpp",
        "url": "https://github.com/google/leveldb",
        "ref": "1.23",
        "commit": "99b3c03b3284f5886f9ef9a4ef703d57373e61be",
    },
    "zlib": {
        "language": "c",
        "url": "https://github.com/madler/zlib",
        "ref": "v1.3.1",
        "commit": "51b7f2abdade71cd9bb0e7a373ef2610ec6f9daf",
    },
    "ninja": {
        "language": "cpp",
        "url": "https://github.com/ninja-build/ninja",
        "ref": "v1.12.1",
        "commit": "2daa09ba270b0a43e1929d29b073348aa985dfaa",
    },
}

CXX_EXTENSIONS = {".cc", ".cpp", ".cxx", ".c++", ".C", ".hh", ".hpp", ".hxx"}

# Compiler arguments that say where output goes, not what the source means.
DROP = {"-c", "-M", "-MM", "-MD", "-MMD", "-MP", "-MG"}
DROP_WITH_VALUE = {"-o", "-MF", "-MT", "-MQ", "-MJ"}

IDENTIFIER_BYTE = re.compile(rb"[A-Za-z0-9_$\x80-\xff]")
# `ns::`, `::ns::Outer<int>::` in front of a class name.
QUALIFIER = re.compile(rb"(?:::\s*)?(?:[A-Za-z_]\w*\s*(?:<[^<>;(){}]*>\s*)?::\s*)*")
# `operator==`, `operator()`, `operator bool`, up to the parameter list.
OPERATOR = re.compile(rb"(operator\s*(?:\(\s*\)|[^\s(][^(]*?))\s*\(")
# The top bit of clang's encoding of a source location: inside a macro expansion.
MACRO_BIT = 0x80000000
MACRO_BODY = "reference from a macro body"
IMPLICIT_CONSTRUCTION = "constructor call that does not name the class (conversion, copy, member initializer, alias)"


# --------------------------------------------------------------------------
# libclang
# --------------------------------------------------------------------------

_cindex = None


def load_libclang():
    """Import `clang.cindex` from the virtual environment under .cache."""
    global _cindex
    if _cindex is not None:
        return _cindex
    for site in glob.glob(os.path.join(VENV, "lib", "python*", "site-packages")):
        if site not in sys.path:
            sys.path.insert(0, site)
    try:
        from clang import cindex
    except ImportError:
        cindex = None
    if cindex is None or not os.path.abspath(cindex.__file__).startswith(VENV + os.sep):
        sys.exit(
            "libclang is not installed where this script looks for it. Create it with:\n"
            f"  python3 -m venv {VENV}\n"
            f"  {os.path.join(VENV, 'bin', 'pip')} install {LIBCLANG}"
        )
    # A function of libclang the Python binding does not declare.
    cindex.conf.lib.clang_getFileLocation.restype = None
    cindex.conf.lib.clang_getFileLocation.argtypes = [
        cindex.SourceLocation,
        ctypes.POINTER(cindex.c_object_p),
        ctypes.POINTER(ctypes.c_uint),
        ctypes.POINTER(ctypes.c_uint),
        ctypes.POINTER(ctypes.c_uint),
    ]
    _cindex = cindex
    return cindex


def resource_dir():
    """The builtin headers of an installed clang 18."""
    candidates = []
    for binary in ("clang-18", "clang"):
        path = shutil.which(binary)
        if path:
            found = subprocess.run([path, "-print-resource-dir"], capture_output=True, text=True)
            candidates.append(found.stdout.strip())
    candidates += sorted(glob.glob("/usr/lib/llvm-18/lib/clang/18*"))
    candidates += sorted(glob.glob("/usr/lib/clang/18*"))
    usable = [c for c in candidates if os.path.isfile(os.path.join(c, "include", "stddef.h"))]
    for candidate in usable:
        if os.path.basename(candidate).startswith("18"):
            return candidate
    if usable:
        sys.stderr.write(f"clang_index: {usable[0]} is not clang 18; libclang is 18.1.1\n")
        return usable[0]
    sys.exit("clang_index: no clang resource directory found (install clang 18 or pass --resource-dir)")


def compile_args(entry):
    """(directory, source, arguments for libclang, language) of one command."""
    directory = entry["directory"]
    argv = entry.get("arguments") or shlex.split(entry["command"])
    source = os.path.normpath(os.path.join(directory, entry["file"]))
    args = []
    explicit = None
    skip = False
    for position, arg in enumerate(argv[1:], 1):
        if skip:
            skip = False
        elif arg in DROP_WITH_VALUE:
            skip = True
        elif arg in DROP or os.path.normpath(os.path.join(directory, arg)) == source:
            pass
        else:
            if arg == "-x" and position + 1 < len(argv):
                explicit = argv[position + 1]
            elif arg.startswith("-x") and len(arg) > 2:
                explicit = arg[2:]
            args.append(arg)
    extension = os.path.splitext(source)[1]
    driver = os.path.basename(argv[0])
    if explicit is not None:
        language = "cpp" if "++" in explicit else "c"
    elif "++" in driver or extension in CXX_EXTENSIONS:
        language = "cpp"
        if extension not in CXX_EXTENSIONS:
            # `clang++ file.c` compiles C++; libclang goes by the extension.
            args = ["-x", "c++"] + args
    else:
        language = "c"
    return directory, source, args, language


# --------------------------------------------------------------------------
# One translation unit
# --------------------------------------------------------------------------


class SourceFile:
    """A file libclang read: its path in the repository and its lines."""

    def __init__(self, path, real):
        self.path = path  # None outside the checkout
        self.real = real
        self._lines = None

    def line(self, number):
        if self._lines is None:
            try:
                with open(self.real, "rb") as handle:
                    self._lines = re.split(rb"\r\n|\r|\n", handle.read())
            except OSError:
                self._lines = []
        return self._lines[number] if number < len(self._lines) else b""


def record_name(cursor):
    """`Vec` for the class template `Vec<T>` and for `Vec<int>`."""
    name = cursor.spelling
    if cursor.is_anonymous() or not name or name.startswith("("):
        return ANONYMOUS
    cut = name.find("<")
    return name[:cut] if cut > 0 else name


def is_operator(name):
    return name.startswith("operator") and not IDENTIFIER_BYTE.match(name[8:9].encode())


class Unit:
    """What one parsed translation unit adds to the index."""

    def __init__(self, cindex, checkout, types, pure_virtual):
        kinds = cindex.CursorKind
        self.cindex = cindex
        self.lib = cindex.conf.lib
        self.kinds = kinds
        self.checkout = checkout
        self.types = types
        self.pure_virtual = pure_virtual
        self.function_kinds = {
            kinds.FUNCTION_DECL,
            kinds.CXX_METHOD,
            kinds.CONSTRUCTOR,
            kinds.DESTRUCTOR,
            kinds.CONVERSION_FUNCTION,
            kinds.FUNCTION_TEMPLATE,
        }
        self.record_kinds = {
            kinds.STRUCT_DECL,
            kinds.CLASS_DECL,
            kinds.UNION_DECL,
            kinds.CLASS_TEMPLATE,
            kinds.CLASS_TEMPLATE_PARTIAL_SPECIALIZATION,
        }
        # Under one of these a constructor call starts at the class name.
        self.construction_kinds = {kinds.CXX_FUNCTIONAL_CAST_EXPR, kinds.CXX_NEW_EXPR, kinds.CONSTRUCTOR}
        self.type_name_kinds = {kinds.TYPE_REF, kinds.TEMPLATE_REF}
        self.files = {}  # CXFile -> SourceFile
        self.by_real = {}  # real path -> SourceFile
        self.written = set()  # USRs of the functions declared in the source
        self.entities = {}  # USR -> (symbol, name)
        self.found_definitions = []
        self.found_pure_virtuals = []
        self.found_types = []
        self.found_references = []  # (location, target, is a written constructor call)
        self.found_usings = []  # (cursor, targets)
        self.definitions = {}  # (path, line, col, end_col, symbol) -> (enclosing, name)
        self.pure_virtuals = {}  # the same, for `virtual void f() = 0;`
        self.references = set()  # (path, line, col, end_col, symbol)
        self.skipped = set()  # (reason, path, line, col, name)

    # -- locations ---------------------------------------------------------

    def source_named(self, name):
        real = os.path.realpath(name)
        found = self.by_real.get(real)
        if found is None:
            path = None
            if real.startswith(self.checkout + os.sep):
                path = os.path.relpath(real, self.checkout).replace(os.sep, "/")
            found = self.by_real[real] = SourceFile(path, real)
        return found

    def _decode(self, function, location):
        handle = self.cindex.c_object_p()
        line, column, offset = ctypes.c_uint(), ctypes.c_uint(), ctypes.c_uint()
        function(location, ctypes.byref(handle), ctypes.byref(line), ctypes.byref(column), ctypes.byref(offset))
        if not handle:
            return None
        key = ctypes.cast(handle, ctypes.c_void_p).value
        source = self.files.get(key)
        if source is None:
            source = self.files[key] = self.source_named(self.cindex.File(handle).name)
        return source, line.value - 1, column.value - 1

    def written_at(self, location):
        """(file, line, column) of where a token is written, 0-based, in bytes.

        A token from a macro expansion is located where the macro argument
        that holds it was written or, when it comes from the macro's own
        body, where the macro was invoked.
        """
        return self._decode(self.lib.clang_getFileLocation, location)

    def expanded_at(self, location):
        return self._decode(self.lib.clang_getInstantiationLocation, location)

    def from_macro_body(self, location):
        """Is the token there produced by a macro's own text, not an argument?"""
        return bool(location.int_data & MACRO_BIT) and self.written_at(location) == self.expanded_at(location)

    def skip(self, reason, location, name=""):
        """Note something left out of the index, once per place in the checkout."""
        spot = self.written_at(location)
        if spot is not None and spot[0].path is not None:
            self.skipped.add((reason, spot[0].path, spot[1], spot[2], name))

    def name_span(self, location, name, qualified=False, exact=True):
        """(path, line, col, end_col) of `name` written at a location, or None.

        `qualified` steps over `ns::` in front of a class name. An operator
        or conversion function is written `operator ==` or `operator T*`;
        unless `exact`, any such spelling counts.
        """
        spot = self.written_at(location)
        if spot is None or spot[0].path is None:
            return None
        source, line, col = spot
        text = source.line(line)
        if is_operator(name):
            match = OPERATOR.match(text, col)
            if match is None:
                return None
            written = b"".join(match.group(1).split())
            if exact and written != "".join(name.split()).encode():
                return None
            return source.path, line, col, match.end(1)
        if qualified:
            col = QUALIFIER.match(text, col).end()
        encoded = name.encode()
        end = col + len(encoded)
        if not text.startswith(encoded, col) or IDENTIFIER_BYTE.match(text, end):
            return None
        return source.path, line, col, end

    # -- symbols -----------------------------------------------------------

    def home(self, cursor):
        """Repository path of the file that defines a file-local entity."""
        anchor = cursor.get_definition() or cursor.canonical
        spot = self.written_at(anchor.location)
        return spot[0].path if spot else None

    def scope(self, cursor, usr):
        """Descriptors of everything that encloses a declaration."""
        kinds = self.kinds
        parts = []
        owner = cursor  # the outermost class around it, or itself
        in_records = True
        parent = cursor.semantic_parent
        while parent is not None and parent.kind != kinds.TRANSLATION_UNIT:
            if parent.kind in self.record_kinds:
                parts.append(scip_write.escape(record_name(parent)) + "#")
                if in_records:
                    owner = parent
            else:
                in_records = False
                if parent.kind == kinds.NAMESPACE:
                    parts.append(scip_write.escape(parent.spelling or ANONYMOUS) + "/")
                elif parent.kind in self.function_kinds:
                    parts.append(scip_write.escape(parent.spelling) + "().")
            parent = parent.semantic_parent
        if not usr.startswith("c:@"):
            # clang puts a file's base name in the USR of what is local to a
            # file. Two files may share a base name; their paths differ.
            path = self.home(owner)
            if path is not None:
                parts.append(scip_write.escape(path) + "/")
        return "".join(reversed(parts))

    def function_kind(self, cursor):
        """Constructor, method, … also for a template of one."""
        kind = cursor.kind
        if kind == self.kinds.FUNCTION_TEMPLATE:
            kind = self.cindex.CursorKind.from_id(self.lib.clang_getTemplateCursorKind(cursor))
        return kind

    def entity(self, cursor):
        """(symbol, name as written) of a function-like declaration.

        An implicit instantiation is traced back to the template, or to the
        member of the class template, that it was instantiated from. An
        explicit specialization is written in the source and stands for
        itself.
        """
        seen = cursor.get_usr()
        if not seen:
            return None, None
        known = self.entities.get(seen)
        if known is not None:
            return known
        # A definition that spells a parameter `const int` has another USR
        # than its declaration with `int`; the first declaration names both.
        cursor = cursor.canonical
        usr = cursor.get_usr()
        while usr and usr not in self.written:
            pattern = self.lib.clang_getSpecializedCursorTemplate(cursor)
            if pattern is None:
                break
            cursor = pattern.canonical
            usr = cursor.get_usr()
        kind = self.function_kind(cursor)
        if kind == self.kinds.CONSTRUCTOR:
            name = record_name(cursor.semantic_parent)
        elif kind == self.kinds.DESTRUCTOR:
            name = "~" + record_name(cursor.semantic_parent)
        else:
            name = cursor.spelling
        if not usr or not name or cursor.kind not in self.function_kinds:
            result = (None, None)
        else:
            digest = hashlib.sha1(usr.encode()).hexdigest()[:8]
            descriptors = self.scope(cursor, usr) + f"{scip_write.escape(name)}({digest})."
            result = (scip_write.symbol(SCHEME, descriptors), name)
        self.entities[seen] = result
        return result

    # -- walk --------------------------------------------------------------

    def walk(self, root):
        """Visit every cursor under the top-level declarations of the checkout."""
        stack = []
        for top in root.get_children():
            spot = self.expanded_at(top.location)
            if spot is not None and spot[0].path is not None:
                stack.append((top, root, ()))
        unexposed = self.kinds.UNEXPOSED_EXPR
        while stack:
            cursor, parent, siblings = stack.pop()
            children = list(cursor.get_children())
            self.visit(cursor, parent, siblings, children)
            if cursor.kind == unexposed:
                # An implicit node (a cast, a temporary): what is under it
                # is seen from what is above it.
                for child in children:
                    stack.append((child, parent, siblings))
            else:
                for child in children:
                    stack.append((child, cursor, children))

    def visit(self, cursor, parent, siblings, children):
        kinds = self.kinds
        kind = cursor.kind
        if kind in self.function_kinds:
            self.written.add(cursor.canonical.get_usr())
            if cursor.is_definition():
                self.found_definitions.append(cursor)
            elif self.pure_virtual and cursor.is_pure_virtual_method():
                self.found_pure_virtuals.append(cursor)
        elif kind in self.record_kinds:
            if self.types and cursor.is_definition():
                self.found_types.append(cursor)
        elif kind == kinds.DECL_REF_EXPR or kind == kinds.MEMBER_REF_EXPR:
            target = cursor.referenced
            if target is not None and target.kind in self.function_kinds:
                self.found_references.append((cursor.location, target, False))
            elif target is None or target.kind == kinds.OVERLOADED_DECL_REF:
                # A name the compiler cannot resolve before instantiation.
                location = cursor.location
                if parent.kind == kinds.CALL_EXPR and parent.location == location:
                    if not self.from_macro_body(location):
                        self.skip("call that depends on a template parameter", location)
        elif kind == kinds.CALL_EXPR:
            target = cursor.referenced
            if target is not None and target.kind == kinds.CONSTRUCTOR:
                self.construction(cursor, target, parent, siblings, children)
        elif kind == kinds.OVERLOADED_DECL_REF and parent.kind == kinds.USING_DECLARATION:
            count = self.lib.clang_getNumOverloadedDecls(cursor)
            targets = [self.lib.clang_getOverloadedDecl(cursor, i) for i in range(count)]
            if targets and all(target.kind in self.function_kinds for target in targets):
                self.found_usings.append((cursor, targets))

    def construction(self, cursor, target, parent, siblings, children):
        """Where a constructor call names its class, if it does.

        `Foo(1)`, `new Foo(1)` and the base initializer `: Foo(1)` start at
        the class name. `Foo x(1);` and `Foo x;` construct as well; there
        the class name is the declared type. A conversion, a copy or a
        member initializer names no class.
        """
        kinds = self.kinds
        if parent.kind in self.construction_kinds or any(c.kind in self.type_name_kinds for c in children):
            self.found_references.append((cursor.location, target, True))
            return
        if parent.kind == kinds.VAR_DECL:
            name = record_name(target.semantic_parent)
            for sibling in siblings:
                if sibling.kind in self.type_name_kinds and self.name_span(sibling.location, name):
                    self.found_references.append((sibling.location, target, False))
                    return
        self.skip(IMPLICIT_CONSTRUCTION, cursor.location, record_name(target.semantic_parent))

    # -- occurrences -------------------------------------------------------

    def define(self, cursor, symbol, name, what="function", into=None):
        span = self.name_span(cursor.location, name, exact=False)
        if span is None:
            # Made by a macro, or `typedef struct { … } Name;`.
            self.skip(f"{what} definition whose name is not written there", cursor.location, name)
            return
        extent = cursor.extent
        start = self.expanded_at(extent.start)
        end = self.expanded_at(extent.end)
        path, line, col, end_col = span
        if (
            start is None
            or end is None
            or start[0].path != path
            or end[0].path != path
            or not (start[1], start[2]) <= (line, col) <= (end[1], end[2])
        ):
            self.skip(f"{what} definition whose extent is not around its name", cursor.location, name)
            return
        if what == "type" and not end[0].line(end[1])[: end[2]].endswith(b"}"):
            return  # `template class Vec<int>;` instantiates a class; its body is not there
        enclosing = (start[1], start[2], end[1], end[2])
        found = self.definitions if into is None else into
        found.setdefault((path, line, col, end_col, symbol), (enclosing, name))

    def refer(self, location, symbol, name, constructs=False):
        span = self.name_span(location, name, qualified=constructs)
        if span is not None:
            self.references.add(span + (symbol,))
        elif self.from_macro_body(location):
            self.skip(MACRO_BODY, location, name)
        elif constructs:
            self.skip(IMPLICIT_CONSTRUCTION, location, name)
        elif is_operator(name):
            self.skip("reference written as an operator or a conversion", location, name)
        elif location.int_data & MACRO_BIT:
            # A macro used inside the argument of another macro.
            self.skip(MACRO_BODY, location, name)
        else:
            self.skip("reference whose name is not written there", location, name)

    def finish(self):
        """Turn what the walk found into occurrences."""
        for cursor in self.found_definitions:
            symbol, name = self.entity(cursor)
            if symbol is None:
                self.skip("function definition clang gives no USR", cursor.location, cursor.spelling)
            else:
                self.define(cursor, symbol, name)
        for cursor in self.found_pure_virtuals:
            symbol, name = self.entity(cursor)
            if symbol is not None:
                self.define(cursor, symbol, name, into=self.pure_virtuals)
        for cursor in self.found_types:
            usr = cursor.get_usr()
            name = record_name(cursor)
            if usr and name != ANONYMOUS:
                descriptors = self.scope(cursor, usr) + scip_write.escape(name) + "#"
                self.define(cursor, scip_write.symbol(SCHEME, descriptors), name, what="type")
        for location, target, constructs in self.found_references:
            symbol, name = self.entity(target)
            if symbol is None:
                self.skip("reference to a function clang gives no USR", location, target.spelling)
            else:
                self.refer(location, symbol, name, constructs=constructs)
        for cursor, targets in self.found_usings:
            entities = {self.entity(target) for target in targets}
            symbol, name = next(iter(entities))
            if len(entities) == 1 and symbol is not None:
                self.refer(cursor.location, symbol, name)
            else:
                self.skip("using-declaration of an overloaded name", cursor.location, cursor.spelling)


def index_unit(job):
    """Parse one translation unit; this runs in a worker process."""
    entry, checkout, resource, types, pure_virtual = job
    cindex = load_libclang()
    directory, source, args, language = compile_args(entry)
    result = {"source": source, "failed": None, "errors": [], "fatal": False}
    args = args + ["-resource-dir", resource, "-ferror-limit=0", "-w"]
    try:
        os.chdir(directory)
        tu = cindex.Index.create().parse(source, args=args, options=cindex.TranslationUnit.PARSE_NONE)
    except (OSError, cindex.TranslationUnitLoadError) as error:
        result["failed"] = str(error) or error.__class__.__name__
        return result
    for diagnostic in tu.diagnostics:
        if diagnostic.severity >= cindex.Diagnostic.Error:
            where = diagnostic.location
            name = where.file.name if where.file else "?"
            result["errors"].append(f"{name}:{where.line}: {diagnostic.spelling}")
            result["fatal"] = result["fatal"] or diagnostic.severity >= cindex.Diagnostic.Fatal
    unit = Unit(cindex, checkout, types, pure_virtual)
    try:
        unit.walk(tu.cursor)
        unit.finish()
    except Exception as error:  # one unit must not stop the others
        result["failed"] = f"{error.__class__.__name__}: {error}"
        return result
    # Every file of the checkout the compiler read is a document, with or
    # without occurrences.
    names = [source] + [inclusion.include.name for inclusion in tu.get_includes()]
    paths = {unit.source_named(name).path for name in names}
    result.update(
        documents={path: language for path in paths if path is not None},
        definitions=unit.definitions,
        pure_virtuals=unit.pure_virtuals,
        references=unit.references,
        skipped=unit.skipped,
    )
    return result


# --------------------------------------------------------------------------
# The whole checkout
# --------------------------------------------------------------------------


def build(checkout, out, compile_commands, jobs=None, types=True, pure_virtual=False, resource=None, report=None):
    """Index every translation unit of compile_commands.json into one SCIP file.

    Returns the counts it prints. `report` names a JSON file that gets them
    together with every site that was left out and why. `types` and
    `pure_virtual` are the `--no-types` and `--pure-virtual` options.
    """
    load_libclang()
    checkout = os.path.realpath(checkout)
    out = os.path.abspath(out)
    report = report and os.path.abspath(report)
    resource = resource or resource_dir()
    with open(compile_commands) as handle:
        entries = json.load(handle)
    work = [(entry, checkout, resource, types, pure_virtual) for entry in entries]
    jobs = jobs or max(1, (os.cpu_count() or 2) // 2)
    home = os.getcwd()
    if jobs == 1:
        results = map(index_unit, work)
    else:
        pool = concurrent.futures.ProcessPoolExecutor(max_workers=jobs)
        results = pool.map(index_unit, work)

    # A header is parsed once for every translation unit that includes it;
    # sets keep each of its occurrences once.
    documents = {}
    definitions = {}
    pure_virtuals = {}
    references = set()
    skipped = set()
    parsed = failed = with_errors = 0
    for result in results:
        label = os.path.relpath(result["source"], checkout)
        if result["failed"] is not None:
            failed += 1
            sys.stderr.write(f"clang_index: {label}: not parsed, left out: {result['failed']}\n")
            continue
        parsed += 1
        if result["errors"]:
            with_errors += 1
            kind = "fatal error" if result["fatal"] else "errors"
            sys.stderr.write(f"clang_index: {label}: {len(result['errors'])} {kind}; indexed what resolved\n")
            for message in result["errors"][:5]:
                sys.stderr.write(f"    {message}\n")
        for path, language in result["documents"].items():
            if documents.setdefault(path, language) != language:
                documents[path] = "cpp"  # a header both languages include
        for key, value in result["definitions"].items():
            definitions.setdefault(key, value)
        pure_virtuals.update(result["pure_virtuals"])
        references |= result["references"]
        skipped |= result["skipped"]
    if jobs != 1:
        pool.shutdown()
    os.chdir(home)
    # A pure virtual method may still have a body in some translation unit;
    # its declaration stands in only when none does.
    with_body = {key[4] for key in definitions}
    for key, value in pure_virtuals.items():
        if key[4] not in with_body:
            definitions[key] = value

    index = scip_write.Index()
    occurrences = collections.defaultdict(list)
    for (path, line, col, end_col, symbol), (enclosing, name) in definitions.items():
        occurrences[path].append((line, col, end_col, symbol, enclosing, name))
    for path, line, col, end_col, symbol in references:
        occurrences[path].append((line, col, end_col, symbol, None, None))
    for path in sorted(documents):
        doc = index.document(path, documents[path])
        for line, col, end_col, symbol, enclosing, name in sorted(occurrences[path], key=lambda o: o[:4]):
            if enclosing is None:
                doc.refer(symbol, line, col, end_col)
            else:
                doc.define(symbol, line, col, end_col, enclosing=enclosing, display_name=name)
    os.makedirs(os.path.dirname(out), exist_ok=True)
    index.write(out)

    defined = {key[4] for key in definitions}
    targets_at = collections.Counter(key[:3] for key in references)
    reasons = collections.Counter(site[0] for site in skipped)
    stats = {
        "translation_units": parsed,
        "failed": failed,
        "with_errors": with_errors,
        "documents": len(documents),
        "function_definitions": sum(1 for key in definitions if key[4].endswith(").")),
        "type_definitions": sum(1 for key in definitions if key[4].endswith("#")),
        "references": len(references),
        "references_defined": sum(1 for key in references if key[4] in defined),
        "positions_with_two_targets": sum(1 for count in targets_at.values() if count > 1),
        "skipped": dict(reasons.most_common()),
    }
    print(f"clang_index: {out}")
    print(f"  translation units parsed       {parsed}   failed {failed}   with errors {with_errors}")
    print(f"  documents                      {stats['documents']}")
    print(f"  function definitions           {stats['function_definitions']}")
    print(f"  type definitions               {stats['type_definitions']}")
    print(f"  references                     {stats['references']}")
    print(f"  references to a definition     {stats['references_defined']}")
    print(f"  positions with two targets     {stats['positions_with_two_targets']}")
    print("  left out, by place in the checkout:")
    for reason, count in reasons.most_common():
        print(f"    {count:>7}  {reason}")
    if report:
        sites = [
            {"reason": reason, "site": f"{path}:{line + 1}:{col + 1}", "name": name}
            for reason, path, line, col, name in sorted(skipped)
        ]
        with open(report, "w") as handle:
            json.dump({"stats": stats, "skipped": sites}, handle, indent=1)
            handle.write("\n")
    return stats


# --------------------------------------------------------------------------
# compile_commands.json for the pinned repositories
# --------------------------------------------------------------------------


def _run(cmd, cwd=None, stdin=None, stdout=subprocess.PIPE):
    result = subprocess.run(cmd, cwd=cwd, stdin=stdin, stdout=stdout, stderr=subprocess.PIPE, text=True)
    if result.returncode != 0:
        sys.stderr.write((result.stdout or "") + result.stderr)
        sys.exit(f"command failed ({result.returncode}): {' '.join(cmd)}")


def _listed(checkout, build_dir, sources, flags):
    """A hand-written compile_commands.json: `clang <flags> -c <source>` each."""
    commands = [
        {"directory": checkout, "file": source, "arguments": ["clang", *flags, "-c", source]}
        for source in sources
    ]
    with open(os.path.join(build_dir, "compile_commands.json"), "w") as handle:
        json.dump(commands, handle, indent=1)
        handle.write("\n")


def _cmake(checkout, build_dir, options):
    """Configure only; cmake writes compile_commands.json into the build directory."""
    cache = os.path.join(build_dir, "CMakeCache.txt")
    if os.path.exists(cache):
        os.remove(cache)  # answers of an earlier configure
    _run(
        [
            "cmake",
            "-S",
            checkout,
            "-B",
            build_dir,
            "-DCMAKE_EXPORT_COMPILE_COMMANDS=ON",
            "-DCMAKE_C_COMPILER=clang",
            "-DCMAKE_CXX_COMPILER=clang++",
            *options,
        ]
    )


def _top_level_c(checkout, without=()):
    return sorted(name for name in os.listdir(checkout) if name.endswith(".c") and name not in without)


def prepare(name, checkout, build_dir=None):
    """Make compile_commands.json for a pinned repository; returns its path.

    Nothing is compiled and the checkout is not written to. The build
    directory is outside it: bench/oracle/.cache/build/<name> by default.
    In shell, with B for that directory:

      lua      one `clang -std=c99 -DLUA_USE_LINUX -I. -c <file>` for each
               *.c at the top level but onelua.c and ltests.c
      zlib     one `clang -D_LARGEFILE64_SOURCE=1 -I. -c <file>` for each *.c
               at the top level, test/example.c and test/minigzip.c
      leveldb  cmake -S . -B $B -DCMAKE_EXPORT_COMPILE_COMMANDS=ON
                 -DCMAKE_C_COMPILER=clang -DCMAKE_CXX_COMPILER=clang++
                 -DLEVELDB_BUILD_TESTS=OFF -DLEVELDB_BUILD_BENCHMARKS=OFF
                 -DHAVE_CRC32C=OFF -DHAVE_SNAPPY=OFF -DHAVE_TCMALLOC=OFF
      ninja    cmake -S . -B $B -DCMAKE_EXPORT_COMPILE_COMMANDS=ON
                 -DCMAKE_C_COMPILER=clang -DCMAKE_CXX_COMPILER=clang++
                 -DBUILD_TESTING=OFF -DRE2C:FILEPATH=
               mkdir -p $B/build
               sh src/inline.sh kBrowsePy < src/browse.py > $B/build/browse_py.h
    """
    checkout = os.path.realpath(checkout)
    build_dir = os.path.abspath(build_dir or os.path.join(CACHE, "build", name))
    os.makedirs(build_dir, exist_ok=True)
    if name == "lua":
        # No build system needed. onelua.c includes every other file, and
        # ltests.c is the internal test bed.
        sources = _top_level_c(checkout, without=("onelua.c", "ltests.c"))
        _listed(checkout, build_dir, sources, ["-std=c99", "-DLUA_USE_LINUX", "-I."])
    elif name == "zlib":
        # zlib's CMakeLists.txt renames zconf.h in the source tree, so its
        # commands are written here instead: the library, and the two
        # programs cmake builds with it. The flag is what cmake adds on Linux.
        sources = _top_level_c(checkout) + ["test/example.c", "test/minigzip.c"]
        _listed(checkout, build_dir, sources, ["-D_LARGEFILE64_SOURCE=1", "-I."])
    elif name == "leveldb":
        # The three libraries are looked for on the machine; say no, so the
        # generated port_config.h is the same everywhere.
        _cmake(
            checkout,
            build_dir,
            [
                "-DLEVELDB_BUILD_TESTS=OFF",
                "-DLEVELDB_BUILD_BENCHMARKS=OFF",
                "-DHAVE_CRC32C=OFF",
                "-DHAVE_SNAPPY=OFF",
                "-DHAVE_TCMALLOC=OFF",
            ],
        )
    elif name == "ninja":
        # Without re2c the lexers checked in under src/ are compiled; with it
        # they would be generated outside the checkout. An empty RE2C keeps
        # cmake from finding one.
        _cmake(checkout, build_dir, ["-DBUILD_TESTING=OFF", "-DRE2C:FILEPATH="])
        # browse.cc includes a header the build generates from browse.py.
        # This is the command of that build step.
        os.makedirs(os.path.join(build_dir, "build"), exist_ok=True)
        with open(os.path.join(checkout, "src", "browse.py"), "rb") as script:
            with open(os.path.join(build_dir, "build", "browse_py.h"), "wb") as header:
                _run(["sh", "src/inline.sh", "kBrowsePy"], cwd=checkout, stdin=script, stdout=header)
    else:
        sys.exit(f"no recipe for {name!r}; known: {', '.join(sorted(REPOS))}")
    return os.path.join(build_dir, "compile_commands.json")


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("checkout", help="directory of the checked-out repository")
    parser.add_argument("out", help="SCIP file to write")
    commands = parser.add_mutually_exclusive_group(required=True)
    commands.add_argument("--compile-commands", metavar="FILE", help="path to compile_commands.json")
    commands.add_argument(
        "--prepare",
        metavar="NAME",
        choices=sorted(REPOS),
        help="make compile_commands.json first, with the recipe for a pinned repository: "
        + ", ".join(sorted(REPOS)),
    )
    parser.add_argument("--jobs", type=int, help="worker processes (default: half the cores)")
    parser.add_argument("--no-types", action="store_true", help="leave out class, struct and union definitions")
    parser.add_argument(
        "--pure-virtual",
        action="store_true",
        help="record `virtual void f() = 0;` as the definition of f when it has no other",
    )
    parser.add_argument("--resource-dir", help="clang 18 resource directory (default: ask the installed clang)")
    parser.add_argument("--json", metavar="FILE", help="write the counts, and every site left out, to FILE")
    args = parser.parse_args()
    if not os.path.isdir(args.checkout):
        sys.exit(f"not a directory: {args.checkout}")
    if args.prepare:
        compile_commands = prepare(args.prepare, args.checkout)
    else:
        compile_commands = os.path.abspath(args.compile_commands)
    stats = build(
        args.checkout,
        args.out,
        compile_commands,
        jobs=args.jobs,
        types=not args.no_types,
        pure_virtual=args.pure_virtual,
        resource=args.resource_dir,
        report=args.json,
    )
    if stats["translation_units"] == 0:
        sys.exit("clang_index: no translation unit could be parsed")


if __name__ == "__main__":
    main()
