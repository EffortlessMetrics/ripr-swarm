# Calibrated Gate Policy

Calibrated gates are optional policy over existing RIPR evidence. They answer a
review question that PR guidance and recommendation calibration do not answer
by themselves:

```text
Given the current PR evidence, configured mode, labels, suppressions, baseline,
and calibration inputs, should this finding stay advisory, be acknowledged, or
block CI?
```

The default answer is still advisory. Generated workflows do not run the gate
unless `RIPR_GATE_MODE` is explicitly configured, and RIPR never turns a static
recommendation into a merge gate just because a weak seam was found.

## What The Gate Consumes

`ripr gate evaluate` is read-only. It consumes existing artifacts and writes a
decision report:

```bash
ripr gate evaluate \
  --root . \
  --repo-exposure target/ripr/reports/repo-exposure.json \
  --pr-guidance target/ripr/review/comments.json \
  --sarif-policy target/ripr/reports/sarif-policy.json \
  --labels-json target/ci/labels.json \
  --agent-verify target/ripr/workflow/agent-verify.json \
  --agent-receipt target/ripr/reports/agent-receipt.json \
  --recommendation-calibration target/ripr/reports/recommendation-calibration.json \
  --mutation-calibration target/ripr/reports/mutation-calibration.json \
  --baseline .ripr/gate-baseline.json \
  --mode visible-only \
  --out target/ripr/reports/gate-decision.json \
  --out-md target/ripr/reports/gate-decision.md
```

