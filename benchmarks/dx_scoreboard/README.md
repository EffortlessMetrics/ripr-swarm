# Developer-experience scoreboards

`cargo xtask dx-scoreboard` measures whether ripr is something a developer
would happily reach for, using numbers a developer feels rather than internal
counts. Each metric belongs to one board, carries a target bar, and has a
regression margin. The report lands at
`target/ripr/reports/dx-scoreboard.{json,md}`.

The definitions live in [`scoreboards.toml`](scoreboards.toml). Changing a
target, margin, or corpus pin is a reviewed edit to that file.

## Input validity

A comparison baseline must contain at least one metric row, and every row must
be an object with a nonblank, unique string `id`. Empty inventories and duplicate
IDs are rejected before comparison, so row order cannot select a favorable
baseline. This validates metric identity, not every field in historical reports.
A baseline may still cover only some configured metrics; new metrics and
repositories retain their existing comparison policy.

File-backed rates use nonnegative integer `numerator` and `denominator` counts,
with numerator no greater than denominator. Exactly `0/0` means `not_measured`.
Negative, fractional, missing, wrongly typed or impossible counts (including
nonzero divided by zero) fail the instrument and `--gate`; they cannot become a
favorable rate or an empty-population result. Valid endpoint rates remain `0/N = 0`
and `N/N = 1` for positive `N`.

## Boards

| Board | What a developer feels | Metrics |
|---|---|---|
| `speed` | How long until ripr says something useful, and whether the edit-check loop stays interactive | cold `ripr pilot` time and peak memory, warm `ripr check` p50 and p95 time over repeated samples and peak memory (the maximum over them), and the time of an edited-save refresh through `ripr lsp --stdio` (with the client answering progress creation, and with it never answering), per corpus repository |
| `ci` | What it costs to adopt ripr in CI | lines in the workflow `ripr init --ci github` writes, whether compiling ripr is its only install route, prebuilt install time (ingested from the install harness) |
| `trust` | Whether ripr is ever confidently wrong | commands that exit 0 on a missing repository, hostile-repository journeys (`crates/ripr/tests/hostile_repos.rs`) that neither find nor refuse cleanly, self-contradicting findings, false-verdict, false-actionable, false-exposed, false-silent, abstention and missed-credit rates (kept separate: fewer abstentions or false gaps are not evidence that credited verdicts are right) on the hand-checked verdict corpus (derived from the committed rows under `fixtures/rust-verdict-corpus/expected/rows/` by the `verdict-corpus:` source), false-actionable, false-exposed, false-silent, abstention and missed-credit rates on the authored TypeScript verdict corpus (derived the same way from `fixtures/typescript-verdict-corpus/expected/rows/`), the same five rates on the authored Python verdict corpus (derived from `fixtures/python-verdict-corpus/expected/rows/`), the oracle accuracy and overclaim rate on Rust corpus cases labeled with a spec-adopted related-test oracle kind and strength (targets 1.0 and 0; kept apart from the verdict rates, derived from the same rows), and the share of in-scope numbered spec acceptance examples (minus waived) that a verdict-corpus case cites (target 1.0; coverage, not correctness), mutation spot-check agreement on discriminator and gap claims plus join coverage (ingested), judged-panel false actionable rate |
| `paste` | Whether a printed command works when pasted | printed commands that break or run injected code under a hostile repository path, printed commands that drop the repository root |
| `first_run` | The new-developer journey from install to first useful result | install seconds (source build), time to first useful result, walk seconds per crate, failed steps, steps over budget, friction events, `*_unknown` verdicts (all ingested) |
| `agent` | Whether an agent using only ripr's help closes a real test gap quickly and without being misled | fix success, mutants caught, ripr commands and tool steps to fix, false weak findings left after the fix, stale re-checks, white-box tests written only for ripr, and how many of the stub calls `check` suggested produced a stub (ingested from the agent-as-user harness); share of `ripr agent stub` tests that compile and fail at their own todo, share of gap locations that get a stub, and `observer_required` refusals (ingested from the stub evaluation, source `agent-stub`) |
| `corpus` | Whether ripr keeps working on the shared pinned Rust corpus | per repository: whether the diff-scoped `ripr check` reached `analyzed`, and its wall time (ingested from `cargo xtask rust-corpus smoke`) |
| `ranking` | Whether `ripr pilot` sends people to the right places first | pooled top-5 and top-10 precision, confirmed and refuted counts, top-10 scored share, top-10 distinct-function share and top-10 pick count of pilot's picks against the checked-in mutation answer key (ingested from `cargo xtask pilot-ranking score`; see `benchmarks/pilot_ranking/README.md`) |

The rollup counts metrics that meet their target, fall below it, are not
measured, have a failed instrument, or regressed. A per-repository view groups
every per-repo sample, so a repository we intend to integrate with reads as
its own row set.

## Corpus

The corpus is a fixed list of real repositories pinned to exact commits. Each
pin is a commit whose own change touches production Rust, so the warm
`ripr check --base HEAD~1` measures a real small edit. The `serde-no-rust` and `cargo-no-rust` entries pin commits that touch no `.rs` file
(a CI workflow, a changelog), so a docs-or-CI edit has its own warm-check row, memory row and
trend; `cargo-no-rust` pins its first parent as the base because its commit is a merge. Those rows are wall time, so they gate only against a same-runner baseline; the runner-independent guard is `crates/ripr/tests/no_rust_diff_reads_no_rust.rs`, which fails on any runner if a docs-only diff indexes the workspace's Rust sources (a discarded read is outside what it observes) in `instant`, `draft` or `fast` mode. Entries marked
`heavy = true` (ripr-swarm at two sizes, cargo, `cargo-no-rust`, `poetry-python`, `pandas-python`, `django-python`, `vscode-typescript`, `typescript-compiler`) run only with `--include-heavy`.

Entries may set `ceilings`, a table of hard bounds on that repository's own samples by metric id (only measured per-repository `lower_is_better` metrics). With `--gate`, a sample above its ceiling, a ceilinged row that ran without producing a value, or a row the run selected with no sample of its ceilinged metric fails the run whatever the baseline holds, including when the baseline is from another runner class or absent; a relative regression margin alone would let a row creep back over a bar it was cut under. `ripr-swarm` (11 s, 720 MB warm check) and `ripr-swarm-2026-10` (60 s, 1,200 MB warm check; 300 s, 2,048 MB cold pilot) carry ratchet ceilings set just above measured values, not goals; the ratchet goals for this repository (not the global metric targets) are a 10 s, 768 MB warm check and a 60 s cold pilot, and a PR that earns a gain lowers them. `pandas-python` and `django-python` carry a 2000 ms `speed.warm_check_ms` and a 512 MiB `speed.warm_check_peak_rss_mb` ceiling (#10914).

