"""Verify one packed native product job and its two same-attempt artifacts on a trusted worker."""
import argparse
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import stat
import subprocess
import tempfile
import zipfile

REPO = "EffortlessMetrics/ripr-swarm"
REPO_ID = 1243918801
ROOT_WORKFLOW = ".github/workflows/ripr-qualification.yml"
PACKED_JOB = "Rust qualification / Packed qualification / Rust tests packed workspace"
REQUIRED_STEPS = (
    "Verify packed control inputs",
    "Bind current planner controller",
    "Restore the planner's immutable controller by artifact ID",
    "Fence packed policy against the accepted generation",
    "Bind the test build to the checked-out group",
    "Verify hosted Rust toolchain",
    "Install CI tools",
    "Prepare locked owner-return fixture dependencies",
    "Check native queue group before repository policy",
    "Restore native policy preflight",
    "Verify transferred native policy preflight",
    "Check native queue group before test build",
    "Build the test binaries one memory-heavy crate at a time",
    "Isolate policy configuration outputs",
    "Repository policy preflight",
    "Check covered-by with the prepared workspace binary",
    "Check native queue group before required tests",
    "Prepare packed partition receipts",
    "Execute first native partition",
    "Check native queue group before second partition",
    "Execute second native partition",
    "Upload partition 1 results",
    "Upload partition 2 results",
    "Check native queue group before Perl library tests",
    "Perl adapter library tests (lang-perl)",
    "Check native queue group before Rust-only Clippy",
    "Strict Rust-only ripr library Clippy",
)
MIB = 1024 * 1024
WORKSPACE_ARGV = ["--color=auto", "test", "--no-run", "--message-format", "json-render-diagnostics",
                  "--workspace", "--locked"]

def require(value, reason):
    if not value:
        raise ValueError(reason)

def unique_pairs(pairs):
    result = {}
    for key, value in pairs:
        require(key not in result, f"duplicate JSON key {key}")
        result[key] = value
    return result

def read_json(path):
    with path.open(encoding="utf-8") as handle:
        return json.load(handle, object_pairs_hook=unique_pairs)

def sha(text, length):
    return isinstance(text, str) and re.fullmatch(f"[a-f0-9]{{{length}}}", text) is not None

def positive_int(value):
    return type(value) is int and value > 0

def git(repo, *args):
    return subprocess.check_output(["git", "--no-replace-objects", "-C", str(repo), *args],
                                   text=True).strip()

def pages(data, key):
    if isinstance(data, dict):
        data = [data]
    require(isinstance(data, list) and data, f"missing {key} API pages")
    rows = []
    for page in data:
        require(isinstance(page, dict) and isinstance(page.get(key), list), f"invalid {key} page")
        rows.extend(page[key])
    require(all(type(page.get("total_count")) is int and page["total_count"] == len(rows) for page in data),
            f"incomplete {key} pagination")
    ids = [row["id"] for row in rows]
    require(all(positive_int(i) for i in ids) and len(ids) == len(set(ids)), f"ambiguous {key} ids")
    return rows

def subject(args):
    for name in ["group", "generation", "tree"]:
        require(sha(getattr(args, name), 40), f"invalid {name}")
    require(sha(args.producer, 64) and sha(args.subject_identity, 64), "invalid producer or subject identity")
    require(args.repository == REPO and args.job_name == PACKED_JOB, "unexpected repository or caller job")
    require(re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_.-]{0,180}", args.prefix), "invalid artifact prefix")
    require(positive_int(args.run_id) and positive_int(args.attempt), "invalid native attempt")
    ids = [args.shard_1_id, args.shard_2_id]
    require(all(positive_int(i) for i in ids) and len(set(ids)) == 2, "missing or ambiguous native upload ids")
    require(git(args.control, "rev-parse", "HEAD") == args.generation, "unexpected controller checkout")
    require(git(args.subject_repo, "rev-parse", "--verify", args.group + "^{commit}") == args.group
            and git(args.subject_repo, "rev-parse", "--verify", args.group + "^{tree}") == args.tree,
            "group/tree identity mismatch")

