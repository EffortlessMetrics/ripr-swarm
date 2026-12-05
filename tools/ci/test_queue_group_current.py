"""Execute the composite's real Bash guard and retained phase boundaries offline."""

import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[2]
ACTION = ROOT / ".github/actions/queue-group-current/action.yml"
REPOSITORY = "EffortlessMetrics/ripr-swarm"
API = "https://api.github.com/repos/" + REPOSITORY
SUITE = Path(tempfile.mkdtemp(prefix="ripr-queue-current-controls-"))
BOUNDARIES = {
    ".github/workflows/rust-gates.yml": (
        "Verify admitted integration before proof",
        "Repository policy preflight",
        "Strict all-features ripr Clippy",
        "Verdict corpora",
        "PR evidence",
    ),
    ".github/workflows/rust-test-shards.yml": (
        "Build the test binaries one memory-heavy crate at a time",
        "Required Rust tests (shard ${{ matrix.shard }} of 2)",
    ),
}
SHARDS = ".github/workflows/rust-test-shards.yml"
CLIPPY = "Strict Rust-only ripr library Clippy"


def workflow_steps(workflow):
    return re.split(r"(?m)^      - ", (ROOT / workflow).read_text())[1:]


def named_step(workflow, name):
    steps = [step for step in workflow_steps(workflow) if step.startswith("name: " + name + "\n")]
    if len(steps) != 1:
        raise AssertionError("missing or ambiguous retained step: " + name)
    return steps[0]


def condition_allows(step, outcomes, shard=2, cancelled=False, prior_failure=False):
    """Evaluate the small retained step condition; reject unhandled syntax."""
    matches = re.findall(r"(?m)^        if: \$\{\{ (.*?) \}\}$", step)
    if not matches:
        return not prior_failure and not cancelled
    if len(matches) != 1:
        raise AssertionError("ambiguous production step condition")
    terms = matches[0].split(" && ")
    values = []
    for term in terms:
        if term == "matrix.shard == 2":
            values.append(shard == 2)
        elif term == "!cancelled()":
            values.append(not cancelled)
        else:
            match = re.fullmatch(r"steps\.([a-z-]+)\.outcome (!=|==) '([a-z]+)'", term)
            if not match:
                raise AssertionError("unhandled production condition term: " + term)
            name, operator, value = match.groups()
            equal = outcomes.get(name, "skipped") == value
            values.append(equal if operator == "==" else not equal)
    # GitHub's status function disables the implicit success() restriction.
    return all(values) and ("!cancelled()" in terms or not prior_failure)


def actual_guard():
    text = ACTION.read_text()
    marker = "      run: |\n"
    if text.count(marker) != 1:
        raise AssertionError("expected one real composite run block")
    lines = text.split(marker, 1)[1].splitlines()
    if not lines or any(line and not line.startswith("        ") for line in lines):
        raise AssertionError("unexpected composite run block boundary")
    return "\n".join(line[8:] if line else "" for line in lines)


def phase_guard(workflow, phase):
    """Replay only the actual immediately preceding composite invocation."""
    steps = workflow_steps(workflow)
    selected = [i for i, step in enumerate(steps) if step.startswith("name: " + phase + "\n")]
    if len(selected) != 1:
        raise AssertionError("missing or ambiguous retained proof phase: " + phase)
    index = selected[0]
    if index and "\n        uses: ./.github/actions/queue-group-current\n" in steps[index - 1]:
        previous = steps[index - 1]
        if re.search(r"(?m)^        (?:if|continue-on-error):", previous):
            raise AssertionError("phase guard cannot be conditionally skipped or ignored")
        return actual_guard()
    return ": # No guard is installed at this production boundary."


