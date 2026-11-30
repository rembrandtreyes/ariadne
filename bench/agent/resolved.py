#!/usr/bin/env python3
"""Answer keys that need a compiler: names defined more than once.

`keys.py` only follows names that are defined once, where text is enough.
The tasks here ask about functions whose name collides with others in the
repository, so "who calls it" depends on types. Their keys come from a
compiler-built SCIP index of the pinned checkout, read with the oracle
harness's SCIP model. No tool under test takes part.

    resolved.py propose --repo axum      # candidate targets, in fixed order
    resolved.py key --task T             # the key of one task in tasks.json
    resolved.py check                    # recompute the compiler-keyed keys
"""

import argparse
import json
import os
import re
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.path.insert(0, os.path.join(os.path.dirname(HERE), "oracle"))
import common  # noqa: E402
import keys  # noqa: E402
import oracle as oracle_module  # noqa: E402
import scip  # noqa: E402

INDEXERS = {"rust": ["rust-analyzer", "scip", "."]}
# The compiler check's own TypeScript indexer and version (bench/oracle).
TYPESCRIPT_INDEXER = "@sourcegraph/scip-typescript@0.6.2"
# Languages the text reader of keys.py reads. For the others, what text
# search finds is measured on the source directly (`TextSearch`).
TEXT_READ = ("rust", "python")


def scip_path(repo):
    return os.path.join(common.CACHE, "scip", f"{repo['name']}-{repo['commit'][:12]}.scip")


def ensure_scip(repo):
    """Build the compiler index of the pinned checkout once."""
    path = scip_path(repo)
    if os.path.exists(path):
        return path
    checkout = common.ensure_checkout(repo)
    if repo["language"] in oracle_module.ECMA:
        # The type checker needs the repository's packages installed.
        for step in repo.get("prepare", []):
            subprocess.run(step, cwd=checkout, check=True)
        binary = oracle_module.ensure_node_tool(TYPESCRIPT_INDEXER)
        command = [binary, "index", repo.get("project", "tsconfig.json"), "--output", "index.scip"]
    else:
        command = INDEXERS.get(repo["language"])
    if command is None:
        sys.exit(f"no compiler indexer configured for {repo['language']}")
    # Files the indexer needs that the repository does not ship, such as a
    # project that also covers its scripts. Gone again before any agent
    # reads the checkout.
    written = []
    for name, content in repo.get("write", {}).items():
        target = os.path.join(checkout, name)
        with open(target, "w") as handle:
            handle.write(content)
        written.append(target)
    try:
        subprocess.run(command, cwd=checkout, check=True)
    finally:
        for target in written:
            os.remove(target)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    os.replace(os.path.join(checkout, "index.scip"), path)
    return path


_IDENTIFIER = re.compile(r"[A-Za-z_$][A-Za-z0-9_$]*")


class _WithNestedFunctions(oracle_module.Oracle):
    """The compiler check's model, with functions declared inside functions.

    In JavaScript and TypeScript, `const handleSubmit = async () => …` or
    `function format(…) { … }` inside a component is a function of its own,
    named, with a local symbol. A call written in its body is its call, not
    the component's; the compiler check's model, which keeps to symbols
    outside any function, gave it to the component.
    """

    def function_like(self, key):
        if not scip.is_local(key[1]):
            return super().function_like(key)
        cached = self._function_like.get(key)
        if cached is not None:
            return cached
        result = False
        for path, line, col in self.definitions.get(key, ()):
            lines = self.lines.get(path, ())
            if line >= len(lines):
                continue
            name = _IDENTIFIER.match(lines[line], col)
            if not name:
                continue
            tail = self.after(path, line, name.end())
            if oracle_module.DEFINITION_KEYWORD.search(lines[line][:col]):
                result = tail.lstrip().startswith(("(", "<"))
            else:
                match = oracle_module._TS_FUNCTION_INIT.match(tail)
                if match:
                    opener = tail[match.end() - 1]
                    result = opener != "(" or oracle_module._arrow_follows(tail, match.end() - 1)
            if result:
                break
        self._function_like[key] = result
        return result


