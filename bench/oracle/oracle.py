#!/usr/bin/env python3
"""Score Ariadne's call edges against a compiler-grade SCIP index.

For each pinned repository in repos.json this script:

  1. checks the repository out at its pinned commit,
  2. builds a SCIP index with the language's compiler-backed indexer,
  3. indexes the same checkout with the `ariadne` binary under test,
  4. compares the two and reports precision and recall.

Definitions (see README.md in this directory for the reasoning):

  oracle call site   a reference occurrence in call position (`name(`) whose
                     symbol is a function or method defined in the repository
  oracle edge        (enclosing function, referenced function) of such a site
  Ariadne edge       (caller symbol, callee symbol) of a linked row in `calls`
  correct site       Ariadne's callee is the definition the compiler names at
                     that position, and its caller is the enclosing function
  precision          Ariadne edges with at least one correct site, over
                     Ariadne edges with at least one site the oracle can judge
  recall             oracle edges with at least one site Ariadne links
                     correctly, over all oracle edges
  tie-break link     a linked call the resolver chose from several candidates

Only the Python standard library is used.
"""

import argparse
import ast
import bisect
import collections
import hashlib
import json
import os
import re
import sqlite3
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import scip  # noqa: E402

CACHE = os.path.join(HERE, ".cache")
PRECISION_TARGET = 0.98
RECALL_TARGET = 0.80

# Labels that honestly say "this call was not linked and we do not know its
# target". A missed in-repository call must carry one of these.
HONEST_MISS_LABELS = {"ambiguous", "unknown"}


def run(cmd, cwd=None, env=None, quiet=True):
    result = subprocess.run(
        cmd,
        cwd=cwd,
        env=env,
        stdout=subprocess.PIPE if quiet else None,
        stderr=subprocess.STDOUT if quiet else None,
        text=True,
    )
    if result.returncode != 0:
        sys.stderr.write(result.stdout or "")
        sys.exit(f"command failed ({result.returncode}): {' '.join(cmd)}")
    return result.stdout or ""


# --------------------------------------------------------------------------
# Checkout and compiler index
# --------------------------------------------------------------------------


def ensure_checkout(repo):
    path = os.path.join(CACHE, "repos", repo["name"])
    if not os.path.isdir(os.path.join(path, ".git")):
        os.makedirs(path, exist_ok=True)
        run(["git", "init", "-q", path])
        run(["git", "remote", "add", "origin", repo["url"]], cwd=path)
    head = subprocess.run(
        ["git", "rev-parse", "HEAD"], cwd=path, capture_output=True, text=True
    ).stdout.strip()
    if head != repo["commit"]:
        run(["git", "fetch", "-q", "--depth", "1", "origin", repo["commit"]], cwd=path)
        run(["git", "checkout", "-q", "--force", repo["commit"]], cwd=path)
    return path


def tools_bin():
    return os.path.join(CACHE, "tools", "node_modules", ".bin")


def ensure_node_tool(package):
    name = package.split("/")[-1].split("@")[0]
    binary = os.path.join(tools_bin(), name)
    if not os.path.exists(binary):
        prefix = os.path.join(CACHE, "tools")
        os.makedirs(prefix, exist_ok=True)
        run(["npm", "install", "--no-audit", "--no-fund", "--silent", "--prefix", prefix, package])
    return binary


def ensure_go_tool(package):
    """`go install` a tool at a pinned version, through the Go module proxy."""
    module, version = package.rsplit("@", 1)
    name = module.rsplit("/", 1)[-1]
    prefix = os.path.join(CACHE, "tools", "go", f"{name}-{version}")
    binary = os.path.join(prefix, name)
    if not os.path.exists(binary):
        os.makedirs(prefix, exist_ok=True)
        run(["go", "install", package], env=dict(os.environ, GOBIN=prefix))
    return binary


def ensure_scip(repo, checkout):
    """Build the SCIP index once per pinned commit and indexer version."""
    setup = json.dumps(
        {key: repo.get(key) for key in ("indexer", "project", "prepare", "pip", "write", "config")},
        sort_keys=True,
    )
    producer = PRODUCERS.get(repo["indexer"].split("@")[0])
    if producer:
        # An index written by a script of this directory is as old as the script.
        with open(os.path.join(HERE, producer + ".py"), "rb") as handle:
            setup += hashlib.sha256(handle.read()).hexdigest()
    digest = hashlib.sha256(setup.encode()).hexdigest()[:8]
    out = os.path.join(CACHE, "scip", f"{repo['name']}-{repo['commit'][:12]}-{digest}.scip")
    if os.path.exists(out):
        return out
    os.makedirs(os.path.dirname(out), exist_ok=True)
    indexer = repo["indexer"]
    # Files the indexer needs that the repository does not ship, such as a
    # config naming its import root.
    for name, content in repo.get("write", {}).items():
        with open(os.path.join(checkout, name), "w") as handle:
            handle.write(content)
    for step in repo.get("prepare", []):
        run(step, cwd=checkout)
    if indexer == "rust-analyzer":
        # The stable toolchain's, whatever toolchain the repository pins.
        found = subprocess.run(
            ["rustup", "which", "--toolchain", "stable", "rust-analyzer"], capture_output=True, text=True
        ).stdout.strip()
        run([found or "rust-analyzer", "scip", "."], cwd=checkout)
        os.replace(os.path.join(checkout, "index.scip"), out)
    elif indexer.startswith("@sourcegraph/scip-typescript"):
        binary = ensure_node_tool(indexer)
        run([binary, "index", repo.get("project", "tsconfig.json"), "--output", out], cwd=checkout)
    elif indexer.startswith("@sourcegraph/scip-python"):
        binary = ensure_node_tool(indexer)
        venv = os.path.join(CACHE, "venvs", repo["name"])
        if not os.path.isdir(venv):
            run([sys.executable, "-m", "venv", venv])
            if repo.get("pip"):
                run([os.path.join(venv, "bin", "pip"), "install", "-q", *repo["pip"]])
        env = dict(os.environ)
        env["PATH"] = os.path.join(venv, "bin") + os.pathsep + env["PATH"]
        env["VIRTUAL_ENV"] = venv
        run(
            [binary, "index", ".", "--project-name", repo["name"], "--output", out],
            cwd=checkout,
            env=env,
        )
    elif indexer.startswith("scip-go@"):
        # go/packages and the type checker, over every package of the module
        # and its tests. The module version is the pinned commit, so the
        # index does not depend on the state of the checkout's git metadata.
        binary = ensure_go_tool("github.com/sourcegraph/scip-go/cmd/scip-go@v" + indexer.split("@")[1])
        run(
            [binary, "--quiet", "--output", out, "--module-version", repo["commit"][:12]],
            cwd=checkout,
        )
    elif indexer.startswith("libclang@"):
        # clang's own semantic analysis, read through libclang.
        venv = os.path.join(CACHE, "venvs", "clang")
        if not os.path.isdir(venv):
            run([sys.executable, "-m", "venv", venv])
            run([os.path.join(venv, "bin", "pip"), "install", "-q", indexer.replace("@", "==")])
        import clang_index

        commands = clang_index.prepare(repo["name"], checkout)
        # A call through an abstract base is a call of the method declared
        # there, as it is for a Rust trait or a TypeScript interface.
        clang_index.build(checkout, out, commands, pure_virtual=True)
    elif indexer.startswith("scip-kotlinc@"):
        # The Kotlin compiler with the SCIP plugin; jars come from Maven Central.
        import kotlin_index

        kotlin_index.build(checkout, out, dict(repo["config"], plugin="scip-kotlinc"))
    elif indexer.startswith("swiftc@"):
        # The Swift compiler's index store.
        run(["bash", os.path.join(HERE, "setup_swift.sh")])
        import swift_index

        swift_index.build(checkout, out, repo["config"])
    elif indexer.startswith("scip-ruby@"):
        # Sorbet's resolution, through Sourcegraph's scip-ruby.
        import ruby_index

        if indexer != f"scip-ruby@{ruby_index.SCIP_RUBY_VERSION}":
            sys.exit(f"{repo['name']}: ruby_index.py pins scip-ruby {ruby_index.SCIP_RUBY_VERSION}, not {indexer}")
        ruby_index.build(checkout, out, repo["name"], repo["ref"].lstrip("v"))
    elif indexer.startswith("scip-php@"):
        import php_index

        if not php_index.SCIP_PHP_COMMIT.startswith(indexer.split("@", 1)[1]):
            sys.exit(f"{repo['name']}: php_index.py pins scip-php {php_index.SCIP_PHP_COMMIT}, not {indexer}")
        php_index.build(checkout, out, repo)
    elif indexer.startswith("scip-javac@"):
        # javac with the SCIP plugin of scip-java; jars come from Maven Central.
        import java_index

        java_index.build(checkout, out, repo["config"])
    elif indexer.startswith("scip-dotnet@"):
        # scip-dotnet on Roslyn, with extents from Roslyn's parser.
        import csharp_index

        csharp_index.build(checkout, out, repo["config"])
    else:
        sys.exit(f"unknown indexer: {indexer}")
    return out


