# Mutation spot check

`cargo xtask mutation-spot-check` checks static grip verdicts against real
cargo-mutants outcomes on real repositories. For each checkout it writes a
`repo-exposure-json` snapshot, takes a cargo-mutants `mutants.out` directory
(supplied with `--mutants-out`, or produced with `--run-mutants`), and joins
the two through `ripr calibrate cargo-mutants`, so the join has one owner.
cargo-mutants records no source revision, so before scoring the harness checks
that every mutant diff's original lines still match the checkout. If any
differ, or a mutant has no diff (cargo-mutants before 27), it refuses the
directory and says why. The classified calibration records must also cover the
independent `mutants.json` population exactly; a duplicate merge, omission or
substitution refuses scoring instead of shrinking the denominator.

There is no committed corpus. The harness takes checkouts, records each
checkout's `HEAD`, and reports against those revisions. The first run used:

| Repo | URL | Revision |
| --- | --- | --- |
| rust-hex | https://github.com/KokaKiwi/rust-hex | `e25a8701f7f6b5ec4acedffcb4a45cfb69cc34eb` |
| semver | https://github.com/dtolnay/semver | `280ebcb6edac3aa4cdc545dbff8a26c5ac4861fe` |
| strsim-rs | https://github.com/rapidfuzz/strsim-rs | `dacc84c0dc61eff0ee0ff66962bcf2e17018ad26` |
| bytesize | https://github.com/bytesize-rs/bytesize | `66a3715e33369e99cb428bcd5aee32291f8e0a94` |
| humantime | https://github.com/tailhook/humantime | `76c8929b4cc286f675322475a8e1841f35bafc57` |

```bash
cargo install cargo-mutants --locked
git clone https://github.com/dtolnay/semver ../corpus/semver
git -C ../corpus/semver checkout 280ebcb6edac3aa4cdc545dbff8a26c5ac4861fe
cargo xtask mutation-spot-check --repo semver=../corpus/semver --run-mutants --jobs 3
```

The receipt is `target/ripr/reports/mutation-spot-check.{json,md}`.

Large repositories take hours to mutate in full. `--mutants-arg <name>=<arg>`
passes one argument to that repository's cargo-mutants run, and can be
repeated. Use it to narrow the run (`--file`, `--re`) or to choose packages
(`--package`, `--workspace`, which can widen it). The receipt records the
arguments, so the run can be reproduced, and the scoreboard marks rates from
runs with extra arguments. Each repository also records the
`mutant_timeout_secs` it ran with. A supplied `--mutants-out` records
`cargo_mutants_args: null` and `mutant_timeout_secs: null`, because the
harness cannot see how that run was invoked. Every repository also records `mutant_set_sha256`, a digest of the
sorted mutant names, so two receipts over different mutant selections never
read as the same population on the scoreboard.
Each value is one argument (`--re=decode`, not `--re decode`). Options the
harness owns or that would stop it writing outcomes, such as `--output`,
`--jobs`, `--timeout-multiplier`, `--in-place`, `--manifest-path` or
`--list-files`, are refused, as are their short forms, including bundles such
as `-vj8`.

Package selection follows cargo-mutants. In a workspace whose root is a
package, it mutates only that package unless given `--workspace` or
`--package`. In a virtual workspace it mutates the `default-members`, or every
package when there are none. Zola's root is a package, so reaching
`components/site` needs `--workspace`:

```bash
cargo xtask mutation-spot-check --repo zola=../corpus/zola --run-mutants \
  --mutants-arg zola=--workspace --mutants-arg zola=--file=components/site/src/queue.rs
```

## Refreshing the corpus

