# Baseline Ledger Workflow

Use this workflow when a repository wants RIPR to behave like an incremental
behavioral-grip debt ledger: show the full current picture, checkpoint
reviewed historical findings, control new policy-eligible gaps, and shrink the
baseline as focused tests move static evidence.

A baseline is not a suppression. It is a reviewed checkpoint that says:

```text
This finding was already visible when policy started.
Keep it visible.
Do not punish every future PR for it.
Remove it when current evidence no longer contains it.
```

## Adoption Path

Move in this order:

```text
observe
-> create a reviewed baseline
-> compare current evidence to baseline debt
-> enable baseline-check
-> add focused tests
-> remove resolved baseline entries
-> move toward RIPR 0 under configured scope
```

`RIPR 0` means no visible unresolved behavioral test-grip gaps remain under the
configured scope and policy. It does not mean the test suite is perfect or that
RIPR has runtime mutation confirmation.

## 1. Start Advisory

Generate the GitHub workflow and leave gate variables unset:

```bash
ripr init --ci github
```

Repository variables:

```text
RIPR_GATE_MODE=
RIPR_GATE_BASELINE=
```

This gives the team advisory summaries, PR guidance, SARIF when enabled,
badges, agent packets, gate artifacts when explicitly enabled later, and
uploaded report artifacts without blocking CI.

For the first baseline pass, set `visible-only` so the workflow writes
`gate-decision.{json,md}` without enforcement:

```text
RIPR_GATE_MODE=visible-only
RIPR_GATE_BASELINE=
```

Review:

- `target/ripr/reports/gate-decision.md`;
- `target/ripr/reports/gate-decision.json`;
- `target/ripr/review/comments.json` when PR guidance was generated;
- the job-summary gate section.

Do not create a baseline from a report nobody has reviewed.

## 2. Create A Candidate Baseline

The gate decision is produced by the generated workflow, so on a CI-only
adoption it is not on your machine yet. A repository variable is not carried by
a pull request: set `RIPR_GATE_MODE` first, then push to (or re-run) a pull
request, and pick a run that started after the variable was set. Download that
run's `ripr-reports` artifact into a temporary directory, not your working
tree:

```bash
gh variable set RIPR_GATE_MODE --body visible-only
# push to or re-run the pull request, then:
gh run list --workflow ripr.yml --branch PR_BRANCH --limit 5 \
  --json databaseId,headBranch,conclusion,createdAt
tmp="$(mktemp -d)"
gh run download RUN_ID --name ripr-reports --dir "$tmp"
decision="$(find "$tmp" -name gate-decision.json -print -quit)"
test -n "$decision"
```

Use `$decision` as `--from` below. Notes:

- Artifacts are retained for 14 days by default; download from a recent run.
- The decision comes from that pull request's diff, so a baseline created from
  it is PR-scoped: it records the gaps that diff exposed, not every gap in the
  repository. The pull request you use should be representative and must not be
  the one introducing those gaps, so the entries stay existing debt (see the
  checklist below). Use a different pull request for a different slice.
- If the diff has no policy-eligible gaps, the decision has nothing to
  checkpoint and the baseline is empty or skipped; choose another pull request.