def run_ariadne(binary, checkout):
    db = os.path.join(checkout, ".ariadne.db")
    for suffix in ("", "-wal", "-shm"):
        try:
            os.remove(db + suffix)
        except FileNotFoundError:
            pass
    start = time.perf_counter()
    run([binary, "index", "."], cwd=checkout)
    return db, time.perf_counter() - start


# --------------------------------------------------------------------------
# Oracle model
# --------------------------------------------------------------------------

# A name written directly after one of these keywords is being defined.
EXAMPLE_LIMIT = 40

# Verdicts on linked sites that are no judgement of the link.
NOT_JUDGED = ("unverifiable", "oracle_contradicts_source")

# Indexers that are scripts of this directory rather than installed tools.
PRODUCERS = {
    "libclang": "clang_index",
    "scip-kotlinc": "kotlin_index",
    "swiftc": "swift_index",
    "scip-ruby": "ruby_index",
    "scip-php": "php_index",
    "scip-javac": "java_index",
    "scip-dotnet": "csharp_index",
}

# Languages scip-typescript indexes. It records both the same way, so the
# harness reads both the same way.
ECMA = ("typescript", "javascript")

DEFINITION_KEYWORD = re.compile(r"(?:\bdef|\bclass|\bfn|\bfunction\*?)\s+$")

# `Type#property.get().`, `pkg/property.set().`: an accessor hangs off a term.
_KOTLIN_ACCESSOR = re.compile(r"\.(?:get|set)\(\)\.$")

# A Ruby method name as a call writes it; operators and `[]` are not names.
_RUBY_METHOD_NAME = re.compile(r"[A-Za-z_][A-Za-z0-9_]*[?!]?")

_TS_FUNCTION_INIT = re.compile(
    r"""^\s*(?::[^=]*?)?=\s*          # optional type annotation, then `=`
        (?:async\s+)?
        (?:function\b                  # function expression
          |(?:<[^>]*>\s*)?\(           # arrow function with a parameter list
          |[A-Za-z_$][\w$]*\s*=>       # arrow function with one bare parameter
        )""",
    re.X | re.S,
)


def _balanced(text, pos, open_ch, close_ch):
    """Index just past the bracket group starting at text[pos], or -1."""
    depth = 0
    for i in range(pos, min(len(text), pos + 2000)):
        ch = text[i]
        if ch == open_ch:
            depth += 1
        elif ch == close_ch:
            depth -= 1
            if depth == 0:
                return i + 1
    return -1


def _balanced_angles(text, pos):
    """Index just past the `>` closing the `<` at `pos`, or -1.

    For type arguments, where `->` is an arrow and not a closing bracket,
    and where anything that cannot be part of a type ends the attempt: a
    `<` that is a comparison has no partner.
    """
    depth = 0
    i = pos
    while i < len(text):
        ch = text[i]
        if ch == "<":
            depth += 1
        elif ch == ">":
            if i > 0 and text[i - 1] == "-":
                i += 1
                continue
            depth -= 1
            if depth == 0:
                return i + 1
        elif ch in ";{}=\n" or text.startswith(("&&", "||"), i):
            return -1
        i += 1
    return -1


def _arrow_follows(text, pos):
    """True when text[pos:] is a parameter list followed by `=>`."""
    start = text.find("(", pos)
    if start < 0:
        return False
    end = _balanced(text, start, "(", ")")
    if end < 0:
        return False
    rest = text[end : end + 200]
    return re.match(r"\s*(?::[^=]*?)?=>", rest, re.S) is not None


