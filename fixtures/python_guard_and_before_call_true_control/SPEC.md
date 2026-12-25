# Fixture: python_guard_and_before_call_true_control

Spec: RIPR-SPEC-0260

## Given

The same owner as `python_guard_and_before_call_false_weakly_exposed`: the edit changes the return under `if name is not None and name.strip():` from `"user"` to `"member"`. The test asserts `display_name("ada", "guest") == "member"`. `name is not None` holds for that input, the call decides the guard, and the test tells the old code from the new.

## When

`cargo xtask fixtures python_guard_and_before_call_true_control`

## Then

The finding keeps `exposed`: the operand ahead of the call holds for a strong related call, so nothing excludes that input (#17965).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:6c6d3392 -> exposed
```

## Must Not

Withhold credit from an edit under `if A and CALL:` when `A` holds for an observed input.