def native_job(args):
    run = read_json(args.run_json)
    require(run["id"] == args.run_id and run["run_attempt"] == args.attempt
            and run["head_sha"] == args.group and run["event"] == "merge_group"
            and run["path"] == ROOT_WORKFLOW and run["repository"]["id"] == REPO_ID
            and run["repository"]["full_name"] == REPO and run["head_repository"]["id"] == REPO_ID,
            "foreign native run")
    require((run["status"] == "in_progress" and run["conclusion"] is None)
            or (run["status"] == "completed" and run["conclusion"] == "success"),
            "native run is not an in-progress qualification or accepted replay")
    rows = pages(read_json(args.jobs_json), "jobs")
    selected = [j for j in rows if j["name"] == PACKED_JOB]
    require(len(selected) == 1, "expected exactly one packed native job")
    job = selected[0]
    require(job["run_id"] == args.run_id and job["run_attempt"] == args.attempt
            and job["head_sha"] == args.group and job["status"] == "completed"
            and job["conclusion"] == "success" and job.get("started_at") and job.get("completed_at"),
            "packed job incomplete, unsuccessful or stale")
    require(type(job.get("runner_group_id")) is int and job["runner_group_id"] == 0
            and job["runner_group_name"] == "GitHub Actions" and job["labels"] == ["ubuntu-latest"]
            and positive_int(job.get("runner_id")) and isinstance(job.get("runner_name"), str) and job["runner_name"].strip(),
            "unexpected native runner identity")
    # The same name from a skipped fallback must never earn a required obligation.
    numbers = []
    for name in REQUIRED_STEPS:
        found = [s for s in job["steps"] if s["name"] == name]
        require(len(found) == 1 and found[0]["status"] == "completed"
                and found[0]["conclusion"] == "success" and positive_int(found[0]["number"]),
                f"missing or unsuccessful native step {name}")
        numbers.append(found[0]["number"])
    require(numbers == sorted(set(numbers)), "required native steps out of order")
    return job["id"]

def files_for(shard):
    limits = {"junit.xml":32*MIB, "run-context.txt":8192, f"list-{shard}.txt":16*MIB,
              f"shard-{shard}.status":4, "native-argv-run.bin":32768,
              "native-argv-partition.bin":32768, "nextest-list-tool-config.toml":8192}
    if shard == 1:
        limits.update({"native-argv-full.bin":32768, "list-all.txt":16*MIB, "producer.json":32*MIB,
                       "binaries.json":32*MIB, "compiler-artifacts.json":32*MIB})
    return limits

def stage_archive(archive, digest, size, shard, destination):
    # Copy only known bounded data files. No product executables, ZIP paths or permissions are restored.
    require(archive.is_file() and not archive.is_symlink() and archive.stat().st_size == size, "archive size or type")
    limits = files_for(shard)
    selected = {}
    with archive.open("rb") as handle:
        actual = hashlib.file_digest(handle, "sha256").hexdigest()
        require(digest == "sha256:" + actual, "archive SHA-256 mismatch")
        handle.seek(0)
        with zipfile.ZipFile(handle) as z:
            for member in z.infolist():
                name = PurePosixPath(member.filename).name
                if name not in limits:
                    continue
                mode = member.external_attr >> 16
                require(not member.is_dir() and stat.S_IFMT(mode) in (0, stat.S_IFREG)
                        and name not in selected and member.file_size <= limits[name], f"ambiguous or oversized {name}")
                selected[name] = member
            require(set(selected) == set(limits), "missing native files: " + ", ".join(sorted(set(limits) - set(selected))))
            for name, member in selected.items():
                with z.open(member) as src, (destination / name).open("xb") as target:
                    shutil.copyfileobj(src, target, length=65536)

def digest_file(path):
    with path.open("rb") as handle:
        return hashlib.file_digest(handle, "sha256").hexdigest()

