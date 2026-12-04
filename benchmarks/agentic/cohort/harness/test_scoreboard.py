"""Offline tests of the real receipt loader and scoreboard CLI path."""
import contextlib
import io
import json
from pathlib import Path
import tempfile
import subprocess
import sys
import unittest

import scoreboard
import scoring


def receipt(**changes):
    row = dict(task="boundary", arm="none", model="test-model", rep=1,
               max_turns=40, ripr_version=None, rc=0, is_error=False,
               valid=True, src_unchanged=True, mutants=2, killed=2,
               survived=[], score_error=None, tokens=100, cost_usd=0.01,
               agent_wall_s=2.0, turns=3, ripr_calls=0)
    row.update(changes)
    return row


def verified_receipt(**changes):
    """Synthetic internally consistent runtime record; not a real agent trial."""
    row = receipt(task_sha256="a" * 64, final_tests_sha256="b" * 64, **changes)
    passed = dict(status="passed", phase="test", returncode=0, executed_tests=1,
                  passed_tests=1, failed_tests=0, ignored_tests=0, suites=1,
                  stdout_sha256="c" * 64, stderr_sha256="d" * 64)
    failed = dict(passed, status="test_failed", returncode=101, passed_tests=0, failed_tests=1)
    row["score"] = dict(score_protocol=scoring.PROTOCOL, quality_status="complete",
                        valid=True, src_unchanged=True, edit_scope_valid=True,
                        scope_violations=[], error=None, unresolved=[], mutants=2,
                        killed=2, survived=[], baseline=passed,
                        subject=dict(task_sha256="a" * 64, production_sha256="e" * 64,
                                     tests_sha256="b" * 64),
                        mutant_results=[dict(id=i, outcome="caught", mutation_sha256=str(i + 1) * 64,
                                             test=failed, restored=passed) for i in range(2)])
    return row