`.github/workflows/mutation-spot-check.yml` is the one place third-party crate
build scripts and tests run for this harness. A `plan` job turns
`benchmarks/mutation_spot_check/corpus.json` (name, URL, revision, optional
`mutants_args`) into a per-crate matrix. Each `mutate` job pins one revision,
runs `cargo xtask mutation-spot-check --run-mutants` on a hosted runner with
read-only permissions and no secrets, and uploads that crate's receipt and
`mutants.out` as `spot-<name>`; a lost or timed-out runner costs one crate
(#13650). A final `score` job re-pins the crates whose `mutants.out` remained,
scores them together through `--mutants-out` (with `--rust-diff-mode --max-mutants
300`, so the receipt also carries the product-path `rust_diff_mode` recall; the
score step is bounded at 150 minutes so the upload still runs), and uploads the scoreboard receipt
as the `mutation-spot-check` artifact (its `cargo_mutants_args` and
`mutant_timeout_secs` read `null`, as for any supplied `--mutants-out`; the
per-crate `spot-<name>` receipts keep them). It runs only on explicit
`workflow_dispatch` (optionally limited to a comma-separated `repos` list). It is
advisory: it never writes the default branch, and its numbers gate nothing.

A crate whose job times out, is lost, or fails before finishing is excluded from the final scoreboard receipt (only legs that wrote `LEG_COMPLETE` with full `outcomes.json` and `mutants.json` are scored) and is named in the `score` job's warnings; the others are still scored.
On 2026-11-13 the corpus was cut from 12 to nine crates: `glob`, `bitflags`, and
`rust-shlex` lost their hosted runners with exit 143 during full-corpus run
42521117016 and wrote no `LEG_COMPLETE`. The remaining population comprises the
eight legs that completed in that run plus `itoa`, which completed in diagnostic
run 43375450639. This is a hosted-reliability cut, not an analyzer recall change.

On 2026-12-09 `adler`, `either`, `heck` and `pathdiff` were added as held-out
crates: no analyzer fix had been tuned on them. A local run of five crates (these
four plus `rust-shlex`, which stays out of the manifest after the 2026-11-13
cut) on main `6fb113c7` (cargo-mutants 27.1.0, 4 vCPU, about 10 minutes of
mutation after the builds) gave no `exposed` verdict on any of the 266 scored
diff-mode mutants. 27 of the 37 no-discriminator claims (`no_static_path`,
`reachable_unrevealed`) were caught mutants. The run's findings went to #18064,
#17944, #6485 and #17761. To repeat it on one machine, with each crate cloned
under `../corpus/` at its manifest revision (`rust-shlex` at
`653936e120cdd0a8d1b4f0837e2cce0f347da4c0`):

```bash
cargo build --release -p ripr --bin ripr
cargo xtask mutation-spot-check --repo adler=../corpus/adler --repo either=../corpus/either \
  --repo heck=../corpus/heck --repo pathdiff=../corpus/pathdiff \
  --repo rust-shlex=../corpus/rust-shlex \
  --run-mutants --rust-diff-mode --max-mutants 400 --jobs 3 --ripr target/release/ripr
```

A `repos` batch is for trying a crate, not for promotion: before promoting, check
that the receipt's repository names and revisions exactly match `corpus.json`,
and never promote a filtered receipt while the manifest still lists more crates.

To promote a run, download the artifact, replace
`metrics/public-proof/mutation-spot-check.json` with it, carry over the recorded
top-level `timing_observation` (a fresh run does not measure time), run
`cargo xtask mutation-spot-check --rederive-summaries metrics/public-proof/mutation-spot-check.json --committed-language rust`
and `cargo xtask public-proof --refresh-receipts`, and open a reviewed PR. `--committed-language` is the explicit promotion step: a fresh run defaults every language to `artifact_only`; repeat the flag for each language actually copied into the committed receipt. To add
a crate, append it to `corpus.json` with a full 40-character revision (the first five keep their recorded pins). The README table
above lists the first five; the manifest is the current population.

## Derived summary rows

The v2 receipt also carries a corpus/publication envelope and three additive rows derived from
`outcomes_by_disposition_and_grip_class` (no schema bump; consumers that read
other keys are unaffected):

- `corpus` counts the selected and scored repositories, while top-level
  `limitations` explicitly names each selected repository that produced no
  scored run and why (`leg_incomplete`, `mutants_timeout`, `runner_shutdown`,
  `missing_stryker_report`, `invalid_stryker_report`, `instrument_disagrees`,
  `instrument_replay_failed`, or
  `instrument_baseline_failed`: the package's own tests did not all load and
  pass before any mutant was applied, so its outcomes would not measure the
  suite, #17792). The Markdown headline
  says **N of M scored**, including `limitations: []` and `N == M` when every
  selected repository completed. Rates cover only the scored set; receipts with
  different scored sets are not directly comparable without naming that delta.
- `language_evidence` records `committed` or `artifact_only` for Rust, Python,
  and TypeScript. This is the publication state of this receipt, separate from
  `recall_of_missed.by_language`, whose `established` describes measurement
  sufficiency. Fresh workflow artifacts default all three to `artifact_only`;
  promotion to `metrics/public-proof` must explicitly name each committed
  language with `--committed-language`. Thus the current public snapshot can
  state `rust: committed` without presenting Python or TypeScript artifact
  measurements as committed evidence.

- `recall_of_missed`: runtime-missed mutants across every disposition, counted
  by ripr grip class (`ungripped`, `activation_unknown`, `strongly_gripped`,
  `opaque`, `weakly_gripped`, `no_joined_seam`) and two labelled shares: the
  strict `ungripped_share_of_missed`, and `flagged_or_unknown_share_of_missed`
  (ungripped, weakly_gripped, activation_unknown and opaque, i.e. a gap or an
  honest unknown rather than a confirmed gap), with `not_flagged_missed`
  (strongly_gripped and no_joined_seam) for the remainder. `by_language`
  splits the same figures: Rust is established; Python is `not_established`
  until a real-mutant corpus exists and carries no numbers; TypeScript and Python are
  established only by a Stryker report or a cosmic-ray dump (see below) and say so with their
  `agreement_method`.
- `seam_coverage`: mutants total, caught and missed counts, `canonical_precise`
  and no-containing-seam counts, and their shares of all recorded mutants.

- Genre cross-tabs (also additive, no schema bump): each receipt carries
  `outcomes_by_disposition_and_genre` and `outcomes_by_grip_class_and_genre`
  at the top level, on each repo, and in the synthetic-diff section, plus
  `genre_outcomes_by_language` merging the per-repo tables per language so
  each language keeps its own genre vocabulary. The per-record JSONL
  (`mutation-spot-check-records.jsonl`) carries the same `genre` per record.
  A genre is the producing tool's own operator name (a cargo-mutants genre,
  a Stryker mutator name, a cosmic-ray operator name); a producer that names
  no operator, such as mutmut, records `unknown_genre` rather than a site
  label. A receipt written before genre retention carries none of these
  keys, and re-deriving summaries from it invents none: absence means the
  run recorded no genre, not a zero count.

- `replacement_criterion`: the stated "replaces cargo-mutants" criterion, one
  row per criterion with `threshold`, `observed`, `status` (`met`, `not_met`,
  `not_established`, or `informational` for the unthresholded strict recall)
  and `scope`, plus an overall `verdict` (`replaces` only when every
  thresholded criterion is met and none is `not_established`; otherwise
  `not_yet` listing `not_met` and `not_established` ids). Thresholds are
  bars from the release ladder in docs/METRICS.md (R2: precision 0.97,
  flagged-or-unknown recall 0.80) or agent-chosen technical bars with the
  rationale in each row's `threshold_source` (scored coverage 0.50; ripr wall
  time at most 0.10 of full cargo-mutants). The time criterion reads the
  top-level `timing_observation` (`ripr_seconds`, `cargo_mutants_seconds`,
  crate, revision, tool versions, machine); it stays `not_established` when
  absent. The recorded observation is one crate (rust-hex), one diff, one run.
  Python/TypeScript agreement stays `not_established` in this criterion (both are scored separately by the synthetic-diff method), so `replaces` is unreachable until a corpus exists (fail-closed). A `replaces`
  verdict is not suite adequacy; scope is Rust on the recorded crates.

