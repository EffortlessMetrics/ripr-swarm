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
# (workflow, job) to the phases a guard immediately precedes. Jobs of
# rust-gates.yml share setup step names, so its phases are read per job (#20606).
BOUNDARIES = {
    (".github/workflows/routed-rust.yml", None): (
        "Doc/spec gates (full precommit table)",
    ),
    (".github/workflows/rust-gates.yml", "rust-gates"): (
        "Verify admitted integration before proof",
        "Repository policy preflight",
        "Strict all-features ripr Clippy",
        "Verdict corpora",
    ),
    (".github/workflows/rust-gates.yml", "pr-evidence"): (
        "Verify admitted integration before proof",
        "PR evidence",
    ),
    (".github/workflows/rust-gates.yml", "perl-lib-tests"): (
        "Verify admitted integration before proof",
        "Perl adapter library tests (lang-perl)",
    ),
    (".github/workflows/rust-test-shards.yml", None): (
        "Build the test binaries one memory-heavy crate at a time",
        "Required Rust tests (shard ${{ matrix.shard }} of 2)",
    ),
}
SHARDS = ".github/workflows/rust-test-shards.yml"
CLIPPY = "Strict Rust-only ripr library Clippy"


def workflow_steps(workflow, job=None):
    source = (ROOT / workflow).read_text()
    if job is not None:
        source = source.split("\njobs:\n", 1)[1]
        bodies = re.findall(rf"(?ms)^  {re.escape(job)}:\n(.*?)(?=^  \S|\Z)", source)
        if len(bodies) != 1:
            raise AssertionError("missing or ambiguous retained job: " + job)
        source = bodies[0]
    return re.split(r"(?m)^      - ", source)[1:]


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


def run_blocks():
    text = ACTION.read_text()
    marker = "      run: |\n"
    if text.count(marker) != 2:
        raise AssertionError("expected the ref guard and the predecessor guard run blocks")
    blocks = []
    for part in text.split(marker)[1:]:
        lines = []
        for line in part.splitlines():
            if line and not line.startswith("        "):
                break
            lines.append(line[8:] if line else "")
        if not lines:
            raise AssertionError("unexpected composite run block boundary")
        blocks.append("\n".join(lines))
    return blocks


def actual_guard():
    return run_blocks()[0]


def predecessor_guard():
    return run_blocks()[1]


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


def phase_guard(workflow, phase, job=None):
    """Replay only the actual immediately preceding composite invocation."""
    steps = workflow_steps(workflow, job)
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


