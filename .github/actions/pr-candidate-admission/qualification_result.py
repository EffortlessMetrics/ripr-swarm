"""Bind an already issued plan-v1 to observed native jobs in one attempt.

This reader never selects work. It consumes the controller's immutable plan
and the attempt job listing fetched by Result. Neither a candidate status
string nor an incomplete page may stand in for a required native step.
"""
import hashlib
import json
import os
from pathlib import Path
import re
import sys

GATES = "Ripr Rust Small on GitHub Hosted / Rust gates"
EVIDENCE = "Ripr Rust Small on GitHub Hosted / PR evidence"
PERL = "Ripr Rust Small on GitHub Hosted / Perl library tests"
PREFIX = "Ripr Rust Small tests on GitHub Hosted"
PACKED = PREFIX + " / Rust tests packed workspace"
VERIFY = PREFIX + " / Rust test shards verify"
DOCS = "Ripr Docs Gate"
EDITOR = "vscode extension e2e / vscode"
ADMIT = "Admit PR Candidate"
OWNERS = {GATES: "rust-github", EVIDENCE: "rust-github", PERL: "rust-github",
          PACKED: "rust-github-tests", VERIFY: "rust-github-tests",
          DOCS: "docs-gate", EDITOR: "vscode-e2e"}
# Multiple obligations may share one invocation. The partition verifier
# independently checks native lists, producer provenance, exact cover and JUnit.
STEPS = {
    "rust.formatting": (GATES, "Formatting preflight"),
    "rust.all_features_check": (GATES, "Strict all-features ripr Clippy"),
    "rust.clippy": (GATES, "Strict workspace Clippy"),
    "rust.workspace_tests": (VERIFY, "Check the shards are a complete, disjoint, green cover"),
    "rust.workspace_doc_tests": (GATES, "Required Rust doctests"),
    "repository.precommit": (GATES, "Repository policy preflight"),
    "evidence.promotion_honesty": (GATES, "Evidence promotion honesty"),
    "repository.agent_skills": (GATES, "Agent skill contracts"),
    "repository.dependencies": (GATES, "Repository policy preflight"),
    "repository.process_policy": (GATES, "Repository policy preflight"),
    "repository.network_policy": (GATES, "Repository policy preflight"),
    "evidence.goldens": (GATES, "Golden and fixture contracts"),
    "evidence.fixtures": (GATES, "Golden and fixture contracts"),
    "rust.workspace_preparation": (PACKED, "Build the test binaries one memory-heavy crate at a time"),
    "rust.partition_1": (PACKED, "Upload partition 1 results"),
    "rust.partition_2": (PACKED, "Upload partition 2 results"),
    "repository.covered_by": (PACKED, "Check covered-by with the prepared workspace binary"),
    "rust.lang_perl": (PERL, "Perl adapter library tests (lang-perl)"),
    "rust.rust_only_clippy": (PACKED, "Strict Rust-only ripr library Clippy"),
    "contract.capability_producers": (GATES, "Capability producer inventory"),
    "contract.capability_docs": (GATES, "Capability registry docs block"),
    "evidence.verdict_corpora": (GATES, "Verdict corpora"),
    "contract.schema_sweep": (GATES, "Schema producer sweep"),
    "evidence.wildcard_retention": (GATES, "Retain wildcard calibration producer outputs"),
    "policy.base_preparation": (GATES, "Prepare independent user-text base"),
    "policy.base_compiler_recovery": (GATES, "Recover pinned base compiler arity if needed"),
    "policy.base_format_recovery": (GATES, "Recover pinned base missed-txt match if needed"),
    "policy.base_user_text": (GATES, "User-text goldens judged by the merge-base matcher"),
    "repository.base_merge": (GATES, "Base still merges cleanly"),
    "evidence.pr": (EVIDENCE, "PR evidence"),
    "evidence.pr_exception": (EVIDENCE, "PR evidence"),
    "docs.preflight": (DOCS, "Docs policy preflight"),
    "docs.inventory": (DOCS, "Capture authenticated docs qualification inventory"),
    "docs.markdown_contracts": (DOCS, "Markdown contract tests (prose pinned by Rust tests)"),
    "docs.precommit": (DOCS, "Doc/spec gates (full precommit table)"),
    "docs.guide_contracts": (DOCS, "Markdown contract tests (ripr and repo-policy asserted docs)"),
    "docs.capabilities": (DOCS, "Capability registry checks (SUPPORT_TIERS.md, preview guide or spec change)"),
    "editor.setup": (EDITOR, "Run xvfb-run -a npm run setup:verify-editor"),
    "editor.compile": (EDITOR, "Run npm run compile"),
    "editor.package": (EDITOR, "Run npm run package"),
    "editor.e2e": (EDITOR, "Run xvfb-run -a npm run test:e2e"),
}


def require(condition, message):
    if not condition:
        raise ValueError(message)


