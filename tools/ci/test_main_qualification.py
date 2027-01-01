"""Run the real read-only observer against complete native API fixtures."""

import copy
import importlib.util
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import patch


ROOT = Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location("main_qualification", ROOT / "tools/ci/main-qualification.py")
OBSERVER = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(OBSERVER)
SHA = "a" * 40
OTHER = "b" * 40
REPO = "EffortlessMetrics/ripr-swarm"
RUN = 123
ATTEMPT = 1
RESULT = "Ripr Rust Small Result"
EVIDENCE = "Ripr Rust Small on GitHub Hosted / PR evidence"
PERL = "Ripr Rust Small on GitHub Hosted / Perl library tests"
PERL_STEP = "Perl adapter library tests (lang-perl)"
PREFIX = "Ripr Rust Small tests on GitHub Hosted"
RUNS = f"actions/runs?event=merge_group&head_sha={SHA}&per_page=100&page=1"
JOBS = f"actions/runs/{RUN}/attempts/{ATTEMPT}/jobs?per_page=100&page=1"
CHECKS = f"commits/{SHA}/check-runs?check_name=Ripr%20Rust%20Small%20Result&filter=all&per_page=100&page=1"
RUN_PATH = f"actions/runs/{RUN}"
MAIN = "git/ref/heads/main"


def fixture(docs=False, extension=False, legacy=False, failure_stops=False, admission_policy=None, refusal_hygiene=None,
            inline_evidence=False, perl="job"):
    # `perl` names the producer of the Perl library tests: their own job, or the
    # earlier generations' evidence job (#20418) or test shard 1.
    if inline_evidence:
        perl = "shard"
    branch = f"gh-readonly-queue/main/pr-7-{OTHER}"
    run = dict(id=RUN, run_attempt=ATTEMPT, run_number=99, check_suite_id=456,
               workflow_id=279777287, path=".github/workflows/routed-rust.yml",
               event="merge_group", head_sha=SHA, head_branch=branch,
               display_title=f"Merge queue {SHA}", status="completed", conclusion="success",
               repository=dict(id=1243918801, full_name=REPO),
               head_repository=dict(id=1243918801, full_name=REPO),
               referenced_workflows=[dict(path=f"{REPO}/.github/workflows/{name}@{SHA}",
                                          sha=SHA, ref=f"refs/heads/{branch}") for name in
                                     ("rust-gates.yml", "rust-test-shards.yml", "vscode-e2e.yml")])
    outcomes = {
        "Detect Docs-Only Surface": "success", "Admit PR Candidate": "success",
        "vscode surface": "success", RESULT: "success",
        "Ripr Docs Gate": "success" if docs else "skipped",
    }
    if failure_stops:
        outcomes.update({"Stop the merge group after a hosted gate failure": "skipped",
                         "Stop the merge group after a hosted test failure": "skipped"})
    if admission_policy:
        outcomes["Repository policy preflight for the admitted head"] = admission_policy
    if refusal_hygiene:
        outcomes["Remove merge-ready after an admission refusal"] = refusal_hygiene
    if legacy:
        outcomes.update({"Route Ripr Rust Small": "success", "Ripr Rust Small on CX43": "skipped",
                         "Ripr Rust Small on CPX42": "skipped", "Ripr Rust Small on CX53": "skipped"})
    outcomes["vscode extension e2e / vscode" if extension else "vscode extension e2e"] = "success" if extension else "skipped"
    if docs:
        outcomes.update({"Ripr Rust Small on GitHub Hosted": "skipped", PREFIX: "skipped"})
    else:
        outcomes.update({"Ripr Rust Small on GitHub Hosted / Rust gates": "success",
                         f"{PREFIX} / Rust tests shard 1 of 2": "success",
                         f"{PREFIX} / Rust tests shard 2 of 2": "success",
                         f"{PREFIX} / Rust test shards verify": "success"})
        if not (legacy or inline_evidence):
            outcomes[EVIDENCE] = "success"
        if not legacy and perl == "job":
            outcomes[PERL] = "success"
    jobs = []
    for job_id, (name, conclusion) in enumerate(outcomes.items(), start=1000):
        steps = []
        if name == RESULT:
            steps = [dict(name=step, status="completed", conclusion="success") for step in (
                "Check out trusted admission bundle for the review recheck",
                "Recheck source review disposition for the admitted head",
                "Recheck initially admitted eligibility",
                "Require the extension e2e result for the admitted head",
                "Summarize routed result",
            )]
        elif inline_evidence and name == OBSERVER.GATES:
            steps = [dict(name="PR evidence", status="completed", conclusion="success")]
        elif (perl, name) in (("job", PERL), ("evidence", EVIDENCE),
                              ("shard", f"{PREFIX} / Rust tests shard 1 of 2")):
            steps = [dict(name=PERL_STEP, status="completed", conclusion="success")]
        elif perl == "shard" and name == f"{PREFIX} / Rust tests shard 2 of 2":
            # The matrix twin of the shard 1 step: present and skipped (#22390's
            # run 52980501946 is a real instance).
            steps = [dict(name=PERL_STEP, status="completed", conclusion="skipped")]
        jobs.append(dict(id=job_id, name=name, run_id=RUN, run_attempt=ATTEMPT,
                         head_sha=SHA, head_branch=branch, status="completed", conclusion=conclusion,
                         check_run_url=f"https://api.github.com/repos/{REPO}/check-runs/{job_id}",
                         html_url=f"https://github.com/{REPO}/actions/runs/{RUN}/job/{job_id}", steps=steps))
    result = next(job for job in jobs if job["name"] == RESULT)
    check = dict(id=result["id"], name=RESULT, head_sha=SHA, status="completed", conclusion="success",
                 check_suite=dict(id=456), app=dict(id=15368, slug="github-actions"), details_url=result["html_url"])
    return {MAIN: dict(ref="refs/heads/main", object=dict(type="commit", sha=SHA)),
            RUNS: dict(total_count=1, workflow_runs=[run]), RUN_PATH: copy.deepcopy(run),
            JOBS: dict(total_count=len(jobs), jobs=jobs), CHECKS: dict(total_count=1, check_runs=[check])}


def packed_fixture(perl="job"):
    facts = fixture(perl=perl)
    inventory = facts[JOBS]
    rows = inventory["jobs"]
    first = next(row for row in rows if row["name"] == f"{PREFIX} / Rust tests shard 1 of 2")
    second = next(row for row in rows if row["name"] == f"{PREFIX} / Rust tests shard 2 of 2")
    rows.remove(second)
    inventory["total_count"] -= 1
    first["name"] = f"{PREFIX} / Rust tests packed workspace"
    first["steps"] = [dict(name=name, status="completed", conclusion="success") for name in (
        "Build the test binaries one memory-heavy crate at a time",
        "Check covered-by with the prepared workspace binary",
        "Upload the xtask binary",
        "Check native queue group before required tests",
        "Prepare packed partition receipts",
        "Required Rust tests (concurrent native partitions)",
        "Upload partition 1 results",
        "Upload partition 2 results",
        "Strict Rust-only ripr library Clippy",
    )]
    verifier = next(row for row in rows if row["name"] == f"{PREFIX} / Rust test shards verify")
    verifier["steps"] = [dict(name=name, status="completed", conclusion="success") for name in (
        "Validate partition upload IDs", "Check the shards are a complete, disjoint, green cover",
        "Upload combined test results", "Publish verified test receipt")]
    return facts


class NativeAPI:
    def __init__(self, facts):
        self.facts = copy.deepcopy(facts)
        self.calls = []
        self.after = {}

    def get(self, path):
        self.calls.append(path)
        if path in self.after and self.calls.count(path) > 1:
            return copy.deepcopy(self.after[path])
        if path not in self.facts:
            raise OBSERVER.Unknown("fixture_read_unavailable")
        value = self.facts[path]
        if isinstance(value, Exception):
            raise value
        return copy.deepcopy(value)


def job(facts, name):
    return next(row for row in facts[JOBS]["jobs"] if row["name"] == name)


def all_runs(facts):
    return [facts[RUN_PATH], *facts[RUNS]["workflow_runs"]]


def workflow_step(name):
    source = (ROOT / ".github/workflows/main-health-sentinel.yml").read_text()
    selected = source.split(f"      - name: {name}\n", 1)[1].split("\n      - name:", 1)[0]
    script = selected.split("        run: |\n", 1)[1]
    return "\n".join(line[10:] if line.startswith("          ") else line for line in script.splitlines()).replace(
        "${{ github.server_url }}", "https://github.com").replace("${{ github.run_id }}", "99999")


