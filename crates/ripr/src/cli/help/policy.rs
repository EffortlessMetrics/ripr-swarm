pub(super) const EVIDENCE_HEALTH_HELP: &str = r#"Summarize how strong the current static evidence looks across the workspace.

Usage: ripr evidence-health [--root PATH] [--out PATH] [--out-md PATH]
                            [--mutation-calibration PATH] [--quiet]

Options:
  --root PATH                    Workspace root to summarize. Defaults to the
                                 current directory, then walks up to the
                                 enclosing workspace or package, or the git
                                 top level; `--root .` pins this directory.
  --out PATH                     JSON output path. Defaults to
                                 target/ripr/reports/evidence-health.json; a
                                 relative path resolves against the resolved
                                 root.
  --out-md PATH                  Markdown output path. Defaults to
                                 target/ripr/reports/evidence-health.md; a
                                 relative path resolves against the resolved
                                 root.
  --mutation-calibration PATH    Optional imported mutation-calibration JSON for
                                 calibration availability counts (read as typed
                                 from the current directory).
  --quiet                        Silence the stderr progress lines (also
                                 RIPR_QUIET).

The command analyzes the workspace under --root afresh (reusing the seam cache
under target/ripr/cache); it does not read earlier reports. Relative --out and
--out-md paths, and their defaults, are under the current directory.

The evidence-health report is an advisory Lane 1 analyzer-health view. It
summarizes seam grip classes, missing discriminators, observed values, related
test confidence, oracle strength, unknown static stages, and optional imported
calibration availability. It does not change analyzer behavior, run mutation
testing, edit source files, configure CI policy, or make gate decisions.
"#;
pub(super) const REVIEW_COMMENTS_HELP: &str = r#"Write advisory PR test guidance on changed lines (does not post to GitHub).

Usage: ripr review-comments [--root PATH] --base SHA --head SHA
                            [--gap-ledger PATH | --check-output PATH]
                            [--suppression-policy PATH] [--out PATH]
                            [--timeout-ms MS]

Options:
  --root PATH    Workspace root. Defaults to current directory.
  --base SHA     Pull-request base revision.
  --head SHA     Pull-request head revision.
  --gap-ledger PATH
                 Optional gap decision ledger JSON; when supplied, changed-line
                 repair cards come only from `projection_eligibility.pr_comment`
                 GapRecord targets.
  --check-output PATH
                 Optional producer-generated `ripr check --json` artifact.
                 Its typed analysis outcome is projected without rerunning the
                 producer; incomplete input remains incomplete guidance. Findings
                 that artifact marks `suppressed` stay in the `suppressed` array
                 (not `comments`), so `gate evaluate` does not block on them.
  --suppression-policy PATH
                 Explicit opt-in suppression policy (same file and semantics as
                 `ripr check --suppression-policy`, root-relative when not
                 absolute; a missing or malformed file is an error). Matching
                 seams move to the `suppressed` array with reason
                 `suppressed_by_policy`, which `gate evaluate` treats as
                 non-blocking. Not combinable with `--gap-ledger`. The default
                 `.ripr/suppressions.toml` is never applied implicitly.
  --out PATH     JSON output path. Defaults to target/ripr/review/comments.json
                 under --root.
  --timeout-ms MS
                 Cooperative analysis budget (default 600000ms), checked at
                 safe boundaries. Non-preemptible operations can overrun it.
                 Use an outer orchestration wrapper for a hard process bound.

Environment variables:
  RIPR_REVIEW_GUIDANCE_MAX_INDEX_FILES
                                 Maximum unique input files: analyzable workspace
                                 plus present changed owner-attribution inputs.
                                 Refuses as review_guidance_oversized before
                                 owner indexing or loading the workspace corpus.
                                 Receipt status is failed with the named
                                 limitation; no guidance artifacts are published.
                                 Default: 5000. Must be a positive integer.
  RIPR_REVIEW_GUIDANCE_MAX_PAYLOAD_BYTES
                                 Byte budget for those inputs plus changed diff
                                 text. Same named refusal; default: 268435456
                                 (256 MiB). Must be a positive integer.

These are input-admission limits, not an RSS or completion guarantee. Raise
only on a measured, sufficiently resourced runner, or reduce the workspace
inputs. Narrowing only the diff does not reduce the workspace file count.
Help remains available when either environment override is malformed.

