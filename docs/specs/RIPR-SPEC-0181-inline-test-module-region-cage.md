# RIPR-SPEC-0181: Inline test-module region cage

Status: proposed

Owner: product-analysis

Created: 2026-09-29

Linked proposal:

- None yet

Linked ADRs:

- None yet

Linked plan:

- None yet

Linked issues:

- #4783 — exact existing inline test-module region authority
- #3162 — parent new-test target capability
- #3163 — file-level RepairAttempt edit cage (does not grant intra-file permission)
- #4784 — InlineUnit producer admission; consumes this cage and is out of this slice
- #5210 — RepairAttempt binding: a production Rust target routed only as its inline test module

Linked PRs:

- #4837 — inline test-module region cage

Support-tier impact:

- None. This spec adds an internal fail-closed validator. It does not promote
  a language, editor surface, gate, or public support claim.
- Claim boundaries remain governed by
  [support tiers](../status/SUPPORT_TIERS.md).

Policy impact:

- Register this spec in `policy/doc-artifacts.toml` and
  `.ripr/traceability.toml`.
- No new crates, binaries, dependencies, network allowlist rows, process
  spawners, LSP/MCP write tools, or support-tier changes.

## Problem

An inline unit test shares a physical `.rs` file with production code. A
file-level edit cage that allowed that path would turn “add one test inside an
existing test-required module” into authority to change the production owner,
imports, attributes, or adjacent modules. Inline admission needs a structural
region cage first.

## Behavior

RIPR can represent one exact existing inline test-required module as an
internal `InlineTestRegionAuthority` and validate an external before/after
edit against it.

The portable identity excludes absolute checkout spelling and volatile line
numbers. Concrete containment uses the exact source digest, header range, and
body range of the captured bytes. Cfg-test recognition is consumed from
`analysis::facts::cfg_predicates`; this cage does not add a second lexical
detector.

V1 admits only an already-existing inline module whose test-required cfg
authority is exact and unique for the requested module name. The module must
have module-item ancestry rooted at the source file or another inline module;
function-local `mod` items are not authorities. Out-of-line declarations,
generated paths (built-in naming and configured `generated_file_patterns`),
test-layout files, ambiguous duplicate names, symlink or FIFO escapes,
traversals, inner-attribute cfg-basis changes, and stale source digests fail
closed. Capture reads through a no-follow handle of the walked path.

An admitted edit is a pure insertion into the named body, possibly at more
than one site. Every byte of the before body survives in order: existing
items, detached comments, and whitespace reappear unchanged (whitespace may
only grow), and an inserted span holds only new `fn` items, `use` items,
comments, and whitespace. At least one inserted `fn` must carry a test
attribute recognised by the facts normalizer
(`analysis::facts::attributes_define_test`: `#[test]`, `#[tokio::test]`,
`#[rstest]`, ...); helper functions and `use` items are admitted only beside
one. Production bytes and module declaration/cfg basis must remain unchanged.
A parseable after-file with no new test function (whitespace-only, `use`-only,
or helper-only) is `NotARepair`, not a completed repair. Rewriting or removing
an existing comment or blank line is `NotPureInsertion`.

The contract is reusable by an InlineUnit proposal and RepairAttempt. This
slice does not select a target, generate a test, apply an edit, or flip
actionability.

### RepairAttempt binding (#5210)

`ripr agent repair` may name a production Rust file as its selected edit
target only through this cage:

- The packet policy (`edit_cage_policy_from_packet`) admits a non-test-surface
  selected target only when it is a `.rs` file, and then marks the policy
  `inline_test_module_target`. Any other production path, and any second
  allowed path that is not a test surface, is still refused before a cage
  exists.