When `target/ripr/pr/canonical-delta.json` exists, the gate also consumes that
versioned producer-owned comparison. Only `introduced_by_change`,
`weakened_by_change`, and `reintroduced_by_change` can contribute to a causal
blocking count. Resolved, existing, adjacent, baseline, and unknown
attributions remain visible but non-blocking. Missing, ambiguous, or low
coverage comparison evidence is disclosed and fails closed rather than being
treated as a complete causal comparison. The artifact applies only to the
commits it records: a delta left from another branch or an older head, or one
that records no commit, is ignored with a warning and cannot turn a blocker
into an advisory (#18061). With `--pr-guidance` carrying a `run_receipt`, both
the base and the head commit must match; without one the gate can bind only the
checkout's `HEAD`, so a delta for the same head computed against another base is
not detected. Pass the guidance from the same run to bind the base too.

Guidance also names the commit it was written for. When that is not the
checkout's `HEAD`, `gate evaluate` still evaluates it, warns in the report and
on stderr, and reports `advisory` where it would have reported `pass`, because
a leftover or cached `comments.json` describes other code (#20359). Guidance
for a pull request's own head is accepted on GitHub's merge checkout of that
pull request. Guidance with a `schema_version` this ripr does not support is a
`config_error`.

The smallest local run needs only `--pr-guidance` (or `--gap-ledger`); without
either, `gate evaluate` exits 2. With both, the ledger's records are the
candidates, and a guidance finding the ledger has no record for is judged from
the guidance, as it is without a ledger; the gate adds a warning that counts
those findings, so the status is never `pass`. A finding whose only ledger
records are ones the gate does not judge, such as the
`repo_scoped_not_pr_local` records of a repo-exposure ledger, is handled the
same way, except a suppressed guidance row that names its gap only by gap id,
which leaves the record in place (RIPR-SPEC-0014); a record the ledger
suppresses still decides its finding (#21652).
`--mode` defaults to `visible-only`, `--out` to
`target/ripr/reports/gate-decision.json` under `--root`, and `--out-md` to
`--out` with a `.md` extension. Pass `--mode calibrated-gate` (with
`--baseline`) to evaluate this policy. `ripr gate check --base REV` runs
`review-comments` and `gate evaluate` in one command and defaults to
`acknowledgeable`. Other inputs refine the decision when available:

| Input | Effect |
| --- | --- |
| PR guidance | Supplies changed-seam recommendations and placement metadata. |
| Repo exposure | Adds static seam context when the report is available. |
| SARIF policy | Adds configured code-scanning policy context when the SARIF policy report exists. |
| Labels JSON | Lets acknowledgement labels such as `ripr-waive` change a blocking candidate into an acknowledged decision. |
| Agent verify and receipt | Connect the policy decision to the focused-test verification loop when present. |
| Recommendation calibration | Records whether this class of recommendation was useful, noisy, correctly placed, suppressed correctly, or unknown. |
| Mutation calibration | Imported confidence evidence only. RIPR does not run mutation testing in the gate. |
| Baseline | Lets baseline-aware modes distinguish existing debt from new policy-eligible gaps. |
| Acknowledgement ledger (`--acknowledgements`) | Acknowledges named blocking candidates one canonical gap at a time. See [Per-finding acknowledgements](#per-finding-acknowledgements). |
| Exception policy (`--exception-policy`) | Enforces dates and required entries on a ledger of temporary exceptions. It suppresses no finding. See [Exception policy ledger](#exception-policy-ledger). |

Missing optional inputs remain visible as warnings, unknown confidence, or
omitted input fields. Missing required inputs for the selected mode produce
`config_error` with a repair-oriented Markdown report. When `gate check` cannot
produce its PR guidance, for example because the base does not resolve in a
shallow checkout, both reports carry that failure and its next step (#20358).

## Modes

The gate mode is the policy boundary:

| Mode | Blocks on RIPR evidence? | Use when |
| --- | --- | --- |
| unset | no | Generated workflow default. No gate decision is evaluated. |
| `visible-only` | no | You want a decision report without enforcement. |
| `acknowledgeable` | yes, unless acknowledged | You want policy-eligible findings to require a visible waiver label such as `ripr-waive`. |
| `baseline-check` | yes, for new baseline misses | You have an explicit baseline and want to avoid failing on old known gaps. |
| `calibrated-gate` | yes, narrowly | You have baseline and calibration inputs and want only new, high-confidence, policy-eligible gaps to block. |

`calibrated-gate` also blocks, with no calibration input, when a changed Rust
source file could not be parsed (an unparsed file under `tests/` did not block
in our runs), when a changed file is missing from the working
tree, or when the files read were not the head commit's: another commit is
checked out, or tracked files have uncommitted changes
([exit codes](EXIT_CODES.md)). The other modes warn. A Python or TypeScript
file with a syntax error did not block it in our runs: `ripr gate check`
reported `advisory`. The generated workflow hands the gate its `ripr check`
report as well, and there an unparsed changed file in any language is a
`config_error` (exit `2`) in every mode.

Every mode writes the same JSON and Markdown surfaces. Blocking modes return a
non-zero exit only after writing `target/ripr/reports/gate-decision.json` and
`target/ripr/reports/gate-decision.md`.

When the CLI is invoked without `--mode` and stderr is non-interactive, it
prints a warning that the `visible-only` default records advisory evidence and
never blocks on findings after a completed evaluation, but exception-policy
violations still can. Missing-input usage errors and
`config_error` reports stay quiet. This warning does not change the decision or
exit status. Pass an explicit mode to document the intended posture;
`--mode visible-only` suppresses the warning, while blocking modes remain
opt-in.

Each input and output flag names one file. Repeating one with a different
value (`--exception-policy a.toml --exception-policy b.toml`) is a usage error
(exit 2) that names both values, in `gate evaluate` and `gate check`; the same
value twice is accepted. A later file never silently replaces an earlier one.
Values are compared as written, so `a.toml` and `./a.toml` count as different.
`gate check` applies the same rule to `--base` and `--head`. `review-comments`
and `baseline diff` and `update` apply it to their range, input and output
flags, and `baseline create` to `--out` (its one source, `--from` or
`--from-check`, is refused on any repeat). `--label`,
`--acknowledgement-label`, `--mode` and `--timeout-ms` are the exceptions: the
labels accumulate, and the last `--mode` or `--timeout-ms` wins.

For blocking, acknowledged, and advisory decisions, the Markdown report expands
the structured gate repair route into the exact gap/seam identity, missing
observation, focused test target and intent, verify/receipt commands, and
producer-owned inspection command. Incomplete routes remain visible with their
named missing fields and no fabricated command. The generated GitHub job summary
names the gate mode and status, plus the first blocking reason when blocked. For
the full route, download `ripr/reports/gate-decision.md` from the `ripr-reports`
artifact.

## Waivers And Suppressions

`ripr-waive` is the default acknowledgement label. It is not a silent skip. In
`acknowledgeable` mode, a matching label produces an `acknowledged` decision:

```text
Decision: acknowledged
Label: ripr-waive
Finding: still visible
Reason: policy-eligible gap acknowledged by ripr-waive
```

The label is not scoped to a finding. When it is present, every blocking
candidate that no acknowledgement ledger row matches is acknowledged, with
`acknowledgement_global_scope: true` on the decision policy. It does not expire
and has no match limit. Passing `--acknowledgements` does not limit the label to
the ledger's findings. The one exception is a candidate whose matching rows are
all expired or used up (see below). To accept only named findings, use the ledger
and leave the label off the PR. The label acknowledges candidates only: it does
not clear a block that comes from an exception-policy violation or from
`calibrated-gate` finding a changed file unjudged (see
[Reading The Decision](#reading-the-decision)).
`--acknowledgement-label` replaces the default `ripr-waive`.

Use waivers when the recommendation should stay in the review record but should
not block this PR. The gate report still names the seam, missing discriminator,
suggested test shape, and policy reason when that data exists.

The sample reviewer workflow for applying, auditing, and removing
`ripr-waive` lives in [CI strategy](CI.md#waiver-and-label-workflows). Use that
flow when moving a repository from `visible-only` to `acknowledgeable`; keep
waivers as PR labels and suppressions as durable repository policy.

### Per-finding acknowledgements

`ripr gate evaluate` and `ripr gate check` accept `--acknowledgements PATH`, a
TOML ledger whose rows each name one canonical gap. A relative path resolves
under `--root`. No PR label is needed for a row to apply.

```toml
schema_version = 1

[[acknowledgements]]
acknowledgement_id = "ack-pricing-threshold"
canonical_gap_id = "gap:dedf923a13a00573"
reason = "accepted for this PR"
actor = "reviewer"
created_at = "2026-01-01"
expires_at = "2099-01-31"
```

Copy `canonical_gap_id` from the decision in `gate-decision.json`. A decision
without one cannot be matched by a row. The other fields shown are required,
except `expires_at`. Optional fields are:

| Field | Effect |
| --- | --- |
| `seam_id` | The row matches only a candidate with this seam id as well. |
| `changed_behavior` | The row matches only while the changed expression reads the same, for example `used >= 100`. Copy it from the decision's `repair_route`. Without it the row stays valid when only the operator changes, because the missing test is still the same one. |
| `expires_at` | The row stops applying after this date (UTC). Without it the row does not expire. |
| `max_matches` | How many candidates the row may acknowledge in one run. Defaults to `1`; `0` is rejected. |
| `review_after` | Recorded on the decision. From this date on (UTC) the row still applies and the report warns that it is due for review. |
| `repository` | The row matches only when this equals the `--root` value, compared as path text. |

The ledger header may also set `root`, compared with `--root` the same way.

A row only changes a candidate that would otherwise block, so it has no effect
in `visible-only`. A matched candidate is `acknowledged` and records the row's
id, actor, and reason with `acknowledgement_global_scope: false`. An unmatched
one stays `blocking`, unless an acknowledgement label is present (see above). If
every row that matches a candidate is expired or has used up `max_matches`, the
candidate stays `blocking` even with the label, and its policy carries
`acknowledgement_limitation`. A row that does not match because of `seam_id`,
`changed_behavior` or `repository` does not have that effect, so the label still
waives the candidate.
When the candidate stays `blocking`, a warning names that row and the field that
did not match.

A missing or malformed ledger, a duplicate `acknowledgement_id`, an unknown key,
or a header `root` that does not match is a `config_error`; the gate does not
fall back to the label. The generated GitHub workflow does not pass
`--acknowledgements`.

### Suppressions

Suppressions are different. A suppressed or configured-off candidate cannot
block, but it should remain visible in decision metadata when it appears in the
inputs. Suppression means the repository policy intentionally hid or downgraded
that candidate; acknowledgement means a visible PR-time candidate was accepted
for this review.

## Exception Policy Ledger

`--exception-policy PATH` loads a dated `quality-gate-exceptions` TOML ledger.
An exception in it is a record with enforced dates, not a waiver: it never
suppresses, acknowledges, or reclassifies a finding. Per-candidate decisions,
`summary` counts, and `new_unsuppressed` do not depend on the entries of a
ledger that loads.

Each entry's `scope` is required, non-blank descriptive text. It is copied to
the active entry in `gate-decision.json` and is not matched against any path,
class, seam, or gap id. A value such as `ripr_plus_total` is a note to readers,
not a selector.

The ledger can only make the gate stricter or noisier, in every mode including
`visible-only`:

- an expired entry, a missing `required_active` id, or an active entry under a
  `status = "final"` ledger is a blocking violation;
- from its `review_after` date onward (that date included), an entry blocks
  under `due_review = "fail"` (the default) and is a warning under `"warn"`;
- a missing or malformed ledger is a `config_error`.

An active entry with no violation leaves the status as it would be without the
ledger. The field list and report shape are in the
[output schema](OUTPUT_SCHEMA.md#exception_policy-ledger-section-top-level-additive-1442).

## CI Behavior

`ripr init --ci github` generates gate wiring but keeps it disabled:

```yaml
env:
  RIPR_UPLOAD_SARIF: "true"
  RIPR_GATE_MODE: ${{ vars.RIPR_GATE_MODE || '' }}
  RIPR_GATE_BASELINE: ${{ vars.RIPR_GATE_BASELINE || '' }}
```

Leave `RIPR_GATE_MODE` unset for the default advisory workflow. To opt in, set
repository variables such as:

```text
RIPR_GATE_MODE=visible-only
RIPR_GATE_BASELINE=.ripr/gate-baseline.json
```

Copyable generated-CI adoption examples live in
[CI strategy](CI.md#gate-adoption-examples). Start there when enabling
`visible-only`, `acknowledgeable`, `baseline-check`, or `calibrated-gate` on an
external repository; do not fork the generated workflow just to change gate
mode.

To reproduce a generated-CI gate decision locally, run `ripr gate check --base
origin/main --mode baseline-check --baseline .ripr/gate-baseline.json`; see
[Reproduce the CI gate locally](ADOPTING_IN_CI.md#reproduce-the-ci-gate-locally).
`gate check` produces its own PR guidance and does not take the calibration
inputs above; supply those through `ripr review-comments` and `ripr gate
evaluate`.

Baseline entries that the evaluated change itself added are not honored; see
[Baseline ledger workflow](BASELINE_LEDGER_WORKFLOW.md#5-review-new-debt).

The baseline create, diff, and shrink-only update workflow lives in
[Baseline ledger workflow](BASELINE_LEDGER_WORKFLOW.md). Use that workflow
before moving from visible decisions to `baseline-check`.

When `RIPR_GATE_MODE` is set, the generated workflow:

1. runs the existing advisory evidence producers first;
2. captures pull-request labels to `target/ci/labels.json`;
3. runs `ripr gate evaluate` after PR guidance exists;
4. runs `ripr baseline diff` when `RIPR_GATE_BASELINE` and
   `gate-decision.json` are present;
5. shows the gate mode and status in the GitHub job summary;
6. writes `baseline-debt-delta.{json,md}` when a baseline and gate decision are
   present;
7. uploads gate and baseline delta artifacts with the `ripr-reports` artifact
   packet;
8. fails only when the explicit mode produces `blocked` or `config_error`.

The generated workflow currently passes the PR guidance, repo exposure when
available, SARIF policy when available, PR labels, agent verify, agent receipt,
recommendation calibration when available, mutation calibration when available,
and optional baseline. It also keeps SARIF upload steps behind `always()` so
explicit gate failures still preserve code-scanning and artifact evidence when
the files exist.

## Reading The Decision

Top-level statuses are:

| Status | Meaning |
| --- | --- |
| `pass` | An enforcing mode (`acknowledgeable`, `baseline-check`, `calibrated-gate`) recorded no advisory, suppressed, unknown-confidence, acknowledged, or blocking candidates and no warnings. Not reachable in `visible-only`. |
| `advisory` | Either advisory evidence was recorded without a block or acknowledgement, or the mode is `visible-only`, which never blocks on findings and reads `advisory` for every completed run that an exception-policy violation does not block, including one that recorded nothing. |
| `acknowledged` | At least one policy-eligible candidate was acknowledged by a configured label or an acknowledgement ledger row and nothing blocked. |
| `blocked` | At least one policy-eligible candidate blocks under the explicit mode, a blocking exception-policy violation is present, or `calibrated-gate` finds in `analysis_scope` a changed file that was not read or parsed, or a malformed `parser_declined_files` or `absent_changed_files` list, or guidance not shown to be read from the head commit. |
| `config_error` | Required input or policy configuration is invalid. |

In `visible-only` mode the `advisory` token therefore does not say whether
anything was found. Read the `summary` counts and `warnings` instead: a
visible-only report with every count at zero and no warnings recorded nothing,
and its Markdown report says so under the counts. To get an enforcing `pass` or
`blocked` result, pass `--mode acknowledgeable`, `--mode baseline-check`, or
`--mode calibrated-gate`.

The evaluator copies the review-comments warning
`preview_language_findings_not_projected` (changed Python, TypeScript or
JavaScript files were not judged) into the decision's `warnings`, so such a run
does not read `pass`. The warning adds, removes and blocks no candidate, so exit
codes are unchanged. `ripr baseline create` repeats it, since the baseline it
writes does not cover those findings either.

Candidate decisions are `blocking`, `acknowledged`, `advisory`, `suppressed`,
or `not_applicable`. Review the per-candidate `gate_reason` before changing a
policy setting; it is the shortest explanation of why CI did or did not fail.

## Calibration Boundary

Recommendation calibration measures review quality: useful, noisy, wrong line,
already covered, wrong target, summary-only correct, suppressed correctly, or
unknown. A gate may use those labels as confidence evidence when they match the
same recommendation, seam, target, suppression behavior, or static movement.

Mutation calibration is different. It is imported runtime evidence from a
separate artifact. The gate may use it only when it unambiguously joins to the
same static seam. Ambiguous joins, unmatched runtime records, and runtime-only
signals must not raise gate confidence.

The gate never:

- runs mutation testing;
- claims runtime test strength;
- generates tests;
- edits source files;
- posts comments;
- uploads SARIF;
- hides acknowledged decisions.

Static vocabulary stays static. Gate reports can say a seam is
`weakly_gripped`, `ungripped`, `reachable_unrevealed`, suppressed,
acknowledged, advisory, or blocking under policy. They must not say the test
suite has runtime-backed strength or that RIPR observed runtime mutation
behavior.

## Rollout Path

Use the gate in stages:

1. Run PR guidance and recommendation calibration until the top recommendation
   is useful enough to govern.
2. Set `RIPR_GATE_MODE=visible-only` and inspect `gate-decision.md` for several
   PRs.
3. Try `acknowledgeable` when the team wants visible waiver records.
4. Add an explicit baseline before `baseline-check`.
5. Use `calibrated-gate` only after recommendation calibration and any imported
   mutation calibration consistently support the same narrow candidate class.

Rollback is simple: unset `RIPR_GATE_MODE`. The advisory PR guidance, SARIF,
badge, agent, cockpit, and artifact packet surfaces continue to run.

Use [RIPR blocking readiness](BLOCKING_READINESS.md) before promoting a mode.
It lists the conditions for staying advisory, requiring acknowledgement, using
baseline-check, and enabling calibrated blocking without changing generated
workflow defaults by accident.

Baseline creation and refresh guidance lives in
[CI strategy](CI.md#gate-baseline-workflow). Use that flow before enabling
`baseline-check` or `calibrated-gate`: the baseline is a visible debt ledger for
existing policy-eligible gaps, not a suppression list and not a way to hide new
findings.

## Fixture Matrix

The checked gate cases live under:

```text
fixtures/boundary_gap/expected/calibrated-gate/
```

They pin:

- visible-only advisory output;
- acknowledged `ripr-waive` output;
- baseline-check existing-gap behavior;
- calibrated high-confidence new-gap blocking;
- summary and suppressed candidates;
- missing-input `config_error`;
- recommendation and mutation calibration disagreement.

Use those fixtures when changing policy behavior. The guide is the operating
model; the fixture matrix is the regression contract.
