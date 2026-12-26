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


def packet_selection(command):
    # Lock/network flags do not change which tests the command selects.
    return [w for w in command.split() if w not in ("--locked", "--offline")]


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
                product = target(words)
                require(product != ("test", "portable_consumer_packet"), "obsolete standalone packet target")
                prepared = product and host in ("all", "unix", "linux")
                if prepared:
                    targets.add(product)
                rows["ripr" if prepared else "gate"].append((n, command, host))
    for side, part in rows.items():
        require(part and len(set(part)) == len(part), "empty or duplicate declarations")
        packet, expected_host, _ = PACKET[side]
        selection = packet_selection(packet)
        require([(s, c, h) for s, group in rows.items() for _, c, h in group
                 if packet_selection(c) == selection]
                == [(side, packet, expected_host)], "missing or duplicate packet selector")
    return rows, targets


# Keep the two acceptance anchors in sync with file_policy.rs.
PACKET = {
    "gate": ("cargo test -p xtask --bin xtask --locked --offline portable_consumer", "all",
             {"portable_consumer::tests::consumer_source_does_not_search_path_or_open_a_network_client",
              "portable_consumer::tests::packet_digest_matches_the_producer_formula"}),
    "ripr": ("cargo test -p ripr --locked --offline --test suite_n_p portable_consumer_packet::", "unix",
             {"portable_consumer_packet::native_packet_analyzes_a_boundary_gap_without_path_or_compiler_fallback",
              "portable_consumer_packet::native_packet_pilot_consumes_the_summary_artifact"}),
}


def bounded(path):
    require(path.is_file() and not path.is_symlink(), "missing native policy inventory")
    limit = 64 * 1024 * 1024
    with path.open("rb") as stream:
        raw = stream.read(limit + 1)
    require(len(raw) <= limit, "oversized native policy inventory")
    return raw


def execution_list(directory, env):
    # This is the same immutable partition upload consumed by verify-test-shards.
    ci = directory.parent / "policy-list" / "nextest" / "ci"
    require(all(p.is_dir() and not p.is_symlink() for p in (ci, ci.parent, ci.parent.parent)),
            "missing independent workspace listing")
    context = bounded(ci / "run-context.txt").decode().splitlines()
    identity = [f"repository={env['GITHUB_REPOSITORY']}", f"checkout_sha={env['GITHUB_SHA']}",
                f"run_id={env['GITHUB_RUN_ID']}", f"run_attempt={env['GITHUB_RUN_ATTEMPT']}",
                "profile=ci", "shard=1/2", f"producer_sha256={env['PRODUCER']}"]
    require(context[:len(identity)] == identity and context[-1:] == ["nextest_exit=0"],
            "foreign or unsuccessful workspace listing")
    cases = {}
    for line in bounded(ci / "list-all.txt").decode().splitlines():
        binary, _, name = line.partition(" ")
        seen = cases.setdefault(binary, set())
        require(binary and name.strip() and name not in seen, "bad workspace test identity")
        seen.add(name)
    return cases


def check_selector(command, names, observed, execution):
    # Mirror the ledger's Cargo target plus optional libtest substring. Reject
    # new shapes until the consumer can interpret them without guessing.
    words = [w for w in command.split()[2:] if w not in ("--locked", "--offline")]
    require(len(words) >= 2 and words[0] in ("-p", "--manifest-path"), "unknown selector root")
    root, args = tuple(words[:2]), iter(words[2:])
    kind, binary, pattern = "", "", ""
    for arg in args:
        if not kind and arg in ("--test", "--bin", "--example", "--lib"):
            kind = arg
            binary = root[1] if kind == "--lib" else next(args, "")
            require(binary and not binary.startswith("-"), "missing selector target")
        else:
            require(not pattern and not arg.startswith("-"), "unknown native selector")
            pattern = arg
    actual = set(names)
    require(all(pattern in name for name in actual), "listed test outside native selector")
    if execution is not None:
        key = "ripr" if kind == "--lib" else "ripr::" + binary
        require({n for n in execution.get(key, ()) if pattern in n} == actual,
                "policy subjects differ from workspace listing")
    # Incompatible gate products have their own names, never the default
    # workspace list. Every pair of filters must agree on their intersection.
    previous = observed.setdefault((root, kind, binary), {})
    for other, prior in previous.items():
        require({n for n in prior if pattern in n} == {n for n in actual if other in n},
                "inconsistent native listings for one target")
    previous[pattern] = actual


def verify(ledger, directory, env):
    ids = [env[key] for key in ("ARTIFACT_ID", "ONE", "TWO", "GATE_UPLOAD", "RIPR_UPLOAD")]
    ids.append(env["VERIFIED"].split(":")[-1])
    require(len(set(ids)) == len(ids) and all(re.fullmatch("[1-9][0-9]{0,15}", i)
            and int(i) < 2**53 for i in ids), "missing or reused artifact")
    require(digest(ledger) == env["LEDGER_SHA"] and re.fullmatch("[a-f0-9]{64}", env["LOCK_SHA"]),
            "wrong policy source")
    rows, targets = partition(ledger)
    shared = dict(schema="ripr.file-policy-native-receipt.v3", repository=env["GITHUB_REPOSITORY"],
                  checkout=env["GITHUB_SHA"], tree=env["PLAN_TREE"], run=env["GITHUB_RUN_ID"],
                  attempt=env["GITHUB_RUN_ATTEMPT"], plan_digest=env["PLAN_SHA"],
                  ledger_sha256=env["LEDGER_SHA"], lock_sha256=env["LOCK_SHA"])
    for side, declared in rows.items():
        shared[side + "_count"] = len(declared)
        encoded = json.dumps(declared, ensure_ascii=False, separators=(",", ":")).encode()
        shared[side + "_sha256"] = digest(encoded)
    execution = execution_list(directory, env)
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
        observed = {}
        packet, packet_host, subjects = PACKET[side]
        for row, (line, command, host) in zip(doc["rows"], declared, strict=True):
            require(type(row["line"]) is int and (row["line"], row["command"], row["declared_host"])
                    == (line, command, host), "wrong policy selector")
            names = row["selected"]
            if host in ("windows", "macos"):
                require(names is None, "inapplicable host listed")
            else:
                require(type(names) is list and names and all(isinstance(x, str) and x.strip() for x in names)
                        and len(names) == len(set(names)), "empty or ambiguous test selection")
                if side == "gate":
                    listing = row.get("listing")
                    require(isinstance(listing, str) and names == [
                        line[:-6] for line in listing.splitlines() if line.endswith(": test")
                    ], "subjects differ from gate listing")
                check_selector(command, names, observed, execution if side == "ripr" else None)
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
