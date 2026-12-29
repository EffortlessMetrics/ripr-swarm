# RIPR-SPEC-0310: A producer-identified check-findings artifact verifies movement by gap id

Status: proposed

Owner: product / analysis

Created: 2026-10-22

Linked proposal:

- None yet

Linked ADRs:

- [ADR 0020](../adr/0020-repair-artifacts-carry-producer-identity.md)

Linked plan:

- None yet

Linked issues:

- #9103
- #11136
- #13622
- #13753

Linked PRs:

- None yet

Support-tier impact:

- No tier change. TypeScript and Python stay `preview_advisory_only`; this adds
  a verifiable snapshot kind, not a new finding class or authority.
- Claim boundaries remain governed by
  [support tiers](../status/SUPPORT_TIERS.md).

Policy impact:

- Register this spec in `.ripr/traceability.toml`.
- Additive output format `check-findings-json`; the check JSON schema version
  is unchanged.

## Problem

`agent verify` and `agent receipt` accepted only `repo-exposure-json`, a Rust
whole-repo inventory. A TypeScript repair has a canonical gap id and a
diff-scoped finding but no snapshot a verifier could trust, so its movement
could not be verified without trusting hand-authored JSON.

## Behavior

1. `ripr check --format check-findings-json` renders the complete (never
   findings-bounded) `check --format json` document with a first top-level
   `artifact` envelope: `kind: "check_findings"`,
   `analysis.format: "check-findings-json"`, the matching `analysis.command`,
   and a `content_sha256` commitment over the exact bytes.
2. `agent verify` and `agent receipt` select the validator from the declared
   `artifact.kind`. Both kinds run one shared identity, commitment and
   Git-provenance validator.
3. The findings kind additionally requires `analysis_outcome.analysis_complete`
   to be `true`, rejects `document_complete: false`, requires a non-empty
   classification, file and line for each gap-identified finding, rejects a
   repeated gap id, and rejects a document carrying `analysis_scope` (a
   partitioned diff) or any non-empty `run_limitations`.
4. The analysis format is part of the input identity, so a findings artifact
   and a repo-exposure artifact are incomparable.
5. `agent verify --gap-id <id>` over two findings artifacts requires positive
   closure evidence: the gap is present and not `exposed` before, and present
   and `exposed` after. A gap absent before, already `exposed` before, absent
   after, or not `exposed` after is a named refusal (exit `3`, empty stdout).
   On success the verify document carries an additive `bound_gap` member.
   Over a `repo-exposure-json` snapshot `--gap-id` is an operational error.
