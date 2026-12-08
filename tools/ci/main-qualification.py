"""Observe prior native qualification of exact landed main; never execute proof.

This advisory reader accepts only G=M, the installed Actions producer, and its
current complete attempt. The existing required Result owns applicability and
proof aggregation. These checks bind that result to native facts and recognize
the current hosted two-shard/docs layouts; they are not another proof planner.
"""

import argparse
import base64
import binascii
from enum import Enum
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import time


REPOSITORY = "EffortlessMetrics/ripr-swarm"
REPOSITORY_ID = 1243918801
WORKFLOW_ID = 279777287
WORKFLOW_PATH = ".github/workflows/routed-rust.yml"
APP_ID = 15368
RESULT = "Ripr Rust Small Result"
GATES = "Ripr Rust Small on GitHub Hosted / Rust gates"
TESTS = "Ripr Rust Small tests on GitHub Hosted"
SHARDS = {f"{TESTS} / Rust tests shard {i} of 2" for i in (1, 2)}
VERIFY = f"{TESTS} / Rust test shards verify"
DOCS = "Ripr Docs Gate"
CORE = {"Detect Docs-Only Surface", "Admit PR Candidate", "vscode surface"}
PREFLIGHT = "Repo Policy Preflight"
STOP_JOBS = {
    "stop-group-after-gate-failure": "Stop the merge group after a hosted gate failure",
    "stop-group-after-test-failure": "Stop the merge group after a hosted test failure",
}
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


class Unknown(ValueError):
    pass


class ProducerLayout(Enum):
    HOSTED = "hosted"
    LEGACY = "legacy"
    PREFLIGHT = "preflight"
    HOSTED_STOPS = "hosted_stops"
    PREFLIGHT_STOPS = "preflight_stops"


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
        remaining = self.deadline - time.monotonic()
        require(remaining > 0, "read_budget_exhausted")
        try:
            completed = subprocess.run(
                ["gh", "api", "--hostname", "github.com", "--method", "GET",
                 f"repos/{REPOSITORY}/{suffix}"],
                capture_output=True, check=False, timeout=min(15, remaining),
            )
            require(completed.returncode == 0, "native_read_failed")
            require(len(completed.stdout) <= 4 * 1024 * 1024, "native_response_too_large")
            return json.loads(completed.stdout)
        except (OSError, subprocess.TimeoutExpired, UnicodeDecodeError, json.JSONDecodeError) as error:
            raise Unknown("native_read_unavailable") from error


def current_main(api, sha):
    ref = api.get("git/ref/heads/main")
    require(type(ref) is dict and ref.get("ref") == "refs/heads/main"
            and ref.get("object", {}).get("type") == "commit"
            and ref.get("object", {}).get("sha") == sha, "main_moved_or_unreadable")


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


def classify_layout(source):
    """Recognize only the repository's explicit block job map, not arbitrary YAML.

    Unknown syntax stays unknown. Native results cannot select an older layout
    by omitting a current prerequisite from the observed job inventory.
    """
    require(type(source) is str and "\t" not in source and "\r" not in source
            and "\0" not in source, "unsupported_workflow_layout_source")
    roots, jobs, current = set(), {}, None
    in_jobs = False
    for line in source.split("\n"):
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        if not line.startswith(" "):
            match = re.fullmatch(r"([a-z][a-z_-]*):(.*)", line)
            require(match is not None, "unsupported_workflow_root")
            key, value = match.groups()
            require(key in {"name", "run-name", "on", "permissions", "concurrency", "env", "jobs"}
                    and key not in roots, "ambiguous_workflow_root")
            roots.add(key)
            in_jobs = key == "jobs"
            if in_jobs:
                require(not value.strip(), "unsupported_workflow_job_map")
            continue
        if not in_jobs:
            continue
        if line.startswith("  ") and not line.startswith("   "):
            match = re.fullmatch(r"  ([a-z][a-z0-9-]*):", line)
            require(match is not None and match[1] not in jobs, "ambiguous_workflow_job_map")
            current = match[1]
            jobs[current] = []
        else:
            require(current is not None and line.startswith("    ")
                    and not line.startswith("    <<:"), "unsupported_workflow_job_map")
            jobs[current].append(line)
    hosted = {"detect-docs-only", "admission", "rust-github", "rust-github-tests",
              "docs-gate", "vscode-select", "vscode-e2e", "result"}
    stops = set(jobs) & STOP_JOBS.keys()
    if stops:
        require(stops == STOP_JOBS.keys() and all(
            [line for line in jobs[key] if line.startswith("    name:")] == [f"    name: {display}"]
            for key, display in STOP_JOBS.items()), "unsupported_stop_layout")
    if set(jobs) == hosted | stops:
        return ProducerLayout.HOSTED_STOPS if stops else ProducerLayout.HOSTED
    if set(jobs) == hosted | {"route", "rust-cx43", "rust-cpx42", "rust-cx53"}:
        return ProducerLayout.LEGACY
    require(set(jobs) == hosted | stops | {"policy-preflight"}
            and [line for line in jobs["policy-preflight"] if line.startswith("    name:")]
            == [f"    name: {PREFLIGHT}"], "unsupported_workflow_layout")
    return ProducerLayout.PREFLIGHT_STOPS if stops else ProducerLayout.PREFLIGHT