def require_step(job, name):
    matches = [step for step in job["steps"] if step["name"] == name]
    require(len(matches) == 1 and matches[0]["status"] == "completed"
            and matches[0]["conclusion"] == "success", f"missing or unsuccessful step {name}")


def verify(raw, frame, env):
    require(hashlib.sha256(raw).hexdigest() == env["PLAN_SHA"], "wrong plan digest")
    plan = json.loads(raw)
    repo, sha = env["GITHUB_REPOSITORY"], env["GITHUB_SHA"]
    run, attempt = env["GITHUB_RUN_ID"], env["GITHUB_RUN_ATTEMPT"]
    event = env["GITHUB_EVENT_NAME"]
    # GitHub associates a PR check with H even when its checkout is the preview.
    checked = env["PR_HEAD"] if event == "pull_request" else sha
    require(event in ("merge_group", "pull_request", "workflow_dispatch")
            and re.fullmatch("[a-f0-9]{40}", checked), "invalid event subject")
    require(plan["version"] == "plan-v1" and plan["repository"] == repo
            and plan["scope"]["head"] == sha and plan["event_name"] == event
            and plan["scope"]["protected_main"] == env["PROTECTED_MAIN"]
            and plan["run_id"] == run and plan["run_attempt"] == attempt,
            "wrong plan transaction")
    jobs = frame["jobs"]
    require(type(jobs) is list and type(frame["total_count"]) is int
            and len(jobs) == frame["total_count"] and 0 < len(jobs) <= 100,
            "incomplete native job listing")
    by_name = {j["name"]: j for j in jobs}
    require(len(by_name) == len(jobs) == len({j["id"] for j in jobs}), "duplicate native job")
    wanted = {(ADMIT, "Compile and bind the protected qualification plan"),
              (ADMIT, "Preserve the issued plan for Result")}
    rows = plan["obligations"]
    require(len(rows) == len(STEPS) and {r["id"] for r in rows} == {"product." + k for k in STEPS},
            "incomplete or unknown obligation set")
    selected = set()
    for row in rows:
        job, step = STEPS[row["id"][8:]]
        require(row["producer"] == OWNERS[job] and row["disposition"] in ("execute", "not_applicable"),
                "invalid obligation owner or disposition")
        key = f"{repo}/{sha}/{run}/{attempt}/{OWNERS[job]}/{row['id']}"
        require(row["result_key"] == key, "foreign obligation key")
        if row["disposition"] == "execute":
            wanted.add((job, step))
            selected.add(job)
    expected = {owner: "skipped" for owner in OWNERS.values()}
    for job in selected:
        expected[OWNERS[job]] = "success"
    require(expected == plan["expected_results"], "wrong required producer set")
    require((GATES in selected) == (PACKED in selected) == (VERIFY in selected)
            and (GATES in selected) != (DOCS in selected)
            and (not {EVIDENCE, PERL} & selected or GATES in selected), "inconsistent product partition")
    if PACKED in selected:
        wanted.update({(ADMIT, "Format admitted integration before allocation"),
                       (PACKED, "Required Rust tests (concurrent native partitions)"),
                       (VERIFY, "Upload combined test results")})
    if GATES in selected:
        # The evidence job runs beside the gates on every event (without a PR it
        # only sets up); the PR rows of contract.schema_sweep are fed there.
        selected.add(EVIDENCE)
        wanted.add((EVIDENCE, "Schema producer sweep of PR evidence"))
        # The Perl library tests run in their own job on every event.
        selected.add(PERL)
        wanted.add((PERL, "Perl adapter library tests (lang-perl)"))
    if EDITOR in selected:
        wanted.add((EDITOR, "Run npm ci"))
    for job in selected | {ADMIT}:
        j = by_name.get(job)
        require(j and j["status"] == "completed" and j["conclusion"] == "success",
                f"missing or unsuccessful job {job}")
        require(str(j["run_id"]) == run and str(j["run_attempt"]) == attempt
                and j["head_sha"] == checked and j["labels"] == ["ubuntu-latest"]
                and type(j["runner_id"]) is int and j["runner_id"] > 0
                and type(j["id"]) is int and j["id"] > 0
                and j["html_url"] == f"https://github.com/{repo}/actions/runs/{run}/job/{j['id']}",
                f"wrong native job subject {job}")
    for job in OWNERS.keys() - selected:
        require(job not in by_name or by_name[job]["conclusion"] == "skipped",
                f"unexpected product job {job}")
    for job, step in sorted(wanted):
        require_step(by_name[job], step)
    return len(wanted)


def main():
    try:
        count = verify(Path(sys.argv[1]).read_bytes(), json.loads(Path(sys.argv[2]).read_bytes()), os.environ)
    except (ValueError, TypeError, KeyError, IndexError, OSError, RecursionError) as exc:
        print(f"::error::native plan verification refused: {exc!a}", file=sys.stderr)
        return 1
    print(f"Verified {count} distinct required native steps")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
