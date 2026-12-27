# Fixture: python_exit_above_guard_entered_control

Spec: RIPR-SPEC-0260

## Given

The same owner and edit as `python_exit_above_guard_weakly_exposed`. The only test asserts `grade(60) == "C"`. The input fails `n >= 90` and satisfies `n >= 50`, so the changed line runs: the test passes on the old code and fails on the new code.

## When

`cargo xtask fixtures python_exit_above_guard_entered_control`

## Then

The finding stays `exposed`: an observed input passes the early exit and enters the guard (#17965).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:c7215cc5 -> exposed
```

## Must Not

Withhold credit when an observed input fails the earlier exit condition and satisfies the guard.