The review-comments command writes a bounded advisory PR guidance report as
JSON plus a sibling Markdown file. It joins existing static seam evidence with
the changed-line diff by default and only places line guidance on changed
lines. When `--gap-ledger` is supplied, it does not rerun analysis; it renders
only eligible PR-local repair cards from explicit GapRecord records. It does
not post to GitHub, edit source, generate tests, run mutation testing, or make
CI blocking by default.
"#;
pub(super) const GATE_HELP: &str = r#"Evaluate the optional pass/fail gate against existing PR guidance (advisory unless explicitly enabled).

Usage: ripr gate evaluate [--pr-guidance PATH | --gap-ledger PATH] [--mode MODE]
                          [--out PATH] [--out-md PATH]
                          [further inputs: see Options below]
       ripr gate check --base REV [--head REV] [--mode MODE] [--label LABEL]...
                       [--labels-json PATH] [check options: see below]

`gate check` is the one-command CI gate: it runs `ripr review-comments` for
--base..--head, then `gate evaluate` over the guidance it wrote, and exits like
`gate evaluate`: 0 pass/advisory/acknowledged, 3 blocked, 2 config_error. It
defaults to --mode acknowledgeable, so an eligible new gap blocks unless the PR
carries the waiver label. If review-comments cannot complete, the previous
guidance document is not reused: the decision is config_error (exit 2).

Check options:
  --base REV                          Required. Base revision of the change, for
                                      example origin/main.
  --head REV                          Head revision. Defaults to HEAD.
  --timeout-ms N                      Passed to review-comments.
  --suppression-policy PATH           Passed to review-comments; suppressed
                                      seams are non-blocking.
  --guidance-out PATH                 Guidance JSON path. Defaults to
                                      target/ripr/review/comments.json under
                                      --root. Any existing file there (and its
                                      .md) is removed before the run, and again
                                      if review-comments fails.
  --mode MODE                         Same modes as gate evaluate, but defaults
                                      to acknowledgeable.
  --root, --label, --labels-json, --acknowledgement-label, --exception-policy,
  --acknowledgements, --baseline, --out, --out-md
                                      As for gate evaluate.

gate check produces its own guidance, so it does not accept --pr-guidance,
--gap-ledger or the other evaluate-only inputs (--repo-exposure, --sarif-policy,
--agent-verify, --agent-receipt, --recommendation-calibration, --mutation-calibration);
run review-comments and gate evaluate yourself to supply them.

Evaluate options:
  --root PATH                         Workspace root. Must be an existing
                                      directory. Defaults to current directory.
  --repo-exposure PATH                Optional repo-exposure JSON input.
  --pr-guidance PATH                  Optional PR guidance JSON from `ripr
                                      review-comments`.
  --gap-ledger PATH                   Optional gap decision ledger JSON; when
                                      supplied, gate candidates come from
                                      repairable GapRecord projection targets.
  --sarif-policy PATH                 Optional SARIF policy JSON input.
  --labels-json PATH                  Optional JSON labels: an array, or an
                                      object with a `labels` array. Each label
                                      is a string or an object with `name`
                                      (the `gh pr view --json labels` shape).
  --label LABEL                       Repeatable current PR label input.
  --agent-verify PATH                 Optional agent verify JSON input.
  --agent-receipt PATH                Optional agent receipt JSON input.
  --recommendation-calibration PATH   Optional recommendation calibration JSON
                                      input.
  --mutation-calibration PATH         Optional imported mutation calibration
                                      JSON input.
  --baseline PATH                     Explicit baseline for baseline-check or
                                      calibrated-gate.
  --exception-policy PATH             Optional quality-gate-exceptions TOML
                                      ledger. Enforces per-exception expiry
                                      (expired entries block), review-after
                                      deadlines (block or warn per the ledger's
                                      due_review), required_active entries
                                      (missing ones block), and status = "final"
                                      ledgers (any active exception blocks).
                                      Active exceptions and violations are
                                      reported in the gate-decision JSON and
                                      Markdown. A missing or malformed ledger is
                                      a config_error (fail-closed).
  --acknowledgements PATH             Optional structured acknowledgement ledger
                                      (TOML, schema_version = 1). Scoped rows
                                      bind to canonical_gap_id; legacy labels
                                      retain global compatibility disclosure.
  --mode MODE                         visible-only, acknowledgeable,
                                      baseline-check, or calibrated-gate.
                                      Defaults to visible-only.
  --acknowledgement-label LABEL       Repeatable acknowledgement label. Defaults
                                      to ripr-waive.
  --out PATH                          JSON output path. Defaults to
                                      target/ripr/reports/gate-decision.json
                                      under --root.
  --out-md PATH                       Markdown output path. Defaults to --out
                                      with .md extension.