def workspace_inputs(args, manifest):
    import tomllib
    identity = manifest["subject"]
    for key, expected in {"repository": args.repository, "checkout": args.group, "event": "merge_group",
                          "run": str(args.run_id), "attempt": str(args.attempt)}.items():
        require(identity.get(key) == expected, f"workspace preparation has foreign {key}")
    require(identity["build_settings"].get("CARGO_PROFILE_DEV_DEBUG") == "0", "wrong workspace build profile")
    channel = tomllib.loads(accepted_blob(args, "rust-toolchain.toml").decode())["toolchain"]["channel"]
    compiler = identity["rustc"].splitlines()
    require(re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", channel) and compiler
            and compiler[0].split()[:2] == ["rustc", channel]
            and f"release: {channel}" in compiler and "host: x86_64-unknown-linux-gnu" in compiler,
            "workspace compiler differs from accepted policy")
    workspace = PurePosixPath(identity["workspace"])
    require(workspace.is_absolute() and ".." not in workspace.parts, "invalid producer workspace")
    configs = identity["cargo_configs"]
    require(isinstance(configs, dict) and all(PurePosixPath(k).is_absolute() and sha(v, 64)
                                               for k, v in configs.items()), "malformed Cargo configuration identities")
    for path in ["Cargo.lock", ".config/nextest.toml", ".cargo/config", ".cargo/config.toml"]:
        entry = git(args.subject_repo, "ls-tree", args.group, "--", path)
        is_config = path.startswith(".cargo/")
        if is_config and not entry:
            require(str(workspace / path) not in configs, f"untracked Cargo configuration {path}")
            continue
        fields = entry.split("\t", 1)
        require(len(fields) == 2 and fields[1] == path and fields[0].split()[:2] == ["100644", "blob"],
                f"missing or non-regular workspace input {path}")
        data = subprocess.check_output(["git", "--no-replace-objects", "-C", str(args.subject_repo),
                                        "cat-file", "blob", args.group + ":" + path])
        expected = hashlib.sha256(data).hexdigest()
        actual = configs.get(str(workspace / path)) if is_config else manifest["files"][path]["sha256"]
        require(actual == expected, f"workspace preparation differs from {path} on the group tree")

def verify_workspace_preparation(args, shard):
    manifest_path = shard / "producer.json"
    require(digest_file(manifest_path) == args.producer, "workspace preparation producer mismatch")
    manifest = read_json(manifest_path)
    workspace_inputs(args, manifest)
    proof = manifest["workspace_preparation"]
    require(proof["schema"] == "ripr-workspace-preparation-v1" and proof["cargo_argv"] == WORKSPACE_ARGV,
            "workspace preparation changed Cargo selection")
    for field in ("cargo_exit", "nextest_exit"):
        require(type(proof.get(field)) is int and proof[field] == 0, f"workspace preparation {field} did not succeed")
    compiler_path = shard / "compiler-artifacts.json"
    compiler_sha = digest_file(compiler_path)
    binaries_sha = digest_file(shard / "binaries.json")
    require(proof["compiler_artifacts_sha256"] == manifest["compiler_artifacts_sha256"] == compiler_sha
            and proof["binaries_sha256"] == manifest["files"]["target/nextest/ci/prepared/binaries.json"]["sha256"] == binaries_sha,
            "workspace preparation compiler or inventory handoff differs")
    binaries = read_json(shard / "binaries.json")
    build = binaries["rust-build-meta"]
    target = PurePosixPath(build["target-directory"])
    require(target.is_absolute() and ".." not in target.parts, "invalid prepared target directory")
    supervisor = target / "debug/xtask"
    non_tests = build["non-test-binaries"]
    require(isinstance(non_tests, dict) and any(target / row["path"] == supervisor
            for rows in non_tests.values() for row in rows), "Nextest inventory lacks the prepared listing supervisor")
    binary = manifest["files"].get(str(supervisor), {})
    require(binary.get("resolved") == str(supervisor) and sha(binary.get("sha256"),64)
            and type(binary.get("mode")) is int and 0 < binary["mode"] <= 0o777 and binary["mode"] & 0o111,
            "missing or non-executable producer-bound listing supervisor")
    units = read_json(compiler_path)
    require(isinstance(units, list) and units, "missing workspace compiler units")
    fresh = 0
    for unit in units:
        target = unit["target"]
        require(isinstance(unit["package_id"], str) and unit["package_id"]
                and isinstance(target["name"], str) and target["name"]
                and isinstance(target["kind"], list) and target["kind"] and all(isinstance(k, str) and k for k in target["kind"])
                and isinstance(unit["features"], list) and all(isinstance(f, str) and f for f in unit["features"])
                and type(unit["profile"]["test"]) is bool and type(unit["fresh"]) is bool,
                "incomplete workspace compiler-unit identity")
        if unit["fresh"]:
            fresh += 1
    require(type(proof.get("fresh_units")) is int and proof["fresh_units"] == fresh
            and type(proof.get("rebuilt_units")) is int and proof["rebuilt_units"] == len(units) - fresh,
            "workspace preparation compiler freshness differs")