class Compiler:
    """The compiler's call edges between functions defined in the repository."""

    def __init__(self, repo):
        checkout = common.checkout_path(repo)
        model = _WithNestedFunctions if repo["language"] in oracle_module.ECMA else oracle_module.Oracle
        self.oracle = model(checkout, ensure_scip(repo), repo["language"])
        # symbol key -> (path, name, 1-based line) of its definition
        self.where = {}
        for path, defs in self.oracle.defs_by_path.items():
            for line, col, end, key, _enclosing in defs:
                if self.oracle.function_like(key):
                    self.where.setdefault(key, (path, self.oracle.text(path, line, col, end), line + 1))
        self.callers = {}
        # Calls written outside any named function: at the top of a file, or
        # in an anonymous callback such as a test's `it(…, () => …)`.
        self.unplaced = {}
        for path, doc in self.oracle.docs.items():
            for occ in doc.occurrences:
                if occ.is_definition or not occ.symbol or occ.roles & scip.ROLE_IMPORT:
                    continue
                key = self.oracle.key(path, occ.symbol)
                if key not in self.where or not self.oracle.call_position(path, occ):
                    continue
                caller = self.oracle.enclosing_function(path, occ.line, occ.col)
                if caller in self.where and caller != key:
                    self.callers.setdefault(key, set()).add(caller)
                elif caller not in self.where:
                    self.unplaced.setdefault(key, []).append(path)

    def ambiguous(self):
        """Function symbols the compiler index defines in more than one place.

        A package's library and its binaries, or two examples, can each
        define `run` or `main` under one symbol. A call to such a symbol, or
        from it, cannot be pinned to one of the definitions.
        """
        if not hasattr(self, "_ambiguous"):
            sites = {}
            for path, defs in self.oracle.defs_by_path.items():
                for line, _col, _end, key, _enclosing in defs:
                    if self.oracle.function_like(key):
                        sites.setdefault(key, set()).add((path, line))
            self._ambiguous = {key for key, places in sites.items() if len(places) > 1}
        return self._ambiguous

    def key_at(self, path, name, line=None):
        found = [
            k for k, (p, n, at) in self.where.items() if p == path and n == name and line in (None, at)
        ]
        if len(found) != 1:
            raise SystemExit(f"{path}: {len(found)} compiler definitions named {name} (line {line})")
        return found[0]

    def callers_of(self, key):
        return self.callers.get(key, set())

    def within(self, key, hops):
        """Functions that reach `key` in at most `hops` calls (None: any number)."""
        reached, frontier, depth = set(), {key}, 0
        while frontier and (hops is None or depth < hops):
            following = set()
            for symbol in frontier:
                following |= self.callers_of(symbol) - reached - {key}
            reached |= following
            frontier = following
            depth += 1
        return reached

    def describe(self, symbols):
        """File-and-name pairs, each once, in a fixed order."""
        out = []
        for path, name, _line in sorted(self.where[s] for s in symbols):
            item = {"file": path, "name": name}
            if item not in out:
                out.append(item)
        return out


def test_functions(repo):
    """(path, name, line) of every test function, from the text reader.

    A language the reader does not read has none: its tests are not asked
    about.
    """
    if repo["language"] not in TEXT_READ:
        return set()
    index = keys.load_index(repo)
    return {(f.path, f.name, f.start) for f in index.functions if f.is_test}


# Strings and comments of JavaScript and TypeScript, blanked before calls
# are searched for. Template literals stay: their `${…}` holds code.
_ECMA_SKIP = re.compile(r'"(?:\\.|[^"\\\n])*"|\'(?:\\.|[^\'\\\n])*\'|//[^\n]*|/\*.*?\*/', re.S)


class TextSearch:
    """What text search sees, for a language the text reader does not read.

    `by_name` counts the compiler's own function definitions of each name.
    `callers(name)` is every function in which the name is written as a
    call, `name(` or `.name(`, whatever it resolves to.
    """

    def __init__(self, repo, compiler):
        self.compiler = compiler
        self.by_name = {}
        for symbol, (_path, name, _line) in compiler.where.items():
            self.by_name.setdefault(name, []).append(symbol)
        self.sources = {}
        checkout = common.checkout_path(repo)
        for path in compiler.oracle.docs:
            try:
                with open(os.path.join(checkout, path), encoding="utf-8") as handle:
                    text = handle.read()
            except (OSError, UnicodeDecodeError):
                continue
            blank = lambda m: re.sub(r"[^\n]", " ", m.group(0))  # noqa: E731
            self.sources[path] = _ECMA_SKIP.sub(blank, text)
        self._callers = {}

    def callers(self, name):
        if name not in self._callers:
            pattern = re.compile(r"(?<![\w$])" + re.escape(name) + r"\s*(?:<[^<>()]*>)?\(")
            found = set()
            for path, text in self.sources.items():
                for match in pattern.finditer(text):
                    line = text.count("\n", 0, match.start())
                    col = match.start() - (text.rfind("\n", 0, match.start()) + 1)
                    caller = self.compiler.oracle.enclosing_function(path, line, col)
                    if caller in self.compiler.where:
                        found.add(caller)
            self._callers[name] = found
        return self._callers[name]


