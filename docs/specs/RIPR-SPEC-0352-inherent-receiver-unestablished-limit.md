# RIPR-SPEC-0352: An inherent receiver blocked only by an unverifiable assertion macro is a named limitation, not a gap

Status: proposed

Owner: product-swarm

Created: 2026-10-24

Linked plan: release-0.11 trustworthy-verdicts scoreboard

Linked issues: #9611 (inherent-receiver identity), #10122 (unplaced workspace receiver)

Support-tier impact:

- None.
- Narrows when Rust findings claim a gap; promotes no language, surface or gate.

Policy impact:

- Register this spec in `policy/doc-artifacts.toml` and
  `.ripr/traceability.toml`.
- Add one `static_limit_kind` value (`rust_inherent_receiver_unestablished`)
  to `policy/output_contracts.txt`, `docs/OUTPUT_SCHEMA.md` and
  `docs/STATIC_LIMITS.md`. The schema version is unchanged; the RIPR-SPEC-0240
  `gap_evidence_unresolved` stop reason is reused.


## Problem

An inherent method owner relates to a test as `direct_owner_call` only when the
receiver's type is established (#9611). A call inside a standard assertion,
`std::assert_eq!(Widget::new().read(), 4)`, counts only when the assertion
macro binding is verified, which needs target-root placement. An unresolved
`include!` or `#[path]` anywhere in the workspace may mount any file into
another crate, so placement is unavailable and the binding cannot be verified.

The refusal then dropped the relation to `weak_token_substring` and the finding
to a gap, an actionable repair signal on a receiver never shown to differ.

## Draft placement and unindexed members (#14260, #14116)

