# Coming from cargo-mutants

You already run cargo-mutants and want to know what to use in ripr, and where
it differs. Short version: ripr does not run mutants. `ripr check` reads the
diff and reports changed lines where it cannot find a test that appears to
notice a wrong value. That is static evidence, not a runtime result. Use it as
the fast inner loop; keep cargo-mutants as the occasional runtime check where
the cost is worth it.

| | cargo-mutants | ripr |
| --- | --- | --- |
| Question | Does a test fail when this mutant runs? | Does a test appear to contain a discriminator for this change? |
| Method | Builds and runs the suite per mutant | Static: reads the diff, tests and assertions |
| Cost | Minutes to hours | Under a second on a small crate; 38-53 s and about 1.2 GB for `ripr check` on a two-file diff in a 2,500-file workspace (measured 2026-11-08) |
| Verdict | `caught` / `missed` / `unviable` / `timeout` | `exposed` / `weakly_exposed` / `reachable_unrevealed` / `no_static_path` / `infection_unknown` / `propagation_unknown` / `static_unknown` |
| Authority | Runtime | Advisory; never claims a mutant was killed |

A ripr finding is a prompt to write or strengthen a test. It is not a runtime
result. See [Why ripr](WHY_RIPR.md).

## Command map

| You run | In ripr | Notes |
| --- | --- | --- |
| `cargo mutants` | `ripr check` | Diff against the default base, no run. Whole repo: `ripr pilot`. |
| `cargo mutants --in-diff pr.diff` | `ripr check --diff pr.diff` | `--diff -` reads stdin. Without `--diff`, `--base REV` is diffed for you (default: the first of `origin/HEAD`, `origin/main`, `origin/master`, `main`, `master` that exists). |
| `git diff main \| cargo mutants --in-diff /dev/stdin` | `ripr check --base main` | Includes uncommitted edits by default; `--committed` limits to history. |
| `--file src/foo.rs` / `-f` | `--path src/foo.rs` | Repeatable; file, directory or glob. |
| `--exclude 'src/gen/**'` / `-e` | `--exclude 'src/gen/**'` | Repeatable; wins over `--path`. |
| `-p <pkg>` / `--package` | `--path crates/<pkg>` | There is no `-p`; select the package by its directory. Running from inside a member still analyzes the whole workspace. |
| `--workspace` | `ripr check` | The default considers every changed file in the workspace; configured exclusions and analysis budgets can leave disclosed omissions or a partial result. |
| `--re REGEX` / `--exclude-re REGEX` | none | Selection is by file path and by diff, not by mutant name. |
| `--list` / `--list-files` | `ripr check --format json` | Lists probes and findings without any test run (the only mode). |
| `--check` (compile only) | not applicable | Nothing is built. |
| `--json` | `ripr check --json` | Schema in [Output schema](OUTPUT_SCHEMA.md). |
| `--jobs`, `--shard k/n`, `--timeout`, `--minimum-test-timeout` | `--timeout SECS` | One bounded analysis; no sharding or per-mutant timeouts. |
| `--baseline run/skip` | `ripr baseline create` / `diff` | Different meaning: ripr baselines reviewed *gaps*, not an unmutated test run. |
| `--in-place`, `--cargo-arg`, `--test-tool` | not applicable | ripr never executes your tests. |
| `mutants.out/` | `target/ripr/` (`ripr pilot`, `ripr agent ...`) | See Output map. |
| `cargo mutants` against one function after a fix | `ripr agent verify` / `ripr outcome --before --after` | Re-run on the diff and compare. |

## Config map

ripr does not read `.cargo/mutants.toml`. Carry its settings over by hand:

