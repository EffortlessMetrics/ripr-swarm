# Fixture: python_in_loop_if_unentered_weakly_exposed

Spec: RIPR-SPEC-0260

## Given

`count` walks `xs` with `for x in xs: if x < 0: c += 11` (edited from `c += 10`) and its in-loop arm changes only for a negative element. The only test asserts `count([1, 2]) == 2`. No observed element is negative, so the changed line never runs and the test passes on the old and the new code.

## When

`cargo xtask fixtures python_in_loop_if_unentered_weakly_exposed`

## Then

The finding reads `weakly_exposed` and names `x < 0` as the missing check: every strong related call binds `xs` to elements that all fail the arm's condition, so no observed input reaches the changed line (#17965).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:cd9c70fa -> weakly_exposed
```

## Must Not

Credit an edit inside an `if` arm in a loop body as `exposed` from a strong assertion when every observed element provably fails the arm's condition.