FAKE_GH = r'''#!/usr/bin/env python3
import json, os, pathlib, sys
root = pathlib.Path(os.environ["OBSERVER_FIXTURE"])
args = sys.argv[1:]
route = next((a for a in args if a.startswith("repos/") or a == "search/issues"), "")
calls = root / "calls.jsonl"
previous = [json.loads(line) for line in calls.read_text().splitlines()] if calls.exists() else []
is_read = "GET" in args or not any(arg in args for arg in ("-f", "-X", "--method"))
entry = {"route": route, "write": not is_read}
with calls.open("a") as output: output.write(json.dumps(entry) + "\n")
mode = os.environ.get("OBSERVER_MODE", "")
if route == "search/issues":
    if mode == "search_unavailable":
        print("gh: Server Error (HTTP 502)", file=sys.stderr)
        raise SystemExit(1)
    print("" if mode == "no_tracker" else "7")
    raise SystemExit(0)
if "/issues" in route:
    print("{}" if not is_read else "")
    raise SystemExit(0)
suffix = route.split("repos/EffortlessMetrics/ripr-swarm/", 1)[-1]
facts = json.loads((root / "facts.json").read_text())
value = facts.get(suffix)
if value is None: raise SystemExit(1)
if suffix == "git/ref/heads/main":
    seen_main = sum(row["route"].endswith(suffix) for row in previous)
    if mode == "main_moved" or (mode == "main_during_recheck" and seen_main >= 1):
        value["object"]["sha"] = "b" * 40
if suffix.startswith("actions/runs?event=merge_group"):
    if mode == "competing_run" or (mode == "after_comment" and any(row["write"] for row in previous)):
        duplicate = dict(value["workflow_runs"][0]); duplicate["id"] += 1
        value["workflow_runs"].append(duplicate); value["total_count"] += 1
    if mode == "new_attempt": value["workflow_runs"][0]["run_attempt"] = 2
print(json.dumps(value))
'''