# Seconds only a hung child reaches. It is not a speed limit (#11602).
HANG_GUARD = 60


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
        self.main = self.root / "main"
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
        self.git("-c", "core.hooksPath=/dev/null", "commit", "--allow-empty", "-qm", "base")
        self.base_sha = self.git("rev-parse", "HEAD").strip()
        self.git("-c", "core.hooksPath=/dev/null", "commit", "--allow-empty", "-qm", "head")
        self.sha = self.git("rev-parse", "HEAD").strip()
        self.ref = f"refs/heads/gh-readonly-queue/main/pr-{number}-" + "a" * 40
        stub = self.bin / "gh"
        stub.write_text(
            "#!/usr/bin/env bash\nset -u\n"
            "printf '%s\\0' \"$@\" >> \"$FIXTURE_CALLS\"\n"
            "if [ \"${FIXTURE_SLEEP:-0}\" != 0 ]; then sleep \"$FIXTURE_SLEEP\"; fi\n"
            "case \"$*\" in\n"
            "  *git/ref/heads/main*) cat \"$FIXTURE_MAIN\"; exit \"${FIXTURE_MAIN_EXIT:-${FIXTURE_EXIT:-0}}\" ;;\n"
            "esac\n"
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
            "QUEUE_BASE_SHA": self.base_sha,
            "QUEUE_HEAD_REF": self.ref,
            "QUEUE_HEAD_SHA": self.sha,
            "QUEUE_NATIVE_REF": self.ref,
            "QUEUE_NATIVE_SHA": self.sha,
            "RUNNER_TEMP": str(self.root),
            "GITHUB_STEP_SUMMARY": str(self.summary),
            "FIXTURE_CALLS": str(self.calls),
            "FIXTURE_FRAME": str(self.frame),
            "FIXTURE_MAIN": str(self.main),
            "FIXTURE_PRODUCER": str(self.marker),
        })
        self.set_main(self.base_sha)

    def git(self, *args):
        return subprocess.run(
            ["git", *args], cwd=self.repo, env=self.env,
            capture_output=True, text=True, check=True, timeout=HANG_GUARD,
        ).stdout

    def commit(self, message):
        self.git("-c", "core.hooksPath=/dev/null", "commit", "--allow-empty", "-qm", message)
        return self.git("rev-parse", "HEAD").strip()

    def set_main(self, sha, **changes):
        row = {
            "ref": "refs/heads/main",
            "url": API + "/git/refs/heads/main",
            "object": {"type": "commit", "sha": sha, "url": API + "/git/commits/" + sha},
        }
        self.main.write_text(json.dumps(row | changes))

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
            env=env, capture_output=True, text=True, timeout=HANG_GUARD,
        )
        (self.root / "stdout").write_text(result.stdout)
        (self.root / "stderr").write_text(result.stderr)
        return result


    def execute(self, source, updates=None):
        env = self.env | (updates or {})
        result = subprocess.run(
            ["bash", "--noprofile", "--norc", "-c", source], cwd=self.repo,
            env=env, capture_output=True, text=True, timeout=HANG_GUARD,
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
        result = f.run()
        self.assert_continues(f, result, "current")
        self.assertRegex(result.stdout, r"observed_at=[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z")
        self.assertEqual(f.calls.read_bytes().split(b"\0")[:-1], [
            b"api", b"--hostname", b"github.com", b"--method", b"GET", b"--include",
            b"repos/" + REPOSITORY.encode() + b"/git/matching-refs/heads/gh-readonly-queue/main/",
            b"api", b"--hostname", b"github.com", b"--method", b"GET",
            b"repos/" + REPOSITORY.encode() + b"/git/ref/heads/main",
        ])

    def descendant(self):
        f = Fixture()
        middle = f.sha
        ahead = f.commit("ahead group")
        f.sha = f.commit("descendant head")
        f.env["QUEUE_BASE_SHA"] = ahead
        f.env["QUEUE_HEAD_SHA"] = f.sha
        f.env["QUEUE_NATIVE_SHA"] = f.sha
        return f, ahead, middle

    def predecessor_ref(self, sha):
        return "refs/heads/gh-readonly-queue/main/pr-16693-" + sha

    def test_exact_current_ref_with_live_predecessors_runs_the_next_phase(self):
        f, ahead, middle = self.descendant()
        f.respond([
            f.row(),
            f.row(ref=self.predecessor_ref("b" * 40), sha=ahead),
            f.row(ref=self.predecessor_ref("c" * 40), sha=middle),
        ])
        self.assert_continues(f, f.run(), "current")

    def test_missing_live_predecessor_withholds_a_stale_descendant_before_exact_ref_loss(self):
        f, ahead, _middle = self.descendant()
        f.respond([f.row()])
        self.assert_withheld(f, f.run(), "stale_descendant:" + ahead)

    def large_namespace(self, fixture, count=222):
        # GitHub includes an opaque node_id and both URLs with every queue ref.
        return [
            fixture.row(ref=f"refs/heads/gh-readonly-queue/main/pr-{20000 + i}-{i:040x}",
                        sha=f"{i + 1:040x}") | {"node_id": "R" * 120}
            for i in range(count)
        ]

    def test_large_complete_namespace_still_checks_exact_ref_and_predecessors(self):
        f, ahead, middle = self.descendant()
        rows = self.large_namespace(f)
        rows.extend([
            f.row(ref=self.predecessor_ref("b" * 40), sha=ahead),
            f.row(ref=self.predecessor_ref("c" * 40), sha=middle),
        ])
        f.respond(rows)
        self.assertGreater(f.frame.stat().st_size, 65536)
        self.assert_withheld(f, f.run(), "exact_ref_absent")
        f.respond(rows + [f.row(sha="4" * 40)])
        self.assert_withheld(f, f.run(), "exact_ref_changed")
        f.respond(rows + [f.row()])
        self.assert_continues(f, f.run(), "current")
        f.respond(rows[:-2] + [f.row()])
        self.assert_withheld(f, f.run(), "stale_descendant:" + ahead)

    def test_large_incomplete_or_ambiguous_namespace_cannot_withhold_proof(self):
        f = Fixture()
        rows = self.large_namespace(f)
        f.respond(rows, headers='Link: <https://api.github.com/next>; rel="next"\r\n')
        self.assert_continues(f, f.run())
        f.respond(rows + [rows[-1]])
        self.assert_continues(f, f.run())
        f.respond(rows + [f.row() | {"url": "wrong"}])
        self.assert_continues(f, f.run())
        body = json.dumps(rows).encode()
        f.respond(body[:-1])
        self.assert_continues(f, f.run())
        f.respond(body[:-2] + b', "node_id": "duplicate"}]')
        self.assert_continues(f, f.run())

    def test_queue_byte_allowance_requires_rows_and_remains_bounded(self):
        f = Fixture()
        for count, limit in ((1, 65536 + 768), (257, 262144)):
            with self.subTest(count=count):
                f.respond(self.large_namespace(f, count))
                frame = f.frame.read_bytes()
                self.assertLess(len(frame), limit)
                f.frame.write_bytes(frame.ljust(limit))
                self.assert_withheld(f, f.run(), "exact_ref_absent")
                f.frame.write_bytes(frame.ljust(limit + 1))
                self.assert_continues(f, f.run())
        f.respond([f.row()])
        f.main.write_bytes(f.main.read_bytes().ljust(65537))
        self.assert_continues(f, f.run())

    def test_stale_queue_ref_on_a_74_group_chain(self):
        f = Fixture()
        for _ in range(72):
            ahead = f.commit("pending")
        f.sha = f.commit("last")
        f.respond([f.row()])
        result = f.run(updates={"QUEUE_BASE_SHA": ahead, "QUEUE_HEAD_SHA": f.sha, "QUEUE_NATIVE_SHA": f.sha})
        self.assert_withheld(f, result, "stale_descendant:" + ahead)

    def test_duplicate_main_json_keys_are_unknown_before_stale_descendant_proof(self):
        for duplicate in ("nested_sha_first", "nested_sha_last", "root_ref_before_object", "root_ref_after_object"):
            with self.subTest(duplicate=duplicate):
                f, _ahead, _middle = self.descendant()
                f.respond([f.row()])
                valid = json.loads(f.main.read_text())
                sha = json.dumps(valid["object"]["sha"])
                bad_sha = json.dumps("d" * 40)
                object_type = json.dumps(valid["object"]["type"])
                object_url = json.dumps(valid["object"]["url"])
                if duplicate == "nested_sha_first":
                    object_fields = (
                        '"sha": ' + bad_sha + ', "sha": ' + sha +
                        ', "type": ' + object_type + ', "url": ' + object_url
                    )
                elif duplicate == "nested_sha_last":
                    object_fields = (
                        '"type": ' + object_type + ', "url": ' + object_url +
                        ', "sha": ' + sha + ', "sha": ' + bad_sha
                    )
                else:
                    object_fields = (
                        '"type": ' + object_type + ', "sha": ' + sha +
                        ', "url": ' + object_url
                    )
                object_json = "{" + object_fields + "}"
                main_ref = json.dumps(valid["ref"])
                release_ref = json.dumps("refs/heads/release")
                url = json.dumps(valid["url"])
                if duplicate == "root_ref_before_object":
                    body = (
                        '{"ref": ' + release_ref + ', "ref": ' + main_ref +
                        ', "url": ' + url + ', "object": ' + object_json + '}'
                    )
                elif duplicate == "root_ref_after_object":
                    body = (
                        '{"url": ' + url + ', "object": ' + object_json +
                        ', "ref": ' + release_ref + ', "ref": ' + main_ref + '}'
                    )
                else:
                    body = (
                        '{"ref": ' + main_ref + ', "url": ' + url +
                        ', "object": ' + object_json + '}'
                    )
                self.assertIsInstance(json.loads(body), dict)
                f.main.write_text(body)
                result = f.run()
                self.assert_continues(f, result)
                self.assertIn("reason=ambiguous_main_ref_json", result.stdout)

    def test_landed_immediate_predecessor_is_not_ahead(self):
        f, ahead, _middle = self.descendant()
        f.set_main(ahead)
        f.respond([f.row()])
        self.assert_continues(f, f.run(), "current")

    def test_predecessor_already_in_main_is_not_ahead(self):
        f, ahead, middle = self.descendant()
        f.set_main(middle)
        f.respond([
            f.row(),
            f.row(ref=self.predecessor_ref("b" * 40), sha=ahead),
        ])
        self.assert_continues(f, f.run(), "current")

    def test_main_read_failure_or_invalid_main_ref_cannot_withhold_proof(self):
        for updates, changes in (
            ({"FIXTURE_MAIN_EXIT": "37"}, {}),
            ({}, {"ref": "refs/heads/release"}),
            ({}, {"url": API + "/git/refs/heads/main/extra"}),
            ({}, {"object": {"type": "commit", "sha": "not-a-sha"}}),
        ):
            with self.subTest(updates=updates, changes=changes):
                f, ahead, middle = self.descendant()
                f.set_main(f.base_sha, **changes)
                f.respond([
                    f.row(),
                    f.row(ref=self.predecessor_ref("b" * 40), sha=ahead),
                    f.row(ref=self.predecessor_ref("c" * 40), sha=middle),
                ])
                result = f.run(updates=updates)
                self.assert_continues(f, result)
                self.assertRegex(result.stdout, r"reason=(main_read_failed|invalid_main_ref)")

    def test_main_off_chain_or_wrong_native_base_cannot_prove_staleness(self):
        for wrong_main, wrong_base in ((True, False), (False, True)):
            with self.subTest(wrong_main=wrong_main, wrong_base=wrong_base):
                f, ahead, middle = self.descendant()
                if wrong_main:
                    f.set_main("d" * 40)
                updates = {"QUEUE_BASE_SHA": middle} if wrong_base else {}
                f.respond([
                    f.row(),
                    f.row(ref=self.predecessor_ref("b" * 40), sha=ahead),
                    f.row(ref=self.predecessor_ref("c" * 40), sha=middle),
                ])
                result = f.run(updates=updates)
                self.assert_continues(f, result)
                self.assertRegex(result.stdout, r"reason=(main_not_in_chain|history_not_linear)")

    def test_exact_ref_absence_does_not_depend_on_main_read(self):
        f = Fixture()
        f.respond([])
        result = f.run(updates={"FIXTURE_MAIN_EXIT": "37"})
        self.assert_withheld(f, result, "exact_ref_absent")
        self.assertNotIn(b"git/ref/heads/main", f.calls.read_bytes())

    def test_renamed_exact_ref_does_not_run_even_when_its_sha_is_live_elsewhere(self):
        f = Fixture()
        renamed = f.ref[:-40] + "b" * 40
        f.respond([f.row(ref=renamed)])
        self.assert_withheld(f, f.run(), "exact_ref_absent")

    def test_absent_exact_ref_withholds_the_next_phase(self):
        f = Fixture()
        f.respond([])
        self.assert_withheld(f, f.run(), "exact_ref_absent")

    def test_replaced_exact_ref_withholds_the_next_phase(self):
        f = Fixture()
        f.respond([f.row(sha="b" * 40)])
        self.assert_withheld(f, f.run(), "exact_ref_changed")

    def test_unrelated_valid_queue_ref_is_not_the_exact_ref(self):
        f = Fixture()
        renamed = f.ref[:-40] + "b" * 40
        f.respond([f.row(ref=renamed, sha="c" * 40)])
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
        self.assert_withheld(f, f.run(updates={"GITHUB_STEP_SUMMARY": str(f.root)}), "exact_ref_absent")

    def test_every_retained_phase_runs_for_current_and_unknown(self):
        for (workflow, job), phases in BOUNDARIES.items():
            for phase in phases:
                for status in ("current", "unknown"):
                    with self.subTest(workflow=workflow, job=job, phase=phase, status=status):
                        f = Fixture()
                        f.respond([f.row()] if status == "current" else [], status="200 OK" if status == "current" else "503 Error")
                        self.assert_continues(f, f.run(phase_guard(workflow, phase, job)), status)

    def test_every_retained_boundary_withholds_an_obsolete_producer(self):
        for (workflow, job), phases in BOUNDARIES.items():
            for phase in phases:
                with self.subTest(workflow=workflow, job=job, phase=phase):
                    f = Fixture()
                    f.respond([])
                    self.assert_withheld(f, f.run(phase_guard(workflow, phase, job)), "exact_ref_absent")

    def test_job_scope_does_not_borrow_the_other_jobs_guard(self):
        workflow = ".github/workflows/rust-gates.yml"
        with self.assertRaisesRegex(AssertionError, "missing or ambiguous retained proof phase"):
            phase_guard(workflow, "PR evidence", "rust-gates")
        with self.assertRaisesRegex(AssertionError, "missing or ambiguous retained job"):
            phase_guard(workflow, "PR evidence", "no-such-job")

    def test_group_can_change_between_shard_build_and_execution(self):
        workflow = ".github/workflows/rust-test-shards.yml"
        build, execute = BOUNDARIES[workflow, None]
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



SWEEP_STEP = "Cancel runs whose native queue ref is gone"


def sweep_script():
    step = named_step(".github/workflows/routed-rust.yml", SWEEP_STEP)
    lines = []
    for line in step.split("        run: |\n", 1)[1].splitlines(True):
        if line.strip() and not line.startswith(" " * 10):
            break
        lines.append(line[10:])
    return "".join(lines)


class SupersededSweep(unittest.TestCase):
    """#17438: execute the routed sweep's real Bash against a fixture gh."""

    OWN = 900

    OWN_REF = "refs/heads/gh-readonly-queue/main/pr-9-" + "b" * 40
    OWN_SHA = "9" * 40

    def sweep(self, runs, refs, refs_fail=(), runs_fail=(), cancel_fail=(), own=True,
              diagnostic_404=(), two_frames=()):
        """Fixture gh: paged run lists and exact single-ref reads, as the step calls them.

        refs rows are (ref, sha) or (ref, raw response object) for malformed answers.
        refs_fail names branches whose exact read fails with a non-404 error, and
        runs_fail names (status, page) pairs whose run-list read fails."""
        refs = [*refs, (self.OWN_REF, self.OWN_SHA)] if own else refs
        root = Path(tempfile.mkdtemp(prefix="sweep-", dir=SUITE))
        (root / "bin").mkdir()
        old = "2026-12-08T10:00:00Z"
        rows = ["\t".join(map(str, row if len(row) == 4 else (*row, old))) for row in runs]
        (root / "runs.json").write_text(json.dumps(rows))
        (root / "refs.json").write_text(json.dumps(
            {ref.removeprefix("refs/heads/"): sha for ref, sha in refs}))
        (root / "spec.json").write_text(json.dumps({
            "refs_fail": list(refs_fail), "runs_fail": [list(x) for x in runs_fail],
            "diagnostic_404": list(diagnostic_404), "two_frames": list(two_frames),
            "cancel_fail": [str(x) for x in cancel_fail]}))
        (root / "gh.py").write_text(r"""
import json, re, sys
from pathlib import Path
root = Path(sys.argv[1]); args = sys.argv[2:]
spec = json.loads((root / "spec.json").read_text())
if args[:2] == ["run", "cancel"]:
    if args[2] in spec["cancel_fail"]:
        sys.exit(1)
    with open(root / "cancelled", "a") as out:
        out.write(args[2] + "\n")
    sys.exit(0)
path = args[1]
m = re.search(r"/runs\?.*status=(queued|in_progress).*&page=([0-9]+)$", path)
if m:
    status, page = m.group(1), int(m.group(2))
    if [status, page] in spec["runs_fail"]:
        print("gh: Server Error (HTTP 502)", file=sys.stderr); sys.exit(1)
    rows = json.loads((root / "runs.json").read_text()) if status == "in_progress" else []
    chunk = rows[(page - 1) * 100:page * 100]
    print(len(chunk)); print("\n".join(chunk)); sys.exit(0)
m = re.fullmatch(r"repos/[^/]+/[^/]+/git/ref/heads/(.+)", args[2]) if path == "--include" else None
if m:
    branch = m.group(1)
    refs = json.loads((root / "refs.json").read_text())
    def frame(status, body, code):
        sys.stdout.write("HTTP/2.0 " + status + "\r\nContent-Type: application/json\r\n\r\n" + body)
        sys.exit(code)
    if branch in spec["refs_fail"]:
        frame("502 Bad Gateway", '{"message":"Server Error"}', 1)
    if branch in spec["diagnostic_404"]:
        print("gh: Not Found (HTTP 404)", file=sys.stderr); sys.exit(1)
    if branch in spec["two_frames"]:
        sys.stdout.write("HTTP/2.0 404 Not Found\r\n\r\n{}\nHTTP/2.0 404 Not Found\r\n\r\n{}")
        sys.exit(1)
    if branch not in refs:
        frame("404 Not Found", '{"message":"Not Found","status":"404"}', 1)
    value = refs[branch]
    if not isinstance(value, dict):
        value = {"ref": "refs/heads/" + branch, "object": {"type": "commit", "sha": value}}
    frame("200 OK", json.dumps(value), 0)
sys.exit(9)
""")
        stub = root / "bin" / "gh"
        stub.write_text(f'#!/usr/bin/env bash\nexec python3 -I "{root}/gh.py" "{root}" "$@"\n')
        stub.chmod(0o755)
        env = dict(os.environ, PATH=f"{root / 'bin'}:{os.environ['PATH']}", GH_TOKEN="t",
                   RUN_ID=str(self.OWN), REPO=REPOSITORY, OWN_REF=self.OWN_REF, OWN_SHA=self.OWN_SHA)
        result = subprocess.run(["bash", "-e", "-o", "pipefail", "-c", sweep_script()], env=env,
                                capture_output=True, text=True, timeout=HANG_GUARD)
        cancelled = (root / "cancelled").read_text().split() if (root / "cancelled").exists() else []
        return result, sorted(map(int, cancelled))

    @staticmethod
    def branch(pr, base="b"):
        return f"gh-readonly-queue/main/pr-{pr}-" + base * 40

    def test_only_runs_whose_exact_ref_is_gone_or_moved_are_cancelled(self):
        live, gone, moved = self.branch(1), self.branch(2), self.branch(3)
        runs = [(101, live, "1" * 40), (102, gone, "2" * 40), (103, moved, "3" * 40),
                (self.OWN, self.branch(9), "9" * 40)]
        refs = [("refs/heads/" + live, "1" * 40), ("refs/heads/" + moved, "4" * 40)]
        result, cancelled = self.sweep(runs, refs)
        self.assertEqual(0, result.returncode, result.stderr)
        self.assertEqual([102, 103], cancelled)
        self.assertIn("superseded_queue_runs_cancelled=2", result.stdout)

    def test_a_run_younger_than_two_minutes_is_not_judged(self):
        import datetime
        fresh = (datetime.datetime.now(datetime.timezone.utc)
                 - datetime.timedelta(seconds=30)).strftime("%Y-%m-%dT%H:%M:%SZ")
        runs = [(102, self.branch(2), "2" * 40, fresh), (103, self.branch(3), "3" * 40),
                (104, self.branch(4), "4" * 40, "not-a-time")]
        result, cancelled = self.sweep(runs, [])
        self.assertEqual((0, [103]), (result.returncode, cancelled), result.stderr)

    def test_never_cancels_its_own_run_even_when_its_ref_is_gone(self):
        result, cancelled = self.sweep([(self.OWN, self.branch(9), "9" * 40)], [])
        self.assertEqual((0, []), (result.returncode, cancelled), result.stderr)

    def test_prefix_neighbour_does_not_keep_or_cancel_a_run(self):
        short = "gh-readonly-queue/main/pr-1-" + "b" * 40
        refs = [("refs/heads/" + short + "x", "1" * 40), ("refs/heads/" + short, "1" * 40)]
        result, cancelled = self.sweep([(101, short, "1" * 40)], refs)
        self.assertEqual((0, []), (result.returncode, cancelled), result.stderr)

    def test_unreadable_runs_or_refs_cancel_nothing_and_succeed(self):
        runs = [(102, self.branch(2), "2" * 40)]
        for kwargs in ({"runs_fail": [("queued", 1)]}, {"runs_fail": [("in_progress", 1)]},
                       {"refs_fail": [self.branch(2)]},
                       {"refs_fail": [self.OWN_REF.removeprefix("refs/heads/")]}):
            with self.subTest(**kwargs):
                result, cancelled = self.sweep(runs, [], **kwargs)
                self.assertEqual((0, []), (result.returncode, cancelled), result.stderr)

    def test_only_a_confirmed_404_or_moved_exact_ref_is_staleness(self):
        live, gone, moved = self.branch(1), self.branch(2), self.branch(3)
        odd = {name: self.branch(n) for n, name in enumerate(
            ("broken", "diagnostic", "frames", "no_sha", "bad_sha", "upper_sha", "tag",
             "wrong_ref", "array", "no_object"), start=10)}
        runs = [(101, live, "1" * 40), (102, gone, "2" * 40), (103, moved, "3" * 40),
                *((200 + i, branch, "5" * 40) for i, branch in enumerate(odd.values()))]
        refs = [("refs/heads/" + live, "1" * 40), ("refs/heads/" + moved, "4" * 40)]
        raw = {
            "no_sha": {"ref": "refs/heads/" + odd["no_sha"], "object": {"type": "commit"}},
            "bad_sha": {"ref": "refs/heads/" + odd["bad_sha"], "object": {"type": "commit", "sha": "6" * 39}},
            "upper_sha": {"ref": "refs/heads/" + odd["upper_sha"], "object": {"type": "commit", "sha": "A" * 40}},
            "tag": {"ref": "refs/heads/" + odd["tag"], "object": {"type": "tag", "sha": "6" * 40}},
            "wrong_ref": {"ref": "refs/heads/" + live, "object": {"type": "commit", "sha": "6" * 40}},
            "array": [{"ref": "refs/heads/" + odd["array"], "object": {"type": "commit", "sha": "6" * 40}}],
            "no_object": {"ref": "refs/heads/" + odd["no_object"]},
        }
        refs += [("refs/heads/" + odd[name], value) for name, value in raw.items()]
        # Only the confirmed 404 and the exact ref at another commit are stale;
        # every failed, ambiguous or malformed answer leaves its run alone.
        result, cancelled = self.sweep(runs, refs, refs_fail=[odd["broken"]],
                                       diagnostic_404=[odd["diagnostic"]], two_frames=[odd["frames"]])
        self.assertEqual((0, [102, 103]), (result.returncode, cancelled), result.stderr)
        script = sweep_script()
        self.assertNotIn("matching-refs", script)
        self.assertIn('gh api --include "repos/$REPO/git/ref/heads/$1"', script)

    def test_own_ref_must_read_back_exactly_before_any_cancel(self):
        runs = [(102, self.branch(2), "2" * 40)]
        own = self.OWN_REF.removeprefix("refs/heads/")
        for name, kwargs in (
            ("absent", {"own": False}),
            ("failed", {"refs_fail": [own]}),
            ("diagnostic", {"diagnostic_404": [own]}),
            ("wrong ref", {"own": False, "refs": [(self.OWN_REF, {
                "ref": "refs/heads/" + self.branch(7), "object": {"type": "commit", "sha": self.OWN_SHA}})]}),
            ("moved", {"own": False, "refs": [(self.OWN_REF, "8" * 40)]}),
        ):
            with self.subTest(name):
                refs = kwargs.pop("refs", [])
                result, cancelled = self.sweep(runs, refs, **kwargs)
                self.assertEqual((0, []), (result.returncode, cancelled), result.stderr)

    def test_every_page_of_the_run_lists_is_judged_or_none_is(self):
        live = [(1000 + n, self.branch(1000 + n), "1" * 40) for n in range(140)]
        refs = [("refs/heads/" + branch, sha) for _, branch, sha in live]
        runs = [*live, (2000, self.branch(2000), "2" * 40)]
        # The stale run sits on the second page of in-progress runs.
        result, cancelled = self.sweep(runs, refs)
        self.assertEqual((0, [2000]), (result.returncode, cancelled), result.stderr)
        # A failed second page cancels nothing, even what the first page showed stale.
        stale_first = [(2001, self.branch(2001), "2" * 40), *runs]
        result, cancelled = self.sweep(stale_first, refs, runs_fail=[("in_progress", 2)])
        self.assertEqual((0, []), (result.returncode, cancelled), result.stderr)

    def test_non_queue_or_malformed_rows_are_ignored(self):
        runs = [(104, "main", "4" * 40), (105, "gh-readonly-queue/main/pr-0-" + "b" * 40, "5" * 40),
                (106, self.branch(6), "not-a-sha")]
        result, cancelled = self.sweep(runs, [])
        self.assertEqual((0, []), (result.returncode, cancelled), result.stderr)

    def test_a_refused_cancel_does_not_fail_the_job(self):
        runs = [(102, self.branch(2), "2" * 40), (103, self.branch(3), "3" * 40)]
        result, cancelled = self.sweep(runs, [], cancel_fail=(102,))
        self.assertEqual((0, [103]), (result.returncode, cancelled), result.stderr)

    def test_job_is_queue_only_and_runs_no_candidate_code(self):
        text = (ROOT / ".github/workflows/routed-rust.yml").read_text()
        job = text.split("\n  cancel-superseded-queue-runs:\n", 1)[1].split("\n\n  # ", 1)[0]
        self.assertIn("    if: github.repository == 'EffortlessMetrics/ripr-swarm' && (github.event_name == 'merge_group')\n", job)
        for forbidden in ("checkout", "cargo", "uses:", "needs:", "always()"):
            self.assertNotIn(forbidden, job)
        result_job = text.split("\n  result:\n", 1)[1]
        self.assertNotIn("cancel-superseded-queue-runs", result_job.split("\n    steps:", 1)[0])


RESULT = "Ripr Rust Small Result"


class AheadFixture(Fixture):
    """Main plus three queue groups; HEAD is the third group.

    As GitHub reports it, the native base of a group is its parent: the head of
    the group directly ahead, not main (read on merge_group runs, 2026-12-13).
    """

    def __init__(self):
        super().__init__()
        self.base = self.sha
        self.groups = []
        for _ in range(3):
            self.git("-c", "core.hooksPath=/dev/null", "commit", "--allow-empty", "-qm", "group")
            self.groups.append(self.git("rev-parse", "HEAD").strip())
        self.sha = self.groups[-1]
        self.runs = self.root / "runs"
        self.checks = self.root / "checks"
        self.main = self.root / "main"
        stub = self.bin / "gh"
        stub.write_text(
            "#!/usr/bin/env bash\nset -u\n"
            "printf '%s\\0' \"$@\" >> \"$FIXTURE_CALLS\"\n"
            "case \"$*\" in\n"
            "  *git/ref/heads/main*) cat \"$FIXTURE_MAIN\"; exit \"${FIXTURE_MAIN_EXIT:-0}\" ;;\n"
            "  *actions/workflows/routed-rust.yml/runs*) cat \"$FIXTURE_RUNS\"; exit \"${FIXTURE_RUNS_EXIT:-0}\" ;;\n"
            "  *check-runs*) cat \"$FIXTURE_CHECKS\"; exit \"${FIXTURE_CHECKS_EXIT:-0}\" ;;\n"
            "esac\nexit 9\n"
        )
        stub.chmod(0o700)
        self.env.update({
            "QUEUE_PREDECESSORS": "true",
            "QUEUE_BASE_SHA": self.groups[-2],
            "QUEUE_HEAD_SHA": self.sha,
            "QUEUE_RESULT_NAME": RESULT,
            "FIXTURE_RUNS": str(self.runs),
            "FIXTURE_CHECKS": str(self.checks),
            "FIXTURE_MAIN": str(self.main),
        })
        self.set_main(self.base)
        self.set_runs([])
        self.set_checks([])

    def run_row(self, sha, conclusion="failure", run=7001, **changes):
        row = {
            "id": run, "event": "merge_group", "status": "completed", "conclusion": conclusion,
            "check_suite_id": 9001, "run_attempt": 1,
            "head_sha": sha, "head_branch": "gh-readonly-queue/main/pr-17-" + "b" * 40,
        }
        return row | changes

    def check_row(self, sha, conclusion="failure", run=7001, **changes):
        row = {
            "name": RESULT, "head_sha": sha, "status": "completed", "conclusion": conclusion,
            "app": {"id": 15368, "slug": "github-actions"},
            "check_suite": {"id": 9001},
            "details_url": "https://github.com/" + REPOSITORY + "/actions/runs/" + str(run) + "/job/1",
        }
        return row | changes

    def set_main(self, sha, **changes):
        row = {"ref": "refs/heads/main", "object": {"type": "commit", "sha": sha}}
        self.main.write_text(json.dumps(row | changes))

    def set_runs(self, rows):
        self.runs.write_text(json.dumps({"total_count": len(rows), "workflow_runs": rows}))

    def set_checks(self, rows, total=None):
        self.checks.write_text(json.dumps({"total_count": len(rows) if total is None else total, "check_runs": rows}))

    def run_ahead(self, updates=None):
        return self.run(code=predecessor_guard(), updates=updates)

    def call_count(self):
        return self.calls.read_bytes().count(b"api\0") if self.calls.exists() else 0


class QueuePredecessorResult(unittest.TestCase):
    def assert_continues(self, fixture, result, status, reason=None):
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertTrue(fixture.marker.exists(), "the retained next phase did not execute")
        self.assertIn("queue_predecessor_result=" + status + (" reason=" + reason if reason else ""), result.stdout)

    def assert_withheld(self, fixture, result, sha):
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertFalse(fixture.marker.exists(), "a composition behind a failed entry reached the next producer")
        self.assertIn("queue_predecessor_result=failed reason=required_result_failed_ahead:" + sha + ":run_7001", result.stdout)

    def test_failed_required_result_ahead_withholds_the_next_phase(self):
        for index in (0, 1):
            with self.subTest(index=index):
                f = AheadFixture()
                f.set_runs([f.run_row(f.groups[index])])
                f.set_checks([f.check_row(f.groups[index]), f.check_row(f.groups[index], name="vscode")])
                self.assert_withheld(f, f.run_ahead(), f.groups[index])
                self.assertEqual(f.call_count(), 3)

    def test_cancelled_run_with_failed_required_result_withholds(self):
        f = AheadFixture()
        f.set_runs([f.run_row(f.groups[0], conclusion="cancelled")])
        f.set_checks([f.check_row(f.groups[0])])
        self.assert_withheld(f, f.run_ahead(), f.groups[0])

    def test_not_requested_and_non_queue_events_read_nothing(self):
        for updates, status in (({"QUEUE_PREDECESSORS": "false"}, "not_requested"), ({"QUEUE_EVENT": "pull_request"}, "not_applicable")):
            with self.subTest(status=status):
                f = AheadFixture()
                f.set_runs([f.run_row(f.groups[0])])
                f.set_checks([f.check_row(f.groups[0])])
                self.assert_continues(f, f.run_ahead(updates), status)
                self.assertEqual(f.call_count(), 0)

    def test_first_group_has_nothing_ahead(self):
        f = AheadFixture()
        f.git("checkout", "-q", "--detach", f.groups[0])
        updates = {"QUEUE_HEAD_SHA": f.groups[0], "QUEUE_BASE_SHA": f.base}
        self.assert_continues(f, f.run_ahead(updates), "clear", "no_group_ahead")
        self.assertEqual(f.call_count(), 1)

    def test_native_base_is_the_parent_and_every_group_up_to_main_is_read(self):
        f = AheadFixture()
        self.assertEqual(f.env["QUEUE_BASE_SHA"], f.git("rev-parse", f.sha + "^").strip())
        self.assertNotEqual(f.env["QUEUE_BASE_SHA"], f.base)
        f.set_runs([f.run_row(f.groups[0])])
        f.set_checks([f.check_row(f.groups[0])])
        self.assert_withheld(f, f.run_ahead(), f.groups[0])

    def test_main_further_back_than_the_bound_is_not_judged(self):
        f = AheadFixture()
        for _ in range(255):
            f.git("-c", "core.hooksPath=/dev/null", "commit", "--allow-empty", "-qm", "group")
        head = f.git("rev-parse", "HEAD").strip()
        updates = {"QUEUE_HEAD_SHA": head, "QUEUE_BASE_SHA": f.git("rev-parse", "HEAD^").strip()}
        f.set_runs([f.run_row(f.groups[0])])
        f.set_checks([f.check_row(f.groups[0])])
        self.assert_continues(f, f.run_ahead(updates), "unknown", "main_not_in_chain")
        f.set_main(f.groups[0])
        self.assert_continues(f, f.run_ahead(updates), "clear", "no_finished_failure_ahead")
        f.set_runs([f.run_row(f.groups[1], conclusion="cancelled")])
        f.set_checks([f.check_row(f.groups[1])])
        self.assert_withheld(f, f.run_ahead(updates), f.groups[1])

    def test_groups_that_main_already_holds_are_not_ahead(self):
        f = AheadFixture()
        f.set_main(f.groups[0])
        f.set_runs([f.run_row(f.groups[0]), f.run_row(f.base, run=7002)])
        f.set_checks([f.check_row(f.groups[0])])
        self.assert_continues(f, f.run_ahead(), "clear", "no_finished_failure_ahead")
        f.set_main(f.groups[1])
        self.assert_continues(f, f.run_ahead(), "clear", "no_group_ahead")

    def test_failures_that_are_not_ahead_do_not_withhold(self):
        f = AheadFixture()
        rows = [
            f.run_row(f.sha),                                    # this composition's own run
            f.run_row(f.base),                                   # the base is not a group ahead
            f.run_row("c" * 40),                                 # another composition
            f.run_row(f.groups[0], conclusion="success"),
            f.run_row(f.groups[0], status="in_progress", conclusion=None),
            f.run_row(f.groups[0], event="pull_request"),
            f.run_row(f.groups[0], head_branch="main"),
        ]
        f.set_runs([dict(row, id=7001 + i) for i, row in enumerate(rows)])
        f.set_checks([f.check_row(f.groups[0])])
        self.assert_continues(f, f.run_ahead(), "clear", "no_finished_failure_ahead")
        self.assertEqual(f.call_count(), 2)

    def test_newer_run_on_the_same_group_supersedes_an_older_failure(self):
        for status, conclusion in (("in_progress", None), ("queued", None), ("completed", "success")):
            with self.subTest(status=status):
                f = AheadFixture()
                f.set_runs([
                    f.run_row(f.groups[0]),
                    f.run_row(f.groups[0], run=7002, status=status, conclusion=conclusion),
                ])
                f.set_checks([f.check_row(f.groups[0])])
                self.assert_continues(f, f.run_ahead(), "clear", "no_finished_failure_ahead")
                self.assertEqual(f.call_count(), 2)
        f = AheadFixture()
        f.set_runs([f.run_row(f.groups[0], run=6999, conclusion="success"), f.run_row(f.groups[0])])
        f.set_checks([f.check_row(f.groups[0])])
        self.assert_withheld(f, f.run_ahead(), f.groups[0])

    def test_predecessor_read_follows_a_passing_ref_check_only(self):
        text = ACTION.read_text()
        self.assertEqual(text.count("    - name: "), 2)
        self.assertLess(text.index("Read exact native queue ref"), text.index("Read required results of the groups ahead"))
        # No step condition: the second step runs only after the first succeeds.
        self.assertNotRegex(text, r"(?m)^\s+if:")

    def test_failed_run_without_a_failed_required_result_does_not_withhold(self):
        f = AheadFixture()
        other_run = "https://github.com/" + REPOSITORY + "/actions/runs/7002/job/1"
        cases = {
            "green": [f.check_row(f.groups[0], conclusion="success")],
            "cancelled": [f.check_row(f.groups[0], conclusion="cancelled")],
            "running": [f.check_row(f.groups[0], status="in_progress", conclusion=None)],
            "absent": [f.check_row(f.groups[0], name="vscode")],
            "other_subject": [f.check_row("d" * 40)],
            "other_run": [f.check_row(f.groups[0], details_url=other_run)],
            "other_app": [f.check_row(f.groups[0], app={"slug": "third-party"})],
            "duplicated": [f.check_row(f.groups[0]), f.check_row(f.groups[0], conclusion="success")],
        }
        for name, rows in cases.items():
            with self.subTest(name=name):
                f.set_runs([f.run_row(f.groups[0])])
                f.set_checks(rows)
                self.assert_continues(f, f.run_ahead(), "clear", "no_failed_required_result_ahead")

    def test_required_failure_needs_the_selected_suite_and_unambiguous_attempt(self):
        f = AheadFixture()
        head = f.groups[0]
        run, check = f.run_row(head), f.check_row(head)
        for name, candidate, result, reads in (
            ("different suite", run, dict(check, check_suite={"id": 9002}), 3),
            ("absent suite", run, {k: v for k, v in check.items() if k != "check_suite"}, 3),
            ("invalid suite", run, dict(check, check_suite={"id": 9001.0}), 3),
            ("missing run suite", {k: v for k, v in run.items() if k != "check_suite_id"}, check, 2),
            ("invalid run suite", dict(run, check_suite_id=True), check, 2),
            ("missing attempt", {k: v for k, v in run.items() if k != "run_attempt"}, check, 2),
            ("invalid attempt", dict(run, run_attempt=True), check, 2),
            ("rerun shares a URL", dict(run, run_attempt=2), check, 2),
        ):
            with self.subTest(name=name):
                f.set_runs([candidate])
                f.set_checks([result])
                self.assert_continues(f, f.run_ahead(), "unknown")
                self.assertEqual(f.call_count(), reads)
        f.set_runs([dict(run, check_suite_id=9002)])
        f.set_checks([dict(check, check_suite={"id": 9002})])
        self.assert_withheld(f, f.run_ahead(), head)

    def test_ambiguous_run_page_cannot_promote_an_old_failure(self):
        f = AheadFixture()
        old = f.run_row(f.groups[0])
        live = dict(old, id=7002, status="in_progress", conclusion=None)
        f.set_checks([f.check_row(f.groups[0])])
        for reason, rows, total in (
            ("partial", [old], 2), ("short first page", [old], 101),
            ("missing count", [old], None), ("boolean count", [old], True),
            ("bad id", [old, dict(live, id="7002")], 2),
            ("ambiguous id", [live, dict(old, id=7002)], 2),
            ("large id", [old, dict(live, id=2**53)], 2),
            ("malformed branch", [dict(old, head_branch="gh-readonly-queue/main/pr-")], 1),
            ("incomplete live run", [old, dict(live, head_sha=None)], 2),
            ("bad status", [old, dict(live, status=None)], 2),
        ):
            with self.subTest(reason=reason):
                page = {"workflow_runs": rows}
                if total is not None:
                    page["total_count"] = total
                f.runs.write_text(json.dumps(page))
                self.assert_continues(f, f.run_ahead(), "unknown", "invalid_run_collection")
                self.assertEqual(f.call_count(), 2)

    def test_complete_first_page_can_withhold_even_if_more_runs_exist(self):
        f = AheadFixture()
        rows = [f.run_row(f"{i:040x}", run=7100 + i, conclusion="success") for i in range(99)]
        rows.append(f.run_row(f.groups[0]))
        f.runs.write_text(json.dumps({"total_count": 3548, "workflow_runs": rows}))
        f.set_checks([f.check_row(f.groups[0])])
        self.assert_withheld(f, f.run_ahead(), f.groups[0])

    def test_ambiguous_json_never_withholds_the_next_phase(self):
        f = AheadFixture()
        f.set_runs([f.run_row(f.groups[0])])
        f.set_checks([f.check_row(f.groups[0])])
        for path, key, prior in (
            (f.main, "sha", f.groups[1]), (f.runs, "id", 7002), (f.checks, "conclusion", "success"),
        ):
            original = path.read_text()
            opening = json.dumps(key) + ":"
            duplicate = original.replace(opening, opening + json.dumps(prior) + ", " + opening, 1)
            self.assertNotEqual(duplicate, original)
            for raw in (duplicate.encode(), (original + "\n{}").encode(), b'{"bad":"\xff",' + original[1:].encode()):
                with self.subTest(file=path.name, raw=raw[:28]):
                    path.write_bytes(raw)
                    self.assert_continues(f, f.run_ahead(), "unknown")
            path.write_text(original)

    def test_malformed_check_cannot_establish_required_failure(self):
        f = AheadFixture()
        f.set_runs([f.run_row(f.groups[0])])
        check = f.check_row(f.groups[0])
        prefix = check["details_url"].removesuffix("1")
        for suffix in ("", "0", "1suffix", "1/2", "1\n", "1?other=2"):
            with self.subTest(suffix=suffix):
                f.set_checks([dict(check, details_url=prefix + suffix)])
                self.assert_continues(f, f.run_ahead(), "unknown")
        for app in ({"slug": "github-actions"}, {"id": 1, "slug": "github-actions"}):
            f.set_checks([dict(check, app=app)])
            self.assert_continues(f, f.run_ahead(), "unknown", "invalid_result_collection")
        f.set_checks([check, dict(check, name=None)])
        self.assert_continues(f, f.run_ahead(), "unknown")
        f.set_checks([check], total=True)
        self.assert_continues(f, f.run_ahead(), "unknown")

    def test_unreadable_metadata_retains_the_existing_proof(self):
        def broken_runs(f):
            f.runs.write_text("[]")

        def partial_checks(f):
            f.set_checks([f.check_row(f.groups[0])], total=2)

        cases = (
            ("runs_read_failed", {"FIXTURE_RUNS_EXIT": "1"}, None),
            ("runs_read_failed", {}, broken_runs),
            ("invalid_run_collection", {}, lambda f: f.runs.write_text('{"workflow_runs": 3}')),
            ("result_read_failed", {"FIXTURE_CHECKS_EXIT": "1"}, None),
            ("invalid_result_collection", {}, partial_checks),
            ("missing_native_token", {"GH_TOKEN": ""}, None),
            ("native_repository", {"QUEUE_REPOSITORY": "other/repo"}, None),
            ("native_subject", {"QUEUE_BASE_SHA": "main"}, None),
            ("checkout_subject", {"QUEUE_HEAD_SHA": "e" * 40}, None),
            ("history_not_linear", {"QUEUE_BASE_SHA": "f" * 40}, None),
            ("main_read_failed", {"FIXTURE_MAIN_EXIT": "1"}, None),
            ("main_read_failed", {}, lambda f: f.main.write_text("[]")),
            ("invalid_main_ref", {}, lambda f: f.set_main(f.base, ref="refs/heads/other")),
            ("invalid_main_ref", {}, lambda f: f.set_main(f.base, object={"type": "tag", "sha": f.base})),
            ("invalid_main_ref", {}, lambda f: f.set_main("main")),
            ("main_not_in_chain", {}, lambda f: f.set_main("a" * 40)),
            ("main_not_in_chain", {}, lambda f: f.set_main(f.sha)),
        )
        for reason, updates, mutate in cases:
            with self.subTest(reason=reason):
                f = AheadFixture()
                f.set_runs([f.run_row(f.groups[0])])
                f.set_checks([f.check_row(f.groups[0])])
                if mutate:
                    mutate(f)
                self.assert_continues(f, f.run_ahead(updates), "unknown", reason)

    def test_a_base_or_main_off_the_first_parent_chain_is_not_judged(self):
        f = AheadFixture()
        f.git("checkout", "-q", "--detach", f.base)
        f.git("-c", "core.hooksPath=/dev/null", "commit", "--allow-empty", "-qm", "side")
        side = f.git("rev-parse", "HEAD").strip()
        f.git("checkout", "-q", "--detach", f.sha)
        f.set_runs([f.run_row(f.groups[0])])
        f.set_checks([f.check_row(f.groups[0])])
        self.assert_continues(f, f.run_ahead({"QUEUE_BASE_SHA": side}), "unknown", "history_not_linear")
        self.assert_continues(f, f.run_ahead({"QUEUE_BASE_SHA": f.base}), "unknown", "history_not_linear")
        f.set_main(side)
        self.assert_continues(f, f.run_ahead(), "unknown", "main_not_in_chain")

    def test_a_second_parent_is_not_read_as_main_or_as_a_group(self):
        f = AheadFixture()
        f.git("checkout", "-q", "--detach", f.base)
        f.git("-c", "core.hooksPath=/dev/null", "commit", "--allow-empty", "-qm", "side")
        side = f.git("rev-parse", "HEAD").strip()
        f.git("checkout", "-q", "--detach", f.sha)
        f.git("-c", "core.hooksPath=/dev/null", "merge", "-q", "--no-ff", "-m", "group", side)
        head = f.git("rev-parse", "HEAD").strip()
        updates = {"QUEUE_HEAD_SHA": head, "QUEUE_BASE_SHA": f.sha}
        f.set_runs([f.run_row(side)])
        f.set_checks([f.check_row(side)])
        self.assert_continues(f, f.run_ahead(updates), "clear", "no_finished_failure_ahead")
        f.set_main(side)
        self.assert_continues(f, f.run_ahead(updates), "unknown", "main_not_in_chain")

    def test_all_digit_commit_names_compare_as_text(self):
        source = predecessor_guard()
        self.assertIn('$0 "" == main ""', source)

    def test_only_requested_phases_read_the_groups_ahead(self):
        requested = {
            ".github/workflows/rust-gates.yml": (
                "Check native queue group before repository policy",
                "Check native queue group before goldens",
                "Check native queue group before Clippy",
                "Check native queue group before PR evidence",
                "Check native queue group before Perl library tests",
            ),
            SHARDS: (
                "Check native queue group before test build",
                "Check native queue group before required tests",
            ),
        }
        for workflow, names in requested.items():
            steps = [step for step in workflow_steps(workflow) if "uses: ./.github/actions/queue-group-current\n" in step]
            opted = tuple(step.split("\n", 1)[0].removeprefix("name: ") for step in steps if "          predecessors: 'true'\n" in step)
            self.assertEqual(sorted(opted), sorted(names))
            for step in steps:
                if "          predecessors: 'true'\n" in step:
                    self.assertNotRegex(step, r"(?m)^        (?:if|continue-on-error):")

    def test_failed_prefix_withholds_qualification_before_product_allocation(self):
        route = ".github/workflows/routed-rust.yml"
        admission = (ROOT / route).read_text().split("  admission:\n", 1)[1].split("\n  admission-refusal-hygiene:", 1)[0]
        step = named_step(route, "Check native queue group before qualification")
        early = named_step(route, "Check native queue group before history fetch")
        self.assertIn(early + "      - name: Resolve queued PR\n", admission)
        self.assertNotIn("predecessors:", early)
        self.assertIn('startswith("Check native queue group")', named_step(route, "Summarize routed result"))
        for guard in (early, step):
            self.assertIn("        if: github.event_name == 'merge_group'\n", guard)
            self.assertIn("        uses: ./.admission-trusted/.github/actions/queue-group-current\n", guard)
            self.assertNotIn("continue-on-error:", guard)
        self.assertIn("          predecessors: 'true'\n", step)
        checkout = named_step(route, "Check out trusted admission bundle")
        self.assertIn("ref: ${{ steps.trusted.outputs.sha }}", checkout)
        self.assertIn("path: .admission-trusted\n", checkout)
        self.assertIn("sparse-checkout: .github/actions\n", checkout)
        self.assertIn("persist-credentials: false", checkout)
        self.assertLess(admission.index(checkout), admission.index(early))
        self.assertLess(admission.index("Select native proof phase"), admission.index(step))
        download = admission.index('--unshallow origin "$GROUP_HEAD_SHA"')
        complete = admission.index("queue history remains shallow")
        self.assertLess(admission.index(early), download)
        self.assertLess(download, complete)
        self.assertLess(complete, admission.index(step))
        self.assertLess(admission.index(step), admission.index("Isolate formatting toolchain"))
        for permission in ("checks", "actions"):
            self.assertIn(f"      {permission}: read\n", admission)

    def test_admission_failure_keeps_all_qualification_jobs_unallocated(self):
        route = (ROOT / ".github/workflows/routed-rust.yml").read_text()

        def job(name):
            return re.split(r"(?m)^  [a-z0-9-]+:\s*$", route.split(f"\n  {name}:\n", 1)[1], maxsplit=1)[0]

        for name in ("rust-github", "rust-github-tests", "docs-gate", "vscode-select"):
            with self.subTest(name=name):
                policy = job(name).split("    steps:", 1)[0].split("    uses:", 1)[0]
                self.assertIn("needs.admission.result == 'success'", policy)
        self.assertIn("needs.vscode-select.result == 'success'", job("vscode-e2e"))
        self.assertIn("needs: [vscode-select, admission]", job("vscode-e2e"))
        self.assertIn('[[ "$EXPECTED_REQUEST" == "$GITHUB_RUN_ID-$GITHUB_RUN_ATTEMPT" ]]', job("result"))
        self.assertIn("github.event_name == 'pull_request'", job("admission-refusal-hygiene").split("    runs-on:", 1)[0])

    def test_predecessor_guard_has_no_write_or_cancel_authority(self):
        source = predecessor_guard()
        self.assertEqual(source.count("--method GET"), 1)
        self.assertNotRegex(source, r"gh (?!api --hostname github\.com --method GET)")
        self.assertNotIn("run cancel", source)
        self.assertIn("        QUEUE_BASE_SHA: ${{ github.event.merge_group.base_sha }}\n", ACTION.read_text())


if __name__ == "__main__":
    print("queue currentness fixtures:", SUITE, flush=True)
    program = unittest.main(exit=False)
    if program.result.wasSuccessful():
        shutil.rmtree(SUITE)
    else:
        print("retained failed fixtures:", SUITE, file=sys.stderr)
    raise SystemExit(not program.result.wasSuccessful())
