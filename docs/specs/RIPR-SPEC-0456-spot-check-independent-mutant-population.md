# RIPR-SPEC-0456: mutation spot check scores the independent mutant population

Status: proposed

Owner: product / xtask

Created: 2026-11-29

Linked proposal:

- None yet

Linked ADRs:

- None yet

Linked plan:

- None yet

Linked issues:

- #6894 (spot-check completeness compares calibrate's `mutants_total` with its own lists)
- #21669 (a missed mutant can carry an exposed finding under a strict ambiguous join)

Linked PRs:

- #16604

Support-tier impact:

- No tier change. This is harness evidence hygiene: it decides whether a
  mutation spot-check run may be scored, not a new oracle kind, strength,
  class, relation reason or limitation kind.
- Claim boundaries remain governed by
  [support tiers](../status/SUPPORT_TIERS.md).

Policy impact:

- Register this spec in `.ripr/traceability.d/RIPR-SPEC-0456.toml`.
- The receipt stays `ripr-mutation-spot-check-v2`. New diff reports add a
  separate `best_class` diagnostic and a nullable class on each diff audit
  row. Invalid input is refused before a receipt is written.

## Problem

`ripr calibrate cargo-mutants` derives `metrics.mutants_total` from the same
runtime-record lists the spot check classifies. Checking that total against
the classified rows therefore cannot catch a duplicate merged by the importer
or a runtime record omitted while the total was edited to match. The harness
has independent evidence in cargo-mutants `mutants.json`, the same file whose
entries it already hashes and checks against the checkout. Without comparing
against that population, a run can score a smaller or substituted denominator
than cargo-mutants produced.

## Behavior

### Rule 1: admission requires exact population coverage

Before any diff-mode or span-join scoring, the classified calibration records
must cover the independent `mutants.json` population exactly. Coverage is a
multiset comparison of cargo-mutants mutant names: count equality alone is
not sufficient because a same-count substitution is not the same population.

### Rule 2: duplicates, omissions and substitutions fail closed

A calibration with fewer or more classified records than `mutants.json`
entries is refused as a shrunken or mismatched population. A duplicate
cargo-mutants name merged into one calibration record is therefore refused.
When counts agree but names differ, the refusal names the missing and
unexpected mutants and rejects the partial or substituted join. The operator
is told to re-run cargo-mutants and `ripr calibrate cargo-mutants` on the same
`mutants.out` directory.

### Rule 3: validation precedes expensive scoring

The population gate runs after calibration parsing and before optional
`--rust-diff-mode` mutant replay and report construction. Invalid input must
not incur the diff-mode checks for a receipt that cannot be written.

### Rule 4: strict and best-class views share one population

Rust diff mode and the shared Stryker, mutmut and cosmic-ray diff join keep
the strict verdict, owner, exclusions and agreement scores. Separately count
each caught or missed mutant with a complete analysis once under the first
recognized class found on its mutated lines in the same file. The diagnostic
order is `exposed`, `weakly_exposed`, `infection_unknown`,
`propagation_unknown`, `static_unknown`, `reachable_unrevealed`,
`no_static_path`. Multiple owners or repeated finding rows cannot increase
the count. A Python transitive reach limitation still precludes a
`no_static_path` reading. Missing, incomplete and unrecognized readings
remain outside the class table. Both views account for every located
record through their counts and exclusions.

The missed share among mutants carrying any `exposed` finding divides the
missed count in that row by its caught plus missed counts. A zero denominator
gives no rate. Separately count records with the normalized mutation-tool
outcome `missed` in that section, including those with no class. A mutmut
edit with an `unlocatable_*` outcome remains excluded. Class selection
changes no strict score, claim family, Rust span join or recall denominator.

## Required Evidence

- An exact one-record population is admitted through the same production
  admission helper used by `spot_check_repo`.
- `spot_check_repo` itself refuses an incomplete population before report
  construction.
- An omitted runtime record is refused with both counts.
- A duplicate merged by calibration is refused with both counts.
- A same-count substituted population is refused and names the missing and
  unexpected mutant.
- The four diff routes exercise report construction using producer inputs.
  A mixed missed mutant stays ambiguous in strict scoring and contributes
  once to both the numerator and denominator of the exposed row.

## Non-Goals

- Changing calibration import or duplicate-merge semantics; ambiguity remains
  fail-closed at this consumer.
- Changing cargo-mutants execution, mutation semantics, corpus population,
  strict dispositions, verdict families or score thresholds, apart from
  the `feature_disabled` outcome below.
- Treating unsupported or unscoreable mutants as absent: they remain classified
  records when the calibration carries them.

## Acceptance Examples

1. `mutants.json` carries one mutant and calibration classifies that same
   mutant: one record is admitted.
2. `mutants.json` carries two mutants and calibration classifies one:
   refusal names one classified record and two mutant entries.
3. `mutants.json` carries the same mutant name twice and calibration
   classifies it once after merging: refusal names one classified record and
   two mutant entries.
4. `mutants.json` and calibration each carry two records but one name differs:
   refusal names the missing expected mutant and the unexpected classified
   mutant.

## Mutants the run did not compile (#20627)

cargo-mutants reports a mutant under a disabled cargo feature as missed,
because the change is never built. The harness reads the features from the
`cargo` command cargo-mutants recorded and from the package manifest, and the
`cfg` predicates on the mutated code, on its file and on the `mod` items that
load the file. When one of them is false, the mutant's outcome becomes
`feature_disabled`: it stays a classified record, a pairing that would have
been scored becomes `unscoreable_outcome`, and diff mode and the pilot section
read the same outcome. Each repository entry reports `feature_disabled_mutants`
with a count and the predicates.

The recorded outcome stands when the feature set cannot be read (no recorded
command, `--workspace` or several packages, or a path or workspace
dev-dependency that may turn a feature on), when `--all-features` was used, and
for any `cfg` that features do not decide.

## Test Mapping

- `xtask/src/reports/mutation_spot_check/tests/best_class_report.rs` exercises
  rule 4, including duplicate findings, distinct mutants on one line,
  missing diffs, unknowns, incomplete analysis and empty denominators.
- `xtask/src/reports/mutation_spot_check/feature_gate/tests.rs`: gated items,
  gated files and nested modules, the feature flags of the recorded command,
  and the cases that keep the recorded outcome.

- `xtask/src/reports/mutation_spot_check.rs::tests::spot_check_repo_rejects_an_incomplete_mutants_json_population`:
  the production caller refuses example 2 and admits example 1.
- `xtask/src/reports/mutation_spot_check.rs::tests::production_record_admission_rejects_an_incomplete_mutants_json_population`:
  examples 1, 2 and 3 through the production admission helper.
- `xtask/src/reports/mutation_spot_check.rs::tests::mutant_population_completeness_compares_the_independent_mutants_json`:
  examples 1 through 4 at the comparator boundary.

## Implementation Mapping

- `xtask/src/reports/mutation_spot_check/synthetic_diff.rs` retains the
  selected class on ambiguous joins. `best_class.rs` owns the diagnostic
  order, counts and Markdown.
- `xtask/src/reports/mutation_spot_check/feature_gate.rs`: the
  `feature_disabled` outcome.
- `xtask/src/reports/mutation_spot_check.rs`:
  `classify_complete_records`, `require_mutant_population_complete`,
  `mutant_names`, and the `spot_check_repo` admission call before optional
  diff-mode scoring.

## Metrics

- `unit_test_pass_rate`: the population-completeness tests above are required
  Rust tests; a failure blocks merge.
