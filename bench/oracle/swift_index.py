#!/usr/bin/env python3
"""Build a compiler-backed SCIP index of Swift call references.

    python3 bench/oracle/swift_index.py <checkout_dir> <out.scip> --config '<json>'

There is no SCIP indexer for Swift, so this script asks the Swift compiler
itself: `swiftc -index-store-path` writes down, for every name in every file
it compiles, which declaration the name resolved to. The script compiles the
modules of a checkout, reads that index store through `libIndexStore.so`
(with `ctypes`) and writes the answers as a SCIP file with `scip_write.py`.

The config lists the modules in dependency order:

    {
      "modules": [
        {"name": "ArgumentParserToolInfo", "sources": "Sources/ArgumentParserToolInfo"},
        {"name": "ArgumentParser", "sources": "Sources/ArgumentParser"}
      ],
      "flags": ["-D", "DEBUG"],      optional compiler flags, for every module
      "index_locals": true           optional, see below (default true)
    }

`sources` is a directory (or a list of directories and files) relative to
the checkout; every `*.swift` below it is compiled. A module may carry its
own `flags` too. Nothing is written into the checkout and nothing is
downloaded: modules, index store and module cache live in a temporary
directory and under `.cache/`.

What is written
---------------

Documents are the compiled files, with paths relative to the checkout.
Lines are 0-based, columns are 0-based UTF-8 bytes.

Definitions, each at its name token:

  * functions, methods, `init`, `deinit` and operator functions, with the
    extent of the whole declaration (attributes and modifiers to the closing
    brace of the body) as the enclosing range. A protocol requirement has no
    body and no enclosing range.
  * local functions, when `index_locals` is on (`-index-include-locals`).
    Without it the compiler does not index them, and a call inside one
    belongs to the function around it.
  * accessors that have a body. A getter goes by the name of its property
    (`subscript` for a subscript) and has the whole property declaration as
    its enclosing range, whether it is written `var x: Int { … }` or
    `get { … }`. `set`, `willSet`, `didSet`, `_read` and `_modify` stand at
    their keyword, with the accessor block as the enclosing range. Accessors
    of stored properties and accessor requirements of protocols are left out.
  * initializers the compiler synthesizes (memberwise, default), on the name
    of their type and without an enclosing range. They have no source, but
    `Foo(a: 1)` calls one.
  * types (struct, class, enum, protocol), so that an initializer can be
    related to its type. They are not callable and have no enclosing range.

References: every explicit reference to a function-like symbol, at the name
token, when the text there is the name the symbol goes by: its base name,
or for an initializer `init` or the name the type is written with
(`Foo(…)`, `Self(…)`, a typealias, a generic parameter). References the
compiler marks implicit are left out, and so are those whose text is
something else (`value(…)` calling `callAsFunction`).

Symbols are `swift . . . Type#name(hash).`: the base name, and as
disambiguator the first 8 hex digits of the SHA-1 of the compiler's USR, so
that overloads are distinct. Containing types come before it when the index
knows them (members of an extension get the extended type). Accessors are
`Type#property.get(hash).`. An initializer's name is `init`, whatever name
it is called through.

A protocol requirement and the method implementing it are different
symbols; a call through a protocol-typed value references the requirement.
The index store's `overrideOf` and `baseOf` relations are not used.

The index store gives the position of a name only, so enclosing ranges are
read off the source text by matching braces. They are checked against the
compiler: it names the function every reference is contained in, and the
summary counts the references whose innermost enclosing range is that
function, and lists the ones where it is not.

Toolchain
---------

The compiler is expected at `.cache/tools/swift/usr/bin/swiftc` (or under
`$SWIFT_TOOLCHAIN`), unpacked from the Ubuntu archive; none of it is
installed system-wide:

    cd bench/oracle/.cache/tools/swift && mkdir -p debs
    pool=https://archive.ubuntu.com/ubuntu/pool
    curl -fL -o debs/swiftlang_5.10.1-2_amd64.deb $pool/universe/s/swiftlang/swiftlang_5.10.1-2_amd64.deb
    curl -fL -o debs/libswiftlang_5.10.1-2_amd64.deb $pool/universe/s/swiftlang/libswiftlang_5.10.1-2_amd64.deb
    curl -fL -o debs/swiftlang-dev_5.10.1-2_all.deb $pool/universe/s/swiftlang/swiftlang-dev_5.10.1-2_all.deb
    curl -fL -o debs/libicu76_76.1-1ubuntu2_amd64.deb $pool/main/i/icu/libicu76_76.1-1ubuntu2_amd64.deb
    sha256sum -c <<'EOF'
    bb19d5d107d5793f3ebd0dbfdde5d1638f916fa9ad580f1cb19b30d794095cbc  debs/swiftlang_5.10.1-2_amd64.deb
    ac3ffe4feae1dcbaae39b20f49222a643e10c3b5c75a0e171a89ff7c86ec3564  debs/libswiftlang_5.10.1-2_amd64.deb
    f121604620761da549a9a8f76596f5948696d48953963d07f110d881d5e7878a  debs/swiftlang-dev_5.10.1-2_all.deb
    c289a52f92c9ab2a1783b6b5757c928bff228671f20473275a426798446a4ce1  debs/libicu76_76.1-1ubuntu2_amd64.deb
    EOF
    for deb in debs/*.deb; do dpkg-deb -x $deb .; done

The script sets `LD_LIBRARY_PATH` for the compiler itself. Only the Python
standard library is used.
"""

import argparse
import bisect
import collections
import ctypes
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import scip_write  # noqa: E402

CACHE = os.path.join(HERE, ".cache")
LINES_SHOWN = 40


def log(message):
    print(f"swift_index: {message}", file=sys.stderr)


# --------------------------------------------------------------------------
# Toolchain and compile
# --------------------------------------------------------------------------