The span join scores Rust mutants against repo-exposure seams, which is not
the path a developer meets: `ripr check --diff`. With `--rust-diff-mode`, each
cargo-mutants mutant is also applied from its own recorded diff to a scratch
copy of the checkout and run through `ripr check --diff`, using the same
verdict join as TypeScript and Python (`agreement_method:
synthetic_diff_verdict`, capped by `--max-mutants`). A recorded diff that no
longer matches the checkout is refused by the same `mutants.out` preflight as
the span join; `recorded_diff_mismatch` is the per-mutant guard if a diff still
fails to apply. A Rust run keeps the checkout's own `ripr.toml`. A
mutant with no recorded diff (cargo-mutants before 27) is
`recorded_diff_missing`; a hunk that only deletes lines is
`deletion_only_mutant`, because it has no new line to read a verdict from. The
result is additive and never changes a span-join figure: a
`rust_diff_mode_verdict` section with its own `repos` entries, and
`recall_of_missed.by_language.rust_diff_mode`, which stays
`insufficient_sample` below 30 scored claim pairs. `--rederive-summaries`
re-derives it from that section's per-repo tables.

All are advisory, bound to the recorded revisions, and not suite adequacy. To
refresh a recorded receipt without re-running mutation testing:
`cargo xtask mutation-spot-check --rederive-summaries metrics/public-proof/mutation-spot-check.json --committed-language rust`.

## Reading mixed findings in the diff reports

`rust_diff_mode_verdict` and `synthetic_diff_verdict` (Stryker, mutmut and
cosmic-ray) each keep the strict class-and-owner join. A missed mutant with
both `weakly_exposed` and `exposed` on the changed lines still contributes one
`ambiguous_verdict` and no strict agreement pair.

The separate `best_class` table counts that mutant once in the `exposed`
row and the `missed` column. It uses the first recognized class in this
order across all findings on the mutated lines of the same file, regardless
of owner or repeated findings.

1. `exposed`
2. `weakly_exposed`
3. `infection_unknown`
4. `propagation_unknown`
5. `static_unknown`
6. `reachable_unrevealed`
7. `no_static_path`

This order is diagnostic. The classes describe static findings. The
mutation tool supplies the caught or missed outcome. Unknown classes
stay visible and carry no agreement claim.

