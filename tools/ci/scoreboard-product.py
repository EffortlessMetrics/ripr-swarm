#!/usr/bin/env python3
"""Same-job workspace-test product for named scoreboard and debug pilot fixtures (#14640).

This selects the ordinary required workspace-test producer, not an equivalent
package-native Cargo graph. Guide help keeps its separate six-consumer scope.
Only the immutable byte/source custody primitives are shared with that owner.
"""
import argparse
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import re
import stat
import sys
import uuid

SPEC = importlib.util.spec_from_file_location("scoreboard_native_custody",
                                             Path(__file__).with_name("guide-help.py"))
CUSTODY = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(CUSTODY)
require = CUSTODY.require
SCHEMA = "ripr-scoreboard-product/v1"
BINARY = "xtask::bin/xtask"
CASES = {
    "private-pin": ("reports::dx_scoreboard::tests::consumer_checkout::"
                    "measured_consumers_use_the_private_pin_and_preserve_the_cached_source"),
    "draft-mode": ("reports::dx_scoreboard::tests::"
                   "a_non_draft_checkout_config_still_produces_a_draft_warm_check_sample"),
    "release-pilot-debug": ("reports::release::tests::packaged_pilot_step_passes_when_"
                            "the_packet_bound_really_fires_and_fails_on_a_seam_limit"),
}
INPUTS = ("Cargo.lock", ".config/nextest.toml", ".github/workflows/rust-gates.yml",
          ".github/workflows/rust-test-shards.yml")
INPUT_HEADER = "input_blobs (Cargo.lock, nextest.toml, rust-gates.yml, rust-test-shards.yml):"
PRODUCER = [
    "cargo test --no-run --locked --workspace --exclude xtask --message-format=json-render-diagnostics",
    "cargo test --no-run --locked --workspace --message-format=json-render-diagnostics",
]


def supported(root):
    if (sys.platform != "linux" or os.environ.get("GITHUB_ACTIONS") != "true"
            or os.environ.get("RIPR_SCOREBOARD_PREPARED_PRODUCT") != "1"
            or os.environ.get("RIPR_FIXTURE_BINARY_ISOLATE") == "1"):
        return False
    target = Path(os.environ.get("CARGO_TARGET_DIR", str(root / "target")))
    if not target.is_absolute():
        return False
    if target.resolve() != root / "target":
        return False
    if any(os.environ.get(key) for key in
           CUSTODY.INDIRECT_COMPILER + CUSTODY.FLAGS +
           ("CARGO_BUILD_TARGET", "CARGO_BUILD_BUILD_DIR")):
        return False
    if any(key.startswith("CARGO_TARGET_") and
           key.endswith(("_RUSTFLAGS", "_LINKER", "_RUNNER")) and value
           for key, value in os.environ.items()):
        return False
    return (os.environ.get("CARGO_PROFILE_DEV_DEBUG") == "0"
            and os.environ.get("CARGO_PROFILE_TEST_DEBUG", "0") == "0"
            and not any(key.startswith("CARGO_PROFILE_") and key not in
                        ("CARGO_PROFILE_DEV_DEBUG", "CARGO_PROFILE_TEST_DEBUG")
                        for key in os.environ))


def directory():
    parent = CUSTODY.owned_directory().parent
    path = parent / "ripr-scoreboard-product"
    require(not path.is_symlink() and (not path.exists() or path.is_dir()),
            "scoreboard custody directory is not an owned directory")
    return path


def bounded_text(path, limit):
    require(path.is_file() and not path.is_symlink(), "missing regular native input")
    require(path.stat().st_size <= limit, "oversized native input")
    text = path.read_text(encoding="utf-8")
    require(text.endswith("\n"), "truncated native input")
    return text


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        require(key not in result, "duplicate JSON field")
        result[key] = value
    return result


RECORD_LIMIT = 65536


