# RIPR-SPEC-0112: Disclose Unanalyzed Working Tree When Using `--base`

Status: accepted

Owner: product / swarm

Created: 2026-06-15

Linked issues:

- #1291 (check --base silently ignores uncommitted working-tree changes)
- #3888 (default-base amendment: bare `ripr check` has the same gap, and the
  note named remedies that do not work)

Linked PRs:

- [#1295](https://github.com/EffortlessMetrics/ripr-swarm/pull/1295) -
  implemented the `unanalyzed_working_tree` disclosure for committed-history
  `--base` runs with uncommitted tracked edits.

Support-tier impact:

- No tier change. This spec adds advisory disclosure output when `ripr check
  --base <rev>` is invoked and the working tree has uncommitted changes to
  tracked source files. It does not promote any feature to a higher support
  tier, does not change pass/fail authority, and does not alter what the
  analyzer classifies.
- The disclosure is additive output only. Claim boundaries remain governed by
  the canonical ledger in [support tiers](../status/SUPPORT_TIERS.md).
- Empty-result semantics remain unchanged: "No probes found" still means the
  static analyzer found no mutation exposure probes in the analyzed diff. The
  unanalyzed-working-tree case is additionally disclosed so an empty result
  cannot be read as "the uncommitted changes are covered."

Policy impact:

- Register this spec in `policy/doc-artifacts.toml`.
- No new crates, binaries, dependencies, parsers, runtime executors, or LSP
  servers introduced by this spec.

## Amendment (RIPR-SPEC-0116 dirty-tree default)

`ripr check` now reads the working tree by default when it has uncommitted
changes (RIPR-SPEC-0116 amendment), with or without `--base`. A
committed-history read of a dirty tree therefore happens only when the user
forces it with `--committed` (or, rarely, when the dirtiness probe cannot run
and the run falls back to committed history). The disclosure keeps its
trigger, the committed-content overlay's dirty adapter-routed paths, so it
stays honest in both cases; in practice it now fires only for `--committed`
runs on a dirty tree. The note names the remedies that include the edits:

```
Note: uncommitted source and test changes were not analyzed; this run read
each file as committed at HEAD; drop `--committed` (or pass `--worktree`) to
include staged and unstaged edits (for example `ripr check --worktree`).
```

Acceptance examples 1 and 4 below now need `--committed` to reach the
committed-history read; without it the same dirty tree is analyzed as a
working tree and no disclosure fires.

## Amendment (#3888, default base)

The original problem statement below assumed that `ripr check` without
`--base` analyzes the working tree. It does not: default-base resolution
(RIPR-SPEC-0084) runs the same committed-history `git diff <base>...HEAD`, so
an uncommitted tracked edit is excluded there too, silently. The original
notes also named two remedies that do not work. Staging leaves a `--base` diff
unchanged, and bare `ripr check` excludes the same edit. The working remedy is
`--worktree` (RIPR-SPEC-0116).

This amendment:

- fires the disclosure for every committed-history diff, meaning an explicit
  `--base` or the resolved default base;
- keeps it off for `--diff`, `--worktree`, `--candidate-tree`, and repo-scope
  formats, none of which is a committed-history diff of the live repository;
- replaces both human notes with one note that names `--worktree`;
- drops the generic no-scope note when the worktree note fires, because the
  no-scope note recommends `--base origin/main`, which excludes the same edit.
  The JSON `no_scope_provided` disclosure is unchanged.

The sections below are updated to match; the original wording is in git
history.

## Problem

When a user runs `ripr check --base <rev>`, the tool diffs committed history
(`<rev>..HEAD`) via `git diff`. Uncommitted working-tree changes to tracked
source files are silently excluded from the analyzed diff.

The critical false-clean case: a developer edits `src/lib.rs` without committing,
then runs `ripr check --base HEAD`. The committed diff is empty (`HEAD..HEAD`),
so the tool outputs:

```
No diff-derived static exposure probes found.
```

Exit code is 0. There are 0 findings. The result looks clean — but the developer's
actual uncommitted edit was never analyzed. This is the cardinal "silence reads as
clean" honesty failure for the `--base` mode.

The #3888 amendment corrects the original claim that `ripr check` (no
`--base`) analyzes the working tree: the resolved default base takes the same
committed-history path and has the same gap.