class MainQualificationTests(unittest.TestCase):
    def observe(self, facts=None, api=None):
        api = api or NativeAPI(facts if facts is not None else fixture())
        return OBSERVER.observe(REPO, SHA, api)

    def unknown(self, facts=None, api=None):
        observation = self.observe(facts, api)
        self.assertEqual("unknown", observation["verdict"], observation)
        return observation

    def test_hosted_and_docs_native_results_without_new_proof(self):
        for docs in (False, True):
            for extension in (False, True):
                with self.subTest(docs=docs, extension=extension):
                    api = NativeAPI(fixture(docs, extension))
                    result = self.observe(api=api)
                    self.assertEqual("green", result["verdict"], result)
                    self.assertEqual((RUN, ATTEMPT, SHA), (result["run_id"], result["run_attempt"], result["sha"]))
                    self.assertEqual([MAIN, RUNS, RUN_PATH, JOBS, CHECKS, RUN_PATH, RUNS, MAIN], api.calls)

    def test_green_failure_stops_must_be_the_complete_skipped_pair(self):
        for docs in (False, True):
            facts = fixture(docs=docs, failure_stops=True)
            self.assertEqual(self.observe(facts)["verdict"], "green")
        for name in ("Stop the merge group after a hosted gate failure",
                     "Stop the merge group after a hosted test failure"):
            for conclusion in ("success", "failure", "cancelled"):
                with self.subTest(name=name, conclusion=conclusion):
                    facts = fixture(failure_stops=True)
                    job(facts, name)["conclusion"] = conclusion
                    self.unknown(facts)
            facts = fixture(failure_stops=True)
            jobs = facts[JOBS]
            jobs["jobs"].remove(job(facts, name))
            jobs["total_count"] -= 1
            self.unknown(facts)

    def test_superseded_sweep_is_optional_housekeeping_not_proof(self):
        sweep = "Cancel superseded merge-group runs"
        for conclusion in ("success", "failure", "skipped"):
            with self.subTest(conclusion=conclusion):
                facts = fixture(failure_stops=True)
                facts[JOBS]["jobs"].append(dict(job(facts, RESULT), id=990, name=sweep, conclusion=conclusion,
                                                html_url=f"https://github.com/{REPO}/actions/runs/{RUN}/job/990",
                                                check_run_url=f"https://api.github.com/repos/{REPO}/check-runs/990"))
                facts[JOBS]["total_count"] += 1
                self.assertEqual("green", self.observe(facts)["verdict"])
        for status, conclusion in (("in_progress", None), ("completed", "cancelled")):
            with self.subTest(status=status, conclusion=conclusion):
                facts = fixture(failure_stops=True)
                facts[JOBS]["jobs"].append(dict(job(facts, RESULT), id=990, name=sweep, status=status,
                                                conclusion=conclusion,
                                                html_url=f"https://github.com/{REPO}/actions/runs/{RUN}/job/990",
                                                check_run_url=f"https://api.github.com/repos/{REPO}/check-runs/990"))
                facts[JOBS]["total_count"] += 1
                self.unknown(facts)
        # The housekeeping job never makes a failed producer or an extra job acceptable.
        facts = fixture(failure_stops=True)
        job(facts, f"{PREFIX} / Rust tests shard 2 of 2")["conclusion"] = "failure"
        facts[JOBS]["jobs"].append(dict(job(facts, RESULT), id=990, name=sweep,
                                        html_url=f"https://github.com/{REPO}/actions/runs/{RUN}/job/990",
                                        check_run_url=f"https://api.github.com/repos/{REPO}/check-runs/990"))
        facts[JOBS]["total_count"] += 1
        self.unknown(facts)
        facts = fixture(legacy=True)
        facts[JOBS]["jobs"].append(dict(job(facts, RESULT), id=990, name=sweep,
                                        html_url=f"https://github.com/{REPO}/actions/runs/{RUN}/job/990",
                                        check_run_url=f"https://api.github.com/repos/{REPO}/check-runs/990"))
        facts[JOBS]["total_count"] += 1
        self.unknown(facts)

    def test_admission_policy_row_is_skipped_housekeeping_never_proof(self):
        for docs in (False, True):
            with self.subTest(docs=docs):
                self.assertEqual(self.observe(fixture(docs=docs, failure_stops=True, admission_policy="skipped"))["verdict"], "green")
        for conclusion in ("success", "failure", "cancelled"):
            with self.subTest(conclusion=conclusion):
                self.unknown(fixture(failure_stops=True, admission_policy=conclusion))
        self.unknown(fixture(legacy=True, admission_policy="skipped"))

    def test_refusal_hygiene_row_is_skipped_housekeeping_never_proof(self):
        for docs in (False, True):
            with self.subTest(docs=docs):
                self.assertEqual(self.observe(fixture(docs=docs, failure_stops=True, refusal_hygiene="skipped"))["verdict"], "green")
        for conclusion in ("success", "failure", "cancelled"):
            with self.subTest(conclusion=conclusion):
                self.unknown(fixture(failure_stops=True, refusal_hygiene=conclusion))
        self.unknown(fixture(legacy=True, refusal_hygiene="skipped"))

    def test_evidence_job_is_required_unless_the_gates_ran_it_inline(self):
        # #20606: the evidence left the gates job. A run without the job is the
        # earlier generation only if its gates job shows the green step.
        self.assertEqual("green", self.observe(fixture(failure_stops=True))["verdict"])
        self.assertEqual("green", self.observe(fixture(failure_stops=True, inline_evidence=True))["verdict"])
        for conclusion in ("skipped", "failure", "cancelled", None):
            with self.subTest(conclusion=conclusion):
                facts = fixture(failure_stops=True)
                job(facts, EVIDENCE)["conclusion"] = conclusion
                self.unknown(facts)
                facts = fixture(failure_stops=True, inline_evidence=True)
                job(facts, OBSERVER.GATES)["steps"][0]["conclusion"] = conclusion
                self.unknown(facts)
        facts = fixture(failure_stops=True)
        facts[JOBS]["jobs"].remove(job(facts, EVIDENCE))
        facts[JOBS]["total_count"] -= 1
        self.unknown(facts)
        facts = fixture(failure_stops=True)
        job(facts, OBSERVER.GATES)["steps"] = [dict(name="PR evidence", status="completed", conclusion="success")]
        self.unknown(facts)

    def test_perl_job_is_required_unless_an_earlier_producer_ran_the_tests(self):
        # #20606: the Perl library tests left the evidence job. A run without
        # their job is an earlier generation only if the evidence job or test
        # shard 1 shows the green step.
        for perl in ("job", "evidence", "shard"):
            with self.subTest(perl=perl):
                self.assertEqual("green", self.observe(fixture(failure_stops=True, perl=perl))["verdict"])
        for conclusion in ("skipped", "failure", "cancelled", None):
            with self.subTest(conclusion=conclusion):
                facts = fixture(failure_stops=True)
                job(facts, PERL)["conclusion"] = conclusion
                self.unknown(facts)
                for perl, producer in (("evidence", EVIDENCE), ("shard", f"{PREFIX} / Rust tests shard 1 of 2")):
                    facts = fixture(failure_stops=True, perl=perl)
                    job(facts, producer)["steps"][0]["conclusion"] = conclusion
                    self.unknown(facts)
        # Neither the job nor an earlier step.
        facts = fixture(failure_stops=True)
        facts[JOBS]["jobs"].remove(job(facts, PERL))
        facts[JOBS]["total_count"] -= 1
        self.unknown(facts)
        self.assertEqual("missing_or_failed_perl_library_tests", self.observe(facts)["reason"])
        # Both the job and an earlier step, and two earlier steps.
        for producer in (EVIDENCE, f"{PREFIX} / Rust tests shard 1 of 2"):
            facts = fixture(failure_stops=True)
            job(facts, producer)["steps"] = [dict(name=PERL_STEP, status="completed", conclusion="success")]
            self.assertEqual("mixed_perl_generation", self.observe(facts)["reason"])
        facts = fixture(failure_stops=True, perl="evidence")
        job(facts, f"{PREFIX} / Rust tests shard 1 of 2")["steps"] = copy.deepcopy(job(facts, EVIDENCE)["steps"])
        self.unknown(facts)
        # The shard generation binds the exact owner: shard 1 ran the step and
        # shard 2 skipped its copy or had none. Swapped, lone-twin, repeated,
        # twice-run and evidence-mixed shapes are not that generation.
        first, second = (f"{PREFIX} / Rust tests shard {i} of 2" for i in (1, 2))
        ran = dict(name=PERL_STEP, status="completed", conclusion="success")
        unused = dict(ran, conclusion="skipped")
        facts = fixture(failure_stops=True, perl="shard")
        self.assertEqual([unused], job(facts, second)["steps"])
        job(facts, second)["steps"] = []
        self.assertEqual("green", self.observe(facts)["verdict"])
        for shape in (
            {first: [unused], second: [ran]},
            {first: [], second: [ran]},
            {first: [], second: [unused]},
            {first: [ran], second: [ran]},
            {first: [ran, ran], second: [unused]},
            {first: [ran], second: [unused, unused]},
            {first: [dict(ran, status="in_progress")], second: [unused]},
            {first: [ran], second: [unused], EVIDENCE: [ran]},
            {first: [ran], second: [unused], EVIDENCE: [unused]},
        ):
            facts = fixture(failure_stops=True, perl="shard")
            for name, steps in shape.items():
                job(facts, name)["steps"] = copy.deepcopy(steps)
            self.assertEqual("missing_or_failed_perl_library_tests", self.observe(facts)["reason"], shape)
        for shape in ([unused], [ran, ran], [dict(ran, status="in_progress")]):
            facts = fixture(failure_stops=True, perl="evidence")
            job(facts, EVIDENCE)["steps"] = copy.deepcopy(shape)
            self.assertEqual("missing_or_failed_perl_library_tests", self.observe(facts)["reason"], shape)
        facts = fixture(failure_stops=True, perl="evidence")
        job(facts, second)["steps"] = [unused]
        self.assertEqual("missing_or_failed_perl_library_tests", self.observe(facts)["reason"])
        # The dedicated job must show its one green step, and no twin elsewhere.
        for edit in (lambda steps: steps.clear(), lambda steps: steps.append(copy.deepcopy(steps[0])),
                     lambda steps: steps[0].update(conclusion="skipped"),
                     lambda steps: steps[0].update(status="in_progress")):
            facts = fixture(failure_stops=True)
            edit(job(facts, PERL)["steps"])
            self.assertEqual("missing_or_failed_perl_library_tests", self.observe(facts)["reason"])
        for malformed in (None, "absent", 5, [ran, "junk"]):
            facts = fixture(failure_stops=True)
            if malformed == "absent":
                del job(facts, PERL)["steps"]
            else:
                job(facts, PERL)["steps"] = copy.deepcopy(malformed)
            self.assertEqual("missing_or_failed_perl_library_tests", self.observe(facts)["reason"])
        facts = fixture(failure_stops=True)
        job(facts, second)["steps"] = [unused]
        self.assertEqual("mixed_perl_generation", self.observe(facts)["reason"])
        # A retired-route run never had the job: one that shows it is mixed.
        facts = fixture(legacy=True)
        self.assertEqual("green", self.observe(facts)["verdict"])
        extra = copy.deepcopy(job(facts, f"{PREFIX} / Rust tests shard 1 of 2"))
        extra.update(id=1999, name=PERL, steps=[ran],
                     check_run_url=f"https://api.github.com/repos/{REPO}/check-runs/1999",
                     html_url=f"https://github.com/{REPO}/actions/runs/{RUN}/job/1999")
        facts[JOBS]["jobs"].append(extra)
        facts[JOBS]["total_count"] += 1
        self.assertEqual("mixed_perl_generation", self.observe(facts)["reason"])
        # The docs route owes no Perl job.
        docs = fixture(docs=True, failure_stops=True)
        self.assertNotIn(PERL, [row["name"] for row in docs[JOBS]["jobs"]])
        self.assertEqual("green", self.observe(docs)["verdict"])

    def test_skipped_stops_do_not_admit_other_roster_changes(self):
        for replacement in ("Unexpected skipped job", "Stop the merge group after a hosted test failure"):
            facts = fixture(failure_stops=True)
            job(facts, "Stop the merge group after a hosted gate failure")["name"] = replacement
            self.unknown(facts)
        facts = fixture(failure_stops=True)
        facts[JOBS]["jobs"].remove(job(facts, f"{PREFIX} / Rust tests shard 2 of 2"))
        facts[JOBS]["total_count"] -= 1
        self.unknown(facts)

    def test_complete_historical_layout_remains_observable(self):
        for docs in (False, True):
            for extension in (False, True):
                with self.subTest(docs=docs, extension=extension):
                    result = self.observe(fixture(docs, extension, legacy=True))
                    self.assertEqual("green", result["verdict"], result)

    def test_retired_private_route_cannot_coexist_with_hosted_failure_stops(self):
        for docs in (False, True):
            with self.subTest(docs=docs):
                self.unknown(fixture(docs=docs, legacy=True, failure_stops=True))

    def test_partial_historical_layout_cannot_supply_current_proof(self):
        retired = ("Route Ripr Rust Small", "Ripr Rust Small on CX43",
                   "Ripr Rust Small on CPX42", "Ripr Rust Small on CX53")
        for missing in retired:
            with self.subTest(missing=missing):
                facts = fixture(legacy=True)
                facts[JOBS]["jobs"] = [row for row in facts[JOBS]["jobs"] if row["name"] != missing]
                facts[JOBS]["total_count"] -= 1
                self.unknown(facts)
        for name in retired:
            for conclusion in ("success", "skipped"):
                if conclusion == ("success" if name == retired[0] else "skipped"):
                    continue
                facts = fixture(legacy=True)
                job(facts, name)["conclusion"] = conclusion
                self.unknown(facts)

    def test_no_landed_correspondence_never_selects_a_nearby_success_or_failure(self):
        facts = fixture()
        facts[RUNS] = dict(total_count=0, workflow_runs=[])
        self.unknown(facts)
        for row in all_runs(facts):
            row["head_sha"] = OTHER
            row["conclusion"] = "failure"
        self.unknown(facts)
        facts = fixture()
        for row in all_runs(facts):
            row["head_sha"] = OTHER
        self.unknown(facts)

    def test_multiple_run_ids_are_unknown_even_if_one_passed(self):
        for conclusion, status in (("failure", "completed"), ("cancelled", "completed"), (None, "in_progress"), ("success", "completed")):
            facts = fixture()
            duplicate = copy.deepcopy(facts[RUN_PATH])
            duplicate.update(id=RUN + 1, conclusion=conclusion, status=status)
            facts[RUNS]["workflow_runs"].append(duplicate)
            facts[RUNS]["total_count"] = 2
            self.unknown(facts)

    def test_current_attempt_cannot_borrow_old_success(self):
        for status, conclusion in (("in_progress", None), ("completed", "failure"), ("completed", "cancelled")):
            facts = fixture()
            for row in all_runs(facts):
                row.update(run_attempt=2, status=status, conclusion=conclusion)
            facts[JOBS.replace("attempts/1/", "attempts/2/")] = facts.pop(JOBS)
            self.unknown(facts)

    def test_run_attempt_main_or_new_run_moving_during_read_is_unknown(self):
        for path in (MAIN, RUN_PATH, RUNS):
            api = NativeAPI(fixture())
            changed = copy.deepcopy(api.facts[path])
            if path == MAIN:
                changed["object"]["sha"] = OTHER
            elif path == RUN_PATH:
                changed.update(run_attempt=2, status="in_progress", conclusion=None)
            else:
                changed["workflow_runs"].append(copy.deepcopy(changed["workflow_runs"][0]))
                changed["total_count"] = 2
            api.after[path] = changed
            self.unknown(api=api)

    def test_complete_collections_are_required(self):
        for path in (RUNS, JOBS, CHECKS):
            for count in (101, -1, True, None, 0):
                facts = fixture()
                facts[path]["total_count"] = count
                self.unknown(facts)
            facts = fixture()
            facts[path] = OBSERVER.Unknown("denied")
            self.unknown(facts)

    def test_self_consistent_foreign_producer_cannot_impersonate_native_authority(self):
        changes = {"workflow_id": 9, "path": ".github/workflows/ci.yml", "event": "push",
                   "head_sha": OTHER, "head_branch": "main", "display_title": "Merge queue " + OTHER,
                   "repository": dict(id=999, full_name=REPO),
                   "head_repository": dict(id=1243918801, full_name="other/ripr-swarm")}
        for key, value in changes.items():
            with self.subTest(key=key):
                facts = fixture()
                for row in all_runs(facts):
                    row[key] = value
                self.unknown(facts)

    def test_workflow_source_must_be_exact_landed_generation(self):
        for key, value in (("sha", OTHER), ("ref", "refs/heads/main"), ("path", f"{REPO}/.github/workflows/rust-gates.yml@{OTHER}")):
            facts = fixture()
            for row in all_runs(facts):
                row["referenced_workflows"][0][key] = value
            self.unknown(facts)
        facts = fixture()
        for row in all_runs(facts):
            row["referenced_workflows"].pop()
        self.unknown(facts)

    def test_result_check_identity_requires_ids_app_suite_subject_and_native_url(self):
        for key, value in (("id", 8), ("head_sha", OTHER), ("name", "a different context"),
                           ("app", dict(id=9, slug="github-actions")), ("check_suite", dict(id=9)),
                           ("details_url", f"https://github.com/{REPO}/actions/runs/999/job/1004"),
                           ("conclusion", "failure")):
            facts = fixture()
            facts[CHECKS]["check_runs"][0][key] = value
            self.unknown(facts)

    def test_result_cannot_pass_by_job_name_or_skipped_control(self):
        for name in tuple(step["name"] for step in job(fixture(), RESULT)["steps"]):
            for conclusion in ("skipped", "failure", "cancelled", None):
                facts = fixture()
                step = next(row for row in job(facts, RESULT)["steps"] if row["name"] == name)
                step["conclusion"] = conclusion
                self.unknown(facts)
        facts = fixture()
        job(facts, RESULT)["steps"] = []
        self.unknown(facts)

    def test_job_subject_attempt_and_unique_identity_are_required(self):
        for key, value in (("head_sha", OTHER), ("run_id", 999), ("run_attempt", 2),
                           ("head_branch", "main"), ("check_run_url", "https://github.com/other"),
                           ("html_url", "https://github.com/other")):
            facts = fixture()
            job(facts, RESULT)[key] = value
            self.unknown(facts)
        facts = fixture()
        facts[JOBS]["jobs"].append(copy.deepcopy(job(facts, RESULT)))
        facts[JOBS]["total_count"] += 1
        self.unknown(facts)

    def test_missing_failed_cancelled_and_extra_executed_producers_do_not_pass(self):
        for name in (RESULT, "Admit PR Candidate", "vscode surface", f"{PREFIX} / Rust tests shard 2 of 2", f"{PREFIX} / Rust test shards verify"):
            facts = fixture()
            facts[JOBS]["jobs"].remove(job(facts, name))
            facts[JOBS]["total_count"] -= 1  # A complete but insufficient inventory must still refuse.
            self.unknown(facts)
            for conclusion in ("failure", "cancelled", "skipped"):
                facts = fixture()
                job(facts, name)["conclusion"] = conclusion
                self.unknown(facts)
        facts = fixture()
        job(facts, f"{PREFIX} / Rust tests shard 2 of 2")["name"] = f"{PREFIX} / Rust tests shard 2 of 4"
        self.unknown(facts)
        facts = fixture(legacy=True)
        job(facts, "Ripr Rust Small on CX43")["conclusion"] = "success"
        self.unknown(facts)

    def test_docs_route_still_needs_actual_docs_proof(self):
        facts = fixture(docs=True)
        job(facts, "Ripr Docs Gate")["conclusion"] = "skipped"
        self.unknown(facts)

    def test_authentic_failed_qualification_of_current_main_is_red_not_a_product_diagnosis(self):
        facts = fixture()
        for row in all_runs(facts):
            row["conclusion"] = "failure"
        job(facts, RESULT)["conclusion"] = "failure"
        facts[CHECKS]["check_runs"][0]["conclusion"] = "failure"
        result = self.observe(facts)
        self.assertEqual("red", result["verdict"], result)
        self.assertEqual("landed_native_qualification_failed", result["reason"])
        facts[MAIN]["object"]["sha"] = OTHER
        self.unknown(facts)

    def test_entrypoint_writes_truthful_unknown_and_nonzero_exit(self):
        with tempfile.TemporaryDirectory(prefix="main-qualification-") as temporary:
            output = Path(temporary) / "qualification.json"
            api = NativeAPI(fixture())
            api.facts[RUNS] = dict(total_count=0, workflow_runs=[])
            argv = ["main-qualification.py", "--repository", REPO, "--sha", SHA, "--out", str(output)]
            with patch.object(sys, "argv", argv), patch.object(OBSERVER, "GitHub", return_value=api), patch("sys.stdout", new=io.StringIO()), patch.dict(OBSERVER.os.environ, {}, clear=True):
                self.assertEqual(1, OBSERVER.main())
            self.assertEqual("unknown", json.loads(output.read_text())["verdict"])

    def test_transport_is_fixed_host_get_bounded_and_sanitizes_errors(self):
        completed = subprocess.CompletedProcess([], 0, b'{"ok":true}', b"")
        with patch.object(OBSERVER.subprocess, "run", return_value=completed) as spawn:
            self.assertEqual({"ok": True}, OBSERVER.GitHub().get("git/ref/heads/main"))
            command = spawn.call_args.args[0]
            self.assertEqual(["gh", "api", "--hostname", "github.com", "--method", "GET",
                              f"repos/{REPO}/git/ref/heads/main"], command)
            self.assertLessEqual(spawn.call_args.kwargs["timeout"], 15)
        completed = subprocess.CompletedProcess([], 1, b"sensitive response", b"sensitive token")
        with patch.object(OBSERVER.subprocess, "run", return_value=completed):
            with self.assertRaisesRegex(OBSERVER.Unknown, "^native_read_failed$"):
                OBSERVER.GitHub().get("git/ref/heads/main")

    def test_transport_retries_transient_faults_inside_the_budget(self):
        fault = subprocess.CompletedProcess([], 1, b"", b"gh: Server Error (HTTP 502)")
        ok = subprocess.CompletedProcess([], 0, b'{"ok":true}', b"")
        with patch.object(OBSERVER.subprocess, "run", side_effect=[fault, ok]) as spawn, \
             patch.object(OBSERVER.time, "sleep") as pause, patch("sys.stderr", new=io.StringIO()) as log:
            self.assertEqual({"ok": True}, OBSERVER.GitHub().get("git/ref/heads/main"))
        self.assertEqual(2, spawn.call_count)
        self.assertEqual(1, pause.call_count)
        self.assertIn("HTTP 502", log.getvalue())
        timeout = subprocess.TimeoutExpired(["gh"], 15)
        with patch.object(OBSERVER.subprocess, "run", side_effect=[timeout, ok]), \
             patch.object(OBSERVER.time, "sleep"), patch("sys.stderr", new=io.StringIO()):
            self.assertEqual({"ok": True}, OBSERVER.GitHub().get("git/ref/heads/main"))

    def test_transport_gives_up_on_persistent_or_non_transient_faults(self):
        for stderr, calls in ((b"gh: Server Error (HTTP 503)", OBSERVER.ATTEMPTS),
                              (b"gh: Too Many Requests (HTTP 429)", OBSERVER.ATTEMPTS),
                              (b"gh: Not Found (HTTP 404)", 1), (b"sensitive token", 1)):
            with self.subTest(stderr=stderr):
                fault = subprocess.CompletedProcess([], 1, b"sensitive response", stderr)
                with patch.object(OBSERVER.subprocess, "run", return_value=fault) as spawn, \
                     patch.object(OBSERVER.time, "sleep"), patch("sys.stderr", new=io.StringIO()) as log:
                    with self.assertRaisesRegex(OBSERVER.Unknown, "^native_read_failed$"):
                        OBSERVER.GitHub().get("git/ref/heads/main")
                self.assertEqual(calls, spawn.call_count)
                self.assertNotIn("sensitive", log.getvalue())
        timeout = subprocess.TimeoutExpired(["gh"], 15)
        with patch.object(OBSERVER.subprocess, "run", side_effect=timeout) as spawn, \
             patch.object(OBSERVER.time, "sleep"), patch("sys.stderr", new=io.StringIO()):
            with self.assertRaisesRegex(OBSERVER.Unknown, "^native_read_unavailable$"):
                OBSERVER.GitHub().get("git/ref/heads/main")
        self.assertEqual(OBSERVER.ATTEMPTS, spawn.call_count)

    def test_transport_never_retries_past_the_read_budget(self):
        fault = subprocess.CompletedProcess([], 1, b"", b"gh: Server Error (HTTP 502)")
        api = OBSERVER.GitHub()
        api.deadline = OBSERVER.time.monotonic() + 2
        with patch.object(OBSERVER.subprocess, "run", return_value=fault) as spawn, \
             patch.object(OBSERVER.time, "sleep") as pause, patch("sys.stderr", new=io.StringIO()):
            with self.assertRaisesRegex(OBSERVER.Unknown, "^native_read_failed$"):
                api.get("git/ref/heads/main")
        self.assertEqual(1, spawn.call_count)
        self.assertEqual(0, pause.call_count)

    def test_moved_main_is_distinct_from_an_unreadable_ref(self):
        facts = fixture()
        facts[MAIN]["object"]["sha"] = OTHER
        self.assertEqual("main_moved", self.unknown(facts)["reason"])
        for broken in ({"object": {"type": "commit", "sha": "short"}}, {"object": None}, []):
            with self.subTest(broken=broken):
                facts = fixture()
                facts[MAIN] = broken if not isinstance(broken, dict) else {**facts[MAIN], **broken}
                self.assertEqual("main_ref_unreadable", self.unknown(facts)["reason"])

    def test_actual_tracker_search_outage_leaves_the_tracker_and_verdict_alone(self):
        for verdict in ("green", "red"):
            with self.subTest(verdict=verdict):
                result, calls = self.tracker(verdict, "search_unavailable")
                self.assertEqual(0, result.returncode, result.stderr)
                self.assertIn("Tracker search unavailable", result.stdout)
                self.assertFalse(any(row["write"] for row in calls), calls)

    def tracker(self, verdict, mode=""):
        with tempfile.TemporaryDirectory(prefix="main-tracker-") as temporary:
            root = Path(temporary)
            bindir = root / "bin"
            bindir.mkdir()
            gh = bindir / "gh"
            gh.write_text(FAKE_GH)
            gh.chmod(0o700)
            facts = fixture()
            if verdict == "red":
                for row in all_runs(facts): row["conclusion"] = "failure"
                job(facts, RESULT)["conclusion"] = "failure"
                facts[CHECKS]["check_runs"][0]["conclusion"] = "failure"
            (root / "facts.json").write_text(json.dumps(facts))
            (root / "main-health-sentinel").mkdir()
            (root / "main-health-sentinel/qualification.json").write_text(json.dumps(
                dict(verdict=verdict, sha=SHA, run_id=RUN, run_attempt=ATTEMPT)))
            environment = {**os.environ, "PATH": f"{bindir}:{os.environ['PATH']}",
                           "OBSERVER_FIXTURE": str(root), "OBSERVER_MODE": mode,
                           "RUNNER_TEMP": str(root), "GITHUB_SHA": SHA,
                           "REPOSITORY": REPO, "VERDICT": verdict}
            environment.pop("GITHUB_STEP_SUMMARY", None)
            result = subprocess.run(["bash", "-euo", "pipefail", "-c", workflow_step("Reconcile the main-red tracker")],
                                    cwd=ROOT, env=environment, capture_output=True, text=True, timeout=20)
            calls = root / "calls.jsonl"
            records = [json.loads(line) for line in calls.read_text().splitlines()] if calls.exists() else []
            return result, records

    def test_actual_tracker_unknown_performs_no_api_or_issue_mutation(self):
        result, calls = self.tracker("unknown")
        self.assertEqual(0, result.returncode, result.stderr)
        self.assertEqual([], calls)

    def test_actual_tracker_recovery_reobserves_before_each_write(self):
        result, calls = self.tracker("green")
        self.assertEqual(0, result.returncode, result.stderr)
        writes = [row["route"] for row in calls if row["write"]]
        self.assertEqual([f"repos/{REPO}/issues/7/comments", f"repos/{REPO}/issues/7"], writes)
        self.assertEqual(4, sum(row["route"].endswith(MAIN) for row in calls))

    def test_actual_tracker_refuses_late_ambiguity_attempt_or_main_movement(self):
        for mode in ("competing_run", "new_attempt", "main_moved", "main_during_recheck"):
            with self.subTest(mode=mode):
                result, calls = self.tracker("green", mode)
                self.assertNotEqual(0, result.returncode)
                self.assertFalse(any(row["write"] for row in calls), calls)
        result, calls = self.tracker("green", "after_comment")
        self.assertNotEqual(0, result.returncode)
        self.assertEqual([f"repos/{REPO}/issues/7/comments"], [row["route"] for row in calls if row["write"]])

    def test_actual_tracker_records_authentic_failure_without_rebuilding(self):
        result, calls = self.tracker("red", "no_tracker")
        self.assertEqual(0, result.returncode, result.stderr)
        self.assertEqual([f"repos/{REPO}/issues"], [row["route"] for row in calls if row["write"]])

    def test_actual_judge_fails_unknown_missing_wrong_subject_and_red(self):
        for payload, expected in ((None, "unknown"), ({"verdict": "green", "sha": OTHER}, "unknown"),
                                  ({"verdict": "unknown", "sha": SHA}, "unknown"),
                                  ({"verdict": "unknown", "sha": SHA, "reason": "main_ref_unreadable"}, "unknown"),
                                  ({"verdict": "unknown", "sha": OTHER, "reason": "main_moved"}, "unknown"),
                                  ({"verdict": "red", "sha": SHA}, "red"),
                                  ({"verdict": "green", "sha": SHA}, "green")):
            with tempfile.TemporaryDirectory(prefix="main-judge-") as temporary:
                root = Path(temporary)
                (root / "main-health-sentinel").mkdir()
                if payload is not None:
                    (root / "main-health-sentinel/qualification.json").write_text(json.dumps(payload))
                output = root / "output"
                result = subprocess.run(["bash", "-euo", "pipefail", "-c", workflow_step("Judge native observation")],
                                        env={**os.environ, "RUNNER_TEMP": str(root), "GITHUB_OUTPUT": str(output), "GITHUB_SHA": SHA},
                                        capture_output=True, text=True, timeout=5)
                self.assertEqual(0 if expected == "green" else 1, result.returncode, result.stderr)
                self.assertEqual(f"verdict={expected}\n", output.read_text())

    def test_actual_judge_reports_a_moved_main_as_superseded_not_red(self):
        with tempfile.TemporaryDirectory(prefix="main-judge-") as temporary:
            root = Path(temporary)
            (root / "main-health-sentinel").mkdir()
            (root / "main-health-sentinel/qualification.json").write_text(json.dumps(
                {"verdict": "unknown", "sha": SHA, "reason": "main_moved"}))
            output = root / "output"
            result = subprocess.run(["bash", "-euo", "pipefail", "-c", workflow_step("Judge native observation")],
                                    env={**os.environ, "RUNNER_TEMP": str(root), "GITHUB_OUTPUT": str(output), "GITHUB_SHA": SHA},
                                    capture_output=True, text=True, timeout=5)
            self.assertEqual(0, result.returncode, result.stderr)
            self.assertIn("Observed main superseded", result.stdout)
            # Still unknown, so the reconcile step neither opens nor heals a tracker.
            self.assertEqual("verdict=unknown\n", output.read_text())