The gate evaluator is read-only policy over existing RIPR evidence. It writes
JSON and Markdown before returning exit 3 for a completed `blocked` decision
or exit 2 for a completed `config_error` (evaluation could not complete). A
`--root` that does not exist or is not a directory fails closed with exit 2
and a message naming the root; evaluation does not start and no decision
report is written. It does not post comments, edit source,
generate tests, run mutation testing, upload SARIF, mutate GitHub state, or
change generated workflow defaults.

Output discipline: JSON and Markdown are written to `--out` and `--out-md`
(with the documented defaults); stdout contains human `Wrote ...` status lines,
not the JSON report. Capture the report files for machine consumers. When
`--mode` is omitted and stderr is non-interactive, ripr prints a warning that
the visible-only default records evidence without blocking, after a completed
evaluation. Missing-input usage errors and `config_error` reports stay quiet.
An explicit `--mode visible-only` is quiet; blocking modes remain opt-in.

Reading the status: visible-only never blocks on findings, so a completed
visible-only run reads `advisory` (or `blocked` on an exception-policy
violation), including a run that recorded nothing; the Markdown report says so
when that is the case. `pass` is reachable only in an enforcing mode
(acknowledgeable, baseline-check, calibrated-gate). In visible-only, read the
`summary` counts and `warnings`, not `status`, to tell whether anything was
found.

Examples:
  # reproduce the CI gate locally; commit first, it reads committed history only
  ripr gate check --base origin/main --mode baseline-check --baseline .ripr/gate-baseline.json
  # same run once the PR carries the waiver label (default ripr-waive; acknowledgeable mode)
  ripr gate check --base origin/main --label ripr-waive
  # record a decision without blocking, as the input for `ripr baseline create`
  ripr gate check --base origin/main --mode visible-only
  # evaluate guidance you already have
  ripr gate evaluate --pr-guidance target/ripr/review/comments.json --mode visible-only
"#;
pub(super) const BASELINE_HELP: &str = r#"Create, diff, and shrink a reviewed baseline of acknowledged test gaps.

Usage:
  ripr baseline create (--from PATH | --from-check PATH) [--root PATH]
                       [--out PATH] [--dry-run] [--force]
  ripr baseline diff --baseline PATH --current PATH [--root PATH]
                     [--out PATH] [--out-md PATH]
  ripr baseline update --baseline PATH --current PATH --remove-resolved
                       [--migrate-legacy-identities] [--root PATH]
                       [--out PATH]
  ripr baseline update --baseline PATH --current PATH
                       --migrate-legacy-identities [--root PATH] [--out PATH]

Create options:
  --from PATH    Gate-decision JSON from `ripr gate evaluate` or `ripr gate
                 check`. A decision with status config_error is refused: that
                 run evaluated nothing.
  --from-check PATH
                 Whole-repository `ripr check --format json` artifact, from
                 `ripr check --candidate-tree HEAD`. Baselines the gap
                 classes weakly_exposed, reachable_unrevealed and no_static_path
                 of the entire tree. Refuses a diff-scoped or incomplete artifact.
                 Give exactly one of --from or --from-check.
  --root PATH    Repository root. Defaults to the current directory, then walks up to the
                 enclosing workspace or package, or the git top level; `--root .` pins this
                 directory. The default and relative --out path resolve against it; --from
                 and --from-check are read as typed from the current directory.
  --out PATH     Baseline ledger path. Defaults to .ripr/gate-baseline.json under the root;
                 a relative path resolves against the root.
  --dry-run      Print the baseline ledger JSON without writing.
  --force        Overwrite an existing baseline ledger.