class Oracle:
    """The compiler's view of one repository."""

    def __init__(self, checkout, scip_path, language):
        self.language = language
        self.docs = {}
        self.lines = {}
        # (path-scoped symbol key) -> list of (path, line, col)
        self.definitions = collections.defaultdict(list)
        # path -> sorted list of (line, col, end_col, key, enclosing)
        self.defs_by_path = collections.defaultdict(list)
        for doc in scip.read_index(scip_path):
            source = os.path.join(checkout, doc.path)
            try:
                with open(source, encoding="utf-8", errors="replace") as handle:
                    self.lines[doc.path] = handle.read().split("\n")
            except OSError:
                continue
            self.docs[doc.path] = doc
            self._to_char_columns(doc)
            lines = self.lines[doc.path]
            for occ in doc.occurrences:
                if not occ.symbol:
                    continue
                # Some indexers flag only the first of several definitions of
                # one symbol (overload stubs, property setters). A name that
                # follows `def` or `class` is a definition either way. Not in
                # PHP, where scip-php flags every definition and a name after
                # `use function` is imported.
                written_as_definition = (
                    language != "php"
                    and occ.line < len(lines)
                    and bool(DEFINITION_KEYWORD.search(lines[occ.line][: occ.col]))
                )
                if written_as_definition:
                    occ.roles |= scip.ROLE_DEFINITION
                if occ.is_definition:
                    key = self.key(doc.path, occ.symbol)
                    self.definitions[key].append((doc.path, occ.line, occ.col))
                    self.defs_by_path[doc.path].append(
                        (occ.line, occ.col, occ.end_col, key, occ.enclosing)
                    )
        if language == "go":
            self._add_go_extents(checkout)
        for defs in self.defs_by_path.values():
            defs.sort(key=lambda d: (d[0], d[1]))
        self._function_like = {}
        self._ranges = {}
        self._defined_names = None
        self._overloaded = None
        self.aliases = {}
        if language in ECMA:
            self.aliases = self._property_aliases()
        self._generic_families = None

    def _property_aliases(self):
        """Object-literal properties that only name a function or class.

        In `module.exports = { parse, mask: _mask }` scip-typescript defines
        a property for each entry, and a call `extension.parse(…)` from
        another file references the property `parse`, not the function. The
        index itself records what the property holds: a reference to the
        function at the property's own range (`{ parse }`) or at the name
        after its colon (`mask: _mask`). A property defined once whose value
        is so recorded stands for that function or class; the map goes from
        the property's key to the definition's. scip-typescript names a
        property of an object literal with a meta descriptor (`parse0:`),
        which tells it from a member of a type (`Route#handler.`) or a
        parameter, whose colon introduces a type.
        """
        aliases = {}
        for path, doc in self.docs.items():
            at = collections.defaultdict(list)
            for occ in doc.occurrences:
                if occ.symbol and not occ.is_definition:
                    at[(occ.line, occ.col)].append((occ.end_col, self.key(path, occ.symbol)))
            lines = self.lines[path]
            for occ in doc.occurrences:
                if not occ.is_definition or not occ.symbol or scip.is_local(occ.symbol):
                    continue
                prop = self.key(path, occ.symbol)
                if not occ.symbol.endswith(":") or len(self.definitions[prop]) != 1:
                    continue
                values = [k for end, k in at.get((occ.line, occ.col), ()) if end == occ.end_col]
                if not values and occ.line < len(lines):
                    match = re.match(r"\s*:\s*([A-Za-z_$][\w$]*)\s*(?:[,}]|$)", lines[occ.line][occ.end_col :])
                    if match:
                        col = occ.end_col + match.start(1)
                        values = [k for end, k in at.get((occ.line, col), ()) if end == col + len(match.group(1))]
                values = [k for k in values if k != prop and k in self.definitions]
                if len(values) == 1:
                    aliases[prop] = values[0]
        # A property may name another such property.
        for prop in list(aliases):
            target, hops = aliases[prop], 0
            while target in aliases and hops < 8:
                target, hops = aliases[target], hops + 1
            aliases[prop] = target
        return {
            prop: target
            for prop, target in aliases.items()
            if scip.is_callable(target[1]) or target[1].endswith("#") or self.function_like(target)
        }

    def alias(self, key):
        """The definition a key stands for (see `_property_aliases`)."""
        return self.aliases.get(key, key)

    def _add_go_extents(self, checkout):
        """Give each Go function and method definition its extent.

        scip-go records no enclosing range, so without one no call has an
        enclosing function. Go's own parser supplies it (`go_extents.go`),
        matched to the definition by the position of its name.
        """
        paths = sorted(p for p in self.docs if p.endswith(".go"))
        if not paths:
            return
        output = run(["go", "run", os.path.join(HERE, "go_extents.go"), checkout, *paths])
        extents = {}
        for line in output.splitlines():
            if not line.startswith("{"):
                continue
            record = json.loads(line)
            lines = self.lines[record["path"]]

            def chars(row, col):
                return char_index(lines[row], col, "utf-8") if row < len(lines) else col

            name_row, name_col = record["name"]
            sl, sc, el, ec = record["extent"]
            extents[(record["path"], name_row, chars(name_row, name_col))] = (
                sl,
                chars(sl, sc),
                el,
                chars(el, ec),
            )
        for path, defs in self.defs_by_path.items():
            for i, (line, col, end_col, key, enclosing) in enumerate(defs):
                found = extents.get((path, line, col))
                if enclosing is None and found is not None:
                    defs[i] = (line, col, end_col, key, found)

    def _to_char_columns(self, doc):
        """Rewrite occurrence columns as character indexes.

        Indexers count columns in UTF-8 bytes, UTF-16 units or code points.
        On a line with non-ASCII text those differ, so pick the encoding
        under which the occurrence text is the symbol's own name.
        """
        lines = self.lines[doc.path]
        encoding = None
        for occ in doc.occurrences:
            if occ.line >= len(lines) or lines[occ.line].isascii():
                continue
            line = lines[occ.line]
            if encoding is None:
                name = scip.descriptor_name(occ.symbol)
                if not name or occ.line != occ.end_line:
                    continue
                for candidate in ("utf-8", "utf-16-le", None):
                    col = char_index(line, occ.col, candidate)
                    end = char_index(line, occ.end_col, candidate)
                    if line[col:end] == name:
                        encoding = candidate or "chars"
                        break
                if encoding is None:
                    continue
            codec = None if encoding == "chars" else encoding
            occ.col = char_index(line, occ.col, codec)
            if occ.end_line == occ.line:
                occ.end_col = char_index(line, occ.end_col, codec)

    @staticmethod
    def key(path, symbol):
        """Local symbols are scoped to their document."""
        return (path, symbol) if scip.is_local(symbol) else ("", symbol)

    def text(self, path, line, col, end_col):
        lines = self.lines.get(path)
        if lines is None or line >= len(lines):
            return ""
        return lines[line][col:end_col]

    def after(self, path, line, end_col, span=400):
        """Source text following a position, across line breaks."""
        lines = self.lines.get(path)
        if lines is None or line >= len(lines):
            return ""
        chunk = lines[line][end_col:]
        nxt = line + 1
        while len(chunk) < span and nxt < len(lines):
            chunk += "\n" + lines[nxt]
            nxt += 1
        return chunk[:span]

    def in_repo(self, key):
        return key in self.definitions

    def contradicts_source(self, path, occ, key):
        """Does the compiler name a different definition than the one written?

        scip-python resolves a name re-exported through `from .x import *`
        to some other name of the starred module: `pkg.post(…)` comes back
        as `pkg._api.get`. Such an occurrence says nothing about the call.
        It is recognised by the compiler's symbol carrying a different name
        than the identifier written, where the repository defines the
        written name and the file has no alias (`as post`, `post = …`) that
        would explain the difference.
        """
        if self.language != "python":
            return False
        symbol = key[1]
        if scip.is_local(symbol):
            return False
        written = self.text(path, occ.line, occ.col, occ.end_col)
        name = scip.descriptor_name(symbol)
        if not written or not name or written == name:
            return False
        if self._defined_names is None:
            self._defined_names = {
                scip.descriptor_name(k[1]) for k in self.definitions if not scip.is_local(k[1])
            }
        if written not in self._defined_names:
            return False
        # `Foo(…)` recorded as `Foo#__init__` is the same definition.
        if ("#%s#" % written) in "#" + symbol.rsplit("/", 1)[-1]:
            return False
        source = "\n".join(self.lines.get(path, ()))
        alias = re.compile(
            r"\bas\s+%s\b|^\s*%s\s*(?::[^=\n]*)?=[^=]" % (re.escape(written), re.escape(written)), re.M
        )
        return alias.search(source) is None

    def function_like(self, key):
        """Is this symbol a function or method defined in the repository?"""
        cached = self._function_like.get(key)
        if cached is not None:
            return cached
        symbol = key[1]
        result = False
        if key in self.definitions and not scip.is_local(symbol):
            if self.language == "kotlin" and _KOTLIN_ACCESSOR.search(symbol):
                # `x.name` reads a property; the compiler records its getter
                # there, which is not a call anyone wrote.
                result = False
            elif scip.is_callable(symbol):
                result = True
            elif self.language in ECMA and symbol.endswith("."):
                # `const f = () => …` and `f = function …` define functions,
                # but SCIP records them as plain terms.
                for path, line, col in self.definitions[key]:
                    name_end = col + len(scip.descriptor_name(symbol))
                    tail = self.after(path, line, name_end)
                    match = _TS_FUNCTION_INIT.match(tail)
                    if match:
                        opener = tail[match.end() - 1]
                        if opener != "(" or _arrow_follows(tail, match.end() - 1):
                            result = True
                            break
        self._function_like[key] = result
        return result

    def written_as_itself(self, path, occ, key):
        """Is the name written here the name of the symbol?

        The Kotlin plugin records what an expression calls wherever the
        call happens: `plus()` at a `+`, `invoke()` at a variable, a getter
        at a property. Those are not calls of a function by its name. A
        constructor is written as its class.

        In Java and C# a constructor is called by name where its class is
        written (`new Foo(…)`). The Java index also records the constructor
        at an enum constant with arguments (`GET(true)`), where the name
        written is the constant's.
        """
        if self.language == "ruby":
            # Sorbet records the method a `+`, a `[]` or an alias runs at the
            # text written there; only a name counts. `Foo.new(…)` runs
            # `initialize`, and `x.size = 1` runs the writer `size=`.
            text = self.text(path, occ.line, occ.col, occ.end_col)
            name = scip.descriptor_name(key[1])
            if not _RUBY_METHOD_NAME.fullmatch(text):
                return False
            return text == name or text + "=" == name or (text == "new" and name == "initialize")
        if self.language in ("java", "csharp"):
            name = scip.descriptor_name(key[1])
            if name not in ("<init>", ".ctor"):
                return True
            owner = key[1][: key[1].rfind("#") + 1]
            text = self.text(path, occ.line, occ.col, occ.end_col).lstrip("@")
            return text == scip.descriptor_name(owner)
        if self.language != "kotlin":
            return True
        text = self.text(path, occ.line, occ.col, occ.end_col).strip("`")
        name = scip.descriptor_name(key[1])
        if name == "<init>":
            return bool(re.fullmatch(r"\w+", text)) and text not in ("this", "super")
        return text == name

    def names_an_inherited_member(self, key):
        """Does the compiler name a member on a class that only inherits it?

        For a member a Kotlin class inherits through a generic supertype
        (or gets by `by` delegation) the plugin writes a symbol on the
        class itself, `Sub#member().`, which nothing defines; the
        definition is the supertype's. Such an occurrence cannot say
        whether a link to that definition is right.
        """
        if self.language != "kotlin" or key in self.definitions:
            return False
        symbol = key[1]
        if scip.is_local(symbol) or not scip.is_callable(symbol):
            return False
        owner = symbol[: symbol.rfind("#") + 1]
        return bool(owner) and ("", owner) in self.definitions

    def cannot_say(self, path, occ, key):
        """Is this a reference the compiler index is known to get wrong?

        Kotlin, two cases, both checked against the source:

        - After `super.` the plugin drops the overload number: a call
          `super.add(name)` of the second of four `add`s is recorded as the
          first. Where the member has numbered overloads, the reference
          names the family and not a function.
        - A member an anonymous object inherits is recorded as a local
          symbol that nothing defines.

        C#: scip-dotnet names every reference to a generic method as the
        first member of its overload family; no reference in its index
        names a numbered generic member. In YamlDotNet,
        `overrides.Add(propertyAccessor, attribute)` is recorded as the
        first `Add`, which takes three arguments, where the compiler calls
        `Add<TClass>(Expression<…>, Attribute)`. Where a numbered member
        of the family is generic, a reference to the first names the
        family and not a function.

        Such an occurrence is no evidence for or against a link.
        """
        if self.language == "csharp":
            symbol = key[1]
            if not symbol.endswith("().") or scip.is_local(symbol):
                return False
            return symbol[:-3] in self.generic_families()
        if self.language != "kotlin":
            return False
        symbol = key[1]
        if scip.is_local(symbol):
            return key not in self.definitions
        if not symbol.endswith("()."):
            return False
        line = self.lines.get(path, [""] * (occ.line + 1))[occ.line]
        if not re.search(r"\bsuper(?:<[^<>]*>)?\s*\.\s*$", line[: occ.col]):
            return False
        if self._overloaded is None:
            self._overloaded = {
                k[1][: k[1].rfind("(")] for k in self.definitions if re.search(r"\(\+\d+\)\.$", k[1])
            }
        return symbol[:-3] in self._overloaded

    def generic_families(self):
        """Overload families (`Type#name`) with a generic numbered member.

        A method is generic where its name, at its definition, is followed
        by a type parameter list.
        """
        if self._generic_families is None:
            self._generic_families = set()
            for key, places in self.definitions.items():
                match = re.match(r"(.*)\(\+\d+\)\.$", key[1])
                if not match or scip.is_local(key[1]):
                    continue
                path, line, col = places[0]
                name = scip.descriptor_name(key[1])
                after = self.lines.get(path, [""] * (line + 1))[line][col + len(name) :]
                if after.lstrip().startswith("<"):
                    self._generic_families.add(match.group(1))
        return self._generic_families

    def call_position(self, path, occ):
        """Is the occurrence followed by an argument list?"""
        if self.language == "ruby":
            # A method is called wherever its name is written, with or
            # without parentheses: `obj.size`, `helper arg`.
            return True
        tail = self.after(path, occ.end_line, occ.end_col, 200)
        stripped = tail.lstrip(" \t")
        if stripped.startswith("("):
            return not (self.language in ECMA and self._ecma_method_definition(path, occ))
        if self.language == "rust":
            match = re.match(r"\s*::\s*<", tail)
            if match:
                end = _balanced(tail, match.end() - 1, "<", ">")
                return end > 0 and tail[end:].lstrip().startswith("(")
        elif self.language in ("cpp", "kotlin", "swift", "java", "csharp"):
            # `name<T>(…)`; in Kotlin and Swift a trailing closure is a call
            # too: `name { … }`, `name<T> { … }`.
            closure = self.language in ("kotlin", "swift")
            if stripped.startswith("<"):
                offset = len(tail) - len(stripped)
                end = _balanced_angles(tail, offset)
                stripped = tail[end:].lstrip(" \t") if end > 0 else ""
                if stripped.startswith("("):
                    return True
            return closure and stripped.startswith("{")
        elif self.language == "go":
            # `name[T](…)`: a generic function instantiated explicitly.
            if stripped.startswith("["):
                offset = len(tail) - len(stripped)
                end = _balanced(tail, offset, "[", "]")
                return end > 0 and tail[end:].lstrip(" \t").startswith("(")
        elif self.language in ECMA:
            if stripped.startswith("?.(") or stripped.startswith("!("):
                return True
            if stripped.startswith("<"):
                offset = len(tail) - len(stripped)
                end = _balanced(tail, offset, "<", ">")
                if end > 0 and tail[end:].lstrip(" \t").startswith("("):
                    return not self._ecma_method_definition(path, occ)
        return False

    def _ecma_method_definition(self, path, occ):
        """Does a method of an object literal start here?

        `name(params) { … }` and `name<T>(params) { … }` in an object literal
        define a method; the compiler reports the name as a reference to the
        interface member it implements.
        """
        tail = self.after(path, occ.end_line, occ.end_col, 2000)
        start = len(tail) - len(tail.lstrip(" \t"))
        if tail.startswith("<", start):
            start = _balanced(tail, start, "<", ">")
            if start <= 0:
                return False
            start += len(tail[start:]) - len(tail[start:].lstrip(" \t"))
        if not tail.startswith("(", start):
            return False
        end = _balanced(tail, start, "(", ")")
        if end <= 0:
            return False
        rest = tail[end:].split("\n", 1)[0]
        return bool(rest.lstrip().startswith("{") or re.match(r"\s*:[^;=?]*\{\s*$", rest))

    def _initializer_range(self, path, line, col, declared=False):
        """Extent of `name = (…) => { … }` when the indexer gives no range.

        From the name to the end of the function body, found by matching
        brackets; an expression body ends at the first line break outside
        brackets. `declared` is a `function name(…) { … }` declaration: the
        implementation that follows overload signatures gets no range from
        the indexer either.
        """
        lines = self.lines.get(path)
        if lines is None:
            return None
        depth = 0
        seen_arrow = declared
        row, pos = line, col
        quote = None
        while row < len(lines) and row < line + 2000:
            text = lines[row]
            while pos < len(text):
                ch = text[pos]
                if quote:
                    if ch == "\\":
                        pos += 1
                    elif ch == quote:
                        quote = None
                elif ch in "\"'`":
                    quote = ch
                elif text.startswith("//", pos):
                    break
                elif ch in "([{":
                    depth += 1
                elif ch in ")]}":
                    depth -= 1
                    if depth < 0:
                        return (line, col, row, pos)
                    if depth == 0 and ch == "}" and seen_arrow:
                        return (line, col, row, pos + 1)
                elif text.startswith("=>", pos) or text.startswith("function", pos):
                    seen_arrow = seen_arrow or depth == 0
                pos += 1
            if quote in ("'", '"'):
                quote = None
            if depth == 0 and seen_arrow and not text.rstrip().endswith(("=>", ",", "(", "?", ":", "&&", "||")):
                return (line, col, row, len(text))
            row += 1
            pos = 0
        return None

    def _python_def_ranges(self, path):
        """Extent of every `def` in a file, keyed by the position of its name.

        The Python indexer gives a range to the first definition of a symbol
        only, so the implementation that follows `@overload` stubs has none.
        Python's own parser supplies it.
        """
        cached = self._ranges.get(path)
        if cached is not None:
            return cached
        ranges = {}
        lines = self.lines.get(path, [])
        try:
            tree = ast.parse("\n".join(lines))
        except (SyntaxError, ValueError):
            tree = None
        if tree is not None:
            for node in ast.walk(tree):
                if not isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
                    continue
                row = node.lineno - 1
                if row >= len(lines):
                    continue
                match = re.compile(r"def\s+" + re.escape(node.name) + r"\b").search(
                    lines[row], node.col_offset
                )
                if match is None:
                    continue
                name_col = match.end() - len(node.name)
                start = min([node.lineno] + [d.lineno for d in node.decorator_list]) - 1
                ranges[(row, name_col)] = (start, 0, node.end_lineno - 1, node.end_col_offset)
        self._ranges[path] = ranges
        return ranges

    def enclosing_function(self, path, line, col):
        """Innermost function-like definition whose body contains the position."""
        best = None
        best_span = None
        for dline, dcol, _end, key, enclosing in self.defs_by_path.get(path, ()):
            if dline > line:
                break
            if not self.function_like(key):
                continue
            if enclosing is None and self.language in ECMA:
                cache = self._ranges.setdefault(path, {})
                if (dline, dcol) not in cache:
                    lines = self.lines.get(path, ())
                    declared = dline < len(lines) and bool(DEFINITION_KEYWORD.search(lines[dline][:dcol]))
                    cache[(dline, dcol)] = self._initializer_range(path, dline, dcol, declared)
                enclosing = cache[(dline, dcol)]
            elif enclosing is None and self.language == "python":
                enclosing = self._python_def_ranges(path).get((dline, dcol))
            if enclosing is None:
                continue
            sl, sc, el, ec = enclosing
            if (sl, sc) <= (line, col) <= (el, ec):
                span = (el - sl, ec - sc)
                if best is None or span < best_span:
                    best, best_span = key, span
        return best if best is not None else ("file", path)


