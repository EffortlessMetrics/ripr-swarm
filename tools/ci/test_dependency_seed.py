"""Dependency transport controls, including a required native Cargo discriminator."""

import copy
import contextlib
import gzip
import hashlib
import importlib.util
import io
import json
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess
import sys
import tarfile
import tempfile
import time
import tomllib
import unittest
from unittest import mock
import zipfile


ROOT = Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location("dependency_seed", Path(__file__).with_name("dependency-seed.py"))
SEED = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(SEED)
SPEC_NATIVE = importlib.util.spec_from_file_location("native_fixtures", Path(__file__).with_name("test_main_qualification.py"))
NATIVE_FIXTURES = importlib.util.module_from_spec(SPEC_NATIVE)
SPEC_NATIVE.loader.exec_module(NATIVE_FIXTURES)
KEY = "1" * 64
PRODUCER = {"repository": "EffortlessMetrics/ripr-swarm", "run_id": 42, "run_attempt": 1, "sha": "a" * 40}
PACKAGE = SEED.SOURCE + "#dependency@1.0.0"


class SourceFixture(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory(prefix="dependency-seed-control-")
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        self.target = self.root / "target"
        self.home = self.root / "cargo-home"
        self.home.mkdir()
        self.registry = self.home / "registry" / "src" / "index" / "dependency-1.0.0"
        self.registry.mkdir(parents=True)
        (self.registry / "Cargo.toml").write_text("[package]\nname='dependency'\nversion='1.0.0'\n")
        (self.registry / "lib.rs").write_text("pub fn value() -> u8 { 7 }\n")
        self.library = {"name": "dependency", "kind": ["lib"], "src_path": str(self.registry / "lib.rs")}
        self.local_id = "path+file:///workspace#product@1.0.0"
        self.metadata = {"target_directory": str(self.target), "workspace_members": [self.local_id], "packages": [
            {"id": PACKAGE, "name": "dependency", "version": "1.0.0", "source": SEED.SOURCE,
             "manifest_path": str(self.registry / "Cargo.toml"), "targets": [self.library]},
            {"id": self.local_id, "name": "product", "version": "1.0.0", "source": None,
             "manifest_path": str(self.root / "Cargo.toml"),
             "targets": [{"name": "product", "kind": ["bin"], "src_path": str(self.root / "main.rs")}]},
        ]}
        self.hash = "1234567890abcdef"
        self.files = {
            f"debug/build/dependency/{self.hash}/out/libdependency-{self.hash}.rlib": b"registry-library",
            f"debug/build/dependency/{self.hash}/out/libdependency-{self.hash}.rmeta": b"registry-metadata",
            f"debug/build/dependency/{self.hash}/out/dependency-{self.hash}.d": b"registry-dep-info",
            f"debug/build/dependency/{self.hash}/fingerprint/lib-dependency": b"fingerprint",
            f"debug/build/dependency/{self.hash}/fingerprint/dep-lib-dependency": b"dep-info",
        }
        for name, data in self.files.items():
            path = self.target / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)
            os.utime(path, ns=(1700000000123456789, 1700000000123456789))
        (self.target / "debug" / "product").write_bytes(b"must-not-cache-workspace-executable")
        workspace_unit = self.target / "debug" / "build" / "product" / "deadbeefdeadbeef" / "fingerprint"
        workspace_unit.mkdir(parents=True)
        (workspace_unit / "bin-product").write_bytes(b"workspace")
        # Cargo 1.100 records workspace executables inside their unit's out directory.
        self.executables = workspace_unit.parent / "out"
        self.executables.mkdir()
        (self.target / "credentials").write_bytes(b"must-not-cache-unrelated-state")
        self.messages = [{"reason": "compiler-artifact", "package_id": PACKAGE,
                          "manifest_path": str(self.registry / "Cargo.toml"), "target": self.library,
                          "profile": {"test": False}, "filenames": [str(self.target / next(iter(self.files)))],
                          "executable": None, "fresh": False},
                         {"reason": "build-finished", "success": True}]

    def selection(self, metadata=None, messages=None):
        return SEED.select_members(self.target, metadata or self.metadata, messages or self.messages, self.home)

    def payload(self, producer=None):
        destination = self.root / "payload"
        manifest = SEED.snapshot(self.target, self.selection(), KEY, producer or PRODUCER, destination)
        return destination, manifest