def toolchain():
    """Paths of the unpacked compiler and the environment it runs in."""
    prefix = os.environ.get("SWIFT_TOOLCHAIN") or os.path.join(CACHE, "tools", "swift")
    swiftc = os.path.join(prefix, "usr", "bin", "swiftc")
    if not os.path.exists(swiftc):
        sys.exit(f"no Swift compiler at {swiftc}; see the setup in this script's docstring")
    # usr/bin/swiftc is a link into the directory that holds the real tools.
    lib = os.path.join(os.path.dirname(os.path.dirname(os.path.realpath(swiftc))), "lib")
    library = os.path.join(lib, "libIndexStore.so")
    if not os.path.exists(library):
        sys.exit(f"no libIndexStore.so at {library}")
    env = dict(os.environ)
    paths = [
        os.path.join(lib, "swift", "linux"),
        lib,
        os.path.join(prefix, "usr", "lib", "x86_64-linux-gnu"),
    ]
    if env.get("LD_LIBRARY_PATH"):
        paths.append(env["LD_LIBRARY_PATH"])
    env["LD_LIBRARY_PATH"] = os.pathsep.join(paths)
    return {"swiftc": swiftc, "library": library, "env": env}


def source_files(checkout, sources):
    """Every `*.swift` under the module's source directories, sorted."""
    if isinstance(sources, str):
        sources = [sources]
    found = set()
    for entry in sources:
        root = os.path.join(checkout, entry)
        if os.path.isfile(root):
            found.add(root)
            continue
        if not os.path.isdir(root):
            sys.exit(f"no such source directory: {root}")
        for base, _dirs, names in os.walk(root):
            found.update(os.path.join(base, name) for name in names if name.endswith(".swift"))
    return sorted(found)


def compile_module(tools, module, files, flags, work):
    """Compile one module into `work`; return (ok, diagnostics)."""
    out = os.path.join(work, "modules")
    os.makedirs(out, exist_ok=True)
    cmd = [
        tools["swiftc"],
        "-emit-module",
        "-module-name",
        module["name"],
        "-emit-module-path",
        os.path.join(out, module["name"] + ".swiftmodule"),
        "-I",
        out,
        "-index-store-path",
        os.path.join(work, "store"),
        "-index-ignore-system-modules",
        "-module-cache-path",
        os.path.join(CACHE, "swift-module-cache"),
    ]
    # A file named main.swift holds top-level code; anything else is a library.
    if not any(os.path.basename(path) == "main.swift" for path in files):
        cmd.append("-parse-as-library")
    cmd += flags
    cmd += files
    result = subprocess.run(
        cmd, cwd=work, env=tools["env"], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True
    )
    return result.returncode == 0, result.stdout or ""


# --------------------------------------------------------------------------
# Index store
# --------------------------------------------------------------------------

# indexstore_symbol_kind_t
KIND_ENUM = 5
KIND_STRUCT = 6
KIND_CLASS = 7
KIND_PROTOCOL = 8
KIND_EXTENSION = 9
KIND_FUNCTION = 12
KIND_VARIABLE = 13
KIND_INSTANCE_METHOD = 16
KIND_CLASS_METHOD = 17
KIND_STATIC_METHOD = 18
KIND_INSTANCE_PROPERTY = 19
KIND_CLASS_PROPERTY = 20
KIND_STATIC_PROPERTY = 21
KIND_CONSTRUCTOR = 22
KIND_DESTRUCTOR = 23

FUNCTION_KINDS = {
    KIND_FUNCTION,
    KIND_INSTANCE_METHOD,
    KIND_CLASS_METHOD,
    KIND_STATIC_METHOD,
    KIND_CONSTRUCTOR,
    KIND_DESTRUCTOR,
}
TYPE_KINDS = {KIND_ENUM, KIND_STRUCT, KIND_CLASS, KIND_PROTOCOL}
PROPERTY_KINDS = {KIND_VARIABLE, KIND_INSTANCE_PROPERTY, KIND_CLASS_PROPERTY, KIND_STATIC_PROPERTY}

# indexstore_symbol_subkind_t: getter, setter, willSet, didSet, addressors,
# `_read`, `_modify`, init accessor. An accessor has a function kind too.
ACCESSOR_SUBKINDS = {3, 4, 1000, 1001, 1002, 1003, 1014, 1015, 1016}
OPERATOR_SUBKINDS = {1008, 1009, 1010}

# indexstore_symbol_role_t
ROLE_DECLARATION = 1 << 0
ROLE_DEFINITION = 1 << 1
ROLE_REFERENCE = 1 << 2
ROLE_CALL = 1 << 5
ROLE_IMPLICIT = 1 << 8
REL_CHILD_OF = 1 << 9
REL_CALLED_BY = 1 << 13
REL_EXTENDED_BY = 1 << 14
REL_CONTAINED_BY = 1 << 16

PROPERTY_LOCAL = 1 << 7

DEPENDENCY_RECORD = 2

# SCIP SymbolInformation.Kind, for readers that want to tell symbols apart
# without parsing them.
SCIP_KIND = {
    KIND_ENUM: 11,
    KIND_STRUCT: 49,
    KIND_CLASS: 7,
    KIND_PROTOCOL: 42,
    KIND_FUNCTION: 17,
    KIND_INSTANCE_METHOD: 26,
    KIND_CLASS_METHOD: 80,
    KIND_STATIC_METHOD: 80,
    KIND_CONSTRUCTOR: 9,
    KIND_DESTRUCTOR: 26,
}
SCIP_PROTOCOL_METHOD = 68
SCIP_GETTER = 18
SCIP_SETTER = 45
SCIP_ACCESSOR = 72

Symbol = collections.namedtuple("Symbol", "usr name kind subkind properties")
Occurrence = collections.namedtuple("Occurrence", "line col roles symbol relations")
# A definition as it is written to SCIP: 0-based line and byte columns.
Definition = collections.namedtuple("Definition", "line col end_col symbol enclosing kind display usr")


class _StringRef(ctypes.Structure):
    _fields_ = [("data", ctypes.c_void_p), ("length", ctypes.c_size_t)]

    def text(self):
        if not self.data:
            return ""
        return ctypes.string_at(self.data, self.length).decode("utf-8", "replace")


