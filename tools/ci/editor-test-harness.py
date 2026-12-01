#!/usr/bin/env python3
"""Same-run native TEST xtask transport for the genuine editor fixture.

Only the selected Linux merge-group route exports this successful workspace
test producer. It is an explicit producer choice, not package-native unit
equivalence. The editor still builds its normal CLI, packages the extension,
round-trips the server ZIP and runs the actual fixture case in a fresh root.
"""
import argparse
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import re
import shlex
import shutil
import sys
import time
import zipfile


def module(name, filename):
    spec = importlib.util.spec_from_file_location(name, Path(__file__).with_name(filename))
    value = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(value)
    return value


CUSTODY = module("editor_source_custody", "guide-help.py")
TRANSPORT = module("editor_artifact_transport", "shard-verifier-artifact.py")
require = CUSTODY.require
SCHEMA = "ripr-editor-test-harness/v1"
CASE = ("tests::rust_corpus_projection::"
        "genuine_workspace_producer_preserves_current_corpus_and_native_bounded_projection")
FEATURES = ["automation", "default", "policy", "product"]
PRODUCER = (
    "cargo test --no-run --locked --workspace --exclude xtask --message-format=json-render-diagnostics",
    "cargo test --no-run --locked --workspace --message-format=json-render-diagnostics",
)
PHASES = ("without-xtask", "workspace")


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        require(key not in result, "duplicate JSON field")
        result[key] = value
    return result


def read_bytes(path, limit):
    require(path.is_file() and not path.is_symlink(), "missing regular handoff input")
    require(0 < path.stat().st_size <= limit, "handoff input outside byte bound")
    data = path.read_bytes()
    require(0 < len(data) <= limit and data.endswith(b"\n"), "truncated handoff input")
    return data


def record(path):
    value = json.loads(read_bytes(path, 16384), object_pairs_hook=unique_object)
    require(type(value) is dict, "handoff record is not an object")
    return value


def supported():
    return (sys.platform == "linux" and os.environ.get("GITHUB_ACTIONS") == "true"
            and os.environ.get("GITHUB_EVENT_NAME") == "merge_group")


def context(root):
    require(supported(), "handoff is outside the selected Linux merge-group route")
    require(not os.environ.get("CARGO_BUILD_BUILD_DIR"), "custom Cargo build directory")
    value = CUSTODY.source_context(root)
    # Reusable jobs have different GITHUB_JOB values. All source/compiler/config
    # and event/run fields stay exact; the producer job is recorded separately.
    value["identity"].pop("GITHUB_JOB")
    value["event_name"] = os.environ["GITHUB_EVENT_NAME"]
    value["runner_image"] = {name: os.environ.get(name) for name in
                             ("RUNNER_OS", "RUNNER_ARCH", "ImageOS", "ImageVersion")}
    require(value["runner_image"]["RUNNER_OS"] == "Linux"
            and all(type(item) is str and item for item in value["runner_image"].values()),
            "missing native runner image identity")
    return value


def expected_identity(value):
    identity = value["identity"]
    return TRANSPORT.identity(identity["GITHUB_REPOSITORY"], identity["GITHUB_RUN_ID"],
                              identity["GITHUB_RUN_ATTEMPT"], value["head"])


def directory(root):
    parent = Path(os.environ["RUNNER_TEMP"]).resolve(strict=True)
    require(parent.is_dir() and not parent.is_relative_to(root),
            "runner temporary directory must be outside checkout")
    path = parent / "ripr-editor-test-harness"
    require(not path.exists() and not path.is_symlink(), "handoff state already exists")
    path.mkdir(mode=0o700)
    return path


def prepare(root):
    require(os.environ.get("GITHUB_JOB") == "rust-test-shard", "wrong producer job")
    path = directory(root)
    CUSTODY.write_json(path / "state.json", {"schema": SCHEMA, "context": context(root)})
    print(json.dumps({"editor_harness": "source_bound", "checkout_sha": os.environ["GITHUB_SHA"]}))