class SourceControls(SourceFixture):
    def test_capture_drains_bounded_chunks_and_retains_only_complete_output(self):
        raw = b'native diagnostic\n' * 10000 + b'{"reason":"build-finished","success":true}\n'
        class Source(io.BytesIO):
            def read(self, size):
                if not 0 < size <= 65536:
                    raise AssertionError(f"unbounded capture read: {size}")
                return super().read(size)
        source, mirror = Source(raw), io.BytesIO()
        path = self.root / "capture.jsonl"
        self.assertEqual(SEED.capture_cargo_messages(path, source, mirror), 0)
        self.assertEqual(source.tell(), len(raw))
        self.assertEqual(path.read_bytes(), raw)
        self.assertEqual(mirror.getvalue(), raw)
        self.assertEqual(SEED.cargo_messages([path]), [{"reason": "build-finished", "success": True}])

    def test_capture_storage_failure_drains_through_write_flush_close_and_limit(self):
        raw = b'x' * (3 * 65536) + b'{"reason":"build-finished","success":true}\n'
        for failure in ("open", "write", "short-write", "flush", "close", "limit"):
            with self.subTest(failure=failure):
                class Sink:
                    def __init__(self):
                        self.data = bytearray()
                        self.closed = False
                    def write(self, chunk):
                        if failure == "write":
                            raise OSError("ENOSPC after successful open")
                        if failure == "short-write":
                            self.data.extend(chunk[:3])
                            return 3
                        self.data.extend(chunk)
                        return len(chunk)
                    def flush(self):
                        if failure == "flush":
                            raise OSError("flush failed")
                    def close(self):
                        self.closed = True
                        if failure == "close":
                            raise OSError("close failed")
                sink, path = Sink(), mock.Mock()
                path.open.side_effect = OSError("open denied") if failure == "open" else None
                path.open.return_value = sink
                source, mirror = io.BytesIO(raw), io.BytesIO()
                limit = 65536 if failure == "limit" else SEED.CARGO_MESSAGES_LIMIT
                with mock.patch.object(SEED, "CARGO_MESSAGES_LIMIT", limit), contextlib.redirect_stderr(io.StringIO()):
                    self.assertEqual(SEED.capture_cargo_messages(path, source, mirror), 1)
                self.assertEqual(source.tell(), len(raw), "optional capture failure must not close the native pipe early")
                self.assertEqual(mirror.getvalue(), raw)
                self.assertLessEqual(len(sink.data), limit)
                self.assertEqual(sink.closed, failure != "open")

    def test_unavailable_capture_cannot_be_credited_from_stale_successful_bytes(self):
        path = self.root / "stale.jsonl"
        raw = b'{"reason":"build-finished","success":true}\n'
        path.write_bytes(raw)
        source, mirror = io.BytesIO(raw), io.BytesIO()
        with mock.patch.object(Path, "open", side_effect=PermissionError("cannot open or delete stale capture")), \
             contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(SEED.capture_cargo_messages(path, source, mirror), 1)
        self.assertEqual(path.read_bytes(), raw, "unavailability cannot depend on deleting old bytes")
        self.assertEqual(source.tell(), len(raw))
        self.assertEqual(mirror.getvalue(), raw)
        # The workflow publishes paths only after both native and capture success.
        # Withheld outputs cannot fall back to these otherwise valid fixed paths.
        with self.assertRaisesRegex(ValueError, "missing_completed_native_capture"):
            SEED.build_observations([Path(""), Path("")])

    def test_registry_selection_excludes_workspace_and_unrelated_target_state(self):
        selected = self.selection()
        self.assertEqual(set(selected), set(self.files))
        self.assertEqual(set(selected.values()), {PACKAGE})
        self.assertTrue((self.target / "debug" / "product").exists())

    def test_wrong_source_target_namespace_and_link_refuse(self):
        for mutate in (
            lambda value: value.update(target_directory=str(self.root / "elsewhere")),
            lambda value: value["packages"][0].update(manifest_path=str(self.root / "outside" / "registry" / "src" / "Cargo.toml")),
            lambda value: value["packages"][1]["targets"][0].update(name="dependency"),
        ):
            metadata = copy.deepcopy(self.metadata)
            mutate(metadata)
            with self.assertRaises(ValueError):
                self.selection(metadata=metadata)
        for mutate in (
            lambda row: row.update(manifest_path=str(self.root / "other.toml")),
            lambda row: row["target"].update(src_path="/unreviewed/lib.rs"),
            lambda row: row.update(filenames=[str(self.target / "debug" / "product")]),
        ):
            rows = copy.deepcopy(self.messages)
            mutate(rows[0])
            with self.assertRaises(ValueError):
                self.selection(messages=rows)
        linked = self.target / f"debug/build/dependency/{self.hash}/out/libdependency-{self.hash}.rmeta"
        linked.unlink()
        linked.symlink_to(self.target / "credentials")
        with self.assertRaisesRegex(ValueError, "linked"):
            self.selection()


    def test_legacy_or_mismatched_unit_layout_refuses(self):
        # The selector reads only Cargo 1.100 unit directories. A pre-1.100
        # deps/ output, a unit under another package or a library hash naming
        # another unit cannot be credited to this registry package.
        other = "fedcba0987654321"
        (self.target / f"debug/build/dependency/{other}/out").mkdir(parents=True)
        (self.target / f"debug/build/elsewhere/{self.hash}/out").mkdir(parents=True)
        for filename, reason in (
            (f"debug/deps/libdependency-{self.hash}.rlib", "unsupported_unit_output"),
            (f"debug/build/elsewhere/{self.hash}/out/libdependency-{self.hash}.rlib", "outside_build_units"),
            (f"debug/build/dependency/{other}/out/libdependency-{self.hash}.rlib", "library_hash_outside_unit"),
        ):
            rows = copy.deepcopy(self.messages)
            rows[0].update(filenames=[str(self.target / filename)])
            with self.assertRaisesRegex(ValueError, reason):
                self.selection(messages=rows)

    def test_build_script_compilation_and_output_have_explicit_external_owners(self):
        build = {"name": "build-script-build", "kind": ["custom-build"], "src_path": str(self.registry / "build.rs")}
        self.metadata["packages"][0]["targets"].append(build)
        expected = set(self.files)
        for value, contents in (("a" * 16, {"out/build_script_build": b"compiler-owned-build-script"}),
                                ("b" * 16, {"run/stdout": b"cargo:rerun-if-changed=build.rs", "out/generated.rs": b"generated"})):
            unit = f"dependency/{value}"
            for name, data in {**{f"debug/build/{unit}/{key}": data for key, data in contents.items()},
                               f"debug/build/{unit}/fingerprint/build-script": b"fingerprint"}.items():
                path = self.target / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(data)
                expected.add(name)
        self.messages.extend([
            {"reason": "compiler-artifact", "package_id": PACKAGE, "manifest_path": str(self.registry / "Cargo.toml"),
             "target": build, "profile": {"test": False},
             "filenames": [str(self.target / "debug/build/dependency" / ("a" * 16) / "out/build_script_build")], "executable": None},
            {"reason": "build-script-executed", "package_id": PACKAGE,
             "out_dir": str(self.target / "debug/build/dependency" / ("b" * 16) / "out")},
        ])
        selected = self.selection()
        self.assertEqual(set(selected), expected)
        self.assertEqual(set(selected.values()), {PACKAGE})

    def test_both_native_build_messages_require_successful_completion(self):
        path = self.root / "messages.jsonl"
        for rows in ([], [{"reason": "build-finished", "success": False}],
                     [{"reason": "build-finished", "success": True}] * 2):
            path.write_text("\n".join(json.dumps(row) for row in rows))
            with self.assertRaises(ValueError):
                SEED.cargo_messages([path])
        path.write_text("\n".join(json.dumps(row) for row in self.messages))
        self.assertEqual(SEED.cargo_messages([path]), self.messages)

    def test_cli_cold_fallback_is_reported_without_build_or_target_mutation(self):
        receipt = self.root / "cold.json"
        env = {**os.environ, "RUNNER_TEMP": str(self.root), "RUNNER_OS": "unsupported-control"}
        result = subprocess.run(["python3", str(ROOT / "tools/ci/dependency-seed.py"), "restore",
                                 "--root", str(self.root), "--receipt", str(receipt)],
                                env=env, capture_output=True, check=False, timeout=10)
        self.assertEqual(result.returncode, 0, result.stderr)
        actual = json.loads(receipt.read_text())
        self.assertEqual((actual["status"], actual["reason"]), ("miss", "unsupported_runner_domain"))
        self.assertEqual((self.target / "credentials").read_bytes(), b"must-not-cache-unrelated-state")
        self.assertEqual(SEED.clean_environment({"GH_TOKEN": "not-for-cargo", "RUSTFLAGS": "kept"}), {"RUSTFLAGS": "kept"})


    def test_report_reads_native_phase_records_without_commands_and_discloses_failure(self):
        paths = [self.root / "first.jsonl", self.root / "second.jsonl"]
        first = [{"reason": "compiler-artifact", "package_id": PACKAGE, "fresh": False},
                 {"reason": "compiler-artifact", "package_id": self.local_id, "fresh": False},
                 {"reason": "build-finished", "success": True}]
        second = copy.deepcopy(first)
        second[0]["fresh"] = True
        for path, rows in zip(paths, (first, second)):
            path.write_text("\n".join(json.dumps(row) for row in rows) + "\n")
        with mock.patch.object(SEED, "command", side_effect=AssertionError("report cannot run Cargo")):
            phases = SEED.build_observations(paths)
        self.assertEqual(phases[0]["compiler_artifact_records"]["registry"], {"fresh": 0, "rebuilt": 1})
        self.assertEqual(phases[1]["compiler_artifact_records"]["registry"], {"fresh": 1, "rebuilt": 0})
        self.assertEqual(phases[1]["compiler_artifact_records"]["workspace"], {"fresh": 0, "rebuilt": 1})
        receipt = self.root / "report.json"
        argv = [sys.executable, "-I", str(Path(SEED.__file__)), "report", "--receipt", str(receipt),
                "--messages", *(str(path) for path in paths)]
        env = {**SEED.clean_environment(), "PATH": str(self.root / "no-executables")}
        result = subprocess.run(argv, env=env, capture_output=True, check=False, timeout=5)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(json.loads(receipt.read_bytes())["status"], "reported")
        self.assertEqual(len(SEED.build_observations([*paths, paths[1]])), 3)
        for count in (paths[:1], [*paths, *paths]):
            with self.assertRaisesRegex(ValueError, "missing_build_observations"):
                SEED.build_observations(count)
        with self.assertRaisesRegex(ValueError, "missing_completed_native_capture"):
            SEED.build_observations([Path(""), *paths])
        second[-1]["success"] = False
        paths[1].write_text("\n".join(json.dumps(row) for row in second) + "\n")
        result = subprocess.run(argv, env=env, capture_output=True, check=False, timeout=5)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(json.loads(receipt.read_bytes())["status"], "unavailable")
        self.assertEqual(json.loads(receipt.read_bytes())["reason"], "incomplete_native_build")

    def executable_captures(self):
        paths = [self.root / "without-xtask.jsonl", self.root / "workspace.jsonl"]
        records = []
        for name, data, is_test in [("product-tests", b"1234567", True),
                                    ("product-helper", b"12345678901", False),
                                    ("xtask-tests", b"1234567890123", True)]:
            path = self.executables / name
            path.write_bytes(data)
            path.chmod(0o755)
            records.append({"reason": "compiler-artifact", "package_id": self.local_id,
                            "target": {"name": name, "kind": ["test" if is_test else "bin"]},
                            "profile": {"test": is_test, "debuginfo": 0},
                            "filenames": [str(path)], "executable": str(path), "fresh": False})
        phases = [[copy.deepcopy(self.messages[0]), *records[:2]],
                  [copy.deepcopy(self.messages[0]), *copy.deepcopy(records)]]
        for row in phases[1][:-1]:
            row["fresh"] = True
        for path, rows in zip(paths, phases):
            rows.append({"reason": "build-finished", "success": True})
            path.write_text("\n".join(json.dumps(row) for row in rows) + "\n")
        return paths, phases, records

    def test_report_retains_exact_executable_sizes_without_running_or_reading_binaries(self):
        paths, _phases, records = self.executable_captures()
        # A large unrelated target member must not become a reported executable.
        (self.executables / "unreported").write_bytes(b"x" * 1000)
        before = {path: path.read_bytes() for path in self.target.rglob("*") if path.is_file()}
        receipt = self.root / "report.json"
        argv = [sys.executable, "-I", str(Path(SEED.__file__)), "report", "--root", str(self.root),
                "--receipt", str(receipt), "--messages", *(str(path) for path in paths)]
        result = subprocess.run(argv, env={**SEED.clean_environment(), "PATH": str(self.root / "absent")},
                                capture_output=True, check=False, timeout=5)
        self.assertEqual(result.returncode, 0, result.stderr)
        report = json.loads(receipt.read_bytes())
        self.assertEqual(report["status"], "reported")
        footprint = report.get("executable_footprint", {})
        self.assertEqual(footprint.get("status"), "measured", report)
        self.assertEqual((footprint["executable_paths"], footprint["logical_bytes"]), (3, 31))
        self.assertEqual(footprint["scope"], "cargo_compiler_artifact_executable_fields")
        self.assertEqual(footprint["nextest_coverage"], "not_assessed")
        self.assertEqual([row["bytes"] for row in footprint["executables"]], [13, 11, 7])
        self.assertEqual([row["executable_records"] for row in footprint["captures"]], [2, 3])
        self.assertEqual([row["sha256"] for row in footprint["captures"]],
                         [hashlib.sha256(path.read_bytes()).hexdigest() for path in paths])
        self.assertEqual(report["phases"][1]["compiler_artifact_records"]["workspace"],
                         {"fresh": 2, "rebuilt": 1})
        self.assertEqual(before, {path: path.read_bytes() for path in before})
        open_path = Path.open
        def captures_only(path, *args, **kwargs):
            self.assertIn(path, paths, "the census must not read executable contents")
            return open_path(path, *args, **kwargs)
        with mock.patch.object(SEED, "command", side_effect=AssertionError("no commands")), \
             mock.patch.object(Path, "open", new=captures_only):
            self.assertEqual(SEED.executable_footprint(self.root, paths), footprint)
        Path(records[0]["executable"]).unlink()
        result = subprocess.run(argv, env={**SEED.clean_environment(), "PATH": str(self.root / "absent")},
                                capture_output=True, check=False, timeout=5)
        self.assertEqual(result.returncode, 0, result.stderr)
        incomplete = json.loads(receipt.read_bytes())
        self.assertEqual(incomplete["status"], "reported")
        self.assertEqual(incomplete["phases"], report["phases"])
        self.assertEqual(incomplete["executable_footprint"]["status"], "unavailable")
        self.assertNotIn("logical_bytes", incomplete["executable_footprint"])

    def test_executable_census_reports_unknown_instead_of_a_partial_or_zero_total(self):
        paths, phases, records = self.executable_captures()
        original = [path.read_bytes() for path in paths]
        external = self.root / "outside-target"
        external.write_bytes(b"outside")
        external.chmod(0o755)
        mutations = {
            "missing-executable-field": lambda rows: rows[1].pop("executable"),
            "missing-profile": lambda rows: rows[1].pop("profile"),
            "wrong-package-type": lambda rows: rows[1].update(package_id=False),
            "wrong-freshness-type": lambda rows: rows[1].update(fresh="true"),
            "unknown-record": lambda rows: rows.insert(-1, {"reason": "future-output"}),
            "unlisted-executable": lambda rows: rows[1].update(filenames=[]),
            "external-executable": lambda rows: rows[1].update(executable=str(external), filenames=[str(external)]),
            "relative-executable": lambda rows: rows[1].update(executable="target/debug/build/product/deadbeefdeadbeef/out/product-tests"),
            "wrong-path-type": lambda rows: rows[1].update(executable=True),
            "changed-identity": lambda rows: rows[1]["profile"].update(debuginfo=2),
            "failed-build": lambda rows: rows[-1].update(success=False),
            "missing-finish": lambda rows: rows.pop(),
            "duplicate-finish": lambda rows: rows.append(copy.deepcopy(rows[-1])),
            "artifact-after-finish": lambda rows: rows.append(copy.deepcopy(rows[1])),
            "empty-inventory": lambda rows: rows.__setitem__(slice(None), [{"reason": "build-finished", "success": True}]),
        }
        for name, mutate in mutations.items():
            with self.subTest(name=name):
                changed = copy.deepcopy(phases[1])
                mutate(changed)
                paths[1].write_text("\n".join(json.dumps(row) for row in changed) + "\n")
                observed = SEED.executable_footprint(self.root, paths)
                self.assertEqual(observed["status"], "unavailable", observed)
                self.assertNotIn("logical_bytes", observed)
                self.assertNotIn("executables", observed)
                paths[1].write_bytes(original[1])
        for raw in [b'{"reason":', b' {"reason":"compiler-artifact"}\n', b'not Cargo JSON\n']:
            with self.subTest(raw=raw):
                paths[1].write_bytes(raw + original[1])
                self.assertEqual(SEED.executable_footprint(self.root, paths)["status"], "unavailable")
                paths[1].write_bytes(original[1])
        for name in ["missing", "symlink", "directory", "empty", "nonexecutable"]:
            with self.subTest(name=name):
                executable = Path(records[0]["executable"])
                executable.unlink()
                if name == "symlink":
                    executable.symlink_to(Path(records[1]["executable"]))
                elif name == "directory":
                    executable.mkdir()
                elif name != "missing":
                    executable.write_bytes(b"" if name == "empty" else b"1234567")
                    executable.chmod(0o644 if name == "nonexecutable" else 0o755)
                observed = SEED.executable_footprint(self.root, paths)
                self.assertEqual(observed["status"], "unavailable", observed)
                self.assertNotIn("logical_bytes", observed)
                if executable.is_dir():
                    executable.rmdir()
                elif executable.exists() or executable.is_symlink():
                    executable.unlink()
                executable.write_bytes(b"1234567")
                executable.chmod(0o755)
        self.assertEqual(SEED.executable_footprint(self.root, [paths[0], paths[0]])["status"], "unavailable")
        with mock.patch.object(SEED, "MEMBER_LIMIT", 2):
            self.assertEqual(SEED.executable_footprint(self.root, paths)["status"], "unavailable")
        for path, rows in zip(paths, copy.deepcopy(phases)):
            for row in rows:
                if row.get("reason") == "compiler-artifact":
                    row["executable"] = None
            path.write_text("\n".join(json.dumps(row) for row in rows) + "\n")
        observed = SEED.executable_footprint(self.root, paths)
        self.assertEqual((observed["status"], observed["reason"]), ("unavailable", "no_recorded_executables"))
        self.assertNotIn("logical_bytes", observed)

    def test_executable_census_counts_distinct_paths_even_when_contents_and_inodes_match(self):
        paths, phases, records = self.executable_captures()
        alias = self.executables / "helper-alias"
        alias.hardlink_to(Path(records[1]["executable"]))
        record = copy.deepcopy(records[1])
        record.update(executable=str(alias), filenames=[str(alias)])
        phases[1].insert(-1, record)
        paths[1].write_text("\n".join(json.dumps(row) for row in phases[1]) + "\n")
        observed = SEED.executable_footprint(self.root, paths)
        self.assertEqual((observed["status"], observed["executable_paths"], observed["logical_bytes"]),
                         ("measured", 4, 42))
        self.assertEqual(observed["byte_semantics"], "logical_size_once_per_unique_path")

    def test_report_preserves_counters_when_a_symlink_cycle_prevents_census(self):
        paths, _phases, records = self.executable_captures()
        expected = SEED.build_observations(paths)
        executable = Path(records[0]["executable"])
        executable.unlink()
        executable.symlink_to(executable.name)
        receipt = self.root / "loop-report.json"
        argv = [sys.executable, "-I", str(Path(SEED.__file__)), "report", "--root", str(self.root),
                "--receipt", str(receipt), "--messages", *(str(path) for path in paths)]
        result = subprocess.run(argv, env={**SEED.clean_environment(), "PATH": str(self.root / "absent")},
                                capture_output=True, check=False, timeout=5)
        self.assertEqual(result.returncode, 0, result.stderr)
        report = json.loads(receipt.read_bytes())
        self.assertEqual((report["status"], report["phases"]), ("reported", expected))
        self.assertEqual(report["executable_footprint"]["status"], "unavailable")
        self.assertNotIn("logical_bytes", report["executable_footprint"])


