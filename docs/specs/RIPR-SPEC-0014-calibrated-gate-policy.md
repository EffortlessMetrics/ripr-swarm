# RIPR-SPEC-0014: Calibrated Gate Policy

Status: proposed

## Problem

RIPR now exposes PR-time test-oracle evidence through editor actions, agent
briefs and packets, before/after verification, receipts, generated CI
summaries, check annotations, SARIF, badges, and recommendation calibration.
Those surfaces answer the visibility question:

```text
Which changed seam appears weakly gripped, and what focused test would help?
```

They do not yet answer the policy question:

```text
Given this PR's existing static evidence, configured policy, labels,
receipts, and optional imported calibration, should the result remain advisory,
be recorded as acknowledged, or block under an explicit gate mode?
```

Visibility and enforcement must stay separate. A reviewer should be able to see
a high-value test-oracle gap without automatically making that recommendation
a merge gate. A gate should exist only when a repository explicitly configures
one, and it should fail only for narrow, high-confidence, new gaps.

The policy layer also needs a strict runtime boundary. Static RIPR evidence can
say a changed seam appears weakly exercised or names a missing discriminator
(#4381: the shared sentence lives in `output::gap_vocabulary`). Imported
runtime mutation calibration can only adjust confidence when a pre-existing
calibration artifact joins runtime evidence to the same static seam. The gate
must not run mutation testing, infer runtime outcomes, or use runtime outcome
language as static proof.

## Product Contract

The calibrated gate is optional policy over existing RIPR artifacts. It does
not replace PR guidance, SARIF, badges, LSP diagnostics, agent packets,
receipts, operator cockpit reports, or calibration reports.

The contract is:

- generated workflows stay advisory and non-blocking by default;
- blocking requires an explicit gate mode;
- acknowledgement labels produce visible `acknowledged` decisions, not silent
  success;
- configured-off and suppressed evidence cannot block and must remain visible
  in decision metadata when present in inputs;
- a change that hides its own gap through `ripr.toml` never reads `pass`: the
  decision names each switched-off changed gap, each changed file that
  `generated_file_patterns` left out, and a `ripr.toml` the range changes
  (issue #21216). None of the three blocks;
- imported runtime mutation calibration is confidence evidence only; the gate
  never runs a mutation tool;
- when targeted mutation is routed, the evidence packet carries a structured
  producer-owned candidate and bounded command or a named static limitation;
  a bare `requires_targeted_mutation` boolean is never the complete repair
  route;
- static decisions use RIPR static evidence vocabulary and never claim runtime
  adequacy;
- every gate evaluation with distinct output destinations writes deterministic
  JSON and Markdown before returning a non-zero exit code for a blocking decision.

## Behavior

The evaluator is a read-only command:

```text
ripr gate evaluate --root . \
  --repo-exposure target/ripr/reports/repo-exposure.json \
  --pr-guidance target/ripr/review/comments.json \
  --sarif-policy target/ripr/reports/sarif-policy.json \
  --labels-json target/ci/labels.json \
  --agent-verify target/ripr/workflow/agent-verify.json \
  --agent-receipt target/ripr/reports/agent-receipt.json \
  --recommendation-calibration target/ripr/reports/recommendation-calibration.json \
  --mutation-calibration target/ripr/reports/mutation-calibration.json \
  --mode visible-only \
  --out target/ripr/reports/gate-decision.json \
  --out-md target/ripr/reports/gate-decision.md
```

The command writes:

```text
target/ripr/reports/gate-decision.json
target/ripr/reports/gate-decision.md
```

`--out` and `--out-md` must select distinct output destinations. If `--out-md`
is omitted, its path is `--out` with the extension replaced by `.md`; thus
`--out report.md` requires an explicit, distinct `--out-md`. A collision is an
argument error (exit 2), refused before evaluation or either output write,
leaving existing bytes untouched and creating no output directories.
The comparison makes paths absolute relative to the invoking cwd (not
`--root`) and applies the shared native lexical `.` / `..` normalization.
It does not resolve ancestor symlinks, compare hard links or case-fold names;
it does not guarantee filesystem alias detection. Distinct parent/local paths
and, on Unix, backslash filenames versus directory separators remain distinct.

Every single-file gate input or output flag is named once. A repeat with a
different value is refused as a usage error (exit 2) naming both values, in
`gate evaluate` and `gate check`, before evaluation or either output write,
and an identical repeat is absorbed. A later file never silently replaces an
earlier one (#21621). Values are compared as written. `--mode` keeps its
last-wins override and the label flags accumulate. The commands around the
gate follow the same rule: `review-comments` and `baseline diff` and `update`
for their range, input and output flags, and `baseline create` for `--out`
(#21654).

#23746 extends the rule to the single-value flags of the remaining commands
that kept the last value: the flags that name a file or directory to read or
write, a revision, or a value the command records. The `ONCE_FLAGS` table in
`crates/ripr/tests/gate_repeated_input_flags.rs` lists them.
`evidence-health --out a --out b` and `pr-ledger record --gate a --gate b` are
usage errors (exit 2) that name both values, and for these flags the same
value twice is accepted. An empty second value is a different value.
Alternate spellings of one flag, such as `--output-dir` and `--out-dir`, count
as one flag. A `--help` on the same line is still answered. On those commands
the selectors and limits keep the last-wins override (`--mode`, `--format`
where the command did not already refuse two formats, `--max-seams`,
`--max-related-tests`, `--max-inline-comments`, `--top`, `--timeout-ms`, and
`reports ci-summary --upload-sarif` and `--comment-mode`), and `--label`,
`--labels`, `--exclude`, `--proof` and the scope `--path` of `explain` and
`context` accumulate (#23746).

The evaluator must not:

- post GitHub comments;
- edit source files;
- generate tests;
- upload SARIF;
- mutate GitHub state;
- run cargo-mutants or any mutation engine;
- rerun analysis unless a later explicit refresh mode is specified;
- change generated workflow defaults.

Generated workflows may later run the evaluator only when explicitly
configured. The default generated workflow remains advisory and non-blocking.

## Inputs

The evaluator may read these existing artifacts:

- repo exposure JSON;
- PR guidance JSON from `ripr review-comments`;
- SARIF policy JSON;
- repository config and suppressions;
- CI labels JSON;
- agent verify JSON;
- agent receipt JSON;
- recommendation calibration JSON;
- optional imported mutation calibration JSON;
- optional baseline artifacts for baseline-aware modes.

Missing optional inputs must remain visible as warnings, omitted input fields,
or unknown confidence. They must not invent evidence. Missing required inputs
for a configured mode should produce `config_error` with a repair command in
the Markdown output.

An exception policy's `status` is `active` (the default) or `final`. Any
other value is a load error, so a misspelled `final` cannot load as a ledger
without final enforcement (#21197).

Only `--pr-guidance` and `--gap-ledger` feed gate candidates. `--repo-exposure`
is advisory context, never a gate candidate source, so `gate evaluate` refuses
an invocation that supplies `--repo-exposure`, with or without `--baseline`,
and no candidate-feeding input up front instead of accepting it and failing
later as `config_error` after writing reports (#7741). `--baseline` is a
comparison input, not a candidate source (#7654). SARIF policy, receipts,
recommendation calibration, mutation calibration, and baseline artifacts
refine the decision only when present. The gate warns with the count when items
of a baseline's `entries` array name no gap and so cannot match one (#21195).

## Gate Modes

The policy vocabulary is:

- `visible-only` - writes a decision report and exits successfully. This is the
  default generated-workflow posture.
- `acknowledgeable` - records policy-eligible gaps as acknowledged when a
  configured acknowledgement label applies; otherwise it can fail.
- `baseline-check` - can fail only on policy-eligible gaps that are new or
  materially stronger than an explicitly supplied baseline.
- `calibrated-gate` - can fail only on new, policy-eligible, high-confidence
  gaps after recommendation calibration and optional mutation calibration
  evidence are applied.

Every mode writes the same JSON and Markdown surfaces. Failing modes still
preserve all evidence so reviewers can see what blocked, what was
acknowledged, what stayed advisory, and why.

`visible-only` must never fail because of RIPR evidence. It may still return
`config_error` for malformed command-line arguments, unreadable required files,
or invalid policy values.

When a completed `ripr gate evaluate` omits `--mode` and stderr is
non-interactive, the CLI must print a warning that the default is
`visible-only`, that it records advisory evidence, that findings never
block, and that exception-policy violations still can.
Missing-input usage errors and `config_error` reports must not print that
warning: those runs never applied the default mode to findings. The warning
must not change the decision, exit status, JSON, or Markdown report. An
explicit `--mode visible-only` suppresses the warning; blocking modes remain
opt-in.

## Labels And Acknowledgement

`ripr-waive` is the default acknowledgement label. It means:

- the top-level decision may become `acknowledged`;
- the matching gaps remain visible in JSON and Markdown;
- the report names the label that changed the decision;
- the label does not modify suppressions, baselines, SARIF, badges, or source
  files;
- the label does not hide the PR guidance recommendation.

Future acknowledgement labels may be configurable, but every configured label
must be explicit in the decision report.

The labels JSON is an array of labels, or an object with a `labels` array.
Each label is a string, or an object with a string `name` (the shape
`gh pr view --json labels` and the GitHub API write). A document or entry in
any other shape adds a warning to the decision, repeated on stderr, and
contributes no label; it never acknowledges a candidate. A blank label is
dropped, as a blank `--label` is (#21198).

`ripr-waive` does not override `visible-only` into blocking behavior. `full-ci`
or an equivalent future exhaustive label may opt into stricter modes only when
the generated workflow explicitly maps that label to a gate mode.

## Candidate Selection

A policy-eligible candidate must satisfy all of these conditions:

1. Current PR guidance or a gap ledger supplies the candidate. Repo exposure
   provides advisory context only. A baseline supplies comparison data.
   When both are supplied, the ledger's records are the candidates and the
   guidance supplies its scope disclosures. A guidance finding whose seam,
   canonical gap identity and gap id name no ledger record is not left
   undecided: it becomes a candidate from the guidance and gets the decision
   it gets without a ledger, in every mode. The gate then warns with the
   count and the first location, so the status is never `pass` (#21215).
   The same holds for a guidance finding whose only ledger records are ones
   the gate does not judge: a record that is not gate-candidate eligible
   (every repo-exposure record is `repo_scoped_not_pr_local`), fails the
   safe gate predicate, or lacks a complete repair route. The finding is
   judged from the guidance, with the labels, baseline and acknowledgements
   given to the gate; the unjudged records naming it are dropped rather than
   shown as a second `not_applicable` decision, and the warning names the
   first record's reason. A suppressed guidance row that names its gap only
   by gap id, such as the `not_pr_comment_eligible` row that
   `ripr review-comments --gap-ledger` writes for a record it declines, is
   the record restated: it cannot block and has no seam or canonical
   identity, so the ledger keeps its record, with its identities, and the
   row is not judged in its place. The status is then the ledger's own,
   which can be `pass` where that row alone reads `advisory`; neither can
   block. A record the ledger suppresses or configures off
   is the ledger's decision: it stays the finding's one visible `suppressed`
   decision and the guidance finding is not judged beside it. A supplied
   ledger therefore never leaves a guidance finding that can block less
   judged than the guidance alone does, except by a suppression it records
   (#21652). A record in policy state `waived`, `acknowledged`, `baseline_known` or
   `resolved` is not such a decision unless it is also suppressed: the
   guidance finding it names is judged with the acknowledgement and
   baseline inputs given to the gate.
   Whenever a finding is judged from the guidance beside a ledger, the limits
   of that review (`cap_omitted_seams`,
   `cap_omitted_seams_may_include_changed_lines`,
   `static_limited_omitted_seams` and `budget_stopped_seams`) are carried into
   the gate's `analysis_scope`, with the warnings and the `calibrated-gate`
   block they cause without a ledger (#21681). When the ledger decides every
   finding, they are not. Nor are they when the guidance was rendered from a
   ledger (`scope: gap_ledger_artifact`) and every finding has a record in the
   ledger given to the gate, because that ledger holds what the rendering left
   out (#21622).
   Two seams of one function can share a canonical gap. A record with another
   seam id does not name a finding when the ledger also has a record for the
   finding's own seam, or when that other seam is a finding of the same
   guidance (#22086).
2. The candidate is visible under configured severity and suppression policy.
3. The candidate is tied to a changed seam, changed owner function, or accepted
   PR-guidance changed-line fallback.
4. The candidate class is `weakly_gripped`, `ungripped`, or
   `reachable_unrevealed`.
5. The candidate includes concrete focused-test guidance such as a missing
   discriminator, assertion shape, candidate value, related test, or
   recommended test target.
6. The PR did not change a test that reaches the candidate's owner. Only
   per-candidate evidence counts: the PR guidance card's
   `changed_reaching_tests` names a test function the diff touched that is a
   related test tied to the owner by a reach-establishing relation (direct
   owner call, helper owner call, or a verified re-export chain). File or
   module proximity, name similarity, a test edit whose function could not be
   attributed, and the PR-wide `summary.unchanged_tests` flag never keep a
   candidate advisory, and a card without the field gets no waiver (#13893).
   Nor does an edit that adds no code to the test: a comment, a blank line, or
   a deleted line (#21177). Code added to the test does keep the candidate
   advisory, whether or not static evidence credits it, because a right test
   that `ripr` does not recognise must not block.

Unknown-stage and opaque classes may remain visible as advisory decisions, but
they must not block in the initial policy.

Configured-off candidates cannot block. Suppressed candidates cannot block.
Candidates with ambiguous placement or missing required evidence should remain
advisory unless a future spec explicitly promotes that case.

## Baseline Comparison

`baseline-check` and `calibrated-gate` may compare current candidates against a
baseline artifact. The baseline must be explicit. The evaluator must record the
baseline path and type it used.

A candidate is new when no baseline record has the same stable identity with
the same or stronger policy significance.

Stable identity comparison order:

1. `canonical_gap_id` when supplied directly, through
   `identity.canonical_gap_id`, or through
   `evidence_record.canonical_gap_id`;
2. `seam_id` when present;
3. PR guidance item ID or dedupe key;
4. finding ID or probe ID;
5. normalized repo-relative path, line, and source class.

Canonical gap identity is semantic evidence identity, not a new policy mode.
When present it lets reviewed baseline debt survive line movement and ordinary
refactors without making generated workflows blocking by default.

Rules 2-4 name where a gap is, not what it is. A seam id is minted from the
file, owner, kind and byte offset, so an edit to the condition at that offset
keeps the seam id while the missing value changes. When the baseline entry and
the candidate both carry a canonical gap id and the ids differ, no other rule
may join them: the candidate is new, and its reason names both ids (issue
#20364). The rules still join when either side carries no canonical gap id.

One baseline entry covers one gap. Two conditions in one owner can miss the
same value and share a canonical gap id. When more current gaps carry an id than
the baseline has entries for it (issue #20365):

- an entry covers the gap with the same seam id first;
- a remaining entry covers a gap on unchanged code before a gap on a changed
  line, and a suppressed gap last;
- when more gaps of one of those kinds remain than entries, none of them is
  covered, because the baseline cannot say which one was reviewed. Each is new,
  and its reason states how many gaps share the id and how many entries exist.
  Those entries do not pass on to a gap of a later kind.

`ripr check` names a Rust gap with a readable `gap:rust:...` id, and
`ripr baseline create --from-check` records that id. The evaluator derives the
same id from a guidance card's seam file, owner, kind and expression, records it
as `check_gap_id`, and treats it as a second spelling of the canonical gap id
for these rules (issue #20363). `ripr baseline diff` and `ripr baseline update`
apply the same divergence, one-entry-one-gap and `check_gap_id` rules.

A canonical gap id holds the file of the gap's function, so a function that moves
to another file gets a new id (issue #20369). A candidate that is still new after
the rules above is compared once more with the entries whose canonical gap id no
candidate carries. It takes such an entry, and is not new, when all of these hold:

- the id computed from the candidate's own facts, with the entry's recorded
  owner in place of its own, equals the entry's id. The owners name the same
  function in different files;
- the candidate's file declares a function of that name;
- the entry's file no longer does, or is gone. The gate sees gaps on changed
  lines only, so the reviewed gap of a function that was copied may still be
  there unseen.

One entry still covers one gap. The decision records the entry's id as
`moved_from_gap_id`; `ripr baseline diff` and `ripr baseline update` join the
entry through that field and leave its id unchanged.

Rule 5 is the legacy fallback selector. It is the least stable identity: a
stale entry left behind by a source edit, or a genuinely different gap that
shares the anchor, collides with it. A baseline match that succeeds only via
rule 5 is a legacy compatibility event and must not stay silent:

- The match still suppresses blocking during the compatibility window
  (`is_baseline_new` remains `false`) only for baseline entries that carry no
  canonical gap id. When the baseline entry carries a canonical gap id (any of
  `canonical_gap_id`, `identity.canonical_gap_id`,
  `evidence_record.canonical_gap_id`) that differs from the candidate's, the
  fallback join is refused and the candidate is new and blocks, exactly as
  `ripr baseline diff` classifies it (issue #1964; one shared divergence rule).
  A candidate with no canonical gap id of its own carries no divergence
  evidence, so it still joins a canonical-bearing fallback, disclosed as
  `legacy_path_line_class`, as `ripr baseline diff` does. Full canonical-only
  matching for legacy entries remains the deferred deprecation decision.
- The evaluator must emit a report-level warning naming the candidate and the
  matched legacy identity.
- The evaluator must record `baseline_match_kind: "legacy_path_line_class"`
  on the decision payload. The field is additive: canonical matches (rules
  1-4) and baseline-new candidates omit it, so their rendered decisions stay
  byte-identical.

A match on any of rules 1-4 is a canonical identity match and carries no
fallback disclosure, even when the fallback selector would also have matched.

A change must not waive its own gaps by editing the baseline (#21193). When the
candidate input records the evaluated base and head (`run_receipt` on PR
guidance) and the base commit is readable, an identity in a baseline item
is honored only if the baseline at the base revision, or at its merge base with
the head, already carries it. Identities are filtered one by one, so an item
recreated after its line moved stays honored through its canonical gap id. Because
one entry covers one gap, at most as many entries of a canonical gap id are
honored as that copy has, and an entry whose gap id was removed or replaced keeps
only the positions that copy leaves open to any gap. Either copy that can be read is
enough. The base copy is looked up under the configured path, following the
symlinks that revision's tree records, and only then under the path the
worktree resolves it to. When the base has nothing there and the head commits
the file, or puts a submodule or an outward link in the way, no item is honored.
An item honored only on the merge-base copy is listed in
`baseline_change.entries_removed_on_base` without a warning
(`status: "entries_removed_on_base"` when nothing was ignored). Other identities are ignored for
this evaluation, so a gap that only they name is new. This covers committed and uncommitted
edits, and a baseline file the base revision did not have. Metadata such as
`review` is not an identity. The decision reports
`baseline_change.status: "entries_not_honored"` with the base commit when an
item loses a canonical gap id or keeps no identity, lists that id (or an identity
of the item), and warns. It marks the reason of each new decision an ignored
identity named, also when no item is listed. Acknowledgement labels apply as usual.

When no comparison is possible (no recorded range, base commit not in the
checkout, baseline outside the repository or committed at neither revision),
the file is used as given. If it waived any candidate, the decision reports
`baseline_change.status: "not_checked"` with the reason; this does not change
the status or add a warning.

If the baseline is required but missing, unreadable, malformed, or produced by
an incompatible schema, the evaluator returns `config_error`. It must not guess
a baseline from the current artifact.

## Calibration Boundary

Recommendation calibration can adjust policy confidence when it names the same
PR guidance item, seam, target, suppression behavior, or static movement. It is
review-quality evidence: useful, noisy, wrong-line, already-covered,
wrong-target, summary-only-correct, suppressed-correctly, or unknown.

Mutation calibration can adjust policy confidence only when an existing
calibration report directly joins a runtime record to the same static seam.
The preferred join is `seam_id`. A fallback file/line join is usable only when
the calibration report records it as unambiguous. Ambiguous file/line matches,
unmatched runtime records, and runtime-only signal sections must not raise gate
confidence.

Calibration effects:

- static gap plus matching recommendation-calibration support can keep or raise
  confidence;
- static gap plus matching recommendation-calibration noise can keep the
  candidate advisory;
- static gap plus unambiguous mutation-calibration support can raise
  confidence;
- static gap plus unambiguous mutation-calibration non-gap evidence can lower
  confidence or keep the candidate advisory;
- runtime signal without a matching static candidate is calibration evidence,
  not a gate failure.

Gate summaries should describe runtime inputs as imported calibration evidence.
Runtime outcome labels stay inside calibration fields and must not become static
RIPR conclusions.

## Decisions

Top-level decision values are:

- `pass` - a non-advisory mode evaluated successfully and found no visible
  advisory, acknowledged, blocking, suppressed, or unknown-confidence decision.
- `advisory` - evidence is visible but not blocking, or the mode is
  `visible-only`. Visible-only never blocks on findings, so every completed
  visible-only evaluation that is not `blocked` or `config_error` reads
  `advisory`, including one that recorded nothing; there the token describes
  the mode, not a finding (#7445).
- `acknowledged` - at least one policy-eligible candidate was acknowledged by a
  configured label or an acknowledgement ledger row and nothing blocked.
- `blocked` - at least one policy-eligible candidate blocks under the explicit
  mode, a blocking exception-policy violation is present, or `calibrated-gate` finds in
  `analysis_scope` a changed file that was not read or parsed, or a malformed
  `parser_declined_files` or `absent_changed_files` list, or finds that the
  guidance was not shown to be read from the head commit (#21184).
- `config_error` - required input or policy configuration is invalid.

Per-candidate decision values are:

- `blocking`
- `acknowledged`
- `advisory`
- `suppressed`
- `not_applicable`

Top-level decision derivation order:

1. `config_error` when required inputs or policy are invalid.
2. `blocked` when any candidate decision is `blocking`.
3. `acknowledged` when no candidate blocks and at least one candidate is
   `acknowledged`.
4. `advisory` when mode is `visible-only`, any candidate is advisory, any
   candidate has unknown confidence, or any optional input limitation matters.
5. `pass` when a non-advisory mode evaluated successfully and nothing remained
   visible, acknowledged, blocking, suppressed, or unknown-confidence.

The evaluator may return a non-zero exit code only for `blocked` or
`config_error`.

The PR guidance warning `preview_language_findings_not_projected` is copied
verbatim into `warnings[]` (#20346), so the status is never `pass`. It is
warning-only: no candidate is added, changed or blocked because of it.

The Markdown report discloses the one case where `advisory` says nothing about
findings (#7445): when the mode is `visible-only`, the status is `advisory`,
no advisory, suppressed or unknown-confidence candidate and no warning was
recorded, and no exception-policy violation exists, it adds one paragraph
under the counts saying the status reflects the mode and naming the enforcing
modes. The JSON report and the status vocabulary are unchanged; machine
consumers read `mode`, the `summary` counts and `warnings`.

## JSON Shape

The gate decision JSON uses schema version `0.1`:

```json
{
  "schema_version": "0.1",
  "tool": "ripr",
  "status": "acknowledged",
  "mode": "acknowledgeable",
  "root": ".",
  "inputs": {
    "repo_exposure": "target/ripr/reports/repo-exposure.json",
    "pr_guidance": "target/ripr/review/comments.json",
    "sarif_policy": "target/ripr/reports/sarif-policy.json",
    "labels_json": "target/ci/labels.json",
    "labels": ["ripr-waive"],
    "agent_verify": "target/ripr/workflow/agent-verify.json",
    "agent_receipt": "target/ripr/reports/agent-receipt.json",
    "recommendation_calibration": "target/ripr/reports/recommendation-calibration.json",
    "mutation_calibration": null,
    "baseline": null
  },
  "policy": {
    "mode": "acknowledgeable",
    "threshold": "high_confidence_new_gap",
    "acknowledgement_labels": ["ripr-waive"],
    "default_workflow_posture": "advisory"
  },
  "summary": {
    "evaluated": 2,
    "blocking": 0,
    "acknowledged": 1,
    "advisory": 1,
    "suppressed": 0,
    "not_applicable": 0,
    "unknown_confidence": 0
  },
  "decisions": [
    {
      "id": "ripr-gate-67fc764ba37d77bd",
      "source": "pr_guidance",
      "decision": "acknowledged",
      "gate_reason": "policy-eligible gap acknowledged by ripr-waive",
      "seam_id": "67fc764ba37d77bd",
      "source_id": "ripr-review-67fc764ba37d77bd",
      "static_class": "weakly_gripped",
      "severity": "warning",
      "placement": {
        "path": "src/pricing.rs",
        "line": 88
      },
      "policy": {
        "mode": "acknowledgeable",
        "threshold": "high_confidence_new_gap",
        "acknowledgement_label": "ripr-waive",
        "baseline_identity": null
      },
      "evidence": {
        "missing_discriminator": "amount == discount_threshold",
        "assertion_shape": "Assert the returned discount behavior directly.",
        "candidate_values": ["amount == discount_threshold"],
        "recommended_test": "tests/pricing.rs::discounted_total_boundary",
        "nearby_test_changed": false,
        "suppressed": false,
        "configured_off": false,
        "recommendation_calibration": {
          "available": true,
          "outcome": "useful",
          "confidence_effect": "supports_static_gap"
        },
        "mutation_calibration": {
          "available": false,
          "confidence_effect": "not_used"
        }
      }
    }
  ],
  "warnings": [],
  "limits_note": "Optional policy over static RIPR evidence; advisory by default; runtime mutation calibration is used only when supplied."
}
```

## Field Contract

- `schema_version` - currently `"0.1"`.
- `status` - one of `pass`, `advisory`, `acknowledged`, `blocked`, or
  `config_error`.
- `mode` - one of `visible-only`, `acknowledgeable`, `baseline-check`, or
  `calibrated-gate`.
- `inputs` - normalized paths and labels used by the evaluator. Optional inputs
  should appear as `null` or produce a warning when they are absent.
- `policy.mode` - effective gate mode after config and CLI precedence.
- `policy.threshold` - initially `high_confidence_new_gap`.
- `policy.acknowledgement_labels` - configured labels that can turn a blocking
  candidate into a visible acknowledged decision.
- `policy.default_workflow_posture` - must remain `advisory` for generated
  workflows unless a later explicit configuration changes it.
- `summary.evaluated` - candidate count considered after parsing inputs.
- `summary.blocking` - count of candidate decisions that make the gate fail.
- `summary.acknowledged` - count of candidate decisions made non-failing by an
  acknowledgement label or an acknowledgement ledger row.
- `summary.advisory` - count of visible non-blocking decisions.
- `summary.suppressed` - count of suppressed or configured-hidden candidates
  preserved in the gate report.
- `summary.not_applicable` - count of parsed records that are outside the
  configured policy scope, including gap-ledger records that are not
  gate-candidate eligible, such as an already-observed gap. A record the gate
  does not judge is not counted when it names a supplied PR-guidance finding
  that no ledger record decides; that finding is counted by its guidance
  decision.
- `summary.unknown_confidence` - count of candidates that could not satisfy
  high-confidence requirements.
- `decisions[].source` - source artifact family such as `pr_guidance`,
  `repo_exposure`, `sarif_policy`, or `agent_receipt`.
- `decisions[].decision` - one of `blocking`, `acknowledged`, `advisory`,
  `suppressed`, or `not_applicable`.
- `decisions[].gate_reason` - short policy explanation for human summaries.
- `decisions[].static_class` - source static class copied without rewriting
  seam-grip classes into finding classes.
- `decisions[].severity` - configured severity from the source surface.
- `decisions[].policy` - mode, threshold, acknowledgement, and baseline facts
  that affected the candidate.
- `decisions[].evidence` - static evidence and optional calibration confidence
  effects used for the candidate.
- `warnings[]` - missing optional inputs, unsupported labels, ambiguous
  calibration, baseline limitations, or schema limitations.
- `limits_note` - static/runtime and advisory-default boundary text.

## Markdown Shape

The Markdown report should be compact enough for a job summary:

```text
# RIPR Gate Decision

Decision: acknowledged
Mode: acknowledgeable
Evaluated: 2
Blocking: 0
Acknowledged: 1
Advisory: 1

## Acknowledged

- src/pricing.rs:88 weakly_gripped
  Reason: policy-eligible gap acknowledged by ripr-waive
  Evidence: missing discriminator amount == discount_threshold
  Action: keep the acknowledgement visible or add the focused test and rerun
  `ripr agent verify`.

## Limits

Optional policy over static RIPR evidence. Generated workflows are advisory by
default. Runtime mutation calibration is imported confidence evidence only.
```

Markdown must not hide acknowledged decisions. If the evaluator exits with a
blocking code, the Markdown still needs enough detail for the next agent or
reviewer to resolve the state.

## CI Projection

Generated workflows should not run the gate by default. A future generated
workflow may opt in with explicit configuration, for example:

```yaml
env:
  RIPR_GATE_MODE: acknowledgeable
```

When configured, the workflow should:

- run existing advisory evidence producers first;
- run the gate evaluator after PR guidance and repo exposure exist;
- append the gate decision summary to `$GITHUB_STEP_SUMMARY`;
- upload `target/ripr/reports/gate-decision.json`;
- upload `target/ripr/reports/gate-decision.md`;
- fail only when the evaluator returns a blocking decision in an explicit
  blocking mode.

The workflow must preserve existing PR guidance, SARIF, badge, agent, cockpit,
and calibration artifacts even when the gate blocks.

## Required Evidence

Implementation must add:

- a spec-pinned gate decision schema in `docs/OUTPUT_SCHEMA.md`;
- a read-only evaluator that writes JSON and Markdown;
- tests for every gate mode;
- tests for acknowledgement labels and visible acknowledged decisions;
- tests for suppression and configured-off behavior;
- tests for missing optional inputs and required-input config errors;
- fixture cases for advisory, acknowledged, baseline-check,
  fail-on-new-high-confidence-gap, suppression, missing-input, and calibration
  agreement or disagreement;
- generated workflow tests proving advisory defaults remain unchanged;
- docs explaining visibility versus gating and static/runtime boundaries.

## Non-Goals

Calibrated gates must not:

- change default generated workflow posture from advisory to blocking;
- fail on every visible RIPR recommendation;
- run mutation testing;
- infer runtime outcomes from static evidence;
- hide acknowledged or waived gaps from summaries;
- post inline comments;
- edit source files;
- generate tests;
- change SARIF, badge, PR guidance, recommendation calibration, mutation
  calibration, or agent receipt schemas without an explicit compatibility
  note;
- split the public crate surface.

## Acceptance Examples

- With no gate mode configured, generated CI remains advisory even when PR
  guidance contains policy-eligible gaps.
- In `acknowledgeable`, a policy-eligible gap without `ripr-waive` can produce
  a blocking decision and still writes JSON/Markdown evidence.
- In `acknowledgeable`, the same gap with `ripr-waive` produces an
  acknowledged decision that remains visible in summaries.
- In `baseline-check`, a candidate already present in the baseline with the
  same or stronger policy significance does not block.
- In `calibrated-gate`, a changed-line `weakly_gripped` seam with missing
  discriminator, no nearby test change, and supporting calibration can block
  when no acknowledgement applies.
- A configured-off or suppressed seam does not block and is counted as
  suppressed or not applicable.
- A PR-guidance `static_limitation` row (a withheld changed seam, or a
  `ripr check` finding with no guidance entry) is a `suppressed` decision and
  never blocks. Rows carrying a check finding `id` also add a warning naming
  their count (#20315).
- A change that adds a boundary gap and switches its class off in `ripr.toml`
  exits 0 with status `advisory`, one suppressed decision for the gap and a
  warning that the range changes `ripr.toml`.
- Ambiguous mutation calibration does not raise confidence enough to block.
- Missing optional mutation calibration does not invent runtime confidence.
- A severe RIPR gap with a safe Rust predicate/operator fact emits a bounded
  targeted-mutation candidate; unsupported or ambiguous seam families emit a
  named `static_limitation` instead.
- `impacted_evidence` refusing missing or invalid PR evidence removes only the
  `latest.{json,md}` outputs that existed, unchanged, when the run started.
  If either output appeared or changed since then, both are left in place and
  reported, and an output whose metadata cannot be read is reported as a
  cleanup failure. `--check` removes nothing. The stamp is taken before the
  evidence is read; the check and the removal are not atomic (#5307).

## Test Mapping

Initial implementation should add tests for:

- gate mode parsing and default `visible-only` behavior;
- decision JSON and Markdown rendering;
- output destination collisions and distinct-format controls through the real
  CLI (`crates/ripr/tests/cli_smoke/output_leaf_identity.rs::gate_*`): identical
  explicit paths, dot segments, relative/absolute aliases and implicit Markdown
  collision preserve sentinel bytes with exit 2 and no reported write;
- acknowledgement label handling;
- baseline comparison behavior;
- `pr_evidence` candidate and limitation projection for targeted mutation;
- `impacted_evidence` preserves the same targeted-mutation route without
  executing a mutation engine;
- `impacted_evidence` refusal cleanup keeps outputs a concurrent run wrote,
  removes outputs that predate the run, and reports unreadable stamps
  (`crates/ripr/src/app/impacted_evidence/tests.rs::output_written_while_evidence_is_read_is_left_by_the_real_run`
  and the `refus*`/`*partner*`/`*unreadable*` tests beside it);
- high-confidence candidate filtering;
- configured severity and suppression behavior;
- missing and malformed input reports;
- recommendation calibration agreement and disagreement;
- mutation calibration agreement, disagreement, and ambiguous join handling;
- generated workflow opt-in wiring;
- a producer-declared static limitation outranks the PR-wide nearby-test
  reason in the gate headline without changing eligibility
  (`crates/ripr/src/output/gate/tests.rs::gate_static_limitation_reason_outranks_pr_wide_nearby_test_flag`).
- a check document whose findings array was cut by the byte budget discloses
  `analysis_outcome.document_complete: false` (additive, only when bounded,
  with `findings_rendered`/`findings_total`) while `analysis_complete` stays
  the analysis verdict, and the shared incomplete-outcome predicate refuses it
  at every gate, baseline, RIPR Zero, and PR-summary position even without
  `run_limitations[]` (#9010; negative tests with unbounded controls in
  `crates/ripr/src/output/gate/tests.rs`, `output/ripr_zero_status.rs`, and
  `app/pr_summary/json.rs`).
  A document with both `document_complete: false` and `analysis_complete:
  false` keeps the already-incomplete typed outcome kind in refusals.

These two controls exercise the candidate source boundary.

- `crates/ripr/src/cli/commands/gate_tests.rs::gate_evaluate_refuses_repo_exposure_only_up_front`
- `crates/ripr/src/cli/commands/gate_tests.rs::gate_evaluate_pr_guidance_with_repo_exposure_still_evaluates`

## Implementation Mapping

- `crates/ripr/src/cli/commands/gate.rs` validates the request before writing
  reports and maps the decision to the command exit status.
- `crates/ripr/src/output/gate.rs` builds the report and renders the gate
  decision as JSON and Markdown.

Additional evidence comes from these surfaces.

- fixture expectations under the boundary-gap corpus;
- generated workflow opt-in wiring only after the pure evaluator is
  fixture-backed.

## Metrics

- `gate_decisions_evaluated`
- `gate_decisions_blocking`
- `gate_decisions_acknowledged`
- `gate_decisions_advisory`
- `gate_decisions_suppressed`
- `gate_decisions_unknown_confidence`
- `gate_config_errors`
