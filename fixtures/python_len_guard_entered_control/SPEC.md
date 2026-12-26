# Fixture: python_len_guard_entered_control

Spec: RIPR-SPEC-0260

## Given

The same owner and edit as `python_len_guard_unentered_weakly_exposed`. The only test asserts `size("abcdef") == 10`. The string has six characters, so the changed line runs: the test passes on the old code and fails on the new code.

## When

`cargo xtask fixtures python_len_guard_entered_control`

## Then

The finding stays `exposed`: an observed input is long enough to enter the arm (#17965).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:94e18854 -> exposed
```

## Must Not

Withhold credit when an observed literal satisfies the length comparison.
