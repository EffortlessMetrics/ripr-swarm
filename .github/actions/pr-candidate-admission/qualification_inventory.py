"""Check both native file-policy receipts against G's committed ledger.

Run in Result from the accepted controller. The hosted worker enumerates
the binary names and tests. Result independently reconstructs the declared
partition, including repeated commands on different ledger entries.
"""
import hashlib
import json
import os
from pathlib import Path
import re
import sys
import tomllib


def require(condition, message):
    if not condition:
        raise ValueError(message)


def digest(raw):
    return hashlib.sha256(raw).hexdigest()


def unique(pairs):
    result = dict(pairs)
    require(len(result) == len(pairs), "duplicate receipt key")
    return result


def target(words):
    if words[:4] != ["cargo", "test", "-p", "ripr"]:
        return None
    found = None
    filtered = False
    args = iter(words[4:])
    for word in args:
        if word in ("--offline", "--locked"):
            continue
        if not found and word == "--lib":
            found = ("lib", "ripr")
        elif not found and word == "--test":
            name = next(args, "")
            if not name or name.startswith("-"):
                return None
            found = ("test", name)
        elif not filtered and not word.startswith("-"):
            filtered = True
        else:
            return None
    return found


def partition(raw):
    text = raw.decode()
    entries = tomllib.loads(text)["allow"]
    headers = [n for n, line in enumerate(text.split("\n"), 1)
               if line.strip().split("#", 1)[0].strip() == "[[allow]]"]
    rows = {"gate": [], "ripr": []}
    targets = set()
    for n, entry in zip(headers, entries, strict=True):
        for host in ("all", "unix", "windows", "linux", "macos"):
            key = "covered_by" if host == "all" else "covered_by_" + host
            for command in entry.get(key, []):
                words = command.split()
                if words[:2] != ["cargo", "test"]:
                    continue
                prepared = target(words) if host in ("all", "unix", "linux") else None
                if prepared:
                    targets.add(prepared)
                rows["ripr" if prepared else "gate"].append((n, command, host))
    for part in rows.values():
        require(part and len(set(part)) == len(part), "empty or duplicate declarations")
    return rows, targets


# Keep the two acceptance anchors in sync with file_policy.rs.
PACKET = {
    "gate": ("cargo test -p xtask --bin xtask --locked --offline portable_consumer", "all",
             {"portable_consumer::tests::consumer_source_does_not_search_path_or_open_a_network_client",
              "portable_consumer::tests::packet_digest_matches_the_producer_formula"}),
    "ripr": ("cargo test -p ripr --locked --offline --test portable_consumer_packet", "unix",
             {"native_packet_analyzes_a_boundary_gap_without_path_or_compiler_fallback",
              "native_packet_pilot_consumes_the_summary_artifact"}),
}


def bounded(path):
    require(path.is_file() and not path.is_symlink(), "missing native policy inventory")
    limit = 64 * 1024 * 1024
    with path.open("rb") as stream:
        raw = stream.read(limit + 1)
    require(len(raw) <= limit, "oversized native policy inventory")
    return raw