class ScoreboardTests(unittest.TestCase):
    def report(self, *files):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            paths = []
            for i, rows in enumerate(files):
                path = root / f"receipts-{i}.jsonl"
                path.write_text("".join(json.dumps(row) + "\n" for row in rows), encoding="utf-8")
                paths.append(str(path))
            out = str(root / "report")
            with contextlib.redirect_stdout(io.StringIO()):
                scoreboard.main(out, paths)
            self.markdown = (root / "report.md").read_text(encoding="utf-8")
            return json.loads((root / "report.json").read_text(encoding="utf-8"))

    def test_failed_receipts_remain_in_attempt_denominator(self):
        rows = [receipt(), receipt(rep=2, error="worker failed", valid=False)]
        row = self.report(rows)[0]
        self.assertEqual(row["runs"], 2)
        self.assertEqual(row["fix_rate"], 0.5)

    def test_missing_tokens_are_unknown_not_free(self):
        row = self.report([receipt(), receipt(rep=2, tokens=None)])[0]
        self.assertIsNone(row["tokens"])

    def test_different_tasks_cannot_claim_token_savings(self):
        rows = [receipt(), receipt(task="different", arm="check-mandatory", tokens=10)]
        row = next(r for r in self.report(rows) if r["config"] == "check-mandatory")
        self.assertIsNone(row.get("tokens_vs_none_x"))

    def test_different_replicates_cannot_claim_token_savings(self):
        rows = [receipt(), receipt(rep=2, arm="check-mandatory", tokens=10)]
        row = next(r for r in self.report(rows) if r["config"] == "check-mandatory")
        self.assertIsNone(row.get("tokens_vs_none_x"))

    def test_timeout_with_good_tests_is_not_completed_success(self):
        row = self.report([receipt(rc=-9, is_error=None, tokens=0)])[0]
        self.assertEqual(row["fix_rate"], 0.0)
        self.assertIsNone(row["tokens"])

    def test_empty_oracle_is_not_vacuous_success(self):
        row = self.report([receipt(mutants=0, killed=0)])[0]
        self.assertEqual(row["fix_rate"], 0.0)
        self.assertIsNone(row["escape_rate"])


    def test_equal_pairs_report_exact_cost_and_quality_deltas(self):
        rows = [receipt(), receipt(rep=2, tokens=300),
                receipt(arm="check-mandatory", tokens=50),
                receipt(arm="check-mandatory", rep=2, tokens=150, killed=1, survived=[1])]
        row = next(r for r in self.report(rows) if r["config"] == "check-mandatory")
        self.assertEqual(row["tokens_vs_none_x"], 0.5)
        self.assertEqual(row["fix_rate_vs_none"], -0.5)
        self.assertEqual(row["paired"]["escape_rate_vs_none"], 0.25)
        self.assertEqual(row["paired"]["observed_token_delta_mean"], -100)
        self.assertEqual(row["tokens_per_success"], 200)
        self.assertIn("Success delta", self.markdown)
        self.assertIn("-50.0%", self.markdown)

    def test_pooled_delta_hides_opposing_per_task_regressions(self):
        rows = [receipt(task="alpha", tokens=100),
                receipt(task="beta", tokens=100, killed=0, survived=[0, 1]),
                receipt(task="alpha", arm="check-mandatory", tokens=50, killed=0, survived=[0, 1]),
                receipt(task="beta", arm="check-mandatory", tokens=150)]
        row = next(r for r in self.report(rows) if r["config"] == "check-mandatory")
        # Pooled economics look neutral on both axes.
        self.assertEqual(row["paired"]["escape_rate_vs_none"], 0.0)
        self.assertEqual(row["paired"]["observed_token_delta_mean"], 0.0)
        self.assertEqual(row["tokens_vs_none_x"], 1.0)
        per_task = {t["task"]: t for t in row["paired"]["per_task"]}
        self.assertEqual(set(per_task), {"alpha", "beta"})
        # alpha regresses on quality (escape 0 -> 1) while saving tokens.
        self.assertEqual(per_task["alpha"]["escape_rate_vs_none"], 1.0)
        self.assertEqual(per_task["alpha"]["tokens_vs_none_x"], 0.5)
        self.assertEqual(per_task["alpha"]["observed_token_delta_mean"], -50)
        self.assertEqual(per_task["alpha"]["arm_runs"], 1)
        self.assertEqual(per_task["alpha"]["control_runs"], 1)
        # beta improves on quality (escape 1 -> 0) while spending more.
        self.assertEqual(per_task["beta"]["escape_rate_vs_none"], -1.0)
        self.assertEqual(per_task["beta"]["tokens_vs_none_x"], 1.5)
        self.assertEqual(per_task["beta"]["observed_token_delta_mean"], 50)
        self.assertTrue(row["paired"]["per_task_escape_direction_mixed"])
        self.assertTrue(row["paired"]["per_task_token_direction_mixed"])
        self.assertIn("Per-task paired economics", self.markdown)
        self.assertIn("alpha", self.markdown)

    def test_per_task_headline_requires_complete_pairing_for_that_task(self):
        rows = [receipt(task="alpha"), receipt(task="alpha", rep=2),
                receipt(task="beta"),
                receipt(task="alpha", arm="check-mandatory", tokens=50),
                receipt(task="beta", arm="check-mandatory", tokens=50)]
        row = next(r for r in self.report(rows) if r["config"] == "check-mandatory")
        per_task = {t["task"]: t for t in row["paired"]["per_task"]}
        # alpha has an unmatched control rep: no per-task headline ratio.
        self.assertFalse(per_task["alpha"]["complete_pairing"])
        self.assertEqual(per_task["alpha"]["pairs"], 1)
        self.assertEqual(per_task["alpha"]["unmatched_control_runs"], [["alpha", 2]])
        self.assertIsNone(per_task["alpha"]["tokens_vs_none_x"])
        self.assertIsNone(per_task["alpha"]["fix_rate_vs_none"])
        self.assertEqual(per_task["alpha"]["comparison_status"], "partial_pairing")
        # beta is completely paired, so its headline survives pooled partiality.
        self.assertTrue(per_task["beta"]["complete_pairing"])
        self.assertEqual(per_task["beta"]["tokens_vs_none_x"], 0.5)
        self.assertIsNone(row["tokens_vs_none_x"])

    def test_per_task_unknown_tokens_stay_unknown_not_zero(self):
        rows = [receipt(task="alpha"), receipt(task="alpha", arm="check-mandatory", tokens=None)]
        row = next(r for r in self.report(rows) if r["config"] == "check-mandatory")
        task = row["paired"]["per_task"][0]
        self.assertEqual(task["tokens_measured_pairs"], 0)
        self.assertIsNone(task["observed_token_delta_mean"])
        self.assertIsNone(task["tokens_vs_none_x"])
        self.assertEqual(task["comparison_status"], "missing_usage")
        # The failed/unmeasured attempt still counts in the task denominator.
        self.assertEqual(task["arm_runs"], 1)
        self.assertEqual(task["pairs"], 1)

    def test_partial_usage_does_not_claim_mixed_token_directions(self):
        rows = [receipt(task="alpha"), receipt(task="alpha", rep=2),
                receipt(task="beta"),
                receipt(task="alpha", arm="check-mandatory", tokens=50),
                receipt(task="alpha", arm="check-mandatory", rep=2, tokens=None),
                receipt(task="beta", arm="check-mandatory", tokens=150)]
        paired = next(r for r in self.report(rows) if r["config"] == "check-mandatory")["paired"]
        self.assertIsNone(paired["per_task_token_direction_mixed"])
        self.assertEqual(paired["per_task_token_direction_unknown_tasks"], ["alpha"])
        self.assertIn("-50 [1/2]", self.markdown)
        self.assertIn("Success delta (reported)", self.markdown)
        self.assertIn("Escape delta (reported)", self.markdown)
        self.assertIn("Verified escape delta", self.markdown)
        self.assertIn("unknown", self.markdown)

    def test_partial_pairing_does_not_claim_mixed_token_directions(self):
        rows = [receipt(task="alpha"), receipt(task="alpha", rep=2),
                receipt(task="beta"),
                receipt(task="alpha", arm="check-mandatory", tokens=50),
                receipt(task="beta", arm="check-mandatory", tokens=150)]
        paired = next(r for r in self.report(rows) if r["config"] == "check-mandatory")["paired"]
        self.assertIsNone(paired["per_task_token_direction_mixed"])
        self.assertEqual(paired["per_task_token_direction_unknown_tasks"], ["alpha"])

    def test_zero_control_total_does_not_hide_a_known_token_direction(self):
        rows = [receipt(task="alpha"), receipt(task="beta", tokens=0),
                receipt(task="alpha", arm="check-mandatory", tokens=50),
                receipt(task="beta", arm="check-mandatory", tokens=50)]
        paired = next(r for r in self.report(rows) if r["config"] == "check-mandatory")["paired"]
        self.assertTrue(paired["per_task_token_direction_mixed"])
        self.assertIn("per_task_token_direction_unknown_tasks", paired)
        self.assertEqual(paired["per_task_token_direction_unknown_tasks"], [])
        beta = next(t for t in paired["per_task"] if t["task"] == "beta")
        self.assertIsNone(beta["tokens_vs_none_x"])
        self.assertEqual(beta["token_delta_mean"], 50)

    def test_known_opposition_remains_visible_with_an_unknown_task(self):
        rows = [receipt(task=task) for task in ("alpha", "beta", "gamma")]
        rows += [receipt(task=task, arm="check-mandatory", tokens=tokens)
                 for task, tokens in (("alpha", 50), ("beta", 150), ("gamma", None))]
        paired = next(r for r in self.report(rows) if r["config"] == "check-mandatory")["paired"]
        self.assertTrue(paired["per_task_token_direction_mixed"])
        self.assertIn("per_task_token_direction_unknown_tasks", paired)
        self.assertEqual(paired["per_task_token_direction_unknown_tasks"], ["gamma"])

    def test_task_summary_retains_unpaired_failed_spend_and_control_only_tasks(self):
        rows = [receipt(task="alpha"), receipt(task="control_only"),
                receipt(task="alpha", arm="check-mandatory", tokens=50),
                receipt(task="alpha", arm="check-mandatory", rep=2, tokens=300, error="failed")]
        report = self.report(rows)
        arm = next(r for r in report if r["config"] == "check-mandatory")
        self.assertIn("per_task", arm)
        tasks = {t["task"]: t for t in arm["per_task"]}
        self.assertEqual(tasks["alpha"]["runs"], 2)
        self.assertEqual(tasks["alpha"]["metrics"]["tokens"]["observed_total"], 350)
        self.assertEqual(tasks["alpha"]["metrics"]["tokens"]["missing_runs"], 0)
        self.assertEqual(tasks["alpha"]["tokens_per_success"], 350)
        self.assertIsNone(tasks["alpha"]["tokens_per_verified_success"])
        self.assertEqual(tasks["control_only"]["runs"], 0)
        self.assertEqual(tasks["control_only"]["paired"]["unmatched_control_runs"],
                         [["control_only", 1]])
        self.assertIsNone(tasks["control_only"]["fix_rate"])
        control = next(r for r in report if r["config"] == "none")
        self.assertEqual({t["task"] for t in control["per_task"]}, {"alpha", "control_only"})
        self.assertEqual(sum(t["runs"] for t in arm["per_task"]), arm["runs"])
        self.assertEqual(sum(t["metrics"]["tokens"]["observed_total"] or 0 for t in arm["per_task"]),
                         arm["metrics"]["tokens"]["observed_total"])
        self.assertIn("350 [2/2]", self.markdown)

    def test_task_summary_unknown_spend_does_not_become_zero(self):
        rows = [receipt(task="alpha", arm="check-mandatory", tokens=None, cost_usd=None)]
        row = self.report(rows)[0]
        self.assertIn("per_task", row)
        task = row["per_task"][0]
        self.assertEqual(task["metrics"]["tokens"]["missing_runs"], 1)
        self.assertIsNone(task["metrics"]["tokens"]["observed_total"])
        self.assertIsNone(task["tokens_per_verified_success"])
        self.assertIsNone(task["cost_usd_per_verified_success"])

    def test_task_subject_mismatch_keeps_both_attempts_without_pairing(self):
        rows = [receipt(task_sha256="a" * 64),
                receipt(arm="check-mandatory", task_sha256="b" * 64, tokens=50)]
        row = next(r for r in self.report(rows) if r["config"] == "check-mandatory")
        self.assertIn("per_task", row)
        task = row["per_task"][0]
        self.assertEqual(task["runs"], 1)
        self.assertEqual(task["metrics"]["tokens"]["observed_total"], 50)
        self.assertEqual(task["paired"]["pairs"], 0)
        self.assertEqual(task["paired"]["subject_mismatches"], [["boundary", 1]])
        self.assertIsNone(task["paired"]["tokens_vs_none_x"])
        self.assertIsNone(row["paired"]["per_task_token_direction_mixed"])


    def test_task_verified_success_cost_uses_all_attempts(self):
        complete = verified_receipt(arm="check-mandatory")
        self.assertTrue(scoring.quality_verified(complete))
        failed = receipt(arm="check-mandatory", rep=2, tokens=300, cost_usd=0.03,
                         error="failed", valid=False)
        row = self.report([complete, failed])[0]
        self.assertIn("per_task", row)
        task = row["per_task"][0]
        self.assertEqual(task["verified_quality_runs"], 1)
        self.assertEqual(task["verified_successful_runs"], 1)
        self.assertEqual(task["runs"], 2)
        self.assertEqual(task["tokens_per_verified_success"], 400)
        self.assertEqual(task["cost_usd_per_verified_success"], 0.04)
        failed["tokens"] = None
        failed["cost_usd"] = None
        task = self.report([complete, failed])[0]["per_task"][0]
        self.assertEqual(task["metrics"]["tokens"]["observed_total"], 100)
        self.assertEqual(task["metrics"]["tokens"]["missing_runs"], 1)
        self.assertIsNone(task["tokens_per_verified_success"])
        self.assertIsNone(task["cost_usd_per_verified_success"])

    def test_task_summaries_do_not_borrow_across_cohort_model_or_cap(self):
        rows = [receipt(cohort_id="a"),
                receipt(cohort_id="a", arm="check-mandatory", tokens=50),
                receipt(cohort_id="b", arm="check-mandatory", tokens=25),
                receipt(cohort_id="a", model="other", arm="check-mandatory", tokens=25),
                receipt(cohort_id="a", max_turns=20, arm="check-mandatory", tokens=25)]
        report = self.report(rows)
        arms = [row for row in report if row["config"] == "check-mandatory"]
        self.assertEqual(len(arms), 4)
        for row in arms:
            self.assertIn("per_task", row)
            task = row["per_task"][0]
            if (row["cohort"], row["model"], row["max_turns"]) == ("a", "test-model", 40):
                self.assertEqual(task["paired"]["tokens_vs_none_x"], 0.5)
            else:
                self.assertEqual(task["paired"]["control_runs"], 0)
                self.assertIsNone(task["paired"]["tokens_vs_none_x"])

    def test_task_token_ratio_uses_pooled_sums_not_mean_of_ratios(self):
        rows = [receipt(tokens=1), receipt(rep=2, tokens=100),
                receipt(arm="check-mandatory", tokens=100),
                receipt(arm="check-mandatory", rep=2, tokens=100)]
        row = next(r for r in self.report(rows) if r["config"] == "check-mandatory")
        task_ratio = row["per_task"][0]["paired"]["tokens_vs_none_x"]
        self.assertEqual(task_ratio, 200 / 101)
        self.assertEqual(task_ratio, row["tokens_vs_none_x"])
        self.assertNotEqual(task_ratio, (100 / 1 + 100 / 100) / 2)

    def test_task_markdown_reports_axis_specific_group_directions_and_values(self):
        rows = [receipt(task="alpha"), receipt(task="beta", killed=0, survived=[0, 1]),
                receipt(task="alpha", arm="check-mandatory", killed=0, survived=[0, 1]),
                receipt(task="beta", arm="check-mandatory")]
        self.report(rows)
        self.assertIn("| alpha | 1 (1/1) | 0 [1/1] | 100/100 | 1 | -100.0% | +100.0% | not measured | 0 | quality_not_verified |", self.markdown)
        self.assertIn("/ check-mandatory | no | yes | none | none |", self.markdown)
        self.assertNotIn("Mixed directions |", self.markdown)
        self.assertNotIn("True |", self.markdown)

    def test_failure_spend_is_in_cost_per_success(self):
        row = self.report([receipt(), receipt(rep=2, error="failed", tokens=300, cost_usd=0.03)])[0]
        self.assertEqual(row["tokens_per_success"], 400)
        self.assertAlmostEqual(row["cost_usd_per_success"], 0.04)
        self.assertEqual(row["harness_error_runs"], 1)
        self.assertEqual(row["escape_measured_runs"], 1)

    def test_no_success_has_no_cost_per_success(self):
        row = self.report([receipt(killed=1, survived=[0])])[0]
        self.assertIsNone(row["tokens_per_success"])

    def test_unknown_cost_suppresses_total_mean_and_per_success(self):
        row = self.report([receipt(), receipt(rep=2, cost_usd=None, tokens=None)])[0]
        self.assertIsNone(row["cost_usd"])
        self.assertIsNone(row["tokens_per_success"])
        self.assertEqual(row["metrics"]["tokens"]["measured_runs"], 1)
        self.assertEqual(row["metrics"]["tokens"]["observed_total"], 100)
        self.assertIn("not measured", self.markdown)

    def test_invalid_numeric_measurements_remain_unknown(self):
        for value in (None, True, -1, "100", float("nan"), float("inf")):
            with self.subTest(value=value):
                row = self.report([receipt(tokens=value, cost_usd=value)])[0]
                self.assertIsNone(row["tokens"])
                self.assertIsNone(row["cost_usd"])

    def test_measured_zero_is_distinct_from_unknown(self):
        row = self.report([receipt(tokens=0, cost_usd=0)])[0]
        self.assertEqual(row["tokens"], 0)
        self.assertEqual(row["metrics"]["tokens"]["measured_runs"], 1)
        self.assertEqual(row["cost_usd"], 0)

    def test_zero_control_does_not_become_one(self):
        row = next(r for r in self.report([receipt(tokens=0), receipt(arm="check-mandatory")])
                   if r["config"] == "check-mandatory")
        self.assertIsNone(row["tokens_vs_none_x"])

    def test_legacy_files_cannot_borrow_each_others_controls(self):
        rows = self.report([receipt()], [receipt(arm="check-mandatory", tokens=1)])
        row = next(r for r in rows if r["config"] == "check-mandatory")
        self.assertIsNone(row["tokens_vs_none_x"])
        self.assertEqual(row["paired"]["pairs"], 0)

    def test_explicit_cohort_can_pair_across_files(self):
        rows = self.report([receipt(cohort_id="fixed")],
                           [receipt(cohort_id="fixed", arm="check-mandatory", tokens=50)])
        row = next(r for r in rows if r["config"] == "check-mandatory")
        self.assertEqual(row["tokens_vs_none_x"], 0.5)
        self.assertFalse(row["paired"]["task_protocol_identity_matched"])

    def test_task_and_protocol_drift_cannot_be_paired(self):
        for key in ("task_sha256", "protocol_sha256"):
            with self.subTest(key=key):
                rows = [receipt(**{key: "a" * 64}),
                        receipt(arm="check-mandatory", **{key: "b" * 64})]
                row = next(r for r in self.report(rows) if r["config"] == "check-mandatory")
                self.assertEqual(row["paired"]["subject_mismatches"], [["boundary", 1]])
                self.assertIsNone(row["tokens_vs_none_x"])

    def test_unmatched_attempts_remain_visible(self):
        rows = [receipt(), receipt(rep=2), receipt(arm="check-mandatory", tokens=50)]
        row = next(r for r in self.report(rows) if r["config"] == "check-mandatory")
        self.assertEqual(row["paired"]["pairs"], 1)
        self.assertEqual(row["paired"]["unmatched_control_runs"], [["boundary", 2]])
        self.assertIsNone(row["tokens_vs_none_x"])
        self.assertEqual(row["paired"]["observed_token_delta_mean"], -50)

    def test_incomplete_paired_usage_cannot_report_a_ratio(self):
        rows = [receipt(), receipt(arm="check-mandatory", tokens=None)]
        row = next(r for r in self.report(rows) if r["config"] == "check-mandatory")
        self.assertEqual(row["paired"]["pairs"], 1)
        self.assertEqual(row["paired"]["tokens_measured_pairs"], 0)
        self.assertIsNone(row["tokens_vs_none_x"])

    def test_duplicate_attempt_is_actionable_not_extra_evidence(self):
        with self.assertRaisesRegex(ValueError, r"receipts-0.jsonl:2: duplicate attempt"):
            self.report([receipt(), receipt()])

    def test_versions_are_not_silently_pooled(self):
        with self.assertRaisesRegex(ValueError, "mixed ripr versions"):
            self.report([receipt(ripr_version="ripr 1.0 (aaaa)"),
                         receipt(rep=2, ripr_version="ripr 1.0 (bbbb)")])

    def test_unknown_failure_budget_is_not_defaulted_to_40(self):
        row = receipt(error="old failure", tokens=None)
        del row["max_turns"]
        report = self.report([row])[0]
        self.assertIsNone(report["max_turns"])
        self.assertEqual(report["runs"], 1)

    def test_legacy_arm_names_normalize(self):
        rows = [receipt(arm="A0-none"), receipt(arm="A1-diagnostics", tokens=50)]
        row = next(r for r in self.report(rows) if r["config"] == "check-mandatory")
        self.assertEqual(row["tokens_vs_none_x"], 0.5)

    def test_partial_or_illegal_oracle_evidence_cannot_count_as_success(self):
        for changes in (dict(src_unchanged=False), dict(survived=[0]),
                        dict(mutants=2, killed=1, survived=[]), dict(killed=3),
                        dict(score_error="compile failure"), dict(valid=False)):
            with self.subTest(changes=changes):
                row = self.report([receipt(**changes)])[0]
                self.assertEqual(row["successful_runs"], 0)
                self.assertIsNone(row["escape_rate"])

    def test_input_order_does_not_change_explicit_cohort_metrics(self):
        rows = [receipt(cohort_id="fixed"), receipt(cohort_id="fixed", rep=2, tokens=200),
                receipt(cohort_id="fixed", arm="check-mandatory", tokens=50),
                receipt(cohort_id="fixed", arm="check-mandatory", rep=2, tokens=100)]
        self.assertEqual(self.report(rows), self.report(list(reversed(rows))))

    def test_empty_experiment_is_not_a_result(self):
        with self.assertRaisesRegex(ValueError, "no receipts"):
            self.report([])

    def test_malformed_receipt_has_file_and_line_diagnostic(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "bad.jsonl"
            path.write_text('{"task":', encoding="utf-8")
            proc = subprocess.run([sys.executable, scoreboard.__file__, str(path.parent / "report"), str(path)],
                                  capture_output=True, text=True, check=False)
            self.assertEqual(proc.returncode, 2)
            self.assertIn("bad.jsonl:1:", proc.stderr)
            self.assertFalse((path.parent / "report.json").exists())


if __name__ == "__main__":
    unittest.main()