class Fixture:
    def __init__(self, number=16694):
        self.root = Path(tempfile.mkdtemp(prefix="case-", dir=SUITE))
        self.repo = self.root / "repo"
        self.repo.mkdir()
        self.bin = self.root / "bin"
        self.bin.mkdir()
        self.frame = self.root / "frame"
        self.calls = self.root / "calls"
        self.marker = self.root / "producer-started"
        self.summary = self.root / "summary"
        self.env = {
            key: value
            for key, value in os.environ.items()
            if not key.startswith("GIT_")
            and key not in ("GH_TOKEN", "GITHUB_TOKEN", "BASH_ENV", "ENV", "SHELLOPTS", "BASHOPTS")
            and not key.startswith("BASH_FUNC_")
        }
        self.env.update({
            "GIT_CONFIG_GLOBAL": "/dev/null",
            "GIT_CONFIG_NOSYSTEM": "1",
            "GIT_ALLOW_PROTOCOL": "file",
            "GIT_AUTHOR_NAME": "queue fixture",
            "GIT_AUTHOR_EMAIL": "queue@example.invalid",
            "GIT_COMMITTER_NAME": "queue fixture",
            "GIT_COMMITTER_EMAIL": "queue@example.invalid",
        })
        self.git("-c", "init.templateDir=", "init", "-q")
        self.git("-c", "core.hooksPath=/dev/null", "commit", "--allow-empty", "-qm", str(self.root))
        self.sha = self.git("rev-parse", "HEAD").strip()
        self.ref = f"refs/heads/gh-readonly-queue/main/pr-{number}-" + "a" * 40
        stub = self.bin / "gh"
        stub.write_text(
            "#!/usr/bin/env bash\nset -u\n"
            "printf '%s\\0' \"$@\" >> \"$FIXTURE_CALLS\"\n"
            "if [ \"${FIXTURE_SLEEP:-0}\" != 0 ]; then sleep \"$FIXTURE_SLEEP\"; fi\n"
            "cat \"$FIXTURE_FRAME\"\nexit \"${FIXTURE_EXIT:-0}\"\n"
        )
        stub.chmod(0o700)
        self.env.update({
            "PATH": str(self.bin) + os.pathsep + self.env["PATH"],
            "GH_TOKEN": "fixture-only-no-credential",
            "QUEUE_EVENT": "merge_group",
            "QUEUE_ACTION": "checks_requested",
            "QUEUE_SERVER": "https://github.com",
            "QUEUE_REPOSITORY": REPOSITORY,
            "QUEUE_BASE_REF": "refs/heads/main",
            "QUEUE_HEAD_REF": self.ref,
            "QUEUE_HEAD_SHA": self.sha,
            "QUEUE_NATIVE_REF": self.ref,
            "QUEUE_NATIVE_SHA": self.sha,
            "RUNNER_TEMP": str(self.root),
            "GITHUB_STEP_SUMMARY": str(self.summary),
            "FIXTURE_CALLS": str(self.calls),
            "FIXTURE_FRAME": str(self.frame),
            "FIXTURE_PRODUCER": str(self.marker),
        })

    def git(self, *args):
        return subprocess.run(
            ["git", *args], cwd=self.repo, env=self.env,
            capture_output=True, text=True, check=True, timeout=10,
        ).stdout

    def row(self, ref=None, sha=None):
        ref = self.ref if ref is None else ref
        sha = self.sha if sha is None else sha
        return {
            "ref": ref,
            "url": API + "/git/refs/" + ref.removeprefix("refs/"),
            "object": {"type": "commit", "sha": sha, "url": API + "/git/commits/" + sha},
        }

    def respond(self, rows, status="200 OK", headers="Content-Type: application/json\r\n"):
        body = rows if isinstance(rows, bytes) else json.dumps(rows).encode()
        self.frame.write_bytes(("HTTP/2.0 " + status + "\r\n" + headers + "\r\n").encode() + body)

    def run(self, code=None, updates=None, prefix=""):
        self.marker.unlink(missing_ok=True)
        self.summary.unlink(missing_ok=True)
        self.calls.unlink(missing_ok=True)
        env = self.env | (updates or {})
        source = actual_guard() if code is None else code
        script = "set -e\n" + prefix + "\n(\n" + source + "\n)\nprintf 'started\\n' > \"$FIXTURE_PRODUCER\"\n"
        (self.root / "executed.sh").write_text(script)
        result = subprocess.run(
            ["bash", "--noprofile", "--norc", "-c", script], cwd=self.repo,
            env=env, capture_output=True, text=True, timeout=12,
        )
        (self.root / "stdout").write_text(result.stdout)
        (self.root / "stderr").write_text(result.stderr)
        return result


