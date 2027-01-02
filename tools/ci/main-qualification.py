"""Observe prior native qualification of exact landed main; never execute proof.

This advisory reader accepts only G=M, the installed Actions producer, and its
current complete attempt. The existing required Result owns applicability and
proof aggregation. These checks bind that result to native facts and recognize
the current hosted parallel/packed two-partition and docs layouts; they are not another proof planner.
"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import time


REPOSITORY = "EffortlessMetrics/ripr-swarm"
REPOSITORY_ID = 1243918801
WORKFLOW_ID = 279777287
WORKFLOW_PATH = ".github/workflows/routed-rust.yml"
APP_ID = 15368
RESULT = "Ripr Rust Small Result"
GATES = "Ripr Rust Small on GitHub Hosted / Rust gates"
# #20606: PR evidence left the gates job for its own job in the same workflow.
EVIDENCE = "Ripr Rust Small on GitHub Hosted / PR evidence"
EVIDENCE_STEP = "PR evidence"
# #20606: the Perl library tests left the evidence job for their own job.
PERL = "Ripr Rust Small on GitHub Hosted / Perl library tests"
PERL_STEP = "Perl adapter library tests (lang-perl)"
TESTS = "Ripr Rust Small tests on GitHub Hosted"
SHARD_ORDER = tuple(f"{TESTS} / Rust tests shard {i} of 2" for i in (1, 2))
SHARDS = set(SHARD_ORDER)
PACKED = f"{TESTS} / Rust tests packed workspace"
PACKED_STEPS = (
    "Build the test binaries one memory-heavy crate at a time",
    "Check covered-by with the prepared workspace binary",
    "Upload the xtask binary",
    "Check native queue group before required tests",
    "Prepare packed partition receipts",
    "Required Rust tests (concurrent native partitions)",
    "Upload partition 1 results",
    "Upload partition 2 results",
    "Strict Rust-only ripr library Clippy",
)
VERIFY = f"{TESTS} / Rust test shards verify"
VERIFY_STEPS = ("Validate partition upload IDs", "Check the shards are a complete, disjoint, green cover",
                "Upload combined test results", "Publish verified test receipt")
DOCS = "Ripr Docs Gate"
CORE = {"Detect Docs-Only Surface", "Admit PR Candidate", "vscode surface"}
FAILURE_STOPS = {"Stop the merge group after a hosted gate failure", "Stop the merge group after a hosted test failure"}
# #17438: queue-only housekeeping that cancels other, superseded queue runs. It
# runs no candidate code and feeds no Result, so its own outcome is not proof.
SUPERSEDED_SWEEP = "Cancel superseded merge-group runs"
# #17438: the H-only policy preflight is a skipped row in every main run.
ADMISSION_POLICY = "Repository policy preflight for the admitted head"
# The admission-refusal hygiene job runs only on a refused H request, so a
# main run carries it skipped or, before its generation, not at all.
REFUSAL_HYGIENE = "Remove merge-ready after an admission refusal"
LEGACY_ROUTE = "Route Ripr Rust Small"
UNSELECTED = {f"Ripr Rust Small on {runner}" for runner in ("CX43", "CPX42", "CX53")}
RESULT_STEPS = {
    "Check out trusted admission bundle for the review recheck",
    "Recheck source review disposition for the admitted head",
    "Recheck initially admitted eligibility",
    "Require the extension e2e result for the admitted head",
    "Summarize routed result",
}
REUSABLES = {"rust-gates.yml", "rust-test-shards.yml", "vscode-e2e.yml"}
ATTEMPTS = 3
RETRY_DELAY_SECONDS = 3


class Unknown(ValueError):
    pass


def require(condition, reason):
    if not condition:
        raise Unknown(reason)


def positive(value):
    return type(value) is int and value > 0


def collection(payload, key):
    require(type(payload) is dict, "malformed_collection")
    rows, count = payload.get(key), payload.get("total_count")
    require(type(rows) is list and type(count) is int and 0 <= count <= 100
            and count == len(rows) and all(type(row) is dict for row in rows),
            "incomplete_or_oversized_collection")
    return rows


class GitHub:
    """Fixed-host, read-only, bounded transport; errors never expose tokens."""

    def __init__(self):
        self.deadline = time.monotonic() + 120

    def get(self, suffix):
        # A transient GitHub fault (HTTP 5xx or 429, or a timeout) is not
        # a statement about main: retry it inside the same budget (#17171).
        # Any other failure, or a fault that outlasts the retries, stays unknown.
        for attempt in range(1, ATTEMPTS + 1):
            remaining = self.deadline - time.monotonic()
            require(remaining > 0, "read_budget_exhausted")
            try:
                completed = subprocess.run(
                    ["gh", "api", "--hostname", "github.com", "--method", "GET",
                     f"repos/{REPOSITORY}/{suffix}"],
                    capture_output=True, check=False, timeout=min(15, remaining),
                )
            except subprocess.TimeoutExpired as error:
                if self.backoff(attempt, "timeout"):
                    continue
                raise Unknown("native_read_unavailable") from error
            except OSError as error:
                raise Unknown("native_read_unavailable") from error
            if completed.returncode != 0:
                status = http_status(completed.stderr)
                if status is not None and (status >= 500 or status == 429) and self.backoff(attempt, f"HTTP {status}"):
                    continue
                print(f"native read failed ({f'HTTP {status}' if status else 'no HTTP status'})", file=sys.stderr)
                raise Unknown("native_read_failed")
            require(len(completed.stdout) <= 4 * 1024 * 1024, "native_response_too_large")
            try:
                return json.loads(completed.stdout)
            except (UnicodeDecodeError, json.JSONDecodeError) as error:
                raise Unknown("native_read_unavailable") from error
        raise Unknown("native_read_failed")

    def backoff(self, attempt, cause):
        """Sleep before another attempt; False when retries or budget are spent."""
        delay = RETRY_DELAY_SECONDS * attempt
        if attempt >= ATTEMPTS or self.deadline - time.monotonic() <= delay + 1:
            return False
        print(f"native read attempt {attempt} hit a transient fault ({cause}); retrying", file=sys.stderr)
        time.sleep(delay)
        return True


def http_status(stderr):
    """Only the status code leaves gh's stderr; the rest may echo a response."""
    text = stderr.decode("utf-8", "replace") if isinstance(stderr, bytes) else str(stderr or "")
    match = re.search(r"\(HTTP ([1-5][0-9]{2})\)", text)
    return int(match.group(1)) if match else None