class IndexStore:
    """The part of `indexstore/indexstore.h` this script needs.

    The header offers every callback-taking call in two forms: one taking a
    clang block, and one with an `_f` suffix taking a function pointer and
    a context. Only the second can be called from `ctypes`.
    """

    def __init__(self, library, path):
        lib = ctypes.CDLL(library)
        pointer = ctypes.c_void_p
        self._callback = ctypes.CFUNCTYPE(ctypes.c_bool, pointer, pointer)
        self._unit_callback = ctypes.CFUNCTYPE(ctypes.c_bool, pointer, _StringRef)

        def bind(name, result, *arguments):
            function = getattr(lib, name)
            function.restype = result
            function.argtypes = list(arguments)
            return function

        errors = ctypes.POINTER(pointer)
        self._error_description = bind("indexstore_error_get_description", ctypes.c_char_p, pointer)
        self._store_create = bind("indexstore_store_create", pointer, ctypes.c_char_p, errors)
        self._store_dispose = bind("indexstore_store_dispose", None, pointer)
        self._units_apply = bind(
            "indexstore_store_units_apply_f",
            ctypes.c_bool,
            pointer,
            ctypes.c_uint,
            pointer,
            self._unit_callback,
        )
        self._unit_create = bind("indexstore_unit_reader_create", pointer, pointer, ctypes.c_char_p, errors)
        self._unit_dispose = bind("indexstore_unit_reader_dispose", None, pointer)
        self._unit_is_system = bind("indexstore_unit_reader_is_system_unit", ctypes.c_bool, pointer)
        self._unit_has_main = bind("indexstore_unit_reader_has_main_file", ctypes.c_bool, pointer)
        self._unit_main = bind("indexstore_unit_reader_get_main_file", _StringRef, pointer)
        self._dependencies_apply = bind(
            "indexstore_unit_reader_dependencies_apply_f", ctypes.c_bool, pointer, pointer, self._callback
        )
        self._dependency_kind = bind("indexstore_unit_dependency_get_kind", ctypes.c_int, pointer)
        self._dependency_is_system = bind("indexstore_unit_dependency_is_system", ctypes.c_bool, pointer)
        self._dependency_name = bind("indexstore_unit_dependency_get_name", _StringRef, pointer)
        self._dependency_path = bind("indexstore_unit_dependency_get_filepath", _StringRef, pointer)
        self._record_create = bind(
            "indexstore_record_reader_create", pointer, pointer, ctypes.c_char_p, errors
        )
        self._record_dispose = bind("indexstore_record_reader_dispose", None, pointer)
        self._occurrences_apply = bind(
            "indexstore_record_reader_occurrences_apply_f", ctypes.c_bool, pointer, pointer, self._callback
        )
        self._occurrence_symbol = bind("indexstore_occurrence_get_symbol", pointer, pointer)
        self._occurrence_roles = bind("indexstore_occurrence_get_roles", ctypes.c_uint64, pointer)
        self._occurrence_line_col = bind(
            "indexstore_occurrence_get_line_col",
            None,
            pointer,
            ctypes.POINTER(ctypes.c_uint),
            ctypes.POINTER(ctypes.c_uint),
        )
        self._relations_apply = bind(
            "indexstore_occurrence_relations_apply_f", ctypes.c_bool, pointer, pointer, self._callback
        )
        self._relation_roles = bind("indexstore_symbol_relation_get_roles", ctypes.c_uint64, pointer)
        self._relation_symbol = bind("indexstore_symbol_relation_get_symbol", pointer, pointer)
        self._symbol_usr = bind("indexstore_symbol_get_usr", _StringRef, pointer)
        self._symbol_name = bind("indexstore_symbol_get_name", _StringRef, pointer)
        self._symbol_kind = bind("indexstore_symbol_get_kind", ctypes.c_int, pointer)
        self._symbol_subkind = bind("indexstore_symbol_get_subkind", ctypes.c_int, pointer)
        self._symbol_properties = bind("indexstore_symbol_get_properties", ctypes.c_uint64, pointer)

        self._store = self._checked(self._store_create, path)

    def _checked(self, create, *arguments):
        """Call a `create` function whose last parameter receives an error."""
        error = ctypes.c_void_p()
        handle = create(*arguments[:-1], os.fsencode(arguments[-1]), ctypes.byref(error))
        if not handle:
            description = self._error_description(error) if error else b"unknown error"
            sys.exit(f"index store: {description.decode('utf-8', 'replace')}")
        return handle

    def close(self):
        self._store_dispose(self._store)
        self._store = None

    def units(self):
        names = []

        def visit(_context, name):
            names.append(name.text())
            return True

        self._units_apply(self._store, 1, None, self._unit_callback(visit))
        return names

    def unit(self, name):
        """(main file, [(record name, source path)]) or None for a system unit."""
        reader = self._checked(self._unit_create, self._store, name)
        try:
            if self._unit_is_system(reader) or not self._unit_has_main(reader):
                return None
            records = []

            def visit(_context, dependency):
                if self._dependency_kind(dependency) == DEPENDENCY_RECORD and not self._dependency_is_system(
                    dependency
                ):
                    records.append(
                        (self._dependency_name(dependency).text(), self._dependency_path(dependency).text())
                    )
                return True

            self._dependencies_apply(reader, None, self._callback(visit))
            return self._unit_main(reader).text(), records
        finally:
            self._unit_dispose(reader)

    def _symbol(self, handle):
        return Symbol(
            self._symbol_usr(handle).text(),
            self._symbol_name(handle).text(),
            self._symbol_kind(handle),
            self._symbol_subkind(handle),
            self._symbol_properties(handle),
        )

    def occurrences(self, record):
        """Every occurrence of one record; lines and columns are 1-based."""
        reader = self._checked(self._record_create, self._store, record)
        found = []
        line = ctypes.c_uint()
        col = ctypes.c_uint()

        def visit(_context, occurrence):
            relations = []

            def relation(_context, handle):
                relations.append((self._relation_roles(handle), self._symbol(self._relation_symbol(handle))))
                return True

            self._relations_apply(occurrence, None, self._callback(relation))
            self._occurrence_line_col(occurrence, ctypes.byref(line), ctypes.byref(col))
            found.append(
                Occurrence(
                    line.value,
                    col.value,
                    self._occurrence_roles(occurrence),
                    self._symbol(self._occurrence_symbol(occurrence)),
                    relations,
                )
            )
            return True

        try:
            self._occurrences_apply(reader, None, self._callback(visit))
        finally:
            self._record_dispose(reader)
        return found


# --------------------------------------------------------------------------
# Source text: tokens and extents
# --------------------------------------------------------------------------

# The index store gives the position of a name, not the extent of the
# declaration it names. The extent is read off the source: tokens are found
# with comments and string literals set aside, and braces are matched.
#
# Source bytes are decoded as Latin-1, so that one character is one byte and
# every index into the text is a UTF-8 byte offset.

