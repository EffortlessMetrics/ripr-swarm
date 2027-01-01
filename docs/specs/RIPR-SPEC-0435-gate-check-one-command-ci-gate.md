# RIPR-SPEC-0435: Gate Check One-Command CI Gate

Status: accepted

Owner: cli

Created: 2026-11-08

Linked issues:

- [#13772](https://github.com/EffortlessMetrics/ripr-swarm/issues/13772)
- [#13627](https://github.com/EffortlessMetrics/ripr-swarm/issues/13627)

## Problem

A CI step that fails the job on new test gaps took two commands:
`ripr review-comments`, then `ripr gate evaluate` over the guidance it wrote.
Users coming from cargo-mutants expect one command whose exit status fails the
job. If the two steps are wired by hand, a failed first step can leave an older
guidance document behind, and the second step then evaluates stale evidence.

## Behavior

`ripr gate check --base REV [--head REV]` runs, in one process:

1. refuses an output path that escapes the workspace (the shared containment
   guard, plus a check that a relative guidance path's existing directory
   resolves inside the invoking directory), then removes any file at the guidance path (`--guidance-out`,
   default `target/ripr/review/comments.json`) and its `.md` companion;
2. runs the existing `review-comments` producer for `--base..--head` (head
   defaults to `HEAD`), writing that guidance path;
3. runs the existing `gate evaluate` path over that guidance with
   `--mode acknowledgeable` unless `--mode` is given, writing the usual
   `gate-decision.json` and `.md` reports.

Default destinations follow `--root` (#15378): with `--root <dir>` and no
`--guidance-out` / `--out`, the guidance lands at
`<dir>/target/ripr/review/comments.json` and the decision at
`<dir>/target/ripr/reports/gate-decision.{json,md}`, where
`ripr reports ci-summary --root <dir>` and the report's own hints read them.
`review-comments --root <dir>` and `gate evaluate --root <dir>` default the same
way. Explicit relative destinations keep resolving against the invoking
directory, and the implicit `.` root keeps the bare `target/ripr/...` spelling.

The decision and exit come only from the shared gate evaluator and its exit
mapping: `0` for pass, advisory or acknowledged, `3` for blocked, `2` for
config_error. When review-comments fails, ripr prints the producer error to
stderr. The gate then evaluates a missing document, so the decision is
config_error (exit `2`), never pass. This holds even when review-comments
wrote a document before it failed: gate check removes that document again
before evaluating, because an errored run never feeds the gate. A guidance document that discloses an
incomplete, partial, bounded or refused producer run is a config_error through
the gate's existing checks.

A run that ends before it decides, on a usage error or because an output could
not be cleared, leaves no older decision behind (#21223): the gate command
removes the `gate-decision.json` and `.md` of an earlier run at the
destinations its arguments name and says so on stderr. It removes only files
that are gate reports, and only when this run did not write them.

A root inside the Cargo project that the change's Rust files belong to is
refused (#21182). The rule applies when the root (`--root <dir>`, or the
invoking directory) holds no `Cargo.toml` and a directory above it, up to
the Git top level, holds one. Review-comments then reads
that upper directory's own diff and stops before analysis, naming that
directory as the `--root` to use, when the diff changes a Rust file the root
does not read as package code:

- a file outside the root (`--root docs`, `--root tests`, also when the root
  holds an unrelated fixture or example crate): the root-relative diff does
  not list it;
- a file under the root that no `Cargo.toml` at or below the root owns
  (`--root src`): it would be read as a loose `lib.rs`.

Without the refusal the gate could read `pass` for a change the project root
blocks. The refusal does not depend on what the project root would decide, so
a test-only, rename-only or deletion-only Rust change from such a root is
refused too. A project diff that cannot be read refuses the run with its own
error. Gate check then exits `2` with a config_error report, like any other
producer failure. A root that holds another project manifest of its own
(`ripr.toml`, a Python or TypeScript project file) is a scope its caller
chose: it is refused only for the second kind of file, so a Python project
inside the repository is not refused because Rust changed elsewhere, while a
`ripr.toml` in `src` does not lift the refusal. Not refused: a root that
holds its own `Cargo.toml`; a root that holds packages below it (`--root
crates`) while every changed Rust file of the project belongs to one of
them; a root that is its own Git top level; a root with no manifest above
it; and a change with no Rust file.

When the guidance says it left changed preview-language files out, the decision
carries that warning and is not `pass` (RIPR-SPEC-0014).

A run that does not fail also states its decision on stderr, after the report
paths: the status, the mode, and how many listed gaps are blocking,
acknowledged, advisory, suppressed or not applicable. When the guidance left
changed preview-language files out, one more line names them and says how to
see their findings, whatever the decision. A failing run states its decision
in the exit message only. `gate evaluate` prints the same lines.

All arguments are validated before analysis starts, including that the
guidance JSON, its `.md` companion and the two gate reports are four distinct
files (a guidance path ending in `.md` is refused). `--pr-guidance`,
`--gap-ledger` and other evaluate-only candidate inputs are refused, because
gate check produces its own guidance. Waiver inputs (`--label`,
`--labels-json`, `--acknowledgement-label`), `--exception-policy`,
`--acknowledgements`, `--baseline`, `--root`, `--out` and `--out-md` mean the
same as for `gate evaluate`. `--timeout-ms` and `--suppression-policy` (#13895) go to review-comments.

## Required Evidence

- Plan tests pin the producer argv, the gate options, the acknowledgeable
  default and the absolute guidance path when `--root` is named.
- Surface tests pin refusal of a missing or blank base, a bad mode, a bad
  `--timeout-ms`, candidate-input flags, a `.md` guidance path and guidance
  paths that share a file with a gate report, before analysis.
- A Unix test pins that a relative guidance directory linking outside the
  invoking directory is refused and the outside file is untouched.
- A fail-closed test puts a guidance document that passes on its own at the
  guidance path, runs gate check in a non-repository, and asserts exit `2`,
  a config_error report and that the stale file is gone.
- A late-failure test injects a producer that writes a passing document and
  then fails, and asserts exit `2` with both files removed; its control, the
  same producer returning success, passes.
- An end-to-end test on a git fixture asserts that a weak boundary test
  blocks (exit `3`), the waiver label and visible-only mode exit `0`, and a
  boundary-discriminating test passes.
- A plan test pins that `--suppression-policy` goes only to the
  review-comments argv and that a bare flag is a usage error (#13895).
- An end-to-end test runs gate check from `src`, `tests` (holding a fixture
  crate) and `docs` and with `--root src` on a fixture that blocks at the
  package root, and asserts exit `2`, a config_error report, the package
  root as the `--root` named on stderr, no guidance document, and exit `2`
  when the project diff cannot be read. A workspace control asserts `--root
  crates` and the member root still block (exit `3`), the member's `src` is
  refused, and a directory with its own `pyproject.toml` is not. Two more
  tests assert the refusal for `review-comments` and that a repository with
  no package is not refused and writes guidance (#21182).
- Command metadata binds `cmd:gate.check` to the gate exit contract.

## Known Limits

- `--labels-json` and other gate inputs resolve against `--root`, as for
  `gate evaluate`.
- Gate check removes the file at `--guidance-out` before each run. Point it
  at a path you do not need to keep.

## Non-Goals

- No second classifier and no change to `ripr check` exit codes.
- No `check --fail-on` flag.
- No claim that a blocked gap is a surviving mutant.

## Acceptance Examples

- `ripr gate check --base origin/main` on a `>` to `>=` change whose test
  never probes the boundary exits `3` with a blocked report.
- The same run with `--label ripr-waive` exits `0` (acknowledged).
- With no usable base, review-comments fails, and gate check exits `2` with
  a config_error report.

## Test Mapping

See `.ripr/traceability.d/13772-gate-check.toml`.

## Implementation Mapping

- `crates/ripr/src/cli/commands/gate.rs`
- `crates/ripr/src/cli/command_metadata.rs`
- `crates/ripr/src/cli/command_catalog.rs`
- `crates/ripr/src/cli/help/policy.rs`

## Metrics

- `unit_test_pass_rate`