class CompatibilityControls(unittest.TestCase):
    def test_gate_consumer_is_bound_to_the_same_generation_as_the_producer(self):
        self.assertIn(".github/workflows/rust-gates.yml", SEED.GENERATION_FILES)

    def test_key_tracks_build_domain_but_not_changed_workspace_source(self):
        with tempfile.TemporaryDirectory(prefix="dependency-key-") as temporary:
            root = Path(temporary)
            home = root / "cargo-home"
            home.mkdir()
            inputs = ["Cargo.toml", "Cargo.lock", ".cargo/config.toml"]
            for name in [*inputs, *SEED.GENERATION_FILES, "src/lib.rs"]:
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text("# " + name + "\n")
            env = {"RUNNER_OS": "Linux", "ImageOS": "ubuntu24", "ImageVersion": "fixture",
                   "CARGO_HOME": str(home), "CARGO_BUILD_JOBS": "3", "CARGO_PROFILE_DEV_DEBUG": "0"}
            rustc = b"rustc 1.100.0 (fixture)\nhost: x86_64-unknown-linux-gnu\nrelease: 1.100.0\n"
            outputs = {("rustc", "-vV"): rustc, ("cargo", "-vV"): b"cargo 1.100.0 (fixture)\n"}
            def probe(argv, _cwd, **_kwargs):
                return ("\0".join(inputs) + "\0").encode() if argv[0] == "git" else outputs[tuple(argv)]
            with mock.patch.object(SEED, "command", side_effect=probe):
                key = SEED.compatibility(root, env)
                (root / "src/lib.rs").write_text("changed workspace product source")
                self.assertEqual(SEED.compatibility(root, env), key)
                self.assertEqual(SEED.compatibility(root, {**env, "GITHUB_SHA": "different"}), key)
                for name in [*inputs, *SEED.GENERATION_FILES]:
                    path = root / name
                    original = path.read_bytes()
                    path.write_bytes(original + b"\n# changed\n")
                    self.assertNotEqual(SEED.compatibility(root, env), key, name)
                    path.write_bytes(original)
                for name, value in {"ImageVersion": "other", "RUSTFLAGS": "-Copt-level=1",
                                    "CARGO_BUILD_JOBS": "4", "CARGO_PROFILE_TEST_OPT_LEVEL": "1",
                                    "RUSTUP_HOME": "/other", "CC_x86_64_unknown_linux_gnu": "different"}.items():
                    self.assertNotEqual(SEED.compatibility(root, {**env, name: value}), key, name)
                (home / "config.toml").write_text("[build]\nincremental=false\n")
                self.assertNotEqual(SEED.compatibility(root, env), key)
                (home / "config.toml").unlink()
                outputs[("rustc", "-vV")] = rustc.replace(b"fixture", b"different-commit")
                self.assertNotEqual(SEED.compatibility(root, env), key)
                outputs[("rustc", "-vV")] = rustc
                for changed in ({"RUNNER_OS": "Windows"}, {"CARGO_BUILD_TARGET": "other"},
                                {"CARGO_TARGET_DIR": "/other"}, {"CARGO_BUILD_BUILD_DIR": "/other"}):
                    with self.assertRaises(ValueError):
                        SEED.compatibility(root, {**env, **changed})
                for name in SEED.INDIRECT_TOOLS:
                    with self.assertRaisesRegex(ValueError, "compiler_indirection"):
                        SEED.compatibility(root, {**env, name: "/same-path-changed-wrapper"})
                for config in (root / ".cargo/config.toml", home / "config.toml"):
                    original = config.read_bytes() if config.exists() else None
                    for changed in ("[build]\nrustc-wrapper='wrapper'\n", "[env]\nRUSTC='compiler'\n"):
                        config.write_text(changed)
                        with self.assertRaisesRegex(ValueError, "compiler_indirection"):
                            SEED.compatibility(root, env)
                    if original is None:
                        config.unlink()
                    else:
                        config.write_bytes(original)
                outputs[("cargo", "-vV")] = b"cargo 1.95.0 (different-layout)\n"
                with self.assertRaisesRegex(ValueError, "compiler_layout"):
                    SEED.compatibility(root, env)


class WorkflowControls(unittest.TestCase):
    @staticmethod
    def job(workflow, name):
        prefix = f"\n  {name}:\n"
        if workflow.count(prefix) != 1:
            raise ValueError("missing_or_duplicate_workflow_job")
        return re.split(r"\n  [^ ]", workflow.split(prefix, 1)[1], maxsplit=1)[0]

    @staticmethod
    def step(workflow, name):
        prefix = f"      - name: {name}\n"
        if workflow.count(prefix) != 1:
            raise ValueError("missing_or_duplicate_workflow_step")
        return workflow.split(prefix, 1)[1].split("\n      - ", 1)[0]

    @staticmethod
    def script(step):
        lines = step.split("        run: |\n", 1)[1].splitlines()
        return "\n".join(line[10:] for line in lines if line.startswith("          ")) + "\n"

    def test_workflow_keeps_authority_order_budgets_and_receipt_root(self):
        workflow = (ROOT / ".github/workflows/rust-test-shards.yml").read_text()
        self.check_workflow(workflow)

    def check_workflow(self, workflow):
        shard = self.job(workflow, "rust-test-shard")
        names = ["Restore landed dependency seed", "Build the test binaries one memory-heavy crate at a time",
                 "Freeze registry dependency seed", "Retain dependency seed observations",
                 "Required Rust tests (concurrent native partitions)",
                 "Upload dependency seed candidate"]
        offsets = [shard.index(f"      - name: {name}\n") for name in names]
        self.assertEqual(offsets, sorted(offsets))
        advisory_names = [names[0], names[2], names[3], names[5]]
        for name in advisory_names:
            advisory = self.step(shard, name)
            self.assertEqual(re.findall(r"(?m)^\s*continue-on-error:.*$", advisory),
                             ["        continue-on-error: true"])
        for source in (workflow, shard):
            self.assertEqual(len(re.findall(r"(?m)^\s*continue-on-error:", source)),
                             len(advisory_names))
        self.assertNotIn("continue-on-error:", self.job(workflow, "rust-test-shards-verify"))
        restore, freeze, upload = (self.step(shard, name) for name in (names[0], names[2], names[5]))
        for step in (restore, freeze, upload):
            self.assertIn("        continue-on-error: true\n", step)
        self.assertIn("        timeout-minutes: 2\n", restore)
        self.assertIn("        timeout-minutes: 2\n", freeze)
        self.assertIn("        timeout-minutes: 1\n", upload)
        self.assertIn("if: github.event_name == 'merge_group' && github.run_attempt == 1", freeze)
        self.assertIn("if: success() && github.event_name == 'merge_group' && github.run_attempt == 1", upload)
        self.assertIn("steps.dependency-snapshot.outputs.directory != ''", upload)
        self.assertIn("          retention-days: 1\n", upload)
        self.assertIn("          compression-level: 0\n", upload)
        self.assertNotIn("\n    strategy:", shard)
        self.assertIn("save-if: ${{ github.ref == 'refs/heads/main' }}", workflow)
        self.assertNotIn("checks: write", workflow)
        self.assertIn("      checks: read\n", workflow)
        caller = re.split(r"\n  [^ ]", (ROOT / ".github/workflows/routed-rust.yml").read_text().split("  rust-github-tests:\n", 1)[1], maxsplit=1)[0]
        self.assertIn("      checks: read\n", caller)
        retain = self.step(shard, "Retain dependency seed observations")
        build = self.step(shard, names[1])
        self.assertIn("        id: dependency-build\n", build)
        self.assertIn('if [ "$native_exit:${outcomes[1]}" = 0:0 ]; then', build)
        for step in (freeze, retain):
            self.assertIn("CAPTURE_WITHOUT_XTASK: ${{ steps.dependency-build.outputs.capture_without_xtask }}", step)
            self.assertIn("CAPTURE_WORKSPACE: ${{ steps.dependency-build.outputs.capture_workspace }}", step)
            self.assertIn('"$CAPTURE_WITHOUT_XTASK" "$CAPTURE_WORKSPACE"', step)
            self.assertNotIn("--messages target/nextest/", step)
        # The first phase compiles most registry units, so a report without it
        # would show a cold build as fully reused.
        self.assertIn("CAPTURE_LIBRARY_TESTS: ${{ steps.dependency-build.outputs.capture_library_tests }}", retain)
        self.assertIn('--messages "$CAPTURE_LIBRARY_TESTS" "$CAPTURE_WITHOUT_XTASK"', retain)
        self.assertIn('--messages "$CAPTURE_WITHOUT_XTASK" "$CAPTURE_WORKSPACE"', freeze)
        self.assertIn("target/nextest/ci/build-metrics/", retain)
        runner = (ROOT / "tools/ci/run-packed-partitions.sh").read_text()
        self.assertIn('cp -R -- target/nextest/ci/build-metrics "$stage/nextest/ci/"', runner)
        for partition in (1, 2):
            upload = self.step(shard, f"Upload partition {partition} results")
            self.assertIn("path: ${{ steps.packed-partitions.outputs.path }}/shard-" + str(partition) + "/", upload)
            self.assertIn("if-no-files-found: error", upload)
        self.assertNotIn("            ${{ runner.temp }}", workflow)

    def test_optional_steps_cannot_move_to_verifier_or_observe_after_tests(self):
        workflow = (ROOT / ".github/workflows/rust-test-shards.yml").read_text()
        shard = self.job(workflow, "rust-test-shard")
        names = ["Restore landed dependency seed", "Freeze registry dependency seed",
                 "Retain dependency seed observations", "Upload dependency seed candidate"]
        for name in names:
            block = f"      - name: {name}\n" + self.step(shard, name)
            self.assertEqual(workflow.count(block), 1)
            moved = workflow.replace(block, "", 1) + "\n" + block
            with self.assertRaises((ValueError, AssertionError)):
                self.check_workflow(moved)
        block = f"      - name: {names[2]}\n" + self.step(shard, names[2])
        removed = workflow.replace(block, "", 1)
        upload = f"      - name: {names[3]}\n"
        moved = removed.replace(upload, block + "\n" + upload, 1)
        with self.assertRaises(AssertionError):
            self.check_workflow(moved)

    def test_literal_build_keeps_native_exit_and_separates_cargo_json(self):
        workflow = (ROOT / ".github/workflows/rust-test-shards.yml").read_text()
        script = self.script(self.step(workflow, "Build the test binaries one memory-heavy crate at a time"))
        script = script.replace("${{ matrix.shard }}", "1").replace("time_tool=/usr/bin/time", "time_tool=/missing-timer")
        commands = [line for line in script.splitlines() if line.startswith("build_phase ")]
        expected = ["test --no-run --locked --workspace --exclude xtask --lib --message-format=json-render-diagnostics",
                    "test --no-run --locked --workspace --exclude xtask --message-format=json-render-diagnostics",
                    "-I tools/ci/packed-nextest.py produce"]
        self.assertEqual(commands, ["build_phase library-tests cargo " + expected[0],
                                    "build_phase without-xtask cargo " + expected[1],
                                    "build_phase workspace python3 " + expected[2]])
        with tempfile.TemporaryDirectory(prefix="dependency-shell-") as temporary:
            root = Path(temporary)
            binary = root / "bin"
            binary.mkdir()
            for name, body in {
                "cargo": '#!/usr/bin/python3\nimport os,sys\nwith open(os.environ["TRACE"], "a") as trace: trace.write(" ".join(sys.argv[1:]) + "\\n")\ntry:\n os.write(1, b\'{"reason":"build-finished","success":true}\\n\' + b"native trailing output\\n" * 5000)\nexcept OSError:\n sys.exit(74)\nsys.exit(int(os.environ["LIBRARY_EXIT" if "--lib" in sys.argv else "FIRST_EXIT" if "--exclude" in sys.argv else "SECOND_EXIT"]))\n',
                "git": '#!/bin/bash\nprintf "%s\\n" aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\n',
                "sleep": '#!/bin/bash\nexit 1\n',
            }.items():
                path = binary / name
                path.write_text(body)
                path.chmod(0o700)
            py = binary / "python3"
            py.write_text('#!/bin/bash\nif [[ "$2" == tools/ci/packed-nextest.py ]]; then exec "$(dirname "$0")/cargo" "$@"; fi\nexec "$REAL_PYTHON" "$@"\n')
            py.chmod(0o700)
            for library, first, second, unavailable in (
                    (0, 0, 0, ""), (0, 37, 0, ""), (0, 0, 37, ""), (37, 0, 0, ""),
                    (0, 0, 0, "open"), (0, 37, 0, "open"),
                    (0, 0, 0, "write"), (0, 37, 0, "write")):
                case = root / f"{library}-{first}-{second}-{unavailable}"
                case.mkdir()
                metrics = case / "target/nextest/ci/build-metrics"
                helpers = case / "tools/ci"
                helpers.mkdir(parents=True)
                for name in ("dependency-seed.py", "main-qualification.py"):
                    shutil.copyfile(ROOT / "tools/ci" / name, helpers / name)
                if unavailable == "open":
                    (metrics / "without-xtask.artifacts.jsonl").mkdir(parents=True)
                elif unavailable == "write":
                    metrics.mkdir(parents=True)
                    (metrics / "without-xtask.artifacts.jsonl").symlink_to("/dev/full")
                env = {**SEED.clean_environment(), "PATH": str(binary) + os.pathsep + os.environ["PATH"],
                       "TRACE": str(case / "trace"), "LIBRARY_EXIT": str(library),
                       "FIRST_EXIT": str(first), "SECOND_EXIT": str(second),
                       "REAL_PYTHON": sys.executable,
                       "GITHUB_REPOSITORY": "fixture/repo", "GITHUB_RUN_ID": "1", "GITHUB_RUN_ATTEMPT": "1",
                       "GITHUB_OUTPUT": str(case / "step-outputs")}
                for name in ("BASH_ENV", "ENV", "SHELLOPTS", "BASHOPTS"):
                    env.pop(name, None)
                result = subprocess.run(["bash", "-e", "-c", script], cwd=case, env=env,
                                        capture_output=True, check=False, timeout=5)
                self.assertEqual(result.returncode, library or first or second, result.stderr.decode(errors="replace"))
                self.assertEqual((case / "trace").read_text().splitlines(),
                                 expected[:1] if library else expected[:2] if first else expected)
                self.assertIn(f"native_exit={library}", (metrics / "library-tests.txt").read_text())
                outputs = (case / "step-outputs").read_text() if (case / "step-outputs").exists() else ""
                self.assertEqual("capture_library_tests=" in outputs, library == 0)
                if library:
                    self.assertFalse((metrics / "without-xtask.txt").exists())
                    continue
                self.assertIn(f"native_exit={first}", (metrics / "without-xtask.txt").read_text())
                self.assertEqual("capture_without_xtask=" in outputs, first == 0 and not unavailable)
                self.assertEqual("capture_workspace=" in outputs, first == second == 0)
                self.assertIn(b"native trailing output", result.stdout, "the consumer must drain after an observation write error")
                if unavailable:
                    self.assertIn(b"::warning::Cargo artifact messages unavailable", result.stderr)
                else:
                    self.assertEqual(SEED.cargo_messages([metrics / "without-xtask.artifacts.jsonl"]),
                                     [{"reason": "build-finished", "success": True}])
                    self.assertIn(b"build-finished", result.stdout)