6. The findings completeness predicate (`check_findings_outcome_is_complete`)
   has one owner. The verify and after phases and `ripr check`'s gap-bound
   start admission all consult it, so a start is never printed for a run whose
   before artifact the after phase will refuse (#11136). When it withholds the
   start, `ripr check` says the analysis is incomplete and names the first
   limitation and its recovery. When the after phase refuses an incomplete
   artifact, the message names that limitation and the next step instead of
   "regenerate it", which reproduces the same artifact. The validator is not
   loosened.
   The manual TypeScript-family route printed when no start exists names
   the rules this validator enforces on it (#18825): both saved files inside
   the root, the gap id as the saved file's `canonical_gap_id`, and that an
   incomplete analysis (item 3) ends the route at the hand-written test and
   the project's own test run.
7. Stale raised type (#13622): a Python gap that reads `exposed` after the
   edit is still not closed when its finding evidence carries a
   `stale_raised_type_pin:` fact. The Python analyzer records that fact, as
   advisory evidence only, when the changed line replaces `raise Old(...)`
   with `raise New(...)` (either raise may also be bare, `raise Old` or `raise New`), every strong
   related exact-error assertion expects `Old` exactly (`pytest.raises(Old, ...)`,
   `pytest.raises(expected_exception=Old, ...)`, or a non-empty tuple whose every
   member is the identically spelled `Old`), no related test names `New`,
   and `New` is statically known to be outside the hierarchy rooted at
   `Old` (resolved through top-level module classes and the builtin
   exception table). For a single-line replacement, a single expected
   class can also be a direct import alias or a one-level module attribute
   (`from shop.core import Old as Legacy` or `import shop.core as errors`
   followed by `errors.Old`). The owner and pytest imports must be verified.
   The test imports the owner by its own name and the alias resolves once to
   the same module or to the untouched builtin in `builtins`. With an alias,
   a direct assertion on a local class must import it from the owner's module too.
   A competing
   binding, write or unknown class identity withholds this reading. A second
   spelling of the same old class therefore preserves a direct stale pin
   (#13753). Such an assertion is expected to fail wherever the test reaches
   the new raise. The repair command exits with code `3`, keeps the attempt
   in `awaiting_edit`, names the assertion and both classes, and tells the
   user to assert `New` and rerun. The exposure class stays unchanged because
   a pre-existing old-type assertion detects the edit (RIPR-SPEC-0238
   example 14). Raise arguments treated as not raising first (constants, plain
   names, and f-strings over those; a named value whose `__format__` raises is a documented limit, where the pin can be wrong) are read, so an f-string message still
   names its type. Any shape the analyzer cannot read exactly (a raise that is
   not one `raise Name(...)` or bare `raise Name` line, a dotted raise (`raise mod.Exc(...)`, whose hierarchy cannot be resolved and could alias an ancestor of the other class), a raise with a `from` cause or keyword
   arguments, a new class derived from `OSError` (whose constructor picks the errno's subclass; its aliases `IOError` and `EnvironmentError` are not resolved) or from a builtin whose constructor validates its arguments (the Unicode errors, `SyntaxError`, exception groups), a new class name that the production module mentions other than in `raise`, `except` or its one class header (a local `TypeError = ValueError`, a parameter, an import), an argument with a call, operator or subscript, a decorated class, a class with several bases, its own `__new__` or `__init__` (or one inherited from a module class), or any class-body statement other than `pass`, a docstring or an undecorated method, a test module
   that rebinds the expected name, an unresolved attribute expectation, a tuple with any member other than `Old`, an expected class other than `Old`, such as a broad `Exception` or `BaseException` that still passes against `New`, an unresolved alias or
   imported class, an unresolvable base) records no fact and keeps today's
   closure.

## Required Evidence

- Positive: a TypeScript before/after pair produced by the binary verifies and
  names the gap.
- Binary negatives: a hand-edited artifact fails the commitment; an
  unenveloped `--format json` document is not accepted; a reversed pair is
  incomparable.
- Unit negatives (on the findings rules after the shared envelope check): an
  incomplete analysis, a bounded document, a partial scope, run limitations,
  a duplicate gap id and a malformed finding are each refused. A
  repo-exposure/findings kind mix is refused by the shared input identity
  (the analysis format is part of it).

## Known Limits

- Input identity pins mode and base, not the diff. A gap that disappears
  because the diff shrank (production lines reverted, or a base that moved)
  reads as absent in the after artifact. This slice only makes the snapshots
  trustworthy. Plain `agent verify` and `agent receipt` still compare
  whatever moved; only `agent verify --gap-id` (behavior 5) requires the named
  gap to be present in the after artifact as `exposed`. The gap-bound
  `agent repair` start, after phase and receipt landed (C2a/C2b/C2c,
  RIPR-SPEC-0311).
- The outcome parser keys findings by a wider set of gap-id spellings than
  `CheckFindingsFinding::gap_id`; the producer is the only source of these
  artifacts, so the two agree on its output.

## Non-Goals

- Gap-bound repair start, after phase and receipt (C2a/C2b/C2c) and the
  TypeScript journey-row flips (D) all landed under #9103; this spec owns only
  the findings artifact and gap-id verify. Verification-run execution for gap
  attempts remains outside it.
- Signing, runtime mutation proof, or Python enablement.
- Plain `agent receipt` over a pair still binds the pair; the gap-bound receipt
  (RIPR-SPEC-0311 item 8) is issued only over a verify document that closed the
  gap.

## Acceptance Examples

1. On the installed TypeScript head fixture, `ripr check --base <sha> --format
   check-findings-json` before and after pinning the threshold, then `ripr agent
   verify --json --before ... --after ...`, succeeds and names the
   `gap:typescript:` id.
2. Editing one classification in the after artifact fails with `content
   commitment mismatch`.
3. The same pair with `--gap-id` set to the printed gap succeeds and reports
   `bound_gap.closed`; an unknown gap id is refused with exit `3` and empty
   stdout.
4. `raise ValueError("negative quantity")` changes to
   `raise TypeError("negative quantity")`, and the repair's new test asserts
   `pytest.raises(ValueError, match="negative quantity")`. `ripr continue`
   refuses with exit `3`, says the test pins the old raised type `ValueError`
   and is expected to fail against the new `TypeError` raise, and names
   `pytest.raises(TypeError, ...)` as the next step. The
   corrected `pytest.raises(TypeError, ...)` test then closes the gap, as does
   `excinfo.type is TypeError`. An old-type assertion when the new class
   subclasses the old one, or a tuple that also names the new class or a
   broader class, is no stale pin, but it passes against the old and the new
   raise alike, so it does not close the gap either (#15356).

## Test Mapping

- `crates/ripr/tests/installed_python_typescript_journeys.rs`:
  `typescript_check_findings_artifacts_verify_by_gap_id_and_reject_forgery`.
- `crates/ripr/tests/agent_command_journey.rs`:
  `gap_bound_verify_refuses_valid_repo_exposure_snapshots` (#9712: a valid
  repo-exposure pair passes unbound verification; `--gap-id` then refuses it
  with the before-side snapshot-kind diagnostic at exit 2).
- `crates/ripr/src/agent/artifact/tests.rs` tests: `check_findings_gaps_*`,
  `gap_closure_*`, `verify_snapshot_dispatch_routes_only_the_declared_findings_kind`,
  `gap_binding_over_a_non_findings_snapshot_is_operational_not_a_typed_refusal`
  (before-side kind label), and
  `gap_binding_over_a_non_findings_after_snapshot_names_the_after_artifact`
  (after-side kind label; covered at unit level because pair comparability —
  the canonical input identity includes the analysis format — refuses a
  mixed-kind pair before the gap-kind gate can name the after artifact).
  `check_findings_incomplete_refusal_names_the_limitation_not_regenerate`,
  `check_findings_outcome_completeness_is_one_predicate`.
- `crates/ripr/tests/installed_python_typescript_journeys.rs`:
  `typescript_incomplete_analysis_withholds_the_gap_bound_start` (positive
  control: a complete analysis still prints its start).
- `crates/ripr/tests/python_stale_raised_type_closure.rs` (#13622, behavior 7):
  `stale_old_type_test_is_not_reported_closed_and_names_both_types`,
  `new_type_forms_close_the_gap`,
  `old_type_assertion_of_a_subclass_raise_is_not_stale_and_does_not_close`,
  `aliased_old_class_beside_a_direct_pin_still_refuses_closure`,
  `stale_alias_evidence_requires_the_same_unmodified_class_across_files`.
- `crates/ripr/src/agent/artifact/tests.rs` tests:
  `stale_raised_type_pin_refuses_python_closure_and_names_both_types`;
  `crates/ripr/src/analysis/stale_raised_type_pin/tests.rs`:
  `evidence_line_round_trips_and_rejects_other_shapes`;
  `crates/ripr/src/analysis/language/python/exception_variant_tests.rs`:
  `stale_builtin_raised_type_is_advisory_evidence_and_keeps_the_class`,
  `new_type_or_subclass_assertions_record_no_stale_pin`,
  `user_class_subclass_records_no_stale_pin`,
  `stale_aliased_expectation_requires_one_unmodified_import_of_the_old_class`.

## Implementation Mapping

- `crates/ripr/src/output/check_findings.rs`: producer.
- `crates/ripr/src/agent/artifact.rs`: `validate_check_findings_artifact`,
  `validate_verify_snapshot`, `evaluate_gap_closure`, `verify_gap_closure`,
  `check_findings_outcome_is_complete`.
- `crates/ripr/src/app/task_first.rs`: `gap_bound_route` (start admission).
- `crates/ripr/src/cli/commands/agent.rs`: `render_agent_verify` (`--gap-id`).
- `crates/ripr/src/analysis/stale_raised_type_pin.rs`: the evidence fact;
  `crates/ripr/src/analysis/language/python/exception_variant.rs`:
  `stale_raised_type_pins` (producer); `evaluate_gap_closure` (consumer).

## Metrics

- `unit_test_pass_rate`: the tests above are required Rust tests.