class QueueGroupCurrent(unittest.TestCase):
    def assert_continues(self, fixture, result, status="unknown"):
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertTrue(fixture.marker.exists(), "the retained next phase did not execute")
        self.assertIn("queue_group_currentness=" + status, result.stdout)

    def assert_withheld(self, fixture, result, reason):
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertFalse(fixture.marker.exists(), "obsolete composition reached the next producer")
        self.assertIn("queue_group_currentness=superseded reason=" + reason, result.stdout)

    def test_exact_current_ref_runs_the_next_phase(self):
        f = Fixture()
        f.respond([f.row()])
        self.assert_continues(f, f.run(), "current")
        self.assertEqual(f.calls.read_bytes().split(b"\0")[:-1], [
            b"api", b"--hostname", b"github.com", b"--method", b"GET", b"--include",
            ("repos/" + REPOSITORY + "/git/matching-refs/" + f.ref.removeprefix("refs/")).encode(),
        ])

    def test_absent_exact_ref_withholds_the_next_phase(self):
        f = Fixture()
        f.respond([])
        self.assert_withheld(f, f.run(), "exact_ref_absent")

    def test_replaced_exact_ref_withholds_the_next_phase(self):
        f = Fixture()
        f.respond([f.row(sha="b" * 40)])
        self.assert_withheld(f, f.run(), "exact_ref_changed")

    def test_prefix_collision_is_not_the_exact_ref(self):
        f = Fixture()
        f.respond([f.row(ref=f.ref + "-other")])
        self.assert_withheld(f, f.run(), "exact_ref_absent")

    def test_malformed_ref_or_sha_cannot_withhold_proof(self):
        f = Fixture()
        for row in (f.row(sha="d" * 40 + "\n"), f.row(ref=f.ref + "..foo"),
                    f.row(ref=f.ref + "\nrefs/heads/other"), f.row(ref=f.ref + "\0other")):
            with self.subTest(row=row):
                f.respond([row])
                result = f.run()
                self.assert_continues(f, result)
                self.assertIn("reason=invalid_ref_collection", result.stdout)

    def test_two_independent_native_groups_both_continue(self):
        for number in (16694, 16719):
            with self.subTest(number=number):
                f = Fixture(number)
                f.respond([f.row()])
                self.assert_continues(f, f.run(), "current")

    def test_wrong_native_subject_does_not_read_or_withhold(self):
        changes = (
            {"QUEUE_ACTION": "destroyed"},
            {"QUEUE_ACTION": ""},
            {"GH_TOKEN": ""},
            {"QUEUE_REPOSITORY": "another/repository"},
            {"QUEUE_SERVER": "https://example.invalid"},
            {"QUEUE_BASE_REF": "refs/heads/release"},
            {"QUEUE_HEAD_REF": "refs/heads/main"},
            {"QUEUE_HEAD_REF": "refs/heads/gh-readonly-queue/main/pr-0-" + "a" * 40},
            {"QUEUE_HEAD_SHA": "invalid"},
            {"QUEUE_NATIVE_SHA": "b" * 40},
            {"QUEUE_NATIVE_REF": "refs/heads/main"},
            {"QUEUE_HEAD_SHA": "b" * 40, "QUEUE_NATIVE_SHA": "b" * 40},
        )
        for change in changes:
            with self.subTest(change=change):
                f = Fixture()
                f.respond([])
                self.assert_continues(f, f.run(updates=change))
                self.assertFalse(f.calls.exists(), "unbound subject reached the API")

    def test_non_queue_routes_do_not_read_or_withhold(self):
        for event in ("pull_request", "workflow_dispatch", "push"):
            with self.subTest(event=event):
                f = Fixture()
                f.respond([])
                self.assert_continues(f, f.run(updates={"QUEUE_EVENT": event}), "not_applicable")
                self.assertFalse(f.calls.exists())

    def test_http_errors_are_unknown_even_with_an_empty_array(self):
        for status in ("403 Forbidden", "404 Not Found", "409 Conflict", "429 Too Many Requests", "500 Error", "502 Error", "503 Error", "504 Error"):
            with self.subTest(status=status):
                f = Fixture()
                f.respond([], status=status)
                self.assert_continues(f, f.run())

    def test_native_transport_failure_cannot_supply_absence(self):
        for native in ("1", "37", "124"):
            with self.subTest(native=native):
                f = Fixture()
                f.respond([])
                self.assert_continues(f, f.run(updates={"FIXTURE_EXIT": native}))

    def test_real_api_deadline_retains_the_next_phase(self):
        f = Fixture()
        f.respond([])
        self.assert_continues(f, f.run(updates={"FIXTURE_SLEEP": "10"}))

    def test_link_headers_are_unknown(self):
        for value in ('Link: <https://api.github.com/next>; rel="next"\r\n', 'lInK: <https://api.github.com/previous>; rel="prev"\r\n'):
            with self.subTest(value=value):
                f = Fixture()
                f.respond([], headers=value)
                self.assert_continues(f, f.run())

    def test_partial_malformed_and_multiple_frames_are_unknown(self):
        frames = (
            b"[]", b"HTTP/2.0 200 OK\r\n[]", b"HTTP/2.0 200 OK\r\nBad header\r\n\r\n[]",
            b"HTTP/2.0 200 OK\r\n\r\n[", b"HTTP/2.0 200 OK\r\n\r\n[] []",
            b"HTTP/2.0 200 OK\r\n\r\n{}", b"HTTP/2.0 200 OK\r\n\r\nnull",
            b"HTTP/2.0 200 OK\r\n\r\n[]\nHTTP/2.0 200 OK\r\n\r\n[]",
            b"HTTP/2.0 200 OK\r\n\r\n[\0]", b"HTTP/2.0 200 OK\r\n\r\n" + b" " * 65536 + b"[]",
        )
        for frame in frames:
            with self.subTest(frame=frame[:90]):
                f = Fixture()
                f.frame.write_bytes(frame)
                self.assert_continues(f, f.run())

    def test_malformed_or_wrong_repository_rows_are_unknown(self):
        for kind in ("duplicate", "missing_sha", "bad_sha", "wrong_type", "wrong_repository", "unrelated_ref", "null", "string"):
            with self.subTest(kind=kind):
                f = Fixture()
                row = f.row()
                rows = [row]
                if kind == "duplicate": rows.append(row.copy())
                elif kind == "missing_sha": del row["object"]["sha"]
                elif kind == "bad_sha": row["object"]["sha"] = "bad"
                elif kind == "wrong_type": row["object"]["type"] = "tag"
                elif kind == "wrong_repository": row["url"] = row["url"].replace(REPOSITORY, "another/repo")
                elif kind == "unrelated_ref": rows = [f.row(ref="refs/heads/main")]
                elif kind == "null": rows = [None]
                elif kind == "string": rows = ["absent"]
                f.respond(rows)
                self.assert_continues(f, f.run())

    def test_duplicate_json_keys_are_unknown_before_semantic_parsing(self):
        f = Fixture()
        row = json.dumps(f.row())
        variants = (
            row.replace('"ref":', '"ref": ' + json.dumps(f.ref + "-first") + ', "ref":', 1),
            row.replace('"ref":', '"ref": ' + json.dumps(f.ref) + ', "ref":', 1).replace(
                json.dumps(f.ref) + ', "url"', json.dumps(f.ref + "-other") + ', "url"'
            ).replace('/git/refs/' + f.ref.removeprefix("refs/") + '"', '/git/refs/' + f.ref.removeprefix("refs/") + '-other"'),
            row.replace('"sha":', '"sha": "' + "b" * 40 + '", "sha":', 1),
            row.replace('"object":', '"object": {"discarded": true}, "object":', 1),
            row.replace('"object":', '"object": {}, "object":', 1),
        )
        for value in variants:
            with self.subTest(value=value):
                # Confirm each control is valid JSON with a duplicate key,
                # rather than failing the ordinary JSON syntax parser first.
                self.assertIsInstance(json.loads(value), dict)
                f.respond(("[" + value + "]").encode())
                result = f.run()
                self.assert_continues(f, result)
                self.assertIn("reason=ambiguous_ref_json", result.stdout)

    def test_invalid_utf8_cannot_supply_a_complete_ref_collection(self):
        f = Fixture()
        row = json.dumps(f.row(ref=f.ref + "-other")).encode()
        f.respond(b"[{\"discarded\":\"\xff\"," + row[1:] + b"]")
        result = f.run()
        self.assert_continues(f, result)
        self.assertIn("reason=response_encoding", result.stdout)

    def test_shard_outcomes_bind_the_executed_composite_steps(self):
        for name, identifier in (
            ("Check native queue group before test build", "queue-build-current"),
            ("Check native queue group before required tests", "queue-test-current"),
            ("Check native queue group before Rust-only Clippy", "queue-clippy-current"),
        ):
            step = named_step(SHARDS, name)
            self.assertIn("\n        id: " + identifier + "\n", step)
            self.assertIn("\n        uses: ./.github/actions/queue-group-current\n", step)

    def test_lf_and_headerless_complete_frames_are_supported(self):
        for ending in ("\n", "\r\n"):
            with self.subTest(ending=ending):
                f = Fixture()
                f.frame.write_bytes(("HTTP/2.0 200 OK" + ending * 2 + json.dumps([f.row()])).encode())
                self.assert_continues(f, f.run(), "current")

    def test_capture_or_checkout_failure_is_unknown(self):
        for prefix, changes in (("git() { return 37; }", {}), ("", {"RUNNER_TEMP": "/dev/null"})):
            with self.subTest(prefix=prefix):
                f = Fixture()
                f.respond([])
                self.assert_continues(f, f.run(prefix=prefix, updates=changes))
                self.assertFalse(f.calls.exists())

    def test_diagnostic_and_cleanup_failures_do_not_stop_unknown(self):
        f = Fixture()
        f.respond([], status="503 Error")
        result = f.run(updates={"GITHUB_STEP_SUMMARY": str(f.root)}, prefix="rm() { return 37; }")
        self.assert_continues(f, result)
        result = f.run(prefix="exec 1>&-")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertTrue(f.marker.exists())

    def test_diagnostic_failure_does_not_clear_proven_supersession(self):
        f = Fixture()
        f.respond([])
        self.assert_withheld(f, f.run(updates={"GITHUB_STEP_SUMMARY": str(f.root)}), "exact_ref_absent")

    def test_every_retained_phase_runs_for_current_and_unknown(self):
        for workflow, phases in BOUNDARIES.items():
            for phase in phases:
                for status in ("current", "unknown"):
                    with self.subTest(workflow=workflow, phase=phase, status=status):
                        f = Fixture()
                        f.respond([f.row()] if status == "current" else [], status="200 OK" if status == "current" else "503 Error")
                        self.assert_continues(f, f.run(phase_guard(workflow, phase)), status)

    def test_every_retained_boundary_withholds_an_obsolete_producer(self):
        for workflow, phases in BOUNDARIES.items():
            for phase in phases:
                with self.subTest(workflow=workflow, phase=phase):
                    f = Fixture()
                    f.respond([])
                    self.assert_withheld(f, f.run(phase_guard(workflow, phase)), "exact_ref_absent")

    def test_group_can_change_between_shard_build_and_execution(self):
        workflow = ".github/workflows/rust-test-shards.yml"
        build, execute = BOUNDARIES[workflow]
        f = Fixture()
        f.respond([f.row()])
        self.assert_continues(f, f.run(phase_guard(workflow, build)), "current")
        f.respond([])
        self.assert_withheld(f, f.run(phase_guard(workflow, execute)), "exact_ref_absent")

    def run_post_test_clippy(self, fixture, outcomes, shard=2, cancelled=False, prior_failure=True):
        guard = named_step(SHARDS, "Check native queue group before Rust-only Clippy")
        lint = named_step(SHARDS, CLIPPY)
        states = dict(outcomes)
        fixture.marker.unlink(missing_ok=True)
        fixture.calls.unlink(missing_ok=True)
        if condition_allows(guard, states, shard, cancelled, prior_failure):
            self.assertIn("\n        uses: ./.github/actions/queue-group-current\n", guard)
            self.assertNotIn("continue-on-error", guard)
            result = fixture.run()
            states["queue-clippy-current"] = "success" if result.returncode == 0 else "failure"
            prior_failure = prior_failure or result.returncode != 0
            fixture.marker.unlink(missing_ok=True)
        else:
            states["queue-clippy-current"] = "skipped"
        if condition_allows(lint, states, shard, cancelled, prior_failure):
            self.assertNotIn("continue-on-error", lint)
            result = fixture.run(code=": # Retained post-test Clippy producer")
            self.assertEqual(result.returncode, 0, result.stderr)
        return states

    def test_post_test_clippy_preserves_ordinary_failures_current_and_unknown(self):
        for status in ("current", "unknown"):
            for prior_test_guard in ("success", "skipped"):
                with self.subTest(status=status, prior_test_guard=prior_test_guard):
                    f = Fixture()
                    f.respond([f.row()] if status == "current" else [], status="200 OK" if status == "current" else "503 Error")
                    states = self.run_post_test_clippy(f, {
                        "queue-build-current": "success", "queue-test-current": prior_test_guard,
                    })
                    self.assertEqual(states["queue-clippy-current"], "success")
                    self.assertTrue(f.marker.exists(), "ordinary failed proof must still reach retained lint")

    def test_post_test_clippy_withholds_fresh_or_previously_proven_obsolete_work(self):
        for failed_guard in (None, "queue-build-current", "queue-test-current"):
            with self.subTest(failed_guard=failed_guard):
                f = Fixture()
                f.respond([], status="503 Error" if failed_guard else "200 OK")
                outcomes = {"queue-build-current": "success", "queue-test-current": "success"}
                if failed_guard:
                    outcomes[failed_guard] = "failure"
                states = self.run_post_test_clippy(f, outcomes)
                self.assertEqual(states["queue-clippy-current"], "skipped" if failed_guard else "failure")
                self.assertFalse(f.marker.exists(), "obsolete job must not fall through !cancelled() into Clippy")
                if failed_guard:
                    self.assertFalse(f.calls.exists(), "later unknown must not re-enable previously obsolete work")

    def test_post_test_clippy_remains_shard_two_only_and_respects_cancellation(self):
        for shard, cancelled in ((1, False), (2, True)):
            with self.subTest(shard=shard, cancelled=cancelled):
                f = Fixture()
                f.respond([f.row()])
                self.run_post_test_clippy(f, {"queue-build-current": "success", "queue-test-current": "success"}, shard, cancelled)
                self.assertFalse(f.marker.exists())
                self.assertFalse(f.calls.exists())

    def test_native_context_is_bound_inside_the_composite(self):
        text = ACTION.read_text()
        bindings = {
            "QUEUE_EVENT": "github.event_name", "QUEUE_ACTION": "github.event.action", "QUEUE_SERVER": "github.server_url",
            "QUEUE_REPOSITORY": "github.repository", "QUEUE_BASE_REF": "github.event.merge_group.base_ref",
            "QUEUE_HEAD_REF": "github.event.merge_group.head_ref", "QUEUE_HEAD_SHA": "github.event.merge_group.head_sha",
            "QUEUE_NATIVE_REF": "github.ref", "QUEUE_NATIVE_SHA": "github.sha", "GH_TOKEN": "github.token",
        }
        for name, value in bindings.items():
            self.assertIn("        " + name + ": ${{ " + value + " }}\n", text)
        self.assertNotIn("continue-on-error:", text)
        self.assertNotIn("actions: write", text)



