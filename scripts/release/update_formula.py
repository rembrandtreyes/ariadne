#!/usr/bin/env python3
"""Fill the Homebrew formula from a release's checksums.txt.

    python3 scripts/release/update_formula.py 0.2.0 checksums.txt

sets the formula's version and the sha256 of each of its four archives. A
formula names real files only once a release exists, so this runs after a
tag has been built; the release workflow runs it on every dry run to keep
it working. `--output` writes elsewhere and leaves the formula alone.
"""

import argparse
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
FORMULA = os.path.join(ROOT, "homebrew", "ariadne.rb")


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("version", help="release version, without the `v`")
    parser.add_argument("checksums", help="the release's checksums.txt")
    parser.add_argument("--output", default=FORMULA)
    args = parser.parse_args()

    sums = {}
    with open(args.checksums) as handle:
        for line in handle:
            parts = line.split()
            if len(parts) == 2:
                sums[parts[1]] = parts[0]

    with open(FORMULA) as handle:
        lines = handle.read().splitlines()
    out, pending, filled = [], None, 0
    for line in lines:
        if re.match(r'\s*version "', line):
            line = re.sub(r'"[^"]*"', f'"{args.version}"', line, count=1)
        found = re.search(r"(ariadne-[a-z0-9_-]+\.tar\.gz)", line)
        if found:
            pending = found.group(1)
        elif pending and re.match(r'\s*sha256 "', line):
            if pending not in sums:
                sys.exit(f"checksums.txt does not list {pending}")
            line = re.sub(r'"[^"]*"', f'"{sums[pending]}"', line, count=1)
            pending, filled = None, filled + 1
        out.append(line)
    if filled != 4:
        sys.exit(f"expected to fill 4 checksums, filled {filled}")
    with open(args.output, "w") as handle:
        handle.write("\n".join(out) + "\n")
    print(f"{args.output}: version {args.version}, {filled} checksums")


if __name__ == "__main__":
    main()