def read_record(path):
    # One bounded read: the bytes checked are the bytes parsed.
    try:
        descriptor = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    except OSError:
        require(False, "missing regular custody record")
    with os.fdopen(descriptor, "rb") as stream:
        require(stat.S_ISREG(os.fstat(stream.fileno()).st_mode),
                "missing regular custody record")
        data = stream.read(RECORD_LIMIT + 1)
    require(len(data) <= RECORD_LIMIT, "oversized custody record")
    value = json.loads(data.decode("utf-8"), object_pairs_hook=unique_object)
    require(isinstance(value, dict), "custody record is not an object")
    return value


def capture_rows(path):
    rows = [json.loads(line, object_pairs_hook=unique_object)
            for line in bounded_text(path, 16 * 1024 * 1024).splitlines() if line.strip()]
    require(rows and all(isinstance(row, dict) for row in rows), "invalid native capture row")
    require(rows[-1].get("reason") == "build-finished"
            and rows[-1].get("success") is True
            and sum(row.get("reason") == "build-finished" for row in rows) == 1,
            "workspace producer is incomplete")
    return rows


def harness_artifact(root):
    capture = root / "target/nextest/ci/build-metrics/workspace.artifacts.jsonl"
    rows = capture_rows(capture)
    selected = [row for row in rows if row.get("reason") == "compiler-artifact"
                and row.get("target", {}).get("name") == "xtask"
                and row.get("target", {}).get("kind") == ["bin"]
                and row.get("profile", {}).get("test") is True]
    require(len(selected) == 1, "missing or ambiguous native scoreboard harness")
    row = selected[0]
    require(type(row.get("fresh")) is bool, "missing native harness freshness observation")
    require(row.get("manifest_path") == str(root / "xtask/Cargo.toml")
            and row["target"].get("src_path") == str(root / "xtask/src/main.rs")
            and row["target"].get("crate_types") == ["bin"],
            "foreign scoreboard harness")
    package = CUSTODY.tomllib.loads((root / "xtask/Cargo.toml").read_text())["package"]
    require(row.get("package_id") == "path+" + (root / "xtask").as_uri() + "#" + package["version"],
            "foreign scoreboard package")
    require(row.get("features") == ["automation", "default", "policy", "product", "resident-session"]
            and json.dumps(row.get("profile"), sort_keys=True) ==
            json.dumps({**CUSTODY.PROFILE, "test": True}, sort_keys=True),
            "unsupported scoreboard harness features or profile")
    path = Path(row.get("executable") or "")
    unit = path.name.removeprefix("xtask-")
    debug = root / "target/debug"
    require(re.fullmatch(r"[0-9a-f]{16}", unit) and path.name == "xtask-" + unit
            and path.parent in (debug / "deps", debug / "build/xtask" / unit / "out")
            and path.is_absolute() and path.resolve() == path
            and row["executable"] == str(path) and row.get("filenames") == [str(path)],
            "foreign scoreboard harness path")
    require(path.is_file() and not path.is_symlink() and os.access(path, os.X_OK)
            and 0 < path.stat().st_size <= 1024 * 1024 * 1024,
            "missing bounded scoreboard harness")
    return {"path": str(path), "sha256": CUSTODY.sha256(path),
            "capture_sha256": CUSTODY.sha256(capture), "artifact": row}


def native_binding(root):
    private = CUSTODY.owned_directory()
    manifest_path = private / "manifest.json"
    if not manifest_path.exists():
        return None
    read_record(manifest_path)
    read_record(private / "state.json")
    before = CUSTODY.sha256(manifest_path)
    executable = CUSTODY.verify(root, private)
    manifest = read_record(manifest_path)
    require(CUSTODY.sha256(manifest_path) == before, "native custody changed during selection")
    require(executable is not None, "missing selected native product")
    runner = os.environ.get("RUNNER_NAME", "")
    require(bool(runner) and len(runner) <= 200 and "\n" not in runner, "missing native runner")
    return {"manifest_sha256": before, "executable": str(executable),
            "executable_sha256": manifest["executable_sha256"],
            "context": manifest["context"], "runner": runner}