_IDENT = r"[A-Za-z_$\x80-\xff][A-Za-z0-9_$\x80-\xff]*"
_SIMPLE = re.compile(
    r"(?P<skip>\s+|//[^\n]*)"
    r"|(?P<token>`[^`\n]*`|" + _IDENT + r"|[0-9][0-9A-Za-z_]*|#[A-Za-z]+)"
)
_IDENT_AT = re.compile(r"`[^`\n]*`|" + _IDENT)
_COMMENT_EDGE = re.compile(r"/\*|\*/")
_OPERATOR_CHARS = set("/=-+!*%<>&|^~?.")  # the ASCII ones
_STRING_PATTERNS = {}


def as_source(name):
    """A name from the index store, spelled the way `Source.text` spells it."""
    return name.encode("utf-8").decode("latin-1")


def _block_comment_end(text, pos):
    """Offset just past the `/* … */` starting at pos; comments nest."""
    depth = 0
    while True:
        match = _COMMENT_EDGE.search(text, pos)
        if match is None:
            return len(text)
        pos = match.end()
        depth += 1 if match.group() == "/*" else -1
        if depth == 0:
            return pos


def _string_end(text, pos, hashes, tokens):
    """Offset just past the string literal whose opening quote is at pos.

    `hashes` is the number of `#` before the quote (`#"raw"#`). The code
    inside an interpolation `\\( … )` is lexed into `tokens` like any other.
    """
    multiline = text.startswith('"""', pos)
    quote = '"""' if multiline else '"'
    close = quote + "#" * hashes
    escape = "\\" + "#" * hashes
    pattern = _STRING_PATTERNS.get((close, multiline))
    if pattern is None:
        source = re.escape(escape) + "|" + re.escape(close) + ("" if multiline else "|\n")
        pattern = _STRING_PATTERNS[(close, multiline)] = re.compile(source)
    pos += len(quote)
    while True:
        match = pattern.search(text, pos)
        if match is None:
            return len(text)
        if match.group() == close:
            return match.end()
        if match.group() == "\n":
            return match.start()  # unterminated: carry on at the line break
        pos = match.end()
        if text.startswith("(", pos):
            pos = _lex(text, pos + 1, tokens, interpolation=True)
        else:
            pos += 1


def _lex(text, pos, tokens, interpolation=False):
    """Append (offset, text) tokens from pos on; return the offset reached.

    Identifiers, keywords, numbers and `#directives` are whole tokens; every
    other character is a token of its own. Inside an interpolation, lexing
    stops after the `)` that closes it.
    """
    depth = 0
    end = len(text)
    while pos < end:
        match = _SIMPLE.match(text, pos)
        if match is not None:
            if match.lastgroup == "token":
                tokens.append((pos, match.group()))
            pos = match.end()
            continue
        char = text[pos]
        if text.startswith("/*", pos):
            pos = _block_comment_end(text, pos)
            continue
        if char == '"':
            pos = _string_end(text, pos, 0, tokens)
            continue
        if char == "#":
            after = pos
            while after < end and text[after] == "#":
                after += 1
            if after < end and text[after] == '"':
                pos = _string_end(text, after, after - pos, tokens)
                continue
            if after < end and text[after] == "/":
                # An extended regex literal, `#/ … /#`.
                close = text.find("/" + "#" * (after - pos), after + 1)
                pos = end if close < 0 else close + 1 + (after - pos)
                continue
        if interpolation:
            if char == "(":
                depth += 1
            elif char == ")":
                if depth == 0:
                    return pos + 1
                depth -= 1
        tokens.append((pos, char))
        pos += 1
    return pos


# Words that may stand before `func`, `init`, `var`, `subscript` or an
# accessor keyword as part of the declaration.
_MODIFIERS = {
    "public", "private", "fileprivate", "internal", "open", "package",
    "static", "class", "final", "override", "mutating", "nonmutating",
    "convenience", "required", "indirect", "prefix", "postfix", "infix",
    "dynamic", "optional", "lazy", "weak", "unowned", "nonisolated",
    "isolated", "distributed", "consuming", "borrowing", "__consuming",
}  # fmt: skip

# A token that ends a signature without a body having begun.
_SIGNATURE_STOP = {
    "}", "func", "var", "let", "init", "deinit", "subscript", "struct",
    "class", "enum", "protocol", "extension", "typealias", "import", "case",
    "actor", "associatedtype", "operator", "precedencegroup", "#if", "#else",
    "#elseif", "#endif",
}  # fmt: skip

ACCESSOR_KEYWORDS = {
    "get", "set", "willSet", "didSet", "_read", "_modify", "read", "modify",
    "unsafeAddress", "unsafeMutableAddress", "init",
}  # fmt: skip

_EFFECTS = {"async", "throws", "rethrows", "reasync"}