def is_test(compiler, tests, symbol):
    return compiler.where[symbol] in tests


def ecma_test_path(path):
    """A test file or directory of a JavaScript or TypeScript repository."""
    base = os.path.basename(path)
    wrapped = "/" + path
    return (
        ".test." in base
        or ".spec." in base
        or "/__tests__/" in wrapped
        or "/e2e/" in wrapped
        or "/tests/" in wrapped
        or "/test/" in wrapped
    )


def compute_key(compiler, task, tests):
    target = compiler.key_at(task["file"], task["target"], task.get("line"))
    kind = task["type"]
    if task.get("scope") == "outside-tests":
        kept = lambda symbols: {s for s in symbols if not ecma_test_path(compiler.where[s][0])}  # noqa: E731
    else:
        kept = lambda symbols: symbols  # noqa: E731
    if kind == "callers":
        return compiler.describe(kept(compiler.callers_of(target)))
    if kind == "impact":
        return compiler.describe(kept(compiler.within(target, task.get("hops"))))
    if kind == "tests":
        reached = compiler.within(target, 2)
        return compiler.describe({s for s in reached if is_test(compiler, tests, s)})
    raise SystemExit(f"no compiler key for task type {kind}")


# --------------------------------------------------------------------------
# Choosing targets
# --------------------------------------------------------------------------


def names_called_in_macros(repo):
    """Names called inside `macro_rules!` bodies.

    A compiler index does not attribute a call written in a macro
    definition to the functions that macro generates, so a target reached
    that way would have callers the key cannot list.
    """
    if repo["language"] != "rust":
        return set()
    checkout = common.checkout_path(repo)
    found = set()
    for path in common.tracked_files(checkout):
        if not path.endswith(".rs"):
            continue
        try:
            with open(os.path.join(checkout, path), encoding="utf-8") as handle:
                text = handle.read()
        except (OSError, UnicodeDecodeError):
            continue
        code = keys._RUST_SKIP.sub(keys._blank, text)
        for match in re.finditer(r"macro_rules!\s*[A-Za-z_][A-Za-z0-9_]*\s*\{", code):
            depth, end = 0, match.end() - 1
            while end < len(code):
                if code[end] == "{":
                    depth += 1
                elif code[end] == "}":
                    depth -= 1
                    if depth == 0:
                        break
                end += 1
            found.update(m.group(1) for m in keys._RUST_CALL.finditer(code[match.end() : end]))
    return found


def plain_symbol(symbol, language="rust"):
    """An inherent method or a free function: not a trait's or a trait impl's.

    `…/impl#[Type]name().` is inherent, `…/impl#[Type][Trait]name().` is a
    trait implementation, `…/Trait#name().` a trait's own method. Calls
    through a trait resolve to the trait, so those have no caller list a
    reader would agree on.

    In JavaScript and TypeScript, a function of a module only: a call
    through an interface resolves to the interface's member, not to the
    class method that implements it.
    """
    descriptors = symbol.split(" ", 4)[-1]
    if "#" not in descriptors:
        return True
    if language in oracle_module.ECMA:
        return False
    return "impl#[" in descriptors and "][" not in descriptors


