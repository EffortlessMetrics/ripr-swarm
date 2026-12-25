"""Spot-check a validated Stryker report with the pinned package's own Vitest."""

from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import tempfile

DISAGREES = 10
UNVERIFIED = 11


def sample(files):
    """First, middle and last survivor in source order, independent of worker order."""
    survivors = []
    for path, file in files.items():
        for mutant in file["mutants"]:
            if mutant["status"] == "Survived":
                loc = mutant["location"]
                start, end = loc["start"], loc["end"]
                key = (path, start["line"], start["column"], end["line"], end["column"],
                       mutant["replacement"], mutant["id"])
                survivors.append((key, path, mutant))
    survivors.sort(key=lambda item: item[0])
    n = len(survivors)
    return [survivors[i][1:] for i in sorted({0, n // 2, n - 1})] if n else []


def replace(source, mutant):
    # Stryker uses one-based lines and UTF-16 columns, with an exclusive end.
    lines = source.split("\n")

    def offset(point):
        line, col = point["line"], point["column"]
        if not 1 <= line <= len(lines) or col < 1:
            raise ValueError("invalid source position")
        text = lines[line - 1].removesuffix("\r")
        units = text.encode("utf-16-le")
        stop = (col - 1) * 2
        if stop > len(units):
            raise ValueError("column past end of line")
        prefix = units[:stop].decode("utf-16-le")
        return sum(len(row) + 1 for row in lines[:line - 1]) + len(prefix)

    start = offset(mutant["location"]["start"])
    end = offset(mutant["location"]["end"])
    if start > end or source[start:end] == mutant["replacement"]:
        raise ValueError("invalid or ineffective edit")
    return source[:start] + mutant["replacement"] + source[end:]


def run_suite(root, report):
    # Keep test output separate from the machine-readable replay receipt.
    cmd = [str(root / "node_modules/.bin/vitest"), "run", "--no-cache",
           "--reporter=json", f"--outputFile={report}"]
    with subprocess.Popen(cmd, cwd=root, start_new_session=True) as proc:
        try:
            code = proc.wait(timeout=120)
        except subprocess.TimeoutExpired:
            os.killpg(proc.pid, signal.SIGKILL)
            raise
    result = json.loads(report.read_bytes())
    if code == 1 and not result["success"] and result["numFailedTests"] > 0:
        return result["numFailedTests"], []
    if code or not result["success"] or result["numFailedTests"] or not result["numPassedTests"]:
        raise ValueError(f"Vitest did not complete cleanly (exit {code})")
    tests = sorted((Path(suite["name"]).relative_to(root).as_posix(), test["fullName"], test["status"])
                   for suite in result["testResults"] for test in suite["assertionResults"])
    if sum(status == "passed" for _, _, status in tests) != result["numPassedTests"]:
        raise ValueError("inconsistent test inventory")
    return 0, tests


def replay(root, files, receipt, run=run_suite):
    chosen = sample(files)
    if not chosen:
        return "no_survivors"
    # Use a fresh copy per run so one probe's generated files cannot affect
    # the next. Preserve prepared output (ohash's dist/) and installed deps.
    # Keep the same absolute path. pathe includes process.cwd() in test titles.
    with tempfile.TemporaryDirectory(prefix="stryker-replay-") as tmp:
        work = Path(tmp).resolve() / "package"
        for index, probe in enumerate([None, *chosen]):
            if index:
                shutil.rmtree(work)
            shutil.copytree(root, work, symlinks=True,
                            ignore=shutil.ignore_patterns(".git", "node_modules", ".stryker-tmp", "reports"))
            (work / "node_modules").symlink_to(root / "node_modules", target_is_directory=True)
            result = work.parent / f"vitest-{index}.json"
            if probe is None:
                failed, baseline = run(work, result)
                if failed or not baseline:
                    raise ValueError("copied package has no passing baseline")
                continue
            name, mutant = probe
            path = work / name
            if (not name.startswith("src/") or ".." in Path(name).parts
                    or path.resolve() != path or not path.is_file()):
                raise ValueError("expected a regular source file under src/")
            original = files[name]["source"]
            if path.read_bytes() != original.encode():
                raise ValueError("Stryker source differs from checkout")
            record = {"file": name, "id": mutant["id"], "location": mutant["location"]}
            receipt["probes"].append(record)
            path.write_bytes(replace(original, mutant).encode())
            failed, tests = run(work, result)
            record["failed_tests"] = failed
            if failed:
                return "instrument_disagrees"
            if tests != baseline:
                raise ValueError("mutant changed the executed test inventory")
    return "sample_agrees"


def main():
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument("checkout", type=Path)
    args.add_argument("report", type=Path)
    args.add_argument("receipt", type=Path)
    opts = args.parse_args()
    receipt = {"package": opts.checkout.name, "probes": []}
    try:
        files = json.loads(opts.report.read_bytes())["files"]
        statuses = [m["status"] for f in files.values() for m in f["mutants"]]
        caught, total = statuses.count("Killed"), len(statuses)
        receipt.update(caught=caught, total=total, caught_rate=caught / total if total else None)
        status = replay(opts.checkout.resolve(), files, receipt)
    except (OSError, ValueError, TypeError, KeyError, subprocess.TimeoutExpired) as error:
        print(f"Survivor replay incomplete: {error}", file=sys.stderr)
        status = "instrument_replay_failed"
    receipt["status"] = status
    opts.receipt.write_text(json.dumps(receipt, indent=2) + "\n")
    print(f"{opts.checkout.name}: {status}")
    return {"instrument_disagrees": DISAGREES, "instrument_replay_failed": UNVERIFIED}.get(status, 0)


if __name__ == "__main__":
    sys.exit(main())