def capture_binding(root):
    paths = [root / f"target/nextest/ci/build-metrics/{phase}.artifacts.jsonl"
             for phase in ("without-xtask", "workspace")]
    for path, command in zip(paths, PRODUCER):
        capture_rows(path)
        phase = path.name.removesuffix(".artifacts.jsonl")
        lines = bounded_text(path.with_name(phase + ".txt"), 8192).splitlines()
        require([line.removeprefix("native_exit=") for line in lines
                 if line.startswith("native_exit=")] == ["0"]
                and [line.removeprefix("command=").strip() for line in lines
                     if line.startswith("command=")] == [command],
                "native producer command or exit differs")
    artifacts = [CUSTODY.completed_artifact(root, phase, str(path)) for phase, path in
                 zip(("without-xtask", "workspace"), paths)]
    manifest = read_record(CUSTODY.owned_directory() / "manifest.json")
    require(artifacts == manifest["artifacts"], "native captures differ from frozen product")
    return [CUSTODY.sha256(path) for path in paths]


def freeze(root):
    owned = directory()
    owned.mkdir(mode=0o700, parents=False, exist_ok=True)
    for name in ("lease.json", "lease.json.new"):
        (owned / name).unlink(missing_ok=True)
    for consumer in CASES:
        path = root / f"target/nextest/ci/build-metrics/scoreboard-product-{consumer}.json"
        path.unlink(missing_ok=True)
        path.with_name(path.name + ".new").unlink(missing_ok=True)
    if not supported(root):
        return
    binding = native_binding(root)
    if binding is None:
        return
    # Re-read the completed native capture; no new Cargo or product copy.
    harness = harness_artifact(root)
    captures = capture_binding(root)
    require(binding == native_binding(root), "native product changed while authorizing fixtures")
    CUSTODY.write_json(owned / "lease.json",
                      {"schema": SCHEMA, "consumers": CASES, "producer": PRODUCER,
                       "binding": binding, "harness": harness, "captures": captures})
    print("scoreboard_product=authorized source=" + binding["context"]["head"])


def native_selection(root, binding, consumer):
    case = CASES[consumer]
    require(os.environ.get("NEXTEST_BINARY_ID") == BINARY
            and os.environ.get("NEXTEST_TEST_NAME") == case, "foreign Nextest consumer")
    run = os.environ.get("NEXTEST_RUN_ID", "")
    require(str(uuid.UUID(run)) == run, "invalid Nextest run identity")
    attempt = os.environ.get("NEXTEST_ATTEMPT", "")
    require(re.fullmatch(r"[1-9][0-9]*", attempt), "invalid Nextest attempt")
    text = bounded_text(root / "target/nextest/ci/run-context.txt", 16384)
    fields = {}
    for line in text.splitlines():
        key, separator, value = line.partition("=")
        if separator and re.fullmatch(r"[A-Za-z_][A-Za-z0-9_-]*", key):
            require(key not in fields, "duplicate native context field")
            fields[key] = value
    identity = binding["context"]["identity"]
    expected = {"repository": identity["GITHUB_REPOSITORY"],
                "checkout_sha": binding["context"]["head"],
                "run_id": identity["GITHUB_RUN_ID"], "run_attempt": identity["GITHUB_RUN_ATTEMPT"],
                "profile": "ci"}
    require(all(fields.get(key) == value for key, value in expected.items()),
            "foreign native test context")
    shard = fields.get("shard", "")
    require(shard in ("1/2", "2/2") and "nextest_exit" not in fields
            and "shards" not in fields and "verified_attempts" not in fields,
            "not a current running shard")
    require(fields.get("command") ==
            "cargo nextest run --workspace --profile ci --partition hash:" + shard,
            "wrong native test command")
    lines = text.splitlines()
    require(lines.count(INPUT_HEADER) == 1, "missing native input binding")
    actual = lines[lines.index(INPUT_HEADER) + 1:]
    expected_blobs = []
    for relative in INPUTS:
        data = (root / relative).read_bytes()
        expected_blobs.append(hashlib.sha1(
            f"blob {len(data)}\0".encode() + data, usedforsecurity=False).hexdigest())
    require(actual == expected_blobs, "wrong native input blobs")
    selected = bounded_text(root / f"target/nextest/ci/list-{shard[0]}.txt", 8 * 1024 * 1024)
    require(selected.splitlines().count(BINARY + " " + case) == 1,
            "consumer is missing or duplicated in the native partition")
    return {"binary_id": BINARY, "test": case, "nextest_run_id": run, "nextest_attempt": attempt,
            "repository": expected["repository"], "checkout_sha": expected["checkout_sha"],
            "run_id": expected["run_id"], "run_attempt": expected["run_attempt"], "shard": shard}