| cargo-mutants (`.cargo/mutants.toml`) | ripr |
| --- | --- |
| `exclude_globs` / `examine_globs` | `--exclude` / `--path` flags ([Configuration](CONFIGURATION.md)); the files they leave out count as requested scope, not as an incomplete run |
| `exclude_re` / `examine_re` | none |
| `additional_cargo_test_args`, `test_tool` | not applicable |
| `#[mutants::skip]` | honored as-is on a changed function or method, including `#[cfg_attr(<predicate>, mutants::skip)]`: `ripr check` withholds that owner's findings and discloses them (count and `owner_mutants_skip`; see [Output schema](OUTPUT_SCHEMA.md#owner_opt_outs-and-withheld-findings-top-level-additive-13819)). A skip on an enclosing `impl` or `trait` block, inline module, or a file-level `#![mutants::skip]` is honored the same way and names that scope (RIPR-SPEC-0450). `ripr review-comments`, `ripr gate check` and `ripr gate evaluate` do not honor the attribute (see [Suppressing in CI](#suppressing-in-ci)). `#[mutants::skip] mod name;` is not followed into the module's file; use `.ripr/suppressions.toml` ([example](suppressions.example.toml)) for that: select the function with `path` + `function` so the entry survives edits, and pass it with `--suppression-policy` to `ripr check` and `ripr review-comments` (see [Suppressing in CI](#suppressing-in-ci)) |

`ripr init` writes a `ripr.toml` with the built-in defaults. It is optional.

## CI map

| cargo-mutants CI habit | ripr equivalent |
| --- | --- |
| `cargo mutants --in-diff pr.diff` on each PR, fail on exit 2 (missed) | `ripr gate check --base origin/main` (exit `3` when blocked; see [CI gate](#ci-gate-the-exit-2-equivalent)), or `ripr init --ci github` and [Adopting in CI](ADOPTING_IN_CI.md) for the full workflow |
| Upload `mutants.out` as an artifact | the generated workflow uploads the reports under `target/ripr/reports` and can render SARIF |
| Nightly full run | `ripr pilot` for a whole-repo ranked list |
| Exit code | `ripr check` always exits `0` when it completes; the pass/fail decision is `ripr gate check` or `ripr gate evaluate` (exit `3` when blocked). See [Exit codes](EXIT_CODES.md). |

Do not build a gate on `ripr check`'s exit code.

### Suppressing in CI

`ripr check` already withholds findings for a `#[mutants::skip]` on a changed
function or an enclosing scope, but `ripr review-comments`, `ripr gate check`
and `ripr gate evaluate` do not honor the attribute, so a skipped function can
still block the gate. To keep it out of the gate, or to accept debt without the
attribute, use `.ripr/suppressions.toml`. A finding id changes on every edit (it
hashes the expression), so key the entry on the owning function. For a method or
a function in an inline module, write `function` as the gate report's
`Changed owner` shows it after the path, for example `impl Cart::total` or
`pricing::total`:

```toml
# .ripr/suppressions.toml
schema_version = 1

[[suppressions]]
kind = "exposure_gap"
path = "src/retry.rs"
function = "retry_allowed"
reason = "Retry policy is covered by the integration suite."
owner = "team-retry"
expires = "2027-12-31"
```

The default file is never applied implicitly. Pass it to every step that
decides, so one suppression reaches the gate:

```bash
ripr check --root . --base origin/main --json --suppression-policy .ripr/suppressions.toml > target/ripr/pr/check.json
ripr review-comments --root . --base origin/main --head HEAD \
  --check-output target/ripr/pr/check.json \
  --suppression-policy .ripr/suppressions.toml
ripr gate evaluate --root . --pr-guidance target/ripr/review/comments.json --mode acknowledgeable
```

`ripr gate check --base origin/main --suppression-policy .ripr/suppressions.toml`
does the last two steps in one command.

Suppressed seams stay visible in the `suppressed` array of the review-comments
JSON (reason `suppressed_by_policy`) and do not block the gate. Expired entries
do not apply. A `function` entry covers every seam in that function, including
ones added later, so keep `expires` set. `--check-output` alone also honors findings its check run marked
suppressed.

## Output map

| `mutants.out/` | ripr |
| --- | --- |
| `missed.txt` (one mutant per line) | `ripr check --format missed-txt`: one sorted line per gap (see below). It lists every actionable class except `exposed`: `weakly_exposed`, `reachable_unrevealed`, `no_static_path` and the three `*_unknown` classes. Otherwise use the findings, each with the changed line, the missing discriminator and a next step. `ripr check` human output, `--json`, or `ripr agent brief --json` for a bounded fix list |
| `caught.txt` | `exposed` findings (a strong discriminator was found) |
| `unviable.txt` | no equivalent (nothing is compiled) |
| `timeout.txt` | the `analysis_timeout` refusal (never a clean pass) |
| `outcomes.json`, `mutants.json` | `ripr check --json`; `--format repo-exposure-json` for a repo snapshot |
| `diff/` per-mutant patches | none; ripr describes the probe, it does not apply it |
| `log/` | `--quiet` controls stderr progress |

## `missed.txt` → `--format missed-txt`

`--format missed-txt` ships after ripr 0.10.0; older releases reject it as an
unknown format.

```bash
ripr check --base origin/main --format missed-txt
```

Observed on a small crate where `n > 10` became `n >= 10` and the only test
is `assert!(is_large(50))`:

```text
src/lib.rs:2:1: weakly_exposed predicate: n >= 10 -> n == 10
src/lib.rs:2:1: weakly_exposed return_value: n >= 10 -> n == 10
```

Each line is `path:line:col: <classification> <probe family>: <expression>
-> <missing discriminator>`, sorted. `exposed` findings print nothing; after
adding a test that asserts `is_large(10)` and `!is_large(9)`, the same
command printed zero bytes and both findings were `exposed`.

Two rules for scripts that read this file:

- A line starting with `# ` is a comment, never a gap. ripr writes
  `# ripr: ...` comments when the run is incomplete, when sources are
  uncommitted, or when findings were left out. Skip them when listing gaps,
  but do not treat comment-only output as clean: only zero bytes means a
  fully analyzed run with nothing to list. Files you leave out on purpose
  with `--exclude`/`--path` (or a configured `generated_file_patterns`) are
  requested scope: they do not add a comment, and an otherwise fully analyzed
  scoped run still prints zero bytes. The human and JSON reports name them in
  a scope note. Files ripr skips on its own (built-in generated-file names
  such as `generated.rs` or a `gen/` directory, unsupported languages, parse
  failures) are not requested scope and still print a comment.
- `ripr check` exits `0` whether or not it found gaps. A non-zero exit means
  the analysis did not complete. Do not gate on `check`'s exit code.

Full field and selection rules: [output schema, `missed-txt`](OUTPUT_SCHEMA.md#missed-txt-sorted-gap-lines).

## CI gate: the exit `2` equivalent

One command:

```bash
ripr gate check --base origin/main
```

It runs `ripr check` and the two steps below, defaults to `--mode
acknowledgeable` and exits like `gate evaluate`. As in the generated CI, it
passes the check report to `review-comments --check-output`, so the gate
names any changed file that was not judged. If the first step fails,
gate check does not reuse an older `comments.json`; it exits `2`. Run the
steps yourself when you want to keep the guidance from one run and
evaluate it later:

```bash
ripr check --base origin/main --committed --format json > check.json
ripr review-comments --base origin/main --head HEAD --check-output check.json
ripr gate evaluate --pr-guidance target/ripr/review/comments.json --mode acknowledgeable
```

| `gate check` / `gate evaluate` exit | Meaning |
| --- | --- |
| `0` | pass, advisory only, or every blocking gap acknowledged |
| `3` | blocked: a policy-eligible gap with no acknowledgement, or a changed file ripr could not analyze |
| `2` | could not complete (missing input, misconfiguration); fail closed |

The gate writes `target/ripr/reports/gate-decision.json` and
`gate-decision.md` before it exits; the Markdown names each blocking gap and
the test to add. See [exit codes](EXIT_CODES.md).

What it blocks: gaps that are policy-eligible and have a complete, bounded
repair route. It does not block every finding. In the example above
`missed-txt` listed two lines, while the gate reported one blocking gap and
kept the other advisory (`incomplete_repair_route`). A gap stays advisory, for
instance, when ripr cannot name a repair, or when the pull request changed a
test that calls the gap's function (directly, through a helper, or through a
verified re-export). Changing an unrelated test, even one in the same file or
with the same name in another module, does not keep a gap advisory.
`gate-decision.md` states the reason for each one.

A changed gap that ripr withholds as a static limitation is listed too, not
dropped. For example, a changed function no test calls, whose boundary operand
is computed (`cents % 100 > 49`), prints as `no_static_path` in `missed-txt`.
When the file has its own test module, `comments.json` lists it under
`suppressed` with reason `static_limitation` and the gate reports it as
`suppressed`; with tests only under `tests/`, the same shape came out
`advisory` (`incomplete_repair_route`). Neither blocks: ripr cannot yet name a
bounded repair for it, so a cargo-mutants run or a
reviewer has to decide whether it needs a test (#13892).

### Observed

Run with a development build of `ripr 0.11.0` on the example crate, with a
bare clone as `origin`:

| Case | `review-comments` | `gate evaluate` |
| --- | --- | --- |
| `n >= 10`, only `assert!(is_large(50))` | `0` | `3`, `Decision: blocked`, `Blocking: 1` |
| same, with `--label ripr-waive` | `0` | `0`, `Decision: acknowledged` |
| boundary test added (`is_large(10)`, `!is_large(9)`) | `0` | `0`, `Decision: pass` |
| no `origin` remote | `2` (base does not resolve) | `2`, `config_error` (guidance not found) |

### Prerequisites

- Full history and the base ref: check out with `fetch-depth: 0` so
  `origin/main` (or `origin/$GITHUB_BASE_REF`) resolves. Without it,
  `review-comments` exits `2` and the gate then exits `2`; it never passes on
  missing input.
- The `ripr-waive` label exists in the repository, so a reviewer can
  acknowledge a gap for one pull request. The gap stays visible in the report.
- Large workspaces: `review-comments` refuses with `review_guidance_oversized`
  (exit `2`, so the gate also exits `2`) when its index input passes about
  5,000 files (the workspace corpus plus changed files it reads for
  attribution). Raise `RIPR_REVIEW_GUIDANCE_MAX_INDEX_FILES` on a runner with
  enough memory; the limit is an input cap, not a memory bound. On a
  2,646-file workspace it peaked under 2 GB. Separately, `ripr check`
  can return a partial result when the diff exceeds the 200-file or
  1,000-changed-line budget. Raise `RIPR_PARTIAL_DIFF_FILE_BUDGET` and/or
  `RIPR_PARTIAL_DIFF_LINE_BUDGET` as needed. The effective line budget is
  capped by `RIPR_MAX_DIFF_CHANGED_RUST_LINES` (2,000 by default), and the
  first selected file is analyzed whole even when it alone exceeds the line
  budget. See [Configuration](CONFIGURATION.md).

### Minimal GitHub Actions steps

```yaml
on:
  pull_request:
    types: [opened, synchronize, reopened, labeled, unlabeled]

permissions:
  contents: read

jobs:
  ripr:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v6
        with:
          fetch-depth: 0
      # install ripr here
      - name: ripr gate
        env:
          BASE_REF: ${{ github.base_ref }}
          LABELS: ${{ toJSON(github.event.pull_request.labels.*.name) }}
        run: |
          mkdir -p target/ci
          printf '%s' "$LABELS" > target/ci/labels.json
          ripr gate check --base "origin/$BASE_REF" \
            --labels-json target/ci/labels.json
```

`labeled` and `unlabeled` rerun the job when someone adds or removes
`ripr-waive`. Passing labels as a file through `env` keeps label text out of
the shell script. With the label absent, the observed exit was `3`; with
`["bug", "ripr-waive"]` it was `0`.

For the full workflow (pinned install, job summary, SARIF, artifacts, mode
switching through repository variables), generate it instead:

```bash
ripr init --ci github
```

and follow [adopting ripr in CI](ADOPTING_IN_CI.md). Until ripr 0.11.0 is
published, a development build generates a workflow that installs 0.10.0,
which lacks commands the workflow runs; `ripr init` says so on stderr. Use the
minimal steps above until then. That route starts
advisory and moves to `acknowledgeable` or `baseline-check` through
`RIPR_GATE_MODE`.

## Using both

ripr can import a cargo-mutants run and show where the two disagree:

```bash
cargo mutants --in-diff pr.diff
ripr check --format repo-exposure-json > exposure.json
ripr calibrate cargo-mutants --mutants-json mutants.out --repo-exposure-json exposure.json
```

The exposure snapshot covers the whole repository, not just the diff, so it
costs more than a plain `ripr check`. The import is advisory and does not change classifications
([Integrations](INTEGRATIONS.md#cargo-mutants)).

## Where you will get stuck

- **No fail-on-missed flag.** `ripr check` never fails on findings. Use the
  one-command gate above, `ripr gate check`.
- **Gaps, not mutants.** `--format missed-txt` lists one line per gap (a probe
  on a changed line), not per mutant, and there is no mutant-level regex
  selection.
- **Static, not exhaustive.** ripr can say `static_unknown`. Treat that, and any
  `exposed`, as a claim about what tests appear to check, not proof a mutant dies.
  Measured agreement with real mutants is tracked in the
  [replacement-readiness work](https://github.com/EffortlessMetrics/ripr-swarm/issues/12901);
  until it meets its criterion, keep cargo-mutants for the changes where a
  missed mutant would be expensive.
- **Languages.** Rust is the mature path. Python and TypeScript are preview; see
  [Capability matrix](CAPABILITY_MATRIX.md).
- **Two vocabularies.** `ripr check` reports `weakly_exposed` /
  `no_static_path`; the gate, `pilot` and calibration describe the same
  evidence as seams that are `weakly_gripped` / `ungripped`
  ([mapping](OUTPUT_SCHEMA.md)).
- **Waiver label.** In `acknowledgeable` mode, `--label ripr-waive`
  acknowledges a policy-eligible gap for the run; it remains visible in the
  reports. The bare label acknowledges every blocking candidate without a
  matching scoped acknowledgement, not just a finding you already checked, and
  applies to later workflow runs until removed. Review every affected gap in
  `gate-decision.md`, then remove the label when review is complete.
  `--suppression-policy` reaches the gate through `gate check`: a suppressed
  gap gets the decision `suppressed` and exits `0`; see
  [Suppressing in CI](#suppressing-in-ci).
- **Generated files still read as incomplete.** A changed file you leave out on
  purpose with `--path`/`--exclude` or a configured `generated_file_patterns` is
  requested scope and does not mark the run incomplete. A changed file ripr
  skips on its own because of a generated-file name such as `generated.rs` or
  `src/gen/` still marks the run `partial_with_limitations`, so `missed-txt`
  prints a `# ripr:` comment even on a clean change.
- **Mutation operators.** ripr's probe families are not cargo-mutants' operator
  list, so counts will not line up one to one. [Mutation operators ripr
  models](MUTATION_OPERATORS.md) maps each cargo-mutants genre (and mutmut and
  Stryker operator) to what ripr reports, with the gaps.