A workspace member that the index omitted, as a Draft index omits members that
are not the changed package or its reverse path-dependents, may compile an
indexed file into a crate the index does not hold (#10149). Such a file cannot
be charged to the one root the index records, so placement (RIPR-SPEC-0240)
is withheld from it.

The omitted member is read as a whole: every `.rs` file under its directory,
except its own `target/`. A file read that way needs no module edge to be seen,
so a default-layout `mod child;`, a `#[path]` that stays inside the member and
an `include!` of a member file compile nothing ripr has not read. Then:

1. Each `#[path]` must be exactly one plain string literal on an out-of-line
   `mod name;`, and every `#[path` in the file must be such an attribute. A
   top-level target is resolved from the declaring file's directory with
   symlinks followed and must be an existing file. For an item of an inline
   module (#23569) the literal starts below the directory that module owns:
   `store/` beside a crate root or a `mod.rs`, `foo/store/` for `foo.rs`. Each
   of the two that exists is read, and one must exist. An inline module with a
   `#[path]` of its own is not resolved.
2. A target inside the member's directory is the member's own file, read
   under the same rules even when it is not `.rs`. A target outside it is a
   **mounted** file.
3. A mounted file must itself declare no `mod name;`, `#[path]` or
   `include!`, which would resolve beside it into further files outside the
   member.
4. Each `include!` must be one plain string literal whose target, resolved
   from the invoking file's directory, lies inside the member; a target that
   is not `.rs` is read under the same rule. An included file names no
   `#[path]` or `include!` itself, because pasted text resolves them from the
   includer's context. An `include!` of the member's build output is allowed
   too, under the RIPR-SPEC-0197 rule that no source may write a mount into it
   (#14116).
5. Every crate target path the member's manifest names (`[lib]`, `[[bin]]`,
   `[[test]]`, `[[bench]]`, `[[example]]`, `package.build`), resolved from the
   member's directory, lies inside the member and is read under the same
   rules.

Every mounted file is unplaced, exactly like a file no recognized target
places, and every other file keeps placement. For a test in a mounted file,
placement counts as unavailable in the trigger below, so its receiver reads
this limitation rather than a gap. Anything the reading cannot
bound keeps placement unavailable workspace-wide: a symbolic link in the
member, except one to a regular file when neither the link nor its target is
named like a manifest or a Rust source (a crate's `LICENSE-MIT`), a file that is not a regular file (a FIFO or device named `.rs`, a
directory named as a target), an unreadable or non-UTF-8 file, more than 8192
distinct files in the closure read (listed `.rs` files, manifest targets,
includes, in-member `#[path]` modules and mounts) or 64 MiB of source, a member
`Cargo.toml` over 1 MiB, a member with no readable source root or closure (no `.rs` file and no existing
declared target), a manifest target outside the member (its path is
joined exactly as Cargo spells it, surrounding whitespace included), an
inner `#![path]`, a raw-identifier `r#path`, a `cfg_attr` that may introduce a
`path`, a `#[path]` on a nested module, and any shape that breaks a rule
above. Each read is bounded before it happens: a file is opened only when it is
a regular file and at most the remaining byte budget plus one byte is consumed
from it, so an oversized or growing file is refused without its remainder being
read. This bounds the bytes consumed, not the exact capacity of the read buffer.

Ready mode indexes every member and is unchanged.

## Trigger

All of these hold, and any doubt keeps today's behavior:

1. The finding is a Rust gap (`weakly_exposed` or `reachable_unrevealed`) with
   no earlier `static_limit_kind`.
2. The owner is an inherent method with a receiver
   (`requires_inherent_receiver_identity`).
3. Some non-`#[ignore]` test among the finding's own related tests has an
   owner-call relation that is not `direct_owner_call` with the standard-root
   check enforced, and **is** `direct_owner_call` with only the placement input
   of that check lifted. A wrong receiver, a shadowed or rebound local and a
   type or trait shadowed in the test's module scope still refuse.
4. At least one assertion names the owner and every assertion that names the
   owner is `strong` under the shared `OracleStrength` owner. A weak or medium
   check over the owner is a gap with the macro trusted too, so it is never
   withheld. Strong does not mean credited; the rule does not claim the trusted
   reading is `exposed`.
5. Target-root placement is unavailable (`TargetRoots.disabled`).

## Behavior

The finding becomes `static_unknown` with `static_limit_kind`
`rust_inherent_receiver_unestablished` and stop reason
`gap_evidence_unresolved`, through the shared `withhold_gap` owner. The
classifier records the decision with a marker while the run-shared syntax memo
is in scope; the language post-pass consumes the marker and removes it on every
path. Nothing is credited: the relation stays `weak_token_substring`, and the
repository consumer (`test_grip_evidence`, which shares
`inherent_owner_call_resolves`) is unchanged and reads `opaque` for the same
cause.

## Non-Goals

- Crediting the call, trusting the macro, or resolving target placement.
- Withholding when the receiver would not resolve even with the macro trusted,
  when placement is available and the standard macro is rebound, or for a weak
  or medium oracle.
- Lifting any macro-binding refusal that does not depend on placement: scoped
  and crate-local names, source provenance, the file's own manifest,
  source-level rebinding of `std`/the macro and module declarations. A visible
  `macro_rules! assert_eq` above the owner keeps its gap.
- Bare-name ambiguity is scoped, not lifted. With placement unavailable, the
  workspace-wide ambiguity set is replaced by the names the test's own scope
  makes ambiguous: the test's package, every file a resolved `mod` declaration
  mounts from it (including a literal `#[path]` into another package), the
  declaring parents of the test file, and every package it reaches through a
  lexical import edge (`use dep::*`, `use dep::name`, `extern crate dep`) to a
  fixpoint. An import fails closed to every package when its name matches no or
  several directories, the directory holds a crate of another name, any
  manifest in scope renames a dependency, or a manifest cannot be read. The scan
  is lexical and over-approximate, which only keeps more gaps.

## Required Evidence

- `crates/ripr/tests/receiver_unestablished_limit.rs` drives the built binary
  over the linked-A / generated-B workspace with `--mode ready`: the diff
  consumer reads `static_unknown` with the new limit (it read
  `reachable_unrevealed` with `weak_token_substring` before), and the repo
  consumer's seam is not `strongly_gripped`, has no `direct_owner_call` related
  test and is not actionable.
- Negatives that keep their gap: a wrong receiver type, weak and medium oracles,
  a resolvable `#[path]` with placement available, a visible `macro_rules!
  assert_eq`, and the factory-declaration, shadow, qualifier and generic
  boundaries of the identity gate.
- The serde rows `serde-derive-rename-field-upper` and
  `serde-derive-rename-variant-lower` read `limited`. Their receiver is a
  bare-imported unit variant (`UpperCase.apply_to_field`). The identity gate
  resolves it only when exactly one non-aliased `use` of the enum's glob or of
  the variant brings it in, the enum has one declaration, the spelling is not a
  prelude value and no macro or same-named item can rebind it (#8782). The variant import
  must belong to the test's own module. When that import directly names an
  enum declared at the same file's root, rival bindings in sibling modules
  are outside the test's scope (#11808 item 3). Then
  only the placement input is missing and this rule withholds the gap.
- Own-scope controls (PR3): a mounted file, a `#[macro_use]` module, a literal
  `#[path]` into another package, a nested `src`, and files with no package
  keep the bare-assertion gap; so do a glob or explicit import, `extern crate`,
  a renamed dependency, a directory holding another crate, and a crate named
  differently from its directory. An `#[ignore]` test, a same-named type in
  another crate and a call outside the assertion do not trigger the withhold.
  Mutation experiments (one guard disabled, a control must fail): mounted-file
  scope, unnameable-package scope, import-root scan, manifest rename/mismatch
  check and unmatched-name reach-every-package each fail a control, as does the
  `#[ignore]` exclusion.
- A bare `assert_matches!` (#10666) is no prelude macro, so only the
  limit-naming pass reads its first operand, and only when no workspace file
  declares a `macro_rules! assert_matches`. The credit path never admits it: a
  placed workspace keeps the token-substring gap, and a qualified spelling, a
  local macro, a wrong receiver and a broad `Err(_)` pattern keep theirs. A
  placed workspace's gap for an inherent method behind a non-standard assertion
  macro still reads no named limit; that is tracked separately.
- Still unexercised: the duplicate-directory clause of the reach-every-package
  rule, crate-local and scoped names under trust, the own-related-tests
  filter (the same-named-type control pins the outcome, not the filter), the
  seeding of the mounted set from the test file's declaring parents, and the
  unreadable-manifest arms of the manifest check. The `toml::Table` parse-failure arm is equivalent to the name-mismatch
  arm below it (an unparsable manifest declares no name), so no control can
  tell them apart.
- Known open: when the owner call sits outside the assertion the relation is
  already direct and only the oracle row is refused, so the finding stays a gap.
  The withhold checks relation and oracle strength, not that the trusted
  reading would leave no other gap, so a gap that holds in both macro worlds
  can read `static_unknown`.

## Acceptance Examples

- `Widget::read` mutated `4` to `5` with `--mode ready`: `static_unknown` with
  `rust_inherent_receiver_unestablished`; with `Other::new().read()`, a gap.

## Static limit row

| `static_limit_kind` | Meaning |
| --- | --- |
| `rust_inherent_receiver_unestablished` | A related test calls the changed inherent method inside a standard assertion and the receiver resolves if that macro is the standard one, but the macro binding cannot be verified because target-root placement is unavailable. The gap is withheld. |

## Test Mapping

See `.ripr/traceability.toml`.

## Fail-closed statement

The rule only withholds, after the implicit-call and indirect-owner withholds,
and never moves a class toward `exposed`; a doubt keeps the current gap.

## Implementation Mapping

- `crates/ripr/src/analysis/classify/receiver_unestablished.rs` owns the rule; `classify/related_tests.rs`
  (`inherent_owner_call_resolves_if_macros_trusted`, `PinGate`) and
  `classify/owner_pin.rs` (`macro_binding_is_unambiguous_if_unplaced`) read the
  existing decisions with only the placement input lifted.
- `crates/ripr/src/analysis/classifier.rs` marks the finding; `analysis/language/rust/mod.rs`
  consumes the marker; `domain/language.rs` owns the wire value.

## Metrics

- `verdict_corpus_false_actionable_rate`