def native_artifact(artifact, args):
    provenance = artifact["workflow_run"]
    require(artifact["expired"] is False and positive_int(artifact["size_in_bytes"])
            and provenance["id"] == args.run_id and provenance["head_sha"] == args.group
            and provenance["repository_id"] == REPO_ID and provenance["head_repository_id"] == REPO_ID,
            "expired or foreign native artifact")

def stage_artifacts(args, work):
    rows = pages(read_json(args.artifacts_json), "artifacts")
    for prefix in ("rust-dag-policy-preflight", "rust-dag-controller"):
        name = f"{prefix}-{args.run_id}-{args.attempt}"
        transfers = [row for row in rows if row["name"] == name]
        require(len(transfers) == 1, f"missing or ambiguous {prefix} transfer")
        native_artifact(transfers[0], args)
        require(re.fullmatch(r"sha256:[a-f0-9]{64}", transfers[0]["digest"]), f"missing {prefix} archive digest")
    output = work / "shards"
    output.mkdir()
    for shard, artifact_id in enumerate((args.shard_1_id, args.shard_2_id), 1):
        name = f"{args.prefix}-nextest-shard-{shard}-{args.attempt}"
        matches = [row for row in rows if row["name"] == name]
        require(len(matches) == 1 and matches[0]["id"] == artifact_id, "wrong native upload id or name")
        artifact = matches[0]
        native_artifact(artifact, args)
        path = output / name
        path.mkdir()
        stage_archive(args.evidence_dir / f"{artifact_id}.zip", artifact["digest"],
                      artifact["size_in_bytes"], shard, path)
    verify_workspace_preparation(args, output / f"{args.prefix}-nextest-shard-1-{args.attempt}")
    return output

def accepted_blob(args, path):
    info = git(args.control, "ls-tree", args.generation, "--", path)
    fields = info.split("\t", 1)
    require(len(fields) == 2 and fields[1] == path and fields[0].split()[:2] == ["100644","blob"],
            f"expected regular trusted source {path}")
    return subprocess.check_output(["git", "--no-replace-objects", "-C", str(args.control),
                                    "cat-file", "blob", args.generation + ":" + path])

