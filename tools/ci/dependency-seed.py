"""Opportunistic dependency transport from a successful, landed native group.

Every consumer still runs Cargo and every required test. A cache locator is not
authority; native qualification, ancestry, exact inputs and member validation
must all hold before an absent target directory receives any bytes.
"""

import argparse
import ctypes
import errno
import gzip
import hashlib
import importlib.util
import json
import os
from pathlib import Path, PurePosixPath
import re
import resource
import shutil
import stat
import struct
import subprocess
import sys
import tarfile
import tempfile
import time
import tomllib
import zipfile
import zlib


SPEC = importlib.util.spec_from_file_location(
    "native_qualification", Path(__file__).with_name("main-qualification.py"))
NATIVE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(NATIVE)
SCHEMA = "ripr-shard-deps-v2"
SOURCE = "registry+https://github.com/rust-lang/crates.io-index"
ARCHIVE_LIMIT = 512 * 1024 * 1024
# The upload wraps these two fixed-name files in ZIP. Reserve a conservative
# envelope for headers, descriptors, ZIP64 records and level-0 deflate framing;
# the reader's complete-download ceiling remains ARCHIVE_LIMIT.
ZIP_ENVELOPE_LIMIT = 1024 * 1024
ZIP_DIRECTORY_LIMIT = 4096
EXPANDED_LIMIT = 1536 * 1024 * 1024
MANIFEST_LIMIT = 4 * 1024 * 1024
MEMBER_LIMIT = 20000
CARGO_MESSAGES_LIMIT = 16 * 1024 * 1024
# The shard build has three phases (#20418). A report over the last two alone is
# still valid; an unset capture path is refused as a missing file, not skipped.
BUILD_CAPTURE_COUNTS = (2, 3)
PRODUCER_SECONDS = 120  # Freeze budget; the upload has a separate one-minute cap.
READER_SECONDS = 90
PAX_LIMIT = 2048
LIB_KINDS = {"lib", "rlib", "proc-macro", "dylib", "cdylib", "staticlib"}
TOKENS = {"GH_TOKEN", "GITHUB_TOKEN", "GH_ENTERPRISE_TOKEN", "GITHUB_ENTERPRISE_TOKEN"}
INDIRECT_TOOLS = {
    "CARGO", "RUSTC", "RUSTDOC", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER",
    "CARGO_BUILD_RUSTC", "CARGO_BUILD_RUSTDOC", "CARGO_BUILD_RUSTC_WRAPPER",
    "CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER",
}
BUILD_ENV = {
    "CARGO", "RUSTC", "RUSTDOC", "CARGO_BUILD_JOBS", "CARGO_PROFILE_DEV_DEBUG", "CARGO_PROFILE_TEST_DEBUG",
    "CARGO_INCREMENTAL", "CARGO_BUILD_TARGET", "CARGO_BUILD_RUSTFLAGS",
    "CARGO_ENCODED_RUSTFLAGS", "CARGO_ENCODED_RUSTDOCFLAGS", "RUSTFLAGS", "RUSTDOCFLAGS",
    "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", "CARGO_BUILD_RUSTC_WRAPPER",
    "CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER", "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER",
    "CC", "CXX", "AR", "LD", "CFLAGS", "CXXFLAGS", "LDFLAGS",
    "PKG_CONFIG_PATH", "PKG_CONFIG_SYSROOT_DIR", "PKG_CONFIG_LIBDIR",
}
GENERATION_FILES = (
    "tools/ci/dependency-seed.py", "tools/ci/main-qualification.py",
    "tools/ci/packed-nextest.py", "tools/ci/run-packed-partitions.sh",
    ".github/workflows/rust-test-shards.yml", ".github/workflows/rust-gates.yml",
    ".github/workflows/routed-rust.yml",
)


class SeedPayloadRejected(ValueError):
    """Native metadata qualified, but the downloaded payload was unusable."""

    def __init__(self, reason, artifact):
        super().__init__(reason)
        self.artifact = {"id": artifact["id"], "digest": artifact["digest"]}


class SeedValidationError(ValueError):
    """An explicit format, integrity or identity guard rejected its input."""


class SeedProducerSuperseded(SeedValidationError):
    def __init__(self, artifact_id, run_id, anchor, current_anchor, identity_matches):
        super().__init__("producer_superseded_after_download")
        self.recheck = {"artifact_id": artifact_id, "run_id": run_id,
                        "main_anchor_before": anchor, "main_anchor_after": current_anchor,
                        "run_identity_matches": identity_matches, "main_anchor_matches": current_anchor == anchor}


class SeedTimeBudgetExceeded(ValueError):
    """The runner's elapsed budget is not evidence that payload bytes are bad."""


def require(condition, reason):
    if not condition:
        raise SeedValidationError(reason)


def require_time_budget(deadline, reason):
    if deadline is not None and time.monotonic() >= deadline:
        raise SeedTimeBudgetExceeded(reason)


def canonical_json(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":")).encode()


def unique_json(raw):
    def pairs(rows):
        value = dict(rows)
        require(len(value) == len(rows), "duplicate_json_key")
        return value
    return json.loads(raw, object_pairs_hook=pairs)


def digest(path, deadline=None):
    value = hashlib.sha256()
    with path.open("rb") as stream:
        while chunk := stream.read(1024 * 1024):
            require_time_budget(deadline, "read_time_budget")
            value.update(chunk)
    return value.hexdigest()


def clean_environment(environment=None):
    return {key: value for key, value in (os.environ if environment is None else environment).items() if key not in TOKENS}


def command(argv, cwd, timeout=30, environment=None):
    result = subprocess.run(argv, cwd=cwd, env=clean_environment(environment),
                            capture_output=True, check=False, timeout=timeout)
    require(result.returncode == 0, f"native_command_failed_{result.returncode}")
    require(len(result.stdout) <= 16 * 1024 * 1024, "native_output_too_large")
    return result.stdout


def canonical_directory(path):
    path = Path(os.path.abspath(path))
    require(path.is_dir() and path.resolve() == path, "noncanonical_directory")
    return path