Entries may set `language` (`rust` when absent; `python`, `typescript` or `perl`), which the report carries on each repository row so a non-Rust edit is its own population. `click-python` (small), `poetry-python` (larger), `pandas-python` (about 1500 `.py` files and 23k tests, the large-workspace row from #10750) and `django-python` (2,937 `.py` files, a 27-file edit) pin single-parent commits that edit Python and its test; all four complete under `--mode draft`. The editor-refresh samples stay `not_measured` for them, because that instrument opens a changed Rust file. Django fits under the 4,000-file Python workspace cap since #10468. `defu-typescript` pins a single-parent TypeScript edit and completes. `ky-typescript` (about 100 files) pins a single-parent edit to `source/utils/merge.ts` and its test and its warm `ripr check --base HEAD~1 --format json --mode draft` completes with findings on that diff, since the partial-extraction disclosure is scoped to test files that can reach the diff (#10436); other typed limitations can still make a different diff partial, and it has no changed Rust file, so its editor-refresh samples stay `not_measured`. `h3-typescript` pins a single-parent edit to `src/tracing.ts` and its test (a Vitest suite repository) and completes with findings now that links to non-source files (#10614) and `describe.skipIf/runIf` suites (#10629) no longer make it partial. `execa-typescript` pins a single-parent JavaScript edit (`lib/transform/generator.js` and its ava test), which the same adapter analyzes, and completes with findings; the commits that were partial there were partial only because `.d.ts` files were parsed as ordinary TypeScript (#10812). `destr-typescript` pins a single-parent edit to `src/index.ts` and its Vitest test and completes with findings. `zod-typescript` pins a single-parent edit to `packages/zod/src/v4/core/schemas.ts` and its union test and completes with findings now that a tooling directory alias (#10836) and text that only mentions the aliased path (#10901) no longer count as skipped links; other zod commits can still show typed limitations such as conditional assertion credit, so only the pinned diff is claimed. `valibot-typescript` pins a single-parent source-only edit to six object-schema files under `library/` (no test changes) and completes with findings; it stresses the workspace package table (#10943) and, with `library/` below the root, nested detection (#10941). `remeda-typescript` pins a single-parent edit to `packages/remeda/src/funnel.ts` and its test and completes with findings; without a `ripr.toml` only nested detection (#10941) selects the adapter for its `packages/remeda` layout, and its latest upstream commits are over the 2,000-line TypeScript diff budget, so only the pinned diff is claimed. `hono-typescript` pins a single-parent edit to `src/middleware/serve-static/index.ts` and its test and completes with five findings (about 3.7 s cold and 0.6 s warm on a release build of f7d3a66); it stresses reach scoping of the test-extraction disclosure against nested tsconfig `extends`/`references`, a lint rule named `no-this-alias` in the vite config, and a package self-import (#10954), and other hono commits are still partial when the diff reaches the unindexed `src/jsx/dom` tests, so only the pinned diff is claimed. `vscode-typescript` pins a three-file edit in `src/vs/platform/agentHost` in a 5,328-file workspace (#11676). Its pinned diff is `partial_with_limitations` from ten typed `language_scope_unsupported` limitations (unindexed test shapes, files refused by the TypeScript read caps, read-budget exhaustion), so the row declares `expected_partial = "language_scope_unsupported"` like `typescript-compiler` (#12743). `typescript-compiler` pins a diff to the TypeScript compiler's own repository. The pinned diff no longer reaches the 20,000-entry workspace-walk cap (the baseline prune of #11984), but its analysis is `partial_with_limitations`: three typed `language_scope_unsupported` limitations (a skipped generated baseline, unindexed test shapes and an unparseable test fixture). The row declares `expected_partial = "language_scope_unsupported"`, so a warm-check sample is admitted only when the outcome is that typed partial result and every limitation is of that kind; a complete result, or any other limitation beside it, fails the row (#12052). `expected_partial` may also name a static limit (`typescript_workspace_discovery_truncated`), which additionally needs its typed cause (`diff_scope_oversized`) and a finding that names the limit. The admitted sample reads as an expected partial outcome in its detail and is never scanned for contradictions, so the row's contradiction sample is `not_measured` with that reason: the scan is outside the row's declared scope, not a measurement that stopped short, and a new expected-partial row is therefore not a lost completion (#10809). A contradiction the pilot scan finds on such a row, an unadmitted warm run, or any other unscanned document keeps the sample `incomplete`, so it still fails a new row closed. `expected_partial` is the only way a partial analysis enters the speed population. Perl is blocked on its adapter and exporter not being available to the scoreboard's binary (#10338).
### Git setup for corpus runs

Corpus preparation requires Git 2.45 or later for the global
`--no-lazy-fetch` option. This option prevents Git from fetching missing
objects on demand. The separate
[source-promotion preflight](../../docs/SOURCE_PROMOTION_PREFLIGHT.md) requires
Git 2.38 or later for `merge-tree --write-tree`.

The scoreboard resolves `git` from its process's `PATH`. From the repository
root, replace the example directory with the directory that contains an
installed Git 2.45+ executable. The subshell selects it for this run and
starts the scoreboard only if the capability probe succeeds.

```bash
(
  git_bin_dir="/absolute/path/to/git-bin"
  git_bin_dir=$(CDPATH= cd -P -- "$git_bin_dir" && pwd -P) || exit
  export PATH="$git_bin_dir:$PATH"
  test "$(command -v git)" = "${git_bin_dir%/}/git" &&
    git --version &&
    git --no-lazy-fetch status --porcelain --untracked-files=no &&
    cargo xtask dx-scoreboard --boards speed
)
```

Checkouts live under `target/ripr/dx-scoreboard/corpus/`. The example uses
existing checkouts. With the same Git selection, add `--clone` to opt in to
cloning and fetching the corpus.

```bash
cargo xtask dx-scoreboard --clone                  # all boards, light corpus
cargo xtask dx-scoreboard --clone --include-heavy  # what the nightly runs
cargo xtask dx-scoreboard --boards ci,paste        # seconds, no corpus
```

`--ripr-bin <path>` measures an existing binary; otherwise the command builds
release ripr first, because developers run release builds.

### Size tiers and memory budgets

`[[size_tier]]` tables in `scoreboards.toml` give each repository-size tier
its warm-check peak-memory bar from the release ladder (docs/METRICS.md, R1).
A corpus entry names its tier in `size_tier`; the tier bar becomes that
entry's hard `speed.warm_check_peak_rss_mb` ceiling unless the entry sets its
own, and `--gate` enforces it like any other ceiling. The report carries
`size_tier` on each repository row.

| Tier | Bar | Source |
|---|---|---|
| `small` (Rust, up to 800 files) | 150 MB | ladder: under 150 MB for 100 to 800 Rust files |
| `medium` (Rust, about 800 to 3,000 files) | 1,024 MB | ladder hard cap; no tighter bar is accepted yet |
| `large` (Rust, more than 3,000 files) | 1,024 MB | ladder hard cap; no tighter bar is accepted yet |
| `python_ts` (Python/TypeScript) | 512 MB | ladder: under 512 MB for 3,000-file Python/TypeScript repositories |

An explicit ceiling tighter than its bar stands. One looser than the bar is a
ratchet toward it and must carry a `memory_ratchet` note with the current
ceiling and a `YYYY-MM-DD` date; a note on a row that meets its bar is
refused as stale. File counts are approximate descriptions of the pinned
trees. Current ratchets, all to be lowered in the PR that earns the gain and
never raised:

| Row | Tier | Ceiling now | Ladder bar | Set |
|---|---|---|---|---|
| `ripr-swarm-2026-10` | `medium` | 1,200 MB | 1,024 MB | 2026-11-15 |

The two heavy TypeScript rows now meet the `python_ts` memory bar. Seven
GitHub-hosted four-core nightlies from [December 5](https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47493484188)
through [December 11, 2026](https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/48736103719)
provided the following warm-check measurements (#12052). Each maximum
covers the seven runs independently. Both rows still exceed the 2 s target.

| Row | Slowest p50 | Time ceiling | Highest peak RSS | Memory ceiling |
|---|---:|---:|---:|---:|
| `vscode-typescript` | 5.84 s | 7.5 s | 422 MiB | 512 MiB |
| `typescript-compiler` | 3.66 s | 5 s | 197 MiB | 256 MiB |

`bevy`, `deno` and `polars` (heavy, `large` tier) came from the 2026-11-08 robustness sweep (shallow clones, 15-file edits, peak RSS at most 525 MB; warm check 18 s, 32 s and 26 s; cold pilot 275 s, 73 s and 275 s). Their memory ceilings (700 MB) sit under the 1,024 MB large-tier bar, so none carries a `memory_ratchet` note, and the latency ceilings are ratchets about 30% above those measurements. The sweep's edits were synthetic; the rows pin a real upstream commit that edits several Rust files instead. The pilot stopping at exactly 275 s on bevy and polars is a suspected pilot-analysis-budget cut with a partial summary, **not verified**. A partial pilot is recorded as an incomplete sample, never a value, so a ceilinged pilot metric on those rows fails the gate until the pilot completes; the cold-pilot sample detail names the summary's `reason` (for example `timeout`) beside its `status`, so the first measured run shows whether the cut was a budget.

Latency is not tiered: the ladder's 1 s p50 and 3 s p95 apply up to about
1,000 Rust files and are the targets of `speed.warm_check_p50_ms` and
`speed.warm_check_p95_ms`; rows above that size are held by their per-row
latency ceilings until a bar is accepted. Today's measured position against
those bars is in docs/METRICS.md.

## How each instrument works

Corpus measurements use a private checkout of the pinned commit in run-owned
scratch. Untracked and ignored files in the cached corpus checkout are not
copied into that checkout; the cached working tree and generated files are
left in place. The private checkout must contain the pinned commit, its
effective base, and their tree objects; preparation failures are reported as
instrument failures. The scratch checkout is removed after the run.
New `--clone` corpus caches include full Git objects; this costs more network
and disk space than a blob-filtered clone. If an existing partial cache lacks
objects for the selected pin or base, `--clone` allows an unfiltered refetch;
without it the instrument fails instead of fetching missing objects.
An unsupported `--no-lazy-fetch` option fails preparation with the Git error.

### Terminal evidence after cleanup

Measured corpus rows add `terminal_evidence` (diagnostic schema `1`) without
changing the v1 metric schema, admission rules, targets or gate decisions.
It records the binary SHA-256 observed before pilot, root-identity SHA-256,
base and requested modes, followed by ordered pilot, check warm-up and measured
check invocations. Array position is the invocation ordinal. LSP sessions are
not included in this invocation list; their existing metric details remain.

Each invocation distinguishes completed capture, failed exit, termination,
deadline, launch/capture failure and not-run. Analysis completeness is separate:
an exit-zero pilot with `status: partial` stays partial, with its `timeout`
reason and spent timeout retained in both the diagnostic projection and sample
detail. An expected partial check remains named `expected_partial`, not complete.
Check finding counts come from the existing admission result, so zero is visible
and a missing count is not invented as zero. The list retains intended but unstarted measured slots; it fabricates no streams
or resource observations for them or for launch failure.

Only bounded producer diagnostics survive scratch deletion: the pilot's
status/reason/budget projection, up to 16 short authenticated phase rows per
invocation, and the existing authenticated CPU/RSS receipt through the shared
receipt parser. Unknown strings are withheld rather than copied. The first 16 authenticated
lines of at most 512 bytes are considered before vocabulary filtering; a 17th
line is lookahead only. Unknown or malformed rows consume that inspection budget.
`phase_lines_considered` and `phase_rows_withheld` expose filtering loss, while
`phase_limit_reached` reports lookahead beyond the cap. Overlong lines are skipped.
This is a bounded subset, not a complete phase inventory. The diff phases use
production names `diff_admission_query` / `diff_admit_dependents` and numeric
`core_files_` / `main_files_` status suffixes. The CLI's existing 50-sample limit bounds a row to 52 pilot/check
records. Diagnostics use the producer's existing trace switch and token; they
do not add another resource collector. An unavailable resource observation stays
unavailable. Binary hashing requires a readable regular file no larger than
256 MiB; otherwise its identity is explicitly unavailable without changing
metric admission. The binary hash is an observation, not a freeze or race
guarantee.

Arbitrary stdout/stderr, configuration/environment contents, source text and
credentials are not copied into the report. Stream byte counts and SHA-256
identities are retained with `retention: digests_only`; those fields are **not**
references to recoverable raw bytes. They identify the lossily decoded UTF-8 text
that the shared capture reader returns (`identity: lossy_utf8_decoded`), so a
stream with invalid bytes is counted after replacement-character decoding, not
as the emitted bytes. Only the listed pilot-summary fields are
retained, not its full packet. Older reports without this additive diagnostic
object remain valid. No old measurement is relabeled by this change.

### Measurements

- **Cold pilot.** Fresh `RIPR_CACHE_DIR`, no `target/ripr` in the checkout,
  then the exact invocation the generated CI workflow runs:
  `ripr pilot --root <repo> --out <dir> --mode ready --max-seams 5`. The
  sample counts only when pilot exits 0 and `pilot-summary.json` says
  `complete`; otherwise it is `incomplete` and cannot meet its target.
- **Warm check.** `ripr check --root <repo> --base HEAD~1 --format json` once
  on the cache pilot left behind as a warm-up, then `--samples N` measured runs
  (default 3, at most 50; the cold pilot stays one run). All runs set
  `RIPR_CHECK_FINDINGS_BYTES=0`: the contradiction scan reads every finding,
  and a byte-bounded prefix would make a large-diff row `incomplete`. The
  series gives `speed.warm_check_p50_ms` and `speed.warm_check_p95_ms`,
  nearest-rank over the measured runs (value at rank `ceil(p/100 * N)` of the
  ascending series). With fewer than 20 samples the p95 rank is N, so **p95 is
  the maximum**; the sample detail says so and lists the sorted series. The
  original `speed.warm_check_ms` is kept as the p50 under its old id so
  existing ceilings and baselines keep their meaning (its target stays the
  earlier 2 s proposal; the ladder bars are 1 s p50 and 3 s p95 on the new
  ids). Every run must be admitted for the intended subject; one rejected,
  failed or timed-out run ends the series and makes all warm-check metrics of
  that row `incomplete`, so a fast median cannot hide a bad run. The first
  run's document feeds the contradiction scan. Baselines taken before this
  change hold a single-sample `speed.warm_check_ms`; the two new ids are
  absent from them and read as "absent from baseline" until a nightly refresh.
- **Peak memory.** `VmHWM` from `/proc/<pid>/status`, sampled in the same
  10 ms loop that enforces the deadline. Linux only; a lower bound. For the
  warm check, `speed.warm_check_peak_rss_mb` is the maximum over the measured
  samples (the warm-up is not a sample).
- **Workflow size.** `ripr init --root <tiny crate> --ci github`, then the
  line count of `.github/workflows/ripr.yml`. The source-build flag is 1 only
  when `cargo install ripr` is the workflow's sole route; a fallback behind a
  prebuilt release download does not count.
- **False clean on bad input.** Twelve commands pointed at a repository that
  does not exist, run from an unrelated directory. Each should exit nonzero.
- **Self-contradictions.** Rules over the pilot `repo-exposure.json` and the
  warm check JSON:
  - `R1` a seam says reach is `no` while it lists a related test whose
    relation establishes reach (proximity-only relations are listed beside
    `reach: no` by design), or a listed window that cannot be fully inspected;
  - `R2` a finding is `no_static_path` while it lists related tests;
  - `R3` a finding's evidence says related tests were found while it lists
    none.
- **Paste safety.** A two-commit fixture crate at a path containing a space,
  `$(touch PWNED)`, an apostrophe and double quotes. `check`, `check
  --format human-full`, `pilot`, `first-pr` and `doctor` run against it from
  another directory. Every printed `ripr <command> … --option …` line (plain
  lines, backtick spans, bash fences; PowerShell forms skipped) is replayed
  under bash with `ripr` replaced by an argv recorder. A line is **unsafe** if
  bash rejects it, the canary file appears, or the root reaches ripr split or
  rewritten. It is **unbound** if it runs but neither passes the root nor
  changes into it.

## Ingesting other harnesses

The scripted first-run journey, the install harness and the mutation spot-check measure their
metrics elsewhere and hand them over with `--ingest <file>`:

```json
{
  "schema_version": "ripr-dx-scoreboard-input-v1",
  "source": "first-run",
  "evidence": "link or path to the run",
  "metrics": [
    {"id": "first_run.friction_events", "value": 3},
    {"id": "first_run.time_to_first_useful_result_s", "value": 412, "repo": "serde", "completed": true}
  ]
}
```

`source` must match the metric's `ingest:<source>` in `scoreboards.toml`, so
an ingest file cannot overwrite a number this command measures. `completed:
false` records a journey that never reached a useful result.

These native receipts are also accepted as-is:

- `first_run.v1` from the scripted first-run harness: time to first useful
  result (install step plus steps through the first successful `check`; not
  emitted when no install step was timed), friction events, and `*_unknown`
  verdicts.
- `first_run_row.v1` JSON Lines (one row per case, step and metric) from the
  first-run walk. Its gates map onto scoreboard metrics: nonzero `exit` rows
  are failed steps; `secs`, `stdout_lines` and `workflow_lines` rows over
  their own `budget` are over-budget steps; `friction_count` sums to friction
  events and any rise regresses; a missing `exit` row counts as a failed step;
  walk seconds per crate regress above 1.5x the same crate's baseline plus
  0.5 s (applied to each crate's total, not to every step). Malformed rows
  reject the file instead of counting as zero.
  `verdict` rows feed the `*_unknown` count, which is `review_on_change`: a
  changed verdict list is printed under "For review" and never fails the gate.
- `ripr-mutation-spot-check-v2` from the mutation spot-check: the agreement
  rate of the `claims_discriminator` and `claims_no_discriminator` families
  over `canonical_precise` records (operator mutants joined by `seam_id` or
  span containment to a predicate or return seam), join coverage as
  `canonical_precise` over every runtime record, recall of missed as the
  `ungripped` (strict) and flagged-or-unknown shares of runtime-missed
  mutants, and the no-seam share of every recorded mutant — each generated
  from the receipt's `recall_of_missed` and `seam_coverage` counts, never
  hand-derived (#12900). The strict `ungripped` recall is informational
  only: it carries no target bar (`target = 0`, regression floor only),
  because a strict ungripped flag is a stronger claim than flagging a gap
  or an honest unknown. The 0.8 recall target belongs only to
  `trust.mutation_recall_flagged_or_unknown`. These compare static claims
  with real mutation outcomes on a sample; they are evidence about ripr's
  calibration, not a mutation result for the corpus. A
  `ripr-mutation-spot-check-v1` receipt is refused: its `seam_precise`
  operator-text pairings are a different population. For the same reason a
  baseline row whose samples were not ingested from a v2 receipt is reported
  as not comparable instead of gating a v2 value against it. The committed
  baseline has no measured value for these rows yet.
  These rates pool every repository in the receipt, so each row's evidence
  ends with its population as one JSON array: every repository's name,
  checkout revision, cargo-mutants version, `mutant_set_sha256` (a digest of
  the sorted mutant names, so selection arguments count even when unrecorded),
  `cargo_mutants_args` and `mutant_timeout_secs` (both `null` for a supplied
  `mutants.out`, whose run settings the harness cannot see; a shorter timeout
  turns slow caught mutants into unscoreable timeouts). The gate compares a row only against a
  baseline over the same population; a swapped repository, a moved revision,
  a different mutant set, timeout or cargo-mutants run reports "not
  comparable" with both populations, because the pooled rate can move with
  no verdict changing. Repository order does not matter. A population with an
  unrecorded (`null`) cargo-mutants version is never comparable, even to
  another unrecorded one, because it could hide an instrument change. A
  receipt repository without a name, revision or mutant-set digest, or with
  non-string arguments, an empty or non-string version, or a timeout that is
  not a positive integer, is refused.
  The receipt also carries the precision of `ripr pilot`'s top ten
  recommendations per repository (a recommendation is confirmed when a mutant
  on its line, or else in its function's body, was missed).
- `ripr-rust-corpus-smoke-v1` from `cargo xtask rust-corpus smoke`: per
  repository, `corpus.not_analyzed` (0 when the run reached `analyzed`, 1 when
  it failed closed, timed out or broke) and `corpus.check_ms` (the time of an
  analyzed run; any other run's time is incomplete). A repository the smoke
  could not run (`not_fetched`, `spawn_failed`) is incomplete on every
  metric, so against a baseline that analyzed it the gate reports lost
  completion rather than a pass.
- `ripr-pilot-ranking-v1` from `cargo xtask pilot-ranking score`: the
  pooled `ranking` rows, tagged with the corpus version as their repository so
  a baseline from another corpus version is uncompared. A run that could not fetch or score one of the
  pinned crates, or scored only a `--repo` subset, marks every row incomplete, so the gate reports lost
  completion instead of comparing a different population.

### The ranking lane

The `agent` board has no nightly lane, because the agent-as-user harness needs an agent. The committed receipt is gated instead: the xtask test `committed_agent_receipt_does_not_regress_the_agent_baseline` ingests `metrics/public-proof/agent-as-user.json` against `metrics/dx-scoreboard/agent-baseline.json` (same `--baseline`/gate comparison), and `agent_gate_fails_the_receipt_from_before_the_rerun` keeps the 2026-10-04 receipt as the negative control. After a rerun that improves a metric, rebuild the baseline with `cargo xtask dx-scoreboard --boards agent --ingest metrics/public-proof/agent-as-user.json` and copy `target/ripr/reports/dx-scoreboard.json` to `metrics/dx-scoreboard/agent-baseline.json`. A rerun is one run per target with different agents, so the margins (the larger of 25 percent of the baseline and 3 steps for commands and tool steps; no allowance for weak findings or white-box tests) absorb run-to-run variation. The receipt also carries scripted measurements (#11816): bytes the first `ripr check` writes in the human, `--format agent` and `--json` formats per target (`--format agent` may grow by the larger of 10 percent and 300 bytes), and the gaps `--format agent` names on the unfixed gap commit (no fall allowed). The test also fails when the receipt stops reporting a metric or a repository the baseline measured, because the generic gate lists missing evidence as uncompared and passes it.

`.github/workflows/pilot-ranking.yml` runs nightly and on demand. It scores
against committed labels. To reproduce the ranking check locally:

```bash
cargo xtask pilot-ranking fetch --allow-network
cargo xtask pilot-ranking score --ripr target/release/ripr
cargo xtask dx-scoreboard --boards ranking --ingest target/ripr/reports/pilot-ranking.json \
  --baseline metrics/dx-scoreboard/pilot-ranking-baseline.json --gate --strict-completeness
```

The ranking gate is advisory and compares pooled counts and rates with the
committed baseline. Missing, partial or uncompared ranking evidence fails this
lane. A below-target result with complete evidence still uses the existing
regression rules. The refuted counts (`ranking.pilot_refuted_top5` and
`ranking.pilot_refuted_top10`) set `pick_growth_allowance` in
`scoreboards.toml`: besides their zero worsening margin they may rise by the
number of picks the run admitted beyond the baseline's, read from the
`refuted of N picks` evidence of both rows. A bigger judged set adds picks of
every verdict, so an absolute count alone turned the lane red on growth that
improved precision (#7167; #8572 added three refuted picks, #8940 re-blessed
the baseline, and a pull request whose merge ref predated that baseline
still failed on the old counts). At a flat or smaller pick count the margin is
zero, so one flipped or newly refuted pick still fails; precision, scored
share, distinct-function share and pick count keep their own floors and judge
the mix of the added picks. A baseline without the pick count (hand-written or
legacy evidence) gets no margin. With several repository samples, each
repository's own verdict decides these two rows (an unchanged repository does
not revoke another's margin). The rule is RIPR-SPEC-0281. The baseline schema is unchanged. The margin
is not a pick-level join: it cannot say which picks are new or whether a
matched pick changed verdict, so a refuted pick that arrives with growth passes
this row when precision holds. A matched-set comparison needs the baseline to
record each pick's identity (repository pin, file, line, owner, tier and
verdict) and the answer-key caveats of #6696 and #6913 resolved first.

### The corpus lane

`.github/workflows/rust-corpus.yml` runs the fast tier on demand and the full
tier nightly, then gates the receipt against
`metrics/dx-scoreboard/corpus-<tier>-baseline.json`:

```bash
cargo xtask rust-corpus fetch --allow-network --tier fast
cargo xtask rust-corpus smoke --tier fast --ripr target/release/ripr
cargo xtask dx-scoreboard --boards corpus \
  --ingest target/ripr/reports/rust-corpus-smoke.json \
  --baseline metrics/dx-scoreboard/corpus-fast-baseline.json --gate
```

A repository that analyzed in the baseline and now fails closed or times out
fails the lane; one that failed closed in both does not. To accept a changed
status (a manifest re-pin, or a fail-closed refusal that is now intended),
replace the baseline with the new `dx-scoreboard.json` in the same PR, which
puts the change in front of a reviewer.

## Partial measurements

A numeric metric with `partial: true` has intended samples that were not
measured. Its existing `status` still describes the measured values, and its
number remains the worst observed sample. The rollup and each board's counts
place otherwise-qualifying partial metrics in `partial`, separate from
`meets_target`; a board with only those metrics reads `partial`, not fully met
or unmeasured. Below-target and failed metrics retain their own counts and
status, with partial coverage disclosed beside the metric.

The Markdown summary adds a Partial column when qualifying partial metrics
exist. The public proof page preserves the same distinction using the evidence
source that supplies each bar, including a lane baseline. Independently derived
evidence does not inherit the partial flag of an unused scoreboard row.

The optional metric flag remains compatible with older receipts, and the new
`partial` count is additive in the v1 report. Renderers treat absent flags and
counts as false and zero. Reports without partial measurements keep their
existing Markdown layout. Coverage disclosure does not change a target,
regression comparison, or gate decision.

## Targets versus the regression gate

A **target** is the bar a developer would feel. Missing it is a gap to close
and never fails the command.

The **gate** (`--gate --baseline <earlier dx-scoreboard.json>`) fails when a
metric, or any repository's own sample of it, is worse than the baseline by
more than `max(regression_pct% of baseline, regression_floor)` (their sum for
`regression_additive` metrics), when a repository stops completing, or when
an instrument breaks. The worst value is compared over the repositories both
reports measured, so a repository new to the corpus is listed as "not in
baseline" instead of failing the gate; one that does not complete still fails.
A repository that completes again after an incomplete baseline sample has no
value to compare, so it is listed as "completed again" and left out of the
compared worst.

For a lost completion, the JSON gate entry gives the reason and omits the
aggregate `baseline`, `current` and `allowed_worsening` fields. The Markdown
baseline cell names the same failure. If a matched repository also exceeded
its own allowance, both formats retain that repository's compared values and
allowance. Runner-dependent values require matching runner classes.

If a regression between common-case rates is smaller than the report's
four-decimal precision and the displayed rates coincide, the gate gives the
two fractions and their allowance. The Markdown table shows the same counts.

Built-in measured per-repository metrics pair numeric samples only when the
retained `corpus` entries agree on URL, full head SHA, effective base,
language and `expected_partial` (#13177). The producer records `HEAD~1`
explicitly when no base SHA is configured; that recipe is bound to the exact
head. It also records an explicit `null` when only complete analysis is admitted.
A changed pin or scope under the same display ID is not a speed trend.
Missing, malformed or duplicate identity is excluded from the common subset,
including legacy reports that lack these fields. JSON and Markdown name each
excluded repository and reason, even when another unchanged repository still
compares. The current measurements and target status remain visible.

Incomplete measurements still fail independently when a repository stopped
completing. An incomplete baseline sample only excuses an already incomplete
row when its workload identity matches; unknown or changed identity cannot
hide a current failure. Absolute ceilings remain independent of baseline
comparability. Ingested per-repository sources keep their own population
contracts. These fields establish workload and scope, not sampling-method
equivalence; the repeated-warm measurement work in #13076 owns that separate
contract. No baseline is rewritten or accepted by this check.

A passing gate is named honestly. When the missing-evidence counts the
headline prints — `not_measured` plus the not-compared list — exceed half
of the selected metrics, the gate status is `pass_with_gaps` instead of
plain `pass`, and the headline rollup (in the Markdown report, on the
console, and as `gate.counts` in the JSON) prints the meets-target,
below-target, not-measured, failed and not-compared counts.
`pass_with_gaps` still exits zero; only `fail` exits nonzero, because the
gate judges regressions, not completeness. The committed baseline, for
example, records 37 `not_measured` and 17 uncompared of 66 metrics, so a
run matching it would headline `pass_with_gaps`, not `pass`.
Metrics the baseline measured that a run cannot compare, such as ingested
metrics without a receipt, are listed as not compared. One exception: when
every selected metric has no value this run and nothing comparable (as
when an ingest board runs without
any receipt), the gate fails and names the board in
`gate.zero_evidence_boards` — a pass on zero measured evidence would be a
false pass. A measured-but-incomparable metric (runner class, population,
or grain mismatch) still only lists as not compared. Wall-time and memory
metrics compare only against a baseline from the
same runner class: host, OS, architecture, CPU count and, on Linux, the CPU
model from `/proc/cpuinfo` (for example
`github-hosted-linux-x86_64-4cpu-amd-epyc-7763-64-core-processor`), or
`RIPR_DX_RUNNER_CLASS` when set. Hosted runners with the same CPU count use
more than one CPU model, and wall time on identical code differed by about
1.7x between runs, so the model is part of the key. Counts and line totals
compare across runners.

The nine built-in measured speed metrics also require the same recorded build
compiler. The additive `rustc` report field binds its release, full compiler
commit, compiler host and LLVM version; the Markdown header prints that identity.
It describes the compiler that built the measured binary, independently of the
source MSRV declared by `rust-version`.

The default path always invokes Cargo to check freshness and obtains the binary
from its `compiler-artifact` message. It joins that package's compiler record
from `build-script-executed` and requires successful build completion. The build
script observes Cargo's resolved `RUSTC`, including configuration overrides;
Cargo retains that record when it reuses an up-to-date artifact. The build keeps
the dependency graph locked and uses the shared tool-build timeout (15 minutes,
overridable with `RIPR_TOOL_BUILD_TIMEOUT_SECS`) independently of the measurement
timeout. It uses the shared subprocess capture owner with the native Cargo
adapter's 8 MiB stdout and 1 MiB stderr budgets. Invalid or
incomplete artifact/completion evidence refuses the measurement; unavailable
compiler evidence alone leaves the compiler identity unrecorded.
This does not require clearing caches or rebuilding otherwise-fresh code.

An explicit `--ripr-bin`, a missing or malformed compiler record, or ambiguous
compiler evidence leaves the identity unrecorded. The current `rustc` on `PATH`
cannot establish how another binary was built. Legacy reports remain readable
under scoreboard v1, but absent identities never compare, including with each
other. Compiler changes or unavailable identities list measured speed as
uncompared; current values and target judgments remain visible. Completion
loss, failed instruments and hard ceilings still fail independently. Ingested
metrics retain their producer-specific comparison contracts. Historical
baselines are not stamped with today's compiler; a new comparable baseline
requires a new measured report and the usual review.

`metrics/dx-scoreboard/baseline.json` is the committed baseline. To move it,
commit a newer report after reviewing why the numbers changed. A baseline
recorded on one runner class leaves speed metrics uncompared on another; the
report says so instead of passing them.

The four original Rust workload identities in the scoreboard baseline come from
the [hosted analyzer's pinned config](https://github.com/EffortlessMetrics/ripr-swarm/blob/10e56371911a4e6ef8020fbcd7e5f2692fc9b7f1/benchmarks/dx_scoreboard/scoreboards.toml#L24-L53).
Its warm check used `HEAD~1` for each pin. Here `expected_partial: null` records
the absence of a declared partial policy. That producer accepted exit-zero,
parseable check JSON. Its retained measurements predate today's typed outcome
checks. The committed-inventory test verifies measured identities against the
configured workloads before a baseline change can land.
They also record no build compiler, so measured speed samples stay uncompared
against this baseline until a nightly records one.

The scoreboard and fast-corpus baselines are reports from hosted runs on
`github-hosted-linux-x86_64-4cpu-amd-epyc-7763-64-core-processor`, the model
most hosted runs drew. Two EPYC 7763 runs of the same ripr code stayed within
5.2% of each other on every speed and memory sample (margins are 15% for
memory and 25% for time), and fast-corpus check times moved at most 14 ms. The
full-corpus job drew a different model on each of three runs (EPYC 9V74, Xeon
6973P, Xeon Platinum 8370C), so its baseline is the latest of those and its
check times compare only when that model recurs. A nightly that lands on
another model still gates counts and completion; its wall-time and memory
rows read "runner class differs". The nightly passes no `--ingest`, so the
scoreboard baseline holds no mutation spot-check or first-run values; a local
run that ingests those reports leaves them uncompared. To re-record, take the
`dx-scoreboard.json` printed in the lane's log group or uploaded artifact.

The nightly `.github/workflows/dx-scoreboard.yml` runs the full corpus with
the gate and uploads the report as an artifact.

The `first_run` board is measured by `.github/workflows/first-run-install.yml`,
which runs nightly and on demand (never on a pull request). On Linux x86-64 and
ARM64, macOS ARM64 and Intel, and Windows it does a cold `cargo install ripr
--locked` from crates.io, walks the first-run path, and ingests the receipt.
Each job gates against `metrics/dx-scoreboard/first-run-baseline.json`; install
seconds and other wall-time rows compare only against a same-runner baseline,
so non-Linux cells retain their platform rows without comparing them to the
ubuntu timing baseline.

The same workflow's `first-run-main` job walks the first-run crates with a ripr built from the checked-out commit and gates the verdict rows against `metrics/dx-scoreboard/first-run-main-baseline.json` (all three crates end `static_unknown` on a main build, the honest state recorded under #11519; the earlier 3 of 3 `exposed` was the old human legend read as a verdict). The verdict rows are therefore a recorded floor, not a regression guard: a crate cannot get worse than `static_unknown`. The gate still fails on exit codes, over-budget steps (including the 60-line `check` first view) and friction events; ratchet the verdict rows when #12981 and #11884 land. Wall-time rows in that baseline came from a local run and are skipped on `ubuntu-latest`; refresh the baseline with `cargo xtask first-run --ripr target/debug/ripr --out target/ripr/first-run-main`, then `cargo xtask dx-scoreboard --boards first_run --ingest target/ripr/first-run-main/first-run-rows.jsonl`, and copy `target/ripr/reports/dx-scoreboard.json` over the baseline when a verdict improves.

## Claim boundary

Numbers hold for the recorded revision, binary, runner class, and pinned
corpus. Targets are proposed bars, not product guarantees. Verdict metrics are
static and do not claim runtime mutation outcomes.

## Corpus-rate case populations

Verdict and oracle-rate samples carry `population` (`ripr-verdict-case-population-v1`):
`rate` and one entry per case with `case_id`, `definition_sha256`, `numerator`
and `denominator`. Dimensioned entries also carry the case's origin, truth,
outcome, abstention expectation, sorted classification tuple and sorted
RIPR-SPEC-0411 stop-reason tuple. Empty tuples are explicit observations;
a missing field is incomplete metadata, not an empty observation. Dimensioned
entries are written as one JSON object per line because they are generated
evidence; legacy undimensioned entries keep the original pretty layout.
Zero-eligible contributions remain in the evidence. The
corpus owner supplies the contributions; findings, rather than cases, supply
the contradiction-rate denominator. The producer validates corpus definitions,
actual retained-file pins, complete expected-row coverage and row/definition
agreement. It loads and hashes each corpus once for all selected rates.
Perl packet-provenance projections retain every case identity, with `0/0`
contributions from the other packet cohort. Unsupported or absent projections
fail explicitly; they do not manufacture zero rates.
The two `oracle_accuracy` projections use the corpus owner's oracle summary;
unlabeled cases retain `0/0` contributions. Case and row oracle labels must
agree, and the stored observations must reproduce the row through the oracle
owner's scoring rules. This checks committed records, without recovering
finding file/line identities or original JSON truncation counts.

The whole-corpus value still determines the absolute target status. Regression
compares fractions over cases with the same ID and scoring-definition hash in
both observations, using the existing margins with exact integer cross-products
and the parsed margins' shortest round-tripping decimal values,
so floating subtraction does not turn an exactly allowed change into regression. JSON
`baseline.common` records both fractions and case count; `new_cases`,
`removed_cases`, `changed_definitions`, `added` and `removed` report composition
separately. Slice comparisons are available only when every compared case has
complete dimension metadata. Origin, classification-cluster and stop-reason
cluster cohorts are anchored to baseline membership, so a case that improves
out of a cluster still counts in that fixed cohort's current denominator;
added and removed cases are reported in their own current or baseline slices.
Markdown names both the common-case comparison and the additions.
Missing, duplicate, inconsistent or incomparable population evidence enters
`gate.failed_comparisons` and fails `--gate`. It is not an unmeasured pass.
Spec-example coverage has its separate existing producer and floor contract.

Scoring identity includes corpus schema and projection policy, case/subject ID,
anchor, edit kind, diff bytes, truth state, ideal/acceptable verdicts, mutant
replacement/outcome semantics, and the subject origin, upstream pin and actual
retained-file hashes. Ordered sets are normalized.
Perl identities also include verified packet bytes, packet provenance and the
pinned fact producer. Other languages retain their original definition hashes.
Oracle-rate identities additionally bind the expected oracle kind, strength
and test selector. Oracle labels do not change verdict-rate identities.
Reasoning, spec citations,
labeling observations, replay commands, failing-test annotations, equivalence
reviews and `mutated_line` replay scaffolding are provenance rather than this
scoring identity. This hash does not assert full replay equivalence.

`testdata/7552-original-baseline-with-population.json` preserves the original
committed baseline with metadata-only evidence for its five Rust samples, from
revision
`10e56371911a4e6ef8020fbcd7e5f2692fc9b7f1`: corpus blob
`10b9f397e2c39f4f819b1f68659b5ff1dbf28675`, report blob
`0b038c45bb6b2fa25faf8708c57cf41e58522e6d`. Removing the two added sample fields
reconstructs the original baseline bytes (SHA256
`2df8bc3f48d6ec1384464d7baacfe8e31a24553dcfc019c6b4f9dfbacf667ea5`). All original
values, source details, revision and thresholds are preserved. #7552 enriched
the five original Rust operational samples with the same evidence and accepted
no refreshed values: a rate refresh needs its own policy decision and
attributable observation provenance. #7555 proposed a refresh and was held for
that decision. The later
`3961078c56b8c89258af56068fdf989f97b7d776` report has eight differing rows and is
not a replacement. Historical per-case contradiction denominators are absent
and were not reconstructed. Legacy TypeScript/Python observations lacked
attributable population evidence and failed comparison explicitly until
#8035 recorded them (below).

#7325 is that policy decision: the owner accepted the retained Rust abstention
rise, and the five Rust verdict-corpus entries of the operational baseline
now hold the trust-board observation at
`2af3f38a1de75ca48d5d84555a839d50710159b6` (false verdicts 29/477, false
actionable 26/236, abstention 177/477, false silent 0/241, false exposed
3/241). Each refreshed sample carries `population_provenance` with kind
`committed_expected_rows`, that revision, the `corpus.json` blob and the
`expected/rows` tree. The witness file above is unchanged; a test pins the
operational baseline to it in every other field, and the public-proof
scoreboard copy to the operational baseline byte for byte.

#8035 records the remaining thirteen trust comparisons at
`76651d1cdf9242b301c9ddf28c442838ccf73c59` with the same provenance shape,
approved in #8035: TypeScript false actionable 5/101, false exposed 0/68,
false silent 0/68; Python false actionable 0/35, false exposed 0/34, false
silent 0/34; Perl (producer packets) false verdict 8/27, false actionable
5/15, false exposed 3/12, false silent 0/12, abstention 8/27; and the Rust
corpus oracle accuracy 44/44 and overclaim rate 0/44. Each sample names its
language corpus `corpus.json` blob and `expected/rows` tree. No target or
threshold changed.

#10809 re-records four of the five Perl (producer packets) rows after the Perl
corpus grew from 27 to 54 packets and 36 case definitions changed, which left the
8/27 population with no unchanged common case: false verdict 1/54, false
actionable 0/28, false exposed 1/26 (the parked `perl-testmore-tier-far-from-boundary`
known-false row, #8979) and false silent 0/26, at
`ea5229fba660d284841b3954f73ca7948a88d0ea`. The aggregate rates are at or better than
the ones they replace, but this is a corpus migration with retained per-case
changes, not a regression-free acceptance: no case is unchanged across the
two populations, and four producer cases that read ideal in the old population
read abstained now (`perl-test2-format-entry-like`,
`perl-testexception-close-out-dies-ok`, `perl-testmore-points-cmp-ok-positive`,
`perl-testmore-round-cents-like`; the first three are `not_discriminated` and
the last is `partially_discriminated`). RIPR-SPEC-0235 rule 16 (broad oracle)
and rule 18 (null observable) cause them deliberately. Owner-delegated
disposition (2026-10-31, recorded on #10874): all four are accepted as correct
fail-closed abstentions, not false verdicts (each case's acceptable verdicts
are `gap` and `limited`, and `limited` is what they now read); the
producer-side matcher grading that would restore the `gap` on the first three
and the last remains tracked by #10897. The Perl
abstention row is deliberately not re-recorded: its rate
rose from 8/27 to 40/54 (derivation and per-case list in
`testdata/10809-perl-abstention-ea5229f.json`, rebuilt from the committed expected
rows at `ea5229f`) because the pinned producer emits only `file_proximity`
relations for files whose first package is a sibling (#10525), so recording it would
accept that regression. It keeps failing its comparison until #10525 lands or the
owner accepts the rise as #7325 did for Rust.

#10809 then re-records all five Perl (producer packets) rows at
`d94c7e285341bb6eeb247c57539c86e85f2ca49d` (corpus blob `bf8a9e2f`, rows tree
`890907d2`), byte-identical to the populations of nightly run 44478861915 at
`5b9c56a4`. The corpus re-pinned its `perl-ripr-facts` producer (#11451,
#11636 and later) and regenerated every packet; the producer pin is scoring
identity, so none of the 88 recorded cases kept its definition and all five
rows read "no eligible unchanged common cases". New values: false verdict
0/60, false actionable 0/30, false exposed 0/30, false silent 0/30, abstention
43/60. Over the 88 same-id cases the four false-verdict rates are equal or
better: `perl-testmore-tier-far-from-boundary`, the parked known-false
exposed row (#8979), now abstains under RIPR-SPEC-0235 rule 22. Abstention over
the 27 retained producer cases rises 8 to 16; the eight cases that moved
(`perl-test2-close-month-subtest`, rule 22; `perl-test2-withdraw-dies-like-message`,
`perl-testexception-freeze-class`, `perl-testexception-transfer-boundary-pair`,
`perl-testexception-withdraw-throws-message`, rule 16;
`perl-testmore-quote-is-deeply-total` and `perl-testmore-points-cmp-ok-positive`,
rule 18; and `perl-testmore-tier-far-from-boundary`) each move toward a
fail-closed abstention, none toward a wrong actionable verdict, and their
causes are attributed in `fixtures/perl-verdict-corpus/missed-credit.toml`
and #12764 (where emitting the missing observable was measured to create
false gaps). With #10525 closed, the abstention rise is accepted as a retained,
attributed fail-closed cost, as #7325 accepted the Rust rise: the row stays
`below_target` (0.7167 against 0.2) under #12764 and #10897, and the gate now
compares any further rise against 43/60 instead of failing every night on a
population that can never be compared.

`testdata/7552-rust-abstention.json` freezes committed expected records at
`6da363f9b630845d82d8a073c42429d90cd03732`, rather than executing the analyzer.
It pins the actual retained regression, 58/203 to 74/203 (+16/203, above the
unchanged 0.02 margin), separately from 55/162 added abstentions and the whole
129/365 value. It is a regression-test witness, not a new baseline. The repair
does not make that gate green or change analyzer classifications (#7553).

## Bounded resident sessions (#12906)

The opt-in resident-session instrument lives beside the existing scoreboard
instruments. It builds without the analyzer dependency graph and never builds,
downloads or installs the selected analyzer:

```sh
cargo run --locked -p xtask --no-default-features --features resident-session \
  --example resident_session -- /absolute/path/to/ripr /new/evidence/directory
```

Use an already qualified executable appropriate to the question. Its full
SHA-256 is recorded and checked again at completion. The evidence directory
must not exist. It retains the small generated Rust repository, cache directories,
per-operation resident/reference snapshots and `resident-session.json`.
A failed rehearsal exits nonzero and writes `status: failed`; it is not a
partial performance pass. Compare runs only with the same workload, fixture
file hashes, host class, effective analyzer/configuration and cache regime.

This first bounded slice requests explicit analysis on LSP and MCP. Each
resident process observes initial load, an unchanged request, a real predicate
edit, a test-only assertion edit, two returns to the initial source state,
process teardown/restart and one second of idle settling. A fresh server runs
against the identical saved state after each measured operation. Nonempty
initial subjects, internally bound current snapshots, complete small-fixture
lists and equal full semantic projections are required. MCP additionally reads
every selected item through snapshot-bound `ripr_get_gap` (at most 16). An
inline-detail omission must be recovered by that full-evidence read; any item
omission, other overflow or failed detail read refuses the measurement. Only independently
validated session-generation strings, the generation-sensitive complete-evidence
digest (after checking current status/list agreement), and the document pull
`resultId` token are normalized. Full raw snapshots remain in each operation
receipt; diagnostic payloads and canonical finding identities are compared. Both predicate and test-only edits must change semantic collections. Replaying
prior findings with the current response metadata must fail the same parity
check; a changed input hash alone cannot satisfy the negative control. No claim is made about
request cancellation, interrupted refresh supersession, didSave scheduling or
large-workspace residency; those remain #12906 follow-ons and the existing
implementation owners retain their work.

Linux `VmRSS` is sampled on the exact resident server PID at 20 ms intervals
while requests run and during a fixed 100 ms settling interval. Each row
retains raw samples, sample count, sampled operation peak and settled current
RSS in bytes. Initial-load and restart observations include initialization.
Request wall time and total observation wall time (including settling) are
separate fields; each row also reports its retained-RSS delta from the first. These are direct-process resident observations, not allocated
heap, lifetime `VmHWM`, CPU, or aggregate descendant memory. Between-sample
peaks can be missed. Reference processes are not sampled as resident work;
they reuse the surface's private disk cache and therefore warm that cache
between measured operations. The report does not call later operations cold.
No universal memory or latency guarantee is inferred from this tiny fixture.

The whole run has a fixed 180-second deadline, a 1 GiB direct-child RSS limit
and a 3 GiB host available-memory reserve. It refuses on unsupported platforms
or unavailable observations. These are instrument safety bounds, not product
budgets. Child groups are signaled and primary children reaped on exit; this
is not a claim about descendants that deliberately escape their group.

Run the measurement control without RIPR:

```sh
cargo run --locked -p xtask --no-default-features --features resident-session \
  --example resident_session -- --self-test
cargo test --locked -p xtask --no-default-features --features resident-session \
  --example resident_session
```

The control starts a separate synthetic measured child, records settled RSS,
then touches and retains 32 MiB in that same PID. The retained-growth evaluator
must reject it against a 16 MiB control threshold. Allocating memory in the
driver cannot satisfy this control. This proves the observer/control path,
not that a real RIPR session leaks or meets a memory target.

A second synthetic control starts an owned same-group grandchild inheriting
stdin/stdout, then exercises the actual `Session::finish` path. Within two
seconds the primary must be reaped, the grandchild terminal (absent or zombie,
not a descendant-reaping claim), and both pipe threads joined. A deliberately
wrong primary-only termination must fail that same predicate while the
still-live grandchild retains stdout; actual group cleanup then repairs it.
The control grandchild also has a five-second lifetime ceiling. This qualifies
only the instrument's owned same-group teardown path, not escaped descendants,
Windows containment, or analyzer cancellation.

The retained [three-run summary](testdata/12906-resident-session-rehearsal.json)
uses an exact-source Linux CI wheel payload without another analyzer build. All
54 operation/reference comparisons completed, including semantic changes in
both production and test-only edits. The summary retains per-operation memory
observations, fixture states, operation witnesses, source/binary digests and
negative-control results. The [complete sampled-memory receipt](https://github.com/EffortlessMetrics/ripr-swarm/blob/a1d031580d760b242e44ae3325ab170c6579cb90/benchmarks/dx_scoreboard/testdata/12906-resident-session-rehearsal.json)
is preserved unchanged at that commit, retained by the dedicated
`evidence/12906-resident-rehearsal-a1d03158` branch. Its SHA-256 is recorded in
the summary. This separates verbose raw evidence from the reviewable source
change; the instrument still writes every raw sample and full operation receipt.
These small-fixture observations qualify the instrument path only. They do
not add a scoreboard baseline or establish a memory/latency product budget.