Diff options:
  --baseline PATH    Required. Reviewed baseline ledger, for example
                     .ripr/gate-baseline.json.
  --current PATH     Current evidence: gate-decision JSON from `ripr gate
                     evaluate`, or, for a baseline made with --from-check, the
                     same whole-repository check run again, without --path
                     or --exclude.
  --root PATH        Repository root. Defaults to the current directory, then
                     walks up to the enclosing workspace or package, or the git
                     top level; `--root .` pins this directory. The default and
                     relative --out / --out-md paths resolve against it;
                     --baseline and --current are read as typed from the current
                     directory.
  --out PATH         JSON output path. Defaults to
                     target/ripr/reports/baseline-debt-delta.json under the
                     root; a relative path resolves against the root.
  --out-md PATH      Markdown output path. Defaults to
                     target/ripr/reports/baseline-debt-delta.md under the root;
                     a relative path resolves against the root.

Update options:
  --baseline PATH               Reviewed baseline ledger to refresh. Read as
                                typed from the current directory; without --out
                                it is rewritten in place.
  --current PATH                Current evidence: gate-decision JSON from `ripr
                                gate evaluate`, or, for a baseline made with
                                --from-check, the same whole-repository check
                                run again. A decision with status config_error
                                or a scoped or incomplete check is refused,
                                and so is one narrowed by --path or --exclude.
  --remove-resolved             Shrink-only mode; remove identities absent from
                                current evidence.
  --migrate-legacy-identities   Replace reviewed legacy fallback identities with
                                the unambiguously joined current canonical gap
                                id. One of --remove-resolved or
                                --migrate-legacy-identities is required;
                                adopting new debt is never supported.
  --root PATH                   Repository root. Defaults to the current
                                directory, then walks up to the enclosing
                                workspace or package, or the git top level;
                                `--root .` pins this directory. A relative --out
                                resolves against it; --baseline and --current
                                are read as typed from the current directory.
  --out PATH                    Updated baseline path; a relative path resolves
                                against the root. Defaults to --baseline.

The baseline create command writes a stable reviewed historical-debt ledger
from existing gate-decision evidence. It includes advisory, acknowledged, and
blocking identities; skips suppressed, configured-off, not-applicable, and
malformed decisions; and refuses to overwrite by default. It does not edit
source, run analysis, run mutation testing, generate tests, change gate policy,
or make CI blocking by default.

The baseline diff command compares a reviewed baseline ledger with current
gate-decision evidence and writes advisory JSON/Markdown debt movement. It
reports still-present, resolved, new policy-eligible, acknowledged, suppressed,
stale, invalid, and missing-input identities. It does not update baselines,
edit source, run analysis, run mutation testing, generate tests, change gate
policy, or make CI blocking by default.

The baseline update command refreshes a reviewed baseline ledger.
`--remove-resolved` enables shrink-only removal of reviewed identities that
are absent from the current gate-decision evidence; without it, unmatched
entries are preserved with a warning, so a migration-only run never shrinks
the reviewed baseline. Malformed, ambiguous, canonically diverged, and
cross-root entries are always preserved for manual review, and new current
debt is never adopted. `--migrate-legacy-identities` deterministically
replaces a reviewed legacy `path:line:static_class` identity with the
unambiguously joined current canonical gap id, records each replacement under
the `update` section for independent review, and refuses cross-root or
conflicting migrations. Generated CI should not use
this command to rewrite checked-in baselines automatically.

Output discipline: report-producing subcommands write their JSON or Markdown
files and print human `Wrote ...` status lines to stdout. `baseline create
--dry-run` is the exception: it prints the candidate JSON to stdout without
writing a file.

Examples:
  # 1. record a decision, then checkpoint it (review the file before committing)
  ripr gate check --base origin/main --mode visible-only
  ripr baseline create --from target/ripr/reports/gate-decision.json --out .ripr/gate-baseline.json
  # 2. enforce it: only new policy-eligible gaps block
  ripr gate check --base origin/main --mode baseline-check --baseline .ripr/gate-baseline.json
  # 3. track debt movement, then summarize progress toward RIPR Zero
  ripr baseline diff --baseline .ripr/gate-baseline.json --current target/ripr/reports/gate-decision.json
  ripr zero status --delta target/ripr/reports/baseline-debt-delta.json --baseline .ripr/gate-baseline.json --gate target/ripr/reports/gate-decision.json
  # 4. drop resolved entries after a burn-down PR
  ripr baseline update --baseline .ripr/gate-baseline.json --current target/ripr/reports/gate-decision.json --remove-resolved
  # or baseline the whole repository, and shrink it with the same check
  ripr check --candidate-tree HEAD --format json > check.json
  ripr baseline create --from-check check.json
  ripr baseline update --baseline .ripr/gate-baseline.json --current check.json --remove-resolved

