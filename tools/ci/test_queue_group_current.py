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


def workflow_run_shell(workflow, name):
    step = named_step(workflow, name)
    marker = "        run: |\n"
    if step.count(marker) != 1:
        raise AssertionError("expected one run block in retained step: " + name)
    lines = step.split(marker, 1)[1].splitlines()
    shell = []
    for line in lines:
        if line and not line.startswith("          "):
            break
        shell.append(line)
    while shell and not shell[-1]:
        shell.pop()
    if not shell or any(line and not line.startswith("          ") for line in shell):
        raise AssertionError("unexpected retained run block boundary: " + name)
    return "\n".join(line[10:] if line else "" for line in shell)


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

    def execute(self, source, updates=None):
        env = self.env | (updates or {})
        result = subprocess.run(
            ["bash", "--noprofile", "--norc", "-c", source], cwd=self.repo,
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
            b"repos/" + REPOSITORY.encode() + b"/git/matching-refs/heads/gh-readonly-queue/main/",
        ])

    def test_renamed_ref_with_the_same_composition_sha_runs_the_next_phase(self):
        f = Fixture()
        renamed = f.ref[:-40] + "b" * 40
        f.respond([f.row(ref=renamed)])
        result = f.run()
        self.assert_continues(f, result, "current")
        self.assertIn("reason=composition_sha", result.stdout)

    def test_replaced_exact_ref_does_not_hide_a_current_composition_sha(self):
        f = Fixture()
        renamed = f.ref[:-40] + "b" * 40
        f.respond([f.row(sha="c" * 40), f.row(ref=renamed)])
        result = f.run()
        self.assert_continues(f, result, "current")
        self.assertIn("reason=composition_sha", result.stdout)

    def test_absent_exact_ref_withholds_the_next_phase(self):
        f = Fixture()
        f.respond([])
        self.assert_withheld(f, f.run(), "composition_absent")

    def test_replaced_exact_ref_withholds_the_next_phase(self):
        f = Fixture()
        f.respond([f.row(sha="b" * 40)])
        self.assert_withheld(f, f.run(), "composition_replaced")

    def test_unrelated_valid_queue_ref_is_not_the_composition(self):
        f = Fixture()
        renamed = f.ref[:-40] + "b" * 40
        f.respond([f.row(ref=renamed, sha="c" * 40)])
        self.assert_withheld(f, f.run(), "composition_absent")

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

    def shard_row(self, shard, guard="failure", test="skipped"):
        name = f"Ripr Rust Small tests on GitHub Hosted / Rust tests shard {shard} of 2"
        return {
            "name": name,
            "conclusion": "failure" if guard == "failure" else "success",
            "steps": [
                {"name": "Check native queue group before required tests", "conclusion": guard},
                {"name": f"Required Rust tests (shard {shard} of 2)", "conclusion": test},
            ],
        }

    def shard_classification(self, jobs):
        f = Fixture()
        output = f.root / "output"
        f.frame.write_text(json.dumps({"total_count": len(jobs), "jobs": jobs}))
        result = f.execute(
            workflow_run_shell(SHARDS, "Classify shards never started after queue supersession"),
            {"GITHUB_OUTPUT": str(output), "GITHUB_RUN_ID": "100", "REPOSITORY": REPOSITORY},
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertTrue(output.exists(), result.stderr)
        return f, output.read_text().strip()

    def test_queue_superseded_never_started_shards_are_not_missing_artifacts(self):
        pending_stop_job = {
            "name": "Ripr Rust Small / Stop obsolete group after test failure",
            "conclusion": None,
            "steps": [{"name": "Stop the obsolete group", "conclusion": None}],
        }
        f, output = self.shard_classification([self.shard_row(1), self.shard_row(2), pending_stop_job])
        self.assertEqual(output, "state=never_started")
        self.assertIn("missing shard artifacts are not a shard-cover failure", f.summary.read_text())
        self.assertEqual(f.calls.read_bytes().split(b"\0")[:-1], [
            b"api", b"--hostname", b"github.com",
            b"repos/" + REPOSITORY.encode() + b"/actions/runs/100/jobs?per_page=100",
        ])

    def test_shard_classifier_keeps_started_or_unproven_work_on_the_verifier(self):
        cases = (
            [self.shard_row(1, test="success"), self.shard_row(2)],
            [self.shard_row(1, test="failure"), self.shard_row(2)],
            [self.shard_row(1, guard="success", test="skipped"), self.shard_row(2)],
            [self.shard_row(1)],
        )
        for jobs in cases:
            with self.subTest(jobs=jobs):
                _, output = self.shard_classification(jobs)
                self.assertNotEqual(output, "state=never_started")

    def test_shard_classifier_treats_malformed_step_conclusions_as_unknown(self):
        malformed = self.shard_row(1)
        malformed["steps"][0]["conclusion"] = 7
        _, output = self.shard_classification([malformed, self.shard_row(2)])
        self.assertEqual(output, "state=unknown")

    def test_never_started_classification_disables_download_verify_and_combined_upload(self):
        text = (ROOT / SHARDS).read_text()
        condition = "${{ steps.shards-never-started.outputs.state != 'never_started' }}"
        for fragment in (
            "uses: actions/download-artifact@",
            "name: Check the shards are a complete, disjoint, green cover",
        ):
            index = text.index(fragment)
            self.assertIn(condition, text[index:index + 240])
        upload = text.index("name: Upload combined test results")
        self.assertIn(
            "${{ !cancelled() && steps.shards-never-started.outputs.state != 'never_started' }}",
            text[upload:upload + 300],
        )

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
        self.assert_withheld(f, f.run(updates={"GITHUB_STEP_SUMMARY": str(f.root)}), "composition_absent")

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
                    self.assert_withheld(f, f.run(phase_guard(workflow, phase)), "composition_absent")

    def test_group_can_change_between_shard_build_and_execution(self):
        workflow = ".github/workflows/rust-test-shards.yml"
        build, execute = BOUNDARIES[workflow]
        f = Fixture()
        f.respond([f.row()])
        self.assert_continues(f, f.run(phase_guard(workflow, build)), "current")
        f.respond([])
        self.assert_withheld(f, f.run(phase_guard(workflow, execute)), "composition_absent")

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


if __name__ == "__main__":
    print("queue currentness fixtures:", SUITE, flush=True)
    program = unittest.main(exit=False)
    if program.result.wasSuccessful():
        shutil.rmtree(SUITE)
    else:
        print("retained failed fixtures:", SUITE, file=sys.stderr)
    raise SystemExit(not program.result.wasSuccessful())
