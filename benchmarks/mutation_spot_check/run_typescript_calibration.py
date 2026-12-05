#!/usr/bin/env python3
"""Bounded TypeScript real-mutant calibration for ripr (#12901).

For each mutant in typescript-calibration.json: copy the authored subject to
a scratch tree, apply the real source edit, run the subject's own node:test
suite, then run `ripr check --diff` on a synthetic one-hunk diff of the same
edit and read the classification on the mutated line.

A run counts as a test result only when it collected the baseline's tests, by
title, with none cancelled: then some failed is `caught` and none failed is
`missed`. Any other run is `unscoreable`: a timeout, a crash, a test file that
does not load or holds no test (node:test reports either as one test named
after the file), a different set of tests.
Unknown / weak / absent ripr verdicts are recorded as unscored; they are
never counted as successes and never rewritten as runtime outcomes.

Usage:
  python benchmarks/mutation_spot_check/run_typescript_calibration.py \
      --ripr target/debug/ripr --node node
Writes typescript-calibration-receipt.{json,md} beside this script by default.
"""
import argparse, hashlib, json, re, shutil, subprocess, sys, tempfile
from pathlib import Path

GRIP = {
    "exposed": "strongly_gripped",
    "reachable_unrevealed": "ungripped",
    "no_static_path": "ungripped",
    "weakly_exposed": "weakly_gripped",
    "infection_unknown": "activation_unknown",
    "propagation_unknown": "opaque",
    "static_unknown": "opaque",
}
SCORED_GRIPS = {"strongly_gripped", "ungripped"}
# Grips that flag a missed mutant or call it unknown; an incomplete analysis
# is neither and counts in that share's denominator only.
FLAGGED_GRIPS = ("ungripped", "weakly_gripped", "activation_unknown", "opaque")
# node:test is run with its tap reporter so the output has one shape: a
# `# Subtest: <title>` line for every test it collected and a summary.
TAP_REPORTER = "--test-reporter=tap"
SUMMARY_LINE = re.compile(r"^# (tests|pass|fail|cancelled) (\d+)\s*$", re.M)
SUBTEST = re.compile(r"^ *# Subtest: (.*)$", re.M)


def run(cmd, cwd, timeout=180):
    try:
        p = subprocess.run(cmd, cwd=cwd, capture_output=True, text=True,
                           encoding="utf-8", errors="replace", timeout=timeout)
    except subprocess.TimeoutExpired:
        return 124, "timeout"
    return p.returncode, (p.stdout or "") + (p.stderr or "")


def suite_command(node, test_command):
    """The subject's own test command with the reporter pinned."""
    return [node, TAP_REPORTER, *test_command]


def resolve_executable(value: str, root: Path) -> str:
    """A bare name is left to PATH; any other spelling is a path from the repository root."""
    p = Path(value)
    if p.is_absolute() or (len(p.parts) <= 1 and not value.startswith(".")):
        return value
    return str((root / p).resolve())


def completed_counts(output):
    """The tests, pass, fail and cancelled counts of a run; None without a summary."""
    found = dict(SUMMARY_LINE.findall(output))
    if not {"tests", "pass", "fail"} <= found.keys():
        return None
    return {name: int(found.get(name, 0)) for name in ("tests", "pass", "fail", "cancelled")}


def tests_digest(output):
    """A digest of the titles of the tests a run collected, in printed order; None when it
    collected none."""
    titles = SUBTEST.findall(output)
    if not titles:
        return None
    return hashlib.sha256("\n".join(titles).encode("utf-8")).hexdigest()[:16]


def suite_completed(exit_code, output):
    """Whether a baseline ran tests to the end: a summary, at least one test, none failed
    or cancelled."""
    counts = completed_counts(output)
    return (exit_code == 0 and counts is not None and counts["tests"] >= 1
            and counts["fail"] == 0 and counts["cancelled"] == 0
            and tests_digest(output) is not None)


