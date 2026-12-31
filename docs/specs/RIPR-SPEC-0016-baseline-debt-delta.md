# RIPR-SPEC-0016: Baseline Debt Delta

Status: accepted

## Problem

Campaign 15 added an optional read-only gate evaluator, and Campaign 16 made
gate adoption visible and safer for teams. A repository can now see advisory
findings, acknowledgement labels, suppressions, baseline-aware decisions, and
explicit calibrated gate outcomes.

The next adoption gap is operational. Teams should not have to hand-author a
baseline ledger or inspect raw gate-decision JSON to answer:

```text
Which reviewed baseline gaps are still present?
Which reviewed gaps disappeared?
Which current gaps are new policy-eligible debt?
Which current gaps were acknowledged or suppressed?
Which baseline records are stale, malformed, or missing current inputs?
```

Without a deterministic debt delta report, RIPR can tell a PR what policy would
do, but it cannot yet make historical behavioral-grip debt easy to shrink.

## Product Contract

The baseline debt delta report is advisory movement evidence over existing gate
decisions and reviewed baseline records. It does not make policy decisions.
`ripr gate evaluate` remains the pass/fail authority for configured gate modes.

The contract is:

- baselines are reviewed historical-debt ledgers, not suppressions;
- the report compares current evidence to an explicit checked-in baseline;
- new debt is visible and never auto-adopted;
- resolved baseline entries are visible so teams can shrink the ledger;
- acknowledged and suppressed current findings remain visible in separate
  buckets;
- malformed or stale baseline records are repair-oriented warnings, not hidden
  success;
- generated CI may upload and summarize the report, but the report itself does
  not fail CI;
- the report never changes analyzer identity, gate policy semantics, LSP
  behavior, generated workflow defaults, or source files.

## Behavior