In `best_class.exposed_on_missed`, divide `missed_with_exposed` by
`mutants_with_exposed` (caught plus missed with at least one observed
`exposed` finding). The resulting `share_of_exposed` is null, rendered
as n/a, when that denominator is zero. `missed_total` separately counts
the records whose normalized outcome in this section is `missed`, including
unjoined and unsampled mutants. An unchecked mutant has no observed class.
A mutmut edit that cannot be located keeps its `unlocatable_*` outcome
even if the raw tool status would otherwise map to `missed`.

`classified` plus the counts in `best_class.excluded` equals the section's
`records_total`. The JSONL row for each diff mutant adds `best_class`
(null when unavailable). A mutmut record with no diff stays in
`records_without_diff`. The diagnostic changes no Rust span-join, recall,
or score threshold. Re-deriving summaries preserves an existing table.
Older receipts lack the findings required to reconstruct it.

## What is scored

The receipt is `ripr-mutation-spot-check-v2`. `ripr calibrate cargo-mutants`
(calibration schema 0.2) owns the join; the harness gives every runtime record
one disposition and scores only `canonical_precise` records:

- the calibration joined the mutant by `seam_id` or by `span_containment` (the
  unique innermost seam span holds the mutated range);
- the mutant is a cargo-mutants `BinaryOperator` or `UnaryOperator`;
- the seam is a `predicate_boundary` or `return_value`;
- the outcome is `caught` or `missed`.

Every other record is excluded with its reason, and `canonical_precise` plus
the exclusions always equals the mutant count:

| Exclusion | Meaning |
| --- | --- |
| `file_line_only` | the calibration's line fallback joined a seam without a span; compatibility evidence, not a precise pair |
| `ambiguous_span_overlap` | equal or crossing innermost seam spans hold the mutant, so no single seam does |
| `ambiguous_file_line` | the line fallback found several span-less seams on the line |
| `unmatched_<reason>` | no seam joined; the reason is the calibration's `unmatched_reason` (`no_containing_seam`, `no_seam_on_line`, ...) |
| `unsupported_genre` | not an operator mutant, including `FnValue` whole-body replacements |
| `unknown_genre` | the mutant is missing from `mutants.json`, so its genre is unknown |
| `unsupported_seam_kind` | joined to a seam kind other than predicate or return value |
| `unscoreable_outcome` | timeout, unviable or another outcome that is not caught or missed |
| `unknown_join_method` | a join method this harness does not recognize |

| Grip class | Claim | Caught mutant | Missed mutant |
| --- | --- | --- | --- |
| `strongly_gripped` | a discriminator exists | agree | overclaim |
| `ungripped`, `reachable_unrevealed` | no discriminator exists | false gap | agree |
| `weakly_gripped`, unknown classes | no claim one mutant settles | unscored | unscored |

v1 scored `seam_precise` pairs: an operator mutant whose original operator
token appeared in the expression of a seam on the same line. v2 keeps that
check only as `operator_token_diagnostic` (`present`, `absent`,
`expression_unavailable`, `no_original_operator`) over the canonical precise
records. It never vetoes a canonical join, so a disagreement stays visible for
investigation instead of dropping an established pair.

Timeouts and unviable mutants are never scored. Claims are limited to the
recorded revisions, the cargo-mutants version in `outcomes.json`, and this
join rule. The report is advisory and is not a suite adequacy measure.

## TypeScript: real Stryker mutants (synthetic-diff verdict join)

The hosted run installs with `--no-package-lock`, so transitive dependencies
resolve fresh on each run; the receipt records the package revision and Stryker
version but not resolved dependency versions, so results can drift for
reasons outside ripr. The lane is advisory.

`ripr check --format repo-exposure-json` lists no seams for TypeScript (or
Python), which are diff-first, so the Rust seam-span join cannot score them.
`--stryker-report <name>=<mutation.json>` (with the matching
`--repo <name>=<checkout>`) scores them differently:

1. Read Stryker's JSON report (`files{<path>:{source,mutants[]}}`). Each
   mutant's `location` (1-based line and column, end exclusive, UTF-16
   columns) and `replacement` turn the report's `source` into the mutated
   source. A file whose report `source` differs from the checkout is excluded
   whole as `source_mismatch`.
2. Synthesize a one-hunk unified diff from the original to the mutated text.
3. In a scratch copy of the checkout (without `node_modules`, `.git`, ...)
   write the mutated file and a `ripr.toml` with
   `[languages] enabled = ["rust", "typescript"]` (`ripr check` enables only
   Rust unless told otherwise), then run
   `ripr check --diff <hunk> --root <scratch> --format json`.
4. Read back the finding whose probe lies on the mutated lines.