def validate_artifact(root, row):
    require(type(row) is dict and row.get("reason") == "compiler-artifact", "wrong Cargo record")
    target = row.get("target", {})
    require(target.get("name") == "xtask" and target.get("kind") == ["bin"]
            and target.get("crate_types") == ["bin"]
            and target.get("src_path") == str(root / "xtask/src/main.rs"),
            "not the compiler-selected xtask test target")
    package = CUSTODY.tomllib.loads((root / "xtask/Cargo.toml").read_text())["package"]
    require(row.get("manifest_path") == str(root / "xtask/Cargo.toml")
            and row.get("package_id") == "path+" + (root / "xtask").as_uri() + "#" + package["version"],
            "foreign xtask package")
    require(row.get("features") == FEATURES and json.dumps(row.get("profile"), sort_keys=True)
            == json.dumps({**CUSTODY.PROFILE, "test": True}, sort_keys=True),
            "wrong harness features or test profile")
    require(type(row.get("fresh")) is bool, "missing native Cargo freshness observation")
    binary = Path(row.get("executable") or "")
    require(binary.is_absolute() and binary.parent == root / "target/debug/deps"
            and re.fullmatch(r"xtask-[0-9a-f]+", binary.name) is not None
            and row.get("filenames") == [str(binary)], "foreign compiler-selected executable")
    return binary


def captures(root):
    observations = []
    selected = []
    for phase, command in zip(PHASES, PRODUCER):
        path = root / f"target/nextest/ci/build-metrics/{phase}.artifacts.jsonl"
        data = read_bytes(path, 16 * 1024 * 1024)
        rows = [json.loads(line, object_pairs_hook=unique_object)
                for line in data.splitlines() if line.strip()]
        require(rows and all(type(row) is dict for row in rows), "invalid Cargo capture")
        require(rows[-1].get("reason") == "build-finished" and rows[-1].get("success") is True
                and sum(row.get("reason") == "build-finished" for row in rows) == 1,
                "incomplete native workspace producer")
        phase_bytes = read_bytes(path.with_name(phase + ".txt"), 8192)
        lines = phase_bytes.decode().splitlines()
        require([line for line in lines if line.startswith("native_exit=")] == ["native_exit=0"]
                and [shlex.split(line[8:]) for line in lines if line.startswith("command=")]
                == [shlex.split(command)], "wrong native producer command or exit")
        candidates = [row for row in rows if row.get("reason") == "compiler-artifact"
                      and row.get("target", {}).get("name") == "xtask"
                      and row.get("target", {}).get("kind") == ["bin"]
                      and row.get("profile", {}).get("test") is True]
        require(len(candidates) == (1 if phase == "workspace" else 0),
                "missing or ambiguous native test harness")
        selected.extend(candidates)
        observations.append({"phase": phase, "command": command, "native_exit": 0,
                             "capture_sha256": hashlib.sha256(data).hexdigest(),
                             "phase_sha256": hashlib.sha256(phase_bytes).hexdigest()})
    validate_artifact(root, selected[0])
    return selected[0], observations


def freeze(root):
    started = time.monotonic()
    path = Path(os.environ["RUNNER_TEMP"]).resolve(strict=True) / "ripr-editor-test-harness"
    require(not path.is_symlink(), "producer directory is a symlink")
    state = record(path / "state.json")
    current = context(root)
    require(os.environ.get("GITHUB_JOB") == "rust-test-shard" and state.get("schema") == SCHEMA
            and state.get("context") == current, "source changed during native preparation")
    row, observations = captures(root)
    binary = validate_artifact(root, row)
    require(binary.is_file() and not binary.is_symlink() and os.access(binary, os.X_OK),
            "missing executable test harness")
    require(0 < binary.stat().st_size <= TRANSPORT.LIMIT, "test harness exceeds transport bound")
    require(shutil.disk_usage(path).free > 2 * binary.stat().st_size + 64 * 1024 * 1024,
            "insufficient space for test harness transport")
    expected = {**expected_identity(current), "handoff_schema": SCHEMA,
                "context": current, "producer_job": "rust-test-shard", "test_name": CASE,
                "compiler_message": row, "captures": observations}
    TRANSPORT.retain(binary, path / "payload", expected)
    retained = record(path / "payload/identity.json")
    require(CUSTODY.sha256(binary) == retained["binary_sha256"]
            and context(root) == current, "producer changed while retaining test harness")
    output = os.environ.get("GITHUB_OUTPUT")
    require(bool(output), "missing native step output")
    with open(output, "a", encoding="utf-8") as stream:
        stream.write(f"path={path / 'payload'}\n")
    print(json.dumps({"editor_harness": "retained", "checkout_sha": current["head"],
                      "logical_bytes": binary.stat().st_size,
                      "elapsed_seconds": round(time.monotonic() - started, 3)}))