class HostedStackTests(unittest.TestCase):
    """Exercise the actual Bash emitter and Result step against real Git trees."""

    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)

        def git(*args):
            return subprocess.check_output(["git", "-C", self.root, "-c", "user.name=Fixture",
                                            "-c", "user.email=fixture@example.invalid", *args], text=True).strip()

        git("init", "-q")
        git("commit", "-q", "--allow-empty", "-m", "trunk")
        trunk = git("rev-parse", "HEAD")
        members, commits = [], {}
        git("remote", "add", "origin", str(self.root))
        group = trunk
        for number in (5, 6, 7):
            git("checkout", "--detach", "-q", trunk)
            path = self.root / str(number)
            path.write_text(str(number))
            git("add", "--", path.name)
            git("commit", "-qm", f"source {number}")
            head = git("rev-parse", "HEAD")
            git("update-ref", f"refs/pull/{number}/head", head)
            members.append(dict(pr=number, head=head, queue_entry=f"QE_{number}"))
            git("checkout", "--detach", "-q", group)
            git("merge", "--squash", "-q", head)
            git("commit", "-qm", f"Independent change (#{number})")
            group = git("rev-parse", "HEAD")
            commits[f"git/commits/{group}"] = dict(sha=group, tree=dict(sha=git("rev-parse", "HEAD^{tree}")),
                                                    parents=[dict(sha=git("rev-parse", "HEAD^"))],
                                                    message=git("show", "-s", "--format=%s", "HEAD"))
        self.group = group
        self.facts = json.loads(json.dumps(fixture()).replace(SHA, group).replace(OTHER, head))
        self.facts.update(commits)
        pins = {}
        for filename in ("routed-rust.yml", "rust-gates.yml"):
            path = ".github/workflows/" + filename
            pins[path] = git("hash-object", str(ROOT / path))
            self.facts[f"contents/{path}?ref={group}"] = dict(path=path, type="file", sha=pins[path])
        self.freeze = dict(trunk=trunk, members=members, workflow_blobs=pins)
        gates = job(self.facts, OBSERVER.GATES)
        result = job(self.facts, RESULT)
        for row, linked in [(gates, 99001), (result, 99002)]:
            row["check_run_url"] = f"https://api.github.com/repos/{REPO}/check-runs/{linked}"
            check = dict(id=linked, name=row["name"], head_sha=group, status="completed", conclusion="success",
                         check_suite=dict(id=456), app=dict(id=15368, slug="github-actions"), details_url=row["html_url"])
            self.facts[f"check-runs/{linked}"] = check
            if row is result:
                self.facts[CHECKS.replace(SHA, group)]["check_runs"] = [check]
        gates["steps"] = [self.step("Record hosted group checkout")]
        self.env = dict(os.environ, GITHUB_SHA=group, GROUP=group, BASE=trunk, CHECK_ID="99001",
                        GITHUB_REPOSITORY=REPO, GITHUB_RUN_ID=str(RUN), GITHUB_RUN_ATTEMPT="1",
                        MEMBERS=json.dumps([dict(member, docs_only="false") for member in members]),
                        GITHUB_OUTPUT=str(self.root / "out"), GITHUB_STEP_SUMMARY=str(self.root / "summary"))
        producer = self.run_step("rust-gates.yml", "Record hosted group checkout", self.env)
        self.assertEqual(0, producer.returncode, producer.stderr)
        self.digest = (self.root / "out").read_text().strip().split("=")[1]
        self.assertRegex(self.digest, "^[0-9a-f]{64}$")
        marker = self.run_step("routed-rust.yml", "Hosted group receipt ${{ needs.rust-github.outputs.group_digest }}",
                               dict(self.env, DIGEST=self.digest))
        self.assertEqual(0, marker.returncode, marker.stderr)
        self.assertIn(self.digest, marker.stdout)
        result["steps"].append(self.step("Hosted group receipt " + self.digest))

    @staticmethod
    def step(name):
        return dict(name=name, status="completed", conclusion="success")

    def run_step(self, filename, name, env):
        source = (ROOT / ".github/workflows" / filename).read_text()
        body = source.split("      - name: " + name + "\n", 1)[1].split("        run: |\n", 1)[1]
        lines = []
        for line in body.splitlines():
            if line and not line.startswith("          "):
                break
            lines.append(line[10:])
        return subprocess.run(["bash", "-eo", "pipefail", "-c", "\n".join(lines)], env=env, cwd=self.root,
                              capture_output=True, text=True)

    def observe(self, facts=None, freeze=None):
        api = NativeAPI(self.facts if facts is None else facts)
        return OBSERVER.observe(REPO, self.group, api, self.freeze if freeze is None else freeze)

    def test_exact_full_stack_with_distinct_job_and_check_ids(self):
        observation = self.observe()
        self.assertEqual("green", observation["verdict"], observation)
        self.assertEqual(self.digest, observation["hosted_group_digest"])

    def admission_fixture(self):
        # Only the network facts are stubbed. Git fetches real pull refs and
        # production admission independently recomputes each successive tree.
        gh = self.root / "gh"
        gh.write_text("""#!/usr/bin/env python3
import json, os, sys
members = json.loads(os.environ["FIXTURE_MEMBERS"])
args = sys.argv[1:]
if args[:2] == ["api", "graphql"]:
    member = next(m for m in members if args[-1] == f"number={m['pr']}")
    value = {"data": {"repository": {"pullRequest": {"headRefOid": member["head"],
             "mergeQueueEntry": {"id": member["queue_entry"]}}}}}
elif args[:2] == ["api", "--paginate"] and "/files?" in args[-1]:
    value = [{"filename": "src/change.rs"}]
elif args[0] == "api" and "/pulls/" in args[-1]:
    member = next(m for m in members if args[-1].endswith("/" + str(m["pr"])))
    value = {"changed_files": 1, "head": {"sha": member["head"]}, "labels": []}
else:
    raise SystemExit(2)
print(json.dumps(value))
""")
        gh.chmod(0o700)
        path = self.root / "admission"
        env = dict(self.env, PATH=str(self.root) + os.pathsep + self.env["PATH"], EVENT_NAME="merge_group",
                   REPOSITORY=REPO, PR_NUMBER="", PR_HEAD_SHA="", PR_LABELS="", GITHUB_OUTPUT=str(path),
                   GROUP_HEAD_REF=self.facts[RUN_PATH]["head_branch"], GROUP_BASE_SHA=self.freeze["trunk"],
                   GROUP_HEAD_SHA=self.group, FIXTURE_MEMBERS=json.dumps(self.freeze["members"]))
        return env, path

    def test_actual_admission_drives_hosted_producer_for_three_independent_heads(self):
        env, path = self.admission_fixture()
        start = self.root / "clock"
        before = int(time.monotonic())
        clock = self.run_step("routed-rust.yml", "Start native admission clock", dict(env, GITHUB_OUTPUT=str(start)))
        self.assertEqual(0, clock.returncode, clock.stderr)
        name, deadline = start.read_text().strip().split("=")
        self.assertEqual("deadline", name)
        self.assertIn(int(deadline), range(before + 480, int(time.monotonic()) + 481))
        env["QUEUE_RESOLUTION_DEADLINE"] = deadline
        admitted = self.run_step("routed-rust.yml", "Resolve queued PR", env)
        self.assertEqual(0, admitted.returncode, admitted.stderr)
        outputs = dict(line.split("=", 1) for line in path.read_text().splitlines())
        produced = self.run_step("rust-gates.yml", "Record hosted group checkout",
                                 dict(self.env, MEMBERS=outputs["constituents"]))
        self.assertEqual(0, produced.returncode, produced.stderr)
        self.assertEqual("digest=" + self.digest, (self.root / "out").read_text().splitlines()[-1])
        self.assertEqual("green", self.observe()["verdict"])

    def test_resolution_refuses_missing_invalid_future_and_spent_deadlines(self):
        env, path = self.admission_fixture()
        for value in ("", "0", "1+2", str(int(time.monotonic()) + 900), str(int(time.monotonic()) - 1)):
            with self.subTest(value=value):
                result = self.run_step("routed-rust.yml", "Resolve queued PR", dict(env, QUEUE_RESOLUTION_DEADLINE=value))
                self.assertNotEqual(0, result.returncode)
                self.assertIn("queue resolution deadline", result.stderr)
                self.assertFalse(path.exists())

    def test_three_real_heads_cannot_reset_the_shared_deadline(self):
        env, path = self.admission_fixture()
        # Advance the same clock after each real pull-ref transfer. Each 130s
        # operation fits a fresh 300s allowance. Together they cannot fit.
        clock = self.root / "now"
        start = int(time.monotonic())
        clock.write_text(str(start))
        for tool, script in {
            "python3": """if [ "$1" = -I ] && [ "$2" = -c ] && [[ "$3" == *time.monotonic* ]]; then
  cat "$CLOCK_FILE"
  exit 0
fi
exec "$ORIGINAL_PYTHON" "$@"
""",
            "git": """if [ "$1" = fetch ] && [[ "$*" == *refs/pull/* ]]; then
  echo "$(( $(cat "$CLOCK_FILE") + 130 ))" > "$CLOCK_FILE"
fi
exec "$ORIGINAL_GIT" "$@"
""",
        }.items():
            shim = self.root / tool
            shim.write_text("#!/bin/bash\n" + script)
            shim.chmod(0o700)
        env.update(CLOCK_FILE=str(clock), ORIGINAL_PYTHON=sys.executable,
                   ORIGINAL_GIT=subprocess.check_output(["bash", "-c", "type -P git"], text=True).strip(),
                   QUEUE_RESOLUTION_DEADLINE=str(start + 300))
        result = self.run_step("routed-rust.yml", "Resolve queued PR", env)
        self.assertEqual(str(start + 390), clock.read_text().strip(), result.stderr)
        self.assertNotEqual(0, result.returncode)
        self.assertIn("queue resolution deadline", result.stderr)
        self.assertFalse(path.exists())

    @unittest.skipUnless(sys.platform == "linux", "The native Ubuntu resolver uses procps sessions")
    def test_resolution_stops_a_stalled_transfer_in_another_process_group(self):
        env, path = self.admission_fixture()
        # A transfer with its own timeout lives outside the shell's process
        # group. It must receive TERM even while the shell is waiting on it.
        marker, ready, limit = self.root / "terminated", self.root / "ready", self.root / "limit"
        (self.root / "gh").write_text("""#!/usr/bin/env python3
import os, signal, sys, time
from pathlib import Path
os.setpgrp()
def stopped(*_):
    Path(os.environ["MARKER"]).touch()
    sys.exit(1)
signal.signal(signal.SIGTERM, stopped)
Path(os.environ["READY"]).touch()
time.sleep(90)
""")
        # The production supervisor runs unedited behind this prelude. Its
        # deadline wait expires once the transfer is ready to be stopped, and its
        # pause before KILL ends once the transfer has handled TERM, so neither
        # depends on runner speed (#11602). Session discovery, both signals, the
        # reap and exit 124 stay real. Each poll is bounded only as a hang guard,
        # and only calls made by the supervisor itself are affected.
        prelude = self.root / "prelude.py"
        prelude.write_text("""
import os, pathlib, subprocess, sys, time
_wait, _sleep, _guard = subprocess.Popen.wait, time.sleep, 60
def _until(name):
    end = time.monotonic() + _guard
    while not pathlib.Path(os.environ[name]).exists() and time.monotonic() < end:
        _sleep(0.01)
def _expiring_wait(self, timeout=None):
    if timeout is None:
        return _wait(self)
    limit = pathlib.Path(os.environ["LIMIT"])
    if sys._getframe(1).f_globals is not globals() or limit.exists():
        return _wait(self, max(timeout, _guard))
    limit.write_text(str(timeout))
    _until("READY")
    return _wait(self, 0.1)
def _acknowledged_sleep(seconds):
    _sleep(seconds)
    if sys._getframe(1).f_globals is globals():
        _until("MARKER")
subprocess.Popen.wait, time.sleep = _expiring_wait, _acknowledged_sleep
""")
        shim = self.root / "python3"
        shim.write_text("""#!/bin/bash
if [ "$1" = -I ] && [ "$2" = - ]; then
  cat "$PRELUDE" - | "$ORIGINAL_PYTHON" "$@"
  exit
fi
exec "$ORIGINAL_PYTHON" "$@"
""")
        shim.chmod(0o700)
        env.update(MARKER=str(marker), READY=str(ready), LIMIT=str(limit), PRELUDE=str(prelude),
                   ORIGINAL_PYTHON=sys.executable, QUEUE_RESOLUTION_DEADLINE=str(int(time.monotonic()) + 300))
        result = self.run_step("routed-rust.yml", "Resolve queued PR", env)
        self.assertEqual(124, result.returncode, result.stderr)
        # The real wait was given what was left of the shared deadline.
        self.assertIn(int(limit.read_text()), range(1, 301))
        self.assertTrue(ready.exists(), result.stderr)
        self.assertTrue(marker.exists(), result.stderr)
        self.assertFalse(path.exists())

    def test_cli_requires_an_unambiguous_freeze_for_stack_observation(self):
        path, output = self.root / "freeze.json", self.root / "observer.json"
        valid = json.dumps(self.freeze)
        for document, verdict in ((valid, "green"), ('{"trunk":null,' + valid[1:], "unknown"),
                                  ("null", "unknown"), ("", "unknown")):
            path.write_text(document)
            argv = ["main-qualification.py", "--repository", REPO, "--sha", self.group,
                    "--out", str(output), "--frozen-stack", str(path)]
            with patch.object(sys, "argv", argv), patch.object(OBSERVER, "GitHub", return_value=NativeAPI(self.facts)), \
                    patch("sys.stdout", new=io.StringIO()), patch.dict(os.environ, {}, clear=True):
                status = OBSERVER.main()
            observation = json.loads(output.read_text())
            self.assertEqual(verdict, observation["verdict"])
            self.assertEqual(verdict == "green", status == 0)
            self.assertEqual(verdict == "green", "hosted_group_digest" in observation)

    def test_workflow_handoff_and_selection(self):
        # Like the Rust workflow contract tests, select the checked-in sections
        # by indentation. Keep the observer suite runnable with isolated Python.
        def section(text, header):
            lines = text.splitlines()
            start = lines.index(header)
            indent = len(header) - len(header.lstrip())
            selected = [header]
            for line in lines[start+1:]:
                if line.strip() and not line.lstrip().startswith("#") and len(line) - len(line.lstrip()) <= indent:
                    break
                selected.append(line)
            return "\n".join(selected)

        routed = (ROOT / ".github/workflows/routed-rust.yml").read_text()
        gates = (ROOT / ".github/workflows/rust-gates.yml").read_text()
        self.assertIn("types: [labeled]", section(routed, "  pull_request:"))
        self.assertIn("types: [checks_requested]", section(routed, "  merge_group:"))
        self.assertIn("constituents: ${{ steps.entry.outputs.constituents }}", section(routed, "  admission:"))
        caller = section(routed, "  rust-github:")
        self.assertIn("uses: ./.github/workflows/rust-gates.yml", caller)
        self.assertIn("needs: [admission,", caller)
        self.assertEqual(1, routed.count("      group-members:"))
        self.assertIn("group-members: ${{ github.event_name == 'merge_group' && needs.admission.outputs.constituents || '' }}",
                      caller)
        self.assertIn("default: ''", section(gates, "      group-members:"))
        self.assertIn("value: ${{ jobs.rust-gates.outputs.group_digest }}", section(gates, "      group_digest:"))
        producer = section(gates, "  rust-gates:")
        self.assertIn("group_digest: ${{ steps.group_receipt.outputs.digest }}", producer)
        emitter = section(producer, "      - name: Record hosted group checkout")
        for binding in ("id: group_receipt", "MEMBERS: ${{ inputs.group-members }}", "CHECK_ID: ${{ job.check_run_id }}",
                        "if: success() && github.event_name == 'merge_group' && inputs.group-members != ''"):
            self.assertIn(binding, emitter)
        result = section(routed, "  result:")
        self.assertIn("rust-github, rust-github-tests", next(line for line in result.splitlines() if "needs: [" in line))
        marker = section(result, "      - name: Hosted group receipt ${{ needs.rust-github.outputs.group_digest }}")
        for binding in ("DIGEST: ${{ needs.rust-github.outputs.group_digest }}", "success() && github.event_name == 'merge_group'",
                        "needs.rust-github.result == 'success' && needs.rust-github.outputs.group_digest != ''"):
            self.assertIn(binding, marker)
        self.assertTrue(result.index(marker) < result.index("      - name: Summarize routed result"))

    def test_membership_recomposition_and_tampering(self):
        a, b, c = self.freeze["members"]
        cases = [[a, b], [b, c], [b, a, c], [a, c], [a, b, b, c], [a, b, c, dict(a, pr=8)],
                 [a, dict(b, head="d"*40), c], [a, dict(b, queue_entry="replacement"), c]]
        for members in cases:
            with self.subTest(members=members):
                self.assertEqual("unknown", self.observe(freeze=dict(self.freeze, members=members))["verdict"])
        # Event span starts at an earlier speculative G. A valid suffix receipt
        # cannot satisfy the independent full freeze, even with the correct tip.
        parent = self.facts[f"git/commits/{self.group}"]["parents"][0]["sha"]
        produced = self.run_step("rust-gates.yml", "Record hosted group checkout",
                                 dict(self.env, BASE=parent, MEMBERS=json.dumps([c])))
        self.assertEqual(0, produced.returncode)
        suffix = (self.root / "out").read_text().splitlines()[-1].split("=")[1]
        job(self.facts, RESULT)["steps"][-1] = self.step("Hosted group receipt " + suffix)
        self.assertEqual("unknown", self.observe()["verdict"])

    def test_wrong_checkout_dirty_tracked_tree_and_empty_members_emit_nothing(self):
        for overrides in (dict(GROUP=OTHER), dict(GITHUB_SHA=OTHER, GROUP=OTHER), dict(MEMBERS="[]"),
                          dict(CHECK_ID=""), {}):
            if not overrides:
                (self.root / "5").write_text("different bytes")
            (self.root / "out").unlink(missing_ok=True)
            result = self.run_step("rust-gates.yml", "Record hosted group checkout", dict(self.env, **overrides))
            self.assertNotEqual(0, result.returncode)
            self.assertFalse((self.root / "out").exists())

    def test_wrong_source_tree_issuer_attempt_and_marker(self):
        def refuse(change):
            facts = copy.deepcopy(self.facts)
            change(facts)
            observation = self.observe(facts=facts)
            self.assertEqual("unknown", observation["verdict"], observation)
            self.assertNotIn("hosted_group_digest", observation)
        refuse(lambda f: f[f"git/commits/{self.group}"]["tree"].update(sha=OTHER))
        refuse(lambda f: f[f"git/commits/{self.group}"]["parents"].append(dict(sha=OTHER)))
        refuse(lambda f: f[f"contents/{OBSERVER.WORKFLOW_PATH}?ref={self.group}"].update(sha=OTHER))
        refuse(lambda f: f["check-runs/99001"]["app"].update(id=42))
        refuse(lambda f: job(f, OBSERVER.GATES).update(run_attempt=2))
        refuse(lambda f: job(f, OBSERVER.GATES)["steps"].clear())
        refuse(lambda f: job(f, RESULT)["steps"].pop())
        refuse(lambda f: job(f, RESULT)["steps"].append(job(f, RESULT)["steps"][-1]))
        refuse(lambda f: job(f, RESULT)["steps"][-1].update(conclusion="skipped"))
        refuse(lambda f: job(f, RESULT).update(conclusion="cancelled"))
        rerun = copy.deepcopy(self.facts)
        run_list = RUNS.replace(SHA, self.group)
        rerun[RUN_PATH]["run_attempt"] = rerun[run_list]["workflow_runs"][0]["run_attempt"] = 2
        for entry in rerun[JOBS]["jobs"]:
            entry["run_attempt"] = 2
        rerun[JOBS.replace("/attempts/1", "/attempts/2")] = rerun.pop(JOBS)
        self.assertEqual("unsupported_stack_attempt_or_route", self.observe(facts=rerun)["reason"])
        # The API can advance after the receipt is read. Existing end fence
        # discards both the verdict and the digest on that race.
        api = NativeAPI(self.facts)
        api.after[RUN_PATH] = dict(self.facts[RUN_PATH], run_attempt=2)
        self.assertNotIn("hosted_group_digest", OBSERVER.observe(REPO, self.group, api, self.freeze))