- Use the same ripr version locally as the workflow pins (`ripr --version`
  against the version in `.github/workflows/ripr.yml`). A mismatch can surface
  as `stale_baseline_entry` later (#7421).

Use `ripr baseline create` to turn reviewed gate decisions into a candidate
ledger:

```bash
ripr baseline create \
  --from "$decision" \
  --out target/ripr/reports/gate-baseline.candidate.json
```

The command writes stable JSON and refuses to overwrite an existing file unless
`--force` is passed. It checkpoints visible advisory, acknowledged, and
blocking decisions. It skips suppressed, configured-off, malformed, and
config-error-only inputs.

### Baselining the whole repository

A PR-scoped decision baselines only the slice one pull request exposed. To
checkpoint the debt of the entire tree at once, run `ripr check` over the whole
tree (the candidate tree is compared with the empty tree) and create the
baseline from that artifact:

```bash
ripr check --candidate-tree HEAD --format json > check.json
ripr baseline create \
  --from-check check.json \
  --out target/ripr/reports/gate-baseline.candidate.json
```

A whole-tree run can classify a line as `*_unknown` that a later diff reports
as a gap; those lines are not baselined. Check the entry count the command
prints.

`--from-check` is exclusive with `--from` and fails closed. It refuses an
artifact that is not a complete outcome over the empty-tree base (a diff-scoped
or partial run would baseline only part of the repository) or that discloses a
findings-budget-bounded document (set `RIPR_CHECK_FINDINGS_BYTES=0` to produce
the full set) or a partial-scope run, and names the producer command in the
error. For a partial run the error also names each limitation, its file, and
the recovery the artifact records: fix those first, because running the same
command again gives the same partial run. One limitation with no setting to
clear it, such as a TypeScript test registered in a loop, still blocks the
whole-repository baseline. Findings removed by a `--suppression-policy` on the producing `ripr check`
are not in the artifact, so they are not baselined. It baselines only the gap classes
`weakly_exposed`, `reachable_unrevealed` and `no_static_path`; `exposed` and
`*_unknown` findings are counted under `skipped.other` and never written.
Entries use the finding's `canonical_gap_id`. For a Rust gap that is the readable
`gap:rust:...` id, which gate decisions repeat as `check_gap_id`, so
`baseline-check`, `baseline diff` and `baseline update` join on it. A finding
without one is refused rather than baselined by path and line. A whole-repository `ripr check` can be slow on a large
repository (see `--timeout`). The baseline records the ripr build that made the
check. Shrink it with the same check, not with a gate decision: see
[Shrink a whole-repository baseline](#shrink-a-whole-repository-baseline).
The result is a normal unreviewed `gate_baseline`; review it with
the checklist below before committing it.

Review the candidate before checking it in:

- every entry came from current `gate-decision.json` or PR guidance evidence;
- every entry represents existing debt, not a finding introduced by the
  baseline PR;
- every entry should remain visible in future summaries or artifacts;
- malformed, suppressed, configured-off, or soon-to-fix entries are removed;
- the PR explains the adoption date, configured scope, source artifact, and
  owner; the baseline's recorded `source` field should name the pull request
  and run the decision came from, matching that explanation.

After review, copy the candidate into the configured baseline path:

```text
.ripr/gate-baseline.json
```

Commit that baseline in its own PR. Keep `RIPR_GATE_MODE=visible-only` on the
first baseline PR unless the team has already validated `baseline-check` in a
controlled trial run.

### Review metadata

`ripr baseline create` writes each entry's `review` object with `reviewed:
false`, `owner: null` and `review_after: null`, and no command sets them: after
the checklist above, edit the baseline JSON by hand (or with `jq`) before
committing it. Per entry, set `review.owner` (a person or team) and
`review.review_after` (a `YYYY-MM-DD` date by which the entry must be looked at
again), and set `review.reviewed` and the top-level `reviewed` to `true` once a
person has confirmed it. `ripr zero status` counts an entry as missing review
metadata until `owner` and `review_after` are set (`reason` and `created_at` are
written by `create`) and as stale once `review_after` has passed; `reviewed`
alone does not clear the warning. For example:

```bash
jq '.reviewed = true
    | .entries[].review |= (.reviewed = true | .owner = "team-testing" | .review_after = "2027-06-30")' \
  .ripr/gate-baseline.json > .ripr/gate-baseline.json.new \
  && mv .ripr/gate-baseline.json.new .ripr/gate-baseline.json
```

Review the resulting diff like any other change; `baseline-check` still reads
the edited file.

## 3. Compare Baseline Debt

Use `ripr baseline diff` to compare the checked-in baseline with current gate
evidence:

```bash
ripr baseline diff \
  --baseline .ripr/gate-baseline.json \
  --current target/ripr/reports/gate-decision.json \
  --out target/ripr/reports/baseline-debt-delta.json \
  --out-md target/ripr/reports/baseline-debt-delta.md
```

The delta report is advisory. It explains movement; it does not decide whether
CI passes or fails. `ripr gate evaluate` remains the pass/fail authority.

An entry covers the one gap it was reviewed for. If a later pull request changes
the reviewed condition so that a different value is missing, or adds a second
gap with the same missing value, `baseline-check` reports it as new and the
reason says why the entry does not cover it.

Read the buckets this way:

| Bucket | Meaning | Usual action |
| --- | --- | --- |
| `still_present` | Reviewed baseline debt still appears in current evidence. | Keep visible or burn down with a focused test. |
| `resolved` | Reviewed baseline debt no longer appears in current evidence, with no analyzer-build identity discontinuity between the two sides. | Remove it with shrink-only update after review. |
| `new_policy_eligible` | Current policy-eligible gap is not in the baseline. | Add a focused test or acknowledge visibly. |
| `acknowledged` | Current gap was accepted for this PR with a label such as `ripr-waive`. | Keep visible in review; do not treat as hidden success. |
| `suppressed` | Current gap is hidden or configured off by repository policy. | Review suppression policy separately from baseline debt. |
| `stale_baseline_entry` | Baseline entry parses but cannot join cleanly to current evidence, including analyzer-version identity discontinuity across an upgrade (issue #7421). An entry carrying `"evaluation": "not_evaluated"` is absent from current evidence but its file was outside the files the current analysis covered (issue #9301); the Markdown report lists these under `Not evaluated by the current analysis`. | Repair or remove after review; for a version discontinuity, re-create the baseline with the current build; for `not_evaluated`, run an analysis that covers the file. |
| `invalid_baseline_entry` | Baseline entry is malformed or lacks stable identity fields. | Repair the baseline before relying on stricter modes. |
| `missing_current_input` | Current gate evidence was unavailable or unreadable. | Regenerate the missing artifact. |

Generated CI runs the same diff when both are true:

- `RIPR_GATE_BASELINE` is set;
- `target/ripr/reports/gate-decision.json` exists.

It uploads:

```text
target/ripr/reports/baseline-debt-delta.json
target/ripr/reports/baseline-debt-delta.md
```

Read the delta from the `ripr-reports` artifact; the default job summary does
not include it. The generated
workflow must not rewrite `.ripr/gate-baseline.json`.

## 4. Enable Baseline Check

After the baseline PR is reviewed and merged, set:

```text
RIPR_GATE_MODE=baseline-check
RIPR_GATE_BASELINE=.ripr/gate-baseline.json
```

Expected behavior:

```text
Existing baseline identity: visible and non-blocking
New policy-eligible identity: blocking in baseline-check
Acknowledged identity: visible as acknowledged
Suppressed identity: visible as suppressed or not applicable when present
Missing or invalid baseline: config_error
```

The `config_error` for a missing or invalid baseline names its own next step
(#11206): run `--mode visible-only` (`RIPR_GATE_MODE=visible-only`) to start
without blocking, then `ripr baseline create --from
target/ripr/reports/gate-decision.json`, commit the result, and pass it with
`--baseline` (`RIPR_GATE_BASELINE`). Likewise, a `--gap-ledger` input that is
not a gap decision ledger (for example a repo-exposure report) is a
`config_error` that points at `ripr gate check` and `--pr-guidance`. A ledger
built from a repo-exposure report serves baseline comparison: its records cover
the whole repository rather than the pull request, so they never block. A ledger from
`ripr reports gap-ledger --check-output` that recorded none of its report's
findings is also a `config_error`: that route records no ordinary Rust finding,
so an empty ledger is not a clean result (#20554).

Use `baseline-check` only after reviewers understand the job summary and can
find the repair path: missing discriminator, suggested test shape, related test
when available, acknowledgement label, and verification command.

Python and TypeScript preview findings do not block this gate by either route:
records built from their `ripr check` report are not gate candidates, and they
did not gate through `--pr-guidance`.

## 5. Review New Debt

When the delta report shows `new_policy_eligible`, do one of three things:

1. Add one focused test that targets the missing observation.
2. Add `ripr-waive` when the team accepts the PR-time exception and wants it
   visible as `acknowledged`.
3. Keep the PR blocked until the finding is repaired or explicitly
   acknowledged.

Do not add a new current finding to the baseline just to make a PR pass. A
future `--adopt-new` path would need an explicit reviewed reason; the current
safe workflow is shrink-only.

The gate enforces this where it can. An identity in an entry is honored only if the
baseline at the pull request's base revision already carries it, so a change that adds its
own gap id still blocks, and the decision names the entries it did not honor
under `Baseline change`. A pull request that only adds or rewrites entries (a
first baseline, or `--migrate-legacy-identities`) reads `advisory` with that
list and is not blocked for it, because it changes no code. Merge it on its own,
then code pull requests honor the entries. Removing entries and editing `review`
metadata are not flagged. Neither is recreating the baseline after a line moved:
the entry keeps its gap id, so it stays existing debt. An entry the base branch removed after the pull
request branched is still honored from the merge base, and the decision names it. When the gate cannot read a base copy (a gap ledger
input, a base commit missing from a shallow checkout, a baseline that is not
committed), it uses the file as given. It says `not checked` only if that file
then waived a candidate; review the baseline diff yourself in that case. `ripr baseline diff` does not make this comparison.

Baseline refresh guardrails:

- `ripr baseline update` only supports the shrink-only `--remove-resolved`
  and `--migrate-legacy-identities`; it never adopts new debt.
- `--adopt-new` is not a supported CLI argument.
- generated CI may run `ripr baseline diff`, but it must not run
  `ripr baseline update`;
- generated CI must not write `.ripr/gate-baseline.json` or any configured
  `RIPR_GATE_BASELINE` path.

## 6. Shrink The Baseline

After focused tests move static evidence, regenerate the gate decision and
delta report. Then remove resolved identities:

```bash
ripr baseline update \
  --baseline .ripr/gate-baseline.json \
  --current target/ripr/reports/gate-decision.json \
  --remove-resolved \
  --out .ripr/gate-baseline.json
```

### Shrink a whole-repository baseline

A baseline made with `--from-check` shrinks with the command that made it, run
on the commit that has the fix:

```bash
ripr check --candidate-tree HEAD --format json > check.json
ripr baseline update \
  --baseline .ripr/gate-baseline.json \
  --current check.json \
  --remove-resolved
```

This also covers a change that only adds tests, and every language the check
reads. `ripr baseline diff --current check.json` shows the same movement first.
An entry is removed when the new check:

- reports its gap as `exposed`;
- no longer prints its gap id, and the baseline and the check record the same
  ripr build;
- reports nothing in its file, and that file is gone.

The last two need one more condition, because a rename, a move or a reformat
gives an open gap a new id. The entry stays while the check reports an open gap
the baseline does not list, or anything in the same file that ripr could not
classify or give an id. Remove it by hand if its code is gone. One case can be
missed: code moved to another file and rewritten into a form ripr cannot
classify or give an id.

An entry whose gap reads as `exposed` also stays while the check reports the same
condition as an open gap the baseline does not list: the code may have been
renamed, with a tested function now under its old name. Run the check without
`--path` or `--exclude`; a narrowed one is refused. To keep files out of a
baseline for good, list them in `ripr.toml` instead, so both checks leave them
out: `generated_file_patterns` under `[languages.rust]`, `excluded_file_patterns`
under `[languages.python]` or `[languages.typescript]`.

Every other entry stays, and the command says why. A baseline from an older
ripr, or one that records no build, still loses its fixed gaps. Once every entry
left is one the current build printed, the update records that build.

A gate decision never removes these entries: it does not list every gap the
check reports, so a missing gap may still be open. In the same way, this check
does not judge an entry that came from a gate decision.

### After a test-only change

For a baseline made from gate decisions, the usual fix adds a test and changes
no production file. The gate decision of that pull request then covers no
production file, so every baselined gap stays `not_evaluated` and nothing is
removed. Evaluate the whole Rust workspace instead, on the commit that has the
new test:

```bash
ripr check --format repo-exposure-json > target/ripr/reports/repo-exposure.json
ripr reports gap-ledger --repo-exposure target/ripr/reports/repo-exposure.json
ripr gate evaluate --gap-ledger target/ripr/reports/gap-decision-ledger.json \
  --mode visible-only
ripr baseline update \
  --baseline .ripr/gate-baseline.json \
  --current target/ripr/reports/gate-decision.json \
  --remove-resolved \
  --out .ripr/gate-baseline.json
```

This writes over the pull request's gate decision, so run it after the gate. It
covers Rust only: a baselined Python, TypeScript or Perl gap resolves only from
a decision whose changed files include that gap's file.

### What the update removes

The update command is shrink-only. It removes reviewed baseline entries that
are absent from current gate-decision evidence **and whose file the gate
decision's `analysis_scope` shows was analyzed**, preserves malformed or
ambiguous entries for review, and refuses to adopt new current debt.

A gate decision built from a PR-diff-scoped `review-comments` document only
covers the changed files. A baselined gap in any other file is reported as
`stale_baseline_entry` with `"evaluation": "not_evaluated"`, never `resolved`,
and `--remove-resolved` keeps it. A gate decision with no `analysis_scope`
disclosure (an older build) fails closed the same way. Seams dropped by the brief cap or by policy (configured off), skipped
scoped seams, entries in non-Rust changed files, a scope missing the
`cap_omitted_seams`/`omitted_by_policy` disclosure, and any malformed scope
fail closed too. When the gate decision's review-comments source drops seams by
policy, `unresolved_omitted_seams_by_owner` lists the functions they are in. An
absent entry in one of those functions stays `not_evaluated`, and an entry in
any other analyzed function can resolve (#21190). An entry also stays when the
change adds, renames or moves one of the listed functions
(`unresolved_omitted_new_owners`), or when one has the same name in another
place, because its code may have moved there. Without that list every absent
entry stays `not_evaluated`. Seams
omitted because they are `strongly_gripped` (off by default) were evaluated and
have a discriminating test, so they are disclosed apart as
`strongly_gripped_omitted_seams` and do not count as dropped. That is the usual
fix PR, where the added test makes the baselined seam strong (#18050). A gate decision built from
`--gap-ledger` yields `not_evaluated` unless the ledger carries an
`analysis_coverage` disclosure: `ripr reports gap-ledger --repo-exposure` over a
complete `ripr check --format repo-exposure-json` run (no seam limit, no
parser-declined or generated-skipped Rust files) records that the whole Rust
workspace was analyzed, bound to the ledger's exact records and to the corpus of
the tree `gate evaluate` runs on (so generate the ledger and evaluate the gate on
the same checkout). With it, an absent baseline entry on a normalized relative
Rust path in `corpus.analyzed_production_files` resolves; a
filtered, edited or stale ledger, a limited run, and other paths stay
`not_evaluated` (#9599). The digest is tamper-evident, not authentication.
Accepted limits: a ledger rewritten by someone who recomputes the digest on a
matching current tree and membership still earns the scope (no producer
authentication), and `baseline diff`/`update` trust a hand-edited gate-decision.
The membership list is one sorted path per production file (about 50 bytes
each; roughly 47 KB for 900 files) and is carried in the repo-exposure
artifact, the ledger and the gate decision; very large workspaces carry a
proportionally larger list.
Gate admission also recomputes the non-Rust analysis inputs (classified config
including raw `ripr.toml` bytes, `.ripr/test_intent.toml`, the suppressions
file, `RIPR_CFG_FEATURES`, Cargo workspace manifests/configuration,
`Cargo.lock`, the toolchain label and the ripr build) and requires them to equal
the ledger's `analysis_coverage.corpus.analysis_inputs` (copied from the
repo-exposure artifact's top-level `analysis_inputs`, not from
`source_subject.corpus`). A ledger produced under different inputs
stays `not_evaluated`, so run the gate under the same inputs: a byte-different
`ripr.toml` (comments, whitespace, CRLF) refuses coverage, and `RIPR_CFG_FEATURES`
must match the producer's. The Cargo manifest identity and the toolchain label
are machine-bound. When `workspace_manifests` differs (with `toolchain`
optionally differing too, never `toolchain` alone) and every other class matches,
the gate admits the ledger on the in-tree inputs instead
(`portable_workspace_identity`, #10166), whatever made them differ: another path,
another runner, or machine-level Cargo setup that drifted at the same path. The
gate output then says `workspace_inputs_compared: in_tree_only` and that Cargo
setup outside the checkout was not compared; `baseline diff` repeats that line.
The route does not compare parent-directory Cargo configuration, Cargo home,
`PATH`, `CARGO_*`/`RUSTUP_*` values, the toolchain label or the provider
metadata from `cargo metadata` (the dependency information Cargo reports for
this machine). It is withheld (refusal stays) for a workspace
member outside the checkout, a link leaving the checkout, a root with no
`Cargo.lock` of its own below a directory that has one, a root whose
`Cargo.toml` declares no `[workspace]` below a parent `Cargo.toml` that declares
one, a root naming another workspace through `package.workspace`, an unreadable in-root Cargo
configuration, a ledger from an older ripr, or any in-tree difference. Line
endings are compared as bytes, so a CRLF checkout of the same tree refuses.
The hashes are 64-bit FNV digests (non-adversarial change detection). The
differing classes are named in the gate scope's `coverage_refused` and quoted by
`baseline diff`. A writer who deletes
records and recomputes `records_digest`/`records_total` still earns the
disclosure: the digest is tamper-evident against accidental filtering only.
The inventory discloses `corpus.analyzed_production_files` from its actual
production-role inputs, including cache hits. Gate admission requires both
that membership and the corpus hash to match current discovery and source-role
selection. Source symlinks and symlinked parents are never followed; their
aliased paths, deleted sources, and evidence-only files remain `not_evaluated`.
Missing, malformed or unverified membership also remains `not_evaluated`;
an empty membership list covers no paths. Without verified coverage, use a
`--pr-guidance` gate decision to retire baselined gaps. To retire a gap, feed
`update` a gate decision whose scope covers the gap's file, normally the PR
that fixes it.

Commit shrink-only updates in PRs that explain:

- which baseline identities were removed;
- which focused tests or evidence changes caused the movement;
- whether any new policy-eligible gaps remain;
- whether `ripr-waive` or suppressions were involved.

CI should never auto-write the baseline. Baseline updates are repository
changes that require review.

## Baseline, Waiver, Suppression

Use the three controls separately:

| Control | Scope | Use for | Do not use for |
| --- | --- | --- | --- |
| Baseline | Checked-in debt ledger | Reviewed historical findings that should remain visible while avoiding repeat PR punishment. | Hiding new PR-time findings. |
| `ripr-waive` | One pull request | Visible acknowledgement of a current finding. | Durable acceptance across future PRs. |
| `.ripr/suppressions.toml` | Repository policy | Durable configured-off or accepted debt with owner and reason. | Avoiding baseline review or PR acknowledgement. |

The review record should always answer:

```text
What was already in the baseline?
What is new?
What was resolved?
What was acknowledged?
What was suppressed?
What should be tested next?
```

## RIPR 0 Route

Use baseline deltas to turn raw behavioral-grip debt into a burn-down plan:

```text
Raw current findings
-> reviewed baseline identities
-> still-present baseline debt
-> new policy-eligible gaps
-> focused test packets
-> static movement receipts
-> resolved baseline entries
-> smaller baseline
```

A healthy adoption PR can have a nonzero baseline. A healthy burn-down PR
should reduce `still_present` or increase `resolved` without adding
`new_policy_eligible` debt. Over time, the configured-scope target is:

```text
new_policy_eligible = 0
still_present = 0
invalid_baseline_entry = 0
stale_baseline_entry = 0
```

Suppressed and unknown-confidence cases can remain visible with reasons; they
are not the same as unresolved baseline debt.

## Related Docs

- [CI strategy](CI.md#gate-baseline-workflow) shows the generated workflow and
  repository-variable examples.
- [Calibrated gate policy](CALIBRATED_GATE_POLICY.md) defines gate modes and
  decision vocabulary.
- [RIPR blocking readiness](BLOCKING_READINESS.md) explains when a repository
  is ready to move from advisory to acknowledgement, baseline-check, or
  calibrated blocking.
- [RIPR Zero reporting workflow](RIPR_ZERO_REPORTING_WORKFLOW.md) explains how
  to read `ripr-zero-status`, age baseline metadata, route repair packets, and
  interpret movement toward RIPR 0.
- [PR evidence ledger workflow](PR_EVIDENCE_LEDGER_WORKFLOW.md) explains how
  individual PRs record baseline burn-down, waiver aging, repair receipts, and
  optional coverage/grip frontier signals.
- [Output schema](OUTPUT_SCHEMA.md#baseline-debt-delta-report) defines the
  baseline ledger, update, and delta JSON/Markdown contracts.