def propose(repo, per_type=5):
    compiler = Compiler(repo)
    index = keys.load_index(repo)
    tests = test_functions(repo)
    files = lambda symbols: len({compiler.where[s][0] for s in symbols})  # noqa: E731
    colliding = []
    for symbol, (path, name, line) in compiler.where.items():
        if scip.is_local(symbol[1]) or not plain_symbol(symbol[1]):
            continue
        if is_test(compiler, tests, symbol) or "/tests/" in "/" + path or "test" in os.path.basename(path):
            continue
        if len(index.by_name.get(name, ())) >= 2:
            colliding.append(symbol)
    out = {"callers": [], "tests": [], "impact": []}
    in_macros = names_called_in_macros(repo)

    def label(symbol):
        path, name, line = compiler.where[symbol]
        return f"{name} @ {path}:{line} ({len(index.by_name[name])} definitions of the name)"

    def clear_of_macros(symbols):
        """None of these functions is called from a macro definition."""
        return not any(compiler.where[s][1] in in_macros for s in symbols)

    for symbol in sorted(colliding, key=lambda s: keys.rank(repo["name"], "resolved-callers", s[1])):
        callers = compiler.callers_of(symbol)
        if 6 <= len(callers) <= 20 and files(callers) >= 3 and clear_of_macros({symbol}):
            out["callers"].append((label(symbol), len(callers)))
            if len(out["callers"]) >= per_type:
                break
    for symbol in sorted(colliding, key=lambda s: keys.rank(repo["name"], "resolved-tests", s[1])):
        callers = compiler.callers_of(symbol)
        direct = {s for s in callers if is_test(compiler, tests, s)}
        reached = {s for s in compiler.within(symbol, 2) if is_test(compiler, tests, s)}
        if 3 <= len(reached) <= 25 and len(reached) > len(direct) and clear_of_macros({symbol} | callers):
            out["tests"].append((label(symbol), len(direct), len(reached)))
            if len(out["tests"]) >= per_type:
                break
    for symbol in sorted(colliding, key=lambda s: keys.rank(repo["name"], "resolved-impact", s[1])):
        direct = compiler.callers_of(symbol)
        everything = compiler.within(symbol, None)
        two = compiler.within(symbol, 2)
        sized = 2 <= len(direct) <= 10 and 10 <= len(everything) <= 40 and len(everything) > len(two)
        if sized and clear_of_macros({symbol} | everything):
            out["impact"].append((label(symbol), len(direct), len(two), len(everything)))
            if len(out["impact"]) >= per_type:
                break
    return out


# What each repository of the hard track gives, and in which order the
# kinds take their targets. See README.md, "Amendment after run 4".
HARD_PER_KIND = (("callers", 3), ("impact", 2), ("tests", 1))
HARD_MIN_DEFINITIONS = 3


def text_callers(index, name):
    """Functions that call something named `name`, in any written form."""
    found = set()
    for kind in (keys.BARE, keys.PATHED, keys.DOTTED):
        found |= index.callers.get(kind + name, set())
    return found


def propose_hard(repo):
    """Targets that text search finds hard, by the criteria fixed in advance.

    Returns `{kind: [(symbol, facts), ...]}` with every candidate of a kind
    in its hash order; `chosen` takes the first few of each.
    """
    compiler = Compiler(repo)
    language = repo["language"]
    if language in TEXT_READ:
        index = keys.load_index(repo)
        by_text = lambda name: text_callers(index, name)  # noqa: E731
    else:
        index = TextSearch(repo, compiler)
        by_text = index.callers
    tests = test_functions(repo)
    in_macros = names_called_in_macros(repo)

    def clear_of_macros(symbols):
        return not any(compiler.where[s][1] in in_macros for s in symbols)

    ambiguous = compiler.ambiguous()
    ecma = language in oracle_module.ECMA

    def placed(symbols):
        """Every one of these functions has a single definition site.

        In JavaScript and TypeScript, also: every call to it is written
        inside a named function, so the key can list every caller.
        """
        symbols = set(symbols)
        if ecma and any(compiler.unplaced.get(s) for s in symbols):
            return False
        return not (symbols & ambiguous)

    def in_tests(path):
        base = os.path.basename(path)
        if "/tests/" in "/" + path or "test" in base:
            return True
        return ecma and (".spec." in base or "/e2e/" in "/" + path or "/__tests__/" in path)

    colliding = []
    for symbol, (path, name, _line) in compiler.where.items():
        if scip.is_local(symbol[1]) or not plain_symbol(symbol[1], language):
            continue
        if is_test(compiler, tests, symbol) or in_tests(path):
            continue
        if len(index.by_name.get(name, ())) >= HARD_MIN_DEFINITIONS:
            colliding.append(symbol)

    def ordered(kind):
        return sorted(colliding, key=lambda s: keys.rank(repo["name"], f"hard-{kind}", s[1]))

    out = {"callers": [], "impact": [], "tests": []}
    for symbol in ordered("callers"):
        name = compiler.where[symbol][1]
        callers = compiler.callers_of(symbol)
        written = len(by_text(name))
        files = len({compiler.where[s][0] for s in callers})
        sized = 10 <= len(callers) <= 40 and files >= 4 and written >= 2 * len(callers)
        if sized and clear_of_macros({symbol}) and placed({symbol} | callers):
            out["callers"].append((symbol, {"callers": len(callers), "files": files, "by_text": written}))
    for symbol in ordered("impact"):
        direct = compiler.callers_of(symbol)
        if not 3 <= len(direct) <= 15:
            continue
        everything = compiler.within(symbol, None)
        two = compiler.within(symbol, 2)
        sized = 20 <= len(everything) <= 80 and len(everything) > len(two)
        if sized and clear_of_macros({symbol} | everything) and placed({symbol} | everything):
            out["impact"].append((symbol, {"direct": len(direct), "two": len(two), "all": len(everything)}))
    for symbol in ordered("tests"):
        callers = compiler.callers_of(symbol)
        direct = {s for s in callers if is_test(compiler, tests, s)}
        reached = {s for s in compiler.within(symbol, 2) if is_test(compiler, tests, s)}
        sized = 8 <= len(reached) <= 40 and len(reached) > len(direct)
        if sized and clear_of_macros({symbol} | callers) and placed({symbol} | compiler.within(symbol, 2)):
            out["tests"].append((symbol, {"direct_tests": len(direct), "tests": len(reached)}))
    return compiler, index, out