def run_adjudicator(args, work, evidence):
    import tomllib
    # Materialize immutable blobs from C. Cargo never follows the product checkout's
    # manifests, build scripts, configuration, environment additions or verifier binary.
    source = work / "accepted"
    support = Path("tools/ci/qualification-verifier")
    for path in [support/"Cargo.toml", support/"Cargo.lock", support/"main.rs", Path("xtask/src/verify_test_shards.rs")]:
        dst = source / path
        dst.parent.mkdir(parents=True, exist_ok=True)
        dst.write_bytes(accepted_blob(args, path.as_posix()))
    toolchain = tomllib.loads(accepted_blob(args,"rust-toolchain.toml").decode())["toolchain"]["channel"]
    require(re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", toolchain), "expected an exact accepted Rust toolchain")
    env = {k: os.environ[k] for k in ["PATH","HOME","RUSTUP_HOME","CARGO_HOME","SSL_CERT_FILE"] if k in os.environ}
    env.update(RUSTUP_TOOLCHAIN=toolchain, CARGO_BUILD_JOBS="1", CARGO_INCREMENTAL="0", CARGO_PROFILE_DEV_DEBUG="0")
    version = subprocess.check_output(["rustc","--version"], cwd=source, env=env, text=True).split()
    require(version[:2] == ["rustc",toolchain], "unexpected policy compiler")
    target = work / "trusted-verifier"
    subprocess.run(["cargo","build","--locked","--manifest-path",str(source/support/"Cargo.toml"),"-j","1",
                    "--target-dir",str(target)],cwd=source,env=env,check=True)
    verify_shards(args, work, evidence, target/"debug"/"qualification-shards", env)

def verify_shards(args, work, evidence, binary, env):
    verdict = work / "verified"
    subprocess.run([str(binary),"--dir",str(evidence),"--artifact",args.prefix,
                    "--repository",args.repository,"--sha",args.group,"--run-id",str(args.run_id),"--attempt",str(args.attempt),
                    "--shards","2","--packed","--producer-id",args.producer,"--require-native-list-supervision",
                    "--out",str(verdict)],cwd=args.subject_repo,env=env,check=True)
    require(all((verdict/name).is_file() and (verdict/name).stat().st_size > 0
                for name in ["junit.xml","run-context.txt","shards-summary.txt"]), "incomplete adjudicator output")

def run(args):
    # A fresh attempt cannot consume last attempt's success file after a refusal.
    require(not args.out.exists() and not args.out.is_symlink(), "receipt destination must be fresh")
    subject(args)
    require(git(args.subject_repo, "diff-tree", "--no-commit-id","--name-only","-r",args.generation,args.group,"--",
                "tools/ci/packed-nextest.py","tools/ci/run-packed-partitions.sh") == "",
            "packed selection source changed relative to control")
    job_id = native_job(args)
    with tempfile.TemporaryDirectory(prefix="qualification-product-",dir=os.environ.get("RUNNER_TEMP")) as temp:
        work = Path(temp).resolve()
        dirs = [args.subject_repo.resolve(), args.control.resolve()]
        require(all(not work.is_relative_to(root) for root in dirs), "verifier temp must be independent of checkouts")
        evidence = stage_artifacts(args,work)
        run_adjudicator(args,work,evidence)
    receipt = {"schema":"ripr-packed-qualification-v2","repository":args.repository,"generation":args.generation,
               "group":args.group,"tree":args.tree,"subject_identity":args.subject_identity,"run_id":str(args.run_id),
               "run_attempt":str(args.attempt),"producer_sha256":args.producer,"artifact_ids":[args.shard_1_id,args.shard_2_id],
               "job_id":job_id,"workspace_nextest":"success","rust_only_clippy":"success","perl_library_tests":"success",
               "covered_by":"success","workspace_preparation":"success","ci_policy":"success"}
    # Publish a complete receipt without replacing previous-attempt evidence.
    with tempfile.NamedTemporaryFile(dir=args.out.parent, mode="w", encoding="utf-8") as handle:
        handle.write(json.dumps(receipt, sort_keys=True, separators=(",",":")) + "\n")
        handle.flush()
        os.link(handle.name, args.out)

def main():
    parser=argparse.ArgumentParser(description=__doc__)
    for key in ["control","subject-repo","evidence-dir","run-json","jobs-json","artifacts-json","out"]:
        parser.add_argument("--"+key,type=Path,required=True)
    for key in ["repository","generation","group","tree","subject-identity","producer","prefix"]:
        parser.add_argument("--"+key,required=True)
    for key in ["run-id","attempt","shard-1-id","shard-2-id"]:
        parser.add_argument("--"+key,required=True,type=int)
    parser.add_argument("--job-name",default=PACKED_JOB)
    try:
        run(parser.parse_args())
    except (ValueError, KeyError, TypeError, OSError, zipfile.BadZipFile, subprocess.CalledProcessError) as error:
        parser.exit(1,f"packed qualification refused: {error}\n")

if __name__ == "__main__":
    main()
