#!/usr/bin/env python3
"""Checks of the scoring and statistics the benchmark report rests on.

    python3 bench/agent/test_harness.py
"""

import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import harness  # noqa: E402
import keys  # noqa: E402


def item(path, name=None):
    return {"file": path} if name is None else {"file": path, "name": name}


class ParseAnswer(unittest.TestCase):
    def test_plain_json(self):
        self.assertEqual(harness.parse_answer('{"answer": [{"file": "a.rs", "name": "f"}]}'), [item("a.rs", "f")])

    def test_code_fence_and_prose_around_it(self):
        fenced = '```json\n{"answer": [{"file": "a.rs", "name": "f"}]}\n```'
        self.assertEqual(harness.parse_answer(fenced), [item("a.rs", "f")])
        wordy = 'Here you go: {"answer": [{"file": "a.rs", "name": "f"}]} Hope that helps.'
        self.assertEqual(harness.parse_answer(wordy), [item("a.rs", "f")])

    def test_empty_list_is_an_answer(self):
        self.assertEqual(harness.parse_answer('{"answer": []}'), [])

    def test_not_an_answer(self):
        for text in ("", "I could not find it.", '{"result": []}', '{"answer": "a.rs"}', "[1, 2]"):
            self.assertIsNone(harness.parse_answer(text), text)


class Score(unittest.TestCase):
    task = {"type": "callers", "key": [item("a.rs", "f"), item("b.rs", "g"), item("b.rs", "h")]}

    def test_exact_set_scores_one_in_any_order(self):
        answer = [item("b.rs", "h"), item("a.rs", "f"), item("b.rs", "g")]
        self.assertEqual(harness.score(self.task, answer, None)[0], 1.0)

    def test_f1_of_partial_answers(self):
        # 2 of 3 found, nothing wrong: precision 1, recall 2/3.
        value, _ = harness.score(self.task, [item("a.rs", "f"), item("b.rs", "g")], None)
        self.assertAlmostEqual(value, 0.8)
        # 3 of 3 found plus three wrong: precision 1/2, recall 1.
        padded = self.task["key"] + [item("x.rs", "x"), item("y.rs", "y"), item("z.rs", "z")]
        self.assertAlmostEqual(harness.score(self.task, padded, None)[0], 2 / 3)

    def test_nothing_right_or_nothing_parsed_scores_zero(self):
        self.assertEqual(harness.score(self.task, [item("x.rs", "x")], None)[0], 0.0)
        self.assertEqual(harness.score(self.task, [], None)[0], 0.0)
        self.assertEqual(harness.score(self.task, None, None)[0], 0.0)

    def test_names_are_compared_by_last_segment_and_paths_without_dot_slash(self):
        answer = [item("./a.rs", "Type::f"), item("b.rs", "module.g"), item("b.rs", "h()")]
        self.assertEqual(harness.score(self.task, answer, None)[0], 1.0)

    def test_the_file_matters(self):
        answer = [item("other.rs", "f"), item("b.rs", "g"), item("b.rs", "h")]
        self.assertLess(harness.score(self.task, answer, None)[0], 1.0)

    def test_duplicates_do_not_count_twice(self):
        answer = [item("a.rs", "f")] * 3
        self.assertAlmostEqual(harness.score(self.task, answer, None)[0], 0.5)

    def test_control_needs_exactly_the_file(self):
        task = {"type": "string", "key": [item("src/a.rs")]}
        self.assertEqual(harness.score(task, [item("src/a.rs")], None)[0], 1.0)
        self.assertEqual(harness.score(task, [item("src/b.rs")], None)[0], 0.0)
        self.assertEqual(harness.score(task, [item("src/a.rs"), item("src/b.rs")], None)[0], 0.0)


class Chain(unittest.TestCase):
    """A call path scores only if every hop is a call in the source text."""

    def setUp(self):
        functions = [
            ("a.rs", "start_here", 1, 5, False, False),
            ("a.rs", "middle_step", 6, 9, False, False),
            ("b.rs", "end_there", 1, 4, False, True),
            ("b.rs", "bystander_fn", 5, 8, False, False),
        ]
        calls = [["b:middle_step"], ["d:end_there"], [], ["b:start_here"]]
        self.index = keys.Index(functions, calls, "rust")
        self.task = {"type": "path", "source": "start_here", "target": "end_there"}

    def chain(self, *names):
        return [item("x.rs", name) for name in names]

    def test_real_chain(self):
        self.assertEqual(harness.score(self.task, self.chain("start_here", "middle_step", "end_there"), self.index)[0], 1.0)

    def test_skipped_hop_wrong_ends_and_reversed(self):
        for names in (
            ("start_here", "end_there"),
            ("middle_step", "end_there"),
            ("start_here", "middle_step"),
            ("end_there", "middle_step", "start_here"),
            ("start_here", "bystander_fn", "end_there"),
        ):
            self.assertEqual(harness.score(self.task, self.chain(*names), self.index)[0], 0.0, names)

    def test_a_method_is_not_called_bare(self):
        # `end_there` is a method: `end_there(…)` without a receiver is some
        # other function, so that hop is not a call of it.
        functions = [("a.rs", "start_here", 1, 5, False, False), ("b.rs", "end_there", 1, 4, False, True)]
        index = keys.Index(functions, [["b:end_there"], []], "rust")
        task = {"type": "path", "source": "start_here", "target": "end_there"}
        self.assertEqual(harness.score(task, self.chain("start_here", "end_there"), index)[0], 0.0)