def relative_member(name):
    require(type(name) is str and 0 < len(name) <= 1024
            and not any(ord(char) < 32 or ord(char) == 127 for char in name)
            and "\\" not in name and ":" not in name, "invalid_member_path")
    require(len(name.encode("utf-8")) <= 1024, "member_path_byte_budget")
    path = PurePosixPath(name)
    require(not path.is_absolute() and str(path) == name
            and all(part not in {"", ".", ".."} for part in path.parts), "unsafe_member_path")
    require(len(path.parts) >= 3 and path.parts[0] == "debug"
            and path.parts[1] == "build", "outside_dependency_roots")
    return path


def regular(path, root):
    require(path.is_relative_to(root) and path.resolve() == path, "linked_or_external_member")
    info = path.lstat()
    require(stat.S_ISREG(info.st_mode), "nonregular_member")
    return info


def compatibility(root, environment=None):
    env = dict(os.environ if environment is None else environment)
    root = canonical_directory(root)
    require(env.get("RUNNER_OS") == "Linux" and env.get("ImageOS") and env.get("ImageVersion"),
            "unsupported_runner_domain")
    target = root / "target"
    require(not env.get("CARGO_BUILD_BUILD_DIR") and not env.get("CARGO_BUILD_TARGET")
            and Path(env.get("CARGO_TARGET_DIR", str(target))) == target, "unsupported_target_layout")
    require(not any(env.get(key) for key in INDIRECT_TOOLS), "unsupported_compiler_indirection")
    rustc = command(["rustc", "-vV"], root, environment=env).decode()
    cargo = command(["cargo", "-vV"], root, environment=env).decode()
    # The member selector reads Cargo 1.100's unit-directory layout only.
    require("\nrelease: 1.100.0\n" in rustc and "\nhost: x86_64-unknown-linux-gnu\n" in rustc
            and cargo.startswith("cargo 1.100.0 "), "unsupported_compiler_layout")
    files = command([
        "git", "ls-files", "-z", "--", "Cargo.toml", "Cargo.lock", "rust-toolchain",
        "rust-toolchain.toml", ".cargo/config", ".cargo/config.toml",
        ":(glob)**/Cargo.toml", ":(glob)**/Cargo.lock",
        ":(glob)**/.cargo/config", ":(glob)**/.cargo/config.toml",
    ], root, environment=env).decode().rstrip("\0").split("\0")
    require("Cargo.lock" in files and "Cargo.toml" in files and len(files) <= 4000,
            "missing_or_oversized_input_inventory")
    inputs = {}
    for name in sorted(set(files) | set(GENERATION_FILES)):
        path = root / name
        regular(path, root)
        inputs[name] = digest(path)
    cargo_home = canonical_directory(Path(env.get("CARGO_HOME", Path.home() / ".cargo")))
    configs = {cargo_home / name for name in ("config", "config.toml")}
    configs.update(parent / ".cargo" / name for parent in (root, *root.parents)
                   for name in ("config", "config.toml"))
    for path in sorted(configs):
        if path.exists() or path.is_symlink():
            regular(path, path.parent)
            config = tomllib.loads(path.read_text())
            build, configured_env = config.get("build", {}), config.get("env", {})
            require(type(build) is dict and type(configured_env) is dict, "unsupported_cargo_configuration")
            require(not any(build.get(key) for key in ("rustc", "rustdoc", "rustc-wrapper", "rustc-workspace-wrapper"))
                    and not any(configured_env.get(key) for key in INDIRECT_TOOLS), "unsupported_compiler_indirection")
            inputs[f"effective-config:{path}"] = digest(path)
    build_keys = BUILD_ENV | {key for key in env if key.startswith((
        "CARGO_PROFILE_", "CARGO_TARGET_", "CARGO_BUILD_", "RUST", "CC_", "CXX_", "AR_", "CFLAGS_", "CXXFLAGS_"))}
    domain = {
        "schema": SCHEMA, "rustc": rustc, "cargo": cargo,
        "image": [env["ImageOS"], env["ImageVersion"]],
        "workspace": str(root), "target": str(target), "cargo_home": str(cargo_home),
        "rustup_home": env.get("RUSTUP_HOME", str(Path.home() / ".rustup")),
        "environment": {key: env.get(key) for key in sorted(build_keys)}, "inputs": inputs,
    }
    return hashlib.sha256(canonical_json(domain)).hexdigest()


def registry_packages(metadata, target, cargo_home):
    require(type(metadata) is dict and Path(metadata.get("target_directory", "")) == target,
            "wrong_metadata_target")
    packages, members = metadata.get("packages"), metadata.get("workspace_members")
    require(type(packages) is list and type(members) is list and packages and members,
            "missing_package_inventory")
    selected, local_names = {}, set()
    for package in packages:
        package_id, name, version = package["id"], package["name"], package["version"]
        targets = package["targets"]
        require(type(targets) is list and targets, "missing_package_targets")
        if package.get("source") != SOURCE or package_id in members:
            local_names.add(name.replace("-", "_"))
            local_names.update(t["name"].replace("-", "_") for t in targets)
            continue
        require(package_id == f"{SOURCE}#{name}@{version}" and package_id not in selected,
                "ambiguous_registry_package")
        manifest = Path(package["manifest_path"])
        require(manifest.is_absolute() and manifest.resolve() == manifest
                and manifest.is_relative_to(cargo_home / "registry" / "src"),
                "unsupported_registry_source")
        selected[package_id] = package
    require(selected, "no_registry_dependencies")
    for package in selected.values():
        names = {package["name"].replace("-", "_")}
        names.update(t["name"].replace("-", "_") for t in package["targets"] if set(t["kind"]) & LIB_KINDS)
        require(not names & local_names, "workspace_registry_namespace_collision")
    return selected


