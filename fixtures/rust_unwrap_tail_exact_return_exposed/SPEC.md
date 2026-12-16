# Fixture: rust_unwrap_tail_exact_return_exposed

Spec: RIPR-SPEC-0108

Additional contract: #17345; #17412 (real-repo honesty pairs, 2026-12-08).

## Given

`increment(current)` returns `from_usize(current + 1).unwrap()`; the edit
changes `+ 1` to `+ 2`. The test asserts `assert_eq!(super::increment(3), 5)`,
an input where old and new return different values.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding is `exposed`: an exact assertion on the owner's return at a
discriminating input. #17345 tracks the `.unwrap_or(current)` spelling of the
same test, which reads `weakly_exposed` today; a fix must keep this
`.unwrap()` control exposed.

The honesty corpus holds this as a `must_stay_exposed` control. Its paired
fixture `rust_unwrap_or_tail_agreeing_input_weak` is the other half of the
case.

## Must Not

- Downgrade an exact return-value assertion at a discriminating input.
- Infer a runtime mutation result from static evidence.
