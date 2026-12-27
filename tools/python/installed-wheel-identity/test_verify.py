import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

from verify_installed_wheel import verify


class InstalledWheelIdentity(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name)
        payload = self.root / "qualified-payload" / "v0.11.0" / "x86_64-pc-windows-msvc"
        payload.mkdir(parents=True)
        self.identity_file = payload / "payload-identity.json"
        self.binary = self.root / "ripr.exe"
        self.binary.write_bytes(b"qualified")
        self.hash = hashlib.sha256(self.binary.read_bytes()).hexdigest()
        self.identity = {
            "kind": "ripr_final_native_payload", "schema_version": 1,
            "source": {"commit_sha": "a" * 40, "tree_sha": "b" * 40},
            "cargo_lock_sha256": "f" * 64,
            "target": "x86_64-pc-windows-msvc", "version": "0.11.0", "executable": "ripr.exe",
            "files": [{"role": "executable", "path": "ripr.exe", "sha256": self.hash}],
        }
        self.download = {"url": "file:///ripr_rs-0.11.0-py3-none-win_amd64.whl",
                         "archive_info": {"hashes": {"sha256": "c" * 64}}}
        self.metadata = {"name": "ripr-rs", "version": "0.11.0"}
        self.producer = {
            "kind": "ripr_native_python_wheel", "schema_version": 1,
            "target": self.identity["target"], "version": "0.11.0", "python_version": "0.11.0",
            "source_commit": "a" * 40, "source_tree": "b" * 40, "platform_tag": "win_amd64",
            "wheel": "ripr_rs-0.11.0-py3-none-win_amd64.whl", "wheel_sha256": "c" * 64,
            "payload_identity_sha256": hashlib.sha256(json.dumps(self.identity).encode()).hexdigest(),
        }
        wheels = self.root / "packages" / "wheels"
        wheels.mkdir(parents=True)
        self.producer_file = wheels / "wheel-native-receipt-x86_64-pc-windows-msvc.json"

    def write_inputs(self, identity_bytes=None):
        if identity_bytes is None:
            identity_bytes = json.dumps(self.identity).encode()
        self.identity_file.write_bytes(identity_bytes)
        self.producer_file.write_text(json.dumps(self.producer), encoding="utf-8")
        package = {"download_info": self.download, "metadata": self.metadata}
        (self.root / "pip-report.json").write_text(json.dumps({"install": [package]}), encoding="utf-8")

    def verify(self, *, identity_bytes=None, native_version="0.11.0", tree="b" * 40, lock_sha256="f" * 64):
        self.write_inputs(identity_bytes)
        return verify(self.root, self.root, "x86_64-pc-windows-msvc", native_version, "a" * 40, "win_amd64",
                      tree=tree, lock_sha256=lock_sha256)

    def set_versions(self, native, python):
        self.identity["version"] = self.producer["version"] = native
        self.producer["payload_identity_sha256"] = hashlib.sha256(json.dumps(self.identity).encode()).hexdigest()
        self.producer["python_version"] = self.metadata["version"] = python
        self.producer["wheel"] = f"ripr_rs-{python}-py3-none-win_amd64.whl"
        self.download["url"] = "file:///" + self.producer["wheel"]

    def test_matching_alpha_wheel_and_report_refused_for_stable_native_version(self):
        self.set_versions("0.11.0", "0.11.0a1")
        with self.assertRaisesRegex(ValueError, "native version"):
            self.verify()
        self.assertFalse((self.root / "installed-wheel-identity.json").exists())

    def test_retry_cli_preserves_history_and_withholds_success_path(self):
        # Use the real CLI with its scripts directory pointed at the fixture.
        verifier = Path(__file__).with_name("verify_installed_wheel.py")
        entry = ("import runpy, sys, sysconfig; "
                 "sysconfig.get_path = lambda _: sys.argv[2]; "
                 "runpy.run_path(sys.argv[1], run_name='__main__')")
        env = dict(os.environ, RUNNER_TEMP=str(self.root),
                   TARGET=self.identity["target"], VERSION="v0.11.0",
                   CANDIDATE_SHA="a" * 40, WHEEL_TAG="win_amd64",
                   CANDIDATE_TREE="b" * 40, CARGO_LOCK_SHA256="f" * 64)

        def attempt():
            self.write_inputs()
            return subprocess.run([sys.executable, "-B", "-c", entry, str(verifier), str(self.root)],
                                  env=env, capture_output=True, timeout=15, check=False)

        first = attempt()
        self.assertEqual(first.returncode, 0, first.stderr)
        self.assertEqual(first.stdout, (self.binary.as_posix() + "\n").encode())
        receipt = self.root / "installed-wheel-identity.json"
        archived = self.root / "attempt-1" / receipt.name
        archived.parent.mkdir()
        prior = receipt.read_bytes()
        archived.write_bytes(prior)
        for variable in ("CANDIDATE_TREE", "CARGO_LOCK_SHA256"):
            with self.subTest(missing=variable):
                saved = env.pop(variable)
                missing = attempt()
                self.assertNotEqual(missing.returncode, 0)
                self.assertIn(variable.encode(), missing.stderr)
                self.assertEqual(missing.stdout, b"")
                env[variable] = saved
        self.set_versions("0.11.0", "0.11.0a1")
        retry = attempt()
        self.assertNotEqual(retry.returncode, 0)
        self.assertIn(b"wheel producer Python version differs", retry.stderr)
        self.assertEqual(retry.stdout, b"")
        self.assertEqual(archived.read_bytes(), prior)

    def test_supported_prerelease_versions(self):
        versions = (("0.11.0-alpha.1", "0.11.0a1"),
                    ("0.11.0-beta.2", "0.11.0b2"),
                    ("0.11.0-rc.12", "0.11.0rc12"))
        for native, python in versions:
            with self.subTest(native=native):
                self.set_versions(native, python)
                self.assertEqual(self.verify(native_version=native), self.binary)

    def test_lossy_or_unsupported_native_version_refused(self):
        for native in ("0.11.0-preview.1", "0.11.0-rc.01", "0.11.0+build.1"):
            with self.subTest(native=native):
                self.set_versions(native, "0.11.0")
                with self.assertRaisesRegex(ValueError, "unsupported native version"):
                    self.verify(native_version=native)

    def test_smoke_path_names_verified_executable_and_receipt_distinguishes_hashes(self):
        (self.root / "ripr").write_bytes(b"extensionless sibling")
        self.assertEqual(self.verify(), self.binary)
        receipt = json.loads((self.root / "installed-wheel-identity.json").read_bytes())
        self.assertEqual(receipt["executable_sha256"], self.hash)
        self.assertEqual(receipt["wheel_sha256"], "c" * 64)

    def test_substitution_refuses_before_receipt(self):
        self.binary.write_bytes(b"different")
        with self.assertRaisesRegex(ValueError, "pip-installed ripr.exe SHA-256"):
            self.verify()
        self.assertFalse((self.root / "installed-wheel-identity.json").exists())

    def test_foreign_candidate_refuses(self):
        self.identity["source"]["commit_sha"] = "d" * 40
        with self.assertRaisesRegex(ValueError, "does not match"):
            self.verify()

    def test_wrong_wheel_tag_refuses(self):
        self.download["url"] = self.download["url"].replace("win_amd64", "win32")
        with self.assertRaisesRegex(ValueError, "expected win_amd64"):
            self.verify()

    def test_wrong_wheel_basename_with_same_tag_refuses(self):
        self.download["url"] = self.download["url"].replace("ripr_rs-", "other-")
        with self.assertRaisesRegex(ValueError, "expected win_amd64 wheel ripr_rs-"):
            self.verify()
        self.assertFalse((self.root / "installed-wheel-identity.json").exists())

    def test_same_executable_in_alternate_wheel_refuses(self):
        self.download["archive_info"]["hashes"]["sha256"] = "e" * 64
        with self.assertRaisesRegex(ValueError, "pip wheel SHA-256"):
            self.verify()

    def test_reported_distribution_name_and_version_are_checked(self):
        for field in ("name", "version"):
            with self.subTest(field=field), patch.dict(self.metadata, {field: "other"}):
                with self.assertRaisesRegex(ValueError, "distribution name or version"):
                    self.verify()

    def test_other_source_tree_refuses(self):
        self.producer["source_tree"] = "d" * 40
        with self.assertRaisesRegex(ValueError, "does not match the qualified payload"):
            self.verify()

    def test_matching_producer_and_payload_with_stale_tree_refuse(self):
        self.producer["source_tree"] = self.identity["source"]["tree_sha"] = "d" * 40
        self.producer["payload_identity_sha256"] = hashlib.sha256(json.dumps(self.identity).encode()).hexdigest()
        with self.assertRaisesRegex(ValueError, "source tree differs"):
            self.verify()
        self.assertFalse((self.root / "installed-wheel-identity.json").exists())

    def test_matching_producer_and_payload_with_stale_lock_refuse(self):
        self.identity["cargo_lock_sha256"] = "e" * 64
        self.producer["payload_identity_sha256"] = hashlib.sha256(json.dumps(self.identity).encode()).hexdigest()
        with self.assertRaisesRegex(ValueError, "Cargo.lock differs"):
            self.verify()
        self.assertFalse((self.root / "installed-wheel-identity.json").exists())

    def test_matching_empty_or_malformed_source_values_refused(self):
        # An absent job output becomes an empty string in the smoke environment.
        for tree, lock, reason in (
            ("", "f" * 64, "source tree differs"),
            ("g" * 40, "f" * 64, "source tree differs"),
            ("b" * 40, "", "Cargo.lock differs"),
            ("b" * 40, "g" * 64, "Cargo.lock differs"),
        ):
            with self.subTest(tree=tree, lock=lock):
                self.producer["source_tree"] = self.identity["source"]["tree_sha"] = tree
                self.identity["cargo_lock_sha256"] = lock
                self.producer["payload_identity_sha256"] = hashlib.sha256(json.dumps(self.identity).encode()).hexdigest()
                with self.assertRaisesRegex(ValueError, reason):
                    self.verify(tree=tree, lock_sha256=lock)
                self.assertFalse((self.root / "installed-wheel-identity.json").exists())

    def test_payload_identity_digest_binds_raw_bytes_not_reserialized_json(self):
        pretty = (json.dumps(self.identity, indent=2) + "\n").encode()
        self.assertEqual(json.loads(pretty), self.identity)
        self.assertNotEqual(pretty, json.dumps(self.identity).encode())
        receipt = self.root / "installed-wheel-identity.json"

        with self.assertRaisesRegex(ValueError, "does not match the qualified payload"):
            self.verify(identity_bytes=pretty)
        self.assertFalse(receipt.exists())

        self.producer["payload_identity_sha256"] = hashlib.sha256(pretty).hexdigest()
        self.assertEqual(self.verify(identity_bytes=pretty), self.binary)
        self.assertTrue(receipt.is_file())