## Behavior

### Trigger conditions

The disclosure fires when ALL of the following are true:

1. The CLI `check` command was invoked.
2. The analyzed diff is committed history: `--base <rev>` was provided, or no
   scope flag was provided and the default base was resolved.
3. None of `--diff <file>`, `--worktree`, or `--candidate-tree` was provided,
   and the format is not repo-scope (none of those is a committed-history
   diff of the live repository).
4. The committed-content probe found at least one uncommitted change to a file
   a language adapter reads: a tracked source or test file with staged or
   unstaged edits, or an untracked file with an adapter-routed extension. A
   README, workflow or other file no adapter reads does not count.

The disclosure fires independent of whether `findings.is_empty()` — an
unanalyzed working tree is worth disclosing whether or not the committed diff
had findings. The false-clean risk is highest when findings are empty (the user
sees "no probes found" and infers clean), but the disclosure is honest in both
cases.

The guidance does NOT fire when:

- `ripr check --diff <file>` was given (file-based diff; not a live worktree).
- `ripr check --worktree` was given (the edits are in the analyzed diff).
- `ripr check --candidate-tree <tree>` was given (exact trees; no live worktree).
- A repo-scope format was requested (it reads the live files).
- No source or test file has uncommitted changes — a clean result is honest.

### Committed content

A committed-history run reads every source and test file as committed at
`HEAD` (`crates/ripr/src/analysis/committed_source.rs`). The diff pipeline
runs `git status --porcelain -z --untracked-files=all -- .` once, loads the
`HEAD` blob for each changed path, and treats paths with no `HEAD` content
(staged or untracked new files) as absent. The same bytes serve the diff's
line numbers and the test evidence, so an uncommitted test edit cannot move
the result while the note says it was not analyzed. The note's trigger is the
adapter-routed subset of that dirty set (`AnalysisResult`
`uncommitted_source_paths`). If the probe cannot establish committed content,
the run fails closed with the failing git step named rather than mixing
committed diff lines with working-tree bytes. A tracked file deleted from the
working tree is listed and read as committed.