class Source:
    """One Swift file: its text, its tokens and its matched brackets."""

    def __init__(self, data):
        self.text = data.decode("latin-1")
        self.line_starts = [0] + [match.end() for match in re.finditer("\n", self.text)]
        tokens = []
        _lex(self.text, 0, tokens)
        self.starts = [start for start, _ in tokens]
        self.tokens = [token for _, token in tokens]
        self.index = {start: number for number, start in enumerate(self.starts)}
        # Opening bracket -> closing bracket and back, by token number.
        self.partner = {}
        stack = []
        for number, token in enumerate(self.tokens):
            if token in ("(", "[", "{"):
                stack.append(number)
            elif token in (")", "]", "}") and stack:
                opener = stack.pop()
                self.partner[opener] = number
                self.partner[number] = opener

    def offset(self, line, col):
        """Offset of a 1-based line and column, or -1 when outside the file."""
        if not 1 <= line <= len(self.line_starts):
            return -1
        return self.line_starts[line - 1] + col - 1

    def position(self, offset):
        """0-based (line, column) of an offset."""
        line = bisect.bisect_right(self.line_starts, offset) - 1
        return line, offset - self.line_starts[line]

    def name_length(self, offset, name, operator=False, declared=False):
        """Length of the token at offset if it is `name` as written, else 0."""
        text = self.text
        name = as_source(name)
        if text.startswith(name, offset):
            end = offset + len(name)
            following = text[end : end + 1]
            if operator:
                # `func ~=<T>(…)` declares `~=`: there the `<` opens the
                # generic parameters. Anywhere else it is part of the operator.
                boundary = following not in _OPERATOR_CHARS or (declared and following == "<")
            else:
                boundary = _IDENT_AT.match(following) is None and not following.isdigit()
            if boundary:
                return len(name)
        quoted = "`" + name + "`"
        if text.startswith(quoted, offset):
            return len(quoted)
        return 0

    def identifier_at(self, offset):
        """The identifier starting at offset, or ''."""
        match = _IDENT_AT.match(self.text, offset)
        return match.group() if match else ""

    def _declaration_start(self, number):
        """Token number where the declaration introduced at `number` begins.

        Walks back over modifiers and attributes (`@inlinable`,
        `@available(…)`), which may stand on earlier lines.
        """
        first = number
        while first > 0:
            step = self._modifier_before(first)
            if step < 0:
                break
            if self.tokens[step] != "@" and not self._same_line(step, first):
                # A modifier on a line of its own. A word that only ends the
                # statement before (`case optional`) is not one.
                if not self._first_on_line(step) and self._modifier_before(step) < 0:
                    break
            first = step
        return first

    def _modifier_before(self, number):
        """Start of the modifier or attribute ending just before a token, or -1."""
        before = number - 1
        if before < 0:
            return -1
        if self.tokens[before] == ")" and before in self.partner:
            opener = self.partner[before]
            if opener == before - 2 and self.tokens[before - 1] in ("set", "unsafe", "safe"):
                # `private(set)`, `unowned(unsafe)`
                return opener - 1 if opener > 0 and self.tokens[opener - 1] in _MODIFIERS else -1
            return self._attribute_start(opener - 1)  # `@available(…)`
        attribute = self._attribute_start(before)
        if attribute >= 0:
            return attribute
        return before if self.tokens[before] in _MODIFIERS else -1

    def _first_on_line(self, number):
        start = self.starts[number]
        line = self.position(start)[0]
        return not self.text[self.line_starts[line] : start].strip()

    def _attribute_start(self, number):
        """Token number of the `@` if tokens up to `number` are `@a.b`, else -1."""
        if number < 0:
            return -1
        while number >= 2 and self.tokens[number - 1] == "." and _IDENT_AT.match(self.tokens[number]):
            number -= 2
        if number >= 1 and self.tokens[number - 1] == "@" and _IDENT_AT.match(self.tokens[number]):
            return number - 1
        return -1

    def _same_line(self, first, second):
        return self.position(self.starts[first])[0] == self.position(self.starts[second])[0]

    def _extent(self, first, close):
        """Enclosing range from token `first` to the closing brace `close`."""
        start = self.starts[first]
        line, col = self.position(start)
        if not self.text[self.line_starts[line] : start].strip():
            col = 0  # the declaration is the first thing on its line
        end_line, end_col = self.position(self.starts[close])
        return (line, col, end_line, end_col + 1)

    def _body(self, number):
        """Token number of the `{` opening the body declared from `number`, or -1."""
        number += 1
        count = len(self.tokens)
        while number < count:
            token = self.tokens[number]
            if token == "{":
                return number if number in self.partner else -1
            if token in ("(", "["):
                if number not in self.partner:
                    return -1
                number = self.partner[number]
            elif token in _SIGNATURE_STOP:
                return -1
            number += 1
        return -1

    def function_extent(self, offset):
        """Extent of the function whose name token (or `init`) is at offset."""
        name = self.index.get(offset)
        if name is None:
            return None
        body = self._body(name)
        if body < 0:
            return None
        introducer = name
        if name > 0 and self.tokens[name - 1] == "func":
            introducer = name - 1
        return self._extent(self._declaration_start(introducer), self.partner[body])

    def accessor_extent(self, offset):
        """Extent of the accessor block whose keyword is at offset, or None."""
        keyword = self.index.get(offset)
        if keyword is None:
            return None
        number = keyword + 1
        count = len(self.tokens)
        # `set(newValue)`, `get async throws`, `get throws(Failure)`.
        while number < count:
            token = self.tokens[number]
            if token == "(" and number in self.partner:
                number = self.partner[number] + 1
            elif token in _EFFECTS:
                number += 1
            else:
                break
        if number >= count or self.tokens[number] != "{" or number not in self.partner:
            return None
        return self._extent(self._declaration_start(keyword), self.partner[number])

    def enclosing_brace(self, offset):
        """Offset of the `{` that encloses the token at offset, or -1."""
        number = self.index.get(offset, 0) - 1
        while number >= 0:
            token = self.tokens[number]
            if token == "{":
                return self.starts[number]
            if token in (")", "]", "}") and number in self.partner:
                number = self.partner[number]
            number -= 1
        return -1

    def property_extent(self, name_offset, brace_offset):
        """Extent of a property (or subscript) whose body opens at brace_offset."""
        name = self.index.get(name_offset)
        brace = self.index.get(brace_offset)
        if name is None or brace is None or brace not in self.partner:
            return None
        introducer = name
        if name > 0 and self.tokens[name - 1] in ("var", "let"):
            introducer = name - 1
        return self._extent(self._declaration_start(introducer), self.partner[brace])


# --------------------------------------------------------------------------
# From index store to SCIP
# --------------------------------------------------------------------------


def base_name(name):
    """`total(_:)` -> `total`, `+(_:_:)` -> `+`, `deinit` -> `deinit`."""
    cut = name.find("(", 1)
    return name if cut < 0 else name[:cut]


def is_accessor(symbol):
    return symbol.kind in FUNCTION_KINDS and symbol.subkind in ACCESSOR_SUBKINDS


def is_function(symbol):
    """Functions, methods, initializers, deinitializers; not accessors."""
    return symbol.kind in FUNCTION_KINDS and symbol.subkind not in ACCESSOR_SUBKINDS


def related(occurrence, role):
    """The first symbol the occurrence has the given relation to, or None."""
    for roles, symbol in occurrence.relations:
        if roles & role:
            return symbol
    return None