# --------------------------------------------------------------------------
# Ariadne model
# --------------------------------------------------------------------------


def char_index(line, offset, codec):
    """Character index of a column given in units of `codec`."""
    if codec is None:
        return offset
    unit = 2 if codec == "utf-16-le" else 1
    return len(line.encode(codec)[: offset * unit].decode(codec, "ignore"))


class Ariadne:
    def __init__(self, db_path, language=None):
        conn = sqlite3.connect(db_path)
        call_cols = {row[1] for row in conn.execute("PRAGMA table_info(calls)")}
        self.has_col = "col" in call_cols
        self.has_candidates = "candidate_count" in call_cols
        self.symbols = {}
        self.symbols_by_path = collections.defaultdict(list)
        for sid, path, name, kind, start, end in conn.execute(
            "SELECT s.id, f.path, s.name, s.kind, s.line_start, s.line_end "
            "FROM symbols s JOIN files f ON f.id = s.file_id"
        ):
            record = {"id": sid, "path": path, "name": name, "kind": kind, "start": start, "end": end}
            self.symbols[sid] = record
            self.symbols_by_path[path].append(record)
        col_expr = "c.col" if self.has_col else "NULL"
        cand_expr = "c.candidate_count" if self.has_candidates else "NULL"
        self.calls = []
        for row in conn.execute(
            f"SELECT c.id, f.path, c.line, {col_expr}, c.callee_name, c.caller_symbol_id, "
            f"c.callee_symbol_id, c.resolution, {cand_expr} "
            "FROM calls c JOIN files f ON f.id = c.file_id"
        ):
            self.calls.append(
                {
                    "id": row[0],
                    "path": row[1],
                    "line": row[2] - 1,
                    "col": row[3],
                    "name": last_segment(row[4], language),
                    "caller": row[5],
                    "callee": row[6],
                    "resolution": row[7],
                    "candidates": row[8],
                }
            )
        conn.close()


