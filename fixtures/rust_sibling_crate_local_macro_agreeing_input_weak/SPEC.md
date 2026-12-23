# Fixture: rust_sibling_crate_local_macro_agreeing_input_weak

Spec: RIPR-SPEC-0108

Additional contract: #17332; #17412 (real-repo honesty pairs, 2026-12-08).

## Given

The same workspace and edit. The unit test asserts only
`assert_eq!(super::scale(0), 0)`; `0 * 2` and `0 * 3` agree.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding is `weakly_exposed`: the assertion is credited, but its input
cannot tell old from new. Scoping the macro-binding refusal for #17332 must
not turn this agreeing input into `exposed`.

The honesty corpus holds this as a `must_stay_weakly_exposed` control. Its
paired fixture `rust_sibling_crate_local_macro_mentions_assert_eq_exposed` is
the other half of the case.

## Must Not

- Promote the finding at an input where old and new agree.
- Infer a runtime mutation result from static evidence.
