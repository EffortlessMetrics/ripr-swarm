"""Actual Git/Cargo fixture controls for the optional prepared-help protocol."""

import contextlib
import importlib.util
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest import mock


SPEC = importlib.util.spec_from_file_location("guide_help", Path(__file__).with_name("guide-help.py"))
GUIDE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(GUIDE)


class PreparedHelp(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.temporary = tempfile.TemporaryDirectory(prefix="guide-help-control-")
        base = Path(cls.temporary.name)
        cls.root = base / "workspace"
        cls.root.mkdir()
        cls.runner = base / "runner"
        cls.runner.mkdir()
        cls.home = base / "cargo-home"
        cls.home.mkdir()
        cls.cargo = os.environ.get("GUIDE_TEST_CARGO", "cargo")
        version = subprocess.run(["rustc", "--version"], check=True, capture_output=True,
                                 text=True, timeout=10).stdout.split()[1]
        files = {
            ".gitignore": "target/\n",
            "rust-toolchain.toml": f'[toolchain]\nchannel = "{version}"\n',
            "Cargo.toml": ('[workspace]\nmembers = ["crates/ripr", "xtask"]\nresolver = "2"\n'
                           '[workspace.package]\nversion = "0.0.1"\n'
                           '[profile.dev]\ndebug = 0\n[profile.test]\ndebug = 0\n'),
            "crates/ripr/Cargo.toml": ('[package]\nname = "ripr"\nversion.workspace = true\n'
                                      'edition = "2024"\n[features]\n'
                                      'default = ["lang-python", "lang-rust", "lang-typescript"]\n'
                                      'lang-python = []\nlang-rust = []\nlang-typescript = []\n'),
            "crates/ripr/src/main.rs": 'fn main() { println!("native prepared help fixture"); }\n',
            "xtask/Cargo.toml": '[package]\nname = "xtask"\nversion = "0.0.1"\nedition = "2024"\n',
            "xtask/src/lib.rs": 'pub fn fixture() {}\n',
            "crates/ripr/tests/normal_binary.rs":
                '#[test] fn normal_binary() { assert!(!env!("CARGO_BIN_EXE_ripr").is_empty()); }\n',
        }
        for name, text in files.items():
            path = cls.root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text)
        cls.environment = {
            "GITHUB_ACTIONS": "true", "GITHUB_WORKSPACE": str(cls.root),
            "GITHUB_REPOSITORY": "fixture/ripr", "GITHUB_RUN_ID": "100",
            "GITHUB_RUN_ATTEMPT": "1", "GITHUB_JOB": "shards",
            "RUNNER_TEMP": str(cls.runner), "CARGO_HOME": str(cls.home),
            "CARGO_TARGET_DIR": str(cls.root / "target"), "CARGO_PROFILE_DEV_DEBUG": "0",
            "CARGO_INCREMENTAL": "0", "RUSTUP_AUTO_INSTALL": "0",
        }
        for key in list(os.environ):
            if key in GUIDE.INDIRECT_COMPILER + GUIDE.FLAGS or key.startswith("CARGO_PROFILE_"):
                cls.environment[key] = ""
        cls.environment["CARGO_PROFILE_DEV_DEBUG"] = "0"
        cls.environment["CARGO_PROFILE_TEST_DEBUG"] = "0"
        cls.patch = mock.patch.dict(os.environ, cls.environment)
        cls.patch.start()
        # Empty unsupported profile variables also represent a custom setting;
        # this private child fixture removes them instead of modifying its parent.
        for key in list(os.environ):
            if key.startswith("CARGO_PROFILE_") and key not in (
                    "CARGO_PROFILE_DEV_DEBUG", "CARGO_PROFILE_TEST_DEBUG"):
                del os.environ[key]
        cls.native("git", "init", "-q")
        cls.native(cls.cargo, "generate-lockfile", "--offline")
        cls.native("git", "add", ".")
        cls.native("git", "-c", "user.name=Guide fixture", "-c", "user.email=fixture@example.invalid",
                "commit", "-qm", "owned guide fixture")
        os.environ["GITHUB_SHA"] = cls.native("git", "rev-parse", "HEAD").stdout.strip()
        cls.directory = GUIDE.owned_directory()
        GUIDE.prepare(cls.root, cls.directory)
        first = cls.native(cls.cargo, "test", "--no-run", "--locked", "--offline", "--workspace",
                           "--exclude", "xtask", "--message-format=json-render-diagnostics")
        build = cls.native(cls.cargo, "test", "--no-run", "--locked", "--offline", "--workspace",
                           "--message-format=json-render-diagnostics")
        cls.capture = cls.root / "target/nextest/ci/build-metrics/workspace.artifacts.jsonl"
        cls.capture.parent.mkdir(parents=True)
        cls.capture.write_text(build.stdout)
        cls.first_capture = cls.capture.with_name("without-xtask.artifacts.jsonl")
        cls.first_capture.write_text(first.stdout)
        cls.captures = (str(cls.first_capture), str(cls.capture))
        with contextlib.redirect_stdout(io.StringIO()):
            GUIDE.freeze(cls.root, cls.directory, cls.captures)
        cls.state = (cls.directory / "state.json").read_bytes()
        cls.manifest = (cls.directory / "manifest.json").read_bytes()
        cls.source = (cls.root / "crates/ripr/src/main.rs").read_bytes()
        cls.canonical = cls.root / "target/debug/ripr"
        cls.binary = cls.canonical.read_bytes()
        cls.private = cls.directory / json.loads(cls.manifest)["nonce"] / "ripr"
        cls.native_capture = cls.capture.read_bytes()
        cls.native_first = cls.first_capture.read_bytes()

    @classmethod
    def native(cls, *command, check=True):
        return subprocess.run(command, cwd=cls.root, check=check, text=True,
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=60)

    @classmethod
    def tearDownClass(cls):
        cls.patch.stop()
        cls.temporary.cleanup()

    def setUp(self):
        self.source_path = self.root / "crates/ripr/src/main.rs"
        self.source_path.write_bytes(self.source)
        self.capture.write_bytes(self.native_capture)
        self.first_capture.write_bytes(self.native_first)
        for name, value in (("state.json", self.state), ("manifest.json", self.manifest)):
            (self.directory / name).write_bytes(value)
        self.private.chmod(0o700)
        self.private.write_bytes(self.binary)
        self.private.chmod(0o500)
        self.canonical.write_bytes(self.binary)
        self.canonical.chmod(0o700)

    def manifest_change(self, change):
        value = json.loads(self.manifest)
        change(value)
        (self.directory / "manifest.json").write_text(json.dumps(value))

    def refused(self, pattern):
        with self.assertRaisesRegex(GUIDE.Refusal, pattern):
            GUIDE.verify(self.root, self.directory)

    def test_native_prepared_copy_runs_without_cargo(self):
        native_run = subprocess.run
        observed = []

        def no_cargo(command, **kwargs):
            executable = Path(command[0])
            self.assertNotIn(executable.name, ("cargo", "cargo.exe"))
            self.assertNotEqual(str(executable), self.cargo)
            observed.append(str(executable))
            return native_run(command, **kwargs)

        with mock.patch.object(subprocess, "run", side_effect=no_cargo):
            selected = GUIDE.verify(self.root, self.directory)
            self.assertEqual(selected, self.private)
            result = self.native(str(selected), "--help")
        self.assertEqual(result.stdout, "native prepared help fixture\n")
        self.assertNotEqual(selected, self.canonical)
        self.assertIn("git", observed)
        self.assertIn("rustc", observed)
        self.assertIn(str(self.private), observed)

    def test_absent_optional_handoff_has_no_prepared_credit(self):
        (self.directory / "manifest.json").unlink()
        self.assertIsNone(GUIDE.verify(self.root, self.directory))

    def test_canonical_replacement_cannot_replace_private_bytes(self):
        self.canonical.write_text("an unrelated later Cargo output")
        selected = GUIDE.verify(self.root, self.directory)
        self.assertEqual(self.native(str(selected), "--help").stdout, "native prepared help fixture\n")

    def test_source_edit_with_preserved_mtime_is_refused(self):
        before = self.source_path.stat()
        self.source_path.write_bytes(self.source.replace(b"native", b"forged"))
        os.utime(self.source_path, ns=(before.st_atime_ns, before.st_mtime_ns))
        self.assertEqual(self.source_path.stat().st_mtime_ns, before.st_mtime_ns)
        self.refused("changed checkout source contents")

    def test_untracked_inputs_refuse_with_bounded_escaped_path_diagnostics(self):
        names = ["untracked-0-\n\x1b[31m-λ.txt", "untracked-1-" + "x" * 180 + ".txt"]
        names.extend(f"untracked-{index}.txt" for index in range(2, 7))
        paths = [self.root / name for name in names]
        for path in paths:
            path.write_text("owned diagnostic fixture\n")
            self.addCleanup(path.unlink, missing_ok=True)
        script = Path(__file__).with_name("guide-help.py")
        failed = self.native(sys.executable, "-I", str(script), "verify", "--root",
                             str(self.root), check=False)
        self.assertEqual(failed.returncode, 2)
        self.assertEqual(failed.stdout, "")
        self.assertEqual(len(failed.stderr.splitlines()), 1)
        self.assertTrue(failed.stderr.isascii())
        self.assertLess(len(failed.stderr), 8192)
        prefix = "guide_help=verify_refused reason=untracked checkout inputs "
        self.assertTrue(failed.stderr.startswith(prefix))
        detail = json.loads(failed.stderr[len(prefix):])
        self.assertEqual(detail["count"], 7)
        self.assertEqual(detail["paths_omitted"], 3)
        self.assertEqual(len(detail["sample"]), 4)
        self.assertEqual(detail["sample"][0], {"path": names[0], "truncated": False})
        self.assertEqual(detail["sample"][1], {"path": names[1][:160], "truncated": True})
        self.assertEqual(detail["sample"][2]["path"], names[2])
        self.assertEqual(detail["sample"][3]["path"], names[3])
        for path in paths:
            path.unlink()
        self.assertEqual(GUIDE.verify(self.root, self.directory), self.private)

    def test_changed_private_bytes_are_refused(self):
        self.private.chmod(0o700)
        self.private.write_bytes(b"X" + self.binary[1:])
        self.refused("changed private product bytes")

    def test_wrong_features_are_refused(self):
        self.manifest_change(lambda value: value["artifacts"][-1].update(features=["lang-rust"]))
        self.refused("wrong selected features")

    def test_bin_test_is_not_a_normal_executable(self):
        self.manifest_change(lambda value: value["artifacts"][-1]["profile"].update(test=True))
        self.refused("wrong selected profile")

    def test_wrong_profile_or_boolean_alias_is_refused(self):
        for change in ({"debuginfo": 2}, {"opt_level": "3"}, {"test": 0}):
            with self.subTest(change=change):
                self.manifest_change(lambda value: value["artifacts"][-1]["profile"].update(change))
                self.refused("wrong selected profile")

    def test_foreign_source_target_package_and_executable_are_refused(self):
        for field, replacement, diagnostic in (
            ("src_path", "/foreign/main.rs", "foreign product source"),
            ("kind", ["test"], "wrong product target"),
        ):
            with self.subTest(field=field):
                self.manifest_change(lambda value: value["artifacts"][-1]["target"].update({field: replacement}))
                self.refused(diagnostic)
        self.manifest_change(lambda value: value["artifacts"][-1].update(package_id="path+file:///foreign#0.0.1"))
        self.refused("foreign product package")
        self.manifest_change(lambda value: value["artifacts"][-1].update(executable="/foreign/ripr"))
        self.refused("wrong selected executable")

    def test_foreign_checkout_and_job_context_are_refused(self):
        with mock.patch.dict(os.environ, {"GITHUB_WORKSPACE": str(self.runner)}):
            self.refused("foreign workspace")
        with mock.patch.dict(os.environ, {"GITHUB_RUN_ATTEMPT": "2"}):
            self.refused("stale or foreign preparation context")

    def test_stale_transaction_is_refused(self):
        self.manifest_change(lambda value: value.update(nonce="0" * 32))
        self.refused("stale preparation transaction")

    def test_custom_flags_and_compiler_are_not_implicitly_compatible(self):
        for key, value in (("RUSTFLAGS", "--cfg different"), ("RUSTC_WRAPPER", "/foreign/wrapper")):
            with self.subTest(key=key), mock.patch.dict(os.environ, {key: value}):
                self.refused("custom Rust flags|indirect compiler")

    def test_missing_capture_cannot_reuse_a_stale_file(self):
        GUIDE.prepare(self.root, self.directory)
        with self.assertRaisesRegex(GUIDE.Refusal, "no completed current native capture"):
            GUIDE.freeze(self.root, self.directory, ("", str(self.capture)))
        self.assertTrue(self.capture.exists())
        self.assertIsNone(GUIDE.verify(self.root, self.directory))

    def test_ambiguous_normal_artifact_is_refused(self):
        GUIDE.prepare(self.root, self.directory)
        records = [json.loads(line) for line in self.native_capture.splitlines() if line.strip()]
        selected = json.loads(self.manifest)["artifacts"][-1]
        records.insert(-1, selected)
        self.capture.write_text("\n".join(json.dumps(record) for record in records) + "\n")
        with self.assertRaisesRegex(GUIDE.Refusal, "ambiguous normal product"):
            GUIDE.freeze(self.root, self.directory, self.captures)
        self.assertIsNone(GUIDE.verify(self.root, self.directory))

    def test_failed_completion_does_not_publish(self):
        GUIDE.prepare(self.root, self.directory)
        records = [json.loads(line) for line in self.native_capture.splitlines() if line.strip()]
        records[-1]["success"] = False
        self.capture.write_text("\n".join(json.dumps(record) for record in records) + "\n")
        with self.assertRaisesRegex(GUIDE.Refusal, "did not complete successfully"):
            GUIDE.freeze(self.root, self.directory, self.captures)
        self.assertIsNone(GUIDE.verify(self.root, self.directory))

    def test_source_changed_during_build_does_not_publish(self):
        GUIDE.prepare(self.root, self.directory)
        self.source_path.write_bytes(self.source + b"// later source\n")
        with self.assertRaisesRegex(GUIDE.Refusal, "changed checkout source contents"):
            GUIDE.freeze(self.root, self.directory, self.captures)
        self.assertFalse((self.directory / "manifest.json").exists())

    def test_all_fresh_old_artifacts_cannot_authorize_prepared_credit(self):
        self.manifest_change(lambda value: [artifact.update(fresh=True) for artifact in value["artifacts"]])
        self.refused("product was not rebuilt")

    def test_independent_consumers_recheck_current_source(self):
        script = Path(__file__).with_name("guide-help.py")
        first = self.native(sys.executable, "-I", str(script), "verify", "--root", str(self.root))
        self.assertEqual(first.stdout.strip(), str(self.private))
        before = self.source_path.stat()
        self.source_path.write_bytes(self.source.replace(b"native", b"forged"))
        os.utime(self.source_path, ns=(before.st_atime_ns, before.st_mtime_ns))
        second = self.native(sys.executable, "-I", str(script), "verify", "--root", str(self.root), check=False)
        self.assertEqual(second.returncode, 2)
        self.assertEqual(second.stdout, "")
        self.assertIn("changed checkout source contents", second.stderr)

    def test_actual_failed_rebuild_cannot_credit_old_binary(self):
        GUIDE.prepare(self.root, self.directory)
        self.source_path.write_text("this is not Rust\n")
        build = self.native(self.cargo, "test", "--no-run", "--locked", "--offline", "--workspace",
                         "--message-format=json-render-diagnostics", check=False)
        self.assertNotEqual(build.returncode, 0)
        self.assertEqual(self.canonical.read_bytes(), self.binary)
        self.capture.write_text(build.stdout)
        with self.assertRaises(GUIDE.Refusal):
            GUIDE.freeze(self.root, self.directory, self.captures)
        self.assertFalse((self.directory / "manifest.json").exists())