def last_segment(callee_name, language=None):
    # A trailing `!` marks a Rust macro; in Ruby it is part of the name.
    name = callee_name if language == "ruby" else callee_name.rstrip("!")
    for sep in ("::", ".", "->"):
        if sep in name:
            name = name.rsplit(sep, 1)[-1]
    return name.strip()


# --------------------------------------------------------------------------
# Comparison
# --------------------------------------------------------------------------


def map_symbols(oracle, ariadne):
    """Map each Ariadne symbol to the SCIP definition written inside it."""
    sym_to_key = {}
    for path, records in ariadne.symbols_by_path.items():
        defs = oracle.defs_by_path.get(path)
        if not defs:
            continue
        def_lines = [d[0] for d in defs]
        for record in records:
            lo = bisect.bisect_left(def_lines, record["start"] - 1)
            if oracle.language == "ruby":
                key = _ruby_definition(oracle, path, defs, lo, record)
                if key is not None:
                    sym_to_key[record["id"]] = key
                continue
            for i in range(lo, len(defs)):
                dline, dcol, dend, key, _enclosing = defs[i]
                if dline > record["end"] - 1:
                    break
                written = oracle.text(path, dline, dcol, dend)
                name = record["name"]
                if oracle.language in ("kotlin", "swift"):
                    # A name written in backticks is the same name without
                    # them, whichever way the index under test stores it.
                    written, name = written.strip("`"), name.strip("`")
                if written == name:
                    sym_to_key[record["id"]] = key
                    break
    return sym_to_key