The files that configure a reading are read as committed too (#21936), and one
`HEAD` does not hold is absent: Cargo's manifests, `Cargo.lock`,
`.cargo/config.toml` and toolchain files, pytest's configuration files and
`conftest.py`, and JSON files such as `tsconfig.json` and `package.json`. They
are not source files, so they do not trigger the note. A source walk lists what
`HEAD` holds: it skips untracked and git-ignored files, links and directories,
linked worktrees and nested repositories, and it lists a deleted regular file.

`cargo metadata` reads the disk. When a Cargo file differs from `HEAD`, a Rust
source or a directory that could hold a target was added or removed, or a
`members` glob matches a directory `HEAD` lacks, it runs in a temporary copy of
the committed Cargo files, with an empty file for each Rust source. The copy is
removed when the run ends, unless that is killed. It goes to the temporary
directory, or to `~/.cache`, where no other user can write to a directory above
it and none holds a Cargo or toolchain file. A `members` glob with `**` uses it
on a clean tree too.

Limits. In these cases a finding can differ from a clean checkout's, in either
direction, and can credit a test the commit does not run:

- `cargo metadata` runs in the working tree when the copy would be incomplete:
  the workspace is declared above the root, a manifest, source or directory is
  behind a link, a submodule is checked out, a manifest or configuration names a
  path outside the root or includes another configuration, the toolchain file
  names a toolchain by path, there are more than 20,000 files, or no private
  directory is writable. On Windows any committed link has this effect. So does
  a copy Cargo refuses, as under a `rustup` override. The second probe, which
  identifies an assertion crate such as `anyhow`, withholds credit instead.
- Cargo and toolchain files above the analysis root are read from the disk, and
  do not apply to the copy. A configuration file that a Cargo configuration
  includes, and files inside a checked-out submodule, are read from the disk.
- The copy has no directory for a committed one without a Cargo or Rust file.
  Cargo refuses such a directory under a `members` glob in a clean checkout.
- An edit hidden with `git update-index --skip-worktree` or
  `--assume-unchanged` is read from the disk, since Git reports no change.
- An `include!`d file whose name routes to no language is read from the disk
  (#21828), and so is a text file pytest collects through `--doctest-glob`.
- A committed symbolic link the working tree has lost or replaced is missing. A
  pipe, socket or empty directory that Git does not report is seen on the disk.

Other behavior:

- A git-ignored `Cargo.lock` is read from the disk, as in a clean run beside it.
- Whether a custom `cfg` is set in the default build is accepted only when the
  committed and the local Cargo configuration agree, which can withhold credit.
- `ripr.toml` configures the run itself and is read from the working tree.
- Verify commands follow the working tree's project layout.

### Human output

When `unanalyzed_working_tree` is true, the following note is appended:

In the empty-findings branch (after "No diff-derived static exposure probes found."):

```
Note: uncommitted source and test changes were not analyzed; this run read
each file as committed at HEAD; drop `--committed` (or pass `--worktree`) to
include staged and unstaged edits (for example `ripr check --worktree`).
```

In the non-empty-findings branch (after the all-no-path-disclosure):

```
Note: uncommitted source and test changes were not analyzed; this run read
each file as committed at HEAD; drop `--committed` (or pass `--worktree`) to
include staged and unstaged edits (for example `ripr check --worktree`).
```

The note does not change the exit code or pass/fail status.

### JSON output (`--json`)

When `unanalyzed_working_tree` is true, an additive top-level field is emitted:

```json
"unanalyzed_working_tree": true
```

Absent when `unanalyzed_working_tree` is false. No schema version bump is
required per the additive field policy in [`docs/OUTPUT_SCHEMA.md`](../OUTPUT_SCHEMA.md).

### Non-claims

- This spec does NOT change the exit code or gate authority.
- `ripr check --format agent` discloses the same state with `unanalyzed=`
  lines (`uncommitted_edits`, `untracked`, `gitignored`) and never prints
  `done=` after them: the terminal becomes `stop=changes were not analyzed`.
  The block derives from the shared verification refusals
  (`unanalyzed_working_tree`, `untracked_source_excluded`), so gitignored-only
  source is disclosed but does not withhold `done=` (#13926).
- An empty result with this disclosure does NOT mean the diff is safe; it
  means the committed history had no probes AND uncommitted changes were excluded.
- This spec does NOT change what the analyzer classifies.
- This spec does NOT analyze the uncommitted changes under `--base` mode.
- This spec does NOT change which diff `ripr check` analyzes, with or without
  `--base`; it only discloses what the committed-history diff excluded.

## Non-Goals

- Disclosure in SARIF, GitHub, badge, or repo-exposure output formats.
- Auto-staging or auto-analyzing uncommitted changes under `--base`.
- Changing behavior when `--diff <file>` is used.
- Runtime mutation testing, coverage measurement, or correctness claims.
- Changing the diff source of `ripr check` (no `--base`); only its disclosure
  changes (#3888).

## Acceptance Examples

1. **The false-clean case (the bug)**: `ripr check --base HEAD` with an
   uncommitted `.rs` edit → human output includes the Note; JSON includes
   `"unanalyzed_working_tree": true`.
2. **Clean worktree with `--base`**: `ripr check --base HEAD` with NO
   uncommitted changes → no disclosure; result is genuinely honest.
3. **Committed diff with `--base`**: `ripr check --base HEAD~1` with committed
   changes (real findings) and a CLEAN worktree → no disclosure; result is
   honest.
4. **Default base (#3888)**: `ripr check` (no `--base`) with an uncommitted
   `.rs` edit → human output includes the Note naming `--worktree`, without the
   generic no-scope note; JSON includes `"unanalyzed_working_tree": true`.
   With a clean tracked worktree (untracked files only) → no disclosure.
5. **File diff mode**: `ripr check --diff change.diff` → no disclosure; file
   diff is not a live worktree query.
6. **Edited diff file**: `ripr check --base main` where `src/pricing.rs` is in
   the committed diff and also edited on disk → stderr names `src/pricing.rs`
   with `--worktree`; an edited file outside the committed diff, or an edited
   non-source file in it, is not named.

## Required Evidence

- `CheckOutput.unanalyzed_working_tree: bool` field (additive, default `false`).
- `working_tree_has_tracked_changes(root, deadline)` git subprocess helper.

## Inputs

| Input | Required? | Purpose |
| --- | --- | --- |
| CLI flags `--diff`, `--worktree`, `--candidate-tree` absence | yes | Ensures the analyzed diff is committed history of the live repository |
| Output format | yes | Repo-scope formats read live files and never disclose |
| `working_tree_has_tracked_changes(&root, deadline)` | yes | Detects uncommitted changes |

## Outputs

| Output | Schema impact | Notes |
| --- | --- | --- |
| Human text `Note:` line | None | Additive; absent when worktree is clean or --diff was used; does not change exit code |
| JSON `"unanalyzed_working_tree": true` | Additive field | Absent when false; no schema version bump |
| Stderr `ripr: warning:` edited-diff-file line | None | Only with a resolved base and an edited source file in the committed diff |

## Test Mapping

- `crates/ripr/tests/cli_smoke.rs::check_base_head_with_uncommitted_edit_shows_unanalyzed_working_tree_disclosure`
- `crates/ripr/tests/cli_smoke.rs::check_base_head_with_clean_worktree_does_not_show_unanalyzed_working_tree_disclosure`
- `crates/ripr/tests/cli_smoke.rs::check_default_base_with_uncommitted_edit_analyzes_the_working_tree`
  (`--committed` half)
- `crates/ripr/tests/cli_smoke.rs::check_default_base_with_clean_worktree_names_the_empty_range`
- `crates/ripr/tests/cli_smoke.rs::check_base_head_with_uncommitted_edit_shows_unanalyzed_working_tree_disclosure`
- `crates/ripr/src/output/human/agent_tests.rs::empty_report_over_unanalyzed_files_stops_instead_of_done`
- `crates/ripr/tests/doctor_git_timeout_probe.rs` (#20785, #23708): the change
  probe's Git call honours `RIPR_GIT_TIMEOUT`, and a timed-out Git does not
  outlive `ripr doctor`, `ripr check` or an MCP refresh, including the Git
  behind a `git` wrapper script (process survival is read from `/proc`, Linux).
- `crates/ripr/src/output/human/agent_tests.rs::exposed_only_run_with_unanalyzed_files_stops_instead_of_done`

## Implementation Mapping

| Component | Location |
|---|---|
| `CheckOutput::unanalyzed_working_tree` field | `crates/ripr/src/app.rs` |
| `probe_working_tree_tracked_changes_within` and `working_tree_has_tracked_changes(root, deadline)` fns (caller git deadline, #20785) | `crates/ripr/src/analysis/diff/load.rs` |
| SPEC-0112 disclosure block | `crates/ripr/src/cli/commands/check.rs` |
| Human rendering | `crates/ripr/src/output/human.rs` |
| Agent rendering | `crates/ripr/src/output/human/agent.rs` |
| JSON field | `crates/ripr/src/output/json/report.rs` |

## CI Proof

- `RUSTFLAGS="-D warnings" cargo build -p ripr -p xtask` — exit 0 each.
- `cargo test --workspace` — all pass including new smoke tests.
- `cargo clippy --workspace --all-targets -- -D warnings` clean.
- `cargo fmt --check` clean.
- `cargo xtask check-static-language` pass.
- `cargo xtask check-architecture` pass.
- `cargo xtask check-no-panic-family` pass.
- `cargo xtask check-doc-artifacts` pass.
- `cargo xtask check-doc-index` pass.
- `cargo xtask check-spec-format` pass.
- `cargo xtask check-traceability` pass.
- `cargo xtask check-output-contracts` pass.
- `cargo xtask check-support-tiers` pass.
- `cargo xtask check-process-policy` pass.
- Behavioral repro: (a) `ripr check --base HEAD` with uncommitted `.rs` edit
  prints the Note and JSON `unanalyzed_working_tree: true`; (b) `ripr check
  --base HEAD` with clean worktree shows NO disclosure; (c) `ripr check` (no
  `--base`) is byte-identical to before.

## Metrics

- Gate: both smoke tests pass.
- Promote to accepted when behavioral repro confirms the false-clean case is
  closed and the clean-worktree case shows no false disclosure.