class PackedObserverTests(unittest.TestCase):
    def test_exact_transition_accepts_old_and_new(self):
        for facts in (fixture(), packed_fixture()):
            self.assertEqual(OBSERVER.observe(REPO, SHA, NativeAPI(facts))["verdict"], "green")

    def test_packed_layout_requires_the_evidence_job(self):
        # #20606: the packed layout shares the gates lane, so its PR evidence
        # job is due exactly as in the two-shard layout.
        for conclusion in ("skipped", "failure", "cancelled", None):
            with self.subTest(conclusion=conclusion):
                facts = packed_fixture()
                job(facts, EVIDENCE)["conclusion"] = conclusion
                self.assertEqual(OBSERVER.observe(REPO, SHA, NativeAPI(facts))["verdict"], "unknown")
        facts = packed_fixture()
        facts[JOBS]["jobs"].remove(job(facts, EVIDENCE))
        facts[JOBS]["total_count"] -= 1
        self.assertEqual(OBSERVER.observe(REPO, SHA, NativeAPI(facts))["verdict"], "unknown")

    def test_packed_layout_requires_the_perl_library_tests(self):
        # #20418: they left the packed test job; its own steps no longer show
        # them. #20606: they run in their own job, or earlier in the evidence job.
        for perl, producer in (("job", PERL), ("evidence", EVIDENCE)):
            self.assertEqual(OBSERVER.observe(REPO, SHA, NativeAPI(packed_fixture(perl)))["verdict"], "green")
            for edit in (
                lambda steps: steps.pop(),
                lambda steps: steps.append(copy.deepcopy(steps[-1])),
                lambda steps: steps[-1].update(conclusion="skipped"),
            ):
                facts = packed_fixture(perl)
                edit(job(facts, producer)["steps"])
                self.assertEqual(OBSERVER.observe(REPO, SHA, NativeAPI(facts))["verdict"], "unknown")
        facts = packed_fixture()
        facts[JOBS]["jobs"].remove(job(facts, PERL))
        facts[JOBS]["total_count"] -= 1
        self.assertEqual(OBSERVER.observe(REPO, SHA, NativeAPI(facts))["verdict"], "unknown")

    def test_packed_steps_are_ordered_unique_and_successful(self):
        for edit in (
            lambda steps: steps.pop(),
            lambda steps: steps.append(copy.deepcopy(steps[-1])),
            lambda steps: steps.reverse(),
            lambda steps: next(step for step in steps if step["name"] == "Check native queue group before required tests").update(conclusion="skipped"),
            lambda steps: next(step for step in steps if step["name"] == "Required Rust tests (concurrent native partitions)").update(status="in_progress"),
        ):
            facts = packed_fixture()
            found = job(facts, f"{PREFIX} / Rust tests packed workspace")
            edit(found["steps"])
            self.assertEqual(OBSERVER.observe(REPO, SHA, NativeAPI(facts))["verdict"], "unknown")

    def test_packed_without_verifier_or_with_parallel_extra_refuses(self):
        for step in range(4):
            facts = packed_fixture()
            job(facts, OBSERVER.VERIFY)["steps"][step]["conclusion"] = "skipped"
            self.assertEqual(OBSERVER.observe(REPO, SHA, NativeAPI(facts))["verdict"], "unknown")
        facts = packed_fixture()
        job(facts, f"{PREFIX} / Rust test shards verify")["steps"] = []
        self.assertEqual(OBSERVER.observe(REPO, SHA, NativeAPI(facts))["verdict"], "unknown")
        facts = packed_fixture()
        old = job(fixture(), f"{PREFIX} / Rust tests shard 2 of 2")
        facts[JOBS]["jobs"].append(old)
        facts[JOBS]["total_count"] += 1
        result = OBSERVER.observe(REPO, SHA, NativeAPI(facts))
        self.assertEqual((result["verdict"], result["reason"]),
                         ("unknown", "mixed_packed_and_parallel_layout"))


if __name__ == "__main__":
    unittest.main()