def current_main(api, sha):
    ref = api.get("git/ref/heads/main")
    require(type(ref) is dict and ref.get("ref") == "refs/heads/main"
            and type(ref.get("object")) is dict and ref["object"].get("type") == "commit"
            and type(ref["object"].get("sha")) is str
            and re.fullmatch(r"[0-9a-f]{40}", ref["object"]["sha"]), "main_ref_unreadable")
    # A readable main at another commit supersedes this subject; the next
    # observation reads the new main. It is still unknown, never green.
    require(ref["object"]["sha"] == sha, "main_moved")


def inventory(api, sha):
    rows = collection(api.get(
        f"actions/runs?event=merge_group&head_sha={sha}&per_page=100&page=1"), "workflow_runs")
    # No success/completed filter: a later failed, cancelled or running attempt
    # cannot disappear behind an earlier success. Multiple run IDs are unknown;
    # creation ordering does not establish authority after an old run is rerun.
    matches = [row for row in rows if row.get("path") == WORKFLOW_PATH
               or row.get("workflow_id") == WORKFLOW_ID]
    require(len(matches) == 1, "missing_or_ambiguous_native_run")
    return matches[0]


def run_identity(run, sha):
    require(type(run) is dict, "malformed_run")
    require(positive(run.get("id")) and positive(run.get("run_attempt"))
            and positive(run.get("run_number")) and positive(run.get("check_suite_id")), "invalid_run_identity")
    require(run.get("workflow_id") == WORKFLOW_ID and run.get("path") == WORKFLOW_PATH
            and run.get("event") == "merge_group" and run.get("head_sha") == sha
            and run.get("display_title") == f"Merge queue {sha}", "wrong_native_producer")
    for key in ("repository", "head_repository"):
        owner = run.get(key, {})
        require(type(owner) is dict and owner.get("id") == REPOSITORY_ID
                and owner.get("full_name") == REPOSITORY, "wrong_run_repository")
    branch = run.get("head_branch", "")
    require(type(branch) is str and re.fullmatch(
        r"gh-readonly-queue/main/pr-[1-9][0-9]*-[0-9a-f]{40}", branch), "unbound_queue_ref")
    references = run.get("referenced_workflows")
    require(type(references) is list and len(references) == len(REUSABLES), "unsupported_workflow_sources")
    expected = {f"{REPOSITORY}/.github/workflows/{name}@{sha}" for name in REUSABLES}
    require(all(type(row) is dict and row.get("sha") == sha
                and row.get("ref") == f"refs/heads/{branch}" for row in references)
            and {row.get("path") for row in references} == expected, "wrong_workflow_source")
    return (run["id"], run["run_number"], run["run_attempt"], run["check_suite_id"],
            branch, run.get("status"), run.get("conclusion"))


