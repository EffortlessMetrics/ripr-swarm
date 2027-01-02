# RIPR-SPEC-0280: covered_by enumeration instrument-failure contract

Status: proposed

Owner: test-infra

Created: 2026-10-20

Linked proposal:

- None yet

Linked ADRs:

- None yet

Linked plan:

- None yet

Linked issues:

- #8956 (this spec and its traceability)
- #8793 (the lock-wait instrument failure and `precommit` deferral)
- #8939 (the lock-wait wall-clock ceiling)
- #8198 (eliminate repeated policy preparation)
- #13705 (local `precommit` skips enumeration for an unaffected change set)

Linked PRs:

- #8905 (lock-wait retry and the `covered_by_lock_wait_timeout` class)
- #8941 (90-minute ceiling and the `precommit-v2` composition tests)
- #13481 (reuse successful combined preparation within one invocation)
- #14185 (rule 6, the local skip for an unaffected change set)

Support-tier impact:

- None. This is repository automation (`xtask`), not product analysis.
- Claim boundaries remain governed by
  [support tiers](../status/SUPPORT_TIERS.md).

Policy impact:

- Register this spec in `policy/doc-artifacts.toml` and
  `.ripr/traceability.toml`.
- Rules 1 to 5 state the contract implemented by #8905 and #8941. Rule 6
  specifies the local skip for an unaffected change set added by #14185. The
  preparation-reuse subsection specifies the boundary added by #13481, with
  its test mapping in `.ripr/traceability.d/8198-combined-preparation.toml`.
  Rule 9 specifies the per-package skip added by #14201. Rule 8's exception
  for small integration-test builds has its test mapping in
  `.ripr/traceability.d/14201-small-integration-test-jobs.toml`.
  RIPR-SPEC-0191 continues to govern host-scoped `covered_by` selection.

## Problem

`check-file-policy` validates each test-valued `covered_by` pointer in
`policy/non-rust-allowlist.toml` by enumerating `cargo test ... -- --list`.
That enumeration can fail for reasons that say nothing about the pointer:
Cargo may sit blocked on a build or package lock another process holds, or
the spawn may exceed its time budget. Reporting such a failure as an
unresolved pointer sends the author to repair a correct pointer. Passing it
silently hides a pointer that was never checked. Before this contract the
behavior (retry bound, ceiling, classification, deferral) was implemented but
governed by no spec, so it sat outside the spec-test-code chain.

The producer also prepares test targets before enumeration. Repeating a
successful combined build for each of its members adds Cargo invocations.
Reusing that preparation must preserve the distinction between preparing a
target and obtaining native evidence that the selected test exists.

## Behavior

### Rule 1: lock-wait retry is bounded

A spawn that timed out is a lock wait only when its stderr's last non-blank
line contains `waiting for file lock`. Cargo keeps that line after it
acquires the lock and goes on to compile, so a lock line followed by any other
output is a stale mention and not a lock wait.

A lock-wait timeout is re-run at most `LOCK_WAIT_RETRIES` (6) times, so a
sequence is at most 7 spawns. Time queued behind another process's build does
not consume the enumeration budget. A timeout that is not a lock wait is never
retried. A lock wait that clears within the bound completes normally. The
retry history (`xtask: retried N time(s) while blocked on a cargo lock ...`)
is kept ahead of cargo's own output in the retained stderr.

### Rule 2: the lock-wait ceiling

One lock-wait retry sequence has a total wall-clock ceiling,
`LOCK_WAIT_CEILING` (90 minutes). The attempt bound alone permits 7 spawns of
the 30-minute build timeout (about 3.5 hours). The ceiling is the sum of the
recorded durations of the lock-wait attempts, checked after each attempt; no
clock is read. The sequence may therefore overshoot the ceiling by at most
one spawn timeout. A sum equal to the ceiling is exhausted. Retrying stops at
whichever bound is reached first. When the ceiling stops it, the retained
stderr carries a history line starting `xtask: lock-wait ceiling of <ceiling>
exhausted after <waited>`, and the reported failure names the ceiling. A
sequence below the ceiling retries to completion.

### Rule 3: classification is an instrument failure, not a source failure

An enumeration that ends timed out is classified by its stderr, never as an
unresolved pointer:

- blocked on a cargo lock at the end: `covered_by_lock_wait_timeout`
  (lock wait, including a ceiling stop);
- any other timeout: `covered_by_instrument_timeout`.

Both produce a validator error whose first line contains `enumeration did not
finish (instrument timeout, not an unresolved pointer)`. That error is an
instrument failure. A pointer that selects zero tests, a non-cargo-test
command, or a failed (non-timed-out) enumeration remains a source or policy
failure and does not carry the phrase.

`is_covered_by_instrument_failure` recognises an instrument failure only by
that phrase on the error's first line, which the validator formats itself.
Later lines embed arbitrary cargo stdout and stderr and cannot turn a real
failure into an instrument one; a spoofed phrase in embedded output does not
classify.

### Rule 4: `precommit` defers the instrument failure

Under `precommit` and `precommit-v2`, a `check-file-policy` instrument failure
is stored instead of returned, and the remaining policy gates run. If no later
gate fails, the run fails at the end with an error beginning
`precommit instrument failure (no source or policy gate failed): `. In
`precommit-v2` the remaining stages (the diff checks and selected Clippy) run
and are recorded, the instrument failure is retained in the report's
limitations, and the published report has status `infrastructure_failure` and
failure kind `infrastructure`.

### Rule 5: fail closed

- An instrument failure is never a pass: the run always fails, and the failure
  is never reported as a clean `covered_by` result.
- A real policy failure alongside an instrument failure wins. Both are
  reported, the error does not carry the instrument prefix, and under
  `precommit-v2` the report is `source_or_policy_failure`, later stages do not
  run, and the run is not classified as infrastructure.
- A later diff-check or Clippy failure after a deferred instrument failure is
  reported with that failure's own kind (`fail_with_diagnostic_report`), not
  forced to `source_or_policy_failure`; the instrument failure text survives
  only in the report's limitations.
- Only an instrument failure is deferred past later gates. A genuine policy
  error stops at the first one, as before.
- Exhausted retries or an exhausted ceiling stay failures; they are never
  converted to a pass or to an unresolved-pointer finding.

### Invocation-local preparation reuse

