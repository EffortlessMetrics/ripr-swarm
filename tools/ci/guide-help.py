#!/usr/bin/env python3
"""Optional same-job default-feature CLI custody for guide help only (#13906).

The normal package/portable harness still asks Cargo to build its normal graph.
This protocol consumes the successful workspace test preparation, not a second
producer or a cross-job cache. Every help-test process checks current source
contents, compiler/context, selected artifact and private executable bytes.
An absent handoff retains Cargo; an invalid configured handoff refuses reuse.
A check that runs out of time has observed neither: `verify` reports it as
unobserved (exit 3) and its caller retains Cargo, as for an absent handoff.
"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import secrets
import shutil
import stat
import subprocess
import sys
import time
import tomllib


SCHEMA = "ripr-guide-help/v1"
FEATURES = ["default", "lang-python", "lang-rust", "lang-typescript"]
PROFILE = {
    "opt_level": "0", "debuginfo": 0, "debug_assertions": True,
    "overflow_checks": True, "test": False,
}
IDENTITY_ENV = (
    "GITHUB_REPOSITORY", "GITHUB_RUN_ID", "GITHUB_RUN_ATTEMPT",
    "GITHUB_JOB", "GITHUB_SHA", "CARGO_PROFILE_DEV_DEBUG",
    "CARGO_PROFILE_DEV_STRIP",
)
INDIRECT_COMPILER = (
    "RUSTC", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", "RUSTC_BOOTSTRAP",
    "CARGO_BUILD_RUSTC", "CARGO_BUILD_RUSTC_WRAPPER",
    "CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER",
)
COMMAND_TIMEOUT = 10
FLAGS = ("RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "CARGO_BUILD_RUSTFLAGS")


class Refusal(ValueError):
    pass


class Unobserved(Refusal):
    """A custody check ran out of time before it could observe anything (#19637).

    Every help-test process repeats the whole check (every tracked file and
    the private product) beside the rest of its shard, so a loaded runner can
    hold one git call past its budget. That is no evidence of a changed
    source or product, and none that they are unchanged: the prepared copy
    stays unused and Cargo, the normal authority, selects the binary.
    """


UNOBSERVED_EXIT = 3


def require(condition, reason):
    if not condition:
        raise Refusal(reason)


def command(root, *args):
    env = dict(os.environ)
    env["GIT_NO_REPLACE_OBJECTS"] = "1"
    for name in ("GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"):
        env.pop(name, None)
    started = time.monotonic()
    try:
        return subprocess.run(
            args, cwd=root, env=env, check=True, stdout=subprocess.PIPE,
            stderr=subprocess.PIPE, timeout=COMMAND_TIMEOUT,
        ).stdout
    except subprocess.TimeoutExpired:
        # Name the stalled command so a receipt separates runner load on one
        # git call from a hang elsewhere (#19637). Arguments are fixed tokens.
        name = " ".join(arg for arg in args[:3] if not arg.startswith("-"))
        elapsed = time.monotonic() - started
        raise Unobserved(f"{name} exceeded {COMMAND_TIMEOUT}s (observed {elapsed:.1f}s); "
                         "time this command on the runner if it repeats")


def sha256(path):
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(131072), b""):
            digest.update(chunk)
    return digest.hexdigest()


def read_json(path):
    require(path.is_file() and not path.is_symlink(), "missing regular custody record")
    require(path.stat().st_size <= 65536, "oversized custody record")
    return json.loads(path.read_text(encoding="utf-8"))


def write_json(path, value):
    temporary = path.with_name(path.name + ".new")
    with temporary.open("x", encoding="utf-8") as stream:
        json.dump(value, stream, sort_keys=True)
        stream.write("\n")
    temporary.replace(path)


def owned_directory():
    require(platform.system() == "Linux", "prepared help is Linux-only")
    require(os.environ.get("GITHUB_ACTIONS") == "true", "not an Actions job")
    parent = Path(os.environ["RUNNER_TEMP"]).resolve(strict=True)
    directory = parent / "ripr-guide-help"
    require(not directory.is_symlink(), "custody directory is a symlink")
    return directory


def source_context(root):
    """Hash bytes, never stat freshness: an mtime-preserving edit must refuse."""
    root = root.resolve(strict=True)
    require(Path(os.environ["GITHUB_WORKSPACE"]).resolve(strict=True) == root,
            "foreign workspace")
    require(os.environ.get("CARGO_PROFILE_DEV_DEBUG") == "0"
            and os.environ.get("CARGO_PROFILE_DEV_STRIP") == "symbols", "wrong dev profile")
    require(not any(os.environ.get(key) for key in INDIRECT_COMPILER),
            "indirect compiler is outside prepared-help scope")
    require(not any(os.environ.get(key) for key in FLAGS), "custom Rust flags")
    require(not any(key.startswith("CARGO_TARGET_") and
                    key.endswith(("_RUSTFLAGS", "_LINKER", "_RUNNER")) and value
                    for key, value in os.environ.items()), "custom target command or flags")
    require(not os.environ.get("CARGO_BUILD_TARGET"), "custom Cargo target")
    target = Path(os.environ.get("CARGO_TARGET_DIR", str(root / "target")))
    if not target.is_absolute():
        target = root / target
    require(target.resolve() == root / "target", "foreign target directory")
    require(not any(key.startswith("CARGO_PROFILE_") and key not in
                    ("CARGO_PROFILE_DEV_DEBUG", "CARGO_PROFILE_DEV_STRIP",
                     "CARGO_PROFILE_TEST_DEBUG")
                    for key in os.environ), "custom Cargo profile")
    require(os.environ.get("CARGO_PROFILE_TEST_DEBUG", "0") == "0", "wrong test profile")
    head = command(root, "git", "--no-optional-locks", "rev-parse", "HEAD").decode().strip()
    require(head == os.environ.get("GITHUB_SHA"), "wrong checkout commit")
    tree = command(root, "git", "--no-optional-locks", "rev-parse", "HEAD^{tree}").decode().strip()
    untracked = command(root, "git", "--no-optional-locks", "ls-files", "--others",
                        "--exclude-standard", "-z")
    if untracked:
        paths = [os.fsdecode(path) for path in untracked.rstrip(b"\0").split(b"\0")]
        sample = [{"path": path[:160], "truncated": len(path) > 160} for path in paths[:4]]
        detail = {"count": len(paths), "sample": sample, "paths_omitted": max(0, len(paths) - 4)}
        raise Refusal("untracked checkout inputs " + json.dumps(
            detail, ensure_ascii=True, separators=(",", ":")))
    for package in ("ripr", "ripr-contract"):
        for leaf in (".cargo_vcs_info.json", ".ripr-publish-stage"):
            require(not (root / "crates" / package / leaf).exists(), "package identity override")
    entries = command(root, "git", "--no-optional-locks", "ls-tree", "-rz", "HEAD")
    require(entries, "empty source inventory")
    deadline = time.monotonic() + 30
    count = 0
    for entry in entries.rstrip(b"\0").split(b"\0"):
        if time.monotonic() >= deadline:
            raise Unobserved(f"source validation exceeded 30s after {count} of the tracked files")
        header, encoded_path = entry.split(b"\t", 1)
        mode, kind, expected = header.split()
        require(kind == b"blob" and mode in (b"100644", b"100755"),
                "unsupported source entry")
        relative = Path(os.fsdecode(encoded_path))
        require(not relative.is_absolute() and ".." not in relative.parts, "foreign source path")
        path = root / relative
        require(not path.is_symlink() and path.is_file(), "missing regular source input")
        require(path.resolve().is_relative_to(root), "source parent symlink escapes checkout")
        metadata = path.stat()
        require(bool(metadata.st_mode & stat.S_IXUSR) == (mode == b"100755"),
                "changed source executable mode")
        digest = hashlib.sha1(f"blob {metadata.st_size}\0".encode(), usedforsecurity=False)
        with path.open("rb") as stream:
            for chunk in iter(lambda: stream.read(131072), b""):
                digest.update(chunk)
        require(digest.hexdigest().encode() == expected, "changed checkout source contents")
        count += 1
    pin = tomllib.loads((root / "rust-toolchain.toml").read_text())["toolchain"]["channel"]
    compiler = command(root, "rustc", "-vV").decode()
    require(compiler.startswith("rustc " + pin + " "), "compiler differs from source pin")
    home = Path(os.environ.get("CARGO_HOME", str(Path.home() / ".cargo"))).resolve()
    configs = {}
    for parent in (root, *root.parents):
        for leaf in ("config", "config.toml"):
            path = parent / ".cargo" / leaf
            configs[str(path)] = sha256(path) if path.is_file() else None
    for leaf in ("config", "config.toml"):
        path = home / leaf
        configs[str(path)] = sha256(path) if path.is_file() else None
    for name, digest in configs.items():
        if digest is not None:
            build = tomllib.loads(Path(name).read_text()).get("build", {})
            require(not any(build.get(key) for key in
                            ("rustc", "rustc-wrapper", "rustc-workspace-wrapper")),
                    "configured indirect compiler")
    require(command(root, "git", "--no-optional-locks", "rev-parse", "HEAD").decode().strip()
            == head, "checkout moved during validation")
    identity = {name: os.environ[name] for name in IDENTITY_ENV}
    require(identity["GITHUB_RUN_ID"].isdigit() and identity["GITHUB_RUN_ATTEMPT"].isdigit(),
            "invalid native job identity")
    return {"root": str(root), "head": head, "tree": tree, "source_count": count,
            "compiler": compiler, "cargo_home": str(home), "configs": configs,
            "identity": identity}


def validate_artifact(root, artifact):
    target = artifact.get("target", {})
    require(artifact.get("reason") == "compiler-artifact", "wrong Cargo record")
    require(target.get("name") == "ripr" and target.get("kind") == ["bin"]
            and target.get("crate_types") == ["bin"], "wrong product target")
    require(target.get("src_path") == str(root / "crates/ripr/src/main.rs"),
            "foreign product source")
    require(artifact.get("features") == FEATURES, "wrong selected features")
    require(json.dumps(artifact.get("profile"), sort_keys=True)
            == json.dumps(PROFILE, sort_keys=True), "wrong selected profile")
    package = artifact.get("package_id", "")
    package_config = tomllib.loads((root / "crates/ripr/Cargo.toml").read_text())["package"]
    version = package_config["version"]
    if version == {"workspace": True}:
        version = tomllib.loads((root / "Cargo.toml").read_text())["workspace"]["package"]["version"]
    require(package == "path+" + (root / "crates/ripr").as_uri() + "#" + version,
            "foreign product package")
    executable = root / "target/debug/ripr"
    require(artifact.get("executable") == str(executable)
            and artifact.get("filenames") == [str(executable)], "wrong selected executable")
    return executable


def prepare(root, directory):
    directory.mkdir(mode=0o700, parents=False, exist_ok=True)
    for leaf in ("manifest.json", "state.json", "manifest.json.new", "state.json.new"):
        (directory / leaf).unlink(missing_ok=True)
    state = {"schema": SCHEMA, "nonce": secrets.token_hex(16), "context": source_context(root)}
    write_json(directory / "state.json", state)


def completed_artifact(root, phase, capture):
    expected = root / f"target/nextest/ci/build-metrics/{phase}.artifacts.jsonl"
    selected_capture = Path(capture) if capture else None
    if selected_capture is not None and not selected_capture.is_absolute():
        selected_capture = root / selected_capture
    require(selected_capture == expected, "no completed current native capture")
    require(expected.is_file() and not expected.is_symlink()
            and expected.stat().st_size <= 16 * 1024 * 1024, "missing bounded Cargo capture")
    records = [json.loads(line) for line in expected.read_text().splitlines() if line.strip()]
    require(records and records[-1].get("reason") == "build-finished"
            and records[-1].get("success") is True,
            "native Cargo build did not complete successfully")
    require(sum(record.get("reason") == "build-finished" for record in records) == 1,
            "ambiguous Cargo completion")
    artifacts = [record for record in records if record.get("reason") == "compiler-artifact"
                 and record.get("target", {}).get("name") == "ripr"
                 and record.get("target", {}).get("kind") == ["bin"]
                 and record.get("profile", {}).get("test") is False]
    if not artifacts and phase == "without-xtask":
        return None
    require(len(artifacts) == 1, "missing or ambiguous normal product artifact")
    artifact = artifacts[0]
    validate_artifact(root, artifact)
    require(type(artifact.get("fresh")) is bool, "missing Cargo freshness observation")
    return artifact


def freeze(root, directory, captures):
    state = read_json(directory / "state.json")
    require(state.get("schema") == SCHEMA and state["context"] == source_context(root),
            "source changed during native preparation")
    require(len(captures) == 2, "missing native capture pair")
    # The first phase may leave the normal program to the last one: Cargo builds
    # it only beside an integration target of the `ripr` package (#20418).
    artifacts = [completed_artifact(root, phase, capture) for phase, capture in
                 zip(("without-xtask", "workspace"), captures)]
    artifacts = [artifact for artifact in artifacts if artifact is not None]
    require(any(artifact["fresh"] is False for artifact in artifacts),
            "product was not rebuilt in this native preparation")
    artifact = artifacts[-1]
    executable = validate_artifact(root, artifact)
    require(executable.is_file() and not executable.is_symlink()
            and os.access(executable, os.X_OK), "missing executable product")
    size = executable.stat().st_size
    require(0 < size <= 1024 * 1024 * 1024, "product copy size outside prepared-help scope")
    require(shutil.disk_usage(directory).free > 2 * size + 64 * 1024 * 1024,
            "insufficient space for optional product copy")
    destination = directory / state["nonce"]
    destination.mkdir(mode=0o700)
    copied = destination / "ripr"
    shutil.copyfile(executable, copied)
    copied.chmod(0o500)
    digest = sha256(copied)
    require(sha256(executable) == digest, "product changed while copying")
    require(state["context"] == source_context(root), "source changed while freezing product")
    manifest = {**state, "artifacts": artifacts, "executable_sha256": digest,
                "executable_bytes": size}
    write_json(directory / "manifest.json", manifest)
    print(f"guide_help=prepared source={state['context']['head']} bytes={size}")


def verify(root, directory):
    manifest_path = directory / "manifest.json"
    if not manifest_path.exists():
        return None
    manifest = read_json(manifest_path)
    state = read_json(directory / "state.json")
    require(manifest.get("schema") == SCHEMA and state.get("schema") == SCHEMA,
            "wrong custody schema")
    nonce = manifest.get("nonce", "")
    require(len(nonce) == 32 and all(c in "0123456789abcdef" for c in nonce)
            and nonce == state.get("nonce"), "stale preparation transaction")
    context = source_context(root)
    require(manifest.get("context") == context == state.get("context"),
            "stale or foreign preparation context")
    artifacts = manifest["artifacts"]
    require(len(artifacts) in (1, 2), "missing native product artifact")
    for artifact in artifacts:
        validate_artifact(root, artifact)
        require(type(artifact.get("fresh")) is bool, "missing Cargo freshness observation")
    require(any(artifact["fresh"] is False for artifact in artifacts),
            "product was not rebuilt in this native preparation")
    copied = directory / nonce / "ripr"
    require(not copied.parent.is_symlink() and not copied.is_symlink()
            and copied.is_file() and os.access(copied, os.X_OK), "missing private product")
    require(copied.stat().st_size == manifest["executable_bytes"]
            and sha256(copied) == manifest["executable_sha256"], "changed private product bytes")
    return copied


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("operation", choices=("prepare", "freeze", "verify"))
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[2])
    parser.add_argument("--captures", nargs=2, default=("", ""))
    args = parser.parse_args()
    try:
        root = args.root.resolve(strict=True)
        directory = owned_directory()
        if args.operation == "prepare":
            prepare(root, directory)
        elif args.operation == "freeze":
            freeze(root, directory, args.captures)
        else:
            selected = verify(root, directory)
            if selected is not None:
                print(selected)
        return 0
    except (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError) as error:
        # No raw child stderr or environment values. Optional production does
        # not change native Cargo's exit; configured invalid consumption refuses.
        reason = str(error) if isinstance(error, Refusal) else type(error).__name__
        if args.operation == "verify" and isinstance(error, Unobserved):
            print(f"guide_help=verify_unobserved reason={reason}", file=sys.stderr)
            return UNOBSERVED_EXIT
        print(f"guide_help={args.operation}_refused reason={reason}", file=sys.stderr)
        return 2 if args.operation == "verify" else 0


if __name__ == "__main__":
    raise SystemExit(main())