class GuideObservationReports(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory(prefix="guide-observation-control-")
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        self.base = self.root / "target/nextest/ci"
        self.metrics = self.base / "build-metrics"
        self.metrics.mkdir(parents=True)
        self.first = "rendered_default_help_routes_share_one_canonical_first_run"
        self.second = "public_docs_only_pass_flags_the_command_help_lists"
        self.package = "help_harness_stays_out_of_the_package_and_runs_every_case_standalone"
        self.identity = {"repository": "fixture/ripr", "run_id": "100", "run_attempt": "1",
                         "job": "shards", "event_sha": "a" * 40}
        environment = {"GITHUB_ACTIONS": "true", "GITHUB_WORKSPACE": str(self.root),
                       "GITHUB_REPOSITORY": "fixture/ripr", "GITHUB_RUN_ID": "100",
                       "GITHUB_RUN_ATTEMPT": "1", "GITHUB_JOB": "shards", "GITHUB_SHA": "a" * 40}
        patch = mock.patch.dict(os.environ, environment)
        patch.start()
        self.addCleanup(patch.stop)
        self.context = ("repository=fixture/ripr\ncheckout_sha=" + "a" * 40 +
                        "\nrun_id=100\nrun_attempt=1\nprofile=ci\nshard=1/2\n")
        (self.base / "run-context.txt").write_text(self.context + "nextest_exit=0\n")
        names = (self.first, self.second, self.package)
        (self.base / "list-1.txt").write_text(
            "".join("xtask::ripr_public_guide_contract " + name + "\n" for name in names))
        self.xml = ('<testsuites tests="3"><testsuite tests="3">' +
                    "".join('<testcase classname="xtask::ripr_public_guide_contract" name="' +
                            name + '"/>' for name in names) + "</testsuite></testsuites>")
        (self.base / "junit.xml").write_text(self.xml)
        self.receipt(101, self.first, "prepared_help")
        self.receipt(102, self.second, "prepared_unavailable")
        self.receipt(102, self.second, "normal_cargo")
        self.receipt(103, self.package, "normal_cargo")
        self.original = {path: path.read_bytes() for path in self.base.rglob("*") if path.is_file()}

    def receipt(self, pid, name, route):
        value = {"schema": "ripr-guide-help-observation/v1",
                 "consumer": "ripr_public_guide_contract::ripr_help",
                 "identity": dict(self.identity), "run_context": self.context,
                 "route": route, "elapsed_seconds": 0.125, "test": name,
                 "cargo_records": {"fresh": 3, "rebuilt": 1} if route == "normal_cargo" else None,
                 "scope": "one process selection; elapsed includes waiting; records are not runner-minutes"}
        path = self.metrics / f"guide-help-{pid}-{route}.json"
        path.write_text(json.dumps(value))
        return path

    def reset(self):
        for path in self.base.rglob("*"):
            if path.is_file():
                path.unlink()
        for path, data in self.original.items():
            path.write_bytes(data)

    def changed_receipt(self, change):
        path = self.metrics / "guide-help-101-prepared_help.json"
        value = json.loads(path.read_text())
        change(value)
        path.write_text(json.dumps(value))

    def reported(self):
        output = io.StringIO()
        with contextlib.redirect_stdout(output):
            GUIDE.report(self.root)
        text = output.getvalue()
        self.assertEqual(len(text.splitlines()), 1)
        self.assertLessEqual(len(text), 16404)
        self.assertTrue(text.startswith("guide_help_report="))
        return json.loads(text.removeprefix("guide_help_report="))

    def test_report_joins_selected_consumers_and_keeps_package_cost_separate(self):
        report = self.reported()
        self.assertEqual(report["status"], "reported")
        self.assertEqual(report["selected_consumers"], 2)
        self.assertEqual(len(report["consumers"]), 6)
        rows = {row["test"]: row for row in report["consumers"]}
        self.assertEqual((rows[self.first]["route"], rows[self.first]["test_result"]),
                         ("prepared_help", "passed"))
        self.assertEqual(rows[self.second]["route"], "cargo_fallback")
        self.assertEqual(len(rows[self.second]["records"]), 2)
        self.assertEqual(sum(row["route"] == "not_selected" for row in report["consumers"]), 4)
        self.assertEqual((report["package_control"]["test"], report["package_control"]["route"]),
                         (self.package, "normal_cargo"))
        (self.base / "junit.xml").write_text(
            self.xml.replace('name="' + self.first + '"/>',
                             'name="' + self.first + '"><failure/></testcase>'))
        changed = {row["test"]: row for row in self.reported()["consumers"]}
        self.assertEqual(changed[self.first]["test_result"], "failed")

    def test_report_refuses_incomplete_foreign_and_duplicate_evidence(self):
        path = self.metrics / "guide-help-101-prepared_help.json"
        controls = (
            ("missing-context", lambda: (self.base / "run-context.txt").unlink()),
            ("missing-selection", lambda: (self.base / "list-1.txt").unlink()),
            ("truncated-junit", lambda: (self.base / "junit.xml").write_text("<testsuites>")),
            ("truncated-receipt", lambda: path.write_text('{"route":')),
            ("legacy-unbound", lambda: self.changed_receipt(lambda value: value.pop("schema"))),
            ("wrong-checkout", lambda: self.changed_receipt(
                lambda value: value.update(run_context=self.context.replace("a" * 40, "b" * 40)))),
            ("wrong-event", lambda: self.changed_receipt(
                lambda value: value["identity"].update(event_sha="b" * 40))),
            ("wrong-attempt", lambda: self.changed_receipt(
                lambda value: value["identity"].update(run_attempt="2"))),
            ("duplicate-consumer", lambda: self.receipt(104, self.first, "prepared_help")),
            ("duplicate-field", lambda: path.write_text(
                path.read_text().replace('"route": "prepared_help"',
                                         '"route": "normal_cargo", "route": "prepared_help"'))),
            ("duplicate-native-case", lambda: (self.base / "junit.xml").write_text(
                self.xml.replace("</testsuite>", '<testcase classname="xtask::ripr_public_guide_contract" '
                                 'name="' + self.first + '"/></testsuite>'))),
            ("nonfinite-duration", lambda: self.changed_receipt(
                lambda value: value.update(elapsed_seconds=float("nan")))),
            ("oversized-receipt", lambda: path.write_bytes(b" " * 32769)),
        )
        for name, change in controls:
            with self.subTest(control=name):
                self.reset()
                change()
                self.assertEqual(self.reported()["status"], "unavailable")

    def test_report_never_runs_a_producer_and_discloses_absence_and_history_context(self):
        for path in self.metrics.glob("guide-help-*.json"):
            path.unlink()
        with mock.patch.object(GUIDE, "command", side_effect=AssertionError("no Git or Cargo")), \
                mock.patch.object(GUIDE.subprocess, "run", side_effect=AssertionError("no child")):
            missing = self.reported()
        self.assertEqual(missing["status"], "reported")
        self.assertEqual(sum(row["route"] == "not_recorded" for row in missing["consumers"]), 2)
        self.reset()
        self.context = self.context.replace("a" * 40, "b" * 40)
        (self.base / "run-context.txt").write_text(self.context + "nextest_exit=0\n")
        for path in self.metrics.glob("guide-help-*.json"):
            path.unlink()
        self.receipt(101, self.first, "normal_cargo")
        self.receipt(102, self.second, "prepared_unavailable")
        self.receipt(102, self.second, "normal_cargo")
        self.receipt(103, self.package, "normal_cargo")
        history = self.reported()
        self.assertEqual(history["status"], "reported")
        self.assertEqual(history["identity"]["event_sha"], "a" * 40)
        self.assertEqual(history["native_context"]["checkout_sha"], "b" * 40)
        (self.metrics / "guide-help-101-normal_cargo.json").unlink()
        self.receipt(101, self.first, "prepared_help")
        self.assertEqual(self.reported()["status"], "unavailable")



if __name__ == "__main__":
    unittest.main()