def observe(root, consumer, binding, context, lease_sha256):
    # Observation failure cannot change the fixture's product or assertions.
    record = {"schema": SCHEMA, "route": "native_workspace_product", "consumer": consumer,
              "executable_sha256": binding["executable_sha256"],
              "lease_sha256": lease_sha256, **context}
    try:
        path = root / f"target/nextest/ci/build-metrics/scoreboard-product-{consumer}.json"
        CUSTODY.write_json(path, record)
    except (OSError, ValueError):
        pass


def verify(root, consumer, test_executable):
    require(consumer in CASES, "consumer is outside the scoreboard lease")
    if not supported(root):
        return None
    lease_path = directory() / "lease.json"
    if not lease_path.exists() and not lease_path.is_symlink():
        return None
    lease = read_record(lease_path)
    require(lease.get("schema") == SCHEMA and lease.get("consumers") == CASES
            and lease.get("producer") == PRODUCER, "wrong scoreboard lease authority")
    binding = native_binding(root)
    require(binding is not None and lease.get("binding") == binding, "stale scoreboard lease")
    harness = harness_artifact(root)
    require(lease.get("harness") == harness, "changed native scoreboard harness")
    current = Path(test_executable)
    require(current.is_absolute() and str(current) == harness["path"],
            "foreign running scoreboard harness")
    require(lease.get("captures") == capture_binding(root), "native capture changed after selection")
    context = native_selection(root, binding, consumer)
    observe(root, consumer, binding, context, CUSTODY.sha256(lease_path))
    return Path(binding["executable"])


def report(root):
    records = []
    for consumer, case in CASES.items():
        path = root / f"target/nextest/ci/build-metrics/scoreboard-product-{consumer}.json"
        try:
            record = read_record(path)
            lease = directory() / "lease.json"
            current_lease = read_record(lease)
            require(record.get("schema") == SCHEMA and record.get("consumer") == consumer
                    and record.get("test") == case and record.get("binary_id") == BINARY
                    and record.get("route") == "native_workspace_product"
                    and record.get("lease_sha256") == CUSTODY.sha256(lease)
                    and record.get("executable_sha256") ==
                    current_lease["binding"]["executable_sha256"]
                    and record.get("repository") == os.environ.get("GITHUB_REPOSITORY")
                    and record.get("checkout_sha") == os.environ.get("GITHUB_SHA")
                    and record.get("run_id") == os.environ.get("GITHUB_RUN_ID")
                    and record.get("run_attempt") == os.environ.get("GITHUB_RUN_ATTEMPT"),
                    "foreign scoreboard observation")
            records.append(record)
        except (OSError, ValueError, KeyError, TypeError):
            records.append({"consumer": consumer, "route": "unavailable"})
    print(json.dumps({"schema": SCHEMA, "operation": "report", "records": records}, sort_keys=True))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("operation", choices=("freeze", "verify", "report"))
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[2])
    parser.add_argument("--consumer")
    parser.add_argument("--test-executable")
    args = parser.parse_args()
    root = args.root.resolve(strict=True)
    if args.operation == "report":
        report(root)
        return
    try:
        if args.operation == "freeze":
            freeze(root)
        else:
            require(args.consumer is not None and args.test_executable is not None,
                    "missing scoreboard consumer")
            selected = verify(root, args.consumer, args.test_executable)
            if selected is not None:
                print(selected)
    except (OSError, ValueError, KeyError, TypeError, CUSTODY.subprocess.SubprocessError) as error:
        print(f"scoreboard_product={args.operation}_refused reason={error}", file=sys.stderr)
        raise SystemExit(1) from error


if __name__ == "__main__":
    main()