def verify(ledger, directory, env):
    ids = [env[key] for key in ("ARTIFACT_ID", "ONE", "TWO", "GATE_UPLOAD", "RIPR_UPLOAD")]
    ids.append(env["VERIFIED"].split(":")[-1])
    require(len(set(ids)) == len(ids) and all(re.fullmatch("[1-9][0-9]{0,15}", i)
            and int(i) < 2**53 for i in ids), "missing or reused artifact")
    require(digest(ledger) == env["LEDGER_SHA"] and re.fullmatch("[a-f0-9]{64}", env["LOCK_SHA"]),
            "wrong policy source")
    rows, targets = partition(ledger)
    shared = dict(schema="ripr.file-policy-native-receipt.v2", repository=env["GITHUB_REPOSITORY"],
                  checkout=env["GITHUB_SHA"], tree=env["PLAN_TREE"], run=env["GITHUB_RUN_ID"],
                  attempt=env["GITHUB_RUN_ATTEMPT"], plan_digest=env["PLAN_SHA"],
                  ledger_sha256=env["LEDGER_SHA"], lock_sha256=env["LOCK_SHA"])
    for side, declared in rows.items():
        shared[side + "_count"] = len(declared)
        encoded = json.dumps(declared, ensure_ascii=False, separators=(",", ":")).encode()
        shared[side + "_sha256"] = digest(encoded)
    toolchains = set()
    products = None
    for side, declared in rows.items():
        raw = bounded(directory / f"file-policy-native-{side}.json")
        receipt = json.loads(env[side.upper() + "_RECEIPT"], object_pairs_hook=unique)
        doc = json.loads(raw, object_pairs_hook=unique)
        expected = dict(shared, side=side, producer="" if side == "gate" else env["PRODUCER"],
                        status="full_proof_pending" if side == "gate" else "prepared_verified")
        require(json.dumps(receipt, sort_keys=True) == json.dumps(dict(expected, inventory_sha256=digest(raw)), sort_keys=True)
                and json.dumps(doc["context"], sort_keys=True) == json.dumps(expected, sort_keys=True)
                and doc["host"] == "linux", "wrong inventory or producer transaction")
        require(doc["cargo"].startswith("cargo ") and doc["rustc"].startswith("rustc "),
                "missing compiler identity")
        toolchains.add((doc["cargo"], doc["rustc"]))
        packet, packet_host, subjects = PACKET[side]
        require(sum(c == packet for _, c, _ in declared) == 1, "missing or duplicate packet selector")
        for row, (line, command, host) in zip(doc["rows"], declared, strict=True):
            require(type(row["line"]) is int and (row["line"], row["command"], row["declared_host"])
                    == (line, command, host), "wrong policy selector")
            names = row["selected"]
            if host in ("windows", "macos"):
                require(names is None, "inapplicable host listed")
            else:
                require(type(names) is list and names and all(isinstance(x, str) and x.strip() for x in names)
                        and len(names) == len(set(names)), "empty or ambiguous test selection")
            if command == packet:
                require(host == packet_host and subjects.issubset(names)
                        and not any(re.search(r"[,\[\];\s]", n) for n in names), "wrong packet subjects")
        if side == "gate":
            require(doc["products"] is None, "gate claimed prepared products")
        else:
            products = doc["products"]
    require(len(toolchains) == 1, "different policy toolchains")
    require(len(products) == len(targets) and {(p["kind"], p["target"]) for p in products}
            == targets, "incomplete prepared targets")
    raw = bounded(directory / "producer.json")
    require(digest(raw) == env["PRODUCER"], "foreign policy producer")
    manifest = json.loads(raw, object_pairs_hook=unique)
    files = manifest["files"]
    raw = bounded(directory / "binaries.json")
    require(digest(raw) == files["target/nextest/ci/prepared/binaries.json"]["sha256"], "foreign binary inventory")
    native = json.loads(raw, object_pairs_hook=unique)
    meta = native["rust-build-meta"]
    cfgs = manifest["ripr_library_cfgs"]
    require(type(cfgs) is list and all(isinstance(c, str) and c.strip()
            and not c.startswith("ripr_lib_test") for c in cfgs), "invalid library selection")
    bins, packages = set(), set()
    for item in products:
        name = item["target"]
        key = "ripr" if item["kind"] == "lib" else "ripr::" + name
        binary = native["rust-binaries"][key]
        path, package = binary["binary-path"], binary["package-id"]
        out = Path(meta["target-directory"]) / meta["build-script-out-dirs"][package]
        sha = files[path]["sha256"]
        require(binary["kind"] == item["kind"] and binary["binary-name"] == name and path and package
                and meta["target-directory"] and meta["build-script-out-dirs"][package]
                and re.fullmatch("[a-f0-9]{64}", sha) and item["product"] == dict(package=package,
                    executable=path, sha256=sha, build_script_out_dir=out.as_posix(), library_cfgs=cfgs),
                "policy target differs from the prepared binary")
        bins.add(path)
        packages.add(package)
    require(len(bins) == len(products) and len(packages) == 1, "ambiguous prepared product")
    return sum(map(len, rows.values()))


if __name__ == "__main__":
    count = verify(Path(sys.argv[1]).read_bytes(), Path(sys.argv[2]), os.environ)
    print(f"Verified {count} native policy declarations")
