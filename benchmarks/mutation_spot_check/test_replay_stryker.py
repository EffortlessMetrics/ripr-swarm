"""Regression tests for the TypeScript survivor replay gate (#17470)."""

import importlib.util
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

SPEC = importlib.util.spec_from_file_location(
    "replay_stryker", Path(__file__).with_name("replay_stryker.py"))
MOD = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MOD)


def mutant(i=1, start=1, end=2):
    return {"id": str(i), "status": "Survived", "replacement": str(i),
            "location": {"start": {"line": 1, "column": start},
                         "end": {"line": 1, "column": end}}}


class ReplayTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.path = self.root / "src/a.ts"
        self.path.parent.mkdir()
        self.path.write_text("x")
        self.file = {"source": "x", "mutants": [mutant()]}
        self.files = {"src/a.ts": self.file}
        self.receipt = {"probes": []}

    def test_sampling_is_bounded_sorted_and_deduplicates_positions_in_small_samples(self):
        for n, ids in enumerate([[], ["1"], ["1", "2"], ["1", "2", "3"], ["1", "3", "4"]]):
            self.file["mutants"] = [mutant(i) for i in range(n, 0, -1)]
            self.file["mutants"].append(dict(mutant(0), status="NoCoverage"))
            self.assertEqual([m["id"] for _, m in MOD.sample(self.files)], ids)

    def test_no_survivors_needs_no_runner(self):
        self.file["mutants"][0]["status"] = "Killed"
        self.assertEqual(MOD.replay(self.root, self.files, self.receipt), "no_survivors")

    def test_exclusive_utf16_columns_preserve_crlf(self):
        src = "😊x\r\ny"
        edit = mutant(start=3, end=4)
        self.assertEqual(MOD.replace(src, edit), "😊1\r\ny")
        edit["location"]["end"] = {"line": 2, "column": 2}
        self.assertEqual(MOD.replace(src, edit), "😊1")
        for start, end in [(0, 3), (2, 3), (4, 3), (3, 5)]:
            with self.assertRaises(ValueError):
                MOD.replace(src, mutant(start=start, end=end))
        with self.assertRaises(ValueError):
            MOD.replace("1", mutant())

    def test_every_run_starts_fresh_and_a_failure_excludes_the_package(self):
        self.file["mutants"] = [mutant(1), mutant(2), mutant(3)]
        seen = []

        def run(work, _):
            marker = work / "state"
            self.assertFalse(marker.exists())
            marker.touch()
            seen.append((work / "src/a.ts").read_text())
            return (5, []) if seen[-1] == "2" else (0, [f"test in {work}"])

        self.assertEqual(MOD.replay(self.root, self.files, self.receipt, run),
                         "instrument_disagrees")
        self.assertEqual(seen, ["x", "1", "2"])
        self.assertEqual(self.receipt["probes"][-1]["failed_tests"], 5)
        self.assertEqual(self.path.read_text(), "x")

    def test_agreement_requires_the_same_passing_inventory(self):
        def passed(*_):
            return 0, ["one test"]

        self.assertEqual(MOD.replay(self.root, self.files, self.receipt, passed), "sample_agrees")
        for results in [[(1, [])], [(0, [])], [(0, ["one"]), (0, ["two"])]]:
            with self.assertRaises(ValueError):
                MOD.replay(self.root, self.files, self.receipt, lambda *_: results.pop(0))

    def test_stale_source_and_paths_outside_regular_src_files_are_rejected(self):
        (self.root / "link.ts").write_text("x")
        (self.path.parent / "link.ts").symlink_to("../link.ts")
        self.path.write_text("stale")
        for name in ["src/a.ts", "src/link.ts", "src/../link.ts", "link.ts", "/src/a.ts"]:
            with self.assertRaises(ValueError):
                MOD.replay(self.root, {name: self.file}, self.receipt, lambda *_: (0, ["one"]))
        self.assertEqual((self.root / "link.ts").read_text(), "x")

    def test_nonzero_exit_without_test_failures_is_inconclusive(self):
        report = self.root / "result.json"
        with patch.object(subprocess, "Popen") as popen:
            popen.return_value.__enter__.return_value.wait.return_value = 1
            for failed in [0, 1]:
                report.write_text(json.dumps({"success": False, "numFailedTests": failed}))
                if failed:
                    self.assertEqual(MOD.run_suite(self.root, report), (1, []))
                else:
                    with self.assertRaises(ValueError):
                        MOD.run_suite(self.root, report)

    def test_timeout_preserves_counts_without_claiming_disagreement(self):
        report, receipt = self.root / "input.json", self.root / "receipt.json"
        self.file["mutants"].append(dict(mutant(2), status="Killed"))
        report.write_text(json.dumps({"files": self.files}))
        with patch("sys.argv", ["replay", str(self.root), str(report), str(receipt)]), \
                patch.object(MOD, "replay", side_effect=subprocess.TimeoutExpired("vitest", 120)):
            self.assertEqual(MOD.main(), MOD.UNVERIFIED)
        saved = json.loads(receipt.read_text())
        self.assertEqual(saved["status"], "instrument_replay_failed")
        self.assertEqual(saved["caught_rate"], 0.5)


if __name__ == "__main__":
    unittest.main()
