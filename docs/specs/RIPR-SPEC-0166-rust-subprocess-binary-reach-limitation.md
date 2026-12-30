# RIPR-SPEC-0166: Rust subprocess binary reach limitation

Status: proposed

## Problem

An integration test can invoke a Cargo-built binary without ripr being able to
map that executable back to the changed Rust owner. Treating that subprocess as
proof of reach, receipt validity, or coverage would overstate static evidence.

## Behavior

For a `no_static_path` finding whose owner is in `src/main.rs` or
`src/bin/**`, ripr may emit:

```text
static_limit_kind = rust_subprocess_binary_reach_unresolved
```

when an integration test contains either a `Command::new` invocation using
`CARGO_BIN_EXE_*` with `.output()`/`.status()`, or an `assert_cmd`
`cargo_bin(...)` invocation with an assertion/output/status observation.

When retained manifest identities place the integration test and changed owner
under different Cargo manifests, ripr omits that test’s inspection pointer.
The invocation still supports the unresolved limitation. Unknown package
identity retains the existing unresolved behavior.

### Code behind the program (#21323)

Most packages keep the program's code in `src/lib.rs` and start the program
from one shared test helper, so no single test body holds both the program's
name and the call that starts it. ripr also emits the limitation when all of
these hold:

- the owner is in a package's `src/`;
- no test is seen calling it: the finding is `no_static_path`, or it is
  `weakly_exposed`, `reachable_unrevealed`, `infection_unknown` or
  `static_unknown` (#21363) and every related test is linked by a shared file,
  module or name only. A `weakly_exposed` finding with a test named after the
  owner keeps its gap: that gap is about that test;
- no traced, macro, facade or dispatch witness names a more specific limit, and
  no property macro ripr cannot read names the owner;
- a file of the same package's own `tests/` directory names a program Cargo
  built for that package in code: `env!("CARGO_BIN_EXE_name")`, `cargo_bin!`,
  `cargo_bin_cmd!`, or `cargo_bin(..)` with the name of one of the package's
  programs or `env!("CARGO_PKG_NAME")`. A comment, a text, another package's
  program and code that a `cfg` may remove from the test build do not count.
  Cargo must build the file: `tests/a.rs`, `tests/a/main.rs`, a file below a
  directory with such a `main.rs`, or a file below `tests/a/` when a test beside
  it declares `mod a`. A file whose module only a `cfg` build declares does not
  count, when a plain `mod` item under the file's or directory's name shows it;
  a declaration ripr cannot read, such as `automod::dir!`, does not exclude it. A
  test target that the manifest switches off (`autotests = false`,
  `test = false`, `required-features`) does not count. Both files must have one known
  manifest in common.

A related test that only has the owner's name in its own name does not stand in
the way when it is in another file (#21526): `a_case_renders_its_record` says
nothing about `HttpMetrics::record`. One in the
owner's file, or in the `tests.rs` of its module, does.

The finding keeps its class, and no test is credited or related. Its next step
points at the file and line that names the program and says that the
limitation does not establish a missing test. When a related test is linked by
name, the step names that test too, because it may call the owner in a way ripr
cannot read. As with every named limit, the missing-discriminator lines and the
repair-gap projection are withheld.

For a changed owner in `src/main.rs` or `src/bin/`, a test whose own body starts
the program is named in the next step in the same way. A test of another
package, one that a `cfg` may remove, or one that starts the program only in
code a `cfg` may remove does not replace the advice to add a test.

The recognizer is source-only and deterministic. It does not spawn a process,
parse arbitrary shell commands, infer a binary target map, or credit the test as
reaching any owner.

## Required Evidence

The emitted limitation must identify the changed owner. When an eligible
integration-test location is available, include the deterministic inspection
pointer. Its evidence must state that the executable-to-owner
mapping is unresolved and that no subprocess reach, receipt, coverage, or repair
claim is made.

## Non-Goals

This limitation does not count a subprocess test as related coverage, validate a
receipt, infer Cargo binary targets, resolve arbitrary shell execution, or
replace existing transitive/macro witness behavior.

## Acceptance Examples

Accepted shapes include `Command::new(env!("CARGO_BIN_EXE_worker")).output()`
and `Command::cargo_bin("worker").unwrap().assert().success()`. A shell command
such as `Command::new("sh")`, even when a Cargo executable token is mentioned
nearby, is not accepted.

## Test Mapping

- `crates/ripr/src/analysis/language/rust/tests.rs::cargo_binary_invocation_shape_is_conservative_and_deterministic`
- `crates/ripr/src/analysis/language/rust/tests.rs::subprocess_limit_only_applies_to_binary_source_paths_and_integration_tests`
- `crates/ripr-contract/src/domain/language.rs` static-limit wire and description tests
- `crates/ripr/src/lsp/gap_artifacts.rs` static-limit validation test
- `crates/ripr/tests/program_run_by_tests.rs` code behind the program

## Metrics

This slice records only the count of unresolved Cargo subprocess boundaries via
the typed static-limit kind. It intentionally emits no subprocess reach,
receipt-validity, coverage, or repair-success metric.

## Implementation Mapping

- Rust adapter classification in `crates/ripr/src/analysis/language/rust/mod.rs`
- Program names in integration test files:
  `crates/ripr/src/analysis/language/rust/program_tests.rs`
- Wire value and description in `crates/ripr-contract/src/domain/language.rs`
- LSP known-kind validation in `crates/ripr/src/lsp/gap_artifacts.rs`
- Contract registration in `.ripr/traceability.toml`, `docs/STATIC_LIMITS.md`,
  and `policy/doc-artifacts.toml`

## Follow-up Boundary

Counting a subprocess test as evidence requires a separate Cargo binary-target
map and a bounded owner relation. That work is intentionally not part of this
limitation slice.
