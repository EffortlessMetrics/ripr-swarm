# Fixture: python_len_guard_unentered_weakly_exposed

Spec: RIPR-SPEC-0260

## Given

`size` changes the return under `if len(x) > 5:` from `10` to `11`. The only test asserts `size("abc") == 3`. The string has three characters, so the changed line never runs: the test passes on the old and the new code.

## When

`cargo xtask fixtures python_len_guard_unentered_weakly_exposed`

## Then

The finding reads `weakly_exposed` with the guard `len(x) > 5` named as the missing input: every strong related call binds a literal whose length provably fails the comparison (#17965).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:94e18854 -> weakly_exposed
```

## Must Not

Credit an edit inside an `if len(x) > N:` arm as `exposed` when every observed input is a literal too short to enter it.