def check_id(job):
    prefix = f"https://api.github.com/repos/{REPOSITORY}/check-runs/"
    url = job.get("check_run_url")
    require(type(url) is str and url.startswith(prefix)
            and re.fullmatch(r"[1-9][0-9]{0,19}", url[len(prefix):]), "invalid_native_check_url")
    return int(url[len(prefix):])


def job_inventory(api, run, sha):
    run_id, attempt = run["id"], run["run_attempt"]
    rows = collection(api.get(
        f"actions/runs/{run_id}/attempts/{attempt}/jobs?per_page=100&page=1"), "jobs")
    jobs, ids, checks = {}, set(), set()
    for row in rows:
        job_id, name = row.get("id"), row.get("name")
        require(positive(job_id) and type(name) is str and name
                and job_id not in ids and name not in jobs, "ambiguous_job_inventory")
        linked = check_id(row)
        require(linked not in checks, "duplicate_native_check")
        checks.add(linked)
        require(row.get("run_id") == run_id and row.get("run_attempt") == attempt
                and row.get("head_sha") == sha and row.get("head_branch") == run["head_branch"]
                and row.get("html_url") == f"https://github.com/{REPOSITORY}/actions/runs/{run_id}/job/{job_id}",
                "wrong_job_subject_or_attempt")
        ids.add(job_id)
        jobs[name] = row
    require(RESULT in jobs, "missing_native_result")
    return jobs


def native_result(api, run, jobs, sha):
    result = jobs[RESULT]
    rows = collection(api.get(
        f"commits/{sha}/check-runs?check_name=Ripr%20Rust%20Small%20Result&filter=all&per_page=100&page=1"), "check_runs")
    matches = [row for row in rows if row.get("id") == check_id(result)]
    require(len(matches) == 1, "missing_or_ambiguous_result_check")
    verify_check(matches[0], result, run, sha)
    return result


def verify_check(check, job, run, sha):
    require(check.get("id") == check_id(job) and check.get("name") == job["name"]
            and check.get("head_sha") == sha and check.get("check_suite", {}).get("id") == run["check_suite_id"]
            and check.get("app", {}).get("id") == APP_ID and check.get("app", {}).get("slug") == "github-actions"
            and check.get("details_url") == job["html_url"] and check.get("status") == job.get("status")
            and check.get("conclusion") == job.get("conclusion"), "wrong_check_provenance")


def require_ordered_steps(job, names):
    steps = job.get("steps")
    require(type(steps) is list and all(type(step) is dict for step in steps),
            "missing_packed_producer_steps")
    positions = []
    for name in names:
        matches = [(index, step) for index, step in enumerate(steps) if step.get("name") == name]
        require(len(matches) == 1 and matches[0][1].get("status") == "completed"
                and matches[0][1].get("conclusion") == "success",
                "missing_or_failed_packed_producer_control")
        positions.append(matches[0][0])
    require(positions == sorted(positions), "misordered_packed_producer_controls")


