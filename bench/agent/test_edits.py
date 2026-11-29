#!/usr/bin/env python3
"""Checks of the edit track's scoring: `python3 bench/agent/test_edits.py`."""

import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import edits  # noqa: E402

KEY = {
    "definition": [["src/a.rs", 10]],
    "references": [["src/a.rs", 20], ["src/b.rs", 5], ["src/b.rs", 9]],
    "namesakes": [["src/c.rs", 3], ["src/b.rs", 30]],
    "unjudged": [],
}


def diff(*hunks):
    """A `git diff -U0` of `(file, old line, removed lines, added lines)`."""
    out = []
    for file, start, removed, added in hunks:
        out += [f"diff --git a/{file} b/{file}", f"--- a/{file}", f"+++ b/{file}"]
        out.append(f"@@ -{start},{len(removed)} +{start},{len(added)} @@")
        out += ["-" + line for line in removed] + ["+" + line for line in added]
    return "\n".join(out) + "\n"


class Scoring(unittest.TestCase):
    def test_a_full_rename_misses_nothing(self):
        text = diff(
            ("src/a.rs", 10, ["fn label() {"], ["fn label_renamed() {"]),
            ("src/a.rs", 20, ["    label();"], ["    label_renamed();"]),
            ("src/b.rs", 5, ["a.label()"], ["a.label_renamed()"]),
            ("src/b.rs", 9, ["b.label()"], ["b.label_renamed()"]),
        )
        got = edits.judge(KEY, text, "label_renamed")
        self.assertEqual((got["missed"], got["wrong"], got["definition_renamed"]), (0, 0, True))
        self.assertEqual(got["references"], 3)

    def test_a_reference_left_alone_is_missed(self):
        text = diff(
            ("src/a.rs", 10, ["fn label() {"], ["fn label_renamed() {"]),
            ("src/b.rs", 5, ["a.label()"], ["a.label_renamed()"]),
        )
        got = edits.judge(KEY, text, "label_renamed")
        self.assertEqual(got["missed"], 2)
        self.assertEqual(got["missed_places"], [("src/a.rs", 20), ("src/b.rs", 9)])

    def test_a_namesake_renamed_is_wrong(self):
        text = diff(("src/c.rs", 3, ["other.label()"], ["other.label_renamed()"]))
        got = edits.judge(KEY, text, "label_renamed")
        self.assertEqual((got["missed"], got["wrong"], got["definition_renamed"]), (3, 1, False))

    def test_an_edit_that_does_not_use_the_new_name_renames_nothing(self):
        text = diff(("src/b.rs", 5, ["a.label()"], ["a.label() // checked"]))
        self.assertEqual(edits.judge(KEY, text, "label_renamed")["missed"], 3)

    def test_lines_of_one_hunk_are_paired_in_order(self):
        text = diff(("src/b.rs", 4, ["x()", "a.label()", "y()"], ["x()", "a.label_renamed()", "y2()"]))
        self.assertEqual(edits.renamed_lines(text, "label_renamed"), {("src/b.rs", 5)})

    def test_a_hunk_that_changes_its_length_is_read_whole(self):
        text = diff(("src/b.rs", 5, ["a", ".label()"], ["a.label_renamed()"]))
        self.assertEqual(edits.renamed_lines(text, "label_renamed"), {("src/b.rs", 5), ("src/b.rs", 6)})

    def test_code_that_looks_like_a_file_header_is_still_code(self):
        text = diff(("src/b.rs", 5, ["-- a.label()"], ["-- a.label_renamed()"]), ("src/b.rs", 9, ["b.label()"], ["b.label_renamed()"]))
        self.assertEqual(edits.renamed_lines(text, "label_renamed"), {("src/b.rs", 5), ("src/b.rs", 9)})

    def test_a_note_about_a_missing_newline_is_not_a_line(self):
        text = diff(("src/b.rs", 5, ["a.label()"], ["a.label_renamed()"])) + "\\ No newline at end of file\n"
        text += diff(("src/b.rs", 9, ["b.label()"], ["b.label_renamed()"]))
        self.assertEqual(edits.renamed_lines(text, "label_renamed"), {("src/b.rs", 5), ("src/b.rs", 9)})

    def test_an_empty_diff_misses_every_reference(self):
        got = edits.judge(KEY, "", "label_renamed")
        self.assertEqual((got["missed"], got["wrong"], got["definition_renamed"]), (3, 0, False))

    def test_a_new_file_renames_no_old_line(self):
        text = "diff --git a/n.rs b/n.rs\n--- /dev/null\n+++ b/n.rs\n@@ -0,0 +1,1 @@\n+fn label_renamed() {}\n"
        self.assertEqual(edits.renamed_lines(text, "label_renamed"), set())


class Keys(unittest.TestCase):
    def key(self, **places):
        return edits.classify("label", {("a.rs", int(line[1:])): value for line, value in places.items()})

    def test_a_line_the_compiler_resolves_to_the_target_is_a_reference(self):
        key = self.key(l5=("w.label()", 1, 0, 0))
        self.assertEqual(key["references"], [("a.rs", 5)])

    def test_a_line_of_namesakes_only_is_a_namesake_line(self):
        key = self.key(l5=("a.label() == b.label()", 0, 0, 2))
        self.assertEqual(key["namesakes"], [("a.rs", 5)])

    def test_a_line_mixing_both_is_not_judged(self):
        key = self.key(l5=("w.label() == self.label()", 1, 0, 1))
        self.assertEqual((key["references"], key["namesakes"], key["unjudged"]), ([], [], [("a.rs", 5)]))

    def test_a_namesake_beside_an_occurrence_the_compiler_left_unresolved_is_not_judged(self):
        # `label:` is a field, which the compiler names; `webview.label()` in
        # a closure it could not type, and that one may well be the target.
        key = self.key(l28=("label: webview.label().into(),", 0, 0, 1))
        self.assertEqual((key["namesakes"], key["unjudged"]), ([], [("a.rs", 28)]))

    def test_longer_identifiers_are_not_occurrences(self):
        self.assertEqual(edits.written("window_label: w.label(), label_renamed, relabel", "label"), 1)

    def test_the_definition_line_is_kept_apart(self):
        key = self.key(l9=("pub fn label(&self) -> &str {", 0, 1, 0))
        self.assertEqual((key["definition"], key["references"]), ([("a.rs", 9)], []))


class Pairing(unittest.TestCase):
    def rows(self):
        return [
            {"task": "t1", "tier": "haiku", "arm": "hook-off", "missed": 3, "wrong": 0, "references": 5},
            {"task": "t1", "tier": "haiku", "arm": "hook-on", "missed": 1, "wrong": 0, "references": 5},
            {"task": "t2", "tier": "haiku", "arm": "hook-off", "missed": 0, "wrong": 1, "references": 4},
        ]

    def test_only_runs_with_both_arms_are_paired(self):
        paired = edits.pairs(self.rows())
        self.assertEqual(len(paired), 1)
        self.assertEqual((paired[0][0]["missed"], paired[0][1]["missed"]), (3, 1))


if __name__ == "__main__":
    unittest.main()