def validate_payload(root, value, current):
    require(type(value.get("schema")) is int and value["schema"] == 1
            and value.get("handoff_schema") == SCHEMA
            and value.get("context") == current and value.get("producer_job") == "rust-test-shard"
            and value.get("test_name") == CASE, "foreign handoff source or producer")
    for name, expected in expected_identity(current).items():
        require(type(value.get(name)) is type(expected) and value[name] == expected,
                "foreign handoff run or attempt")
    validate_artifact(root, value.get("compiler_message"))
    observations = value.get("captures")
    require(type(observations) is list and len(observations) == 2, "missing native capture pair")
    for observation, phase, command in zip(observations, PHASES, PRODUCER):
        require(type(observation) is dict and observation.get("phase") == phase
                and observation.get("command") == command
                and type(observation.get("native_exit")) is int and observation["native_exit"] == 0
                and all(re.fullmatch(r"[0-9a-f]{64}", observation.get(key, "")) is not None
                        for key in ("capture_sha256", "phase_sha256")), "invalid capture identity")
    require(re.fullmatch(r"[0-9a-f]{64}", value.get("binary_sha256", "")) is not None,
            "missing retained harness digest")


def receive(root, prefix, github=None):
    started = time.monotonic()
    require(re.fullmatch(r"[A-Za-z0-9_.-]{1,199}", prefix) is not None, "invalid artifact prefix")
    if not supported():
        print(json.dumps({"editor_harness": "unavailable", "reason": "unsupported_route"}))
        return None
    require(os.environ.get("GITHUB_JOB") == "vscode", "wrong editor consumer job")
    current = context(root)
    expected = expected_identity(current)
    github = github or TRANSPORT.GitHub(expected["repository"])
    run = github.api(f"runs/{expected['run_id']}")
    require(run["head_sha"] == expected["checkout_sha"], "run differs from checkout")
    try:
        artifact, attempt = TRANSPORT.select(
            github.api(f"runs/{expected['run_id']}/artifacts?per_page=100", paginate=True),
            expected, prefix, run)
    except ValueError as error:
        if str(error) != "no executable artifact":
            raise
        print(json.dumps({"editor_harness": "unavailable", "reason": "no_current_payload"}))
        return None
    require(attempt == expected["run_attempt"], "test harness is from an earlier attempt")
    artifact_id = TRANSPORT.positive(artifact["id"])
    require(github.api(f"artifacts/{artifact_id}") == artifact, "artifact metadata changed")
    path = directory(root)
    require(shutil.disk_usage(path).free > artifact["size_in_bytes"] + TRANSPORT.LIMIT
            + 64 * 1024 * 1024, "insufficient space for received test harness")
    archive = path / "payload.zip"
    with archive.open("xb") as output:
        github.api(f"artifacts/{artifact_id}/zip", output=output)
    binary = TRANSPORT.unpack(archive, path / "private", artifact,
                              {**expected, "handoff_schema": SCHEMA, "context": current})
    with zipfile.ZipFile(archive) as payload:
        value = json.loads(payload.read("identity.json"), object_pairs_hook=unique_object)
    require(type(value) is dict, "invalid retained harness identity")
    validate_payload(root, value, current)
    after = github.api(f"runs/{expected['run_id']}")
    require(after["id"] == run["id"] and after["head_sha"] == run["head_sha"]
            and after["run_attempt"] == expected["run_attempt"] and context(root) == current,
            "run or source changed while receiving harness")
    binary.chmod(0o500)
    receipt = path / "receipt.json"
    CUSTODY.write_json(receipt, {"schema": SCHEMA, "payload": value, "executable": str(binary),
                                "artifact_id": artifact_id, "artifact_name": artifact["name"],
                                "artifact_digest": artifact["digest"]})
    archive.unlink()
    print(json.dumps({"editor_harness": "received", "checkout_sha": current["head"],
                      "artifact_id": artifact_id, "compressed_bytes": artifact["size_in_bytes"],
                      "logical_bytes": binary.stat().st_size,
                      "elapsed_seconds": round(time.monotonic() - started, 3)}))
    return receipt


