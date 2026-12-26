# Fixture: rust_unwrap_or_tail_agreeing_input_weak

Spec: RIPR-SPEC-0108

Additional contract: #17345; #17412 (real-repo honesty pairs, 2026-12-08).

## Given

`increment(current)` returns `from_usize(current + 1).unwrap_or(current)`; the
edit changes `+ 1` to `+ 2`. The test asserts `assert_eq!(super::increment(5),
5)`. At `5`, both `from_usize(6)` and `from_usize(7)` are `None`, so old and
new both return `5`.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding is `weakly_exposed`: the assertion is exact but its input cannot
tell old from new. A fix for #17345 that credits `.unwrap_or` tails must not
credit an agreeing input like this one.

The honesty corpus holds this as a `must_stay_weakly_exposed` control. Its
paired fixture `rust_unwrap_tail_exact_return_exposed` is the other half of
the case.

## Must Not

- Promote the finding to `exposed` because the fallback hides the change at the only tested input.
- Infer a runtime mutation result from static evidence.