def judge(run, jobs, result):
    require(run.get("status") == "completed" and result.get("status") == "completed", "qualification_incomplete")
    if result.get("conclusion") in {"failure", "timed_out", "action_required", "startup_failure"}:
        require(run.get("conclusion") in {"failure", "timed_out", "action_required", "startup_failure"},
                "inconsistent_native_conclusions")
        return "red", "landed_native_qualification_failed"
    require(run.get("conclusion") == "success" and result.get("conclusion") == "success", "qualification_not_successful")
    sweep = {SUPERSEDED_SWEEP} & set(jobs)
    require(all(jobs[name].get("status") == "completed"
                and jobs[name].get("conclusion") in {"success", "failure", "skipped"} for name in sweep),
            "incomplete_superseded_sweep")
    require(all(row.get("status") == "completed" and row.get("conclusion") in {"success", "skipped"}
                for name, row in jobs.items() if name not in sweep), "incomplete_or_failed_native_job")
    steps = result.get("steps")
    require(type(steps) is list and all(type(step) is dict for step in steps), "missing_result_steps")
    for name in RESULT_STEPS:
        matches = [step for step in steps if step.get("name") == name]
        require(len(matches) == 1 and matches[0].get("status") == "completed"
                and matches[0].get("conclusion") == "success", "missing_or_failed_result_control")
    require(all(name in jobs and jobs[name].get("conclusion") == "success" for name in CORE), "missing_admission_or_selection")
    # #14200 removes inventory and private-host legs from new qualifications.
    # A complete historical hosted-fallback layout remains observable; missing
    # or mixed historical jobs cannot impersonate the current hosted layout.
    legacy = set(jobs) & (UNSELECTED | {LEGACY_ROUTE})
    require(not legacy or legacy == UNSELECTED | {LEGACY_ROUTE}, "partial_historical_execution_route")
    if legacy:
        require(jobs[LEGACY_ROUTE].get("conclusion") == "success"
                and all(jobs[name].get("conclusion") == "skipped" for name in UNSELECTED),
                "unsupported_execution_route")
    # Recognize the native producer layout, not changed-file applicability.
    # Result has already enforced which route and optional extension were due.
    if jobs.get(DOCS, {}).get("conclusion") == "success":
        required = {DOCS}
        skipped = {"Ripr Rust Small on GitHub Hosted", TESTS}
    elif PACKED in jobs:
        require(not (SHARDS & jobs.keys()), "mixed_packed_and_parallel_layout")
        require_ordered_steps(jobs[PACKED], PACKED_STEPS)
        require_ordered_steps(jobs.get(VERIFY, {}), VERIFY_STEPS)
        required = {GATES, VERIFY, PACKED}
        skipped = {DOCS}
    else:
        required = {GATES, VERIFY, *SHARDS}
        skipped = {DOCS}
    if GATES in required:
        # Both test layouts share the gates lane (#19021 packed, two shards).
        # A run without the evidence job is the earlier generation only when its
        # gates job carries the green evidence step; otherwise the job is due.
        inline = [step for step in jobs.get(GATES, {}).get("steps") or [] if step.get("name") == EVIDENCE_STEP]
        if EVIDENCE in jobs or not legacy and [step.get("conclusion") for step in inline] != ["success"]:
            require(not legacy and not inline, "mixed_evidence_generation")
            required.add(EVIDENCE)
        # The Perl library tests have their own job. A run without it is an
        # earlier generation only if its exact historical owner shows the green
        # step: the evidence job alone (#20418), or before that test shard 1,
        # whose matrix twin on shard 2 carried the same step skipped. A
        # retired-route layout predates both rules. A run from before the step
        # existed (#17207) shows it nowhere and reads unknown by design.
        perl_steps = {name: [(step.get("status"), step.get("conclusion"))
                             for step in jobs.get(name, {}).get("steps") or [] if step.get("name") == PERL_STEP]
                      for name in (EVIDENCE, *SHARD_ORDER)}
        ran, unused = [("completed", "success")], [("completed", "skipped")]
        if PERL in jobs:
            require(not legacy and not any(perl_steps.values()), "mixed_perl_generation")
            # A green job whose test step was skipped, absent or repeated is
            # not evidence that the tests ran.
            steps = jobs[PERL].get("steps")
            require(type(steps) is list and all(type(step) is dict for step in steps)
                    and [(step.get("status"), step.get("conclusion")) for step in steps
                         if step.get("name") == PERL_STEP] == ran,
                    "missing_or_failed_perl_library_tests")
            required.add(PERL)
        elif not legacy:
            found = tuple(perl_steps[name] for name in (EVIDENCE, *SHARD_ORDER))
            require(found == (ran, [], []) or found[:2] == ([], ran) and found[2] in ([], unused),
                    "missing_or_failed_perl_library_tests")
    # The routed workflow added both failure stops together. Green runs from
    # that generation include both skipped rows; earlier runs have neither.
    if not FAILURE_STOPS.isdisjoint(jobs):
        require(not legacy, "failure_stops_on_retired_execution_route")
        skipped.update(FAILURE_STOPS)
    require(not (legacy and sweep), "superseded_sweep_on_retired_execution_route")
    # It only runs on an H merge-ready request, so a main run carries it skipped
    # or, before its generation, not at all; it is never proof here.
    if ADMISSION_POLICY in jobs:
        require(not legacy, "admission_policy_on_retired_execution_route")
        skipped.add(ADMISSION_POLICY)
    if REFUSAL_HYGIENE in jobs:
        require(not legacy, "refusal_hygiene_on_retired_execution_route")
        skipped.add(REFUSAL_HYGIENE)
    require(all(name in jobs and jobs[name].get("conclusion") == "success" for name in required)
            and all(name in jobs and jobs[name].get("conclusion") == "skipped" for name in skipped),
            "incomplete_or_unsupported_producer_layout")
    extension = {name for name in jobs if name.startswith("vscode extension e2e")}
    require(extension in ({"vscode extension e2e"}, {"vscode extension e2e / vscode"}), "unsupported_extension_layout")
    extension_name = next(iter(extension))
    require(jobs[extension_name]["conclusion"] == ("skipped" if extension_name == "vscode extension e2e" else "success"),
            "incomplete_extension_producer")
    require(set(jobs) == CORE | legacy | required | skipped | extension | sweep | {RESULT},
            "unsupported_or_extra_job_layout")
    return "green", "exact_landed_native_qualification_observed"