class Statistics(unittest.TestCase):
    def test_permutation_test_is_exact_for_few_pairs(self):
        # All four differences positive: only the two all-same-sign
        # assignments are as extreme, out of 16.
        self.assertAlmostEqual(harness.paired_permutation([1, 1, 1, 1]), 2 / 16)
        self.assertAlmostEqual(harness.paired_permutation([1] * 6), 2 / 64)
        self.assertAlmostEqual(harness.paired_permutation([-0.5] * 6), 2 / 64)

    def test_no_difference_is_not_significant(self):
        self.assertEqual(harness.paired_permutation([0, 0, 0]), 1.0)
        self.assertEqual(harness.paired_permutation([1, -1]), 1.0)

    def test_ties_dilute_but_stay_in(self):
        with_ties = harness.paired_permutation([1, 1, 1, 0, 0, 0])
        self.assertAlmostEqual(with_ties, 2 / 8)

    def test_monte_carlo_agrees_with_the_exact_value(self):
        # 20 pairs, all positive: exact p is 2 / 2**20, far below 0.001.
        self.assertLess(harness.paired_permutation([0.3] * 20), 0.001)
        # 20 pairs, 12 up and 8 down by the same amount: exact two-sided
        # sign test p is about 0.503.
        mixed = harness.paired_permutation([1] * 12 + [-1] * 8)
        self.assertAlmostEqual(mixed, 0.503, delta=0.01)

    def test_not_less_accurate_needs_the_mean_and_the_interval(self):
        # Equal everywhere: not less accurate.
        self.assertTrue(harness.not_less_accurate([0.0] * 30)[0])
        # A little better on a few pairs, the same elsewhere.
        self.assertTrue(harness.not_less_accurate([0.1] * 5 + [0.0] * 25)[0])
        # Lower on average is less accurate, however small the gap.
        self.assertFalse(harness.not_less_accurate([-0.05] * 30)[0])
        # A mean above zero that rests on a coin toss is not shown either:
        # the interval reaches far below the margin.
        self.assertFalse(harness.not_less_accurate([1.0, -0.9] * 15)[0])

    def test_token_share_is_the_median_of_the_pairs(self):
        self.assertTrue(harness.token_share([0.4, 0.5, 0.9])[0])
        self.assertTrue(harness.token_share([0.6, 0.6, 0.6])[0])
        self.assertFalse(harness.token_share([0.7, 0.8, 0.5])[0])

    def test_bootstrap_interval_brackets_the_mean(self):
        low, high = harness.bootstrap_interval([0, 0, 1, 1, 1, 1, 1, 1])
        self.assertLess(low, 0.75)
        self.assertGreater(high, 0.75)
        self.assertEqual(harness.bootstrap_interval([1.0] * 5), (1.0, 1.0))


class Keys(unittest.TestCase):
    def test_rust_reader_separates_how_a_name_is_called(self):
        source = (
            "fn helper_one() {}\n"
            "impl Thing {\n"
            "    fn method_two(&self) { helper_one(); }\n"
            "    fn assoc_three() -> u8 { 1 }\n"
            "}\n"
            "fn caller() {\n"
            "    // helper_one() in a comment\n"
            '    let s = "helper_one()";\n'
            "    thing.method_two();\n"
            "    Thing::assoc_three();\n"
            "    other.helper_one();\n"
            "}\n"
        )
        functions, calls = keys.read_rust("x.rs", source)
        by_name = {f.name: (f, c) for f, c in zip(functions, calls)}
        self.assertTrue(by_name["method_two"][0].is_method)
        self.assertFalse(by_name["assoc_three"][0].is_method)
        self.assertEqual(by_name["method_two"][1], {"b:helper_one"})
        self.assertEqual(by_name["caller"][1], {"d:method_two", "p:assoc_three", "d:helper_one"})
        index = keys.Index([tuple(f) for f in functions], [sorted(c) for c in calls], "rust")
        # `other.helper_one()` is a method call: not a call of the function.
        self.assertEqual([index.functions[i].name for i in index.callers_of("helper_one")], ["method_two"])
        self.assertEqual([index.functions[i].name for i in index.callers_of("method_two")], ["caller"])

    def test_rust_test_attributes_may_span_lines_and_sit_above_qualifiers(self):
        source = (
            "#[crate::test]\n#[should_panic(\n    expected = \"no\"\n)]\n"
            "async fn spans_lines() {}\n\n"
            "#[allow(dead_code)]\nasync fn not_a_test() {}\n\n"
            "#[tokio::test]\npub(crate) async fn with_visibility() {}\n\n"
            "fn plain_after_a_test() {}\n"
        )
        functions, _ = keys.read_rust("x.rs", source)
        self.assertEqual(
            [(f.name, f.is_test) for f in functions],
            [
                ("spans_lines", True),
                ("not_a_test", False),
                ("with_visibility", True),
                ("plain_after_a_test", False),
            ],
        )

    def test_python_reader_finds_the_innermost_function_and_test_functions(self):
        source = (
            "def helper_one():\n    pass\n\n"
            "class Thing:\n"
            "    def method_two(self):\n"
            "        def inner():\n            helper_one()\n"
            "        return inner\n\n"
            "def test_it():\n    Thing().method_two()\n"
        )
        functions, calls = keys.read_python("pkg/tests/test_thing.py", source)
        by_name = {f.name: (f, c) for f, c in zip(functions, calls)}
        self.assertEqual(by_name["inner"][1], {"b:helper_one"})
        self.assertEqual(by_name["method_two"][1], set())
        self.assertTrue(by_name["method_two"][0].is_method)
        self.assertFalse(by_name["inner"][0].is_method)
        self.assertTrue(by_name["test_it"][0].is_test)
        self.assertFalse(by_name["helper_one"][0].is_test)