class Builder:
    """Collects what the index store says and writes it as SCIP."""

    def __init__(self, checkout):
        self.checkout = checkout
        self.files = {}  # relative path -> list of Occurrence
        self.sources = {}  # relative path -> Source
        self.symbols = {}  # USR -> Symbol
        self.parent = {}  # USR -> USR of the declaration it is a child of
        self.extended = {}  # USR of an extension -> USR of the extended type
        self.declared_at = {}  # (path, USR) -> (line, col) of a property's name
        self.symbol_strings = {}  # USR -> SCIP symbol
        self.string_owner = {}  # SCIP symbol -> USR
        self.definitions = collections.defaultdict(list)  # path -> [Definition]
        self.defined = set()  # USRs with a definition
        self.counts = collections.Counter()
        self.skipped = collections.Counter()  # (reason, symbol name) -> count
        self.disagreements = []  # references the extents put in another function

    # -- reading ------------------------------------------------------------

    def read(self, store, compiled):
        """Read the records of every compiled file; return the files without one."""
        wanted = {os.path.realpath(path) for path in compiled}
        seen_records = set()
        indexed = set()
        for name in sorted(store.units()):
            unit = store.unit(name)
            if unit is None:
                continue
            main, records = unit
            if os.path.realpath(main) not in wanted:
                continue
            indexed.add(os.path.realpath(main))
            for record, path in records:
                real = os.path.realpath(path)
                if real not in wanted or (record, real) in seen_records:
                    continue
                seen_records.add((record, real))
                relative = os.path.relpath(real, self.checkout).replace(os.sep, "/")
                self.files.setdefault(relative, []).extend(store.occurrences(record))
        for path in wanted:
            relative = os.path.relpath(path, self.checkout).replace(os.sep, "/")
            self.files.setdefault(relative, [])
            with open(path, "rb") as handle:
                self.sources[relative] = Source(handle.read())
        return sorted(wanted - indexed)

    def collect(self):
        """What the occurrences say about symbols: names, parents, extensions."""
        for path, occurrences in self.files.items():
            unique = {}
            for occurrence in occurrences:
                key = (occurrence.line, occurrence.col, occurrence.symbol.usr, occurrence.roles)
                unique.setdefault(key, occurrence)
            occurrences[:] = sorted(unique.values(), key=lambda o: (o.line, o.col, o.symbol.usr))
            for occurrence in occurrences:
                symbol = occurrence.symbol
                self.symbols.setdefault(symbol.usr, symbol)
                for _roles, other in occurrence.relations:
                    self.symbols.setdefault(other.usr, other)
                if occurrence.roles & (ROLE_DEFINITION | ROLE_DECLARATION):
                    parent = related(occurrence, REL_CHILD_OF)
                    if parent is not None:
                        self.parent.setdefault(symbol.usr, parent.usr)
                    if symbol.kind in PROPERTY_KINDS:
                        self.declared_at.setdefault((path, symbol.usr), (occurrence.line, occurrence.col))
                extension = related(occurrence, REL_EXTENDED_BY)
                if extension is not None:
                    self.extended.setdefault(extension.usr, symbol.usr)

    # -- symbols ------------------------------------------------------------

    def containers(self, usr):
        """Descriptors of the declarations around a symbol, outermost first."""
        parts = []
        seen = set()
        current = self.parent.get(usr)
        while current is not None and current not in seen:
            seen.add(current)
            current = self.extended.get(current, current)
            symbol = self.symbols.get(current)
            if symbol is None:
                break
            if symbol.kind in TYPE_KINDS or symbol.kind == KIND_EXTENSION:
                parts.append(scip_write.escape(symbol.name) + "#")
            elif symbol.kind in PROPERTY_KINDS:
                parts.append(scip_write.escape(base_name(symbol.name)) + ".")
            else:
                break  # a local function: the function around it is not part of its name
            current = self.parent.get(current)
        return "".join(reversed(parts))

    def container_type(self, usr):
        """Name of the type a member belongs to, or ''."""
        parent = self.parent.get(usr)
        parent = self.extended.get(parent, parent)
        symbol = self.symbols.get(parent)
        if symbol is not None and (symbol.kind in TYPE_KINDS or symbol.kind == KIND_EXTENSION):
            return symbol.name
        return ""

    def symbol_string(self, usr, name=None):
        """The SCIP symbol of a function-like symbol or a type."""
        cached = self.symbol_strings.get(usr)
        if cached is not None:
            return cached
        symbol = self.symbols[usr]
        if symbol.kind in TYPE_KINDS:
            descriptor = scip_write.escape(symbol.name) + "#"
        else:
            digest = hashlib.sha1(usr.encode("utf-8")).hexdigest()[:8]
            descriptor = f"{scip_write.escape(name or base_name(symbol.name))}({digest})."
        text = scip_write.symbol("swift", self.containers(usr) + descriptor)
        owner = self.string_owner.setdefault(text, usr)
        if owner != usr:
            if symbol.kind not in TYPE_KINDS:
                sys.exit(f"two declarations share the symbol {text}: {owner} and {usr}")
            # Two types of one name, private to different files.
            self.counts["type symbols shared by several types"] += 1
        self.symbol_strings[usr] = text
        return text

    # -- definitions --------------------------------------------------------

    def _define(self, path, usr, offset, length, enclosing, kind, display, name=None):
        source = self.sources[path]
        line, col = source.position(offset)
        self.definitions[path].append(
            Definition(line, col, col + length, self.symbol_string(usr, name), enclosing, kind, display, usr)
        )
        self.defined.add(usr)

    def define_all(self):
        for path, occurrences in self.files.items():
            source = self.sources[path]
            for occurrence in occurrences:
                if not occurrence.roles & (ROLE_DEFINITION | ROLE_DECLARATION):
                    continue
                symbol = occurrence.symbol
                offset = source.offset(occurrence.line, occurrence.col)
                implicit = bool(occurrence.roles & ROLE_IMPLICIT)
                if symbol.kind in TYPE_KINDS:
                    if not implicit:
                        self._define_type(path, source, symbol, offset)
                elif is_accessor(symbol):
                    if not implicit:
                        self._define_accessor(path, source, symbol, offset)
                elif is_function(symbol):
                    if implicit:
                        self._define_implicit(path, source, symbol, offset)
                    else:
                        self._define_function(path, source, symbol, offset)

    def _define_type(self, path, source, symbol, offset):
        length = source.name_length(offset, symbol.name)
        if not length:
            self.skipped[("type definition: text is not the name", symbol.name)] += 1
            return
        self._define(path, symbol.usr, offset, length, None, SCIP_KIND[symbol.kind], symbol.name)
        self.counts["type definitions"] += 1

    def _define_function(self, path, source, symbol, offset):
        operator = symbol.subkind in OPERATOR_SUBKINDS
        length = source.name_length(offset, base_name(symbol.name), operator, declared=True)
        if not length:
            self.skipped[("definition: text is not the name", symbol.name)] += 1
            return
        parent = self.symbols.get(self.parent.get(symbol.usr))
        requirement = parent is not None and parent.kind == KIND_PROTOCOL
        enclosing = None if requirement else source.function_extent(offset)
        kind = SCIP_PROTOCOL_METHOD if requirement else SCIP_KIND[symbol.kind]
        self._define(path, symbol.usr, offset, length, enclosing, kind, symbol.name)
        if requirement:
            self.counts["protocol requirements"] += 1
        elif enclosing is None:
            self.counts["function definitions without a body found"] += 1
        if symbol.properties & PROPERTY_LOCAL:
            self.counts["local function definitions"] += 1
        elif symbol.kind == KIND_CONSTRUCTOR:
            self.counts["initializer definitions"] += 1
        elif symbol.kind == KIND_DESTRUCTOR:
            self.counts["deinitializer definitions"] += 1
        elif symbol.subkind in OPERATOR_SUBKINDS:
            self.counts["operator definitions"] += 1
        elif symbol.kind == KIND_FUNCTION:
            self.counts["free function definitions"] += 1
        else:
            self.counts["method definitions"] += 1

    def _define_implicit(self, path, source, symbol, offset):
        """A synthesized initializer sits on the name of its type."""
        if symbol.kind != KIND_CONSTRUCTOR:
            return
        length = source.name_length(offset, self.container_type(symbol.usr))
        if not length:
            self.skipped[("implicit initializer: text is not the type", symbol.name)] += 1
            return
        self._define(path, symbol.usr, offset, length, None, SCIP_KIND[symbol.kind], symbol.name)
        self.counts["implicit initializer definitions"] += 1

    def _define_accessor(self, path, source, symbol, offset):
        owner = self.symbols.get(self.parent.get(symbol.usr))
        if owner is None:
            self.skipped[("accessor: no property", symbol.name)] += 1
            return
        if source.text.startswith("{", offset):
            # `var x: Int { … }`: the getter is the property's whole body.
            keyword = "get"
            brace = offset
        else:
            keyword = source.identifier_at(offset)
            if keyword not in ACCESSOR_KEYWORDS:
                self.skipped[("accessor: text is not an accessor keyword", symbol.name)] += 1
                return
            enclosing = source.accessor_extent(offset)
            if enclosing is None:
                # `var x: Int { get }` in a protocol: nothing to enclose.
                self.counts["accessors without a body (left out)"] += 1
                return
            brace = source.enclosing_brace(offset)
        length = len(keyword)
        if keyword == "get":
            # A getter goes by the name of its property and spans all of it.
            declared = self.declared_at.get((path, owner.usr))
            if declared is None:
                self.skipped[("accessor: property not declared in this file", symbol.name)] += 1
                return
            offset = source.offset(*declared)
            length = source.name_length(offset, base_name(owner.name))
            enclosing = source.property_extent(offset, brace)
            if enclosing is None or not length:
                self.skipped[("accessor: property declaration not found", symbol.name)] += 1
                return
        kind = {"get": SCIP_GETTER, "set": SCIP_SETTER}.get(keyword, SCIP_ACCESSOR)
        display = symbol.name or f"{keyword}:{owner.name}"
        self._define(path, symbol.usr, offset, length, enclosing, kind, display, name=keyword)
        self.counts["accessor definitions"] += 1

    # -- references ---------------------------------------------------------

    def reference(self, source, occurrence):
        """(offset, length) of the name token of a reference, or None."""
        symbol = occurrence.symbol
        offset = source.offset(occurrence.line, occurrence.col)
        written = base_name(symbol.name)
        length = source.name_length(offset, written, symbol.subkind in OPERATOR_SUBKINDS)
        if not length and symbol.kind == KIND_CONSTRUCTOR:
            # `Foo(…)`: the initializer is referenced at the name of the type.
            written = source.identifier_at(offset)
            length = len(written)
        if not length:
            self.skipped[("reference: text is not the name", symbol.name)] += 1
            return None
        if symbol.kind == KIND_CONSTRUCTOR and symbol.usr in self.defined:
            if written == "init":
                how = "`init`"
            elif written.strip("`") == as_source(self.container_type(symbol.usr)):
                how = "the type name"
            elif written == "Self":
                how = "`Self`"
            else:
                how = "another name (typealias, generic parameter, associated type)"
            self.counts[f"initializer references written as {how}"] += 1
        return offset, length

    def write(self, out):
        index = scip_write.Index()
        for path in sorted(self.files):
            document = index.document(path, "swift")
            source = self.sources[path]
            # A synthesized initializer shares the token of its type; the type goes first.
            definitions = sorted(
                self.definitions.get(path, ()), key=lambda d: (d.line, d.col, d.symbol.endswith(")."))
            )
            for d in definitions:
                document.define(
                    d.symbol,
                    d.line,
                    d.col,
                    d.end_col,
                    enclosing=d.enclosing,
                    kind=d.kind,
                    display_name=d.display,
                )
                self.counts["definitions"] += 1
                if d.symbol.endswith(")."):
                    self.counts["callable definitions"] += 1
                    if d.enclosing is not None:
                        self.counts["callable definitions with an enclosing range"] += 1
            callers = [d for d in definitions if d.enclosing is not None]
            written = set()
            for occurrence in self.files[path]:
                symbol = occurrence.symbol
                if not occurrence.roles & ROLE_REFERENCE or not is_function(symbol):
                    continue
                if occurrence.roles & ROLE_IMPLICIT:
                    self.counts["implicit references (left out)"] += 1
                    continue
                found = self.reference(source, occurrence)
                if found is None or (found[0], symbol.usr) in written:
                    continue
                written.add((found[0], symbol.usr))
                offset, length = found
                line, col = source.position(offset)
                document.refer(self.symbol_string(symbol.usr), line, col, col + length)
                self.counts["references"] += 1
                in_repo = symbol.usr in self.defined
                if in_repo:
                    self.counts["references to definitions in the modules"] += 1
                self._count_call_shape(source, occurrence, offset + length, in_repo)
                self._check_container(path, callers, occurrence, line, col)
        os.makedirs(os.path.dirname(out), exist_ok=True)
        index.write(out)
        self.counts["documents"] = len(self.files)

    def _count_call_shape(self, source, occurrence, end, in_repo):
        """How a reference the compiler calls a call (or not) is written."""
        if not in_repo:
            return
        following = source.text[end : end + 200].lstrip(" \t")[:1]
        operator = occurrence.symbol.subkind in OPERATOR_SUBKINDS
        if occurrence.roles & ROLE_CALL:
            self.counts["calls of definitions in the modules"] += 1
            if operator:
                shape = "operator followed by `(`" if following == "(" else "operator"
            else:
                shape = {"(": "name(", "{": "name {", "<": "name<"}.get(following, "other")
            self.counts[f"calls written `{shape}`"] += 1
        elif following == "(" and not operator:
            self.counts["references that are not calls but are followed by `(`"] += 1

    def _check_container(self, path, definitions, occurrence, line, col):
        """Compare the brace-matched extents with the compiler's own container.

        The index store names the function a reference is contained in
        (`calledBy`, `containedBy`). The innermost definition whose extent
        holds the reference has to be that function.
        """
        expected = related(occurrence, REL_CALLED_BY)
        if expected is None or expected.kind not in FUNCTION_KINDS:
            # Not a call: the container is the declaration around the
            # reference, which may be a variable inside a function.
            expected = related(occurrence, REL_CONTAINED_BY)
            while expected is not None and expected.kind in PROPERTY_KINDS:
                parent = self.parent.get(expected.usr)
                if parent is None and expected.properties & PROPERTY_LOCAL:
                    # A local variable, and locals are not indexed.
                    self.counts["references whose compiler container has no definition here"] += 1
                    return
                expected = self.symbols.get(parent)
        if expected is not None and expected.kind not in FUNCTION_KINDS:
            expected = None
        best = None
        for definition in definitions:
            start_line, start_col, end_line, end_col = definition.enclosing
            if (start_line, start_col) <= (line, col) <= (end_line, end_col):
                span = (end_line - start_line, end_col - start_col)
                if best is None or span < best[0]:
                    best = (span, definition.usr)
        found = best[1] if best else None
        if expected is not None and expected.usr not in self.defined:
            # An implicit accessor, or a local function that is not indexed.
            self.counts["references whose compiler container has no definition here"] += 1
        elif (expected.usr if expected else None) == found:
            self.counts["references whose container agrees with the compiler"] += 1
        else:
            self.counts["references whose container DISAGREES with the compiler"] += 1
            if len(self.disagreements) < LINES_SHOWN:
                self.disagreements.append(
                    f"{path}:{occurrence.line}:{occurrence.col} {occurrence.symbol.name}: compiler says "
                    f"{expected.name if expected else 'no function'}, extents say "
                    f"{self.symbols[found].name if found else 'no function'}"
                )


