#!/usr/bin/env python3
"""Build a SCIP index of Ruby sources with scip-ruby.

    python3 bench/oracle/ruby_index.py <checkout_dir> <out.scip> --name rack --version 3.2.9

scip-ruby is Sourcegraph's SCIP indexer built on Sorbet, the Ruby type
checker. It is installed from RubyGems as the gem `scip-ruby`, at the
version and platform pinned below, into `.cache/tools/gems/`, and its
native binary is run on the whole checkout. Every definition it writes
carries its enclosing range.

What Sorbet can vouch for in code without type signatures, which is all
of the code measured here: a call on `self`, written or implicit, through
the class, its superclasses and the modules it includes; a call on a
constant (`Rack::Utils.escape`, `Foo.new`); a call on a local variable
assigned from `Foo.new`; and the Minitest DSL, whose `describe` blocks it
reads as classes and whose `it`, `before`, `after` and `let` blocks it
reads as methods. Where the receiver's type is not known (a method's
return value, an instance variable, a block or method parameter) it
records no target at all. Such a call is no oracle call site, and a link
Ariadne makes there is reported as unverifiable, not judged. The oracle
therefore measures how Ariadne does on the calls a type checker can
decide without annotations, not on all calls of the program.

Only the Python standard library is used.
"""

import argparse
import os
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
TOOLS = os.path.join(HERE, ".cache", "tools", "gems")

SCIP_RUBY_VERSION = "0.5.1"
PLATFORM = "x86_64-linux"


def log(message):
    print(f"ruby_index: {message}", file=sys.stderr)


def ensure_tool():
    """The pinned scip-ruby binary, installed from RubyGems on first use."""
    gem_dir = os.path.join(TOOLS, "gems", f"scip-ruby-{SCIP_RUBY_VERSION}-{PLATFORM}")
    binary = os.path.join(gem_dir, "native", "scip-ruby")
    if not os.path.exists(binary):
        os.makedirs(TOOLS, exist_ok=True)
        subprocess.run(
            [
                "gem",
                "install",
                "--no-document",
                "--install-dir",
                TOOLS,
                "scip-ruby",
                "--version",
                SCIP_RUBY_VERSION,
                "--platform",
                PLATFORM,
            ],
            check=True,
        )
    if not os.path.exists(binary):
        sys.exit(f"ruby_index: scip-ruby {SCIP_RUBY_VERSION} did not install a binary at {binary}")
    return binary


def build(checkout, out, name, version):
    binary = ensure_tool()
    tmp = out + ".tmp"
    result = subprocess.run(
        [binary, "--index-file", tmp, "--gem-metadata", f"{name}@{version}", "."],
        cwd=checkout,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
    )
    # Sorbet exits 1 when it reports type errors, which untyped code has;
    # the index is written either way.
    if result.returncode not in (0, 1) or not os.path.exists(tmp):
        sys.stderr.write(result.stdout)
        sys.exit(f"ruby_index: scip-ruby failed ({result.returncode})")
    os.replace(tmp, out)
    log(f"wrote {out}")


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("checkout")
    parser.add_argument("out")
    parser.add_argument("--name", required=True, help="the gem's name, recorded in symbols")
    parser.add_argument("--version", required=True, help="the gem's version, recorded in symbols")
    args = parser.parse_args()
    build(os.path.abspath(args.checkout), os.path.abspath(args.out), args.name, args.version)


if __name__ == "__main__":
    main()
