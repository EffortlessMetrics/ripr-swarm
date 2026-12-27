# rust-truth

Asks a Rust project's own tests which wrong versions of a change they notice,
and scores `ripr check` findings against the answer.

It is optional calibration. `ripr check`, the editor, MCP and CI never start
it, and it does not link the analyzer, so it cannot share the analyzer's
opinions. It builds and runs the project's code: use it only on code you would
run `cargo test` on.

```bash
cargo install --locked cargo-mutants --version 27.1.0
rustup component add llvm-tools   # for --coverage
cargo run --release --manifest-path evals/Cargo.toml -p rust-truth -- \
  run --repo ../indexmap --base HEAD^1 --head HEAD --out /tmp/indexmap --coverage
```

`run` prints at most two cards and writes `receipt.json`. The others read
receipts and run nothing:

| Command | Answers |
| --- | --- |
| `score --receipt R --check C` | Which findings in `ripr check --json` output are actionable, misleading, unresolved, repeats, or about removed code? |
| `cards --receipt R` | Which one or two gaps are confirmed, where, and which test is nearest? |
| `run ... --overlay DIR`, then `repair --before R1 --after R2` | Does a new or stronger test close a confirmed gap, with nothing lost? |

## Which wrong versions

1. **The old code put back**, each hunk alone and all of them at once. Would
   anyone notice if the change were undone?
2. **Each mutant cargo-mutants lists for the diff.** The built text must match
   the diff cargo-mutants printed, or the mutant is refused.
3. **Each changed statement taken out**, when its value is unused. RIPR makes
   claims about deleted calls and cargo-mutants has no such mutant.

`--coverage` adds one fact: which changed lines no test runs.

## What a verdict means

| Verdict | Meaning | Counts as |
| --- | --- | --- |
| `caught` | A named test passes twice on the head version, fails five times in a row with the wrong version in place, a documentation test three times (or aborts its process), and then passes on the head version again. | tested |
| `missed` | Every stable test and doc test gave a result, and none failed. | gap |
| `in_no_test_program` | The compiler reads the place, every program is byte-identical, and coverage says no test runs it. Needs `--coverage`. | gap |
| `not_run` (a line) | Coverage has the line, no test runs it, and nothing says that coverage is blind there. | gap |
| `tests_do_not_build` | Every compiler error is in test code, for example because a test names a function that is gone. | tested |
| `same_code`, `not_in_this_build` | Only comments or layout changed, or the code is compiled out here. | no code |
| `no_program_difference`, `unviable`, `skipped_after_unviable`, `timeout`, `flaky`, `inconclusive`, `not_run_budget` | Nothing was settled. | nothing |

Old code that is `missed` is not called a gap. It is one when the change was
meant to alter behavior, and right when it was a refactor or a speed-up. So
`score` counts it apart as `undone_unnoticed`, and `cards` says it in one line
instead of spending a card on it.

A caught version clears a line only when it changes that line alone, because a
test may have noticed a neighbour. `caught` covers the versions tried, not every
possible mistake. `missed` can be a harmless version; a person still decides.

## What stands behind an answer

- A result counts per test name. Exit status 0 with no result line is nothing.
- When no program differs from the head version, nothing is reported as missed.
  When old code only moves line numbers, a build with the same blank lines shows
  that, and nothing is reported either.
- Every test program runs, changed or not. A test may start another program or
  read the source.
- What a test or a version leaves in the tree is removed after each version. If
  a test then still fails on the head version, its failure is not counted.
- The list of tests must be the same on both versions.
- In a project without other programs, unit tests run first and may only answer
  `caught`. Every other answer needs the complete set, doc tests included
  unless `--no-doctests` says otherwise.
- Tests that fail or flicker on the head version are named and never counted.
- The head version is rebuilt at the end. If its programs are not
  byte-identical to the first build, `score` refuses the receipt.
- The checkout you name is cloned, never edited. All writes go to `--out`.
- `repair` needs a test that fails, new or stronger than before, and every test
  that passed before by name. Old code that merely stops compiling against a new
  test closes nothing, since an empty test can do that. It accepts nothing while
  a version that was noticed before has not run again, so compare runs with the
  same `--only`, or none.
- `score` refuses check output that names a head or base commit other than the
  receipt's. Output that leaves one out, or is about a working tree, is scored
  with `"same_versions": null`; only `true` is a confirmed match.

A receipt records the commits, tree, `Cargo.lock`, compiler, cargo-mutants
version, package and feature selection, relevant environment, program digests,
test counts, and the time for the cold build, the baseline and each version.

Known blind spots: a test that checks source layout can fail on the blank lines
that keep line numbers, and is then counted as noticing. A program that a test
ends by force writes no coverage; its lines stay open only when no line of the
file ran. Also functions that return `Poll` or another type cargo-mutants cannot
make up, gaps in type bounds (the programs stay byte-identical), and versions
that hang (`timeout` settles nothing). Each test process gets 8 GiB of address
space by default; one that aborts for lack of it is `inconclusive`. Code that
handles a refused allocation and then fails a test counts as noticed; raise
`--memory-gb` where that matters.

Results on real and held-out pull requests are in [EVIDENCE.md](EVIDENCE.md).

Linux is the only platform this was tried on. Doc-test coverage is not
measured; a line only doc tests may run stays open.