def _ruby_definition(oracle, path, defs, lo, record):
    """The SCIP definition a Ruby symbol of Ariadne's stands for.

    One declaration can define several methods at the same position:
    `attr_accessor :size` defines `size` and `size=`. The symbol's own name
    decides between them. A definition may also be written as a literal:
    `let(:name) { … }`, `it "does x" do … end`; its name is the literal's
    content.
    """
    written_match = None
    for i in range(lo, len(defs)):
        dline, dcol, dend, key, _enclosing = defs[i]
        if dline > record["end"] - 1:
            break
        if _ruby_name(key[1]) == record["name"]:
            return key
        written = _unquote(oracle.text(path, dline, dcol, dend))
        if written_match is None and written == record["name"]:
            written_match = key
    return written_match


def _unquote(text):
    """`:name` → `name`, `"a b"` → `a b`."""
    text = text[1:] if text.startswith(":") else text
    if len(text) >= 2 and text[0] == text[-1] and text[0] in "'\"":
        return text[1:-1]
    return text


def _ruby_name(symbol):
    """The name a Ruby symbol's last descriptor gives its definition.

    Sorbet names the methods Minitest's DSL defines after the block:
    `<it 'does x'>`, `<before>`; the name is the description. A name with
    spaces is written in backticks, so it is read up to the backtick that
    opens it, not to the last space.
    """
    tail = symbol.rstrip(".#").removesuffix("()")
    if tail.endswith("`"):
        start = len(tail) - 1
        while True:
            start = tail.rfind("`", 0, start)
            if start <= 0 or tail[start - 1] != "`":
                break
            start -= 1
        name = tail[start + 1 : -1].replace("``", "`")
    else:
        name = scip.descriptor_name(symbol)
    match = re.fullmatch(r"<(?:it|describe) '(.*)'>", name, re.S)
    if match:
        return match.group(1)
    if name in ("<before>", "<after>"):
        return name[1:-1]
    return name


def same_definition(oracle, key_a, key_b):
    """Two symbols the index defines at one position, under one name.

    Ruby's `module_function` makes a module's method both an instance
    method and a singleton method; Sorbet writes both at the `def`.
    """
    if oracle.language != "ruby" or scip.descriptor_name(key_a[1]) != scip.descriptor_name(key_b[1]):
        return False
    places = oracle.definitions.get(key_a, ())
    return bool(places) and any(place in places for place in oracle.definitions.get(key_b, ()))


def constructor_equivalent(oracle_key, ariadne_key):
    """`Foo(...)` may be recorded as the class or as its constructor."""
    a, b = oracle_key[1], ariadne_key[1]
    for cls, ctor in ((a, b), (b, a)):
        if cls.endswith("#") and ctor.startswith(cls):
            rest = ctor[len(cls) :]
            if rest in ("__init__().", "`<constructor>`().", "<constructor>()."):
                return True
            # Kotlin and Java: `<init>`, C#: `.ctor`, numbered when overloaded.
            if re.fullmatch(r"`(?:<init>|\.ctor)`\((?:\+\d+)?\)\.", rest):
                return True
            # Swift `init` and the C++ constructor, named as its class; the
            # eight hex digits tell overloads apart.
            name = re.escape(scip.descriptor_name(cls))
            if re.fullmatch(r"(?:init|%s)\([0-9a-f]{8}\)\." % name, rest):
                return True
    return False


