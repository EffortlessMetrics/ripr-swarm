# Validation Commands

Use the smallest validation set that proves the changed behavior, then inspect
the required hosted checks before merge. Do not equate a command inventory with
a requirement to run every command locally.

## Environment and shell

Identify the repository root, worktree, HEAD, actual shell, host/target platform
and toolchain before composing commands. Read `rust-toolchain.toml` rather than
copying a version from a retained session. Detect installed tools instead of
assuming Unix utilities or PowerShell cmdlets exist.

A PATH lookup miss alone does not establish that a tool is unavailable. Before
claiming it missing, inspect permitted configured and local toolchain locations
appropriate to the host, including process-local Cargo and rustup homes when
applicable. Verify the resolved executable runs and reports its version with a
matching toolchain configuration. Record the attempted location and result;
distinguish absent, present but unusable, and access denied. Do not read a denied
path or retry a denied source operation by another route. Use process-local
configuration when needed; do not install tools automatically or alter persistent
settings. A usable tool does not itself establish native-platform proof or a pass.

The shell determines grammar; the OS does not. Use PowerShell syntax when the
active shell is PowerShell, including PowerShell on Linux. Use the actual Bash
or POSIX grammar in Bash/WSL/Linux/macOS. A native Windows qualification still
needs a native Windows execution environment; WSL is not equivalent evidence.

Cargo writes normal progress to stderr. Neither stderr output nor a wrapper's
red icon establishes native command failure. Conversely, a success-looking test
line does not override a nonzero exit status. Read both the native status and
the terminal report; retain conflicting or missing evidence as an instrument
failure until reconciled.

PowerShell example, without a pipeline that obscures the native status:

```powershell
& cargo policy check-agent-skills
$commandExit = $LASTEXITCODE
if ($null -eq $commandExit) { throw 'Native command exit status missing' }
if ($commandExit -ne 0) { throw "Cargo exited $commandExit" }
```

In Bash, capture `$?` immediately after the command. If a pipeline is genuinely
necessary, capture its native command status before another command overwrites
it; `echo done` is not a test result. Do not discard a failed step because a
later command returned zero.

## Workspace linker temp redirect