def chosen(proposed, skip=()):
    """The first targets of each kind, one target serving one task."""
    used, picked = set(skip), []
    for kind, wanted in HARD_PER_KIND:
        taken = 0
        for symbol, facts in proposed[kind]:
            if taken >= wanted:
                break
            if symbol in used:
                continue
            used.add(symbol)
            picked.append((kind, symbol, facts))
            taken += 1
    return picked


def hard_tasks(repo, skip=()):
    """The hard-track tasks of one repository, with their compiler keys."""
    compiler, index, proposed = propose_hard(repo)
    tests = test_functions(repo)
    tasks = []
    counters = {}
    for kind, symbol, facts in chosen(proposed, skip):
        path, name, line = compiler.where[symbol]
        counters[kind] = counters.get(kind, 0) + 1
        task = {
            "id": f"{repo['name']}-{kind}-hard-{counters[kind]}",
            "repo": repo["name"],
            "type": kind,
            "track": "hard",
            "keyed_by": "compiler",
            "target": name,
            "file": path,
            "line": line,
            "review": {"definitions_of_the_name": len(index.by_name[name]), **facts},
        }
        if kind == "impact":
            task["hops"] = None
        task["key"] = compute_key(compiler, task, tests)
        tasks.append(task)
    return tasks, {kind: len(rows) for kind, rows in proposed.items()}


# --------------------------------------------------------------------------
# Fresh code: a repository no model has read
# --------------------------------------------------------------------------

# Fixed before any agent ran on such a repository. An application has
# fewer and smaller call trees than the libraries of the hard track, and its
# tests call from anonymous callbacks (`it("…", () => …)`) that have no name
# to list. So the questions are about callers outside tests, and the sizes
# are an application's.
FRESH_PER_KIND = (("callers", 4), ("impact", 2))


def propose_fresh(repo):
    """Targets of a JavaScript or TypeScript application, by fixed criteria.

    Every candidate is a function of a module outside the tests, defined
    once, and every call to it outside the tests is written inside a named
    function. Candidates come in their hash order.
    """
    compiler = Compiler(repo)
    language = repo["language"]
    if language not in oracle_module.ECMA:
        sys.exit("the fresh-code criteria are for JavaScript and TypeScript")
    text = TextSearch(repo, compiler)
    ambiguous = compiler.ambiguous()

    def outside(symbols):
        return {s for s in symbols if not ecma_test_path(compiler.where[s][0])}

    def placed(symbols):
        for symbol in symbols:
            if symbol in ambiguous:
                return False
            if any(not ecma_test_path(path) for path in compiler.unplaced.get(symbol, ())):
                return False
        return True

    pool = [
        symbol
        for symbol, (path, _name, _line) in compiler.where.items()
        if not scip.is_local(symbol[1])
        and plain_symbol(symbol[1], language)
        and not ecma_test_path(path)
    ]

    def ordered(kind):
        return sorted(pool, key=lambda s: keys.rank(repo["name"], f"fresh-{kind}", s[1]))

    def facts(symbol, callers):
        name = compiler.where[symbol][1]
        written = outside(text.callers(name))
        return {
            "definitions_of_the_name": len(text.by_name.get(name, ())),
            "written_as_a_call_in": len(written),
        }

    out = {"callers": [], "impact": []}
    for symbol in ordered("callers"):
        callers = outside(compiler.callers_of(symbol))
        files = len({compiler.where[s][0] for s in callers})
        if 6 <= len(callers) <= 30 and files >= 3 and placed({symbol} | callers):
            out["callers"].append((symbol, {"callers": len(callers), "files": files, **facts(symbol, callers)}))
    for symbol in ordered("impact"):
        direct = outside(compiler.callers_of(symbol))
        if not 3 <= len(direct) <= 15:
            continue
        everything = outside(compiler.within(symbol, None))
        two = outside(compiler.within(symbol, 2))
        sized = 10 <= len(everything) <= 60 and len(everything) > len(two)
        if sized and placed({symbol} | everything):
            out["impact"].append(
                (symbol, {"direct": len(direct), "two": len(two), "all": len(everything), **facts(symbol, direct)})
            )
    return compiler, out