class GateWorkflowControls(unittest.TestCase):
    step = staticmethod(WorkflowControls.step)
    script = staticmethod(WorkflowControls.script)

    def test_observed_gate_commands_expand_the_actual_cargo_aliases(self):
        aliases = tomllib.loads((ROOT / ".cargo/config.toml").read_text())["alias"]
        self.assertEqual(aliases["policy"], "run --locked -p repo-policy --")
        self.assertEqual(aliases["xtask"], "run -p xtask --")

    def test_gate_reader_precedes_actual_compatible_builds_and_has_only_read_authority(self):
        workflow = (ROOT / ".github/workflows/rust-gates.yml").read_text()
        caller = re.split(r"\n  [^ ]", (ROOT / ".github/workflows/routed-rust.yml").read_text().split("  rust-github:\n", 1)[1], maxsplit=1)[0]
        self.assertIn('      cargo-build-jobs: "3"\n', caller)
        self.assertIn("      CARGO_BUILD_JOBS: ${{ inputs.cargo-build-jobs }}\n", workflow)
        for source in (caller, workflow.split("  rust-gates:\n", 1)[1]):
            for permission in ("contents", "actions", "checks"):
                self.assertIn(f"      {permission}: read\n", source)
            self.assertNotRegex(source, r"(?m)^\s+(?:contents|actions|checks): write$")
        names = ["Restore hosted Rust cache", "Restore gate dependency seed", "Agent skill contracts",
                 "Repository policy preflight", "Retain gate dependency seed observations"]
        offsets = [workflow.index(f"      - name: {name}\n") for name in names]
        self.assertEqual(offsets, sorted(offsets))
        restore = self.step(workflow, names[1])
        self.assertIn("        if: ${{ !inputs.use-scratch }}\n", restore)
        self.assertIn("        timeout-minutes: 2\n", restore)
        self.assertIn("          GH_TOKEN: ${{ github.token }}\n", restore)
        self.assertNotIn("CARGO_BUILD_JOBS", restore, "the reader must use the actual job build domain")
        for name in names[2:4]:
            build = self.step(workflow, name)
            self.assertNotIn("        if:", build)
            self.assertNotIn("continue-on-error", build)
            self.assertNotIn("CARGO_BUILD_JOBS", build)
            self.assertNotIn("GH_TOKEN", build)
        retain = self.step(workflow, names[4])
        self.assertIn("        if: ${{ !cancelled() && !inputs.use-scratch }}\n", retain)
        self.assertIn("        timeout-minutes: 1\n", retain)
        self.assertIn("target/ripr/reports/dependency-seed/", retain)
        self.assertNotIn("upload-artifact", retain, "reuse existing failure/manual artifacts")
        self.assertIn("CAPTURE_POLICY: ${{ steps.agent_skills.outputs.capture }}", retain)
        self.assertIn("CAPTURE_XTASK: ${{ steps.precommit.outputs.capture }}", retain)
        self.assertIn('--messages "$CAPTURE_POLICY" "$CAPTURE_XTASK"', retain)

    def test_each_literal_gate_build_preserves_native_exit_when_observation_output_fails(self):
        workflow = (ROOT / ".github/workflows/rust-gates.yml").read_text()
        for name, phase, command in (
            ("Agent skill contracts", "agent-skills", "run --locked -p repo-policy --message-format=json-render-diagnostics -- preflight"),
            ("Repository policy preflight", "ci-policy", "run -p xtask --message-format=json-render-diagnostics -- ci-policy-native gate"),
        ):
            script = self.script(self.step(workflow, name))
            for native_exit in (0, 23, 101, 143):
                for unavailable in ("", "open", "write"):
                    with self.subTest(phase=phase, native_exit=native_exit, unavailable=unavailable), tempfile.TemporaryDirectory(prefix="gate-seed-exit-") as temporary:
                        root = Path(temporary)
                        binary = root / "bin"
                        binary.mkdir()
                        helpers = root / "tools/ci"
                        helpers.mkdir(parents=True)
                        for helper in ("dependency-seed.py", "main-qualification.py"):
                            shutil.copyfile(ROOT / "tools/ci" / helper, helpers / helper)
                        cargo = binary / "cargo"
                        cargo.write_text('#!/bin/bash\nprintf "%s\\n" "$*" >> "$TRACE"\nprintf \'{"reason":"build-finished","success":true}\\n\'\nprintf "native output\\n"\nprintf "native diagnostic\\n" >&2\nexit "$NATIVE_EXIT"\n')
                        cargo.chmod(0o755)
                        messages = root / f"ripr-gate-{phase}.artifacts.jsonl"
                        if unavailable == "open":
                            messages.mkdir()
                        elif unavailable == "write":
                            messages.symlink_to("/dev/full")
                        env = {**SEED.clean_environment(), "PATH": str(binary) + os.pathsep + os.environ["PATH"],
                               "TRACE": str(root / "trace"), "NATIVE_EXIT": str(native_exit), "RUNNER_TEMP": str(root),
                               "GITHUB_OUTPUT": str(root / "step-outputs")}
                        for variable in ("BASH_ENV", "ENV", "SHELLOPTS", "BASHOPTS"):
                            env.pop(variable, None)
                        result = subprocess.run(["bash", "-eo", "pipefail", "-c", script], cwd=root, env=env,
                                                capture_output=True, check=False, timeout=5)
                        self.assertEqual(result.returncode, native_exit, result.stderr.decode(errors="replace"))
                        self.assertEqual((root / "trace").read_text(), command + "\n")
                        self.assertIn(b"native output\n", result.stdout)
                        self.assertIn(b"native diagnostic\n", result.stderr)
                        outputs = (root / "step-outputs").read_text() if (root / "step-outputs").exists() else ""
                        self.assertEqual("capture=" in outputs, native_exit == 0 and not unavailable)
                        if unavailable == "open":
                            self.assertTrue(messages.is_dir())
                        elif unavailable == "write":
                            self.assertTrue(messages.is_symlink())
                            self.assertIn(b"::warning::Cargo artifact messages unavailable", result.stderr)
                        else:
                            self.assertIn(b'"reason":"build-finished"', messages.read_bytes())

    def test_literal_gate_report_discloses_missing_and_failed_phase_without_running_cargo(self):
        workflow = (ROOT / ".github/workflows/rust-gates.yml").read_text()
        script = self.script(self.step(workflow, "Retain gate dependency seed observations"))
        for outcome in ("success", "failure", "missing", "stale"):
            with self.subTest(outcome=outcome), tempfile.TemporaryDirectory(prefix="gate-seed-report-") as temporary:
                root = Path(temporary)
                binary = root / "bin"
                binary.mkdir()
                cargo = binary / "cargo"
                cargo.write_text('#!/bin/bash\nprintf "unexpected Cargo execution\\n" >> "$TRACE"\nexit 97\n')
                cargo.chmod(0o755)
                helpers = root / "tools/ci"
                helpers.mkdir(parents=True)
                for name in ("dependency-seed.py", "main-qualification.py"):
                    (helpers / name).write_bytes((ROOT / "tools/ci" / name).read_bytes())
                read_receipt = root / "ripr-gate-deps-read.json"
                read_receipt.write_text('{"status":"miss","reason":"no_qualified_seed"}\n')
                for phase in ("agent-skills", "ci-policy"):
                    if outcome == "missing" and phase == "ci-policy":
                        continue
                    rows = [{"reason": "compiler-artifact", "package_id": PACKAGE, "fresh": phase == "ci-policy"},
                            {"reason": "build-finished", "success": outcome != "failure" or phase != "ci-policy"}]
                    (root / f"ripr-gate-{phase}.artifacts.jsonl").write_text("\n".join(json.dumps(row) for row in rows) + "\n")
                result = subprocess.run(["bash", "-eo", "pipefail", "-c", script], cwd=root,
                                        env={**SEED.clean_environment(), "RUNNER_TEMP": str(root),
                                             "PATH": str(binary) + os.pathsep + os.environ["PATH"],
                                             "CAPTURE_POLICY": str(root / "ripr-gate-agent-skills.artifacts.jsonl") if outcome != "stale" else "",
                                             "CAPTURE_XTASK": str(root / "ripr-gate-ci-policy.artifacts.jsonl") if outcome != "stale" else "",
                                             "TRACE": str(root / "trace")},
                                        capture_output=True, check=False, timeout=5)
                self.assertEqual(result.returncode, 0, result.stderr.decode(errors="replace"))
                self.assertFalse((root / "trace").exists(), "observation must execute no Cargo command")
                retained = root / "target/ripr/reports/dependency-seed"
                self.assertEqual((retained / read_receipt.name).read_bytes(), read_receipt.read_bytes())
                report = json.loads((retained / "ripr-gate-deps-cargo.json").read_bytes())
                self.assertEqual(report["status"], "reported" if outcome == "success" else "unavailable")
                if outcome == "success":
                    self.assertEqual([row["phase"] for row in report["phases"]], ["ripr-gate-agent-skills.artifacts.jsonl", "ripr-gate-ci-policy.artifacts.jsonl"])
                    self.assertEqual(report["phases"][0]["compiler_artifact_records"]["registry"], {"fresh": 0, "rebuilt": 1})
                    self.assertEqual(report["phases"][1]["compiler_artifact_records"]["registry"], {"fresh": 1, "rebuilt": 0})
                else:
                    self.assertNotIn("phases", report)