Runtime side: Stryker's detected status is `caught`; its undetected and
no-coverage statuses are `missed`;
everything else (`Timeout`, `CompileError`, `Ignored`, `RuntimeError`,
`Pending`) is `unscoreable_outcome`. Verdict side, tallied under the grip
classes of the table above (the raw token stays in `verdict_token`):

| ripr classification | Tallied as | Claim | Caught mutant | Missed mutant |
| --- | --- | --- | --- | --- |
| `exposed` | `strongly_gripped` | a discriminator exists | agree | overclaim |
| `reachable_unrevealed`, `no_static_path` | `ungripped` | no discriminator exists | false gap | agree |
| `weakly_exposed` | `weakly_gripped` | none one mutant settles | unscored | unscored |
| `infection_unknown` | `activation_unknown` | none | unscored | unscored |
| `propagation_unknown`, `static_unknown` | `opaque` | none | unscored | unscored |

A pair is `canonical_precise` only when exactly one classification and owner
lie on the mutated lines. Exclusions, so that `canonical_precise` plus them
equals the mutant count: `non_target_language_file`, `source_mismatch`,
`unscoreable_outcome`, `invalid_location`, `noop_mutant`, `over_mutant_cap`
(`--max-mutants`, alias `--stryker-max-mutants`, default 1500; when more mutants are eligible, an even
deterministic stride across the sorted report is run and the rest are
excluded; the receipt's `sampling` records `eligible` and `selected`),
`ripr_check_failed`, `analysis_incomplete`, `no_finding_on_mutated_lines`,
`ambiguous_verdict`, and `language_adapter_unavailable` /
`language_scope_unsupported` when ripr names that limitation for an empty
result. A Python `no_static_path` carrying
`static_limit_kind: python_transitive_reach_unresolved` or the matching stop
reason is also an exclusion: it is an honest bounded-reach unknown, not a
scoreable claim that no test would catch the mutant. Ordinary `no_static_path`
remains scoreable under the table above.

The receipt stays `ripr-mutation-spot-check-v2`; these repos add
`language: "typescript"`, `agreement_method: "synthetic_diff_verdict"` and the
mutation tool identity. Their numbers are reported under the top-level
`synthetic_diff_verdict` row and in `recall_of_missed.by_language.typescript`
(which becomes `established` only with at least 30 scored claim pairs, i.e.
`canonical_precise` `strongly_gripped` or `ungripped` with a caught or missed
outcome; below that it is `insufficient_sample` with the counts and no share;
both carry the same `agreement_method`), and
are excluded from the Rust `scored_families`, `seam_coverage`,
`replacement_criterion` and pilot rows. The
`python_typescript_real_mutant_agreement` criterion stays `not_established`
(Python and TypeScript are measured only by the synthetic-diff
method, not the span-join agreement it is defined over). A mutated line is not a seam and the TypeScript
analysis is a syntax-first preview, so the figures say how often a diff-time
verdict agrees with a real mutant, not suite adequacy.

`.github/workflows/mutation-spot-check-typescript.yml` runs it on demand on the
pinned packages of `corpus-typescript.json` (Stryker 9.6.1 with the vitest
runner), uploads the receipt and a per-package Stryker exit-status file, and
ends with a step that fails the job when the receipt is missing or a package
failed. Before scoring, `cargo xtask mutation-spot-check --validate-stryker-report <mutation.json>`
validates each raw report offline. A missing or invalid report is retained where
possible and recorded as a named limitation instead of suppressing the whole
receipt; the final validation status still makes that hosted run fail.
A corpus package may name one of its own npm scripts as `prepare_script`; the
workflow runs it after install (ohash needs its `build`, because its sources
import the built `dist` by package name). Before Stryker, the workflow runs the
package's tests once unmutated. If any test file fails to load or any test
fails, Stryker is not run for that package and the receipt names it with the
`instrument_baseline_failed` limitation (#17792): outcomes from a suite that
did not run are not evidence about ripr's verdicts.
A report is read only when this run's unmutated tests passed and this run's
Stryker exited 0. When install or the prepare script stops a package, its
baseline row reads `not_run`, any `reports/mutation` directory already in the
checkout is ignored, and the receipt names `missing_stryker_report`.

Before scoring, the hosted workflow replays the first, middle and last
reported survivor edits in source order, once per selected mutant (#17470). It runs
the package's own Vitest on a fresh copy for the baseline and each edit.
A failing test gives `instrument_disagrees`. A failed copy baseline, source
mismatch, changed test inventory, timeout or other inconclusive run gives
`instrument_replay_failed`. Either limitation excludes the entire package.
A package with no reported survivors has no edits to replay. Passing this
sample cannot establish that every outcome is correct.

The uploaded `stryker-replay/<package>.json` records the probes and the
raw caught count, total mutants and their ratio, even for excluded packages
that reached replay. The Stryker tool record for scored packages includes
the same counts before scoring exclusions or caps. An empty report has a
null rate. Local `--stryker-report` reads the supplied data directly and
does not run third-party tests.

First hosted run (2026-11-08, Stryker 9.6.1): defu and ufo installed, ran
under Stryker and were scored (1,107 mutants); scule was dropped because its
vitest crashes the Stryker vitest runner. Figures bind to the recorded
revisions and are not promoted to the public receipt yet.
The join code (`xtask/src/reports/mutation_spot_check/synthetic_diff.rs`) is
language-generic; another mutation tool only needs a report parser like
`stryker.rs`.

## Python: real cosmic-ray mutants (same join)

`--cosmic-ray-dump <name>=<file>` (with the matching `--repo <name>=<checkout>`)
scores Python through the same synthetic-diff join. The file is the output of
`cosmic-ray dump <session.sqlite>`: one `[work_item, result]` JSON array per
line. The parser (`cosmic_ray.rs`) reads `module_path`, `start_pos`/`end_pos`
(`[line, column]`, 1-based line, 0-based code-point column) and the result's
`worker_outcome`, `test_outcome` and `diff`. cosmic-ray records no replacement
text, so the replacement is recovered from the diff's one removed/added line
pair against the checkout's own file, and the columns are converted to the
join's UTF-16 form. Every original-side line of the diff's hunk (context and
removed, at the hunk header's line numbers) must match the checkout, so a dump
from another revision is not scored. A dump does not name its producer, so
`--cosmic-ray-version <v>` records the version in `mutation_tool.version`
(null when omitted); the workflow passes the corpus pin. A mutant whose range does not reproduce its diff, or that
spans several lines, is not guessed at: its outcome token is
`unlocatable_diff` or `unlocatable_multiline`, so it lands in
`unscoreable_outcome` and stays countable in the receipt.

Runtime side: cosmic-ray reports a test timeout as a normal run with output `timeout`; that is `timeout`, never `caught`. A mutant that breaks import or collection also exits non-zero and reads as detected, so `caught` here is an upper bound on tests discriminating. A normal run whose tests detected the mutant is `caught` and a
normal run whose tests did not is `missed`; incompetent (`unviable`), timeout,
abnormal/exception (`runtime_error`), `no-test`, skipped and pending results
are never scored. One run scores one synthetic language: `--stryker-report` and
`--cosmic-ray-dump` together are refused, because the
`synthetic_diff_verdict` row is a single aggregate. Everything else about the
receipt, exclusions and claim boundary is as for TypeScript, with
`language: "python"` and `recall_of_missed.by_language.python`.

`.github/workflows/mutation-spot-check-python.yml` runs it on explicit demand
on the pinned packages of `corpus-python.json` (cosmic-ray 8.8.0, local
distributor, pytest). Third-party code (the packages and cosmic-ray) runs only
there, never in an agent sandbox. Run 42538508465 installed python-semver,
passed its baseline, produced a session and scored 853 mutants (#13776).
cachetools remains unconfirmed in the recorded corpus. The job uploads the raw
dumps beside the receipt so a parser mismatch can be diagnosed.

## Python: real mutmut mutants (same join)

`--mutmut-dump <name>=<file>` (with the matching `--repo <name>=<checkout>`)
scores Python mutmut (3.x) outcomes through the same join (#13842). mutmut
has no machine-readable export of a mutant's location, so the workflow writes
the file: for each mutant listed by `mutmut results --all true` it records
`mutmut show <name>` as one `{"name", "status", "diff"}` JSON line. That diff
compares the original function with the mutant function from mutmut's own
module, so it is the real mutation, but its line numbers count from the
function and a method is dedented to column 0. The parser (`mutmut.rs`) finds
the hunk's original side (context and removed lines) in the checkout at one
constant indent (a line inside a multi-line string may also match verbatim)
and requires exactly one placement, so code repeated verbatim in two places
(`unlocatable_ambiguous`) is never scored, and neither is a hunk with no
placement (`unlocatable_diff`: a dump from another revision, or a package not
indented with 4 spaces, since `mutmut show` re-renders blocks at 4 spaces per
level). The replaced range is the smallest span (common prefix and
suffix removed) between the dump's own removed and added lines, mapped onto
the checkout (a line matched through the indent shifts by it, a line inside a
multi-line string does not), so multi-line mutants are located exactly; a diff with several changed hunks
is `unlocatable_multihunk`. A record with an empty diff has no path, so it is
counted by status in the receipt's `mutation_tool.records_without_diff` rather
than dropped. `--mutmut-version` records the version; the workflow passes the
corpus pin.

`mutmut apply` is deliberately not used. In mutmut 3.8.1 it replaces the first
function of the mutant's name anywhere in the module (any class's `__init__`,
or an `@overload` stub), and on the first hosted run it garbled the file for
about a third of itsdangerous and cachetools mutants.

Status mapping: mutmut's detected status is `caught` and its undetected status
is `missed`; `timeout`, `no tests`, `skipped`, `not checked`, `suspicious`,
`segfault` and the type-checker rejection (the tests never ran) are never
scored. As with cosmic-ray, a mutant that breaks import also reads as detected,
so `caught` is an upper bound on tests discriminating. One run scores one tool:
`--mutmut-dump` together with `--cosmic-ray-dump` or `--stryker-report` is
refused.

The `mutmut` job of `.github/workflows/mutation-spot-check-python.yml` runs it
on demand beside cosmic-ray (or alone with `tool=mutmut`) on the pinned packages of
`corpus-python-mutmut.json` (isodate, itsdangerous, tomli, python-slugify, and
cachetools at the cosmic-ray revision for a cross-tool comparison). Each package
must pass its own tests before mutmut runs, and mutmut must pass them again
under its trampoline: humanize was dropped because it does not (see the corpus
note), tomli skips its two recursion-limit tests (the trampoline's extra
frames overflow them) and python-slugify skips one test that cannot run there.
The job passes each package's pytest arguments as `--mutmut-test-args`, so the
receipt records them per repo (`mutation_tool.test_args`, `excluded_tests`,
`reduced_suite`). A left-out test cannot kill a mutant, so a mutant only it
would catch reads as missed: the language figure then lists those repos under
`reduced_suite_repos` and the markdown says it is computed under a reduced
suite. A file or directory the run left out with `--ignore=<path>` is also
removed from the scratch copy ripr checks, and listed under
`mutation_tool.scratch_removed_tests`, so ripr is not scored against tests the
mutation run never executed (#18926); a `--deselect` node id cannot be removed
as a file and stays under the reduced-suite note. pytest is pinned in the corpus beside mutmut, and both jobs build xtask
with the repository's pinned Rust toolchain.
The recall figure the scoreboard reads is
`recall_of_missed.by_language.python`: of the runtime-missed mutants with a
scoreable verdict, the strict share ripr calls a gap and the share it calls a
gap, weak or unknown. Every spot-check run also writes
`mutation-spot-check-records.jsonl`, one line per located mutant with its
disposition, verdict, outcome, file and line, so a located miss can be traced
without re-running the join. A mutmut record with no diff has no location or
JSONL row; its status is counted in `records_without_diff`.

## Python: bounded in-repo real-mutant calibration

`python-calibration.json` plus `run_python_calibration.py` is a bounded
in-repo slice, distinct from the hosted cosmic-ray/mutmut lanes above: 20
real mutant edits (comparison, arithmetic and constant operators) on three
authored Python verdict-corpus subjects (`authored-py-pytest-pricing`,
`authored-py-grid-arithmetic`, `authored-py-grid-boundary`). Each mutant is
applied to a scratch copy of its subject, executed against the subject's own
pytest suite (runtime outcome `caught`/`missed` only), and scored against
`ripr check --diff` on a synthetic one-hunk diff of the same edit, using the
same grip-class map as the synthetic-diff join. Weak, unknown, ambiguous and
absent verdicts are `unscored` — never counted as successes, and a static
classification is never rewritten as a runtime outcome.

```bash
cargo build -p ripr
python benchmarks/mutation_spot_check/run_python_calibration.py \
  --ripr target/debug/ripr --python python
cargo test -p xtask python_calibration
```

The selected Python must provide pytest. The harness checks that
prerequisite before writing either receipt and exits nonzero without
replacing the committed receipts when it is missing.

The committed receipt is `python-calibration-receipt.{json,md}`; the xtask
tests re-derive its precision/recall from the per-mutant rows. It is an
authored-subject calibration, not a population estimate or suite adequacy.

## TypeScript: bounded in-repo real-mutant calibration

`typescript-calibration.json` plus `run_typescript_calibration.py` is a bounded
in-repo slice, distinct from the hosted Stryker lane above: 19
real mutant edits (comparison, arithmetic and constant operators) on three
authored TypeScript verdict-corpus subjects (`authored-ts-nodetest-pricing`,
`authored-ts-grid-arithmetic`, `authored-ts-grid-boundary`). Each mutant is
applied to a scratch copy of its subject, executed against the subject's own
node:test suite (runtime outcome `caught` when the suite ran the baseline's
tests and some failed, `missed` when it ran them and none failed,
`unscoreable` for any other run, such as a timeout, a crash or a test file
that does not load), and scored against
`ripr check --diff` on a synthetic one-hunk diff of the same edit, using the
same grip-class map as the synthetic-diff join. Weak, unknown, ambiguous,
incomplete and absent verdicts are `unscored` — never counted as successes, and
a static classification is never rewritten as a runtime outcome. ripr reports
`typescript_test_extraction_partial` for the two grid subjects, so their
analyses are incomplete and their 10 mutants are runtime-executed but
unscored; every denominator is disclosed in the receipt.

```bash
cargo build -p ripr
python benchmarks/mutation_spot_check/run_typescript_calibration.py \
  --ripr target/debug/ripr --node node
cargo test -p xtask typescript_calibration
```

The committed receipt is `typescript-calibration-receipt.{json,md}`; the xtask
tests re-derive its precision/recall from the per-mutant rows. It is an
authored-subject calibration, not a population estimate or suite adequacy.

## Pilot top recommendations

The receipt also runs `ripr pilot --max-seams 10` on each checkout and judges
its ranked recommendations against the same outcomes, because a wrong top
recommendation is the first error a developer meets. A recommendation is:

| Verdict | Rule |
| --- | --- |
| confirmed | on a predicate or return seam whose expression occurs once on its line, a viable operator mutant starting inside that expression was missed (`seam` tier); with none, a viable non-`FnValue` mutant on the recommended line was missed (`line` tier, coarse: it can belong to another expression on that line); with none on the line, a whole-body (`FnValue`) mutant of the innermost function containing the line was missed (`owner` tier) |
| refuted | every such mutant was caught |
| unscored | no tier has a caught or missed mutant, or the whole-body tier is blocked: the seam line only timed out, the pick is an `error_variant`, or a missed mutant sits in the same innermost function |

`pilot_top_recommendations.precision` is confirmed over confirmed plus
refuted, with counts split by tier (`seam`, `line`, `owner`) and grip class. The
owner tier is coarser: a caught whole-body mutant shows the function's tests
notice when the function does nothing, not that they discriminate the seam.
For that reason the whole-body tier cannot refute a pick whose line only
timed out, an `error_variant` pick, or a pick whose innermost function also
has a missed mutant; those picks stay unscored.
If `ripr pilot` fails, times out, or writes a summary whose status is not
`complete` (pilot's own budget ran out) on a repository, that repository's entry
carries `unavailable` with the reason and counts in `unavailable_repos`; its
mutation results still feed the rest of the report. The dx-scoreboard reads
the precision as `trust.pilot_top_recommendation_precision`, and publishes no
pilot row for a run with any unavailable repository, since that run measured
a smaller population than its baseline.

## Atuin regression

`atuinsh/atuin@90f590b9235556363ffb5b2c66728f8af3c27afe`, 27 cargo-mutants
27.1.0 records (`crates/atuin-ai/src/context.rs`,
`crates/atuin/src/logs/otel/enabled.rs`,
`crates/atuin/src/command/client/store/rebuild.rs`). The reduced inputs are
`fixtures/boundary_gap/calibration/span-containment-atuin/`, and
`atuin_multi_seam_lines_score_from_the_canonical_join` pins the result.

| Bucket | v1 (file/line join, operator text) | v2 (canonical join) |
| --- | ---: | ---: |
| Mutants | 27 | 27 |
| Scored | 1 `seam_precise` | 7 `canonical_precise`, all `span_containment` |
| Joined, not scored | 5 | 6: 5 `file_line_only`, 1 `unsupported_seam_kind` (`context.rs:78` `delete !` inside a call seam) |
| Ambiguous | 16 `ambiguous_file_line` | 6 `ambiguous_span_overlap` |
| Unmatched | 5 | 8 `no_containing_seam` |

The 7 scored mutants are 2 overclaims (`context.rs:72` `&& → ||` and
`otel/enabled.rs:62` `delete !`, both on `strongly_gripped` predicates) and 5
agreeing misses on `ungripped` predicates. The fixture's seams predate #5569;
a live run on a tree with #5569 reads those 5 seams as `opaque` (their reach is
unresolved), so they stay `canonical_precise` but unscored and only the 2
overclaims score. Receipt: `mutation-spot-check-v2` run of 2026-10-04. The 6 span-overlap ties are
`context.rs:40` (a predicate and a return seam) and `context.rs:85` (a return
and a call seam), where two seams share one span; they stay excluded even when both seams make the same claim, so the
hand-found `context.rs:40` overclaim from #5335 is not in the score.

`semver@280ebcb6` `src/display.rs:20` is the negative case: the `+ → *` and
`+ → -` mutants sit beside the call seam that starts on that line, so they are
`unmatched_no_containing_seam` and never scored
(`fixtures/boundary_gap/calibration/span-containment-semver-display/`).