def hosted_stack(api, run, jobs, sha, freeze):
    """Compare with the operator's independently sealed roster. Freeze trunk and
    ordered PR heads before enrollment, then bind their native entry IDs.

    The terminal checkout observation is scoped to the hosted gates job. Native
    Result still owns the required jobs. This grants no qualification authority.
    """
    def oid(value):
        return type(value) is str and re.fullmatch(r"[0-9a-f]{40}", value)

    require(type(freeze) is dict and set(freeze) == {"trunk", "members", "workflow_blobs"}
            and oid(freeze["trunk"]) and freeze["trunk"] != sha, "invalid_frozen_trunk")
    members = freeze["members"]
    require(type(members) is list and 1 < len(members) <= 100, "invalid_frozen_stack_size")
    for row in members:
        require(type(row) is dict and set(row) == {"pr", "head", "queue_entry"}
                and positive(row["pr"]) and oid(row["head"]) and type(row["queue_entry"]) is str
                and re.fullmatch(r"[!-~]{1,255}", row["queue_entry"]), "invalid_frozen_member")
    for key in ("pr", "head", "queue_entry"):
        require(len({row[key] for row in members}) == len(members), "ambiguous_frozen_stack")
    tip = members[-1]
    require(run["head_branch"] in {f"gh-readonly-queue/main/pr-{tip['pr']}-{suffix}"
                                   for suffix in (tip["head"], freeze["trunk"])}, "wrong_frozen_tip")
    require(run["run_attempt"] == 1 and GATES in jobs, "unsupported_stack_attempt_or_route")
    # Pin the emitter and its caller to reviewed blob IDs supplied independently of G.
    pins = freeze["workflow_blobs"]
    require(type(pins) is dict and set(pins) == {WORKFLOW_PATH, ".github/workflows/rust-gates.yml"},
            "missing_reviewed_workflows")
    for path, expected in pins.items():
        require(oid(expected), "invalid_reviewed_workflow")
        file = api.get(f"contents/{path}?ref={sha}")
        require(file.get("type") == "file" and file.get("path") == path and file.get("sha") == expected,
                "changed_workflow_source")
    # GitHub may send a speculative predecessor as event base. A suffix cannot
    # speak for earlier members: walk every immutable single-parent squash to B.
    cursor = sha
    for member in reversed(members):
        commit = api.get(f"git/commits/{cursor}")
        parents = commit.get("parents")
        message = commit.get("message")
        require(commit.get("sha") == cursor and oid(commit.get("tree", {}).get("sha"))
                and type(parents) is list and len(parents) == 1 and oid(parents[0].get("sha"))
                and type(message) is str and message.partition("\n")[0].endswith(f"(#{member['pr']})"),
                "wrong_frozen_squash_chain")
        if cursor == sha:
            tree = commit["tree"]["sha"]
        cursor = parents[0]["sha"]
    require(cursor == freeze["trunk"], "wrong_frozen_squash_base")
    gates = jobs[GATES]
    linked = check_id(gates)
    verify_check(api.get(f"check-runs/{linked}"), gates, run, sha)
    steps = gates.get("steps")
    require(type(steps) is list, "missing_hosted_receipt_step")
    emitters = [step for step in steps if step.get("name") == "Record hosted group checkout"]
    require(len(emitters) == 1 and emitters[0].get("status") == "completed"
            and emitters[0].get("conclusion") == "success", "missing_hosted_receipt_step")
    payload = dict(schema="hosted-group-v1", repository=REPOSITORY, base=freeze["trunk"], group=sha,
                   tree=tree, run=str(run["id"]), attempt=str(run["run_attempt"]),
                   check=str(linked), members=members)
    encoded = json.dumps(payload, ensure_ascii=False, sort_keys=True, separators=(",", ":")) + "\n"
    digest = hashlib.sha256(encoded.encode()).hexdigest()
    prefix = "Hosted group receipt "
    markers = [step for step in jobs[RESULT]["steps"] if step["name"].startswith(prefix)]
    require(len(markers) == 1 and markers[0]["name"] == prefix + digest and markers[0].get("status") == "completed"
            and markers[0].get("conclusion") == "success", "missing_or_mismatched_hosted_group_receipt")
    return digest


