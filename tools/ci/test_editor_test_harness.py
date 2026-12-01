"""Offline Git/Cargo and real ZIP controls for the editor test-harness handoff."""
import contextlib
import copy
import importlib.util
import io
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest import mock
import zipfile

SCRIPT = Path(__file__).with_name("editor-test-harness.py").resolve()
SPEC = importlib.util.spec_from_file_location("editor_test_harness", SCRIPT)
HANDOFF = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(HANDOFF)


class NativeEditorHarness(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.temporary = tempfile.TemporaryDirectory(prefix="editor-harness-control-")
        cls.addClassCleanup(cls.temporary.cleanup)
        cls.outer = Path(cls.temporary.name)
        cls.root = cls.outer / "workspace"
        cls.root.mkdir()
        producer = cls.outer / "producer"
        producer.mkdir()
        cargo_home = cls.outer / "cargo-home"
        cargo_home.mkdir()
        version = subprocess.run(["rustc", "--version"], check=True, capture_output=True,
                                 text=True, timeout=10).stdout.split()[1]
        cls.cargo = os.environ.get("EDITOR_TEST_CARGO", "cargo")
        files = {
            ".gitignore": "target/\n",
            "rust-toolchain.toml": f'[toolchain]\nchannel = "{version}"\n',
            "Cargo.toml": ('[workspace]\nmembers = ["crates/ripr", "xtask"]\nresolver = "2"\n'
                           '[profile.dev]\ndebug = 0\n[profile.test]\ndebug = 0\n'),
            "crates/ripr/Cargo.toml": '[package]\nname = "ripr"\nversion = "0.0.1"\nedition = "2024"\n',
            "crates/ripr/src/main.rs": "fn main() {}\n",
            "xtask/Cargo.toml": ('[package]\nname = "xtask"\nversion = "0.1.0"\nedition = "2024"\n'
                                 '[features]\ndefault = ["automation", "policy", "product"]\n'
                                 'automation = []\npolicy = []\nproduct = []\n'),
            "xtask/src/main.rs": (
                'fn main() { panic!("normal CLI must not run the fixture"); }\n'
                '#[cfg(test)] mod tests { mod rust_corpus_projection {\n'
                '#[test] fn genuine_workspace_producer_preserves_current_corpus_and_native_bounded_projection() {\n'
                'let output = std::env::var_os("RIPR_CORPUS_PROOF_EXPORT_DIR").unwrap();\n'
                'std::fs::write(std::path::PathBuf::from(output).join("actual-native-case"), b"fresh fixture").unwrap();\n'
                '} } }\n'),
            "xtask/tests/normal_binary.rs":
                '#[test] fn normal_binary() { assert!(!env!("CARGO_BIN_EXE_xtask").is_empty()); }\n',
        }
        for name, text in files.items():
            path = cls.root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text)
        cls.environment = mock.patch.dict(os.environ, {
            "GITHUB_ACTIONS": "true", "GITHUB_EVENT_NAME": "merge_group",
            "GITHUB_WORKSPACE": str(cls.root), "GITHUB_REPOSITORY": "fixture/ripr",
            "GITHUB_RUN_ID": "100", "GITHUB_RUN_ATTEMPT": "1", "GITHUB_JOB": "rust-test-shard",
            "RUNNER_OS": "Linux", "RUNNER_ARCH": "X64", "ImageOS": "ubuntu24",
            "ImageVersion": "native-control",
            "RUNNER_TEMP": str(producer), "CARGO_HOME": str(cargo_home),
            "CARGO_TARGET_DIR": str(cls.root / "target"), "CARGO_PROFILE_DEV_DEBUG": "0",
            "CARGO_PROFILE_TEST_DEBUG": "0", "CARGO_INCREMENTAL": "0", "RUSTUP_AUTO_INSTALL": "0",
            "GITHUB_OUTPUT": str(cls.outer / "outputs"), "GITHUB_ENV": str(cls.outer / "environment"),
        })
        cls.environment.start()
        cls.addClassCleanup(cls.environment.stop)
        for key in HANDOFF.CUSTODY.INDIRECT_COMPILER + HANDOFF.CUSTODY.FLAGS + (
                "CARGO_BUILD_TARGET", "CARGO_BUILD_BUILD_DIR"):
            os.environ.pop(key, None)
        for key in list(os.environ):
            if ((key.startswith("CARGO_PROFILE_") and key not in
                 ("CARGO_PROFILE_DEV_DEBUG", "CARGO_PROFILE_TEST_DEBUG"))
                    or (key.startswith("CARGO_TARGET_") and
                        key.endswith(("_RUSTFLAGS", "_LINKER", "_RUNNER")))):
                del os.environ[key]
        cls.native("git", "init", "-q")
        cls.native(cls.cargo, "generate-lockfile", "--offline")
        cls.native("git", "add", ".")
        cls.native("git", "-c", "user.name=Editor fixture",
                   "-c", "user.email=fixture@example.invalid", "commit", "-qm", "native fixture")
        os.environ["GITHUB_SHA"] = cls.native("git", "rev-parse", "HEAD").stdout.strip()
        with contextlib.redirect_stdout(io.StringIO()):
            HANDOFF.prepare(cls.root)
        cls.captures = []
        for phase, extra, command in zip(HANDOFF.PHASES, (["--exclude", "xtask"], []), HANDOFF.PRODUCER):
            outcome = cls.native(cls.cargo, "test", "--no-run", "--locked", "--workspace",
                                 *extra, "--message-format=json-render-diagnostics")
            path = cls.root / f"target/nextest/ci/build-metrics/{phase}.artifacts.jsonl"
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(outcome.stdout)
            path.with_name(phase + ".txt").write_text("native_exit=0\ncommand=" + command + " \n")
            cls.captures.append(path)
        with contextlib.redirect_stdout(io.StringIO()):
            HANDOFF.freeze(cls.root)
        cls.producer = producer
        cls.payload = producer / "ripr-editor-test-harness/payload"
        cls.identity = json.loads((cls.payload / "identity.json").read_text())
        cls.harness = Path(cls.identity["compiler_message"]["executable"])
        cls.saved = {path: path.read_bytes() for path in [
            cls.root / "xtask/src/main.rs", cls.harness, *cls.captures,
            *(path.with_name(phase + ".txt") for path, phase in zip(cls.captures, HANDOFF.PHASES))]}
        cls.normal = next(row for row in map(json.loads, cls.captures[1].read_text().splitlines())
                          if row.get("reason") == "compiler-artifact"
                          and row.get("target", {}).get("name") == "xtask"
                          and row.get("profile", {}).get("test") is False)
        listed = cls.native(str(cls.harness), "--list", "--format=terse").stdout
        if listed != HANDOFF.CASE + ": test\n":
            raise AssertionError("the native control must contain exactly the real producer identity")

    @classmethod
    def native(cls, *args, check=True):
        return subprocess.run(args, cwd=cls.root, check=check, text=True,
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=60)

    def setUp(self):
        for path, data in self.saved.items():
            path.write_bytes(data)
        self.owned = tempfile.TemporaryDirectory(prefix="editor-consumer-", dir=self.outer)
        self.addCleanup(self.owned.cleanup)
        self.runner = Path(self.owned.name)
        self.job = mock.patch.dict(os.environ, {
            "RUNNER_TEMP": str(self.runner), "GITHUB_JOB": "vscode",
            "GITHUB_ENV": str(self.runner / "environment")})
        self.job.start()
        self.addCleanup(self.job.stop)
        self.run = {"id": 100, "run_attempt": 1, "head_sha": os.environ["GITHUB_SHA"],
                    "repository": {"id": 42, "full_name": "fixture/ripr"},
                    "head_repository": {"id": 42}}
        self.identity_copy = copy.deepcopy(self.identity)
        self.archive = self.runner / "controlled.zip"
        self.artifacts = []
        self.metadata = None
        self.second_run = None
        self.metadata_changed = False
        self.requests = []
        self.write_archive()

    def write_archive(self, extra=False):
        with zipfile.ZipFile(self.archive, "w", zipfile.ZIP_DEFLATED) as payload:
            payload.write(self.payload / "xtask", "xtask")
            payload.writestr("identity.json", json.dumps(self.identity_copy) + "\n")
            if extra:
                payload.writestr("../escape", "forbidden")
        self.metadata = {
            "id": 300, "name": "editor-xtask-1", "expired": False,
            "size_in_bytes": self.archive.stat().st_size,
            "digest": "sha256:" + HANDOFF.TRANSPORT.digest(self.archive),
            "workflow_run": {"id": 100, "head_sha": self.run["head_sha"],
                             "repository_id": 42, "head_repository_id": 42}}
        self.artifacts = [self.metadata]

    def api(self, suffix, output=None, paginate=False):
        self.requests.append(suffix)
        if suffix == "runs/100":
            if self.second_run and self.requests.count(suffix) > 1:
                return self.second_run
            return self.run
        if suffix == "runs/100/artifacts?per_page=100":
            self.assertTrue(paginate)
            return [{"total_count": len(self.artifacts), "artifacts": self.artifacts}]
        if suffix == "artifacts/300":
            return {**self.metadata, "expired": True} if self.metadata_changed else self.metadata
        if suffix == "artifacts/300/zip":
            with self.archive.open("rb") as source:
                shutil.copyfileobj(source, output)
            return None
        raise AssertionError("unexpected API request: " + suffix)

    def receive(self):
        with contextlib.redirect_stdout(io.StringIO()):
            return HANDOFF.receive(self.root, "editor", self)

    def refuse(self):
        with self.assertRaises((ValueError, OSError, KeyError, TypeError)):
            self.receive()
        self.assertFalse((self.runner / "ripr-editor-test-harness/receipt.json").exists())

    def test_real_harness_runs_the_exact_case_in_a_fresh_export_without_cargo(self):
        receipt = self.receive()
        exported = self.runner / "fresh-export"
        exported.mkdir()
        blocked = self.runner / "blocked-bin"
        blocked.mkdir()
        cargo = blocked / "cargo"
        cargo.write_text('#!/bin/sh\nprintf invoked > "$EDITOR_CARGO_TRACE"\nexit 97\n')
        cargo.chmod(0o700)
        trace = self.runner / "unexpected-cargo"
        with mock.patch.dict(os.environ, {
                "RIPR_CORPUS_PROOF_EXPORT_DIR": str(exported),
                "GH_TOKEN": "fixture-secret", "GITHUB_TOKEN": "other",
                "PATH": str(blocked) + os.pathsep + os.environ["PATH"],
                "EDITOR_CARGO_TRACE": str(trace)}):
            result = self.native(sys.executable, "-I", str(SCRIPT), "run",
                                 "--root", str(self.root), "--receipt", str(receipt))
        self.assertFalse(trace.exists(), "configured native execution invoked Cargo")
        self.assertEqual((exported / "actual-native-case").read_text(), "fresh fixture")
        self.assertIn("test " + HANDOFF.CASE + " ... ok", result.stdout)
        self.assertIn("1 passed; 0 failed; 0 ignored", result.stdout)
        observed = json.loads(result.stdout.splitlines()[0])
        self.assertEqual(observed["compiler_message"], self.identity["compiler_message"])
        self.assertNotEqual(observed["executable"], observed["compiler_message"]["executable"])
        self.assertEqual(observed["checkout_sha"], os.environ["GITHUB_SHA"])
        self.assertNotIn("fixture-secret", result.stdout + result.stderr)
        self.assertEqual(self.requests.count("artifacts/300/zip"), 1)

    def test_absent_and_unsupported_handoffs_leave_cargo_selection_available(self):
        self.artifacts = []
        self.assertIsNone(self.receive())
        self.assertFalse((self.runner / "ripr-editor-test-harness").exists())
        self.requests.clear()
        with mock.patch.dict(os.environ, {"GITHUB_JOB": "foreign-consumer"}):
            self.refuse()
        with mock.patch.dict(os.environ, {"GITHUB_EVENT_NAME": "pull_request"}):
            self.assertIsNone(self.receive())
        self.assertEqual(self.requests, [])

    def test_wrong_source_run_attempt_or_event_identity_refuses(self):
        for field, value in (("checkout_sha", "a" * 40), ("run_id", 101), ("run_attempt", 2)):
            self.identity_copy = {**self.identity, field: value}
            self.write_archive()
            self.refuse()
            shutil.rmtree(self.runner / "ripr-editor-test-harness", ignore_errors=True)
        self.identity_copy = copy.deepcopy(self.identity)
        self.identity_copy["context"]["identity"]["GITHUB_SHA"] = "b" * 40
        self.write_archive()
        self.refuse()

    def test_current_attempt_cannot_select_an_older_payload(self):
        self.run["run_attempt"] = 2
        with mock.patch.dict(os.environ, {"GITHUB_RUN_ATTEMPT": "2"}):
            self.refuse()

    def test_normal_cli_and_foreign_features_profile_or_source_refuse(self):
        for row in (self.normal,
                    {**self.identity["compiler_message"], "features": ["policy"]},
                    {**self.identity["compiler_message"], "profile": {"test": False}},
                    {**self.identity["compiler_message"], "manifest_path": "/foreign/Cargo.toml"}):
            self.identity_copy = {**self.identity, "compiler_message": row}
            self.write_archive()
            self.refuse()
            shutil.rmtree(self.runner / "ripr-editor-test-harness", ignore_errors=True)

    def test_archive_digest_unsafe_members_and_changed_metadata_refuse(self):
        with mock.patch.object(HANDOFF.shutil, "disk_usage", return_value=mock.Mock(free=0)):
            self.refuse()
        shutil.rmtree(self.runner / "ripr-editor-test-harness", ignore_errors=True)
        self.metadata["digest"] = "sha256:" + "0" * 64
        self.refuse()
        shutil.rmtree(self.runner / "ripr-editor-test-harness", ignore_errors=True)
        self.write_archive(extra=True)
        self.refuse()
        shutil.rmtree(self.runner / "ripr-editor-test-harness", ignore_errors=True)
        self.write_archive()
        self.metadata_changed = True
        self.refuse()

    def test_run_movement_and_ambiguous_inventory_refuse(self):
        self.second_run = {**self.run, "run_attempt": 2}
        self.refuse()
        shutil.rmtree(self.runner / "ripr-editor-test-harness", ignore_errors=True)
        self.second_run = None
        self.artifacts.append(copy.deepcopy(self.metadata))
        self.refuse()

    def test_current_source_content_change_is_not_stat_freshness(self):
        path = self.root / "xtask/src/main.rs"
        original = path.stat()
        path.write_bytes(self.saved[path] + b"// changed source\n")
        os.utime(path, ns=(original.st_atime_ns, original.st_mtime_ns))
        self.refuse()

    def test_configured_missing_invalid_or_changed_private_bytes_refuse(self):
        receipt = self.receive()
        with self.assertRaises(ValueError):
            HANDOFF.execution(self.root, self.runner / "missing-receipt.json")
        value = json.loads(receipt.read_text())
        binary = Path(value["executable"])
        binary.chmod(0o700)
        binary.write_bytes(binary.read_bytes() + b"changed")
        with self.assertRaises(ValueError):
            HANDOFF.execution(self.root, receipt)
        receipt.write_text("{}\n")
        with self.assertRaises(ValueError):
            HANDOFF.execution(self.root, receipt)

    def test_same_run_source_and_case_identity_are_rechecked_at_execution(self):
        receipt = self.receive()
        original = receipt.read_bytes()
        for field, value in (("run_attempt", 2), ("test_name", "neighboring_test"),
                              ("producer_job", "different-job")):
            changed = json.loads(original)
            changed["payload"][field] = value
            receipt.write_text(json.dumps(changed) + "\n")
            with self.assertRaises(ValueError):
                HANDOFF.execution(self.root, receipt)
        receipt.write_bytes(original)
        for env in ({"GITHUB_EVENT_NAME": "workflow_dispatch"},
                    {"GITHUB_JOB": "foreign-consumer"}, {"ImageVersion": "different-image"}):
            with mock.patch.dict(os.environ, env):
                with self.assertRaises(ValueError):
                    HANDOFF.execution(self.root, receipt)

    def test_native_capture_requires_one_complete_success_and_exact_producer(self):
        path = self.captures[1]
        original = self.saved[path]
        rows = [json.loads(line) for line in original.decode().splitlines()]
        for changed in (rows[:-1], rows + [rows[-1]],
                        [*rows[:-1], {"reason": "build-finished", "success": False}]):
            path.write_text("".join(json.dumps(row) + "\n" for row in changed))
            with self.assertRaises(ValueError):
                HANDOFF.captures(self.root)
        path.write_bytes(original)
        phase = path.with_name("workspace.txt")
        for changed in ("native_exit=1\ncommand=" + HANDOFF.PRODUCER[1] + "\n",
                        "native_exit=0\ncommand=cargo build --release\n"):
            phase.write_text(changed)
            with self.assertRaises(ValueError):
                HANDOFF.captures(self.root)

    def test_partial_capture_wrong_harness_and_duplicate_fields_refuse(self):
        path = self.captures[1]
        original = self.saved[path]
        path.write_bytes(original.rstrip(b"\n"))
        with self.assertRaises(ValueError):
            HANDOFF.captures(self.root)
        rows = [json.loads(line) for line in original.decode().splitlines()]
        for row in rows:
            if row.get("executable") == str(self.harness):
                row["profile"]["test"] = False
        path.write_text("".join(json.dumps(row) + "\n" for row in rows))
        with self.assertRaises(ValueError):
            HANDOFF.captures(self.root)
        path.write_text(original.decode().replace('"reason":', '"reason":"decoy","reason":', 1))
        with self.assertRaises(ValueError):
            HANDOFF.captures(self.root)


if __name__ == "__main__":
    unittest.main()