`.cargo/config.toml` supplies workspace-relative `target/` fallbacks for
`TEMP`, `TMP`, and `TMPDIR`. Supplied environment values take precedence. Agents
and CI must create and select their owned temp directory before invoking Cargo;
use the Bash or PowerShell setup in [focused local iteration](../TESTING.md#focused-local-iteration).

The former `force = true` policy (PR #397) kept MSVC linker files off a full
system temp drive, but also overrode CI's leased temp directory and an agent's
explicit selection. Raw Windows Cargo now honors inherited system temp paths.
The managed setup retains off-system-drive behavior by explicitly setting all
three variables to a prepared directory on the selected build volume.

With a variable absent, its fallback still points at the checkout's `target/`.
If an external `CARGO_TARGET_DIR` is selected without preparing that fallback,
MSVC `link.exe` can fail with `LNK1104` naming `target/lnk*.tmp`. Prepare the
owned temp environment, or create the fallback before building:

```bash
mkdir <worktree>/target
```

`ripr doctor --profile source-build` warns when an effective workspace-relative
redirect selects an absent directory (#5280). An environment value selecting a
different path suppresses the warning for a non-forced entry. The same missing
configured path still warns, and a forced entry still wins.

An effective missing temp directory makes `std::env::temp_dir()` point at a
path that does not exist. Tests that create scratch crates under `temp_dir()`
must `create_dir_all` that root before an exclusive `create_dir` of the child;
a bare `create_dir` fails with ENOENT and names no path (`agent_stub_compiles`,
#6712).

## Parallel local Cargo proofs

Two worktrees that compile into one effective Cargo output directory can reuse
each other's fresh rlibs. Cargo freshness is mtime-based, so an artifact built
from another worktree's revision can look current and produce phantom
`E0432`/`E0063`/`E0560` errors or stale passes (#16372, #18026). A shared
directory on Windows also queues commands behind one file lock that is not
FIFO, so a deep queue can starve a single waiter for hours.

Allocate one private directory per worktree before the first compile:

```bash
export CARGO_TARGET_DIR="$HOME/tgt/<worktree-name>"
cargo xtask check-parallel-build-dir
```

Verified with `cargo metadata` on Cargo 1.100.0: `CARGO_TARGET_DIR` moves the
final artifacts, and with no separate `build.build-dir` the reported
`build_directory` follows it. A separate build directory can exist only when
one is configured elsewhere (`CARGO_BUILD_BUILD_DIR`, `build.build-dir` in a
config file such as the global `~/.cargo/config.toml`); in that case also set
`CARGO_BUILD_BUILD_DIR` to a private directory, and the guard checks both
reported directories. The `{workspace-path-hash}` template is accepted by that
setting in 1.100.0 (it expands to a per-workspace-path directory), but this
guard resolves only the directory Cargo reports. Create the workspace-local
`target/` directory too when the linker temp redirect applies (see above).

`cargo xtask` compiles the xtask binary into the effective target directory
before the guard runs, so that first compile already uses whatever directory is
set. Run the guard from a prebuilt xtask binary, or with the private directory
already exported, as above.

`cargo xtask check-parallel-build-dir` is the guard. It reads
`cargo metadata --format-version 1 --no-deps --offline` (`workspace_root`,
`target_directory`, `build_directory`) and `git worktree list --porcelain`,
canonicalizes every path so a symlink or junction is judged by its destination,
and refuses when the effective target or build directory

- lies inside another registered worktree, including its default `target/`;
- contains a registered worktree, such as a shared `~/wt`; or
- lies outside every worktree and its `.ripr-build-dir-owner` marker names a
  different live checkout: an existing directory inside a registered worktree
  or inside any Git checkout, such as a separate clone (the message names the
  marker file to delete if the claim is wrong). A marker naming a directory
  that is gone or is not inside a Git checkout is stale: the directory is re-claimed and the
  command says so. A passing external directory is claimed by hard-linking a
  complete marker into place, so only one of two racing worktrees wins and a
  later worktree pointed at it is refused. On a filesystem without hard links
  the claim falls back to an exclusive create.

Run it in the same environment as the proof, before compiling. It is an
operator helper and is not part of `cargo xtask precommit`: it spawns
`cargo metadata` and `git`, and a single checkout has nothing to guard. Its
tests run with
`cargo test -p xtask --bin xtask parallel_build_dir`. Two negative controls
bind the refusals to their checks: the shared-directory fixture is accepted
when the path identity check is replaced by one that never matches, and the
marker fixture passes until the marker names a live foreign owner.

Limits: outside registered worktrees the guard knows only the markers it wrote
itself, so a clone that never ran the guard is not detected when it shares an
external directory. Reclaiming a stale marker while three worktrees claim the
same directory at once can leave two of them believing they own it; the losing
reclaimer reports the collision. It does not stop a build that
overrides the directory after the check. Native Windows (junction aliases,
runner environment) has not had a leaf run of this procedure; that gap stays
open on #18026 until one is recorded. Linux symlink aliasing is covered by the
unit tests.

## Owned background work

Bind a background command to its task/session handle, candidate identity and
log destination. An unchanged report, missing final binary, process-name filter
or quiet interval does not show that the driver died or that children are
orphans. Check the original task's terminal result before retrying. Do not
label a process harmless without ownership, parent/driver and cleanup evidence.

Serialize Cargo operations that share a candidate worktree, target lock or
memory bottleneck. Do not start another broad run against a tree while its
verification is still consuming mutable files. Use separate workers/worktrees
for independent claims when available. Do not kill unrelated Cargo processes
or invent worker access.

A waiting command blocks its transition, not the parent goal. Advance another
ready claim or do independent read-only work. If every useful transition is
waiting, report it as in flight instead of repeatedly polling unchanged state.

## Local and hosted proof

Local proof is for fast discrimination and candidate shaping:

```bash
cargo xtask check-fast
cargo xtask precommit
```

Add the focused test, narrow compile and changed-surface checks required by the
claim. For `check-fast`, independently verify the diff selector and base before
using it as evidence. An empty or failed selector is not proof that nothing
needs testing.

On a host with less than 24 GiB of memory and more than one CPU, local
`precommit` runs its Clippy, `covered_by` and contract-test Cargo children with
`CARGO_BUILD_JOBS=1` and says so; set `CARGO_BUILD_JOBS` yourself to override.
In a 4-core, 15 GB container, whole-workspace Clippy was stopped by the memory
limit at the default job count and once at two jobs (#13705). A `covered_by`
build or listing that selects only small `ripr` integration tests
(`-p ripr --test …`, each at most 4 MiB with the files its root mounts) has one large unit and
runs with up to four jobs instead on a host with at least 15 GiB
(below that it runs at one job, like the other children). When a test
program over the size limit puts such a build back to one job, precommit
names it on stderr
(RIPR-SPEC-0280 Rule 8, #14201).
`CARGO_INCREMENTAL=0` keeps `target/` from filling a small disk.

On the same hosts `precommit` lints the `ripr` package in stages instead of
one `clippy -p ripr --all-targets` call, whose lib-test unit reached 13.0 GB
and was stopped in a 15 GB container (#14201). It lints every other target
first, then the lib-test unit in four passes of about 10 to 10.6 GB that
each hold about a quarter of the gated test source. Together the passes lint every
file. A `dead_code`, `unused_imports` or `unused_macros` finding is set
aside only when another pass that compiled the file shows the item in use;
one the single-unit lint would report is meant to fail the run, and one that
cannot be settled fails it. This is a local check with the limits listed in
RIPR-SPEC-0280 Rule 11; hosted qualification lints the whole unit and
decides. Set `RIPR_PRECOMMIT_WHOLE_CLIPPY=1` to run
the single call instead (it needs the swap file below).

`RIPR_PRECOMMIT_HOSTED_LINT=1` is an opt-in, on x86_64 Linux only, that
leaves the `ripr` lint to the hosted `Focused checks (format, Clippy, goldens)` job
instead (RIPR-SPEC-0280 Rule 13, #14201). In a per-package plan `precommit`
then runs no `ripr` package Clippy and no Rust-only `ripr` library Clippy; it
still lints every other impacted package, because the dependency features
of `xtask` and the other packages differ in the workspace build. A workspace
plan is left to the hosted job whole, `xtask` included: nothing is linted locally. When a step was left
out the run exits 0 but its report status is `hosted_lint_pending`, not
`pass`: the steps are `skipped` rows, and the last line printed gives the
dispatch command, whose ref is the branch name on the remote. `precommit` also
reads uncommitted files and the hosted job lints only what is pushed, so
commit and push these changes first, start the job and wait for it to succeed
on the commit that holds them before applying `merge-ready`; the closing line
says when the run included uncommitted changes. Until then the `ripr` lint has
not run anywhere. On Windows, macOS or a Linux host with another
processor the variable is ignored, with one line saying so, and the full
local lint runs, because the x86_64 Linux job does not lint code built only
for those hosts. Any other value of the variable,
`ci-policy` and the native gate ignore it.

### Lib unit tests on a small host

The `ripr` lib test target is one rustc unit that peaks near 14 GB, so a 15 GB
container cannot build it whole without help (#12726, #17707). Two routes fit.

**One area, no swap (fastest).** Name the area you changed in
`RIPR_LIB_TEST_AREAS`. The build then compiles the library, the shared test
helpers and only that area's test modules:

```bash
RIPR_LIB_TEST_AREAS=lsp CARGO_INCREMENTAL=0 cargo test -j1 -p ripr --lib -- lsp::
RIPR_LIB_TEST_AREAS=analysis::language::python,output CARGO_INCREMENTAL=0 cargo test -j1 -p ripr --lib
```

A value is a module path. It selects every area inside it (`analysis` selects
all `analysis::..` areas, which may not fit) or the area containing it
(`lsp::diagnostics` selects `lsp`). An area is a test file's module path cut to
one segment, two under `analysis` and three under `analysis::language` and
`analysis::classify`. `none` builds only the shared helpers. An unknown value
is a build error. Cargo prints a `partial lib tests` warning on every such
build: it is focused proof of the named areas, not the whole lib suite, which
still runs unset in hosted CI and the merge queue. The docs gate alone sets it,
for the two `docs/CI.md` contracts in the `cli` area (#20606). Changing the variable
rebuilds only `ripr`, not its dependencies.

A new lib test file that uses another gated test module needs its own area gate
line, or these builds do not compile. `cargo xtask check-architecture` refuses
that file and prints the line to add (#20172).

**Whole suite, with swap.** For the full lib suite, or a step that builds it
(`cargo xtask check-file-policy`, full `precommit`), add an 8 GB swap file
first. It uses 8 GB of the session's disk allowance, and it does not survive a
session restart (run `swapon /swapfile` again):

```bash
fallocate -l 8G /swapfile && chmod 600 /swapfile && mkswap /swapfile && swapon /swapfile
CARGO_INCREMENTAL=0 cargo test -j1 -p ripr --lib
```

Measured on a 4-core, 15 GB container at `-j1`, warm dependencies:

| Build | rustc peak | Build time | Tests |
| --- | --- | --- | --- |
| whole target, no swap | stopped at 13.1 GB | (killed) | none |
| whole target, 8 GB swap | 13.9 GB, about 2.3 GB swapped | about 7 min | 22,414 in about 3.5 min |
| one area (`output`, the largest) | 10.1 GB | about 4 min | 3,428 in 8 s |
| shared helpers only (`none`) | 8.8 GB | about 3.5 min | 1,963 |

Give a new `#[cfg(test)]` module file its area gate as its first line. Without
it the file still compiles, but in every partial build, so it adds memory to
all of them. `cargo xtask check-architecture` prints a note with the exact line
for each ungated file. It refuses a gate with the wrong area, and a gate on a
file that is not a test module. A helper that other areas use goes in
`policy/lib-test-area-shared.txt` instead.

### Local mirror of the required hosted gate

Hosted CI is requested late (merge-ready), so the coding session carries the
proof until then. The required Rust producer (`.github/workflows/rust-gates.yml`)
runs these steps (plus `cargo policy preflight`, a locked fixture `cargo fetch` and dependency-policy steps); `precommit` covers only the first row. Run the rows the change
selects, in this order, and record each command and native exit status in the
PR-native continuation record's `Validation:` line (see
[PR automation](../PR_AUTOMATION.md#pr-native-continuation-record)):

| Hosted step | Local command | Notes |
| --- | --- | --- |
| fmt, policy, dependency/process/network, selected Clippy | `cargo xtask precommit` | Selects Clippy packages from the diff. `check-file-policy` builds test binaries to list `covered_by` tests only when the diff touches Rust source, a manifest, a workspace-wide Rust control file or `policy/`; otherwise the reports say the listing was not run (#13705). When it does build, a library unit-test selector (`cargo test -p <package> --lib <module path>`) is checked against source instead of building the library test target, and its row says `not_listed`. A selector for a package the diff cannot reach (nothing changed in its directory or in a file it compiles through `#[path]`/`include!`) is not built either; its row says `package_unreached_by_local_change` (#14201). Standalone `ci-policy` and `cargo xtask check-file-policy` always build and list. |
| Staged hosted Linux qualification inventory (#13705) | `ci-policy-native gate` and `ci-policy-native ripr` | The gate leaves packed RIPR selectors pending. The packed job runs `target/debug/xtask` after producer verification. Both summaries, the native job results and the exact plan must agree. Use `cargo xtask ci-policy` for full standalone policy. |
| Evidence promotion honesty | `cargo xtask check-evidence-promotion-honesty` | Before push, `cargo xtask proof preflight` checks committed evidence against the selected target. Run the full gate when evidence promotion changes. Before requesting `merge-ready` for a corpus or analyzer schema change, run the [composed-PR currentness check](../MERGE_FLOW.md#installed-label-request-procedure). |
| Strict all-features RIPR Clippy | `cargo clippy -p ripr --all-targets --all-features -- -D warnings` | Lints optional-feature code as well as type-checking it. The default workspace pass below retains disabled-feature branches. The hosted run has no separate `cargo check --workspace --all-targets` step; Strict Clippy builds the same units (#10341). |
| Strict workspace Clippy | `cargo clippy --workspace --all-targets -- -D warnings` | Hosted always runs the full workspace. |
| Strict Rust-only ripr library Clippy | `cargo clippy -p ripr --lib --locked --no-default-features --features lang-rust -- -D warnings` | `cargo xtask precommit` runs it whenever it lints `ripr` (#19956); run it by hand after `check-fast`, which does not. It catches code used only by a preview language (#14263). The hosted run carries it in shard 2 of `rust-test-shards.yml`; routes that run tests in `rust-gates.yml` run it there. Library only: Rust-only test targets still warn. |
| ripr contract tests (refusal next step, CLI reference) | `cargo test -p ripr --locked --no-fail-fast --test refusal_next_step --test cli_reference_doc` | `cargo xtask precommit` runs both in one Cargo invocation, after Clippy, when the change set touches `crates/ripr/src/`, `crates/ripr-contract/src/`, `policy/refusal-next-step.d/`, `crates/ripr/Cargo.toml`, `docs/CLI_REFERENCE.md` or either test file (#19956); other change sets record a skipped row in `precommit-v2.md`. They need a dev build of the `ripr` library and binary; Clippy's check build does not produce one, though the `covered_by` listing in `check-file-policy` usually has. A new error message without a next step fails `refusal_next_step`: add the cue, or drop fixed baseline lines with `RIPR_PRUNE_REFUSAL_BASELINE=1 cargo test -p ripr --test refusal_next_step`. A help-text change fails `cli_reference_doc`: regenerate with `RIPR_BLESS_CLI_REFERENCE=1 cargo test -p ripr --test cli_reference_doc`. `check-fast` and hosted `ci-policy` do not run them; the hosted run carries them in the test shards. |
| Required Rust tests | `cargo nextest run -p <impacted package>` | Hosted runs `cargo nextest run --workspace --profile ci`. A `-p` run is focused proof, not that run; `cargo-nextest` may need installing, and `.config/nextest.toml` lists `--skip` filters for the slow LSP tests. Its default profile ends a hung test as a named `TIMEOUT` after ten minutes. |
| Doctests | `cargo test --workspace --doc` | Nextest does not run doctests. |
| Golden, fixture, verdict contracts | `cargo xtask goldens check-with-fixtures`, `cargo xtask verdict-corpus check-all` | The combined command runs both golden and fixture obligations from one evaluation and retains both reports. Run when output, fixtures or analysis change. `cargo xtask precommit` runs `goldens check` when the diff touches an output surface, a fixture expectation or production analysis source (#19956). |
| Relocation indirect-owner list | `python3 .github/actions/pr-candidate-admission/mechanical_relocation.py indirect-owners --check` | Runs inside `precommit`, on [affected H previews](../MERGE_FLOW.md#native-h-admission-and-g-qualification) with the protected helper, and in G’s `ci-policy` (#19956). A new `#[path]` or `include!` of a published source file needs a row in `policy/relocation-indirect-owners.txt`. Use `--write` to regenerate it. Without `python3`, a local `precommit` says the check was not run. |
| User-text plain-language gate | `cargo xtask check-user-text` | Runs inside `precommit` and the hosted gate (`--tree`). Run it with `main` fetched: a red `new path, 0 at the merge-base` on a new fixture golden is a dependency, not a fixture bug — see [PR automation](../PR_AUTOMATION.md#user-text-ordering-rule-for-new-fixture-goldens). |

Do not report a row as passed unless it ran to a zero native exit status on the
exact head; list the rows not run and why.

PR CI supplies the required merge matrix. Publishing a coherent candidate with
`REVIEW_INCOMPLETE` allows hosted proof and review to run; it is not permission
to merge without them. When local execution is unavailable, record that limit,
publish the candidate for the available hosted route, and inspect its exact-head
results. Do not claim that a check ran locally or use unavailable local proof as
a permanent reason to keep the branch unpublished.

Read the actual job steps and reports: selected/executed subjects, skips,
features, target, runner, command status and candidate identity. A green
aggregate or zero unresolved review threads does not replace semantic review.
An unavailable review provider is missing evidence for that provider, not an
obligation to wait forever if an adequate permitted review path is available.

Release-readiness, package/install rehearsal, immutable-candidate qualification,
source integration and publication are separate fixed-object proof planes. A
pass in one plane must not become another plane's pass in a summary. Historical
local receipts remain evidence for their original object, not current release
authority.

## Golden fixtures and the blessing platform

Golden fixtures are the arbiter of output contracts: `goldens check` decides
whether rendered output matches the committed contract, and its drift reports
(`target/ripr/reports/golden-drift.md` and `.json`) are what a reviewer reads
before any blessing. Linux is the arbiter of goldens: this repository is
developed on Windows and Linux but continuously validated on Linux only, and
the advisory Windows lane deliberately runs no golden gate and no blessing —
a Windows lane that blessed or checked goldens would institutionalize the
#2337 drift it exists to catch (`docs/CI.md`, "Advisory Windows Lane").
Never hand-edit or rewrite golden expected-files from a Windows host.
`goldens bless` preserves existing bytes when every surface is gate-equivalent,
including the Windows Python verify projection, and reports no change. If any
surface genuinely differs (or a required golden is missing), it refuses the
entire Windows write plan before updating expected files or the changelog.
Use the Linux route below for the actual blessing.

A Windows-rendered bless fails on the arbiter platform in recorded shapes:
the same tree produced 43 local Windows drift entries and 35 hosted Linux
entries, and the eight Windows-only entries must not be blessed from a
Windows run (#8437); Windows renders a base-side evidence suffix the
committed Linux goldens do not carry (#8525); and a bless from a CRLF working
tree embedded `input_identity` hashes that no `eol=lf` checkout reproduces,
failing hosted qualification on PR #8559 (run 39072364336) until the fixtures
were re-blessed from an LF tree (#8614; that shape is now refused at bless
time, `xtask/src/reports/fixtures.rs`). The Windows write guard does not attempt
to reverse lossy projections; the route below supplies canonical output.

The sanctioned local route on a Windows host:

1. Read the pin from `rust-toolchain.toml` (channel `1.100.0` as of this
   writing; cargo follows the channel). The source MSRV is checked separately.
2. Run the failing `cargo xtask goldens check` under WSL Ubuntu with the
   pinned toolchain, so the arbiter platform — not the host platform —
   observes the drift.
3. Verify the drift is `formatting_only`, or semantically justified under the
   fixture's output contract.
4. Apply the re-bless from the WSL checkout
   (`cargo xtask goldens bless <fixture> --reason "RIPR-SPEC-NNNN: ..."`,
   per [PR automation](../PR_AUTOMATION.md)), so the expected-file bytes come
   from the Linux renderer.
5. Diff the classification content (`expected/check.json`) of every blessed
   fixture: a renderer-wording re-bless records classifications unchanged.

When WSL is unavailable, the hosted route decides instead: publish the
candidate and let the hosted Linux golden gate qualify it; do not substitute
a Windows bless. This plane stays separate from native-Windows evidence —
WSL cannot prove Windows behavior (see [Environment and
shell](#environment-and-shell)); it exists here to produce Linux bytes from a
Windows machine.

The hosted decision is also automated: `goldens-rebless.yml` (#11736,
Proposal A, documented in [CI](../CI.md), "Golden Re-bless") dispatches a
hosted Linux job that judges a PR's golden drift with workflow-layer gates
(drain `golden-drift.json` for status `warn`, zero `check.json`-surface
entries, empty semantic arrays, plus a byte-identity `git diff --no-index`
witness stricter than the classifier's `formatting_only` label), blesses
all-or-nothing per fixture with reasons derived from each fixture's own
`SPEC.md` id, requires a clean second `goldens check`, and pushes one
bot-authored commit on the PR head, then comments the command to re-arm
`merge-ready` (a `GITHUB_TOKEN` push starts no workflows, so the route cannot
re-arm it itself). Use it when the drift is renderer-prose formatting-only
and a human has decided the flip is intended; a refused dispatch pushes
nothing and the manual WSL route above remains the local fallback. Semantic
drift (`check.json` or any non-empty semantic array) is never auto-blessed;
it keeps the human route.

Formatting-only versus semantic drift. After a renderer merge (for example
#9657, #10886), prose lines drift across many fixtures at once; the re-bless
keeps `check.json` unchanged and cites the landed renderer change as the
blessing reason (#11301 records "formatting-only, check.json unchanged").
A `check.json` change is semantic drift and needs the landed change's own
justification — for example, #10919 taught TypeScript preview findings the
`canonical_gap_id` field and #10927 re-blessed the affected fixtures to it —
and the honesty invariant
(`cargo xtask check-evidence-promotion-honesty`, RIPR-SPEC-0108) still
rejects a re-bless that promotes evidence without that discriminator.

## Rust

Broad reference commands, not a per-edit checklist:

```bash
cargo check --workspace --all-targets
cargo test --workspace
```

Use the checked test-runner contract for required CI and release qualification.
Do not assert Cargo test/nextest equivalence without comparing subject inventory,
features, doctests, ignored tests, configuration, retries and execution behavior.

## Workflow policy

Run semantic workflow validation before paying for hosted qualification:

```text
uvx --from jactionlint==2.5.0 jactionlint --config-file .github/jactionlint.yaml --profile correctness --no-online --shellcheck= --pyflakes=
```

Run from the repository root so the complete workflow/action/config set is
checked, not only changed lines. This matches the initial `workflow-lint.yml`
scope: Actions correctness, explicitly excluding external ShellCheck/Pyflakes.
Both commands explicitly load the repository-owned, unsuppressed configuration;
personal global configuration cannot disable rules in this check. Node 20 or
newer on `PATH` is needed for the `github-script-syntax` check. If Node is
unavailable, record that dimension as omitted; a successful local exit does not
then establish the same JavaScript syntax coverage as the hosted Ubuntu run.
Keep any separate script/security checks. It neither proves concurrency or
release independence nor measures cold/warm hosted-cache behavior.

A user-level `uv tool install jactionlint` exposes `jactionlint` directly; verify
`jactionlint --version` before comparing it with the hosted pin. If an existing
agent session cannot find it, inspect `uv tool dir --bin` or use the pinned
`uvx --from` command above. Do not fall back to a Python YAML parse because
`actionlint` is absent. Record the actual version, command, exit status, findings
and omitted coverage; do not add blanket ignores or a baseline to make it green.

The semantic linter supplements the existing repository workflow policy:

```bash
cargo xtask check-workflows
```

Run this for changes to `.github/workflows/**`, `policy/workflow_allowlist.txt`,
release workflows or CI/security workflows.

## Droid workflow policy

```bash
cargo xtask check-droid-review-config
```

Run this with `check-workflows` for changes to:

- `.github/workflows/droid-security-scan.yml` or the retired development-review event boundary;
- `docs/agent-context/review-invariants.md` or `droid-smoke-tests.md`;
- `.factory/skills/review-guidelines/SKILL.md` or `.factory/rules/droid-review.md`.

## Security-sensitive review

For secrets, workflows, dependency policy, release scripts or command execution,
inspect permissions, event triggers, fork behavior, artifact/log exposure and
whether secrets can be printed or written. Routine PR repair does not need to
read branch-protection or ruleset settings and never authorizes weakening them.

### Native bless-byte parity qualification (#14509/#14510)

The manual `Windows Advisory Shards` workflow accepts `bless_parity_only=true`.
Dispatch the reviewed candidate branch; omit `candidate_sha` or set it to that
same full SHA. This mode uses a separate concurrency group and skips the broad
workspace shards/doctests. Both jobs check out the workflow's exact SHA and
refuse a different candidate input.

The Windows job executes the production comparison and bless write functions
with a controlled Python-verify output fixture, including all five golden
surfaces and the legacy CHANGELOG, and requires that no `bless-log/` entry
was written. Two equivalent blesses must preserve bytes; a changed
mixed plan and a missing destination must refuse before writes. The job exports
those preserved files and a candidate-bound SHA-256 receipt. The dependent Linux
job downloads that run's artifact, independently checks canonical bytes, then
runs the Linux comparison/bless path and rejects wrong-candidate and tampered
artifact controls. Each job requires exactly one executed passing proof test.

This qualifies the native write contract and cross-platform artifact transport.
It does not execute the analyzer's full fixture corpus, reproduce the separate
Windows batch-cache sharing report (#15018), or replace required integration CI.
The two transport tests are ignored in ordinary suites because they require
ordered jobs and a real transferred artifact; they must be explicitly selected
with `--ignored --exact` by this workflow. A synthetic receipt made on Linux is
only an instrument control, never native Windows evidence.