class ArchiveControls(SourceFixture):
    def test_zip_directory_is_bounded_before_eager_parser_and_accepts_zip64(self):
        payload, _ = self.payload()
        archive = self.root / "directory.zip"
        for count in (3, 10):
            with zipfile.ZipFile(archive, "w") as output:
                for index in range(count):
                    output.writestr(str(index), b"")
            with mock.patch.object(SEED.zipfile, "ZipFile", side_effect=AssertionError("eager parser reached")):
                with self.assertRaisesRegex(ValueError, "zip_directory_budget"):
                    SEED.unpack_download(archive, {"digest": "sha256:" + SEED.digest(archive)}, KEY,
                                         PRODUCER, self.root / "rejected", self.root, time.monotonic() + 5)
        with zipfile.ZipFile(archive, "w") as output:
            for name in ("manifest.json", "seed.tar.gz"):
                info = zipfile.ZipInfo(name)
                info.comment = b"x" * 2048
                output.writestr(info, (payload / name).read_bytes())
        with mock.patch.object(SEED.zipfile, "ZipFile", side_effect=AssertionError("eager parser reached")):
            with self.assertRaisesRegex(ValueError, "zip_directory_budget"):
                SEED.unpack_download(archive, {"digest": "sha256:" + SEED.digest(archive)}, KEY,
                                     PRODUCER, self.root / "rejected", self.root, time.monotonic() + 5)
        class StreamingZip(io.BytesIO):
            def seek(self, *_args):
                raise io.UnsupportedOperation("streaming output")
        streamed = StreamingZip()
        with zipfile.ZipFile(streamed, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=0) as output:
            for name in ("manifest.json", "seed.tar.gz"):
                with output.open(name, "w", force_zip64=True) as member:
                    member.write((payload / name).read_bytes())
        archive.write_bytes(streamed.getvalue())
        scratch = self.root / "streamed-download"
        scratch.mkdir()
        SEED.unpack_download(archive, {"digest": "sha256:" + SEED.digest(archive)}, KEY,
                             PRODUCER, self.root / "streamed-restored", scratch, time.monotonic() + 5)
        with zipfile.ZipFile(archive, "w") as output:
            for name in ("manifest.json", "seed.tar.gz"):
                output.write(payload / name, name)
        SEED.zip_directory_preflight(archive)
        original = archive.read_bytes()
        footer = list(struct.unpack("<4s4H2LH", original[-22:]))
        directory_length, directory_offset = footer[5:7]
        end = len(original) - 22
        zip64 = struct.pack("<4sQ2H2L4Q", b"PK\x06\x06", 44, 45, 45, 0, 0,
                            2, 2, directory_length, directory_offset)
        locator = struct.pack("<4sLQL", b"PK\x06\x07", 0, end, 1)
        footer[3:7] = [0xFFFF, 0xFFFF, 0xFFFFFFFF, 0xFFFFFFFF]
        archive.write_bytes(original[:-22] + zip64 + locator + struct.pack("<4s4H2LH", *footer))
        restored = self.root / "zip64-restored"
        SEED.unpack_download(archive, {"digest": "sha256:" + SEED.digest(archive)}, KEY,
                             PRODUCER, restored, self.root, time.monotonic() + 5)
        self.assertEqual((restored / next(iter(self.files))).read_bytes(), next(iter(self.files.values())))

    def test_snapshot_reserves_complete_zip_envelope_without_raising_reader_cap(self):
        payload, _ = self.payload()
        raw_size = sum((payload / name).stat().st_size for name in ("seed.tar.gz", "manifest.json"))
        for compression in (zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED):
            archive = io.BytesIO()
            with zipfile.ZipFile(archive, "w", compression=compression, compresslevel=0) as output:
                for name in ("seed.tar.gz", "manifest.json"):
                    output.write(payload / name, name)
            self.assertGreater(len(archive.getvalue()), raw_size)
            self.assertLessEqual(len(archive.getvalue()), raw_size + 1024 * 1024)
        # The old boundary admits an inner payload whose real ZIP is too large.
        for ceiling in (raw_size, raw_size + 1024 * 1024 - 1):
            with mock.patch.object(SEED, "ARCHIVE_LIMIT", ceiling):
                with self.assertRaisesRegex(ValueError, "producer_output_budget"):
                    SEED.snapshot(self.target, self.selection(), KEY, PRODUCER, self.root / "too-large")
            self.assertFalse((self.root / "too-large").exists())
        with mock.patch.object(SEED, "ARCHIVE_LIMIT", raw_size + 1024 * 1024):
            SEED.snapshot(self.target, self.selection(), KEY, PRODUCER, self.root / "fits")
        self.assertEqual(SEED.ARCHIVE_LIMIT, 512 * 1024 * 1024)

    def test_roundtrip_preserves_only_dependency_bytes_modes_and_nanosecond_times(self):
        payload, manifest = self.payload()
        destination = self.root / "restored"
        SEED.extract_payload(payload / "seed.tar.gz", (payload / "manifest.json").read_bytes(), KEY, PRODUCER, destination)
        self.assertEqual({p.relative_to(destination).as_posix() for p in destination.rglob("*") if p.is_file()}, set(self.files))
        for row in manifest["members"]:
            restored = destination / row["path"]
            self.assertEqual(restored.read_bytes(), self.files[row["path"]])
            self.assertEqual(restored.stat().st_mtime_ns, 1700000000123456789)
            self.assertEqual(restored.stat().st_mode & 0o777, row["mode"])

    def test_manifest_damage_refuses_before_destination_creation(self):
        payload, manifest = self.payload()
        for mutate in (
            lambda value: value.update(compatibility="2" * 64),
            lambda value: value["producer"].update(run_attempt=2),
            lambda value: value["members"].append(copy.deepcopy(value["members"][0])),
            lambda value: value["members"][0].update(path="debug/build/../../credential"),
            lambda value: value["members"][0].update(path="/outside"),
            lambda value: value["members"][0].update(path="debug/product"),
            lambda value: value["members"][0].update(owner="path+file:///workspace#product@1.0.0"),
            lambda value: value["members"][0].update(owner=None),
            lambda value: value["members"][0].update(sha256=123),
            lambda value: value["members"][0].update(size=True),
            lambda value: value["members"][0].update(mode=0o4755),
            lambda value: value.update(expanded_bytes=value["expanded_bytes"] + 1),
        ):
            changed = copy.deepcopy(manifest)
            mutate(changed)
            destination = self.root / "rejected"
            with self.assertRaises(SEED.SeedValidationError):
                SEED.extract_payload(payload / "seed.tar.gz", SEED.canonical_json(changed), KEY, PRODUCER, destination)
            self.assertFalse(destination.exists())

    def test_tar_substitution_extra_missing_and_link_members_refuse_and_clean(self):
        payload, manifest = self.payload()
        for mutation in ("content", "extra", "missing", "symlink", "hardlink"):
            archive = self.root / f"{mutation}.tar.gz"
            with tarfile.open(archive, "w:gz") as output:
                for index, row in enumerate(manifest["members"]):
                    if mutation == "missing" and index == 0:
                        continue
                    data = self.files[row["path"]]
                    if mutation == "content" and index == 0:
                        data = b"x" * len(data)
                    info = tarfile.TarInfo(row["path"])
                    info.size, info.mode = len(data), row["mode"]
                    if mutation in {"symlink", "hardlink"} and index == 0:
                        info.type = tarfile.SYMTYPE if mutation == "symlink" else tarfile.LNKTYPE
                        info.linkname, info.size = "/outside", 0
                    output.addfile(info, io.BytesIO(data))
                if mutation == "extra":
                    output.addfile(tarfile.TarInfo("debug/build/dependency/unlisted"), io.BytesIO())
            destination = self.root / "rejected"
            with self.assertRaises(ValueError):
                SEED.extract_payload(archive, (payload / "manifest.json").read_bytes(), KEY, PRODUCER, destination)
            self.assertFalse(destination.exists())

    def test_budget_refuses_snapshot_without_pruning_live_target(self):
        with mock.patch.object(SEED, "EXPANDED_LIMIT", 1):
            with self.assertRaisesRegex(ValueError, "expanded_size_budget"):
                self.payload()
        self.assertFalse((self.root / "payload").exists())
        self.assertTrue((self.target / "debug" / "product").exists())
        with self.assertRaisesRegex(ValueError, "producer_time_budget"):
            SEED.snapshot(self.target, self.selection(), KEY, PRODUCER, self.root / "late", time.monotonic() - 1)
        self.assertFalse((self.root / "late").exists())

    def test_pax_metadata_and_trailing_expansion_are_bounded_before_parsing(self):
        payload, manifest = self.payload()
        archive, raw = payload / "seed.tar.gz", (payload / "manifest.json").read_bytes()
        original = gzip.decompress(archive.read_bytes())
        self.assertEqual(len(original), manifest["tar_bytes"])
        for label, kind in (("global", tarfile.XGLTYPE), ("extended", tarfile.XHDTYPE)):
            info = tarfile.TarInfo("././@PaxHeader")
            info.type, info.size = kind, 262144
            changed = self.root / f"{label}.tar.gz"
            changed.write_bytes(gzip.compress(info.tobuf() + b"x" * info.size + original))
            destination = self.root / f"{label}-extracted"
            with self.assertRaises(ValueError):
                SEED.extract_payload(changed, raw, KEY, PRODUCER, destination)
            self.assertFalse(destination.exists())
        expanded = self.root / "trailing.tar.gz"
        expanded.write_bytes(gzip.compress(original + b"\0" * 262144))
        with self.assertRaisesRegex(ValueError, "expanded_tar_budget"):
            SEED.extract_payload(expanded, raw, KEY, PRODUCER, self.root / "trailing")
        self.assertFalse((self.root / "trailing").exists())
        for fields in (b"25 GNU.sparse.major=1\n", b"11 comment=x\n", b"00 path=x\n"):
            with self.assertRaises(ValueError):
                SEED.pax_fields(fields)

    def test_expired_extraction_deadline_and_damaged_gzip_refuse_and_clean(self):
        payload, _ = self.payload()
        archive, raw = payload / "seed.tar.gz", (payload / "manifest.json").read_bytes()
        with self.assertRaisesRegex(ValueError, "extraction_time_budget"):
            SEED.extract_payload(archive, raw, KEY, PRODUCER, self.root / "late-extract", time.monotonic() - 1)
        self.assertFalse((self.root / "late-extract").exists())
        damaged = self.root / "damaged.tar.gz"
        damaged.write_bytes(archive.read_bytes()[:-8])
        with self.assertRaises((EOFError, OSError, ValueError)):
            SEED.extract_payload(damaged, raw, KEY, PRODUCER, self.root / "damaged")
        self.assertFalse((self.root / "damaged").exists())

    def test_legitimate_long_path_pax_retains_nanosecond_time(self):
        name = "debug/build/dependency-1234567890abcdef/out/" + "x" * 120 + "/generated.rs"
        path = self.target / name
        path.parent.mkdir(parents=True)
        path.write_bytes(b"generated dependency output")
        timestamp = 1700000000123456789
        os.utime(path, ns=(timestamp, timestamp))
        payload = self.root / "long-payload"
        SEED.snapshot(self.target, {name: PACKAGE}, KEY, PRODUCER, payload)
        destination = self.root / "long-restored"
        SEED.extract_payload(payload / "seed.tar.gz", (payload / "manifest.json").read_bytes(), KEY, PRODUCER, destination)
        self.assertEqual((destination / name).read_bytes(), path.read_bytes())
        self.assertEqual((destination / name).stat().st_mtime_ns, timestamp)

    def test_download_limit_is_enforced_while_the_real_child_writes(self):
        binary = self.root / "bin"
        binary.mkdir()
        gh = binary / "gh"
        gh.write_text("#!" + sys.executable + "\nimport os\ndata = b'x' * 4096\nwhile data:\n data = data[os.write(1, data):]\n")
        gh.chmod(0o700)
        destination = self.root / "oversized.zip"
        with mock.patch.dict(os.environ, {"PATH": str(binary)}), mock.patch.object(SEED, "ARCHIVE_LIMIT", 128):
            with self.assertRaisesRegex(ValueError, "artifact_download_failed"):
                SEED.download_artifact({"id": 42}, destination, time.monotonic() + 5)
        self.assertLessEqual(destination.stat().st_size, 128)

    def test_atomic_promotion_never_replaces_existing_directory_file_or_link(self):
        for kind in ("empty-directory", "directory", "file", "symlink"):
            staging, target = self.root / f"stage-{kind}", self.root / f"target-{kind}"
            staging.mkdir()
            (staging / "seed").write_bytes(b"new")
            if kind == "empty-directory":
                target.mkdir()
            elif kind == "directory":
                target.mkdir()
                (target / "existing").write_bytes(b"old")
            elif kind == "file":
                target.write_bytes(b"old")
            else:
                target.symlink_to(self.target, target_is_directory=True)
            with self.assertRaises(ValueError):
                SEED.promote_without_replacement(staging, target)
            self.assertEqual((staging / "seed").read_bytes(), b"new")
            if kind == "empty-directory":
                self.assertEqual(list(target.iterdir()), [])
            elif kind == "directory":
                self.assertEqual((target / "existing").read_bytes(), b"old")
            elif kind == "file":
                self.assertEqual(target.read_bytes(), b"old")
            else:
                self.assertTrue(target.is_symlink())
        staging, target = self.root / "good-stage", self.root / "good-target"
        staging.mkdir()
        (staging / "seed").write_bytes(b"new")
        SEED.promote_without_replacement(staging, target)
        self.assertFalse(staging.exists())
        self.assertEqual((target / "seed").read_bytes(), b"new")