def runtime_outcome(test_exit, output, baseline_tests):
    """`caught` when the suite collected the baseline's tests and some failed, `missed` when
    it collected them and none did, `unscoreable` for any other run. A test file that fails
    to load, or holds no test, is reported as one test named after the file, so its title
    is not among the baseline's."""
    counts = completed_counts(output)
    if counts is None or counts["cancelled"] or tests_digest(output) != baseline_tests:
        return "unscoreable"
    if test_exit == 0 and counts["fail"] == 0:
        return "missed"
    if test_exit == 1 and counts["fail"] >= 1:
        return "caught"
    return "unscoreable"


def copy_subject(src: Path, dst: Path):
    if dst.exists():
        shutil.rmtree(dst)
    shutil.copytree(src, dst, ignore=shutil.ignore_patterns(
        "node_modules", "__pycache__", ".pytest_cache", "*.pyc"))


def verdict_for(check: dict, rel_file: str, line: int):
    """Return (token, grip, disposition). Mirrors synthetic_diff::read_verdict."""
    complete = (check.get("analysis_outcome") or {}).get("analysis_complete") is True
    matched = []
    for f in check.get("findings", []) or []:
        probe = f.get("probe", {}) or {}
        pf = str(probe.get("file", "")).removeprefix("./")
        if pf == rel_file and probe.get("line") == line:
            matched.append(f)
    if not matched:
        return "", "", ("analysis_incomplete" if not complete else "no_finding_on_mutated_lines")
    if not complete:
        return "", "", "analysis_incomplete"
    pairs = {(f.get("classification", ""), (f.get("probe", {}) or {}).get("owner", "")) for f in matched}
    if len(pairs) != 1:
        return "", "", "ambiguous_verdict"
    token, _owner = next(iter(pairs))
    if not token:
        return "", "", "ambiguous_verdict"
    return token, GRIP.get(token, token), "canonical_precise"