def workflow_bash(workflow, name):
    step = named_step(workflow, name)
    chunk = step.split("        run: |\n", 1)[1]
    return "\n".join(line[10:] for line in chunk.splitlines() if line.startswith("          "))


class TerminalShardControls(unittest.TestCase):
    gate_workflow = ".github/workflows/rust-gates.yml"
    checkpoint = "Check required shard outcome before verdict corpora"
    gate = "Ripr Rust Small on GitHub Hosted / Rust gates"
    prefix = "Ripr Rust Small tests on GitHub Hosted / Rust tests shard "
    start = "2026-12-05T08:00:00Z"
    red = "2026-12-05T08:14:59Z"
    boundary = "2026-12-05T08:24:47Z"

    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(dir=SUITE))
        self.sha = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
        self.branch = "gh-readonly-queue/main/pr-17051-" + "a" * 40
        self.ref = "refs/heads/" + self.branch
        self.path = "repos/" + REPOSITORY + "/actions/runs/42"
        self.jobs_path = self.path + "/attempts/1/jobs?per_page=100&page=1"
        self.block = workflow_bash(self.gate_workflow, self.checkpoint)
        target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))
        binary = Path(os.environ.get("REPO_POLICY_TEST_BIN", target / "debug/repo-policy")).resolve(strict=True)
        (self.tmp / "debug").mkdir()
        (self.tmp / "debug/repo-policy").symlink_to(binary)
        gh = self.tmp / "gh"
        gh.write_text(
            '#!/bin/bash\nset -eu\n'
            'echo "$*" >> "$RUNNER_TEMP/calls"\n'
            '[[ $# == 9 && "${*:1:7}" == "api --hostname github.com --method GET --include -H" && "$8" == "Cache-Control: no-cache" ]] || exit 4\n'
            'case "$9" in\n'
            '  "$JOBS_PATH") cat "$RUNNER_TEMP/jobs"; exit "${JOBS_EXIT:-0}";;\n'
            '  "$RUN_PATH") cat "$RUNNER_TEMP/run"; exit "${RUN_EXIT:-0}";;\n'
            '  *) exit 4;;\nesac\n'
        )
        gh.chmod(0o700)
        clean_env = {k: v for k, v in os.environ.items() if not k.startswith(("GIT_", "BASH_FUNC_"))
                     and k not in ("GH_TOKEN", "GITHUB_TOKEN", "BASH_ENV", "ENV", "SHELLOPTS", "BASHOPTS")}
        self.env = {**clean_env, "PATH": str(self.tmp) + os.pathsep + os.environ["PATH"],
                    "GH_TOKEN": "fixture", "CARGO_TARGET_DIR": str(self.tmp), "RUNNER_TEMP": str(self.tmp),
                    "RUNNER_NAME": "fixture-gate", "GITHUB_SERVER_URL": "https://github.com",
                    "GITHUB_REPOSITORY": REPOSITORY, "GITHUB_RUN_ID": "42", "GITHUB_RUN_ATTEMPT": "1",
                    "GROUP_BASE": "refs/heads/main", "GROUP_REF": self.ref, "GITHUB_REF": self.ref,
                    "GROUP_SHA": self.sha, "GITHUB_SHA": self.sha, "JOBS_PATH": self.jobs_path, "RUN_PATH": self.path,
                    "GITHUB_WORKFLOW_REF": REPOSITORY + "/.github/workflows/routed-rust.yml@" + self.ref}

    def records(self):
        repo = {"id": 1243918801, "full_name": REPOSITORY}
        run = dict(id=42, run_attempt=1, head_sha=self.sha, head_branch=self.branch,
                   repository=repo, head_repository=repo, workflow_id=279777287,
                   path=".github/workflows/routed-rust.yml", status="in_progress", conclusion=None,
                   event="merge_group", run_started_at=self.start, referenced_workflows=[
                       {"path": f"{REPOSITORY}/.github/workflows/{name}.yml@{self.sha}", "sha": self.sha, "ref": self.ref}
                       for name in ("rust-gates", "rust-test-shards")])
        jobs = [dict(run_id=42, run_attempt=1, id=i, head_sha=self.sha, head_branch=self.branch,
                     html_url=f"https://github.com/{REPOSITORY}/actions/runs/42/job/{i}",
                     check_run_url=f"{API}/check-runs/{i}", name=name, status="in_progress", conclusion=None,
                     completed_at=None, runner_name="fixture-gate" if i == 1 else "other", steps=[])
                for i, name in enumerate((self.gate, self.prefix + "1 of 2", self.prefix + "2 of 2"), 1)]
        jobs[0]["steps"].append(dict(number=38, name="Capability registry docs block", status="completed", conclusion="success",
                                     completed_at=self.boundary))
        jobs[1].update(status="completed", conclusion="failure", completed_at=self.red,
                       steps=[dict(number=21, name="Required Rust tests (shard 1 of 2)", status="completed",
                                   conclusion="failure", completed_at=self.red)])
        return run, {"total_count": 3, "jobs": jobs}

    def replay(self, run, page, stop=False, headers=None, transport=None, cwd=ROOT):
        header = "HTTP/2.0 200 OK\r\nContent-Type: application/json\r\n"
        for label, body in (("run", run), ("jobs", page)):
            frame = (headers or {}).get(label, header) + "\r\n" + json.dumps(body)
            (self.tmp / label).write_bytes(frame.encode())
        calls = self.tmp / "calls"
        calls.unlink(missing_ok=True)
        witness = self.tmp / "start"
        witness.unlink(missing_ok=True)
        # Each workflow step has a separate shell with implicit success().
        p = subprocess.run(["bash", "-e", "-o", "pipefail", "-c", self.block], cwd=cwd,
                           env={**self.env, **(transport or {})}, capture_output=True, text=True)
        if p.returncode == 0:
            witness.touch()
        self.assertEqual((p.returncode, witness.exists()), (int(stop), not stop), (p.stdout, p.stderr))
        self.assertEqual("Required Rust shard job" in p.stdout, stop)
        return [line.split()[-1] for line in calls.read_text().splitlines()] if calls.exists() else []

    def test_checkpoint_and_protected_result(self):
        steps = workflow_steps(self.gate_workflow)
        i = next(i for i, step in enumerate(steps) if step.startswith("name: " + self.checkpoint + "\n"))
        self.assertTrue(steps[i-1].startswith("name: Capability registry docs block\n"))
        self.assertIn("uses: ./.github/actions/queue-group-current", steps[i+1])
        self.assertTrue(steps[i+2].startswith("name: Verdict corpora\n"))
        self.assertIn("run: cargo xtask verdict-corpus check-all", steps[i+2])
        self.assertNotRegex(steps[i]+steps[i+1]+steps[i+2], r"(?m)^        continue-on-error:")
        self.assertNotRegex(steps[i+1]+steps[i+2], r"(?m)^        if:")
        self.assertIn("if: github.event_name == 'merge_group' && github.event.action == 'checks_requested' && inputs.test-shards == 2 && !inputs.use-scratch", steps[i])
        run, jobs = self.records()
        self.assertEqual(self.replay(run, jobs, stop=True), [self.jobs_path, self.path])
        jobs["jobs"][1].update(conclusion="success", steps=[])
        self.assertEqual(self.replay(run, jobs), [self.jobs_path])
        jobs["jobs"][2].update(status="completed", conclusion="failure", completed_at=self.red, steps=[
            dict(number=21, name="Required Rust tests (shard 2 of 2)", status="completed", conclusion="failure", completed_at=self.red)])
        self.replay(run, jobs, stop=True)
        routed = ".github/workflows/routed-rust.yml"
        summary_step = named_step(routed, "Summarize routed result")
        for label, job in (("GITHUB_RESULT", "rust-github"), ("GITHUB_TESTS_RESULT", "rust-github-tests")):
            self.assertIn(label + ": ${{ needs." + job + ".result }}", summary_step)
        result = workflow_bash(routed, "Summarize routed result")
        fmt = f"rustfmt-v1:{REPOSITORY}:{self.sha}:42:1:1.95.0"
        for gate, shards, code in (("success", "success", 0), ("failure", "failure", 1),
                                   ("failure", "success", 1), ("success", "failure", 1), ("skipped", "success", 1)):
            with self.subTest(gate=gate, shards=shards):
                summary = self.tmp / "summary"
                summary.write_text("")
                env = dict(GITHUB_STEP_SUMMARY=str(summary), PROOF_PHASE="qualification", EVENT_NAME="merge_group",
                           ADMISSION_RESULT="success", ADMISSION_STATUS="admitted", SOURCE_REVIEW_RESULT="success",
                           ELIGIBILITY_RESULT="success", DOCS_DETECT_RESULT="success", DOCS_ONLY="false",
                           VSCODE_CHECK_RESULT="success", GITHUB_RESULT=gate, GITHUB_TESTS_RESULT=shards,
                           GITHUB_PR_EVIDENCE="produced" if gate == "success" else "",
                           FORMATTING_RECEIPT=fmt, EXPECTED_FORMATTING_RECEIPT=fmt)
                result_code = subprocess.run(["bash", "-e", "-o", "pipefail", "-c", result], env=env).returncode
                self.assertEqual(result_code, code, summary.read_text())

    def test_foreign_incomplete_or_stale_evidence_continues(self):
        for record, changes in {
            "run": {"id": 99, "run_attempt": 2, "head_sha": "f"*40, "head_branch": "main",
                    "status": "completed", "conclusion": "failure", "workflow_id": 1, "event": "pull_request",
                    "path": ".github/workflows/foreign.yml", "referenced_workflows": []},
            "page": {"total_count": 4},
            "shard": {"run_id": 99, "run_attempt": 2, "head_sha": "f"*40, "id": 38,
                      "html_url": "other", "check_run_url": "other", "name": "optional shard",
                      "status": "in_progress", "conclusion": "cancelled", "completed_at": "2026-12-05T08:25:00Z"},
            "test": {"name": "advisory", "status": "in_progress", "conclusion": "success", "completed_at": "bad"},
            "other": {"id": 2, "name": "packed tests"},
            "gate": {"runner_name": "other", "name": "other gate", "status": "completed", "completed_at": self.red},
            "boundary": {"name": "earlier gate", "status": "in_progress", "conclusion": None, "completed_at": None},
        }.items():
            for key, value in changes.items():
                with self.subTest(record=record, key=key):
                    run, page = self.records()
                    gate, shard, other = page["jobs"]
                    targets = dict(run=run, page=page, shard=shard, test=shard["steps"][0], other=other, gate=gate,
                                   boundary=gate["steps"][0])
                    targets[record][key] = value
                    self.replay(run, page)
        for name in ("Verdict corpora", self.checkpoint, "PR evidence"):
            run, page = self.records()
            page["jobs"][0]["steps"].append(dict(number=39, name=name, status="completed", conclusion="success", completed_at=self.red))
            self.replay(run, page)

        run, page = self.records()
        gate = page["jobs"][0]
        current = dict(number=39, name=self.checkpoint, status="in_progress", conclusion=None, completed_at=None)
        gate["steps"].append(current)
        self.replay(run, page, stop=True)
        current["number"] = 38
        self.replay(run, page)
        run, page = self.records()
        packed = dict(page["jobs"][2], id=4, html_url=f"https://github.com/{REPOSITORY}/actions/runs/42/job/4",
                      check_run_url=f"{API}/check-runs/4", name="Ripr Rust Small tests on GitHub Hosted / Rust tests packed workspace")
        page["jobs"].append(packed)
        page["total_count"] = 4
        self.replay(run, page)

    def test_packed_checkout_avoids_both_api_reads(self):
        run, page = self.records()
        path = self.tmp / ".github/workflows/rust-test-shards.yml"
        path.parent.mkdir(parents=True)
        path.write_text("jobs:\n  rust-test-shard:\n    name: Rust tests packed workspace\n")
        git_dir = subprocess.check_output(["git", "rev-parse", "--absolute-git-dir"], cwd=ROOT, text=True).strip()
        self.assertEqual(self.replay(run, page, cwd=self.tmp, transport={"GIT_DIR": git_dir}), [])

    def test_uncertain_transport_continues(self):
        run, page = self.records()
        for endpoint in ("run", "jobs"):
            for status in ("200 OK\r\nLink: <next>", "200 OK\r\n Link: <next>", "401 Unauthorized", "403 Forbidden", "404 Not Found",
                           "429 Too Many Requests", "503 Unavailable"):
                with self.subTest(endpoint=endpoint, status=status):
                    self.replay(run, page, headers={endpoint: f"HTTP/2.0 {status}\r\nContent-Type: application/json\r\n"})
            self.replay(run, page, transport={endpoint.upper() + "_EXIT": "1"})
        self.assertEqual(self.replay(run, page, transport={"GITHUB_SHA": "1"*40}), [])
        self.assertEqual(self.replay(run, page, transport={"CARGO_TARGET_DIR": str(self.tmp / "missing")}),
                         [self.jobs_path, self.path])


if __name__ == "__main__":
    print("queue currentness fixtures:", SUITE, flush=True)
    program = unittest.main(exit=False)
    if program.result.wasSuccessful():
        shutil.rmtree(SUITE)
    else:
        print("retained failed fixtures:", SUITE, file=sys.stderr)
    raise SystemExit(not program.result.wasSuccessful())