# --------------------------------------------------------------------------
# Entry points
# --------------------------------------------------------------------------

SUMMARY_ORDER = [
    "documents",
    "definitions",
    "callable definitions",
    "callable definitions with an enclosing range",
    "references",
    "references to definitions in the modules",
]


def build(checkout, out, config, work=None):
    """Compile the modules of `checkout`, write `out`; return the summary."""
    checkout = os.path.realpath(checkout)
    out = os.path.abspath(out)
    tools = toolchain()
    keep = work is not None
    work = os.path.abspath(work) if keep else tempfile.mkdtemp(prefix="swift-index-")
    if os.path.commonpath([work, checkout]) == checkout:
        sys.exit("the work directory must be outside the checkout")
    shutil.rmtree(os.path.join(work, "store"), ignore_errors=True)
    os.makedirs(work, exist_ok=True)
    flags = list(config.get("flags", []))
    if config.get("index_locals", True):
        flags.append("-index-include-locals")
    summary = {"modules": [], "compile errors": 0}
    try:
        compiled = []
        for module in config["modules"]:
            files = source_files(checkout, module["sources"])
            if not files:
                sys.exit(f"module {module['name']}: no Swift files under {module['sources']}")
            ok, diagnostics = compile_module(
                tools, module, files, flags + list(module.get("flags", [])), work
            )
            errors = [line for line in diagnostics.splitlines() if "error:" in line]
            summary["modules"].append(
                {
                    "name": module["name"],
                    "files": len(files),
                    "errors": len(errors),
                    "warnings": sum("warning:" in line for line in diagnostics.splitlines()),
                }
            )
            summary["compile errors"] += len(errors)
            if not ok:
                for line in (errors or diagnostics.splitlines())[:LINES_SHOWN]:
                    log(line)
                sys.exit(f"module {module['name']} did not compile; no index written")
            compiled += files
        store = IndexStore(tools["library"], os.path.join(work, "store"))
        builder = Builder(checkout)
        missing = builder.read(store, compiled)
        store.close()
        if missing:
            sys.exit(f"the compiler wrote no index for {len(missing)} file(s), such as {missing[0]}")
        builder.collect()
        builder.define_all()
        builder.write(out)
    finally:
        if not keep:
            shutil.rmtree(work, ignore_errors=True)
    summary["counts"] = dict(builder.counts)
    summary["skipped"] = {f"{reason}: {name}": n for (reason, name), n in sorted(builder.skipped.items())}
    summary["container disagreements"] = list(builder.disagreements)
    return summary