- A test surface is a path of the shared test-file conventions, or (#15910)
  the entry file of a Cargo `[[test]]` target the nearest package manifest
  declares outside them (`[[test]] path = "spec/pricing.rs"`). The manifest
  half is read at the gate (`edit_cage_policy_from_packet_in`) and again by
  the before phase, never taken from the packet: it admits only a Rust file
  outside `src/`, `benches/`, `examples/`, `xtask/` and the non-source
  directories, that `cargo test` runs through libtest, and that the manifest
  names as no other target's root or build script. Such a file is an external
  test-file target (`declared_cargo_test_target` on the policy) under the
  same pure-insertion confinement as a `tests/` file. The producer records
  the same answer on the related test (`test_kind: declared_integration`), so
  `ripr check`, the repair card and the packet offer the start the gate
  admits.
- The before phase (`capture_attempt_baseline`) reads the file through the
  same no-follow containment, refuses a generated file (built-in naming or
  the repository's configured `generated_file_patterns`, which the seam
  inventory already excludes upstream), and requires exactly one governed inline
  cfg-test module and no out-of-line `mod tests;` (the InlineUnit
  uniqueness law), then a successful region authority. Otherwise no attempt
  is created, and the refusal names the `tests/` alternative. The exact
  before text is retained in the baseline artifact.
- The after phase observes the selected target whenever it changed: the
  worktree bytes go through `validate_inline_test_region_edit`, and the
  index copy and any committed copy on top of the prepared head must each be
  unchanged or exactly those validated bytes. "Exactly those bytes" is an
  object-id comparison taken with `git hash-object --no-filters`, so a clean
  filter cannot make a different staged blob match, and a `hash-object`
  failure is its own refusal (`git_object_unreadable`), not a differing copy.
  Under `core.autocrlf=true` a staged or committed copy is the LF-normalized
  form of the CRLF worktree bytes and is refused as
  `index_copy_not_validated` (fail closed); the unstaged flow is unaffected.
  The before-phase "target is at HEAD" check intentionally keeps Git's filters
  so it agrees with `git status` under `core.autocrlf`, and it is never compared
  with validated bytes. Accepted residual (#6310): a normalizing clean filter
  can make a raw uncommitted worktree edit read as "at HEAD" there; this is
  accepted because the edit then becomes part of the captured before text and
  any later staged or committed copy is still compared raw.
  The observation is part of the
  bound delta, so the verdict kernel is compliant only with an admitted
  observation (a missing one fails closed as `outside_inline_test_region`),
  and a production edit made after the after phase changes the recomputed
  delta and breaks the receipt binding.
- Seam surfaces (packet `task`/`allowed_edit_surface`, pilot, evidence
  record, LSP repair start) offer the repair only through
  `recommended_test_is_repair_edit_target`: a test surface, or the seam's own
  file whose one governed inline module the InlineUnit producer recorded as
  `owner_inline_region`. That projection can under-offer but never widen
  what the cage admits. The compact repair card that allows such a file
  states the same `mod <name>` confinement as the packet in its
  `stop_conditions`.

Rewriting an existing test is not admitted: the repair adds a new test
function. Whether the added test is useful stays with the after-phase
analysis and receipt.

## Required Evidence

- `crates/ripr/src/edit_cage/inline_test_region/tests.rs` — positive insertion
  plus production, sibling/nested-module, cfg/name/visibility, stale,
  generated (built-in and configured), traversal, symlink, FIFO,
  function-local, inner-attribute, relocated-root, line-movement, non-test
  subject, helper-only, comment/blank-line preservation, and
  file-level-removal controls
- A file-level-only weaker oracle must accept the combined
  production-and-test edit that the region cage rejects

- `crates/ripr/src/edit_cage/inline_test_region/attempt_tests.rs` — the
  bound attempt over real Git: insertion compliant; production edit,
  existing-test rewrite, helper-only insertion, existing-comment rewrite,
  staged production edit, committed production edit, and a missing
  observation violated; a new test with comments and blank lines compliant;
  ungoverned, ambiguous, and configured-generated targets not captured; a
  later production edit moves the recomputed delta

## Non-Goals

- no InlineUnit target producer
- no new inline test module creation
- no whole-test body or expected-value generation
- no automatic edit application
- no Integration-target redesign
- no support-tier change (the #5210 binding changes which seams the CLI,
  packet, pilot, and LSP offer a repair start for; no schema field is added)

## Acceptance Examples

- Adding one `#[test]` function inside `src/lib.rs`'s existing test-required
  `mod tests` is admitted.
- Changing `price` in the same file, or adding a helper beside the module, is
  rejected as a production edit.
- Inserting into a sibling test module not named by the authority is rejected.
- A function-local `#[cfg(test)] mod tests` is not an authority; a file-level
  region stays unique beside that lookalike.
- Inserting `#![cfg(not(test))]` plus a function into the named body is
  rejected as a cfg-basis change.
- Inserting only a helper `fn` is `NotARepair`; a helper beside a new `#[test]`
  function is admitted.
- Rewriting a comment between existing items while adding a test is rejected
  as `NotPureInsertion`; a new test with its own doc comment and blank lines
  is admitted.
- Relocating the same bytes to another checkout preserves portable identity.
- Removing the region check makes the production-and-test negative pass the
  weaker file-level oracle.

## Test Mapping

- `crates/ripr/src/edit_cage/inline_test_region/tests.rs::adding_one_test_function_inside_the_named_module_is_admitted`
- `crates/ripr/src/edit_cage/inline_test_region/tests.rs::changing_the_production_owner_in_the_same_file_is_rejected`
- `crates/ripr/src/edit_cage/inline_test_region/tests.rs::adding_a_production_helper_beside_the_test_module_is_rejected`
- `crates/ripr/src/edit_cage/inline_test_region/tests.rs::changing_module_visibility_while_adding_a_test_is_rejected`
- `crates/ripr/src/edit_cage/inline_test_region/tests.rs::inserting_into_a_sibling_test_module_not_named_by_the_authority_is_rejected`
- `crates/ripr/src/edit_cage/inline_test_region/tests.rs::inserting_into_a_nested_test_module_not_named_by_the_authority_is_rejected`
- `crates/ripr/src/edit_cage/inline_test_region/tests.rs::line_movement_after_capture_invalidates_the_old_authority`
- `crates/ripr/src/edit_cage/inline_test_region/tests.rs::macro_body_is_not_an_observed_inline_region`
- `crates/ripr/src/edit_cage/inline_test_region/tests.rs::use_only_insertion_is_not_a_completed_repair`
- `crates/ripr/src/edit_cage/inline_test_region/tests.rs::adding_a_test_and_changing_production_is_the_discriminating_negative`
- `crates/ripr/src/edit_cage/inline_test_region/tests.rs::removing_the_region_check_would_let_the_production_negative_pass`
- `crates/ripr/src/edit_cage/inline_test_region/tests.rs::portable_identity_survives_relocated_roots_while_containment_stays_exact`
- `crates/ripr/src/edit_cage/inline_test_region/tests.rs::symlink_escape_cannot_redirect_the_allowed_region`
- `crates/ripr/src/edit_cage/inline_test_region/tests.rs::function_local_cfg_test_module_is_not_a_region`
- `crates/ripr/src/edit_cage/inline_test_region/tests.rs::file_level_region_stays_unique_beside_a_function_local_lookalike`
- `crates/ripr/src/edit_cage/inline_test_region/tests.rs::inner_cfg_not_test_plus_a_function_is_rejected`
- `crates/ripr/src/edit_cage/inline_test_region/tests.rs::configured_generated_pattern_rejects_a_non_conventional_path`
- `crates/ripr/src/edit_cage/inline_test_region/tests.rs::fifo_at_the_captured_path_is_rejected_without_blocking`
- `crates/ripr/src/edit_cage/inline_test_region/attempt_tests.rs::inserting_a_test_function_into_the_governed_inline_module_is_compliant`
- `crates/ripr/src/edit_cage/inline_test_region/attempt_tests.rs::a_production_edit_beside_the_inserted_test_is_violated`
- `crates/ripr/src/edit_cage/inline_test_region/attempt_tests.rs::an_inline_module_without_a_test_cfg_cannot_be_captured`
- `crates/ripr/src/edit_cage/inline_test_region/attempt_tests.rs::a_staged_production_edit_behind_a_clean_worktree_is_violated`
- `crates/ripr/src/edit_cage/inline_test_region/attempt_tests.rs::a_committed_production_edit_reverted_only_in_the_worktree_is_violated`
- `crates/ripr/src/edit_cage/inline_test_region/tests.rs::helper_only_insertion_is_not_a_completed_repair`
- `crates/ripr/src/edit_cage/inline_test_region/tests.rs::helper_beside_a_new_test_function_is_admitted`
- `crates/ripr/src/edit_cage/inline_test_region/tests.rs::rewriting_an_existing_comment_while_adding_a_test_is_rejected`
- `crates/ripr/src/edit_cage/inline_test_region/tests.rs::new_test_with_comments_and_blank_lines_is_admitted`
- `crates/ripr/src/edit_cage/inline_test_region/attempt_tests.rs::inserting_only_a_helper_function_is_violated`
- `crates/ripr/src/edit_cage/inline_test_region/attempt_tests.rs::rewriting_an_existing_comment_beside_an_inserted_test_is_violated`
- `crates/ripr/src/edit_cage/inline_test_region/attempt_tests.rs::a_new_test_with_comments_and_blank_lines_is_compliant`
- `crates/ripr/src/edit_cage/inline_test_region/attempt_tests.rs::a_configured_generated_target_cannot_be_captured`
- `crates/ripr/src/app/repair_card_handoff/tests.rs::inline_repair_card_stop_conditions_name_the_module_confinement`
- `crates/ripr/src/analysis/new_test_target/tests.rs::owner_inline_region_rides_with_an_existing_target_in_the_same_file`

## Implementation Mapping

- `crates/ripr/src/edit_cage/inline_test_region/mod.rs` — authority, capture, portable identity
- `crates/ripr/src/edit_cage/inline_test_region/observe.rs` — parser-backed unique region observation
- `crates/ripr/src/edit_cage/inline_test_region/validate.rs` — before/after containment and insertion law
- `crates/ripr/src/edit_cage/inline_test_region/attempt.rs` — RepairAttempt capture and after-phase observation

## Metrics

No new product metric; this slice is an internal fail-closed control. Proof
is `unit_test_pass_rate` on the focused lib tests.
