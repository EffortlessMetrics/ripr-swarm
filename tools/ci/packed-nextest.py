"""Produce and consume a same-checkout, same-attempt Nextest build."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
import re
import runpy
from pathlib import Path
import sys
import shutil
import stat
import subprocess
import tempfile
import time

ROOT = Path("target/nextest/ci/prepared")
GRAPH = ROOT / "cargo.json"
BINS = ROOT / "binaries.json"
MANIFEST = ROOT / "producer.json"
STAGE = ROOT / "workspace.json"
CONTEXT = Path("target/nextest/ci/run-context.txt")


def require(value, message):
    if not value:
        raise ValueError(message)


def digest(path):
    hasher = hashlib.sha256()
    with path.open("rb") as stream:
        while chunk := stream.read(256 * 1024):
            hasher.update(chunk)
    return hasher.hexdigest()


def output(*args):
    return subprocess.check_output(args, text=True).strip()


def checkout_id():
    require(os.environ.get("RIPR_PACKED_CRATE_ROOT") == str(Path.cwd() / "crates/ripr"),
            "missing or foreign packed crate root")
    require(os.environ.get("RIPR_PACKED_TESTS_ROOT") in (None, "", os.environ["RIPR_PACKED_CRATE_ROOT"]),
            "foreign integration test link setting")
    require(os.environ.get("RIPR_LIB_TEST_AREAS") == "", "packed workspace requires all ripr library test areas")
    require(re.fullmatch("[0-9a-f]{64}", os.environ["RIPR_PLAN_DIGEST"]), "invalid qualification plan digest")
    checkout = output("git", "rev-parse", "--verify", "HEAD")
    if os.environ.get("GITHUB_EVENT_NAME") == "merge_group":
        event = json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_bytes())
        expected = event["merge_group"]["head_sha"]
        require(checkout == expected == os.environ["GITHUB_SHA"], "checkout differs from the merge group")
    return checkout


def subject():
    keys = {"RIPR_PACKED_CRATE_ROOT", "RIPR_PACKED_TESTS_ROOT", "RIPR_LIB_TEST_AREAS", "CARGO_HOME", "CARGO_ENCODED_RUSTFLAGS", "CARGO_BUILD_TARGET", "CARGO_BUILD_RUSTFLAGS",
            "RUSTFLAGS", "RUSTUP_TOOLCHAIN", "RUSTC", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER"}
    settings = {k: v for k, v in os.environ.items()
                if k in keys or k.startswith(("CARGO_PROFILE_", "CARGO_TARGET_"))}
    require(not any("ripr_lib_test" in v for k, v in settings.items() if k.endswith("RUSTFLAGS")),
            "Rust flags narrow the ripr library tests")
    cargo_home = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo"))
    search = [cargo_home, *(p / ".cargo" for p in (Path.cwd(), *Path.cwd().parents))]
    configs = {str(f): digest(f) for directory in search for f in
               (directory / "config", directory / "config.toml") if f.exists()}
    return dict(build_settings=settings, cargo_configs=configs, event=os.environ.get("GITHUB_EVENT_NAME", ""),
                plan_digest=os.environ["RIPR_PLAN_DIGEST"], tree=output("git", "rev-parse", "HEAD^{tree}"),
                cargo=output("cargo", "--version"),
                repository=os.environ["GITHUB_REPOSITORY"], run=os.environ["GITHUB_RUN_ID"], job=os.environ["GITHUB_JOB"],
                attempt=os.environ["GITHUB_RUN_ATTEMPT"], checkout=checkout_id(),
                workspace=str(Path.cwd()), library_path=os.environ.get("LD_LIBRARY_PATH", ""), rustc=output("rustc", "-vV"))


def products(bins):
    build = bins["rust-build-meta"]
    target = Path(build["target-directory"]).resolve(strict=True)

    def inside(path):
        resolved = path.resolve(strict=True)
        require(resolved.is_relative_to(target), f"product outside target: {path}")
        return path

    tests = bins["rust-binaries"]
    require(tests, "empty native test inventory")
    paths = {inside(Path(row["binary-path"])) for row in tests.values()}
    for group in build["non-test-binaries"].values():
        for row in group:
            paths.add(inside(target / row["path"]))
    # Bind search directory membership to catch new native dependencies.
    for subdir in [*build["build-script-out-dirs"].values(), *build["linked-paths"]]:
        directory = inside(target / subdir)
        require(directory.is_dir() and not directory.is_symlink(), f"unsupported product directory: {directory}")
        for current, dirs, files in os.walk(directory, onerror=fail):
            for name in dirs:
                require(not (Path(current) / name).is_symlink(), "unsupported linked product directory")
            for name in files:
                paths.add(inside(Path(current) / name))
    return paths


def dynamic_libraries(bins):
    build = bins["rust-build-meta"]
    executables = {Path(row["binary-path"]) for row in bins["rust-binaries"].values()}
    for group in build["non-test-binaries"].values():
        executables.update(Path(build["target-directory"]) / row["path"] for row in group if row["kind"] == "bin-exe")
    return resolved_libraries(executables)


def resolved_libraries(executables):
    paths = set()
    for executable in sorted(executables):
        libs = subprocess.run(["ldd", str(executable)], text=True, capture_output=True)
        require(libs.returncode == 0, f"unresolved native linkage for {executable}")
        for line in libs.stdout.splitlines():
            line = line.strip()
            if line.startswith("linux-vdso."):
                continue
            match = re.fullmatch(r"(?:.+ => )?(/.+) \(0x[0-9a-fA-F]+\)", line)
            require(match, f"unsupported native dependency of {executable}: {line}")
            paths.add(Path(match.group(1)))
    return sorted(str(p) for p in paths)


def fail(error):
    raise error


def file_identity(path):
    metadata = path.stat()
    require(stat.S_ISREG(metadata.st_mode), f"unsupported product file: {path}")
    return {"sha256": digest(path), "mode": stat.S_IMODE(metadata.st_mode),
            "resolved": str(path.resolve(strict=True))}


def clean_source():
    subprocess.run(["git", "diff", "--quiet", "HEAD", "--"], check=True)
    require(not output("git", "ls-files", "--others", "--exclude-standard"), "untracked workspace inputs")


def sample(phase):
    try:
        io = Path("/proc/self/io").read_text().splitlines()
    except OSError:
        io = []
    child = os.times()
    print("packed-sample", *sys.argv[1:], phase, f"ns={time.monotonic_ns()} cpu_ns={time.process_time_ns()}",
          f"child_s={child.children_user + child.children_system:.3f}",
          *(row for row in io if row.startswith(("rchar:", "read_bytes:"))), file=sys.stderr)


def snapshot(libraries):
    clean_source()
    nx = shutil.which("cargo-nextest")
    require(nx, "missing Nextest")
    graph = json.loads(GRAPH.read_bytes())
    bins = json.loads(BINS.read_bytes())
    require(graph["workspace_root"] == str(Path.cwd()), "foreign Cargo workspace")
    require(graph["target_directory"] == bins["rust-build-meta"]["target-directory"], "foreign target directory")
    require(Path(graph["target_directory"]) == Path.cwd() / "target"
            and not Path("target").is_symlink(), "target must be private to the overlaid checkout")
    product_paths = products(bins)
    supervisor = Path("target/debug/xtask").resolve(strict=True)
    require(supervisor in {p.resolve(strict=True) for p in product_paths},
            "native listing supervisor is outside the prepared product inventory")
    files = product_paths | set(map(Path, libraries)) | {
        GRAPH, BINS, Path(nx), Path("Cargo.lock"), Path(".config/nextest.toml")
    }
    # Two readers can validate at once. Keep both within four hashing threads.
    paths = sorted(files)
    sample("hash")
    with ThreadPoolExecutor(max_workers=2) as pool:
        identities = dict(zip(map(str, paths), pool.map(file_identity, paths), strict=True))
    sample("hashed")
    return {"subject": subject(), "files": identities}


# Only accept the pinned Nextest selection, lock and metadata format.
WORKSPACE_ARGS = ["--color=auto", "test", "--no-run", "--message-format",
                  "json-render-diagnostics", "--workspace", "--locked"]


def workspace_preparation(argv, cargo_exit, nextest_exit):
    require(argv == WORKSPACE_ARGS and type(cargo_exit) is type(nextest_exit) is int
            and cargo_exit == nextest_exit == 0, "unexpected workspace preparation")
    evidence, listing = (ROOT / "compiler-artifacts.json").read_bytes(), BINS.read_bytes()
    units, bins = json.loads(evidence), json.loads(listing)
    require(units and all(type(row["fresh"]) is bool for row in units), "missing compiler freshness evidence")
    images = [(u["package_id"], u["executable"]) for u in units if u["profile"]["test"] is True and u["executable"]]
    compiled = set(images)
    require(len(compiled) == len(images), "duplicate compiler record for a native test")
    selected = bins["rust-binaries"]
    require(selected and all(key and key == row["binary-id"] for key, row in selected.items())
            and len(selected) == len(compiled)
            and {(row["package-id"], row["binary-path"]) for row in selected.values()} == compiled,
            "Nextest inventory differs from the compiled workspace tests")
    fresh = sum(row["fresh"] for row in units)
    receipt = dict(schema="ripr-workspace-preparation-v1", cargo_argv=argv, cargo_exit=cargo_exit,
                   nextest_exit=nextest_exit, compiler_artifacts_sha256=hashlib.sha256(evidence).hexdigest(),
                   binaries_sha256=hashlib.sha256(listing).hexdigest(), fresh_units=fresh, rebuilt_units=len(units) - fresh)
    return receipt, units, bins


def workspace_ripr(graph=None):
    data = json.loads(GRAPH.read_bytes()) if graph is None else graph
    packages = [p["id"] for p in data["packages"]
                if p["name"] == "ripr" and p["manifest_path"] == str(Path.cwd() / "crates/ripr/Cargo.toml")]
    require(len(packages) == 1, "expected exactly one workspace ripr package")
    return packages[0]


def cli_executable(units, package):
    paths = [unit["executable"] for unit in units
             if unit["package_id"] == package and unit["target"]["kind"] == ["bin"]
             and unit["target"]["name"] == "ripr" and unit["profile"]["test"] is False
             and sorted(unit["features"]) == ["default", "lang-python", "lang-rust", "lang-typescript"]]
    require(len(paths) == 1, "missing default-feature ripr CLI")
    return paths[0]


def prepared_cli(units, manifest):
    path = cli_executable(units, workspace_ripr())
    require(path in manifest["files"], "missing default-feature ripr CLI")
    return path


# Keep the package-specific dependency graph distinct from workspace feature unification.
PACKAGE_ARGS = ["build", "--locked", "--offline", "-p", "ripr", "--bin", "ripr", "--message-format=json-render-diagnostics"]

DRIVER_ARGS = ["build", "--locked", "--offline", "-p", "xtask", "--bin", "xtask", "--message-format=json-render-diagnostics"]


def build_messages(raw):
    messages = list(map(json.loads, raw.splitlines()))
    require(messages and messages[-1]["reason"] == "build-finished" and messages[-1]["success"] is True
            and set(messages[-1]) == {"reason", "success"}
            and sum(r["reason"] == "build-finished" for r in messages) == 1, "incomplete Cargo stream")
    return messages


def package_cli(cargo, frozen, argv=PACKAGE_ARGS):
    start = time.monotonic()
    build = subprocess.run([cargo, *argv], stdout=subprocess.PIPE)
    if build.returncode:
        raise SystemExit(build.returncode)
    units = [r for r in build_messages(build.stdout) if r["reason"] == "compiler-artifact"]
    binary = Path.cwd() / "target/debug" / frozen.name
    require([u["executable"] for u in units if u["executable"]] == [str(binary)]
            and not binary.is_symlink() and binary.is_file(), f"missing package-only {binary.name}")
    capture = frozen.parent.parent / f"ripr-gate-{binary.name}.artifacts.jsonl"
    with capture.open("xb") as out:
        out.write(build.stdout)
    shutil.copyfile(binary, frozen)
    frozen.chmod(0o500)
    elapsed = round((time.monotonic() - start) * 1000)
    print(f"package-only {binary.name}: elapsed_ms={elapsed} units={len(units)} rebuilt={sum(not u['fresh'] for u in units)}",
          file=sys.stderr)
    return dict(cargo_argv=argv, cargo_exit=0, units=units, elapsed_ms=elapsed, sha256=digest(frozen))


def check_package_cli(package, manifest):
    check_image(package, ROOT / "ripr", prepared_cli(package["units"], manifest))


def check_image(package, frozen, source, argv=PACKAGE_ARGS):
    require(package["cargo_argv"] == argv and type(package["cargo_exit"]) is int and package["cargo_exit"] == 0
            and all(u["profile"]["test"] is False and type(u["fresh"]) is bool for u in package["units"])
            and source == str(Path.cwd() / "target/debug" / argv[4])
            and not frozen.is_symlink() and frozen.is_file() and stat.S_IMODE(frozen.stat().st_mode) == 0o500
            and digest(frozen) == package["sha256"], "foreign or changed package-only CLI")


def full_library(cfgs):
    require(isinstance(cfgs, list) and all(isinstance(cfg, str) and not cfg.startswith("ripr_lib_test")
                                           for cfg in cfgs), "narrowed ripr library build")


def produce():
    checkout_id()
    require(output("cargo-nextest", "nextest", "--version").split()[:2] == ["cargo-nextest", "0.9.149"],
            "unexpected Nextest producer version")
    require(ROOT.resolve() == Path.cwd() / ROOT, "aliased preparation directory")
    ROOT.mkdir(parents=True, exist_ok=True)
    require(not any(ROOT.iterdir()), "refusing to reuse existing preparation inputs")
    cargo = shutil.which("cargo")
    require(cargo, "missing Cargo")
    # Preserve the exact graph, Cargo exit status and native JSON stream.
    with tempfile.TemporaryDirectory() as directory:
        shim = Path(directory) / "cargo"
        (Path(directory) / "expected").write_bytes(b"\0".join(map(os.fsencode, WORKSPACE_ARGS)) + b"\0")
        shim.write_text(r"""#!/usr/bin/env bash
