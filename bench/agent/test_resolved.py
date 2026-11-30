#!/usr/bin/env python3
"""Checks of the compiler-keyed task builder that need no compiler index.

    python3 bench/agent/test_resolved.py
"""

import os
import re
import sys
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.path.insert(0, os.path.join(os.path.dirname(HERE), "oracle"))
import resolved  # noqa: E402


def compiler(where, callers):
    """A compiler model from definitions and caller sets, no index read."""
    model = resolved.Compiler.__new__(resolved.Compiler)
    model.where = where
    model.callers = callers
    model.unplaced = {}
    return model


class EcmaText(unittest.TestCase):
    def blank(self, text):
        return resolved._ECMA_SKIP.sub(lambda m: re.sub(r"[^\n]", " ", m.group(0)), text)

    def test_strings_and_comments_are_blanked_in_place(self):
        text = 'a("x // y"); // c(\nb(\'q\') /* d(\n */ e(`${f()}`)'
        blanked = self.blank(text)
        self.assertEqual(len(blanked), len(text))
        self.assertEqual(blanked.count("\n"), text.count("\n"))
        for gone in ("c(", "d(", "q"):
            self.assertNotIn(gone, blanked)
        # Template literals keep their code.
        for kept in ("a(", "b(", "e(", "f()"):
            self.assertIn(kept, blanked)

    def test_test_paths(self):
        for path in ("src/a.test.ts", "src/a.spec.tsx", "src/__tests__/lib/x.ts", "e2e/login.ts", "tests/x.ts", "pkg/test/y.js"):
            self.assertTrue(resolved.ecma_test_path(path), path)
        for path in ("src/lib/testing-library.ts", "src/latest.ts", "scripts/run.ts", "security-tests-notes.ts"):
            self.assertFalse(resolved.ecma_test_path(path), path)


class Symbols(unittest.TestCase):
    def test_module_functions_only_in_typescript(self):
        prefix = "scip-typescript npm app 1.0.0 src/`a.ts`/"
        self.assertTrue(resolved.plain_symbol(prefix + "load().", "typescript"))
        self.assertTrue(resolved.plain_symbol(prefix + "load.", "typescript"))
        self.assertFalse(resolved.plain_symbol(prefix + "Store#load().", "typescript"))

    def test_rust_keeps_inherent_methods(self):
        prefix = "rust-analyzer cargo app 1.0.0 "
        self.assertTrue(resolved.plain_symbol(prefix + "a/impl#[Store]load().", "rust"))
        self.assertFalse(resolved.plain_symbol(prefix + "a/impl#[Store][Load]load().", "rust"))


class Keys(unittest.TestCase):
    where = {
        ("", "target"): ("src/a.ts", "target", 3),
        ("", "page"): ("src/page.ts", "page", 1),
        ("", "spec"): ("src/__tests__/a.test.ts", "spec", 9),
        ("", "route"): ("src/route.ts", "route", 5),
    }
    callers = {
        ("", "target"): {("", "page"), ("", "spec")},
        ("", "page"): {("", "route")},
    }

    def test_outside_tests_leaves_test_callers_out_of_the_key(self):
        model = compiler(self.where, self.callers)
        task = {"type": "callers", "target": "target", "file": "src/a.ts", "scope": "outside-tests"}
        self.assertEqual(resolved.compute_key(model, task, set()), [{"file": "src/page.ts", "name": "page"}])
        task = {"type": "impact", "target": "target", "file": "src/a.ts", "scope": "outside-tests", "hops": None}
        self.assertEqual(
            resolved.compute_key(model, task, set()),
            [{"file": "src/page.ts", "name": "page"}, {"file": "src/route.ts", "name": "route"}],
        )

    def test_without_a_scope_every_caller_counts(self):
        model = compiler(self.where, self.callers)
        task = {"type": "callers", "target": "target", "file": "src/a.ts"}
        self.assertEqual(len(resolved.compute_key(model, task, set())), 2)


class NestedFunctions(unittest.TestCase):
    source = (
        "export function Page() {\n"
        "  const handleSubmit = async (event: Event) => {\n"
        "    track(event);\n"
        "  };\n"
        "  function format(value: string) { return value; }\n"
        "  const count = items.length;\n"
        "  const onClick = useCallback(() => track(1), []);\n"
        "}\n"
    )

    def model(self):
        model = resolved._WithNestedFunctions.__new__(resolved._WithNestedFunctions)
        model.language = "typescript"
        model.lines = {"page.tsx": self.source.split("\n")}
        model._function_like = {}
        model.definitions = {}
        for row, text in enumerate(model.lines["page.tsx"]):
            found = re.search(r"\b(handleSubmit|format|count|onClick)\b", text)
            if found:
                model.definitions[("page.tsx", f"local {row}")] = [("page.tsx", row, found.start())]
        return model

    def test_named_functions_inside_a_function_are_functions(self):
        model = self.model()
        found = {
            re.match(r"\w+", model.lines["page.tsx"][line][col:]).group(0): model.function_like(key)
            for key, [(_path, line, col)] in model.definitions.items()
        }
        self.assertEqual(found, {"handleSubmit": True, "format": True, "count": False, "onClick": False})


if __name__ == "__main__":
    unittest.main()
