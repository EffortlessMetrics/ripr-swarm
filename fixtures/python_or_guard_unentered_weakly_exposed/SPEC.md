# Fixture: python_or_guard_unentered_weakly_exposed

Spec: RIPR-SPEC-0260

## Given

`size` changes the return under `if x == "a" or x == "b":` from `10` to `11`. The only test asserts `size("abc") == 3`. The input satisfies neither side of the `or`, so the changed line never runs: the test passes on the old and the new code.

## When

`cargo xtask fixtures python_or_guard_unentered_weakly_exposed`

## Then

The finding reads `weakly_exposed` with the guard `x == "a" or x == "b"` named as the missing input: every strong related call provably fails each side of the `or` (#17965).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:94e18854 -> weakly_exposed
```

## Must Not

Credit an edit inside an `if a or b:` arm as `exposed` when every observed input provably fails both `a` and `b`.