class NativeFactsControls(SourceFixture):
    def native(self, facts=None):
        facts = NATIVE_FIXTURES.fixture() if facts is None else facts
        sha = NATIVE_FIXTURES.SHA
        anchor = "f" * 40
        facts[NATIVE_FIXTURES.MAIN]["object"]["sha"] = anchor
        facts[f"commits?sha={anchor}&per_page=100&page=1"] = [{"sha": anchor}, {"sha": sha}]
        facts[f"compare/{sha}...{anchor}?per_page=1"] = {
            "status": "ahead", "base_commit": {"sha": sha}, "merge_base_commit": {"sha": sha}}
        api = NATIVE_FIXTURES.NativeAPI(facts)
        run = facts[NATIVE_FIXTURES.RUN_PATH]
        producer = {"repository": SEED.NATIVE.REPOSITORY, "run_id": run["id"],
                    "run_attempt": run["run_attempt"], "sha": sha}
        payload, _ = self.payload(producer)
        archive = self.root / "artifact.zip"
        with zipfile.ZipFile(archive, "w", compression=zipfile.ZIP_STORED) as output:
            for name in ("manifest.json", "seed.tar.gz"):
                output.write(payload / name, name)
        artifact = {"id": 901, "name": SEED.artifact_name(KEY), "expired": False,
                    "size_in_bytes": archive.stat().st_size, "digest": "sha256:" + SEED.digest(archive),
                    "workflow_run": {"id": run["id"], "head_sha": sha,
                                     "repository_id": SEED.NATIVE.REPOSITORY_ID,
                                     "head_repository_id": SEED.NATIVE.REPOSITORY_ID}}
        api.facts[f"actions/artifacts?name={SEED.artifact_name(KEY)}&per_page=20&page=1"] = {"artifacts": [artifact]}
        api.facts["actions/artifacts/901"] = artifact
        return api, artifact, archive, sha, anchor

    def test_valid_payload_deadline_misses_recheck_metadata_instead_of_reseeding(self):
        api, artifact, archive, _, _ = self.native()
        expected_digest = SEED.digest(archive)
        expected_members = len(self.selection())
        shutil.rmtree(self.target)
        read = self.root / "deadline-read.json"
        receipt = self.root / "deadline-snapshot.json"
        clock = [1000.0]
        original_read = SEED.TarReader.read
        environment = {"RUNNER_TEMP": str(self.root), "GITHUB_EVENT_NAME": "merge_group",
                       "GITHUB_REPOSITORY": SEED.NATIVE.REPOSITORY, "GITHUB_RUN_ATTEMPT": "1",
                       "RIPR_SEED_SHARD": "1", "GITHUB_OUTPUT": str(self.root / "outputs")}
        for phase, reason in (("download", "read_time_budget"), ("extract", "extraction_time_budget")):
            with self.subTest(phase=phase):
                clock[0] = 1000.0
                api.deadline = clock[0] + SEED.READER_SECONDS
                def download(_artifact, destination, _deadline):
                    shutil.copyfile(archive, destination)
                    if phase == "download":
                        clock[0] = api.deadline
                def read_tar(reader, size):
                    if phase == "extract":
                        clock[0] = api.deadline
                    return original_read(reader, size)
                with mock.patch.dict(os.environ, environment), \
                     mock.patch.object(SEED, "compatibility", return_value=KEY), \
                     mock.patch.object(SEED, "api_reader", return_value=api), \
                     mock.patch.object(SEED, "download_artifact", side_effect=download), \
                     mock.patch.object(SEED.time, "monotonic", side_effect=lambda: clock[0]), \
                     mock.patch.object(SEED.TarReader, "read", new=read_tar), \
                     mock.patch.object(SEED, "command", side_effect=AssertionError("metadata recheck must precede producer work")), \
                     contextlib.redirect_stdout(io.StringIO()):
                    with mock.patch.object(sys, "argv", ["seed", "restore", "--root", str(self.root), "--receipt", str(read)]):
                        self.assertEqual(SEED.main(), 0)
                    observed = json.loads(read.read_bytes())
                    self.assertEqual((observed["status"], observed["reason"]), ("miss", reason))
                    self.assertNotIn("rejected_artifact", observed)
                    self.assertFalse(self.target.exists())
                    self.assertEqual(list(self.root.glob(".ripr-dep-stage-*")), [])
                    with mock.patch.object(sys, "argv", ["seed", "snapshot", "--root", str(self.root),
                            "--read-receipt", str(read), "--receipt", str(receipt),
                            "--messages", str(self.root / "unused-messages.jsonl")]):
                        self.assertEqual(SEED.main(), 0)
                    produced = json.loads(receipt.read_bytes())
                    self.assertEqual((produced["status"], produced["reason"]),
                                     ("not_produced", "compatible_seed_arrived_before_snapshot"))
                    self.assertFalse((self.root / "outputs").exists())
                # A fresh budget restores the exact bytes that just expired.
                api.deadline = time.monotonic() + SEED.READER_SECONDS
                restored = SEED.restore(self.root, KEY, api, self.root,
                                        lambda _a, destination: shutil.copyfile(archive, destination))
                self.assertEqual((restored["status"], restored["members"]), ("hit", expected_members))
                self.assertEqual(restored["artifact_digest"], artifact["digest"])
                self.assertEqual(SEED.digest(archive), expected_digest)
                shutil.rmtree(self.target)

    def test_internal_unpack_failures_do_not_assert_payload_rejection(self):
        api, _, archive, _, _ = self.native()
        shutil.rmtree(self.target)
        for error in (ValueError("unexpected_internal_value"), KeyError("internal_key"),
                      TypeError("internal_type"), AttributeError("internal_attribute"),
                      OSError("local_filesystem_failure")):
            with self.subTest(error=type(error).__name__), \
                 mock.patch.object(SEED, "unpack_download", side_effect=error):
                with self.assertRaises(type(error)) as observed:
                    SEED.restore(self.root, KEY, api, self.root,
                                 lambda _a, destination: shutil.copyfile(archive, destination))
                self.assertIs(observed.exception, error)
                self.assertFalse(self.target.exists())
                self.assertEqual(list(self.root.glob(".ripr-dep-stage-*")), [])
                with self.assertRaisesRegex(ValueError, "compatible_seed_arrived_before_snapshot"):
                    SEED.seed_production_reason(api, KEY, {"reason": str(error)})

    def test_existing_current_main_fence_stays_strict_and_ancestor_reuse_is_explicit(self):
        api, _, _, sha, anchor = self.native()
        self.assertEqual(SEED.NATIVE.observe(SEED.NATIVE.REPOSITORY, sha, api)["reason"], "main_moved")
        run, observed = SEED.landed_native(api, sha)
        self.assertEqual(run["id"], NATIVE_FIXTURES.RUN)
        self.assertEqual(observed, anchor)

    def test_complete_packed_producer_restores_and_rechecks_the_native_attempt(self):
        self.check_native_restore(NATIVE_FIXTURES.packed_fixture())

    def test_packed_seed_still_requires_complete_native_rust_qualification(self):
        api, _, _, _, _ = self.native(NATIVE_FIXTURES.packed_fixture())
        original = copy.deepcopy(api.facts)
        def packed(facts):
            return NATIVE_FIXTURES.job(facts, SEED.NATIVE.PACKED)
        def partition(facts):
            return next(step for step in packed(facts)["steps"]
                        if step["name"] == "Required Rust tests (concurrent native partitions)")
        def add_parallel(facts):
            row = NATIVE_FIXTURES.job(NATIVE_FIXTURES.fixture(),
                                     f"{SEED.NATIVE.TESTS} / Rust tests shard 2 of 2")
            facts[NATIVE_FIXTURES.JOBS]["jobs"].append(row)
            facts[NATIVE_FIXTURES.JOBS]["total_count"] += 1
        controls = (
            ("missing required step", lambda facts: packed(facts)["steps"].pop()),
            ("duplicate required step", lambda facts: packed(facts)["steps"].append(
                copy.deepcopy(packed(facts)["steps"][-1]))),
            ("reordered required steps", lambda facts: packed(facts)["steps"].reverse()),
            ("skipped partition", lambda facts: partition(facts).update(conclusion="skipped")),
            ("failed partition", lambda facts: partition(facts).update(conclusion="failure")),
            ("cancelled producer", lambda facts: packed(facts).update(conclusion="cancelled")),
            ("missing verifier proof", lambda facts: NATIVE_FIXTURES.job(facts, SEED.NATIVE.VERIFY)["steps"].clear()),
            ("failed required result", lambda facts: NATIVE_FIXTURES.job(facts, SEED.NATIVE.RESULT).update(conclusion="failure")),
            ("mixed packed and parallel", add_parallel),
        )
        for label, mutate in controls:
            with self.subTest(label=label):
                api.facts = copy.deepcopy(original)
                mutate(api.facts)
                with self.assertRaises(ValueError):
                    SEED.eligible_artifact(api, KEY)

    def test_green_docs_only_qualification_cannot_publish_a_rust_seed(self):
        facts = NATIVE_FIXTURES.fixture(docs=True)
        observed = SEED.NATIVE.observe(SEED.NATIVE.REPOSITORY, NATIVE_FIXTURES.SHA,
                                       NATIVE_FIXTURES.NativeAPI(facts))
        self.assertEqual(observed["verdict"], "green")
        api, _, _, sha, _ = self.native(facts)
        with self.assertRaisesRegex(ValueError, "producer_not_qualified_shards"):
            SEED.landed_native(api, sha)

    def test_green_attempt_two_artifact_cannot_suppress_a_new_seed(self):
        api, _, _, sha, _ = self.native()
        for run in NATIVE_FIXTURES.all_runs(api.facts):
            run["run_attempt"] = 2
        jobs = api.facts.pop(NATIVE_FIXTURES.JOBS)
        for job in jobs["jobs"]:
            job["run_attempt"] = 2
        api.facts[NATIVE_FIXTURES.JOBS.replace("attempts/1/", "attempts/2/")] = jobs
        self.assertEqual(SEED.landed_native(api, sha)[0]["run_attempt"], 2,
                         "the later native attempt must really be complete and green")
        with self.assertRaisesRegex(ValueError, "producer_attempt_not_initial"):
            SEED.eligible_artifact(api, KEY)
        self.assertEqual(SEED.seed_production_reason(api, KEY, {}), "no_qualified_seed_metadata")

    def test_unsupported_zip_and_deflate_damage_retain_payload_rejection_identity(self):
        api, artifact, archive, _, _ = self.native()
        with zipfile.ZipFile(archive, "w", compression=zipfile.ZIP_DEFLATED) as output:
            for name in ("manifest.json", "seed.tar.gz"):
                output.write(self.root / "payload" / name, name)
        original = archive.read_bytes()
        central = original.index(b"PK\x01\x02")
        names, extras = struct.unpack_from("<HH", original, 26)
        data_offset = 30 + names + extras
        shutil.rmtree(self.target)
        for case in ("compression", "version", "deflate"):
            raw = bytearray(original)
            if case == "compression":
                struct.pack_into("<H", raw, 8, 99)
                struct.pack_into("<H", raw, central + 10, 99)
            elif case == "version":
                struct.pack_into("<H", raw, central + 6, 64)
            else:
                raw[data_offset] = 7  # Reserved DEFLATE block type.
            archive.write_bytes(raw)
            artifact.update(size_in_bytes=len(raw), digest="sha256:" + SEED.digest(archive))
            api.facts["actions/artifacts/901"] = artifact
            api.facts[f"actions/artifacts?name={SEED.artifact_name(KEY)}&per_page=20&page=1"] = {"artifacts": [artifact]}
            with self.assertRaises(SEED.SeedPayloadRejected) as rejected:
                SEED.restore(self.root, KEY, api, self.root,
                             lambda _a, destination: shutil.copyfile(archive, destination))
            self.assertEqual(rejected.exception.artifact, {"id": artifact["id"], "digest": artifact["digest"]})
            self.assertFalse(self.target.exists())
            self.assertEqual(list(self.root.glob(".ripr-dep-stage-*")), [])
        def unavailable(_artifact, _destination):
            raise subprocess.TimeoutExpired("fixture-download", 1)
        with self.assertRaises(subprocess.TimeoutExpired):
            SEED.restore(self.root, KEY, api, self.root, unavailable)

    def test_real_payload_rejection_reseeds_despite_bad_or_valid_metadata_arrivals(self):
        api, first, archive, sha, anchor = self.native()
        with zipfile.ZipFile(archive, "w") as output:
            output.writestr("manifest.json", b"{}")
            output.writestr("seed.tar.gz", b"not-gzip")
        first.update(size_in_bytes=archive.stat().st_size, digest="sha256:" + SEED.digest(archive))
        api.facts["actions/artifacts/901"] = copy.deepcopy(first)
        second_sha = "c" * 40
        def translated(value):
            if isinstance(value, dict):
                return {translated(key): translated(item) for key, item in value.items()}
            if isinstance(value, list):
                return [translated(item) for item in value]
            if type(value) is int:
                return {123: 124, 456: 457, 99: 100}.get(value, value + 1000 if 1000 <= value <= 1100 else value)
            if isinstance(value, str):
                value = value.replace(sha, second_sha).replace("actions/runs/123", "actions/runs/124")
                for ident in range(1000, 1101):
                    value = value.replace(f"/{ident}", f"/{ident + 1000}")
            return value
        for path, value in translated(api.facts).items():
            if path.startswith(("actions/runs", "commits/", "compare/")):
                api.facts[path] = value
        api.facts[f"commits?sha={anchor}&per_page=100&page=1"] = [
            {"sha": anchor}, {"sha": sha}, {"sha": second_sha}]
        second = copy.deepcopy(first)
        second["id"] = 902
        second["workflow_run"].update(id=124, head_sha=second_sha)
        api.facts["actions/artifacts/902"] = second
        locator = f"actions/artifacts?name={SEED.artifact_name(KEY)}&per_page=20&page=1"
        for artifact in (first, second):
            api.facts[locator] = {"artifacts": [artifact]}
            self.assertEqual(SEED.eligible_artifact(api, KEY)[0]["id"], artifact["id"])
        api.facts[locator] = {"artifacts": [first, second]}
        cold = self.root / "cold-source"
        shutil.copytree(self.target, cold)
        shutil.rmtree(self.target)
        read, receipt, messages = (self.root / name for name in ("read.json", "snapshot.json", "messages.jsonl"))
        messages.write_text("\n".join(json.dumps(row) for row in self.messages) + "\n")
        current = "d" * 40
        environment = {"RUNNER_TEMP": str(self.root), "GITHUB_EVENT_NAME": "merge_group",
                       "GITHUB_REPOSITORY": SEED.NATIVE.REPOSITORY, "GITHUB_RUN_ATTEMPT": "1",
                       "RIPR_SEED_SHARD": "1", "GITHUB_RUN_ID": "999", "GITHUB_SHA": current,
                       "GITHUB_OUTPUT": str(self.root / "outputs"), "CARGO_HOME": str(self.home)}
        def commands(argv, _cwd, **_kwargs):
            if argv == ["git", "rev-parse", "HEAD"]:
                return (current + "\n").encode()
            self.assertEqual(argv[:2], ["cargo", "metadata"])
            return json.dumps(self.metadata).encode()
        with mock.patch.dict(os.environ, environment), \
             mock.patch.object(SEED, "compatibility", return_value=KEY), \
             mock.patch.object(SEED, "api_reader", return_value=api), \
             mock.patch.object(SEED, "download_artifact", side_effect=lambda _a, dest, _d: shutil.copyfile(archive, dest)), \
             mock.patch.object(SEED, "command", side_effect=commands), \
             contextlib.redirect_stdout(io.StringIO()):
            with mock.patch.object(sys, "argv", ["seed", "restore", "--root", str(self.root), "--receipt", str(read)]):
                self.assertEqual(SEED.main(), 0)
            rejected = json.loads(read.read_bytes())
            self.assertEqual(rejected["status"], "miss")
            self.assertEqual(rejected["rejected_artifact"], {"id": first["id"], "digest": first["digest"]})
            self.assertFalse(self.target.exists())
            shutil.copytree(cold, self.target)
            snapshot_argv = ["seed", "snapshot", "--root", str(self.root), "--read-receipt", str(read),
                             "--receipt", str(receipt), "--messages", str(messages), str(messages)]
            with mock.patch.object(sys, "argv", snapshot_argv):
                self.assertEqual(SEED.main(), 0)
            observed = json.loads(receipt.read_bytes())
            self.assertEqual((observed["status"], observed["production_selection"]),
                             ("produced", "replace_rejected_payload"))
            # A valid new arrival still cannot make metadata undo the prior
            # payload refusal. The bounded duplicate production is explicit.
            valid = self.root / "valid-arrival"
            producer = {"repository": SEED.NATIVE.REPOSITORY, "run_id": 124,
                        "run_attempt": 1, "sha": second_sha}
            SEED.snapshot(self.target, self.selection(), KEY, producer, valid)
            with zipfile.ZipFile(archive, "w") as output:
                for name in ("manifest.json", "seed.tar.gz"):
                    output.write(valid / name, name)
            second.update(size_in_bytes=archive.stat().st_size, digest="sha256:" + SEED.digest(archive))
            api.facts[locator] = {"artifacts": [second]}
            SEED.unpack_download(archive, second, KEY, producer, self.root / "valid-unpacked",
                                 self.root, time.monotonic() + 5)
            with mock.patch.object(sys, "argv", snapshot_argv):
                self.assertEqual(SEED.main(), 0)
            self.assertEqual(json.loads(receipt.read_bytes())["production_selection"], "replace_rejected_payload")
            self.assertEqual(json.loads(receipt.read_bytes())["status"], "produced")
            for reason in ("no_eligible_seed", "artifact_download_failed", "native_read_failed"):
                read.write_bytes(SEED.canonical_json({key: value for key, value in rejected.items()
                                                     if key != "rejected_artifact"} | {"reason": reason}))
                with mock.patch.object(sys, "argv", snapshot_argv):
                    self.assertEqual(SEED.main(), 0)
                self.assertEqual(json.loads(receipt.read_bytes())["reason"], "compatible_seed_arrived_before_snapshot")
                self.assertEqual(json.loads(receipt.read_bytes())["status"], "not_produced")

    def test_only_complete_native_provenance_and_ancestry_select(self):
        api, _, _, sha, anchor = self.native()
        original = copy.deepcopy(api.facts)
        for mutate in (
            lambda data: data[f"compare/{sha}...{anchor}?per_page=1"].update(status="diverged"),
            lambda data: data[NATIVE_FIXTURES.CHECKS]["check_runs"][0]["app"].update(id=999),
            lambda data: data[NATIVE_FIXTURES.RUN_PATH].update(event="pull_request"),
            lambda data: data[NATIVE_FIXTURES.RUN_PATH].update(run_attempt=99),
            lambda data: data[NATIVE_FIXTURES.JOBS]["jobs"].pop(),
            lambda data: data["actions/artifacts/901"].update(expired=True),
        ):
            api.facts = copy.deepcopy(original)
            mutate(api.facts)
            with self.assertRaises((ValueError, KeyError)):
                SEED.eligible_artifact(api, KEY)

    def test_recent_main_hint_reaches_landed_fourth_without_authorizing_restore(self):
        api, artifact, archive, sha, anchor = self.native()
        locator = f"actions/artifacts?name={SEED.artifact_name(KEY)}&per_page=20&page=1"
        self.assertEqual(SEED.eligible_artifact(api, KEY)[0]["id"], artifact["id"])
        newer = []
        for index in range(1, 4):
            row = copy.deepcopy(artifact)
            unlanded = str(index) * 40
            row["id"] = artifact["id"] + index
            row["workflow_run"].update(id=artifact["workflow_run"]["id"] + index, head_sha=unlanded)
            api.facts[f"compare/{unlanded}...{anchor}?per_page=1"] = {
                "status": "diverged", "base_commit": {"sha": unlanded},
                "merge_base_commit": {"sha": "0" * 40}}
            newer.append(row)
        api.facts[locator] = {"artifacts": [*newer, artifact]}
        api.calls.clear()
        shutil.rmtree(self.target)
        def download(_artifact, destination):
            shutil.copyfile(archive, destination)
        restored = SEED.restore(self.root, KEY, api, self.root, download)
        self.assertEqual((restored["status"], restored["artifact_id"]), ("hit", artifact["id"]))
        self.assertEqual(sum(path.startswith("compare/") for path in api.calls), 2)
        self.assertIn(NATIVE_FIXTURES.CHECKS, api.calls)
        self.assertIn(NATIVE_FIXTURES.JOBS, api.calls)
        self.assertFalse((self.target / "debug/product").exists())
        shutil.rmtree(self.target)
        api.facts[NATIVE_FIXTURES.CHECKS]["check_runs"][0]["app"]["id"] = 999
        with self.assertRaisesRegex(ValueError, "no_eligible_seed"):
            SEED.restore(self.root, KEY, api, self.root, download)
        self.assertFalse(self.target.exists())

    def test_forged_or_stale_discovery_hints_cannot_replace_native_authority(self):
        api, artifact, _, sha, anchor = self.native()
        hint = f"commits?sha={anchor}&per_page=100&page=1"
        original = copy.deepcopy(api.facts)
        for mutate in (
            lambda facts: facts[hint].__setitem__(0, {"sha": "0" * 40}),
            lambda facts: facts[f"compare/{sha}...{anchor}?per_page=1"].update(status="diverged"),
            lambda facts: facts[NATIVE_FIXTURES.RUN_PATH].update(conclusion="failure"),
            lambda facts: facts[NATIVE_FIXTURES.RUN_PATH].update(run_attempt=99),
            lambda facts: facts[NATIVE_FIXTURES.CHECKS]["check_runs"][0]["app"].update(id=999),
        ):
            api.facts = copy.deepcopy(original)
            mutate(api.facts)
            with self.assertRaises(ValueError):
                SEED.eligible_artifact(api, KEY)
        api.facts = copy.deepcopy(original)
        api.calls.clear()
        changed = copy.deepcopy(api.facts[NATIVE_FIXTURES.MAIN])
        changed["object"]["sha"] = "0" * 40
        api.after[NATIVE_FIXTURES.MAIN] = changed
        with self.assertRaises(ValueError):
            SEED.eligible_artifact(api, KEY)
        self.assertNotIn(NATIVE_FIXTURES.JOBS, api.calls)

    def test_discovery_hint_keeps_three_full_validation_limit_and_bounded_misses(self):
        api, artifact, _, sha, anchor = self.native()
        hint = f"commits?sha={anchor}&per_page=100&page=1"
        locator = f"actions/artifacts?name={SEED.artifact_name(KEY)}&per_page=20&page=1"
        invalid = []
        for index in range(1, 4):
            row = copy.deepcopy(artifact)
            head = str(index) * 40
            row["id"] += index
            row["workflow_run"]["head_sha"] = head
            api.facts[hint].append({"sha": head})
            api.facts[f"compare/{head}...{anchor}?per_page=1"] = {
                "status": "diverged", "base_commit": {"sha": head},
                "merge_base_commit": {"sha": "0" * 40}}
            invalid.append(row)
        api.facts[locator] = {"artifacts": [*invalid, artifact]}
        with self.assertRaisesRegex(ValueError, "no_eligible_seed"):
            SEED.eligible_artifact(api, KEY)
        self.assertEqual(sum(path.startswith("compare/") for path in api.calls), 3)
        self.assertNotIn(f"compare/{sha}...{anchor}?per_page=1", api.calls)
        api.facts[locator] = {"artifacts": [artifact]}
        api.facts[hint] = [{"sha": anchor}]
        with self.assertRaisesRegex(ValueError, "no_recent_landed_seed_hint"):
            SEED.eligible_artifact(api, KEY)

    def test_post_download_recheck_receipt(self):
        api, artifact, archive, sha, anchor = self.native()
        original = copy.deepcopy(api.facts)
        shutil.rmtree(self.target)
        receipt = self.root / "restore.json"
        argv = ["seed", "restore", "--root", str(self.root), "--receipt", str(receipt)]
        for change in ("anchor", "identity", "both", "metadata", "stable"):
            with self.subTest(change=change):
                api.facts = copy.deepcopy(original)
                after = "9" * 40 if change in ("anchor", "both") else anchor

                def download(_artifact, destination, _deadline):
                    shutil.copyfile(archive, destination)
                    if after != anchor:
                        api.facts[NATIVE_FIXTURES.MAIN]["object"]["sha"] = after
                        api.facts[f"compare/{sha}...{after}?per_page=1"] = {
                            "status": "ahead", "base_commit": {"sha": sha}, "merge_base_commit": {"sha": sha}}
                    if change in ("identity", "both"):
                        for run in NATIVE_FIXTURES.all_runs(api.facts):
                            run["run_number"] += 1
                    if change == "metadata":
                        api.facts["actions/artifacts/901"] = {**artifact, "expired": True}

                with mock.patch.dict(os.environ, {"RUNNER_TEMP": str(self.root)}), \
                     mock.patch.object(sys, "argv", argv), \
                     mock.patch.object(SEED, "compatibility", return_value=KEY), \
                     mock.patch.object(SEED, "api_reader", return_value=api), \
                     mock.patch.object(SEED, "download_artifact", side_effect=download), \
                     contextlib.redirect_stdout(io.StringIO()):
                    self.assertEqual(SEED.main(), 0)
                observed = json.loads(receipt.read_bytes())
                self.assertEqual(observed["status"], "hit" if change == "stable" else "miss")
                self.assertEqual(self.target.exists(), change == "stable")
                self.assertEqual(list(self.root.glob(".ripr-dep-stage-*")), [])
                self.assertNotIn("rejected_artifact", observed)
                if change in ("anchor", "identity", "both"):
                    self.assertEqual(observed["reason"], "producer_superseded_after_download")
                    self.assertEqual(observed["producer_recheck"], {
                        "artifact_id": artifact["id"], "run_id": NATIVE_FIXTURES.RUN,
                        "main_anchor_before": anchor, "main_anchor_after": after,
                        "run_identity_matches": change == "anchor", "main_anchor_matches": change == "identity"})
                else:
                    self.assertNotIn("producer_recheck", observed)
                    self.assertEqual(observed["reason"], "validated_landed_dependency_seed" if change == "stable"
                                     else "artifact_changed_after_download")

    def test_validated_download_restores_only_dependencies_and_fences_late_change(self):
        self.check_native_restore(NATIVE_FIXTURES.fixture())

    def check_native_restore(self, facts):
        api, artifact, archive, sha, anchor = self.native(facts)
        selected, run, observed = SEED.eligible_artifact(api, KEY)
        self.assertEqual((selected, run["id"], observed), (artifact, NATIVE_FIXTURES.RUN, anchor))
        shutil.rmtree(self.target)
        result = SEED.restore(self.root, KEY, api, self.root,
                              lambda _artifact, destination: shutil.copyfile(archive, destination))
        self.assertEqual((result["status"], result["artifact_id"], result["producer"]["sha"]),
                         ("hit", artifact["id"], sha))
        self.assertEqual(result["members"], len(self.files))
        self.assertFalse((self.target / "debug" / "product").exists())
        self.assertFalse((self.target / "credentials").exists())
        shutil.rmtree(self.target)
        def changed(_artifact, destination):
            shutil.copyfile(archive, destination)
            api.facts[NATIVE_FIXTURES.RUN_PATH]["run_attempt"] += 1
        with self.assertRaises(ValueError):
            SEED.restore(self.root, KEY, api, self.root, changed)
        self.assertFalse(self.target.exists())
        self.assertEqual(list(self.root.glob(".ripr-dep-stage-*")), [])