def main() -> int:
    ap = argparse.ArgumentParser()
    here = Path(__file__).resolve().parent
    root = here.parents[1]
    ap.add_argument("--repo-root", default=str(root))
    ap.add_argument("--manifest", default=str(here / "typescript-calibration.json"))
    ap.add_argument("--ripr", required=True)
    ap.add_argument("--node", default="node")
    ap.add_argument("--out-json", default=str(here / "typescript-calibration-receipt.json"))
    ap.add_argument("--out-md", default=str(here / "typescript-calibration-receipt.md"))
    ap.add_argument("--scratch", default="")
    args = ap.parse_args()

    root = Path(args.repo_root).resolve()
    manifest = json.loads(Path(args.manifest).read_text(encoding="utf-8"))
    subjects = {s["name"]: s for s in manifest["subjects"]}
    args.ripr = resolve_executable(args.ripr, root)
    args.node = resolve_executable(args.node, root)
    _, ripr_version = run([args.ripr, "--version"], root)
    _, node_version = run([args.node, "--version"], root)

    scratch_root = (Path(args.scratch) if args.scratch else Path(tempfile.mkdtemp(prefix="ripr-ts-cal-"))).resolve()
    scratch_root.mkdir(parents=True, exist_ok=True)
    rows, baselines = [], {}
    try:
        for name, subj in subjects.items():
            src = root / subj["path"]
            dst = scratch_root / f"baseline-{name}"
            copy_subject(src, dst)
            code, out = run(suite_command(args.node, subj["test_command"]), dst)
            counts = completed_counts(out)
            baselines[name] = {"exit_code": code, "passed": suite_completed(code, out),
                               "tests": counts["tests"] if counts else None,
                               "tests_digest": tests_digest(out),
                               "summary_tail": out.strip().splitlines()[-1] if out.strip() else ""}
            if not baselines[name]["passed"]:
                print(f"baseline FAILED for {name}:\n{out[-2000:]}", file=sys.stderr)

        for m in manifest["mutants"]:
            subj = subjects[m["subject"]]
            src = root / subj["path"]
            work = scratch_root / f"mutant-{m['id']}"
            copy_subject(src, work)
            target = work / m["file"]
            original_text = target.read_text(encoding="utf-8")
            assert original_text.count(m["original"]) == 1, f"{m['id']}: original not unique"
            mutated_text = original_text.replace(m["original"], m["mutated"])
            line_no = original_text[:original_text.index(m["original"])].count("\n") + 1
            target.write_text(mutated_text, encoding="utf-8")

            # Runtime outcome against the subject's real tests.
            if not baselines[m["subject"]]["passed"]:
                runtime, test_exit = "unscoreable", None
            else:
                test_exit, out = run(suite_command(args.node, subj["test_command"]), work)
                runtime = runtime_outcome(test_exit, out, baselines[m["subject"]]["tests_digest"])

            # ripr verdict on the same edit (synthetic one-hunk diff).
            diff = (f"diff --git a/{m['file']} b/{m['file']}\n--- a/{m['file']}\n"
                    f"+++ b/{m['file']}\n@@ -{line_no},1 +{line_no},1 @@\n"
                    f"-{m['original']}\n+{m['mutated']}\n")
            diff_path = work / "mutant.diff"
            diff_path.write_text(diff, encoding="utf-8")
            (work / "ripr.toml").write_text('[languages]\nenabled = ["rust", "typescript"]\n', encoding="utf-8")
            token, grip, disposition = "", "", "ripr_check_failed"
            code, out = run([args.ripr, "check", "--diff", str(diff_path), "--root", str(work),
                             "--format", "json", "--quiet"], work)
            if code == 0:
                try:
                    token, grip, disposition = verdict_for(json.loads(out), m["file"], line_no)
                except json.JSONDecodeError:
                    disposition = "ripr_check_failed"
            scored = runtime in ("caught", "missed") and grip in SCORED_GRIPS and disposition == "canonical_precise"
            if scored and grip == "strongly_gripped":
                agreement = "agree" if runtime == "caught" else "overclaim"
            elif scored and grip == "ungripped":
                agreement = "agree" if runtime == "missed" else "false_gap"
            else:
                agreement = "unscored"
            rows.append({
                "id": m["id"], "subject": m["subject"], "file": m["file"], "line": line_no,
                "operator_family": m["operator_family"], "mutator": m["mutator"],
                "original": m["original"].strip(), "mutated": m["mutated"].strip(),
                "runtime_outcome": runtime, "test_exit": test_exit,
                "ripr_classification": token, "grip_class": grip,
                "disposition": disposition if scored else (disposition if disposition != "canonical_precise" else "unscored_grip"),
                "scored": scored, "agreement": agreement,
            })
            print(f"{m['id']}: runtime={runtime} ripr={token or disposition} grip={grip or '-'} {agreement}")
    finally:
        if not args.scratch:
            shutil.rmtree(scratch_root, ignore_errors=True)

    scored_rows = [r for r in rows if r["scored"]]
    tp = sum(1 for r in scored_rows if r["grip_class"] == "strongly_gripped" and r["runtime_outcome"] == "caught")
    fp = sum(1 for r in scored_rows if r["grip_class"] == "strongly_gripped" and r["runtime_outcome"] == "missed")
    fn = sum(1 for r in scored_rows if r["grip_class"] == "ungripped" and r["runtime_outcome"] == "caught")
    tn = sum(1 for r in scored_rows if r["grip_class"] == "ungripped" and r["runtime_outcome"] == "missed")
    missed_all = [r for r in rows if r["runtime_outcome"] == "missed"]
    flagged_missed = sum(1 for r in missed_all if r["grip_class"] in FLAGGED_GRIPS)
    missed_incomplete = sum(1 for r in missed_all if r["disposition"] == "analysis_incomplete")
    def rate(n, d): return (n / d) if d else None
    summary = {
        "mutants_total": len(rows),
        "operators": sorted({r["operator_family"] for r in rows}),
        "subjects": sorted({r["subject"] for r in rows}),
        "runtime_caught": sum(1 for r in rows if r["runtime_outcome"] == "caught"),
        "runtime_missed": len(missed_all),
        "runtime_unscoreable": sum(1 for r in rows if r["runtime_outcome"] == "unscoreable"),
        "scored_claim_pairs": len(scored_rows),
        "unscored": len(rows) - len(scored_rows),
        "confusion_scored_only": {"strong_caught": tp, "strong_missed_overclaim": fp,
                                  "ungripped_caught_false_gap": fn, "ungripped_missed": tn},
        "discriminator_precision": rate(tp, tp + fp),
        "discriminator_precision_counts": f"{tp}/{tp + fp}",
        "missed_recall_strict": rate(tn, tn + fp),
        "missed_recall_strict_counts": f"{tn}/{tn + fp}",
        "caught_recall": rate(tp, tp + fn),
        "caught_recall_counts": f"{tp}/{tp + fn}",
        "flagged_or_unknown_share_of_missed": rate(flagged_missed, len(missed_all)),
        "flagged_or_unknown_counts": f"{flagged_missed}/{len(missed_all)}",
        "unknowns_are_successes": False,
    }
    receipt = {
        "schema_version": "ripr-typescript-mutant-calibration-receipt-v1",
        "issue": 12901, "kind": "bounded_typescript_real_mutant_calibration",
        "agreement_method": "synthetic_diff_verdict",
        "claim_boundary": "Authored in-repo TypeScript subjects only; advisory calibration, not suite adequacy or a population estimate. Unknown/weak ripr verdicts are unscored, never successes.",
        "environment": {"ripr": ripr_version.strip(), "node": node_version.strip()},
        "baselines": baselines, "summary": summary, "mutants": rows,
    }
    Path(args.out_json).write_text(json.dumps(receipt, indent=2) + "\n", encoding="utf-8")
    lines = ["# TypeScript real-mutant calibration receipt (#12901)", "",
             "Bounded slice over authored in-repo TypeScript subjects. Runtime outcomes come from the",
             "subjects' own node:test suites; ripr verdicts come from `ripr check --diff`. Unknown or",
             "weak verdicts are unscored, never successes.", "",
             f"- ripr: `{receipt['environment']['ripr']}`; node: `{receipt['environment']['node']}`",
             f"- Mutants: {summary['mutants_total']} across operators {', '.join(summary['operators'])}",
             f"- Runtime: caught {summary['runtime_caught']}, missed {summary['runtime_missed']}, unscoreable {summary['runtime_unscoreable']}",
             f"- Scored claim pairs: {summary['scored_claim_pairs']} (unscored {summary['unscored']})",
             f"- Discriminator precision: {summary['discriminator_precision']} ({summary['discriminator_precision_counts']})",
             f"- Missed recall (strict, ungripped of scored missed): {summary['missed_recall_strict']} ({summary['missed_recall_strict_counts']})",
             f"- Caught recall (strong of scored caught): {summary['caught_recall']} ({summary['caught_recall_counts']})",
             f"- Flagged-or-unknown share of missed: {summary['flagged_or_unknown_share_of_missed']} ({summary['flagged_or_unknown_counts']}): "
             "missed mutants ripr graded `ungripped`, `weakly_gripped`, `activation_unknown` or `opaque` over all missed mutants; "
             f"the {missed_incomplete} with an incomplete analysis {'count' if missed_incomplete != 1 else 'counts'} in the denominator only.", "",
             "| Mutant | Operator | Runtime | ripr | Grip | Agreement |", "| --- | --- | --- | --- | --- | --- |"]
    for r in rows:
        lines.append(f"| {r['id']} | {r['operator_family']} | {r['runtime_outcome']} | {r['ripr_classification'] or r['disposition']} | {r['grip_class'] or '-'} | {r['agreement']} |")
    Path(args.out_md).write_text("\n".join(lines) + "\n", encoding="utf-8")
    print(json.dumps(summary, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
