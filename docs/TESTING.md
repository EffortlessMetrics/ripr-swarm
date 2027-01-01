# Testing

Tests should prove product behavior, not implementation trivia. For analyzer and
output work, use BDD-shaped names and fixtures that make the behavior question
plain:

```text
given_changed_boundary_when_equal_value_is_missing_then_reports_weak_exposure
```

Behavior changes should have a three-way match:

```text
spec -> test -> code
```

See [Spec-test-code traceability](SPEC_TEST_CODE.md) for the expected mapping.
See [Test taxonomy](TEST_TAXONOMY.md) for required proof levels by change type.

## Where unit tests live

Unit tests in the published crates (`crates/ripr/src`, `crates/ripr-contract/src`)
live in owner-local out-of-line modules, not inline in the production file:

```rust
// crates/ripr/src/output/foo.rs
#[cfg(test)]
mod tests;
```

The body goes in the file Rust resolves for that declaration,
`crates/ripr/src/output/foo/tests.rs` (`<dir>/tests.rs` for a `mod.rs`). The
module path (`output::foo::tests::name`), `use super::*;` and private access are
the same as an inline module. A module with another name uses
`#[path = "<name>_tests.rs"]` so its file matches the manifest exclusions.

Cargo packages whole files, so an inline `mod tests { .. }` ships in the
`.crate` even though no ordinary build compiles it. Both manifests leave out
`src/**/tests.rs`, `src/**/tests/**` and `src/**/*_tests.rs` (#15193):
`ripr-contract` through `exclude`, `ripr` through negated `include` patterns
that re-include the production modules whose names end in `_tests.rs`. In an
out-of-line test file, relative `include_str!` paths resolve from the test
file's directory, one level below the owner.

A module gated `cfg(any(test, feature = ..))`, such as the `test-fixtures`
support in `ripr-contract`, also compiles outside tests. Its file must keep a
name the manifest packages, or a feature build of the published crate fails.

`cargo xtask check-architecture` refuses a new inline test module. Existing ones
are counted per file in `policy/inline-test-modules.txt`, and the count only
falls: after moving a module out of line, lower or remove its entry. The check
refuses inline bodies only; choosing an excluded file name is up to the move.

Prepare the pinned fallible owner-return fixture before offline analyzer tests
or fixture/golden checks. Its anyhow 1.0.100 dependency is separate from the
workspace dependency graph; a workspace build does not fetch it. Cargo performs
this locked fetch explicitly; production analyzer metadata stays offline.
`cargo xtask goldens prepare` fetches both locked manifests above (fallible
literal and literal-JSON owner-return), and the tests that need them name that
command when preparation is missing.

```bash
cargo fetch --locked --manifest-path fixtures/owner_return_pin_fallible_literal/input/Cargo.toml
```

The literal-JSON owner-return fixture pins serde_json 1.0.151, one of the audited
releases in `assertion_dependency/registry.rs`, which the workspace lock no longer
carries (it locks a later audited release, 1.0.157). Prepare it the same way before the owner-pin JSON tests:

```bash
cargo fetch --locked --manifest-path fixtures/owner_return_pin_json_real_literal/input/Cargo.toml
```

Use the same Cargo home for preparation and checks. A new Cargo home or an
installed analyzer comparison needs its own preparation against the canonical
fixture manifest. CI's Rust, coverage, analytics and advisory test paths run
this step before offline checks. Missing preparation fails the positive; it is
never treated as a skip or a reason to lower exposure assertions.

## Integration test suites

Most files directly under `crates/ripr/tests/` are not their own test program.
Eleven suite programs, `crates/ripr/tests/suite_*.rs`, mount them as modules
(#12914). One program per file cost about 250 MB of disk and one link each;
built that way, 647 files took 9.5 minutes and about 165 GB, and the eleven
suites that hold the same tests build in 44 seconds and take 3.3 GB (4 CPUs,
product library already built).

A file's name selects its suite:

| Suite | Files |
| --- | --- |
| `suite_typescript` | `typescript_*`, `javascript_*` |
| `suite_python` | `python_*` |
| `suite_a_b`, `suite_c`, `suite_d_f`, `suite_g_i`, `suite_j_l`, `suite_m`, `suite_n_p`, `suite_q_r`, `suite_s_z` | every other file, by its first letter |

Run one file's tests, or one test, through its suite. The file name is the
first part of the test name:

```bash
cargo test -p ripr --test suite_m mcp_stdio::
cargo nextest run -p ripr -E 'binary(suite_m) & test(/^mcp_stdio::/)'
```

`cargo test -p ripr --test mcp_stdio` still works. It builds that one file as
its own program, with the test names it had before, which is the quicker build
while you edit one file.

To add an integration test file `crates/ripr/tests/<name>.rs` to its suite:

1. Add `#[path = "<name>.rs"]` and `mod <name>;` to the suite root its name
   selects, in sorted order.
2. Add `{ name = "<name>", path = "tests/<name>.rs", test = false },` to the
   member list at the top of `crates/ripr/Cargo.toml`, in sorted order.
3. Run `cargo test -p ripr --test integration_suite_membership`. It names any
   file that is in one list and not the other, or in the wrong suite.

A file that is in neither list still works: Cargo builds and runs it as its own
program. That keeps a branch written before the suites existed passing, but
each such file costs a link and about 250 MB in every build, so add new files
to a suite. `cargo xtask check-workspace-shape` fails once there are more than 250
such programs, before they can fill a merge run's disk (#21160).

Write a suite member so that it builds both ways. Name items in the same file
with `super::` or `self::`, not `crate::`, because `crate` is the suite root
when the file is a module. Mount shared helpers the way the other files do,
for example `#[path = "common/mod.rs"] mod common;`.

Under `cargo test` the tests of a suite share one process (nextest starts one
process per test). Two members that name scratch directories from the process
id and a per-file counter therefore need different name prefixes.

A record in `policy/flaky-tests.toml` or `policy/test-time-budget.toml` names a
suite member's test by its suite: `ripr::suite_python <file>::<test>`, not
`ripr::<file> <test>` or a bare `<file>::<test>`. The membership check refuses
those forms, and a
suite id whose file the suite does not mount, so a record does not stop
matching when its file joins a suite.

Keep a file as its own program when it needs its own process: it runs its own
test executable again with `std::env::current_exe`, compares that executable's
`--list` output with a frozen inventory, changes the process environment or
working directory, or owns process-wide state such as a child subreaper. Add
such a file to `STANDALONE` in
`crates/ripr/tests/integration_suite_membership.rs` with the reason.

## Focused local iteration

Select the package, Cargo target, and language features before applying a test
name filter. A filter such as `structural_workspace_markers` selects tests to
execute; by itself it does not limit which integration-test targets Cargo
compiles. `--test cli_smoke` selects that integration target and its required
product binary. Use `--lib` for library-only tests, but note that the
unit-test build of the `ripr` library needs about 13-14 GB of memory, so on a
smaller machine prefer `--test <name>` integration targets.

Keep one worktree-private `CARGO_TARGET_DIR` stable for repeated runs of the
same candidate. Reuse an existing owned directory rather than creating a new
one for each command, test filter, retry or review phase. Keep profiles, feature
sets and compiler flags stable when the proof does not require a change.

For a new agent build session, prepare the following environment once from
the repository root. If the candidate already has an owned build directory,
substitute that exact path for `target/contributor-rust`. In Bash:

```bash
export CARGO_TARGET_DIR="$PWD/target/contributor-rust"
export TMPDIR="$CARGO_TARGET_DIR/tmp"
export TEMP="$TMPDIR"
export TMP="$TMPDIR"
export CARGO_INCREMENTAL=0
mkdir -p "$CARGO_TARGET_DIR" "$TMPDIR"
```

In PowerShell:

```powershell
$env:CARGO_TARGET_DIR = Join-Path (Get-Location).Path 'target/contributor-rust'
$env:TMPDIR = Join-Path $env:CARGO_TARGET_DIR 'tmp'
$env:TEMP = $env:TMPDIR
$env:TMP = $env:TMPDIR
$env:CARGO_INCREMENTAL = '0'
New-Item -ItemType Directory -Force $env:CARGO_TARGET_DIR, $env:TMPDIR | Out-Null
```

The environment reaches Cargo, Clippy, Nextest and their child processes. It
keeps Windows linker scratch on the selected build volume, while CI can select
its leased scratch directory. `.cargo/config.toml` now preserves supplied temp
variables; its checkout-local `target/` values are fallbacks only. Raw Windows
Cargo therefore honors the inherited system `TEMP`/`TMP` unless this setup
selects another directory. See the
[workspace linker temp redirect](agent-context/validation.md#workspace-linker-temp-redirect).

Use non-incremental builds for disposable candidates and sccache-backed builds.
A long-lived candidate may deliberately use `CARGO_INCREMENTAL=1` for repeated
edits when the measured rebuild benefit justifies its retained disk cost. This
does not change the ordinary dev/test profiles or create another profile tree.
Choose `CARGO_BUILD_JOBS` from the host's admitted concurrent build and memory
budget; each Cargo process otherwise uses the host CPU count. A test-name filter
or `-j 1` does not reduce the memory needed by one large rustc compilation.

Cargo normally keeps intermediates in the selected target directory. Check for
an inherited `CARGO_BUILD_BUILD_DIR` or configured `build.build-dir` before
building: an independent shared directory can escape both isolation and cleanup.
Use the normal target-following default for this setup. Do not export a separate
session-wide build directory: nested private fixture builds select their own
target directories, and some do not yet override inherited intermediates.
Do not share writable targets or intermediates between concurrent candidates;
use an installed, size-bounded compiler cache for cross-candidate reuse instead.

Record the package, target, profile, and effective features with each
result: binary builds, test preparation, and Clippy can populate different build
units even when they share that directory.

At closeout, preserve required executable witnesses and receipts, confirm the
candidate's build and test consumers have ended, then clean only that owned
build directory. With the target-following intermediate default above, an
explicit `cargo clean --target-dir "$CARGO_TARGET_DIR"` in Bash (or
`cargo clean --target-dir $env:CARGO_TARGET_DIR` in PowerShell) removes this
candidate's compiler output and temporary files. Keep `target/ripr` reports,
receipts and analysis caches outside that directory. Do not run an unqualified
`cargo clean` at the workspace root, clean between each focused command, sweep
sibling worktrees, or infer deletion authority from age. The
[storage closeout procedure](PR_AUTOMATION.md#bounded-local-storage-and-proof-retention)
owns resource budgets, retained evidence and release decisions. Cargo's registry
cache cleanup and `cargo xtask cache gc` do not bound compiler output.

For example, these commands prepare and exercise the Rust workspace-marker
tests from the repository root:

```bash
cargo build --locked --offline -p ripr --bin ripr \
  --no-default-features --features lang-rust --message-format=json
cargo test --locked --offline -p ripr --test cli_smoke \
  --no-default-features --features lang-rust --no-run --message-format=json
cargo test --locked --offline -p ripr --test cli_smoke \
  --no-default-features --features lang-rust structural_workspace_markers
```

These examples assume a prepared dependency registry. On first use, omit
`--offline` so Cargo can download missing workspace dependencies; prepare the
separate fixture dependency above when the selected tests require it. The JSON
compiler output records emitted targets and effective features. `--no-run`
separates preparation from execution; the final command can also prepare and
run the selected target directly.

Choose features for the behavior being tested. The example intentionally
selects Rust only. For default-adapter coverage, omit both
`--no-default-features` and `--features lang-rust`; defaults include Rust,
TypeScript/JavaScript, and Python. Perl remains opt-in through `lang-perl`.
Runtime language configuration is separate from compiled adapter availability;
see the [language-adapter workflow](LANGUAGE_ADAPTER_PREVIEW.md#enable-preview-adapters).

Keep `-p ripr` when a package-scoped feature check is intended. `xtask` depends
on RIPR with default features enabled, so
`cargo tree --locked --workspace --no-default-features --features ripr/lang-rust -e normal,build`
still resolves the TypeScript and Python parsers through that dependency.
Inspect the selected package instead with
`cargo tree --locked -p ripr --no-default-features --features lang-rust -e normal,build`.
For workflow-policy, agent-skill, and executable-file edits, use the existing
[`cargo policy` frontdoor](../CONTRIBUTING.md#local-setup) for focused feedback.

For local checks selected by your committed changes, inspect the fast route's
scope and then run it from the repository root:

```bash
cargo xtask help check-fast
cargo xtask check-fast
```

`check-fast` selects checks from the committed `origin/main...HEAD` diff;
unstaged, staged, and untracked changes do not enter that selector, although
the selected gates inspect the live worktree. It records selector identity and
ran/skipped gates in `target/ripr/reports/check-fast.md` and
`target/ripr/reports/check-fast-selector.md`. Local ref freshness is not checked;
fetch `origin main` and retry if the recorded basis is unexpected. The first
invocation builds `xtask`. Rust changes select Clippy with `--all-targets` per
impacted package (reverse dependents included), widened to the whole workspace
for workspace-wide control or policy files, the precommit implementation, an
unknown package owner, or an incomplete change set. On a `ripr` change it can
still type-check `ripr`'s test targets; its peak memory has not been measured.
This focused route does not replace `precommit` or required hosted CI.

### Bounded module-motion controls

The #4680 controls implement the
[bounded module-motion contract](specs/RIPR-SPEC-0005-repo-seam-inventory.md#bounded-rust-module-motion).
They build real disk-backed indexes for parent, inline-child and file-child
placements, pair accessible observers with wrong-owner, changed-value and private
child negatives, and check descendant/helper preservation. They also exercise
default-target authority, all five compact stage states, portable snapshot
identity, and production repair-target selection through rendered card JSON.

These `--lib` commands build the `ripr` library's unit tests, which needs about
13-14 GB of memory available at build time; they are not a low-memory route.

```bash
cargo test --locked --offline -p ripr --lib module_extraction
cargo test --locked --offline -p ripr --lib unit_target_discovery_flags_do_not_change_shared_root_authority
```

The aggregate `module_extraction_controls` reports every control family even when
one fails; a failure still fails the test. These tests do not close the separate
local binding/shadowing or duplicate-import residuals on #4680. Record the exact
head, selected features and controls actually reached when reporting a hosted
fail-fast run. Host restrictions take precedence over these local examples;
use the existing permitted hosted qualification route when local builds are held.

### Measured example and limits

At `97cc171257fd76a1b3b9e79cc41ad949e0ecc861`, the three Cargo commands above were
executed on Linux x86_64 with Rust/Cargo 1.95.0, `CARGO_BUILD_JOBS=2`, and an
initially empty isolated `CARGO_TARGET_DIR`. The toolchain and registry were
prepared before timing; commands ran sequentially and reused earlier outputs.

| Command | Observed result |
| --- | --- |
| Explicit binary build | 115.23 s; RIPR library and binary, effective product features `["lang-rust"]`. |
| `cli_smoke` preparation | 106.46 s following that build; one integration-test executable and its required product binary. |
| Filtered `cli_smoke` execution | 0.42 s including Cargo; 3 passed, 476 filtered out. |

At the same revision, `cargo tree -e normal,build` contained 113 distinct
package/version identities for package-scoped Rust-only selection, 203 for
package-scoped defaults, and 220 for workspace selection with
`--no-default-features --features ripr/lang-rust`. These graph counts are not
compiler-artifact counts or measurements of time saved. The timings are one
prepared-registry sample, not cold onboarding, a default-build comparison,
all-language coverage, or a complete qualification result. A passing filtered
test does not establish that every internal fixture branch executed.

Focused iteration leaves required broad qualification intact: retain the
workspace/all-target checks, default and non-default feature obligations,
fixtures and goldens, and the [nextest plus doctest contract](#ci-test-results).
Select additional proof for the changed behavior before requesting qualification.

## Full validation inventory

Before compiling Rust or installing editor dependencies, the explicit Linux
[provisioning command](../CONTRIBUTING.md#provision-a-linux-cloud-image) can prepare
the checkout's requirements. Its focused controls run without live downloads:

```bash
node --test tools/provision-dev.test.cjs
```

On Unix, `cargo test -p xtask --test developer_provisioning` runs the same
controls as part of workspace testing. These exercise pin changes, dependency
reuse and failure boundaries with isolated fixtures. Linux-specific native
process controls explicitly skip on other hosts. These tests do not establish a
real SDK installation, editor-host pass or managed-task restoration. The
provisioner's native editor smoke and the full preset below are separate runs.

The commands below inventory applicable checks. `cargo xtask ci-full` composes
the complete local review/evidence/package pass; choose the aggregate for the
intended proof without repeating its constituent commands.

For an explicit prepared Linux source-checkout validation across Rust and the
editor, use `cd editors/vscode && npm run setup:verify-full` under a supported
live display (or a provisioned `xvfb-run -a`). The
[full-development preset](../CONTRIBUTING.md#explicit-full-development-validation)
checks prerequisites, delegates the existing serial owners, retains the first
native failure and marks later stages `not_run`. It invokes the canonical editor
suite once, then packages its compiled output. This on-demand preset is not run
inside the ordinary editor CI job; its controlled orchestration tests are
discovered normally and use isolated tool fixtures. Those controls establish
sequencing and failure handling, not a real SDK, native host, full setup pass,
saved-environment restoration or measured resource envelope.

Run `cargo test -p xtask --bin xtask golden_drift` to check the classification
of human evidence drift, including the detail-window swap from
`manual_let_else_pairing`, and its Markdown and JSON reports.

On native Windows, run `cargo xtask precommit` from the repository root. It
checks formatting in bounded rustfmt batches before running other gates. On
Unix, `cargo fmt --check` runs the formatting check alone.

```bash
cargo xtask shape
cargo xtask fix-pr
cargo xtask pr-summary
cargo xtask precommit
cargo xtask check-pr
cargo xtask fixtures
cargo xtask goldens check
cargo xtask golden-drift
# Full-suite builds need well over 14 GB of memory available (the ripr library unit-test build peaks ~13-14 GB RSS), or CI; see CONTRIBUTING.md step 4.
cargo check --workspace --all-targets
cargo nextest run --workspace
cargo test --workspace --doc
cargo clippy --workspace --all-targets -- -D warnings
cargo doc --workspace --no-deps
cargo xtask ci-fast
cargo xtask ci-full
cargo xtask check-static-language
cargo xtask check-no-panic-family
cargo xtask check-file-policy
cargo xtask check-covered-by
cargo xtask check-executable-files
cargo xtask check-workflows
cargo xtask check-spec-format
cargo xtask check-spec-numbering
cargo xtask check-fixture-contracts
cargo xtask check-traceability
cargo xtask check-capabilities
cargo xtask check-workspace-shape
cargo xtask check-architecture
cargo xtask check-public-api
cargo xtask check-output-contracts
cargo xtask check-doc-index
cargo xtask check-pr-shape
cargo xtask check-generated
cargo xtask check-badge-diff-policy
cargo xtask check-generated-clean
cargo xtask check-dependencies
cargo xtask check-process-policy
cargo xtask check-network-policy
```

Package check:

```bash
cargo package -p ripr --list
cargo xtask publish-dry-run
```

The current test suite covers:

- unified diff parsing
- Rust test/assertion extraction
- harness trial-subject evidence parity (helper callbacks, method
  oracles, dormant templates, shadow fail-closed boundaries)
- JSON escaping
- simple end-to-end diff analysis
- CLI smoke behavior
- property-based parser invariants (diff parser)

## Property-Based Tests

The diff parser (`crates/ripr/src/analysis/diff/parse.rs`) has property-based
tests using [`proptest`](https://crates.io/crates/proptest) (a dev-dependency).
These generalize the hand-rolled LCG fuzz tests with automatic shrinking and
broader input coverage.

Properties checked:

1. **Totality**: `parse_unified_diff` never panics on arbitrary string input.
2. **Structural invariants**: no empty paths, no newlines in line text, for
   generated diff-like text.
3. **Line number validity**: every added line's `new_side_line` is >= 1.

Convention: property tests use `Result<(), String>` bodies, no `unwrap`/`expect`,
per the workspace lint posture. See `docs/TEST_TAXONOMY.md` for the Property
and Fuzz test type definitions.

The classification properties (#12927) generate bounded Python and TypeScript
source, import relations, registration guards and assertion shapes, then invoke
the real extractors and retained changed-line classifiers. Each has 24 shrinking
cases and a deterministic semantic-category sweep; Rust's shared decision
projection has 32 cases. These run with the default language features and need
neither external interpreters nor Kani. They cover changed straight-line
integer returns and a return under an arm the observed input never enters,
not every adapter rule. The latter keeps an exact oracle fixed while varying
the values and import relation, so oracle strength cannot stand in for infection.
The TypeScript arm property supplies isolated complete source/test files because
its guard authority checks for additional calls outside test bodies; the other
generated paths use their retained in-memory semantic inputs.

`analysis/classification_properties.rs` shares the exposed/not-exposed projection
and the partial oracle chain `reachable_unrevealed -> weakly_exposed -> exposed`.
The chain applies only with the same modeled return seam, active test and direct
or aliased import relation. Unknown classes have no rank. A stronger assertion
can reveal an unmodeled path (for example the TypeScript module-entry rule), so
global oracle monotonicity would encode a false contract.

Explicit language-specific stage exceptions to Rust's five-stage decision are:

| Adapter | Exception | Retained obligation |
| --- | --- | --- |
| TypeScript | `propagate` is always `unknown`; unmodeled `infect` is `unknown` | Exposed still requires confirmed reach, observation and discrimination; guarded registration cannot credit an exact assertion. |
| Python | Field/effect propagation may be `weak`; static limits are decided before the oracle ladder | This bounded return generator has modeled propagation; runtime-guarded tests cannot credit an exact assertion. |
| Rust | Observe may be unknown/opaque when discriminate is yes | The shared Rust projection preserves the actual `observe != no` rule, rather than claiming all five stages must be yes. |

Non-exposed findings must carry a stop reason, nonempty missing-evidence text,
or a typed missing discriminator. That obligation includes confident gaps;
it does not invent an unknown stop reason for them. Unrecognized checks and
foreign imports cannot promote the generated return seam to exposed.

## Harness Trial-Subject Evidence Parity Scan

The repository-governed test-harness registry
(`crates/ripr/src/analysis/facts/harness_registry.rs`, [RIPR-SPEC-0173](specs/RIPR-SPEC-0173-trial-subject-evidence-parity.md))
derives evidence for registered harness trial subjects (for example
libtest_mimic `Trial::test` registrations). Its parity scan keeps a trial
subject's observation evidence aligned with what an ordinary `#[test]`
carrying the same code would show, and every widening is fail-closed.
The discriminating unit tests live in
`crates/ripr/src/analysis/facts/harness_registry/tests.rs`:

- helper-callback bodies contribute one level of parsed evidence
  (calls, oracles, literals) with real line attribution, only when the
  callback name provably binds the file-level fn (`shadowed_callback_...`
  and `..._const_or_static_shadow_...` pins block let/parameter/const/
  static/import/nested-module shadows);
- method-position `.unwrap()`/`.expect()` calls register smoke oracles
  with receiver-ful text across keyword, indexed, cast, operator, and
  negation receiver forms (`trial_method_oracle_receivers_...`);
- assertion macros in every delimiter Rust permits (`(...)`, `[...]`,
  `{...}`) keep their complete invocation text, classification, and
  observed tokens (`trial_alternative_delimiters_...`);
- dormant `macro_rules!` templates — in any delimiter, in a closure or
  a helper body — contribute no oracle, call, or literal evidence while
  live surrounding evidence still admits (`trial_dormant_...` and
  `given_dormant_template_in_helper_...` pins).

When you touch the trial evidence scan, work fixture-first: verify the
new discriminating test fails on the pre-fix head, then check the
ordinary-parser parity pins and the fail-closed negative controls
together, so a widened admit cannot land without its boundary.

## Error-Handling Bar

The target rule is:

```text
No panic, unwrap, expect, todo, or unimplemented in production or tests.
```

New tests should return `Result` when setup can fail and should use explicit
assertions. Existing panic-family usage is tracked engineering debt and should
be paid down in scoped PRs rather than copied into new tests.

## VS Code Extension Tests

The VS Code extension smoke tests run inside a real VS Code instance through
`@vscode/test-electron`. Use Node 24 or later and npm 11 or later; the editor
package pins `npm@11.21.3` through `packageManager`, and `corepack enable npm`
makes plain `npm ci` use that pin:

```bash
cd editors/vscode
npm ci
npm run test:e2e
```

`npm test` runs the same full end-to-end entry point as `npm run test:e2e`.
Choose one command per validation pass. The package scripts can build the Rust
server and compile the extension, so prepare the repository's pinned Rust
toolchain and Node dependencies first. Run the
[explicit setup verification](../CONTRIBUTING.md#explicit-setup-verification)
before these expensive steps: `npm run setup:verify-editor` uses the installed
TypeScript compiler directly and needs no RIPR/xtask build. The cheap
`npm run setup:check -- --json` is read-only and performs no verification.

The host download needs access to the VS Code update/download endpoints and
their redirects through the environment's configured proxy and CA trust.
Headless Linux also needs Xvfb and the native libraries required by VS Code;
provide those before invoking the `xvfb-run` command below. Both explicit setup
verification and the canonical editor runner use the retained downloader and a
minimal native extension-host sentinel. The runner awaits that prerequisite
before invoking the genuine actionable-queue producer. Missing display, a denied
download or a failed native host stops before the producer and editor suite.
The sentinel uses a disposable empty extension and profile, records the actual
VS Code/Electron versions and one smoke case, and is distinct from e2e acceptance.
Its 60-second deadline/cancellation uses the existing process-tree owner; no
timeout is accepted as host readiness. Download retry/idle-timeout semantics stay
with the locked test-electron owner.

The test suite:

- opens a fixture Rust workspace (`test-fixtures/workspace/Cargo.toml`)
- activates the extension
- asserts commands are registered (`ripr.restartServer`, `ripr.selectWorkspaceRoot`,
  `ripr.showOutput`,
  `ripr.copyContext`, `ripr.copySuggestedAssertion`,
  `ripr.copyTargetedTestBrief`, `ripr.copyAgentPacketCommand`,
  `ripr.copyAgentBriefCommand`, `ripr.copyBeforeSnapshotCommand`,
  `ripr.copyAfterSnapshotCommand`,
  `ripr.copyAgentVerifyCommand`, `ripr.copyAgentReceiptCommand`,
  `ripr.openRelatedTest`, `ripr.openSettings`)
- verifies the defaults-first editor check mode is `draft`
- pins the `contributes.menus` editor/context repair-loop entries (ripr
  groups, `resourceLangId` gating) and the two default
  `contributes.keybindings`, keeps the payload-bound targeted-test and
  agent-loop commands code-action-only, and fails closed when a menu or
  keybinding references an unregistered command
- verifies `copyContext` completes without crash when no editor is active
- verifies `copyContext` accepts a structured target with `finding_id` and
  `probe_id` without crashing
- verifies `copyContext` asks LSP `ripr.collectContext` first for `seam_id`
  targets and falls back to the CLI when LSP returns no packet or errors
- verifies suggested-assertion and targeted-test-brief commands copy valid
  payloads and ignore malformed arguments without throwing
- verifies agent-loop command copying writes command text and the contributed
  command handlers ignore malformed arguments without throwing
- verifies LSP agent-loop command payloads stay workspace-relative across
  platform-shaped roots and fail closed for stale seam diagnostics
- verifies the live real-server boundary-gap path publishes a seam diagnostic,
  renders hover evidence, exposes seam actions, copies seam packet and verify
  command payloads, and opens the best related test
- verifies explicit editor status states for disabled config, missing
  workspace, unavailable server, queued/running/complete/no-seam/failed
  refreshes, and stale dirty Rust buffers that stay stale until save or close
- verifies an existing workspace-matched `first-useful-action.json` is projected
  through status bar and `ripr: Show Status` without overriding stale evidence
  or accepting reports for another workspace
- verifies `openRelatedTest` opens URI/line targets and ignores malformed
  arguments without throwing
- verifies `restartServer` is callable even when server resolution fails

CI runs the suite headless with `xvfb-run -a npm run test:e2e`. The test
runner stores downloaded VS Code archives under
`target/ripr/vscode-test-cache` so generated editor-host state stays with the
rest of the repo-local build output. Isolated host user-data is
`target/ripr/vscode-test-user-data`, with VS Code logs under `logs/`. A
test-host failure copies a size-capped, redacted log subset into
`target/ripr/vscode-test-host-diagnostics/`; CI uploads that folder only when
the vscode job fails. Success runs do not retain the diagnostics copy, and
collection cannot change the original test exit status.

The additional setup receipt is `target/ripr/setup-editor-host.json`. Explicit
`setup:verify-editor` invalidates that receipt and its setup log before the source
report or installed compiler can fail; direct verifier and canonical runner
entrypoints use the same narrow reset before display/acquisition checks. Ordinary
read-only reporting preserves those files. A failed native smoke attempts to
retain at most a 64-KiB redacted output tail in
`target/ripr/setup-editor-host.log`; the existing failure-only upload includes
these files. Each invocation requires a fresh nonce-bound sentinel and native
status zero; an earlier success receipt cannot discharge a failed attempt.
Native error reasons remain in the bounded redacted error and diagnostic output.
If diagnostic writing fails, the original native failure/cause is preserved and
the report identifies the unavailable log instead of pointing to it as evidence.

After the normal extension compile step, the setup-ordering controls can run
without a VS Code download or a Rust producer build:

```bash
# From editors/vscode, after npm run compile:
node node_modules/mocha/bin/mocha.js --ui tdd out/test/suite/host_setup.test.js
```

These controls invoke the retained runner with isolated host and producer
boundaries, including rejected acquisition, asynchronous success, producer
failure, untrusted, multi-root-only, and supplied-queue paths. They also run as
part of the full suite; they do not replace genuine producer or editor-host
qualification.

The genuine actionable-queue fixture has a separate 30-minute Cargo deadline.
It reports the producer phase and log directory immediately, then progress every
15 seconds. For a deliberately slower cold build, set
`RIPR_TEST_PRODUCER_TIMEOUT_MS` to an integer from `1` through `7200000`
(two hours); zero and invalid values refuse setup before the producer starts.
`SIGINT` or `SIGTERM` cancels the producer through the editor's existing process
containment helper, and setup waits for process/pipe closure before returning.
The same deadline covers a completed Cargo process whose descendants still hold
its output pipes. Captured stdout and stderr have a combined 16 MiB limit.
Timeout, cancellation, excess output or a native failure cannot supply a queue.
The bounded original output and cause remain in `producer-failure.log` under
the printed `actionable-queue-…` directory. Successful setup retains its existing
exact-test, compiler executable and queue-hash receipt. This producer receipt
does not establish that the subsequent VS Code host suite passed.

After extension compilation, its process and adapter controls can be run without
launching the editor:

```bash
cd editors/vscode
node node_modules/mocha/bin/mocha.js --ui tdd out/test/suite/fixture_producer.test.js
```

## Flaky tests

A flaky test is a bug in the test, the product, or the harness, so the fix is
the cause and never a retry. Every nextest profile keeps `retries = 0`, and the
ledger `policy/flaky-tests.toml` records each intermittent failure with its
evidence runs, symptom and root cause. A `fixed` entry names the guard test that
pins the cause; an `open` entry names the issue that owns the fix.
`xtask/tests/flake_ledger.rs` fails when a ledger row is incomplete, when a
fixed row's guard test disappears, or when any nextest profile or override sets
a nonzero `retries`.

Three causes have repeated, so check for them before blaming load:

- Process-global test state keyed by something shared between tests (a relative
  path, a name). nextest runs one process per test and hides it; `cargo test`
  and the coverage lane run tests as threads of one process and expose it. Key
  injected state by the owning thread or a unique root.
- Copying a binary and executing it. A peer test forking during the copy
  inherits the write descriptor, and `execve` then fails with `ETXTBSY`. Hard
  link the built binary (it is already executing, so no writer ever opens it).
- Asserting on a shared artifact (`target/debug/ripr`) that any other Cargo run
  in the suite may legitimately rewrite. Assert on the build plan, or build in
  a private target directory.

## Golden Output

When changing user-visible output, update or add golden coverage for:

- human output
- JSON output
- context packets
- LSP diagnostic shape, when applicable

Golden updates must preserve the static language boundary: draft static output
does not use mutation-runtime terms such as `killed` or `survived`.

The fixture runner compares `expected/human.txt`, `human-full.txt`,
`sarif.json` and `github.txt` only while the file exists, and the corpus gates
iterate whatever `cases` a corpus still lists. Deleting a golden or dropping a
case therefore removes the comparison with it.
`policy/fixture-denominator-floor.txt` names each of those subjects (one `golden` line per fixture, one `case` line per case), and
`cargo xtask check-fixture-contracts` fails when a named one leaves the tree
(#15925). To retire a golden or a case, remove its line in the same change and
say why in the PR; never remove one to turn a gate green. New goldens and cases
pass without an edit and are counted as above the floor until
`target/ripr/reports/fixture-denominator-floor.txt` is copied over the policy
file. The floor checks presence, not whether the subject still discriminates.

CI-summary changed-source escaping has literal render pins in
`output::ci_summary::tests::given_changed_behavior_*`, covering both first-run
artifact routes and the `why` fallback. The companion
`output::json::tests::given_source_controls_when_rendered_then_json_round_trips_and_text_spells_controls`
checks the real full-text and JSON renderers with delimiters, whitespace, C0/C1
controls, bidi formatting, and Unicode. These tests distinguish compact Markdown
line normalization from the exhaustive source representations (RIPR-SPEC-0051).

The companion `given_ci_summary_why_markup_when_rendered_then_one_literal_span`
test pins both literal Why rows. Comment-plan tests under RIPR-SPEC-0025 use the
real producer for Why, Repair, and fallback reason: block boundaries must not
hide raw HTML or mentions, while links, emphasis, valid multiline code spans,
and fenced/indented code retain their Markdown meaning. These prose controls
must reject a repair that escapes all intentional formatting.

`context_transition_regression` also checks the rendered result after HTML
neutralization changes block context. Its blank-line control must preserve
indented code, and every emitted body must be idempotent under `prose`.

## CI Test Results

The protected routed Rust lane has an intentional dual runner contract:

```bash
cargo nextest run --workspace --profile ci
cargo test --workspace --doc
```

Nextest owns the compiled test binaries it selects. Cargo and rustdoc own
workspace doctests. Both commands are required; success from one command is not
projected onto the other command's subject set.

The advisory Test Analytics workflow uploads Rust test results to Codecov from
JUnit XML generated by `cargo nextest`:

```bash
cargo nextest run --workspace --all-features --profile ci
```

That advisory lane repeats doc tests for its own receipt:

```bash
cargo test --workspace --doc
```

The JUnit output path is configured in `.config/nextest.toml` at
`target/nextest/ci/junit.xml`.

After a `ci`-profile run, `cargo xtask slow-test-report` lists the 50 slowest
tests from that file and judges each against the per-test budget in
`policy/test-time-budget.toml` (advisory; the baseline allowlist names tests
already over budget so the budget can be enforced later; a baselined test that
slows past `regression_factor` times its recorded time is reported as regressed). The JUnit file is also
the `rust-junit` artifact of the Test Analytics workflow.

## Unused suppression-policy disclosure

The [repository configuration contract](specs/RIPR-SPEC-0007-repository-configuration.md#unused-default-suppression-disclosure-7759)
is exercised by a genuine changed Rust fixture and the built CLI:

```bash
cargo test --locked -p ripr --test default_suppression_disclosure -- --test-threads=1
```

The suite distinguishes unused presence from explicit application/refusal,
preserves complete stdout, and excludes foreign-CWD and directory false positives.

## MCP unknown-resource recovery

[RIPR-SPEC-0211](specs/RIPR-SPEC-0211-mcp-workspace-session-evidence.md#unknown-resource-recovery-7767)
defines the message-only client's recovery contract. The raw stdio control
pins literal prose and structured routes, preserves recognized-route failures,
and follows the rejection with a valid status read on the same connection.
Official SDK cases cover the negotiated lifecycle mapping independently.

```bash
cargo test --locked -p ripr --test mcp_stdio rejection_arms_survive_the_stdio_transport -- --exact
cargo test --locked -p ripr --test mcp_sdk
```

These tests qualify wire behavior, not installation or every protocol version.

## MCP default gap-list exposure omission

[RIPR-SPEC-0211](specs/RIPR-SPEC-0211-mcp-workspace-session-evidence.md)
defines the default `ripr_list_gaps` exclusion (#14327): with no `class`, only
`exposed` items refused as `seam_already_gripped` are left out and counted in
`exposed_omitted`. The unit control separates that cause from a
truncation-refused `exposed` item; the real-stdio parity case proves a gripped
Rust seam is omitted by default and recovered by `class: "exposed"`; the
truncation stdio controls keep evidence-limited `exposed` items listed.

```bash
cargo test --locked -p ripr --lib mcp::workspace::tests::default_gap_list_omits_exposed_and_discloses_the_count -- --exact
cargo test --locked -p ripr --test mcp_cli_repair_parity already_gripped_seam_is_refused_with_one_cause_on_every_surface -- --exact
cargo test --locked -p ripr --test mcp_stdio truncated_seam_inventory
```

## Stub routes past the seam cap

[RIPR-SPEC-0287](specs/RIPR-SPEC-0287-agent-stub-repair-journey-pointer.md)
and #14369 cover `ripr agent stub --seam-id` on a workspace larger than the
seam cap. The subprocess controls set `RIPR_REPO_EXPOSURE_SEAM_LIMIT=1`, so a
small fixture behaves like a capped large repository:

```bash
cargo test --locked -p ripr --test agent_stub_compiles printed_seam_id_route_yields_its_stub_past_the_seam_cap -- --exact
cargo test --locked -p ripr --test agent_stub_compiles seam_id_stub_names_a_repair_start_only_when_the_capped_before_phase_finds_it -- --exact
```

The first test checks that the route `check` prints yields its stub, after a
precondition shows that the capped inventory lacks the seam. The second test
checks that, past the cap, the stub omits the repair start the capped
`--phase before` refuses, and that inside the cap the start is printed and
runs. The in-process `app::test_stub` controls pin that the ambiguity
validator classifies only the finding's file, reuses that inventory across
findings, and refuses stand-in evidence.