def observe(repository, sha, api, freeze=None):
    observation = {"verdict": "unknown", "reason": "observation_unavailable", "sha": sha,
                   "run_id": None, "run_attempt": None, "run_url": None}
    try:
        require(repository == REPOSITORY and type(sha) is str
                and re.fullmatch(r"[0-9a-f]{40}", sha), "invalid_observation_subject")
        current_main(api, sha)
        selected = inventory(api, sha)
        identity = run_identity(selected, sha)
        run = api.get(f"actions/runs/{selected['id']}")
        require(run_identity(run, sha) == identity, "run_changed_during_observation")
        observation.update(run_id=run["id"], run_attempt=run["run_attempt"],
                           run_url=f"https://github.com/{REPOSITORY}/actions/runs/{run['id']}")
        jobs = job_inventory(api, run, sha)
        result = native_result(api, run, jobs, sha)
        verdict, reason = judge(run, jobs, result)
        digest = None
        if freeze is not None and verdict == "green":
            digest = hosted_stack(api, run, jobs, sha, freeze)
        # Fence this read-only observation against main movement, another run,
        # or a new attempt. No receipt grants admission or mutation authority.
        require(run_identity(api.get(f"actions/runs/{run['id']}"), sha) == identity
                and run_identity(inventory(api, sha), sha) == identity, "run_superseded_during_observation")
        current_main(api, sha)
        observation.update(verdict=verdict, reason=reason)
        if digest is not None:
            observation["hosted_group_digest"] = digest
    except (Unknown, KeyError, TypeError, AttributeError) as error:
        observation["reason"] = str(error) if isinstance(error, Unknown) else "malformed_native_evidence"
    return observation


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repository", required=True)
    parser.add_argument("--sha", required=True)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--frozen-stack", type=Path, help="Independently frozen trunk, ordered members and reviewed workflow blobs")
    args = parser.parse_args()
    freeze = None
    if args.frozen_stack is not None:
        try:
            with args.frozen_stack.open("rb") as source:
                raw = source.read(65537)
            def unique_keys(pairs):
                result = dict(pairs)
                if len(result) != len(pairs):
                    raise ValueError("ambiguous freeze")
                return result
            freeze = json.loads(raw, object_pairs_hook=unique_keys) if len(raw) <= 65536 else False
            if freeze is None:
                freeze = False
        except (OSError, ValueError, RecursionError):
            freeze = False
    observation = observe(args.repository, args.sha, GitHub(), freeze)
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(observation, sort_keys=True) + "\n")
    summary = ("### Landed native qualification\n\n"
               f"- Observed main: `{observation['sha']}`\n"
               f"- Verdict: **{observation['verdict']}** ({observation['reason']})\n"
               f"- Native run: {observation['run_url'] or 'unestablished'}; attempt {observation['run_attempt']}\n\n"
               "This reads prior exact-G qualification. It runs no product proof and grants no merge authority.\n")
    if os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as output:
            output.write(summary)
    print(summary, end="")
    return 0 if observation["verdict"] == "green" else 1


if __name__ == "__main__":
    raise SystemExit(main())
