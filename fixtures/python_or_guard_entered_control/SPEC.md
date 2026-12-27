# Fixture: python_or_guard_entered_control

Spec: RIPR-SPEC-0260

## Given

The same owner and edit as `python_or_guard_unentered_weakly_exposed`. The only test asserts `size("b") == 10`. The input satisfies the second side of the `or`, so the changed line runs: the test passes on the old code and fails on the new code.

## When

`cargo xtask fixtures python_or_guard_entered_control`

## Then

The finding stays `exposed`: an observed input satisfies one side of the `or` and enters the arm (#17965).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:94e18854 -> exposed
```

## Must Not

Withhold credit when an observed input satisfies either side of the `or`.
