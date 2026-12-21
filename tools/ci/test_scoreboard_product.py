"""Native Git/Cargo controls for the explicitly named workspace-product fixtures."""
import contextlib
import copy
import hashlib
import importlib.util
import io
import json
import os
import stat
from pathlib import Path
import subprocess
import sys
import tempfile
import tomllib
import unittest
from unittest import mock

SPEC = importlib.util.spec_from_file_location("scoreboard_product",
                                             Path(__file__).with_name("scoreboard-product.py"))
LEASE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(LEASE)
CUSTODY = LEASE.CUSTODY


class ScoreboardProduct(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.temporary = tempfile.TemporaryDirectory(prefix="scoreboard-product-control-")
        cls.addClassCleanup(cls.temporary.cleanup)
        cls.root = Path(cls.temporary.name) / "workspace"
        cls.root.mkdir()
        runner = Path(cls.temporary.name) / "runner"
        runner.mkdir()
        cargo_home = Path(cls.temporary.name) / "cargo-home"
        cargo_home.mkdir()
        cls.cargo = os.environ.get("SCOREBOARD_TEST_CARGO", "cargo")
        version = subprocess.run(["rustc", "--version"], check=True, capture_output=True,
                                 text=True, timeout=10).stdout.split()[1]
        features = ('[features]\ndefault = ["lang-python", "lang-rust", "lang-typescript"]\n'
                    'lang-python = []\nlang-rust = []\nlang-typescript = []\n')
        source = 'fn main() { println!("current native scoreboard product"); }\n'
        # Let Cargo resolve the repository's named xtask feature edges. The small
        # fixture has no external dependencies, so omit dependency feature edges.
        ci = Path(__file__).resolve().parent
        manifest = ci.parents[1] / "xtask/Cargo.toml"
        feature_graph = tomllib.loads(manifest.read_text())["features"]
        xtask_features = "\n".join(
            f"{name} = {json.dumps([edge for edge in edges if edge in feature_graph])}"
            for name, edges in feature_graph.items())
        files = {
            ".gitignore": "target/\n",
            "rust-toolchain.toml": f'[toolchain]\nchannel = "{version}"\n',
            "Cargo.toml": ('[workspace]\nmembers = ["crates/ripr", "xtask"]\nresolver = "2"\n'
                           '[workspace.package]\nversion = "0.0.1"\n'
                           '[profile.dev]\ndebug = 0\n[profile.test]\ndebug = 0\n'),
            "crates/ripr/Cargo.toml": ('[package]\nname = "ripr"\nversion.workspace = true\n'
                                      'edition = "2024"\n' + features),
            "crates/ripr/src/main.rs": source,
            "crates/ripr/tests/normal_binary.rs":
                '#[test] fn normal_binary() { assert!(!env!("CARGO_BIN_EXE_ripr").is_empty()); }\n',
            "xtask/Cargo.toml": ('[package]\nname = "xtask"\nversion = "0.1.0"\nedition = "2024"\n'
                                 f'[features]\n{xtask_features}\n'),
            "xtask/src/main.rs": ('fn main() {}\n#[cfg(test)] mod reports { mod dx_scoreboard { mod tests {\n'
                '#[test] fn a_non_draft_checkout_config_still_produces_a_draft_warm_check_sample() {}\n'
                'mod consumer_checkout { #[test]\n'
                'fn measured_consumers_use_the_private_pin_and_preserve_the_cached_source() {}\n'
                '} } }\n'
                'mod release { mod tests { #[test]\n'
                'fn packaged_pilot_step_passes_when_the_packet_bound_really_fires_and_fails_on_a_seam_limit() {}\n'
                '} } }\n'),
            ".config/nextest.toml": "[profile.ci]\n",
            ".github/workflows/rust-gates.yml": "name: fixture gates\n",
            ".github/workflows/rust-test-shards.yml": "name: fixture shards\n",
        }
        for name, text in files.items():
            path = cls.root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text)
        environment = {
            "GITHUB_ACTIONS": "true", "GITHUB_WORKSPACE": str(cls.root),
            "GITHUB_REPOSITORY": "fixture/ripr", "GITHUB_RUN_ID": "100",
            "GITHUB_RUN_ATTEMPT": "1", "GITHUB_JOB": "shards", "RUNNER_NAME": "fixture-runner",
            "RUNNER_TEMP": str(runner), "CARGO_HOME": str(cargo_home),
            "CARGO_TARGET_DIR": str(cls.root / "target"), "CARGO_PROFILE_DEV_DEBUG": "0",
            "CARGO_PROFILE_TEST_DEBUG": "0", "CARGO_INCREMENTAL": "0", "RUSTUP_AUTO_INSTALL": "0",
            "RIPR_SCOREBOARD_PREPARED_PRODUCT": "1", "RIPR_FIXTURE_BINARY_ISOLATE": "",
            "NEXTEST_BINARY_ID": LEASE.BINARY, "NEXTEST_TEST_NAME": LEASE.CASES["private-pin"],
            "NEXTEST_RUN_ID": "11111111-1111-4111-8111-111111111111", "NEXTEST_ATTEMPT": "1",
        }
        cls.environment = mock.patch.dict(os.environ, environment)
        cls.environment.start()
        cls.addClassCleanup(cls.environment.stop)
        for key in CUSTODY.INDIRECT_COMPILER + CUSTODY.FLAGS + (
                "CARGO_BUILD_TARGET", "CARGO_BUILD_BUILD_DIR"):
            os.environ.pop(key, None)
        for key in list(os.environ):
            if ((key.startswith("CARGO_PROFILE_") and key not in
                 ("CARGO_PROFILE_DEV_DEBUG", "CARGO_PROFILE_TEST_DEBUG"))
                    or (key.startswith("CARGO_TARGET_") and
                        key.endswith(("_RUSTFLAGS", "_LINKER", "_RUNNER")))):
                del os.environ[key]
        # Cargo and the custody helper also invoke Git in this fixture.
        for key in list(os.environ):
            if key.startswith("GIT_"):
                del os.environ[key]
        os.environ.update(GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1")
        cls.native("git", "init", "-q")
        cls.native(cls.cargo, "generate-lockfile", "--offline")
        cls.native("git", "add", ".")
        cls.native("git", "-c", "user.name=Scoreboard fixture",
                   "-c", "user.email=fixture@example.invalid", "commit", "-qm", "owned fixture")
        os.environ["GITHUB_SHA"] = cls.native("git", "rev-parse", "HEAD").stdout.strip()
        cls.directory = CUSTODY.owned_directory()
        CUSTODY.prepare(cls.root, cls.directory)
        cls.captures = []
        for phase, extra in (("without-xtask", ["--exclude", "xtask"]), ("workspace", [])):
            result = cls.native(cls.cargo, "test", "--no-run", "--locked",
                                "--workspace", *extra, "--message-format=json-render-diagnostics")
            path = cls.root / f"target/nextest/ci/build-metrics/{phase}.artifacts.jsonl"
            path.parent.mkdir(parents=True, exist_ok=True)
            subprocess.run([sys.executable, "-IB", str(ci / "dependency-seed.py"), "capture",
                            "--capture-output", str(path)], input=result.stdout, text=True,
                           cwd=cls.root, check=True, stdout=subprocess.DEVNULL, timeout=60)
            cls.captures.append(path)
            command = LEASE.PRODUCER[len(cls.captures) - 1]
            path.with_name(phase + ".txt").write_text("native_exit=0\ncommand=" + command + " \n")
        with contextlib.redirect_stdout(io.StringIO()):
            CUSTODY.freeze(cls.root, cls.directory, [str(path) for path in cls.captures])
            LEASE.freeze(cls.root)
        cls.lease_path = LEASE.directory() / "lease.json"
        cls.lease = cls.lease_path.read_bytes()
        value = json.loads(cls.lease)
        cls.harness = Path(value["harness"]["path"])
        listed = cls.native(str(cls.harness), "--list", "--format=terse").stdout.splitlines()
        if sorted(listed) != sorted(case + ": test" for case in LEASE.CASES.values()):
            raise AssertionError("native fixture inventory differs from the selected consumers")
        cls.private = Path(value["binding"]["executable"])
        cls.source = cls.root / "crates/ripr/src/main.rs"
        cls.canonical = cls.root / "target/debug/ripr"
        cls.saved = {path: path.read_bytes() for path in [
            cls.source, cls.harness, cls.private, cls.canonical, cls.lease_path,
            cls.directory / "manifest.json", cls.directory / "state.json", *cls.captures]}
        cls.saved_modes = {path: stat.S_IMODE(path.stat().st_mode) for path in cls.saved}
        cls.context = cls.root / "target/nextest/ci/run-context.txt"
        cls.selection = cls.context.with_name("list-1.txt")
        cls.context_text = (
            f"repository=fixture/ripr\ncheckout_sha={os.environ['GITHUB_SHA']}\n"
            "run_id=100\nrun_attempt=1\nprofile=ci\nshard=1/2\n"
            "command=cargo nextest run --workspace --profile ci --partition hash:1/2\n"
            + LEASE.INPUT_HEADER + "\n" + "\n".join(
                hashlib.sha1(f"blob {len(data)}\0".encode() + data,
                             usedforsecurity=False).hexdigest()
                for data in ((cls.root / name).read_bytes() for name in LEASE.INPUTS)) + "\n")

    @classmethod
    def native(cls, *args, check=True):
        return subprocess.run(args, cwd=cls.root, check=check, text=True,
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=60)

    def setUp(self):
        for path, data in self.saved.items():
            if path.exists():
                path.chmod(self.saved_modes[path] | stat.S_IWUSR)
            path.write_bytes(data)
            path.chmod(self.saved_modes[path])
        for consumer in LEASE.CASES:
            path = self.root / f"target/nextest/ci/build-metrics/scoreboard-product-{consumer}.json"
            path.unlink(missing_ok=True)
            path.with_name(path.name + ".new").unlink(missing_ok=True)
        self.context.write_text(self.context_text)
        self.selection.write_text("".join(LEASE.BINARY + " " + case + "\n"
                                          for case in LEASE.CASES.values()))

    def selected(self, consumer="private-pin"):
        with mock.patch.dict(os.environ, {"NEXTEST_TEST_NAME": LEASE.CASES[consumer]}):
            return LEASE.verify(self.root, consumer, str(self.harness))

    def refused(self):
        with self.assertRaises((ValueError, OSError, KeyError, TypeError)):
            self.selected()

    def test_native_product_runs_without_another_cargo_request(self):
        calls = []
        original = subprocess.run

        def observed(args, **kwargs):
            calls.append(tuple(args))
            return original(args, **kwargs)

        with mock.patch.object(subprocess, "run", side_effect=observed):
            for consumer in LEASE.CASES:
                path = self.selected(consumer)
                self.assertEqual(path, self.private)
                self.assertEqual(self.native(str(path), "check").stdout,
                                 "current native scoreboard product\n")
        self.assertTrue(calls)
        self.assertFalse(any(Path(call[0]).name.startswith("cargo") for call in calls))

    def test_custody_record_is_one_bounded_read(self):
        with tempfile.TemporaryDirectory() as raw:
            directory = Path(raw)
            record = directory / "record.json"
            record.write_text('{"a": 1}\n')
            self.assertEqual(LEASE.read_record(record), {"a": 1})
            # Exercise the descriptor check on a harmless regular file.
            with mock.patch.object(os, "open", wraps=os.open) as opened, \
                    mock.patch.object(os, "fstat", return_value=mock.Mock(st_mode=stat.S_IFIFO)):
                with self.assertRaisesRegex(ValueError, "missing regular custody record"):
                    LEASE.read_record(record)
                self.assertTrue(opened.call_args.args[1] & os.O_NONBLOCK)
            record.write_bytes(b"{" + b" " * LEASE.RECORD_LIMIT + b"}")
            with self.assertRaises(ValueError):
                LEASE.read_record(record)
            record.write_text('{"a": 1, "a": 2}\n')
            with self.assertRaises(ValueError):
                LEASE.read_record(record)
            alias = directory / "alias.json"
            record.write_text('{"a": 1}\n')
            alias.symlink_to(record)
            with self.assertRaises(ValueError):
                LEASE.read_record(alias)
            with self.assertRaises(ValueError):
                LEASE.read_record(directory / "absent.json")

    def test_absence_has_no_reuse_credit(self):
        self.lease_path.unlink()
        self.assertIsNone(self.selected())
        self.lease_path.symlink_to(self.lease_path.with_name("absent-target"))
        try:
            self.refused()
        finally:
            self.lease_path.unlink()

    def test_canonical_replacement_cannot_change_the_private_product(self):
        self.canonical.write_text("stale shared target")
        self.assertEqual(self.native(str(self.selected()), "check").stdout,
                         "current native scoreboard product\n")

    def test_source_change_with_preserved_mtime_is_refused(self):
        before = self.source.stat()
        self.source.write_text(self.source.read_text() + "// changed classification\n")
        os.utime(self.source, ns=(before.st_atime_ns, before.st_mtime_ns))
        self.refused()

    def test_untracked_input_and_private_byte_changes_are_refused(self):
        unknown = self.root / "untracked.rs"
        unknown.write_text("untracked")
        try:
            self.refused()
        finally:
            unknown.unlink()
        self.private.chmod(0o700)
        self.private.write_text("wrong product")
        self.refused()

    def test_running_harness_must_be_the_completed_native_artifact(self):
        with self.assertRaises(ValueError):
            LEASE.verify(self.root, "private-pin", str(self.canonical))
        self.harness.write_bytes(self.saved[self.harness] + b"changed")
        self.refused()

    def test_lease_authority_is_exact_and_invalid_is_not_absence(self):
        for key, replacement in (("schema", "guide-help"), ("consumers", {}),
                                 ("producer", ["cargo build -p ripr"]), ("binding", {})):
            value = json.loads(self.lease)
            value[key] = replacement
            self.lease_path.write_text(json.dumps(value))
            self.refused()
        self.lease_path.write_text("[]")
        self.refused()
        self.lease_path.write_text("{")
        self.refused()
        self.lease_path.write_text(self.lease.decode().replace(
            '"schema":', '"schema":"foreign","schema":', 1))
        self.refused()

    def test_foreign_run_attempt_runner_and_source_are_refused(self):
        for values in ({"GITHUB_RUN_ID": "101"}, {"GITHUB_RUN_ATTEMPT": "2"},
                       {"RUNNER_NAME": "foreign"}, {"GITHUB_SHA": "a" * 40},
                       {"GITHUB_REPOSITORY": "foreign/repository"}):
            with mock.patch.dict(os.environ, values):
                self.refused()

    def test_only_the_named_native_consumers_can_select_the_product(self):
        for consumer in ("guide-help", "release-pilot", "", "private-pin-extra"):
            with self.assertRaises(ValueError):
                LEASE.verify(self.root, consumer, str(self.harness))
        for values in ({"NEXTEST_BINARY_ID": "ripr::cli_smoke"}, {"NEXTEST_TEST_NAME": "neighbor"},
                       {"NEXTEST_RUN_ID": "not-a-run"}, {"NEXTEST_ATTEMPT": "0"}):
            with mock.patch.dict(os.environ, values):
                with self.assertRaises(ValueError):
                    LEASE.verify(self.root, "private-pin", str(self.harness))

    def test_unsupported_routes_retain_cargo_instead_of_a_lease(self):
        for values in ({"RIPR_SCOREBOARD_PREPARED_PRODUCT": ""}, {"GITHUB_ACTIONS": ""},
                       {"RIPR_FIXTURE_BINARY_ISOLATE": "1"}, {"CARGO_TARGET_DIR": "relative"},
                       {"CARGO_TARGET_DIR": str(self.root / "elsewhere")},
                       {"CARGO_BUILD_TARGET": "foreign"}, {"CARGO_BUILD_BUILD_DIR": "private"},
                       {"CARGO_PROFILE_DEV_DEBUG": "1"}, {"CARGO_PROFILE_RELEASE_LTO": "true"},
                       {"RUSTFLAGS": "-C opt-level=2"}, {"RUSTC_WRAPPER": "custom"}):
            with mock.patch.dict(os.environ, values):
                self.assertIsNone(self.selected())

    def test_incomplete_or_changed_captures_never_authorize_a_product(self):
        data = self.captures[1].read_text()
        rows = [json.loads(line) for line in data.splitlines()]
        for changed in (rows[:-1], rows + [rows[-1]],
                        [*rows[:-1], {"reason": "build-finished", "success": False}]):
            self.captures[1].write_text("".join(json.dumps(row) + "\n" for row in changed))
            with self.assertRaises(ValueError):
                LEASE.freeze(self.root)
            self.assertFalse(self.lease_path.exists())
        self.lease_path.write_bytes(self.lease)
        self.captures[1].write_text(data + "\n")
        self.refused()
        self.captures[1].write_text(data)
        phase = self.captures[1].with_name("workspace.txt")
        original = phase.read_text()
        try:
            for changed in (original.replace("native_exit=0", "native_exit=1"),
                            original + "native_exit=1\n",
                            original.replace("cargo test", "cargo build")):
                phase.write_text(changed)
                self.refused()
        finally:
            phase.write_text(original)

    def test_wrong_harness_features_profile_and_package_are_refused(self):
        original = [json.loads(line) for line in self.saved[self.captures[1]].decode().splitlines()]
        native = next(row for row in original if row.get("executable") == str(self.harness))
        for key, value in (("features", native["features"] + ["perl-identity"]),
                           ("features", [f for f in native["features"] if f != "resident-session"]),
                           ("features", ["automation"]), ("package_id", "foreign"),
                           ("profile", {**CUSTODY.PROFILE, "test": True, "debuginfo": False}),
                           ("profile", {**CUSTODY.PROFILE, "test": True, "opt_level": "3"})):
            rows = copy.deepcopy(original)
            row = next(row for row in rows if row.get("executable") == str(self.harness))
            row[key] = value
            self.captures[1].write_text("".join(json.dumps(row) + "\n" for row in rows))
            with self.assertRaises(ValueError):
                LEASE.freeze(self.root)
            self.assertFalse(self.lease_path.exists())

    def test_harness_path_must_match_native_target_unit_and_filenames(self):
        root = self.root
        debug = root / "target/debug"
        name = self.harness.name
        unit = name.removeprefix("xtask-")
        other = "1" * 16 if unit != "1" * 16 else "2" * 16
        original = self.saved[self.captures[1]]

        def refuse(path, filenames):
            rows = [json.loads(line) for line in original.splitlines()]
            row = next(row for row in rows if row.get("executable") == str(self.harness))
            row.update(executable=str(path), filenames=list(map(str, filenames)))
            self.captures[1].write_text("".join(json.dumps(r) + "\n" for r in rows))
            with self.assertRaisesRegex(ValueError, "foreign scoreboard harness path"):
                LEASE.harness_artifact(root)

        refuse(self.harness, [self.harness.with_name("adjacent")])
        for path in (debug / "build/foreign" / unit / "out" / name,
                     debug / "build/xtask" / other / "out" / name,
                     debug / "out" / name,
                     root / "target/foreign/debug/deps" / name,
                     debug / "deps/xtask-adjacent"):
            with self.subTest(path=path):
                path.parent.mkdir(parents=True, exist_ok=True)
                os.link(self.harness, path)
                try:
                    refuse(path, [path])
                finally:
                    path.unlink()

        # An otherwise valid unit below a symlinked directory is foreign.
        with tempfile.TemporaryDirectory() as outside:
            external = Path(outside)
            alien = external / ("xtask-" + other)
            alien.write_bytes(self.saved[self.harness])
            alien.chmod(0o700)
            unit_dir = debug / "build/xtask" / other
            unit_dir.mkdir(parents=True, exist_ok=True)
            alias = unit_dir / "out"
            if alias.is_dir():
                alias.rmdir()  # Empty directory from the mismatched-unit control.
            alias.symlink_to(external, target_is_directory=True)
            try:
                refuse(alias / alien.name, [alias / alien.name])
            finally:
                alias.unlink()

    def test_native_context_and_selection_cannot_be_missing_or_substituted(self):
        for changed in (self.context_text[:-1], self.context_text.replace("run_id=100", "run_id=101"),
                        self.context_text + "profile=ci\n", self.context_text + "nextest_exit=0\n",
                        self.context_text.replace("profile=ci", "profile=default"),
                        self.context_text.replace("checkout_sha=", "missing_checkout_sha="),
                        self.context_text.replace("Cargo.lock,", "Cargo.other,")):
            self.context.write_text(changed)
            self.refused()
        self.context.unlink()
        self.refused()
        self.context.write_text(self.context_text)
        self.selection.unlink()
        self.refused()
        row = LEASE.BINARY + " " + LEASE.CASES["private-pin"] + "\n"
        for selected in ("", row + row, row[:-1], LEASE.BINARY + " neighboring_case\n"):
            self.selection.write_text(selected)
            self.refused()

    def test_independent_consumers_recheck_current_source(self):
        command = [sys.executable, "-I", str(Path(__file__).with_name("scoreboard-product.py")),
                   "verify", "--root", str(self.root), "--consumer", "private-pin",
                   "--test-executable", str(self.harness)]
        self.assertEqual(self.native(*command).stdout.strip(), str(self.private))
        self.source.write_text(self.source.read_text() + "// changed after first consumer\n")
        failed = self.native(*command, check=False)
        self.assertNotEqual(failed.returncode, 0)
        self.assertEqual(failed.stdout, "")
        self.assertIn("changed checkout source contents", failed.stderr)

    def test_route_report_names_observed_use_without_inventing_missing_consumers(self):
        self.selected()
        output = io.StringIO()
        with contextlib.redirect_stdout(output):
            LEASE.report(self.root)
        record = json.loads(output.getvalue())
        self.assertEqual(record["records"][0]["route"], "native_workspace_product")
        self.assertEqual(record["records"][1]["route"], "unavailable")
        self.assertEqual([row["consumer"] for row in record["records"]], list(LEASE.CASES))
        self.assertEqual(record["records"][2]["route"], "unavailable")
        self.lease_path.write_text("{}")
        output = io.StringIO()
        with contextlib.redirect_stdout(output):
            LEASE.report(self.root)
        self.assertTrue(all(row["route"] == "unavailable"
                            for row in json.loads(output.getvalue())["records"]))


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--cargo":
        os.environ["SCOREBOARD_TEST_CARGO"] = sys.argv[2]
        sys.argv = [sys.argv[0]]
    suite = unittest.defaultTestLoader.loadTestsFromTestCase(ScoreboardProduct)
    result = unittest.TextTestRunner(stream=sys.stdout, verbosity=1).run(suite)
    raise SystemExit(0 if result.wasSuccessful() else 1)
