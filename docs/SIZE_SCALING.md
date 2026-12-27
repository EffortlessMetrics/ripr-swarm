# Size scaling gate

`cargo xtask size-scaling --binary <path>` runs `ripr check --diff` against one
exact `ripr` binary on generated files at one size, twice that, and four times
that, and fails when the cost of a file grows faster than its size (#10362). A
file that costs a minute is a hostile-input failure even when its output is
correct, and a quadratic term is invisible at the sizes real repositories use.
The TypeScript identifier-write and Python per-test copy fixed in #10330 and
#10359 were both found this way and both passed every functional check.

```bash
cargo build --release -p ripr
cargo xtask size-scaling --binary target/release/ripr
```

A nightly advisory lane (`.github/workflows/size-scaling.yml`) builds the release
binary and runs the gate at a 512 KiB base, so the largest step is 2 MiB; the
report is kept as the `size-scaling` artifact, which is the trend. It is not
part of the required PR workflow.

The gate runs on any host: it measures one binary, so the host only changes the
absolute times, and the report records the host it ran on as `host`
(`<os>-<arch>`). A Windows run of the same binary and the same sizes reaches the
same verdicts as the nightly's Linux run (#18780); the numbers are not
comparable with the trend artifact, because the trend is the nightly's.

Outputs: `target/ripr/reports/size-scaling.{json,md}`. The workspaces are owned
and disposable under `target/ripr/size-scaling/<pid>`; a run refuses to reuse an
existing root and fails if it cannot remove its own.

## Matrix

The twelve cells cover Rust, Python and TypeScript in production and test roles.
Each has a single-line and a multiline shape, except that Python test functions
need separate lines. The two multiline Python test cells distinguish tests
that never call the changed function (`python-test-lines`) from tests that
each assert an exact value from it (`python-test-lines-calls`, #21960).
After timing the latter, the harness checks for complete analysis, strong
exact-value rows from the large file, the expected total and one call relation
for each generated name, including tests outside the displayed table.

In each cell the large file
sits beside a small changed file, and the diff touches only the small one, so
the large file is read as an unchanged neighbour, as it would be in a real
repository. The test cells carry many tests per file, which is the shape that
hid both fixed terms. `--languages rust,python` narrows the run.

Every step is run from a private copy of the binary, and its sha256 is recorded
in the report as `binary_sha256`, so a rebuild during the run cannot change what
was measured.

## Decision

For each cell the judge takes the wall time at the three sizes and fails the
cell when:

- a step exits 0 or 1 but its JSON report has no finding for the small changed
  file, or a limitation names the large file (`not_analyzed`). A fast exit that
  never read the file is not a pass;
- any step reaches the three-minute deadline, ends on a signal, or exits
  with a code other than 0 or 1;
- the largest step takes longer than `--ceiling-secs` (default 60);
- the cost of the largest step over the smallest, measured from at least 250 ms,
  exceeds `--max-doubling-ratio` (default 2.45) raised to the number of
  doublings. Linear is 2.0, so four times the size may cost up to six times as
  much. The middle step has no verdict of its own: the endpoint ratio over 4x
  the size is less noisy than a single doubling.

A cell whose largest step finishes in under one second carries no growth
signal and passes. The thresholds are `Limits` in `size_scaling/judge.rs`, and
the judge is tested against synthetic linear, quadratic, over-ceiling and
incomplete series, and against a stub binary whose sleep grows with the square
of the input.

## What it does not claim

- Wall time only. Peak memory is not measured, so a term that is quadratic in
  memory but not in time passes (the Python case did both; memory needs its own
  instrument).
- One run per size. A noisy host can move one ratio; the allowance is slack
  and the cells at the edge of it are worth a rerun before a bug is filed.
- Debug and release builds give very different absolute numbers through the
  same ratio check. Only the ceiling is build-dependent; qualify with the
  release binary.
- Perl is not covered: `ripr` needs an external producer for it (#10364).
- It does not change product behavior, publish, or qualify a release.

## Warm-check A/B on ripr's own diffs (#10639)

The size cells are far smaller than a real large test file, and the
dx-scoreboard speed row goes uncompared when the baseline runner class differs
from the current one, which is the normal case. #10489 doubled the warm check of
this repository's own two-xtask-file diff (about 31 s to 64 s) and merged with
every required check green. `cargo xtask warm-ab` is the row that fails.

```bash
cargo xtask warm-ab --baseline <bin> --candidate <bin> --tree <checkout> --diff <file> --pin <id> [--control-slowdown <ratio>]
```

It copies both binaries, gives each its own `RIPR_CACHE_DIR`, runs one cold
check each to fill the caches, then `--runs` (default 3) warm checks alternating
baseline and candidate. Both binaries use the same host, with the baseline first
in each pair. Machine state and run order can still affect elapsed time. It fails when:

- the candidate's median warm time is more than `--max-ratio` (default 1.5) times
  the baseline's and the difference is over a 2 s noise floor;
- the candidate's median exceeds `--ceiling-secs` (default 300);
- a run times out (10 minutes), ends on a signal, exits with a code other than
  0 or 1, or prints a report that is not JSON or has no `findings` array;
- either binary reports no finding in any measured check (cold or warm) for
  the pinned diff, leaving the gate without a nonempty report from that side.

The report (`warm-ab-<pin>.{json,md}`) records both binaries' sha256, cold and
warm milliseconds, and each warm check's finding count and whole-stdout SHA-256
in its side's `warm_reports`, in time-sample order. The count is the length of
the emitted `findings` array. The check report's findings-array byte budget can
make that count smaller than the analysis total in `summary.findings`. `all_warm_reports_identical`
compares outputs within every timed pair. The v1 `findings_identical`, `findings`
and `findings_sha256` fields describe only the last warm check on each side.
The gate measures latency for the pinned input even when the builds return
different results. Identical output alone does not establish identical internal
work or explain a latency difference.

`--control-slowdown <ratio>` (above 1.0, at most 10.0) is the negative control
(#11876, #12244): after each candidate warm check the harness waits until the candidate's
recorded time is `ratio` times that run's paired baseline time, whether the
candidate was faster or slower and whether the pin takes two seconds or a minute.
It refuses a pin where the control would stay inside the noise floor (the pass
would not test the gate) or would run past the ceiling, and says so. A fixed sleep
crossed the limit only on the slow-baseline pins (5 s on a 1.9 s warm check is
4x; on a 57 s one it is 1.09x). The packet records `control_slowdown`, so a
control receipt cannot be mistaken for a measurement (the Markdown report says
so too), and no product code is touched. Never pass it in the nightly measurement.

The `warm-ab` gate runs on any host: it measures two binaries, so the host only
changes the absolute times, and the report names the host it ran on. A Windows
run of the same pair reaches the same verdict as the nightly's Linux run
(#18794); the numbers are not comparable with the nightly's, because the
nightly's are the trend.

The nightly `warm-ab` job in `size-scaling.yml` runs
`cargo xtask warm-ab --baseline-ref <ref> --candidate-ref <ref> --pins <id=commit,...> --external-pins <corpus ids>`,
which builds the candidate release binary at the run's commit and the baseline at
the newest first-parent commit before the job’s 24-hours-ago cutoff (`baseline_ref` and
`candidate_ref` override both for `workflow_dispatch`), makes a worktree and diff
for each pin, and runs the A/B on two pins, each a fixed commit of this repository whose tree and diff do not
drift with main, and on the external pins (#11876): `--external-pins rust-analyzer,tokio,servo` names entries of the
scoreboard corpus in `benchmarks/dx_scoreboard/scoreboards.toml`, each cloned at its pinned commit and timed on
the diff the scoreboard row measures (`base_sha` when set, else the commit's parent). An id the corpus does not
declare is an error, and a pin id may not be used by both lists:

| Pin | Commit | Shape |
|---|---|---|
| `xtask-tests` | `a58975de` | two `xtask` files including the 57,000-line `xtask/src/tests.rs`: tests times file size |
| `product-rust` | `af8136f7` | product Rust under `crates/ripr` |

The negative control is the pre-#10638 build as candidate against the post-#10638
build as baseline: it must fail the `xtask-tests` pin. Run locally on 2026-10-26 (release builds of `a58975de` and `3fa4ad28`, 4 cores, 3 warm runs each, interleaved): the pre-fix build as candidate failed at 2.17x (medians 24.4 s baseline, 52.9 s candidate), and with the roles swapped the fix passed at 0.46x. The judge also has a unit
test on the #10489 shape (about 31 s against about 64 s).

Not claimed: wall time only; a regression under the ratio or the noise floor
passes; two pinned diffs of this repository and one pinned change for each external repository do not cover other shapes of change. The external pins have no recorded negative control yet; it is the same pre-fix `candidate_ref` dispatch, run after the step first lands. The default
baseline comes from the candidate’s first-parent history, using the job clock
for the 24-hours-ago cutoff, so the detection window is a single night: if one nightly run is
missed, skipped or never acted on, the next baseline can be the regression
itself and the gate compares it against itself. Scheduled and dispatched
runs use separate concurrency groups so a manual dispatch cannot cancel the
nightly mid-measurement, but a missed night still consumes the window.
