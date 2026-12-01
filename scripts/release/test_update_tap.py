#!/usr/bin/env python3
"""Checks of update_tap.sh against a local stand-in for the tap repository.

    python3 scripts/release/test_update_tap.py
"""

import os
import subprocess
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPT = os.path.join(HERE, "update_tap.sh")
ARCHIVES = (
    "ariadne-aarch64-apple-darwin.tar.gz",
    "ariadne-x86_64-apple-darwin.tar.gz",
    "ariadne-aarch64-unknown-linux-gnu.tar.gz",
    "ariadne-x86_64-unknown-linux-gnu.tar.gz",
    "ariadne-x86_64-pc-windows-msvc.zip",
)


def git(*args, cwd=None):
    return subprocess.run(["git", *args], cwd=cwd, check=True, capture_output=True, text=True).stdout


class UpdateTap(unittest.TestCase):
    def setUp(self):
        self.work = tempfile.TemporaryDirectory()
        root = self.work.name
        self.tap = os.path.join(root, "homebrew-ariadne.git")
        git("init", "--bare", "-q", "-b", "main", self.tap)
        self.sums = os.path.join(root, "checksums.txt")
        with open(self.sums, "w") as handle:
            for i, name in enumerate(ARCHIVES):
                handle.write(f"{str(i + 1) * 64}  {name}\n")
        self.env = dict(
            os.environ,
            GIT_AUTHOR_NAME="t",
            GIT_AUTHOR_EMAIL="t@example.com",
            GIT_COMMITTER_NAME="t",
            GIT_COMMITTER_EMAIL="t@example.com",
        )

    def tearDown(self):
        self.work.cleanup()

    def run_script(self, version):
        return subprocess.run(
            ["bash", SCRIPT, version, self.sums, self.tap],
            env=self.env,
            check=True,
            capture_output=True,
            text=True,
        )

    def formula(self):
        return git("--git-dir", self.tap, "show", "main:Formula/ariadne.rb")

    def test_an_empty_tap_gets_the_filled_formula(self):
        self.run_script("1.2.3")
        formula = self.formula()
        self.assertIn('version "1.2.3"', formula)
        for digit in "1234":
            self.assertIn(f'sha256 "{digit * 64}"', formula)
        self.assertNotIn("0" * 64, formula)

    def test_the_same_release_twice_makes_one_commit(self):
        self.run_script("1.2.3")
        self.run_script("1.2.3")
        count = git("--git-dir", self.tap, "rev-list", "--count", "main").strip()
        self.assertEqual(count, "1")

    def test_a_new_release_replaces_the_formula(self):
        self.run_script("1.2.3")
        self.run_script("1.2.4")
        self.assertIn('version "1.2.4"', self.formula())
        log = git("--git-dir", self.tap, "log", "--format=%s", "main")
        self.assertEqual(log.split("\n")[:2], ["ariadne 1.2.4", "ariadne 1.2.3"])


if __name__ == "__main__":
    unittest.main()