def compare(oracle, ariadne):
    sym_to_key = map_symbols(oracle, ariadne)

    def caller_key(call):
        """Ariadne's caller, expressed as the oracle names functions."""
        record = ariadne.symbols.get(call["caller"])
        if record is None:
            return ("file", call["path"])
        key = sym_to_key.get(record["id"])
        if key is not None and oracle.function_like(key):
            return key
        # Module, class or nested-local caller: lift to the enclosing function.
        return oracle.enclosing_function(record["path"], record["start"] - 1, 0)

    # Index oracle reference occurrences by position.
    refs = collections.defaultdict(list)  # (path, line) -> [(col, key, text, occ)]
    for path, doc in oracle.docs.items():
        for occ in doc.occurrences:
            if occ.is_definition or not occ.symbol:
                continue
            refs[(path, occ.line)].append(
                (
                    occ.col,
                    oracle.alias(oracle.key(path, occ.symbol)),
                    oracle.text(path, occ.line, occ.col, occ.end_col),
                    occ,
                )
            )

    # Ariadne records columns in UTF-8 bytes; compare in characters.
    for call in ariadne.calls:
        lines = oracle.lines.get(call["path"])
        if call["col"] is not None and lines and call["line"] < len(lines):
            line = lines[call["line"]]
            if not line.isascii():
                call["col"] = char_index(line, call["col"], "utf-8")

    def oracle_refs_at(call):
        """Oracle occurrences that could be the callee name of this call."""
        name = call["name"]

        def written_here(ref):
            if ref[2] == name:
                return True
            # A Ruby writer, `x.size = 1`, is written without its `=`; the
            # occurrence there must be of the writer, not of a reader or a
            # variable of that name.
            return (
                oracle.language == "ruby"
                and len(name) > 1
                and name.endswith("=")
                and ref[2] == name[:-1]
                and _ruby_name(ref[1][1]) == name
            )

        here = [r for r in refs.get((call["path"], call["line"]), ()) if written_here(r)]
        if call["col"] is not None:
            exact = [r for r in here if r[0] == call["col"]]
            # In Ruby and PHP the index and Ariadne both place a call at its
            # name, and a keyword argument or a variable on the same line can
            # share the name: only the occurrence at the call is the call.
            if exact or oracle.language in ("ruby", "php"):
                return exact
        return here

    site_verdicts = collections.Counter()
    by_resolution = collections.defaultdict(collections.Counter)
    edges_judged = set()
    edges_supported = set()
    correct_sites = set()  # (path, line, col) of oracle occurrences linked correctly
    linked_sites = {}  # (path, line, col) -> verdict, for recall bookkeeping
    examples = collections.defaultdict(list)
    tie_break = 0
    through_property = 0  # linked sites judged through a property that names a function
    linked_total = 0
    in_scope_calls = 0
    rows_at = collections.defaultdict(list)  # (path, line) -> calls, for miss labels

    for call in ariadne.calls:
        if call["path"] not in oracle.docs:
            continue
        in_scope_calls += 1
        rows_at[(call["path"], call["line"])].append(call)
        if call["callee"] is None:
            continue
        linked_total += 1
        if call["candidates"] is not None and call["candidates"] != 1:
            tie_break += 1
        candidates = oracle_refs_at(call)
        if candidates and all(oracle.contradicts_source(call["path"], occ, key) for _c, key, _t, occ in candidates):
            site_verdicts["oracle_contradicts_source"] += 1
            by_resolution[call["resolution"]]["oracle_contradicts_source"] += 1
            continue
        candidates = [
            c
            for c in candidates
            if not oracle.names_an_inherited_member(c[1]) and not oracle.cannot_say(call["path"], c[3], c[1])
        ]
        if not candidates:
            site_verdicts["unverifiable"] += 1
            by_resolution[call["resolution"]]["unverifiable"] += 1
            continue
        target_key = sym_to_key.get(call["callee"])
        edge = (call["caller"], call["callee"])
        edges_judged.add(edge)
        if any(oracle.key(call["path"], occ.symbol) in oracle.aliases for _c, _k, _t, occ in candidates):
            through_property += 1
        verdict = None
        for col, key, _text, occ in candidates:
            if target_key is not None and (
                key == target_key or constructor_equivalent(key, target_key) or same_definition(oracle, key, target_key)
            ):
                expected_caller = oracle.enclosing_function(call["path"], occ.line, occ.col)
                if caller_key(call) == expected_caller:
                    verdict = "correct"
                    correct_sites.add((call["path"], occ.line, occ.col))
                    break
                verdict = "wrong_caller"
        if verdict is None:
            in_repo = any(oracle.in_repo(key) for _c, key, _t, _o in candidates)
            verdict = "wrong_target" if in_repo else "wrong_external"
        for col, _key, _text, occ in candidates:
            linked_sites.setdefault((call["path"], occ.line, occ.col), verdict)
        site_verdicts[verdict] += 1
        by_resolution[call["resolution"]][verdict] += 1
        if verdict == "correct":
            edges_supported.add(edge)
        elif len(examples[verdict]) < EXAMPLE_LIMIT:
            target = ariadne.symbols.get(call["callee"], {})
            examples[verdict].append(
                {
                    "site": f"{call['path']}:{call['line'] + 1}",
                    "name": call["name"],
                    "resolution": call["resolution"],
                    "linked_to": f"{target.get('path')}:{target.get('start')}",
                    "oracle": candidates[0][1][1][-90:],
                }
            )

    # Oracle call sites and edges.
    oracle_sites = 0
    oracle_through_property = 0
    contradictions = 0
    oracle_hits = 0
    oracle_edges = set()
    oracle_edges_hit = set()
    miss_labels = collections.Counter()
    miss_examples = collections.defaultdict(list)
    for path, doc in oracle.docs.items():
        for occ in doc.occurrences:
            if occ.is_definition or not occ.symbol or occ.roles & scip.ROLE_IMPORT:
                continue
            written_key = oracle.key(path, occ.symbol)
            key = oracle.alias(written_key)
            if not oracle.function_like(key) or not oracle.call_position(path, occ):
                continue
            if not oracle.written_as_itself(path, occ, key):
                continue
            if oracle.cannot_say(path, occ, key):
                contradictions += 1
                continue
            if oracle.contradicts_source(path, occ, key):
                contradictions += 1
                continue
            oracle_sites += 1
            if written_key != key:
                oracle_through_property += 1
            edge = (oracle.enclosing_function(path, occ.line, occ.col), key)
            oracle_edges.add(edge)
            if (path, occ.line, occ.col) in correct_sites:
                oracle_hits += 1
                oracle_edges_hit.add(edge)
                continue
            name = oracle.text(path, occ.line, occ.col, occ.end_col)
            verdict = linked_sites.get((path, occ.line, occ.col))
            if verdict is not None:
                label = f"linked:{verdict}"
            else:
                rows = [
                    r
                    for r in rows_at.get((path, occ.line), ())
                    if r["name"] == name or (oracle.language == "ruby" and r["name"] == name + "=")
                ]
                exact = [r for r in rows if r["col"] == occ.col]
                rows = exact or rows
                label = rows[0]["resolution"] if rows else "no_row"
            miss_labels[label] += 1
            if len(miss_examples[label]) < EXAMPLE_LIMIT:
                miss_examples[label].append(
                    {"site": f"{path}:{occ.line + 1}:{occ.col + 1}", "name": name, "oracle": key[1][-90:]}
                )

    judged_sites = sum(n for verdict, n in site_verdicts.items() if verdict not in NOT_JUDGED)
    unlabelled = sum(
        n for label, n in miss_labels.items() if label not in HONEST_MISS_LABELS and not label.startswith("linked:")
    )
    return {
        "files_compared": len(oracle.docs),
        "ariadne_call_rows_in_scope": in_scope_calls,
        "ariadne_linked": linked_total,
        "site_verdicts": dict(site_verdicts),
        "site_precision": ratio(site_verdicts["correct"], judged_sites),
        "site_recall": ratio(oracle_hits, oracle_sites),
        "oracle_call_sites": oracle_sites,
        "oracle_sites_contradicting_source": contradictions,
        "oracle_sites_through_property": oracle_through_property,
        "linked_sites_through_property": through_property,
        "ariadne_edges_judged": len(edges_judged),
        "ariadne_edges_supported": len(edges_supported),
        "oracle_edges": len(oracle_edges),
        "oracle_edges_found": len(oracle_edges_hit),
        "precision": ratio(len(edges_supported), len(edges_judged)),
        "recall": ratio(len(oracle_edges_hit), len(oracle_edges)),
        "tie_break_links": tie_break if ariadne.has_candidates else None,
        "misses_by_label": dict(miss_labels.most_common()),
        "misses_without_honest_label": unlabelled,
        "by_resolution": {label: dict(counts) for label, counts in sorted(by_resolution.items())},
        "examples": {"wrong": dict(examples), "missed": dict(miss_examples)},
    }


