#!/usr/bin/env python3
"""Print a release's notes: its section of CHANGELOG.md.

    python3 scripts/release/release_notes.py                 # the Cargo.toml version
    python3 scripts/release/release_notes.py --tag v0.2.0    # and check the tag names it

Refuses a version with no section, or an empty one, and a tag that does not
name the version in Cargo.toml, so a release is never published with notes
of another version or none.
"""

import argparse
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))


def package_version(manifest):
    """The `version` of the `[package]` table."""
    table = None
    with open(manifest) as handle:
        for line in handle:
            header = re.match(r"\s*\[([^\]]+)\]", line)
            if header:
                table = header.group(1).strip()
                continue
            found = re.match(r'\s*version\s*=\s*"([^"]+)"', line)
            if table == "package" and found:
                return found.group(1)
    sys.exit(f"{manifest}: no [package] version")


def check_tag(tag, version):
    if tag != f"v{version}":
        sys.exit(f"tag {tag} does not name the package version {version}")


def notes(changelog, version):
    """The body of `## [version]`, up to the next section or link list."""
    lines = changelog.splitlines()
    heading = re.compile(r"##\s+\[" + re.escape(version) + r"\]")
    start = next((i for i, line in enumerate(lines) if heading.match(line)), None)
    if start is None:
        sys.exit(f"CHANGELOG.md has no section for {version}")
    body = []
    for line in lines[start + 1 :]:
        if line.startswith("## ") or re.match(r"\[[^\]]+\]:\s", line):
            break
        body.append(line)
    text = "\n".join(body).strip()
    if not text:
        sys.exit(f"CHANGELOG.md's section for {version} is empty")
    return text + "\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--tag", help="the release tag, which must be v<version>")
    parser.add_argument("--changelog", default=os.path.join(ROOT, "CHANGELOG.md"))
    parser.add_argument("--manifest", default=os.path.join(ROOT, "Cargo.toml"))
    args = parser.parse_args()
    version = package_version(args.manifest)
    if args.tag:
        check_tag(args.tag, version)
    with open(args.changelog, encoding="utf-8") as handle:
        sys.stdout.write(notes(handle.read(), version))


if __name__ == "__main__":
    main()
