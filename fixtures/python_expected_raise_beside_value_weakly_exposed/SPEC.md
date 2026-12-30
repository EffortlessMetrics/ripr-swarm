# Fixture: python_expected_raise_beside_value_weakly_exposed

Spec: RIPR-SPEC-0260

## Given

`clamp` changes the return under `if n > top:` from `top - 1` to `top`. The test checks that `clamp("a", 5)` raises `TypeError` and that `clamp(4, 5) == 4`. The first call raises at the guard and the second leaves it untaken, so the test passes on the old and the new code.

## When

`cargo xtask fixtures python_expected_raise_beside_value_weakly_exposed`

## Then

The finding reads `weakly_exposed` with missing input `n > top`: the raising call runs the changed line no more than the other call does (#21846).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:daad7143 -> weakly_exposed
```

## Must Not

Credit an edit inside a guard as `exposed` because a call that raises before it sits beside a value check.
