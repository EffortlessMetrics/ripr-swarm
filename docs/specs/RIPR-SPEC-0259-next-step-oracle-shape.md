# RIPR-SPEC-0259: Next step follows the related oracle shape

Status: proposed

Owner: product-analysis

Created: 2026-10-13

Linked issues: [#7393](https://github.com/EffortlessMetrics/ripr-swarm/issues/7393),
[#13037](https://github.com/EffortlessMetrics/ripr-swarm/issues/13037),
[#15149](https://github.com/EffortlessMetrics/ripr-swarm/issues/15149),
[#15274](https://github.com/EffortlessMetrics/ripr-swarm/issues/15274),
[#22620](https://github.com/EffortlessMetrics/ripr-swarm/issues/22620).

Support-tier impact: None

The change is guidance wording only. Exposure classes, stage states, evidence
facts, oracle admission and support tiers are unchanged.

Policy impact: no dependency, network, workflow or security-policy changes.

## Problem

The generic `Next step` line attached to `weakly_exposed` findings is selected
from the probe family alone, so it presumes an assertion shape the related
test does not have. An `error_path` probe advises "assert the exact error
variant or payload instead of only is_err()" when the suite contains no
`is_err()` at all; a `return_value` probe advises "replace broad assertions"
when the only related test already is an exact `assert_eq!`. The sibling
`predicate` probe already names the real gap (the missing boundary input with
observed values), so one run tells the user to fix assertions they do not own
while a sibling finding holds the actionable direction. Following the wrong
advice literally finds nothing to change and erodes trust in every other
suggestion.

## Behavior

For a Rust `weakly_exposed` finding whose probe family is `error_path` or
`return_value`, the `recommended_next_step` text is selected from the
strongest related test's actual oracle kind instead of the probe family
alone:

- When the strongest related oracle (highest admitted strength rank) is
  already exact — `exact_value`, `exact_error_variant`,
  `whole_object_equality`, or `snapshot` — the family templates are not
  emitted. The step names the test. For `error_path`, it states that the gap
  is not the assertion shape and prescribes an input that executes the changed
  error arm with the exact variant or payload asserted. For `return_value`, an
  exact assertion may observe an effect rather than the returned value: first
  inspect whether the change can affect the return. Only if it can should the
  step prescribe a separating input with an exact returned-value assertion.
  Otherwise test the changed effect separately, without claiming that an input
  can distinguish identical returns. When the finding carries a missing
  discriminator fact, the step appends it the way the predicate probe's
  evidence does (`Missing discriminator: \`...\``).
- #22844: a changed line that returns `Ok(())` or `Some(())` holds no value to
  compare, so its `return_value` step does not ask for exact equality. It asks
  whether an existing test requires a call that reaches this line to succeed,
  and for such a test only if none does. A related test that is already exact
  keeps the step above.
- #13037 amendment: the same selection covers the families whose template
  is "Strengthen the related assertion so it discriminates the changed
  behavior" (`call_deletion`, `match_arm`, `field_construction`). An exact
  assertion cannot be strengthened, so that template is not emitted when the
  strongest eligible related oracle is already exact. The step names the test,
  states that the gap is not the assertion shape, and names the link that is
  not established: for `call_deletion`, whether the asserted value depends on
  the changed call (if it does, the assertion may already notice the change,
  which the static read could not confirm; if not, assert the effect the call
  produces); for `match_arm`, whether the asserted value comes from the
  changed arm (if it does, the same unconfirmed-observation sentence; if an
  input selects the arm but its result is replaced before the assertion,
  assert that result where it is still observable or test the arm
  separately; if no related input selects the arm, add one and assert the
  arm's exact value);
  for `field_construction`, whether the asserted value includes the changed
  field (if it does, the same sentence; if not, assert that field's exact
  value). Each family states both branches so the reader is never left at a
  dead end. The step claims no observation and the class stays
  `weakly_exposed`. A related assertion that compares a value with a copy of
  itself (`assert_eq!(b.0, b.0.clone())`: one place read on both sides, up to
  a trailing `.clone()`, `.to_owned()`, `.to_vec()` or a leading borrow, as
  RIPR-SPEC-0094 defines it) never takes this step,
  whatever strength the row carries: ripr does not credit it as a
  discriminator. When every strongest eligible row is such a comparison, the
  step instead names the test, says that static analysis did not establish
  that it discriminates the changed behavior, and says to verify the changed
  behavior with the test runner or assert against an independent expected
  value (RIPR-SPEC-0094); otherwise the family template stands. That step
  defers to the dedicated wrapper-error, exact-variant and assertion-shaped
  owner guidance, and it applies only when every matched row is listed, so a
  row past the render cap cannot hide an equally strong independent check.
- Only reach-establishing rows are eligible: the row's relation reason must
  establish reach to the changed owner
  (`RelationReason::establishes_reach`; `direct_owner_call`,
  `helper_owner_call`, `reexport_chain_followed`, or
  `assertion_target_affinity` on a non-function owner). A row that never
  establishes reach (`same_test_file`, `same_module`, `owner_named_test`,
  `weak_token_substring`, `import_path_affinity`,
  `fixture_owner_affinity`, `seam_callee_call`) never dictates the owner
  finding's advice, no matter how exact its oracle — that is the
  RIPR-SPEC-0094 token-coincidence control. A row whose annotated miss is
  `missing_exact_assertion` is also ineligible: there the assertion shape
  IS the gap. An `observation_unconfirmed` row stays eligible when it
  establishes reach: the suite's exact assertion exists and the step names
  the input, which is honester than presuming a broad assertion. Finally,
  the oracle must be admitted as `strong`: a syntactic `assert_eq!` the
  classifier downgraded (for example a self-computed expected value) does
  not establish an independent exact discriminator, so "keep the exact
  assertion" would be wrong advice for it and the family template stands.
  `build_finding` annotates each row's miss before selecting the step, so
  this eligibility reads the same final rows the JSON/human projections
  render.
- Changed errors already asserted as written (#15274). A `weakly_exposed`
  `error_path` or `return_value` finding on a changed `Err(Type::Variant ..)`
  whose eligible, strong related row is `assert_eq!(owner(..), <the changed
  value>)`, in either operand order and with an optional message, has no
  sharper assertion to write. The step names that test, says ripr could not
  confirm that the changed line rather than another path returned the value,
  and says how to settle it: undo only this line's change, run the test, and
  look for a separating input only if it still passes. Undoing the whole diff
  would not settle it, since another added guard may return the same error.
  The expected value must read exactly as the changed one, up to spacing
  outside literals, and may hold only literals, type and variant paths,
  constants of a named type (`u32::MAX`), and a literal's own conversion
  (`"x".to_string()`): a binding, a free constant or another call can differ
  under one spelling. The other operand must be the
  owner call alone, settled on the owner by the same check the `-> bool` step
  uses, in a test that binds nothing else to that name, in its body or through
  its file's named imports; a glob import of another crate that exports the
  same name is not read. Without a same-named function in the package, only a
  call by the plain name is settled, so `demo::parse(..)` keeps the earlier
  guidance. A different payload or variant, `assert_ne!`, an adapted
  call (`parse(s).or(..)`), a method call, another function, or a changed
  `Err(e)` keeps the earlier guidance. The class does not move.
  The default human "Missing check" line then reads "No assertion was tied to
  the changed value", since "No assertion of the exact error variant was
  detected" would contradict the step; JSON `missing` keeps its wording.
- Changed errors expected by their printed message (#22620). A changed line
  returns an error, and a listed related test expects the message that error
  prints. This applies to an `error_path` or `return_value` finding that is
  `weakly_exposed`, `reachable_unrevealed` or `propagation_unknown`, names no
  static limit, and would otherwise ask for a check of the error. The step names
  the test and the line that holds the message, and says how to settle it, as
  for #15274.
  - The message is the literal of `Err("..".into())` and its owned spellings,
    the text of `Err(format!(..))`, `anyhow!` or `bail!`, or the
    `#[error("..")]` attribute of the returned enum variant. A placeholder
    stands for any text on the line.
  - The test holds the whole message in an operand of `assert_eq!`,
    `assert_str_eq!` or `assert!`, in `assert_snapshot!`, or in a `let` whose
    name such an assertion compares. A part of the message, the failure message
    of an assertion, `assert_ne!`, a negated `assert!`, a call argument and an
    ignored test do not count.
  - A variant's message counts with any listed test. Nothing is named when
    another variant prints it too, or when the workspace has two enums of that
    name.
  - Other functions may spell the same literal, so a literal counts only with a
    test that reaches the owner, and only when the owner spells it once.
  - A handwritten `Display`, a struct error, a message under eight letters and
    digits, and an error made by `ok_or` are not read.
  The class does not move and no test is credited: another path may return the
  same message.
- When the strongest related oracle is not exact (broad error check, smoke
  assertion, unreadable shape), or no related test row exists, the existing
  family template stands unchanged; that advice is honest for those shapes.
- #20742 amendment: the `error_path` template names an `is_err()` check, so
  it is emitted only while a listed related test's oracle text contains
  `is_err`, or when no related test is listed. Otherwise (for example
  `assert!(matches!(open(1), Err(AppError::Denied { .. })))`) the step reads
  "Assert the exact error the change returns: its variant and any values it
  carries." The class does not move.
  When a listed test that calls the owner already compares a whole error of
  the changed variant (with `assert_eq!`, or with a `matches!` pattern whose
  payload holds only literals), and its row's miss is
  `observation_unconfirmed`, both this template and the `return_value` step
  "Add a test input that reaches the changed error path .." are replaced: the
  step names that test, says ripr could not confirm that the changed line
  returned the error there, and says to undo only this line's change and run
  the test. The default human "Missing check" line then reads "No assertion
  was tied to the changed value"; JSON `missing` keeps its wording.
- Boolean owners (#15149). For an owner that declares `-> bool`,
  `assert!(owner(..))` is `assert_eq!(owner(..), true)` and
  `assert!(!owner(..))` is `assert_eq!(owner(..), false)`, so each already
  checks the exact result, even though the oracle extractor grades the
  bare `assert!` as a weak relational check. For a `return_value` probe of
  such an owner, when every contributing reach-establishing row asserts the
  owner call's result directly in one of those forms (plain, `std::` or
  `core::` rooted, through an optional plain path, with optional message
  arguments) and every matched row is listed, the "replace broad
  assertions" template is not emitted: rewriting those assertions with
  exact equality would check the same values. The step says the related
  tests already assert the exact boolean result of the owner and asks for a
  test with an input whose boolean result differs between the old and new
  code. It names no input value, since the return-value finding carries no
  deciding-input fact. Any other row on the owner (a compound condition, a
  method receiver, a turbofish, a bound result, a double negation, a
  closure call, an unreadable oracle, or a row annotated
  `missing_exact_assertion`) keeps the family template. A row's relation
  reason is test-level reach, so the asserted call itself must be the owner
  (#15537 review): with a same-package rival the shared owner-call identity
  (`OwnerCallIdentity::resolve_call`) must settle the spelled call on the
  owner; with no such identity only a bare call, with no other same-named
  function in the index, counts. A test that calls the owner but asserts a
  same-named rival keeps the family template. `build_finding` asks the
  exact-oracle step (#7393, #13037) first; the boolean-owner step is reached
  only when that step declines, so the two never both apply to one finding.
- Shapes with dedicated guidance are untouched: boxed wrapper-error seams
  keep the typed `wrapper_error_binding_unresolved` limitation step, and a
  changed `Err(...)` construction keeps the "reaches the changed error path"
  step (RIPR-SPEC-0106). Assertion-shaped owners keep the reframed oracle
  guidance (RIPR-SPEC-0133). `exposed` findings emit no next step.

## Required Evidence

Unit tests cover both families with an exact strong related oracle (the new
step names the test, prescribes the input, and appends the missing
discriminator), the return-value variant without a missing discriminator, and
the controls: a broad related oracle keeps the family template, a stronger
broad oracle outranking an exact one keeps it, empty related rows keep it,
and a non-`weakly_exposed` class emits nothing, plus the reach-based
eligibility controls: non-reach rows never dictate the step, an
`observation_unconfirmed` row that establishes reach stays eligible, and a
`missing_exact_assertion` row keeps the family template. Twenty-four fixture
goldens re-bless with `expected/CHANGELOG.md` reasons; each drift is confined
to the `recommended_next_step` string and its human rendering, with
classifications, stage states and evidence facts unchanged. The later
reach-based eligibility refinement re-blesses
`fixtures/owner_parameter_token_coincidence` under the same confinement: its
`same_test_file` token-coincidence row no longer dictates the step.

The boolean-owner step is covered by
`bool_owner_exact_result_rows_name_the_deciding_input` and its controls
`bool_owner_exact_result_step_needs_every_reaching_row_to_assert_the_owner_result`
(a compound, wrapped, method-receiver, renamed, turbofish, bound-result,
double-negation, closure, `debug_assert!` or `assert_ne!` row, a
`missing_exact_assertion` row, a non-`bool` owner, a non-weak class, a
predicate probe, no owner, no rows, an unreadable oracle, and a
proximity-only row), and
`bool_owner_step_needs_the_asserted_call_to_be_the_owner` plus
`crates/ripr/tests/bool_owner_next_step.rs`
(`the_owners_own_boolean_assertions_get_the_deciding_input_step`,
`a_rivals_assertion_beside_an_owner_call_keeps_the_template`) cover the
asserted-call identity end to end; the positive case covers the plain, `std::`, `core::`,
`::std::` and `::core::` rooted forms, a message argument and a path-qualified
call. It
re-blesses `fixtures/rust_predicate_appended_int_arm_old_input`,
`fixtures/rust_predicate_appended_str_arm_false_side_only`,
`fixtures/rust_predicate_appended_char_arm_old_input` and
`fixtures/guard_operand_dropped_agreement`, each confined to the
`recommended_next_step` / `suggested_next_action` string and its human
rendering. `fixtures/rust_nested_use_owner` keeps the family template: its
`thr` owner has a same-named function in another package, so no shared
owner-call identity settles the qualified asserted calls and the step fails
closed.

## Non-Goals

This spec does not change exposure classification, stage states, oracle
admission, reach/observation evidence, or the Python/TypeScript preview
adapters' own next-step producers. It does not attempt to derive the missing
input from observed values when the finding carries no missing-discriminator
fact, and it does not cover probe families outside `error_path`,
`return_value`, `call_deletion`, `match_arm` and `field_construction`. The
`predicate` and `side_effect` templates name a concrete action and stand.

## Acceptance Examples

- A `parse_port` change adding an `Ok(p) if p > 0` guard and a new
  `Err("port must be greater than zero")` arm, with the only test being
  `assert_eq!(parse_port("8080").unwrap(), 8080)`, no longer emits "replace
  broad assertions" or "instead of only is_err()"; both probes name the
  missing input and reference the exact assertion the test already has.
- A `read_all` change whose only test asserts `assert_eq!(got.ok(), Some(10))`
  no longer advises replacing a nonexistent `is_err()`; the step asks for an
  input that executes the changed error arm.
- A new `low_stock` method ending in `out.sort(); out`, pinned by
  `assert_eq!(inv.low_stock(5), vec![..])`, no longer tells the user to
  strengthen that assertion on the `out.sort()` finding; the step names the
  test and asks whether the asserted value depends on the changed call. The
  default human "Missing check" line reads "No assertion was tied to the
  changed value".
- A finding whose strongest related assertion is a bare `assert!(r.is_err())`
  keeps the "assert the exact error variant or payload instead of only
  is_err()" advice unchanged.
- A finding whose only related assertion checks the variant with
  `matches!(.., Err(E::Mismatch { .. }))` asks for the variant and the values
  it carries, and does not mention `is_err()`.

## Test Mapping

- `analysis::classify::decision::tests::an_asserted_error_value_is_not_asked_for_again`
- `tests/asserted_error_next_step.rs::the_step_names_an_assertion_on_the_owner_only`
- `tests/printed_error_message.rs` covers the messages of changed errors
  (#22620) and their controls.
- `analysis::classify::decision::tests::exact_related_oracle_names_the_missing_input_for_error_path`
  covers the error-path step with a missing discriminator.
- `analysis::classify::decision::tests::exact_related_oracle_names_the_missing_input_for_return_value`
  covers the return-value step without one.
- `analysis::classify::decision::tests::exact_related_oracle_replaces_the_strengthen_template`
  covers the #13037 amendment for `call_deletion`, `match_arm` and
  `field_construction`, with a downgraded exact oracle keeping the template.
- `analysis::classify::decision::tests::non_exact_oracle_keeps_the_family_template`
  covers the broad-oracle, outranked, empty, and non-weak controls.
- `analysis::classify::decision::tests::non_reach_rows_do_not_dictate_the_step`
  covers the RIPR-SPEC-0094 token-coincidence control: `same_test_file`,
  `same_module`, `owner_named_test`, and `weak_token_substring` rows never
  dictate the step.
- `analysis::classify::decision::tests::unconfirmed_observation_on_a_reach_row_keeps_the_step`
  covers the reach-establishing `observation_unconfirmed` row staying
  eligible.
- `analysis::classify::decision::tests::missing_exact_assertion_row_keeps_the_family_template`
  covers the `missing_exact_assertion` exclusion.
- `analysis::classify::decision::tests::bool_owner_exact_result_rows_name_the_deciding_input`
  and `analysis::classify::decision::tests::bool_owner_exact_result_step_needs_every_reaching_row_to_assert_the_owner_result`
  cover the boolean-owner step and its controls (#15149).
- `fixtures/human_full_shared_parse_port` and the re-blessed golden set
  cover the rendered output end to end.

## Implementation Mapping

- `crates/ripr/src/analysis/classify/decision.rs::exact_oracle_gap_next_step`
  owns the oracle-shape selection and step wording.
- `crates/ripr/src/analysis/classifier/finding.rs::build_finding` annotates
  each related row's miss before invoking the step selector, then invokes it
  only for `weakly_exposed` findings after the wrapper-seam and `Err(...)`
  construction special cases, passing the annotated related tests, the
  activation missing discriminators, and whether the owner is a function.
- `crates/ripr/src/analysis/classify/decision.rs::bool_owner_exact_result_next_step`
  owns the boolean-owner step; `build_finding` invokes it for
  `weakly_exposed` findings of non-assertion-shaped owners after the exact
  oracle step, only when every matched related row is listed.
- `crates/ripr/src/analysis/language/rust/asserted_message.rs` reads the message
  of the changed error and finds the test that expects it (#22620). The Rust
  adapter runs it after every static limit is settled.

## Metrics

Report the count of `weakly_exposed` error-path and return-value findings
whose next step changed per run in the fixture re-bless. These are workload
measurements for the blessing record, not a growth bound.
