#!/usr/bin/env python3
"""Build a SCIP index of PHP sources with scip-php.

    python3 bench/oracle/php_index.py <checkout_dir> <out.scip> --config '<json>'

scip-php (github.com/davidrjenni/scip-php, published on Packagist as
`davidrjenni/scip-php`) is pinned below by commit. It is checked out into
`.cache/tools/scip-php/` and its own dependencies are installed from its
committed `composer.lock`. Packagist's archives are served from GitHub's
API, which this harness may not reach, so Composer installs from source.

The config pins the repository's runtime dependencies:

    {"dependencies": {"psr/log": "3.0.2"}}

scip-php needs them installed under `vendor/` with a `composer.lock`. They
are installed with `composer update --no-dev`, held to those versions; the
script fails if Composer installs anything the config does not name, so
the index never depends on what Packagist serves on the day. Development
dependencies are not installed: a call into them is outside the
repository either way.

What scip-php can vouch for: a call on `$this`, through the class, its
traits, its parents and its interfaces; on `self`, `static` and `parent`;
on a class named in the call (`Utils::f()`, `new Foo()`); on a property
whose type is declared, natively or by `@var`; and on what a function or
method returns, by its declared or `@return` type, which chains. It does
not follow local variables or parameters: `$x = new Foo(); $x->f()` and
`function g(Foo $x) { $x->f(); }` record no target. Neither does it
resolve an unqualified function call inside a namespace to a namespaced
function. Such calls are no oracle call sites, and a link Ariadne makes
there is reported as unverifiable, not judged.

scip-php gives definitions no enclosing range, which the harness needs to
tell which function a call is written in. This script adds one to every
function and method definition, taken from nikic/php-parser, the parser
scip-php itself runs on (from its own `vendor/`).

Only the Python standard library is used.
"""

import argparse
import json
import os
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import scip  # noqa: E402
import scip_write  # noqa: E402

TOOLS = os.path.join(HERE, ".cache", "tools", "scip-php")
SCIP_PHP_URL = "https://github.com/davidrjenni/scip-php"
SCIP_PHP_COMMIT = "71a5b117ec4c5dd2af302e363410e604e5df309e"

# Prints, for every function and method of the files named on stdin, the
# byte offsets of its name and of its whole declaration.
EXTENTS_PHP = r"""
require $argv[1];
$parser = (new PhpParser\ParserFactory())->createForNewestSupportedVersion();
$finder = new PhpParser\NodeFinder();
$out = [];
foreach (json_decode(stream_get_contents(STDIN), true) as $file) {
    $stmts = $parser->parse(file_get_contents($file));
    $found = $finder->find($stmts ?? [], fn($n) =>
        $n instanceof PhpParser\Node\Stmt\ClassMethod || $n instanceof PhpParser\Node\Stmt\Function_);
    foreach ($found as $n) {
        $out[$file][] = [
            $n->name->getStartFilePos(), $n->name->getEndFilePos() + 1,
            $n->getStartFilePos(), $n->getEndFilePos() + 1,
        ];
    }
}
echo json_encode($out);
"""


def log(message):
    print(f"php_index: {message}", file=sys.stderr)


def composer_env(root_version=None):
    env = dict(os.environ)
    # Composer refuses to run plugins as root unless told; none are run.
    env["COMPOSER_ALLOW_SUPERUSER"] = "1"
    env["COMPOSER_NO_INTERACTION"] = "1"
    if root_version:
        env["COMPOSER_ROOT_VERSION"] = root_version
    return env


def run(cmd, cwd, env=None, stdin=None):
    result = subprocess.run(
        cmd, cwd=cwd, env=env, input=stdin, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True
    )
    if result.returncode != 0:
        sys.stderr.write(result.stdout[-4000:] + result.stderr[-4000:])
        sys.exit(f"php_index: command failed ({result.returncode}): {' '.join(cmd)}")
    return result.stdout