set -euo pipefail
case " $* " in
  *' metadata '*) (set -o noclobber; "$RIPR_REAL_CARGO" "$@" > "$RIPR_CAPTURE/metadata"); cat "$RIPR_CAPTURE/metadata" ;;
  *' test '*)
    (set -o noclobber; printf '%s\0' "$@" > "$RIPR_CAPTURE/argv")
    cmp -s "$RIPR_CAPTURE/expected" "$RIPR_CAPTURE/argv" || { echo "Unexpected workspace build arguments" >&2; exit 2; }
    status=0
    (set -o noclobber; "$RIPR_REAL_CARGO" "$@" > "$RIPR_CAPTURE/artifacts") || status=$?
    printf '%s\n' "$status" > "$RIPR_CAPTURE/cargo-exit"
    cat "$RIPR_CAPTURE/artifacts"
    exit "$status" ;;
  *) exec "$RIPR_REAL_CARGO" "$@" ;;
esac
""")
        shim.chmod(0o755)
        env = dict(os.environ, CARGO=str(shim), PATH=directory+os.pathsep+os.environ["PATH"],
                   RIPR_REAL_CARGO=cargo, RIPR_CAPTURE=directory)
        with BINS.open("x") as stream:
            # Pin the Cargo adapter argv even on hosted images with CARGO_TERM_COLOR=always.
            nextest = subprocess.run(["cargo-nextest", "nextest", "--color", "auto", "list",
                                     "--workspace", "--locked", "--profile", "ci",
                                     "--list-type", "binaries-only", "--message-format", "json"], env=env, stdout=stream)
        capture = Path(directory)
        status = capture / "cargo-exit"
        cargo_exit = int(status.read_text()) if status.is_file() else None
        metrics = ROOT.parent / "build-metrics"
        metrics.mkdir(exist_ok=True)
        (metrics / "workspace-native-exits.json").write_text(json.dumps({"cargo_exit": cargo_exit,
                                                                         "nextest_exit": nextest.returncode}))
        if nextest.returncode or cargo_exit != 0:
            raise SystemExit(cargo_exit or nextest.returncode or 1)
        argv = (capture / "argv").read_bytes().split(b"\0")
        require(argv[-1] == b"", "unterminated Cargo invocation")
        argv = list(map(os.fsdecode, argv[:-1]))
        shutil.copyfile(capture / "metadata", GRAPH)
        package = workspace_ripr()
        # Seed attribution and Guide use the original stream, including filenames.
        raw = (capture / "artifacts").read_bytes()
        sys.stdout.buffer.write(raw)
        messages = build_messages(raw)
        library_builds = [m["cfgs"] for m in messages if m["reason"] == "build-script-executed" and m["package_id"] == package]
        keys = ("package_id", "target", "features", "profile", "fresh", "executable", "filenames")
        artifacts = [m for m in messages if m["reason"] == "compiler-artifact"]
        for artifact in artifacts:
            names = artifact.get("filenames")
            require(isinstance(names, list) and names and all(isinstance(n, str) and n for n in names)
                    and (artifact["executable"] is None or artifact["executable"] in names),
                    "missing compiler output identities")
        units = [{k: m[k] for k in keys} for m in artifacts]
        require(len(library_builds) == 1, "missing or ambiguous ripr build script output")
        full_library(library_builds[0])
        require(any(u["package_id"] == package and u["target"]["kind"] == ["lib"] and
                    u["profile"]["test"] and u["executable"] for u in units), "missing ripr library tests")
        (ROOT/"compiler-artifacts.json").write_text(json.dumps(units, separators=(",", ":")))
    preparation, observed, bins = workspace_preparation(argv, cargo_exit, nextest.returncode)
    require(observed == units, "workspace compiler record changed")
    libraries = dynamic_libraries(bins)
    manifest = snapshot(libraries)
    manifest["ripr_library_cfgs"] = library_builds[0]
    manifest["cli"] = prepared_cli(units, manifest)
    manifest["workspace_preparation"] = preparation
    manifest["native_libraries"] = libraries
    manifest["compiler_artifacts_sha256"] = preparation["compiler_artifacts_sha256"]
    STAGE.write_text(json.dumps(manifest, sort_keys=True, separators=(",", ":")))
    with open(os.environ["GITHUB_OUTPUT"], "a") as out:
        print(f"workspace={digest(STAGE)}", file=out)


def package_dir():
    parent = Path(os.environ["RUNNER_TEMP"]).resolve(strict=True)
    require(not parent.is_relative_to(Path.cwd()), "package staging inside checkout")
    return parent / "ripr-package"


def package():
    issuer = subject()
    require(issuer["job"] == "rust-gates" and "RIPR_PACKED_TESTS_ROOT" not in issuer["build_settings"],
            "package must come from the native gate without shard link settings")
    clean_source()
    dest = package_dir()
    dest.mkdir(mode=0o700)
    binary = dest / "ripr"
    product = package_cli("cargo", binary)
    # The evidence commands use the gate's ordinary dev driver. The workspace
    # test driver has a different dependency graph even with the same CLI flags.
    driver = package_cli("cargo", dest / "xtask", DRIVER_ARGS)
    driver_libraries = {p: file_identity(Path(p)) for p in resolved_libraries([dest / "xtask"])}
    libraries = {p: file_identity(Path(p)) for p in resolved_libraries([binary])}
    clean_source()
    require(issuer == subject(), "package build context changed")
    receipt = dest / "package.json"
    receipt.write_text(json.dumps(dict(subject=issuer, product=product, libraries=libraries,
                                       driver=driver, driver_libraries=driver_libraries),
                                  sort_keys=True, separators=(",", ":")))
    with open(os.environ["GITHUB_OUTPUT"], "a") as out:
        print(f"receipt={digest(receipt)}:{product['sha256']}", file=out)


def current_gate(github, run, attempt, head):
    # Evidence can reach the exchange before a cold gate has even compiled
    # its drivers. Spend that wait only on a live producer in this attempt.
    page = github.api(f"runs/{run}/attempts/{attempt}/jobs?per_page=100")
    jobs = page["jobs"]
    require(type(page["total_count"]) is int and page["total_count"] == len(jobs) <= 100,
            "incomplete job inventory while waiting for the gate")
    gates = [j for j in jobs if j["name"].split(" / ")[-1] == "Rust gates"]
    require(len(gates) == 1, "missing or ambiguous package producer")
    gate = gates[0]
    require(str(gate["run_id"]) == run and str(gate["run_attempt"]) == attempt
            and type(gate["run_id"]) is int and type(gate["run_attempt"]) is int
            and gate["head_sha"] == head, "different package producer")
    require(gate["status"] in {"queued", "waiting", "pending", "in_progress", "completed"}
            and (gate["conclusion"] == "success" if gate["status"] == "completed"
                 else gate["conclusion"] is None), "package producer unavailable")
    steps = [s for s in gate.get("steps", []) if s["name"] == "Publish the package CLI for this attempt"]
    require(len(steps) <= 1 and (not steps or steps[0]["conclusion"] in {None, "success"}),
            "package upload did not succeed")
    return gate["status"] == "completed" or bool(steps and steps[0]["conclusion"] == "success")


def locate():
    transport = runpy.run_path(str(Path(__file__).with_name("shard-verifier-artifact.py")))
    repo, run, attempt = (os.environ[k] for k in ("GITHUB_REPOSITORY", "GITHUB_RUN_ID", "GITHUB_RUN_ATTEMPT"))
    github = transport["GitHub"](repo)
    name = f"ripr-package-{run}-{attempt}"
    event, head = os.environ["GITHUB_EVENT_NAME"], os.environ["GITHUB_SHA"]
    if event == "pull_request":
        head = json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_bytes())["pull_request"]["head"]["sha"]
    require(event in {"merge_group", "pull_request", "workflow_dispatch"} and re.fullmatch("[0-9a-f]{40}", head),
            "unsupported package request")
    start = time.monotonic()
    evidence = os.environ["GITHUB_JOB"] == "pr-evidence"
    polls = 115 if evidence else 25
    published = None
    for poll in range(polls):
        result = github.api(f"runs/{run}/artifacts?name={name}&per_page=2")
        items = result["artifacts"]
        require(type(result["total_count"]) is int and result["total_count"] == len(items) <= 1,
                "ambiguous package upload")
        if items:
            item = items[0]
            require(item["name"] == name and item["expired"] is False
                    and type(item["size_in_bytes"]) is int and 0 < item["size_in_bytes"] <= transport["LIMIT"],
                    "invalid package upload")
            source = github.api(f"runs/{run}")
            # Keep booleans, floats and numeric strings out of the REST identities.
            producer = item["workflow_run"]
            ids = (item["id"], producer["id"], producer["repository_id"], producer["head_repository_id"],
                   source["id"], source["run_attempt"], source["repository"]["id"], source["head_repository"]["id"])
            require(all(type(value) is int and value > 0 for value in ids), "invalid package source identity")
            require(source["repository"]["full_name"] == repo and str(source["id"]) == run
                    and source["event"] == event and source["head_sha"] == head
                    and str(source["run_attempt"]) == attempt, "superseded package request")
            transport["check_source"](item, {"run_id": int(run)}, source)
            print(f"package transfer ready after {time.monotonic()-start:.3f}s, polls={poll + 1}", file=sys.stderr)
            artifact = transport["positive"](item["id"])
            require(artifact < 2**53, "invalid package upload ID")
            with open(os.environ["GITHUB_OUTPUT"], "a") as out:
                print(f"id={artifact}", file=out)
            return
        if evidence and poll % 6 == 0 and current_gate(github, run, attempt, head):
            published = poll if published is None else published
        if published is not None and poll >= published + 6:
            break
        if poll < polls - 1:
            time.sleep(10)
    raise ValueError("current attempt has no package CLI upload")


def package_files():
    dest = package_dir()
    receipt, binary = dest / "package.json", dest / "ripr"
    driver = dest / "xtask"
    require(not dest.is_symlink() and set(dest.iterdir()) == {receipt, binary, driver}
            and all(not p.is_symlink() and p.is_file() for p in (receipt, binary, driver))
            and 0 < driver.stat().st_size <= 512 * 1024**2
            and 0 < receipt.stat().st_size <= 8 * 1024**2 and 0 < binary.stat().st_size <= 512 * 1024**2,
            "invalid package payload")
    return receipt, binary


def verify_evidence():
    # A step between the transfer and the producers must not silently change the CLI.
    require(os.environ["PARTITIONS"] == "2" and os.environ["GITHUB_JOB"] == "pr-evidence", "wrong evidence consumer")
    receipt, binary = package_files()
    artifact = os.environ["ISSUED_CLI_ID"]
    driver = binary.with_name("xtask")
    require(re.fullmatch(r"[1-9][0-9]{0,15}", artifact) and int(artifact) < 2**53
            and os.environ["RIPR_BIN"] == str(binary) and stat.S_IMODE(binary.stat().st_mode) == 0o500
            and os.environ["BOUND_CLI"] == f"{artifact}:{digest(receipt)}:{digest(binary)}",
            "invalid evidence CLI binding")
    require(stat.S_IMODE(driver.stat().st_mode) == 0o500
            and digest(driver) == json.loads(receipt.read_bytes())["driver"]["sha256"], "changed evidence driver")
    return driver


def run_evidence(argv):
    driver = verify_evidence()
    require(argv and argv[0] in {"ripr-pr", "ripr-review-comments", "impacted-evidence", "ripr-pr-summary",
                                "ripr-annotations", "schema-producer-sweep"}, "unexpected evidence command")
    os.execv(driver, [str(driver), *argv])


def receive_package(worker):
    receipt, binary = package_files()
    raw = receipt.read_bytes()
    doc = json.loads(raw)
    # The CLI issuer never compiles workspace tests. Its other settings must match.
    settings = worker["build_settings"].copy()
    settings.pop("RIPR_PACKED_TESTS_ROOT", None)
    require(doc["subject"] == dict(worker, job="rust-gates", build_settings=settings), "foreign package build")
    artifact = os.environ["PACKAGE_ID"]
    require(re.fullmatch(r"[1-9][0-9]{0,15}", artifact) and int(artifact) < 2**53, "invalid package ID")
    return binary, doc, artifact + ":" + hashlib.sha256(raw).hexdigest()


def check_driver(graph, driver, doc):
    image = doc["driver"]
    packages = [p["id"] for p in graph["packages"]
                if p["name"] == "xtask" and p["manifest_path"] == str(Path.cwd() / "xtask/Cargo.toml")]
    require(len(packages) == 1, "expected one xtask package")
    images = [u for u in image["units"] if u["executable"]]
    require(len(images) == 1, "expected one evidence driver")
    unit = images[0]
    require(unit["package_id"] == packages[0] and unit["target"]["kind"] == ["bin"]
            and unit["target"]["name"] == "xtask"
            and sorted(unit["features"]) == ["automation", "default", "formal-claim-plan",
                                               "formal-evidence-audit", "policy", "product",
                                               "resident-session"],
            "foreign evidence driver")
    driver.chmod(0o500)
    check_image(image, driver, unit["executable"], DRIVER_ARGS)
    require({p: file_identity(Path(p)) for p in resolved_libraries([driver])} == doc["driver_libraries"],
            "different evidence driver runtime")


def evidence_cli():
    clean_source()
    worker = subject()
    require(worker["job"] == "pr-evidence" and "RIPR_PACKED_TESTS_ROOT" not in worker["build_settings"],
            "unexpected evidence job or test-only setting")
    binary, doc, binding = receive_package(worker)
    graph = json.loads(output("cargo", "metadata", "--locked", "--offline", "--no-deps", "--format-version", "1"))
    package = doc["product"]
    binary.chmod(0o500)
    check_image(package, binary, cli_executable(package["units"], workspace_ripr(graph)))
    require({p: file_identity(Path(p)) for p in resolved_libraries([binary])} == doc["libraries"],
            "different package runtime")
    check_driver(graph, binary.with_name("xtask"), doc)
    require(worker == subject(), "evidence checkout changed")
    clean_source()
    with open(os.environ["GITHUB_OUTPUT"], "a") as out:
        print(f"binding={binding}:{package['sha256']}", file=out)


def join_package():
    raw = STAGE.read_bytes()
    require(hashlib.sha256(raw).hexdigest() == os.environ["PACKED_WORKSPACE"], "foreign workspace")
    manifest = json.loads(raw)
    worker = subject()
    require(worker == manifest["subject"] and worker["job"] == "rust-test-shard", "foreign reader")
    binary, doc, binding = receive_package(worker)
    frozen = ROOT / "ripr"
    with binary.open("rb") as src, frozen.open("xb") as dst:
        shutil.copyfileobj(src, dst)
    frozen.chmod(0o500)
    package = doc["product"]
    check_package_cli(package, manifest)
    libraries = {p: file_identity(Path(p)) for p in resolved_libraries([frozen])}
    require(libraries == doc["libraries"] and all(p in manifest["native_libraries"]
            and manifest["files"][p] == meta for p, meta in libraries.items()), "different package runtime")
    check_driver(json.loads(GRAPH.read_bytes()), binary.with_name("xtask"), doc)
    package["driver"] = doc["driver"]
    package["driver_libraries"] = doc["driver_libraries"]
    package["transfer"] = binding
    package["library_paths"] = sorted(libraries)
    manifest["package_cli"] = package
    MANIFEST.write_text(json.dumps(manifest, sort_keys=True, separators=(",", ":")))
    with open(os.environ["GITHUB_OUTPUT"], "a") as out:
        print(f"producer={digest(MANIFEST)}", file=out)


def read_producer():
    payload = MANIFEST.read_bytes()
    require(hashlib.sha256(payload).hexdigest() == os.environ["PACKED_PRODUCER"], "unexpected packed producer")
    return json.loads(payload)


def select_guide():
    """Verify the packed package selector inside a test, without running a build."""
    require(os.environ.get("RIPR_PACKED_TEST_PARTITION") in {"1", "2"}, "not a packed reader")
    require("RIPR_GUIDE_CANDIDATE_BINARY" not in os.environ, "conflicting guide candidate")
    manifest = read_producer()
    current = subject()
    # Nextest adds search directories to LD_LIBRARY_PATH. Check what this
    # process will actually load against the producer's native dependencies.
    expected = manifest["subject"].copy()
    del current["library_path"], expected["library_path"]
    require(current == expected, "foreign packed guide subject")
    require(file_identity(GRAPH) == manifest["files"][str(GRAPH)], "changed Cargo graph")
    package = manifest["package_cli"]
    check_package_cli(package, manifest)
    frozen = ROOT / "ripr"
    path = str(Path.cwd() / frozen)
    require(os.environ["RIPR_TEST_BINARY"] == path and str(frozen.resolve(strict=True)) == path
            and os.environ["RIPR_PACKED_CLI_SHA256"] == package["sha256"], "foreign packed CLI")
    for library in resolved_libraries({frozen}):
        require(library in manifest["native_libraries"]
                and file_identity(Path(library)) == manifest["files"][library], "changed package runtime")
    guide = runpy.run_path(str(Path(__file__).with_name("guide-help.py")))
    units = [u for u in package["units"] if u["executable"]]
    require(len(units) == 1, "ambiguous guide executable")
    guide["validate_artifact"](Path.cwd(), units[0])
    context = guide["source_context"](Path.cwd())
    require((context["head"], context["tree"]) == (current["checkout"], current["tree"]),
            "guide source changed")
    return path


def validate_product():
    manifest = read_producer()
    original = manifest.copy()
    full_library(original.pop("ripr_library_cfgs"))
    cli, package = original.pop("cli"), original.pop("package_cli")
    claim = original.pop("workspace_preparation")
    prepared, units, _ = workspace_preparation(claim["cargo_argv"], claim["cargo_exit"], claim["nextest_exit"])
    require(prepared == claim
            and prepared["compiler_artifacts_sha256"] == original.pop("compiler_artifacts_sha256")
            and prepared["binaries_sha256"] == original["files"][str(BINS)]["sha256"], "workspace preparation changed")
    libraries = original.pop("native_libraries")
    require(snapshot(libraries) == original, "prepared product, metadata, tool or source changed")
    require(prepared_cli(units, original) == cli, "foreign prepared CLI")
    check_package_cli(package, original)
    return manifest


def read(partition, operation):
    sample("start")
    product = validate_product()
    if operation == "run":
        # Copy up both hard-link sources before exec to preserve inode identity (#10168, #3051).
        tests = json.loads(BINS.read_bytes())["rust-binaries"]
        for name in ("ripr", "xtask::bin/xtask"):
            image = Path(tests[name]["binary-path"])
            require(not image.is_symlink(), "symlinked test binary")
            with tempfile.TemporaryDirectory(dir=image.parent) as directory:
                staged = Path(shutil.copy2(image, directory))
                require(digest(staged) == product["files"][str(image)]["sha256"], "test copy mismatch")
                staged.replace(image)
    os.environ["RIPR_TEST_BINARY"] = str((ROOT / "ripr").resolve(strict=True))
    os.environ["RIPR_PACKED_CLI_SHA256"] = product["package_cli"]["sha256"]
    config = Path(f"target/nextest/ci/packed-partition-{partition}.toml")
    tmp = Path(os.environ["RIPR_PACKED_PARTITION_TMP"])
    require(tmp.is_dir() and tmp.resolve(strict=True) == tmp and tmp.parent == Path.cwd() / "target"
            and tmp.name.startswith(f"ripr-partition-{partition}."), "foreign partition temporary directory")
    expected = "[env]\n" + "".join(
        f"{key} = {{value = {json.dumps(str(tmp))}, relative = false, force = true}}\n"
        for key in ("TMPDIR", "TMP", "TEMP"))
    require(config.read_bytes() == expected.encode(), "changed partition configuration")
    # Match the required native verifier's canonical, list-only supervisor configuration.
    tool_config = Path(os.environ["RIPR_PACKED_LIST_CONFIG"])
    require(digest(tool_config) == "7c3b5a93a9e8fc9b830282bf7c6458f4bd443aa8a6a4d56a4023c2daa1b4fabe",
            "changed Nextest listing supervisor configuration")
    verb = "run" if operation == "run" else "list"
    args = ["cargo-nextest", "nextest", "--tool-config-file", "ripr-ci:" + os.environ["RIPR_PACKED_LIST_CONFIG"], verb, "--cargo-metadata", str(GRAPH),
            "--binaries-metadata", str(BINS), "--profile", "ci"]
    if operation != "all":
        args += ["--partition", f"hash:{partition}/2"]
    else:
        require(partition == "1", "whole inventory belongs to partition one")
    args += ["--config", str(config)]
    if verb == "list":
        args += ["--color", "never", "--message-format", "oneline"]
    phase = {"run": "run", "list": "partition", "all": "full"}[operation]
    receipt = CONTEXT.parent / f"native-argv-{phase}.bin"
    receipt.write_bytes(b"".join(os.fsencode(a) + b"\0" for a in args))
    sample("exec")
    os.execvp(args[0], args)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    modes = parser.add_subparsers(dest="mode", required=True)
    commands = {
        "check-source": lambda: print(checkout_id()), "select-guide": lambda: print(select_guide()),
        "produce": produce, "package": package, "locate": locate,
        "join-package": join_package, "verify-product": validate_product, "evidence-cli": evidence_cli,
        "verify-evidence": verify_evidence,
    }
    for name in commands:
        modes.add_parser(name)
    modes.add_parser("run-evidence").add_argument("argv", nargs=argparse.REMAINDER)
    reader = modes.add_parser("read")
    reader.add_argument("partition", choices=["1", "2"])
    reader.add_argument("operation", choices=["list", "all", "run"])
    args = parser.parse_args()
    if args.mode == "run-evidence":
        run_evidence(args.argv)
    elif args.mode == "read":
        read(args.partition, args.operation)
    else:
        commands[args.mode]()
