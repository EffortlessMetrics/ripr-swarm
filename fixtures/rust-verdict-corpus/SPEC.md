# Fixture Corpus: rust-verdict-corpus

Spec: RIPR-SPEC-0219

## Given

Pinned excerpts of real Rust crates (serde, regex-syntax, semver, hex,
itoa, bytesize, rusqlite, strsim, atuin; semver and bytesize at two pins) under
`subjects/`, byte-identical to their upstream commits
with license files (Rust sources stored as `.rs.txt`), small authored
crates written to fill cells the real crates leave empty (`authored-pricing`,
`authored-ledger` and `authored-config` for verdict and probe-family cells;
`authored-accounts`, `authored-checkout`, `authored-tokens`, `authored-shop`,
`authored-roles`, `authored-old-errors`, `authored-old-tool`,
`authored-old-shell`, `authored-old-deps` and `authored-namesakes`
(same-named module-level functions) for test shapes other RIPR specs
define, each case naming its specs in its reasoning; one
`authored-specNNNN-<k>` crate per acceptance
example of RIPR-SPEC-0225 to 0229 and of the reach, macro and miss-evidence
specs 0114, 0115, 0117, 0118, 0119, 0120, 0125 and 0224 (examples that
describe the same fixture share one crate, and an example with two tests on
different inputs splits into `<k>a` and `<k>b`), isolated so no other
example's test relates
to its owner; eleven `authored-grid-*` crates crossing cargo-mutants operator
classes with five test styles: exact pin, table-driven loop, property-style
invariant, helper-wrapped assert and no assertion; `authored-trap-kit` and
`authored-trap-reach` for false-credit traps, tests that look like they check
the change but cannot notice it, paired where useful with a negative control
that does; `authored-tier-flow-13037` for a tier literal reaching a returned local,
paired with wrong-input, transformed, masked, discarded, opaque-input, and
unrelated-test controls; `authored-spot` for shapes
behind `ripr pilot` picks that real cargo-mutants runs refuted, each case
naming the refuted picks in its reasoning; `authored-mined-wire` and
`authored-mined-codec` for test shapes mined from real crates, each case naming
the real-crate shape it mirrors, or its twin, without copying code;
`authored-spec-results` for the Result-returning owners of RIPR-SPEC-0106
(`unwrap_err` variant binding) and RIPR-SPEC-0175 (guarded Result matches,
boxed `Box<dyn Error>` owners, routed matches and Ok-payload observation);
`authored-mined-features` for feature-gated modules and tests, inline
snapshots compared through a local snapbox-style helper, and static byte tables
(truth for a feature-gated case is the feature set its own `test_command`
runs, for example `cargo test --features v4`; the default-features twin
labels the same shape as missed);
`authored-spec-confirm` for spec cells that had no runtime-truth case:
oracle confirmation (RIPR-SPEC-0094), non-escaping sinks (0096), owner-result
field bindings and same-name owner resolution (0005) and owner-return
identity traps (0197); `authored-spec-harness` for harness and package-reach
cells: libtest-mimic trials (RIPR-SPEC-0173), `cargo_bin` subprocess output
(0166) and xtask edits (0153); four `authored-grid-*` crates for
control-flow, changed-binding, Result-match and bitwise or input-length
cells; `authored-lib-*` for how tests written with common test libraries
read as oracles, each declaring the library as a crates.io dependency with
the labeled version in its `version_label`, never vendored), and
one-line edits under `cases/`. Each case is labeled
with what the crate's own test suite discriminates, established by running
the listed mutants of the edited expression against the full pinned
checkout (for an authored crate, the whole stored crate).