def ensure_tool():
    """scip-php at the pinned commit, with its locked dependencies."""
    autoload = os.path.join(TOOLS, "vendor", "autoload.php")
    if os.path.exists(autoload):
        return TOOLS
    os.makedirs(TOOLS, exist_ok=True)
    if not os.path.isdir(os.path.join(TOOLS, ".git")):
        run(["git", "init", "-q", "."], TOOLS)
        run(["git", "remote", "add", "origin", SCIP_PHP_URL], TOOLS)
    run(["git", "fetch", "-q", "--depth", "1", "origin", SCIP_PHP_COMMIT], TOOLS)
    run(["git", "checkout", "-q", "--force", SCIP_PHP_COMMIT], TOOLS)
    run(
        ["composer", "install", "--no-dev", "--prefer-source", "--no-plugins", "--no-scripts", "--quiet"],
        TOOLS,
        env=composer_env(),
    )
    return TOOLS


def install_dependencies(checkout, ref, pins):
    """Install the repository's runtime dependencies at the pinned versions."""
    env = composer_env(ref)
    composer_json = os.path.join(checkout, "composer.json")
    with open(composer_json, "rb") as handle:
        original = handle.read()
    try:
        # scip-php reads composer.lock; some libraries turn writing it off.
        run(["composer", "config", "lock", "true"], checkout, env=env)
        run(
            [
                "composer",
                "update",
                "--no-dev",
                "--prefer-source",
                "--no-plugins",
                "--no-scripts",
                "--no-audit",
                "--quiet",
                # Development requirements are resolved, not installed; the
                # extensions they ask for are not needed.
                "--ignore-platform-reqs",
                *(f"--with={name}:{version}" for name, version in sorted(pins.items())),
            ],
            checkout,
            env=env,
        )
    finally:
        with open(composer_json, "wb") as handle:
            handle.write(original)
    with open(os.path.join(checkout, "vendor", "composer", "installed.json")) as handle:
        installed = json.load(handle)
    packages = installed["packages"] if isinstance(installed, dict) else installed
    got = {p["name"]: p["version"].lstrip("v") for p in packages}
    want = {name: version.lstrip("v") for name, version in pins.items()}
    if got != want:
        sys.exit(f"php_index: installed {got}, but the config pins {want}")


def line_starts(data):
    starts = [0]
    for i, byte in enumerate(data):
        if byte == 0x0A:
            starts.append(i + 1)
    return starts


def position(starts, offset):
    """(line, byte column) of a byte offset; both 0-based."""
    lo, hi = 0, len(starts) - 1
    while lo < hi:
        mid = (lo + hi + 1) // 2
        if starts[mid] <= offset:
            lo = mid
        else:
            hi = mid - 1
    return lo, offset - starts[lo]


def add_extents(checkout, index_path, out, tool):
    docs = scip.read_index(index_path)
    paths = [os.path.join(checkout, d.path) for d in docs]
    extents = json.loads(
        run(["php", "-r", EXTENTS_PHP, os.path.join(tool, "vendor", "autoload.php")], checkout, stdin=json.dumps(paths))
        or "{}"
    )
    index = scip_write.Index()
    added = 0
    for doc in docs:
        with open(os.path.join(checkout, doc.path), "rb") as handle:
            starts = line_starts(handle.read())
        by_name = {}
        for name_start, _name_end, start, end in extents.get(os.path.join(checkout, doc.path), []):
            by_name[position(starts, name_start)] = position(starts, start) + position(starts, end)
        written = index.document(doc.path, doc.language or "php")
        for occ in doc.occurrences:
            if occ.is_definition and occ.enclosing is None and scip.is_callable(occ.symbol):
                extent = by_name.get((occ.line, occ.col))
                if extent is not None:
                    occ.enclosing = extent
                    added += 1
            written.copy(occ)
    index.write(out)
    log(f"wrote {out}: {len(docs)} documents, {added} function extents added")


def build(checkout, out, repo):
    tool = ensure_tool()
    install_dependencies(checkout, repo["ref"], repo.get("config", {}).get("dependencies", {}))
    produced = os.path.join(checkout, "index.scip")
    if os.path.exists(produced):
        os.remove(produced)
    run(["php", os.path.join(tool, "bin", "scip-php"), "--memory-limit=4G"], checkout)
    add_extents(checkout, produced, out, tool)
    os.remove(produced)


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("checkout")
    parser.add_argument("out")
    parser.add_argument("--ref", required=True, help="the version Composer gives the root package")
    parser.add_argument("--config", default="{}", help="JSON, see the module docstring")
    args = parser.parse_args()
    repo = {"ref": args.ref, "config": json.loads(args.config)}
    build(os.path.abspath(args.checkout), os.path.abspath(args.out), repo)


if __name__ == "__main__":
    main()
