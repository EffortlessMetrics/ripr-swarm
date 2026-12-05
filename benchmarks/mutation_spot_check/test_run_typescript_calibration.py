#!/usr/bin/env python3
"""Unit tests for run_typescript_calibration helpers (#12901)."""
import importlib.util
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
SPEC = importlib.util.spec_from_file_location(
    "run_typescript_calibration", HERE / "run_typescript_calibration.py")
MOD = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MOD)


class RunTests(unittest.TestCase):
    def test_timeout_returns_the_sentinel_exit(self):
        code, out = MOD.run(
            [sys.executable, "-c", "import time; time.sleep(10)"],
            Path("."), timeout=1)
        self.assertEqual(code, 124)
        self.assertEqual(out, "timeout")

    def test_runtime_outcome_needs_the_baseline_tests_to_complete(self):
        def output(titles, failed, cancelled=0):
            lines, number = [], 0
            for title in titles:
                number += 1
                lines += [f"# Subtest: {title}",
                          f"{'not ok' if title in failed else 'ok'} {number} - {title}"]
            lines += [f"1..{number}", f"# tests {number}", f"# pass {number - len(failed)}",
                      f"# fail {len(failed)}", f"# cancelled {cancelled}", "# duration_ms 1.2"]
            return "\n".join(lines) + "\n"
        titles = ["a1", "a2", "b1"]
        baseline = MOD.tests_digest(output(titles, ()))
        # The baseline's three tests were collected: none failed, then one did.
        self.assertEqual(MOD.runtime_outcome(0, output(titles, ()), baseline), "missed")
        self.assertEqual(MOD.runtime_outcome(1, output(titles, ("a2",)), baseline), "caught")
        # A test file that fails to load, or holds no test, is reported as one
        # test named after the file; its title is not among the baseline's.
        file_as_test = ["a1", "a2", "test/b.test.mjs"]
        self.assertEqual(
            MOD.runtime_outcome(1, output(file_as_test, ("test/b.test.mjs",)), baseline), "unscoreable")
        self.assertEqual(MOD.runtime_outcome(0, output(file_as_test, ()), baseline), "unscoreable")
        # A timeout, a crash, a cancelled run, an exit that disagrees with the counts.
        self.assertEqual(MOD.runtime_outcome(124, "timeout", baseline), "unscoreable")
        self.assertEqual(MOD.runtime_outcome(1, "Error: cannot load", baseline), "unscoreable")
        self.assertEqual(MOD.runtime_outcome(1, output(titles, ("a2",), cancelled=1), baseline), "unscoreable")
        self.assertEqual(MOD.runtime_outcome(0, output(titles, ("a2",)), baseline), "unscoreable")
        self.assertEqual(MOD.runtime_outcome(1, output(titles, ()), baseline), "unscoreable")

    def test_suite_completed_needs_tests_that_all_pass(self):
        output = "# Subtest: a1\nok 1 - a1\n# tests 1\n# pass 1\n# fail 0\n# cancelled 0\n"
        self.assertTrue(MOD.suite_completed(0, output))
        self.assertFalse(MOD.suite_completed(1, output))
        self.assertFalse(MOD.suite_completed(0, output.replace("# pass 1", "# pass 0").replace("# fail 0", "# fail 1")))
        self.assertFalse(MOD.suite_completed(0, "# tests 0\n# pass 0\n# fail 0\n"))
        self.assertFalse(MOD.suite_completed(0, "no summary here"))

    def test_suite_command_pins_the_reporter(self):
        self.assertEqual(MOD.suite_command("node", ["--test", "test/*.test.ts"]),
                         ["node", "--test-reporter=tap", "--test", "test/*.test.ts"])

    def test_utf8_output_is_not_mojibake(self):
        code, out = MOD.run(
            [sys.executable, "-c", "import sys; sys.stdout.buffer.write(chr(0x2139).encode())"], Path("."))
        self.assertEqual(code, 0)
        self.assertIn(chr(0x2139), out)


class VerdictTests(unittest.TestCase):
    def test_null_analysis_outcome_is_incomplete_not_a_crash(self):
        token, grip, disposition = MOD.verdict_for(
            {"analysis_outcome": None, "findings": []}, "src/x.ts", 1)
        self.assertEqual((token, grip, disposition), ("", "", "analysis_incomplete"))


class PathTests(unittest.TestCase):
    def test_relative_executable_resolves_from_repo_root(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self.assertEqual(
                MOD.resolve_executable("target/debug/ripr", root),
                str((root / "target/debug/ripr").resolve()))

    def test_dot_slash_executable_resolves_from_repo_root(self):
        # Path drops the leading `./`, so it cannot tell this spelling from a bare name.
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self.assertEqual(
                MOD.resolve_executable("./ripr", root), str((root / "ripr").resolve()))

    def test_bare_and_absolute_executables_are_unchanged(self):
        root = Path("repo")
        self.assertEqual(MOD.resolve_executable("node", root), "node")
        absolute = str(Path(root).resolve() / "ripr")
        self.assertEqual(MOD.resolve_executable(absolute, root), absolute)

    def test_copy_subject_is_reusable(self):
        with tempfile.TemporaryDirectory() as tmp:
            src = Path(tmp) / "src"
            (src / "sub").mkdir(parents=True)
            (src / "a.txt").write_text("a", encoding="utf-8")
            dst = Path(tmp) / "dst"
            MOD.copy_subject(src, dst)
            MOD.copy_subject(src, dst)
            self.assertEqual((dst / "a.txt").read_text(encoding="utf-8"), "a")


if __name__ == "__main__":
    unittest.main()