def fresh_tasks(repo):
    """The fresh-code tasks of one repository, with their compiler keys."""
    compiler, proposed = propose_fresh(repo)
    used, tasks = set(), []
    for kind, wanted in FRESH_PER_KIND:
        taken = 0
        for symbol, facts in proposed[kind]:
            if taken >= wanted:
                break
            if symbol in used:
                continue
            used.add(symbol)
            taken += 1
            path, name, line = compiler.where[symbol]
            task = {
                "id": f"{repo['name']}-{kind}-fresh-{taken}",
                "repo": repo["name"],
                "type": kind,
                "track": "fresh",
                "keyed_by": "compiler",
                "scope": "outside-tests",
                "target": name,
                "file": path,
                "review": facts,
            }
            if facts.get("definitions_of_the_name", 1) > 1:
                task["line"] = line
            if kind == "impact":
                task["hops"] = None
            task["key"] = compute_key(compiler, task, set())
            tasks.append(task)
    return tasks, {kind: len(rows) for kind, rows in proposed.items()}


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = parser.add_subparsers(dest="command", required=True)
    p = sub.add_parser("propose", help="list candidate targets in their fixed order")
    p.add_argument("--repo", required=True)
    p.add_argument("--hard", action="store_true", help="the hard track's criteria")
    p.add_argument("--fresh", action="store_true", help="the fresh-code criteria, written to tasks.json")
    p = sub.add_parser("key", help="print the key of one task")
    p.add_argument("--task", required=True)
    sub.add_parser("check", help="recompute every compiler-keyed key and compare")
    args = parser.parse_args()

    if args.command == "propose" and args.fresh:
        (repo,) = common.load_repos([args.repo])
        tasks, counts = fresh_tasks(repo)
        print(f"candidates: {counts}")
        for task in tasks:
            print(f"  {task['id']:<28} {task['review']}  key: {len(task['key'])}")
        path = os.path.join(common.HOME, "tasks.json")
        with open(path) as handle:
            existing = json.load(handle)
        kept = [t for t in existing["tasks"] if t["repo"] != repo["name"] or t.get("track") != "fresh"]
        with open(path, "w") as handle:
            json.dump({"tasks": kept + tasks}, handle, indent=1)
            handle.write("\n")
        print(f"written to {path}")
        return
    if args.command == "propose" and args.hard:
        (repo,) = common.load_repos([args.repo])
        tasks, counts = hard_tasks(repo)
        print(f"candidates: {counts}")
        for task in tasks:
            print(f"  {task['id']:<28} {task['target']} @ {task['file']}:{task['line']}  {task['review']}  key: {len(task['key'])}")
        return
    if args.command == "propose":
        (repo,) = common.load_repos([args.repo])
        for kind, rows in propose(repo).items():
            print(f"-- {kind}")
            for row in rows:
                print("  ", row)
        return

    with open(os.path.join(common.HOME, "tasks.json")) as handle:
        tasks = [t for t in json.load(handle)["tasks"] if t.get("keyed_by") == "compiler"]
    repos = {repo["name"]: repo for repo in common.load_repos()}
    compilers, test_sets = {}, {}

    def key_for(task):
        name = task["repo"]
        if name not in compilers:
            compilers[name] = Compiler(repos[name])
            test_sets[name] = test_functions(repos[name])
        return compute_key(compilers[name], task, test_sets[name])

    if args.command == "key":
        (task,) = [t for t in tasks if t["id"] == args.task]
        print(json.dumps(key_for(task), indent=2))
        return
    failed = 0
    for task in tasks:
        key = key_for(task)
        same = key == task["key"]
        failed += not same
        print(f"{task['id']:<28} {'ok' if same else 'DIFFERS'}  ({len(key)} items)")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