`authored-digit-pair-index` models a helper called in a loop. Two paths
return the same error variant. One test checks only that the input was
rejected. The other checks the exact position on the second path. The
[runtime transcript](evidence/9619-rust-hex-runtime.txt) records this
independent example and the original `rust-hex` library observations
(#9619). Only the authored pair contributes new rows.

## Layout

`corpus.json` holds only the corpus header. Each subject is
`subjects/<subject_id>.json` beside its retained files, and each case is
`cases/<case_id>.json` beside its `cases/<case_id>.diff`. A file must be
named after the id it holds. The expected state is one
`expected/rows/<case_id>.json` per case and nothing else. Each row carries
its own contradiction counts, so the aggregate rates are derived from the
rows when they are read; no summary file is committed. Adding a case
therefore adds files and changes no line another case PR changes.

`authored-grid-constants` fills the constant row of the operator grid (exact,
table, property, helper and no-assertion styles; the property case is the
partially discriminated cell).

The `[grid]` table of `spec-coverage.toml` gates the operator grid (seven
operator classes by credited, gap and partial truth) and the false-credit trap
table; `check` prints and reports both (`verdict_corpus_grid.rs`).

## When

`cargo xtask verdict-corpus check` applies each edit to a run-owned copy of
its subject, runs `ripr check --json` on every case in parallel, and
projects the anchored findings to one verdict. `--cases a,b` runs only the
named cases and compares only their rows. The required Rust gate runs
`cargo xtask verdict-corpus check-all`, which checks every
`fixtures/<language>-verdict-corpus`, at Draft -> Ready and on main pushes.

## Then

Each case scores as ideal, abstained, false actionable, false exposed, or
false silent against its label; contradictions inside ripr's own output are
counted; authored rates are reported apart from upstream rates; and every
row must equal its expected row file and `expected/` holds nothing else
(a leftover `expected/summary.json` is reported as stale).

A case may cite the numbered spec acceptance examples it labels in
`spec_examples` (`RIPR-SPEC-NNNN#K`). `spec-coverage.toml` scopes every spec
with numbered acceptance examples in or out, waives in-scope examples no
case can label (each with a reason), lists in-scope specs with prose
examples as unmeasured; `spec-examples.lock` lists the covered examples it protects. The report's
`spec_example_coverage` section gives covered over in-scope minus waived
examples and the uncovered example numbers per spec; `validate` and `check`
fail when a locked example loses its case; in CI the xtask test
`committed_ledger_is_valid_and_locks_every_covered_example` enforces it.

A case may also carry `axes`, tags for the coverage axes declared as `[[axis]]`
in `spec-coverage.toml` (`test_library_idiom`, `language_shape`,
`hostile_input`). `validate` and `check` fail when a tag is not declared or an
axis holds fewer cases than its `floor`, so a side of the language or the test
ecosystem cannot lose its cases silently. `authored-shape-kit` carries the
language-shape and hostile-input cases: one owner and one isolated test per
case, so a verdict never rests on a neighbour's test.

A case may also carry `expected_oracle` (`kind`, `strength`, optional
`test`, `spec`): the related-test oracle kind and strength a spec adopts.
The report's `oracle_accuracy` section scores ripr's strongest reported
entry for that test as `match`, `overclaim`, `underclaim`, `kind_mismatch`
or `unobserved`, apart from the verdict rates; `check` fails when matches
fall below `[oracle] match_floor` or overclaims rise above
`[oracle] overclaim_ceiling` in `spec-coverage.toml`.

## Must Not

- Run mutation testing, `cargo test`, or network access (`check` and
  `report`; only `relabel` runs test commands, with cargo offline).
- Treat the rates as a population estimate.
- Edit a retained subject file; a changed byte fails its sha256.

## Adding a case

Write `cases/<id>.diff` and `cases/<id>.json`, run
`cargo xtask verdict-corpus check --cases <id>` while iterating, then
`cargo xtask verdict-corpus bless` once to add its row. A case PR does not
refresh `docs/PUBLIC_PROOF.md` or `metrics/public-proof/verdict-corpus.json`:
that page is a snapshot of the corpus, refreshed on its own with
`cargo xtask public-proof --refresh-receipts` when the nightly Public Proof
Drift lane reports that it lags.

A branch written against the one-file layout (subjects and cases inside
`corpus.json`) resolves its merge conflict by keeping its own
`corpus.json`, running `cargo xtask verdict-corpus split`, and then `bless`.
A branch that still carries `expected/summary.json` deletes it when it
merges main and runs `bless` again.

## Refreshing

When a ripr change moves a verdict, `check` fails and names each moved
case. Read `target/ripr/reports/verdict-corpus/report.md`. A row
marked `changed_since_labeling` must be re-checked against the full pinned
checkout (for an authored crate, the stored crate itself) before the
expected state is refreshed with `cargo xtask verdict-corpus bless`.

When a new case labels a spec example, add its id to the case's
`spec_examples` and re-bless; add the example's line to
`spec-examples.lock` at its sorted place (`check` prints it). A new
spec with numbered acceptance examples fails `validate` until it has a
`[[spec]]` entry.

### Observation correction for #9869

The original metadata for the following cases is preserved at commit
`93eb4b2d75e02fce559cd0e55d2b04f4172a3ce7`. It attributed each observation
to `2939c0d6`; no analyzer, xtask, lockfile or toolchain bytes changed between
that source parent and the case-adding commit. A clean locked execution of
`93eb4b2d75e02fce559cd0e55d2b04f4172a3ce7` on each complete stored authored
crate, with its recorded diff applied, establishes the corrected observations:

| Case | Original metadata | Reconciled verdict and classifications |
| --- | --- | --- |
| `spec0186-ex03-discarded-boundary-result` | gap; weakly_exposed | gap; exposed, weakly_exposed |
| `spec0186-ex04-dead-branch-argument` | gap; weakly_exposed | gap; exposed, weakly_exposed |
| `spec0186-ex06-private-predicate-via-wrapper` | credited; exposed | gap; exposed, weakly_exposed |

Their `ripr_commit` now names that actual execution revision. The composed
replay at `2873a7963c2fa0b45f31d2416dc2c8e7f872357d` (including main
`d84b8bedcf172ec3c6d02d384f61f485a1ed1826`) agrees. The three derived rows
therefore cease reporting spurious `changed_since_labeling`; their verdicts,
classifications and outcomes are unchanged. The wrapper case remains
`false_actionable`, with its known-false record owned by #9849.

Runtime truth, case IDs, retained-file hashes and original receipt identities
are unchanged. [Review 5631336941](https://github.com/EffortlessMetrics/ripr-swarm/pull/9869#pullrequestreview-5631336941)
records the separate runtime/relabel evidence for `93eb4b2d`: raw runtime
receipt SHA-256 `1ff2f1d77164f1daa0a64571dec382f58ce3286be397239fbeb84c4edf69e2e8`,
relabel receipt SHA-256 `edda931337f41e570fd30de685ecd67f50a4506c2d6b2a6f4cf2e8a2aea4a636`.
Those receipts retain their original source and toolchain. At reconciliation,
#9934 was still unmerged; this metadata repair does not claim its analyzer fix.

## Re-deriving truth

`cargo xtask verdict-corpus relabel --sample 10` replays ten cases'
mutants against their own test commands and fails on any drift from the
label; `--case <id>` replays one. Each mutant of a behavior-preserving rewrite
must carry `mutated_line`, the trimmed anchor line with the mutant applied,
and `failing_test` must be one exact test name. Upstream cases replay with
`--checkouts <dir>` holding `<dir>/<subject_id>` at the pinned commit, with
its dependencies already fetched, because cargo runs offline. Run it
on every new or relabeled case before opening the PR.

When a spec states the oracle kind and strength for a case's related test,
add `expected_oracle`, re-bless, and set `[oracle]` `match_floor` and
`overclaim_ceiling` to the report's counts. When ripr's oracle reading
improves, `check` prints the tighter numbers to commit.
