"""Executable refusal controls for the protected plan reader."""
import hashlib
import json
from pathlib import Path
import runpy
import unittest

reader = runpy.run_path(str(Path(__file__).with_name("qualification_result.py")))
verify = reader["verify"]
REPO = "EffortlessMetrics/ripr-swarm"
HEAD = "a" * 40
BASE = "b" * 40
PACKED = "Ripr Rust Small tests on GitHub Hosted / Rust tests packed workspace"
GATE = "Ripr Rust Small on GitHub Hosted / Rust gates"
EVIDENCE = "Ripr Rust Small on GitHub Hosted / PR evidence"
VERIFY = "Ripr Rust Small tests on GitHub Hosted / Rust test shards verify"


def packet(docs=False, editor=False):
    env = dict(GITHUB_RUN_ID="123", GITHUB_RUN_ATTEMPT="1", GITHUB_SHA=HEAD,
               GITHUB_REPOSITORY=REPO, GITHUB_EVENT_NAME="merge_group", PROTECTED_MAIN=BASE)
    plan = dict(version="plan-v1", repository=REPO, event_name="merge_group", run_id="123",
                run_attempt="1", scope=dict(head=HEAD, protected_main=BASE), obligations=[],
                expected_results={"rust-github": "skipped" if docs else "success",
                                  "rust-github-tests": "skipped" if docs else "success",
                                  "docs-gate": "success" if docs else "skipped",
                                  "vscode-e2e": "success" if editor else "skipped"})
    steps = {"Admit PR Candidate": {"Compile and bind the protected qualification plan",
                                    "Preserve the issued plan for Result"}}
    if not docs:
        steps["Admit PR Candidate"].add("Format admitted integration before allocation")
        steps[PACKED] = {"Required Rust tests (concurrent native partitions)"}
        steps[VERIFY] = {"Upload combined test results"}
        steps[EVIDENCE] = {"Schema producer sweep of PR evidence"}
    if editor:
        steps["vscode extension e2e / vscode"] = {"Run npm ci"}
    for key, (job, step) in reader["STEPS"].items():
        owner = reader["OWNERS"][job]
        needed = plan["expected_results"][owner] == "success" and key not in {
            "repository.base_merge", "evidence.pr_exception"}
        if needed:
            steps.setdefault(job, set()).add(step)
        plan["obligations"].append(dict(id=f"product.{key}", producer=owner,
            disposition="execute" if needed else "not_applicable",
            result_key=f"{REPO}/{HEAD}/123/1/{owner}/product.{key}"))
    jobs = [
        dict(name=job, id=i, status="completed", conclusion="success", labels=["ubuntu-latest"],
             head_sha=HEAD, run_id=123, run_attempt=1, runner_id=i + 50,
             html_url=f"https://github.com/{REPO}/actions/runs/123/job/{i}",
             steps=[dict(name=s, status="completed", conclusion="success") for s in sorted(names)])
        for i, (job, names) in enumerate(steps.items(), 1)]
    return plan, dict(total_count=len(jobs), jobs=jobs), env


def encoded(plan, env):
    raw = json.dumps(plan).encode()
    env["PLAN_SHA"] = hashlib.sha256(raw).hexdigest()
    return raw