def capture_cargo_messages(path, source=None, mirror=None):
    """Drain the native pipe through EOF even if optional storage becomes unusable."""
    source = sys.stdin.buffer if source is None else source
    mirror = sys.stdout.buffer if mirror is None else mirror
    output, reason, total = None, "", 0
    try:
        output = path.open("wb")
    except OSError:
        reason = "capture_open_failed"
    try:
        while chunk := source.read(65536):
            total += len(chunk)
            if mirror is not None:
                try:
                    if mirror.write(chunk) != len(chunk):
                        reason = reason or "capture_log_unavailable"
                        mirror = None
                except OSError:
                    reason = reason or "capture_log_unavailable"
                    mirror = None
            if output is not None and not reason:
                if total > CARGO_MESSAGES_LIMIT:
                    reason = "capture_byte_limit"
                else:
                    try:
                        if output.write(chunk) != len(chunk):
                            reason = "capture_short_write"
                    except OSError:
                        reason = "capture_write_failed"
        if output is not None:
            try:
                output.flush()
            except OSError:
                reason = reason or "capture_flush_failed"
    finally:
        if output is not None:
            try:
                output.close()
            except OSError:
                reason = reason or "capture_close_failed"
    if mirror is not None:
        try:
            mirror.flush()
        except OSError:
            reason = reason or "capture_log_unavailable"
    if reason:
        try:
            print(f"::warning::Cargo artifact messages unavailable: {reason}", file=sys.stderr)
        except OSError:
            pass
    return 1 if reason else 0


def cargo_messages(paths):
    messages = []
    for path in paths:
        require(path.is_file(), "missing_completed_native_capture")
        require(path.stat().st_size <= CARGO_MESSAGES_LIMIT, "cargo_messages_too_large")
        rows = []
        for line in path.read_bytes().splitlines():
            if line.startswith(b"{"):
                rows.append(unique_json(line))
        finished = [row for row in rows if row.get("reason") == "build-finished"]
        require(len(finished) == 1 and finished[0].get("success") is True, "incomplete_native_build")
        messages.extend(rows)
    return messages


def build_observations(paths):
    require(paths and len(paths) in BUILD_CAPTURE_COUNTS, "missing_build_observations")
    phases = []
    for path in paths:
        counts = {kind: {"fresh": 0, "rebuilt": 0} for kind in ("registry", "workspace", "other")}
        for row in cargo_messages([path]):
            if row.get("reason") != "compiler-artifact":
                continue
            package = row.get("package_id")
            require(type(package) is str and type(row.get("fresh")) is bool, "malformed_native_artifact_record")
            kind = "registry" if package.startswith(SOURCE + "#") else "workspace" if package.startswith("path+file://") else "other"
            counts[kind]["fresh" if row["fresh"] else "rebuilt"] += 1
        phases.append({"phase": path.name, "compiler_artifact_records": counts})
    return phases


def executable_footprint(root, paths):
    """Stat Cargo's recorded executable paths; do not discover or qualify an archive."""
    result = {"scope": "cargo_compiler_artifact_executable_fields", "status": "unavailable",
              "nextest_coverage": "not_assessed", "byte_semantics": "logical_size_once_per_unique_path"}
    try:
        require(paths and len(paths) in BUILD_CAPTURE_COUNTS, "missing_build_observations")
        root = canonical_directory(root)
        target = canonical_directory(root / "target")
        captures, executables, seen_captures = [], {}, set()
        for path in paths:
            capture = Path(os.path.abspath(path))
            before = regular(capture, capture.parent)
            require((before.st_dev, before.st_ino) not in seen_captures, "duplicate_build_capture")
            seen_captures.add((before.st_dev, before.st_ino))
            require(before.st_size <= CARGO_MESSAGES_LIMIT, "cargo_messages_too_large")
            raw = capture.read_bytes()
            # The shard producer emits only native Cargo JSON. Mixed tool output
            # can still support the existing counters, but not this exact census.
            require(raw and all(line.startswith(b"{") for line in raw.splitlines() if line),
                    "non_json_build_capture")
            rows = cargo_messages([capture])
            require(rows[-1].get("reason") == "build-finished", "records_after_build_finished")
            require(all(row.get("reason") in {"compiler-artifact", "compiler-message", "build-script-executed",
                                              "build-finished"} for row in rows), "unknown_cargo_record_kind")
            artifacts = [row for row in rows if row.get("reason") == "compiler-artifact"]
            require(artifacts, "empty_native_artifact_inventory")
            executable_records = 0
            for row in artifacts:
                require(type(row.get("package_id")) is str and type(row.get("fresh")) is bool,
                        "malformed_native_artifact_record")
                require("executable" in row, "missing_executable_field")
                name = row["executable"]
                if name is None:
                    continue
                require(type(name) is str and name and Path(name).is_absolute(), "invalid_executable_path")
                require(type(row.get("filenames")) is list and name in row["filenames"],
                        "executable_not_in_artifact_filenames")
                package, native_target, profile = row.get("package_id"), row.get("target"), row.get("profile")
                require(type(package) is str and package and type(native_target) is dict
                        and type(native_target.get("name")) is str and native_target["name"]
                        and type(native_target.get("kind")) is list and native_target["kind"]
                        and all(type(kind) is str and kind for kind in native_target["kind"])
                        and type(profile) is dict and type(profile.get("test")) is bool,
                        "incomplete_executable_identity")
                executable = Path(name)
                info = regular(executable, target)
                require(info.st_size > 0 and info.st_mode & 0o111, "empty_or_nonexecutable_artifact")
                relative = executable.relative_to(root).as_posix()
                observed = {"path": relative, "bytes": info.st_size, "package_id": package,
                            "target_name": native_target["name"], "target_kind": native_target["kind"],
                            "profile": profile}
                require(relative not in executables or executables[relative] == observed,
                        "conflicting_executable_identity_or_size")
                executables[relative] = observed
                require(len(executables) <= MEMBER_LIMIT, "executable_inventory_limit")
                executable_records += 1
            after = regular(capture, capture.parent)
            require((before.st_dev, before.st_ino, before.st_size, before.st_mtime_ns, before.st_ctime_ns)
                    == (after.st_dev, after.st_ino, after.st_size, after.st_mtime_ns, after.st_ctime_ns),
                    "build_capture_changed_during_census")
            captures.append({"phase": path.name, "sha256": hashlib.sha256(raw).hexdigest(),
                             "compiler_artifact_records": len(artifacts), "executable_records": executable_records})
        require(executables, "no_recorded_executables")
        result.update(status="measured", inventory="complete_for_recorded_executable_fields",
                      captures=captures, executable_paths=len(executables),
                      logical_bytes=sum(row["bytes"] for row in executables.values()),
                      executables=sorted(executables.values(), key=lambda row: (-row["bytes"], row["path"])))
    except (ValueError, KeyError, TypeError, AttributeError, OSError, RuntimeError) as error:
        # Preserve optional counters and native build status; no partial total
        # may masquerade as the complete observed executable path inventory.
        result["reason"] = str(error)
    return result


