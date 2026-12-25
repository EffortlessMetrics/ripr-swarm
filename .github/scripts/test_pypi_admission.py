"""Fail-closed admission controls; no network, package execution, or publication."""
import copy
import hashlib
import json
import os
import re
import subprocess
import textwrap
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
import zipfile

import pypi_admission as admission


WORKFLOWS = Path(__file__).resolve().parents[1] / "workflows"


def source_step(name):
    """Extract only the named production shell, including its failure paths."""
    workflow = (WORKFLOWS / "source-wheel-qualification.yml").read_text()
    header = f"      - name: {name}\n"
    if workflow.count(header) != 1:
        raise AssertionError(f"expected one {name} step")
    step = workflow.split(header, 1)[1].split("      - ", 1)[0]
    return step, textwrap.dedent(step.split("        run: |\n", 1)[1])


class AdmissionTests(unittest.TestCase):
    def setUp(self):
        self.identity = dict(run_id="123", source_sha="a" * 40, source_tree="b" * 40,
                             version="0.11.0rc1", wheel_sha256="c" * 64)
        self.run = dict(id=123, run_attempt=2, event="workflow_dispatch", head_branch="main",
                        head_sha="a" * 40, status="completed", conclusion="success",
                        path=".github/workflows/python-wheel-qualification.yml",
                        repository={"full_name": admission.REPOSITORY},
                        head_repository={"full_name": admission.REPOSITORY})
        self.commit = {"sha": "a" * 40, "tree": {"sha": "b" * 40}}
        self.main_ref = {"ref": "refs/heads/main", "object": {"type": "commit", "sha": "a" * 40}}

    def test_admits_exact_successful_source_run(self):
        self.assertEqual(admission.validate_run(self.run, self.commit, self.identity), 2)

    def test_npm_reusable_native_run_is_not_pypi_publication_authority(self):
        npm_run = dict(self.run, path=".github/workflows/npm-package-qualification.yml")
        with self.assertRaisesRegex(ValueError, "qualification run path mismatch"):
            admission.validate_run(npm_run, self.commit, self.identity)

    def test_rejects_wrong_run_authority_and_identity(self):
        for field, value in [("id", 124), ("event", "pull_request"), ("head_branch", "feature"),
                             ("head_sha", "d" * 40), ("conclusion", "failure"),
                             ("status", "in_progress"), ("path", ".github/workflows/other.yml"),
                             ("run_attempt", 0), ("repository", {"full_name": "fork/ripr"}),
                             ("head_repository", {"full_name": "fork/ripr"})]:
            with self.subTest(field=field), self.assertRaises(ValueError):
                admission.validate_run(dict(self.run, **{field: value}), self.commit, self.identity)
        with self.assertRaises(ValueError):
            admission.validate_run(self.run, {"sha": "a" * 40, "tree": {"sha": "e" * 40}}, self.identity)

    def test_only_current_main_and_matching_publisher_snapshot(self):
        admission.validate_source_ref(self.main_ref, self.identity, "a" * 40)
        invalid_refs = [
            {"ref": "refs/tags/main", "object": {"type": "commit", "sha": "a" * 40}},
            {"ref": "refs/heads/main-old", "object": {"type": "commit", "sha": "a" * 40}},
            {"ref": "refs/heads/main", "object": {"type": "tag", "sha": "a" * 40}},
            {"ref": "refs/heads/main", "object": {"type": "commit", "sha": "d" * 40}},
            {"ref": "refs/heads/main"}, {},
        ]
        for ref in invalid_refs:
            with self.subTest(ref=ref), self.assertRaises(ValueError):
                admission.validate_source_ref(ref, self.identity, "a" * 40)
        for publisher_sha in ["d" * 40, "", None]:
            with self.subTest(publisher_sha=publisher_sha), self.assertRaises(ValueError):
                admission.validate_source_ref(self.main_ref, self.identity, publisher_sha)

    def test_short_main_tag_cannot_admit_a_non_main_commit(self):
        # All old run/commit gates pass for this tag-like run. Independent API
        # branch identity must reject it before fetching the artifact list.
        source_run = dict(self.run, head_sha="d" * 40)
        source_commit = {"sha": "d" * 40, "tree": {"sha": "b" * 40}}
        request = dict(self.identity, source_sha="d" * 40)
        self.assertEqual(admission.validate_run(source_run, source_commit, request), 2)
        with patch.object(admission, "api", return_value=self.main_ref) as api:
            with self.assertRaises(ValueError):
                admission.authorize(request, "d" * 40)
            api.assert_called_once_with("git/ref/heads/main")

    def test_only_canonical_prereleases(self):
        for version in ["0.11.0", "v0.11.0rc1", "0.11.0rc1+local", "0.11.0rc1\nx=y", "../evil", "00.11.0rc1"]:
            with self.subTest(version=version), self.assertRaises(ValueError):
                admission.validate_identity(dict(self.identity, version=version))
        for version in ["0.11.0a1", "0.11.0b2", "0.11.0rc1"]:
            admission.validate_identity(dict(self.identity, version=version))

    def test_artifact_authority_controls(self):
        artifact = dict(id=456, name="pypi-qualified-wheel-123-2", expired=False,
                        workflow_run={"id": 123, "head_sha": "a" * 40})
        result = dict(total_count=1, artifacts=[artifact])
        with patch.object(admission, "api", side_effect=[self.main_ref, self.run, self.commit, result]):
            self.assertEqual(admission.authorize(self.identity, "a" * 40), (456, 2))
        bad_results = [dict(total_count=0, artifacts=[]),
                       dict(total_count=101, artifacts=[artifact]),
                       dict(total_count=2, artifacts=[artifact, artifact])]
        for field, value in [("name", "pypi-qualified-wheel-123-1"), ("expired", True),
                             ("id", "456"), ("workflow_run", {"id": 999, "head_sha": "a" * 40}),
                             ("workflow_run", {"id": 123, "head_sha": "e" * 40})]:
            bad_results.append(dict(total_count=1, artifacts=[dict(artifact, **{field: value})]))
        for result in bad_results:
            with self.subTest(result=result), self.assertRaises(ValueError):
                with patch.object(admission, "api", side_effect=[self.main_ref, self.run, self.commit, result]):
                    admission.authorize(self.identity, "a" * 40)

    def test_private_controller_keeps_its_own_subject_guard(self):
        workflow = (WORKFLOWS / "python-wheel-qualification.yml").read_text()
        # A reusable controller inherits the caller's repository. In a local
        # checkout, recognize only the canonical public or private GitHub origin.
        owner = os.environ.get("GITHUB_REPOSITORY")
        if owner is None:
            remote = subprocess.run(
                ["git", "remote", "get-url", "origin"], cwd=Path(__file__).resolve().parents[2],
                capture_output=True, text=True, check=False,
            )
            match = re.fullmatch(
                r"(?:https://github\.com/|git@github\.com:|ssh://git@github\.com/)"
                r"(EffortlessMetrics/ripr(?:-swarm)?)(?:\.git)?/?", remote.stdout.strip(),
            )
            self.assertTrue(remote.returncode == 0 and match, "unknown checkout origin; set GITHUB_REPOSITORY to the controller owner")
            owner = match.group(1)
        self.assertIn(owner, ("EffortlessMetrics/ripr-swarm", admission.REPOSITORY), "unknown wheel controller owner")
        self.assertNotIn("name: pypi-qualified-wheel-", workflow)
        # The Linux repo-policy callable_guard integration test executes
        # this private subject guard over a real two-parent Git history.
        self.assertIn('test "${GITHUB_REPOSITORY}" = EffortlessMetrics/ripr-swarm', workflow)
        self.assertIn('test "${ADMITTED_REQUEST}" = "${GITHUB_RUN_ID}-${GITHUB_RUN_ATTEMPT}"', workflow)
        self.assertIn('test "${GITHUB_WORKFLOW_SHA}" = "${ADMITTED_GENERATION}"', workflow)

    def test_source_dispatch_is_separate_from_swarm_and_pinned_to_the_caller_commit(self):
        controller = (WORKFLOWS / "python-wheel-qualification.yml").read_text()
        source = controller.split("\n  source-wheel:\n", 1)[1].split("\n  applicability:\n", 1)[0]
        guard = (
            "    if: >-\n"
            "      github.repository == 'EffortlessMetrics/ripr' &&\n"
            "      github.event_name == 'workflow_dispatch' && github.ref == 'refs/heads/main'"
        )
        self.assertIn(guard + " &&\n"
                      "      !contains(toJSON(inputs), '\"subject_sha\"') &&\n"
                      "      inputs.candidate_sha == '' && !inputs.mcp_evidence_pair\n", source)
        self.assertIn("    uses: ./.github/workflows/source-wheel-qualification.yml\n", source)
        for job in ("applicability", "source-contract", "build-wheel", "consume", "mcp-evidence-pair"):
            block = controller.split(f"\n  {job}:\n", 1)[1].split("\n    name:", 1)[0]
            self.assertIn("    if: ${{ github.repository == 'EffortlessMetrics/ripr-swarm' && ", block)
        producer = (WORKFLOWS / "source-wheel-qualification.yml").read_text()
        triggers = producer.split("\non:\n", 1)[1].split("\n\n", 1)[0]
        self.assertEqual(triggers.strip(), "workflow_call:")
        self.assertIn(guard + "\n", producer)
        self.assertIn("  CANDIDATE_SHA: ${{ github.sha }}\n", producer)
        self.assertIn("          ref: ${{ env.CANDIDATE_SHA }}\n", producer)
        self.assertIn("          toolchain: 1.100.0\n", producer)
        self.assertIn('              "rustc": os.environ["RUSTC_VERBOSE_VERSION"]', producer)
        self.assertIn('            "ripr ${RIPR_NATIVE_VERSION} (${CANDIDATE_SHA,,})"', producer)
        self.assertIn("name: npm-native-wheel-${{ github.run_id }}-${{ github.run_attempt }}", producer)
        self.assertIn("permissions:\n  contents: read\n", producer)
        self.assertNotIn(": write", producer)
        self.assertNotIn("secrets:", producer)

    def test_source_identity_refuses_ambiguous_head_before_reading_metadata(self):
        _, script = source_step("Bind exact source candidate and native version")
        sha = "a" * 40
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for command, body in {
                "git": 'echo "$HEAD_VALUE"\nexit "$HEAD_STATUS"',
                "cargo": """touch metadata-read
echo '{"packages":[{"name":"ripr","version":"0.11.0-alpha.3"}]}'""",
            }.items():
                path = root / command
                path.write_text("#!/bin/sh\n" + body + "\n")
                path.chmod(0o755)
            env = dict(os.environ, PATH=directory + os.pathsep + os.environ["PATH"],
                       GITHUB_REPOSITORY=admission.REPOSITORY, CANDIDATE_SHA=sha, GITHUB_SHA=sha,
                       HEAD_VALUE=sha, HEAD_STATUS="0", GITHUB_ENV=str(root / "env"),
                       GITHUB_OUTPUT=str(root / "output"))
            for changes in ({"GITHUB_REPOSITORY": "EffortlessMetrics/ripr-swarm"},
                            {"GITHUB_SHA": "b" * 40}, {"HEAD_VALUE": "b" * 40},
                            {"HEAD_STATUS": "9"}, {"CANDIDATE_SHA": ""}, {}):
                with self.subTest(changes=changes):
                    result = subprocess.run(["bash", "-euo", "pipefail", "-c", script],
                                            cwd=root, env={**env, **changes}, capture_output=True, text=True)
                    self.assertEqual(result.returncode == 0, not changes, result.stderr)
                    self.assertEqual((root / "metadata-read").exists(), not changes)
            self.assertEqual((root / "output").read_text(), "native_version=0.11.0-alpha.3\n")

    def test_actual_consumer_rerun_guard_and_attempt_wiring(self):
        workflow = (WORKFLOWS / "source-wheel-qualification.yml").read_text()
        step, script = source_step("Require full qualification rerun")
        self.assertIn("qualification_attempt: ${{ github.run_attempt }}", workflow)
        self.assertIn("BUILT_ATTEMPT: ${{ needs.build-wheel.outputs.qualification_attempt }}", step)
        self.assertIn("CURRENT_ATTEMPT: ${{ github.run_attempt }}", step)
        self.assertIn("name: pypi-qualified-wheel-${{ github.run_id }}-${{ github.run_attempt }}", workflow)
        self.assertTrue(script.strip(), "guard must have executable statements")
        for built, current, allowed in [("1", "1", True), ("2", "2", True),
                                        ("1", "2", False), ("", "2", False),
                                        ("2", "", False), ("", "", False)]:
            with self.subTest(built=built, current=current):
                result = subprocess.run(["bash", "-euo", "pipefail", "-c", script],
                                        env=dict(os.environ, BUILT_ATTEMPT=built, CURRENT_ATTEMPT=current),
                                        capture_output=True, text=True, check=False)
                self.assertEqual(result.returncode == 0, allowed, result.stdout + result.stderr)
                if not allowed:
                    self.assertIn("Re-run all jobs", result.stdout + result.stderr)

    def fixture(self, root):
        wheelhouse = root / "wheelhouse"
        wheelhouse.mkdir()
        wheel = wheelhouse / "ripr_rs-0.11.0rc1-py3-none-manylinux_2_34_x86_64.whl"
        with zipfile.ZipFile(wheel, "w") as z:
            z.writestr("ripr_rs-0.11.0rc1.dist-info/METADATA", "Name: ripr-rs\nVersion: 0.11.0rc1\n")
            z.writestr("ripr_rs-0.11.0rc1.dist-info/WHEEL", "Tag: py3-none-manylinux_2_34_x86_64\n")
        self.identity["wheel_sha256"] = hashlib.sha256(wheel.read_bytes()).hexdigest()
        receipt = dict(schema_version=1, repository=admission.REPOSITORY, run_id=123, run_attempt=2, native_version="0.11.0-rc.1",
                       source_sha=self.identity["source_sha"], source_tree=self.identity["source_tree"],
                       version=self.identity["version"], wheel_filename=wheel.name,
                       wheel_sha256=self.identity["wheel_sha256"], target=admission.TARGET,
                       platform_tag=admission.PLATFORM_TAG)
        (root / "qualification.json").write_text(json.dumps(receipt))
        return wheel, receipt

    def test_exact_wheel_staged_alone(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            wheel, _ = self.fixture(root)
            output = root / "dist"
            admission.stage_wheel(root, output, self.identity, 2)
            self.assertEqual([p.name for p in output.iterdir()], [wheel.name])
            self.assertEqual((output / wheel.name).read_bytes(), wheel.read_bytes())

    def test_source_alpha_version_mapping(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            wheel, receipt = self.fixture(root)
            self.identity["version"] = receipt["version"] = "0.11.0a1"
            receipt["native_version"] = "0.11.0-alpha.1"
            new_wheel = wheel.with_name(wheel.name.replace("rc1", "a1"))
            with zipfile.ZipFile(new_wheel, "w") as archive:
                archive.writestr("ripr_rs-0.11.0a1.dist-info/METADATA", "Name: ripr-rs\nVersion: 0.11.0a1\n")
                archive.writestr("ripr_rs-0.11.0a1.dist-info/WHEEL", "Tag: py3-none-manylinux_2_34_x86_64\n")
            wheel.unlink()
            receipt["wheel_filename"] = new_wheel.name
            receipt["wheel_sha256"] = self.identity["wheel_sha256"] = hashlib.sha256(new_wheel.read_bytes()).hexdigest()
            (root / "qualification.json").write_text(json.dumps(receipt))
            admission.stage_wheel(root, root / "dist", self.identity, 2)
            self.assertEqual((root / "dist" / new_wheel.name).read_bytes(), new_wheel.read_bytes())

    def test_rejects_changed_receipt_fields(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            _, receipt = self.fixture(root)
            for field in receipt:
                changed = copy.deepcopy(receipt)
                changed[field] = "wrong"
                (root / "qualification.json").write_text(json.dumps(changed))
                with self.subTest(field=field), self.assertRaises(ValueError):
                    admission.stage_wheel(root, root / "dist", self.identity, 2)

    def test_rejects_changed_wheel_bytes(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            wheel, _ = self.fixture(root)
            with wheel.open("ab") as f:
                f.write(b"tampered")
            with self.assertRaisesRegex(ValueError, "digest"):
                admission.stage_wheel(root, root / "dist", self.identity, 2)

    def test_rejects_metadata_even_with_matching_digest(self):
        for member, content in [("METADATA", "Name: other\nVersion: 0.11.0rc1\n"),
                                ("METADATA", "Name: ripr-rs\nVersion: 9.0.0rc1\n"),
                                ("WHEEL", "Tag: py3-none-any\n")]:
            with self.subTest(member=member, content=content), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                wheel, receipt = self.fixture(root)
                with zipfile.ZipFile(wheel) as archive:
                    entries = {name: archive.read(name) for name in archive.namelist()}
                entries[f"ripr_rs-0.11.0rc1.dist-info/{member}"] = content.encode()
                with zipfile.ZipFile(wheel, "w") as archive:
                    for name, data in entries.items():
                        archive.writestr(name, data)
                digest = hashlib.sha256(wheel.read_bytes()).hexdigest()
                receipt["wheel_sha256"] = self.identity["wheel_sha256"] = digest
                (root / "qualification.json").write_text(json.dumps(receipt))
                with self.assertRaises(ValueError):
                    admission.stage_wheel(root, root / "dist", self.identity, 2)

    def test_rejects_extra_wheels_and_symlinks(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            wheel, _ = self.fixture(root)
            extra = wheel.parent / "extra.whl"
            extra.write_bytes(b"other")
            with self.assertRaises(ValueError):
                admission.stage_wheel(root, root / "dist", self.identity, 2)
            extra.unlink()
            target = root / "original"
            wheel.rename(target)
            wheel.symlink_to(target)
            with self.assertRaises(ValueError):
                admission.stage_wheel(root, root / "dist", self.identity, 2)


if __name__ == "__main__":
    unittest.main()