def execution(root, receipt):
    require(supported(), "configured harness is unsupported in this job")
    require(os.environ.get("GITHUB_JOB") == "vscode", "wrong editor consumer job")
    parent = Path(os.environ["RUNNER_TEMP"]).resolve(strict=True) / "ripr-editor-test-harness"
    require(receipt == parent / "receipt.json" and not parent.is_symlink(),
            "configured receipt is outside private handoff custody")
    value = record(receipt)
    current = context(root)
    require(value.get("schema") == SCHEMA, "wrong private handoff schema")
    payload = value.get("payload")
    require(type(payload) is dict, "missing private handoff payload")
    validate_payload(root, payload, current)
    binary = parent / "private/xtask"
    require(value.get("executable") == str(binary) and not binary.parent.is_symlink()
            and binary.is_file() and not binary.is_symlink() and os.access(binary, os.X_OK)
            and 0 < binary.stat().st_size <= TRANSPORT.LIMIT
            and CUSTODY.sha256(binary) == payload["binary_sha256"], "changed private harness bytes")
    require(type(value.get("artifact_id")) is int and value["artifact_id"] > 0
            and re.fullmatch(r"sha256:[0-9a-f]{64}", value.get("artifact_digest", "")) is not None,
            "missing native artifact transport identity")
    return binary, {"reason": "ripr-editor-native-handoff", "schema": SCHEMA,
                    "compiler_message": payload["compiler_message"], "test_name": CASE,
                    "executable": str(binary), "executable_sha256": payload["binary_sha256"],
                    "checkout_sha": current["head"], "event_sha": current["identity"]["GITHUB_SHA"],
                    "run_id": payload["run_id"], "run_attempt": payload["run_attempt"],
                    "artifact_id": value["artifact_id"], "artifact_digest": value["artifact_digest"]}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("operation", choices=("prepare", "freeze", "receive", "run"))
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[2])
    parser.add_argument("--prefix")
    parser.add_argument("--receipt", type=Path)
    args = parser.parse_args()
    root = args.root.resolve(strict=True)
    if args.operation == "prepare":
        prepare(root)
    elif args.operation == "freeze":
        freeze(root)
    elif args.operation == "receive":
        receipt = receive(root, args.prefix or "")
        if receipt is not None:
            require(bool(os.environ.get("GITHUB_ENV")), "missing native environment output")
            with open(os.environ["GITHUB_ENV"], "a", encoding="utf-8") as stream:
                stream.write(f"RIPR_TEST_XTASK_HARNESS_RECEIPT={receipt}\n")
    else:
        require(args.receipt is not None, "configured test harness receipt is missing")
        binary, observation = execution(root, args.receipt)
        print(json.dumps(observation, sort_keys=True), flush=True)
        for name in ("GH_TOKEN", "GITHUB_TOKEN"):
            os.environ.pop(name, None)
        # Replace this already-owned child: the editor's existing process owner
        # retains deadline, cancellation, descendant and output authority.
        os.execv(binary, [str(binary), CASE, "--exact", "--nocapture"])
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except (OSError, ValueError, KeyError, TypeError, CUSTODY.subprocess.SubprocessError,
            zipfile.BadZipFile) as error:
        reason = str(error) if isinstance(error, CUSTODY.Refusal) else type(error).__name__
        print(f"editor test harness refused: {reason}", file=sys.stderr)
        raise SystemExit(1)