def select_members(target, metadata, messages, cargo_home):
    target = canonical_directory(target)
    packages = registry_packages(metadata, target, canonical_directory(cargo_home))
    selected = {}

    def add(path, owner):
        relative = path.relative_to(target).as_posix()
        relative_member(relative)
        regular(path, target)
        require(relative not in selected or selected[relative] == owner, "ambiguous_member_owner")
        selected[relative] = owner

    def directory(path, owner):
        require(path.is_dir() and path.resolve() == path, "missing_or_linked_unit_directory")
        for member in path.rglob("*"):
            require(not member.is_symlink(), "linked_unit_member")
            if not member.is_dir():
                add(member, owner)

    def unit(path, package, owner):
        # Cargo 1.100 keeps each unit's fingerprint, out and run state under
        # debug/build/<package>/<unit hash>/; there is no deps/.fingerprint split.
        require(path.parent == target / "debug" / "build" / package["name"], "outside_build_units")
        require(re.fullmatch(r"[0-9a-f]{16}", path.name), "unsupported_build_unit")
        directory(path, owner)
        return path.name

    def produced(filename):
        path = Path(filename)
        require(path.parent.name == "out", "unsupported_unit_output")
        return path

    for row in messages:
        owner = row.get("package_id")
        if owner not in packages:
            continue
        package = packages[owner]
        if row.get("reason") == "build-script-executed":
            out = Path(row["out_dir"])
            require(out.name == "out", "unsupported_build_output")
            unit(out.parent, package, owner)
        elif row.get("reason") == "compiler-artifact":
            artifact_target = row["target"]
            require(row.get("manifest_path") == package["manifest_path"]
                    and any(t["name"] == artifact_target["name"] and t["kind"] == artifact_target["kind"]
                        and t["src_path"] == artifact_target["src_path"] for t in package["targets"]),
                    "unknown_package_target")
            kinds = set(artifact_target["kind"])
            if kinds == {"custom-build"}:
                files = [produced(name) for name in row["filenames"]]
                require(files and all(path.name == "build_script_build" for path in files)
                        and len({path.parent for path in files}) == 1, "unsupported_build_executable")
                unit(files[0].parent.parent, package, owner)
            elif kinds <= LIB_KINDS and kinds and row.get("profile", {}).get("test") is False:
                name = artifact_target["name"].replace("-", "_")
                files = [produced(filename) for filename in row["filenames"]]
                require(files and len({path.parent for path in files}) == 1, "ambiguous_library_unit")
                hashes = set()
                for path in files:
                    match = re.fullmatch(r"(?:lib)?" + re.escape(name)
                                         + r"-([0-9a-f]{16})\.(?:rlib|rmeta|so|a)", path.name)
                    require(match is not None, "unsupported_library_unit")
                    hashes.add(match[1])
                require(len(hashes) == 1, "ambiguous_library_hash")
                require(unit(files[0].parent.parent, package, owner) == next(iter(hashes)),
                        "library_hash_outside_unit")
    require(selected and len(selected) <= MEMBER_LIMIT, "empty_or_oversized_member_inventory")
    return selected


def validate_producer(producer):
    require(type(producer) is dict and set(producer) == {"repository", "run_id", "run_attempt", "sha"}
            and producer["repository"] == NATIVE.REPOSITORY
            and NATIVE.positive(producer["run_id"]) and NATIVE.positive(producer["run_attempt"])
            and re.fullmatch(r"[0-9a-f]{40}", producer["sha"]), "invalid_seed_producer")