def ratio(numerator, denominator):
    return round(numerator / denominator, 4) if denominator else None


def legacy_tie_breaks(db_path):
    """Tie-break count for databases that predate `candidate_count`."""
    conn = sqlite3.connect(db_path)
    count = conn.execute(
        "SELECT COUNT(*) FROM calls c JOIN symbols s ON s.id = c.callee_symbol_id "
        "WHERE c.resolution NOT IN ('import_guided', 'same_file', 'dotted_same_file', "
        "'dotted_import_guided') "
        "AND (SELECT COUNT(*) FROM symbols s2 WHERE s2.name = s.name) > 1"
    ).fetchone()[0]
    conn.close()
    return count


# --------------------------------------------------------------------------
# Reporting
# --------------------------------------------------------------------------


def pct(value):
    return "n/a" if value is None else f"{value * 100:.1f}%"


def print_report(name, language, report, seconds):
    print(f"\n== {name} ({language}) ==")
    print(f"  files compared                 {report['files_compared']}")
    print(f"  index time                     {seconds:.2f} s")
    print(f"  oracle edges                   {report['oracle_edges']}")
    print(f"  oracle edges found             {report['oracle_edges_found']}")
    print(f"  Ariadne edges judged           {report['ariadne_edges_judged']}")
    print(f"  Ariadne edges supported        {report['ariadne_edges_supported']}")
    print(f"  precision (edges)              {pct(report['precision'])}   target >= {PRECISION_TARGET:.0%}")
    print(f"  recall (edges)                 {pct(report['recall'])}   target >= {RECALL_TARGET:.0%}")
    print(f"  tie-break links                {report['tie_break_links']}   target 0")
    print(f"  misses without honest label    {report['misses_without_honest_label']}   target 0")
    print(f"  site precision / recall        {pct(report['site_precision'])} / {pct(report['site_recall'])}")
    print(f"  site verdicts                  {report['site_verdicts']}")
    print(f"  oracle sites set aside         {report['oracle_sites_contradicting_source']}   (the compiler's symbol cannot be what is written there)")
    if report["oracle_sites_through_property"] or report["linked_sites_through_property"]:
        print(
            f"  read through a property        {report['oracle_sites_through_property']} oracle sites, "
            f"{report['linked_sites_through_property']} linked sites   (`{{ parse }}` names the function `parse`)"
        )
    print("  linked sites by resolution:")
    for label, counts in report["by_resolution"].items():
        judged = sum(n for verdict, n in counts.items() if verdict not in NOT_JUDGED)
        print(f"    {label:<26} correct {counts.get('correct', 0):>5} / judged {judged:>5}   {dict(counts)}")
    print("  missed oracle call sites by Ariadne label:")
    for label, n in report["misses_by_label"].items():
        print(f"    {label:<26} {n}")


def gate(report):
    failures = []
    if report["precision"] is None or report["precision"] < PRECISION_TARGET:
        failures.append("precision")
    if report["recall"] is None or report["recall"] < RECALL_TARGET:
        failures.append("recall")
    if report["tie_break_links"] != 0:
        failures.append("tie-break links")
    if report["misses_without_honest_label"] != 0:
        failures.append("unlabelled misses")
    return failures


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--binary", required=True, help="path to the ariadne binary under test")
    parser.add_argument("--lang", help="comma-separated languages (default: all in the set)")
    parser.add_argument(
        "--set",
        default="gate",
        help="repository set: gate, holdout, blind, bench, bench-hard, breadth, breadth-holdout, "
        "breadth-2 or breadth-2-holdout",
    )
    parser.add_argument("--gate", action="store_true", help="exit 1 unless every target is met")
    parser.add_argument("--json", help="write the full report, with examples, to this file")
    parser.add_argument("--examples", type=int, default=EXAMPLE_LIMIT, help="example sites kept per category")
    args = parser.parse_args()
    globals()["EXAMPLE_LIMIT"] = args.examples

    with open(os.path.join(HERE, "repos.json")) as handle:
        repos = [r for r in json.load(handle)["repos"] if r["set"] == args.set]
    if args.lang:
        wanted = set(args.lang.split(","))
        repos = [r for r in repos if r["language"] in wanted]
    if not repos:
        sys.exit("no repositories selected")

    binary = os.path.abspath(args.binary)
    full = {}
    failed = []
    for repo in repos:
        checkout = ensure_checkout(repo)
        scip_path = ensure_scip(repo, checkout)
        db_path, seconds = run_ariadne(binary, checkout)
        oracle = Oracle(checkout, scip_path, repo["language"])
        ariadne = Ariadne(db_path, repo["language"])
        report = compare(oracle, ariadne)
        if report["tie_break_links"] is None:
            report["tie_break_links"] = legacy_tie_breaks(db_path)
        report["index_seconds"] = round(seconds, 3)
        report["commit"] = repo["commit"]
        print_report(repo["name"], repo["language"], report, seconds)
        failures = gate(report)
        report["gate_failures"] = failures
        full[repo["name"]] = report
        if failures:
            failed.append(f"{repo['name']}: {', '.join(failures)}")

    if args.json:
        with open(args.json, "w") as handle:
            json.dump(full, handle, indent=2, sort_keys=True)
            handle.write("\n")

    print("\n== summary ==")
    for name, report in full.items():
        status = "PASS" if not report["gate_failures"] else "FAIL (" + ", ".join(report["gate_failures"]) + ")"
        print(
            f"  {name:<10} precision {pct(report['precision']):>6}  recall {pct(report['recall']):>6}  "
            f"tie-break links {report['tie_break_links']}  unlabelled misses "
            f"{report['misses_without_honest_label']}  {status}"
        )
    if args.gate and failed:
        sys.exit(1)


if __name__ == "__main__":
    main()