`create` writes `reviewed: false`, `owner: null` and `review_after: null` on each
entry, and `ripr zero status` then warns about missing review metadata. No
command sets them: edit .ripr/gate-baseline.json and set `owner` and
`review_after` (YYYY-MM-DD) under each entry's `review` object
(docs/BASELINE_LEDGER_WORKFLOW.md#review-metadata).
"#;
pub(super) const ZERO_HELP: &str = r#"Summarize current RIPR Zero progress over existing baselines and gate decisions.

Usage: ripr zero status --delta PATH [--root PATH] [--baseline PATH]
                        [--gap-ledger PATH] [--gate PATH]
                        [--pr-guidance PATH]
                        [--recommendation-calibration PATH] [--out PATH]
                        [--out-md PATH]

Status options:
  --root PATH                           Repository root. Defaults to the current directory, then walks up to
                                        the enclosing workspace or package, or the git top level; `--root .`
                                        pins this directory. The default and relative --out / --out-md paths
                                        resolve against it; the input paths below are read as typed from the
                                        current directory.
  --baseline PATH                       Optional reviewed gate baseline ledger.
  --delta PATH                          Required baseline-debt-delta JSON from
                                        `ripr baseline diff`.
  --gap-ledger PATH                     Optional gap decision ledger JSON whose
                                        ripr_zero_count targets define the
                                        visible target count.
  --gate PATH                           Optional gate-decision JSON from `ripr
                                        gate evaluate`.
  --pr-guidance PATH                    Optional PR guidance JSON from `ripr
                                        review-comments`.
  --recommendation-calibration PATH     Optional recommendation calibration
                                        JSON.
  --out PATH                            JSON output path. Defaults to
                                        target/ripr/reports/ripr-zero-status.json
                                        under the root; a relative path resolves
                                        against the root.
  --out-md PATH                         Markdown output path. Defaults to
                                        target/ripr/reports/ripr-zero-status.md
                                        under the root; a relative path resolves
                                        against the root.

The RIPR Zero status report is read-only advisory progress evidence over
existing baselines, baseline debt deltas, gap decision ledgers, gate decisions, PR guidance, and
optional calibration artifacts. It reports visible unresolved debt, baseline
movement, metadata health, top debt areas, and bounded repair routes. It does
not run analysis, mutate baselines, edit source, generate tests, call an LLM,
run mutation testing, change gate policy, or make CI blocking by default.

Output discipline: the JSON and Markdown reports are written to `--out` and
`--out-md` (with the documented defaults); stdout contains human `Wrote ...`
status lines rather than the JSON report.
"#;
pub(super) const POLICY_HELP: &str = r#"Summarize which RIPR policy posture is safe for the current repo.

Usage: ripr policy readiness [--root PATH] [--gate-decision PATH]
                             [--baseline-delta PATH]
                             [--recommendation-calibration PATH]
                             [--mutation-calibration PATH] [--waiver-aging PATH]
                             [--suppression-health PATH] [--repo-config PATH]
                             [--previous-readiness PATH] [--out PATH]
                             [--out-md PATH]
       ripr policy operations [--root PATH] --policy-readiness PATH
                              [--waiver-aging PATH] [--suppression-health PATH]
                              [--baseline-delta PATH] [--gate-decision PATH]
                              [--recommendation-calibration PATH]
                              [--mutation-calibration PATH]
                              [--preview-boundary PATH] [--out PATH]
                              [--out-md PATH]
       ripr policy history [--root PATH] --current PATH [--history PATH]
                           [--commit REV] [--pr-number NUMBER] [--out PATH]
                           [--out-md PATH] [--out-jsonl PATH]
       ripr policy promote [--root PATH] --to MODE --operations PATH
                           [--history PATH] [--out PATH] [--out-md PATH]
       ripr policy preview-promote [--root PATH] --language LANGUAGE
                                   --class CLASS [--evidence PATH] [--out PATH]
                                   [--out-md PATH]
       ripr policy waiver-aging [--root PATH] [--ledger PATH] [--history PATH]
                                [--out PATH] [--out-md PATH]
       ripr policy suppression-health [--root PATH] [--manifest PATH]
                                      [--out PATH] [--out-md PATH]

Readiness options:
  --root PATH                           Workspace root: shown in the report and
                                        the base of the default and relative
                                        --out / --out-md paths. Defaults to the
                                        current directory, then walks up to the
                                        enclosing workspace or package, or the
                                        git top level; `--root .` pins this
                                        directory. Other input paths are read
                                        as typed from the current directory.
  --gate-decision PATH                  Optional gate-decision JSON from `ripr
                                        gate evaluate`.
  --baseline-delta PATH                 Optional baseline-debt-delta JSON from
                                        `ripr baseline diff`.
  --recommendation-calibration PATH     Optional recommendation calibration
                                        JSON.
  --mutation-calibration PATH           Optional imported mutation calibration
                                        JSON.
  --waiver-aging PATH                   Optional waiver-aging JSON.
  --suppression-health PATH             Optional suppression-health JSON.
  --repo-config PATH                    Optional repo config summary JSON.
  --previous-readiness PATH             Optional prior policy-readiness JSON; a
                                        relative path resolves against the
                                        root, like --out, so a rolling update
                                        reads the file it writes.
  --out PATH                            JSON output path. Defaults to
                                        target/ripr/reports/policy-readiness.json
                                        under the root; a relative path
                                        resolves against the root.
  --out-md PATH                         Markdown output path. Defaults to
                                        target/ripr/reports/policy-readiness.md
                                        under the root; a relative path
                                        resolves against the root.

Operations options:
  --root PATH                           Workspace root: shown in the report and
                                        the base of the default and relative
                                        --out / --out-md paths. Defaults to the
                                        current directory, then walks up to the
                                        enclosing workspace or package, or the
                                        git top level; `--root .` pins this
                                        directory. Other input paths are read as
                                        typed from the current directory.
  --policy-readiness PATH               Policy-readiness JSON from `ripr policy
                                        readiness`.
  --waiver-aging PATH                   Optional waiver-aging JSON.
  --suppression-health PATH             Optional suppression-health JSON.
  --baseline-delta PATH                 Optional baseline-debt-delta JSON.
  --gate-decision PATH                  Optional gate-decision JSON.
  --recommendation-calibration PATH     Optional recommendation calibration
                                        JSON.
  --mutation-calibration PATH           Optional imported mutation calibration
                                        JSON.
  --preview-boundary PATH               Optional preview-boundary JSON.
  --out PATH                            JSON output path. Defaults to
                                        target/ripr/reports/policy-operations.json.
  --out-md PATH                         Markdown output path. Defaults to
                                        target/ripr/reports/policy-operations.md.

History options:
  --root PATH                           Workspace root: shown in the report and
                                        the base of the default and relative
                                        --out / --out-md paths. Defaults to the
                                        current directory, then walks up to the
                                        enclosing workspace or package, or the
                                        git top level; `--root .` pins this
                                        directory. Other input paths (including
                                        --history) are read as typed from the
                                        current directory; a relative
                                        --out-jsonl resolves against the root,
                                        and a --history spelling the same path
                                        as --out-jsonl (a rolling history) is
                                        read from that same file.
  --current PATH                        Policy-operations JSON from `ripr policy
                                        operations`.
  --history PATH                        Optional policy history JSONL.
  --commit REV                          Optional current snapshot commit. A
                                        full 40- or 64-character commit id is
                                        recorded as typed, even if not held
                                        locally. A branch, tag, short id or
                                        HEAD is recorded as the full id it
                                        names in the Git repository at the root,
                                        and refused if it names no commit.
  --pr-number NUMBER                    Optional current snapshot PR number.
  --out PATH                            JSON output path. Defaults to
                                        target/ripr/reports/policy-history.json.
  --out-md PATH                         Markdown output path. Defaults to
                                        target/ripr/reports/policy-history.md.
  --out-jsonl PATH                      Optional append-only JSONL producer.
                                        Writes one compact snapshot line per run
                                        (`example_append_record`). Generated CI
                                        does not pass this flag.

Promotion options:
  --root PATH                           Workspace root: shown in the report and
                                        the base of the default and relative
                                        --out / --out-md paths. Defaults to the
                                        current directory, then walks up to the
                                        enclosing workspace or package, or the
                                        git top level; `--root .` pins this
                                        directory. Other input paths are read as
                                        typed from the current directory.
  --to MODE                             Target mode: visible-only,
                                        acknowledgeable, baseline-check, or
                                        calibrated-gate.
  --operations PATH                     Policy-operations JSON from `ripr policy
                                        operations`.
  --history PATH                        Optional policy-history JSON from `ripr
                                        policy history`.
  --out PATH                            JSON output path. Defaults to
                                        target/ripr/reports/policy-promotion-<mode>.json.
  --out-md PATH                         Markdown output path. Defaults to
                                        target/ripr/reports/policy-promotion-<mode>.md.

Preview promotion options:
  --root PATH                           Workspace root: shown in the report and
                                        the base of the default and relative
                                        --out / --out-md paths. Defaults to the
                                        current directory, then walks up to the
                                        enclosing workspace or package, or the
                                        git top level; `--root .` pins this
                                        directory. Other input paths are read as
                                        typed from the current directory.
  --language LANGUAGE                   Preview language under review:
                                        typescript or python.
  --class CLASS                         Preview evidence class under review
                                        (letters, digits, _ or -), for example
                                        boundary_gap.
  --evidence PATH                       Optional explicit preview promotion
                                        evidence receipts JSON.
  --out PATH                            JSON output path. Defaults to
                                        target/ripr/reports/preview-promotion-<language>-<class>.json.
  --out-md PATH                         Markdown output path. Defaults to
                                        target/ripr/reports/preview-promotion-<language>-<class>.md.

Waiver aging options:
  --root PATH                           Workspace root: shown in the report and
                                        the base of the default and relative
                                        --out / --out-md paths. Defaults to the
                                        current directory, then walks up to the
                                        enclosing workspace or package, or the
                                        git top level; `--root .` pins this
                                        directory. Other input paths are read as
                                        typed from the current directory.
  --ledger PATH                         Optional current PR evidence ledger
                                        JSON.
  --history PATH                        Optional PR evidence ledger JSONL
                                        history.
  --out PATH                            JSON output path. Defaults to
                                        target/ripr/reports/waiver-aging.json.
  --out-md PATH                         Markdown output path. Defaults to
                                        target/ripr/reports/waiver-aging.md.

Suppression health options:
  --root PATH                           Workspace root: where the manifest is
                                        read and the base of the default and
                                        relative --out / --out-md paths.
                                        Defaults to the current directory, then
                                        walks up to the enclosing workspace or
                                        package, or the git top level;
                                        `--root .` pins this directory.
  --manifest PATH                       Suppression manifest path. Defaults to
                                        .ripr/suppressions.toml.
  --out PATH                            JSON output path. Defaults to
                                        target/ripr/reports/suppression-health.json.
  --out-md PATH                         Markdown output path. Defaults to
                                        target/ripr/reports/suppression-health.md.

The policy readiness report is read-only advisory governance over explicit
existing artifacts. It recommends advisory-only, visible-only, acknowledgeable,
baseline-check, or calibrated-gate posture without executing a gate. Preview
language evidence stays visible and advisory by default.

The policy operations report composes existing policy artifacts into current
ceiling, next safe action, safe/not-safe promotion modes, blockers, and input
health without promoting anything.

The policy history report shows whether readiness, waivers, suppressions,
baseline debt, calibration, and preview boundaries are improving or decaying
without appending history unless `--out-jsonl` is supplied.

The policy promotion packet reads policy operations plus optional policy
history and writes manual-review promotion evidence without changing config.

The preview promotion packet writes default blocked evidence accounting for
TypeScript and Python preview classes while keeping preview evidence visible,
advisory, non-gating, outside RIPR Zero, and outside calibrated confidence
until a later explicit policy is reviewed.

The waiver-aging report keeps repeated waivers visible as repair or
policy-review signals.

The suppression-health report flags durable exception metadata gaps while
keeping suppressed findings visible.

These policy commands do not run analysis, mutate baselines or suppressions,
post comments, edit source, generate tests, run mutation testing, change gate
policy, promote preview evidence, or make CI blocking.
"#;
