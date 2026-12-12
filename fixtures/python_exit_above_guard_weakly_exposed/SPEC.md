# Fixture: python_exit_above_guard_weakly_exposed

Spec: RIPR-SPEC-0260

## Given

`grade` returns `"A"` under `if n >= 90:` and then changes the return under `if n >= 50:` from `"C"` to `"D"`. The only test asserts `grade(95) == "A"`. The input satisfies `n >= 50`, but the earlier exit returns first, so the test passes on the old and the new code.

## When

`cargo xtask fixtures python_exit_above_guard_weakly_exposed`

## Then

The finding reads `weakly_exposed` with missing input `not (n >= 90) and n >= 50`: every strong related call takes the early exit that precedes the guard holding the edit (#17965).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:c7215cc5 -> weakly_exposed
```

## Must Not

Credit an edit inside a guard as `exposed` when every observed input satisfies an earlier `if X: return` that precedes that guard in its block.