def snapshot(target, selected, key, producer, destination, deadline=None):
    validate_producer(producer)
    require(re.fullmatch(r"[0-9a-f]{64}", key), "invalid_compatibility_key")
    require(0 < len(selected) <= MEMBER_LIMIT, "empty_or_oversized_member_inventory")
    destination.mkdir(mode=0o700)
    total, members = 0, []
    deadline = deadline or time.monotonic() + PRODUCER_SECONDS
    archive = destination / "seed.tar.gz"
    try:
        with tarfile.open(archive, "w:gz", compresslevel=3, format=tarfile.PAX_FORMAT) as output:
            for name, owner in sorted(selected.items()):
                require(time.monotonic() < deadline, "producer_time_budget")
                relative_member(name)
                path = target / name
                before = regular(path, target)
                total += before.st_size
                require(total <= EXPANDED_LIMIT, "expanded_size_budget")
                record = {"path": name, "owner": owner, "size": before.st_size,
                          "mode": stat.S_IMODE(before.st_mode) & 0o777,
                          "mtime_ns": before.st_mtime_ns, "sha256": digest(path, deadline)}
                info = tarfile.TarInfo(name)
                info.size, info.mode, info.mtime = before.st_size, record["mode"], before.st_mtime
                with path.open("rb") as source:
                    output.addfile(info, source)
                after = regular(path, target)
                require((before.st_size, before.st_mtime_ns, before.st_ino)
                        == (after.st_size, after.st_mtime_ns, after.st_ino)
                        and digest(path, deadline) == record["sha256"], "source_changed_during_snapshot")
                members.append(record)
                require(archive.stat().st_size <= ARCHIVE_LIMIT, "compressed_size_budget")
            # Include all TAR headers, PAX records, padding and end records in
            # the expanded cap, not only the regular payload declared below.
            tar_bytes = ((output.fileobj.tell() + 1024 + 10239) // 10240) * 10240
            require(tar_bytes <= EXPANDED_LIMIT, "expanded_tar_budget")
        manifest = {"schema": SCHEMA, "compatibility": key, "producer": producer,
                    "expanded_bytes": total, "tar_bytes": tar_bytes, "members": members}
        raw = canonical_json(manifest)
        require(len(raw) <= MANIFEST_LIMIT
                and archive.stat().st_size + len(raw) + ZIP_ENVELOPE_LIMIT <= ARCHIVE_LIMIT
                and time.monotonic() < deadline, "producer_output_budget")
        (destination / "manifest.json").write_bytes(raw)
        return manifest
    except BaseException:
        shutil.rmtree(destination)
        raise


def validate_manifest(raw, key, producer):
    require(len(raw) <= MANIFEST_LIMIT, "manifest_size_budget")
    manifest = unique_json(raw)
    require(type(manifest) is dict and set(manifest) == {
        "schema", "compatibility", "producer", "expanded_bytes", "tar_bytes", "members"}
        and manifest["schema"] == SCHEMA and manifest["compatibility"] == key
        and manifest["producer"] == producer, "seed_identity_mismatch")
    validate_producer(manifest["producer"])
    rows = manifest["members"]
    require(type(rows) is list and 0 < len(rows) <= MEMBER_LIMIT, "member_count_budget")
    inventory, total = {}, 0
    for row in rows:
        require(type(row) is dict and set(row) == {"path", "owner", "size", "mode", "mtime_ns", "sha256"},
                "malformed_member_record")
        name = row["path"]
        relative_member(name)
        require(name not in inventory, "duplicate_member")
        require(type(row["owner"]) is str
                and re.fullmatch(re.escape(SOURCE) + r"#[A-Za-z0-9_-]+@[A-Za-z0-9_.+-]+", row["owner"]),
                "nonregistry_member_owner")
        require(type(row["size"]) is int and 0 <= row["size"] <= EXPANDED_LIMIT
                and type(row["mode"]) is int and 0 <= row["mode"] <= 0o777
                and type(row["mtime_ns"]) is int and 0 <= row["mtime_ns"] < 2**63
                and type(row["sha256"]) is str
                and re.fullmatch(r"[0-9a-f]{64}", row["sha256"]), "invalid_member_attributes")
        total += row["size"]
        require(total <= EXPANDED_LIMIT, "expanded_size_budget")
        inventory[name] = row
    require(type(manifest["expanded_bytes"]) is int and total == manifest["expanded_bytes"],
            "expanded_size_mismatch")
    require(type(manifest["tar_bytes"]) is int and total <= manifest["tar_bytes"] <= EXPANDED_LIMIT
            and manifest["tar_bytes"] <= total + len(inventory) * 4096 + 10240, "expanded_tar_budget")
    return inventory


class TarReader:
    """Bound decompression before parsing any metadata or allocating a member."""

    def __init__(self, stream, limit, deadline):
        self.stream, self.limit, self.deadline, self.total = stream, limit, deadline, 0

    def read(self, size):
        require_time_budget(self.deadline, "extraction_time_budget")
        data = self.stream.read(min(size, self.limit - self.total + 1))
        self.total += len(data)
        require(self.total <= self.limit, "expanded_tar_budget")
        require_time_budget(self.deadline, "extraction_time_budget")
        return data

    def exact(self, size):
        data = self.read(size)
        require(len(data) == size, "truncated_tar_stream")
        return data


def pax_fields(raw):
    # Only the producer's UTF-8 path and fractional timestamp records exist in
    # this protocol. In particular, no global, sparse or chained GNU metadata
    # reaches tarfile's recursive metadata/payload processors.
    fields = {}
    while raw:
        length, separator, _ = raw.partition(b" ")
        require(separator and re.fullmatch(rb"[1-9][0-9]{0,3}", length), "malformed_pax_length")
        count = int(length)
        require(len(length) + 3 < count <= len(raw), "malformed_pax_record")
        record = raw[len(length) + 1:count]
        name, separator, value = record[:-1].partition(b"=")
        require(record.endswith(b"\n") and separator and name in {b"path", b"mtime"}
                and name not in fields, "unsupported_pax_field")
        if name == b"mtime":
            require(len(value) <= 40 and re.fullmatch(rb"[0-9]+(?:\.[0-9]+)?", value), "unsupported_pax_time")
        fields[name] = value.decode("utf-8")
        raw = raw[count:]
    return fields


def extract_payload(archive, raw_manifest, key, producer, destination, deadline=None):
    inventory = validate_manifest(raw_manifest, key, producer)
    require(archive.stat().st_size <= ARCHIVE_LIMIT, "compressed_size_budget")
    tar_bytes = unique_json(raw_manifest)["tar_bytes"]
    deadline = time.monotonic() + READER_SECONDS if deadline is None else deadline
    destination.mkdir(mode=0o700)
    seen = set()
    try:
        with gzip.open(archive, "rb") as stream:
            source = TarReader(stream, tar_bytes, deadline)
            while True:
                header = source.exact(512)
                if header == b"\0" * 512:
                    require(source.exact(512) == b"\0" * 512, "missing_tar_end")
                    while padding := source.read(65536):
                        require(not padding.strip(b"\0"), "nonzero_tar_trailer")
                    require(source.total == tar_bytes, "tar_size_mismatch")
                    break
                member = tarfile.TarInfo.frombuf(header, "utf-8", "strict")
                if member.type == tarfile.XHDTYPE:
                    require(0 < member.size <= PAX_LIMIT, "pax_header_budget")
                    fields = pax_fields(source.exact(member.size))
                    require(not source.exact(-member.size % 512).strip(b"\0"), "nonzero_tar_padding")
                    member = tarfile.TarInfo.frombuf(source.exact(512), "utf-8", "strict")
                    if b"path" in fields:
                        member.name = fields[b"path"]
                require(member.name in inventory and member.name not in seen and member.isreg()
                        and member.type in {tarfile.REGTYPE, tarfile.AREGTYPE}
                        and not member.linkname, "unexpected_or_nonregular_tar_member")
                row = inventory[member.name]
                require(member.size == row["size"] and member.mode == row["mode"], "tar_metadata_mismatch")
                path = destination / relative_member(member.name)
                path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
                value, remaining = hashlib.sha256(), member.size
                with path.open("xb") as output:
                    while remaining:
                        chunk = source.exact(min(remaining, 1024 * 1024))
                        output.write(chunk)
                        value.update(chunk)
                        remaining -= len(chunk)
                require(not source.exact(-member.size % 512).strip(b"\0"), "nonzero_tar_padding")
                require(path.stat().st_size == row["size"] and value.hexdigest() == row["sha256"], "member_digest_mismatch")
                path.chmod(row["mode"])
                os.utime(path, ns=(row["mtime_ns"], row["mtime_ns"]))
                seen.add(member.name)
        require(seen == set(inventory), "missing_tar_member")
        return inventory
    except BaseException:
        shutil.rmtree(destination)
        raise


def promote_without_replacement(staging, target):
    # Linux renameat2 supplies the atomic no-replacement property that a separate
    # exists()/rename() pair cannot provide. Unsupported hosts cold-fall-back.
    require(staging.parent == target.parent and staging.resolve() == staging, "invalid_promotion_source")
    libc = ctypes.CDLL(None, use_errno=True)
    rename = getattr(libc, "renameat2", None)
    require(rename is not None, "atomic_promotion_unavailable")
    rename.argtypes = [ctypes.c_int, ctypes.c_char_p, ctypes.c_int, ctypes.c_char_p, ctypes.c_uint]
    rename.restype = ctypes.c_int
    if rename(-100, os.fsencode(staging), -100, os.fsencode(target), 1) != 0:
        error = ctypes.get_errno()
        if error == errno.EEXIST:
            raise ValueError("target_appeared_before_promotion")
        raise OSError(error, "atomic_promotion_failed")


def landed_native(api, sha):
    """Add historical ancestry to the existing native judgment, never to observe()."""
    require(re.fullmatch(r"[0-9a-f]{40}", sha), "invalid_producer_sha")
    reference = api.get("git/ref/heads/main")
    anchor = reference.get("object", {}).get("sha")
    require(type(anchor) is str and re.fullmatch(r"[0-9a-f]{40}", anchor), "missing_main_anchor")
    NATIVE.current_main(api, anchor)
    comparison = api.get(f"compare/{sha}...{anchor}?per_page=1")
    require(comparison.get("status") in {"ahead", "identical"}
            and comparison.get("base_commit", {}).get("sha") == sha
            and comparison.get("merge_base_commit", {}).get("sha") == sha,
            "producer_not_landed_ancestor")
    selected = NATIVE.inventory(api, sha)
    identity = NATIVE.run_identity(selected, sha)
    run = api.get(f"actions/runs/{selected['id']}")
    require(NATIVE.run_identity(run, sha) == identity, "native_run_changed")
    jobs = NATIVE.job_inventory(api, run, sha)
    result = NATIVE.native_result(api, run, jobs, sha)
    verdict, _ = NATIVE.judge(run, jobs, result)
    # The native judge verifies the complete selected Rust layout, including
    # packed partition controls. A green docs-only route still cannot seed Rust.
    rust_producer = NATIVE.SHARDS <= set(jobs) or NATIVE.PACKED in jobs
    require(verdict == "green" and rust_producer, "producer_not_qualified_shards")
    require(NATIVE.run_identity(api.get(f"actions/runs/{run['id']}"), sha) == identity
            and NATIVE.run_identity(NATIVE.inventory(api, sha), sha) == identity,
            "native_attempt_superseded")
    NATIVE.current_main(api, anchor)
    return run, anchor


def artifact_name(key):
    require(re.fullmatch(r"[0-9a-f]{64}", key), "invalid_compatibility_key")
    return f"{SCHEMA}-{key}"


def recent_main_hint(api):
    # This bounded inventory only avoids spending the full native-validation
    # budget on unlanded uploads. Membership never authorizes a restore.
    reference = api.get("git/ref/heads/main")
    anchor = reference.get("object", {}).get("sha")
    require(type(anchor) is str and re.fullmatch(r"[0-9a-f]{40}", anchor), "missing_main_hint_anchor")
    NATIVE.current_main(api, anchor)
    rows = api.get(f"commits?sha={anchor}&per_page=100&page=1")
    require(type(rows) is list and 0 < len(rows) <= 100
            and all(type(row) is dict and type(row.get("sha")) is str
                    and re.fullmatch(r"[0-9a-f]{40}", row["sha"]) for row in rows),
            "malformed_main_discovery_hint")
    values = {row["sha"] for row in rows}
    require(rows[0]["sha"] == anchor and len(values) == len(rows), "stale_or_ambiguous_main_hint")
    NATIVE.current_main(api, anchor)
    return values


def eligible_artifact(api, key):
    # Discovery is bounded and deliberately nonauthoritative. Any chosen object
    # must independently pass the complete native producer checks below.
    payload = api.get(f"actions/artifacts?name={artifact_name(key)}&per_page=20&page=1")
    rows = payload.get("artifacts")
    require(type(rows) is list and len(rows) <= 20 and all(type(row) is dict for row in rows),
            "malformed_artifact_locators")
    require(rows, "no_eligible_seed")
    hinted = recent_main_hint(api)
    candidates = [row for row in rows if type(row.get("workflow_run")) is dict
                  and type(row["workflow_run"].get("head_sha")) is str
                  and row["workflow_run"]["head_sha"] in hinted]
    require(candidates, "no_recent_landed_seed_hint")
    seen = set()
    failures = []
    for artifact in candidates[:3]:
        try:
            artifact_id = artifact["id"]
            require(NATIVE.positive(artifact_id) and artifact_id not in seen, "duplicate_artifact_locator")
            seen.add(artifact_id)
            require(artifact.get("name") == artifact_name(key) and artifact.get("expired") is False
                    and type(artifact.get("size_in_bytes")) is int
                    and 0 < artifact["size_in_bytes"] <= ARCHIVE_LIMIT
                    and re.fullmatch(r"sha256:[0-9a-f]{64}", artifact.get("digest") or ""),
                    "unsupported_artifact_locator")
            producer = artifact["workflow_run"]
            run, anchor = landed_native(api, producer["head_sha"])
            require(run["run_attempt"] == 1, "producer_attempt_not_initial")
            require(producer.get("id") == run["id"]
                    and producer.get("repository_id") == NATIVE.REPOSITORY_ID
                    and producer.get("head_repository_id") == NATIVE.REPOSITORY_ID,
                    "wrong_artifact_producer")
            require(api.get(f"actions/artifacts/{artifact_id}") == artifact, "artifact_metadata_changed")
            return artifact, run, anchor
        except (ValueError, NATIVE.Unknown, KeyError, TypeError, AttributeError) as error:
            failures.append(str(error))
    raise ValueError("no_eligible_seed:" + ",".join(failures))


def seed_production_reason(api, key, previous):
    rejected = previous.get("rejected_artifact")
    if rejected is not None:
        require(type(rejected) is dict and set(rejected) == {"id", "digest"}
                and NATIVE.positive(rejected["id"])
                and re.fullmatch(r"sha256:[0-9a-f]{64}", rejected["digest"] or ""),
                "malformed_rejected_artifact")
        # Neither this locator nor another metadata-only match establishes a
        # usable payload. Allow a bounded replacement after the actual refusal,
        # even if a valid concurrent seed appeared; disclose that extra work.
        return "replace_rejected_payload"
    try:
        eligible_artifact(api, key)
    except (ValueError, NATIVE.Unknown, KeyError, TypeError, AttributeError):
        return "no_qualified_seed_metadata"
    raise ValueError("compatible_seed_arrived_before_snapshot")


def zip_directory_preflight(path):
    # ZipFile eagerly builds its directory inventory. Bound that allocation
    # before constructing it; this producer has exactly two short ASCII names,
    # no archive comment, and ordinary or fixed-size ZIP64 end records.
    size = path.stat().st_size
    require(size >= 22, "missing_zip_directory")
    end = size - 22
    with path.open("rb") as source:
        source.seek(end)
        footer = source.read(22)
        require(len(footer) == 22, "missing_zip_directory")
        magic, disk, directory_disk, disk_entries, entries, length, offset, comment = struct.unpack(
            "<4s4H2LH", footer)
        require(magic == b"PK\x05\x06" and disk == directory_disk == comment == 0,
                "unsupported_zip_directory")
        source.seek(max(0, end - 20))
        locator = source.read(20)
        if locator[:4] == b"PK\x06\x07":
            _, locator_disk, record_offset, disks = struct.unpack("<4sLQL", locator)
            require(locator_disk == 0 and disks == 1 and record_offset + 56 == end - 20,
                    "unsupported_zip64_locator")
            source.seek(record_offset)
            record = source.read(56)
            require(len(record) == 56, "missing_zip64_directory")
            (magic, record_size, _, _, disk, directory_disk,
             disk_entries64, entries64, length64, offset64) = struct.unpack("<4sQ2H2L4Q", record)
            require(magic == b"PK\x06\x06" and record_size == 44 and disk == directory_disk == 0
                    and disk_entries in {disk_entries64, 0xFFFF} and entries in {entries64, 0xFFFF}
                    and length in {length64, 0xFFFFFFFF} and offset in {offset64, 0xFFFFFFFF},
                    "unsupported_zip64_directory")
            disk_entries, entries, length, offset = disk_entries64, entries64, length64, offset64
            end = record_offset
    require(disk_entries == entries == 2 and 0 < length <= ZIP_DIRECTORY_LIMIT
            and offset + length == end, "zip_directory_budget")


def unpack_download(download, artifact, key, producer, staging, scratch, deadline):
    require(download.stat().st_size <= ARCHIVE_LIMIT
            and "sha256:" + digest(download, deadline) == artifact["digest"], "artifact_digest_mismatch")
    zip_directory_preflight(download)
    with zipfile.ZipFile(download) as incoming:
        members = incoming.infolist()
        require(len(members) == 2 and {row.filename for row in members} == {"seed.tar.gz", "manifest.json"},
                "unexpected_zip_members")
        for row in members:
            require(stat.S_IFMT(row.external_attr >> 16) in {0, stat.S_IFREG}
                    and not row.is_dir() and not row.flag_bits & 1
                    and row.compress_type in {zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED}
                    and 0 < row.file_size <= (MANIFEST_LIMIT if row.filename == "manifest.json" else ARCHIVE_LIMIT),
                    "unsafe_zip_member")
        raw = incoming.read("manifest.json")
        validate_manifest(raw, key, producer)
        archive = scratch / "seed.tar.gz"
        with incoming.open("seed.tar.gz") as source, archive.open("xb") as output:
            total = 0
            while chunk := source.read(1024 * 1024):
                total += len(chunk)
                require(total <= ARCHIVE_LIMIT, "compressed_size_budget")
                require_time_budget(deadline, "extraction_time_budget")
                output.write(chunk)
        return extract_payload(archive, raw, key, producer, staging, deadline)


def download_artifact(artifact, destination, deadline):
    remaining = deadline - time.monotonic()
    require(remaining > 0, "reader_time_budget")

    def limit_child():
        resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
        resource.setrlimit(resource.RLIMIT_FSIZE, (ARCHIVE_LIMIT, ARCHIVE_LIMIT))

    with destination.open("xb") as output:
        result = subprocess.run([
            "gh", "api", "--hostname", "github.com", "--method", "GET",
            f"repos/{NATIVE.REPOSITORY}/actions/artifacts/{artifact['id']}/zip",
        ], stdout=output, stderr=subprocess.PIPE, check=False, timeout=remaining,
            preexec_fn=limit_child)
    require(result.returncode == 0, "artifact_download_failed")
    require(destination.stat().st_size <= ARCHIVE_LIMIT, "compressed_size_budget")


def restore(root, key, api, runner_temp, downloader=None):
    target = root / "target"
    require(not target.exists() and not target.is_symlink(), "existing_target_preserved")
    artifact, run, anchor = eligible_artifact(api, key)
    producer = {"repository": NATIVE.REPOSITORY, "run_id": run["id"],
                "run_attempt": run["run_attempt"], "sha": run["head_sha"]}
    deadline = getattr(api, "deadline", time.monotonic() + READER_SECONDS)
    with tempfile.TemporaryDirectory(prefix="ripr-dep-download-", dir=runner_temp) as temporary:
        scratch = Path(temporary)
        download = scratch / "artifact.zip"
        if downloader is not None:
            downloader(artifact, download)
        else:
            download_artifact(artifact, download, deadline)
        staging = Path(tempfile.mkdtemp(prefix=".ripr-dep-stage-", dir=root))
        staging.rmdir()  # extract_payload creates the fresh directory exclusively.
        try:
            try:
                inventory = unpack_download(download, artifact, key, producer, staging, scratch, deadline)
            except (SeedValidationError, json.JSONDecodeError, UnicodeError, EOFError,
                    gzip.BadGzipFile, zipfile.BadZipFile, tarfile.TarError,
                    zlib.error, NotImplementedError) as error:
                raise SeedPayloadRejected(str(error), artifact) from error
            require(api.get(f"actions/artifacts/{artifact['id']}") == artifact, "artifact_changed_after_download")
            current, current_anchor = landed_native(api, producer["sha"])
            identity_matches = NATIVE.run_identity(current, producer["sha"]) == NATIVE.run_identity(run, producer["sha"])
            if not identity_matches or current_anchor != anchor:
                raise SeedProducerSuperseded(artifact["id"], producer["run_id"], anchor, current_anchor, identity_matches)
            promote_without_replacement(staging, target)
            return {"status": "hit", "artifact_id": artifact["id"], "artifact_digest": artifact["digest"],
                    "producer": producer, "main_anchor": anchor, "members": len(inventory),
                    "expanded_bytes": sum(row["size"] for row in inventory.values())}
        finally:
            if staging.exists():
                shutil.rmtree(staging)


def api_reader():
    api = NATIVE.GitHub()
    api.deadline = min(api.deadline, time.monotonic() + READER_SECONDS)
    return api


def write_receipt(path, receipt):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(canonical_json(receipt) + b"\n")
    print(json.dumps(receipt, sort_keys=True))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("operation", choices=("restore", "snapshot", "report", "capture"))
    parser.add_argument("--root", type=Path, default=Path.cwd())
    parser.add_argument("--receipt", type=Path)
    parser.add_argument("--capture-output", type=Path)
    parser.add_argument("--read-receipt", type=Path)
    parser.add_argument("--messages", nargs="+", type=Path)
    args = parser.parse_args()
    if args.operation == "capture":
        if args.capture_output is None:
            parser.error("capture requires --capture-output")
        return capture_cargo_messages(args.capture_output)
    if args.receipt is None:
        parser.error("restore, snapshot and report require --receipt")
    started = time.monotonic()
    receipt = {"schema": SCHEMA, "operation": args.operation, "status": "miss", "reason": "not_attempted"}
    if args.operation == "report":
        try:
            receipt.update(status="reported", reason="native_compiler_artifact_records",
                           phases=build_observations(args.messages))
        except (ValueError, KeyError, TypeError, OSError) as error:
            receipt.update(status="unavailable", reason=str(error))
        receipt["executable_footprint"] = executable_footprint(args.root, args.messages)
        receipt["elapsed_seconds"] = round(time.monotonic() - started, 3)
        write_receipt(args.receipt, receipt)
        return 0
    try:
        root = canonical_directory(args.root)
        runner_temp = canonical_directory(Path(os.environ["RUNNER_TEMP"]))
        key = compatibility(root)
        receipt["compatibility"] = key
        if args.operation == "restore":
            receipt.update(restore(root, key, api_reader(), runner_temp), reason="validated_landed_dependency_seed")
        else:
            require(os.environ.get("GITHUB_EVENT_NAME") == "merge_group"
                    and os.environ.get("GITHUB_REPOSITORY") == NATIVE.REPOSITORY
                    and os.environ.get("GITHUB_RUN_ATTEMPT") == "1"
                    and os.environ.get("RIPR_SEED_SHARD") == "1", "not_selected_seed_producer")
            require(args.read_receipt is not None and args.messages, "missing_producer_inputs")
            previous = unique_json(args.read_receipt.read_bytes())
            require(previous.get("schema") == SCHEMA and previous.get("operation") == "restore"
                    and previous.get("compatibility") == key and previous.get("status") == "miss"
                    and previous.get("reason") != "existing_target_preserved", "reader_did_not_select_cold_build")
            receipt["production_selection"] = seed_production_reason(api_reader(), key, previous)
            sha = command(["git", "rev-parse", "HEAD"], root).decode().strip()
            require(sha == os.environ.get("GITHUB_SHA"), "wrong_producer_checkout")
            producer = {"repository": NATIVE.REPOSITORY, "run_id": int(os.environ["GITHUB_RUN_ID"]),
                        "run_attempt": 1, "sha": sha}
            metadata = unique_json(command(["cargo", "metadata", "--locked", "--offline",
                                            "--format-version", "1", "--filter-platform", "x86_64-unknown-linux-gnu"], root))
            target = root / "target"
            cargo_home = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo"))
            selected = select_members(target, metadata, cargo_messages(args.messages), cargo_home)
            staging = Path(tempfile.mkdtemp(prefix="ripr-dep-upload-", dir=runner_temp))
            staging.rmdir()
            manifest = snapshot(target, selected, key, producer, staging, started + PRODUCER_SECONDS)
            receipt.update(status="produced", reason="frozen_registry_dependencies", producer=producer,
                           members=len(selected), expanded_bytes=manifest["expanded_bytes"],
                           compressed_bytes=(staging / "seed.tar.gz").stat().st_size,
                           directory=str(staging), artifact_name=artifact_name(key))
            with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as output:
                output.write(f"directory={staging}\nartifact-name={artifact_name(key)}\n")
    except (ValueError, NATIVE.Unknown, KeyError, TypeError, AttributeError, OSError, EOFError,
            subprocess.SubprocessError, zipfile.BadZipFile, tarfile.TarError) as error:
        receipt.update(status="miss" if args.operation == "restore" else "not_produced", reason=str(error))
        if isinstance(error, SeedPayloadRejected):
            receipt["rejected_artifact"] = error.artifact
        elif isinstance(error, SeedProducerSuperseded):
            receipt["producer_recheck"] = error.recheck
    receipt["elapsed_seconds"] = round(time.monotonic() - started, 3)
    write_receipt(args.receipt, receipt)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