def producer_layout(api, sha):
    require(type(sha) is str and re.fullmatch(r"[0-9a-f]{40}", sha), "invalid_layout_subject")
    suffix = f"contents/{WORKFLOW_PATH}?ref={sha}"
    file = api.get(suffix)
    require(type(file) is dict and file.get("type") == "file"
            and file.get("path") == WORKFLOW_PATH and file.get("encoding") == "base64"
            and file.get("url") == f"https://api.github.com/repos/{REPOSITORY}/{suffix}"
            and type(file.get("size")) is int and 0 < file["size"] <= 256 * 1024
            and type(file.get("content")) is str and len(file["content"]) <= 512 * 1024,
            "unbound_workflow_layout_source")
    try:
        raw = base64.b64decode(file["content"].replace("\n", ""), validate=True)
        require(len(raw) == file["size"] and file.get("sha") == hashlib.sha1(
            f"blob {len(raw)}\0".encode() + raw).hexdigest(), "workflow_layout_blob_mismatch")
        return classify_layout(raw.decode("utf-8"))
    except (ValueError, binascii.Error, UnicodeDecodeError) as error:
        if isinstance(error, Unknown):
            raise
        raise Unknown("invalid_workflow_layout_content") from error


def judge(run, jobs, result, *, layout):
    require(type(layout) is ProducerLayout, "missing_producer_layout")
    require(run.get("status") == "completed" and result.get("status") == "completed", "qualification_incomplete")
    if result.get("conclusion") in {"failure", "timed_out", "action_required", "startup_failure"}:
        require(run.get("conclusion") in {"failure", "timed_out", "action_required", "startup_failure"},
                "inconsistent_native_conclusions")
        return "red", "landed_native_qualification_failed"
    require(run.get("conclusion") == "success" and result.get("conclusion") == "success", "qualification_not_successful")
    require(all(row.get("status") == "completed" and row.get("conclusion") in {"success", "skipped"}
                for row in jobs.values()), "incomplete_or_failed_native_job")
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
    legacy = UNSELECTED | {LEGACY_ROUTE} if layout is ProducerLayout.LEGACY else set()
    require(set(jobs) & (UNSELECTED | {LEGACY_ROUTE}) == legacy, "partial_historical_execution_route")
    if legacy:
        require(jobs[LEGACY_ROUTE].get("conclusion") == "success"
                and all(jobs[name].get("conclusion") == "skipped" for name in UNSELECTED),
                "unsupported_execution_route")
    # Recognize the native producer layout, not changed-file applicability.
    # Result has already enforced which route and optional extension were due.
    if jobs.get(DOCS, {}).get("conclusion") == "success":
        required = {DOCS}
        skipped = {"Ripr Rust Small on GitHub Hosted", TESTS}
    else:
        required = {GATES, VERIFY, *SHARDS}
        skipped = {DOCS}
    require(all(name in jobs and jobs[name].get("conclusion") == "success" for name in required)
            and all(name in jobs and jobs[name].get("conclusion") == "skipped" for name in skipped),
            "incomplete_or_unsupported_producer_layout")
    extension = {name for name in jobs if name.startswith("vscode extension e2e")}
    require(extension in ({"vscode extension e2e"}, {"vscode extension e2e / vscode"}), "unsupported_extension_layout")
    extension_name = next(iter(extension))
    require(jobs[extension_name]["conclusion"] == ("skipped" if extension_name == "vscode extension e2e" else "success"),
            "incomplete_extension_producer")
    preflight = {PREFLIGHT} if layout in (ProducerLayout.PREFLIGHT, ProducerLayout.PREFLIGHT_STOPS) else set()
    require(not preflight or jobs.get(PREFLIGHT, {}).get("conclusion") == "success",
            "missing_or_failed_policy_preflight")
    stops = set(STOP_JOBS.values()) if layout in (ProducerLayout.HOSTED_STOPS, ProducerLayout.PREFLIGHT_STOPS) else set()
    require(all(jobs.get(name, {}).get("conclusion") == "skipped" for name in stops), "missing_or_active_stop_job")
    require(set(jobs) == CORE | stops | legacy | preflight | required | skipped | extension | {RESULT}, "unsupported_or_extra_job_layout")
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
        verdict, reason = judge(run, jobs, result, layout=producer_layout(api, sha))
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