`ripr baseline create`, `diff` and `update` take `--root` and, without it,
resolve the workspace root the way `ripr check` does (#18180). Default and
relative `--out` / `--out-md` paths are written under that root, never the
invocation directory. Supplied input paths, `--baseline` included, are read as
typed from the invocation directory, so one spelling names one file across the
three commands; `baseline update` without `--out` rewrites the `--baseline` file
it read. A default or relative `--out` is judged against that root before
anything is written, so a committed `.ripr` or `target` link under the root is
refused; an absolute `--out` is the caller's choice, and `--dry-run` writes
nothing and is not judged. The "already exists" retry
command repeats a typed `--root` and the typed `--from` and `--out` spellings.

When a relative input is absent as typed but the same relative path exists
under the resolved root (the usual case after an earlier command wrote it
there from a subdirectory), the command prints a note on stderr naming the
flag and the path that works (#18989). The read still uses the typed path;
nothing is redirected. `zero status`, `pr-ledger record` and `plus` print the
same note.

The command surface is:

```text
ripr baseline diff \
  --baseline .ripr/gate-baseline.json \
  --current target/ripr/reports/gate-decision.json \
  --out target/ripr/reports/baseline-debt-delta.json \
  --out-md target/ripr/reports/baseline-debt-delta.md
```

Path options require an explicit value. Without a help request, a following
`--option` token is a usage error (exit `2`) before either report is written.
Prefix a literal filename beginning with `--` with `./`. Explicitly named unreadable inputs retain the
advisory incomplete-report behavior described below.

The command writes:

```text
target/ripr/reports/baseline-debt-delta.json
target/ripr/reports/baseline-debt-delta.md
```

The report producer must not:

- create or update baselines;
- post GitHub comments;
- edit source files;
- generate tests;
- run mutation testing;
- rerun analysis unless a later explicit refresh mode is specified;
- change generated workflow defaults;
- turn advisory movement evidence into a gate failure.

## Inputs

Required inputs:

- `.ripr/gate-baseline.json` or an equivalent explicit baseline path;
- `target/ripr/reports/gate-decision.json` or an equivalent current gate
  decision path.

Optional inputs:

- PR guidance JSON such as `target/ripr/review/comments.json`;
- agent receipt JSON such as `target/ripr/reports/agent-receipt.json`;
- targeted-test outcome JSON;
- recommendation calibration JSON;
- labels JSON captured by generated CI;
- repository config and suppressions when already available to the caller.

Missing optional inputs must appear as `missing_current_input`, `unknown`, or a
warning. Missing required inputs should produce an incomplete report with repair
guidance. The report must not synthesize current evidence from the baseline.

## Baseline Record Contract

Baseline records are stable identities plus review metadata. The first baseline
ledger shape is expected to be:

```json
{
  "schema_version": "0.1",
  "tool": "ripr",
  "kind": "gate_baseline",
  "created_at": "2026-05-08T00:00:00Z",
  "source_report": "target/ripr/reports/gate-decision.json",
  "mode": "baseline-check",
  "reviewed": false,
  "entries": [
    {
      "identity": {
        "canonical_gap_id": "pricing::discount::threshold_equality",
        "seam_id": "67fc764ba37d77bd",
        "source_id": "ripr-review-67fc764ba37d77bd",
        "id": "ripr-gate-67fc764ba37d77bd",
        "dedupe_key": "ripr:67fc764ba37d77bd:src/pricing.rs:88",
        "fallback": "src/pricing.rs:88:weakly_gripped"
      },
      "path": "src/pricing.rs",
      "line": 88,
      "static_class": "weakly_gripped",
      "decision": "advisory",
      "review": {
        "reviewed": false,
        "owner": null,
        "reason": "initial adoption baseline",
        "created_at": "2026-05-08T00:00:00Z",
        "review_after": null,
        "source": "target/ripr/reports/gate-decision.json"
      }
    }
  ]
}
```

`ripr baseline create` writes this ledger shape from existing gate-decision
JSON. It includes `advisory`, `acknowledged`, and `blocking` decisions; skips
`suppressed`, configured-off, `not_applicable`, and malformed decisions, except
that a gap ledger's `not_applicable` record of a gap that is still open is
included, and `baseline diff` counts it as `still_present` (#21191); writes
`reviewed = false` with an initial adoption review reason plus optional owner,
created, review-after, and source metadata fields; refuses to overwrite without
`--force`; and supports `--dry-run` for review without writing. It refuses a
source decision whose top-level `status` is `config_error` (#17767): that gate
run stopped before evaluating any candidate, so its empty `decisions` list is
not evidence of zero existing debt and must not become an empty baseline. The baseline is
a historical-debt ledger and does not suppress or silence current findings by
itself.

An overwrite refusal prints a complete retry retaining the supplied `--from`
and effective `--out` as shell-quoted path arguments, with explicit `--force`.
It does not write anything before the operator chooses that retry. On Windows,
the error also directs paths containing `$`, backticks, or `%`, and commands
using `printf` escape fragments, to Git Bash rather than WSL or Command Prompt.
This disclosure retains the shared formatter's expansion-safety restrictions;
it does not add shell compatibility.

The review metadata object is additive. Campaign 17 baseline files that only
contain `reviewed` and `reason`, or omit `review` entirely, remain valid. The
diff report must preserve any present metadata into baseline-derived delta
items and render missing metadata fields as unknown/null rather than rejecting
the entry.

## Identity Matching

The report compares baseline records to current gate decisions using stable
identity fields in this order:

1. `canonical_gap_id` when present in both records;
2. `seam_id` when present in both records;
3. `source_id` when present in both records;
4. gate decision `id` when present in both records;
5. `dedupe_key` when present in both records;
6. stable fallback made from normalized repo-relative path, line, and static
   class.

`canonical_gap_id` is optional and additive. It may be supplied directly on the
record, under `identity.canonical_gap_id`, or under
`evidence_record.canonical_gap_id`; older ledgers without it remain valid. The
fallback must be deterministic and documented in the JSON. It is less stable
than semantic or seam identity and should produce a warning when it is the
selected match method.

If more than one current record matches one baseline identity, the report must
mark the baseline entry `stale_baseline_entry` or `invalid_baseline_entry`
instead of selecting a current record arbitrarily.

A current decision may also carry `check_gap_id`, the id `ripr check` prints for
the same gap. It joins at the same rank as `canonical_gap_id`, so an entry
written by `ripr baseline create --from-check` stays joined (issue #20363). When
both sides carry a canonical gap id, neither equals the other side's
`check_gap_id`, and the ids differ, no lower rule may join them: the entry is
`stale_baseline_entry` and the current decision is `new_policy_eligible` (issue
#20364). When several gaps share one id, each entry covers one of them under the
rules in RIPR-SPEC-0014 § Baseline Comparison (issue #20365).

## Canonical Identity Authority and Compatibility Window

Canonical gap identity is the normal gate-baseline authority: `canonical_gap_id`
first, then the governed `seam_id` / `source_id` / `id` / `dedupe_key` chain
where explicitly permitted. The legacy `path:line:static_class` fallback is
compatibility evidence only, and every fallback-only join is a reviewable
compatibility event that can never stay silent:

- the joined item carries `baseline_match_kind: "legacy_path_line_class"`,
  `stale_baseline_warning: true`, the retained `matched_legacy_identity`, and
  the retained `canonical_replacement_candidate` (null when the current
  candidate names none) in JSON, plus a "Legacy fallback matches" section in
  Markdown;
- the report emits a warning per fallback-only join and counts all such items
  in `delta.legacy_fallback_match`, which generated CI summarizes;
- when both sides carry a `canonical_gap_id` and they differ, the fallback
  join, like any other join below canonical identity, is stale: the reviewed entry goes `stale_baseline_entry` and the current
  decision stays unmatched, so a genuinely new canonical gap surfaces as
  `new_policy_eligible` instead of looking historical;
- when the reviewed entry preserves a repository `root` that differs from the
  current report root, the fallback join is likewise stale: foreign history is
  never laundered into this repository's delta.

New baselines refuse fallback identity as primary authority: `ripr baseline
create` writes only canonical or governed identities, preserves the source
report `root` on the report and on each entry, and counts refused
fallback-only decisions under `summary.skipped.fallback_only` with a loud
warning. The deterministic migration route is
`ripr baseline update --migrate-legacy-identities`: an unambiguously
fallback-joined entry whose current decision carries a canonical gap id gains
that canonical identity (path, line, decision, evidence, and review travel
untouched), each replacement is recorded under the `update` section for
independent review, and conflicting or cross-root migrations are refused with a
warning. Migration never adopts new current debt, and removal of resolved
debt additionally requires `--remove-resolved`: a migration-only run preserves
unmatched entries with a warning instead of shrinking the reviewed baseline.
The shrink-only update agrees with the delta refusal: a diverged or
cross-root fallback join preserves the entry unchanged and leaves the current
decision unmatched, so both surfaces tell the same story about the same
evidence. Root spellings compare after normalization (separators unify,
a single leading `./` folds away, trailing slashes drop); genuinely different
forms of one checkout stay distinct and fail safe toward stale visibility.

Analyzer-build identity (issue #7421): `baseline create` copies the source
gate decision's `subject.analyzer_version` (issue #5474) into the ledger and
warns when the source predates it. `baseline diff` joins the two sides'
builds: a `MatchResult::None` entry across a provable build boundary — both
sides recorded and differing, or exactly one side recorded (the unrecorded
side predates build identity) — is a stale identity-discontinuity item
carrying both versions and a refresh route, never `resolved`. Both sides
unversioned (the old-vs-old case) or both sides recording the same build
keep the legacy `resolved` classification. Canonical identities that
persist across the upgrade still join normally: the disclosure never
reclassifies a successful match.

Compatibility window: the baseline schema version stays `0.1` and every change
is additive. Ledgers written before root preservation (no `root`), before
canonical identities (no `canonical_gap_id`), or before build identity
(no `subject`) remain parseable; entries without a root skip the cross-root
refusal and stay comparable. Baselines without a recorded build fail safe
toward stale disclosure against a versioned current side. Canonical-match
items render byte-identical to before the disclosure existed.

## Delta Buckets

Every parsed baseline or current decision should land in exactly one primary
bucket:

- `still_present` - the baseline identity is present in current evidence.
- `resolved` - the baseline identity is absent from current evidence, no
  replacement identity was matched, and the two sides' producing analyzer
  builds do not disclose an identity discontinuity.
  A gap-ledger row with `gap_state: "already_observed"` counts as absent: the
  ledger lists every seam, and that state says the tests already catch this one
  (issue #20367). The entry still needs a scope that covers its file.
- `new_policy_eligible` - a current policy-eligible decision is not in the
  baseline.
- `acknowledged` - a current decision is visible and acknowledged by label or
  policy.
- `suppressed` - a current decision is suppressed or configured off and remains
  visible in the report. A baseline entry absent from current evidence because
  the current side withheld its owner by an owner opt-out (a
  `#[mutants::skip]` added after the baseline, disclosed as
  `analysis_scope.owner_opt_outs` and copied from the gap ledger by `gate
  evaluate`) is also `suppressed`, carries `"withheld_by":
  "owner_mutants_skip"`, and is never `resolved` (issue #14898). The entry
  matches by its seam id, or by the `changed_owner` the baseline recorded from
  the decision's `repair_route.changed_owner`, because the inserted attribute
  line gives the owner's seams new ids. A suffixed same-named owner (`#<n>`,
  or `#L<line>` before #18075), a legacy entry with no `changed_owner` in a withheld owner's
  file, or a malformed disclosure cannot establish identity: that entry is
  `stale_baseline_entry` with `"evaluation": "not_evaluated"`. `baseline update
  --remove-resolved` keeps both through the same predicate.
- `stale_baseline_entry` - a baseline record can be parsed but no longer joins
  cleanly because its identity is ambiguous, obsolete, or incompatible,
  including analyzer-version identity discontinuity across an upgrade. A
  baseline entry absent from current evidence whose path is not covered by the
  current decision's disclosed `diff_scoped_changed_files` `analysis_scope`
  (`changed_production_files` only: `changed_files` also names non-Rust files the
  seam analysis never read), or whose current decision
  discloses no, a malformed, or an unrecognized scope, skipped seams
  (`unevaluated_seams`), brief-cap-omitted or policy-omitted seams (`cap_omitted_seams`,
  `omitted_by_policy`; a missing key means an older producer), lists the path in
  `parser_declined_files` (a file whose parse was declined extracts no seams, so
  `changed_production_files` excludes it), or
  lists the path in `absent_changed_files`, is also `stale_baseline_entry` and
  carries `"evaluation": "not_evaluated"` plus `not_evaluated_reason`
  (issue #9301). It is never `resolved`, and `baseline update
  --remove-resolved` keeps it through the shared
  `absence_not_evaluated_reason` predicate. When the current decision's `status`
  is `config_error`, the reason names the failed gate run, whatever builds the
  two sides record (#21195). A `gap_ledger_artifact` scope lists
  only the surviving ledger records' anchor files, not the files analyzed, so it
  always yields `not_evaluated`. The ledger path can instead carry a producer
  coverage disclosure (#9599): a ledger built from a complete `ripr check
  --format repo-exposure-json` run (`run_status: complete`, no seam limit, no
  parse-declined or skipped generated Rust files, and a stamped Rust-workspace
  corpus identity from a producer-issued, content-committed artifact) records
  `analysis_coverage` with a digest of its exact, complete record set and
  `corpus.analyzed_production_files` captured from the inventory's admitted
  production-role inputs, independently of surviving seams and on cache hits.
  `gate evaluate` emits the `rust_workspace_complete` scope only on the
  gap-ledger path, only while that digest still matches the ledger's records,
  and only while the disclosed corpus hash, production-file membership and
  non-Rust analysis-input identity (the ledger's
  `analysis_coverage.corpus.analysis_inputs`, copied from the repo-exposure
  artifact's top-level `analysis_inputs`, not `source_subject.corpus`: the classified
  configuration including its raw `ripr.toml` bytes, `.ripr/test_intent.toml`,
  the suppressions file, `RIPR_CFG_FEATURES`, the Cargo workspace-manifest and
  configuration identity, `Cargo.lock`, the toolchain label and the analyzer
  build identity, as the producer cache key hashes them) equal the gated
  tree's, recomputed with the producer's own helpers; a missing or partial
  input identity fails closed. So a byte-different `ripr.toml` (comments,
  whitespace, CRLF) refuses coverage and `RIPR_CFG_FEATURES` at the gate must
  match the producer's. The manifest identity and the toolchain label are
  machine-bound (checkout path, ancestor and Cargo-home configuration, `PATH`,
  `CARGO_*`/`RUSTUP_*` values), so a gate in the producer's checkout matches them
  directly; elsewhere the portable route below applies. The seam limit is not compared: a `run_status: complete` run
  asserts no limit applied. The hashes are the cache key's 64-bit FNV digests:
  non-adversarial change detection, not authentication. A refusal is named in
  the fallback scope's additive `coverage_refused` (the differing classes:
  `content`, `membership`, `config`, `test_intent`, `suppressions`,
  `cfg_features`, `workspace_manifests`, `lockfile`, `toolchain`,
  `analyzer_version`, `records_or_disclosure`, `config_unloadable`,
  `unverifiable`), which `baseline diff` quotes in its not-evaluated reason; a
  filtered, edited or stale ledger, or an evaluation with no loadable root,
  falls back to `gap_ledger_artifact`.
  Portable route (#10166). A ledger made in one checkout and gated in a
  byte-identical copy at another path (another runner, or local versus CI)
  would otherwise always refuse on `workspace_manifests`, because that hash
  and the toolchain label differ on every machine. The route is defined by the
  differing classes, not by the path: it also admits a same-path rerun whose
  machine-level Cargo setup drifted. The producer therefore also
  discloses `analysis_coverage.corpus.portable_workspace_identity` (from the
  repo-exposure artifact's top-level field of the same name), a hash of only
  what the tree holds, folded from the values the cache key computes: Cargo
  manifests and language markers, `Cargo.lock`, the `.snap` listing, linked
  crate roots, workspace symlinks, and the in-root `.cargo/config*` and
  `rust-toolchain*` files (root-relative path, presence, bytes). No ancestor
  directory, Cargo home, `PATH`, environment value or toolchain label is
  hashed, and the identity is never part of a cache key, so no cache entry
  changes. Ancestor directories are consulted only to withhold the identity
  (below), and the one machine-level fact folded in is a boolean (see next). Gate
  admission admits coverage when the machine-bound inputs match (unchanged), or
  when both portable identities are present and equal, `workspace_manifests`
  is among the differing classes, and `workspace_manifests` and `toolchain` are
  the only differing classes (`toolchain` may additionally differ). Every other class (`content`, `membership`, `config`,
  `test_intent`, `suppressions`, `cfg_features`, `lockfile`,
  `analyzer_version`) must still match exactly, and a `toolchain` difference
  alone is refused (the machine-bound manifests identity then matched, so
  nothing but a real environment change explains it). The identity also binds
  whether the Cargo configuration may select a build target, the one
  machine-level fact folded into the identity; computing that boolean
  reads ancestor and Cargo-home configuration and `CARGO_BUILD_TARGET`, but
  none of those bytes is hashed. The producer folds it from the values its
  corpus cache key computed in the same run (on a stat-only cache hit as on a
  rebuilt key); its one extra read is a walk of the in-root `Cargo.toml` files for the outside-path check below (#19616); the fold, including its in-root
  configuration reads, runs beside the key before the classification walk,
  and the writer emits it as captured, never recomputed at write time. The gate
  reads the same value standalone, only after a machine-bound mismatch; the
  two are equal for the same tree. The identity is withheld, so the route stays closed and the
  refusal stays named, for a workspace member outside the root, an in-root
  `Cargo.toml` (a `path` dependency, `[patch]`/`[replace]` path, target path or
  `package.build`) or in-root `.cargo/config*` (`paths`, a source `directory`
  or `local-registry`, a `file:` registry `index`/`registry` URL) naming a path that resolves outside the root or is absolute,
  in-root `.cargo/config*` with any `include` (the included file is neither
  scanned nor hashed), or one that cannot be parsed (#19616), a symlink that
  leaves the root, an incomplete symlink listing, an unreadable in-root
  configuration file, and a root that reads a `Cargo.lock` or `[workspace]`
  manifest from a parent directory (the root has no lockfile of its own but a
  parent has one; or the root's `Cargo.toml` declares no `[workspace]` and a
  parent `Cargo.toml` declares one or cannot be parsed; or its `Cargo.toml` is
  missing, cannot be parsed, or sets `package.workspace` to anything but the
  root itself; both the canonical and
  the as-given parent chains are checked); a ledger from an older producer has
  none. Path dependencies, `[patch]` entries and Cargo configuration `include`
  that leave the root are not followed on this route, and are not followed on
  the same-path machine-bound route either. Line endings are compared as bytes, so a CRLF checkout of
  the same tree refuses; in-root Cargo configuration paths are spelled with `/`. Reasoning: ripr reads the tree statically, and out-of-tree Cargo
  setup differs on every runner for identical trees, so requiring it made the
  ledger route unusable across a producer job and a gate job; comparing the
  in-tree inputs keeps a real in-tree difference fail-closed. What is not
  compared can change which tests Cargo registers: parent-directory Cargo
  configuration, Cargo home, `PATH`, `CARGO_*`/`RUSTUP_*` values, the toolchain
  label or a toolchain override, and the provider metadata from `cargo
  metadata` whose digests embed absolute paths (the dependency information
  Cargo reports for this machine, including crate registry contents used to
  recognize some test libraries, whose eligibility can change classification).
  Admission through this route is
  disclosed: the gate scope carries `workspace_inputs_compared:
  "in_tree_only"` and a plain-words `workspace_inputs_note`, and the Markdown
  decision a `Workspace inputs compared` section; `baseline diff` Markdown
  repeats the disclosure and its JSON carries the scope verbatim. Both are
  absent when the machine-bound inputs matched, and a ledger-supplied copy of
  the gate-owned marker is stripped. A `rust_workspace_complete` scope in a
  `--pr-guidance` document is dropped. Under `rust_workspace_complete` an absent
  entry resolves only when its path is a normalized relative `.rs` path (no
  `..`, `.`, empty, absolute, drive-prefixed, backslash or surrounding-space
  spelling) in the producer's disclosed production-file membership; every other path
  stays `not_evaluated`. The digest is tamper-evident, not authentication, and a
  hand-edited gate-decision is out of scope for this contract.
  Records are committed only by `records_digest` and `records_total`; the
  covered membership is workspace-derived, so a ledger writer who deletes
  records and recomputes both still earns the disclosure. The digest is
  tamper-evident against accidental filtering, not authentication.
  Accepted limits, stated plainly: the contract does not authenticate the
  producer. A ledger rewritten by someone who recomputes `records_digest` on a
  tree whose corpus still matches earns the scope; `baseline diff` and `baseline
  update` trust a hand-edited gate-decision file.
  Discovery does not follow source symlinks or symlinked parent directories.
  Their aliased paths are absent from production membership and remain
  `not_evaluated`. Missing, malformed or unverified membership fails closed;
  a complete empty membership list covers no baseline paths.
  Coverage is file-level by construction: the seam selector matches every seam in
  a working-set file (changed line, changed owner, related test, else same-file),
  so a seam in a covered file is either present in the decisions or counted in
  `unevaluated_seams`, `cap_omitted_seams` or `omitted_by_policy`.
- `invalid_baseline_entry` - a baseline record is malformed or missing required
  identity fields.
- `missing_current_input` - the report cannot classify current movement because
  a required current artifact is absent, unreadable, or contains a decision
  without a usable stable or legacy fallback identity. Such decisions must
  never be silently dropped to infer resolved debt, even beside valid decisions.

Secondary flags may record `matched_by`, `repair`, `warnings`, and optional
static movement when receipts are supplied.

## JSON Shape

The JSON report uses schema version `0.1`:

```json
{
  "schema_version": "0.1",
  "tool": "ripr",
  "kind": "baseline_debt_delta",
  "status": "advisory",
  "root": ".",
  "inputs": {
    "baseline": ".ripr/gate-baseline.json",
    "current_gate_decision": "target/ripr/reports/gate-decision.json",
    "pr_guidance": null,
    "agent_receipt": null
  },
  "baseline": {
    "path": ".ripr/gate-baseline.json",
    "schema_version": "0.1",
    "entries": 47,
    "valid": 46,
    "stale": 1,
    "invalid": 0
  },
  "delta": {
    "still_present": 40,
    "resolved": 7,
    "new_policy_eligible": 2,
    "acknowledged": 1,
    "suppressed": 0,
    "stale_baseline_entry": 1,
    "invalid_baseline_entry": 0,
    "missing_current_input": 0,
    "legacy_fallback_match": 0
  },
  "items": [
    {
      "bucket": "new_policy_eligible",
      "identity": {
        "canonical_gap_id": "pricing::discount::threshold_equality",
        "seam_id": "67fc764ba37d77bd",
        "source_id": "ripr-review-67fc764ba37d77bd",
        "id": "ripr-gate-67fc764ba37d77bd",
        "dedupe_key": null,
        "fallback": "src/pricing.rs:88:weakly_gripped",
        "matched_by": "canonical_gap_id"
      },
      "path": "src/pricing.rs",
      "line": 88,
      "static_class": "weakly_gripped",
      "decision": "blocking",
      "reason": "Current policy-eligible gap is not present in the reviewed baseline.",
      "missing_discriminator": "amount == discount_threshold",
      "suggested_test": {
        "recommended_test": "tests/pricing.rs::applies_discount_above_threshold",
        "assertion_shape": "Assert returned discount behavior directly."
      },
      "repair": {
        "action": "add_focused_test_or_acknowledge",
        "verify_command": "ripr agent verify --root . --before target/ripr/pilot/repo-exposure.json --after target/ripr/pilot/after.repo-exposure.json --json"
      },
      "review": null
    }
  ],
  "warnings": [],
  "limits_note": "Advisory baseline debt movement over static RIPR gate evidence; pass/fail remains owned by ripr gate evaluate."
}
```

## Markdown Shape

The Markdown sibling should fit in generated CI job summaries:

```text
# RIPR Baseline Debt Delta

Status: advisory
Baseline: .ripr/gate-baseline.json

| Bucket | Count |
| --- | ---: |
| Still present | 40 |
| Resolved | 7 |
| New policy-eligible | 2 |
| Acknowledged | 1 |
| Suppressed | 0 |
| Baseline entries not confirmed | 1 |
| Invalid baseline entry | 0 |
| Missing current input | 0 |

Top new policy-eligible gaps:
- src/pricing.rs:88 weakly_gripped
  Missing: amount == discount_threshold
  Action: add a focused boundary test or acknowledge visibly.
```

The Markdown must distinguish:

- baseline debt from suppression;
- resolved baseline entries from new current debt;
- acknowledged current decisions from hidden success;
- missing or invalid inputs from passing policy.

## Run-State Disclosure

A delta built from a limited or failed current run must never present as
complete (#6257). The current side's run-state disclosure propagates
verbatim into the delta at the shared vocabulary positions the RIPR Zero
partial-denominator guard reads:

- `analysis_outcome`, `analysis_scope`, and `run_limitations` are copied
  from the current side when present, and omitted otherwise. Complete runs
  carry none of these positions, so their deltas render byte-identical to
  before the disclosure existed.
- `current_gate_status` carries the current gate decision's `status`
  verbatim. Gate decisions carry no limitation envelope of their own: a
  limited input is refused as `config_error` with empty decisions, so the
  propagated status is the production-live disclosure that the delta's
  counts come from an evaluation that did not complete.

The JSON report echoes every propagated position. The Markdown sibling
renders the run-state lines when an envelope is present, and names the gate
status only on failure (`config_error`); successful evaluations stay
undisclosed. Zero status withholds `achieved` over a delta disclosing a
limited run or a `config_error` current, and rejects a delta whose
disclosure envelope is present but malformed, including corrupt
predicate-consumed members such as a non-boolean `analysis_complete`.
A current side whose `status` is present but not a non-blank string is
rejected as an unreadable current input: a discarded status would hide a
failed evaluation behind empty decisions. A non-blank status outside the
schema-closed set (`pass`, `advisory`, `acknowledged`, `blocked`,
`config_error`) is likewise rejected, since only `config_error` withholds
`achieved` downstream. Disclosure members must name usable (non-blank)
discriminators: blank `run_status`/`category` strings and entries without
one never read as a complete denominator.

## Command Sequence

Campaign 17 introduces these command surfaces in order:

```text
ripr baseline create \
  --from target/ripr/reports/gate-decision.json \
  --out .ripr/gate-baseline.json

ripr baseline diff \
  --baseline .ripr/gate-baseline.json \
  --current target/ripr/reports/gate-decision.json \
  --out target/ripr/reports/baseline-debt-delta.json \
  --out-md target/ripr/reports/baseline-debt-delta.md

ripr baseline update \
  --baseline .ripr/gate-baseline.json \
  --current target/ripr/reports/gate-decision.json \
  --remove-resolved \
  --out .ripr/gate-baseline.json
```

`baseline update --remove-resolved` is shrink-only. It removes reviewed baseline
identities that are absent from current gate-decision evidence, preserves
malformed or ambiguous entries for manual review, and never adopts new current
debt. Adopting new debt must require a later explicit flag and reviewed reason
if it is implemented. Current decisions without a usable identity make update
refuse before producing a modified baseline, including migration-only updates.
A current decision whose top-level `status` is `config_error` makes update
refuse the same way (#17842): that gate run evaluated no candidate, so its
empty `decisions` list cannot show which reviewed entries are resolved.
Generated CI must not rewrite baselines, run
`ripr baseline update`, pass `--remove-resolved`, or synthesize an
`--adopt-new` path.

### Whole-repository baseline from a check artifact

`ripr baseline create --from-check check.json --out <path>` builds the first
baseline of an entire tree from a `ripr check --format json` (or `json-terse`)
artifact instead of a gate decision. The producer is
`ripr check --candidate-tree HEAD --format json`,
which compares the candidate tree with the empty tree. When the findings
exceed the default JSON findings byte budget the producer writes a bounded
document, which this route refuses, so a large repository runs it with
`RIPR_CHECK_FINDINGS_BYTES=0`. Exactly one of `--from-check` and `--from` is
given, and the operator workflow lives in `docs/BASELINE_LEDGER_WORKFLOW.md`.

The route projects each finding onto the gate-decision shape and goes through
the same entry builder as `--from`, so identity, review metadata and skip
counting have one owner. It is fail-closed. It refuses, naming the producer
command in the error:

- input that is not a `ripr check` artifact or has no `schema_version`;
- an artifact without `analysis_outcome`, or whose outcome is not
  `complete_with_findings` or `complete_no_findings` with
  `analysis_complete = true`;
- an artifact that discloses a findings-budget-bounded document (a prefix of
  the findings) or a partial-scope run;
- an artifact whose base tree is not the empty tree (a diff-scoped
  run would baseline only the slice it saw);
- an artifact without a `findings` array.

It baselines only `weakly_exposed`, `reachable_unrevealed` and
`no_static_path`. Every other class is counted under `skipped.other` and never
written. An entry carries the finding's `canonical_gap_id`, the identity
`baseline diff` joins on; a finding without one is refused rather than
baselined by path and line. A `json-terse` artifact omits the finding-level
`canonical_gap_id` and `missing_discriminators` aliases when they equal their
owners, so each is read from its alias first and its owner
(`canonical_gap.id`, `activation.missing_discriminators`) second, and a terse
artifact yields the same baseline as the full one. An artifact with no
findings writes an empty baseline. A check artifact written by a Windows
PowerShell redirect (UTF-16LE or UTF-8 with a byte-order mark) gives the same
baseline as plain UTF-8; UTF-16 that cannot be decoded exactly is refused with
the encoding named. The result is an ordinary unreviewed `gate_baseline` that
warns it came from a check artifact, not a gate decision.

#### The current side for these entries

`baseline diff --current` and `baseline update --current` also accept that check
artifact, under the same refusals (issue #21852). They also refuse a check that
`--path` or `--exclude` narrowed; files left out by `ripr.toml` or
`.gitattributes` do not refuse it. An entry whose `source` is
`whole_repo_check` is judged only by such an artifact, and such an artifact
judges only those entries. The reason is identity: a gate decision is built from
seams, several ids the check prints have no seam of that name, and a seam can be
`already_observed` where the check still reports the gap. On unchanged trees, 5
of 25 entries (heck 0.5.0) and 12 of 47 (percent-encoding 2.3.2) were missing or
already observed in a complete gap-ledger decision.

An entry whose gap id has an open finding joins it by `canonical_gap_id` alone;
no lower rule joins. Otherwise, first match wins:

| The check | Entry |
| --- | --- |
| Reports the id as `exposed`, and the same condition (language, behavior kind, probe kind and discriminator; for TypeScript, the probe family and the changed line) as an open gap with no baseline entry | not evaluated, naming that gap |
| Reports the id only as `exposed`, once or more per entry | `resolved`, whatever builds are recorded |
| Reports the id with a class it could not decide | not evaluated |
| Reports nothing in the entry's file, which is not shown to be gone | not evaluated |
| Reports an open gap with no baseline entry (for gaps printed without an id: more of them than `summary.skipped.fallback_only`), or, in the entry's file, any unclassified finding or gap without an id | not evaluated, naming that finding |
| Reports nothing in the entry's file, and the file is gone | `resolved` |
| Does not print the id, and both sides record the same build | `resolved` |
| Does not print the id, and the builds differ or one is unrecorded | not evaluated, naming both builds |

The first row covers a gap that was renamed or moved while tested code took over
its old name.

Limits:

- An unclassified finding in another file does not hold an entry back, because
  most repositories have some. A gap that moves to another file and at the same
  time takes a form ripr cannot classify therefore reads as `resolved`.
- Gaps without an id are compared by number, so one that was fixed since the
  baseline was made can hide one that lost its id.
- If tested code takes over the old name, the entry is removed when the renamed
  gap's condition was edited too, when a one-line TypeScript function was renamed
  (its changed line contains the name), when it now has a form ripr cannot classify, or
  when it moved into a file that `ripr.toml` or `.gitattributes` leaves out. A
  renamed gap ripr still reports is counted as new.
- `baseline create` accepts a check narrowed by `--exclude`, but this comparison
  does not, and the full check lists the excluded gaps as new, which can hold
  entries back. The file patterns in `ripr.toml` apply to both.

The fifth row is there because a rename, a move or a reformat gives an open gap
a new id. A gap id that has more open findings than entries counts as a gap with
no entry. A file is gone when it is not under the root and every file the check
reports on is.

"Not evaluated" is `stale_baseline_entry` with `evaluation: not_evaluated`, and
`--remove-resolved` keeps the entry. When every kept entry's id was printed by
the current check, `update` sets the ledger's `subject.analyzer_version` to the
build of that check.

## Required Evidence

The report must include:

- explicit baseline and current gate-decision input paths;
- baseline entry counts for parsed, valid, stale, and invalid records;
- current decision counts for every delta bucket;
- one primary bucket for every parsed baseline or current decision record;
- identity fields used for comparison: `canonical_gap_id`, `seam_id`,
  `source_id`, `id`, `dedupe_key`, and deterministic fallback;
- `matched_by` for every joined baseline/current pair;
- repair-oriented warnings for fallback matches, ambiguous matches, invalid
  baseline records, missing required inputs, and unsupported schema versions;
- focused repair context when supplied by existing gate, PR guidance, agent, or
  outcome artifacts;
- optional baseline review metadata on baseline-derived items, preserving
  `reviewed`, `owner`, `reason`, `created_at`, `review_after`, and `source`
  while keeping older partial metadata compatible;
- an advisory limits note that names the gate evaluator as the pass/fail owner.

## Acceptance Examples

Given a baseline with one advisory weakly gripped seam and current evidence with
the same `seam_id`, the report counts one `still_present` item and records
`matched_by = "seam_id"`.

Given a baseline with one advisory weakly gripped seam and current evidence that
moved lines but carries the same `canonical_gap_id`, the report counts one
`still_present` item and records `matched_by = "canonical_gap_id"`.

Given a baseline with one reviewed seam that is absent from current evidence,
the report counts one `resolved` item and does not add a new baseline record.

Given current evidence with one policy-eligible gate decision that is absent
from the baseline, the report counts one `new_policy_eligible` item and carries
the missing discriminator and repair command when available.

Given a current decision acknowledged by `ripr-waive`, the report counts it in
`acknowledged` and keeps it visible rather than treating it as silent success.

Given a malformed baseline entry with no stable identity field, the report
counts it in `invalid_baseline_entry` and emits repair guidance.

Given a missing current gate-decision input, the report produces
`missing_current_input` instead of treating the baseline as resolved.

## Test Mapping

- `crates/ripr/tests/cli_smoke/root_anchored_ledger_outputs.rs::baseline_commands_anchor_outputs_to_the_resolved_root` pins root-anchored baseline paths from a foreign directory and a subdirectory (#18180).
- `crates/ripr/tests/cli_smoke/root_anchored_ledger_outputs.rs::a_relative_input_found_only_under_the_root_is_named` pins the note for a relative input that exists only under the resolved root (#18989).

The implementation adds tests for:

- CLI parsing for `ripr baseline diff`;
- CLI parsing for `ripr baseline update --remove-resolved`;
- baseline JSON parsing and invalid-entry reporting;
- identity matching by `canonical_gap_id`, `seam_id`, `source_id`, `id`,
  `dedupe_key`, and fallback;
- ambiguous fallback matches becoming stale or invalid rather than arbitrary;
- JSON and Markdown report shape;
- shrink-only baseline update preserving malformed or ambiguous entries and
  ignoring new current debt;
- `baseline update` refusing a `config_error` current decision and leaving a
  non-empty baseline unchanged, while a completed empty decision still removes
  resolved entries;
- baseline create, diff, and shrink-only update preserving additive review
  metadata without rejecting older Campaign 17 baseline files;
- generated CI assertions proving baseline projection is diff-only and never
  auto-refreshes or auto-adopts baseline entries;
- malformed or non-object legacy review metadata being treated as absent rather
  than rejecting the baseline entry;
- fixture cases for still-present, resolved, new policy-eligible,
  acknowledged, suppressed, stale, invalid, and missing-current-input buckets;
- current-side run-state disclosure (`analysis_outcome`, `analysis_scope`,
  `run_limitations`) forwarded verbatim into JSON and Markdown, omitted for
  complete runs;
- current gate status propagation, with zero-status withhold over
  `config_error` deltas, and rejection of present-but-malformed or
  out-of-schema `status` at parse;
- zero-status rejection of present-but-malformed disclosure envelopes,
  including corrupt predicate-consumed members and blank or missing
  discriminators.
- `baseline create --from` refusing a `config_error` gate decision while a
  completed decision with no candidates still writes an empty baseline;
- a whole-repository check as `--current`: `exposed` resolves whatever build is
  recorded, open and unclassified gaps stay, a missing id resolves only within
  one build and only while no unlisted finding may be the same gap, a file
  without findings only when it is deleted, each kind of
  entry is judged only by its own producer, and a scoped, incomplete or bounded
  check is refused, with delta and update agreeing on every row;
- `baseline create --from-check`: gap-class-only entries with canonical
  identity, terse and full artifacts giving the same baseline, the entry
  joining on the identity a gate decision carries, refusal of scoped,
  incomplete, foreign, bounded and partial-scope artifacts, an empty baseline
  from a run without findings, flag parsing and source exclusivity, a real
  whole-tree producer artifact through the binary, and PowerShell-encoded
  artifacts.

## Implementation Mapping

The expected implementation surface is:

- `crates/ripr/src/cli/command.rs`, `commands.rs`, `execute.rs`, and `help.rs`
  for the `ripr baseline` command group;
- `crates/ripr/src/output/baseline_delta.rs` for JSON/Markdown rendering;
- `crates/ripr/src/output/baseline_update.rs` for shrink-only baseline
  refreshes;
- `crates/ripr/src/output/baseline.rs` for `baseline create`, including the
  `--from-check` projection of a whole-repository check artifact;
- `docs/OUTPUT_SCHEMA.md` for the public contract;
- fixtures under `fixtures/boundary_gap/expected/baseline-debt-delta/`;
- generated CI wiring after the command and fixture contract are pinned, with
  `ripr baseline diff` running only when `RIPR_GATE_BASELINE` is set and
  `gate-decision.json` exists.

## Metrics

The report should feed these adoption metrics:

- `baseline_debt_delta_entries`;
- `baseline_debt_delta_still_present`;
- `baseline_debt_delta_resolved`;
- `baseline_debt_delta_new_policy_eligible`;
- `baseline_debt_delta_acknowledged`;
- `baseline_debt_delta_suppressed`;
- `baseline_debt_delta_stale_entries`;
- `baseline_debt_delta_invalid_entries`;
- `baseline_debt_delta_missing_current_input`.

## Non-Goals

- No automatic adoption of new current debt.
- No analyzer behavior changes.
- No gate policy semantics changes.
- No generated workflow behavior changes.
- No LSP or editor changes.
- No default CI blocking.
- No automatic baseline rewrites.
- No generated tests or source edits.
- No mutation execution.
- No opaque quality score.
- No runtime adequacy claim from static evidence.

## Validation

The implementation should be pinned by:

- output contract tests for JSON and Markdown shape;
- baseline identity matching tests for `canonical_gap_id`, `seam_id`,
  `source_id`, `id`, `dedupe_key`, and fallback;
- fixture cases for still-present, resolved, new policy-eligible,
  acknowledged, suppressed, stale, invalid, and missing-current-input buckets;
- `cargo xtask check-output-contracts`;
- `cargo xtask check-static-language`;
- `cargo xtask check-traceability`;
- `cargo xtask check-capabilities`;
- `cargo xtask check-pr`.