class QualificationResultTests(unittest.TestCase):
    def test_rust_docs_and_editor(self):
        for docs in (True, False):
            for editor in (True, False):
                plan, frame, env = packet(docs, editor)
                self.assertEqual(len(plan["obligations"]), 41)
                self.assertGreater(verify(encoded(plan, env), frame, env), 5)

    def test_success_cannot_cover_missing_or_failed_execution(self):
        for job, step in (
            (GATE, "Strict workspace Clippy"),
            (EVIDENCE, "PR evidence"),
            (EVIDENCE, "Schema producer sweep of PR evidence"),
            (PACKED, "Required Rust tests (concurrent native partitions)"),
            (PACKED, "Upload partition 2 results"),
            (PACKED, "Perl adapter library tests (lang-perl)"),
            (VERIFY, "Check the shards are a complete, disjoint, green cover"),
            ("vscode extension e2e / vscode", "Run xvfb-run -a npm run test:e2e"),
            ("Ripr Docs Gate", "Doc/spec gates (full precommit table)"),
        ):
            plan, frame, env = packet(job == "Ripr Docs Gate", True)
            raw = encoded(plan, env)
            rows = next(j for j in frame["jobs"] if j["name"] == job)["steps"]
            selected = next(s for s in rows if s["name"] == step)
            for outcome in ("skipped", "neutral", "cancelled", "failure", None):
                selected["conclusion"] = outcome
                with self.assertRaisesRegex(ValueError, "unsuccessful step"):
                    verify(raw, frame, env)
            selected["conclusion"] = "success"
            rows.remove(selected)
            with self.assertRaisesRegex(ValueError, "unsuccessful step"):
                verify(raw, frame, env)
            rows.extend([selected, selected])
            with self.assertRaisesRegex(ValueError, "unsuccessful step"):
                verify(raw, frame, env)

    def test_wrong_source_attempt_runner_and_incomplete_listing(self):
        for key, wrong in (("head_sha", BASE), ("run_attempt", 2), ("run_id", 124),
                           ("labels", ["self-hosted"]), ("runner_id", 0), ("html_url", "foreign"),
                           ("conclusion", "cancelled")):
            plan, frame, env = packet()
            frame["jobs"][1][key] = wrong
            with self.assertRaises(ValueError):
                verify(encoded(plan, env), frame, env)
        plan, frame, env = packet()
        raw = encoded(plan, env)
        with self.assertRaisesRegex(ValueError, "digest"):
            verify(raw + b" ", frame, env)
        frame["jobs"].pop()
        with self.assertRaisesRegex(ValueError, "incomplete"):
            verify(raw, frame, env)
        frame["total_count"] -= 1
        with self.assertRaisesRegex(ValueError, "missing"):
            verify(raw, frame, env)

    def test_green_gates_cannot_stand_in_for_the_evidence_job(self):
        # #20606: both jobs share one producer result, so each is read by name.
        plan, frame, env = packet()
        raw = encoded(plan, env)
        frame["jobs"] = [job for job in frame["jobs"] if job["name"] != EVIDENCE]
        frame["total_count"] = len(frame["jobs"])
        with self.assertRaisesRegex(ValueError, f"missing or unsuccessful job {EVIDENCE}"):
            verify(raw, frame, env)
        gate = next(job for job in frame["jobs"] if job["name"] == GATE)
        gate["steps"].append(dict(name="PR evidence", status="completed", conclusion="success"))
        with self.assertRaisesRegex(ValueError, f"missing or unsuccessful job {EVIDENCE}"):
            verify(raw, frame, env)
        # A run without a PR subject owes no evidence, but its job still ran green.
        plan, frame, env = packet()
        for row in plan["obligations"]:
            if row["id"] == "product.evidence.pr":
                row["disposition"] = "not_applicable"
        self.assertGreater(verify(encoded(plan, env), frame, env), 5)
        for outcome in ("skipped", "failure", "cancelled"):
            plan, frame, env = packet()
            next(job for job in frame["jobs"] if job["name"] == EVIDENCE)["conclusion"] = outcome
            with self.assertRaisesRegex(ValueError, f"missing or unsuccessful job {EVIDENCE}"):
                verify(encoded(plan, env), frame, env)

    def test_rehashed_foreign_obligation_cannot_qualify(self):
        plan, frame, env = packet()
        plan["obligations"][0]["result_key"] += "/previous"
        with self.assertRaisesRegex(ValueError, "obligation key"):
            verify(encoded(plan, env), frame, env)
        del plan["obligations"][0]
        with self.assertRaisesRegex(ValueError, "obligation set"):
            verify(encoded(plan, env), frame, env)


if __name__ == "__main__":
    unittest.main()