Combined preparation retains the existing exact package-set groups. A group
is attempted only when at least two applicable selectors use the supported
shape: `cargo test`, explicit `-p`/`--package` values, `--lib`, `--bin` or
`--test` targets, `--locked`/`--offline` flags, and test-name positionals.
Feature, profile, platform and other unsupported options stay outside these
groups. Different package sets are not combined: selecting `ripr` tests and
`xtask` together previously changed dependency features and forced repeated
Windows executable builds (#12245).

Only a selector with an explicit `--lib`, `--bin` or `--test` target covered
by the group's union may reuse its successful preparation. A targetless
selector can select Cargo's broader default target set and keeps its normal
individual preparation, as does a selector outside the supported shape.
Documentation-test selectors keep their existing single enumeration under
the build budget; they never acquire a `--no-run` preparation.

Preparation is reusable only within the current validator invocation. Its
identity includes the member's normal preparation arguments, current working
directory and complete process environment. Only one unambiguous test-name
filter may be removed from that argument identity; option values remain
significant, and unknown or ambiguous forms retain exact argument identity.
The combined build snapshots each member's identity before launch, admits it
only if the same identity is available after successful completion, and
compares it again before skipping the member's individual build. A missing
snapshot or changed context prevents that reuse.

A combined build seeds preparation only when capture succeeds, the process
has a successful exit status and it did not time out. A failed exit, missing
status, timeout or capture error seeds no members; their normal individual
preparation remains available. Skipping preparation never supplies a selected
test result. Original native listing arguments, host scope and selected-test
validation remain authoritative, including the existing reuse of successful
list output by exact arguments. A missing selected test still fails.

This changes neither the 30-minute build budget nor the five-minute ordinary
listing budget, and preserves the lock-wait rules above. A matching
preparation identity is not a guarantee that Cargo's outputs remain fresh:
Cargo still performs its own freshness checks during each native listing.
The validator stores no reusable success or executable across invocations
or jobs. Fewer preparation calls alone establish no compilation, memory or
whole-lane timing reduction.

### Rule 6: local `precommit` skips enumeration for an unaffected change set

Enumeration builds test binaries, and the `ripr` library test build alone
holds about 13.8 GB. A selector's listing depends only on Rust sources,
manifests, the workspace-wide Rust control files and the policy declarations.

The local `precommit-v2` composition skips enumeration only when all of these
hold:

- the composition is not `ci-policy`;
- the change set is complete and holds at most 512 paths;
- the impact plan names no package and no workspace widening;
- no changed path, including the old path of a rename, is a Rust source, a
  `Cargo.toml` or a `build.rs`, or lies under `policy/`.

After source validation succeeds, every other run enumerates, including hosted
`ci-policy` and the standalone `cargo xtask check-file-policy`.

A skipped run still parses the selectors, so a malformed declaration fails. It
starts no Cargo build, claims no coverage and retains no coverage subject
sidecar; a stale sidecar is removed. `file-policy.md` carries one row starting
`not_enumerated;` in place of coverage observations, and the `precommit-v2`
report lists the skipped enumeration under `skipped`. The row carries none of
the `selected=` tokens the retained-evidence readers accept.

### Rule 7: local `precommit` resolves library unit-test selectors in source

A run that Rule 6 does not skip would otherwise build the `ripr` library test
target for one selector. Local `precommit` instead resolves a selector of the
exact shape `cargo test -p <package> --lib <module path>` (lock flags allowed,
nothing else) against source:

- the package's library root comes from its manifest;
- every segment of the module path is a declared module, reached through
  ordinary `mod` declarations or inline modules, where `#[cfg(test)]` is the
  only accepted condition;
- the final module holds at least one `#[test]` function;
- inside the final module, at any depth of inline modules, every `cfg` is
  one the resolver evaluates for this host (`test`, `unix`, `windows`,
  `target_os = "..."`, or `not(..)` of one of them), every other attribute
  on any item is inert (test markers, lint levels, documentation, codegen
  hints, standard derives), and there is no file module (`mod deeper;`) or
  macro invocation or definition. A `cfg_attr`, `#[path]`, attribute macro,
  non-standard derive or other test attribute (such as `#[tokio::test]`)
  could change which tests exist, so it refuses the whole selector. The one
  accepted `cfg_attr` is lint-only: its condition is one the resolver
  evaluates, and every attribute it applies is a lint level with arguments
  (`allow`, `expect`, `warn`, `deny` or `forbid`), such as the library root's
  `#![cfg_attr(not(test), deny(missing_docs))]`. A lint level never changes
  which items are built. The same attribute rule applies to the modules along
  the path, including the library root.
  A test or module whose `cfg` is false on this host is left out, as the
  build on this host leaves it out.
  Inner attributes (`#![cfg(..)]`) of a module file or inline module are
  read the same way; a module file on the path that is not built here, or
  whose inner attributes are not understood, refuses the selector.

A selector that resolves starts no build. Its report row reads
`applicable; resolved_in_source=N; not_listed; tests=[...]`, carries none of
the tokens that mean a listing ran, and the run retains no coverage subject
sidecar. Any shape the resolver does not understand, a missing module, a
module with no test function, or a syntax error returns to the build-and-list
path, so a stale pointer is never accepted by source resolution. Every other
selector kind is built and listed as before.

Source resolution compiles nothing, so it is weaker than a listing. Hosted
`ci-policy` and the standalone `cargo xtask check-file-policy` build
and list every applicable selector after source validation succeeds.

### Rule 8: local `precommit` caps build jobs on a memory-constrained host

On a 4-core, 15 GB host, whole-workspace Clippy checks the `ripr` library
test (about 9.8 GB) beside an `xtask` unit. At Cargo's default job count that
run was stopped by the memory limit; at two jobs it passed once (12.8 GB) and
was stopped once (13.6 GB). Local `precommit` sets `CARGO_BUILD_JOBS=1` for
the Clippy, enumeration and contract-test children it starts when all of
these hold:

- `CARGO_BUILD_JOBS` is not already set;
- the smallest readable memory bound is below 24 GiB:
  - on Linux: `MemTotal`, and the cgroup limit of this process's own cgroup
    and every ancestor named in `/proc/self/cgroup` (v2 `memory.max`, v1
    `memory.limit_in_bytes`), so a nested child limit below an unlimited root
    counts;
  - on Windows: a bounded (5-second), `OnceLock`-cached PowerShell probe chain
    spawned without a nested Job Object wrapper (`pwsh` `.NET`
    `GC.GetGCMemoryInfo().TotalAvailableMemoryBytes`, falling back to Windows
    PowerShell 5.1 `ComputerInfo.TotalPhysicalMemory` and
    `Win32_OperatingSystem.TotalVisibleMemorySize`), so physical RAM and the
    process's immediate Job Object limit are observed without `unsafe` FFI;
- the host reports more than one CPU.

A host whose memory or CPU count cannot be read is left alone. The run says
on stderr that the cap applies. Hosted `ci-policy` and the standalone
`cargo xtask check-file-policy` never apply it.

One kind of enumeration child is not held to one job (#14201). The cap exists
to keep two large units apart, and a `covered_by` build or listing that
selects only small integration tests of `ripr` has one: the `ripr` library.
The test programs depend on it, so they start only once its metadata is
written and compile beside its code generation, not beside its analysis. Such
a child runs with `CARGO_BUILD_JOBS` set to the CPU count, at most 4 (the
widest count measured). The decision is made from the host's memory and the
child's arguments, and keeps the one-job cap unless all of these hold:

- the host has at least 15 GiB of memory (the exception was measured on a
  host reporting 15.7 GiB, where the four-job build peaked at 12.6 GiB in
  use, 1.6 GiB above the one-job build). A host below that keeps the one-job
  build, which is the same check at the lower job count, not a skipped one;
- the arguments are `test`, exactly one `-p`/`--package` naming `ripr`, one
  or more `--test NAME`, and otherwise only `--no-run`, `--locked`,
  `--offline` and test-name filters before `--`;
- every `NAME` is a plain identifier whose program source is readable and
  at most 4 MiB: the root `crates/ripr/tests/NAME.rs` plus every file the
  root mounts, one level deep, by a `#[path = "…"]` attribute or a
  `mod name;` item that starts a line. A mount that cannot be read, a
  `cfg_attr` that names `path` or does not end on its line, and a line that
  starts with `include!` keep one job.

When the first two hold and only the third fails, precommit says so on
stderr, once for each distinct reason, naming the first selected program
that is over the limit (with its size and the limit) or whose size could
not be determined. The build or listing then runs at one job; it is slower, not
skipped.

So `--lib`, `--bin`, `--bins`, `--tests`, `--benches`, `--examples`,
`--all-targets`, `--doc`, a selection with no `--test` (Cargo's default
targets include the library unit tests), any other flag and any `xtask`
selection keep one job. The mounts are read as text, line by line. Files that
the mounted files mount themselves, a `mod` item a macro writes and the
directory an inline module gives its children are not followed. The size limit is a guard
that keeps a second large unit away from the library, not a memory bound.
It was 2 MiB at first, which kept `cli_smoke` (3.1 MB with its mounts then;
1.17 GB and 20 s to build alone at one job) at one job. The grouped
`suite_*` programs gain files daily and came within 2% of that limit, so
it is 4 MiB, from the third measurement below. No program over 3.2 MB has
been measured beside the library, and no build where several programs near
4 MiB compile at once; the measured suites were at most 2.07 MB each.

Measured on a 4-core, 15 GB host after an edit under `crates/ripr/src`, for
the nine-target build `cargo test --no-run -p ripr --test …`
(`causal_delta_fixture`, `cross_crate_reach`, `kani_report_cli`, `mcp_stdio`,
`npm_consumer`, `portable_consumer_packet`, `related_window_near_owner`,
`starter_examples`, `uncertain_delivery_helper`):

| Build | Jobs | Wall | Largest process | Container peak |
| --- | --- | --- | --- | --- |
| `CARGO_INCREMENTAL=0` | 1 | 252 s | 8.04 GB | 8.89 GB |
| `CARGO_INCREMENTAL=0` | 4 | 193 s | 9.38 GB | 10.09 GB |
| incremental, comment-only edit | 1 | 52 s | 6.34 GB | 11.81 GB |
| incremental, comment-only edit | 4 | 46 s | 6.11 GB | 8.65 GB |

The largest process is the `ripr` library `rustc` in every row. It is larger
at four jobs because its own code generation runs in parallel, not because
another unit ran beside it. That is also where the time goes: at one job the
same rebuild with `mcp_stdio` as the only target took 249 s, so the nine test
programs cost seconds and the saving is the library's own. The container
figure includes page cache. A build with a cold `target/`, where dependencies
also compile side by side, was not measured.

The library grows, and the peak grows with it. Measured again on 2026-12-31
on the same kind of host (4 cores, `MemTotal` 16,473,216 kB), for the build
precommit then selected, `cargo test --no-run -p ripr --test …` (`suite_c`,
`suite_j_l`, `suite_m`, `suite_n_p`, `suite_q_r`, `suite_s_z`,
`suite_typescript`, `typescript_new_default_mock`), after a comment-only edit
to the library:

| Build | Jobs | Wall | Largest process | Memory in use, peak |
| --- | --- | --- | --- | --- |
| `CARGO_INCREMENTAL=0` | 1 | 561 s | 10.57 GiB | 10.96 GiB |
| `CARGO_INCREMENTAL=0` | 4 | 406 s | 12.11 GiB | 12.61 GiB |

(An earlier version of this table gave the same readings as 11.09, 11.2,
12.70 and 12.9 "GB"; they are 11,086,616 and 12,699,100 kB of resident
memory and 11,225 and 12,909 MiB in use.)

The four-job peak is 12.6 GiB in use on that 15.7 GiB host, which leaves a
12 GiB host, the first floor, no room. Neither build was tried on a smaller
host, and the incremental rows were not measured again. The floor is 15 GiB:
the measured host keeps the exception, and anything reporting less, where
four jobs has not been measured, keeps one job. A machine sold as 16 GB that
reports under 15 GiB (memory reserved for graphics or firmware) is one of
those.

Measured a third time on 2027-01-01 on the same kind of host, for the size
limit: `cargo test --no-run -p ripr` with `--test` for all eleven `suite_*`
programs (0.67 to 2.07 MB each with their mounts) and `cli_smoke`
(3,214,836 bytes), four jobs, `CARGO_INCREMENTAL=0`, after a comment-only
edit to the library. It exited 0 in 349 s. The largest process, the
library's compiler, reached 12.87 GiB resident, and memory in use on the
host peaked at 13.40 GiB. In no 2 s sample did the compilers running
together hold more than 12.85 GiB resident, under the 12.87 GiB the
library's compiler reached alone. So in this run the twelve
test programs, built up to four at a time, were not seen to raise the peak;
a spike shorter than the sampling interval would not show. One run; the
one-job build of this selection was not measured. The in-use peak is
0.8 GiB above the day before, and the library's compiler is 0.76 GiB above
it, which accounts for the rise. That peak leaves
2.3 GiB on this host and 1.6 GiB on a host at the 15 GiB floor. One run per row; the saving is about a quarter of
a full rebuild and little for an incremental one. The preparation key of each
child carries the job count that child is started with.

### Rule 9: local `precommit` skips selectors of packages the change cannot reach

A run that Rule 6 does not skip would still build every package's test
targets just to list their names. On a 4-core, 15.7 GB host with one Cargo
job (main `4125af6e`, #14201), a one-line edit in `crates/ripr/src` spent
21 s, 236 s and 569 s building the `repo-policy`, `ripr` and `xtask` test
targets for enumeration. The `xtask` and `repo-policy` names cannot change
from that edit.

A test listing comes from the files a package compiles: those under its own
directory, and any file it pulls in from elsewhere with `#[path = ".."]` or
`include!("..")`, followed through the files those reach. Local `precommit`
computes, for each workspace package, whether a changed path (including the
old path of a rename) lies under its directory or under the directory of
such a pulled-in file. It does so only when all of these hold:

- the composition is not `ci-policy` and Rule 6 did not skip;
- the change set is complete and holds at most 512 paths;
- the impact plan does not widen to the workspace, and no workspace-wide Rust
  control file changed;
- no changed path lies under `policy/`, and no `Cargo.toml` changed (a
  member manifest can change the features a dependent compiles with);
- no workspace package is a procedural-macro crate; no reached package holds
  an attribute naming `macro_export` in a file outside its `tests`, `benches`
  and `examples` directories (only a library exports one to dependents); no
  changed file (`include!` can splice in any extension) does so in the
  working tree or at the merge base; no changed `.rs` file is unreadable in
  both, or present at the merge base but unreadable there; and no change lies
  inside a package the scan cannot read (a dependent's tests could expand
  such a macro);
- the workspace package graph is known.

A selector with exactly one `-p`/`--package` value naming an unreached
package, applicable on this host, is not built or listed. Its report row
reads `applicable; not_enumerated; package_unreached_by_local_change;
not_listed` and carries none of the tokens that mean a listing ran. The
packet-coverage check does not demand that row's subjects, the run retains no
coverage subject sidecar, and the `precommit-v2` report names the unreached
packages under `skipped`. A selector of any other shape (`--manifest-path`,
`--workspace`, several packages, a joined `-pNAME` or `--package=NAME`) is
validated as before, and so is every selector of a reached package.

The reach is read from Rust code with a small lexer, so comments and string
contents do not count. It over-approximates: each place a `#[path]` or
`include!` may resolve to counts, existing or not; a pulled-in file that
may declare an out-of-line child module (any `mod` without an inline body,
including `mod $name;` in a macro) brings in its whole directory, whose Rust
files are scanned in turn; a `#[path]` (plain, raw-string or inside `cfg_attr`) is resolved from
every inline-module nesting depth, and a package is reached when one of its
files cannot be read or holds an `include!` or `#[path]` whose argument is not
a plain string literal (`include!(concat!(..))`, a macro metavariable, an
escaped literal), or when a line outside its manifest's dependency, `patch`,
`replace` and `metadata` tables holds `..` or a backslash, or names `path =`
or `build =` with an absolute value (a target or build-script path may leave
the package; read without parsing quotes). A `target` or hidden directory
directly in a package root is not scanned; a symbolic link inside a package
makes it reached. `include_str!` and `include_bytes!` with a literal argument
count as reach too, since a macro can turn data into test names. Over-reaching only costs a
build. Hosted `ci-policy` and the standalone `cargo xtask check-file-policy`
build and list every applicable selector.

### Rule 10 — Complementary native inventories in Linux qualification

This rule applies when the packed route is selected. Until its activation,
the installed workflow continues to run the full standalone policy.

`ci-policy-native gate` runs the hosted policy composition. Before Cargo
enumeration it validates every selector declaration and the ordinary source
and path rules. It enumerates all entries except the applicable explicit
`cargo test -p ripr` library and integration selectors supported by the
packed reader. Other packages, forms such as doctests and host exclusions
retain their normal treatment. The gate checks the common packet subjects,
reports `full_proof_pending` and withholds the retained coverage sidecar.
Environment settings cannot select this mode for `ci-policy`,
`check-file-policy` or local `precommit`.

The packed producer clears `RIPR_LIB_TEST_AREAS` before its build. On the
same runner, verify the packed producer and runtime closure before invoking
`target/debug/xtask ci-policy-native ripr`. This command repeats the ledger
partition, checks the producer's subject and executable digests and uses
Cargo's original package, target and filter arguments for every distinct
native listing. Cargo reports JSON compiler events from that very listing.
The compiler wrapper admits toolchain queries only. A dirty unit, a different
recursive feature set, profile, package or executable, an ambiguous selector
or a failed listing stops qualification. The native packet subjects remain
mandatory. One successful exact listing may serve repeated declarations.
Every declaration retains its ledger line and host, including Linux.

Each command has a 1,170 second work budget and preserves the existing
child timeout and bounded lock retries within it. Cleanup errors propagate.
The commands publish separate `file-policy-native-{gate,ripr}.json` reports
under `target/ripr/reports`, using exclusive temporary files, and write
`native_inventory` to the step output only after validation. The protected
result requires both current successful jobs, matching ordered declaration
digests and counts, ledger, lockfile, repository, checkout, tree, run,
attempt and plan digest. The packed summary also binds the producer digest.
For each compatible selector, Result filters the complete Nextest list in
the same partition-one upload the verifier used. For other applicable
selectors it reads the original libtest output retained by the gate. Both
inventories must match their filters and agree on overlapping selections
for each target. Receipt version 3 requires these comparisons.
Standalone diagnostic receipts and previous-attempt listings carry no
authority here. Test execution, shard verification and doctests remain
separate requirements. Rollback restores the complete `ci-policy` command
and removes the complementary result requirement in the same change.

### Rule 11: local `precommit` lints the `ripr` lib tests in passes on a memory-constrained host

Rule 8's cap keeps two large units apart. It does not make one unit smaller:
on a 4-core, 15 GB host (main `8d8c9cb1`, #14201) the `clippy-driver` that
checks the `ripr` lib-test unit for `clippy -p ripr --all-targets` reached
13.0 GB and was stopped by the memory limit, 1,920 s into a `precommit` run
for a one-line edit. The lib test module files carry area gates (#17707):
with `ripr_lib_test_skip = "<area>"` set, that area's files leave the unit.
Linted with no gated area the unit peaked at 9.1 GB; with a quarter of the
gated source, 10.0 to 10.6 GB.

When the smallest readable memory bound (Rule 8) is below 24 GiB,
`RIPR_PRECOMMIT_WHOLE_CLIPPY` is not set, and the impact plan lints `ripr` as
a package, local `precommit` replaces `clippy -p ripr --all-targets` with:

1. `clippy -p ripr --lib --bins --examples` with one literal `--test NAME`
   per enabled integration target from Cargo metadata, followed by
   `clippy -p ripr --bins --profile test`. This includes suites and
   standalone tests. Suite members declared with `test = false` remain
   available by name. A wildcard would select them again as separate
   programs, and `--tests` would also select the whole lib-test unit.
2. `clippy -p ripr --lib --profile test --message-format=json` once per area
   group, each pass skipping the other groups' areas through Clippy's own
   `--cfg` arguments. The gated areas are split into four groups of similar
   source size. A gated file and the modules below it are linted in exactly
   one pass and every other file in all of them. `ripr_lib_tests` stays
   unset, so no lint is switched off.

All calls keep `-D warnings`. A pass does not hold the other groups' tests,
so `dead_code`, `unused_imports` and `unused_macros` can fire there for an
item only those tests use. The whole unit uses an item exactly when some pass
uses it. A finding of one of these three lints is therefore set aside only
when another pass shows the flagged place in use: that pass held the file,
reports nothing of the same lint on that place, and flags nothing that holds
the place. rustc reports an unused item once and stays silent about what it
holds: the fields and variants of a type, the items of a trait, anything
declared inside a function or constant body. So a pass shows nothing about a
place, and the finding stays, when the pass flags an item whose source extent
(read from the file's syntax tree) encloses the place, an item the finding's
own diagnostic marks beside it, or an item an `impl` header beside it names;
an extent that cannot be read counts as enclosing. A finding on an item
declared inside a function, constant or closure body always stays: such an
item can be used only there, and rustc is silent about it under an unused
owner. So does a finding on code made by a macro call that sits inside a
body or inside another macro call's tokens, and a finding below an item whose
name starts with `_`, which rustc does not report itself. A pass that flags
an item inside the macro call that made a place shows nothing about the
place either: a macro can name the owner by an argument. Code a macro made counts
only for the passes that hold the files of the macro calls that made it. File names are compared with `.` and `..`
resolved, because a `#[path]` keeps its spelling in diagnostics and
dependency files. Each flagged place of a diagnostic is judged on its own,
and the part of its range that no pass shows in use fails the run.

Which files a pass held is the unit's dependency file, written after a mark
file made when the pass started (in `debug/deps`, or
`debug/build/ripr/<hash>/out` from Cargo 1.100), less the gated files of the
areas the pass skips and less everything in those files' module directories:
rustc lists a file it opened and then left out by the file's own gate, and
a file something only read with `include_str!`. On main `972b00d5` plus this rule, the four passes reported
2,656 places for the three lints and none remained after judging, as the
whole-unit lint is clean there.

Everything else fails the run: any other error of any pass; a failed pass
that is not shown to have finished, which needs Cargo's closing
`could not compile ... due to N previous errors` line with N equal to the
error diagnostics read and no `process didn't exit successfully` or signal
text after Cargo's last JSON line (a compiler stopped from outside may
already have printed some findings, and Cargo still names a count for it);
truncated or unparseable output; a usage finding
without a primary range or in a file its own pass did not compile; and, when
any usage finding exists, any pass, passing ones included, whose dependency
file cannot be identified. The failure shows the findings that were read and
names `RIPR_PRECOMMIT_WHOLE_CLIPPY`.

Three forms of the setting are read, and a file may use one of them, once.
The one-line file
gate `#![cfg(not(ripr_lib_test_skip = "<area>"))]` leaves the file out of a
pass that skips the area. The same gate joined with one feature,
`#![cfg(all(not(ripr_lib_test_skip = "<area>"), feature = "<name>"))]`, is
read the same way when `default` names the feature, because the passes build
with the default features; otherwise staging is not used. An inner
`cfg_attr` whose predicate line is
`any(not(test), ripr_lib_test_skip = "<area>"),`, directly between the
`#![cfg_attr(` line and an `expect(` or `allow(` line, keeps the file in the
unit with lints relaxed while the area is skipped (the dormant Go parser,
#6352). No pass skips such an area, and its test files are linted in every
pass: a pass that skipped it would be silent about dead code in that file,
in the modules below it wherever they are mounted, and in everything only
that code reaches.

Staging is not used, and the single `--all-targets` call runs as before,
when `cargo metadata` cannot be read, when `CARGO_BUILD_TARGET` or
`RIPR_LIB_TEST_AREAS` is set, when
a file under `crates/ripr/src` sets `ripr_lib_test_skip` in a form not read
here (it could leave a file out, or quiet it, unseen), when
`RIPR_PRECOMMIT_WHOLE_CLIPPY` is set to anything but `0`, when the `ripr`
package has a target the two calls of step 1 do not cover (a bench, a
test or example with `bench = true`, an example built as a test, a binary
or library without unit tests, a target with required features or multiple
kinds), when the library, binaries or enabled integration tests are absent,
when the manifest and metadata disagree on integration tests or a name
cannot be passed literally, when fewer than two groups exist, for a plan that widens to
workspace Clippy, and for every other package. Hosted lint is unchanged.

The set-aside rule rests on how rustc reports the three lints; three reviews
each corrected it, so it is a local shift-left check and not the authority.
Hosted qualification lints the whole unit and decides. Known not covered: a
lint or error that fires only when test files of two different groups are in
one unit, such as an `#[expect]` of a usage lint that every pass fulfils and
the whole unit does not; one ungated file mounted both below a gated module
and elsewhere; and a module below a gated file that a `#[path]` places
outside the gated file's module directory, when something else reads it with
`include_str!`.

The rule errs toward failing. Two shapes are known to fail on a tree the
whole unit accepts: a Cargo configuration file that sets `build.target`
(the pass file lists are then not found), and a method whose `impl` names a
type that shares its name with an unrelated type another pass flags. Both
failures name `RIPR_PRECOMMIT_WHOLE_CLIPPY=1`. A finding about code one macro
call made is confirmed only by a finding about the same call.

### Rule 12: the hosted gates job leaves test selectors to the test shards

This rule applies to a hosted run whose required tests run in
`rust-test-shards.yml`. Building the `ripr` and `xtask` test programs again in
the gates job, only to list their tests, took 21 minutes per run (#20418).

- `ci-policy --covered-by-in-test-shards` leaves an applicable selector to the
  shards when it has exactly the form `cargo test -p <package>` with one of
  `--lib`, `--bin <name>`, `--test <name>` or `--example <name>`, at most one
  name filter and `--locked` and `--offline` at most once each. Package and
  target names are plain: ASCII letters, digits, `-` and `_`. A pattern, a
  package spec or an operand such as `--test bin/xtask` is not one, because its
  text could match a target of another kind. It builds and lists every other
  selector as before. Each row it leaves says `left_to_test_shards`, the
  report names the remaining check, and the run retains no coverage subject.
- `verify-test-shards --check-covered-by` decides with the same function on the
  same checkout. Each selector must match at least one test that the shards
  listed and ran in the named program. The packet subjects stay mandatory.
  A selector without a match, or a ledger that leaves none, fails the run.
- The workflow passes the first option only when shards run, and the shard
  verifier always gets the second. A contract test binds the pair. Standalone
  `ci-policy`, `check-file-policy` and local `precommit` never use this mode.

The check is stricter than a Cargo listing in two ways: an ignored test does not
count, and a target that the workspace does not test on its own (`test = false`)
does not count, because neither runs in the required tests.

### Rule 13: local `precommit` can leave the `ripr` lint to the hosted job, and then reports pending

On a host below 24 GiB a one-line `crates/ripr/src` edit spent about 1,650 s
of a 3,143 s local `precommit` run linting `ripr`: 296 s and 175 s for Rule
11's two other-target calls, 1,038 s for its four lib-test passes and 140 s
for the Rust-only library Clippy (#14201). The `Focused checks (format,
Clippy, goldens)` job of `focused-tests.yml` runs
`cargo clippy --workspace --all-targets -- -D warnings` and
`cargo clippy -p ripr --lib --locked --no-default-features --features lang-rust -- -D warnings`
on a dispatched branch.

The opt-in is the environment variable `RIPR_PRECOMMIT_HOSTED_LINT` set to
exactly `1`. Any other value, or none, leaves the run as Rules 1 to 12
describe. It applies to the `local_precommit` composition only; `ci-policy`
and the native gate ignore it. It applies on an x86_64 Linux host only. The hosted
job runs on `ubuntu-latest`, so it does not lint code built only for Windows,
macOS or another processor such as aarch64. On any other host the variable is
ignored: the full local lint
runs, and one line says the variable was ignored and why. With it on, the
lint stage:

- with a workspace plan, does not run the workspace Clippy. Nothing is then
  linted here, `xtask` included: the hosted job runs the same workspace
  command;
- with a per-package plan, does not run the `ripr` package Clippy, staged or
  whole, and runs every other impacted package's Clippy here as before;
- does not run the Rust-only `ripr` library Clippy.

Policy gates, diff checks and the `ripr` contract tests are unchanged.

A step that is left out is not a step that passed:

- each one is a `skipped` row that names it and ends `left to the hosted
  Focused checks job`, and none is in the report's command list;
- the report status is `hosted_lint_pending`, not `pass`, and the report
  carries the steps, the job name and the dispatch command
  (`hosted_lint`). The markdown report has the same text;
- the process exits 0 and prints once, at the end, which steps were not run
  and not passed, the command
  `gh api -X POST repos/EffortlessMetrics/ripr-swarm/actions/workflows/focused-tests.yml/dispatches -f ref=<branch>`
  with the current branch filled in when `HEAD` is a branch with a plain
  name, that the ref is the branch name on the remote, and that these
  changes must be committed and pushed first and the job must succeed on the
  commit that holds them before `merge-ready` is applied;
- `precommit` also reads staged, unstaged and untracked files, and the
  hosted job lints only what is pushed. When the change set has any such
  file the report says so (`uncommitted_changes`) and the closing text adds
  `This run included uncommitted changes; the hosted job lints only what is
  pushed.`;
- one line before the lint stage says that the workspace, `ripr` and
  Rust-only `ripr` library Clippy steps of the plan are left out. It is
  printed only when the plan has such a step;
- when the plan selects none of the three steps the status stays `pass` and
  the report names no hosted job;
- a run that fails keeps its failure status. Its report names no hosted job:
  a step the opt-in left out is listed as `was not run`, like any other
  unrun step. The line printed before the lint stage may already have named
  the job on standard error.

Claim boundary: `hosted_lint_pending` is pre-queue evidence the person must
still obtain. Nothing in the local run observes the hosted job, so the report
says pending, not pass. The merge-queue lint remains the authority.

In a per-package plan `xtask` and every other package stay local; a workspace
plan is left to the hosted job whole, `xtask` included. Every unit of
`cargo check -p ripr --all-targets` is in the `--workspace --all-targets`
unit graph with the same features, for workspace members and for external
dependencies, and the Rust-only command is the same text (unit graphs
compared under #14201). The workspace command is the hosted command itself,
so leaving a workspace plan to it drops nothing on x86_64 Linux. A build
for another target chosen through Cargo configuration, or a host with
another C library such as musl, is not detected; the hosted job lints the
x86_64 GNU Linux build only.
`-p xtask --all-targets` is not the same build: in
the workspace graph `ripr-contract` also has the feature `test-fixtures`, and
`libc`, `rmcp` and `tokio` have more features, so a finding of the package
build need not appear in the workspace build.

## Decisions

1. **Bound by attempts and by summed duration.** Adopted: both
   `LOCK_WAIT_RETRIES` and `LOCK_WAIT_CEILING`, with the sum taken from
   recorded attempt durations. Rejected: an attempt bound alone (about 3.5
   hours of waiting) and a wall-clock read (untestable without a clock seam).
2. **First-line anchoring.** Adopted: classify only the validator's own first
   line. Rejected: searching the whole error, which lets quoted cargo output
   mislabel a real failure as infrastructure.
3. **Defer, do not skip.** Adopted: run the remaining stages so one lock wait
   does not hide later findings, then fail. Rejected: passing, or stopping at
   the lock wait.
4. **Reuse preparation, retain native acceptance.** Only successful, explicit
   members in the same launch context may omit their redundant build. The
   native listing and each selector's validation still decide acceptance.

5. **Skip by change-set premise, disclosed.** Adopted: the premise that
   already skips local Clippy, with the skip written into both reports.
   Rejected: enumerating on every local run (the build does not fit a 15 GB
   container), and skipping silently or on an incomplete change set.
6. **Resolve library selectors in source locally, disclosed.** Adopted: a
   narrow grammar with a fall back to the build for anything else, and a row
   that cannot be read as a listing. Rejected: dropping the selector from
   local runs (a renamed module would pass), and moving the tests to an
   integration target (they exercise private items).
7. **Cap jobs from host memory, overridable.** Adopted: an environment
   variable on the children, so recorded commands are unchanged and an
   explicit `CARGO_BUILD_JOBS` wins. One job, because two jobs was
   measured to pass once and fail once. Rejected: relying on each session to
   remember the variable, and two jobs. A build of only small `ripr`
   integration tests has one large unit and is exempt (#14201). Rejected:
   exempting `xtask` integration tests (they build the large `xtask` binary
   and were not measured), and exempting by package alone with no bound on
   the size of a test program.
8. **Skip unreached packages by the same premise, disclosed.** Adopted:
   Rule 6's premise per package, with `#[path]`/`include!` reach followed and
   read conservatively as text. Rejected: skipping by the Cargo dependency
   graph alone (a dependent's names do not change with its dependency's
   source, but a `#[path]` into it can), and resolving every binary and
   integration-test selector in source (a substring filter over a whole
   target needs the complete module tree, which macros hide).
9. **Require package-native compatibility.** The same named test can occur
   in a workspace unit with different dependency features. Cargo must select
   the prepared unit in the package-specific invocation without a build.
10. **Lint the lib tests in passes, judged together.** Adopted: the existing
   area gates, set through Clippy's arguments so no other unit is rebuilt,
   with the three usage lints kept on and judged across passes. Rejected:
   `RIPR_LIB_TEST_AREAS` (it reruns the build script, which rechecks the
   library and its 660 dependents on every pass, and it allows the three
   lints), reporting the lib-test lint as not run on a small host, and
   relying on each session to add swap.

Decision 11 is recorded with Rule 12's text after the acceptance examples.

12. **Leave the `ripr` lint to the hosted job only on request, and say
   pending.** Adopted: an explicit opt-in on x86_64 Linux whose report status is
   `hosted_lint_pending` and whose left-out steps are `skipped` rows, limited
   to the commands the hosted job repeats unit for unit. Rejected: making it
   the default on a small host (the local run would stop linting `ripr`
   without anyone choosing that), reporting `pass` with a note (a reader of
   the status alone would take the lint as run), a non-zero exit (the
   remaining local checks did pass and scripts would read it as a failure),
   honouring it on Windows, macOS or another processor (the x86_64 Linux job
   does not lint code built only there), and, in a per-package plan, leaving `xtask` to the hosted job
   too (its dependency features differ in the workspace graph; a workspace
   plan is left whole, `xtask` included, because the hosted command is the
   same one).

## Required Evidence

- Unit tests pin the retry bound with a negative experiment (a lock that never
  clears fails distinctly after `LOCK_WAIT_RETRIES + 1` calls), that a real
  timeout and a stale lock line are not retried, that every attempt and its
  duration are recorded, and that a spoofed phrase and an unresolved pointer
  do not classify as instrument failures.
- The ceiling test pins an early stop that names the ceiling, the exact-ceiling
  boundary, a sub-ceiling sequence that retries to completion, and a single
  over-ceiling non-lock timeout (stderr shows `Compiling`, no lock line) that
  is neither retried nor labeled as the ceiling. A lock-wait attempt that
  reaches the ceiling is labeled a ceiling failure, per Rule 2.
- Composition tests drive `run_composition_in` and pin the deferred failure as
  `infrastructure_failure` after the diff checks and selected Clippy run, and a
  real policy failure alongside as `source_or_policy_failure` with no later
  stage.
- Preparation-reuse tests pin explicit library, binary and integration-test
  membership; unchanged native listing arguments; targetless, unsupported and
  foreign-host boundaries; every unsuccessful combined-build outcome; and
  missing or changed launch context before seeding or sibling reuse.
- Native preparation evidence must identify its package and target coverage.
  Single-package fixtures do not establish freshness after cross-package
  builds or headroom within the listing deadline. Performance claims require
  measured compilation or elapsed time for the claimed scope.

- The skip decision is pinned as a table in both directions, including a
  rename away from a Rust or policy path, an incomplete change set and
  `ci-policy`. A composition test observes the decision handed to the policy
  leg and the published `skipped` row. Unit tests pin that the skipped mode
  never calls the enumerator, still refuses a malformed declaration, retains
  no subject, and publishes a row that cannot be read as coverage.
- Source resolution is pinned on a generated workspace: the grammar, a
  declared module with tests, and the shapes that must not resolve (renamed
  module, feature condition, conditional test, syntax error, nested file
  module, and an unconditional test beside a test, a module or a nested test
  under a condition not evaluated, another test attribute, a macro
  invocation, an attribute macro on the test or on another item, or a
  non-standard derive). A host-condition test pins that `unix`, `windows`, `not(..)`,
  `target_os` and a conditional nested module list exactly what this host
  builds. One test
  resolves the shipped `ripr` selector in this repository. A policy test pins
  that a resolved selector is not handed to the builder, that the remaining
  selectors are, and that the resolved row cannot be read as a listing.
- The job-cap decision is pinned as a table (explicit count, the memory
  boundary, unreadable memory or CPU count, one CPU), the memory parsers
  on exact and malformed inputs (Linux `/proc/meminfo`, cgroup limits, and
  Windows positive-integer byte/KiB outputs including UTF-8 BOM handling),
  the Linux cgroup walk (v2 and v1, child limited under an unlimited root,
  parent limited, a sibling's limit ignored), and the Windows probe fallback
  chain and live native Windows detection.

A source path that violates file policy fails the check before Cargo prepares or
lists selectors. The report names the violating paths, discloses that enumeration
did not run, and withholds the retained coverage subject. After path validation
succeeds, the existing enumeration mode and packet acceptance checks apply.

## Non-Goals

- Changing any retry bound, the ceiling, a classification prefix, or the
  deferral behavior.
- Scoping enumeration to the packages a Rust change impacts, or lowering the
  memory the library test build needs.
- Resolving `--bin` or `--test` selectors in source, or evaluating `cfg`
  conditions beyond `#[cfg(test)]`.
- Enumeration budgets for non-lock timeouts, or the host-scoped selection
  rules (RIPR-SPEC-0191).
- Killing or inspecting the process that holds the lock.
- A claim about product analysis, runtime mutation outcomes, or gate sufficiency.

## Acceptance Examples

1. A lock that clears on the fourth attempt: enumeration completes and is not
   timed out.
2. A lock that never clears: 7 spawns, then `covered_by_lock_wait_timeout`,
   an instrument failure, not a pass.
3. Three lock-wait attempts whose durations sum past 90 minutes: retrying
   stops after three, and the failure names the ceiling.
4. A timeout whose stderr shows `Compiling` after the lock line: one spawn,
   `covered_by_instrument_timeout`.
5. `precommit-v2` with only a deferred instrument failure: the diff checks and
   Clippy run; the report is `infrastructure_failure`.
6. The same with a failing later policy gate: `source_or_policy_failure`, not
   infrastructure. A later diff-check or Clippy failure instead carries its own
   kind, with the instrument text only in limitations.
7. A successful combined library/binary/integration-test build in a stable
   context: its explicit members omit their individual builds, but all three
   original native listings remain. A targetless or feature-changing selector
   still receives its normal preparation.
8. The combined build fails, times out or has no status, or its launch context
   cannot be matched: affected members retain their individual preparation.
   A later missing selected test still fails even if preparation succeeded.

9. Local `precommit` with only `docs/guide.md` changed: no test binary is
   built, `file-policy.md` has the `not_enumerated;` row, the run can pass.
   With `crates/a/src/lib.rs` or `policy/non-rust-allowlist.toml` changed, or
   under `ci-policy`, enumeration runs after source validation succeeds.
10. Local `precommit` with `xtask/src/main.rs` changed: the `ripr` library
   selector is resolved in source and its row says `not_listed`; the other
   selectors are built and listed. If the named module were renamed, the
   selector would go to the build-and-list path and fail there.
11. Local `precommit` on a 4-core host with 16 GiB: Cargo children run with
   `CARGO_BUILD_JOBS=1`. With `CARGO_BUILD_JOBS=4` set, or on a 32 GiB host,
   nothing is imposed. On the 16 GiB host the combined build
   `cargo test --no-run -p ripr --test mcp_stdio --test npm_consumer` and
   the listings of those two selectors run with `CARGO_BUILD_JOBS=4`;
   adding `--lib` to the selection, or a test whose source with its
   mounted files is over 4 MiB, puts it back to 1. On an 8 GiB or 14 GiB host all of them run with 1.
12. Local `precommit` with only `crates/ripr/src/analysis/sort.rs` changed:
   the `xtask` and `repo-policy` selectors are not built and their rows say
   `package_unreached_by_local_change`; the `ripr` selectors are built and
   listed. With `crates/ripr/src/agent/loop_commands.rs` changed instead,
   `xtask` (which compiles that file through `#[path]`) is listed too.
13. In hosted qualification, a Linux declaration and two Unix declarations
    with the same command retain three independent ledger identities. A
    Windows-only declaration remains inapplicable. A reused executable with
    a changed transitive feature, stale run or narrowed library is refused.
14. Local `precommit` on a 4-core host with 15 GB and
   `crates/ripr/src/analysis/sort.rs` changed: `ripr` is linted by two
   other-target calls and four lib-test passes; no call names
   `--all-targets` for `ripr`. A helper only one group's tests use is
   reported by three passes and not by the fourth, and the run passes. An
   unused import in a gated test file is reported by its one pass, and the
   run fails with that finding. A field that the one pass building its
   struct never reads is reported there while the other passes report the
   struct, and the run fails with the field's finding. A pass whose compiler
   is stopped after printing a finding fails the run. A function declared
   inside a helper that only one group uses is reported by that group's pass
   while the others report the helper, and the run fails with the inner
   function's finding. With `RIPR_PRECOMMIT_WHOLE_CLIPPY=1`, or on
   a 32 GB host, the single `--all-targets` call runs.
15. Local `precommit` with `RIPR_PRECOMMIT_HOSTED_LINT=1` on the branch
   `topic/hosted-lint`, with `crates/ripr/src/lib.rs` and `xtask/src/lib.rs`
   changed: one Clippy call is made, `-p xtask --all-targets`. The report
   status is `hosted_lint_pending`, `skipped` has `Clippy for ripr left to
   the hosted Focused checks job` and the Rust-only row, no `-p ripr` Clippy
   is in the command list, and the report and stderr give the dispatch
   command ending `-f ref=topic/hosted-lint`. The edits are not committed,
   so the text says the run included uncommitted changes; with them
   committed it does not. With only `rustfmt.toml` changed (a workspace
   plan), no Clippy call is made, `xtask` included, no Clippy row is in the
   command list and the status is pending. With only
   `docs/guide.md` or only `xtask/src/lib.rs` changed, the status is `pass`
   and no hosted job is named. With the policy gate, the `xtask` Clippy or
   the `ripr` contract tests failing, the status is
   `source_or_policy_failure` and the row reads `Clippy for ripr was not
   run`; with a deferred instrument failure it is `infrastructure_failure`
   with the same row. `ci-policy` with the variable set runs as without it.
   On Windows, macOS or aarch64 Linux the variable is ignored and all three
   Clippy calls are made.

Source resolution precedes combined preparation: only the native remainder may
reuse preparation, source-resolved rows remain explicitly not listed, and the
combined observations retain declaration order. Local Cargo job caps remain in
effect and form part of the effective preparation context.

11. **Read the shards' lists instead of a second build.** Adopted: the lists
   whose tests the verifier has already matched to complete JUnit reports.
   Rejected: a receipt from the gates job naming what it left, because both
   sides derive the same split from the same checkout.

## Test Mapping

- `xtask/src/policy/file_policy_test_lists_tests.rs`: rule 12's selector
  grammar, the split between both jobs, refused selectors and packet subjects.
- `xtask/tests/rust_gate_workflow_contract.rs::covered_by_selectors_are_left_only_to_a_verifier_that_checks_them`:
  the workflow side of rule 12.

- `xtask/src/precommit_v2.rs::tests::hosted_lint_mode_needs_the_exact_value_the_local_composition_and_linux`,
  `hosted_lint_off_or_ignored_runs_the_full_local_lint`,
  `hosted_lint_leaves_the_ripr_lint_out_and_reports_pending`,
  `hosted_lint_notices_say_what_is_pending_and_only_when_something_is`,
  `hosted_lint_is_pending_only_for_a_lint_it_left_out`,
  `hosted_lint_failure_keeps_the_failure_status_and_names_no_hosted_job` and
  `hosted_lint_dispatch_command_fills_in_only_a_plain_branch_name`: rule 13.

- `xtask/src/policy/file_policy_native_receipt_tests.rs` checks Rule 10
  across the current ledger, host applicability, packet subjects, deadlines
  and publication failure.
- `xtask/src/policy/file_policy_prepared.rs` checks the compiler stream,
  producer context, target and executable identities for Rule 10.

- `xtask/tests/file_policy_packet_acceptance.rs`: invalid source removes stale
  inventory evidence and starts no Cargo child; the repaired fixture enumerates.

- `xtask/src/policy/file_policy.rs`: rules 1 to 3 and the validator side of
  rule 5.
- `xtask/src/precommit_v2.rs`: rules 4 and 5, and the decision and
  composition side of rule 6.
- `xtask/src/policy/file_policy.rs::tests::successful_combined_preparation_replaces_only_member_builds`:
  successful member reuse, failed exit, timeout, missing status and capture
  error, with both native listings retained.
- `xtask/src/policy/file_policy.rs::tests::successful_combined_preparation_reuses_lib_and_keeps_uncovered_builds`:
  explicit library/binary/integration targets, targetless and feature-changing
  fallback, foreign-host exclusion and unchanged ordered listing arguments.
- `xtask/src/policy/file_policy.rs::tests::successful_combined_preparation_requires_unchanged_launch_context`:
  working-directory and environment changes, missing snapshots, and a context
  change between the first listing and sibling reuse.
- `xtask/src/policy/file_policy.rs`: the policy side of rules 6 and 7.
- `xtask/src/policy/library_selector.rs`: the resolver side of rule 7.
- `xtask/src/cargo_job_cap.rs`: rule 8, including
  `only_integration_test_selections_of_ripr_are_recognized`,
  `a_test_program_is_sized_with_the_files_its_root_mounts`,
  `the_measured_targets_are_sized_on_the_real_tree`,
  `a_large_or_unreadable_integration_test_keeps_the_cap` and
  `job_envs_pair_the_cap_with_a_bounded_small_test_count` for its exception.
- `xtask/src/policy/file_policy.rs::tests::covered_by_children_keep_the_job_cap_except_for_small_integration_tests`:
  the environment each `covered_by` child is started with under rule 8.
- `xtask/src/covered_by_reach.rs`: the reach side of rule 9.
- `xtask/src/precommit_v2.rs::tests::unreached_packages_are_computed_only_for_a_bounded_local_change_set`
  and `composition_passes_unreached_packages_to_policy_and_discloses_them`:
  the decision and composition side of rule 9.
- `xtask/src/policy/file_policy.rs::tests::selectors_of_unreached_packages_are_not_built_and_never_read_as_listed`:
  the policy side of rule 9, including the packet check with and without the
  mark.

- `xtask/src/policy/file_policy.rs::tests::source_resolution_precedes_native_preparation_reuse`:
  mixed source/native selectors, shared native preparation, retained listings,
  declaration order and explicit non-native coverage status.

## Implementation Mapping

- `xtask/src/policy/file_policy.rs`: `LOCK_WAIT_RETRIES`,
  `LOCK_WAIT_CEILING`, `lock_wait_note`, `capture_past_lock_wait`,
  `enumeration_result`, `validate_test_covered_by_with`,
  `is_covered_by_instrument_failure`.
- `xtask/src/policy/file_policy.rs`: `combined_preparation_plans`,
  `validate_test_covered_by_combined_with`,
  `validate_test_covered_by_warmed_with`, `PreparationKey`,
  `preparation_key`, `preparation_args_identity`, `enumeration_spawns`,
  `build_args_before_list` implement the preparation-reuse boundary.
- `xtask/src/main.rs`: `check_file_policy_deferring`,
  `finish_precommit_policy`, `PRECOMMIT_INSTRUMENT_PREFIX`.
- `xtask/src/precommit_v2.rs`: the deferred-instrument handling in
  `run_composition_in`; `coverage_enumeration` (rule 6).
- `xtask/src/policy/file_policy.rs`: `CoverageEnumeration`,
  `check_file_policy_with`, `coverage_for`, `retains_coverage_subject`,
  `coverage_disclosure_items` (rule 6); `partition_resolved_in_source`
  (rule 7).
- `xtask/src/policy/library_selector.rs`: `resolve_in_source` (rule 7).
- `xtask/src/cargo_job_cap.rs`: `capped_jobs`, `local_precommit_envs`,
  `job_envs`, `JobEnvs::for_cargo_args`,
  `selects_only_small_integration_tests`, `test_program_source_bytes`;
  `xtask/src/policy/file_policy.rs`: `covered_by_child_envs` (rule 8).
- `xtask/src/covered_by_reach.rs`: `unreached_packages`;
  `xtask/src/precommit_v2.rs`: `unreached_coverage_packages`;
  `xtask/src/policy/file_policy.rs`: `CoverageEnumeration::EnumerateReachedPackages`,
  `partition_unreached_packages`, `selector_package` (rule 9).

- `xtask/src/policy/file_policy_test_lists.rs`: `selection`,
  `partition_left_to_test_shards`, `check_selectors_in_test_lists` (rule 12).

- `xtask/src/precommit_v2.rs`: `HOSTED_LINT_VARIABLE`, `hosted_lint_mode`,
  `HostedLintMode`, `stages_ripr_clippy`, `hosted_lint_start_notice`,
  `has_uncommitted_changes`, `HostedLint`, `disclaim_hosted_lint`,
  `hosted_lint_dispatch_command`, `hosted_lint_notice` and the lint stage of
  `run_composition_with` (rule 13).

## Metrics

- `unit_test_pass_rate`: the mapped tests pass. Target: 100 percent.