def print_summary(summary, out):
    print(f"swift index written to {out}")
    for module in summary["modules"]:
        print(
            f"  module {module['name']:<28} {module['files']:>4} files  "
            f"{module['errors']} errors  {module['warnings']} warnings"
        )
    print(f"  compile errors                 {summary['compile errors']}")
    counts = summary["counts"]
    for name in SUMMARY_ORDER:
        print(f"  {name:<46} {counts.get(name, 0)}")
    print("  detail:")
    for name in sorted(counts):
        if name not in SUMMARY_ORDER:
            print(f"    {name:<78} {counts[name]}")
    if summary["skipped"]:
        print("  occurrences left out because the text at their position is not their name:")
        for name, count in summary["skipped"].items():
            print(f"    {name:<78} {count}")
    for line in summary["container disagreements"]:
        print(f"  container disagreement: {line}")


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("checkout", help="the repository checkout to index")
    parser.add_argument("out", help="the SCIP file to write")
    parser.add_argument("--config", required=True, help="JSON: the modules to compile, in dependency order")
    parser.add_argument("--work", help="keep modules and index store in this directory (default: temporary)")
    args = parser.parse_args()
    summary = build(args.checkout, args.out, json.loads(args.config), work=args.work)
    print_summary(summary, args.out)


if __name__ == "__main__":
    main()