class Prompt(unittest.TestCase):
    repo = {"name": "app", "ref": "v1", "language": "typescript"}

    def test_fresh_code_asks_for_callers_outside_tests_and_any_chain(self):
        task = {"type": "impact", "target": "f", "file": "src/a.ts", "track": "fresh", "scope": "outside-tests"}
        prompt = harness.prompt_for(task, self.repo)
        self.assertIn("directly or through any chain of calls", prompt)
        self.assertIn("Leave out test code", prompt)
        self.assertIn("`__tests__`", prompt)

    def test_other_tasks_do_not_mention_test_code(self):
        task = {"type": "callers", "target": "f", "file": "src/a.rs"}
        self.assertNotIn("Leave out test code", harness.prompt_for(task, self.repo))


class Ledger(unittest.TestCase):
    def setUp(self):
        import tempfile

        self.directory = tempfile.TemporaryDirectory()
        self.saved = harness.LEDGER, harness.common.PRIVATE
        harness.LEDGER = os.path.join(self.directory.name, "results", "ledger.json")

    def tearDown(self):
        harness.LEDGER, harness.common.PRIVATE = self.saved
        self.directory.cleanup()

    def entries(self):
        import json

        with open(harness.LEDGER) as handle:
            return json.load(handle)["runs"]

    def test_the_budget_counts_every_run_and_refuses_past_it(self):
        harness.common.PRIVATE = False
        self.assertTrue(harness.spend("r", "grep__a__haiku", 2))
        self.assertTrue(harness.spend("r", "grep__b__haiku", 2))
        self.assertFalse(harness.spend("r", "grep__c__haiku", 2))
        self.assertEqual([e["what"] for e in self.entries()], ["grep__a__haiku", "grep__b__haiku"])

    def test_a_run_on_an_unpublished_repository_is_counted_without_its_name(self):
        harness.common.PRIVATE = True
        self.assertTrue(harness.spend("private-1", "grep__secret-callers-1__haiku", 5))
        self.assertEqual(self.entries(), [{"run": "private-1", "what": harness.UNPUBLISHED}])


class Offline(unittest.TestCase):
    arm = {"name": "tool", "mcp": {"tool": {"command": "tool", "args": [], "env": {"HOME": "/h"}}}}

    def config(self):
        import json
        import tempfile

        with tempfile.TemporaryDirectory() as directory:
            path, _ = harness.mcp_config(self.arm, "/checkout", directory)
            with open(path) as handle:
                return json.load(handle)["mcpServers"]["tool"]["env"]

    def test_an_offline_server_has_no_way_out(self):
        saved = harness.common.OFFLINE
        try:
            harness.common.OFFLINE = True
            env = self.config()
            indexer = harness.indexer_env({"HOME": "/h"})
        finally:
            harness.common.OFFLINE = saved
        self.assertEqual(env["HOME"], "/h")
        for name in ("HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"):
            self.assertEqual(env[name], harness.CLOSED_PORT, name)
            self.assertEqual(indexer[name], harness.CLOSED_PORT, name)
        self.assertEqual(env["NO_PROXY"], "")
        self.assertEqual(indexer["HOME"], "/h")

    def test_otherwise_a_server_keeps_its_own_environment(self):
        saved = harness.common.OFFLINE
        try:
            harness.common.OFFLINE = False
            self.assertEqual(self.config(), {"HOME": "/h"})
        finally:
            harness.common.OFFLINE = saved


if __name__ == "__main__":
    unittest.main()
