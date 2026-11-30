#!/usr/bin/env python3
"""Checks of release_notes.py.

    python3 scripts/release/test_release_notes.py
"""

import os
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import release_notes  # noqa: E402

CHANGELOG = """# Changelog

Intro.

## [Unreleased]

## [1.2.0] — 2026-11-30

### Changed

**Faster** — indexing.

## [1.1.0] — 2026-03-12

- Old.

[Unreleased]: https://example.com/compare/v1.2.0...HEAD
[1.2.0]: https://example.com/compare/v1.1.0...v1.2.0
"""


class Notes(unittest.TestCase):
    def test_the_section_of_the_version_only(self):
        self.assertEqual(release_notes.notes(CHANGELOG, "1.2.0"), "### Changed\n\n**Faster** — indexing.\n")

    def test_the_last_section_stops_at_the_link_references(self):
        self.assertEqual(release_notes.notes(CHANGELOG, "1.1.0"), "- Old.\n")

    def test_a_version_without_a_section_or_with_an_empty_one_is_refused(self):
        for version in ("9.9.9", "Unreleased"):
            with self.assertRaises(SystemExit):
                release_notes.notes(CHANGELOG, version)


class Version(unittest.TestCase):
    def test_reads_the_package_version_not_a_dependency_s(self):
        manifest = '[package]\nname = "x"\nversion = "1.2.0"\n\n[dependencies]\nserde = { version = "1" }\n'
        with tempfile.NamedTemporaryFile("w", suffix=".toml", delete=False) as handle:
            handle.write(manifest)
        try:
            self.assertEqual(release_notes.package_version(handle.name), "1.2.0")
        finally:
            os.remove(handle.name)

    def test_a_tag_must_name_the_package_version(self):
        release_notes.check_tag("v1.2.0", "1.2.0")
        for tag in ("v1.2.1", "1.2.0", "v1.2"):
            with self.assertRaises(SystemExit):
                release_notes.check_tag(tag, "1.2.0")


if __name__ == "__main__":
    unittest.main()