class NativeCargoFreshness(unittest.TestCase):
    def test_registry_units_are_fresh_while_changed_workspace_output_rebuilds(self):
        # This class is required by its Rust integration test. Missing Cargo is
        # a failure, never a skipped test or a stand-in freshness claim.
        self.assertIsNotNone(shutil.which("cargo"), "native Cargo is required for dependency freshness")
        # The probe runs in a temporary directory that the repository's
        # rust-toolchain.toml does not govern, so resolve the pinned cargo and
        # rustc here and use that one pair for every build (#20010).
        channel = tomllib.loads((ROOT / "rust-toolchain.toml").read_text())["toolchain"]["channel"]
        self.assertIsNotNone(shutil.which("rustup"), "rustup is required to resolve the pinned toolchain")
        def pinned(tool):
            found = subprocess.run(["rustup", "which", "--toolchain", channel, tool], cwd=ROOT,
                                   capture_output=True, text=True, check=False, timeout=60)
            self.assertEqual(found.returncode, 0, f"pinned toolchain {channel} has no {tool}: {found.stderr}")
            return Path(found.stdout.strip()).resolve()
        pinned_cargo, pinned_rustc = pinned("cargo"), pinned("rustc")
        self.assertEqual(pinned_cargo.parent, pinned_rustc.parent, "cargo and rustc must come from one toolchain")
        lock = tomllib.loads((ROOT / "Cargo.lock").read_text())
        versions = {}
        for name in ("itoa", "proc-macro2", "unicode-ident"):
            matches = [p["version"] for p in lock["package"] if p["name"] == name and p.get("source") == SEED.SOURCE]
            self.assertEqual(len(matches), 1, f"ambiguous required probe dependency {name}")
            versions[name] = matches[0]
        with tempfile.TemporaryDirectory(prefix="ripr-native-dependency-") as temporary:
            root = Path(temporary)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text(
                "[package]\nname='ripr_dependency_probe'\nversion='0.0.0'\nedition='2024'\n[workspace]\n[dependencies]\n"
                + "\n".join(f"{name}='={version}'" for name, version in versions.items()) + "\n")
            target = root / "target"
            environment = SEED.clean_environment({**os.environ, "CARGO_TARGET_DIR": str(target),
                                                   "CARGO_BUILD_BUILD_DIR": str(target),
                                                   "CARGO_BUILD_JOBS": "1", "CARGO_PROFILE_DEV_DEBUG": "0",
                                                   "RUSTC": str(pinned_rustc), "RUSTUP_TOOLCHAIN": channel})
            def cargo(*args):
                self.assertEqual(environment.get("CARGO_HOME"), str(home))
                self.assertTrue((home / "registry/cache").is_dir(), "seed private home before every Cargo invocation")
                result = subprocess.run([str(pinned_cargo), *args], cwd=root, env=environment,
                                        capture_output=True, check=False, timeout=90)
                self.assertEqual(result.returncode, 0, result.stderr.decode(errors="replace"))
                return result.stdout
            def source(value):
                (root / "src/main.rs").write_text(
                    'fn main() { let _tokens = proc_macro2::TokenStream::new(); '
                    f'println!("{value} {{}}", itoa::Buffer::new().format(7)); }}\n')
            source("before")
            shared_home = Path(environment.get("CARGO_HOME", Path.home() / ".cargo")).resolve()
            namespaces = [path.name for path in (shared_home / "registry/cache").glob("index.crates.io-*")
                          if all((path / f"{name}-{version}.crate").is_file() for name, version in versions.items())
                          and (shared_home / "registry/index" / path.name / ".cache").is_dir()]
            self.assertEqual(len(namespaces), 1, "native probe needs one existing crates.io sparse cache")
            namespace = namespaces[0]
            sources = set()
            for name, version in versions.items():
                # These are the actual local sparse-index records and downloaded
                # crate archives. Cargo, not the test, unpacks fresh sources.
                prefix = f"1/{name}" if len(name) == 1 else f"2/{name}" if len(name) == 2 else f"3/{name[0]}/{name}" if len(name) == 3 else f"{name[:2]}/{name[2:4]}/{name}"
                sources.update({f"registry/cache/{namespace}/{name}-{version}.crate",
                                f"registry/index/{namespace}/config.json",
                                f"registry/index/{namespace}/.cache/{prefix}"})
            home = root / "cargo-home"
            def fresh_home():
                if home.exists():
                    shutil.rmtree(home)
                for name in sorted(sources):
                    source_path, destination = shared_home / name, home / name
                    self.assertTrue(source_path.is_file() and source_path.resolve() == source_path, name)
                    destination.parent.mkdir(parents=True, exist_ok=True)
                    shutil.copy2(source_path, destination)
                self.assertFalse((home / "registry/src").exists())
            fresh_home()
            environment["CARGO_HOME"] = str(home)
            self.assertTrue(cargo("--version").startswith(f"cargo {channel} ".encode()))
            cargo("generate-lockfile", "--offline")
            first = root / "first.jsonl"
            first.write_bytes(cargo("build", "--locked", "--offline", "--message-format=json-render-diagnostics"))
            metadata = json.loads(cargo("metadata", "--locked", "--offline", "--format-version", "1"))
            selected = SEED.select_members(target, metadata, SEED.cargo_messages([first]), home)
            self.assertTrue(any("/build/" in name for name in selected), "build-script units must be selected")
            self.assertFalse(any("ripr_dependency_probe" in name for name in selected))
            payload = root / "payload"
            manifest = SEED.snapshot(target, selected, KEY, PRODUCER, payload)
            outputs = {row["path"]: row["mtime_ns"] for row in manifest["members"] if row["path"].endswith("/run/stdout")}
            self.assertTrue(outputs, "native build-script output timestamps must be observed")
            shutil.rmtree(target)
            staging = root / "restored"
            SEED.extract_payload(payload / "seed.tar.gz", (payload / "manifest.json").read_bytes(), KEY, PRODUCER, staging)
            SEED.promote_without_replacement(staging, target)
            fresh_home()
            source("after")
            second = root / "second.jsonl"
            second.write_bytes(cargo("build", "--locked", "--offline", "--message-format=json-render-diagnostics"))
            rows = SEED.cargo_messages([second])
            artifacts = [row for row in rows if row.get("reason") == "compiler-artifact"]
            external = [row for row in artifacts if row["package_id"].startswith(SEED.SOURCE + "#")]
            local = [row for row in artifacts if row["target"]["name"] == "ripr_dependency_probe"]
            self.assertTrue(external)
            self.assertTrue(all(row["fresh"] for row in external), external)
            self.assertEqual(len(local), 1)
            self.assertIs(local[0]["fresh"], False)
            self.assertEqual({name: (target / name).stat().st_mtime_ns for name in outputs}, outputs)
            executed = subprocess.run([str(target / "debug/ripr_dependency_probe")],
                                      env=environment, capture_output=True, check=False, timeout=10)
            self.assertEqual((executed.returncode, executed.stdout), (0, b"after 7\n"))


if __name__ == "__main__":
    unittest.main()
